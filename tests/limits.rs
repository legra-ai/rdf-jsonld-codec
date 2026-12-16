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
