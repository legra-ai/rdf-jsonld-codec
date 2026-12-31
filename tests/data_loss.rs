//! What a reader says about a document that its statements cannot express.

use std::num::NonZeroUsize;
use std::path::Path;

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{
    DataLoss, DecodeError, InputForm, JsonLdReader, JsonLdWriter, LossKind, LossKinds, LostData,
    RdfDirection, ReadLimits, ReadOptions, WriteOptions,
};
use rdf_structural_model::{BaseDirection, DocumentPosition, LiteralFacets, Quad, Term};

fn iri(text: &str) -> Iri<String> {
    Iri::parse_owned(text.to_owned()).unwrap()
}

fn options(data_loss: DataLoss) -> ReadOptions {
    ReadOptions {
        data_loss,
        ..ReadOptions::new(iri("urn:test:document"))
    }
}

async fn read(json: &str, options: ReadOptions) -> Result<Vec<Quad>, DecodeError> {
    let mut reader = JsonLdReader::new(json.as_bytes(), options).unwrap();
    let mut quads = Vec::new();
    loop {
        match reader.next_quad().await {
            Ok(Some(quad)) => quads.push(quad),
            Ok(None) => return Ok(quads),
            Err(error) => {
                assert!(reader.error_position().is_some(), "{json}: {error}");
                return Err(error);
            }
        }
    }
}

async fn lost(json: &str, options: ReadOptions) -> LostData {
    match read(json, options).await {
        Err(DecodeError::DataLoss(lost)) => lost,
        other => panic!("{json}: {other:?}"),
    }
}

/// What the reader tells that it left out of a document that it reads.
async fn left_out(json: &str, options: ReadOptions) -> Vec<LostData> {
    let mut reader = JsonLdReader::new(json.as_bytes(), options).unwrap();
    while reader.next_quad().await.expect(json).is_some() {}
    assert_eq!(reader.unreported_losses(), 0);
    std::iter::from_fn(|| reader.next_loss()).collect()
}

/// The loss, and where the reader says that it stopped.
async fn lost_at(json: &str, options: ReadOptions) -> (LostData, DocumentPosition) {
    let mut reader = JsonLdReader::new(json.as_bytes(), options).unwrap();
    loop {
        match reader.next_quad().await {
            Ok(Some(_)) => {}
            Err(DecodeError::DataLoss(lost)) => return (lost, reader.error_position().unwrap()),
            other => panic!("{json}: {other:?}"),
        }
    }
}

#[tokio::test]
async fn a_loss_is_refused_only_on_request() {
    for (json, kind, text) in [
        (
            r#"{"@id":"ex:s","ex:p":{"@triple":{"@id":"ex:a","ex:b":"c"}}}"#,
            LossKind::Keyword,
            "@triple",
        ),
        (
            r#"{"@id":"ex:s","ex:p":{"@id":"ex:o","@annotation":{"ex:q":"r"}}}"#,
            LossKind::Keyword,
            "@annotation",
        ),
        (
            r#"{"@id":"ex:s","@reifies":{"@id":"ex:o"},"ex:p":"o"}"#,
            LossKind::Keyword,
            "@reifies",
        ),
        (
            r#"{"@context":{"note":"@annotation"},"@id":"ex:s","note":{"ex:q":"r"}}"#,
            LossKind::Keyword,
            "@annotation",
        ),
        (
            r#"{"@id":"ex:s","@type":["ex:T","@unknown"]}"#,
            LossKind::Keyword,
            "@unknown",
        ),
        (
            r#"{"@id":"@unknown","ex:p":"o"}"#,
            LossKind::Keyword,
            "@unknown",
        ),
        (
            r#"{"@id":"ex:s","@default":"x","ex:p":"o"}"#,
            LossKind::Keyword,
            "@default",
        ),
        (
            r#"{"@id":"person/1","ex:p":"o"}"#,
            LossKind::RelativeIri,
            "person/1",
        ),
        (
            r#"{"@id":"ex:s","ex:p":{"@id":"other"}}"#,
            LossKind::RelativeIri,
            "other",
        ),
        (
            r#"{"@id":"ex:s","@type":"Person"}"#,
            LossKind::RelativeIri,
            "Person",
        ),
        (
            r#"{"@context":{"@vocab":"words/"},"@id":"ex:s","p":"o"}"#,
            LossKind::RelativeIri,
            "words/p",
        ),
        (
            r#"{"@id":"ex:s t","ex:p":"o"}"#,
            LossKind::InvalidIri,
            "ex:s t",
        ),
        (
            r#"{"@id":"ex:s","ex:p q":"o"}"#,
            LossKind::InvalidIri,
            "ex:p q",
        ),
        (
            r#"{"@id":"ex:s","ex:p":{"@value":"o","@language":"not a tag"}}"#,
            LossKind::InvalidLanguage,
            "not a tag",
        ),
        (
            r#"{"@id":"ex:s","ex:p":{"@value":"o","@type":"http://www.w3.org/1999/02/22-rdf-syntax-ns#langString"}}"#,
            LossKind::MissingLanguage,
            "o",
        ),
        (
            r#"{"@id":"ex:s","ex:p":{"@value":7,"@type":"http://www.w3.org/1999/02/22-rdf-syntax-ns#dirLangString"}}"#,
            LossKind::MissingLanguage,
            "7",
        ),
        (
            r#"{"@id":"ex:s","ex:p":{"@value":"o","@language":"en","@direction":"rtl"}}"#,
            LossKind::Direction,
            "rtl",
        ),
        (
            r#"{"@id":"ex:s","_:p":"o"}"#,
            LossKind::BlankPredicate,
            "_:",
        ),
        (r#"["loose"]"#, LossKind::FreeFloating, "\"loose\""),
        (r#"[{"@value":"loose"}]"#, LossKind::FreeFloating, "@value"),
        (
            r#"[{"@list":[{"@id":"ex:s","ex:p":"o"}]}]"#,
            LossKind::FreeFloating,
            "@list",
        ),
        (
            r#"{"@id":"ex:s","ex:p":9007199254740993}"#,
            LossKind::RoundedInteger,
            "9007199254740993",
        ),
        (
            r#"{"@id":"ex:s","ex:p":"a","ex:p":"b"}"#,
            LossKind::RepeatedMember,
            "ex:p",
        ),
        (
            r#"[{"@id":"ex:s","ex:q":{"ex:p":"a","ex:p":"b"}}]"#,
            LossKind::RepeatedMember,
            "ex:p",
        ),
        (
            r#"{"@id":"ex:s","unmapped":"note","ex:p":"o"}"#,
            LossKind::UnmappedMember,
            "unmapped",
        ),
        (
            r#"{"@id":"ex:g","@graph":[]}"#,
            LossKind::EmptyGraph,
            "ex:g",
        ),
    ] {
        let told = left_out(json, options(DataLoss::Allow)).await;
        let told = told
            .iter()
            .any(|lost| (lost.kind(), lost.text()) == (kind, text));
        assert_eq!(told, kind != LossKind::EmptyGraph, "{json}");
        let lost = lost(json, options(DataLoss::Refuse)).await;
        assert_eq!((lost.kind(), lost.text()), (kind, text), "{json}");
    }
}

fn all_but(kinds: impl IntoIterator<Item = LossKind>) -> DataLoss {
    DataLoss::RefuseExcept(kinds.into_iter().collect::<LossKinds>())
}

/// The value of a language-tagged string is cut like any other text.
#[tokio::test]
async fn a_long_value_without_its_language_is_cut() {
    let json = format!(
        r#"{{"@id":"ex:s","ex:p":{{"@value":"{}","@type":"http://www.w3.org/1999/02/22-rdf-syntax-ns#langString"}}}}"#,
        "é".repeat(1000)
    );
    let told = left_out(&json, options(DataLoss::Allow)).await;
    let [lost] = &told[..] else {
        panic!("{told:?}");
    };
    assert_eq!(lost.kind(), LossKind::MissingLanguage);
    assert_eq!(lost.text(), "é".repeat(128));
}

/// A program can name what it refuses instead of all that it allows.
#[tokio::test]
async fn only_the_given_kinds_can_be_refused() {
    let kinds = LossKinds::from([LossKind::MissingLanguage, LossKind::RepeatedMember]);
    let settings = || options(DataLoss::refuse_only(kinds));
    let allowed = r#"{"@id":"ex:s","unmapped":1,"ex:q":{"@id":"other"},"ex:p":{"@value":"o","@language":"e n"}}"#;
    read(allowed, settings()).await.unwrap();
    let told: Vec<_> = left_out(allowed, settings()).await;
    assert_eq!(told.len(), 3);
    for (json, kind) in [
        (
            r#"{"@id":"ex:s","ex:p":{"@value":"o","@type":"http://www.w3.org/1999/02/22-rdf-syntax-ns#langString"}}"#,
            LossKind::MissingLanguage,
        ),
        (
            r#"{"@id":"ex:s","ex:p":"a","ex:p":"b"}"#,
            LossKind::RepeatedMember,
        ),
    ] {
        assert_eq!(lost(json, settings()).await.kind(), kind, "{json}");
    }
}

/// Ordinary JSON may have members that are not data.
#[tokio::test]
async fn unmapped_members_can_be_the_only_loss_that_is_allowed() {
    let settings = || options(all_but([LossKind::UnmappedMember]));
    let json = r#"{"@context":{"name":"http://schema.org/name"},"@id":"http://e.org/a","name":"A","internalId":7}"#;
    let mut reader = JsonLdReader::new(json.as_bytes(), settings()).unwrap();
    assert!(reader.next_quad().await.unwrap().is_some());
    let left_out = reader.next_loss().unwrap();
    assert_eq!(
        (left_out.kind(), left_out.text()),
        (LossKind::UnmappedMember, "internalId")
    );
    let place = json.find("\"internalId").unwrap() as u64;
    assert_eq!(left_out.position().unwrap().byte_offset(), place);
    assert!(reader.next_quad().await.unwrap().is_none());
    assert_eq!(reader.next_loss(), None);

    // More of them than can wait do not hide a loss that is refused.
    let many: String = (0..2000)
        .map(|number| format!(r#""m{number}":1,"#))
        .collect();
    for (rest, kind) in [
        (r#""ex:p":1,"ex:p":2"#, LossKind::RepeatedMember),
        (r#""ex:p":9007199254740993"#, LossKind::RoundedInteger),
        (r#""@annotation":1"#, LossKind::Keyword),
        (
            r#""ex:p":{"@value":"v","@language":"e n"}"#,
            LossKind::InvalidLanguage,
        ),
        (r#""ex:p":{"@id":"relative"}"#, LossKind::RelativeIri),
        (r#""_:p":1"#, LossKind::BlankPredicate),
        (
            r#""ex:p":{"@value":"v","@direction":"ltr"}"#,
            LossKind::Direction,
        ),
        (r#""@graph":[]"#, LossKind::EmptyGraph),
    ] {
        let json = format!(r#"[{{"@id":"ex:s",{many}"ex:q":1}},{{"@id":"ex:s",{many}{rest}}}]"#);
        assert_eq!(lost(&json, settings()).await.kind(), kind, "{rest}");
        // Each kind is allowed on its own.
        let both = options(all_but([LossKind::UnmappedMember, kind]));
        read(&json, both).await.expect(rest);
    }
}

/// Documents of the JSON-LD test suite with members that are not data.
#[tokio::test]
async fn the_suite_reads_the_same_with_only_unmapped_members_allowed() {
    let settings = |name: &str, data_loss| ReadOptions {
        base: Some(iri(&format!(
            "https://w3c.github.io/json-ld-api/tests/{name}"
        ))),
        ..options(data_loss)
    };
    for name in [
        "c014", "c018", "e003", "e016", "e059", "e065", "pr06", "pr19",
    ] {
        let name = format!("toRdf/{name}-in.jsonld");
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/w3c")
            .join(&name);
        let json = std::fs::read_to_string(path).unwrap();
        let refused = lost(&json, settings(&name, DataLoss::Refuse)).await;
        assert_eq!(refused.kind(), LossKind::UnmappedMember, "{name}");
        let expected = read(&json, settings(&name, DataLoss::Allow)).await;
        let quads = read(&json, settings(&name, all_but([LossKind::UnmappedMember]))).await;
        assert_eq!(quads.unwrap(), expected.unwrap(), "{name}");
    }
}

/// An error of the specification, unless its loss is allowed.
#[tokio::test]
async fn an_invalid_base_can_be_allowed() {
    let json = r#"{"@context":{"@base":"http://e.org/<>/"},"@id":"ex:s","ex:p":1}"#;
    let refused = read(json, options(all_but([LossKind::UnmappedMember]))).await;
    assert!(
        matches!(refused, Err(DecodeError::Syntax(_))),
        "{refused:?}"
    );
    let allowed = read(json, options(all_but([LossKind::InvalidBase]))).await;
    assert_eq!(allowed.unwrap().len(), 1);
}

#[tokio::test]
async fn a_document_without_loss_reads_the_same() {
    for json in [
        r#"{"@context":{"@base":"http://e/","@vocab":"words#","skip":null},"@id":"s","p":"o","skip":1}"#,
        r#"{"@id":"ex:s","ex:p":[1,9007199254740992,1.5,true,null]}"#,
        r#"{"@id":"ex:s","ex:p":{"@list":[{"@list":[]},"a"]},"@reverse":{"ex:q":{"ex:r":"x"}}}"#,
        r#"[{"@id":"ex:only"},{"@id":"ex:g","@graph":[{"@id":"ex:s","ex:p":"o"}]}]"#,
        r#"{"@id":"ex:s","ex:p":{"@type":"@json","@value":{"@triple":1}}}"#,
    ] {
        let allowed = read(json, options(DataLoss::Allow)).await.unwrap();
        let refused = read(json, options(DataLoss::Refuse)).await.unwrap();
        assert_eq!(allowed, refused, "{json}");
    }
}

/// The place of a loss that names a member is where the name starts.
#[tokio::test]
async fn an_unmapped_member_is_refused_where_it_is() {
    for (json, name) in [
        ("{\n \"@id\": \"ex:s\",\n \"nmae\": \"o\"\n}", "nmae"),
        // The first of two objects maps the same name.
        (
            "[{\"@context\":{\"nm\":\"ex:n\"},\"@id\":\"ex:s\",\"nm\":\"o\"},\n{\"@id\":\"ex:t\",\"ex:p\":{\"nm\" :1}}]",
            "nm\" :1",
        ),
        (
            "{\"@graph\":[\n{\"@id\":\"ex:s\",\"ex:p\":[{\"\\u0061b\":null}]}]}",
            "\\u0061b",
        ),
        (
            "{\"@context\":{\"@vocab\":\"ex:\"},\"@id\":\"ex:s\",\"p\":{\"@context\":{\"@vocab\":null},\"q\":1}}",
            "q",
        ),
        (
            "{\"@context\":{\"data\":\"@nest\"},\"@id\":\"ex:s\",\"data\":{\"in\":1}}",
            "in",
        ),
        ("\u{feff}{\"@id\":\"ex:s\",\"mark\":1}", "mark"),
        (
            "{\"@id\":\"ex:s\",\"@reverse\":{\"back\":{\"@id\":\"ex:o\"}}}",
            "back",
        ),
    ] {
        for form in [InputForm::General, InputForm::Streaming] {
            let settings = ReadOptions {
                form,
                ..options(DataLoss::Refuse)
            };
            let start = json.find(&format!("\"{name}")).unwrap();
            let line = 1 + json[..start].matches('\n').count();
            let (lost, position) = lost_at(json, settings).await;
            assert_eq!(lost.kind(), LossKind::UnmappedMember, "{json}");
            assert_eq!(lost.position(), Some(position), "{json}");
            assert_eq!(
                (position.byte_offset(), position.line().get()),
                (start as u64, line as u64),
                "{json}"
            );
        }
    }
}

#[tokio::test]
async fn a_named_graph_without_statements_is_refused_where_it_is() {
    for (json, name, text) in [
        (
            r#"[{"@id":"ex:s","ex:p":"o"},{"@id":"ex:g","@graph":[]}]"#,
            "@graph",
            "ex:g",
        ),
        (
            r#"{"@id":"ex:g","ex:p":"o","@graph":[{"@id":"ex:s"}]}"#,
            "@graph",
            "ex:g",
        ),
        (
            r#"{"@id":"ex:g","@graph":[{"@id":"ex:s","ex:p":[]}]}"#,
            "@graph",
            "ex:g",
        ),
        (
            r#"{"@id":"ex:g","@graph":[{"@id":"_:h","@graph":{}}]}"#,
            "@graph\":[",
            "ex:g",
        ),
        (r#"[{"@graph":null}]"#, "@graph", "@graph"),
        (
            r#"{"@context":{"all":"@graph"},"@id":"ex:g","all":[]}"#,
            "all\":[",
            "ex:g",
        ),
        (
            r#"{"@context":{"in":{"@id":"ex:in","@container":"@graph"}},"@id":"ex:s","in":{}}"#,
            "in\":{}",
            "@graph",
        ),
    ] {
        let name = name.replace("\\", "");
        let start = json.rfind(&format!("\"{name}")).unwrap();
        let (lost, position) = lost_at(json, options(DataLoss::Refuse)).await;
        assert_eq!((lost.kind(), lost.text()), (LossKind::EmptyGraph, text));
        assert_eq!(position.byte_offset(), start as u64, "{json}");
        assert_eq!(lost.position(), Some(position), "{json}");
    }
}

/// The parts of a named graph can be anywhere in the document.
#[tokio::test]
async fn an_empty_part_of_a_named_graph_is_no_loss() {
    let full = |name: &str| format!(r#"{{"@id":"{name}","@graph":{{"@id":"ex:s","ex:p":"o"}}}}"#);
    let empty = |name: &str| format!(r#"{{"@id":"{name}","@graph":[]}}"#);
    for name in ["ex:g", "_:g"] {
        for parts in [
            [empty(name), full(name), empty(name)],
            [full(name), empty(name), full("ex:other")],
            [full("ex:other"), empty(name), full(name)],
        ] {
            for json in [
                format!("[{}]", parts.join(",")),
                format!(r#"{{"@graph":[{}]}}"#, parts.join(",")),
            ] {
                for form in [InputForm::General, InputForm::Streaming] {
                    let mut settings = options(DataLoss::Refuse);
                    settings.form = form;
                    let allowed = read(&json, options(DataLoss::Allow)).await.unwrap();
                    assert_eq!(read(&json, settings).await.unwrap(), allowed, "{json}");
                }
            }
        }
    }
    // A blank node is no IRI, and the first of two empty graphs is reported.
    let json = format!("[{},{},{}]", full("_:g"), empty("ex:g"), empty("ex:h"));
    let (lost, position) = lost_at(&json, options(DataLoss::Refuse)).await;
    assert_eq!((lost.kind(), lost.text()), (LossKind::EmptyGraph, "ex:g"));
    let start = full("_:g").len() + 2 + empty("ex:g").find("\"@graph").unwrap();
    assert_eq!(position.byte_offset(), start as u64);
}

/// So many empty graphs that the reader does not wait for the end.
#[tokio::test]
async fn many_empty_graphs_are_refused_early() {
    let empty: Vec<_> = (0..2000)
        .map(|number| format!(r#"{{"@id":"ex:g{number}","@graph":[]}}"#))
        .collect();
    let json = format!(
        r#"[{},{{"@id":"ex:g0","@graph":{{"ex:p":1}}}}]"#,
        empty.join(",")
    );
    let lost = lost(&json, options(DataLoss::Refuse)).await;
    assert_eq!((lost.kind(), lost.text()), (LossKind::EmptyGraph, "ex:g0"));
}

/// Places stay right when the window moves over a document that is larger.
#[tokio::test]
async fn places_do_not_depend_on_the_window() {
    let node = "{\"@id\":\"ex:s\",\n\"ex:p\":\"o\"},\n";
    let json = format!("[{}{{\"lost\":1}}]", node.repeat(400));
    for form in [InputForm::General, InputForm::Streaming] {
        let mut settings = options(DataLoss::Refuse);
        settings.form = form;
        let (lost, position) = lost_at(&json, settings).await;
        assert_eq!(lost.text(), "lost");
        assert_eq!(
            (position.byte_offset(), position.line().get()),
            (json.find("\"lost").unwrap() as u64, 801)
        );
    }
}

/// A context remembered by a reader that allows losses is not one that a
/// reader refusing them may use.
#[tokio::test]
async fn reused_buffers_do_not_hide_a_loss() {
    let json = r#"{"@context":{"note":"@annotation"},"@id":"ex:s","ex:p":"o"}"#;
    let mut reader = JsonLdReader::new(json.as_bytes(), options(DataLoss::Allow)).unwrap();
    while reader.next_quad().await.unwrap().is_some() {}
    let buffers = reader.into_buffers();
    let mut reader =
        JsonLdReader::with_buffers(json.as_bytes(), options(DataLoss::Refuse), buffers).unwrap();
    assert!(matches!(
        reader.next_quad().await,
        Err(DecodeError::DataLoss(_))
    ));
}

#[tokio::test]
async fn long_text_is_cut_off_in_the_message() {
    let json = format!(r#"{{"@id":"{}","ex:p":"o"}}"#, "é".repeat(1000));
    let lost = lost(&json, options(DataLoss::Refuse)).await;
    assert_eq!(lost.text(), "é".repeat(128));
}

#[tokio::test]
async fn a_directional_string_is_one_rdf_1_2_literal() {
    let json = r#"{"@id":"ex:s","ex:p":{"@value":"o","@language":"ar","@direction":"rtl"}}"#;
    let mut reading = options(DataLoss::Refuse);
    reading.rdf_direction = Some(RdfDirection::DirLangString);
    let quads = read(json, reading.clone()).await.unwrap();
    let [quad] = quads.as_slice() else {
        panic!("one statement: {quads:?}");
    };
    let Term::Literal(literal) = quad.triple().object() else {
        panic!("a literal");
    };
    let LiteralFacets::Directional {
        language,
        direction,
    } = literal.metadata().facets()
    else {
        panic!("a base direction");
    };
    assert_eq!(
        (literal.lexical(), language.as_str(), *direction),
        ("o", "ar", BaseDirection::Rtl)
    );

    let mut writer = JsonLdWriter::new(
        Vec::new(),
        WriteOptions {
            scope: iri("urn:test:document"),
            max_item_bytes: 1024,
            use_rdf_type: false,
            use_native_types: false,
            rdf_direction: Some(RdfDirection::DirLangString),
        },
    );
    writer.write_quad(quad).await.unwrap();
    let written = String::from_utf8(writer.finish().await.unwrap()).unwrap();
    assert_eq!(read(&written, reading.clone()).await.unwrap(), quads);

    let no_language = r#"{"@id":"ex:s","ex:p":{"@value":"o","@direction":"rtl"}}"#;
    let refused = lost(no_language, reading).await;
    assert_eq!(refused.kind(), LossKind::Direction);
}

/// A streamed document is refused where the loss is, after what precedes it.
#[tokio::test]
async fn a_large_graph_is_refused_at_the_lossy_member() {
    let node = r#"{"@id":"ex:s","ex:p":"o"},"#;
    let json = format!(
        r#"{{"@graph":[{}{{"@id":"relative","ex:p":"o"}}]}}"#,
        node.repeat(100)
    );
    let mut settings = options(DataLoss::Refuse);
    settings.form = InputForm::General;
    settings.limits = ReadLimits::default().with_max_item_bytes(NonZeroUsize::new(512).unwrap());
    let mut reader = JsonLdReader::new(json.as_bytes(), settings).unwrap();
    for _ in 0..100 {
        assert!(reader.next_quad().await.unwrap().is_some());
    }
    assert!(matches!(
        reader.next_quad().await,
        Err(DecodeError::DataLoss(lost)) if lost.kind() == LossKind::RelativeIri
    ));
}

/// The names share their text, not their places.
#[tokio::test]
async fn one_name_has_its_place_in_each_object() {
    let long = "u".repeat(500);
    for name in ["unknown", "@unknown", long.as_str()] {
        let json = format!(
            "{{\"@graph\":[\n{{\"@id\":\"urn:a\",\"{name}\":1}},\n\n{{\"@id\":\"urn:b\",\"{name}\":2}}\n]}}"
        );
        let settings = options(all_but([LossKind::UnmappedMember, LossKind::Keyword]));
        let told = left_out(&json, settings).await;
        let places: Vec<_> = told.iter().map(|lost| lost.position().unwrap()).collect();
        let expected: Vec<_> = json
            .match_indices(&format!("\"{name}\""))
            .map(|(start, _)| start as u64)
            .collect();
        let bytes: Vec<_> = places.iter().map(|place| place.byte_offset()).collect();
        let lines: Vec<_> = places.iter().map(|place| place.line().get()).collect();
        assert_eq!(bytes, expected, "{name}");
        assert_eq!(lines, [2, 4], "{name}");
    }
}
