//! [`Allowance`] — how much memory a part of the reader may take.

/// A limit on memory that a document can fill with little text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Allowance {
    /// What the caller said.
    Fixed(usize),
    /// The default. A large document may need memory in proportion; a small one
    /// that becomes huge is an attack.
    Growing,
}

impl Allowance {
    /// What a document of any size may take.
    const FREE_BYTES: usize = 16 * 1024 * 1024;
    /// What each byte of the document adds to that. The definition of a term
    /// counts as 256 bytes and its text, and takes 11 bytes or more of a
    /// document.
    const BYTES_PER_BYTE: usize = 32;

    /// The limit after `read` bytes of JSON.
    pub(crate) const fn after(self, read: usize) -> usize {
        match self {
            Self::Fixed(limit) => limit,
            Self::Growing => {
                Self::FREE_BYTES.saturating_add(read.saturating_mul(Self::BYTES_PER_BYTE))
            }
        }
    }

    /// What the caller said, if anything.
    pub(crate) const fn fixed(self) -> Option<usize> {
        match self {
            Self::Fixed(limit) => Some(limit),
            Self::Growing => None,
        }
    }
}
