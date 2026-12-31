//! The Create Term Definition algorithm.

use std::sync::Arc;

use super::define_scope::DefineScope;
use super::term::{Container, TermDefinition};
use super::term_name::TermName;
use super::terms::{Term, Terms};
use super::{ActiveContext, ContextProcessor, ProcessFlags, split_compact};
use crate::error::{JsonLdError, JsonLdErrorCode as Code};
use crate::expand::halt::{Expanded, Halt};
use crate::expand::iri::{ends_with_gen_delim, has_keyword_form, is_absolute, is_blank};
use crate::json::{JsonObject, JsonValue, Key};
use crate::loss::LossKind;
use crate::stack::Stack;

const ENTRIES: &[&str] = &[
    "@id",
    "@reverse",
    "@container",
    "@context",
    "@direction",
    "@index",
    "@language",
    "@nest",
    "@prefix",
    "@protected",
    "@type",
];

impl ContextProcessor<'_> {
    /// IRI expansion that first defines terms of the local context.
    fn expand_defining(
        &self,
        active: &mut ActiveContext,
        scope: &mut DefineScope<'_>,
        value: &str,
        vocab: bool,
    ) -> Expanded<Option<String>> {
        if !active.is_keyword(value) && !has_keyword_form(value) {
            if scope.pending(value) {
                self.define_first(active, scope, value)?;
            }
            if let Some((prefix, suffix)) = split_compact(value)
                && prefix != "_"
                && !suffix.starts_with("//")
                && scope.pending(prefix)
            {
                self.define_first(active, scope, prefix)?;
            }
        }
        active.expand_iri(value, false, vocab)
    }

    /// Define a term that the one being defined builds on. Each term can
    /// build on another, so this takes room on the stack, and has a limit.
    fn define_first(
        &self,
        active: &mut ActiveContext,
        scope: &mut DefineScope<'_>,
        term: &str,
    ) -> Expanded<()> {
        self.steps
            .behind(|| Stack::with_room(|| self.define(active, scope, term)))
    }

    pub(crate) fn define(
        &self,
        active: &mut ActiveContext,
        scope: &mut DefineScope<'_>,
        term: &str,
    ) -> Expanded<()> {
        match scope.defined.get(term) {
            Some(true) => return Ok(()),
            Some(false) => return Err(Halt::code(Code::CyclicIriMapping, term)),
            None => {}
        }
        if term.is_empty() {
            return Err(Halt::code(Code::InvalidTermDefinition, "empty term"));
        }
        self.steps.take(1)?;
        self.steps.take_text(term.len())?;
        scope.defined.insert(term.to_owned(), false);
        let local = scope.local;
        let value = local.get(term).unwrap_or(&JsonValue::Null);
        if active.is_keyword(term) {
            let allowed = term == "@type"
                && !active.is_1_0()
                && value.as_object().is_some_and(|map| {
                    !map.is_empty()
                        && map.iter().all(|(key, entry)| match key.as_str() {
                            "@container" => *entry == JsonValue::String("@set".into()),
                            "@protected" => true,
                            _ => false,
                        })
                });
            if !allowed {
                return Err(Halt::code(Code::KeywordRedefinition, term));
            }
        } else if has_keyword_form(term) {
            self.losses.lose_in_context(LossKind::Keyword, term)?;
            scope.defined.insert(term.to_owned(), true);
            return Ok(());
        }
        scope.start()?;
        let previous = active.terms.remove(term);
        let expanded;
        let (map, simple) = match value {
            JsonValue::Object(map) => (map, false),
            JsonValue::Null | JsonValue::String(_) => {
                expanded = JsonObject::from([("@id".into(), value.clone())]);
                (&expanded, *value != JsonValue::Null)
            }
            _ => return Err(Halt::code(Code::InvalidTermDefinition, term)),
        };
        let Some(definition) = self.build(active, scope, term, map, simple)? else {
            // A keyword-like IRI mapping: ignore the term entirely.
            scope.leave_out(term, previous.is_some());
            return Ok(());
        };
        let is_ignored = definition.is_ignored;
        let size = definition.bytes(term);
        self.steps.take_text(size - TermDefinition::SIZE)?;
        // A definition that says the same as before is shared, but the nodes
        // that point to it are copied.
        let mut bytes = Terms::ENTRY;
        let entry = match previous {
            Some(previous)
                if previous.definition.protected
                    && !definition.reverse
                    && !scope.flags.override_protected =>
            {
                if !definition.same_except_protection(&previous.definition) {
                    return Err(Halt::code(Code::ProtectedTermRedefinition, term));
                }
                previous
            }
            Some(previous) if *previous.definition == definition => previous,
            previous => {
                scope.has_changes = true;
                bytes += size;
                Term {
                    name: previous.map_or_else(|| TermName::new(term), |previous| previous.name),
                    definition: Arc::new(definition),
                }
            }
        };
        if is_ignored {
            self.losses.ignore_term(term, local.name(term))?;
        }
        self.keep(active, bytes)?;
        active.terms.insert(entry);
        scope.defined.insert(term.to_owned(), true);
        Ok(())
    }

    fn build(
        &self,
        active: &mut ActiveContext,
        scope: &mut DefineScope<'_>,
        term: &str,
        map: &JsonObject,
        simple: bool,
    ) -> Expanded<Option<TermDefinition>> {
        let mut is_ignored = false;
        let mut definition = TermDefinition {
            protected: scope.protected,
            ..TermDefinition::default()
        };
        if let Some(protected) = map.get("@protected") {
            if active.is_1_0() {
                return Err(Halt::code(Code::InvalidTermDefinition, term));
            }
            let JsonValue::Boolean(protected) = protected else {
                return Err(Halt::code(Code::InvalidProtectedValue, term));
            };
            definition.protected = *protected;
        }
        if let Some(kind) = map.get("@type") {
            let kind = self.type_mapping(active, scope, term, kind);
            definition.type_mapping = self.losses.or_ignored(kind)?;
            is_ignored = definition.type_mapping.is_none();
        }
        if let Some(reverse) = map.get("@reverse") {
            let result = self.reverse(active, scope, term, map, reverse, &mut definition);
            return Ok(match self.losses.or_ignored(result)? {
                Some(is_defined) if !is_ignored => is_defined.then_some(definition),
                _ => Some(TermDefinition::ignored(term, map, scope.protected)),
            });
        }
        let result = self.iri_mapping(active, scope, term, map, simple, &mut definition);
        match self.losses.or_ignored(result)? {
            Some(true) => {}
            Some(false) => return Ok(None),
            None => is_ignored = true,
        }
        if let Some(container) = map.get("@container") {
            definition.container = Self::container(active, term, container)?;
            if definition.container.has(Container::TYPE) {
                match definition.type_mapping.as_deref() {
                    None => definition.type_mapping = Some("@id".into()),
                    Some("@id" | "@vocab") => {}
                    Some(_) => return Err(Halt::code(Code::InvalidTypeMapping, term)),
                }
            }
        }
        if let Some(index) = map.get("@index") {
            if active.is_1_0() || !definition.container.has(Container::INDEX) {
                return Err(Halt::code(Code::InvalidTermDefinition, term));
            }
            let JsonValue::String(index) = index else {
                return Err(Halt::code(Code::InvalidTermDefinition, term));
            };
            match active.expand_iri(index, false, true)? {
                Some(iri) if is_absolute(&iri) && !active.is_keyword(&iri) => {}
                None if active.has_ignored_prefix(index) => {}
                _ => return Err(Halt::code(Code::InvalidTermDefinition, term)),
            }
            definition.index = Some(index.clone());
        }
        if let Some(context) = map.get("@context") {
            if active.is_1_0() {
                return Err(Halt::code(Code::InvalidTermDefinition, term));
            }
            let flags = ProcessFlags {
                override_protected: true,
                propagate: true,
                validate_scoped: false,
            };
            self.steps.take(scope.remote.len())?;
            let mut remote = scope.remote.clone();
            match self.process_with(active, context, scope.base_url, &mut remote, flags) {
                Ok(_) => {}
                // One such error around the cause says it, however deep it is.
                Err(Halt::Error(error)) if error.code() != Code::InvalidScopedContext => {
                    let scoped = JsonLdError::new(Code::InvalidScopedContext, error.to_string());
                    return Err(Halt::Error(scoped.at(error.position())));
                }
                Err(other) => return Err(other),
            }
            definition.context = Some(Arc::new(context.clone()));
            definition.base_url = scope.base_url.cloned();
        }
        self.value_mappings(active, term, map, &mut definition)?;
        if map.keys().any(|key| !ENTRIES.contains(&key.as_str())) {
            return Err(Halt::code(Code::InvalidTermDefinition, term));
        }
        if is_ignored {
            definition = TermDefinition::ignored(term, map, scope.protected);
        }
        Ok(Some(definition))
    }

    fn type_mapping(
        &self,
        active: &mut ActiveContext,
        scope: &mut DefineScope<'_>,
        term: &str,
        kind: &JsonValue,
    ) -> Expanded<Key> {
        let JsonValue::String(kind) = kind else {
            return Err(Halt::code(Code::InvalidTypeMapping, term));
        };
        let expanded = self
            .expand_defining(active, scope, kind, true)?
            .ok_or_else(|| active.halt_in(kind, Code::InvalidTypeMapping, term))?;
        match expanded.as_str() {
            "@id" | "@vocab" => {}
            "@json" | "@none" if !active.is_1_0() => {}
            other if is_absolute(other) => {}
            _ => return Err(Halt::code(Code::InvalidTypeMapping, term)),
        }
        Ok(expanded.into())
    }

    fn reverse(
        &self,
        active: &mut ActiveContext,
        scope: &mut DefineScope<'_>,
        term: &str,
        map: &JsonObject,
        reverse: &JsonValue,
        definition: &mut TermDefinition,
    ) -> Expanded<bool> {
        if map.contains_key("@id") || map.contains_key("@nest") {
            return Err(Halt::code(Code::InvalidReverseProperty, term));
        }
        let JsonValue::String(reverse) = reverse else {
            return Err(Halt::code(Code::InvalidIriMapping, term));
        };
        if has_keyword_form(reverse) {
            self.losses.lose_in_context(LossKind::Keyword, reverse)?;
            return Ok(false);
        }
        match self.expand_defining(active, scope, reverse, true)? {
            Some(iri) if is_absolute(&iri) || is_blank(&iri) => definition.iri = Some(iri.into()),
            _ => return Err(active.halt_in(reverse, Code::InvalidIriMapping, term)),
        }
        if let Some(container) = map.get("@container") {
            definition.container = match container {
                JsonValue::Null => Container::default(),
                JsonValue::String(text) if text == "@set" || text == "@index" => {
                    Container::keyword(text).unwrap_or_default()
                }
                _ => return Err(Halt::code(Code::InvalidReverseProperty, term)),
            };
        }
        definition.reverse = true;
        Ok(true)
    }

    fn iri_mapping(
        &self,
        active: &mut ActiveContext,
        scope: &mut DefineScope<'_>,
        term: &str,
        map: &JsonObject,
        simple: bool,
        definition: &mut TermDefinition,
    ) -> Expanded<bool> {
        match map.get("@id") {
            Some(id) if id.as_str() != Some(term) => {
                let JsonValue::String(id) = id else {
                    if *id == JsonValue::Null {
                        return Ok(true);
                    }
                    return Err(Halt::code(Code::InvalidIriMapping, term));
                };
                if !active.is_keyword(id) && has_keyword_form(id) {
                    self.losses.lose_in_context(LossKind::Keyword, id)?;
                    return Ok(false);
                }
                let iri = self
                    .expand_defining(active, scope, id, true)?
                    .filter(|iri| active.is_keyword(iri) || is_absolute(iri) || is_blank(iri))
                    .ok_or_else(|| Halt::term(Code::InvalidIriMapping, term))?;
                if iri == "@context" {
                    return Err(Halt::code(Code::InvalidKeywordAlias, term));
                }
                let compact = term
                    .as_bytes()
                    .get(1..term.len().saturating_sub(1))
                    .is_some_and(|inner| inner.contains(&b':'));
                if (compact || term.contains('/')) && !active.is_1_0() {
                    scope.defined.insert(term.to_owned(), true);
                    let expanded = self.expand_defining(active, scope, term, true)?;
                    if active.has_ignored_prefix(term) {
                        return Err(Halt::term(Code::InvalidIriMapping, term));
                    }
                    if expanded.as_deref() != Some(iri.as_str()) {
                        return Err(Halt::code(Code::InvalidIriMapping, term));
                    }
                }
                definition.prefix = !term.contains(':')
                    && !term.contains('/')
                    && if simple {
                        ends_with_gen_delim(&iri) || is_blank(&iri)
                    } else {
                        active.expanded_term_prefixes && ends_with_gen_delim(&iri)
                    };
                definition.iri = Some(iri.into());
            }
            _ => definition.iri = Some(self.implicit_iri(active, scope, term)?.into()),
        }
        Ok(true)
    }

    fn implicit_iri(
        &self,
        active: &mut ActiveContext,
        scope: &mut DefineScope<'_>,
        term: &str,
    ) -> Expanded<String> {
        if let Some((prefix, suffix)) = split_compact(term) {
            if prefix != "_" && !suffix.starts_with("//") && scope.pending(prefix) {
                self.define_first(active, scope, prefix)?;
            }
            if active.has_ignored_prefix(term) {
                return Err(Halt::term(Code::InvalidIriMapping, term));
            }
            if let Some(iri) = active.term(prefix).and_then(|def| def.iri.as_ref()) {
                return active.joined(iri, suffix, term);
            }
            return Ok(term.to_owned());
        }
        if term.contains('/') {
            return active
                .expand_iri(term, false, true)?
                .filter(|iri| is_absolute(iri))
                .ok_or_else(|| Halt::term(Code::InvalidIriMapping, term));
        }
        if term == "@type" {
            return Ok("@type".into());
        }
        let Some(vocab) = &active.vocab else {
            return Err(Halt::term(Code::InvalidIriMapping, term));
        };
        active.joined(vocab, term, term)
    }
}
