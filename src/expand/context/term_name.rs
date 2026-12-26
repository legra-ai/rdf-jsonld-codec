//! [`TermName`] — a shared name that compares fast.

use std::cmp::Ordering;
use std::sync::Arc;

/// The name of a term, with its first bytes beside the pointer to it. These
/// mostly decide a comparison, which then reads nothing else.
#[derive(Debug, Clone)]
pub(super) struct TermName {
    head: u64,
    text: Arc<str>,
}

/// A name to look for.
#[derive(Clone, Copy)]
pub(super) struct Sought<'a> {
    head: u64,
    text: &'a str,
}

impl<'a> Sought<'a> {
    pub(super) fn new(text: &'a str) -> Self {
        let bytes = text.as_bytes();
        let head = match bytes.first_chunk() {
            Some(head) => u64::from_be_bytes(*head),
            None => {
                let text = bytes
                    .iter()
                    .fold(0, |head, &byte| head << 8 | u64::from(byte));
                // Zeros fill it up, as nothing comes before the end of a text.
                text.unbounded_shl(8 * (8 - bytes.len() as u32))
            }
        };
        Self { head, text }
    }
}

impl TermName {
    pub(super) fn new(text: &str) -> Self {
        Self {
            head: Sought::new(text).head,
            text: text.into(),
        }
    }

    pub(super) fn as_str(&self) -> &str {
        &self.text
    }

    pub(super) fn sought(&self) -> Sought<'_> {
        Sought {
            head: self.head,
            text: &self.text,
        }
    }

    /// How this name compares with `other`, by code point.
    pub(super) fn cmp(&self, other: Sought<'_>) -> Ordering {
        let heads = self.head.cmp(&other.head);
        heads.then_with(|| (*self.text).cmp(other.text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_compare_as_their_text() {
        let names = [
            "",
            "\0",
            "a",
            "a\0",
            "a\0b",
            "ab",
            "abcdefg",
            "abcdefg\0",
            "abcdefgh",
            "abcdefgh1",
            "abcdefgh2",
            "abcdefgi",
            "b",
            "é",
            "\u{10ffff}",
        ];
        for left in names {
            for right in names {
                let order = TermName::new(left).cmp(Sought::new(right));
                assert_eq!(order, left.cmp(right), "{left:?} {right:?}");
            }
        }
    }
}
