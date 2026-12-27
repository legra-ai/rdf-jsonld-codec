//! Which definitions are ignored, and how that is told.

use rdf_jsonld_codec::{
    DataLoss, DecodeError, ExpandContext, JsonLdErrorCode, JsonLdReader, LossKind, ReadOptions,
    ReaderBuffers,
};

use crate::reading::{INVALID, Reading, options};

#[tokio::test]
async fn a_term_without_a_valid_iri_is_ignored() {
    for definition in INVALID {
        let document = format!(
            r#"{{"@context":{{"t":{definition},"p":"urn:p"}},"@id":"urn:s","t":"v","p":"w"}}"#
        );
        let reading = Reading::of(&document, options()).await;
        assert_eq!(reading.predicates(), ["urn:p"], "{document}");
        assert_eq!(reading.ignored(&document), ["t"], "{document}");
        // The use is a loss as well.
        assert_eq!(reading.losses.len(), 2, "{:?}", reading.losses);
        assert_eq!(reading.losses[1].kind(), LossKind::UnmappedMember);
        assert!(reading.losses[1].position().is_some());

        let refuse = ReadOptions {
            data_loss: DataLoss::Refuse,
            ..options()
        };
        let reading = Reading::of(&document, refuse).await;
        let Err(DecodeError::DataLoss(lost)) = &reading.result else {
            panic!("{document}: {:?}", reading.result);
        };
        assert_eq!((lost.kind(), lost.text()), (LossKind::InvalidTerm, "t"));

        // Without the option, the error of the specification.
        for data_loss in [DataLoss::Allow, DataLoss::Refuse] {
            let strict = ReadOptions {
                data_loss,
                ignore_invalid_terms: false,
                ..options()
            };
            let reading = Reading::of(&document, strict).await;
            assert!(reading.code().is_some(), "{document}");
            assert!(reading.losses.is_empty());
        }
    }
}

#[tokio::test]
async fn other_mistakes_stay_errors() {
    for (context, code) in [
        (r#"{"t":1}"#, JsonLdErrorCode::InvalidTermDefinition),
        (r#"{"t":{"@id":1}}"#, JsonLdErrorCode::InvalidIriMapping),
        (
            r#"{"i":"@id","t":{"@reverse":"i"}}"#,
            JsonLdErrorCode::InvalidIriMapping,
        ),
        // Such a term has an IRI, but means something else.
        (
            r#"{"@vocab":"urn:v:","t":{"@id":"urn:t","@type":"x y"}}"#,
            JsonLdErrorCode::InvalidTypeMapping,
        ),
        (
            r#"{"t":{"@id":"urn:t","@type":"date"}}"#,
            JsonLdErrorCode::InvalidTypeMapping,
        ),
        (
            r#"{"t":{"@id":"x","@type":"date"}}"#,
            JsonLdErrorCode::InvalidTypeMapping,
        ),
        (
            r#"{"t":{"@id":"urn:t","@container":"@index","@index":"x"}}"#,
            JsonLdErrorCode::InvalidTermDefinition,
        ),
        (
            r#"{"@vocab":"urn:v:","t":{"@reverse":"http://e.org/a b"}}"#,
            JsonLdErrorCode::InvalidIriMapping,
        ),
        // These build on an ignored term.
        (
            r#"{"u":"x","t":{"@id":"urn:t","@type":"u"}}"#,
            JsonLdErrorCode::InvalidTypeMapping,
        ),
        // The rest of the definition of an ignored term.
        (
            r#"{"t":{"@id":"x","@container":"y"}}"#,
            JsonLdErrorCode::InvalidContainerMapping,
        ),
        (
            r#"{"t":{"@id":"urn:t","@type":1}}"#,
            JsonLdErrorCode::InvalidTypeMapping,
        ),
        (
            r#"{"t":{"@id":"urn:t","@type":"_:b"}}"#,
            JsonLdErrorCode::InvalidTypeMapping,
        ),
        (
            r#"{"t":{"@id":"urn:t","@container":"x"}}"#,
            JsonLdErrorCode::InvalidContainerMapping,
        ),
        (
            r#"{"t":"u:a","u":"t:b"}"#,
            JsonLdErrorCode::CyclicIriMapping,
        ),
        (r#"{"@id":"x"}"#, JsonLdErrorCode::KeywordRedefinition),
        (r#"{"@base":"x"}"#, JsonLdErrorCode::InvalidBaseIri),
        // Null does not undo the protection.
        (
            r#"[{"@protected":true,"t":"urn:t"},{"t":"x"}]"#,
            JsonLdErrorCode::ProtectedTermRedefinition,
        ),
    ] {
        let document = format!(r#"{{"@context":{context},"@id":"urn:s","t":1}}"#);
        let reading = Reading::of(&document, options()).await;
        assert_eq!(reading.code(), Some(code), "{document}");
    }
}

/// Every definition is told where it is, once, however often its context
/// applies or repeats, and also to a reader with the buffers of another one.
#[tokio::test]
async fn each_definition_is_told_once() {
    let item = r#"{"@context":{"t":"x","p":{"@id":"urn:p","@context":{"u":"y"}}},
        "p":[{"u":1},{"u":2}],"q":{"p":{"u":3}}}"#;
    let document = format!("[{item},{item},{item}]");
    let mut buffers = ReaderBuffers::new();
    for _ in 0..2 {
        let mut reader =
            JsonLdReader::with_buffers(document.as_bytes(), options(), buffers).unwrap();
        while reader.next_quad().await.unwrap().is_some() {}
        let mut places: Vec<u64> = std::iter::from_fn(|| reader.next_loss())
            .filter(|lost| lost.kind() == LossKind::InvalidTerm)
            .map(|lost| lost.position().unwrap().byte_offset())
            .collect();
        assert_eq!(places.len(), 6);
        places.dedup();
        assert_eq!(places.len(), 6);
        buffers = reader.into_buffers();
    }
}

#[tokio::test]
async fn a_context_from_the_caller_can_have_one() {
    let options = ReadOptions {
        expand_context: Some(ExpandContext::Json(r#"{"t":"x","p":"urn:p"}"#.to_owned())),
        ..options()
    };
    let reading = Reading::of(r#"{"@id":"urn:s","p":1,"t":2}"#, options).await;
    assert_eq!(reading.predicates(), ["urn:p"]);
    assert_eq!(reading.losses[0].kind(), LossKind::InvalidTerm);
    // It is not in the document.
    assert_eq!(reading.losses[0].position(), None);
}
