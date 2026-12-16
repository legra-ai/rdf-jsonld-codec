//! Canonical XSD lexical forms of JSON numbers.

/// The canonical `xsd:double` form, such as `1.1E0` or `1.0E21`.
pub(crate) fn canonical_double(value: f64) -> String {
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
    format!("{value:.0}")
}

/// Whether ToRDF converts the number to `xsd:double`.
pub(crate) fn is_double(value: f64) -> bool {
    value.fract() != 0.0 || value.abs() >= 1e21
}
