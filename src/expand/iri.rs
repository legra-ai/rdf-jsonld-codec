//! IRI classification and resolution used by JSON-LD processing.

use iri_rfc3987::Iri;

use super::reference::Reference;

/// JSON-LD keywords recognised by expansion. Every use of one searches this
/// list, so those that documents repeat come first.
pub(crate) const KEYWORDS: &[&str] = &[
    "@id",
    "@type",
    "@value",
    "@context",
    "@graph",
    "@list",
    "@language",
    "@set",
    "@base",
    "@container",
    "@default",
    "@direction",
    "@embed",
    "@explicit",
    "@import",
    "@included",
    "@index",
    "@json",
    "@nest",
    "@none",
    "@omitDefault",
    "@prefix",
    "@preserve",
    "@propagate",
    "@protected",
    "@requireAll",
    "@reverse",
    "@version",
    "@vocab",
];

/// The keyword of a triple term, which JSON-LD 1.1 does not define.
pub(crate) const TRIPLE: &str = "@triple";

/// The keywords that expansion of one document recognises.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeywordSet {
    /// Those of JSON-LD 1.1.
    JsonLd1_1,
    /// Those of JSON-LD 1.1 and [`TRIPLE`].
    WithTriple,
}

impl KeywordSet {
    pub(crate) fn contains(self, value: &str) -> bool {
        value.starts_with('@')
            && (KEYWORDS.contains(&value) || (self == Self::WithTriple && value == TRIPLE))
    }
}

/// `@` followed by one or more ASCII letters: reserved for future keywords.
pub(crate) fn has_keyword_form(value: &str) -> bool {
    value
        .strip_prefix('@')
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_alphabetic()))
}

pub(crate) fn is_blank(value: &str) -> bool {
    value.starts_with("_:")
}

/// Whether `text` begins with an IRI scheme and a colon.
pub(crate) fn has_scheme(text: &str) -> bool {
    text.split_once(':').is_some_and(|(scheme, _)| {
        scheme.starts_with(|first: char| first.is_ascii_alphabetic())
            && scheme
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'))
    })
}

pub(crate) fn is_absolute(value: &str) -> bool {
    Iri::parse(value).is_ok()
}

/// Whether the IRI ends with a gen-delim, so a term for it is a prefix.
pub(crate) fn ends_with_gen_delim(value: &str) -> bool {
    matches!(
        value.as_bytes().last(),
        Some(b':' | b'/' | b'?' | b'#' | b'[' | b']' | b'@')
    )
}

/// Resolve a reference against an optional base (RFC 3986 §5.2); without a
/// base the text is kept.
pub(crate) fn resolve(reference: &str, base: Option<&Iri<String>>) -> String {
    match base {
        Some(base) => Reference::parse(reference).resolve(&Reference::parse(base.as_str())),
        None => reference.to_owned(),
    }
}

/// Resolve to an absolute IRI, failing when the result is not absolute.
pub(crate) fn resolve_absolute(reference: &str, base: Option<&Iri<String>>) -> Option<Iri<String>> {
    Iri::parse_owned(resolve(reference, base)).ok()
}
