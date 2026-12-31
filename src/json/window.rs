//! [`Window`] — the part of the input that the lexer holds.

use rdf_structural_model::DocumentPosition;

use super::error::JsonSyntaxError;

/// Input is read straight into the window: the bytes before `end` are
/// input, those after it are room for the next read. The window never holds
/// more than one incomplete token, which the value limit bounds, a quarter of
/// it, and one read.
pub(super) struct Window {
    // bounded: one incomplete token (`most`), a quarter of it, and one read.
    bytes: Vec<u8>,
    end: usize,
    /// Where the next token starts.
    pub(super) position: usize,
    /// The document position of the byte at `counted` in the window. Text
    /// is counted once, when it leaves the window or a name is placed.
    front: DocumentPosition,
    /// At most `position`.
    counted: usize,
    /// The longest token that has to fit.
    most: usize,
    /// Bytes that a longer window was given from a shorter one.
    #[cfg(test)]
    pub(super) copied: usize,
    /// Bytes looked at for positions.
    #[cfg(test)]
    counting: std::sync::atomic::AtomicU64,
}

impl Window {
    /// The most text before the next token that is left uncounted, so that
    /// its position costs little however long the window is.
    const UNCOUNTED: usize = 4096;

    /// An empty window in the memory of `bytes`: those are room, not input.
    pub(super) const fn new(bytes: Vec<u8>, most: usize) -> Self {
        Self {
            bytes,
            end: 0,
            position: 0,
            front: DocumentPosition::START,
            counted: 0,
            most,
            #[cfg(test)]
            copied: 0,
            #[cfg(test)]
            counting: std::sync::atomic::AtomicU64::new(0),
        }
    }

    /// The document position of the byte at `index`, which is not before
    /// `counted`.
    pub(super) fn place(&self, index: usize) -> DocumentPosition {
        let text = &self.bytes[self.counted..index];
        #[cfg(test)]
        self.counting
            .fetch_add(text.len() as u64, std::sync::atomic::Ordering::Relaxed);
        self.front.after(text)
    }

    /// How many bytes were looked at for positions.
    #[cfg(test)]
    pub(super) fn counting_work(&self) -> u64 {
        self.counting.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(super) fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    /// Room for more input, after moving the pending incomplete token to the
    /// front of the window. The window holds `size` bytes. It grows only while
    /// one token fills it, and then in proportion to the token, so that the
    /// token is not copied for each read.
    pub(super) fn room(&mut self, size: usize) -> &mut [u8] {
        if self.position > 0 {
            self.count_to(self.position);
            self.counted = 0;
            self.bytes.copy_within(self.position..self.end, 0);
            self.end -= self.position;
            self.position = 0;
        }
        let length = if self.end == self.bytes.len() {
            let grown = self.end.saturating_add(self.end / 4).min(self.most);
            grown.max(self.end + size)
        } else {
            self.bytes.len().max(size)
        };
        if length > self.bytes.len() {
            #[cfg(test)]
            {
                self.copied += self.bytes.len();
            }
            self.bytes.reserve_exact(length - self.bytes.len());
            self.bytes.resize(length, 0);
        }
        &mut self.bytes[self.end..]
    }

    /// Record that `count` bytes were written into [`Self::room`].
    pub(super) const fn filled(&mut self, count: usize) {
        self.end += count;
    }

    /// Append `bytes`.
    pub(super) fn feed(&mut self, bytes: &[u8]) {
        let room = self.room(self.end + bytes.len());
        room[..bytes.len()].copy_from_slice(bytes);
        self.filled(bytes.len());
    }

    pub(super) fn input(&self) -> &[u8] {
        &self.bytes[..self.end]
    }

    /// The input from the next token on.
    pub(super) fn rest(&self) -> &[u8] {
        &self.bytes[self.position..self.end]
    }

    /// Where `error` is, or where the last token ended for one that does not
    /// say. It must be the last error, so its bytes are still here.
    pub(super) fn position_of(&self, error: Option<&JsonSyntaxError>) -> DocumentPosition {
        let read = match error {
            Some(JsonSyntaxError::Invalid { offset, .. }) => {
                usize::try_from(offset.saturating_sub(self.front.byte_offset()))
                    .map_or(self.end, |read| {
                        self.counted.saturating_add(read).min(self.end)
                    })
            }
            Some(JsonSyntaxError::UnexpectedEof) => self.end,
            _ => self.position,
        };
        self.place(read)
    }

    /// Count up to the next token, unless little is left to count.
    pub(super) fn count(&mut self) {
        if self.position - self.counted > Self::UNCOUNTED {
            self.count_to(self.position);
        }
    }

    /// The document position of the byte at `index`, which is not before
    /// the last one asked for.
    pub(super) fn count_to(&mut self, index: usize) -> DocumentPosition {
        self.front = self.place(index);
        self.counted = index;
        self.front
    }

    /// The byte offset in the document of the byte at `index`.
    pub(super) fn offset(&self, index: usize) -> u64 {
        self.front.byte_offset() + (index - self.counted) as u64
    }
}
