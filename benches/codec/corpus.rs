//! The generated JSON-LD inputs shared by every subject.

use rdf_jsonld_codec::InputForm;

/// One generated input shape.
pub struct Workload {
    /// The operation name the workload's reader rows are grouped under.
    pub operation: &'static str,
    pub bytes: Vec<u8>,
    pub form: InputForm,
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
    /// One top-level context and a `@graph` of nodes: the streaming form.
    pub fn graph(count: usize) -> Self {
        let members: Vec<String> = (0..count).map(person).collect();
        Self {
            operation: "read-graph",
            bytes: format!(
                r#"{{"@context":{CONTEXT},"@graph":[{}]}}"#,
                members.join(",")
            )
            .into_bytes(),
            form: InputForm::Streaming,
        }
    }

    /// An array of nodes, each with its own embedded context.
    pub fn array(count: usize) -> Self {
        let members: Vec<String> = (0..count)
            .map(|index| {
                let body = person(index);
                format!(r#"{{"@context":{CONTEXT},{}"#, &body[1..])
            })
            .collect();
        Self {
            operation: "read-array",
            bytes: format!("[{}]", members.join(",")).into_bytes(),
            form: InputForm::General,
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
