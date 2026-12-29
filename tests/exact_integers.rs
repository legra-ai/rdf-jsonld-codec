//! Integers that a double cannot hold, rounded or with their digits.

use rdf_jsonld_codec::{
    DataLoss, DecodeError, IntegerForm, JsonLdReader, JsonLiteralForm, LossKind, ReadOptions,
};
use rdf_structural_model::Term;

mod common;

use common::writing::iri;

const XSD: &str = "http://www.w3.org/2001/XMLSchema#";

fn options(integers: IntegerForm) -> ReadOptions {
    ReadOptions {
        integers,
        ..ReadOptions::new(iri("urn:read"))
    }
}

/// The lexical form and datatype of each value of `ex:p`.
async fn literals(value: &str, options: ReadOptions) -> Result<Vec<(String, String)>, DecodeError> {
    let text = format!(r#"{{"@id":"urn:s","urn:p":{value}}}"#);
    let mut reader = JsonLdReader::new(text.as_bytes(), options).unwrap();
    let mut found = Vec::new();
    while let Some(quad) = reader.next_quad().await? {
        if let Term::Literal(literal) = quad.triple().object() {
            let datatype = literal.metadata().datatype().as_str();
            found.push((literal.lexical().to_owned(), datatype.to_owned()));
        }
    }
    Ok(found)
}

async fn literal(value: &str, options: ReadOptions) -> (String, String) {
    let mut found = literals(value, options).await.expect(value);
    assert_eq!(found.len(), 1, "{value}");
    let (lexical, datatype) = found.remove(0);
    let datatype = datatype.replace(XSD, "").replace("urn:", "");
    (lexical, datatype)
}

#[tokio::test]
async fn digits_are_kept_only_on_request() {
    let long = "123456789".repeat(40);
    for (value, rounded, digits) in [
        ("9007199254740993", "9007199254740992", "9007199254740993"),
        (
            "-9007199254740993",
            "-9007199254740992",
            "-9007199254740993",
        ),
        ("9007199254740991", "9007199254740991", "9007199254740991"),
        (
            "123456789012345678901",
            "123456789012345683968",
            "123456789012345678901",
        ),
    ] {
        let form = literal(value, options(IntegerForm::Double)).await;
        assert_eq!(form, (rounded.to_owned(), "integer".to_owned()));
        assert_eq!(form, literal(value, ReadOptions::new(iri("urn:r"))).await);
        let form = literal(value, options(IntegerForm::Digits)).await;
        assert_eq!(form, (digits.to_owned(), "integer".to_owned()));
    }
    for value in ["1000000000000000000000", long.as_str()] {
        let (_, datatype) = literal(value, options(IntegerForm::Double)).await;
        assert_eq!(datatype, "double");
        let form = literal(value, options(IntegerForm::Digits)).await;
        assert_eq!(form, (value.to_owned(), "integer".to_owned()));
    }
}

#[tokio::test]
async fn other_numbers_stay_as_they_are() {
    for value in [
        "1",
        "-0",
        "1.5",
        "1e30",
        "1.0E20",
        "12345678901234567890.5",
        "1e400",
    ] {
        let kept = literal(value, options(IntegerForm::Digits)).await;
        assert_eq!(kept, literal(value, options(IntegerForm::Double)).await);
    }
}

#[tokio::test]
async fn a_number_beyond_every_double_is_infinite() {
    for (value, lexical) in [("1e400", "INF"), ("-1e400", "-INF")] {
        let form = literal(value, options(IntegerForm::Double)).await;
        assert_eq!(form, (lexical.to_owned(), "double".to_owned()));
    }
}

#[tokio::test]
async fn a_type_of_the_document_goes_with_the_digits() {
    let typed = |datatype: &str| format!(r#"{{"@value":9007199254740993,"@type":"{datatype}"}}"#);
    let form = literal(&typed("urn:t"), options(IntegerForm::Digits)).await;
    assert_eq!(form, ("9007199254740993".to_owned(), "t".to_owned()));
    let double = typed(&format!("{XSD}double"));
    let form = literal(&double, options(IntegerForm::Digits)).await;
    assert_eq!(form, literal(&double, options(IntegerForm::Double)).await);
    assert_eq!(form.0, "9.007199254740992E15");
}

#[tokio::test]
async fn kept_digits_are_no_loss_and_rounded_ones_are() {
    let double = format!(r#"{{"@value":9007199254740993,"@type":"{XSD}double"}}"#);
    let json = r#"{"@value":[{"a":9007199254740993}],"@type":"@json"}"#;
    let refusing = |json_literals| ReadOptions {
        data_loss: DataLoss::Refuse,
        json_literals,
        ..options(IntegerForm::Digits)
    };
    for value in ["[9007199254740993,{\"@list\":[-9007199254740993]}]", json] {
        let found = literals(value, refusing(JsonLiteralForm::Engine)).await;
        let found = found.expect(value);
        assert!(found.iter().all(|(lexical, _)| lexical.contains("740993")));
    }
    for (value, form) in [
        (double.as_str(), JsonLiteralForm::Engine),
        (json, JsonLiteralForm::Jcs),
    ] {
        match literals(value, refusing(form)).await {
            Err(DecodeError::DataLoss(lost)) => {
                assert_eq!(lost.kind(), LossKind::RoundedInteger);
                assert_eq!(lost.text(), "9007199254740993");
            }
            other => panic!("{value}: {other:?}"),
        }
    }
}

/// The digits are kept, but this type and this form have no room for them.
#[tokio::test]
async fn digits_that_are_rounded_later_are_told() {
    let double = format!(r#"{{"@value":9007199254740993,"@type":"{XSD}double"}}"#);
    let json = r#"{"@value":[9007199254740993],"@type":"@json"}"#;
    for (value, form, told) in [
        (double.as_str(), JsonLiteralForm::Engine, 1),
        (json, JsonLiteralForm::Jcs, 1),
        (json, JsonLiteralForm::Engine, 0),
        ("9007199254740993", JsonLiteralForm::Engine, 0),
    ] {
        let options = ReadOptions {
            json_literals: form,
            ..options(IntegerForm::Digits)
        };
        let document = format!(r#"{{"urn:p":{value}}}"#);
        let mut reader = JsonLdReader::new(document.as_bytes(), options).unwrap();
        while reader.next_quad().await.unwrap().is_some() {}
        let losses: Vec<_> = std::iter::from_fn(|| reader.next_loss()).collect();
        assert_eq!(losses.len(), told, "{value}");
        for lost in losses {
            assert_eq!(lost.kind(), LossKind::RoundedInteger);
            assert_eq!(lost.text(), "9007199254740993");
        }
    }
}

#[tokio::test]
async fn canonical_json_rounds_as_rfc_8785_says() {
    let options = ReadOptions {
        json_literals: JsonLiteralForm::Jcs,
        ..options(IntegerForm::Digits)
    };
    let json = r#"{"@value":9007199254740993,"@type":"@json"}"#;
    assert_eq!(literal(json, options).await.0, "9007199254740992");
}

/// Digits arrive in one piece however the input is cut, and count against
/// the limit of a value.
#[tokio::test]
async fn digits_across_reads_are_whole_and_bounded() {
    let digits = "7".repeat(300);
    let text = format!(r#"{{"@id":"urn:s","urn:p":{digits}}}"#);
    let source = in_small_reads(&text);
    let mut reader = JsonLdReader::new(source, options(IntegerForm::Digits)).unwrap();
    let quad = reader.next_quad().await.unwrap().unwrap();
    let Term::Literal(literal) = quad.triple().object() else {
        panic!("a literal");
    };
    assert_eq!(literal.lexical(), digits);

    let mut options = options(IntegerForm::Digits);
    options.limits = options
        .limits
        .with_max_value_bytes(std::num::NonZeroUsize::new(100).unwrap());
    assert!(literals(&digits, options).await.is_err());
}

/// `text` in reads of seven bytes.
fn in_small_reads(text: &str) -> impl tokio::io::AsyncRead + Unpin + '_ {
    struct Chunks<'a>(&'a [u8]);
    impl tokio::io::AsyncRead for Chunks<'_> {
        fn poll_read(
            mut self: std::pin::Pin<&mut Self>,
            _: &mut std::task::Context<'_>,
            buffer: &mut tokio::io::ReadBuf<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            let count = self.0.len().min(7).min(buffer.remaining());
            let (now, later) = self.0.split_at(count);
            buffer.put_slice(now);
            self.0 = later;
            std::task::Poll::Ready(Ok(()))
        }
    }
    Chunks(text.as_bytes())
}
