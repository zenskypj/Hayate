//! Lower number loops with at most one conditional to a bounded register IR. The only
//! observable boundaries are the entry guards, budget polls and normal exit.
//! No object, scope, or address from a particular invocation enters the IR.

use super::{Instruction, ObjectKind, Program, Realm, RuntimeResult, ScopeId, Value};
use std::{cell::Cell, mem::size_of};

mod dispatch;
#[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64", not(miri)))]
mod native;
pub(super) use dispatch::Table;
#[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64", not(miri)))]
pub(in crate::js::runtime) use native::Kernel;
mod reduction;
mod series;

const REGISTERS: usize = 64;
const WARMUP: u8 = 8;
type Reg = u8;

#[derive(Clone, Copy)]
enum Input {
    Local(usize),
    Literal(f64),
}

#[derive(Clone, Copy)]
enum Compare {
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
}

#[derive(Clone, Copy)]
enum Arithmetic {
    Copy,
    Add,
    Sub,
    Mul,
    Div,
    Rem,
}

struct Op {
    kind: Arithmetic,
    dst: Reg,
    lhs: Reg,
    rhs: Reg,
}

/// The inputs also describe the exit mapping. Temporaries occupy higher
/// register numbers interleaved with inputs and never escape to JS.
struct Plan {
    branch: Option<Box<Branch>>,
    lookup: Option<dispatch::Lookup>,
    inputs: Box<[(Reg, Input)]>,
    ops: Box<[Op]>,
    condition: (Compare, Reg, Reg),
    iteration_steps: u32,
}

pub(super) struct Site {
    header: usize,
    countdown: Cell<u8>,
    #[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64", not(miri)))]
    kernel_id: Cell<u64>,
    // Calls require fresh binding checks at each entry. Never cache
    // a resolved target across invocations, even for the same AST.
    plan: Option<Plan>,
}

#[derive(Default)]
struct Builder {
    lookup: Option<dispatch::Lookup>,
    inputs: Vec<(Reg, Input)>,
    ops: Vec<Op>,
    next: Reg,
    call_steps: u32,
}

struct Environment<'a> {
    realm: &'a mut Realm,
    program: &'a Program,
    outer: ScopeId,
}

struct Branch {
    test: (Compare, Reg, Reg),
    yes: Box<[Op]>,
    no: Box<[Op]>,
    yes_steps: u32,
    no_steps: u32,
}

impl Compare {
    fn parse(op: &str) -> Option<Self> {
        Some(match op {
            "<" => Compare::Lt,
            "<=" => Compare::Le,
            ">" => Compare::Gt,
            ">=" => Compare::Ge,
            "==" | "===" => Compare::Eq,
            "!=" | "!==" => Compare::Ne,
            _ => return None,
        })
    }
    fn check((cmp, l, r): (Self, Reg, Reg), regs: &[f64; REGISTERS]) -> bool {
        let (a, b) = (regs[l as usize], regs[r as usize]);
        match cmp {
            Compare::Lt => a < b,
            Compare::Le => a <= b,
            Compare::Gt => a > b,
            Compare::Ge => a >= b,
            Compare::Eq => a == b,
            Compare::Ne => a != b,
        }
    }
}

impl Arithmetic {
    fn parse(op: &str) -> Option<Self> {
        Some(match op {
            "+" => Self::Add,
            "-" => Self::Sub,
            "*" => Self::Mul,
            "/" => Self::Div,
            "%" => Self::Rem,
            _ => return None,
        })
    }
}

impl Builder {
    fn register(&mut self) -> Option<Reg> {
        let reg = self.next;
        if usize::from(reg) >= REGISTERS {
            return None;
        }
        self.next += 1;
        Some(reg)
    }

    fn input(&mut self, source: Input) -> Option<Reg> {
        for &(reg, input) in &self.inputs {
            let same = match (input, source) {
                (Input::Local(a), Input::Local(b)) => a == b,
                (Input::Literal(a), Input::Literal(b)) => a.to_bits() == b.to_bits(),
                _ => false,
            };
            if same {
                return Some(reg);
            }
        }
        let reg = self.register()?;
        self.inputs.push((reg, source));
        Some(reg)
    }

    fn operand(&mut self, instruction: &Instruction) -> Option<Reg> {
        self.input(match instruction {
            Instruction::Load(slot) => Input::Local(*slot),
            Instruction::Constant(Value::Number(n)) => Input::Literal(*n),
            _ => return None,
        })
    }

    // Resolve a plain lexical binding without invoking accessors, proxy
    // traps, module aliases or with-environment hooks. No instruction in
    // the resulting loop can mutate that binding or call user code.
    fn inline_leaf(&mut self, env: &mut Environment, name: usize, args: &[Reg]) -> Option<Reg> {
        use Instruction::*;
        let realm = &mut env.realm;
        if realm.trace_enabled
            || realm.profile.is_some()
            || realm.call_depth >= realm.limits.call_depth
        {
            return None;
        }
        let mut scope = env.outer;
        let id = loop {
            let entry = &realm.scopes[scope];
            if entry.object.is_some() || realm.has_module_aliases(scope) {
                return None;
            }
            if let Some(binding) = entry.bindings.get(&env.program.names[name]) {
                let Some(Value::Object(id)) = binding.value else {
                    return None;
                };
                break id;
            }
            scope = entry.outer?;
        };
        let object = &realm.objects[id.0];
        let ObjectKind::Function(closure) = &object.kind else {
            return None;
        };
        if object.realm != realm.intrinsics.id
            || realm.classes.contains_key(&id)
            || realm.method_homes.contains_key(&id)
        {
            return None;
        }
        let plan = realm.function_plans.prepare(&closure.function);
        let program = plan.slot_program()?;
        if program.arguments_slot.is_some()
            || program.parameters != args.len()
            || program.locals != args.len()
            || realm.allocations.saturating_add(1 + program.locals) > realm.limits.allocations
        {
            return None;
        }
        if let Some(table) = &program.table {
            let [arg] = *args else { return None };
            // Before a variable-cost call only temporaries may have
            // changed. This lets us retry the whole iteration at a poll.
            if self.lookup.is_some()
                || self
                    .ops
                    .iter()
                    .any(|op| self.inputs.iter().any(|(reg, _)| *reg == op.dst))
            {
                return None;
            }
            let dst = self.register()?;
            self.lookup = Some(dispatch::Lookup {
                table: table.clone(),
                split: self.ops.len(),
                arg,
                dst,
            });
            self.call_steps += 1;
            return Some(dst);
        }
        let [expr @ .., Return] = &*program.code else {
            return None;
        };
        if expr.len() > 32 {
            return None;
        }
        let mut stack = Vec::new();
        for op in expr {
            match op {
                Load(slot) => stack.push(*args.get(*slot)?),
                Constant(Value::Number(n)) => stack.push(self.input(Input::Literal(*n))?),
                Binary(operator) => {
                    let rhs = stack.pop()?;
                    let lhs = stack.pop()?;
                    let dst = self.register()?;
                    self.ops.push(Op {
                        kind: Arithmetic::parse(operator)?,
                        dst,
                        lhs,
                        rhs,
                    });
                    stack.push(dst);
                }
                _ => return None,
            }
        }
        let [result] = stack[..] else { return None };
        // In addition to the Call instruction, call_in_scope charges one
        // step and the callee executes its own instructions through Return.
        self.call_steps += 1 + program.code.len() as u32;
        Some(result)
    }

    // Accept only whole expression statements. In particular, never alias
    // an earlier load across a nested assignment or a postfix update.
    fn statement(&mut self, code: &[Instruction], env: &mut Option<Environment>) -> Option<()> {
        use Instruction::*;
        if let [Update(slot, increment, _)] = code {
            let dst = self.input(Input::Local(*slot))?;
            let rhs = self.input(Input::Literal(1.0))?;
            let kind = if *increment {
                Arithmetic::Add
            } else {
                Arithmetic::Sub
            };
            self.ops.push(Op {
                kind,
                dst,
                lhs: dst,
                rhs,
            });
            return Some(());
        }
        let [expr @ .., Store(slot)] = code else {
            return None;
        };
        let dst = self.input(Input::Local(*slot))?;
        let mut stack = Vec::new();
        let mut pending = None;
        for (i, instruction) in expr.iter().enumerate() {
            if let Outer(name, true) = instruction {
                if pending.is_some() {
                    return None;
                }
                pending = Some((*name, stack.len()));
            } else if let Call(count, _) = instruction {
                let (name, base) = pending.take()?;
                if stack.len() != base + count {
                    return None;
                }
                let result = if let Some(env) = env {
                    self.inline_leaf(env, name, &stack[base..])?
                } else {
                    // Validate the stack shape now. Resolve on hot entry.
                    self.register()?
                };
                stack.truncate(base);
                stack.push(result);
            } else if let Binary(operator) = instruction {
                let kind = Arithmetic::parse(operator)?;
                let rhs = stack.pop()?;
                let lhs = stack.pop()?;
                let out = if i + 1 == expr.len() {
                    dst
                } else {
                    self.register()?
                };
                self.ops.push(Op {
                    kind,
                    dst: out,
                    lhs,
                    rhs,
                });
                stack.push(out);
            } else {
                stack.push(self.operand(instruction)?);
            }
        }
        if pending.is_some() {
            return None;
        }
        let [src] = stack[..] else { return None };
        if src != dst {
            self.ops.push(Op {
                kind: Arithmetic::Copy,
                dst,
                lhs: src,
                rhs: src,
            });
        }
        Some(())
    }
}

impl Site {
    pub(super) fn lower(header: usize, code: &[Instruction]) -> Option<Box<Self>> {
        let plan = Plan::lower(header, code, None)?;
        let dynamic = code.iter().any(|op| matches!(op, Instruction::Call(..)));
        Some(Box::new(Self {
            header,
            countdown: Cell::new(WARMUP),
            #[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64", not(miri)))]
            kernel_id: Cell::new(0),
            plan: (!dynamic).then_some(plan),
        }))
    }
}

impl Plan {
    fn lower(header: usize, code: &[Instruction], mut env: Option<Environment>) -> Option<Self> {
        use Instruction::*;
        let [left, right, Binary(op), WhenFalse(exit), body @ .., back] = code else {
            return None;
        };
        if *exit != header + code.len()
            || code.len() > 256
            || match back {
                Jump(target) => *target != header,
                NumericBackEdge(site) => site.header != header,
                _ => true,
            }
        {
            return None;
        }
        let compare = Compare::parse(op)?;
        let mut builder = Builder::default();
        let condition = (compare, builder.operand(left)?, builder.operand(right)?);
        let mut remaining = body;
        let mut branch = None;
        let mut base_steps = code.len() as u32;
        if let [lhs, rhs, Binary(cmp), WhenFalse(otherwise), arms @ ..] = body {
            // Both arms consist of complete expression statements, followed
            // by a common suffix (usually the loop increment).
            if body.iter().any(|op| matches!(op, Call(..))) {
                return None;
            }
            let test = (
                Compare::parse(cmp)?,
                builder.operand(lhs)?,
                builder.operand(rhs)?,
            );
            let (then_part, tail) = arms.split_at_checked(otherwise.checked_sub(header + 8)?)?;
            let [yes @ .., Jump(join)] = then_part else {
                return None;
            };
            let (no, suffix) = tail.split_at_checked(join.checked_sub(*otherwise)?)?;
            let yes_steps = then_part.len() as u32;
            let no_steps = no.len() as u32;
            base_steps -= yes_steps + no_steps;
            let mut lower_arm = |mut arm: &[Instruction]| {
                while !arm.is_empty() {
                    let end = arm.iter().position(|op| matches!(op, Pop))?;
                    builder.statement(&arm[..end], &mut None)?;
                    arm = &arm[end + 1..];
                }
                Some(std::mem::take(&mut builder.ops).into_boxed_slice())
            };
            branch = Some(Box::new(Branch {
                test,
                yes: lower_arm(yes)?,
                no: lower_arm(no)?,
                yes_steps,
                no_steps,
            }));
            remaining = suffix;
        }
        while !remaining.is_empty() {
            let end = remaining.iter().position(|op| matches!(op, Pop))?;
            builder.statement(&remaining[..end], &mut env)?;
            remaining = &remaining[end + 1..];
        }
        Some(Self {
            condition,
            inputs: builder.inputs.into_boxed_slice(),
            ops: builder.ops.into_boxed_slice(),
            iteration_steps: base_steps + builder.call_steps,
            lookup: builder.lookup,
            branch,
        })
    }
}

impl Site {
    pub(super) fn retained_bytes(&self) -> usize {
        size_of::<Self>()
            + self.plan.as_ref().map_or(0, |p| {
                size_of_val(&*p.inputs)
                    + size_of_val(&*p.ops)
                    + p.branch.as_ref().map_or(0, |b| {
                        size_of::<Branch>() + size_of_val(&*b.yes) + size_of_val(&*b.no)
                    })
            })
    }

    pub(super) fn resume(
        &self,
        realm: &mut Realm,
        stack: &mut [Value],
        exit: usize,
        program: &Program,
        outer: ScopeId,
    ) -> RuntimeResult<usize> {
        if let Some(left) = self.countdown.get().checked_sub(1) {
            self.countdown.set(left);
            return Ok(self.header);
        }
        let resolved;
        let plan = if let Some(plan) = &self.plan {
            plan
        } else {
            let env = Environment {
                realm,
                program,
                outer,
            };
            let Some(plan) = Plan::lower(self.header, &program.code[self.header..exit], Some(env))
            else {
                self.countdown.set(WARMUP);
                return Ok(self.header);
            };
            resolved = plan;
            &resolved
        };
        let mut regs = [0.0; REGISTERS];
        for &(reg, input) in &plan.inputs {
            regs[reg as usize] = match input {
                Input::Literal(n) => n,
                Input::Local(slot) => {
                    let Value::Number(n) = stack[slot] else {
                        // No instructions have run since the back edge.
                        self.countdown.set(WARMUP);
                        return Ok(self.header);
                    };
                    n
                }
            };
        }
        let done = plan.run(realm, &mut regs, self)?;
        for &(reg, input) in &plan.inputs {
            if let Input::Local(slot) = input {
                stack[slot] = Value::Number(regs[reg as usize]);
            }
        }
        Ok(if done { exit } else { self.header })
    }
}

impl Plan {
    fn run(
        &self,
        realm: &mut Realm,
        regs: &mut [f64; REGISTERS],
        site: &Site,
    ) -> RuntimeResult<bool> {
        let inlined = site.plan.is_none();
        if self.branch.is_none()
            && self.lookup.is_none()
            && self.try_series(realm, regs, inlined)?
        {
            return Ok(true);
        }

        #[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64", not(miri)))]
        let (mut warmup, mut ready) = {
            // Only a static plan can reuse code. Binding-dependent plans are
            // resolved afresh on each entry, even for identical argument types.
            let hit = !inlined
                && realm.profile.is_none()
                && realm
                    .numeric_kernel
                    .as_ref()
                    .is_some_and(|k| k.id == site.kernel_id.get());
            (if hit { 0 } else { 128u32 }, hit)
        };
        loop {
            #[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64", not(miri)))]
            {
                if warmup > 0 {
                    warmup -= 1;
                    if warmup == 0
                        && self.lookup.is_none()
                        && realm.profile.is_none()
                        && !(inlined && realm.deadline.is_some())
                    {
                        // Evict before allocating so at most one page is live.
                        realm.numeric_kernel = None;
                        realm.numeric_kernel = native::Kernel::compile(self);
                        if let Some(kernel) = &realm.numeric_kernel {
                            if !inlined {
                                site.kernel_id.set(kernel.id);
                            }
                            ready = true;
                        }
                    }
                }
                if ready && let Some(kernel) = &realm.numeric_kernel {
                    let cost = self.iteration_steps
                        + self
                            .branch
                            .as_ref()
                            .map_or(0, |b| b.yes_steps.max(b.no_steps));
                    let mut budget = realm.steps.min(65536) as u32;
                    if realm.deadline.is_some() {
                        budget = budget.min(4095 - realm.charge_ticks % 4096);
                    }
                    let limit = budget / cost;
                    if limit != 0 {
                        let (completed, yes) = kernel.execute(regs, limit);
                        let used = completed * self.iteration_steps
                            + self
                                .branch
                                .as_ref()
                                .map_or(0, |b| yes * b.yes_steps + (completed - yes) * b.no_steps);
                        realm.steps -= used as usize;
                        realm.charge_ticks = realm.charge_ticks.wrapping_add(used);
                        if completed < limit {
                            realm.charge_instructions(4)?;
                            return Ok(true);
                        }
                        continue;
                    }
                    // The iteration spanning a poll or limit uses the
                    // original path below, including inlined-call recovery.
                }
            }
            if !Compare::check(self.condition, regs) {
                realm.charge_instructions(4)?;
                return Ok(true);
            }
            let mut steps = self.iteration_steps;
            let mut ops = &*self.ops;
            if let Some(lookup) = &self.lookup {
                let (prefix, suffix) = ops.split_at(lookup.split);
                Self::apply(prefix, regs);
                let (value, cost) = lookup.table.lookup(regs[lookup.arg as usize]);
                regs[lookup.dst as usize] = value;
                steps += cost;
                ops = suffix;
            }
            if let Some(branch) = &self.branch {
                let (arm, cost) = if Compare::check(branch.test, regs) {
                    (&branch.yes, branch.yes_steps)
                } else {
                    (&branch.no, branch.no_steps)
                };
                steps += cost;
                Self::apply(arm, regs);
            }
            // Resume at the loop header before a potential interrupt in
            // an inlined call, so the original call offset is reported.
            if inlined
                && (realm.steps < steps as usize
                    || (realm.deadline.is_some() && steps >= 4096 - realm.charge_ticks % 4096))
            {
                return Ok(false);
            }
            realm.charge_instructions(steps)?;
            Self::apply(ops, regs);
        }
    }

    #[inline]
    fn apply(ops: &[Op], regs: &mut [f64; REGISTERS]) {
        for op in ops {
            let a = regs[op.lhs as usize];
            let b = regs[op.rhs as usize];
            regs[op.dst as usize] = match op.kind {
                Arithmetic::Copy => a,
                Arithmetic::Add => a + b,
                Arithmetic::Sub => a - b,
                Arithmetic::Mul => a * b,
                Arithmetic::Div => a / b,
                Arithmetic::Rem => {
                    // Exact positive integers can use integer remainder.
                    // Negative dividends (including -0) need JS signed zero.
                    let x = a as u32;
                    let y = b as u32;
                    if !a.is_sign_negative() && y != 0 && f64::from(x) == a && f64::from(y) == b {
                        f64::from(x % y)
                    } else {
                        a % b
                    }
                }
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Program, Stmt};
    use super::*;
    use crate::js::{
        ErrorKind, parser,
        runtime::{Fault, execution_plan::FunctionPlan},
    };

    fn compile(source: &str) -> Program {
        let statements = parser::parse(source).unwrap();
        let Stmt::Function(function) = &statements[0] else {
            panic!("function required")
        };
        FunctionPlan::new(function).into_program().unwrap()
    }

    fn run(program: &Program, n: Value, steps: usize) -> (Result<Value, ErrorKind>, usize, u32) {
        let mut realm = Realm::default();
        realm.steps = steps;
        realm.charge_ticks = u32::MAX - 211;
        let result = realm
            .run_detached(program, vec![n])
            .map_err(|fault| match fault {
                Fault::Error(error) => error.kind,
                Fault::Throw(v) => panic!("unexpected throw: {v:?}"),
            });
        (result, realm.steps, realm.charge_ticks)
    }

    #[test]
    fn same_result_and_budget_as_unspecialized_bytecode() {
        let source =
            "function f(n) { let x = 1; for (let i=0; i<n; i++) x = (x*17+i)%65521; return x; }";
        let fast = compile(source);
        let mut plain = compile(source);
        let mut sites = 0;
        for op in &mut plain.code {
            if let Instruction::NumericBackEdge(site) = op {
                *op = Instruction::Jump(site.header);
                sites += 1;
            }
        }
        assert_eq!(sites, 1);
        for (bound, steps) in [
            (500., 20000),
            (0., 90),
            (30., 211),
            (500., 4999),
            (1.5, 500),
        ] {
            let n = Value::Number(bound);
            assert_eq!(run(&fast, n.clone(), steps), run(&plain, n, steps));
        }
        // The hot site sees a string and resumes at the original condition.
        assert_eq!(
            run(&fast, Value::String("20".into()), 2000),
            run(&plain, Value::String("20".into()), 2000)
        );
    }

    #[cfg(all(any(target_os = "linux", windows), target_arch = "x86_64", not(miri)))]
    #[test]
    fn kernel_is_reused_only_for_the_same_static_loop_until_checkpoint() {
        let first = compile("function f(n){ var x=1; for(var i=0;i<n;i++)x=i-x;return x;}");
        let second = compile("function g(n){ var x=1; for(var i=0;i<n;i++)x=x*0.5+i;return x;}");
        let mut realm = Realm::default();
        let mut invoke = |program: &Program, n: u32, scale: bool| {
            let result = realm
                .run_detached(program, vec![Value::Number(n as f64)])
                .unwrap();
            let expected = (0..n).fold(1., |x, i| {
                if scale {
                    x * 0.5 + i as f64
                } else {
                    i as f64 - x
                }
            });
            assert_eq!(result, Value::Number(expected));
            realm.numeric_kernel.as_ref().map(|k| k.id)
        };
        let Some(id) = invoke(&first, 513, false) else {
            // Hosts with dynamic code disabled use the portable interpreter.
            return;
        };
        assert_eq!(invoke(&first, 314, false), Some(id));
        let next = invoke(&second, 319, true).unwrap();
        assert_ne!(next, id);
        assert_eq!(invoke(&first, 17, false), Some(next));
        assert_ne!(invoke(&first, 512, false), Some(next));
        realm.run_microtask_checkpoint(false);
        assert!(realm.numeric_kernel.is_none());
    }

    #[test]
    fn wide_loop_preserves_branch_results_and_budget() {
        let source = "function f(n){var a=0.25,b=0,c=0,d=0,e=0,f1=0,g=0;
            for(var i=0;i<n;i++){
                if(a<0.5) a=a*1.9375; else a=(1-a)*1.9375;
                b=b*0.75+a*0.25; c=c*0.75+b*0.25; d=d*0.75+c*0.25;
                e=e*0.75+d*0.25; f1=f1*0.75+e*0.25; g=g*0.75+f1*0.25;
            } return g;}";
        let fast = compile(source);
        let mut plain = compile(source);
        let mut replaced = false;
        for op in &mut plain.code {
            if let Instruction::NumericBackEdge(site) = op {
                let plan = site.plan.as_ref().unwrap();
                assert!(plan.ops.iter().any(|op| op.dst >= 15));
                *op = Instruction::Jump(site.header);
                replaced = true;
            }
        }
        assert!(replaced);
        for steps in [65535, 65536, 65537, 500000] {
            let n = Value::Number(2000.);
            assert_eq!(run(&fast, n.clone(), steps), run(&plain, n, steps));
        }
    }

    #[test]
    fn long_numeric_loops_keep_exact_ticks_and_step_limits() {
        let source = "function f(n){var x=1; for(var i=0;i<n;i++) x=i-x; return x;}";
        let fast = compile(source);
        let mut plain = compile(source);
        let mut replaced = false;
        for op in &mut plain.code {
            if let Instruction::NumericBackEdge(site) = op {
                *op = Instruction::Jump(site.header);
                replaced = true;
            }
        }
        assert!(replaced);
        for steps in [4095, 4096, 4097, 65535, 65536, 65537, 200000] {
            let n = Value::Number(10000.);
            assert_eq!(run(&fast, n.clone(), steps), run(&plain, n, steps));
        }
    }

    #[test]
    fn loop_summaries_match_bytecode_with_rounding_and_budget_boundaries() {
        for body in [
            "var x=0; for(var i=0;i<n;i++) {x+=i; x-=i; x+=1;} return x;",
            "var x=0; for(var i=n;i>=0;i-=3) x+=i; return x+i;",
            "var x=1; for(var i=0;i<n;i++) x=(x*17+i)%65521; return x;",
            "var x=7; for(var i=5;i<=n;i+=3) x=(x*11+i+19)%103; return x+i;",
            "var x=1; for(var i=0;i<n;i++) x=(x*17-i)%65521; return x;",
            "var x=9007199254740900; for(var i=0;i<n;i++) {x+=i; x-=i;} return x;",
            "var x=1; var y=0; for(var i=0;i<n;i++){y+=i;x+=y;} return x;",
            "var x=1; for(var i=0;i<n;i++) x=i-x; return x;",
            "var x=0.375; for(var i=0;i<n;i++) x=3.875*x*(1-x)+0.0001; return x;",
            "var x=0.375; for(var i=0;i<n;i++) {if(x<0.5) x=x*1.9375; else x=(1-x)*1.9375;} return x;",
            "var x=1; for(var i=0;i<n;i++) {if(x>=4) {x-=4; x+=1;} else x+=2;} return x;",
        ] {
            let source = format!("function f(n){{{body}}}");
            let fast = compile(&source);
            let mut plain = compile(&source);
            let mut found = false;
            for op in &mut plain.code {
                if let Instruction::NumericBackEdge(site) = op {
                    *op = Instruction::Jump(site.header);
                    found = true;
                }
            }
            assert!(found, "{body}");
            for (bound, steps) in [
                (500., 100000),
                (1024., 4000),
                (1024., 100000),
                (300.5, 100000),
            ] {
                let n = Value::Number(bound);
                assert_eq!(
                    run(&fast, n.clone(), steps),
                    run(&plain, n, steps),
                    "{body}"
                );
            }
        }
    }

    #[test]
    fn table_and_scan_match_original_instructions_including_poll_and_error_offsets() {
        for (setup, source) in [
            (
                "function f(x){if(x===2)return 7;if(x===3)return 8;if(x===4)return 3;if(x===5)return 11;return -1;}",
                "function g(){var x=0;for(var i=0;i<600;i++) x+=f(i%7);return x;}",
            ),
            (
                "var data=[];for(var j=0;j<600;j++) data.push(j*0.25);",
                "function g(){var a=data;var x=0;for(var i=0;i<a.length;i++) x+=a[i];return x;}",
            ),
        ] {
            let fast = compile(source);
            let mut plain = compile(source);
            let mut count = 0;
            for op in &mut plain.code {
                let header = match op {
                    Instruction::NumericBackEdge(site) => site.header,
                    Instruction::ScanBackEdge(scan) => scan.header,
                    _ => continue,
                };
                *op = Instruction::Jump(header);
                count += 1;
            }
            assert_eq!(count, 1);
            let eval = |p: &Program, budget| {
                let mut realm = Realm::default();
                realm.evaluate(setup).unwrap();
                realm.steps = budget;
                realm.charge_ticks = u32::MAX - 500;
                let v = realm.run_detached(p, vec![]).map_err(|f| match f {
                    Fault::Error(e) => (e.kind, e.offset),
                    _ => panic!(),
                });
                (v, realm.steps, realm.charge_ticks, realm.allocations)
            };
            for budget in [501, 502, 2049, 4096, 8192, 100000] {
                assert_eq!(eval(&fast, budget), eval(&plain, budget), "{source}");
            }
        }
    }

    #[test]
    fn compiled_and_generic_iterations_preserve_number_semantics() {
        let mut realm = Realm::default();
        let result = realm
            .evaluate(
                r#"
            function sum(x) { var i = 0; while (i < 24) { x += 1; i++; } return x; }
            function down(x) { for (var i=32; i>=1; --i) x /= 2; return x; }
            function copy(x) { var y=0; for (var i=0; i!==32; ++i) y=x; return y; }
            var i = 73;
            function local() { let y=0; for(let i=0; i<32; i++) y+=i; return y+i; }
            function capture() { var f; for(let i=0;i<16;i++) if(i===4) f=()=>i; return f(); }
            sum(1)===25 && sum('')==='1'.repeat(24) && sum(2)===26 &&
            Object.is(down(-0),-0) && Number.isNaN(down(NaN)) &&
            copy(Infinity)===Infinity && local()===569 && capture()===4
        "#,
            )
            .unwrap();
        assert_eq!(result, Value::Boolean(true));
    }

    #[test]
    fn numeric_loops_poll_deadline_and_keep_side_effects_on_bytecode() {
        let mut realm = Realm::default();
        realm.steps = usize::MAX;
        realm.charge_ticks = 0;
        realm.deadline = Some(std::time::Instant::now());
        let program = compile("function f(){ var i=0; while(i<100000) i++; return i; }");
        let result = realm.run_detached(&program, vec![]);
        assert!(matches!(result, Err(Fault::Error(e)) if e.kind == ErrorKind::Limit));
        assert_eq!(realm.charge_ticks, 4096);
        for source in [
            "function f(x){ for(var i=0;i<32;i++) x.value += 1; }",
            "function f(x){ for(var i=0;i<32;i++) x(i); }",
            "function f(x){ for(var i=0;i<32;i++) x += i++; }",
            "function f(x){ for(var i=0;i<32;i++) if (i>8) break; }",
        ] {
            assert!(
                !compile(source)
                    .code
                    .iter()
                    .any(|op| matches!(op, Instruction::NumericBackEdge(_)))
            );
        }
    }
    #[test]
    fn inline_guards_recheck_targets_and_preserve_side_effects() {
        let mut realm = Realm::default();
        let value = realm
            .evaluate(
                r#"
            function leaf(a,b) { return a*b + 2; }
            function run() {
                var x = 0;
                for (var i=0; i<40; i++) x += leaf(i, 2);
                return x;
            }
            if (run() !== 1640) throw "math";
            leaf = function(a,b) { return a-b; };
            if (run() !== 700) throw "changed";
            var seen = 0;
            leaf = function(a,b) { seen++; return a+b; };
            if (run() !== 860 || seen !== 40) throw "effect";
            leaf = new Proxy(leaf, { apply() { seen++; return 1; } });
            if (run() !== 40 || seen !== 80) throw "proxy";
            leaf = function(a,b) { return a+b; };
            function strings() {
                var x = "";
                for (var i=0; i<30; i++) x += leaf(i, "!");
                return x;
            }
            strings().endsWith("28!29!")
        "#,
            )
            .unwrap();
        assert_eq!(value, Value::Boolean(true));
    }

    #[test]
    fn inlined_calls_charge_the_same_frame_and_steps() {
        let source = "function run(){var x=0; for(var i=0;i<60;i++) x+=leaf(i,2); return x;}";
        let fast = compile(source);
        let mut plain = compile(source);
        let mut found = false;
        for op in &mut plain.code {
            if let Instruction::NumericBackEdge(site) = op {
                assert!(site.plan.is_none());
                *op = Instruction::Jump(site.header);
                found = true;
            }
        }
        assert!(found);
        let evaluate = |program: &Program, steps| {
            let mut realm = Realm::default();
            realm
                .evaluate("function leaf(a,b){return a*b + 1;}")
                .unwrap();
            realm.steps = steps;
            realm.charge_ticks = 0;
            let result = realm.run_detached(program, vec![]).map_err(|e| match e {
                Fault::Error(e) => (e.kind, e.offset),
                _ => panic!(),
            });
            (result, realm.steps, realm.charge_ticks, realm.allocations)
        };
        for steps in [10000, 452, 457, 462] {
            assert_eq!(evaluate(&fast, steps), evaluate(&plain, steps));
        }
    }
}
