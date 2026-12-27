//! Tests of input that comes in pieces.

use rdf_structural_model::DocumentPosition;

use super::{JsonEvent, JsonLexer, JsonSyntaxError, LexerLimits, Step};

/// What came of reading a text, and where the lexer had got to.
struct Reading {
    events: Vec<JsonEvent>,
    error: Option<JsonSyntaxError>,
    position: DocumentPosition,
    /// Bytes looked at and bytes copied.
    work: (usize, usize),
}

/// Read `text` as a source does that gives at most `block` bytes at a time.
fn read(text: &[u8], block: usize, max_value_bytes: usize) -> Reading {
    const WINDOW: usize = 2048;
    let mut lexer = JsonLexer::new(LexerLimits {
        max_value_bytes,
        max_depth: 8,
    });
    let mut rest = text;
    let mut events = Vec::new();
    let error = loop {
        match lexer.next() {
            Ok(Step::Event(event)) => events.push(event),
            Ok(Step::End) => break None,
            Ok(Step::NeedInput) if rest.is_empty() => lexer.finish(),
            Ok(Step::NeedInput) => {
                let room = lexer.room(WINDOW);
                let count = room.len().min(block).min(rest.len());
                room[..count].copy_from_slice(&rest[..count]);
                rest = &rest[count..];
                lexer.filled(count);
            }
            Err(error) => break Some(error),
        }
    };
    Reading {
        position: lexer.position_of(error.as_ref()),
        events,
        error,
        work: lexer.work(),
    }
}

#[test]
fn a_cut_changes_nothing() {
    let texts: [&[u8]; 24] = [
        r#"{"a":"b","\u0061\n":["é\u00e9\ud83d\ude00 \\\"\/\b\f\r\t😀"],"é":""}"#.as_bytes(),
        b"[ -12.5e+3 , 0 ,1E9,\n true , false,null , 12345678901234567890 ] ",
        b"  \n\t 7",
        br#""ab\n""#,
        br#""ab"#,
        br#""ab\"#,
        br#""ab\u00"#,
        br#""ab\ud83d\ude"#,
        br#""ab\ud83dx12345""#,
        br#""ab\ud83d\u0041""#,
        br#""ab\udc00""#,
        br#""ab\u00g0""#,
        br#""ab\x""#,
        b"\"ab\n\"",
        b"\"\\nab\n\"",
        b"\"a\xff\"",
        b"\"\\na\xff\"",
        b"{\"a\xff\":1}",
        b"[01]",
        b"[1.]",
        b"-",
        b"[tru",
        b"[trux]",
        b"[1] 2",
    ];
    for text in texts {
        for limit in [usize::MAX, 5, 4, 3, 2, 1] {
            let whole = read(text, usize::MAX, limit);
            for block in 1..=text.len() {
                let cut = read(text, block, limit);
                let text = String::from_utf8_lossy(text);
                assert_eq!(cut.events, whole.events, "{text} by {block}");
                // Which error a token gets that is both too long and invalid
                // depends on what of it was read.
                assert_eq!(cut.error.is_some(), whole.error.is_some(), "{text}");
                if limit == usize::MAX {
                    assert_eq!(cut.error, whole.error, "{text} by {block}");
                    assert_eq!(cut.position, whole.position, "{text} by {block}");
                }
            }
        }
    }
}

/// The work must grow with the length of a token and not with its square.
#[test]
fn each_byte_of_a_long_token_is_read_a_few_times() {
    const MB: usize = 1_000_000;
    let fill = |unit: &str, bytes: usize| unit.repeat(bytes / unit.len());
    let string = |unit: &str, bytes| format!(r#""{}""#, fill(unit, bytes));
    type Document = fn(&dyn Fn(&str) -> String) -> String;
    let shapes: [(&str, Document); 9] = [
        ("plain", |long| format!(r#"["{}"]"#, long("x"))),
        ("cut characters", |long| format!(r#"["{}"]"#, long("é€😀"))),
        ("line ends", |long| format!(r#"["{}"]"#, long(r"\n"))),
        ("pairs", |long| format!(r#"["{}"]"#, long(r"\ud83d\ude00"))),
        ("one escape", |long| format!(r#"["\n{}"]"#, long("x"))),
        ("name", |long| format!(r#"{{"{}":1}}"#, long("x"))),
        ("escaped name", |long| format!(r#"{{"{}":1}}"#, long(r"\t"))),
        ("number", |long| format!("[1{}]", long("0"))),
        ("space", |long| format!("[{}1]", long(" "))),
    ];
    for (name, document) in shapes {
        for (block, looks) in [(1, 13), (1024, 2), (usize::MAX, 2)] {
            // One byte at a time takes a while in a debug build.
            let is_short = block == 1 && name != "plain";
            for bytes in [MB, 4 * MB].map(|bytes| if is_short { bytes / 16 } else { bytes }) {
                let text = document(&|unit| fill(unit, bytes));
                let reading = read(text.as_bytes(), block, usize::MAX);
                assert!(reading.error.is_none(), "{name}");
                let (looked, copied) = reading.work;
                assert!(looked <= looks * text.len(), "{name}: {looked}");
                assert!(copied <= 6 * text.len(), "{name}: {copied}");
            }
        }
    }
    // A value over the limit is refused without reading more of it.
    let long = string("x", MB);
    let reading = read(long.as_bytes(), 1024, 100_000);
    let limit = 100_000;
    assert_eq!(reading.error, Some(JsonSyntaxError::ValueLimit { limit }));
    assert!(reading.work.0 < 110_000);
}

/// A token as long as the limit is read, and one byte more is refused as too
/// long, wherever the limit falls in it.
#[test]
fn the_limit_falls_between_two_bytes() {
    let digits = "1".repeat(20);
    let numbers = ["-1", "-1.5", "0.25", "1e5", "1.5e+10", "1E-7", &digits];
    let strings = ["abc", "né€😀", r"a\nb", r"a\u00e9b", r"\ud83d\ude00"];
    for token in numbers {
        for text in [
            token.to_owned(),
            format!("[{token}]"),
            format!("[{token},1]"),
        ] {
            is_limited(&text, token, token.len());
        }
    }
    for token in strings {
        for text in [format!(r#""{token}""#), format!(r#"{{"{token}":1}}"#)] {
            is_limited(&text, &format!("\"{token}"), token.len());
        }
    }
}

/// `token` in `text` is `length` bytes long.
fn is_limited(text: &str, token: &str, length: usize) {
    let start = text.find(token).unwrap() as u64;
    let whole = read(text.as_bytes(), usize::MAX, usize::MAX);
    assert_eq!(whole.error, None, "{text}");
    for block in [1, 3, usize::MAX] {
        let reading = read(text.as_bytes(), block, length);
        assert_eq!(reading.error, None, "{text}");
        assert_eq!(reading.events, whole.events, "{text}");
        for limit in 1..length {
            let reading = read(text.as_bytes(), block, limit);
            let expected = Some(JsonSyntaxError::ValueLimit { limit });
            assert_eq!(reading.error, expected, "{text} to {limit} by {block}");
            assert_eq!(reading.position.byte_offset(), start, "{text}");
            // Only what is before the token.
            let before = reading.events.len();
            assert_eq!(before, usize::from(start > 0 && !text.starts_with('"')));
        }
    }
}

/// What is wrong within the limit is not called too long.
#[test]
fn another_error_comes_before_the_limit() {
    for (text, offset) in [
        (format!(r#"["a\x{}"]"#, "b".repeat(50)), 3),
        (format!("[\"a\n{}\"]", "b".repeat(50)), 3),
        (format!("[01,{}]", "1,".repeat(50)), 1),
        (format!("[nul,{}]", "1,".repeat(50)), 1),
    ] {
        for block in [1, usize::MAX] {
            let error = read(text.as_bytes(), block, 20).error;
            assert!(
                matches!(error, Some(JsonSyntaxError::Invalid { offset: at, .. }) if at == offset),
                "{text}: {error:?}"
            );
        }
    }
}
