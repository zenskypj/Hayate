//! Immutable declaration work shared by calls to the same function AST.
//!
//! Plans retain no live JavaScript objects or environment IDs. A weak
//! AST identity prevents the cache from keeping discarded functions alive.

use crate::hash::HashSet;
use std::{
    cell::{Cell, OnceCell},
    mem::size_of,
    rc::Rc,
    sync::{Arc, Weak},
};

use crate::hash::IndexMap;

use super::{
    BindingKind, Closure, Error, ErrorKind, Function, ParameterPattern, Realm, RuntimeResult,
    ScopeId, Stmt, Value, bytecode::Program, parser,
};

const MAX_CACHED_FUNCTIONS: usize = 2048;
const MAX_PLAN_BYTES: usize = 4 * 1024 * 1024;

#[derive(Default)]
pub(super) struct FunctionPlans {
    entries: IndexMap<usize, CachedPlan>,
    bytes: usize,
}

struct CachedPlan {
    function: Weak<Function>,
    plan: Rc<FunctionPlan>,
    bytes: usize,
}

pub(super) struct FunctionPlan {
    program: Option<Program>,
    /// Functions that also need an environment are compiled on the second
    /// call. Most of them are module or component setup and run once.
    scoped: OnceCell<Option<Box<Program>>>,
    called: Cell<bool>,
    pub(super) parameter_names: Box<[String]>,
    pub(super) defaults: bool,
    pub(super) arguments_object: bool,
    pub(super) variables: Box<[String]>,
    lexicals: Box<[Lexical]>,
    declarations: Box<[Declaration]>,
}

struct Lexical {
    name: String,
    kind: BindingKind,
    conflict: bool,
}

enum Declaration {
    Lexical(usize),
    Function(usize),
}

impl FunctionPlans {
    pub(super) fn prepare(&mut self, function: &Arc<Function>) -> Rc<FunctionPlan> {
        let key = Arc::as_ptr(function) as usize;
        if let Some(entry) = self.entries.get(&key)
            // A retained Weak keeps the allocation address unique, even
            // after the final strong reference dies. The input Arc is live.
            && std::ptr::eq(entry.function.as_ptr(), Arc::as_ptr(function))
        {
            return Rc::clone(&entry.plan);
        }

        self.insert(function, FunctionPlan::new(function))
    }

    pub(super) fn insert(
        &mut self,
        function: &Arc<Function>,
        plan: FunctionPlan,
    ) -> Rc<FunctionPlan> {
        self.retain(function, Rc::new(plan))
    }

    /// Count a plan's current size against the cache, replacing its entry.
    pub(super) fn retain(
        &mut self,
        function: &Arc<Function>,
        plan: Rc<FunctionPlan>,
    ) -> Rc<FunctionPlan> {
        let key = Arc::as_ptr(function) as usize;
        let bytes = plan.retained_bytes() + size_of::<(usize, CachedPlan)>();
        if bytes > MAX_PLAN_BYTES {
            return plan;
        }
        if self.entries.len() >= MAX_CACHED_FUNCTIONS
            || self.bytes.saturating_add(bytes) > MAX_PLAN_BYTES
        {
            self.entries.retain(|_, entry| {
                if entry.function.strong_count() == 0 {
                    self.bytes -= entry.bytes;
                    false
                } else {
                    true
                }
            });
        }
        while self.entries.len() >= MAX_CACHED_FUNCTIONS
            || self.bytes.saturating_add(bytes) > MAX_PLAN_BYTES
        {
            let (_, evicted) = self.entries.shift_remove_index(0).unwrap();
            self.bytes -= evicted.bytes;
        }
        if let Some(previous) = self.entries.insert(
            key,
            CachedPlan {
                function: Arc::downgrade(function),
                plan: Rc::clone(&plan),
                bytes,
            },
        ) {
            self.bytes -= previous.bytes;
        }
        self.bytes += bytes;
        plan
    }
}

impl FunctionPlan {
    pub(super) fn new(function: &Function) -> Self {
        let mut parameter_names = Vec::new();
        for parameter in &function.parameters {
            parameter.collect_names(&mut parameter_names);
        }
        if let Some(rest) = &function.rest {
            rest.collect_names(&mut parameter_names);
        }
        let defaults = function
            .parameters
            .iter()
            .any(|parameter| !parameter.is_simple())
            || function
                .rest
                .as_ref()
                .is_some_and(|rest| !matches!(rest, ParameterPattern::Name(_)));
        let arguments_object = function.needs_arguments && !parameter_names.contains(&"arguments");
        let parameter_names = parameter_names.into_iter().map(str::to_owned).collect();

        let mut variable_names = Vec::new();
        if function.strict {
            parser::collect_strict_var_names(&function.body, &mut variable_names);
        } else {
            parser::collect_var_names(&function.body, &mut variable_names);
        }
        let mut variable_set = HashSet::default();
        let variables: Box<[String]> = variable_names
            .into_iter()
            .filter(|name| variable_set.insert(*name))
            .map(str::to_owned)
            .collect();

        let mut lexical_set = HashSet::default();
        let mut lexicals = Vec::new();
        let mut declarations = Vec::new();
        for (index, statement) in function.body.iter().enumerate() {
            match statement {
                Stmt::Bindings(kind @ (BindingKind::Let | BindingKind::Const), bindings) => {
                    for name in bindings.iter().flat_map(|binding| binding.pattern.names()) {
                        let conflict = !lexical_set.insert(name) || variable_set.contains(name);
                        declarations.push(Declaration::Lexical(lexicals.len()));
                        lexicals.push(Lexical {
                            name: name.to_owned(),
                            kind: *kind,
                            conflict,
                        });
                    }
                }
                Stmt::Function(_) => declarations.push(Declaration::Function(index)),
                _ => {}
            }
        }
        Self {
            program: Program::compile(function, &variables, false),
            scoped: OnceCell::new(),
            called: Cell::new(false),
            parameter_names,
            defaults,
            arguments_object,
            variables,
            lexicals: lexicals.into_boxed_slice(),
            declarations: declarations.into_boxed_slice(),
        }
    }

    /// The program for this call. The flag reports a new allocation in the plan.
    pub(super) fn program(&self, function: &Function) -> (Option<&Program>, bool) {
        if self.program.is_some() || !self.called.replace(true) {
            return (self.program.as_ref(), false);
        }
        let compiled = self.scoped.get().is_none();
        let program = self
            .scoped
            .get_or_init(|| Program::compile(function, &self.variables, true).map(Box::new))
            .as_deref();
        (program, compiled && program.is_some())
    }

    #[cfg(test)]
    pub(super) fn into_program(self) -> Option<Program> {
        self.program
    }

    /// The program without an environment of its own, if there is one.
    pub(super) fn slot_program(&self) -> Option<&Program> {
        self.program.as_ref()
    }

    // Budget retained plan contents, including owned string capacity. This is
    // not a process-wide memory limit or an allocator-overhead measurement.
    pub(super) fn retained_bytes(&self) -> usize {
        size_of::<Self>()
            + self.program.as_ref().map_or(0, Program::retained_bytes)
            + self
                .scoped
                .get()
                .and_then(Option::as_deref)
                .map_or(0, |program| size_of::<Program>() + program.retained_bytes())
            + self.parameter_names.len() * size_of::<String>()
            + self
                .parameter_names
                .iter()
                .map(String::capacity)
                .sum::<usize>()
            + self.variables.len() * size_of::<String>()
            + self.variables.iter().map(String::capacity).sum::<usize>()
            + self.lexicals.len() * size_of::<Lexical>()
            + self
                .lexicals
                .iter()
                .map(|binding| binding.name.capacity())
                .sum::<usize>()
            + self.declarations.len() * size_of::<Declaration>()
    }
}

impl Realm {
    pub(super) fn instantiate_function(
        &mut self,
        scope: ScopeId,
        function: &Function,
        plan: &FunctionPlan,
    ) -> RuntimeResult<()> {
        // Keep errors in source order, before creating any body bindings. The
        // current parameter environment is checked on every invocation.
        for lexical in &plan.lexicals {
            if lexical.conflict
                || self.scopes[scope]
                    .bindings
                    .get(&lexical.name)
                    .is_some_and(|binding| !binding.deletable)
            {
                return Err(Error::new(
                    ErrorKind::Syntax,
                    format!("duplicate declaration of {}", lexical.name),
                )
                .into());
            }
        }
        for name in &plan.variables {
            if self.scopes[scope]
                .bindings
                .get(name)
                .is_some_and(|binding| binding.kind != BindingKind::Var)
            {
                return Err(Error::new(
                    ErrorKind::Syntax,
                    format!("duplicate declaration of {name}"),
                )
                .into());
            }
        }
        for name in &plan.variables {
            if !self.scopes[scope].bindings.contains_key(name) {
                self.bind(scope, name, BindingKind::Var, Some(Value::Undefined))?;
            }
        }
        // Function creation may capture the scope. Preserve its ordering with
        // lexical initialization instead of grouping declarations by kind.
        for declaration in &plan.declarations {
            match declaration {
                Declaration::Lexical(index) => {
                    let lexical = &plan.lexicals[*index];
                    self.bind(scope, &lexical.name, lexical.kind, None)?;
                }
                Declaration::Function(index) => {
                    let Stmt::Function(function) = &function.body[*index] else {
                        unreachable!("function plan points to a function declaration")
                    };
                    let name = function.name.as_deref().unwrap();
                    let closure = self.function_object(Closure {
                        function: Arc::clone(function),
                        scope,
                    })?;
                    if let Some(binding) = self.scopes[scope].bindings.get_mut(name) {
                        binding.value = Some(closure);
                    } else {
                        self.bind(scope, name, BindingKind::Var, Some(closure))?;
                    }
                }
            }
        }
        Ok(())
    }
}
