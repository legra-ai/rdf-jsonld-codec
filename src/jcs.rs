//! RFC 8785 JSON Canonicalization Scheme for RDF JSON literal lexical forms.

use std::cmp::Ordering;
use std::fmt::Write;

use crate::json::{JsonEvent, JsonLexer, LexerLimits, Step};

/// Lexical form the reader gives RDF JSON literals produced from `@json` values.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum JsonLiteralForm {
    /// The reader's default serialization. It sorts object members by
    /// UTF-8 byte order and formats numbers as ECMAScript does.
    #[default]
    Engine,
    /// Canonicalize with [RFC 8785](https://www.rfc-editor.org/rfc/rfc8785),
    /// as the JSON-LD 1.1 `useJCS` option requires.
    Jcs,
}

impl JsonLiteralForm {
    /// How often [`Self::Jcs`] has the text at the same time: as it was, in the
    /// lexer, in the values and in the result, which grows.
    pub(crate) const TEXTS: usize = 2 + 1 + 1 + 3;
    /// What an item of an array takes besides: a place in a list and two steps
    /// in another, which both grow.
    pub(crate) const ITEM_PLACES: usize =
        2 * size_of::<JcsValue>() + 3 * 2 * size_of::<Task<'static>>();
    /// The same for a member of an object, which has four steps.
    pub(crate) const MEMBER_PLACES: usize =
        2 * size_of::<(String, JcsValue)>() + 3 * 4 * size_of::<Task<'static>>();

    /// Apply this form to the lexical form of an RDF JSON literal. A lexical
    /// form that is not one JSON value, or that has a nonfinite number,
    /// stays unchanged.
    pub(crate) fn apply(self, lexical: &str) -> Option<String> {
        match self {
            Self::Engine => None,
            Self::Jcs => JcsValue::parse(lexical).map(|value| value.serialize()),
        }
    }
}

/// A parsed JSON value whose scalars already carry their canonical text.
enum JcsValue {
    Scalar(String),
    Array(Vec<JcsValue>),
    Object(Vec<(String, JcsValue)>),
}

/// An open container while building a value without recursion.
enum Frame {
    Array(Vec<JcsValue>),
    Object(Vec<(String, JcsValue)>, Option<String>),
}

/// One serialization step, so that deep nesting uses heap, not stack.
enum Task<'a> {
    Value(&'a JcsValue),
    Key(&'a str),
    Raw(&'static str),
}

impl JcsValue {
    fn parse(lexical: &str) -> Option<Self> {
        let limits = LexerLimits {
            max_value_bytes: lexical.len(),
            max_depth: usize::MAX,
        };
        let mut parser = JsonLexer::for_slice(lexical.as_bytes(), limits);
        let mut stack: Vec<Frame> = Vec::new();
        let mut root = None;
        loop {
            let event = match parser.next().ok()? {
                Step::Event(event) => event,
                Step::End | Step::NeedInput => return root,
            };
            let complete = match event {
                JsonEvent::StartArray => {
                    stack.push(Frame::Array(Vec::new()));
                    continue;
                }
                JsonEvent::StartObject => {
                    stack.push(Frame::Object(Vec::new(), None));
                    continue;
                }
                JsonEvent::Key(key) => {
                    let Some(Frame::Object(_, pending)) = stack.last_mut() else {
                        return None;
                    };
                    *pending = Some(String::from(key));
                    continue;
                }
                JsonEvent::EndArray => match stack.pop()? {
                    Frame::Array(items) => Self::Array(items),
                    Frame::Object(..) => return None,
                },
                JsonEvent::EndObject => match stack.pop()? {
                    Frame::Object(mut members, None) => {
                        members.sort_by(|(left, _), (right, _)| utf16_order(left, right));
                        Self::Object(members)
                    }
                    _ => return None,
                },
                JsonEvent::String(text) => Self::Scalar(quote(&text)),
                JsonEvent::Number(value) => Self::Scalar(number(value)?),
                // RFC 8785 has doubles only.
                JsonEvent::Integer(digits) => Self::Scalar(number(digits.parse().ok()?)?),
                JsonEvent::Boolean(true) => Self::Scalar("true".into()),
                JsonEvent::Boolean(false) => Self::Scalar("false".into()),
                JsonEvent::Null => Self::Scalar("null".into()),
            };
            match stack.last_mut() {
                None => root = Some(complete),
                Some(Frame::Array(items)) => items.push(complete),
                Some(Frame::Object(members, pending)) => members.push((pending.take()?, complete)),
            }
        }
    }

    fn serialize(&self) -> String {
        let mut output = String::new();
        let mut tasks = vec![Task::Value(self)];
        while let Some(task) = tasks.pop() {
            match task {
                Task::Raw(text) => output.push_str(text),
                Task::Key(key) => output.push_str(&quote(key)),
                Task::Value(Self::Scalar(text)) => output.push_str(text),
                Task::Value(Self::Array(items)) => {
                    output.push('[');
                    tasks.push(Task::Raw("]"));
                    for (index, item) in items.iter().enumerate().rev() {
                        tasks.push(Task::Value(item));
                        if index > 0 {
                            tasks.push(Task::Raw(","));
                        }
                    }
                }
                Task::Value(Self::Object(members)) => {
                    output.push('{');
                    tasks.push(Task::Raw("}"));
                    for (index, (key, value)) in members.iter().enumerate().rev() {
                        tasks.extend([Task::Value(value), Task::Raw(":"), Task::Key(key)]);
                        if index > 0 {
                            tasks.push(Task::Raw(","));
                        }
                    }
                }
            }
        }
        output
    }
}

/// Release nested containers from the heap, not the stack.
impl Drop for JcsValue {
    fn drop(&mut self) {
        let mut pending = Vec::new();
        self.release_children(&mut pending);
        while let Some(mut value) = pending.pop() {
            value.release_children(&mut pending);
        }
    }
}

impl JcsValue {
    fn release_children(&mut self, pending: &mut Vec<Self>) {
        match self {
            Self::Scalar(_) => {}
            Self::Array(items) => pending.append(items),
            Self::Object(members) => pending.extend(members.drain(..).map(|(_, value)| value)),
        }
    }
}

/// RFC 8785 §3.2.3 orders member names by their UTF-16 code units.
fn utf16_order(left: &str, right: &str) -> Ordering {
    left.encode_utf16().cmp(right.encode_utf16())
}

/// RFC 8785 §3.2.2.2 serializes strings as ECMAScript `JSON.stringify` does.
fn quote(text: &str) -> String {
    let mut output = String::with_capacity(text.len() + 2);
    output.push('"');
    for character in text.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\u{8}' => output.push_str("\\b"),
            '\u{c}' => output.push_str("\\f"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            control if control < ' ' => {
                write!(output, "\\u{:04x}", u32::from(control)).expect("writing to a String");
            }
            other => output.push(other),
        }
    }
    output.push('"');
    output
}

/// RFC 8785 §3.2.2.3 serializes numbers as ECMAScript does for IEEE 754 doubles.
fn number(value: f64) -> Option<String> {
    value
        .is_finite()
        .then(|| ryu_js::Buffer::new().format(value).to_owned())
}

#[cfg(test)]
mod tests;
