//! The layout rules once more, for any JSON-LD that a person wrote.
//!
//! They are written here without a look at the crate's own layout, so that a
//! formatter by the same rules is known to change nothing in a document that
//! the writer made.

use rdf_canonical_form::InvisibleCharacters;
use serde_json::{Map, Value};

const WIDTH: usize = 120;

/// `text` in the layout.
pub fn format(text: &str) -> String {
    let value: Value = serde_json::from_str(text).unwrap();
    let mut output = String::new();
    write(&value, 0, 0, &mut output);
    output.push('\n');
    output
}

/// Write `value` in a line that has `column` characters and is indented by
/// `indent`.
fn write(value: &Value, column: usize, indent: usize, output: &mut String) {
    if let Some(line) = flat(value)
        && (column + line.chars().count() < WIDTH || is_single(value))
    {
        output.push_str(&line);
        return;
    }
    let inner = indent + 2;
    let margin = " ".repeat(inner);
    let (open, close, lines): (_, _, Vec<(String, &Value)>) = match value {
        Value::Array(items) => {
            let items = items.iter().map(|item| (String::new(), item));
            ('[', ']', items.collect())
        }
        Value::Object(members) => {
            let members = sorted(members).into_iter();
            let members = members.map(|(name, value)| (format!("{}: ", quoted(name)), value));
            ('{', '}', members.collect())
        }
        _ => unreachable!("a plain value is on one line"),
    };
    output.push(open);
    for (at, (name, value)) in lines.into_iter().enumerate() {
        output.push_str(if at == 0 { "\n" } else { ",\n" });
        output.push_str(&margin);
        output.push_str(&name);
        write(value, inner + name.chars().count(), inner, output);
    }
    output.push('\n');
    output.push_str(&" ".repeat(indent));
    output.push(close);
}

fn is_plain(value: &Value) -> bool {
    !value.is_array() && !value.is_object()
}

/// Nothing in it can go on a line of its own.
fn is_single(value: &Value) -> bool {
    match value {
        Value::Array(items) => items.is_empty(),
        Value::Object(members) => members.is_empty(),
        _ => true,
    }
}

/// `value` on one line, if it may be.
fn flat(value: &Value) -> Option<String> {
    match value {
        Value::Array(items) => {
            let items: Option<Vec<_>> = items
                .iter()
                .map(|item| is_plain(item).then(|| visible(&item.to_string())))
                .collect();
            Some(format!("[{}]", items?.join(", ")))
        }
        Value::Object(members) if members.is_empty() => Some("{}".to_owned()),
        Value::Object(members) => {
            let members: Option<Vec<_>> = sorted(members)
                .into_iter()
                .map(|(name, value)| {
                    if !name.starts_with('@') || value.is_object() {
                        return None;
                    }
                    Some(format!("{}: {}", quoted(name), flat(value)?))
                })
                .collect();
            Some(format!("{{ {} }}", members?.join(", ")))
        }
        plain => Some(visible(&plain.to_string())),
    }
}

fn quoted(name: &str) -> String {
    visible(&Value::from(name).to_string())
}

/// JSON text with codes for the characters that nobody sees. The codes of
/// serde_json have small letters.
fn visible(json: &str) -> String {
    let mut text = String::new();
    let mut characters = json.chars();
    while let Some(character) = characters.next() {
        if character == '\\' {
            text.push(character);
            let escape = characters.next().unwrap();
            text.push(escape);
            if escape == 'u' {
                text.extend(
                    characters
                        .by_ref()
                        .take(4)
                        .map(|it| it.to_ascii_uppercase()),
                );
            }
        } else if InvisibleCharacters::contains(character) {
            text += &format!("\\u{:04X}", u32::from(character));
        } else {
            text.push(character);
        }
    }
    text
}

/// The members with the leading keywords first and `@graph` last.
fn sorted(members: &Map<String, Value>) -> Vec<(&String, &Value)> {
    let rank = |name: &str| match name {
        "@context" => 0,
        "@id" => 1,
        "@value" => 2,
        "@type" => 3,
        "@included" => 5,
        "@graph" => 6,
        _ => 4,
    };
    let mut members: Vec<_> = members.iter().collect();
    members.sort_by(|(left, _), (right, _)| (rank(left), left).cmp(&(rank(right), right)));
    members
}
