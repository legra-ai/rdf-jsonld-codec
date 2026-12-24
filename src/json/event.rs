use super::Key;

/// One JSON token in document order.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum JsonEvent {
    StartObject,
    EndObject,
    StartArray,
    EndArray,
    Key(Key),
    String(String),
    Number(f64),
    /// The digits of an integer that is out of the range in which a double
    /// has every integer. Only a lexer that keeps integers gives it.
    Integer(Box<str>),
    Boolean(bool),
    Null,
}
