//! Weak targets are internal state, never page-visible properties. Collection
//! only schedules cleanup; user callbacks run at a later host checkpoint.
use std::collections::{HashMap, VecDeque};

use super::{
    Error, ErrorKind, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value, gc::Mark,
    modern::Method, properties::Attributes, symbols::WellKnown,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub(super) enum Target {
    Object(ObjectId),
    Symbol(u64),
}

impl Target {
    pub(super) fn from_value(value: &Value) -> Option<Self> {
        match value {
            Value::Object(id) => Some(Self::Object(*id)),
            Value::Symbol(symbol) => Some(Self::Symbol(symbol.id)),
            _ => None,
        }
    }
}

struct Cell {
    target: Option<Value>,
    held: Value,
    token: Option<Value>,
}

struct Registry {
    callback: Value,
    cells: Vec<Cell>,
    cleared: Vec<Cell>,
    queued: bool,
}

#[derive(Default)]
pub(super) struct State {
    refs: HashMap<ObjectId, Option<Value>>,
    registries: HashMap<ObjectId, Registry>,
    pub(super) prototypes: [Option<ObjectId>; 2],
    kept: HashMap<Target, Value>,
    pub(super) pending: VecDeque<ObjectId>,
}

impl State {
    fn keep(&mut self, target: Value) {
        if let Some(key) = Target::from_value(&target) {
            self.kept.insert(key, target);
        }
    }

    pub(super) fn clear_kept(&mut self) {
        self.kept.clear();
    }

    pub(super) fn discard_jobs(&mut self) {
        self.pending.clear();
        for registry in self.registries.values_mut() {
            registry.queued = false;
        }
        self.clear_kept();
    }

    pub(super) fn trace_roots(&self, mark: &mut Mark) {
        for id in self.prototypes.into_iter().flatten() {
            mark.object(id);
        }
        for value in self.kept.values() {
            mark.value(value);
        }
        for id in &self.pending {
            mark.object(*id);
        }
    }

    pub(super) fn trace_object(&self, id: ObjectId, mark: &mut Mark) {
        if let Some(registry) = self.registries.get(&id) {
            mark.value(&registry.callback);
            for cell in registry.cells.iter().chain(&registry.cleared) {
                mark.value(&cell.held);
            }
        }
    }

    pub(super) fn heap_cost(&self) -> usize {
        self.registries
            .values()
            .map(|registry| registry.cells.len() + registry.cleared.len())
            .sum()
    }

    pub(super) fn sweep(&mut self, mark: &Mark) {
        self.refs.retain(|id, _| mark.live_object(*id));
        self.registries.retain(|id, _| mark.live_object(*id));
        for target in self.refs.values_mut() {
            if target.as_ref().is_some_and(|value| !mark.live_value(value)) {
                *target = None;
            }
        }
        for (&id, registry) in &mut self.registries {
            for cell in &mut registry.cleared {
                if cell
                    .token
                    .as_ref()
                    .is_some_and(|value| !mark.live_value(value))
                {
                    cell.token = None;
                }
            }
            // Partition once per collection. Cleanup can then pop in O(1),
            // without rescanning a large prefix of still-live registrations.
            let cleared = &mut registry.cleared;
            registry.cells.retain_mut(|cell| {
                if cell
                    .token
                    .as_ref()
                    .is_some_and(|value| !mark.live_value(value))
                {
                    cell.token = None;
                }
                if cell
                    .target
                    .as_ref()
                    .is_some_and(|value| !mark.live_value(value))
                {
                    cleared.push(Cell {
                        target: None,
                        held: std::mem::replace(&mut cell.held, Value::Undefined),
                        token: cell.token.take(),
                    });
                    false
                } else {
                    true
                }
            });
            if !registry.queued && !registry.cleared.is_empty() {
                registry.queued = true;
                self.pending.push_back(id);
            }
        }
    }
}

impl Realm {
    pub(super) fn install_weak_references(&mut self) {
        for (index, name, method, methods) in [
            (
                0,
                "WeakRef",
                Method::WeakRef,
                vec![("deref", 0, Method::WeakDeref)],
            ),
            (
                1,
                "FinalizationRegistry",
                Method::FinalizationRegistry,
                vec![
                    ("register", 2, Method::FinalizationRegister),
                    ("unregister", 1, Method::FinalizationUnregister),
                ],
            ),
        ] {
            let prototype = self.builtin(ObjectKind::Ordinary);
            let constructor = self.function_builtin(name, 1, Native::Modern(method));
            self.link_constructor(constructor, prototype);
            self.objects[constructor.0]
                .descriptors
                .insert("prototype".into(), Attributes::data(false, false, false));
            self.symbol_property(
                prototype,
                self.symbol_key(WellKnown::ToStringTag),
                Value::String(name.into()),
                Attributes::data(false, false, true),
            );
            for (name, length, method) in methods {
                let function = self.function_builtin(name, length, Native::Modern(method));
                self.install_builtin_method(prototype, name, function);
            }
            self.weak_refs.prototypes[index] = Some(prototype);
            self.define_global(name, constructor);
        }
    }

    pub(super) fn construct_weak_reference(
        &mut self,
        method: Method,
        new_target: ObjectId,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let value = arguments.into_iter().next().unwrap_or(Value::Undefined);
        let registry = matches!(method, Method::FinalizationRegistry);
        if registry {
            if !self.callable(&value) {
                return Err(
                    Error::new(ErrorKind::Type, "cleanup callback must be callable").into(),
                );
            }
        } else if !self.can_hold_weak_key(&value) {
            return Err(Error::new(ErrorKind::Type, "invalid WeakRef target").into());
        }
        // Validate the target/callback before observing newTarget.prototype.
        let prototype = self.read_property(&Value::Object(new_target), &"prototype".into())?;
        let prototype = match prototype {
            Value::Object(id) => Some(id),
            _ => self.weak_refs.prototypes[usize::from(registry)],
        };
        let id = self.object(ObjectKind::Ordinary)?;
        self.objects[id.0].prototype = prototype;
        if registry {
            self.weak_refs.registries.insert(
                id,
                Registry {
                    callback: value,
                    cells: Vec::new(),
                    cleared: Vec::new(),
                    queued: false,
                },
            );
        } else {
            self.weak_refs.keep(value.clone());
            self.weak_refs.refs.insert(id, Some(value));
        }
        Ok(Value::Object(id))
    }

    pub(super) fn weak_reference_native(
        &mut self,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let Value::Object(id) = receiver else {
            return Err(Error::new(ErrorKind::Type, "invalid weak reference receiver").into());
        };
        if matches!(method, Method::WeakDeref) {
            let Some(target) = self.weak_refs.refs.get(&id).cloned() else {
                return Err(Error::new(ErrorKind::Type, "invalid WeakRef receiver").into());
            };
            if let Some(target) = target {
                self.weak_refs.keep(target.clone());
                return Ok(target);
            }
            return Ok(Value::Undefined);
        }
        if !self.weak_refs.registries.contains_key(&id) {
            return Err(
                Error::new(ErrorKind::Type, "invalid FinalizationRegistry receiver").into(),
            );
        }
        let argument = |index| arguments.get(index).cloned().unwrap_or(Value::Undefined);
        if matches!(method, Method::FinalizationRegister) {
            let target = argument(0);
            let held = argument(1);
            let token = argument(2);
            if !self.can_hold_weak_key(&target) || target == held {
                return Err(Error::new(
                    ErrorKind::Type,
                    "invalid finalization target or held value",
                )
                .into());
            }
            if token != Value::Undefined && !self.can_hold_weak_key(&token) {
                return Err(Error::new(ErrorKind::Type, "invalid unregister token").into());
            }
            self.allocate()?;
            self.weak_refs
                .registries
                .get_mut(&id)
                .unwrap()
                .cells
                .push(Cell {
                    target: Some(target),
                    held,
                    token: (token != Value::Undefined).then_some(token),
                });
            Ok(Value::Undefined)
        } else {
            let token = argument(0);
            if !self.can_hold_weak_key(&token) {
                return Err(Error::new(ErrorKind::Type, "invalid unregister token").into());
            }
            let registry = self.weak_refs.registries.get_mut(&id).unwrap();
            let before = registry.cells.len() + registry.cleared.len();
            registry
                .cells
                .retain(|cell| cell.token.as_ref() != Some(&token));
            registry
                .cleared
                .retain(|cell| cell.token.as_ref() != Some(&token));
            let removed = before - registry.cells.len() - registry.cleared.len();
            self.allocations = self.allocations.saturating_sub(removed);
            Ok(Value::Boolean(removed != 0))
        }
    }

    pub(super) fn run_finalization_cleanup(&mut self, id: ObjectId) -> RuntimeResult<()> {
        self.cap_task_budget(std::time::Duration::from_secs(2));
        let Some(registry) = self.weak_refs.registries.get_mut(&id) else {
            return Ok(());
        };
        registry.queued = false;
        loop {
            let Some(registry) = self.weak_refs.registries.get_mut(&id) else {
                return Ok(());
            };
            let Some(cell) = registry.cleared.pop() else {
                return Ok(());
            };
            let callback = registry.callback.clone();
            self.allocations = self.allocations.saturating_sub(1);
            // Remove before delivery: throwing must never deliver the same cell twice.
            if let Err(error) = self.call(callback, Value::Undefined, vec![cell.held]) {
                if let Some(registry) = self.weak_refs.registries.get_mut(&id)
                    && !registry.queued
                    && !registry.cleared.is_empty()
                {
                    registry.queued = true;
                    self.weak_refs.pending.push_back(id);
                }
                return Err(error);
            }
        }
    }
}
