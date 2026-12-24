//! Module evaluation. A back edge within a component must not wait for the
//! component itself. Other importers observe the completion of its root, even
//! after a synchronous member has already returned.
use super::{
    Error, ErrorKind, Fault, HashMap, HashSet, ModuleId, Modules, Native, ObjectId, ObjectKind,
    Realm, RuntimeResult, State, Value,
};
use crate::js::parser::FunctionKind;
use std::{collections::BTreeMap, sync::Arc};

#[derive(Default)]
struct Traversal {
    path: Vec<ModuleId>,
    // Discovery index and earliest reachable index for each active vertex.
    active: HashMap<ModuleId, (usize, usize)>,
    next: usize,
}

pub(super) struct Import {
    pub(super) promise: ObjectId,
    pub(super) module: ModuleId,
    pub(super) deferred: bool,
    pub(super) dependencies: Vec<ModuleId>,
}

impl Modules {
    // Deferred imports only start transitive dependencies with top-level
    // await. A synchronous dependency of such a module runs in its usual order.
    fn gather_async(
        &self,
        id: ModuleId,
        visited: &mut HashSet<ModuleId>,
        result: &mut Vec<ModuleId>,
    ) {
        if !visited.insert(id) {
            return;
        }
        let unit = &self.units[id];
        if unit.has_await {
            result.push(id);
        } else {
            for &(dep, _) in &unit.dependencies {
                self.gather_async(dep, visited, result);
            }
        }
    }

    pub(super) fn evaluation_targets(&self, id: ModuleId, deferred: bool) -> Vec<ModuleId> {
        if !deferred {
            return vec![id];
        }
        let mut targets = Vec::new();
        self.gather_async(id, &mut HashSet::default(), &mut targets);
        targets
    }

    pub(super) fn ready_for_sync(&self, id: ModuleId, visited: &mut HashSet<ModuleId>) -> bool {
        if !visited.insert(id) {
            return true;
        }
        let unit = &self.units[id];
        match unit.state {
            State::Ready => {
                !unit.has_await
                    && unit
                        .dependencies
                        .iter()
                        .all(|&(dep, _)| self.ready_for_sync(dep, visited))
            }
            State::Evaluated | State::Failed(_) => true,
            State::Evaluating | State::Awaiting | State::Waiting(_) => false,
        }
    }

    pub(super) fn completed(&self, id: ModuleId) -> RuntimeResult<bool> {
        let root = self.units[id].cycle_root;
        match &self.units[root].state {
            State::Failed(error) => Err(error.clone()),
            State::Evaluated => Ok(true),
            _ => Ok(false),
        }
    }
}

impl Realm {
    pub(super) fn evaluate_module(&mut self, id: ModuleId) -> RuntimeResult<()> {
        let mut traversal = Traversal::default();
        if let Err(fault) = self.visit_module(id, &mut traversal) {
            for member in traversal.path {
                self.modules.units[member].state = State::Failed(fault.clone());
            }
            return Err(fault);
        }
        Ok(())
    }

    fn visit_module(&mut self, id: ModuleId, dfs: &mut Traversal) -> RuntimeResult<()> {
        let unit = &self.modules.units[id];
        if !unit.linked {
            return Err(Error::new(ErrorKind::Type, "module graph did not finish linking").into());
        }
        match &unit.state {
            State::Failed(fault) => return Err(fault.clone()),
            State::Ready => {}
            _ => return self.modules.completed(id).map(|_| ()),
        }
        if dfs.path.len() >= super::MAX_MODULE_DEPTH {
            return Err(Error::new(ErrorKind::Limit, "module evaluation depth exceeded").into());
        }
        dfs.active.insert(id, (dfs.next, dfs.next));
        dfs.next += 1;
        dfs.path.push(id);
        self.modules.units[id].state = State::Evaluating;
        let mut pending = HashSet::default();
        for (dep, deferred) in self.modules.units[id].dependencies.clone() {
            for target in self.modules.evaluation_targets(dep, deferred) {
                self.visit_module(target, dfs)?;
                let dep = if let Some(&(_, low)) = dfs.active.get(&target) {
                    let parent = dfs.active.get_mut(&id).unwrap();
                    parent.1 = parent.1.min(low);
                    target
                } else {
                    self.modules.units[target].cycle_root
                };
                match &self.modules.units[dep].state {
                    State::Failed(fault) => return Err(fault.clone()),
                    State::Awaiting | State::Waiting(_) if pending.insert(dep) => {
                        self.modules.units[dep].parents.push(id);
                    }
                    _ => {}
                }
            }
        }
        self.modules.units[id].order = self.modules.next_order;
        self.modules.next_order += 1;
        if pending.is_empty() {
            self.run_module_body(id)?;
        } else {
            self.modules.units[id].state = State::Waiting(pending.len());
        }
        let (index, low) = dfs.active[&id];
        if index == low {
            while let Some(member) = dfs.path.pop() {
                dfs.active.remove(&member);
                self.modules.units[member].cycle_root = id;
                if member == id {
                    break;
                }
            }
        }
        Ok(())
    }

    fn run_module_body(&mut self, id: ModuleId) -> RuntimeResult<()> {
        let unit = &self.modules.units[id];
        let scope = unit.scope;
        let body = Arc::clone(&unit.body);
        if !unit.has_await {
            self.modules.units[id].state = State::Evaluating;
            self.execute_list(scope, &body)?;
            self.modules.units[id].state = State::Evaluated;
            return Ok(());
        }
        self.modules.units[id].state = State::Awaiting;
        let completion = self.host_promise()?;
        let on_success = self.object(ObjectKind::Native(Native::ModuleComplete(id, false)))?;
        let on_failure = self.object(ObjectKind::Native(Native::ModuleComplete(id, true)))?;
        self.observe_host_promise(
            completion,
            Value::Object(on_success),
            Value::Object(on_failure),
        )?;
        self.start_resumable_body(scope, body, FunctionKind::Async, Some(completion))?;
        Ok(())
    }

    /// Resume eligible ancestors in their original evaluation order. A parent
    /// with multiple dependencies runs once, after all have fulfilled.
    pub(in crate::js::runtime) fn module_completed(
        &mut self,
        id: ModuleId,
        rejected: bool,
        value: Value,
    ) -> RuntimeResult<Value> {
        if !matches!(self.modules.units[id].state, State::Awaiting) {
            return Ok(Value::Undefined);
        }
        let mut done = vec![(id, rejected.then_some(Fault::Throw(value)))];
        let mut ready = BTreeMap::new();
        loop {
            while let Some((id, failure)) = done.pop() {
                self.modules.units[id].state = match &failure {
                    None => State::Evaluated,
                    Some(fault) => State::Failed(fault.clone()),
                };
                for parent in std::mem::take(&mut self.modules.units[id].parents) {
                    let unit = &mut self.modules.units[parent];
                    if let State::Waiting(n) = &mut unit.state {
                        if let Some(fault) = &failure {
                            unit.state = State::Failed(fault.clone());
                            done.push((parent, failure.clone()));
                        } else {
                            *n -= 1;
                            if *n == 0 {
                                ready.insert(unit.order, parent);
                            }
                        }
                    }
                }
            }
            let Some((_, next)) = ready.pop_first() else {
                break;
            };
            if !matches!(self.modules.units[next].state, State::Waiting(0)) {
                continue;
            }
            match self.run_module_body(next) {
                Err(fault) => done.push((next, Some(fault))),
                Ok(()) if matches!(self.modules.units[next].state, State::Evaluated) => {
                    done.push((next, None))
                }
                Ok(()) => {}
            }
        }
        let imports = std::mem::take(&mut self.modules.waiting);
        for import in imports {
            self.resolve_import(import)?;
        }
        Ok(Value::Undefined)
    }

    pub(super) fn resolve_import(&mut self, import: Import) -> RuntimeResult<()> {
        let mut complete = true;
        for &dep in &import.dependencies {
            match self.modules.completed(dep) {
                Ok(finished) => complete &= finished,
                Err(fault) => return self.settle_host_promise(import.promise, Err(fault)),
            }
        }
        if !complete {
            self.modules.waiting.push(import);
            return Ok(());
        }
        let namespace = self
            .module_namespace_for(import.module, import.deferred)
            .map(Value::Object);
        self.settle_host_promise(import.promise, namespace)
    }
}
