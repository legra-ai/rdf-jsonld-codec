//! What a reader says about the indexes that no statement has.

use std::io::Cursor;
use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{
    ContextCacheLimits, ContextLimits, ContextResolver, DataLoss, DocumentLoader, DocumentRequest,
    IgnoredIndexes, InputForm, JsonLdReader, LoadRefusal, ReadOptions, RemoteDocument,
};

fn options(form: InputForm, data_loss: DataLoss) -> ReadOptions {
    let scope = Iri::parse_owned("urn:test:document".to_owned()).unwrap();
    ReadOptions {
        form,
        data_loss,
        ignored_indexes: true,
        ..ReadOptions::new(scope)
    }
}

async fn indexes(json: &str, options: ReadOptions) -> Option<IgnoredIndexes> {
    let mut reader = JsonLdReader::new(json.as_bytes(), options).unwrap();
    while reader.next_quad().await.expect(json).is_some() {}
    reader.ignored_indexes()
}

/// A document with one property `p`, whose definition has `container`.
fn map(container: &str, value: &str) -> String {
    format!(
        r#"{{"@context":{{"kind":"ex:kind","p":{{"@id":"ex:p",{container}}}}},
"@id":"ex:s","p":{value}}}"#
    )
}

const INDEX: &str = r#""@container":"@index""#;
const GRAPH: &str = r#""@container":["@graph","@index"]"#;
const PROPERTY: &str = r#""@container":"@index","@index":"kind""#;

/// Refusing losses makes no difference: an index is not data.
async fn check(json: &str, count: u64, first: Option<&str>) {
    for form in [InputForm::General, InputForm::Streaming] {
        for data_loss in [DataLoss::Allow, DataLoss::Refuse] {
            let found = indexes(json, options(form, data_loss)).await.unwrap();
            assert_eq!(found.count(), count, "{json}");
            let start = first.map(|name| json.rfind(&format!("\"{name}")).unwrap());
            let place = found.first().map(|first| {
                let line = 1 + json[..start.unwrap()].matches('\n').count();
                assert_eq!(first.line().get(), line as u64, "{json}");
                first.byte_offset()
            });
            assert_eq!(place, start.map(|start| start as u64), "{json}");
        }
    }
}

#[tokio::test]
async fn an_index_is_counted_where_it_is() {
    for (json, count, first) in [
        (map(INDEX, r#"{"one":"o","two":["o"]}"#), 2, "one"),
        // Not in the order of the names.
        (map(INDEX, r#"{"two":"o","one":["o"]}"#), 2, "two"),
        (map(INDEX, r#"{"@none":"n","one":["o"]}"#), 1, "one"),
        (map(INDEX, r#"{"one":[]}"#), 1, "one"),
        (map(INDEX, r#"{"one":{"@index":"x","ex:q":1}}"#), 2, "one"),
        (map(GRAPH, r#"{"one":{"ex:q":1}}"#), 1, "one"),
        (map(PROPERTY, r#"{"one":[],"two":{"ex:q":1}}"#), 1, "one"),
        (
            map(PROPERTY, r#"{"one":{"@index":"x"}}"#),
            1,
            "@index\":\"x",
        ),
        (
            r#"{"@context":{"at":"@index"},"@id":"ex:s","at":"x","ex:p":1}"#.to_owned(),
            1,
            "at\":\"x",
        ),
        (
            r#"[{"@id":"ex:s","ex:p":{"@list":[1],"@index":"x"}},{"ex:p":1}]"#.to_owned(),
            1,
            "@index",
        ),
    ] {
        check(&json, count, Some(first)).await;
    }
}

#[tokio::test]
async fn what_becomes_a_statement_is_not_counted() {
    for json in [
        map(PROPERTY, r#"{"one":{"@id":"ex:o"},"two":[{"ex:q":1}]}"#),
        map(PROPERTY, r#"{"@none":{"@id":"ex:o"}}"#),
        map(INDEX, r#"{"@none":["o"]}"#),
        map(INDEX, r#"["o"]"#),
        map(r#""@container":"@id""#, r#"{"ex:o":{"ex:q":1}}"#),
        map(r#""@container":"@language""#, r#"{"en":"o"}"#),
        r#"{"@id":"ex:s","ex:p":{"@type":"@json","@value":{"@index":1}}}"#.to_owned(),
    ] {
        check(&json, 0, None).await;
    }
}

#[tokio::test]
async fn they_are_counted_only_on_request() {
    let json = map(INDEX, r#"{"one":"o"}"#);
    let mut settings = options(InputForm::General, DataLoss::Allow);
    settings.ignored_indexes = false;
    assert_eq!(indexes(&json, settings).await, None);
}

/// Serves an empty context.
struct Loader;

impl DocumentLoader for Loader {
    type Body = Cursor<&'static [u8]>;

    async fn load(
        &self,
        request: &DocumentRequest,
    ) -> Result<RemoteDocument<Self::Body>, LoadRefusal> {
        let body = Cursor::new(&br#"{"@context":{}}"#[..]);
        Ok(RemoteDocument::new(request.url().clone(), body))
    }
}

/// An item is expanded again once a context that it needs is loaded.
#[tokio::test]
async fn an_index_before_a_remote_context_counts_once() {
    let size = |value| NonZeroUsize::new(value).unwrap();
    let resolver = ContextResolver::new(
        Loader,
        ContextLimits::new(size(4096), size(4)),
        ContextCacheLimits::new(size(4), size(4096)),
    );
    let json = br#"{"@id":"ex:s","ex:p":{"@value":"o","@index":"x"},
        "ex:q":{"@context":"https://e.example/c","ex:r":1}}"#;
    let settings = options(InputForm::General, DataLoss::Refuse);
    let mut reader = JsonLdReader::with_resolver(&json[..], settings, resolver).unwrap();
    while reader.next_quad().await.unwrap().is_some() {}
    assert_eq!(reader.ignored_indexes().unwrap().count(), 1);
}
