//! [`Layout`] — where the lines of the JSON text break.

use std::fmt::Write as _;

use rdf_canonical_form::InvisibleCharacters;

use crate::json::write_escaped;

/// A JSON object or array.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Container {
    Object,
    Array,
}

impl Container {
    const fn open(self) -> &'static str {
        match self {
            Self::Object => "{",
            Self::Array => "[",
        }
    }

    const fn close(self) -> &'static str {
        match self {
            Self::Object => "}",
            Self::Array => "]",
        }
    }

    /// What stands inside the brackets when all is on one line.
    const fn padding(self) -> &'static str {
        match self {
            Self::Object => " ",
            Self::Array => "",
        }
    }
}

/// One piece of JSON.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Token {
    Start(Container),
    /// The end of the innermost container.
    End,
    /// The name of a member.
    Key {
        text: String,
        is_keyword: bool,
    },
    /// A string, number or Boolean, as JSON text.
    Scalar(String),
}

impl Token {
    pub(crate) fn key(name: &str) -> Self {
        Self::Key {
            text: Self::quoted(name),
            is_keyword: name.starts_with('@'),
        }
    }

    pub(crate) fn string(value: &str) -> Self {
        Self::Scalar(Self::quoted(value))
    }

    /// A JSON string for people: the characters of [`InvisibleCharacters`]
    /// are codes such as `\u200B`, but for those with a short form in JSON.
    fn quoted(value: &str) -> String {
        let mut text = String::with_capacity(value.len() + 2);
        text.push('"');
        let mut rest = value;
        while let Some((position, invisible)) = InvisibleCharacters::first_in(rest) {
            let character = invisible.get();
            let after = position + character.len_utf8();
            if matches!(character, '\u{8}' | '\t' | '\n' | '\u{C}' | '\r') {
                write_escaped(&rest[..after], &mut text);
            } else {
                write_escaped(&rest[..position], &mut text);
                write!(text, "{invisible}").expect("a String takes all text");
            }
            rest = &rest[after..];
        }
        write_escaped(rest, &mut text);
        text.push('"');
        text
    }
}

/// Lays out JSON as it comes, by rules that see nothing but the JSON.
///
/// An array of plain values, or an object with only keywords that have plain
/// values or arrays of them, stays on one line if that line has at most 120
/// characters. Every other array and object has a line for each member.
#[derive(Debug, Default)]
pub(crate) struct Layout {
    text: String,
    /// The Unicode code points on the current line.
    column: usize,
    // bounded: by the nesting of the document.
    open: Vec<Open>,
    /// A container that may still fit on one line.
    pending: Option<Flat>,
}

/// A container with a line for each member.
#[derive(Debug)]
struct Open {
    container: Container,
    is_empty: bool,
}

impl Layout {
    const INDENT: usize = 2;
    /// The longest line. The comma after a value always counts, also where
    /// none is written, so that a new member below changes no other line.
    const WIDTH: usize = 120;

    /// The layout inside the array of a top-level `@graph`.
    pub(crate) fn inside_graph() -> Self {
        let open = |container, is_empty| Open {
            container,
            is_empty,
        };
        Self {
            open: vec![open(Container::Object, false), open(Container::Array, true)],
            ..Self::default()
        }
    }

    pub(crate) fn put(&mut self, token: Token) {
        let Some(flat) = &mut self.pending else {
            self.place(token);
            return;
        };
        match flat.add(token) {
            State::Open => {}
            State::Complete => {
                let text = std::mem::take(&mut flat.text);
                self.pending = None;
                self.push(&text);
            }
            State::Split => self.split(),
        }
    }

    /// Give a line to each member of the container that was to stay on one.
    /// Its members come again; at most one array among them can be pending.
    pub(crate) fn split(&mut self) {
        let Some(flat) = self.pending.take() else {
            return;
        };
        let mut tokens = flat.tokens.into_iter();
        if let Some(Token::Start(container)) = tokens.next() {
            self.push(container.open());
            self.open.push(Open {
                container,
                is_empty: true,
            });
        }
        for token in tokens {
            self.put(token);
        }
    }

    fn place(&mut self, token: Token) {
        match token {
            Token::Start(container) => {
                self.before_value();
                let room = Self::WIDTH.saturating_sub(self.column + ",".len());
                self.pending = Some(Flat::new(container, room));
            }
            Token::Scalar(text) => {
                self.before_value();
                self.push(&text);
            }
            Token::Key { text, .. } => {
                self.member();
                self.push(&text);
                self.push(": ");
            }
            Token::End => {
                if let Some(open) = self.open.pop() {
                    self.line();
                    self.push(open.container.close());
                }
            }
        }
    }

    /// A value in an array has a line of its own.
    fn before_value(&mut self) {
        if matches!(self.open.last(), Some(open) if open.container == Container::Array) {
            self.member();
        }
    }

    fn member(&mut self) {
        if let Some(open) = self.open.last_mut()
            && !std::mem::take(&mut open.is_empty)
        {
            self.push(",");
        }
        self.line();
    }

    fn line(&mut self) {
        let indent = Self::INDENT * self.open.len();
        self.text.push('\n');
        self.text.extend(std::iter::repeat_n(' ', indent));
        self.column = indent;
    }

    fn push(&mut self, text: &str) {
        self.text.push_str(text);
        self.column += text.chars().count();
    }

    pub(crate) const fn len(&self) -> usize {
        self.text.len()
    }

    pub(crate) fn take(&mut self) -> String {
        std::mem::take(&mut self.text)
    }
}

/// What became of a container on one line.
enum State {
    Open,
    Complete,
    Split,
}

/// A container on one line, as far as it is known.
#[derive(Debug)]
struct Flat {
    // bounded: `text` has them all, and it is shorter than a line but for the
    // last one.
    tokens: Vec<Token>,
    text: String,
    columns: usize,
    room: usize,
    /// The open containers: an object with an array in it at most.
    open: Vec<Open>,
}

impl Flat {
    fn new(container: Container, room: usize) -> Self {
        let mut flat = Self {
            tokens: Vec::new(),
            text: String::new(),
            columns: 0,
            room,
            open: Vec::new(),
        };
        flat.start(container);
        flat.tokens.push(Token::Start(container));
        flat
    }

    fn add(&mut self, token: Token) -> State {
        let is_plain = match &token {
            Token::Start(container) => {
                let is_plain =
                    *container == Container::Array && self.innermost() == Some(Container::Object);
                self.start(*container);
                is_plain
            }
            Token::Key { text, is_keyword } => {
                self.member();
                self.push(text);
                self.push(": ");
                *is_keyword
            }
            Token::Scalar(text) => {
                if self.innermost() == Some(Container::Array) {
                    self.member();
                }
                self.push(text);
                true
            }
            Token::End => {
                self.end();
                true
            }
        };
        let is_empty = self.tokens.len() == 1 && token == Token::End;
        self.tokens.push(token);
        if !is_plain || (self.columns > self.room && !is_empty) {
            State::Split
        } else if self.open.is_empty() {
            State::Complete
        } else {
            State::Open
        }
    }

    fn innermost(&self) -> Option<Container> {
        self.open.last().map(|open| open.container)
    }

    fn start(&mut self, container: Container) {
        self.push(container.open());
        self.open.push(Open {
            container,
            is_empty: true,
        });
    }

    fn end(&mut self) {
        if let Some(open) = self.open.pop() {
            if !open.is_empty {
                self.push(open.container.padding());
            }
            self.push(open.container.close());
        }
    }

    fn member(&mut self) {
        let Some(open) = self.open.last_mut() else {
            return;
        };
        let before = if std::mem::take(&mut open.is_empty) {
            open.container.padding()
        } else {
            ", "
        };
        self.push(before);
    }

    fn push(&mut self, text: &str) {
        self.text.push_str(text);
        self.columns += text.chars().count();
    }
}
