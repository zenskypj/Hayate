//! A small, portable interpreter for ordinary functions.
//! A plan holds only instructions, literal values, names and syntax. No
//! executable memory, object IDs, cached getter results or global slots are
//! retained. Compilation is all-or-nothing, before execution has observable
//! effects. Bindings live in operand slots unless nested functions or syntax
//! left to the tree evaluator can name them; only those get an environment.
mod free;
mod numeric;
#[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64", not(miri)))]
pub(super) use numeric::Kernel;
mod scan;

use crate::hash::HashSet;
use std::{cell::Cell, mem::size_of, sync::Arc};

use super::{
    BindingKind, Completion, ErrorKind, Expr, Fault, Function, JsString, ObjectId, ObjectKind,
    Operand, ParameterPattern, PropertyKey, Realm, RuntimeResult, ScopeId, Stmt, Value,
    gc::LoopBoundary,
    logical_needs_right,
    parser::{
        AssignmentMode, ChainPart, Declarator, FunctionKind, IterationTarget, Parameter, Property,
        Template,
    },
};
use free::{Exit, Free};

const MAX_CODE: usize = 3072;
const MAX_LOCALS: usize = 256;
const MAX_DEPTH: usize = 96;
/// Each pass moves at least one more binding out of the operand slots.
const MAX_PASSES: usize = 8;

pub(super) struct Program {
    table: Option<Arc<numeric::Table>>,
    code: Box<[Instruction]>,
    parameters: usize,
    arguments_slot: Option<usize>,
    rest_slot: Option<usize>,
    locals: usize,
    names: Box<[String]>,
    /// Some code resolves names or `this` through this call's environment.
    scoped: bool,
    arrow: bool,
    /// Syntax retained for the tree evaluator, counted in nodes.
    nodes: usize,
}

enum WriteLocation {
    Ordinary(super::Reference),
    Typed(super::binary::View, usize),
}

#[derive(Clone, Copy)]
enum Initial {
    Uninitialized,
    Undefined,
    Slot(usize),
}

/// A statement executed by the tree evaluator, with the bytecode that
/// continues after each abrupt completion leaving it.
struct Region {
    statement: Stmt,
    exits: Vec<(Exit, usize)>,
}

struct Method {
    key: PropertyKey,
    property: Property,
}

enum Instruction {
    Constant(Value),
    This,
    Load(usize),
    Store(usize),
    Update(usize, bool, bool),
    Outer(usize, bool),
    Read(Option<PropertyKey>, usize, bool, Cell<usize>),
    ReadPrivate(usize, bool),
    TypeofOuter(usize),
    Bind(usize, BindingKind, Initial),
    Initialize(usize, BindingKind),
    Object(usize),
    Define(PropertyKey),
    Key,
    DefineComputed,
    Prototype,
    CopyProperties,
    DefineMethod(Box<Method>),
    Closure(Arc<Function>, Option<JsString>),
    Declare(Arc<Function>),
    RegExp(Box<super::regexp::Pattern>),
    Text,
    Concat(Arc<Template>),
    Eval(Box<Expr>, Option<Box<str>>),
    Exec(Box<Region>),
    Enumerate,
    NextKey(usize, usize),
    EndKeys,
    Case(usize),
    Throw,
    Try(usize, bool),
    /// Restore handler and enumeration depths before leaving their blocks.
    Unwind(usize, usize),
    Rethrow,
    WriteTarget(Option<JsString>, usize, bool),
    NameTarget(usize, bool),
    PrivateTarget(usize, bool),
    DropTarget,
    Step(bool, bool, AssignmentMode),
    Write(AssignmentMode),
    Delete(usize, bool),
    Call(usize, usize),
    Construct(usize, usize),
    BeginList,
    Append,
    Spread,
    ListArray,
    ListCall(usize),
    ListConstruct(usize),
    Array(u32),
    Element(u32),
    Unary(&'static str),
    Binary(&'static str),
    Copy,
    /// Require an object-coercible value before reading a pattern.
    Coercible,
    /// Replace an iterable with its first values, the first one on top.
    Unpack(usize),
    Pop,
    Jump(usize),
    EnterLoop(usize),
    /// A back edge whose body may allocate, with its loop nesting depth.
    Back(usize, usize),
    NumericBackEdge(Box<numeric::Site>),
    ScanBackEdge(Box<scan::Scan>),
    WhenFalse(usize),
    WhenDefined(usize),
    /// Leave an optional chain, dropping the reference receiver if present.
    WhenNullish(usize, bool),
    UnlessNumber(usize, f64, usize),
    ShortCircuit(&'static str, usize),
    Return,
}

#[derive(Default)]
struct Branches {
    labels: Vec<u32>,
    only_label: bool,
    switch: bool,
    breaks: Vec<usize>,
    continues: Vec<usize>,
    handlers: usize,
    enumerations: usize,
    finalizers: usize,
}

struct Local<'a> {
    name: &'a str,
    slot: usize,
    /// Lexical uses before the declaration are left to a real environment.
    ready: bool,
    constant: bool,
    lexical: bool,
}

#[derive(Clone, Copy)]
struct Finalizer<'a> {
    body: &'a [Stmt],
    locals: usize,
    loops: usize,
    handlers: usize,
    enumerations: usize,
}

struct Compiler<'a> {
    fallback: bool,
    arrow: bool,
    /// Identities of the declared names which need a real binding.
    captured: HashSet<*const u8>,
    changed: bool,
    scoped: bool,
    nodes: usize,
    region_names: HashSet<&'a str>,
    locals: Vec<Local<'a>>,
    next: usize,
    slots: usize,
    code: Vec<Instruction>,
    names: Vec<String>,
    loops: Vec<Branches>,
    loop_depth: usize,
    finalizers: Vec<Finalizer<'a>>,
    handlers: usize,
    enumerations: usize,
}

const ARGUMENTS: &str = "arguments";

fn ungroup(mut expression: &Expr) -> &Expr {
    while let Expr::Group(inner) = expression {
        expression = inner;
    }
    expression
}

impl Program {
    /// With `fallback`, unsupported syntax runs in the tree evaluator with a
    /// real environment. Otherwise the whole function must fit in slots.
    pub(super) fn compile(
        function: &Function,
        variables: &[String],
        fallback: bool,
    ) -> Option<Self> {
        if function.kind != FunctionKind::Ordinary
            || function.parameters.len() + variables.len() > MAX_LOCALS
            || function.body.len() > MAX_CODE
        {
            return None;
        }
        let mut captured = HashSet::default();
        for _ in 0..MAX_PASSES {
            let mut compiler = Compiler {
                fallback,
                arrow: function.arrow,
                captured,
                changed: false,
                scoped: false,
                nodes: 0,
                region_names: HashSet::default(),
                locals: Vec::new(),
                next: 0,
                slots: 0,
                code: Vec::new(),
                names: Vec::new(),
                loops: Vec::new(),
                loop_depth: 0,
                finalizers: Vec::new(),
                handlers: 0,
                enumerations: 0,
            };
            let slots = compiler.function(function, variables);
            if compiler.changed {
                captured = compiler.captured;
                continue;
            }
            let (arguments_slot, rest_slot) = slots?;
            return Some(Self {
                table: numeric::Table::parse(&compiler.code),
                code: compiler.code.into_boxed_slice(),
                parameters: function.parameters.len(),
                arguments_slot,
                rest_slot,
                locals: compiler.slots,
                names: compiler.names.into_boxed_slice(),
                scoped: compiler.scoped,
                arrow: function.arrow,
                nodes: compiler.nodes,
            });
        }
        None
    }

    pub(super) fn retained_bytes(&self) -> usize {
        self.table.as_ref().map_or(0, |t| t.retained_bytes())
            + self.code.len() * size_of::<Instruction>()
            + self
                .code
                .iter()
                .map(|op| match op {
                    Instruction::NumericBackEdge(site) => site.retained_bytes(),
                    Instruction::ScanBackEdge(_) => size_of::<scan::Scan>(),
                    _ => 0,
                })
                .sum::<usize>()
            + self.nodes * size_of::<Expr>()
            + self.names.len() * size_of::<String>()
            + self.names.iter().map(String::capacity).sum::<usize>()
    }
}

impl<'a> Compiler<'a> {
    fn function(
        &mut self,
        function: &'a Function,
        variables: &'a [String],
    ) -> Option<(Option<usize>, Option<usize>)> {
        use Instruction::*;
        // Arguments arrive at the bottom of the operand stack. Reserve their
        // slots before any pattern allocates one.
        let simple =
            function.rest.is_none() && function.parameters.iter().all(Parameter::is_simple);
        self.next = function.parameters.len();
        self.slots = self.next;
        let mut names = HashSet::default();
        let mut bound = Vec::new();
        for (index, parameter) in function.parameters.iter().enumerate() {
            for name in parameter.pattern.names() {
                if !names.insert(name) {
                    return None;
                }
                let direct = matches!(parameter.pattern, ParameterPattern::Name(_));
                if self.captured.contains(&name.as_ptr()) {
                    self.scoped = true;
                    bound.push((
                        name,
                        if simple {
                            Initial::Slot(index)
                        } else {
                            Initial::Uninitialized
                        },
                    ));
                } else {
                    let slot = if direct { index } else { self.slot()? };
                    self.declare(name, slot, simple);
                }
            }
        }
        let mut rest_slot = None;
        if let Some(rest) = &function.rest {
            let slot = self.slot()?;
            rest_slot = Some(slot);
            let direct = matches!(rest, ParameterPattern::Name(_));
            for name in rest.names() {
                if !names.insert(name) {
                    return None;
                }
                if self.captured.contains(&name.as_ptr()) {
                    self.scoped = true;
                    bound.push((name, Initial::Uninitialized));
                } else {
                    let slot = if direct { slot } else { self.slot()? };
                    self.declare(name, slot, false);
                }
            }
        }
        let mut arguments_slot = None;
        if function.needs_arguments && !function.arrow && names.insert(ARGUMENTS) {
            let slot = self.slot()?;
            arguments_slot = Some(slot);
            if self.captured.contains(&ARGUMENTS.as_ptr()) {
                self.scoped = true;
                bound.push((ARGUMENTS, Initial::Slot(slot)));
            } else {
                self.declare(ARGUMENTS, slot, true);
            }
        }
        for (name, initial) in bound {
            let index = self.name(name);
            self.emit(Bind(index, BindingKind::Var, initial));
        }
        if !simple {
            for (index, parameter) in function.parameters.iter().enumerate() {
                self.emit(Load(index));
                self.pattern_element(parameter, BindingKind::Var, 0)?;
            }
            if let (Some(rest), Some(slot)) = (&function.rest, rest_slot) {
                self.emit(Load(slot));
                self.pattern(rest, BindingKind::Var, 0)?;
            }
        }
        // Functions in parameter defaults see the parameters, but not the
        // separate environment of the body.
        let parameter_names = std::mem::take(&mut self.region_names);
        let mut lexical = HashSet::default();
        for statement in function.body.iter() {
            if let Stmt::Bindings(BindingKind::Let | BindingKind::Const, declarations) = statement {
                for name in declarations.iter().flat_map(|d| d.pattern.names()) {
                    if names.contains(name) || !lexical.insert(name) {
                        return None;
                    }
                }
            }
        }
        let declared = function
            .body
            .iter()
            .filter_map(|statement| match statement {
                Stmt::Function(function) => function.name.as_deref(),
                _ => None,
            });
        for name in variables.iter().map(String::as_str).chain(declared) {
            if parameter_names.contains(name) || lexical.contains(name) {
                return None;
            }
            if names.insert(name) {
                if self.captured.contains(&name.as_ptr()) {
                    self.scoped = true;
                    let index = self.name(name);
                    self.emit(Bind(index, BindingKind::Var, Initial::Undefined));
                } else {
                    let slot = self.slot()?;
                    self.declare(name, slot, true);
                }
            }
        }
        if lexical.iter().any(|name| parameter_names.contains(name)) {
            return None;
        }
        self.lexicals(&function.body, true)?;
        for statement in function.body.iter() {
            if let Stmt::Function(function) = statement {
                self.closure(function)?;
                self.emit(Declare(Arc::clone(function)));
                self.store_name(function.name.as_deref()?, BindingKind::Var)?;
            }
        }
        for statement in function.body.iter() {
            if !matches!(statement, Stmt::Function(_)) {
                self.statement(statement, 0)?;
            }
        }
        Some((arguments_slot, rest_slot))
    }

    fn slot(&mut self) -> Option<usize> {
        let slot = self.next;
        self.next += 1;
        self.slots = self.slots.max(self.next);
        (slot < MAX_LOCALS).then_some(slot)
    }

    fn declare(&mut self, name: &'a str, slot: usize, ready: bool) {
        self.locals.push(Local {
            name,
            slot,
            ready,
            constant: false,
            lexical: false,
        });
    }

    /// Declare the let and const names of a block. The function's own block
    /// can keep captured names in its environment; other blocks need a new
    /// environment per entry and are checked with `needs_scope` first.
    fn lexicals(&mut self, statements: &'a [Stmt], function: bool) -> Option<()> {
        for statement in statements {
            if let Stmt::Bindings(kind @ (BindingKind::Let | BindingKind::Const), declarations) =
                statement
            {
                self.declare_lexicals(*kind, declarations, function)?;
            }
        }
        Some(())
    }

    fn declare_lexicals(
        &mut self,
        kind: BindingKind,
        declarations: &'a [Declarator],
        function: bool,
    ) -> Option<()> {
        for name in declarations.iter().flat_map(|d| d.pattern.names()) {
            if self.captured.contains(&name.as_ptr()) {
                if !function {
                    return None;
                }
                self.scoped = true;
                let index = self.name(name);
                self.emit(Instruction::Bind(index, kind, Initial::Uninitialized));
                continue;
            }
            let slot = self.slot()?;
            self.locals.push(Local {
                name,
                slot,
                ready: false,
                constant: kind == BindingKind::Const,
                lexical: true,
            });
        }
        Some(())
    }

    fn needs_scope(&self, statements: &[Stmt]) -> bool {
        let mut names = Vec::new();
        for statement in statements {
            match statement {
                Stmt::Function(_) => return true,
                Stmt::Bindings(BindingKind::Let | BindingKind::Const, declarations) => {
                    names.extend(declarations.iter().flat_map(|d| d.pattern.names()));
                }
                _ => {}
            }
        }
        self.names_need_scope(&names)
    }

    fn names_need_scope(&self, names: &[&str]) -> bool {
        names.iter().enumerate().any(|(index, name)| {
            self.captured.contains(&name.as_ptr()) || names[..index].contains(name)
        })
    }

    fn local(&self, name: &str) -> Option<usize> {
        self.locals.iter().rposition(|local| local.name == name)
    }

    fn capture(&mut self, name: &'a str) {
        self.changed |= self.captured.insert(name.as_ptr());
    }

    /// Let the environment report an early read or a write to a constant.
    fn capture_local(&mut self, index: usize) -> Option<()> {
        if !self.fallback {
            return None;
        }
        self.capture(self.locals[index].name);
        Some(())
    }

    fn name(&mut self, name: &str) -> usize {
        self.names
            .iter()
            .position(|existing| existing == name)
            .unwrap_or_else(|| {
                self.names.push(name.to_owned());
                self.names.len() - 1
            })
    }

    /// Bindings named by syntax outside the bytecode leave their slots.
    fn region(&mut self, visit: impl FnOnce(&mut Free<'a>)) -> Option<Free<'a>> {
        if !self.fallback {
            return None;
        }
        let mut free = Free::default();
        visit(&mut free);
        if free.unknown {
            return None;
        }
        for index in 0..self.locals.len() {
            if free.names.contains(self.locals[index].name) {
                self.capture(self.locals[index].name);
            }
        }
        self.region_names.extend(&free.names);
        self.nodes += free.nodes;
        (self.nodes <= 8 * MAX_CODE).then_some(free)
    }

    /// `this`, `super` and `new.target` are found through the environment.
    fn receiver_scope(&mut self) {
        self.scoped |= !self.arrow;
    }

    fn closure(&mut self, function: &'a Arc<Function>) -> Option<()> {
        self.region(|free| free.function(function))?;
        if function.arrow {
            self.receiver_scope();
        }
        Some(())
    }

    fn evaluate(&mut self, expression: &'a Expr, name: Option<&str>) -> Option<()> {
        self.region(|free| free.expression(expression))?;
        self.receiver_scope();
        self.emit(Instruction::Eval(
            Box::new(expression.clone()),
            name.map(Into::into),
        ));
        Some(())
    }

    fn execute(&mut self, statement: &'a Stmt, depth: usize) -> Option<()> {
        let exits = self.region(|free| free.statement(statement))?.exits;
        self.receiver_scope();
        let at = self.emit(Instruction::Exec(Box::new(Region {
            statement: statement.clone(),
            exits: Vec::new(),
        })));
        if exits.is_empty() {
            return Some(());
        }
        let done = self.emit(Instruction::Jump(0));
        for exit in exits {
            let here = self.code.len();
            let Instruction::Exec(region) = &mut self.code[at] else {
                unreachable!()
            };
            region.exits.push((exit, here));
            match exit {
                Exit::Return => self.leave_function(depth)?,
                Exit::Break(label) => self.leave_loop(label, false, depth)?,
                Exit::Continue(label) => self.leave_loop(label, true, depth)?,
            }
        }
        self.patch(done);
        Some(())
    }

    fn emit(&mut self, instruction: Instruction) -> usize {
        let offset = self.code.len();
        self.code.push(instruction);
        offset
    }

    fn patch(&mut self, offset: usize) {
        let here = self.code.len();
        match &mut self.code[offset] {
            Instruction::Case(to)
            | Instruction::Try(to, _)
            | Instruction::NextKey(_, to)
            | Instruction::Jump(to)
            | Instruction::UnlessNumber(_, _, to)
            | Instruction::WhenFalse(to)
            | Instruction::WhenDefined(to)
            | Instruction::WhenNullish(to, _)
            | Instruction::ShortCircuit(_, to) => *to = here,
            _ => unreachable!("jump instruction"),
        }
    }

    fn unwind(
        &mut self,
        finalizers: usize,
        handlers: usize,
        enumerations: usize,
        depth: usize,
    ) -> Option<()> {
        // Run enclosing finally blocks from the inside out. Each one sees
        // only the bindings and handlers around its own try statement.
        let entered = (self.handlers, self.enumerations);
        for index in (finalizers..self.finalizers.len()).rev() {
            let finalizer = self.finalizers[index];
            self.emit(Instruction::Unwind(
                finalizer.handlers,
                finalizer.enumerations,
            ));
            let hidden = self.finalizers.split_off(index);
            let locals = self.locals.split_off(finalizer.locals);
            let loops = self.loops.split_off(finalizer.loops);
            self.handlers = finalizer.handlers;
            self.enumerations = finalizer.enumerations;
            let result = self.block(finalizer.body, None, depth);
            self.finalizers.extend(hidden);
            self.locals.extend(locals);
            self.loops.extend(loops);
            result?;
        }
        if (self.handlers, self.enumerations) != (handlers, enumerations) {
            self.emit(Instruction::Unwind(handlers, enumerations));
        }
        (self.handlers, self.enumerations) = entered;
        Some(())
    }

    /// Return the value on top of the operand stack.
    fn leave_function(&mut self, depth: usize) -> Option<()> {
        if !self.finalizers.is_empty() {
            // A finally block may replace this completion, so keep the value
            // in a slot rather than below the block's operands.
            let slot = self.slot()?;
            self.emit(Instruction::Store(slot));
            self.emit(Instruction::Pop);
            self.unwind(0, 0, 0, depth)?;
            self.emit(Instruction::Load(slot));
        }
        self.emit(Instruction::Return);
        Some(())
    }

    fn leave_loop(&mut self, label: Option<u32>, next: bool, depth: usize) -> Option<()> {
        let target = match label {
            Some(id) => {
                let entry = self
                    .loops
                    .iter()
                    .rposition(|entry| entry.labels.contains(&id))?;
                // The labels of a loop are recorded directly around it.
                entry + usize::from(next)
            }
            None => self
                .loops
                .iter()
                .rposition(|entry| !entry.only_label && !(next && entry.switch))?,
        };
        let entry = self.loops.get(target)?;
        if next && (entry.only_label || entry.switch) {
            return None;
        }
        self.unwind(entry.finalizers, entry.handlers, entry.enumerations, depth)?;
        let jump = self.emit(Instruction::Jump(0));
        let entry = &mut self.loops[target];
        if next {
            entry.continues.push(jump);
        } else {
            entry.breaks.push(jump);
        }
        Some(())
    }

    fn branches(&self) -> Branches {
        Branches {
            handlers: self.handlers,
            enumerations: self.enumerations,
            finalizers: self.finalizers.len(),
            ..Default::default()
        }
    }

    /// Compile statements in their own lexical scope. The caller has already
    /// checked that none of the declared names needs a real binding.
    fn block(
        &mut self,
        statements: &'a [Stmt],
        parameter: Option<&'a str>,
        depth: usize,
    ) -> Option<()> {
        if self.needs_scope(statements) {
            return None;
        }
        let (locals, next) = (self.locals.len(), self.next);
        if let Some(name) = parameter {
            let slot = self.slot()?;
            self.locals.push(Local {
                name,
                slot,
                ready: true,
                constant: false,
                lexical: true,
            });
            self.emit(Instruction::Store(slot));
            self.emit(Instruction::Pop);
        }
        self.lexicals(statements, false)?;
        for statement in statements {
            self.statement(statement, depth)?;
        }
        self.locals.truncate(locals);
        self.next = next;
        Some(())
    }

    fn statement(&mut self, statement: &'a Stmt, depth: usize) -> Option<()> {
        if depth >= MAX_DEPTH || self.code.len() >= MAX_CODE {
            return None;
        }
        crate::js::with_js_stack(|| self.lower_statement(statement, depth))
    }

    fn lower_statement(&mut self, statement: &'a Stmt, depth: usize) -> Option<()> {
        use Instruction::*;
        let depth = depth + 1;
        match statement {
            Stmt::Empty => {}
            Stmt::Expression(expression) => {
                self.expression(expression, depth)?;
                self.emit(Pop);
            }
            Stmt::Bindings(kind, declarations) => {
                if declarations
                    .iter()
                    .any(|declaration| !Self::supported_pattern(&declaration.pattern))
                {
                    return self.execute(statement, depth);
                }
                for declaration in declarations {
                    match (&declaration.init, &declaration.pattern) {
                        (Some(init), ParameterPattern::Name(name)) => {
                            self.named(name, init, depth)?
                        }
                        (Some(init), _) => self.expression(init, depth)?,
                        (None, _) if *kind == BindingKind::Var => continue,
                        (None, _) => {
                            self.emit(Constant(Value::Undefined));
                        }
                    }
                    self.pattern(&declaration.pattern, *kind, depth)?;
                }
            }
            Stmt::Block(body) => {
                if self.needs_scope(body) {
                    return self.execute(statement, depth);
                }
                self.block(body, None, depth)?;
            }
            Stmt::Return(value) => {
                if let Some(value) = value {
                    self.expression(value, depth)?;
                } else {
                    self.emit(Constant(Value::Undefined));
                }
                self.leave_function(depth)?;
            }
            Stmt::If(condition, yes, no) => {
                let start = self.code.len();
                self.expression(condition, depth)?;
                // Strict equality with a numeric literal cannot invoke coercion.
                let otherwise = if let [Load(slot), Constant(Value::Number(n)), Binary("===")] =
                    self.code[start..]
                {
                    self.code.truncate(start);
                    self.emit(UnlessNumber(slot, n, 0))
                } else {
                    self.emit(WhenFalse(0))
                };
                self.statement(yes, depth)?;
                if let Some(no) = no {
                    let done = self.emit(Jump(0));
                    self.patch(otherwise);
                    self.statement(no, depth)?;
                    self.patch(done);
                } else {
                    self.patch(otherwise);
                }
            }
            Stmt::For {
                initializer,
                condition,
                update,
                body,
            } => {
                let (locals, next) = (self.locals.len(), self.next);
                if let Some(initializer) = initializer {
                    if let Stmt::Bindings(
                        kind @ (BindingKind::Let | BindingKind::Const),
                        declarations,
                    ) = &**initializer
                    {
                        // Slots are enough without a closure over the
                        // iteration: nothing else can tell copies apart.
                        let names: Vec<_> = declarations
                            .iter()
                            .flat_map(|d| d.pattern.names())
                            .collect();
                        if self.names_need_scope(&names)
                            || declarations
                                .iter()
                                .any(|d| !Self::supported_pattern(&d.pattern))
                        {
                            return self.execute(statement, depth);
                        }
                        self.declare_lexicals(*kind, declarations, false)?;
                    }
                    self.statement(initializer, depth)?;
                }
                self.loop_body(condition.as_deref(), update.as_deref(), body, depth)?;
                self.locals.truncate(locals);
                self.next = next;
            }
            Stmt::While(condition, body) => self.loop_body(Some(condition), None, body, depth)?,
            Stmt::DoWhile(condition, body) => {
                self.emit(EnterLoop(self.loop_depth));
                let start = self.code.len();
                let branches = self.branches();
                self.loops.push(branches);
                self.loop_depth += 1;
                self.statement(body, depth)?;
                self.loop_depth -= 1;
                let branches = self.loops.pop()?;
                for jump in branches.continues {
                    self.patch(jump);
                }
                self.expression(condition, depth)?;
                let done = self.emit(WhenFalse(0));
                self.emit(Back(start, self.loop_depth));
                self.patch(done);
                for jump in branches.breaks {
                    self.patch(jump);
                }
            }
            Stmt::Throw(value) => {
                self.expression(value, depth)?;
                self.emit(Throw);
            }
            Stmt::ForIn(target, input, body) => {
                let (locals, next) = (self.locals.len(), self.next);
                let slot = match target {
                    IterationTarget::Assignment(target) => {
                        let Expr::Name(name) = target.as_ref() else {
                            return self.execute(statement, depth);
                        };
                        match self.local(name) {
                            Some(index)
                                if self.locals[index].ready && !self.locals[index].constant =>
                            {
                                self.locals[index].slot
                            }
                            _ => return self.execute(statement, depth),
                        }
                    }
                    IterationTarget::Binding(kind, declaration) => {
                        let ParameterPattern::Name(name) = &declaration.pattern else {
                            return self.execute(statement, depth);
                        };
                        if declaration.init.is_some() || self.captured.contains(&name.as_ptr()) {
                            return self.execute(statement, depth);
                        }
                        if *kind == BindingKind::Var {
                            match self.local(name) {
                                Some(index) if !self.locals[index].lexical => {
                                    self.locals[index].slot
                                }
                                _ => return self.execute(statement, depth),
                            }
                        } else {
                            // The input cannot see the loop's own binding.
                            let slot = self.slot()?;
                            self.locals.push(Local {
                                name,
                                slot,
                                ready: false,
                                constant: *kind == BindingKind::Const,
                                lexical: true,
                            });
                            slot
                        }
                    }
                };
                self.expression(input, depth)?;
                self.locals[locals..]
                    .iter_mut()
                    .for_each(|local| local.ready = true);
                self.emit(Enumerate);
                self.enumerations += 1;
                let start = self.emit(NextKey(slot, 0));
                let branches = self.branches();
                self.loops.push(branches);
                self.statement(body, depth)?;
                let branches = self.loops.pop()?;
                for jump in branches.continues {
                    self.patch(jump);
                }
                self.emit(Jump(start));
                self.patch(start);
                for jump in branches.breaks {
                    self.patch(jump);
                }
                self.emit(EndKeys);
                self.enumerations -= 1;
                self.locals.truncate(locals);
                self.next = next;
            }
            Stmt::Switch(value, cases, statements) => {
                // Evaluate case expressions in source order until the first
                // strict match. The body is shared to allow fall-through.
                if cases.len() + statements.len() > MAX_CODE {
                    return None;
                }
                // A case can skip a declaration of the shared block.
                if statements.iter().any(|statement| {
                    matches!(
                        statement,
                        Stmt::Function(_)
                            | Stmt::Bindings(BindingKind::Let | BindingKind::Const, _)
                    )
                }) {
                    return self.execute(statement, depth);
                }
                self.expression(value, depth)?;
                let mut destinations = vec![Vec::new(); statements.len() + 1];
                let mut default = statements.len();
                for (test, position) in cases {
                    if let Some(test) = test {
                        self.expression(test, depth)?;
                        destinations[*position].push(self.emit(Case(0)));
                    } else {
                        default = *position;
                    }
                }
                self.emit(Pop);
                destinations[default].push(self.emit(Jump(0)));
                let branches = Branches {
                    switch: true,
                    ..self.branches()
                };
                self.loops.push(branches);
                for (index, entries) in destinations.into_iter().enumerate() {
                    for jump in entries {
                        self.patch(jump);
                    }
                    if let Some(statement) = statements.get(index) {
                        self.statement(statement, depth)?;
                    }
                }
                for jump in self.loops.pop()?.breaks {
                    self.patch(jump);
                }
            }
            Stmt::Label(labels, body) => {
                let branches = Branches {
                    labels: labels.clone(),
                    only_label: true,
                    ..self.branches()
                };
                self.loops.push(branches);
                self.statement(body, depth)?;
                for jump in self.loops.pop()?.breaks {
                    self.patch(jump);
                }
            }
            Stmt::Break(label) => self.leave_loop(*label, false, depth)?,
            Stmt::Continue(label) => self.leave_loop(*label, true, depth)?,
            Stmt::Try {
                body,
                catch,
                finally,
            } => {
                let parameter = match catch {
                    Some((Some(pattern), _)) => match &**pattern {
                        ParameterPattern::Name(name) => Some(name.as_str()),
                        _ => return self.execute(statement, depth),
                    },
                    _ => None,
                };
                let conflict = |handler: &[Stmt], name: &str| {
                    self.captured.contains(&name.as_ptr())
                        || handler.iter().any(|statement| {
                            matches!(statement, Stmt::Bindings(BindingKind::Let | BindingKind::Const, list)
                                if list.iter().any(|d| d.pattern.names().contains(&name)))
                        })
                };
                if self.needs_scope(body)
                    || finally
                        .as_deref()
                        .is_some_and(|body| self.needs_scope(body))
                    || catch.as_ref().is_some_and(|(_, handler)| {
                        self.needs_scope(handler)
                            || parameter.is_some_and(|name| conflict(handler, name))
                    })
                {
                    return self.execute(statement, depth);
                }
                let outer = finally.as_deref().map(|body| {
                    let entry = self.emit(Try(0, true));
                    self.finalizers.push(Finalizer {
                        body,
                        locals: self.locals.len(),
                        loops: self.loops.len(),
                        handlers: self.handlers,
                        enumerations: self.enumerations,
                    });
                    self.handlers += 1;
                    (entry, body)
                });
                if let Some((_, handler)) = catch {
                    let entry = self.emit(Try(0, false));
                    self.handlers += 1;
                    self.block(body, None, depth)?;
                    self.handlers -= 1;
                    self.emit(Unwind(self.handlers, self.enumerations));
                    let done = self.emit(Jump(0));
                    self.patch(entry);
                    if parameter.is_none() {
                        self.emit(Pop);
                    }
                    self.block(handler, parameter, depth)?;
                    self.patch(done);
                } else {
                    self.block(body, None, depth)?;
                }
                if let Some((entry, body)) = outer {
                    self.finalizers.pop();
                    self.handlers -= 1;
                    self.emit(Unwind(self.handlers, self.enumerations));
                    self.block(body, None, depth)?;
                    let done = self.emit(Jump(0));
                    self.patch(entry);
                    self.block(body, None, depth)?;
                    self.emit(Rethrow);
                    self.patch(done);
                }
            }
            Stmt::ForOf(..) => self.execute(statement, depth)?,
            Stmt::Function(_) | Stmt::With(..) => return None,
        }
        Some(())
    }

    fn loop_body(
        &mut self,
        test: Option<&'a Expr>,
        update: Option<&'a Expr>,
        body: &'a Stmt,
        depth: usize,
    ) -> Option<()> {
        self.emit(Instruction::EnterLoop(self.loop_depth));
        let start = self.code.len();
        let mut branches = self.branches();
        if let Some(test) = test {
            self.expression(test, depth)?;
            branches.breaks.push(self.emit(Instruction::WhenFalse(0)));
        }
        self.loops.push(branches);
        self.loop_depth += 1;
        self.statement(body, depth)?;
        self.loop_depth -= 1;
        let branches = self.loops.pop()?;
        for jump in branches.continues {
            self.patch(jump);
        }
        if let Some(update) = update {
            self.expression(update, depth)?;
            self.emit(Instruction::Pop);
        }
        let back = self.emit(Instruction::Jump(start));
        for jump in branches.breaks {
            self.patch(jump);
        }
        self.code[back] = if let Some(site) = numeric::Site::lower(start, &self.code[start..]) {
            Instruction::NumericBackEdge(site)
        } else if let Some(scan) = scan::Scan::lower(start, &self.code[start..]) {
            Instruction::ScanBackEdge(scan)
        } else {
            Instruction::Back(start, self.loop_depth)
        };
        Some(())
    }

    /// Patterns whose bindings can be filled in after reading the iterator.
    fn supported_pattern(pattern: &ParameterPattern) -> bool {
        match pattern {
            ParameterPattern::Name(_) => true,
            ParameterPattern::Object(properties, rest) => {
                rest.is_none()
                    && properties.iter().all(|(key, property)| {
                        matches!(**key, Expr::String(_))
                            && Self::supported_pattern(&property.pattern)
                    })
            }
            ParameterPattern::Array(elements, rest) => {
                rest.is_none()
                    && elements.iter().flatten().all(|element| {
                        matches!(element.pattern, ParameterPattern::Name(_))
                            && element.default.as_deref().is_none_or(|default| {
                                matches!(
                                    default,
                                    Expr::Number(_)
                                        | Expr::String(_)
                                        | Expr::Boolean(_)
                                        | Expr::Null
                                )
                            })
                    })
            }
        }
    }

    /// Bind the value on top of the operand stack and remove it.
    fn pattern(
        &mut self,
        pattern: &'a ParameterPattern,
        kind: BindingKind,
        depth: usize,
    ) -> Option<()> {
        use Instruction::*;
        if depth >= MAX_DEPTH || !Self::supported_pattern(pattern) {
            return None;
        }
        match pattern {
            ParameterPattern::Name(name) => self.store_name(name, kind),
            ParameterPattern::Object(properties, _) => {
                self.emit(Coercible);
                for (key, property) in properties {
                    let Expr::String(key) = &**key else {
                        return None;
                    };
                    self.emit(Copy);
                    self.emit(Read(Some(key.clone().into()), 0, false, Cell::new(0)));
                    self.pattern_element(property, kind, depth + 1)?;
                }
                self.emit(Pop);
                Some(())
            }
            ParameterPattern::Array(elements, _) => {
                self.emit(Unpack(elements.len()));
                for element in elements {
                    if let Some(element) = element {
                        self.pattern_element(element, kind, depth + 1)?;
                    } else {
                        self.emit(Pop);
                    }
                }
                Some(())
            }
        }
    }

    fn pattern_element(
        &mut self,
        element: &'a Parameter,
        kind: BindingKind,
        depth: usize,
    ) -> Option<()> {
        if let Some(default) = &element.default {
            let defined = self.emit(Instruction::WhenDefined(0));
            match &element.pattern {
                ParameterPattern::Name(name) => self.named(name, default, depth)?,
                _ => self.expression(default, depth)?,
            }
            self.patch(defined);
        }
        self.pattern(&element.pattern, kind, depth)
    }

    /// Initialize a declared name from the top of the stack and pop it.
    fn store_name(&mut self, name: &'a str, kind: BindingKind) -> Option<()> {
        let index = if kind == BindingKind::Var {
            self.local(name)
        } else {
            self.locals
                .iter()
                .rposition(|local| local.name.as_ptr() == name.as_ptr())
        };
        if let Some(index) = index {
            let local = &mut self.locals[index];
            // `catch (e) { var e = 1 }` writes past the visible binding.
            if kind == BindingKind::Var && local.lexical {
                return None;
            }
            local.ready = true;
            let slot = local.slot;
            self.emit(Instruction::Store(slot));
            self.emit(Instruction::Pop);
        } else {
            let index = self.name(name);
            self.emit(Instruction::Initialize(index, kind));
        }
        Some(())
    }

    /// Evaluate an initializer which names an anonymous function or class.
    fn named(&mut self, name: &str, expression: &'a Expr, depth: usize) -> Option<()> {
        match ungroup(expression) {
            Expr::Function(function) if function.name.is_none() => {
                self.closure(function)?;
                self.emit(Instruction::Closure(
                    Arc::clone(function),
                    Some(name.into()),
                ));
                Some(())
            }
            Expr::Class(class) if class.name.is_none() => self.evaluate(expression, Some(name)),
            _ => self.expression(expression, depth),
        }
    }

    fn member(&mut self, base: &'a Expr, key: &'a Expr, depth: usize) -> Option<Option<JsString>> {
        self.expression(base, depth)?;
        if let Expr::String(name) = key {
            Some(Some(name.clone()))
        } else {
            self.expression(key, depth)?;
            Some(None)
        }
    }

    fn read_member(
        &mut self,
        base: &'a Expr,
        key: &'a Expr,
        offset: usize,
        call: bool,
        depth: usize,
    ) -> Option<()> {
        self.expression(base, depth)?;
        self.read_key(key, offset, call, depth)
    }

    /// Read a member of the value on top of the operand stack.
    fn read_key(&mut self, key: &'a Expr, offset: usize, call: bool, depth: usize) -> Option<()> {
        let name = match key {
            Expr::PrivateName(name) => {
                let index = self.name(name);
                self.emit(Instruction::ReadPrivate(index, call));
                return Some(());
            }
            Expr::String(name) => Some(name.clone().into()),
            _ => {
                self.expression(key, depth)?;
                None
            }
        };
        self.emit(Instruction::Read(name, offset, call, Cell::new(0)));
        Some(())
    }

    /// The slot for a name, or `None` for a lookup through environments.
    fn resolve(&mut self, name: &str) -> Option<Option<usize>> {
        if name == "eval" {
            return None;
        }
        let Some(index) = self.local(name) else {
            return (name != ARGUMENTS || self.arrow || self.fallback).then_some(None);
        };
        if !self.locals[index].ready {
            self.capture_local(index)?;
        }
        Some(Some(self.locals[index].slot))
    }

    fn resolve_write(&mut self, name: &str) -> Option<Option<usize>> {
        let slot = self.resolve(name)?;
        if let Some(index) = self.local(name)
            && self.locals[index].constant
        {
            self.capture_local(index)?;
        }
        Some(slot)
    }

    fn load_name(&mut self, name: &str, call: bool) -> Option<()> {
        if let Some(slot) = self.resolve(name)? {
            if call {
                self.emit(Instruction::Constant(Value::Undefined));
            }
            self.emit(Instruction::Load(slot));
        } else {
            let index = self.name(name);
            self.emit(Instruction::Outer(index, call));
        }
        Some(())
    }

    /// Leave the receiver and the function on the operand stack.
    fn callee(&mut self, callee: &'a Expr, depth: usize) -> Option<()> {
        match ungroup(callee) {
            Expr::Member(base, key, offset) => self.read_member(base, key, *offset, true, depth),
            Expr::Name(name) => self.load_name(name, true),
            // These forms carry a receiver of their own.
            Expr::SuperMember(_) | Expr::OptionalChain(..) => None,
            other => {
                self.emit(Instruction::Constant(Value::Undefined));
                self.expression(other, depth)
            }
        }
    }

    fn list(&mut self, arguments: &'a [Expr], depth: usize) -> Option<()> {
        self.emit(Instruction::BeginList);
        for argument in arguments {
            if let Expr::Spread(inner) = argument {
                self.expression(inner, depth)?;
                self.emit(Instruction::Spread);
            } else {
                self.expression(argument, depth)?;
                self.emit(Instruction::Append);
            }
        }
        Some(())
    }

    fn assignment(
        &mut self,
        op: &'static str,
        mode: AssignmentMode,
        target: &'a Expr,
        value: &'a Expr,
        depth: usize,
    ) -> Option<()> {
        use Instruction::*;
        let compound = op != "=";
        let name = match target {
            Expr::Name(name) => Some(name.as_str()),
            _ => None,
        };
        let local = match ungroup(target) {
            Expr::Name(name) => {
                let slot = self.resolve_write(name)?;
                match slot {
                    Some(slot) if compound => {
                        self.emit(Load(slot));
                    }
                    Some(_) => {}
                    None => {
                        let index = self.name(name);
                        self.emit(NameTarget(index, compound));
                    }
                }
                slot
            }
            Expr::Member(base, key, offset) => {
                self.member_target(base, key, *offset, compound, depth)?;
                None
            }
            _ => return None,
        };
        let logical = matches!(op, "&&=" | "||=" | "??=");
        let skip = logical.then(|| self.emit(ShortCircuit(&op[..2], 0)));
        match name {
            Some(name) if logical || !compound => self.named(name, value, depth)?,
            _ => self.expression(value, depth)?,
        }
        if compound && !logical {
            self.emit(Binary(op.strip_suffix('=')?));
        }
        self.emit(local.map_or(Write(mode), Store));
        if let Some(skip) = skip {
            if local.is_some() {
                self.patch(skip);
            } else {
                let done = self.emit(Jump(0));
                self.patch(skip);
                self.emit(DropTarget);
                self.patch(done);
            }
        }
        Some(())
    }

    fn member_target(
        &mut self,
        base: &'a Expr,
        key: &'a Expr,
        offset: usize,
        read: bool,
        depth: usize,
    ) -> Option<()> {
        if let Expr::PrivateName(name) = key {
            self.expression(base, depth)?;
            let index = self.name(name);
            self.emit(Instruction::PrivateTarget(index, read));
        } else {
            let name = self.member(base, key, depth)?;
            self.emit(Instruction::WriteTarget(name, offset, read));
        }
        Some(())
    }

    fn chain(&mut self, base: &'a Expr, parts: &'a [ChainPart], depth: usize) -> Option<()> {
        use Instruction::*;
        let calls = |index: usize| matches!(parts.get(index), Some(ChainPart::Call { .. }));
        if calls(0) {
            self.callee(base, depth)?;
        } else {
            self.expression(base, depth)?;
        }
        let mut exits = Vec::new();
        for (index, part) in parts.iter().enumerate() {
            match part {
                ChainPart::Member {
                    key,
                    optional,
                    offset,
                } => {
                    if *optional {
                        exits.push(self.emit(WhenNullish(0, false)));
                    }
                    self.read_key(key, *offset, calls(index + 1), depth)?;
                }
                ChainPart::Call {
                    arguments,
                    optional,
                    offset,
                } => {
                    if *optional {
                        exits.push(self.emit(WhenNullish(0, true)));
                    }
                    self.arguments(arguments, depth)?;
                    let next = calls(index + 1);
                    self.emit_call(arguments, *offset);
                    if next {
                        // The next call gets an undefined receiver.
                        return None;
                    }
                }
            }
        }
        for exit in exits {
            self.patch(exit);
        }
        Some(())
    }

    fn arguments(&mut self, arguments: &'a [Expr], depth: usize) -> Option<()> {
        if arguments
            .iter()
            .any(|argument| matches!(argument, Expr::Spread(_)))
        {
            return self.list(arguments, depth);
        }
        for argument in arguments {
            self.expression(argument, depth)?;
        }
        Some(())
    }

    fn emit_call(&mut self, arguments: &[Expr], offset: usize) {
        self.emit(
            if arguments
                .iter()
                .any(|argument| matches!(argument, Expr::Spread(_)))
            {
                Instruction::ListCall(offset)
            } else {
                Instruction::Call(arguments.len(), offset)
            },
        );
    }

    /// Syntax without its own instructions, checked before emitting anything.
    fn unsupported(expression: &Expr) -> bool {
        match expression {
            Expr::Class(_)
            | Expr::SuperCall(_)
            | Expr::SuperMember(_)
            | Expr::NewTarget
            | Expr::ImportMeta
            | Expr::Import(..)
            | Expr::TaggedTemplate(..)
            | Expr::PrivateIn(..) => true,
            Expr::Call(callee, ..) => {
                matches!(
                    ungroup(callee),
                    Expr::SuperMember(_) | Expr::OptionalChain(..)
                )
            }
            Expr::OptionalChain(base, parts) => {
                parts
                    .windows(2)
                    .any(|pair| matches!(pair, [ChainPart::Call { .. }, ChainPart::Call { .. }]))
                    || matches!(
                        ungroup(base),
                        Expr::SuperMember(_) | Expr::OptionalChain(..)
                    )
            }
            Expr::Assignment(_, _, target, _) | Expr::Update(_, _, _, target) => {
                !matches!(ungroup(target), Expr::Name(_) | Expr::Member(..))
            }
            Expr::Unary("delete" | "delete.strict", target) => {
                !matches!(ungroup(target), Expr::Member(_, key, _) if !matches!(**key, Expr::PrivateName(_)))
            }
            Expr::Array(items) => {
                items
                    .iter()
                    .flatten()
                    .any(|item| matches!(item, Expr::Spread(_)))
                    && items.iter().any(Option::is_none)
            }
            Expr::Object(entries) => entries.iter().any(|(key, property)| {
                matches!(property, Property::Method(_) | Property::Accessor { .. })
                    && !matches!(key, Expr::String(_))
            }),
            _ => false,
        }
    }

    fn expression(&mut self, expression: &'a Expr, depth: usize) -> Option<()> {
        if depth >= MAX_DEPTH || self.code.len() >= MAX_CODE {
            return None;
        }
        crate::js::with_js_stack(|| self.lower_expression(expression, depth))
    }

    fn lower_expression(&mut self, expression: &'a Expr, depth: usize) -> Option<()> {
        use Instruction::*;
        if Self::unsupported(expression) {
            return self.evaluate(expression, None);
        }
        let depth = depth + 1;
        match expression {
            Expr::Number(n) => {
                self.emit(Constant(Value::Number(*n)));
            }
            Expr::BigInt(n) => {
                self.emit(Constant(Value::BigInt(n.clone())));
            }
            Expr::Boolean(b) => {
                self.emit(Constant(Value::Boolean(*b)));
            }
            Expr::String(s) => {
                self.emit(Constant(Value::String(s.clone())));
            }
            Expr::Null => {
                self.emit(Constant(Value::Null));
            }
            Expr::RegExp(pattern) => {
                self.emit(RegExp(pattern.clone()));
            }
            Expr::This => {
                self.emit(This);
            }
            Expr::Name(name) => self.load_name(name, false)?,
            Expr::Group(item) => self.expression(item, depth)?,
            Expr::Unary("typeof", item) => {
                if let Expr::Name(name) = ungroup(item)
                    && self.resolve(name)?.is_none()
                {
                    let index = self.name(name);
                    self.emit(TypeofOuter(index));
                } else {
                    self.expression(item, depth)?;
                }
                self.emit(Unary("typeof"));
            }
            Expr::Unary(op @ ("delete" | "delete.strict"), item) => {
                let Expr::Member(base, key, offset) = ungroup(item) else {
                    return None;
                };
                self.expression(base, depth)?;
                self.expression(key, depth)?;
                self.emit(Delete(*offset, *op == "delete.strict"));
            }
            Expr::Unary(op @ ("!" | "~" | "+" | "-" | "void"), item) => {
                self.expression(item, depth)?;
                self.emit(Unary(op));
            }
            Expr::Binary(op, left, right) => {
                self.expression(left, depth)?;
                if matches!(*op, "&&" | "||" | "??") {
                    let skip = self.emit(ShortCircuit(op, 0));
                    self.expression(right, depth)?;
                    self.patch(skip);
                } else {
                    self.expression(right, depth)?;
                    self.emit(Binary(op));
                }
            }
            Expr::Member(base, key, offset) => {
                self.read_member(base, key, *offset, false, depth)?;
            }
            Expr::OptionalChain(base, parts) => self.chain(base, parts, depth)?,
            Expr::Function(function) => {
                self.closure(function)?;
                self.emit(Closure(Arc::clone(function), None));
            }
            Expr::Template(template) => {
                for substitution in &template.substitutions {
                    self.expression(substitution, depth)?;
                    self.emit(Text);
                }
                self.nodes += template.substitutions.len();
                self.emit(Concat(Arc::clone(template)));
            }
            Expr::Object(entries) => {
                if entries.len() > MAX_CODE {
                    return None;
                }
                self.emit(Object(entries.len()));
                for (key, property) in entries {
                    match (key, property) {
                        (Expr::String(name), Property::Data(value)) => {
                            self.expression(value, depth)?;
                            self.emit(Define(name.clone().into()));
                        }
                        (_, Property::Data(value)) => {
                            self.expression(key, depth)?;
                            self.emit(Key);
                            self.expression(value, depth)?;
                            self.emit(DefineComputed);
                        }
                        (_, Property::Proto(value)) => {
                            self.expression(value, depth)?;
                            self.emit(Prototype);
                        }
                        (_, Property::Spread) => {
                            self.expression(key, depth)?;
                            self.emit(CopyProperties);
                        }
                        (
                            Expr::String(name),
                            Property::Method(function) | Property::Accessor { function, .. },
                        ) => {
                            self.region(|free| free.function(function))?;
                            self.emit(DefineMethod(Box::new(Method {
                                key: name.clone().into(),
                                property: property.clone(),
                            })));
                        }
                        _ => return None,
                    }
                }
            }
            Expr::Array(items) => {
                if items.len() > MAX_CODE {
                    return None;
                }
                if items
                    .iter()
                    .flatten()
                    .any(|item| matches!(item, Expr::Spread(_)))
                {
                    self.emit(BeginList);
                    for item in items.iter().flatten() {
                        if let Expr::Spread(inner) = item {
                            self.expression(inner, depth)?;
                            self.emit(Spread);
                        } else {
                            self.expression(item, depth)?;
                            self.emit(Append);
                        }
                    }
                    self.emit(ListArray);
                    return Some(());
                }
                self.emit(Array(items.len() as u32));
                for (i, item) in items.iter().enumerate() {
                    if let Some(item) = item {
                        self.expression(item, depth)?;
                        self.emit(Element(i as u32));
                    }
                }
            }
            Expr::Construct(callee, arguments, offset) => {
                self.expression(callee, depth)?;
                self.arguments(arguments, depth)?;
                self.emit(
                    if arguments
                        .iter()
                        .any(|argument| matches!(argument, Expr::Spread(_)))
                    {
                        ListConstruct(*offset)
                    } else {
                        Construct(arguments.len(), *offset)
                    },
                );
            }
            Expr::Call(callee, arguments, site) => {
                self.callee(callee, depth)?;
                self.arguments(arguments, depth)?;
                self.emit_call(arguments, site.offset);
            }
            Expr::Conditional(test, yes, no) => {
                self.expression(test, depth)?;
                let otherwise = self.emit(WhenFalse(0));
                self.expression(yes, depth)?;
                let done = self.emit(Jump(0));
                self.patch(otherwise);
                self.expression(no, depth)?;
                self.patch(done);
            }
            Expr::Update(op, prefix, mode, target) => {
                match ungroup(target) {
                    Expr::Name(name) => {
                        if let Some(slot) = self.resolve_write(name)? {
                            self.emit(Update(slot, *op == "++", *prefix));
                            return Some(());
                        }
                        let index = self.name(name);
                        self.emit(NameTarget(index, true));
                    }
                    Expr::Member(base, key, offset) => {
                        self.member_target(base, key, *offset, true, depth)?;
                    }
                    _ => return None,
                }
                self.emit(Step(*op == "++", *prefix, *mode));
            }
            Expr::Assignment(op, mode, target, value) => {
                self.assignment(op, *mode, target, value, depth)?;
            }
            Expr::Sequence(expressions) if !expressions.is_empty() => {
                for (index, item) in expressions.iter().enumerate() {
                    if index != 0 {
                        self.emit(Pop);
                    }
                    self.expression(item, depth)?;
                }
            }
            _ => return None,
        }
        Some(())
    }
}

/// Try blocks record how much temporary state to discard before a handler.
struct Handler {
    target: usize,
    finally: bool,
    stack: usize,
    targets: usize,
    lists: usize,
    enumerations: usize,
}

#[derive(Default)]
struct Frame {
    stack: Vec<Value>,
    targets: Vec<WriteLocation>,
    lists: Vec<Vec<Value>>,
    enumerations: Vec<super::for_in::Enumeration>,
    handlers: Vec<Handler>,
    /// Faults waiting for their finally block to complete normally.
    pending: Vec<Fault>,
    loops: Vec<(LoopBoundary, usize)>,
}

/// The parts of a call that nested syntax can observe.
pub(super) struct Invocation {
    pub callee: ObjectId,
    pub receiver: Option<Value>,
    pub method: Option<super::classes::MethodScope>,
    pub new_target: Option<ObjectId>,
}

impl Realm {
    pub(super) fn execute_program(
        &mut self,
        program: &Program,
        outer: ScopeId,
        arguments: Vec<Value>,
        call: Invocation,
    ) -> RuntimeResult<Value> {
        if self.profile.is_some()
            && let Some((name, _)) = self.stack.last_mut()
        {
            name.get_or_insert_with(|| "<anonymous>".into())
                .push_str(" [bytecode]");
        }
        // Keep the same live-frame budget as a normal parameter/var scope.
        let live = 1 + program.locals;
        if self.allocations.saturating_add(live) > self.limits.allocations {
            return Err(super::Error::new(
                super::ErrorKind::Limit,
                "realm allocation limit exceeded",
            )
            .into());
        }
        self.allocations += live;
        let result =
            crate::js::with_js_stack(|| self.enter_program(program, outer, arguments, call));
        self.allocations -= live;
        result
    }

    fn enter_program(
        &mut self,
        program: &Program,
        mut outer: ScopeId,
        mut stack: Vec<Value>,
        call: Invocation,
    ) -> RuntimeResult<Value> {
        if let Some(table) = &program.table
            && program.parameters == 1
            && program.locals == 1
            && program.arguments_slot.is_none()
            && let Some(Value::Number(value)) = stack.first()
        {
            let (result, steps) = table.lookup(*value);
            self.charge_instructions(steps)?;
            return Ok(Value::Number(result));
        }
        if program.scoped {
            outer = self.scope(outer, call.receiver.clone())?;
            let scope = &mut self.scopes[outer];
            scope.variable_scope = outer;
            scope.method = call.method;
            if !program.arrow {
                scope.new_target = Some(call.new_target.map_or(Value::Undefined, Value::Object));
            }
        }
        let arguments = if let Some(slot) = program.arguments_slot {
            let array = self.array_values(stack.iter().cloned())?;
            self.install_arguments_callee(&array, call.callee)?;
            Some((slot, array))
        } else {
            None
        };
        let rest = if let Some(slot) = program.rest_slot {
            let extra = stack.split_off(stack.len().min(program.parameters));
            Some((slot, self.array_values(extra.into_iter())?))
        } else {
            None
        };
        stack.truncate(program.parameters);
        stack.reserve(program.locals - stack.len() + 8);
        stack.resize(program.locals, Value::Undefined);
        for (slot, value) in arguments.into_iter().chain(rest) {
            stack[slot] = value;
        }
        let mut frame = Frame {
            stack,
            ..Frame::default()
        };
        let mut pc = 0;
        loop {
            let fault = match self.run_program(program, outer, &call.receiver, &mut frame, pc) {
                Ok(value) => return Ok(value),
                Err(fault) => fault,
            };
            if matches!(&fault, Fault::Error(error) if error.kind == ErrorKind::Limit) {
                return Err(fault);
            }
            let Some(handler) = frame.handlers.pop() else {
                return Err(fault);
            };
            frame.stack.truncate(handler.stack);
            frame.targets.truncate(handler.targets);
            frame.lists.truncate(handler.lists);
            frame.enumerations.truncate(handler.enumerations);
            if handler.finally {
                frame.pending.push(fault);
            } else {
                frame.stack.push(match fault {
                    Fault::Throw(value) => value,
                    Fault::Error(error) => {
                        self.error_object(super::error_name(error.kind), &error.message)?
                    }
                });
            }
            pc = handler.target;
        }
    }

    #[cfg(test)]
    fn run_detached(&mut self, program: &Program, arguments: Vec<Value>) -> RuntimeResult<Value> {
        let call = Invocation {
            callee: self.intrinsics.global,
            receiver: None,
            method: None,
            new_target: None,
        };
        self.enter_program(program, self.intrinsics.scope, arguments, call)
    }

    fn write_location(
        &mut self,
        location: WriteLocation,
        value: Value,
        mode: AssignmentMode,
    ) -> RuntimeResult<()> {
        match location {
            WriteLocation::Ordinary(reference) => self.set_assignment(reference, value, mode),
            WriteLocation::Typed(view, index) => {
                if mode == AssignmentMode::StrictProperty
                    || !self.objects[view.buffer.0].immutable_buffer
                {
                    self.write_typed_element(view, index, value)?;
                }
                Ok(())
            }
        }
    }

    /// The numeric operand and result of an increment or decrement.
    fn step_value(&mut self, value: Value, increment: bool) -> RuntimeResult<(Value, Value)> {
        let before = self.to_numeric_operand(value)?;
        let after = match &before {
            Value::Number(number) => Value::Number(number + if increment { 1.0 } else { -1.0 }),
            Value::BigInt(big) => {
                let one = super::BigInt::from_i64(1);
                Value::BigInt(if increment {
                    big.add(&one)
                } else {
                    big.sub(&one)
                })
            }
            _ => unreachable!("ToNumeric returns a Number or BigInt"),
        };
        Ok((before, after))
    }

    /// Read the values of an array pattern whose bindings have no effects.
    fn pattern_values(&mut self, value: Value, count: usize) -> RuntimeResult<Vec<Value>> {
        let mut values = Vec::with_capacity(count);
        let mut iter = self.iterate(value)?;
        let mut done = false;
        let mut result = Ok(());
        while values.len() < count {
            let value = if done {
                None
            } else {
                match iter.next(self) {
                    Ok(value) => value,
                    Err(fault) => {
                        result = Err(fault);
                        break;
                    }
                }
            };
            done |= value.is_none();
            values.push(value.unwrap_or(Value::Undefined));
        }
        if !done {
            let closed = iter.close(self);
            if result.is_ok() {
                closed?;
            }
        }
        result.map(|()| values)
    }

    fn construct_at(
        &mut self,
        function: Value,
        arguments: Vec<Value>,
        offset: usize,
    ) -> RuntimeResult<Value> {
        self.construct(function, arguments)
            .map_err(|fault| match fault {
                Fault::Error(mut error) => {
                    error.offset.get_or_insert(offset);
                    Fault::Error(error)
                }
                other => other,
            })
    }

    fn run_program(
        &mut self,
        program: &Program,
        outer: ScopeId,
        receiver: &Option<Value>,
        frame: &mut Frame,
        mut pc: usize,
    ) -> RuntimeResult<Value> {
        use Instruction::*;
        let Frame {
            stack,
            targets,
            lists,
            enumerations,
            handlers,
            pending,
            loops,
        } = frame;
        while let Some(instruction) = program.code.get(pc) {
            self.charge(1)?;
            pc += 1;
            match instruction {
                Constant(value) => stack.push(value.clone()),
                This => stack.push(match receiver {
                    Some(value) => value.clone(),
                    None => self.this(outer)?,
                }),
                Load(index) => stack.push(stack[*index].clone()),
                Store(index) => stack[*index] = stack.last().unwrap().clone(),
                Update(index, increment, prefix) => {
                    if let Value::Number(ref mut n) = stack[*index] {
                        let original = *n;
                        *n += if *increment { 1.0 } else { -1.0 };
                        let result = if *prefix { *n } else { original };
                        stack.push(Value::Number(result));
                        continue;
                    }
                    let (before, after) = self.step_value(stack[*index].clone(), *increment)?;
                    stack[*index] = after.clone();
                    stack.push(if *prefix { after } else { before });
                }
                Outer(index, call) => {
                    if let Some(value) = self.lexical_value(outer, &program.names[*index]) {
                        let value = value.clone();
                        if *call {
                            stack.push(Value::Undefined);
                        }
                        stack.push(value);
                        continue;
                    }
                    let reference = self.name_reference(outer, &program.names[*index])?;
                    let value = self.get(&reference)?;
                    if *call {
                        stack.push(Operand::Reference(reference).receiver());
                    }
                    stack.push(value);
                }
                TypeofOuter(index) => {
                    let reference = self.name_reference(outer, &program.names[*index])?;
                    stack.push(if matches!(reference, super::Reference::Unresolved(..)) {
                        Value::Undefined
                    } else {
                        self.get(&reference)?
                    });
                }
                Read(name, offset, call, slot) => {
                    let key = if name.is_none() { stack.pop() } else { None };
                    let base = stack.pop().unwrap();
                    let value = match name {
                        Some(name) if !base.nullish() => {
                            // Only remember the position. Validate the current object's
                            // key and attributes even on consecutive reads of one site.
                            if let Value::Object(id) = &base
                                && let object = &self.objects[id.0]
                                && matches!(object.kind, ObjectKind::Ordinary)
                                && object.descriptors.is_empty()
                                && let Some((key, value)) =
                                    object.properties.stored_slot(slot.get())
                                && key == name
                            {
                                value.clone()
                            } else {
                                self.read_named_member(&base, name, slot)?
                            }
                        }
                        Some(name) => self.indexed_read(
                            &base,
                            Value::String(name.as_string().unwrap().clone()),
                            *offset,
                        )?,
                        None => self.indexed_read(&base, key.unwrap(), *offset)?,
                    };
                    if *call {
                        stack.push(base);
                    }
                    stack.push(value);
                }
                ReadPrivate(index, call) => {
                    let base = stack.pop().unwrap();
                    let name = self.private_name(outer, &program.names[*index])?;
                    let value = self.get_private_element(&base, name)?;
                    if *call {
                        stack.push(base);
                    }
                    stack.push(value);
                }
                Bind(index, kind, initial) => {
                    let value = match initial {
                        Initial::Uninitialized => None,
                        Initial::Undefined => Some(Value::Undefined),
                        Initial::Slot(slot) => Some(stack[*slot].clone()),
                    };
                    self.bind(outer, &program.names[*index], *kind, value)?;
                }
                Initialize(index, kind) => {
                    let value = stack.pop().unwrap();
                    self.initialize_name(outer, *kind, &program.names[*index], value)?;
                }
                Object(count) => {
                    let id = self.object(ObjectKind::Ordinary)?;
                    self.objects[id.0].properties.reserve(*count);
                    stack.push(Value::Object(id));
                }
                Define(key) => {
                    let value = stack.pop().unwrap();
                    let Some(Value::Object(object)) = stack.last() else {
                        unreachable!("object literal")
                    };
                    self.literal_value(*object, Some(key.clone()), value)?;
                }
                Key => {
                    let key = stack.pop().unwrap();
                    stack.push(match self.to_property_key(key)? {
                        PropertyKey::String(name) => Value::String(name),
                        PropertyKey::Symbol(symbol) => Value::Symbol(symbol),
                    });
                }
                DefineComputed => {
                    let value = stack.pop().unwrap();
                    let key = match stack.pop().unwrap() {
                        Value::String(name) => PropertyKey::String(name),
                        Value::Symbol(symbol) => PropertyKey::Symbol(symbol),
                        _ => unreachable!("converted property key"),
                    };
                    let object = Self::literal_object(stack);
                    self.literal_value(object, Some(key), value)?;
                }
                Prototype => {
                    let value = stack.pop().unwrap();
                    self.literal_value(Self::literal_object(stack), None, value)?;
                }
                CopyProperties => {
                    let value = stack.pop().unwrap();
                    let object = Self::literal_object(stack);
                    self.copy_data_properties(object, value, &HashSet::default())?;
                }
                DefineMethod(method) => {
                    let object = Self::literal_object(stack);
                    self.literal_method(outer, object, method.key.clone(), &method.property)?;
                }
                Closure(function, name) => {
                    let value = self.function_expression(outer, function)?;
                    if let (Some(name), Value::Object(id)) = (name, &value) {
                        self.objects[id.0]
                            .properties
                            .insert("name".into(), Value::String(name.clone()));
                    }
                    stack.push(value);
                }
                Declare(function) => {
                    let value = self.function_object(super::Closure {
                        function: Arc::clone(function),
                        scope: outer,
                    })?;
                    stack.push(value);
                }
                RegExp(pattern) => {
                    let value = self.regexp_value(pattern.as_ref().clone())?;
                    stack.push(value);
                }
                Text => {
                    let value = stack.pop().unwrap();
                    let text = if let Value::Number(n) = value
                        && f64::from(n as u32) == n
                        && let Some(PropertyKey::String(text)) =
                            PropertyKey::cached_index(n as usize)
                    {
                        text.clone()
                    } else {
                        self.as_string(value)?
                    };
                    stack.push(Value::String(text));
                }
                Concat(template) => {
                    let base = stack.len() - template.substitutions.len();
                    let value = self.join_template(template, &stack[base..])?;
                    stack.truncate(base);
                    stack.push(value);
                }
                Eval(expression, name) => {
                    let value = match name {
                        Some(name) => self.named_initializer(outer, name, expression)?,
                        None => self.eval(outer, expression)?,
                    };
                    stack.push(value);
                }
                Exec(region) => {
                    let exit = match self.execute(outer, &region.statement)? {
                        Completion::Normal(_) => continue,
                        Completion::Return(value) => {
                            stack.push(value);
                            Exit::Return
                        }
                        Completion::Break(_, label) => Exit::Break(label),
                        Completion::Continue(_, label) => Exit::Continue(label),
                    };
                    pc = region
                        .exits
                        .iter()
                        .find(|(candidate, _)| *candidate == exit)
                        .expect("collected completion")
                        .1;
                }
                Enumerate => enumerations.push(self.enumerate(stack.pop().unwrap())?),
                NextKey(slot, target) => match enumerations.last_mut().unwrap().next(self)? {
                    Some(key) => stack[*slot] = key,
                    None => pc = *target,
                },
                EndKeys => {
                    enumerations.pop().unwrap();
                }
                Case(target) => {
                    let case = stack.pop().unwrap();
                    if stack.last() == Some(&case) {
                        stack.pop();
                        pc = *target;
                    }
                }
                Throw => return Err(Fault::Throw(stack.pop().unwrap())),
                Try(target, finally) => handlers.push(Handler {
                    target: *target,
                    finally: *finally,
                    stack: stack.len(),
                    targets: targets.len(),
                    lists: lists.len(),
                    enumerations: enumerations.len(),
                }),
                Unwind(handler, enumeration) => {
                    handlers.truncate(*handler);
                    enumerations.truncate(*enumeration);
                }
                Rethrow => return Err(pending.pop().unwrap()),
                NameTarget(index, compound) => {
                    let reference = self.name_reference(outer, &program.names[*index])?;
                    if *compound {
                        stack.push(self.get(&reference)?);
                    }
                    targets.push(WriteLocation::Ordinary(reference));
                }
                PrivateTarget(index, compound) => {
                    let base = stack.pop().unwrap();
                    let name = self.private_name(outer, &program.names[*index])?;
                    let reference = super::Reference::Private(base, name);
                    if *compound {
                        stack.push(self.get(&reference)?);
                    }
                    targets.push(WriteLocation::Ordinary(reference));
                }
                DropTarget => {
                    targets.pop().unwrap();
                }
                Step(increment, prefix, mode) => {
                    let (before, after) = self.step_value(stack.pop().unwrap(), *increment)?;
                    self.write_location(targets.pop().unwrap(), after.clone(), *mode)?;
                    stack.push(if *prefix { after } else { before });
                }
                Delete(offset, strict) => {
                    let key = stack.pop().unwrap();
                    let base = stack.pop().unwrap();
                    let reference = self.member_reference_with_key(base, key, *offset)?;
                    let value = self.delete_operand(Operand::Reference(reference), *strict)?;
                    stack.push(value);
                }
                WriteTarget(name, offset, compound) => {
                    let key = match name {
                        Some(key) => Value::String(key.clone()),
                        None => stack.pop().unwrap(),
                    };
                    let base = stack.pop().unwrap();
                    // Numeric typed-array indices have no observable key
                    // coercion. Only retain the view, never a borrowed buffer:
                    // evaluating the RHS may resize or detach its storage.
                    if let (Value::Object(id), Value::Number(n)) = (&base, &key)
                        && let ObjectKind::TypedArray(view) = self.objects[id.0].kind
                        && *n == f64::from(*n as u32)
                    {
                        let index = *n as usize;
                        if *compound {
                            stack.push(self.typed_element(view, index).unwrap_or(Value::Undefined));
                        }
                        targets.push(WriteLocation::Typed(view, index));
                        continue;
                    }
                    let reference = self.member_reference_with_key(base, key, *offset)?;
                    if *compound {
                        stack.push(self.get(&reference)?);
                    }
                    targets.push(WriteLocation::Ordinary(reference));
                }
                Write(mode) => {
                    let value = stack.last().unwrap().clone();
                    self.write_location(targets.pop().unwrap(), value, *mode)?;
                }
                Array(length) => {
                    let object = self.object(ObjectKind::Array(*length))?;
                    stack.push(Value::Object(object));
                }
                Element(index) => {
                    let value = stack.pop().unwrap();
                    let Some(Value::Object(array)) = stack.last() else {
                        unreachable!("array literal")
                    };
                    self.set_property(*array, super::PropertyKey::index(*index as usize), value)?;
                }
                Construct(count, offset) => {
                    let args = stack.split_off(stack.len() - count);
                    let function = stack.pop().unwrap();
                    let value = self.construct_at(function, args, *offset)?;
                    stack.push(value);
                }
                BeginList => lists.push(Vec::new()),
                Append => lists.last_mut().unwrap().push(stack.pop().unwrap()),
                Spread => {
                    let mut items = self.iterate(stack.pop().unwrap())?;
                    while let Some(value) = items.next(self)? {
                        lists.last_mut().unwrap().push(value);
                    }
                }
                ListArray => {
                    let value = self.array_values(lists.pop().unwrap().into_iter())?;
                    stack.push(value);
                }
                ListCall(offset) => {
                    let function = stack.pop().unwrap();
                    let this = stack.pop().unwrap();
                    let value = self
                        .call(function, this, lists.pop().unwrap())
                        .map_err(|fault| fault.at_call(*offset))?;
                    stack.push(value);
                }
                ListConstruct(offset) => {
                    let function = stack.pop().unwrap();
                    let value = self.construct_at(function, lists.pop().unwrap(), *offset)?;
                    stack.push(value);
                }
                Call(count, offset) => {
                    let base = stack.len() - count - 2;
                    if let [key, Read(None, _, false, _), ..] = &program.code[pc..]
                        && let Some(index) = match key {
                            Constant(value) => Some(value),
                            Load(slot) => Some(&stack[*slot]),
                            _ => None,
                        }
                        && let Some((value, size)) = self.projected_copy(&stack[base..], index)
                    {
                        self.charge_projected_copy(size)
                            .map_err(|fault| fault.at_call(*offset))?;
                        self.charge_instructions(2)?;
                        stack.truncate(base);
                        stack.push(value);
                        pc += 2;
                        continue;
                    }
                    // Called programs reuse the arguments as their operand stack.
                    let mut args = Vec::with_capacity(if *count == 0 { 0 } else { count + 8 });
                    args.extend(stack.drain(stack.len() - count..));
                    let function = stack.pop().unwrap();
                    let this = stack.pop().unwrap();
                    let value = self
                        .call(function, this, args)
                        .map_err(|fault| fault.at_call(*offset))?;
                    stack.push(value);
                }
                Unary(op) => {
                    let argument = stack.pop().unwrap();
                    stack.push(self.unary_value(op, argument)?);
                }
                Binary(op) => {
                    let right = stack.pop().unwrap();
                    let left = stack.pop().unwrap();
                    let value = match (*op, &left, &right) {
                        ("+", Value::Number(a), Value::Number(b)) => Value::Number(a + b),
                        ("-", Value::Number(a), Value::Number(b)) => Value::Number(a - b),
                        ("*", Value::Number(a), Value::Number(b)) => Value::Number(a * b),
                        ("<", Value::Number(a), Value::Number(b)) => Value::Boolean(a < b),
                        ("===", ..) => Value::Boolean(left == right),
                        ("!==", ..) => Value::Boolean(left != right),
                        ("==", Value::Number(a), Value::Number(b)) => Value::Boolean(a == b),
                        ("!=", Value::Number(a), Value::Number(b)) => Value::Boolean(a != b),
                        ("in" | "instanceof", ..) => self.binary(op, left, right)?,
                        (_, Value::Number(a), Value::Number(b)) => Self::number_binary(op, *a, *b),
                        _ => self.binary(op, left, right)?,
                    };
                    stack.push(value);
                }
                Copy => stack.push(stack.last().unwrap().clone()),
                Coercible => {
                    if stack.last().unwrap().nullish() {
                        return Err(super::Error::new(
                            ErrorKind::Type,
                            "cannot destructure null or undefined",
                        )
                        .into());
                    }
                }
                Unpack(count) => {
                    let values = self.pattern_values(stack.pop().unwrap(), *count)?;
                    stack.extend(values.into_iter().rev());
                }
                Pop => {
                    stack.pop().unwrap();
                }
                EnterLoop(depth) => {
                    loops.truncate(*depth);
                    loops.push((self.loop_boundary(), self.call_scopes.len()));
                }
                Back(target, depth) => {
                    pc = *target;
                    let (boundary, checkpoint) = &mut loops[*depth];
                    // Every binding made by this iteration left its block.
                    self.release_call_scopes(*checkpoint);
                    self.collect_at_back_edge(boundary, outer, stack);
                }
                Jump(target) => pc = *target,
                ScanBackEdge(scan) => pc = scan.resume(self, stack)?,
                NumericBackEdge(site) => pc = site.resume(self, stack, pc, program, outer)?,
                UnlessNumber(slot, n, target) => {
                    self.charge_instructions(3)?;
                    if !matches!(stack[*slot], Value::Number(value) if value == *n) {
                        pc = *target;
                    }
                }
                WhenFalse(target) => {
                    if !stack.pop().unwrap().truthy() {
                        pc = *target;
                    }
                }
                WhenDefined(target) => {
                    if *stack.last().unwrap() == Value::Undefined {
                        stack.pop();
                    } else {
                        pc = *target;
                    }
                }
                WhenNullish(target, receiver) => {
                    if stack.last().unwrap().nullish() {
                        stack.pop();
                        if *receiver {
                            stack.pop();
                        }
                        stack.push(Value::Undefined);
                        pc = *target;
                    }
                }
                ShortCircuit(op, target) => {
                    if logical_needs_right(op, stack.last().unwrap()).unwrap() {
                        stack.pop();
                    } else {
                        pc = *target;
                    }
                }
                Return => return Ok(stack.pop().unwrap()),
            }
        }
        debug_assert_eq!(stack.len(), program.locals);
        debug_assert!(targets.is_empty() && lists.is_empty());
        debug_assert!(enumerations.is_empty() && handlers.is_empty());
        Ok(Value::Undefined)
    }

    fn literal_object(stack: &[Value]) -> ObjectId {
        let Some(Value::Object(object)) = stack.last() else {
            unreachable!("object literal")
        };
        *object
    }

    #[inline]
    fn read_named_member(
        &mut self,
        base: &Value,
        name: &PropertyKey,
        slot: &Cell<usize>,
    ) -> RuntimeResult<Value> {
        if let Value::Object(id) = base {
            let object = &self.objects[id.0];
            if matches!(object.kind, ObjectKind::Ordinary)
                && object.descriptors.is_empty()
                && let Some((index, value)) = object.properties.get_full(name)
            {
                slot.set(index);
                return Ok(value.clone());
            }
        }
        self.get_member_value(base, name)
    }

    /// Avoid converting a numeric index to a string only to parse it again.
    /// A hole, inherited accessor, reordered key or exotic receiver must run
    /// the normal [[Get]] path with the original receiver.
    pub(super) fn indexed_read(
        &mut self,
        base: &Value,
        key: Value,
        offset: usize,
    ) -> RuntimeResult<Value> {
        if let (Value::Object(id), Value::Number(n)) = (base, &key) {
            let index = *n as u32;
            if f64::from(index) == *n && index != u32::MAX {
                let object = &self.objects[id.0];
                match object.kind {
                    ObjectKind::TypedArray(view) => {
                        return Ok(self
                            .typed_element(view, index as usize)
                            .unwrap_or(Value::Undefined));
                    }
                    ObjectKind::Array(length)
                        if index < length && object.descriptors.is_empty() =>
                    {
                        if let Some(value) = object.properties.dense_values().get(index as usize) {
                            return Ok(value.clone());
                        }
                        if let Some((stored, value)) = object.properties.stored_slot(index as usize)
                            && super::array_index(stored.units()) == Some(index)
                        {
                            return Ok(value.clone());
                        }
                    }
                    _ => {}
                }
            }
        }
        if let Value::String(key) = &key
            && !base.nullish()
        {
            return self.get_member_value(base, &key.clone().into());
        }
        let reference = self.member_reference_with_key(base.clone(), key, offset)?;
        self.get(&reference)
    }
}
