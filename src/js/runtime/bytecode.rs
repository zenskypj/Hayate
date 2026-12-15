//! A small, portable interpreter for functions whose bindings cannot escape.
//! A plan holds only instructions, literal values and names. No executable
//! memory, object IDs, cached getter results or global slots are retained.
//! Compilation is all-or-nothing, before execution has observable effects.
use std::{cell::Cell, collections::HashMap, mem::size_of};

use super::{
    BindingKind, Expr, Function, JsString, ObjectId, ObjectKind, Operand, ParameterPattern,
    PropertyKey, Realm, RuntimeResult, ScopeId, Stmt, Value, logical_needs_right,
    parser::{AssignmentMode, FunctionKind, IterationTarget},
};

const MAX_CODE: usize = 3072;
const MAX_LOCALS: usize = 256;
const MAX_DEPTH: usize = 96;

pub(super) struct Program {
    code: Box<[Instruction]>,
    parameters: usize,
    arguments_slot: Option<usize>,
    locals: usize,
    names: Box<[String]>,
}

enum WriteLocation {
    Ordinary(super::Reference),
    Typed(super::binary::View, usize),
}

enum Instruction {
    Constant(Value),
    This,
    Load(usize),
    Store(usize),
    Update(usize, bool, bool),
    Outer(usize, bool),
    Read(Option<PropertyKey>, usize, bool, Cell<usize>),
    TypeofOuter(usize),
    Object(usize),
    Property(PropertyKey),
    Enumerate,
    NextKey(usize, usize),
    EndKeys,
    Case(usize),
    Throw,
    WriteTarget(Option<JsString>, usize, bool),
    Write(AssignmentMode),
    Call(usize, usize),
    Construct(usize, usize),
    Array(u32),
    Element(u32),
    Unary(&'static str),
    Binary(&'static str),
    Pop,
    Jump(usize),
    WhenFalse(usize),
    ShortCircuit(&'static str, usize),
    Return,
}

#[derive(Default)]
struct Branches {
    labels: Vec<u32>,
    only_label: bool,
    switch: bool,
    enumeration: bool,
    breaks: Vec<usize>,
    continues: Vec<usize>,
}

struct Compiler<'a> {
    slots: HashMap<&'a str, usize>,
    code: Vec<Instruction>,
    names: Vec<String>,
    loops: Vec<Branches>,
}

impl Program {
    pub(super) fn compile(function: &Function, variables: &[String]) -> Option<Self> {
        if function.kind != FunctionKind::Ordinary
            || (function.needs_arguments && (function.arrow || !function.strict))
            || function.rest.is_some()
            || function.parameters.len() + variables.len() > MAX_LOCALS
            || function.body.len() > MAX_CODE
        {
            return None;
        }
        let mut slots = HashMap::new();
        for parameter in &function.parameters {
            let ParameterPattern::Name(name) = &parameter.pattern else {
                return None;
            };
            if parameter.default.is_some() || slots.insert(name.as_str(), slots.len()).is_some() {
                return None;
            }
        }
        for name in variables {
            let slot = slots.len();
            slots.entry(name.as_str()).or_insert(slot);
        }
        let arguments_slot = if function.needs_arguments {
            let slot = slots.len();
            if slots.insert("arguments", slot).is_some() {
                return None;
            }
            Some(slot)
        } else {
            None
        };
        let mut compiler = Compiler {
            slots,
            code: Vec::new(),
            names: Vec::new(),
            loops: Vec::new(),
        };
        for stmt in function.body.iter() {
            compiler.statement(stmt, 0)?;
        }
        Some(Self {
            code: compiler.code.into_boxed_slice(),
            parameters: function.parameters.len(),
            arguments_slot,
            locals: compiler.slots.len(),
            names: compiler.names.into_boxed_slice(),
        })
    }

    pub(super) fn retained_bytes(&self) -> usize {
        self.code.len() * size_of::<Instruction>()
            + self.names.len() * size_of::<String>()
            + self.names.iter().map(String::capacity).sum::<usize>()
    }
}

impl Compiler<'_> {
    fn emit(&mut self, instruction: Instruction) -> usize {
        let offset = self.code.len();
        self.code.push(instruction);
        offset
    }

    fn patch(&mut self, offset: usize) {
        let here = self.code.len();
        match &mut self.code[offset] {
            Instruction::Case(to)
            | Instruction::NextKey(_, to)
            | Instruction::Jump(to)
            | Instruction::WhenFalse(to)
            | Instruction::ShortCircuit(_, to) => *to = here,
            _ => unreachable!("jump instruction"),
        }
    }

    fn statement(&mut self, stmt: &Stmt, depth: usize) -> Option<()> {
        use Instruction::*;
        if depth >= MAX_DEPTH || self.code.len() >= MAX_CODE {
            return None;
        }
        let depth = depth + 1;
        match stmt {
            Stmt::Empty => {}
            Stmt::Expression(expression) => {
                self.expression(expression, depth)?;
                self.emit(Pop);
            }
            Stmt::Bindings(BindingKind::Var, declarations) => {
                for decl in declarations {
                    let ParameterPattern::Name(name) = &decl.pattern else {
                        return None;
                    };
                    if let Some(init) = &decl.init {
                        self.expression(init, depth)?;
                        self.emit(Store(*self.slots.get(name.as_str())?));
                        self.emit(Pop);
                    }
                }
            }
            Stmt::Block(body) => {
                for item in body.iter() {
                    self.statement(item, depth)?;
                }
            }
            Stmt::Return(value) => {
                if let Some(expr) = value {
                    self.expression(expr, depth)?;
                } else {
                    self.emit(Constant(Value::Undefined));
                }
                self.emit(Return);
            }
            Stmt::If(condition, yes, no) => {
                self.expression(condition, depth)?;
                let otherwise = self.emit(WhenFalse(0));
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
                if let Some(stmt) = initializer {
                    self.statement(stmt, depth)?;
                }
                self.loop_body(condition.as_deref(), update.as_deref(), body, depth)?;
            }
            Stmt::While(condition, body) => self.loop_body(Some(condition), None, body, depth)?,
            Stmt::Throw(value) => {
                self.expression(value, depth)?;
                self.emit(Throw);
            }
            Stmt::ForIn(target, input, body) => {
                let name = match target {
                    IterationTarget::Assignment(target) => {
                        let Expr::Name(name) = target.as_ref() else {
                            return None;
                        };
                        name
                    }
                    IterationTarget::Binding(BindingKind::Var, decl) if decl.init.is_none() => {
                        let ParameterPattern::Name(name) = &decl.pattern else {
                            return None;
                        };
                        name
                    }
                    _ => return None,
                };
                let slot = *self.slots.get(name.as_str())?;
                self.expression(input, depth)?;
                self.emit(Enumerate);
                let start = self.emit(NextKey(slot, 0));
                self.loops.push(Branches {
                    enumeration: true,
                    ..Default::default()
                });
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
            }
            Stmt::Switch(value, cases, statements) => {
                // Evaluate case expressions in source order until the first
                // strict match. The body is shared to allow fall-through.
                if cases.len() + statements.len() > MAX_CODE {
                    return None;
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
                self.loops.push(Branches {
                    switch: true,
                    ..Default::default()
                });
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
                self.loops.push(Branches {
                    labels: labels.clone(),
                    only_label: true,
                    ..Default::default()
                });
                self.statement(body, depth)?;
                for jump in self.loops.pop()?.breaks {
                    self.patch(jump);
                }
            }
            Stmt::Break(label) => {
                let branch = self.loops.iter().rposition(|entry| {
                    label.map_or(!entry.only_label, |id| entry.labels.contains(&id))
                })?;
                if self.loops[branch + 1..]
                    .iter()
                    .any(|entry| entry.enumeration)
                {
                    return None;
                }
                let jump = self.emit(Jump(0));
                self.loops[branch].breaks.push(jump);
            }
            Stmt::Continue(None) => {
                let jump = self.emit(Jump(0));
                self.loops
                    .iter_mut()
                    .rev()
                    .find(|entry| !entry.switch && !entry.only_label)?
                    .continues
                    .push(jump);
            }
            _ => return None,
        }
        Some(())
    }

    fn loop_body(
        &mut self,
        test: Option<&Expr>,
        update: Option<&Expr>,
        body: &Stmt,
        depth: usize,
    ) -> Option<()> {
        let start = self.code.len();
        let mut branches = Branches::default();
        if let Some(test) = test {
            self.expression(test, depth)?;
            branches.breaks.push(self.emit(Instruction::WhenFalse(0)));
        }
        self.loops.push(branches);
        self.statement(body, depth)?;
        let branches = self.loops.pop()?;
        for jump in branches.continues {
            self.patch(jump);
        }
        if let Some(update) = update {
            self.expression(update, depth)?;
            self.emit(Instruction::Pop);
        }
        self.emit(Instruction::Jump(start));
        for jump in branches.breaks {
            self.patch(jump);
        }
        Some(())
    }

    fn member(&mut self, base: &Expr, key: &Expr, depth: usize) -> Option<Option<JsString>> {
        self.expression(base, depth)?;
        if let Expr::String(name) = key {
            Some(Some(name.clone()))
        } else {
            self.expression(key, depth)?;
            Some(None)
        }
    }

    fn load_name(&mut self, name: &str, call: bool) -> Option<()> {
        if name == "eval" || (name == "arguments" && !self.slots.contains_key(name)) {
            return None;
        }
        if let Some(&slot) = self.slots.get(name) {
            if call {
                self.emit(Instruction::Constant(Value::Undefined));
            }
            self.emit(Instruction::Load(slot));
        } else {
            let index = self.names.len();
            self.names.push(name.to_owned());
            self.emit(Instruction::Outer(index, call));
        }
        Some(())
    }

    fn expression(&mut self, expr: &Expr, depth: usize) -> Option<()> {
        use Instruction::*;
        if depth >= MAX_DEPTH || self.code.len() >= MAX_CODE {
            return None;
        }
        let depth = depth + 1;
        match expr {
            Expr::Number(n) => {
                self.emit(Constant(Value::Number(*n)));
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
            Expr::This => {
                self.emit(This);
            }
            Expr::Name(name) => self.load_name(name, false)?,
            Expr::Group(item) => self.expression(item, depth)?,
            Expr::Unary("typeof", item) => {
                let mut target = item.as_ref();
                while let Expr::Group(inner) = target {
                    target = inner;
                }
                if let Expr::Name(name) = target
                    && !self.slots.contains_key(name.as_str())
                {
                    if name == "arguments" {
                        return None;
                    }
                    let index = self.names.len();
                    self.names.push(name.to_owned());
                    self.emit(TypeofOuter(index));
                } else {
                    self.expression(item, depth)?;
                }
                self.emit(Unary("typeof"));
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
                let name = self.member(base, key, depth)?;
                self.emit(Read(
                    name.map(PropertyKey::from),
                    *offset,
                    false,
                    Cell::new(0),
                ));
            }
            Expr::Object(entries) => {
                if entries.len() > MAX_CODE {
                    return None;
                }
                self.emit(Object(entries.len()));
                for (key, property) in entries {
                    let (Expr::String(name), super::parser::Property::Data(value)) =
                        (key, property)
                    else {
                        return None;
                    };
                    self.expression(value, depth)?;
                    self.emit(Property(name.clone().into()));
                }
            }
            Expr::Array(items) => {
                if items.len() > MAX_CODE {
                    return None;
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
                for argument in arguments {
                    self.expression(argument, depth)?;
                }
                self.emit(Construct(arguments.len(), *offset));
            }
            Expr::Call(callee, arguments, offset) => {
                match callee.as_ref() {
                    Expr::Member(base, key, offset) => {
                        let name = self.member(base, key, depth)?;
                        self.emit(Read(
                            name.map(PropertyKey::from),
                            *offset,
                            true,
                            Cell::new(0),
                        ));
                    }
                    Expr::Name(name) => self.load_name(name, true)?,
                    _ => return None,
                }
                for arg in arguments {
                    self.expression(arg, depth)?;
                }
                self.emit(Call(arguments.len(), *offset));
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
            Expr::Update(op, prefix, _, target) => {
                let Expr::Name(name) = target.as_ref() else {
                    return None;
                };
                self.emit(Update(
                    *self.slots.get(name.as_str())?,
                    *op == "++",
                    *prefix,
                ));
            }
            Expr::Assignment(op, mode, target, value) => {
                if matches!(*op, "&&=" | "||=" | "??=") {
                    return None;
                }
                let local = match target.as_ref() {
                    Expr::Name(name) => {
                        let slot = *self.slots.get(name.as_str())?;
                        if *op != "=" {
                            self.emit(Load(slot));
                        }
                        Some(slot)
                    }
                    Expr::Member(base, key, offset) => {
                        let name = self.member(base, key, depth)?;
                        self.emit(WriteTarget(name, *offset, *op != "="));
                        None
                    }
                    _ => return None,
                };
                self.expression(value, depth)?;
                if *op != "=" {
                    self.emit(Binary(op.strip_suffix('=')?));
                }
                self.emit(local.map_or(Write(*mode), Store));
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

impl Realm {
    pub(super) fn execute_program(
        &mut self,
        program: &Program,
        outer: ScopeId,
        receiver: Option<Value>,
        arguments: Vec<Value>,
        callee: ObjectId,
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
        let result = crate::js::with_js_stack(|| {
            self.run_program(program, outer, receiver, arguments, callee)
        });
        self.allocations -= live;
        result
    }

    fn run_program(
        &mut self,
        program: &Program,
        outer: ScopeId,
        receiver: Option<Value>,
        mut stack: Vec<Value>,
        callee: ObjectId,
    ) -> RuntimeResult<Value> {
        use Instruction::*;
        let mut targets = Vec::new();
        let mut enumerations = Vec::new();
        let mut pc = 0;
        {
            let arguments = if let Some(slot) = program.arguments_slot {
                let array = self.array_values(stack.iter().cloned())?;
                self.install_arguments_callee(&array, callee)?;
                Some((slot, array))
            } else {
                None
            };
            stack.truncate(program.parameters);
            stack.reserve(program.locals - stack.len() + 8);
            stack.resize(program.locals, Value::Undefined);
            if let Some((slot, value)) = arguments {
                stack[slot] = value;
            }
        }
        while let Some(instruction) = program.code.get(pc) {
            self.charge(1)?;
            pc += 1;
            match instruction {
                Constant(value) => stack.push(value.clone()),
                This => stack.push(match &receiver {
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
                    let before = self.to_numeric_operand(stack[*index].clone())?;
                    let after = match &before {
                        Value::Number(number) => {
                            Value::Number(number + if *increment { 1.0 } else { -1.0 })
                        }
                        Value::BigInt(big) => {
                            let one = super::BigInt::from_i64(1);
                            Value::BigInt(if *increment {
                                big.add(&one)
                            } else {
                                big.sub(&one)
                            })
                        }
                        _ => unreachable!("ToNumeric returns a Number or BigInt"),
                    };
                    stack[*index] = after.clone();
                    stack.push(if *prefix { after } else { before });
                }
                Outer(index, call) => {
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
                                && let Some((key, value)) = object.properties.get_index(slot.get())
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
                Object(count) => {
                    let id = self.object(ObjectKind::Ordinary)?;
                    self.objects[id.0].properties.reserve(*count);
                    stack.push(Value::Object(id));
                }
                Property(key) => {
                    let value = stack.pop().unwrap();
                    let Some(Value::Object(object)) = stack.last() else {
                        unreachable!("object literal")
                    };
                    self.literal_value(*object, Some(key.clone()), value)?;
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
                Throw => return Err(super::Fault::Throw(stack.pop().unwrap())),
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
                    match targets.pop().unwrap() {
                        WriteLocation::Ordinary(reference) => {
                            self.set_assignment(reference, value, *mode)?
                        }
                        WriteLocation::Typed(view, index) => {
                            if *mode == AssignmentMode::StrictProperty
                                || !self.objects[view.buffer.0].immutable_buffer
                            {
                                self.write_typed_element(view, index, value)?;
                            }
                        }
                    }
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
                    let value = self
                        .construct(function, args)
                        .map_err(|fault| match fault {
                            super::Fault::Error(mut error) => {
                                error.offset.get_or_insert(*offset);
                                super::Fault::Error(error)
                            }
                            other => other,
                        })?;
                    stack.push(value);
                }
                Call(count, offset) => {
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
                Pop => {
                    stack.pop().unwrap();
                }
                Jump(target) => pc = *target,
                WhenFalse(target) => {
                    if !stack.pop().unwrap().truthy() {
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
        debug_assert!(targets.is_empty());
        debug_assert!(enumerations.is_empty());
        Ok(Value::Undefined)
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
                && let Some((index, _, value)) = object.properties.get_full(name)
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
                        if let Some((stored, value)) = object.properties.get_index(index as usize)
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
