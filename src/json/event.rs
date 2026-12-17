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
    Boolean(bool),
    Null,
}
