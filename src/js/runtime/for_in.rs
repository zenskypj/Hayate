use crate::hash::HashSet;

use super::{
    BindingKind, Completion, Expr, JsString, ObjectId, ObjectKind, Realm, RuntimeResult, ScopeId,
    Stmt, Value, array_index,
    parser::{IterationTarget, ParameterPattern},
    primitive_kind, with_default,
};

/// Snapshot names one prototype at a time. Descriptors and prototypes
/// are queried lazily because the loop body can delete or shadow keys.
#[derive(Debug)]
pub(super) struct Enumeration {
    pub(super) object: Option<ObjectId>,
    keys: Vec<JsString>,
    cursor: usize,
    // Own keys of an ordinary object are already unique. Defer hashing
    // until there are prototype keys that could actually be shadowed.
    // The prefix contains just the keys still present when visited.
    first_count: Option<usize>,
    visited: HashSet<JsString>,
}

impl Enumeration {
    pub(super) fn next(&mut self, realm: &mut Realm) -> RuntimeResult<Option<Value>> {
        while let Some(id) = self.object {
            while self.cursor < self.keys.len() {
                let index = self.cursor;
                self.cursor += 1;
                let key = &self.keys[index];
                realm.charge(1)?;
                // Ordinary keys typically remain in insertion order. Check the
                // live slot first. Deletions, reordered indices, symbols and
                // descriptor changes can invalidate the positional hint.
                if let Some(count) = &mut self.first_count
                    && *count == index
                    && realm.objects[id.0].descriptors.is_empty()
                    && realm.objects[id.0]
                        .properties
                        .stored_slot(index)
                        .is_some_and(|(name, _)| name.as_string() == Some(key))
                {
                    *count += 1;
                    return Ok(Some(Value::String(key.clone())));
                }
                if self.first_count.is_none() && self.visited.contains(key) {
                    continue;
                }
                let Some(enumerable) = realm.own_property_enumerability(id, &key.clone().into())?
                else {
                    continue;
                };
                let result = enumerable.then(|| Value::String(key.clone()));
                if let Some(count) = &mut self.first_count {
                    // Compact across deleted names without touching unvisited keys.
                    if *count != index {
                        self.keys.swap(*count, index);
                    }
                    *count += 1;
                } else {
                    self.visited.insert(key.clone());
                }
                if result.is_some() {
                    return Ok(result);
                }
            }
            self.object = if let Some((target, handler)) = realm.proxy_parts(id) {
                match realm.proxy_get_prototype(target, handler)? {
                    Value::Object(prototype) => Some(prototype),
                    _ => None,
                }
            } else {
                realm.objects[id.0].prototype
            };
            if let Some(parent) = self.object {
                let keys = realm.for_in_own_keys(parent)?;
                if !keys.is_empty() {
                    if let Some(count) = self.first_count.take() {
                        self.visited.extend(self.keys.drain(..count));
                    }
                    self.keys = keys;
                    self.cursor = 0;
                }
            }
        }
        Ok(None)
    }
}

impl Realm {
    pub(super) fn for_in_statement(
        &mut self,
        outer: ScopeId,
        target: &IterationTarget,
        input: &Expr,
        body: &Stmt,
        labels: &[u32],
    ) -> RuntimeResult<Completion> {
        let value = self.iteration_input(outer, target, input)?;
        let mut keys = self.enumerate(value)?;

        // `for (const x in o)` reuses one binding slot until a closure in the
        // body captures it; creating a scope per key dominated the loop cost.
        let mut reusable = self.simple_iteration_scope(outer, target)?;
        let mut last = Value::Undefined;
        while let Some(value) = keys.next(self)? {
            let scope = self.iteration_scope_for(outer, target, value, &mut reusable)?;
            match self.execute(scope, body)? {
                Completion::Normal(value) => last = value.unwrap_or(last),
                Completion::Continue(value, label)
                    if label.is_none_or(|label| labels.contains(&label)) =>
                {
                    last = value.unwrap_or(last);
                }
                Completion::Break(value, None) => {
                    return Ok(Completion::Normal(Some(value.unwrap_or(last))));
                }
                completion => return Ok(with_default(completion, last)),
            }
        }
        Ok(Completion::Normal(Some(last)))
    }

    pub(super) fn enumerate(&mut self, value: Value) -> RuntimeResult<Enumeration> {
        let object = match value {
            Value::Object(id) => Some(id),
            Value::Null | Value::Undefined => None,
            value => {
                let prototype =
                    self.intrinsics.primitive_prototypes[primitive_kind(&value).unwrap()];
                let id = self.object(ObjectKind::Boxed(value))?;
                self.objects[id.0].prototype = prototype;
                Some(id)
            }
        };

        let keys = match object {
            Some(id) => self.for_in_own_keys(id)?,
            None => Vec::new(),
        };
        let first_count = object
            .filter(|id| {
                matches!(self.objects[id.0].kind, ObjectKind::Ordinary)
                    && self.global_scope_of(*id).is_none()
            })
            .map(|_| 0);
        Ok(Enumeration {
            first_count,
            object,
            keys,
            cursor: 0,
            visited: HashSet::default(),
        })
    }

    pub(super) fn for_of_statement(
        &mut self,
        outer: ScopeId,
        target: &IterationTarget,
        input: &Expr,
        body: &Stmt,
        labels: &[u32],
    ) -> RuntimeResult<Completion> {
        let iterable = self.iteration_input(outer, target, input)?;
        let mut iterator = self.iterate(iterable)?;
        let mut reusable = self.simple_iteration_scope(outer, target)?;
        let mut last = Value::Undefined;
        while let Some(value) = iterator.next(self)? {
            let completion = self
                .iteration_scope_for(outer, target, value, &mut reusable)
                .and_then(|scope| self.execute(scope, body));
            let completion = match completion {
                Ok(completion) => completion,
                Err(error) => {
                    let _ = iterator.close(self);
                    return Err(error);
                }
            };
            match completion {
                Completion::Normal(value) => last = value.unwrap_or(last),
                Completion::Continue(value, label)
                    if label.is_none_or(|label| labels.contains(&label)) =>
                {
                    last = value.unwrap_or(last);
                }
                Completion::Break(value, None) => {
                    iterator.close(self)?;
                    return Ok(Completion::Normal(Some(value.unwrap_or(last))));
                }
                completion => {
                    iterator.close(self)?;
                    return Ok(with_default(completion, last));
                }
            }
        }
        Ok(Completion::Normal(Some(last)))
    }

    fn iteration_input(
        &mut self,
        outer: ScopeId,
        target: &IterationTarget,
        input: &Expr,
    ) -> RuntimeResult<Value> {
        let scope = self.iteration_input_scope(outer, target)?;
        self.eval(scope, input)
    }

    pub(super) fn iteration_input_scope(
        &mut self,
        outer: ScopeId,
        target: &IterationTarget,
    ) -> RuntimeResult<ScopeId> {
        Ok(match target {
            IterationTarget::Binding(BindingKind::Var, declaration) => {
                self.initialize(outer, BindingKind::Var, std::slice::from_ref(declaration))?;
                outer
            }
            IterationTarget::Binding(kind, declaration) => {
                let scope = self.scope(outer, None)?;
                for name in declaration.pattern.names() {
                    self.bind(scope, name, *kind, None)?;
                }
                scope
            }
            IterationTarget::Assignment(_) => outer,
        })
    }

    /// A reusable scope for `for (let/const x of …)` with a simple name.
    fn simple_iteration_scope(
        &mut self,
        outer: ScopeId,
        target: &IterationTarget,
    ) -> RuntimeResult<Option<(ScopeId, usize)>> {
        let IterationTarget::Binding(kind, declaration) = target else {
            return Ok(None);
        };
        if matches!(kind, BindingKind::Var) {
            return Ok(None);
        }
        let ParameterPattern::Name(name) = &declaration.pattern else {
            return Ok(None);
        };
        let scope = self.scope(outer, None)?;
        self.bind(scope, name, *kind, None)?;
        let index = self.scopes[scope].bindings.get_index_of(name).unwrap_or(0);
        Ok(Some((scope, index)))
    }

    /// Reuses the loop's binding slot until a closure captures it; from then
    /// on each iteration gets its own scope, as the spec requires.
    fn iteration_scope_for(
        &mut self,
        outer: ScopeId,
        target: &IterationTarget,
        value: Value,
        reusable: &mut Option<(ScopeId, usize)>,
    ) -> RuntimeResult<ScopeId> {
        if let Some((scope, index)) = *reusable {
            if !self.scopes[scope].captured {
                if let Some((_, binding)) = self.scopes[scope].bindings.get_index_mut(index) {
                    binding.value = Some(value);
                    return Ok(scope);
                }
            }
            *reusable = None;
        }
        self.iteration_binding(outer, target, value)
    }

    pub(super) fn iteration_binding(
        &mut self,
        outer: ScopeId,
        target: &IterationTarget,
        value: Value,
    ) -> RuntimeResult<ScopeId> {
        Ok(match target {
            IterationTarget::Binding(BindingKind::Var, declaration) => {
                let target = self.scopes[outer].variable_scope;
                self.bind_pattern(outer, target, BindingKind::Var, &declaration.pattern, value)?;
                outer
            }
            IterationTarget::Binding(kind, declaration) => {
                let scope = self.scope(outer, None)?;
                for name in declaration.pattern.names() {
                    self.bind(scope, name, *kind, None)?;
                }
                self.bind_pattern(scope, scope, *kind, &declaration.pattern, value)?;
                scope
            }
            IterationTarget::Assignment(expr) => {
                self.assign_pattern(outer, expr, value)?;
                outer
            }
        })
    }

    pub(super) fn target_kind(&self, id: ObjectId) -> &ObjectKind {
        let mut object = id;
        loop {
            match &self.objects[object.0].kind {
                ObjectKind::Proxy { target, .. } => object = *target,
                kind => return kind,
            }
        }
    }

    fn for_in_own_keys(&mut self, id: ObjectId) -> RuntimeResult<Vec<JsString>> {
        if self.is_proxy(id)
            || matches!(
                self.objects[id.0].kind,
                ObjectKind::ModuleNamespace { .. }
                    | ObjectKind::DomAttributes(_)
                    | ObjectKind::Dataset(_)
                    | ObjectKind::DomCollection(_)
            )
        {
            let keys = self.own_keys(id, false)?;
            return Ok(keys
                .into_iter()
                .filter_map(|key| key.as_string().cloned())
                .collect());
        }
        let entry = &self.objects[id.0];
        // Object.prototype usually terminates the chain with no enumerable
        // names. Never skip a non-terminal object: its own keys can mask
        // enumerable properties further up the chain.
        if entry.prototype.is_none()
            && matches!(entry.kind, ObjectKind::Ordinary)
            && self.global_scope_of(id).is_none()
            && entry
                .descriptors
                .iter()
                .all(|(key, attr)| !attr.enumerable || key.as_string().is_none())
            && entry.properties.keys().all(|key| {
                key.as_string().is_none()
                    || entry
                        .descriptors
                        .get(key.as_ref())
                        .is_some_and(|attr| !attr.enumerable)
            })
        {
            self.charge(1 + entry.properties.len() + entry.descriptors.len())?;
            return Ok(Vec::new());
        }
        let indexed = match &entry.kind {
            ObjectKind::Boxed(Value::String(text)) => text.units().len(),
            ObjectKind::TypedArray(view) => self.view_length(*view),
            ObjectKind::DomTokenList(node) => self.token_count(*node),
            _ => 0,
        };
        let global = if let Some(scope) = self.global_scope_of(id) {
            self.scopes[scope].bindings.len()
        } else {
            0
        };
        self.charge(1 + entry.properties.len() + entry.descriptors.len() + indexed + global)?;
        let entry = &self.objects[id.0];
        let mut keys = Vec::with_capacity(entry.properties.len() + indexed);
        keys.extend(
            entry
                .properties
                .keys()
                .chain(
                    entry
                        .descriptors
                        .keys()
                        .filter(|key| !entry.properties.contains_key(*key))
                        .map(std::borrow::Cow::Borrowed),
                )
                .filter_map(|key| key.as_string().cloned()),
        );
        if let Some(scope) = self.global_scope_of(id) {
            keys.extend(
                self.scopes[scope]
                    .bindings
                    .iter()
                    .filter_map(|(name, binding)| {
                        (binding.kind == BindingKind::Var).then(|| JsString::from(name.as_str()))
                    }),
            );
        }
        keys.extend((0..indexed).map(|index| JsString::from(index.to_string().as_str())));
        match entry.kind {
            ObjectKind::Array(_) | ObjectKind::Boxed(Value::String(_)) => {
                keys.push("length".into())
            }
            ObjectKind::Function(_) | ObjectKind::Native(_) => {
                keys.extend(["length".into(), "name".into()]);
            }
            ObjectKind::Storage(_) => keys.extend(self.enumerable_own_keys(id)),
            _ => (),
        }
        if keys.iter().any(|key| array_index(key.units()).is_some()) {
            keys.sort_by_key(|key| array_index(key.units()).unwrap_or(u32::MAX));
        }
        Ok(keys)
    }
}
