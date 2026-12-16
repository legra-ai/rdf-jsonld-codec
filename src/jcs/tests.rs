use super::JsonLiteralForm;

fn jcs(lexical: &str) -> Option<String> {
    JsonLiteralForm::Jcs.apply(lexical)
}

#[test]
fn orders_member_names_by_utf16_code_units() {
    // U+FB01 sorts after U+1F600 in UTF-16 but before it in UTF-8.
    assert_eq!(
        jcs("{\"\u{fb01}\":1,\"\u{1f600}\":2}").as_deref(),
        Some("{\"\u{1f600}\":2,\"\u{fb01}\":1}")
    );
}

#[test]
fn escapes_strings_as_ecmascript() {
    assert_eq!(
        jcs("\"\\u0001\\u007f\\u2028\\/\\t\"").as_deref(),
        Some("\"\\u0001\u{7f}\u{2028}/\\t\"")
    );
}

#[test]
fn formats_numbers_as_ecmascript() {
    assert_eq!(
        jcs("[1E30,4.50,-0,1e-7]").as_deref(),
        Some("[1e+30,4.5,0,1e-7]")
    );
}

#[test]
fn keeps_invalid_or_nonfinite_lexical_forms() {
    assert_eq!(jcs("{\"a\":"), None);
    assert_eq!(jcs("1 2"), None);
    assert_eq!(jcs("1e400"), None);
    assert_eq!(JsonLiteralForm::Engine.apply("[]"), None);
}

#[test]
fn serializes_deep_nesting_without_recursion() {
    let depth = 30_000;
    let lexical = format!("{}{}", "[".repeat(depth), "]".repeat(depth));
    assert_eq!(jcs(&lexical), Some(lexical));
}
