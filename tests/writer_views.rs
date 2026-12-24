//! Writing the caller's own text without converting it to owned terms.

use rdf_jsonld_codec::{
    BlankNodeView, DatasetItemView, EncodeError, GraphView, IriView, JsonLdWriter, LanguageView,
    LiteralView, ObjectView, QuadView, RdfDirection, SubjectView, TripleView,
};
use rdf_structural_model::{
    BaseDirection, BlankNodeId, DatasetItem, GraphName, LanguageTag, Literal, ModelError, Quad,
    Subject, Term, Triple,
};

mod common;

use common::writing::{iri, options};

const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";
const XSD_STRING: &str = "http://www.w3.org/2001/XMLSchema#string";

const fn view(text: &str) -> IriView<'_> {
    IriView::new_unchecked(text)
}

fn blank(label: &str) -> BlankNodeView<'_> {
    BlankNodeView::try_new(view("urn:private:scope"), label).unwrap()
}

fn owned_blank(label: &str) -> BlankNodeId {
    BlankNodeId::try_new(options(0).scope, label.to_owned()).unwrap()
}

fn objects() -> Vec<(ObjectView<'static>, Term)> {
    let tag = || LanguageTag::try_new("en-GB".to_owned()).unwrap();
    let language = LanguageView::parse("en-GB").unwrap();
    let typed = |text, datatype: &'static str| {
        (
            ObjectView::Literal(LiteralView::typed(text, view(datatype)).unwrap()),
            Term::Literal(Literal::typed(text, iri(datatype)).unwrap()),
        )
    };
    vec![
        (ObjectView::Iri(view("urn:o")), Term::Iri(iri("urn:o"))),
        (
            ObjectView::BlankNode(blank("b")),
            Term::BlankNode(owned_blank("b")),
        ),
        (
            ObjectView::Literal(LiteralView::string("a \"b\"\n\u{1}")),
            Term::Literal(Literal::string("a \"b\"\n\u{1}")),
        ),
        typed("x", XSD_STRING),
        typed("1", "urn:d"),
        typed(
            "{\"a\":1}",
            "http://www.w3.org/1999/02/22-rdf-syntax-ns#JSON",
        ),
        (
            ObjectView::Literal(LiteralView::language_tagged("x", language)),
            Term::Literal(Literal::language_tagged("x", tag())),
        ),
        (
            ObjectView::Literal(LiteralView::directional("x", language, BaseDirection::Rtl)),
            Term::Literal(Literal::directional("x", tag(), BaseDirection::Rtl)),
        ),
    ]
}

/// The same statements as views and as owned quads.
fn quads() -> Vec<(QuadView<'static>, Quad)> {
    let subjects = || {
        [
            (SubjectView::Iri(view("urn:s")), Subject::Iri(iri("urn:s"))),
            (
                SubjectView::BlankNode(blank("s")),
                Subject::BlankNode(owned_blank("s")),
            ),
            // The text of the label before, but another node.
            (SubjectView::Iri(view("s:")), Subject::Iri(iri("s:"))),
        ]
    };
    let graphs = [
        (GraphView::Default, GraphName::Default),
        (GraphView::Iri(view("urn:g")), GraphName::Iri(iri("urn:g"))),
        (
            GraphView::BlankNode(blank("g")),
            GraphName::BlankNode(owned_blank("g")),
        ),
    ];
    let mut quads = Vec::new();
    for (graph, graph_name) in graphs {
        for (subject, subject_term) in subjects() {
            for predicate in [RDF_TYPE, "urn:p", "urn:q", "urn:p"] {
                for (object, term) in objects() {
                    let triple = TripleView::new(subject, view(predicate), object);
                    let owned = Triple::new(subject_term.clone(), iri(predicate), term);
                    quads.push((
                        QuadView::new(triple, graph),
                        Quad::new(owned, graph_name.clone()),
                    ));
                }
            }
        }
    }
    quads
}

fn writer(max: usize, grouping: bool) -> JsonLdWriter<Vec<u8>> {
    let mut options = options(max);
    options.rdf_direction = Some(RdfDirection::DirLangString);
    let writer = JsonLdWriter::new(Vec::new(), options);
    if grouping {
        writer.grouping_subjects()
    } else {
        writer
    }
}

#[tokio::test]
async fn borrowed_statements_are_written_as_owned_ones() {
    for (max, grouping) in [(1 << 16, false), (1 << 16, true), (300, true)] {
        let (mut borrowed, mut owned) = (writer(max, grouping), writer(max, grouping));
        for (view, quad) in quads() {
            borrowed.write_quad(view).await.unwrap();
            owned.write_quad(&quad).await.unwrap();
        }
        let owned = String::from_utf8(owned.finish().await.unwrap()).unwrap();
        assert!(owned.contains(r#""_:b73""#) && owned.contains("@direction"));
        let text = |bytes| String::from_utf8(bytes).unwrap();
        assert_eq!(text(borrowed.finish().await.unwrap()), owned);
    }
}

#[tokio::test]
async fn a_graph_declaration_can_be_borrowed() {
    let (mut borrowed, mut owned) = (writer(4096, true), writer(4096, true));
    for graph in [
        (GraphView::Iri(view("urn:g")), GraphName::Iri(iri("urn:g"))),
        (GraphView::Default, GraphName::Default),
    ] {
        borrowed
            .write_dataset_item(DatasetItemView::Graph(graph.0))
            .await
            .unwrap();
        owned
            .write_dataset_item(&DatasetItem::Graph(graph.1))
            .await
            .unwrap();
    }
    assert_eq!(
        borrowed.finish().await.unwrap(),
        owned.finish().await.unwrap()
    );
}

#[tokio::test]
async fn a_node_of_another_scope_never_joins_a_group() {
    let mut writer = writer(4096, true);
    let quad = |scope| {
        let node = BlankNodeView::try_new(view(scope), "a").unwrap();
        let object = ObjectView::Iri(view("urn:o"));
        let triple = TripleView::new(SubjectView::BlankNode(node), view("urn:p"), object);
        QuadView::new(triple, GraphView::Default)
    };
    writer.write_quad(quad("urn:private:scope")).await.unwrap();
    let error = writer.write_quad(quad("urn:other")).await;
    assert!(matches!(error, Err(EncodeError::ForeignBlankScope)));
    writer.write_quad(quad("urn:private:scope")).await.unwrap();
}

#[tokio::test]
async fn text_that_was_not_validated_cannot_break_the_document() {
    let bad = view("urn:\"}],\u{1}");
    let mut writer = writer(4096, true);
    let language = LanguageView::new_unchecked("\"");
    let object = ObjectView::Literal(LiteralView::language_tagged("x", language));
    let triple = TripleView::new(SubjectView::Iri(bad), bad, object);
    writer
        .write_quad(QuadView::new(triple, GraphView::Iri(bad)))
        .await
        .unwrap();
    let text = writer.finish().await.unwrap();
    serde_json::from_slice::<serde_json::Value>(&text).unwrap();
}

#[test]
fn views_refuse_what_the_model_refuses() {
    assert!(IriView::parse("rel").is_err());
    assert!(LanguageView::parse("not a tag").is_err());
    assert_eq!(
        BlankNodeView::try_new(view("urn:x"), "").unwrap_err(),
        ModelError::EmptyBlankNode
    );
    let tagged = view("http://www.w3.org/1999/02/22-rdf-syntax-ns#langString");
    assert!(LiteralView::typed("x", tagged).is_err());
}
