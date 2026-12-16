/// One JSON token in document order.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum JsonEvent {
    StartObject,
    EndObject,
    StartArray,
    EndArray,
    Key(String),
    String(String),
    Number(f64),
    Boolean(bool),
    Null,
}
