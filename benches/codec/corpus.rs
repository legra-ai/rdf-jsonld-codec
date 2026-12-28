//! The generated JSON-LD inputs shared by every subject.

use rdf_jsonld_codec::InputForm;

/// One generated input shape.
pub struct Workload {
    pub bytes: Vec<u8>,
    layout: Layout,
    /// The form that readers with a streaming mode are told to expect.
    pub form: InputForm,
}

/// Where the nodes of a document stand.
#[derive(Clone, Copy)]
enum Layout {
    Graph,
    Array,
}

const CONTEXT: &str = r#"{"@vocab":"http://schema.org/","xsd":"http://www.w3.org/2001/XMLSchema#",
"knows":{"@type":"@id"},"birthDate":{"@type":"xsd:date"},"tags":{"@container":"@set"},
"name":{"@language":"en"}}"#;

fn person(index: usize) -> String {
    format!(
        r#"{{"@type":"Person","@id":"http://example.org/person/{index}","name":"Person {index}","birthDate":"1990-01-{day:02}","age":{age},"knows":["http://example.org/person/{next}"],"tags":["a","b"],"address":{{"@type":"PostalAddress","streetAddress":"{index} Main Street","postalCode":"{index:05}"}}}}"#,
        day = index % 28 + 1,
        age = index % 90,
        next = index + 1,
    )
}

impl Workload {
    /// One top-level context and a `@graph` of nodes, in the streaming form.
    pub fn graph(count: usize) -> Self {
        let members: Vec<String> = (0..count).map(person).collect();
        Self {
            bytes: format!(
                r#"{{"@context":{CONTEXT},"@graph":[{}]}}"#,
                members.join(",")
            )
            .into_bytes(),
            layout: Layout::Graph,
            form: InputForm::Streaming,
        }
    }

    /// An array of nodes, each with its own embedded context, in the streaming
    /// form too.
    pub fn array(count: usize) -> Self {
        let members: Vec<String> = (0..count)
            .map(|index| {
                let body = person(index);
                format!(r#"{{"@context":{CONTEXT},{}"#, &body[1..])
            })
            .collect();
        Self {
            bytes: format!("[{}]", members.join(",")).into_bytes(),
            layout: Layout::Array,
            form: InputForm::Streaming,
        }
    }

    /// The same document, for readers told to expect `form` instead.
    pub fn in_form(self, form: InputForm) -> Self {
        Self { form, ..self }
    }

    /// The operation that the rows of the readers are grouped under. Only
    /// readers in the same mode are compared.
    pub fn operation(&self) -> &'static str {
        match (self.layout, self.form) {
            (Layout::Graph, InputForm::Streaming) => "read-graph-streaming",
            (Layout::Graph, InputForm::General) => "read-graph-general",
            (Layout::Array, InputForm::Streaming) => "read-array-streaming",
            (Layout::Array, InputForm::General) => "read-array-general",
        }
    }

    pub fn text(&self) -> &str {
        std::str::from_utf8(&self.bytes).expect("generated JSON is UTF-8")
    }
}

/// The node count: `BENCH_NODES`, else a small smoke corpus unless `--bench`.
pub fn node_count() -> usize {
    let benchmarking = std::env::args().any(|argument| argument == "--bench");
    std::env::var("BENCH_NODES")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(if benchmarking { 20_000 } else { 50 })
}
