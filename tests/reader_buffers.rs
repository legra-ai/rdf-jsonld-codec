//! A reader in reused buffers reads exactly as a fresh one does.

use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{
    ContextCacheLimits, ContextLimits, ContextResolver, DocumentLoader, DocumentRequest, InputForm,
    JsonLdReader, LoadRefusal, MemoryBudget, ProcessingMode, ReadLimits, ReadOptions,
    ReaderBuffers, RemoteDocument,
};
use rdf_structural_model::{GeneralizedQuad, GeneralizedTerm};

const FORMS: [InputForm; 2] = [InputForm::General, InputForm::Streaming];

fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
}

fn options(name: &str, form: InputForm) -> ReadOptions {
    ReadOptions {
        form,
        base: Some(iri(&format!("https://{name}.example/dir/doc"))),
        produce_generalized_rdf: true,
        ..ReadOptions::new(iri(&format!("urn:scope:{name}")))
    }
}

/// Serves every request from a function of its IRI.
#[derive(Clone, Copy)]
struct Loader(fn(&str) -> Option<Vec<u8>>);

impl DocumentLoader for Loader {
    type Body = std::io::Cursor<Vec<u8>>;

    async fn load(
        &self,
        request: &DocumentRequest,
    ) -> Result<RemoteDocument<Self::Body>, LoadRefusal> {
        let body = (self.0)(request.url().as_str()).ok_or_else(|| LoadRefusal::new("refused"))?;
        Ok(RemoteDocument::new(
            request.url().clone(),
            std::io::Cursor::new(body),
        ))
    }
}

impl Loader {
    fn resolver(self) -> ContextResolver<Self> {
        let size = |value| NonZeroUsize::new(value).unwrap();
        ContextResolver::new(
            self,
            ContextLimits::new(size(64 * 1024), size(64)),
            ContextCacheLimits::new(size(32), size(1024 * 1024)),
        )
    }
}

const NO_LOADER: Loader = Loader(|_| None);

/// The statements of a document and how reading it ended.
#[derive(Debug, PartialEq)]
struct Reading {
    quads: Vec<GeneralizedQuad>,
    end: String,
}

impl Reading {
    /// Read `document` to its end or first error, in `buffers`.
    async fn take(
        document: &[u8],
        options: &ReadOptions,
        loader: Loader,
        buffers: ReaderBuffers,
    ) -> (Self, ReaderBuffers) {
        let mut reader = JsonLdReader::with_resolver_and_buffers(
            document,
            options.clone(),
            loader.resolver(),
            buffers,
        )
        .unwrap();
        let mut quads = Vec::new();
        let end = loop {
            match reader.next_generalized_quad().await {
                Ok(Some(quad)) => quads.push(quad),
                end => break format!("{end:?}"),
            }
        };
        (Self { quads, end }, reader.into_buffers())
    }

    async fn fresh(document: &[u8], options: &ReadOptions, loader: Loader) -> Self {
        Self::take(document, options, loader, ReaderBuffers::new())
            .await
            .0
    }

    /// Every IRI, literal and blank node scope of the statements.
    fn text(&self) -> String {
        let mut text = String::new();
        for quad in &self.quads {
            let triple = quad.triple();
            for term in [triple.subject(), triple.predicate(), triple.object()] {
                text.push_str(match term {
                    GeneralizedTerm::Iri(iri) => iri.as_str(),
                    GeneralizedTerm::BlankNode(id) => id.scope().as_str(),
                    GeneralizedTerm::Literal(literal) => literal.lexical(),
                    other => panic!("unexpected term {other:?}"),
                });
                text.push(' ');
            }
        }
        text
    }
}

/// Reads `first` and then `second` in the same buffers, in both forms;
/// `second` must read as in a fresh reader. Returns its general reading.
async fn second_reads_as_fresh(first: &str, second: &str) -> Reading {
    second_with(first, NO_LOADER, second, NO_LOADER).await
}

async fn second_with(first: &str, one: Loader, second: &str, two: Loader) -> Reading {
    let mut general = None;
    for form in FORMS {
        let later = options("second", form);
        let earlier = options("first", form);
        let (_, buffers) =
            Reading::take(first.as_bytes(), &earlier, one, ReaderBuffers::new()).await;
        let (reused, _) = Reading::take(second.as_bytes(), &later, two, buffers).await;
        let fresh = Reading::fresh(second.as_bytes(), &later, two).await;
        assert_eq!(reused, fresh, "{form:?}: {first} then {second}");
        general.get_or_insert(reused);
    }
    general.unwrap()
}

#[tokio::test]
async fn terms_vocabulary_and_language_do_not_leak() {
    let node = r#""@id":"urn:s","@type":"T","p":"v","e:q":"w""#;
    let contexts = [
        r#"{"@vocab":"urn:one:","@language":"nl","e":"urn:e1:"}"#,
        r#"{"@vocab":"urn:two:","e":"urn:e2:"}"#,
        r#"{"p":{"@id":"urn:p","@type":"@id"},"@direction":"rtl"}"#,
        r#"[{"@vocab":"urn:one:"},{"@language":"de"}]"#,
        r#"{"@vocab":null,"p":"urn:other"}"#,
        "{}",
        "null",
    ];
    for first in contexts {
        for second in contexts {
            let document = |context| format!(r#"{{"@context":{context},{node}}}"#);
            second_reads_as_fresh(&document(first), &document(second)).await;
        }
        let document = format!(r#"{{"@context":{first},{node}}}"#);
        let without = second_reads_as_fresh(&document, &format!("{{{node}}}")).await;
        // Only the type and the absolute `e:q` need no context.
        assert_eq!(without.quads.len(), 2, "{}", without.text());
    }
}

#[tokio::test]
async fn an_identical_context_follows_the_base_of_its_own_document() {
    // Each context below meets itself again under another base IRI.
    let contexts = [
        r#"{"p":"urn:p","@vocab":"urn:v:"}"#,
        r#"{"p":"urn:p","@vocab":"rel#"}"#,
        r#"{"p":"urn:p","@vocab":""}"#,
        r#"{"p":"urn:p","@base":"sub/"}"#,
        r#"[{"@base":"sub/"},{"p":"urn:p"}]"#,
        r#"[null,{"p":"urn:p"}]"#,
        r#"[{"@base":"https://fixed.example/"},null,{"p":"urn:p"}]"#,
        r#"{"p":{"@id":"urn:p","@context":{"@base":"deep/"}}}"#,
        r#"{"p":{"@id":"urn:p","@context":{"@vocab":"deep#"}}}"#,
        r#"{"p":"urn:p","@propagate":false}"#,
    ];
    for context in contexts {
        let document = format!(
            r#"{{"@context":{context},"@id":"s","p":{{"@id":"o","@type":"T","p":{{"@id":"x"}}}}}}"#
        );
        let reading = second_reads_as_fresh(&document, &document).await;
        let text = reading.text();
        assert!(!reading.quads.is_empty(), "{context}");
        assert!(!text.contains("first"), "{context}: {text}");
    }
}

#[tokio::test]
async fn blank_nodes_start_anew() {
    let document = r#"[{"@id":"_:x","urn:p":[{"@id":"_:y"},{"urn:q":1}]},{"_:p":"v"}]"#;
    let other = r#"[{"@id":"_:y","_:p":{"@id":"_:x"}}]"#;
    for (first, second) in [(document, other), (other, document), (document, document)] {
        let text = second_reads_as_fresh(first, second).await.text();
        assert!(!text.contains("urn:scope:first"), "{text}");
    }
}

#[tokio::test]
async fn remote_contexts_are_loaded_again() {
    let one = Loader(|_| Some(br#"{"@context":{"p":"urn:one"}}"#.to_vec()));
    let two = Loader(|_| Some(br#"{"@context":{"p":"urn:two"}}"#.to_vec()));
    let contexts = [
        r#""https://context.example/""#,
        r#"["https://context.example/"]"#,
        r#"{"@import":"https://context.example/"}"#,
        r#"{"p":{"@id":"urn:p","@context":"https://context.example/"}}"#,
    ];
    for context in contexts {
        let document =
            format!(r#"{{"@context":{context},"@id":"urn:s","p":{{"@id":"urn:o","p":"v"}}}}"#);
        let reading = second_with(&document, one, &document, two).await;
        let text = reading.text();
        assert!(text.contains("urn:two"), "{context}: {text}");
        assert!(!text.contains("urn:one"), "{context}: {text}");
        let refused = second_with(&document, one, &document, NO_LOADER).await;
        assert!(refused.end.contains("ContextLoad"), "{}", refused.end);
    }
}

#[tokio::test]
async fn a_remembered_context_still_meets_the_limits_and_mode_of_its_reader() {
    let document = r#"{"@context":{"a":"urn:a","b":"urn:b","@version":1.1},"@id":"urn:s","a":"v"}"#;
    let first = options("first", InputForm::General);
    let mut limited = first.clone();
    limited.limits = ReadLimits::default().with_max_context_terms(NonZeroUsize::MIN);
    let mut small = first.clone();
    small.limits = ReadLimits::default().with_max_context_bytes(NonZeroUsize::MIN);
    let mut old = first.clone();
    old.processing_mode = ProcessingMode::JsonLd1_0;
    for (later, expected) in [
        (limited, "ContextTerms"),
        (small, "ContextBytes"),
        (old, "ProcessingModeConflict"),
    ] {
        let (_, buffers) =
            Reading::take(document.as_bytes(), &first, NO_LOADER, ReaderBuffers::new()).await;
        let (reused, _) = Reading::take(document.as_bytes(), &later, NO_LOADER, buffers).await;
        assert!(reused.end.contains(expected), "{}", reused.end);
        assert_eq!(
            reused,
            Reading::fresh(document.as_bytes(), &later, NO_LOADER).await
        );
    }
}

#[tokio::test]
async fn a_document_that_stopped_anywhere_leaves_nothing_behind() {
    let first = concat!(
        r#"{"@context":{"@vocab":"urn:one:","@language":"nl","l":{"@container":"@list"}},"#,
        r#""@graph":[{"@type":"T","@id":"_:x","p":["text é",{"@id":"_:y"}],"l":[1,2.5,true]},"#,
        r#"{"@context":{"@base":"inner/"},"@id":"s","p":{"@value":"a","@type":"urn:d"}},"#,
        r#"{"@id":"urn:g","@graph":[{"@id":"_:x","p":"esc\u0061ped"}]}]}"#,
    );
    let second = concat!(
        r#"{"@context":{"@vocab":"urn:two:","l":{"@container":"@list"}},"#,
        r#""@graph":[{"@id":"_:y","p":["text",{"@id":"_:x"}],"l":[1]},{"@id":"s","p":1}]}"#,
    );
    for form in FORMS {
        let earlier = options("first", form);
        let later = options("second", form);
        let expected = Reading::fresh(second.as_bytes(), &later, NO_LOADER).await;
        assert_eq!(expected.end, "Ok(None)");
        for length in 0..=first.len() {
            // Cut off inside every construct, and abandoned after one quad.
            let cut = &first.as_bytes()[..length];
            let (_, failed) = Reading::take(cut, &earlier, NO_LOADER, ReaderBuffers::new()).await;
            let mut reader = JsonLdReader::new(cut, earlier.clone()).unwrap();
            let _ = reader.next_quad().await;
            for buffers in [failed, reader.into_buffers()] {
                let (reading, _) =
                    Reading::take(second.as_bytes(), &later, NO_LOADER, buffers).await;
                assert_eq!(reading, expected, "{form:?} after {length} bytes");
            }
        }
    }
}

#[tokio::test]
async fn buffers_move_between_budgets_and_outgrown_tables() {
    let members: String = (0..1500)
        .map(|index| {
            format!(
                r#""urn:p:{index}-{}":"v","name{index}":1,"#,
                "n".repeat(index % 90)
            )
        })
        .collect();
    let many = format!(
        r#"{{"@context":{{"@vocab":"urn:v:"}},{members}"long":"{}"}}"#,
        "x".repeat(20_000)
    );
    let few = r#"{"@context":{"@vocab":"urn:v:"},"name7":"v","name1400":2}"#;
    let mut buffers = ReaderBuffers::new();
    for bytes in [1 << 20, 512, 4096, 1 << 16, 2048] {
        for document in [many.as_str(), few] {
            let mut options = options("one", InputForm::General);
            options.limits = options
                .limits
                .with_memory_budget(MemoryBudget::new(bytes))
                .unwrap();
            let fresh = Reading::fresh(document.as_bytes(), &options, NO_LOADER).await;
            let (reading, emptied) =
                Reading::take(document.as_bytes(), &options, NO_LOADER, buffers).await;
            assert_eq!(reading, fresh, "{bytes}");
            assert_eq!(reading.end, "Ok(None)");
            buffers = emptied;
        }
    }
}

/// The JSON-LD files below `directory`, in name order.
fn fixtures(directory: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(fixtures(&path));
        } else if path
            .extension()
            .is_some_and(|extension| extension == "jsonld")
        {
            files.push(path);
        }
    }
    files.sort();
    files
}

const SUITE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/w3c/");
const SUITE_BASE: &str = "https://w3c.github.io/json-ld-api/tests/";

#[tokio::test]
async fn one_set_of_buffers_reads_the_w3c_suite_as_fresh_readers_do() {
    let loader =
        Loader(|url| std::fs::read(Path::new(SUITE).join(url.strip_prefix(SUITE_BASE)?)).ok());
    let mut buffers = ReaderBuffers::new();
    let mut complete = 0;
    for path in fixtures(&Path::new(SUITE).join("toRdf")) {
        let document = std::fs::read(&path).unwrap();
        // Part of an IRI, whatever separates directories here.
        let name = path.strip_prefix(SUITE).unwrap().to_str().unwrap();
        let name = name.replace('\\', "/");
        for form in FORMS {
            for processing_mode in [ProcessingMode::JsonLd1_1, ProcessingMode::JsonLd1_0] {
                let options = ReadOptions {
                    base: Some(iri(&format!("{SUITE_BASE}{name}"))),
                    processing_mode,
                    ..options("suite", form)
                };
                let (reading, emptied) = Reading::take(&document, &options, loader, buffers).await;
                let fresh = Reading::fresh(&document, &options, loader).await;
                assert_eq!(reading, fresh, "{name} {form:?} {processing_mode:?}");
                buffers = emptied;
                complete += usize::from(reading.end == "Ok(None)" && !reading.quads.is_empty());
            }
        }
    }
    assert!(complete > 800, "only {complete} complete readings");
}
