//! Typed resource bounds and streaming behaviour of the native reader.

use std::num::NonZeroUsize;
use std::time::Duration;

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{
    DecodeError, ExpandContext, InputForm, JsonLdReader, JsonSyntaxError, RdfDirection, ReadLimits,
    ReadOptions, ResourceLimit,
};
use rdf_structural_model::{GeneralizedTerm, Term};
use tokio::io::{AsyncWriteExt, duplex};
use tokio::time::timeout;

fn options() -> ReadOptions {
    ReadOptions::new(Iri::parse_owned("urn:limits".to_owned()).unwrap())
}

fn size(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}

async fn first_error(input: &[u8], options: ReadOptions) -> DecodeError {
    let mut reader = JsonLdReader::new(input, options).unwrap();
    loop {
        match reader.next_quad().await {
            Ok(Some(_)) => {}
            Ok(None) => panic!("expected a failure"),
            Err(error) => return error,
        }
    }
}

#[test]
fn the_reader_is_send() {
    fn send<T: Send>() {}
    send::<JsonLdReader<&[u8]>>();
}

#[tokio::test]
async fn nesting_deeper_than_the_depth_limit_fails() {
    let mut settings = options();
    settings.limits = ReadLimits::default().with_max_depth(size(4));
    let input = br#"{"urn:p":{"urn:p":{"urn:p":{"urn:p":{"@id":"urn:o"}}}}}"#;
    assert!(matches!(
        first_error(input, settings).await,
        DecodeError::Json(JsonSyntaxError::DepthLimit { limit: 4 })
    ));
}

#[tokio::test]
async fn a_string_longer_than_the_value_limit_fails() {
    let mut settings = options();
    settings.limits = ReadLimits::default().with_max_value_bytes(size(8));
    let input = br#"{"urn:p":"a string of more than eight bytes"}"#;
    assert!(matches!(
        first_error(input, settings).await,
        DecodeError::Json(JsonSyntaxError::ValueLimit { limit: 8 })
    ));
}

#[tokio::test]
async fn an_item_larger_than_the_item_limit_fails() {
    let mut settings = options();
    settings.limits = ReadLimits::default().with_max_item_bytes(size(128));
    let input = br#"[{"urn:p":"small"},{"urn:p":["a","b","c","d","e","f","g"]}]"#;
    let mut reader = JsonLdReader::new(&input[..], settings).unwrap();
    assert!(reader.next_quad().await.unwrap().is_some());
    assert!(matches!(
        reader.next_quad().await,
        Err(DecodeError::ResourceLimit(ResourceLimit::ItemBytes {
            limit: 128
        }))
    ));
}

#[tokio::test]
async fn more_labelled_blank_nodes_than_the_table_limit_fail() {
    let mut settings = options();
    settings.limits = ReadLimits::default().with_max_blank_nodes(size(2));
    let input = br#"[{"@id":"_:a","urn:p":{"@id":"_:b"}},{"@id":"_:c","urn:p":"x"}]"#;
    assert!(matches!(
        first_error(input, settings).await,
        DecodeError::ResourceLimit(ResourceLimit::BlankNodes { limit: 2 })
    ));
}

#[tokio::test]
async fn a_context_with_too_many_terms_fails() {
    let mut settings = options();
    settings.limits = ReadLimits::default().with_max_context_terms(size(2));
    let input = br#"{"@context":{"a":"urn:a","b":"urn:b","c":"urn:c"},"a":"x"}"#;
    assert!(matches!(
        first_error(input, settings).await,
        DecodeError::ResourceLimit(ResourceLimit::ContextTerms { limit: 2 })
    ));
}

#[tokio::test]
async fn a_streamed_top_level_graph_emits_before_input_ends() {
    let (mut source, input) = duplex(256);
    source
        .write_all(br#"{"@context":{"p":"urn:p"},"@graph":[{"@id":"urn:s","p":"v"},"#)
        .await
        .unwrap();
    let mut settings = options();
    settings.form = InputForm::Streaming;
    let mut reader = JsonLdReader::new(input, settings).unwrap();
    let quad = timeout(Duration::from_secs(1), reader.next_quad())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(quad.triple().predicate().as_str(), "urn:p");
    source
        .write_all(br#"{"@id":"urn:t","p":"w"}],"@id":"urn:g"}"#)
        .await
        .unwrap();
    source.shutdown().await.unwrap();
    assert!(reader.next_quad().await.unwrap().is_some());
    assert!(matches!(
        reader.next_quad().await,
        Err(DecodeError::StreamingOrder { key }) if key == "@id"
    ));
}

#[tokio::test]
async fn an_inline_expand_context_initializes_the_active_context() {
    let mut settings = options();
    settings.expand_context = Some(ExpandContext::Json(r#"{"@context":{"p":"urn:p"}}"#.into()));
    let mut reader = JsonLdReader::new(&br#"{"@id":"urn:s","p":"v"}"#[..], settings).unwrap();
    let quad = reader.next_quad().await.unwrap().unwrap();
    assert_eq!(quad.triple().predicate().as_str(), "urn:p");
}

#[tokio::test]
async fn compound_literal_direction_produces_a_value_node() {
    let mut settings = options();
    settings.rdf_direction = Some(RdfDirection::CompoundLiteral);
    let input = br#"{"@id":"urn:s","urn:p":{"@value":"x","@language":"en","@direction":"rtl"}}"#;
    let mut reader = JsonLdReader::new(&input[..], settings).unwrap();
    let mut predicates = Vec::new();
    while let Some(quad) = reader.next_quad().await.unwrap() {
        predicates.push(quad.triple().predicate().as_str().to_owned());
        if quad.triple().predicate().as_str() == "urn:p" {
            assert!(matches!(quad.triple().object(), Term::BlankNode(_)));
        }
    }
    predicates.sort();
    let rdf = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
    assert_eq!(
        predicates,
        [
            format!("{rdf}direction"),
            format!("{rdf}language"),
            format!("{rdf}value"),
            "urn:p".to_owned()
        ]
    );
}

#[tokio::test]
async fn generalized_statements_need_the_generalized_api() {
    let input = br#"{"@id":"urn:s","_:p":"v"}"#;
    let mut reader = JsonLdReader::new(&input[..], options()).unwrap();
    assert!(reader.next_quad().await.unwrap().is_none());

    let mut settings = options();
    settings.produce_generalized_rdf = true;
    let mut reader = JsonLdReader::new(&input[..], settings.clone()).unwrap();
    assert!(matches!(
        reader.next_quad().await,
        Err(DecodeError::UnsupportedTerm)
    ));
    let mut reader = JsonLdReader::new(&input[..], settings).unwrap();
    let quad = reader.next_generalized_quad().await.unwrap().unwrap();
    assert!(matches!(
        quad.triple().predicate(),
        GeneralizedTerm::BlankNode(_)
    ));
}

const LARGE: usize = 200;

fn large_graph(before: &str, after: &str) -> String {
    let members: Vec<String> = (0..LARGE)
        .map(|index| format!(r#"{{"p":"{index}","@id":"urn:s:{index}"}}"#))
        .collect();
    format!(r#"{{{before}"@graph":[{}]{after}}}"#, members.join(","))
}

async fn count(input: &str, options: ReadOptions) -> Result<usize, DecodeError> {
    let mut reader = JsonLdReader::new(input.as_bytes(), options).unwrap();
    let mut quads = 0;
    while reader.next_quad().await?.is_some() {
        quads += 1;
    }
    Ok(quads)
}

const VOCAB: &str = r#""@context":{"@vocab":"urn:"},"#;

#[tokio::test]
async fn a_general_graph_larger_than_an_item_streams() {
    for limit in [256, 1024, 4096] {
        let mut settings = options();
        settings.limits = ReadLimits::default().with_max_item_bytes(size(limit));
        let quads = count(&large_graph(VOCAB, ""), settings).await.unwrap();
        assert_eq!(quads, LARGE, "limit {limit}");
    }
}

#[tokio::test]
async fn a_general_graph_streams_with_the_quads_of_a_whole_one() {
    let input = large_graph(VOCAB, "");
    let mut small = options();
    small.limits = ReadLimits::default().with_max_item_bytes(size(512));
    let mut whole = JsonLdReader::new(input.as_bytes(), options()).unwrap();
    let mut streamed = JsonLdReader::new(input.as_bytes(), small).unwrap();
    loop {
        let expected = whole.next_quad().await.unwrap();
        assert_eq!(streamed.next_quad().await.unwrap(), expected);
        assert_eq!(streamed.node_ordinal(), whole.node_ordinal());
        if expected.is_none() {
            break;
        }
    }
}

/// Up to the item limit a member after `@graph` still counts; beyond it, it
/// is an error and never ignored.
#[tokio::test]
async fn a_member_after_a_large_general_graph_fails() {
    for after in [r#","@id":"urn:g""#, r#","@context":{"p":"urn:p"}"#] {
        let input = large_graph(VOCAB, after);
        assert!(count(&input, options()).await.is_ok());
        let mut settings = options();
        settings.limits = ReadLimits::default().with_max_item_bytes(size(1024));
        assert!(matches!(
            count(&input, settings).await,
            Err(DecodeError::StreamingOrder { .. })
        ));
    }
}

#[tokio::test]
async fn a_large_named_graph_exceeds_the_item_limit() {
    let input = large_graph(r#""@id":"urn:g","#, "");
    let mut settings = options();
    settings.limits = ReadLimits::default().with_max_item_bytes(size(1024));
    assert!(matches!(
        count(&input, settings).await,
        Err(DecodeError::ResourceLimit(ResourceLimit::ItemBytes {
            limit: 1024
        }))
    ));
}
