//! A byte order mark at the start of a document is not a part of it.

use std::io;
use std::num::NonZeroUsize;
use std::pin::Pin;
use std::task::{Context, Poll};

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{
    ContextCacheLimits, ContextLimits, ContextResolver, DocumentLoader, DocumentPosition,
    DocumentRequest, ExpandContext, InputForm, JsonLdReader, LoadRefusal, ReadOptions,
    RemoteDocument,
};
use rdf_structural_model::Quad;
use tokio::io::{AsyncRead, ReadBuf};

const MARK: &str = "\u{FEFF}";
const SIZES: [usize; 6] = [1, 2, 3, 4, 5, usize::MAX];
const FORMS: [InputForm; 2] = [InputForm::General, InputForm::Streaming];

/// Delivers at most `size` bytes per read, and is not ready before each one.
struct Pieces<'a> {
    rest: &'a [u8],
    size: usize,
    waited: bool,
}

impl AsyncRead for Pieces<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        self.waited = !self.waited;
        if self.waited {
            context.waker().wake_by_ref();
            return Poll::Pending;
        }
        let count = self.size.min(self.rest.len()).min(buffer.remaining());
        let (now, rest) = self.rest.split_at(count);
        buffer.put_slice(now);
        self.rest = rest;
        Poll::Ready(Ok(()))
    }
}

fn options(form: InputForm) -> ReadOptions {
    let mut options = ReadOptions::new(Iri::parse_owned("urn:test:document".to_owned()).unwrap());
    options.form = form;
    options
}

/// The quads before the end, and where reading failed.
async fn read(
    document: &[u8],
    form: InputForm,
    size: usize,
) -> (Vec<Quad>, Option<DocumentPosition>) {
    let source = Pieces {
        rest: document,
        size,
        waited: false,
    };
    let mut reader = JsonLdReader::new(source, options(form)).unwrap();
    let mut quads = Vec::new();
    loop {
        match reader.next_quad().await {
            Ok(Some(quad)) => quads.push(quad),
            Ok(None) => return (quads, None),
            Err(_) => return (quads, Some(reader.error_position().expect("a position"))),
        }
    }
}

#[tokio::test]
async fn a_mark_at_the_start_is_skipped() {
    for form in FORMS {
        for (document, count) in [
            ("[]", 0),
            (r#"{"@id":"ex:s","ex:p":"é"}"#, 1),
            ("\r\n [{\"@id\":\"ex:s\",\"ex:p\":[1,2]}]\r\n", 2),
            (
                r#"{"@context":{"p":"ex:p"},"@graph":[{"@id":"ex:s","p":"o"}]}"#,
                1,
            ),
        ] {
            let expected = read(document.as_bytes(), form, usize::MAX).await;
            assert_eq!((expected.0.len(), expected.1), (count, None), "{document}");
            let marked = format!("{MARK}{document}");
            for size in SIZES {
                let seen = read(marked.as_bytes(), form, size).await;
                assert_eq!(seen, expected, "reads of {size}: {marked:?}");
            }
        }
    }
}

/// Checks that reading fails where `§` stands, which is left out.
async fn fails_at_mark(marked: &str) {
    let (before, after) = marked.split_once('§').expect("a mark");
    let expected = DocumentPosition::START.after(before.as_bytes());
    let document = format!("{before}{after}");
    for form in FORMS {
        for size in SIZES {
            let (_, position) = read(document.as_bytes(), form, size).await;
            assert_eq!(position, Some(expected), "reads of {size}: {marked:?}");
        }
    }
}

#[tokio::test]
async fn it_counts_in_the_position_of_an_error() {
    let long = "{\"@id\":\"ex:s\",\"ex:p\":\"é\"},\n".repeat(400);
    for document in ["§", "\n§", "§?", "[\n§?]", &format!("[{long}§?]")] {
        fails_at_mark(document).await;
        fails_at_mark(&format!("{MARK}{document}")).await;
    }
}

#[tokio::test]
async fn a_mark_elsewhere_is_not_skipped() {
    for document in [
        format!("{MARK}§{MARK}[]"),
        format!(" §{MARK}[]"),
        format!("\n§{MARK}[]"),
        format!("[§{MARK}]"),
        format!("[]§{MARK}"),
    ] {
        fails_at_mark(&document).await;
    }
}

#[tokio::test]
async fn a_part_of_a_mark_is_an_error() {
    for document in [&b"\xEF"[..], b"\xEF\xBB", b"\xEF\xBB[]", b"\xEF[]"] {
        for form in FORMS {
            for size in SIZES {
                let start = Some(DocumentPosition::START);
                assert_eq!(read(document, form, size).await, (Vec::new(), start));
            }
        }
    }
}

/// Serves one context, whatever is asked for.
struct Loader(String);

impl DocumentLoader for Loader {
    type Body = io::Cursor<Vec<u8>>;

    async fn load(
        &self,
        request: &DocumentRequest,
    ) -> Result<RemoteDocument<Self::Body>, LoadRefusal> {
        let body = io::Cursor::new(self.0.clone().into_bytes());
        Ok(RemoteDocument::new(request.url().clone(), body))
    }
}

/// Whether a document can use the term that a context document defines.
async fn defines_a_term(context: String) -> bool {
    let size = |value| NonZeroUsize::new(value).unwrap();
    let resolver = ContextResolver::new(
        Loader(context),
        ContextLimits::new(size(4096), size(4)),
        ContextCacheLimits::new(size(4), size(4096)),
    );
    let document = br#"{"@context":"https://e.example/c","@id":"ex:s","p":"o"}"#;
    let options = options(InputForm::General);
    let mut reader = JsonLdReader::with_resolver(&document[..], options, resolver).unwrap();
    matches!(reader.next_quad().await, Ok(Some(_)))
}

#[tokio::test]
async fn a_context_document_may_have_one() {
    let context = r#"{"@context":{"p":"ex:p"}}"#;
    assert!(defines_a_term(context.to_owned()).await);
    assert!(defines_a_term(format!("{MARK}{context}")).await);
    assert!(!defines_a_term(format!("{MARK}{MARK}{context}")).await);
    assert!(!defines_a_term(format!(" {MARK}{context}")).await);
}

#[tokio::test]
async fn the_text_of_an_expansion_context_may_have_one() {
    let mut options = options(InputForm::General);
    let context = format!(r#"{MARK}{{"@context":{{"p":"ex:p"}}}}"#);
    options.expand_context = Some(ExpandContext::Json(context));
    let document = br#"{"@id":"ex:s","p":"o"}"#;
    let mut reader = JsonLdReader::new(&document[..], options).unwrap();
    assert!(reader.next_quad().await.unwrap().is_some());
}

/// The text of a JSON literal is no document.
#[tokio::test]
async fn a_literal_keeps_its_mark() {
    let document = format!(r#"{{"@id":"ex:s","ex:p":"{MARK}o"}}"#);
    let (quads, position) = read(document.as_bytes(), InputForm::General, 1).await;
    assert_eq!((quads.len(), position), (1, None));
    assert!(format!("{quads:?}").contains(&format!("{:?}", format!("{MARK}o"))));
}
