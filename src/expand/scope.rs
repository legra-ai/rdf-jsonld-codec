//! The context that a map is read with (Expansion algorithm steps 7 and 8).

use std::borrow::Cow;

use super::context::{ActiveContext, Container, Previous, ProcessFlags, TermDefinition};
use super::expander::Expander;
use super::halt::Expanded;
use crate::json::{JsonObject, JsonValue, Key};

impl Expander<'_> {
    /// The context for `element`, a value of `property`: a context that does
    /// not propagate ends here, and the one of the property applies.
    pub(super) fn scope<'c>(
        &self,
        active: &'c ActiveContext,
        property: Option<&str>,
        element: &JsonObject,
        from_map: bool,
    ) -> Expanded<Cow<'c, ActiveContext>> {
        let definition = property.and_then(|name| active.term(name));
        if self.rdflib_scoped_contexts {
            return self.rdflib_scope(active, definition, element, from_map);
        }
        let current = match active.previous.get() {
            Some(previous) if !from_map && !keeps_scope(active, element) => &**previous,
            _ => active,
        };
        self.property_scoped(current, definition)
    }

    /// `current` with the context of the property that `definition` defines.
    fn property_scoped<'c>(
        &self,
        current: &'c ActiveContext,
        definition: Option<&TermDefinition>,
    ) -> Expanded<Cow<'c, ActiveContext>> {
        let Some(definition) = definition else {
            return Ok(Cow::Borrowed(current));
        };
        let Some(context) = &definition.context else {
            return Ok(Cow::Borrowed(current));
        };
        let flags = ProcessFlags {
            override_protected: true,
            ..ProcessFlags::DEFAULT
        };
        let base = definition.base_url.as_ref();
        self.contexts
            .process_scoped(current, context, base, flags)
            .map(Cow::Owned)
    }

    /// [`Self::scope`] as RDFLib has it. The context of the property applies
    /// on top of one that does not propagate, and both then do. Otherwise that
    /// one ends at each node, but not at a `@set` or `@list` object.
    ///
    /// `is_scoped` tells that `active` is already the context for `element`.
    fn rdflib_scope<'c>(
        &self,
        active: &'c ActiveContext,
        definition: Option<&TermDefinition>,
        element: &JsonObject,
        is_scoped: bool,
    ) -> Expanded<Cow<'c, ActiveContext>> {
        if is_scoped {
            return Ok(Cow::Borrowed(active));
        }
        let is_node = !element.keys().any(|key| {
            let mut keywords = ["@value", "@list", "@set"].iter();
            keywords.any(|keyword| active.is_alias_of(key, keyword))
        });
        if let Some(context) = definition.and_then(|definition| definition.context.as_deref()) {
            if !propagates(context) {
                // It would end at the node that it is for.
                return match is_node {
                    true => Ok(Cow::Borrowed(active)),
                    false => self.property_scoped(active, definition),
                };
            }
            let mut scoped = self.property_scoped(active, definition)?.into_owned();
            scoped.previous = Previous::default();
            return Ok(Cow::Owned(scoped));
        }
        Ok(Cow::Borrowed(match active.previous.get() {
            Some(previous) if is_node => previous,
            _ => active,
        }))
    }

    /// The context for the values of the key `index` in a map, and whether that is
    /// already the one for a node there. RDFLib starts from `node`, the context
    /// of any node in the map.
    pub(super) fn index_scope<'c>(
        &self,
        active: &'c ActiveContext,
        node: Option<&Cow<'c, ActiveContext>>,
        container: Container,
        index: &Key,
    ) -> Expanded<(Cow<'c, ActiveContext>, bool)> {
        if let Some(node) = node {
            let types = match node {
                Cow::Borrowed(_) => active,
                Cow::Owned(node) => node,
            };
            let kind = types.term(index).filter(|_| container.has(Container::TYPE));
            if kind.is_none_or(|definition| definition.context.is_none()) {
                return Ok((Cow::Borrowed(active), false));
            }
            let index = JsonValue::Shared(index.clone());
            return Ok((self.type_scoped(node.clone(), types, &index)?, true));
        }
        let previous = active
            .previous
            .get()
            .filter(|_| container.has(Container::ID) || container.has(Container::TYPE));
        let current = previous.map_or(active, |previous| &**previous);
        if container.has(Container::TYPE)
            && let Some(definition) = current.term(index)
            && let Some(context) = &definition.context
        {
            let base = definition.base_url.as_ref();
            let flags = ProcessFlags::DEFAULT;
            let scoped = self
                .contexts
                .process_scoped(current, context, base, flags)?;
            return Ok((Cow::Owned(scoped), true));
        }
        Ok((Cow::Borrowed(current), true))
    }

    /// The context for the members of `nested`, a value of `@nest`, as RDFLib
    /// has it: the one that a node there would have.
    pub(super) fn rdflib_nest_scope<'c>(
        &self,
        active: &'c ActiveContext,
        nested: &JsonObject,
    ) -> Expanded<Cow<'c, ActiveContext>> {
        let mut current = self.rdflib_scope(active, None, &JsonObject::new(), false)?;
        for (key, value) in nested {
            if active.is_alias_of(key, "@type") {
                current = self.type_scoped(current, active, value)?;
            }
        }
        Ok(current)
    }
}

fn propagates(context: &JsonValue) -> bool {
    let propagate = context
        .as_object()
        .and_then(|context| context.get("@propagate"));
    propagate != Some(&JsonValue::Boolean(false))
}

fn keeps_scope(active: &ActiveContext, element: &JsonObject) -> bool {
    let expands_to = |key: &str, keyword: &str| active.is_alias_of(key, keyword);
    element.keys().any(|key| expands_to(key, "@value"))
        || (element.len() == 1 && element.keys().all(|key| expands_to(key, "@id")))
}
