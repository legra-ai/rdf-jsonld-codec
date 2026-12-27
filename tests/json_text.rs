//! JSON as text: its tokens with their places, and its layout.

use std::io;
use std::num::NonZeroUsize;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use rdf_jsonld_codec::{
    DecodeError, JsonLayout, JsonNumber, JsonSyntaxError, JsonSyntaxReason, JsonText, JsonToken,
    JsonTokenReader, ReadLimits,
};
use tokio::io::{AsyncRead, AsyncWriteExt, ReadBuf, duplex};
use tokio::time::timeout;

/// Gives a few bytes at a time, and counts them.
struct Drops<'a> {
    text: &'a [u8],
    size: usize,
    given: usize,
}

impl<'a> Drops<'a> {
    fn new(text: &'a [u8], size: usize) -> Self {
        Self {
            text,
            size,
            given: 0,
        }
    }
}

impl AsyncRead for &mut Drops<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let rest = &self.text[self.given..];
        let count = rest.len().min(self.size).min(buffer.remaining());
        buffer.put_slice(&rest[..count]);
        self.given += count;
        Poll::Ready(Ok(()))
    }
}

fn size(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}

/// Each token with its line and the bytes before it.
async fn tokens(text: &[u8], step: usize) -> Vec<(JsonToken, u64, u64)> {
    let mut source = Drops::new(text, step);
    let mut reader = JsonTokenReader::new(&mut source, ReadLimits::default());
    let mut tokens = Vec::new();
    while let Some(placed) = reader.next_token().await.unwrap() {
        let start = placed.start;
        tokens.push((placed.token, start.line().get(), start.byte_offset()));
    }
    assert!(reader.next_token().await.unwrap().is_none());
    assert_eq!(reader.error_position(), None);
    tokens
}

async fn failure(text: &[u8], limits: ReadLimits) -> (DecodeError, Option<(u64, u64)>) {
    let mut reader = JsonTokenReader::new(text, limits);
    let error = loop {
        match reader.next_token().await {
            Ok(Some(_)) => {}
            Ok(None) => panic!("expected a failure"),
            Err(error) => break error,
        }
    };
    let place = reader.error_position();
    let again = reader.next_token().await;
    assert!(matches!(again, Err(DecodeError::Stopped)));
    (error, place.map(|at| (at.line().get(), at.byte_offset())))
}

async fn laid_out(text: &str) -> String {
    let mut reader = JsonTokenReader::new(text.as_bytes(), ReadLimits::default());
    let mut layout = JsonLayout::new();
    let mut output = String::new();
    while let Some(placed) = reader.next_token().await.unwrap() {
        layout.put(placed.token);
        output.push_str(&layout.take());
    }
    output
}

const TEXT: &str = "\u{FEFF}{ \"a\\u00e9\" :\n [1.50, -0,\t1E+400, 12345678901234567890],\n\
                    \"a\u{e9}\":{\"\":null , \"b\":true,\"c\":false}, \"@base\": \"x\\/\\ud83d\\ude00\"}\n";

#[tokio::test]
async fn tokens_have_their_text_and_place() {
    let all = tokens(TEXT.as_bytes(), usize::MAX).await;
    let numbers: Vec<_> = all
        .iter()
        .filter_map(|(token, ..)| match token {
            JsonToken::Number(number) => Some(number.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(numbers, ["1.50", "-0", "1E+400", "12345678901234567890"]);
    let names: Vec<_> = all
        .iter()
        .filter_map(|(token, ..)| match token {
            JsonToken::Name(name) => Some(name.value()),
            _ => None,
        })
        .collect();
    assert_eq!(names, ["a\u{e9}", "a\u{e9}", "", "b", "c", "@base"]);
    assert!(all.iter().any(|(token, ..)| {
        matches!(token, JsonToken::String(text)
            if text.value() == "x/\u{1F600}" && text.as_written() == "\"x\\/\\ud83d\\ude00\"")
    }));
    for (token, line, offset) in &all {
        let at = usize::try_from(*offset).unwrap();
        let before = TEXT[..at].matches('\n').count() as u64;
        assert_eq!(*line, before + 1, "{token:?}");
        let first = TEXT[at..].chars().next().unwrap();
        let expected = match token {
            JsonToken::StartObject => "{",
            JsonToken::StartArray => "[",
            JsonToken::End => "]}",
            JsonToken::Name(_) | JsonToken::String(_) => "\"",
            JsonToken::Number(_) => "-0123456789",
            JsonToken::Boolean(true) => "t",
            JsonToken::Boolean(false) => "f",
            JsonToken::Null => "n",
        };
        assert!(expected.contains(first), "{token:?} at {first:?}");
    }
}

#[tokio::test]
async fn it_does_not_matter_how_the_input_is_cut() {
    let whole = tokens(TEXT.as_bytes(), usize::MAX).await;
    for step in 1..20 {
        assert_eq!(tokens(TEXT.as_bytes(), step).await, whole, "{step}");
    }
}

/// Reading a long token byte by byte takes linear time: in quadratic time this
/// test would take minutes.
#[tokio::test]
async fn long_tokens_can_come_byte_by_byte() {
    let length = 1_000_000;
    for text in [
        "1".repeat(length),
        format!("\"{}\"", "a".repeat(length)),
        format!("\"{}\"", "\\n".repeat(length / 2)),
    ] {
        let tokens = tokens(text.as_bytes(), 1).await;
        assert_eq!(tokens.len(), 1);
    }
}

#[tokio::test]
async fn the_source_is_read_only_when_a_token_needs_it() {
    let text = format!("[{}1]", "1,".repeat(100_000));
    let mut source = Drops::new(text.as_bytes(), usize::MAX);
    let mut reader = JsonTokenReader::new(&mut source, ReadLimits::default());
    for _ in 0..3 {
        reader.next_token().await.unwrap();
    }
    drop(reader);
    assert!(source.given <= 4096, "{}", source.given);
}

#[tokio::test]
async fn a_dropped_call_loses_nothing() {
    let (mut writer, source) = duplex(64);
    let mut reader = JsonTokenReader::new(source, ReadLimits::default());
    writer.write_all(b"[\"ab").await.unwrap();
    let first = reader.next_token().await.unwrap().unwrap();
    assert_eq!(first.token, JsonToken::StartArray);
    let waiting = timeout(Duration::from_millis(20), reader.next_token());
    assert!(waiting.await.is_err());
    writer.write_all(b"cd\"]").await.unwrap();
    drop(writer);
    let next = reader.next_token().await.unwrap().unwrap();
    assert_eq!(next.token, JsonToken::String(JsonText::of_value("abcd")));
    assert_eq!(next.start.byte_offset(), 1);
    let end = reader.next_token().await.unwrap().unwrap();
    assert_eq!(end.token, JsonToken::End);
    assert!(reader.next_token().await.unwrap().is_none());
}

#[tokio::test]
async fn what_is_not_json_has_a_place() {
    for (text, reason, place) in [
        ("{\n // no\n}", JsonSyntaxReason::UnexpectedByte, (2, 3)),
        ("[1,\n]", JsonSyntaxReason::UnexpectedByte, (2, 4)),
        ("[01]", JsonSyntaxReason::InvalidNumber, (1, 1)),
        (
            "\"\\ud800 and\"",
            JsonSyntaxReason::UnpairedSurrogate,
            (1, 1),
        ),
        ("1\n2", JsonSyntaxReason::TrailingContent, (2, 2)),
    ] {
        let (error, at) = failure(text.as_bytes(), ReadLimits::default()).await;
        let DecodeError::Json(JsonSyntaxError::Invalid { reason: found, .. }) = error else {
            panic!("{text}: {error}");
        };
        assert_eq!((found, at), (reason, Some(place)), "{text}");
    }
    let (error, place) = failure(b"[\n", ReadLimits::default()).await;
    let ended = DecodeError::Json(JsonSyntaxError::UnexpectedEof);
    assert_eq!(error.to_string(), ended.to_string());
    assert_eq!(place, Some((2, 2)));
}

/// Also one that never ends.
#[tokio::test]
async fn every_token_counts_against_the_limit() {
    let limits = ReadLimits::default().with_max_value_bytes(size(100));
    let digits = "1".repeat(5000);
    let plain = format!("\"{}", "a".repeat(5000));
    let escaped = format!("\"{}", "\\n".repeat(2500));
    for text in [
        &digits,
        &plain,
        &escaped,
        &format!("{escaped}\""),
        &format!("{{{plain}\":1}}"),
    ] {
        let (error, place) = failure(text.as_bytes(), limits).await;
        assert!(
            matches!(
                error,
                DecodeError::Json(JsonSyntaxError::ValueLimit { limit: 100 })
            ),
            "{error}"
        );
        assert!(place.is_some());
    }
    let deep = ReadLimits::default().with_max_depth(size(3));
    let (error, place) = failure(b"[[[[", deep).await;
    assert!(matches!(
        error,
        DecodeError::Json(JsonSyntaxError::DepthLimit { limit: 3 })
    ));
    assert_eq!(place, Some((1, 3)));
}

#[tokio::test]
async fn a_failed_source_has_no_place() {
    struct Broken;
    impl AsyncRead for Broken {
        fn poll_read(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
            _: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            Poll::Ready(Err(io::Error::other("gone")))
        }
    }
    let mut reader = JsonTokenReader::new(Broken, ReadLimits::default());
    assert!(matches!(reader.next_token().await, Err(DecodeError::Io(_))));
    assert_eq!(reader.error_position(), None);
}

const CREDENTIAL: &str = r#"{"@context":["https://www.w3.org/ns/credentials/v2"],"id":"urn:c:1","type":["VerifiableCredential"],
"credentialSubject":{"id":"did:example:1","degree":{"name":"B\u00e9","score":1.50}},"empty":[],"none":{},
"place":[[4.90,52.3],[]],"when":{"@value":"2026-05-01","@type":"xsd:date"}}"#;

const CREDENTIAL_LAID_OUT: &str = r#"{
  "@context": ["https://www.w3.org/ns/credentials/v2"],
  "id": "urn:c:1",
  "type": ["VerifiableCredential"],
  "credentialSubject": {
    "id": "did:example:1",
    "degree": {
      "name": "B\u00e9",
      "score": 1.50
    }
  },
  "empty": [],
  "none": {},
  "place": [
    [4.90, 52.3],
    []
  ],
  "when": { "@value": "2026-05-01", "@type": "xsd:date" }
}"#;

#[tokio::test]
async fn a_layout_depends_on_the_tokens_alone() {
    assert_eq!(laid_out(CREDENTIAL).await, CREDENTIAL_LAID_OUT);
    assert_eq!(laid_out(CREDENTIAL_LAID_OUT).await, CREDENTIAL_LAID_OUT);
    for text in ["1.50", r#""a\\\u0007\/\u2028é""#, "[]", "{}", "null"] {
        assert_eq!(laid_out(text).await, text);
    }
    // An escape in a keyword does not hide it.
    assert_eq!(
        laid_out(r#"[{"\u0040id": "urn:a"}]"#).await,
        "[\n  { \"\\u0040id\": \"urn:a\" }\n]"
    );
}

#[tokio::test]
async fn a_line_has_at_most_120_characters() {
    // The name takes 7 characters, the brackets with quotes 4 and a comma 1.
    for (length, lines) in [(108, 3), (109, 5)] {
        let text = format!("{{\"a\":[\"{}\"]}}", "é".repeat(length));
        let output = laid_out(&text).await;
        assert_eq!(output.lines().count(), lines, "{output}");
        assert_eq!(laid_out(&output).await, output);
    }
}

/// The bytes around an escape are checked too.
#[tokio::test]
async fn bytes_that_are_not_utf8_are_an_error() {
    for text in [
        &b"[\"\xc3\\u00a9\"]"[..],
        b"[\"\\n\xa9\"]",
        b"{\"\xc3\\n\": 1}",
        b"[\"\xff\"]",
        b"[1\xff]",
    ] {
        let mut reader = JsonTokenReader::new(text, ReadLimits::default());
        let error = loop {
            match reader.next_token().await {
                Ok(token) => assert!(token.is_some(), "{text:?} was read"),
                Err(error) => break error,
            }
        };
        assert!(matches!(error, DecodeError::Json { .. }), "{error:?}");
    }
}

#[test]
fn a_number_is_made_from_its_text() {
    for text in ["0", "-0", "1.50", "1E+400", "12345678901234567890"] {
        let number = JsonNumber::try_new(text.to_owned()).unwrap();
        assert_eq!(number.as_str(), text);
    }
    for text in ["", "-", "01", "+1", "1.", ".5", "1e", "1 ", "NaN", "\"1\""] {
        let error = JsonNumber::try_new(text.to_owned()).unwrap_err();
        assert!(matches!(
            error,
            JsonSyntaxError::Invalid {
                reason: JsonSyntaxReason::InvalidNumber,
                ..
            }
        ));
    }
}

#[test]
fn a_string_is_made_from_its_text_or_its_value() {
    for (written, value) in [
        (r#""""#, ""),
        (r#""é""#, "é"),
        (r#""\u00e9\/\n\"""#, "é/\n\""),
        (r#""\ud83d\ude00""#, "\u{1F600}"),
    ] {
        let text = JsonText::try_new(written.to_owned()).unwrap();
        assert_eq!((text.as_written(), &*text.value()), (written, value));
        assert_eq!(JsonText::of_value(value).value(), value);
    }
    assert_eq!(JsonText::of_value("a\"\n").as_written(), r#""a\"\n""#);
    for (written, reason, at) in [
        ("", JsonSyntaxReason::UnexpectedByte, 0),
        ("a", JsonSyntaxReason::UnexpectedByte, 0),
        ("\"a", JsonSyntaxReason::UnexpectedByte, 2),
        ("\"a\"b\"", JsonSyntaxReason::TrailingContent, 3),
        ("\"\n\"", JsonSyntaxReason::ControlCharacter, 1),
        (r#""\x""#, JsonSyntaxReason::InvalidEscape, 1),
    ] {
        let error = JsonText::try_new(written.to_owned()).unwrap_err();
        let expected = JsonSyntaxError::Invalid { offset: at, reason };
        assert_eq!(error, expected, "{written}");
    }
}

#[test]
fn it_can_be_used_in_a_task() {
    fn send<T: Send>(_: T) {}
    let mut reader = JsonTokenReader::new(&b"1"[..], ReadLimits::default());
    send(async move { reader.next_token().await.is_ok() });
}
