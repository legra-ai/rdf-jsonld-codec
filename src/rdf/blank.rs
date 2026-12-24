//! Document-scoped blank node identifier issuance.

use std::borrow::Cow;

use iri_rfc3987::Iri;
use rdf_structural_model::{BlankNodeId, BlankNodeOrigin};

/// Issues the identifiers of one document. A label follows from the document's
/// label or from a counter, so nothing is kept per node.
#[derive(Debug)]
pub(crate) struct BlankNodes {
    scope: Iri<String>,
    counter: u64,
}

impl BlankNodes {
    pub(super) const fn new(scope: Iri<String>) -> Self {
        Self { scope, counter: 0 }
    }

    /// A new identifier not tied to any document label.
    pub(crate) fn fresh(&mut self) -> BlankNodeId {
        let label = Self::anonymous(self.counter);
        self.counter += 1;
        self.issue(label)
    }

    /// How the document introduced the node that this table labelled `label`.
    pub(crate) fn origin(label: &str) -> BlankNodeOrigin {
        if label.starts_with(Self::ANONYMOUS) {
            BlankNodeOrigin::Anonymous
        } else {
            BlankNodeOrigin::Labelled
        }
    }

    /// The first character of the label of an anonymous node. A label of the
    /// document gets `b`, or `x` when it has to be spelled in hexadecimal,
    /// so no two nodes share a label.
    const ANONYMOUS: char = 'g';

    fn issue(&self, label: String) -> BlankNodeId {
        BlankNodeId::try_new(self.scope.clone(), label)
            .expect("generated labels are valid blank node labels")
    }

    /// The initial of anonymous nodes followed by the decimal counter, in one
    /// exact allocation.
    fn anonymous(counter: u64) -> String {
        let mut digits = [0; 20];
        let mut at = digits.len();
        let mut rest = counter;
        loop {
            at -= 1;
            digits[at] = b'0' + (rest % 10) as u8;
            rest /= 10;
            if rest == 0 {
                break;
            }
        }
        let mut label = String::with_capacity(1 + digits.len() - at);
        label.push(Self::ANONYMOUS);
        label.extend(digits[at..].iter().map(|&digit| char::from(digit)));
        label
    }

    /// A label made of the document's label `_:x` alone, so that it is the
    /// same in every document that uses `_:x`, and valid in every RDF syntax.
    fn of_document(text: &str) -> String {
        let name = text.strip_prefix("_:").unwrap_or(text);
        let plain = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-');
        if name.bytes().all(plain) {
            let mut label = String::with_capacity(1 + name.len());
            label.push('b');
            label.push_str(name);
            return label;
        }
        let mut label = String::with_capacity(1 + 2 * name.len());
        label.push('x');
        for byte in name.bytes() {
            for digit in [byte >> 4, byte & 0xf] {
                label.push(char::from(b"0123456789abcdef"[usize::from(digit)]));
            }
        }
        label
    }

    /// The label `x` of the document's `_:x` that [`Self::of_document`] made
    /// `label` of, or `None` for the label of an anonymous node.
    pub(crate) fn document_label(label: &str) -> Option<Cow<'_, str>> {
        if let Some(name) = label.strip_prefix('b') {
            return Some(Cow::Borrowed(name));
        }
        let (pairs, rest) = label.strip_prefix('x')?.as_bytes().as_chunks::<2>();
        if !rest.is_empty() {
            return None;
        }
        let digit = |byte: u8| char::from(byte).to_digit(16);
        let name: Option<Vec<u8>> = pairs
            .iter()
            .map(|&[high, low]| u8::try_from(digit(high)? << 4 | digit(low)?).ok())
            .collect();
        String::from_utf8(name?).ok().map(Cow::Owned)
    }

    /// The identifier of the document label `_:x`.
    pub(crate) fn labelled(&self, label: &str) -> BlankNodeId {
        self.issue(Self::of_document(label))
    }
}
