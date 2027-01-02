//! Values that are written out as an object say the same as those that are not.

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{DataLoss, JsonLdReader, ReadOptions};

const CONTEXT: &str = r#"{"@vocab":"http://example.org/",
    "list":{"@container":"@list"},"set":{"@container":"@set"},
    "index":{"@container":"@index"},"ids":{"@container":"@id"},
    "types":{"@container":"@type"},
    "property":{"@container":"@index","@index":"http://example.org/i"},
    "graph":{"@container":"@graph"},"graphs":{"@container":["@graph","@index"]},
    "back":{"@reverse":"http://example.org/b"}}"#;

/// Members with `VALUE` where a value is, and how many statements these give, if any.
const MEMBERS: &[(&str, Option<usize>)] = &[
    (r#""p":VALUE"#, Some(1)),
    (r#""p":[VALUE,{"q":VALUE},[VALUE]]"#, Some(4)),
    (r#""p":{"@set":[VALUE,VALUE]}"#, Some(2)),
    (r#""set":VALUE"#, Some(1)),
    (r#""list":[VALUE,[VALUE,VALUE],{"q":VALUE}]"#, Some(12)),
    (r#""p":{"@list":[VALUE]}"#, Some(3)),
    (r#""index":{"a":VALUE,"@none":[VALUE,VALUE]}"#, Some(3)),
    (r#""ids":{"urn:a":VALUE}"#, Some(1)),
    (r#""property":{"a":VALUE}"#, None),
    (r#""property":{"@none":VALUE}"#, Some(1)),
    (r#""graph":VALUE,"p":{"q":VALUE}"#, Some(3)),
    (
        r#""graphs":{"a":[VALUE,{"q":VALUE}]},"p":{"q":VALUE}"#,
        Some(5),
    ),
    (r#""back":VALUE"#, None),
    (r#""@reverse":{"q":VALUE}"#, None),
    (r#""@included":VALUE"#, None),
    (r#""p":{"@triple":{"@id":"urn:a","q":VALUE}}"#, Some(1)),
];

/// The statements of a node with `members`, and what was lost of it.
type Said = (Vec<String>, Vec<String>);

/// What a node with `members` says, or its error.
async fn read(members: &str) -> Result<Said, String> {
    let document = format!(r#"{{"@context":{CONTEXT},"@id":"urn:s",{members}}}"#);
    let mut options = ReadOptions::new(Iri::parse("urn:scope").unwrap().into());
    options.data_loss = DataLoss::Allow;
    options.triple_terms = true;
    let mut reader = JsonLdReader::new(document.as_bytes(), options).unwrap();
    let mut found = Vec::new();
    while let Some(quad) = reader.next_quad().await.map_err(|e| e.to_string())? {
        found.push(format!("{quad:?} {:?}", reader.node_ordinal()));
    }
    let lost = std::iter::from_fn(|| reader.next_loss());
    let lost = lost.map(|lost| lost.to_string()).collect();
    Ok((found, lost))
}

#[tokio::test]
async fn a_value_says_the_same_as_its_object() {
    for value in [
        r#""x""#,
        r#""""#,
        "1",
        "1.5",
        "1e21",
        "true",
        "12345678901234567890",
    ] {
        for &(members, count) in MEMBERS {
            let plain = read(&members.replace("VALUE", value)).await;
            let object = format!(r#"{{"@value":{value}}}"#);
            let written = read(&members.replace("VALUE", &object)).await;
            assert_eq!(plain, written, "{members} with {value}");
            assert_eq!(plain.ok().map(|(found, _)| found.len()), count, "{members}");
        }
    }
}

/// A string in a map by type is a reference, so this takes other values. The type
/// does not become their datatype.
#[tokio::test]
async fn a_value_in_a_type_map_says_the_same_as_its_object() {
    for value in ["1", "1.5", "true"] {
        for (members, count) in [
            (r#""types":{"T":VALUE}"#, 1),
            (r#""types":{"T":[VALUE,{"q":VALUE}]}"#, 4),
        ] {
            let plain = read(&members.replace("VALUE", value)).await;
            let object = format!(r#"{{"@value":{value}}}"#);
            let written = read(&members.replace("VALUE", &object)).await;
            assert_eq!(plain, written, "{members} with {value}");
            let (found, _) = plain.unwrap();
            assert_eq!(found.len(), count, "{members}");
            assert!(!found[0].contains("example.org/T"), "{found:?}");
        }
    }
}
