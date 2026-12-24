//! Names used by syntax that keeps running in the tree evaluator: nested
//! functions and rare statements. The caller moves matching bindings from
//! operand slots into a real environment. Shadowing is not resolved, so the
//! result may only be too large.
use super::super::parser::{
    ChainPart, Class, ClassElementValue, Declarator, IterationTarget, Parameter, Property,
};
use super::{Expr, Function, ParameterPattern, Stmt};
use crate::hash::HashSet;

/// Bigger regions are mostly bundle wrappers, which run once.
const MAX_NODES: usize = 16_384;
const MAX_DEPTH: usize = 256;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Exit {
    Return,
    Break(Option<u32>),
    Continue(Option<u32>),
}

#[derive(Default)]
pub(super) struct Free<'a> {
    pub names: HashSet<&'a str>,
    /// Direct eval can name any binding. Oversized regions also stop here.
    pub unknown: bool,
    pub nodes: usize,
    /// Abrupt completions that leave the visited statement.
    pub exits: Vec<Exit>,
    depth: usize,
    functions: usize,
    breakable: usize,
    continuable: usize,
    labels: Vec<u32>,
}

impl<'a> Free<'a> {
    fn enter(&mut self) -> bool {
        self.nodes += 1;
        self.unknown |= self.nodes > MAX_NODES || self.depth >= MAX_DEPTH;
        !self.unknown
    }

    fn exit(&mut self, exit: Exit) {
        if self.functions == 0 && !self.exits.contains(&exit) {
            self.exits.push(exit);
        }
    }

    pub fn function(&mut self, function: &'a Function) {
        self.functions += 1;
        for parameter in &function.parameters {
            self.parameter(parameter);
        }
        if let Some(rest) = &function.rest {
            self.pattern(rest);
        }
        self.statements(&function.body);
        self.functions -= 1;
    }

    fn parameter(&mut self, parameter: &'a Parameter) {
        self.pattern(&parameter.pattern);
        if let Some(default) = &parameter.default {
            self.expression(default);
        }
    }

    fn pattern(&mut self, pattern: &'a ParameterPattern) {
        if !self.enter() {
            return;
        }
        self.depth += 1;
        match pattern {
            ParameterPattern::Name(name) => {
                self.names.insert(name);
            }
            ParameterPattern::Array(elements, rest) => {
                for element in elements.iter().flatten() {
                    self.parameter(element);
                }
                if let Some(rest) = rest {
                    self.pattern(rest);
                }
            }
            ParameterPattern::Object(properties, rest) => {
                for (key, property) in properties {
                    self.expression(key);
                    self.parameter(property);
                }
                if let Some(rest) = rest {
                    self.names.insert(rest);
                }
            }
        }
        self.depth -= 1;
    }

    fn declarator(&mut self, declarator: &'a Declarator) {
        self.pattern(&declarator.pattern);
        if let Some(init) = &declarator.init {
            self.expression(init);
        }
    }

    fn statements(&mut self, statements: &'a [Stmt]) {
        for statement in statements {
            self.statement(statement);
        }
    }

    fn loop_body(&mut self, body: &'a Stmt) {
        self.breakable += 1;
        self.continuable += 1;
        self.statement(body);
        self.breakable -= 1;
        self.continuable -= 1;
    }

    pub fn statement(&mut self, statement: &'a Stmt) {
        crate::js::with_js_stack(|| self.visit_statement(statement));
    }

    fn visit_statement(&mut self, statement: &'a Stmt) {
        if !self.enter() {
            return;
        }
        self.depth += 1;
        match statement {
            Stmt::Empty => {}
            Stmt::Expression(expression) | Stmt::Throw(expression) => self.expression(expression),
            Stmt::Bindings(_, declarations) => {
                for declarator in declarations {
                    self.declarator(declarator);
                }
            }
            Stmt::Function(function) => {
                if let Some(name) = &function.name {
                    self.names.insert(name);
                }
                self.function(function);
            }
            Stmt::Block(body) => self.statements(body),
            Stmt::If(test, yes, no) => {
                self.expression(test);
                self.statement(yes);
                if let Some(no) = no {
                    self.statement(no);
                }
            }
            Stmt::While(test, body) | Stmt::DoWhile(test, body) => {
                self.expression(test);
                self.loop_body(body);
            }
            Stmt::Switch(value, cases, body) => {
                self.expression(value);
                for test in cases.iter().filter_map(|(test, _)| test.as_ref()) {
                    self.expression(test);
                }
                self.breakable += 1;
                self.statements(body);
                self.breakable -= 1;
            }
            Stmt::For {
                initializer,
                condition,
                update,
                body,
            } => {
                if let Some(initializer) = initializer {
                    self.statement(initializer);
                }
                for expression in [condition, update].into_iter().flatten() {
                    self.expression(expression);
                }
                self.loop_body(body);
            }
            Stmt::ForIn(target, input, body) | Stmt::ForOf(target, input, body, _) => {
                match target {
                    IterationTarget::Binding(_, declarator) => self.declarator(declarator),
                    IterationTarget::Assignment(target) => self.expression(target),
                }
                self.expression(input);
                self.loop_body(body);
            }
            Stmt::Return(value) => {
                if let Some(value) = value {
                    self.expression(value);
                }
                self.exit(Exit::Return);
            }
            Stmt::With(object, body) => {
                self.expression(object);
                self.statement(body);
            }
            Stmt::Label(labels, body) => {
                let outer = self.labels.len();
                self.labels.extend(labels);
                self.statement(body);
                self.labels.truncate(outer);
            }
            Stmt::Break(label) => {
                if label.map_or(self.breakable == 0, |id| !self.labels.contains(&id)) {
                    self.exit(Exit::Break(*label));
                }
            }
            Stmt::Continue(label) => {
                if label.map_or(self.continuable == 0, |id| !self.labels.contains(&id)) {
                    self.exit(Exit::Continue(*label));
                }
            }
            Stmt::Try {
                body,
                catch,
                finally,
            } => {
                self.statements(body);
                if let Some((parameter, handler)) = catch {
                    if let Some(parameter) = parameter {
                        self.pattern(parameter);
                    }
                    self.statements(handler);
                }
                if let Some(finally) = finally {
                    self.statements(finally);
                }
            }
        }
        self.depth -= 1;
    }

    fn class(&mut self, class: &'a Class) {
        if let Some(name) = &class.name {
            self.names.insert(name);
        }
        if let Some(heritage) = &class.heritage {
            self.expression(heritage);
        }
        if let Some(constructor) = &class.constructor {
            self.function(constructor);
        }
        for element in &class.elements {
            self.expression(&element.key);
            match &element.value {
                ClassElementValue::Method(function, _) => self.function(function),
                ClassElementValue::Field(Some(value)) => self.expression(value),
                ClassElementValue::Field(None) => {}
                ClassElementValue::StaticBlock(body) => {
                    self.functions += 1;
                    self.statements(body);
                    self.functions -= 1;
                }
            }
        }
    }

    pub fn property(&mut self, property: &'a Property) {
        match property {
            Property::Data(value) | Property::Proto(value) => self.expression(value),
            Property::Spread => {}
            Property::Method(function) | Property::Accessor { function, .. } => {
                self.function(function)
            }
        }
    }

    pub fn expression(&mut self, expression: &'a Expr) {
        crate::js::with_js_stack(|| self.visit_expression(expression));
    }

    fn visit_expression(&mut self, expression: &'a Expr) {
        if !self.enter() {
            return;
        }
        self.depth += 1;
        match expression {
            Expr::Number(_)
            | Expr::BigInt(_)
            | Expr::String(_)
            | Expr::RegExp(_)
            | Expr::Boolean(_)
            | Expr::Null
            | Expr::This
            | Expr::NewTarget
            | Expr::ImportMeta
            | Expr::PrivateName(_) => {}
            Expr::Name(name) => {
                self.unknown |= name == "eval";
                self.names.insert(name);
            }
            Expr::Import(_, specifier, options) => {
                self.expression(specifier);
                if let Some(options) = options {
                    self.expression(options);
                }
            }
            Expr::PrivateIn(_, inner)
            | Expr::Group(inner)
            | Expr::Spread(inner)
            | Expr::SuperMember(inner)
            | Expr::Unary(_, inner)
            | Expr::Suspend(_, inner)
            | Expr::Update(_, _, _, inner) => self.expression(inner),
            Expr::Array(items) => {
                for item in items.iter().flatten() {
                    self.expression(item);
                }
            }
            Expr::Object(entries) => {
                for (key, property) in entries {
                    self.expression(key);
                    self.property(property);
                }
            }
            Expr::Function(function) => {
                if let Some(name) = &function.name {
                    self.names.insert(name);
                }
                self.function(function);
            }
            Expr::Class(class) => self.class(class),
            Expr::Member(left, right, _)
            | Expr::Binary(_, left, right)
            | Expr::Assignment(_, _, left, right) => {
                self.expression(left);
                self.expression(right);
            }
            Expr::Call(callee, arguments, _) | Expr::Construct(callee, arguments, _) => {
                self.expression(callee);
                self.expressions(arguments);
            }
            Expr::SuperCall(items) | Expr::Sequence(items) => self.expressions(items),
            Expr::OptionalChain(base, parts) => {
                self.expression(base);
                for part in parts {
                    match part {
                        ChainPart::Member { key, .. } => self.expression(key),
                        ChainPart::Call { arguments, .. } => self.expressions(arguments),
                    }
                }
            }
            Expr::Template(template) => self.expressions(&template.substitutions),
            Expr::TaggedTemplate(tag, template) => {
                self.expression(tag);
                self.expressions(&template.substitutions);
            }
            Expr::Conditional(test, yes, no) => {
                self.expression(test);
                self.expression(yes);
                self.expression(no);
            }
        }
        self.depth -= 1;
    }

    fn expressions(&mut self, expressions: &'a [Expr]) {
        for expression in expressions {
            self.expression(expression);
        }
    }
}
