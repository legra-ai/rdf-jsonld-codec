//! What a document looks like.

use rdf_jsonld_codec::{DocumentError, ReadLimits};

use super::support::Document;

async fn check(source: &str, expected: &str) {
    let written = Document::read(source).await.write().await;
    assert_eq!(written, expected, "{written}");
}

#[tokio::test]
async fn an_order_with_all_common_values() {
    check(
        r#"{"@context":{"ex":"http://example.com/shop#","schema":"http://schema.org/",
            "xsd":"http://www.w3.org/2001/XMLSchema#","unused":"http://unused.example/"},
          "schema:orderedItem":{"schema:orderQuantity":2,"@type":"schema:OrderItem"},
          "schema:orderDate":{"@type":"xsd:date","@value":"2026-05-01"},
          "schema:customer":{"@id":"ex:ada"},"@type":"schema:Order","@id":"ex:order-7"}"#,
        r#"{
  "@context": {
    "ex": "http://example.com/shop#",
    "schema": "http://schema.org/",
    "xsd": "http://www.w3.org/2001/XMLSchema#"
  },
  "@graph": [
    {
      "@id": "ex:order-7",
      "@type": "schema:Order",
      "schema:customer": { "@id": "ex:ada" },
      "schema:orderDate": { "@value": "2026-05-01", "@type": "xsd:date" },
      "schema:orderedItem": {
        "@type": "schema:OrderItem",
        "schema:orderQuantity": 2
      }
    }
  ]
}
"#,
    )
    .await;
}

#[tokio::test]
async fn literals() {
    check(
        r#"{"@context":{"ex":"http://e.example/","xsd":"http://www.w3.org/2001/XMLSchema#",
              "rdf":"http://www.w3.org/1999/02/22-rdf-syntax-ns#"},
            "@id":"ex:a",
            "ex:boolean":[true,{"@value":"1","@type":"xsd:boolean"}],
            "ex:date":{"@value":"2026-05-01","@type":"xsd:date"},
            "ex:direction":{"@value":"x","@language":"ar","@direction":"rtl"},
            "ex:double":1.5,
            "ex:integer":[7,-7,{"@value":"007","@type":"xsd:integer"},9007199254740991,9007199254740992],
            "ex:json":{"@type":"@json","@value":{"b":[1,"x"],"a":null}},
            "ex:language":{"@value":"x","@language":"en"},
            "ex:string":"a \"b\"\n\\ é \u0001"}"#,
        r#"{
  "@context": {
    "ex": "http://e.example/",
    "rdf": "http://www.w3.org/1999/02/22-rdf-syntax-ns#",
    "xsd": "http://www.w3.org/2001/XMLSchema#"
  },
  "@graph": [
    {
      "@id": "ex:a",
      "ex:boolean": [
        { "@value": "1", "@type": "xsd:boolean" },
        true
      ],
      "ex:date": { "@value": "2026-05-01", "@type": "xsd:date" },
      "ex:direction": { "@value": "x", "@direction": "rtl", "@language": "ar" },
      "ex:double": { "@value": "1.5E0", "@type": "xsd:double" },
      "ex:integer": [
        -7,
        { "@value": "007", "@type": "xsd:integer" },
        7,
        9007199254740991,
        { "@value": "9007199254740992", "@type": "xsd:integer" }
      ],
      "ex:json": { "@value": "{\"a\":null,\"b\":[1,\"x\"]}", "@type": "rdf:JSON" },
      "ex:language": { "@value": "x", "@language": "en" },
      "ex:string": "a \"b\"\n\\ é \u0001"
    }
  ]
}
"#,
    )
    .await;
}

#[tokio::test]
async fn nodes_and_lists() {
    check(
        r#"{"@context":{"ex":"http://e.example/"},"@graph":[
            {"@id":"ex:b","ex:p":{"@id":"_:shared"},"ex:q":{"@id":"_:shared"}},
            {"@id":"_:shared","ex:n":1},
            {"@id":"ex:a","@type":["ex:T","ex:S"],
             "ex:empty":{"@list":[]},"ex:free":{},
             "ex:list":{"@list":[1,"b",{"@list":["c"]}]},
             "ex:names":{"@list":["a","b"]},
             "ex:nested":{"@type":"ex:N","ex:p":{"@id":"ex:o"}},
             "ex:only":{"@type":"ex:N"}},
            {"@type":"ex:Nameless"}]}"#,
        r#"{
  "@context": {
    "ex": "http://e.example/"
  },
  "@graph": [
    {
      "@id": "ex:a",
      "@type": ["ex:S", "ex:T"],
      "ex:empty": { "@list": [] },
      "ex:free": {},
      "ex:list": {
        "@list": [
          1,
          "b",
          { "@list": ["c"] }
        ]
      },
      "ex:names": { "@list": ["a", "b"] },
      "ex:nested": {
        "@type": "ex:N",
        "ex:p": { "@id": "ex:o" }
      },
      "ex:only": { "@type": "ex:N" }
    },
    {
      "@id": "ex:b",
      "ex:p": { "@id": "_:cb91116ffca56c6cb" },
      "ex:q": { "@id": "_:cb91116ffca56c6cb" }
    },
    { "@type": "ex:Nameless" },
    {
      "@id": "_:cb91116ffca56c6cb",
      "ex:n": 1
    }
  ]
}
"#,
    )
    .await;
}

/// A line has 120 characters at most, with a comma that is there or not.
#[tokio::test]
async fn long_lines_break() {
    let document = |item: &str| format!(r#"{{"@id":"urn:a","urn:p":{{"@list":["{item}","b"]}}}}"#);
    // Six spaces, `"urn:p": { "@list": ["`, `", "b"] }` and a comma.
    let room = 120 - 6 - 22 - 9 - 1;
    let fits = "é".repeat(room);
    check(
        &document(&fits),
        &format!(
            "{{\n  \"@graph\": [\n    {{\n      \"@id\": \"urn:a\",\n      \
             \"urn:p\": {{ \"@list\": [\"{fits}\", \"b\"] }}\n    }}\n  ]\n}}\n"
        ),
    )
    .await;
    let longer = "é".repeat(room + 1);
    check(
        &document(&longer),
        &format!(
            "{{\n  \"@graph\": [\n    {{\n      \"@id\": \"urn:a\",\n      \"urn:p\": {{\n        \
             \"@list\": [\"{longer}\", \"b\"]\n      }}\n    }}\n  ]\n}}\n"
        ),
    )
    .await;
    let longest = "é".repeat(120);
    check(
        &document(&longest),
        &format!(
            "{{\n  \"@graph\": [\n    {{\n      \"@id\": \"urn:a\",\n      \"urn:p\": {{\n        \
             \"@list\": [\n          \"{longest}\",\n          \"b\"\n        ]\n      }}\n    }}\n  ]\n}}\n"
        ),
    )
    .await;
}

#[tokio::test]
async fn an_empty_graph() {
    check("[]", "{ \"@graph\": [] }\n").await;
}

/// `@type` has names only; other types of RDF stay a property.
#[tokio::test]
async fn a_type_without_a_name_is_a_property() {
    check(
        r#"{"@id":"urn:a","@type":"urn:T",
            "http://www.w3.org/1999/02/22-rdf-syntax-ns#type":["text",{"urn:p":1}]}"#,
        r#"{
  "@graph": [
    {
      "@id": "urn:a",
      "@type": "urn:T",
      "http://www.w3.org/1999/02/22-rdf-syntax-ns#type": [
        "text",
        {
          "urn:p": 1
        }
      ]
    }
  ]
}
"#,
    )
    .await;
}

#[tokio::test]
async fn a_triple_term_is_refused() {
    let source = r#"{"@id":"urn:a","urn:p":{"@triple":{"@id":"urn:b","urn:q":1}}}"#;
    let error = Document::read(source).await.try_write().await.unwrap_err();
    let predicate = "urn:p".to_owned();
    assert_eq!(error, DocumentError::TripleTerm { predicate });
}

/// No document is written that the reader cannot be told to accept.
#[tokio::test]
async fn nesting_is_bounded_by_what_a_reader_accepts() {
    let limit = ReadLimits::MAX_DEPTH;
    let nested = |depth: usize| {
        let (open, close) = (r#"{"urn:p":"#.repeat(depth), "}".repeat(depth));
        format!("{open}1{close}")
    };
    // The document and its graph take two levels.
    let mut deep = Document::read(&nested(limit - 2)).await;
    let written = deep.write().await;
    assert_eq!(
        Document::read(&written).await.fingerprint(),
        deep.fingerprint()
    );
    deep = Document::read(&nested(limit - 1)).await;
    assert_eq!(
        deep.try_write().await,
        Err(DocumentError::Nesting { limit })
    );
}
