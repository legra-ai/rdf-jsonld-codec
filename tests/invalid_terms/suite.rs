//! The documents of the W3C suite, each with one term that has no valid IRI.

use std::path::Path;

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{ProcessingMode, ReadOptions};
use serde_json::Value;

use crate::reading::{Reading, options};

const SUITE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/w3c/toRdf");

/// Call `visit` for each term definition in the contexts of a document.
fn definitions(value: &mut Value, in_context: bool, visit: &mut dyn FnMut(&mut Value)) {
    match value {
        Value::Array(items) => {
            for item in items {
                definitions(item, in_context, visit);
            }
        }
        Value::Object(map) => {
            for (key, value) in map {
                let is_context = key == "@context";
                if in_context && !key.starts_with('@') {
                    visit(value);
                    // Its own context.
                    definitions(value, false, visit);
                } else {
                    definitions(value, is_context, visit);
                }
            }
        }
        _ => {}
    }
}

/// `document` with the definition at `index` replaced, if there is one and it
/// can have the replacement.
fn replaced(document: &Value, index: usize, by: impl Fn(&Value) -> Option<Value>) -> Option<Value> {
    let mut document = document.clone();
    let mut count = 0;
    let mut is_done = false;
    definitions(&mut document, false, &mut |definition| {
        if count == index
            && let Some(new) = by(definition)
        {
            *definition = new;
            is_done = true;
        }
        count += 1;
    });
    is_done.then_some(document)
}

/// The option gives what the document with null gives, for each term of each
/// document. In none of them does null take an item out of a list.
#[tokio::test]
async fn every_term_of_the_suite_is_read_as_null() {
    let mut names: Vec<_> = std::fs::read_dir(Path::new(SUITE))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with("-in.jsonld"))
        .collect();
    names.sort();
    let mut same = 0;
    for name in names {
        let text = std::fs::read(Path::new(SUITE).join(&name)).unwrap();
        let Ok(document) = serde_json::from_slice::<Value>(&text) else {
            continue;
        };
        for processing_mode in [ProcessingMode::JsonLd1_1, ProcessingMode::JsonLd1_0] {
            let base = format!("https://w3c.github.io/json-ld-api/tests/toRdf/{name}");
            let options = ReadOptions {
                base: Some(Iri::parse_owned(base).unwrap()),
                processing_mode,
                ..options()
            };
            let strict = ReadOptions {
                ignore_invalid_terms: false,
                ..options.clone()
            };
            // The option changes nothing for the document itself.
            let original = Reading::of(&document.to_string(), strict).await;
            if original.result.is_err() {
                continue;
            }
            let with_option = Reading::of(&document.to_string(), options.clone()).await;
            assert_eq!(original.quads(), with_option.quads(), "{name}");
            for index in 0.. {
                let Some(null) = replaced(&document, index, |_| Some(Value::Null)) else {
                    break;
                };
                // Terms made from the null one can be ignored in turn.
                let null = Reading::of(&null.to_string(), options.clone()).await;
                let invalid = || Value::from("http://e.org/a b");
                let text = replaced(&document, index, |_| Some(invalid()));
                let map = replaced(&document, index, |definition| {
                    let mut map = definition.as_object()?.clone();
                    if map.contains_key("@reverse") {
                        return None;
                    }
                    map.insert("@id".to_owned(), invalid());
                    // Compact IRIs with a term meant for a prefix differ.
                    if let Some(prefix) = map.get_mut("@prefix") {
                        *prefix = false.into();
                    }
                    Some(map.into())
                });
                for changed in [text, map].into_iter().flatten() {
                    let changed = changed.to_string();
                    let reading = Reading::of(&changed, options.clone()).await;
                    assert_eq!(reading.code(), null.code(), "{name}: {changed}");
                    if reading.result.is_ok() {
                        assert_eq!(reading.quads(), null.quads(), "{name}: {changed}");
                        same += 1;
                    }
                }
            }
        }
    }
    assert!(same > 1_000, "only {same} documents");
}
