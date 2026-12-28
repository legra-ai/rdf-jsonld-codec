//! The Context Processing algorithm.

use std::sync::Arc;

use iri_rfc3987::Iri;

use super::define_scope::DefineScope;
use super::previous::Previous;
use super::scope_memo::Source;
use super::{ActiveContext, ContextMemo, ContextSteps, Direction, RemoteStore};
use crate::error::JsonLdErrorCode as Code;
use crate::expand::halt::{Expanded, Halt};
use crate::expand::iri::{has_scheme, is_absolute, is_blank, resolve, resolve_absolute};
use crate::json::{JsonObject, JsonValue};
use crate::limits::ReadLimits;
use crate::losses::LossTally;
use crate::reader::ResourceLimit;
use crate::stack::Stack;

/// Flags of one context processing invocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct ProcessFlags {
    pub(crate) override_protected: bool,
    pub(crate) propagate: bool,
    pub(crate) validate_scoped: bool,
}

impl ProcessFlags {
    pub(crate) const DEFAULT: Self = Self {
        override_protected: false,
        propagate: true,
        validate_scoped: true,
    };
}

/// Processes local contexts against the remote documents loaded so far.
#[derive(Clone, Copy)]
pub(crate) struct ContextProcessor<'a> {
    pub(crate) store: &'a RemoteStore,
    pub(crate) memo: &'a ContextMemo,
    pub(crate) steps: &'a ContextSteps,
    pub(crate) limits: &'a ReadLimits,
    /// Most memory of the active contexts in use, by now.
    pub(crate) max_bytes: usize,
    pub(crate) losses: &'a LossTally<'a>,
}

impl ContextProcessor<'_> {
    pub(crate) fn process(
        &self,
        active: &ActiveContext,
        local: &JsonValue,
        base_url: Option<&Arc<Iri<String>>>,
        flags: ProcessFlags,
    ) -> Expanded<ActiveContext> {
        let memoizable = flags.propagate && flags.validate_scoped && !flags.override_protected;
        if memoizable
            && let Some(output) =
                self.memo
                    .get(active, local, base_url, self.limits, self.max_bytes)
        {
            self.memo.leave_room_for(output.bytes, self.max_bytes);
            return Ok(output);
        }
        let (placed, lost) = self.losses.of_contexts();
        let output = self.process_with(active, local, base_url, &mut Vec::new(), flags)?;
        let (placed_now, lost_now) = self.losses.of_contexts();
        // The same context elsewhere has losses of its own to tell.
        if memoizable && placed == placed_now {
            let is_whole = lost == lost_now;
            self.memo
                .put(active, local, base_url, &output, self.limits, is_whole);
        }
        Ok(output)
    }

    /// Count `bytes` that `active` keeps and the contexts around it do not.
    pub(super) fn keep(&self, active: &mut ActiveContext, bytes: usize) -> Expanded<()> {
        active.bytes = active.bytes.saturating_add(bytes);
        if active.bytes > self.max_bytes {
            return Err(Halt::Limit(ResourceLimit::ContextBytes {
                limit: self.max_bytes,
            }));
        }
        self.memo.leave_room_for(active.bytes, self.max_bytes);
        Ok(())
    }

    /// Process `local` as part of a definition or of another context.
    pub(crate) fn process_with(
        &self,
        active: &ActiveContext,
        local: &JsonValue,
        base_url: Option<&Arc<Iri<String>>>,
        remote: &mut Vec<String>,
        flags: ProcessFlags,
    ) -> Expanded<ActiveContext> {
        Stack::with_room(|| self.each(active, local, base_url, remote, flags))
    }

    /// Process the contexts of `local` in order.
    fn each(
        &self,
        active: &ActiveContext,
        local: &JsonValue,
        base_url: Option<&Arc<Iri<String>>>,
        remote: &mut Vec<String>,
        mut flags: ProcessFlags,
    ) -> Expanded<ActiveContext> {
        let mut result = active.clone();
        if let JsonValue::Object(object) = local
            && let Some(value) = object.get("@propagate")
        {
            let JsonValue::Boolean(propagate) = value else {
                return Err(Halt::code(Code::InvalidPropagateValue, "@propagate"));
            };
            flags.propagate = *propagate;
        }
        if !flags.propagate && result.previous.get().is_none() {
            self.keep(&mut result, size_of::<ActiveContext>())?;
            result.previous = Previous::new(active.clone());
        }
        for context in local.items() {
            self.steps.take(1 + remote.len())?;
            match context {
                JsonValue::Null => {
                    if !flags.override_protected && result.terms.has_protected() {
                        return Err(Halt::code(Code::InvalidContextNullification, "null"));
                    }
                    let previous = result.clone();
                    result = active.reset();
                    result.bytes = active.bytes;
                    if !flags.propagate {
                        result.bytes = previous.bytes;
                        self.keep(&mut result, size_of::<ActiveContext>())?;
                        result.previous = Previous::new(previous);
                    }
                }
                JsonValue::String(reference) => {
                    result = self.remote(result, reference, base_url, remote, flags)?;
                }
                JsonValue::Object(object) => {
                    self.local(&mut result, object, base_url, remote, flags)?;
                }
                _ => return Err(Halt::code(Code::InvalidLocalContext, "context")),
            }
        }
        Ok(result)
    }

    fn remote(
        &self,
        result: ActiveContext,
        reference: &str,
        base_url: Option<&Arc<Iri<String>>>,
        remote: &mut Vec<String>,
        flags: ProcessFlags,
    ) -> Expanded<ActiveContext> {
        let Some(url) = resolve_absolute(reference, base_url.map(Arc::as_ref)) else {
            return Err(Halt::code(Code::LoadingRemoteContextFailed, reference));
        };
        if !flags.validate_scoped && remote.iter().any(|seen| seen == url.as_str()) {
            return Ok(result);
        }
        if result.is_1_0() && remote.iter().any(|seen| seen == url.as_str()) {
            return Err(Halt::code(Code::RecursiveContextInclusion, url.as_str()));
        }
        if remote.len() >= self.limits.max_remote_context_depth {
            return Err(Halt::code(Code::ContextOverflow, url.as_str()));
        }
        self.take_url(&url, base_url)?;
        let document = self.load(&url)?;
        let Some(body) = &document.body else {
            return Err(Halt::code(Code::LoadingRemoteContextFailed, url.as_str()));
        };
        let Some(context) = body.as_object().and_then(|body| body.get("@context")) else {
            return Err(Halt::code(Code::InvalidRemoteContext, url.as_str()));
        };
        let flags = ProcessFlags {
            validate_scoped: flags.validate_scoped,
            ..ProcessFlags::DEFAULT
        };
        let is_first = remote.is_empty();
        remote.push(url.as_str().to_owned());
        let base_url = Some(&document.document_url);
        let process =
            |remote: &mut Vec<String>| self.process_with(&result, context, base_url, remote, flags);
        // What comes from inside another document depends on the way there.
        let processed = if is_first {
            let source = Source::Remote(Arc::clone(&document));
            self.remember(&result, source, base_url, flags, || process(remote))
        } else {
            process(remote)
        };
        remote.pop();
        processed
    }

    /// Take the steps for resolving a reference to `url`.
    fn take_url(&self, url: &Iri<String>, base_url: Option<&Arc<Iri<String>>>) -> Expanded<()> {
        let base = base_url.map_or(0, |base| base.as_str().len());
        self.steps.take_text(url.as_str().len() + base)
    }

    pub(crate) fn load(&self, url: &Iri<String>) -> Expanded<Arc<super::RemoteDocumentBody>> {
        self.store
            .get(url.as_str())
            .ok_or_else(|| Halt::Load(url.clone()))
    }

    fn local(
        &self,
        result: &mut ActiveContext,
        object: &JsonObject,
        base_url: Option<&Arc<Iri<String>>>,
        remote: &mut [String],
        flags: ProcessFlags,
    ) -> Expanded<()> {
        let imported;
        let mut object = object;
        if let Some(version) = object.get("@version") {
            if *version != JsonValue::Number(1.1) {
                return Err(Halt::code(Code::InvalidVersionValue, "@version"));
            }
            if result.is_1_0() {
                return Err(Halt::code(Code::ProcessingModeConflict, "@version"));
            }
        }
        if result.is_1_0() {
            for keyword in ["@import", "@direction", "@propagate", "@protected"] {
                if object.contains_key(keyword) {
                    return Err(Halt::code(Code::InvalidContextEntry, keyword));
                }
            }
        }
        if let Some(import) = object.get("@import") {
            imported = self.import(import, object, base_url)?;
            object = &imported;
        }
        if let Some(value) = object.get("@base")
            && remote.is_empty()
        {
            let invalid =
                |text: &str| Halt::code_at(Code::InvalidBaseIri, text, object.name("@base"));
            let base = match value {
                JsonValue::Null => None,
                JsonValue::String(text) if is_absolute(text) => {
                    Iri::parse_owned(text.clone()).ok().map(Arc::new)
                }
                JsonValue::String(text) => {
                    let base = match &result.base {
                        Some(current) => resolve_absolute(text, Some(current)),
                        None if has_scheme(text) => None,
                        None => return Err(invalid(text)),
                    };
                    if base.is_none() {
                        let name = object.name("@base");
                        self.losses.invalid_base(text, name)?;
                    }
                    base.map(Arc::new)
                }
                _ => return Err(invalid("@base")),
            };
            let length = |base: &Option<Arc<Iri<String>>>| {
                base.as_ref().map_or(0, |base| base.as_str().len())
            };
            // Also for text that gives no IRI.
            let given = value.as_str().map_or(0, str::len).max(length(&base));
            self.steps.take_text(length(&result.base) + given)?;
            // The same again stays shared.
            if result.base != base {
                self.keep(result, length(&base))?;
                result.base = base;
            }
        }
        if let Some(vocab) = object.get("@vocab") {
            let vocab: Option<Arc<str>> = match vocab {
                JsonValue::Null => None,
                JsonValue::String(text)
                    if result.is_1_0() && (is_blank(text) || is_absolute(text)) =>
                {
                    Some(text.as_str().into())
                }
                JsonValue::String(text) if !result.is_1_0() && !result.has_ignored_prefix(text) => {
                    Some(
                        result
                            .expand_iri(text, true, true)
                            .unwrap_or_default()
                            .into(),
                    )
                }
                _ => return Err(Halt::code(Code::InvalidVocabMapping, "@vocab")),
            };
            let bytes = vocab.as_ref().map_or(0, |vocab| vocab.len());
            self.steps.take_text(bytes)?;
            if result.vocab != vocab {
                self.keep(result, bytes)?;
                result.vocab = vocab;
            }
        }
        if let Some(language) = object.get("@language") {
            let language: Option<Arc<str>> = match language {
                JsonValue::Null => None,
                JsonValue::String(text) => Some(text.to_ascii_lowercase().into()),
                _ => return Err(Halt::code(Code::InvalidDefaultLanguage, "@language")),
            };
            let bytes = language.as_ref().map_or(0, |language| language.len());
            self.steps.take_text(bytes)?;
            if result.language != language {
                self.keep(result, bytes)?;
                result.language = language;
            }
        }
        if let Some(direction) = object.get("@direction") {
            result.direction = match direction {
                JsonValue::Null => None,
                JsonValue::String(text) => Some(
                    Direction::parse(text)
                        .ok_or_else(|| Halt::code(Code::InvalidBaseDirection, text.as_str()))?,
                ),
                _ => return Err(Halt::code(Code::InvalidBaseDirection, "@direction")),
            };
        }
        if let Some(propagate) = object.get("@propagate")
            && !matches!(propagate, JsonValue::Boolean(_))
        {
            return Err(Halt::code(Code::InvalidPropagateValue, "@propagate"));
        }
        let protected = match object.get("@protected") {
            None => false,
            Some(JsonValue::Boolean(value)) => *value,
            Some(_) => return Err(Halt::code(Code::InvalidProtectedValue, "@protected")),
        };
        let mut scope = DefineScope::new(object, base_url, protected, flags, remote);
        let before = (result.terms.clone(), result.bytes);
        for key in object.keys() {
            if matches!(
                key.as_str(),
                "@base"
                    | "@direction"
                    | "@import"
                    | "@language"
                    | "@propagate"
                    | "@protected"
                    | "@version"
                    | "@vocab"
            ) {
                continue;
            }
            self.define(result, &mut scope, key)?;
        }
        if !scope.has_changes {
            // The same context again takes no memory.
            (result.terms, result.bytes) = before;
        }
        if let Some(limit) = self.limits.max_context_terms
            && result.terms.len() > limit
        {
            return Err(Halt::Limit(ResourceLimit::ContextTerms { limit }));
        }
        Ok(())
    }

    fn import(
        &self,
        import: &JsonValue,
        object: &JsonObject,
        base_url: Option<&Arc<Iri<String>>>,
    ) -> Expanded<JsonObject> {
        let JsonValue::String(reference) = import else {
            return Err(Halt::code(Code::InvalidImportValue, "@import"));
        };
        let url = resolve_absolute(reference, base_url.map(Arc::as_ref)).ok_or_else(|| {
            Halt::code(
                Code::LoadingRemoteContextFailed,
                resolve(reference, base_url.map(Arc::as_ref)),
            )
        })?;
        self.take_url(&url, base_url)?;
        let document = self.load(&url)?;
        let Some(body) = &document.body else {
            return Err(Halt::code(Code::LoadingRemoteContextFailed, url.as_str()));
        };
        let Some(JsonValue::Object(context)) =
            body.as_object().and_then(|body| body.get("@context"))
        else {
            return Err(Halt::code(Code::InvalidRemoteContext, url.as_str()));
        };
        if context.contains_key("@import") {
            return Err(Halt::code(Code::InvalidContextEntry, "@import"));
        }
        self.steps.take(context.len() + object.len())?;
        // bounded: a merged copy of two contexts already held in memory.
        let mut merged = context.clone();
        for (key, value) in object {
            if key != "@import" {
                merged.insert(key.clone(), value.clone());
            }
        }
        Ok(merged)
    }
}
