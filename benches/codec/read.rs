//! JSON-LD to RDF (toRdf): every reader turns the same bytes into quads.

use iri_rfc3987::Iri;
use json_ld::{
    JsonLdDocument, JsonLdProcessor, NoJsonLdLoader,
    json_syntax::{JsonParse, JsonValue},
    rdf_syntax::generator::BlankIdGenerator,
};
use rdf_jsonld_codec::{InputForm, JsonLdReader, ReadOptions};
use sophia_api::source::QuadSource;
use tokio::runtime::Runtime;

use crate::corpus::Workload;

/// The bench's base scope for relative IRIs and blank nodes.
pub fn scope() -> Iri<String> {
    Iri::parse_owned("urn:bench".to_owned()).expect("valid scope IRI")
}

/// The quads read by the native asynchronous reader.
pub fn native(runtime: &Runtime, workload: &Workload) -> usize {
    runtime.block_on(async {
        let mut options = ReadOptions::new(scope());
        options.form = workload.form;
        let mut reader = JsonLdReader::new(workload.bytes.as_slice(), options).unwrap();
        let mut quads = 0;
        while reader.next_quad().await.unwrap().is_some() {
            quads += 1;
        }
        quads
    })
}

/// The quads read by oxjsonld's tokio reader, in its streaming profile when
/// the input has the streaming form.
pub fn oxjsonld(runtime: &Runtime, workload: &Workload) -> usize {
    runtime.block_on(async {
        let mut parser = oxjsonld::JsonLdParser::new();
        if workload.form == InputForm::Streaming {
            parser = parser.with_profile(oxjsonld::JsonLdProfile::Streaming);
        }
        let mut parser = parser.for_tokio_async_reader(workload.bytes.as_slice());
        let mut quads = 0;
        while let Some(quad) = parser.next().await {
            quad.unwrap();
            quads += 1;
        }
        quads
    })
}

/// The quads produced by json-ld: parse the JSON, expand, then serialize to RDF.
pub fn json_ld(workload: &Workload) -> usize {
    let (value, _) = JsonValue::parse_slice(&workload.bytes).unwrap();
    let document = JsonLdDocument::new(None, None, value);
    let generator = BlankIdGenerator::new_with_prefix("b".to_owned());
    document.to_rdf(NoJsonLdLoader, generator).unwrap().len()
}

/// The quads produced by sophia_jsonld's asynchronous string parser.
pub fn sophia(runtime: &Runtime, workload: &Workload) -> usize {
    runtime.block_on(async {
        let parser = sophia_jsonld::JsonLdParser::new();
        let mut quads = 0;
        parser
            .async_parse_str(workload.text())
            .await
            .for_each_quad(|_| quads += 1)
            .unwrap();
        quads
    })
}
