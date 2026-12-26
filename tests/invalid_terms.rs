//! Terms without a valid IRI, which a reader can ignore.

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{
    DataLoss, DecodeError, ExpandContext, JsonLdErrorCode, JsonLdReader, LossKind, LostData,
    ProcessingMode, ReadOptions, ReaderBuffers,
};
use rdf_structural_model::Quad;

fn options() -> ReadOptions {
    ReadOptions {
        ignore_invalid_terms: true,
        ..ReadOptions::new(Iri::parse_owned("urn:scope".to_owned()).unwrap())
    }
}

struct Reading {
    result: Result<Vec<Quad>, DecodeError>,
    losses: Vec<LostData>,
}

impl Reading {
    async fn of(document: &str, options: ReadOptions) -> Self {
        let mut reader = JsonLdReader::new(document.as_bytes(), options).unwrap();
        let mut quads = Vec::new();
        let result = loop {
            match reader.next_quad().await {
                Ok(Some(quad)) => quads.push(quad),
                Ok(None) => break Ok(quads),
                Err(error) => break Err(error),
            }
        };
        let losses = std::iter::from_fn(|| reader.next_loss()).collect();
        Self { result, losses }
    }

    fn quads(&self) -> &[Quad] {
        self.result.as_ref().unwrap()
    }

    fn code(&self) -> Option<JsonLdErrorCode> {
        match &self.result {
            Err(DecodeError::Syntax(error)) => Some(error.code()),
            _ => None,
        }
    }

    fn predicates(&self) -> Vec<&str> {
        let quads = self.quads().iter();
        quads
            .map(|quad| quad.triple().predicate().as_str())
            .collect()
    }

    /// The terms told as ignored, each at its name in `document`.
    fn ignored(&self, document: &str) -> Vec<&str> {
        let of_terms = |lost: &&LostData| lost.kind() == LossKind::InvalidTerm;
        let terms = self.losses.iter().filter(of_terms);
        terms
            .map(|lost| {
                let place = lost.position().unwrap().byte_offset();
                let rest = &document[usize::try_from(place).unwrap()..];
                assert!(
                    rest.starts_with(&format!(r#""{}":"#, lost.text())),
                    "{rest}"
                );
                lost.text()
            })
            .collect()
    }
}

/// Definitions of `t` that have a relative or invalid IRI.
const INVALID: [&str; 12] = [
    r#""x""#,
    r#""""#,
    r#""../x""#,
    r#""http://e.org/a b""#,
    r#""http://e.org/%zz""#,
    r#"{"@id":"x"}"#,
    r#"{"@id":"x","@type":"@id","@container":"@set"}"#,
    r#"{"@reverse":"x"}"#,
    r#"{"@type":"@id"}"#,
    r#"{"@id":"urn:t","@type":"date"}"#,
    r#"{"@id":"urn:t","@type":"http://e.org/a b"}"#,
    r#"{"@id":"urn:t","@container":"@index","@index":"x"}"#,
];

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
async fn a_use_is_that_of_an_undefined_name() {
    for (context, node, predicates) in [
        // The vocabulary applies, also over an outer definition.
        (
            r#"{"@vocab":"urn:v:","t":"http://e.org/a b"}"#,
            r#""t":1"#,
            &["urn:v:t"][..],
        ),
        (
            r#"[{"t":"urn:t","@vocab":"urn:v:"},{"t":"http://a b"}]"#,
            r#""t":1"#,
            &["urn:v:t"],
        ),
        // Terms made from it have no IRI either.
        (
            r#"{"t":"x","u":"t","w":{"@id":"t"}}"#,
            r#""t":1,"u":2,"w":3"#,
            &[],
        ),
        // As with any name before a colon that is no prefix.
        (r#"{"t":"x"}"#, r#""t:a":1"#, &["t:a"]),
        // Later contexts can define it.
        (r#"[{"t":"x"},{"t":"urn:t"}]"#, r#""t":1"#, &["urn:t"]),
        // In the context of a term.
        (
            r#"{"p":{"@id":"urn:p","@context":{"t":"x"}}}"#,
            r#""p":{"t":1}"#,
            &["urn:p"],
        ),
    ] {
        let document = format!(r#"{{"@context":{context},"@id":"urn:s",{node}}}"#);
        for processing_mode in [ProcessingMode::JsonLd1_1, ProcessingMode::JsonLd1_0] {
            if processing_mode == ProcessingMode::JsonLd1_0 && context.contains("@context") {
                continue;
            }
            let options = ReadOptions {
                processing_mode,
                ..options()
            };
            let reading = Reading::of(&document, options).await;
            assert_eq!(reading.predicates(), predicates, "{document}");
            assert!(!reading.ignored(&document).is_empty(), "{document}");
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
        // Ignoring it would undo the protection.
        (
            r#"[{"@protected":true,"t":"urn:t"},{"t":"x"}]"#,
            JsonLdErrorCode::InvalidIriMapping,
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
