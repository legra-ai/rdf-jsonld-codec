//! Readers that stop before the end of a deep document.

use rdf_jsonld_codec::{DecodeError, JsonLdReader, ReadLimits};
use tokio::io::{AsyncWriteExt, duplex};

use crate::harness::{nest, on_small_stack, options};

const MOST: usize = ReadLimits::MAX_DEPTH;

/// Values of every kind that nest to the deepest level.
fn document() -> String {
    let nodes = nest(MOST - 3, r#"{"urn:p":"#, r#"{"@id":"urn:o"}"#, "}");
    let lists = nest((MOST - 3) / 2, r#"{"@list":["#, "1", "]}");
    let json = nest(MOST - 4, "[", "1", "]");
    format!(
        r#"[{{"@id":"urn:s","urn:a":{nodes},"urn:b":{lists},"urn:c":{{"@type":"@json","@value":{json}}}}}]"#
    )
}

#[test]
fn a_reader_dropped_after_some_statements() {
    for statements in [0, 1, 100, MOST + 100] {
        on_small_stack(move || async move {
            let document = document();
            let mut reader = JsonLdReader::new(document.as_bytes(), options()).unwrap();
            for _ in 0..statements {
                assert!(reader.next_quad().await.unwrap().is_some());
            }
        });
    }
}

#[test]
fn buffers_of_a_half_read_document() {
    on_small_stack(|| async {
        let document = document();
        let mut reader = JsonLdReader::new(document.as_bytes(), options()).unwrap();
        for _ in 0..100 {
            assert!(reader.next_quad().await.unwrap().is_some());
        }
        let buffers = reader.into_buffers();
        let next = &br#"{"@id":"urn:s","urn:p":1}"#[..];
        let mut reader = JsonLdReader::with_buffers(next, options(), buffers).unwrap();
        assert!(reader.next_quad().await.unwrap().is_some());
        assert!(reader.next_quad().await.unwrap().is_none());
    });
}

/// The input stops where whole deep values and open ones are in memory.
#[test]
fn a_read_cancelled_half_way() {
    for reuse in [false, true] {
        on_small_stack(move || async move {
            let document = document();
            let text = &document.as_bytes()[..document.len() - MOST / 2];
            let (mut source, input) = duplex(document.len());
            source.write_all(text).await.unwrap();
            let mut reader = JsonLdReader::new(input, options()).unwrap();
            tokio::select! {
                biased;
                read = reader.next_quad() => panic!("{read:?}"),
                () = std::future::ready(()) => {}
            }
            assert!(matches!(
                reader.next_quad().await,
                Err(DecodeError::Interrupted)
            ));
            if reuse {
                drop(reader.into_buffers());
            }
        });
    }
}
