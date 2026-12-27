//! [`Quoted`] — a JSON string for people.

use std::fmt::Write as _;

use rdf_canonical_form::{InvisibleCharacter, InvisibleCharacters};

use crate::json::write_escaped;

/// Writes JSON strings in which the characters of [`InvisibleCharacters`] are
/// codes such as `\u200B`, but for those with a short form in JSON.
pub(super) struct Quoted;

impl Quoted {
    /// Whether a character that starts with this byte may need an escape.
    /// Text is searched once, for all escapes together: nearly all strings
    /// are short, and a second search of each could be measured.
    const MAY_NEED_ESCAPE: [bool; 256] = Self::first_bytes();

    const fn first_bytes() -> [bool; 256] {
        let mut first = [false; 256];
        first[b'"' as usize] = true;
        first[b'\\' as usize] = true;
        // No character of the list has a longer code.
        let mut code = 0;
        while code <= 0xFFFF {
            if let Some(character) = char::from_u32(code)
                && InvisibleCharacters::contains(character)
            {
                let mut buffer = [0; 4];
                character.encode_utf8(&mut buffer);
                first[buffer[0] as usize] = true;
            }
            code += 1;
        }
        first
    }

    pub(super) fn of(value: &str) -> String {
        let mut text = String::with_capacity(value.len() + 2);
        text.push('"');
        let mut copied = 0;
        let mut position = 0;
        while let Some(offset) = value.as_bytes()[position..]
            .iter()
            .position(|byte| Self::MAY_NEED_ESCAPE[usize::from(*byte)])
        {
            let start = position + offset;
            let Some(character) = value[start..].chars().next() else {
                break;
            };
            position = start + character.len_utf8();
            if matches!(
                character,
                '"' | '\\' | '\u{8}' | '\t' | '\n' | '\u{C}' | '\r'
            ) {
                text.push_str(&value[copied..start]);
                write_escaped(&value[start..position], &mut text);
                copied = position;
            } else if let Some(invisible) = InvisibleCharacter::new(character) {
                text.push_str(&value[copied..start]);
                write!(text, "{invisible}").expect("a String takes all text");
                copied = position;
            }
        }
        text.push_str(&value[copied..]);
        text.push('"');
        text
    }
}
