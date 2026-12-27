//! Named graphs in a document.

use rdf_structural_model::Subject;

use super::{Container, DocumentError, DocumentWriter, Token};

impl DocumentWriter {
    /// Begin the named graph `name`: the subjects that follow are in it. A
    /// blank node has the label to write, as in the name of a
    /// [`GraphBlock`](rdf_canonical_form::GraphBlock).
    ///
    /// Write the subjects of the default graph first, and end every graph
    /// before the next one: graphs do not nest.
    ///
    /// # Errors
    ///
    /// [`DocumentError::SchemeIsPrefix`].
    pub fn begin_graph(&mut self, name: &Subject) -> Result<(), DocumentError> {
        let id = match name {
            Subject::Iri(iri) => self.terms.iri(iri)?,
            Subject::BlankNode(node) => format!("_:{}", node.label()),
            Subject::Extension(never) => match *never {},
        };
        self.has_content = true;
        self.is_graph_empty = true;
        self.put(Token::Start(Container::Object))?;
        self.put(Token::key("@id"))?;
        self.put(Token::string(&id))?;
        self.put(Token::key("@graph"))?;
        self.put(Token::Start(Container::Array))
    }

    /// End the graph `name`.
    ///
    /// # Errors
    ///
    /// [`DocumentError::EmptyGraph`] if it has no subjects. A reader of
    /// JSON-LD makes nothing of a graph without statements.
    pub fn end_graph(&mut self, name: &Subject) -> Result<(), DocumentError> {
        if std::mem::take(&mut self.is_graph_empty) {
            return Err(DocumentError::EmptyGraph {
                graph: match name {
                    Subject::Iri(iri) => format!("<{iri}>"),
                    Subject::BlankNode(node) => format!("_:{}", node.label()),
                    Subject::Extension(never) => match *never {},
                },
            });
        }
        self.put(Token::End)?;
        self.put(Token::End)
    }
}
