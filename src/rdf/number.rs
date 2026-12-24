//! Canonical XSD lexical forms of JSON numbers.

/// The canonical `xsd:double` form, such as `1.1E0` or `1.0E21`.
pub(crate) fn canonical_double(value: f64) -> String {
    if value.is_infinite() {
        return if value > 0.0 { "INF" } else { "-INF" }.into();
    }
    let text = format!("{value:E}");
    let (mantissa, exponent) = text.split_once('E').unwrap_or((&text, "0"));
    if mantissa.contains('.') {
        format!("{mantissa}E{exponent}")
    } else {
        format!("{mantissa}.0E{exponent}")
    }
}

/// The canonical `xsd:integer` form of an integral double below 1e21.
pub(crate) fn canonical_integer(value: f64) -> String {
    if value == 0.0 {
        return "0".into();
    }
    // Every integral double below 2^63 in magnitude is an exact i64.
    if value.abs() < 9.223_372_036_854_775e18 {
        return (value as i64).to_string();
    }
    format!("{value:.0}")
}

/// Whether ToRDF converts the number to `xsd:double`.
pub(crate) fn is_double(value: f64) -> bool {
    value.fract() != 0.0 || value.abs() >= 1e21
}
