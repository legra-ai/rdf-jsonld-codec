//! Whole documents in one canonical layout.

use rdf_canonical_form::{NodeId, SubjectTree, Value};
use rdf_structural_model::Subject;

mod error;
mod graphs;
mod layout;
mod names;
mod prefixes;
mod quoted;
mod schemes;
mod terms;

pub(crate) use layout::{Container, Layout, Token};
use prefixes::PrefixRenames;
use terms::TermWriter;

pub use {error::DocumentError, names::NameRole, prefixes::DocumentPrefixes, schemes::IriSchemes};

use crate::ReadLimits;

/// Writes a graph as one JSON-LD document that depends on nothing but the
/// graph and the prefixes.
///
/// ```json
/// {
///   "@context": {
///     "ex": "http://example.com/shop#"
///   },
///   "@graph": [
///     {
///       "@id": "ex:order-7",
///       "@type": "ex:Order",
///       "ex:customer": { "@id": "ex:ada" },
///       "ex:item": {
///         "ex:quantity": 2
///       }
///     }
///   ]
/// }
/// ```
///
/// Call [`Self::subject`] for each subject of an
/// [`OrderedGraph`](rdf_canonical_form::OrderedGraph) in its order. The writer
/// does no I/O. It appends to a buffer, which [`Self::take`] hands over. Take
/// it after every subject, or whenever [`Self::is_full`], and wait for your
/// sink before going on; then the buffer holds little more than one subject.
/// [`Self::footer`] ends the document.
///
/// The document starts with [`Self::header`], which is known last: its context
/// has only the prefixes that the text uses. So keep the subjects somewhere,
/// in a temporary file if there are many, until the header is written.
///
/// The subjects between [`Self::begin_graph`] and [`Self::end_graph`] are in a
/// named graph, `{ "@id": "ex:week-7", "@graph": […] }`, in the `@graph` of
/// the document.
///
/// JSON has no comments, so the writer leaves those of the graph out.
///
/// The members of a node are sorted by code point as they are written, after
/// `@id` and `@type`. An IRI is abbreviated only where iri-namespace splits it.
/// Integers and Booleans are JSON values if they read back as the same
/// literal; other numbers are typed strings. A base direction is `@direction`,
/// which [`RdfDirection::DirLangString`](crate::RdfDirection::DirLangString)
/// reads.
///
/// Characters that nobody sees, or that turn the text around them, are codes
/// such as `\u200B`, in names and IRIs as well. They are those of
/// [`InvisibleCharacters`](rdf_canonical_form::InvisibleCharacters). A reader
/// gives the characters back, so the graph is the same. Their code makes no
/// difference to the order.
///
/// After an error the document cannot be completed.
#[derive(Debug)]
pub struct DocumentWriter {
    terms: TermWriter,
    layout: Layout,
    depth: usize,
    /// Whether the `@graph` of the document has anything.
    has_content: bool,
    /// Whether a named graph is open that has no subject yet.
    is_graph_empty: bool,
    /// The labels that the document has instead of the declared ones.
    renamed: PrefixRenames,
}

/// Something that is left to write.
#[derive(Debug)]
enum Task<'t> {
    Token(Token),
    /// A value of the property with this name.
    Value(&'t str, &'t Value),
}

impl DocumentWriter {
    /// When to hand the buffer over.
    const FULL: usize = 64 * 1024;
    /// The document object and its `@graph`.
    const OUTER: usize = 2;

    /// A writer for a document that may use `prefixes`.
    #[must_use]
    pub fn new(prefixes: &DocumentPrefixes) -> Self {
        let (resolved, renamed) = prefixes.resolve();
        Self {
            terms: TermWriter::new(resolved),
            layout: Layout::inside_graph(),
            depth: Self::OUTER,
            has_content: false,
            is_graph_empty: false,
            renamed,
        }
    }

    /// Write a top-level subject with everything nested in it.
    ///
    /// # Errors
    ///
    /// Every [`DocumentError`].
    pub fn subject(&mut self, tree: &SubjectTree) -> Result<(), DocumentError> {
        self.has_content = true;
        self.is_graph_empty = false;
        // Nodes nest as deep as the input has them, so what is left to write
        // is on the heap.
        // bounded: a few per property and value of the subject.
        let mut open = Vec::new();
        self.node(tree, tree.top(), &mut open)?;
        // They are added in the order of the text, and the last is next.
        open.reverse();
        while let Some(task) = open.pop() {
            let start = open.len();
            match task {
                Task::Token(token) => self.put(token)?,
                Task::Value(predicate, value) => self.value(tree, predicate, value, &mut open)?,
            }
            open[start..].reverse();
        }
        Ok(())
    }

    /// What comes before the first subject: the context with the prefixes of
    /// all names that were written so far, if there are any, and the start of
    /// the graph.
    #[must_use]
    pub fn header(&self) -> String {
        if !self.has_content {
            return "{ \"@graph\": [".to_owned();
        }
        let mut layout = Layout::default();
        layout.put(Token::Start(Container::Object));
        layout.split();
        let mut used = self.terms.used().peekable();
        if used.peek().is_some() {
            layout.put(Token::key("@context"));
            layout.put(Token::Start(Container::Object));
            for (label, namespace) in used {
                layout.put(Token::key(label));
                layout.put(Token::string(namespace));
            }
            layout.put(Token::End);
        }
        layout.put(Token::key("@graph"));
        layout.put(Token::Start(Container::Array));
        layout.split();
        layout.take()
    }

    /// What comes after the last subject.
    #[must_use]
    pub const fn footer(&self) -> &'static str {
        if self.has_content {
            "\n  ]\n}\n"
        } else {
            "] }\n"
        }
    }

    /// Whether the text so far has names with the prefix that was declared as
    /// `label`, also if the document has another label for it.
    #[must_use]
    pub fn uses(&self, label: &str) -> bool {
        self.renamed
            .label(label)
            .is_some_and(|label| self.terms.uses(label))
    }

    /// Whether the buffer has 64 KiB or more.
    #[must_use]
    pub const fn is_full(&self) -> bool {
        self.layout.len() >= Self::FULL
    }

    /// Take what was written since the last call.
    #[must_use]
    pub fn take(&mut self) -> String {
        self.layout.take()
    }

    fn put(&mut self, token: Token) -> Result<(), DocumentError> {
        match token {
            Token::Start(_) if self.depth == ReadLimits::MAX_DEPTH => {
                return Err(DocumentError::Nesting {
                    limit: ReadLimits::MAX_DEPTH,
                });
            }
            Token::Start(_) => self.depth += 1,
            Token::End => self.depth -= 1,
            Token::Key { .. } | Token::Scalar(_) => {}
        }
        self.layout.put(token);
        Ok(())
    }

    /// Begin the object of a node; `open` gets its properties and its end.
    fn node<'t>(
        &mut self,
        tree: &'t SubjectTree,
        node: NodeId,
        open: &mut Vec<Task<'t>>,
    ) -> Result<(), DocumentError> {
        self.put(Token::Start(Container::Object))?;
        let id = match (tree.subject(node), tree.label(node)) {
            (Subject::Iri(iri), _) => Some(self.terms.iri(iri)?),
            (_, label) => label.map(|label| format!("_:{label}")),
        };
        if let Some(id) = id {
            self.put(Token::key("@id"))?;
            self.put(Token::string(&id))?;
        }
        // bounded: the properties of the node.
        let mut members = Vec::with_capacity(tree.properties(node).len());
        for property in tree.properties(node) {
            let predicate = property.predicate();
            let mut values: Vec<&Value> = property.values().iter().collect();
            if predicate.as_str() == TermWriter::RDF_TYPE {
                self.types(&values)?;
                // `@type` has no place for a literal or a nested node.
                values.retain(|value| !Self::is_type(value));
            }
            if !values.is_empty() {
                members.push((self.terms.iri(predicate)?, predicate.as_str(), values));
            }
        }
        // By code point, which is the order of the bytes of UTF-8.
        members.sort_unstable_by(|(left, ..), (right, ..)| left.cmp(right));
        for (name, predicate, values) in members {
            open.push(Task::Token(Token::key(&name)));
            let is_array = values.len() > 1;
            if is_array {
                open.push(Task::Token(Token::Start(Container::Array)));
            }
            open.extend(
                values
                    .into_iter()
                    .map(|value| Task::Value(predicate, value)),
            );
            if is_array {
                open.push(Task::Token(Token::End));
            }
        }
        open.push(Task::Token(Token::End));
        Ok(())
    }

    const fn is_type(value: &Value) -> bool {
        matches!(value, Value::Iri(_) | Value::Label(_))
    }

    /// The `@type` of a node, from the values of `rdf:type`.
    fn types(&mut self, values: &[&Value]) -> Result<(), DocumentError> {
        let mut names = Vec::new();
        for value in values {
            match value {
                Value::Iri(iri) => names.push(Token::string(&self.terms.iri(iri)?)),
                Value::Label(node) => names.push(Token::string(&format!("_:{}", node.label()))),
                Value::Literal(_) | Value::Triple(_) | Value::Node(_) => {}
            }
        }
        if names.is_empty() {
            return Ok(());
        }
        self.put(Token::key("@type"))?;
        if names.len() == 1 {
            return names.into_iter().try_for_each(|name| self.put(name));
        }
        self.put(Token::Start(Container::Array))?;
        for name in names {
            self.put(name)?;
        }
        self.put(Token::End)
    }

    fn value<'t>(
        &mut self,
        tree: &'t SubjectTree,
        predicate: &'t str,
        value: &'t Value,
        open: &mut Vec<Task<'t>>,
    ) -> Result<(), DocumentError> {
        match value {
            Value::Iri(iri) if iri.as_str() == TermWriter::RDF_NIL => {
                self.list(predicate, Vec::new(), open)
            }
            Value::Iri(iri) => {
                let id = self.terms.iri(iri)?;
                self.reference(&id)
            }
            Value::Label(node) => self.reference(&format!("_:{}", node.label())),
            Value::Literal(literal) => {
                // bounded: the few of a literal.
                let mut tokens = Vec::new();
                self.terms
                    .literal(literal, &mut |token| tokens.push(token))?;
                tokens.into_iter().try_for_each(|token| self.put(token))
            }
            Value::Triple(_) => Err(DocumentError::TripleTerm {
                predicate: predicate.to_owned(),
            }),
            Value::Node(node) => match tree.collection(*node) {
                Some(Ok(members)) => self.list(predicate, members, open),
                _ => self.node(tree, *node, open),
            },
        }
    }

    fn reference(&mut self, id: &str) -> Result<(), DocumentError> {
        self.put(Token::Start(Container::Object))?;
        self.put(Token::key("@id"))?;
        self.put(Token::string(id))?;
        self.put(Token::End)
    }

    /// Begin a `@list`; `open` gets its members and its end.
    fn list<'t>(
        &mut self,
        predicate: &'t str,
        members: Vec<&'t Value>,
        open: &mut Vec<Task<'t>>,
    ) -> Result<(), DocumentError> {
        self.put(Token::Start(Container::Object))?;
        self.put(Token::key("@list"))?;
        self.put(Token::Start(Container::Array))?;
        open.extend(
            members
                .into_iter()
                .map(|member| Task::Value(predicate, member)),
        );
        open.extend([Task::Token(Token::End), Task::Token(Token::End)]);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use iri_namespace::PrefixMap;

    use super::*;

    /// No document is written that the reader cannot be told to accept.
    #[test]
    fn nesting_is_bounded_by_what_a_reader_accepts() {
        let limit = ReadLimits::MAX_DEPTH;
        let mut writer = DocumentWriter::new(&DocumentPrefixes::new(&PrefixMap::default()));
        for _ in DocumentWriter::OUTER..limit {
            writer.put(Token::Start(Container::Array)).unwrap();
        }
        assert_eq!(
            writer.put(Token::Start(Container::Array)),
            Err(DocumentError::Nesting { limit })
        );
    }
}
