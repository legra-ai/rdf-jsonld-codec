use super::{JsonValue, LexerLimits};

fn parse(text: &str) -> JsonValue {
    let limits = LexerLimits {
        max_value_bytes: usize::MAX,
        max_depth: usize::MAX,
    };
    JsonValue::parse_document(text.as_bytes(), limits).unwrap()
}

/// Members beyond those of a small object.
fn wide(value: &str) -> String {
    let members: Vec<String> = (0..40)
        .map(|index| format!(r#""k{index:02}":{value}"#))
        .collect();
    format!("{{{}}}", members.join(","))
}

#[test]
fn a_copy_has_the_text_of_the_original() {
    for text in [
        "null".to_owned(),
        r#"[1,[],[2,{}],"x",true]"#.to_owned(),
        r#"{"@context":{"a":[{"@context":{}}]},"b":{"c":[null,-1.5]},"d":{}}"#.to_owned(),
        wide(r#"[{"a":1}]"#),
    ] {
        let value = parse(&text);
        assert_eq!(value.canonical(), text);
        let copy = value.clone();
        assert_eq!(copy, value);
        drop(value);
        assert_eq!(copy.canonical(), text);
    }
}

#[test]
fn values_differ_at_any_depth() {
    let texts = [
        "[1,[2,{\"a\":[3]}]]",
        "[1,[2,{\"a\":[4]}]]",
        "[1,[2,{\"b\":[3]}]]",
        "[1,[2,{\"a\":[3,3]}]]",
        "[1,[2,{\"a\":{}}]]",
        "[1,[2,[]]]",
    ];
    for (at, left) in texts.iter().enumerate() {
        for (other, right) in texts.iter().enumerate() {
            assert_eq!(parse(left) == parse(right), at == other, "{left} {right}");
        }
    }
}

#[test]
fn a_change_to_a_copy_of_a_shared_context_stays_there() {
    for text in [r#"{"a":[1],"b":2}"#.to_owned(), wide("[1]")] {
        let original = parse(&text).into_shared_context();
        let JsonValue::Object(mut copy) = original.clone() else {
            panic!("an object");
        };
        assert!(copy.remove("a").is_some() || copy.remove("k00").is_some());
        copy.insert("z".into(), JsonValue::Null);
        assert_eq!(original.canonical(), text);
        assert_ne!(JsonValue::Object(copy), original);
    }
}

#[test]
fn deep_values_need_no_deep_stack() {
    const LEVELS: usize = 200_000;
    let work = || {
        let text = format!(
            "{}1{}",
            r#"[{"@context":"#.repeat(LEVELS),
            "}]".repeat(LEVELS)
        );
        let value = parse(&text);
        let copy = value.clone();
        assert!(copy == value && copy == parse(&text));
        assert_eq!(copy.canonical(), text);
        assert_eq!(format!("{copy:?}"), text);
        assert!(copy.inexact_integer().is_none());
        drop(value);
        drop(copy);
    };
    let thread = std::thread::Builder::new().stack_size(256 * 1024);
    thread.spawn(work).unwrap().join().unwrap();
}
#[test]
fn strings_escape_only_what_they_must() {
    let text = r#"{"\"\\":"é\b\t\n\f\r\u0001\u001f/😀\"","k":""}"#;
    assert_eq!(parse(text).canonical(), text);
}
