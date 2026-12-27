//! Named graphs beside the default graph.

use std::num::NonZeroUsize;
use std::sync::Arc;

use rdf_canonical_form::{OrderingLimits, OrderingStage};
use rdf_jsonld_codec::{
    DocumentError, DocumentPrefixes, DocumentWriter, IriSchemes, JsonLdReader, ReadOptions,
};
use rdf_structural_model::{BlankNodeId, GraphName, Quad, Subject, Term, Triple};
use sort_governor::{SorterConfig, SorterHandle, StaticPressure};

use super::formatter;
use super::support::{Document, iri};

/// A default graph and named graphs.
struct Dataset {
    quads: Vec<Quad>,
    /// Graphs that may have no statements.
    graphs: Vec<GraphName>,
    prefixes: Vec<(String, String)>,
}

impl Dataset {
    async fn read(source: &str) -> Self {
        let options = ReadOptions::new(iri("urn:document"));
        let mut reader = JsonLdReader::new(source.as_bytes(), options).unwrap();
        let mut quads = Vec::new();
        while let Some(quad) = reader.next_quad().await.unwrap() {
            quads.push(quad);
        }
        let prefixes = reader
            .prefixes()
            .map(|(label, namespace)| (label.to_owned(), namespace.to_owned()))
            .collect();
        Self {
            quads,
            graphs: Vec::new(),
            prefixes,
        }
    }

    /// Each quad as four statements about a node, so that nothing is lost.
    fn reified(&self) -> Document {
        let mut document = Document {
            prefixes: self.prefixes.clone(),
            ..Document::default()
        };
        for (at, quad) in self.quads.iter().enumerate() {
            let (triple, graph) = quad.clone().into_parts();
            let (subject, predicate, object) = triple.into_parts();
            let graph = match graph {
                GraphName::Default => Term::Iri(iri("urn:test:default")),
                GraphName::Iri(name) => Term::Iri(name),
                GraphName::BlankNode(node) => Term::BlankNode(node),
                GraphName::Extension(never) => match never {},
            };
            let subject = match subject {
                Subject::Iri(iri) => Term::Iri(iri),
                Subject::BlankNode(node) => Term::BlankNode(node),
                Subject::Extension(never) => match never {},
            };
            let quad = BlankNodeId::try_new(iri("urn:test"), format!("quad{at}")).unwrap();
            for (property, value) in [
                ("urn:test:graph", graph),
                ("urn:test:subject", subject),
                ("urn:test:property", Term::Iri(predicate)),
                ("urn:test:object", object),
            ] {
                let quad = Subject::BlankNode(quad.clone());
                document
                    .triples
                    .push(Triple::new(quad, iri(property), value));
            }
        }
        document
    }

    async fn write(&self) -> Result<String, DocumentError> {
        let mut plain = Document {
            prefixes: self.prefixes.clone(),
            ..Document::default()
        };
        let mut schemes = IriSchemes::default();
        let sorter = SorterHandle::spawn(
            SorterConfig::default(),
            32,
            Arc::new(StaticPressure::new(64 * 1024 * 1024, 0)),
            std::env::temp_dir(),
        );
        let depth = NonZeroUsize::new(100).unwrap();
        let limits = OrderingLimits::default().with_depth(depth);
        let mut stage = OrderingStage::open_dataset(sorter, limits).await.unwrap();
        for quad in &self.quads {
            schemes.observe(quad.triple());
            if let GraphName::Iri(name) = quad.graph() {
                schemes.observe_graph(&Subject::Iri(name.clone()));
            }
            plain.triples.push(quad.triple().clone());
            stage.insert_quad(quad.clone()).await.unwrap();
        }
        for graph in &self.graphs {
            stage.declare_graph(graph.clone()).await.unwrap();
        }
        let declared = plain.used_prefixes();
        let prefixes = DocumentPrefixes::new(&declared).with_schemes(&schemes);
        let mut writer = DocumentWriter::new(&prefixes);
        let mut graph = stage.finish().await.unwrap();
        let mut body = String::new();
        while let Some(tree) = graph.next_subject().await.unwrap() {
            writer.subject(&tree)?;
        }
        while let Some(block) = graph.next_graph().await.unwrap() {
            writer.begin_graph(block.name())?;
            while let Some(tree) = graph.next_subject().await.unwrap() {
                writer.subject(&tree)?;
                body += &writer.take();
            }
            writer.end_graph(block.name())?;
        }
        body += &writer.take();
        Ok([writer.header(), body, writer.footer().to_owned()].concat())
    }
}

const SHOP: &str = r#"{
  "@context": {"ex": "http://example.com/shop#", "geo": "http://geo.example/"},
  "@graph": [
    {"@id": "ex:week-7", "@graph": [
      {"@id": "ex:order-7", "@type": "ex:Order", "ex:item": {"ex:quantity": 2}},
      {"@id": "ex:ada", "ex:knows": {"@id": "_:x"}}
    ]},
    {"@id": "ex:week-7", "ex:seen": {"@id": "_:x"}},
    {"@id": "_:g", "@graph": {"@id": "geo:x", "ex:list": {"@list": [1, {"@id": "_:g"}]}}}
  ]
}"#;

#[tokio::test]
async fn a_named_graph_is_a_node_with_a_graph() {
    let mut text = Dataset::read(SHOP).await.write().await.unwrap();
    // The labels come from the order, not from the writer.
    for new in ["_:b1", "_:b2"] {
        let start = text.find("_:c").unwrap();
        let end = start + text[start..].find('"').unwrap();
        text = text.replace(&text[start..end].to_owned(), new);
    }
    assert_eq!(
        text,
        r#"{
  "@context": {
    "ex": "http://example.com/shop#",
    "geo": "http://geo.example/"
  },
  "@graph": [
    {
      "@id": "ex:week-7",
      "ex:seen": { "@id": "_:b1" }
    },
    {
      "@id": "ex:week-7",
      "@graph": [
        {
          "@id": "ex:ada",
          "ex:knows": { "@id": "_:b1" }
        },
        {
          "@id": "ex:order-7",
          "@type": "ex:Order",
          "ex:item": {
            "ex:quantity": 2
          }
        }
      ]
    },
    {
      "@id": "_:b2",
      "@graph": [
        {
          "@id": "geo:x",
          "ex:list": {
            "@list": [
              1,
              { "@id": "_:b2" }
            ]
          }
        }
      ]
    }
  ]
}
"#
    );
}

#[tokio::test]
async fn a_dataset_reads_back() {
    for source in [
        SHOP,
        // Only a named graph, and one with the scheme of a prefix.
        r#"{"@id":"urn:g","@graph":{"@id":"urn:a","urn:p":1}}"#,
        r#"{"@context":{"geo":"http://geo.example/","urn":"http://u.example/"},
            "@graph":[{"@id":"geo:/52.1,4.9","@graph":{"@id":"http://geo.example/x","http://u.example/p":1}}]}"#,
        // The same statement in all graphs.
        r#"[{"@id":"urn:a","urn:p":1},{"@id":"urn:a","@graph":{"@id":"urn:a","urn:p":1}},
            {"@id":"_:a","@graph":{"@id":"urn:a","urn:p":1}}]"#,
        "[]",
    ] {
        let dataset = Dataset::read(source).await;
        let text = dataset.write().await.unwrap();
        let again = Dataset::read(&text).await;
        let fingerprint = again.reified().fingerprint();
        assert_eq!(fingerprint, dataset.reified().fingerprint(), "{text}");
        assert_eq!(again.write().await.unwrap(), text);
        assert_eq!(formatter::format(&text), text);
    }
}

#[tokio::test]
async fn an_empty_graph_is_refused() {
    let mut dataset = Dataset::read(SHOP).await;
    dataset.graphs.push(GraphName::Iri(iri("urn:empty")));
    let graph = "<urn:empty>".to_owned();
    let error = dataset.write().await.unwrap_err();
    assert_eq!(error, DocumentError::EmptyGraph { graph });
}

/// `uses` knows the labels that were declared, not those in the text.
#[tokio::test]
async fn a_writer_tells_which_prefixes_it_uses() {
    let mut document =
        Document::read(r#"{"@id":"http://a.example/x","http://p.example/p":{"@id":"geo:1"}}"#)
            .await;
    document.declare("", "http://a.example/");
    document.declare("geo", "http://p.example/");
    document.declare("other", "http://o.example/");
    let mut prefixes = DocumentPrefixes::new(&document.used_prefixes());
    document.triples.iter().for_each(|it| prefixes.observe(it));
    let mut writer = DocumentWriter::new(&prefixes);
    assert!(!writer.uses(""));
    for tree in document.trees().await {
        writer.subject(&tree).unwrap();
    }
    let used = ["", "geo", "other", "ns", "geo1"].map(|label| writer.uses(label));
    assert_eq!(used, [true, true, false, false, false]);
}
