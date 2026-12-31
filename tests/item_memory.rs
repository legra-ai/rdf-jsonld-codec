//! `ReadLimits::with_max_item_memory_bytes` for whole documents.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{
    DecodeError, InputForm, JsonLdReader, ReadLimits, ReadOptions, ReaderBuffers, ResourceLimit,
};
use rdf_structural_model::{DocumentPosition, GeneralizedQuad};
use tokio::io::AsyncWriteExt;

fn options(limit: Option<usize>) -> ReadOptions {
    let mut options = ReadOptions::new(Iri::parse("urn:scope").unwrap().into());
    if let Some(limit) = limit.and_then(NonZeroUsize::new) {
        options.limits = options.limits.with_max_item_memory_bytes(limit);
    }
    options
}

/// The statements of `document`, read in `buffers`, which are left for the next.
async fn read(
    document: &str,
    options: ReadOptions,
    buffers: &mut ReaderBuffers,
) -> Result<usize, DecodeError> {
    let mut reader =
        JsonLdReader::with_buffers(document.as_bytes(), options, std::mem::take(buffers))?;
    let mut quads = 0;
    while reader.lend_quad().await?.is_some() {
        quads += 1;
    }
    *buffers = reader.into_buffers();
    Ok(quads)
}

async fn count(document: &str, options: ReadOptions) -> Result<usize, DecodeError> {
    read(document, options, &mut ReaderBuffers::new()).await
}

fn is_refused(outcome: &Result<usize, DecodeError>, limit: usize) -> bool {
    let expected = ResourceLimit::ItemMemory { limit };
    matches!(outcome, Err(DecodeError::ResourceLimit(found)) if *found == expected)
}

/// The least limit with which `document` can be read.
async fn least(document: &str) -> usize {
    let (mut low, mut high) = (1, 1 << 24);
    while low < high {
        let middle = usize::midpoint(low, high);
        match count(document, options(Some(middle))).await {
            Ok(_) => high = middle,
            Err(_) => low = middle + 1,
        }
    }
    low
}

fn node(id: usize, values: usize) -> String {
    let values = vec!["1"; values].join(",");
    format!(r#"{{"@id":"urn:n{id}","urn:p":[{values}]}}"#)
}

#[tokio::test]
async fn there_is_no_limit_by_default() {
    assert_eq!(ReadLimits::default().max_item_memory_bytes(), None);
    let limit = NonZeroUsize::new(1 << 20).unwrap();
    let limits = ReadLimits::default().with_max_item_memory_bytes(limit);
    assert_eq!(limits.max_item_memory_bytes(), Some(1 << 20));
    let document = node(1, 100_000);
    assert_eq!(count(&document, options(None)).await.unwrap(), 100_000);
    let outcome = count(&document, options(Some(1 << 20))).await;
    assert!(is_refused(&outcome, 1 << 20), "{outcome:?}");
    assert_eq!(
        outcome.unwrap_err().to_string(),
        "one JSON-LD item takes more than 1048576 bytes of memory"
    );
}

#[tokio::test]
async fn each_item_of_a_stream_has_the_limit_to_itself() {
    let items: Vec<_> = (0..50).map(|id| node(id, 200)).collect();
    let one = least(&format!("[{}]", items[0])).await;
    let array = format!("[{}]", items.join(","));
    assert_eq!(
        count(&array, options(Some(one + 64))).await.unwrap(),
        50 * 200
    );

    let graph = format!(r#"{{"@graph":[{}]}}"#, items.join(","));
    assert_eq!(
        count(&graph, options(Some(one + 64))).await.unwrap(),
        50 * 200
    );
    let mut streaming = options(Some(one + 64));
    streaming.form = InputForm::Streaming;
    assert_eq!(count(&graph, streaming).await.unwrap(), 50 * 200);
}

/// A graph that is too large for the limit streams, unless it has a name.
#[tokio::test]
async fn a_named_graph_is_one_item() {
    let items: Vec<_> = (0..50).map(|id| node(id, 200)).collect();
    let one = least(&format!("[{}]", items[0])).await;
    let named = format!(r#"{{"@id":"urn:g","@graph":[{}]}}"#, items.join(","));
    let outcome = count(&named, options(Some(one + 64))).await;
    assert!(is_refused(&outcome, one + 64), "{outcome:?}");
    assert_eq!(count(&named, options(None)).await.unwrap(), 50 * 200);
}

/// What a reader remembers of the names of a document makes the next one no
/// cheaper.
#[tokio::test]
async fn a_document_counts_the_same_after_another() {
    let members: Vec<_> = (0..100).map(|n| format!(r#""a-name-{n}":1"#)).collect();
    let context = r#""@context":{"@vocab":"http://example.org/"}"#;
    let document = format!("{{{context},{}}}", members.join(","));
    let limit = least(&document).await;
    let mut buffers = ReaderBuffers::new();
    for _ in 0..3 {
        let quads = read(&document, options(Some(limit)), &mut buffers).await;
        assert_eq!(quads.unwrap(), 100);
        let mut again = buffers;
        let outcome = read(&document, options(Some(limit - 1)), &mut again).await;
        assert!(is_refused(&outcome, limit - 1), "{outcome:?}");
        buffers = ReaderBuffers::new();
        read(&document, options(None), &mut buffers).await.unwrap();
    }
}

/// A long text counts before its end was read.
#[tokio::test]
async fn an_unfinished_string_is_refused() {
    let text = "x".repeat(300_000);
    for document in [
        format!(r#"[{{"urn:p":"{text}"#),
        format!(r#"[{{"urn:p":"\n{text}"#),
        format!(r#"[{{"urn:{text}"#),
    ] {
        let outcome = count(&document, options(Some(100_000))).await;
        assert!(is_refused(&outcome, 100_000), "{outcome:?}");
    }
}

/// How reading `document` in pieces ended: the statements, the error and its
/// place.
async fn end(
    document: &str,
    piece: usize,
    limit: usize,
) -> (Vec<GeneralizedQuad>, Option<(String, DocumentPosition)>) {
    let mut options = options(Some(limit));
    options.produce_generalized_rdf = true;
    let (mut sender, input) = tokio::io::duplex(piece);
    let send = async {
        // The reader hangs up when it refuses the document.
        let _ = sender.write_all(document.as_bytes()).await;
        drop(sender);
    };
    let read = async {
        let mut reader = JsonLdReader::new(input, options).unwrap();
        let mut quads = Vec::new();
        loop {
            match reader.next_generalized_quad().await {
                Ok(Some(quad)) => quads.push(quad),
                Ok(None) => return (quads, None),
                Err(error) => {
                    let DecodeError::StreamingOrder { key } = error else {
                        panic!("{error}");
                    };
                    return (quads, Some((key, reader.error_position().unwrap())));
                }
            }
        }
    };
    tokio::join!(send, read).1
}

/// A member after a `@graph` counts while the nodes take no more than a quarter
/// of the limit. Beyond that it is refused, wherever the input is cut.
#[tokio::test]
async fn a_member_after_a_large_graph_is_refused() {
    const LIMIT: usize = 64 * 1024;
    for (key, value) in [
        ("@context", r#"{"@vocab":"http://example.org/"}"#),
        ("@id", r#""urn:g""#),
        ("name", r#""x""#),
    ] {
        let document = |nodes: usize| {
            let nodes: Vec<_> = (0..nodes)
                .map(|id| format!(r#"{{"@id":"urn:n{id}","p":1,"urn:q":2}}"#))
                .collect();
            format!("{{\"@graph\":[{}],\n\"{key}\":{value}}}", nodes.join(","))
        };
        // The first number of nodes that is too many.
        let (mut low, mut high) = (1, 1000);
        while low < high {
            let middle = usize::midpoint(low, high);
            match end(&document(middle), 4096, LIMIT).await.1 {
                None => low = middle + 1,
                Some(_) => high = middle,
            }
        }
        assert!((20..500).contains(&low), "{low} nodes");
        let (below, above) = (document(low - 1), document(low));
        let whole = end(&below, below.len(), usize::MAX).await;
        assert_eq!(whole.1, None);
        for piece in [1, 7, 4096, above.len()] {
            let what = format!("{key} in pieces of {piece}");
            assert_eq!(end(&below, piece, LIMIT).await, whole, "{what}");
            let (_, error) = end(&above, piece, LIMIT).await;
            let (name, place) = error.expect(&what);
            assert_eq!((name.as_str(), place.line().get()), (key, 2), "{what}");
            let after = above.rfind(&format!("\"{key}\"")).unwrap() + key.len() + 2;
            assert_eq!(place.byte_offset(), after as u64, "{what}");
        }
    }
}

/// With the context first, a graph of any size gives the statements that it
/// gives without a limit.
#[tokio::test]
async fn a_large_graph_after_its_context_is_read() {
    let nodes: Vec<_> = (0..1000)
        .map(|id| format!(r#"{{"@id":"urn:n{id}","p":[1,"x"]}}"#))
        .collect();
    let document = format!(
        r#"{{"@context":{{"@vocab":"http://example.org/"}},"@graph":[{}]}}"#,
        nodes.join(",")
    );
    let free = end(&document, document.len(), usize::MAX).await;
    assert_eq!((free.0.len(), &free.1), (2000, &None));
    for piece in [1, 7, document.len()] {
        assert_eq!(end(&document, piece, 64 * 1024).await, free);
    }
}
