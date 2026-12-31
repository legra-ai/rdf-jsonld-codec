//! Scanners for single scalar tokens over a byte window.

use super::error::JsonSyntaxReason;

/// Outcome of scanning a token at the start of a window.
pub(super) enum Scan<T> {
    /// The token and the number of bytes it occupies.
    Done(T, usize),
    /// The window ends inside the token.
    Incomplete,
    /// The token is malformed at the given relative offset.
    Invalid(JsonSyntaxReason, usize),
}

/// A scanned string token.
pub(super) enum StringToken {
    /// A string without escapes: its body is the `length` bytes after the
    /// opening quote, not yet checked to be UTF-8.
    Plain { length: usize },
    /// A string with escapes, decoded and checked.
    Decoded(String),
}

/// What a scanner found in a token that the window ended in. The scan of the
/// same token in a longer window goes on from there, so that each byte is
/// looked at a fixed number of times, however the input is cut.
#[derive(Default)]
pub(super) struct Partial {
    /// How much of the token needs no other look.
    pub(super) seen: usize,
    /// How many bytes of text a string has up to there, or all of it when its
    /// end was found.
    pub(super) text: usize,
    /// The text up to there, once a string has an escape.
    // bounded: by the token.
    decoded: Option<Vec<u8>>,
    /// Bytes looked at in all tokens.
    #[cfg(test)]
    pub(super) looked: usize,
}

impl Partial {
    /// The end of the run of bytes from `start` that `belongs` accepts, or
    /// `None` if it does not end in `window`.
    fn end_of_run(
        &mut self,
        window: &[u8],
        start: usize,
        belongs: impl Fn(u8) -> bool,
    ) -> Option<usize> {
        let end = window[start..].iter().position(|&byte| !belongs(byte));
        let end = end.map(|length| start + length);
        #[cfg(test)]
        {
            self.looked += end.map_or(window.len(), |end| end + 1) - start;
        }
        end
    }

    fn escape(
        &mut self,
        window: &[u8],
        index: usize,
        complete: bool,
        decoded: &mut Vec<u8>,
    ) -> Result<usize, Scan<StringToken>> {
        let next = escape(window, index, complete, decoded);
        #[cfg(test)]
        {
            self.looked += next.as_ref().map_or(window.len(), |next| *next) - index;
        }
        next
    }

    /// Go on at `seen` when there is more of the token.
    fn pause<T>(&mut self, seen: usize) -> Scan<T> {
        self.seen = seen;
        Scan::Incomplete
    }
}

/// Whether a string has `byte` as it is.
const fn is_plain(byte: u8) -> bool {
    !matches!(byte, b'"' | b'\\' | 0..=0x1f)
}

/// Scan a string token whose opening quote is `window[0]`.
pub(super) fn string(window: &[u8], complete: bool, partial: &mut Partial) -> Scan<StringToken> {
    let start = match partial.seen {
        0 => 1,
        seen => match partial.decoded.take() {
            Some(decoded) => return escaped(window, complete, partial, decoded, seen),
            None => seen,
        },
    };
    // Fast path: a string without escapes is left in place for the caller.
    let end = partial.end_of_run(window, start, is_plain);
    match end {
        Some(end) if window[end] == b'"' => {
            partial.text = end - 1;
            Scan::Done(StringToken::Plain { length: end - 1 }, end + 1)
        }
        None if !complete => {
            partial.text = window.len() - 1;
            partial.pause(window.len())
        }
        _ => {
            let end = end.unwrap_or(window.len());
            escaped(window, complete, partial, window[1..end].to_vec(), end)
        }
    }
}

/// Scan the rest of a string from `index` on, of which `decoded` is the text
/// before.
fn escaped(
    window: &[u8],
    complete: bool,
    partial: &mut Partial,
    mut decoded: Vec<u8>,
    mut index: usize,
) -> Scan<StringToken> {
    let scan = loop {
        let Some(&byte) = window.get(index) else {
            break incomplete(complete, index);
        };
        match byte {
            b'"' => {
                partial.text = decoded.len();
                // It is kept, and takes the same however the input was cut.
                decoded.shrink_to_fit();
                return match String::from_utf8(decoded) {
                    Ok(text) => Scan::Done(StringToken::Decoded(text), index + 1),
                    Err(_) => Scan::Invalid(JsonSyntaxReason::InvalidUtf8, index),
                };
            }
            b'\\' => match partial.escape(window, index, complete, &mut decoded) {
                Ok(next) => index = next,
                Err(scan) => break scan,
            },
            0..=0x1f => return Scan::Invalid(JsonSyntaxReason::ControlCharacter, index),
            _ => {
                let end = partial.end_of_run(window, index, is_plain);
                let run = &window[index..end.unwrap_or(window.len())];
                reserve(&mut decoded, run.len());
                decoded.extend_from_slice(run);
                index += run.len();
            }
        }
    };
    if matches!(scan, Scan::Incomplete) {
        partial.text = decoded.len();
        partial.decoded = Some(decoded);
        return partial.pause(index);
    }
    scan
}

/// Make room for `more` bytes. A long text grows by a quarter and not to
/// twice its size.
fn reserve(decoded: &mut Vec<u8>, more: usize) {
    const LONG: usize = 4096;
    if decoded.len() >= LONG && decoded.capacity() - decoded.len() < more {
        decoded.reserve_exact(more.max(decoded.len() / 4));
    }
}

fn incomplete<T>(complete: bool, index: usize) -> Scan<T> {
    if complete {
        Scan::Invalid(JsonSyntaxReason::UnexpectedByte, index)
    } else {
        Scan::Incomplete
    }
}

/// Decode one escape at `window[index]`, returning the next index.
fn escape(
    window: &[u8],
    index: usize,
    complete: bool,
    decoded: &mut Vec<u8>,
) -> Result<usize, Scan<StringToken>> {
    let Some(&kind) = window.get(index + 1) else {
        return Err(incomplete(complete, index));
    };
    reserve(decoded, 4);
    let simple = match kind {
        b'"' => b'"',
        b'\\' => b'\\',
        b'/' => b'/',
        b'b' => 8,
        b'f' => 12,
        b'n' => b'\n',
        b'r' => b'\r',
        b't' => b'\t',
        b'u' => return unicode(window, index, complete, decoded),
        _ => return Err(Scan::Invalid(JsonSyntaxReason::InvalidEscape, index)),
    };
    decoded.push(simple);
    Ok(index + 2)
}

fn unicode(
    window: &[u8],
    index: usize,
    complete: bool,
    decoded: &mut Vec<u8>,
) -> Result<usize, Scan<StringToken>> {
    let first = hex4(window, index + 2, complete)?;
    let (scalar, next) = match first {
        0xD800..=0xDBFF => {
            if window.len() < index + 8 {
                return Err(incomplete(complete, index));
            }
            if window[index + 6] != b'\\' || window[index + 7] != b'u' {
                return Err(Scan::Invalid(JsonSyntaxReason::UnpairedSurrogate, index));
            }
            let second = hex4(window, index + 8, complete)?;
            if !(0xDC00..=0xDFFF).contains(&second) {
                return Err(Scan::Invalid(JsonSyntaxReason::UnpairedSurrogate, index));
            }
            let scalar = 0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00);
            (scalar, index + 12)
        }
        0xDC00..=0xDFFF => return Err(Scan::Invalid(JsonSyntaxReason::UnpairedSurrogate, index)),
        _ => (first, index + 6),
    };
    let character =
        char::from_u32(scalar).ok_or(Scan::Invalid(JsonSyntaxReason::InvalidEscape, index))?;
    let mut buffer = [0; 4];
    decoded.extend_from_slice(character.encode_utf8(&mut buffer).as_bytes());
    Ok(next)
}

fn hex4(window: &[u8], start: usize, complete: bool) -> Result<u32, Scan<StringToken>> {
    let Some(digits) = window.get(start..start + 4) else {
        return Err(incomplete(complete, start));
    };
    let mut value = 0;
    for &digit in digits {
        let nibble = char::from(digit)
            .to_digit(16)
            .ok_or(Scan::Invalid(JsonSyntaxReason::InvalidEscape, start))?;
        value = value * 16 + nibble;
    }
    Ok(value)
}

/// Scan a number token at the start of `window`.
pub(super) fn number(window: &[u8], complete: bool, partial: &mut Partial) -> Scan<f64> {
    let end = partial.end_of_run(window, partial.seen, |byte| {
        matches!(byte, b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E')
    });
    if end.is_none() && !complete {
        return partial.pause(window.len());
    }
    let end = end.unwrap_or(window.len());
    let text = &window[..end];
    if !valid_number(text) {
        return Scan::Invalid(JsonSyntaxReason::InvalidNumber, 0);
    }
    // The grammar check admits only ASCII, so the text is UTF-8.
    match std::str::from_utf8(text)
        .ok()
        .and_then(|text| text.parse().ok())
    {
        Some(value) => Scan::Done(value, end),
        None => Scan::Invalid(JsonSyntaxReason::InvalidNumber, 0),
    }
}

pub(super) fn valid_number(text: &[u8]) -> bool {
    let mut index = usize::from(text.first() == Some(&b'-'));
    let digits = |from: usize| {
        text[from..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count()
    };
    let integer = digits(index);
    if integer == 0 || (integer > 1 && text[index] == b'0') {
        return false;
    }
    index += integer;
    if text.get(index) == Some(&b'.') {
        let fraction = digits(index + 1);
        if fraction == 0 {
            return false;
        }
        index += 1 + fraction;
    }
    if matches!(text.get(index), Some(b'e' | b'E')) {
        index += 1;
        if matches!(text.get(index), Some(b'+' | b'-')) {
            index += 1;
        }
        let exponent = digits(index);
        if exponent == 0 {
            return false;
        }
        index += exponent;
    }
    index == text.len()
}

/// Scan one of the literal names `true`, `false` or `null`.
pub(super) fn literal(window: &[u8], complete: bool, _: &mut Partial) -> Scan<Literal> {
    for (name, literal) in [
        (&b"true"[..], Literal::True),
        (b"false", Literal::False),
        (b"null", Literal::Null),
    ] {
        if window.first() != name.first() {
            continue;
        }
        let available = window.len().min(name.len());
        if window[..available] != name[..available] {
            return Scan::Invalid(JsonSyntaxReason::UnexpectedByte, 0);
        }
        if available < name.len() {
            return incomplete(complete, available);
        }
        return Scan::Done(literal, name.len());
    }
    Scan::Invalid(JsonSyntaxReason::UnexpectedByte, 0)
}

#[derive(Clone, Copy)]
pub(super) enum Literal {
    True,
    False,
    Null,
}
