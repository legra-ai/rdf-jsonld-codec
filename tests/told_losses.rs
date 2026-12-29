//! What a reader tells of the document that its statements don't have.

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{DataLoss, JsonLdReader, LossKind, LossKinds, LostData, ReadOptions};
use rdf_structural_model::{Quad, Term};

fn options(data_loss: DataLoss) -> ReadOptions {
    ReadOptions {
        data_loss,
        ..ReadOptions::new(Iri::parse_owned("urn:test:document".to_owned()).unwrap())
    }
}

/// The statements of a document, and what the reader tells that it left out.
async fn read(json: &str, data_loss: DataLoss) -> (Vec<Quad>, Vec<LostData>) {
    let mut reader = JsonLdReader::new(json.as_bytes(), options(data_loss)).unwrap();
    let mut quads = Vec::new();
    while let Some(quad) = reader.next_quad().await.expect(json) {
        quads.push(quad);
    }
    assert_eq!(reader.unreported_losses(), 0);
    (quads, std::iter::from_fn(|| reader.next_loss()).collect())
}

/// Of each repeated name all values but the last are told, in objects of every
/// size, and that a nested object repeats one too.
#[tokio::test]
async fn every_value_that_a_repeated_member_hides_is_told() {
    let many: String = (0..100).map(|n| format!(r#""ex:m{n}":{n},"#)).collect();
    for others in ["", &many] {
        let json = format!(
            r#"[{{"@id":"ex:s",{others}"ex:p":"a","ex:q":{{"ex:r":1,"ex:r":2}},"ex:p":"b","ex:p":"c"}}]"#
        );
        let (quads, told) = read(&json, DataLoss::Allow).await;
        let names: Vec<_> = told.iter().map(LostData::text).collect();
        assert_eq!(names, ["ex:r", "ex:p", "ex:p"], "{json}");
        let of_p: Vec<_> = quads
            .iter()
            .filter(|quad| quad.triple().predicate().as_str() == "ex:p")
            .map(|quad| quad.triple().object())
            .collect();
        assert!(matches!(of_p[..], [Term::Literal(value)] if value.lexical() == "c"));
        // With places, each is told where it is.
        let (_, told) = read(&json, all_but_none()).await;
        let place = told[1].position().unwrap().byte_offset();
        assert_eq!(place, json.find(r#""ex:p":"a""#).unwrap() as u64);
    }
}

/// Every kind is allowed, but the reader keeps the places of the names.
fn all_but_none() -> DataLoss {
    DataLoss::RefuseExcept(LossKinds::from([
        LossKind::RepeatedMember,
        LossKind::RoundedInteger,
        LossKind::UnmappedMember,
    ]))
}

/// Each integer that a double does not equal is told, with its place, also
/// when no places of names are kept.
#[tokio::test]
async fn every_rounded_integer_is_told_where_it_is() {
    let json =
        "{\"@id\":\"ex:s\",\n\"ex:p\":[9007199254740993,\n9007199254740992,-9007199254740995]}";
    let (_, told) = read(json, DataLoss::Allow).await;
    let told: Vec<_> = told
        .iter()
        .map(|lost| (lost.text(), lost.position().unwrap().line().get()))
        .collect();
    assert_eq!(told, [("9007199254740993", 2), ("-9007199254740995", 3)]);
}

/// What was lost before an error is told, too.
#[tokio::test]
async fn a_loss_before_an_error_is_told() {
    let json =
        r#"[{"@id":"ex:s","ex:p":1,"ex:p":2},{"@id":"ex:t","ex:p":[{"ex:q":1,"ex:q":2},x]}]"#;
    let mut reader = JsonLdReader::new(json.as_bytes(), options(DataLoss::Allow)).unwrap();
    while let Ok(quad) = reader.next_quad().await {
        assert!(quad.is_some());
    }
    let told: Vec<_> = std::iter::from_fn(|| reader.next_loss()).collect();
    let names: Vec<_> = told.iter().map(LostData::text).collect();
    assert_eq!(names, ["ex:p", "ex:q"]);
}
