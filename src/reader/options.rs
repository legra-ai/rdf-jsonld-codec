use iri_rfc3987::Iri;

use crate::jcs::JsonLiteralForm;
use crate::limits::ReadLimits;
use crate::loss::DataLoss;
use crate::writer::RdfDirection;

/// Whether incoming objects follow the streaming profile's ordering rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputForm {
    /// Accept general JSON-LD with local contexts in any permitted order.
    General,
    /// Require streaming document form to allow earlier emission.
    Streaming,
}

/// JSON-LD expansion processing mode, independent of the input form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessingMode {
    /// JSON-LD 1.0, with its keyword set and error semantics.
    JsonLd1_0,
    /// JSON-LD 1.1.
    JsonLd1_1,
}

/// What becomes of an integer that is too large for a double to have every
/// digit of: one of 2^53 or more, or of -2^53 or less.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum IntegerForm {
    /// Round it to a double, as the JSON-LD algorithms do. From 1e21 it is an
    /// `xsd:double`.
    #[default]
    Double,
    /// Keep its digits, as an `xsd:integer` unless the document gives a type.
    ///
    /// This is for a number of digits alone: JSON text with a fraction or an
    /// exponent, such as `1.5` or `1e30`, is a double as before. A number with
    /// the type `xsd:double` also stays one.
    Digits,
}

/// The JSON-LD API `expandContext` option: an initial context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExpandContext {
    /// A remote context document, loaded through the reader's resolver.
    Iri(Iri<String>),
    /// A JSON text: a context, or a document whose `@context` is used.
    Json(String),
}

/// Caller-selected identity, interpretation, and resource policy for a document.
#[derive(Debug, Clone)]
pub struct ReadOptions {
    pub form: InputForm,
    /// Select the context and expansion rules for the document.
    pub processing_mode: ProcessingMode,
    /// Use a distinct scope for each independently sourced document.
    pub scope: Iri<String>,
    pub base: Option<Iri<String>>,
    /// Input bytes, including whitespace. At the cap the reader probes one byte
    /// to distinguish EOF from overflow.
    pub max_bytes: usize,
    /// Maximum number of emitted quads, including duplicates.
    pub max_quads: usize,
    /// Lexical form of RDF JSON literals. `Jcs` implements `useJCS`.
    pub json_literals: JsonLiteralForm,
    /// Whether integers beyond the precision of a double keep their digits.
    /// The default follows the JSON-LD algorithms. In an RDF JSON literal the
    /// digits are kept with [`JsonLiteralForm::Engine`]; RFC 8785 has doubles
    /// only.
    pub integers: IntegerForm,
    /// The `rdfDirection` option, or RDF 1.2 literals. `None` drops the base
    /// direction.
    pub rdf_direction: Option<RdfDirection>,
    /// The `expandContext` option.
    pub expand_context: Option<ExpandContext>,
    /// The `produceGeneralizedRdf` option: keep blank-node predicates.
    /// Read such statements with [`crate::JsonLdReader::next_generalized_quad`].
    pub produce_generalized_rdf: bool,
    /// Read `@triple`, a triple term of RDF 1.2, which JSON-LD 1.1 has not.
    ///
    /// `{"@triple": {"@id": "ex:s", "ex:p": "o"}}` as a value is the triple
    /// term `<<( ex:s ex:p "o" )>>`; the triple in it is not asserted. The
    /// node object must stand for exactly one triple, or reading fails with
    /// [`crate::JsonLdErrorCode::InvalidTripleTerm`].
    ///
    /// JSON-LD has no recommendation with this keyword yet, so it can still
    /// change; the README names the draft that this follows. While `false`,
    /// the default, `@triple` is ignored like any unknown keyword, which is
    /// what JSON-LD 1.1 prescribes.
    pub triple_terms: bool,
    /// Let a term with an expanded definition be a prefix, as a term with a
    /// simple definition is, if its IRI ends in a gen-delim (`:`, `/`, `?`,
    /// `#`, `[`, `]` or `@`).
    ///
    /// With `"x": {"@id": "urn:x#"}` in the context, `x:p` is then `urn:x#p`,
    /// and [`crate::JsonLdReader::prefixes`] reports `x`. An explicit
    /// `"@prefix": false` still wins. This applies to every context of the
    /// document: scoped, embedded and remote ones, and
    /// [`Self::expand_context`].
    ///
    /// Two definitions of a protected term are compared with this in effect:
    /// `"urn:x#"` and `{"@id": "urn:x#"}` are then the same, and
    /// `{"@id": "urn:x#", "@prefix": false}` is another one.
    ///
    /// While `false`, the default, such a term is a prefix only with
    /// `"@prefix": true`, which is what JSON-LD 1.1 prescribes. JSON-LD 1.0
    /// expands a compact IRI with any term, so in
    /// [`ProcessingMode::JsonLd1_0`] this changes only the reported prefixes.
    pub expanded_term_prefixes: bool,
    /// Whether the terms of a type apply to the members of `@reverse` too, which
    /// deviates from JSON-LD 1.1: `t` in
    ///
    /// ```json
    /// {
    ///   "@context": {"Z": {"@id": "urn:Z", "@context": {"t": "urn:t"}}},
    ///   "@id": "urn:s",
    ///   "@type": "Z",
    ///   "@reverse": {"t": {"@id": "urn:o"}}
    /// }
    /// ```
    ///
    /// The context of a type does not propagate into other objects, and the
    /// expansion algorithm takes the value of `@reverse` for one. So with
    /// `false`, the default, the member `t` has no meaning there and is left
    /// out, which is a loss of the kind
    /// [`LossKind::UnmappedMember`](crate::LossKind::UnmappedMember). With
    /// `true` it gives `<urn:o> <urn:t> <urn:s>`, as in RDFLib.
    ///
    /// The nodes in the `@reverse` map are still read without the context of
    /// the type. The same holds for any other context that does not propagate.
    pub type_context_in_reverse: bool,
    /// Whether to ignore a term whose definition has a relative or invalid
    /// IRI, instead of refusing the document as JSON-LD 1.1 prescribes: `t` in
    /// `{"@context": {"t": "x", "name": "http://schema.org/name"}}`.
    ///
    /// This is for a definition whose `@id` does not give an IRI, or that has
    /// none of its own and no `@vocab`. Any other mistake in a context stays
    /// an error, such as an invalid `@type`, `@index` or `@reverse`: without it
    /// the term would mean something else. So does such a term in the place of
    /// a protected one.
    ///
    /// This can leave statements out, but never adds or changes one. The term
    /// is mapped to nothing, also where the context around it defines it and
    /// where a `@vocab` applies, until a later context defines it. Left out are:
    ///
    /// - a member or type `t`, with everything in the member;
    /// - every statement with a compact IRI such as `t:a`, unless JSON-LD never
    ///   takes the term for a prefix, whatever its IRI is;
    /// - a value whose datatype is `t` or `t:a`;
    /// - the terms made from it, such as `u` in `{"t": "x", "u": "t:a"}`, which
    ///   are ignored in the same way.
    ///
    /// In a list, the place of an item that is left out stays, without its
    /// `rdf:first`. The context of an ignored type still applies.
    ///
    /// Each ignored term is a loss of the kind
    /// [`LossKind::InvalidTerm`](crate::LossKind::InvalidTerm), with its
    /// position, also if nothing uses it:
    /// [`JsonLdReader::next_loss`](crate::JsonLdReader::next_loss) gives it, and
    /// [`DataLoss::Refuse`] refuses it. Positions take an allocation for
    /// each member name.
    ///
    /// The default is `false`.
    pub ignore_invalid_terms: bool,
    /// Whether to refuse a document whose statements would not say all that
    /// it says, such as one with a relative IRI and no base, or with a
    /// keyword of a later draft. The default follows JSON-LD 1.1, which
    /// leaves such parts out.
    pub data_loss: DataLoss,
    /// Whether to count the indexes of the document for
    /// [`crate::JsonLdReader::ignored_indexes`]. They are left out in any
    /// case. The reader then keeps a position with each member name, which
    /// costs an allocation.
    pub ignored_indexes: bool,
    /// Bounds on retained state.
    pub limits: ReadLimits,
}

impl ReadOptions {
    /// General-form JSON-LD 1.1 with no base, no output conversion options,
    /// default [`ReadLimits`] and no input or output count limits.
    #[must_use]
    pub fn new(scope: Iri<String>) -> Self {
        Self {
            form: InputForm::General,
            processing_mode: ProcessingMode::JsonLd1_1,
            scope,
            base: None,
            max_bytes: usize::MAX,
            max_quads: usize::MAX,
            json_literals: JsonLiteralForm::Engine,
            integers: IntegerForm::Double,
            rdf_direction: None,
            expand_context: None,
            produce_generalized_rdf: false,
            triple_terms: false,
            expanded_term_prefixes: false,
            type_context_in_reverse: false,
            ignore_invalid_terms: false,
            data_loss: DataLoss::Allow,
            ignored_indexes: false,
            limits: ReadLimits::default(),
        }
    }
}
