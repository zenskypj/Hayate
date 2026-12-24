pub(super) mod modules;
mod resources;
use crate::hash::HashSet;
use std::{collections::VecDeque, sync::Arc};

use super::{
    Error, JsString,
    lexer::{Kind, Lexer, TemplateChunk, Token},
    with_js_stack,
};

enum ArrowHead {
    None,
    Simple,
    WithDefaults,
}

type Op = &'static str;
const MAX_SYNTAX_DEPTH: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BindingKind {
    Var,
    Let,
    Const,
}

#[derive(Clone, Debug)]
pub(super) struct Declarator {
    pub pattern: ParameterPattern,
    pub init: Option<Expr>,
}

#[derive(Clone, Debug)]
pub(super) struct Parameter {
    pub pattern: ParameterPattern,
    pub default: Option<Arc<Expr>>,
}

#[derive(Clone, Debug)]
pub(super) enum ParameterPattern {
    Name(String),
    Object(Vec<(Arc<Expr>, Parameter)>, Option<String>),
    Array(Vec<Option<Parameter>>, Option<Box<ParameterPattern>>),
}

impl ParameterPattern {
    pub(super) fn collect_names<'a>(&'a self, names: &mut Vec<&'a str>) {
        match self {
            Self::Name(name) => names.push(name),
            Self::Object(properties, rest) => {
                for (_, property) in properties {
                    property.collect_names(names);
                }
                names.extend(rest.as_deref());
            }
            Self::Array(elements, rest) => {
                for element in elements.iter().flatten() {
                    element.collect_names(names);
                }
                if let Some(rest) = rest {
                    rest.collect_names(names);
                }
            }
        }
    }

    pub(super) fn names(&self) -> Vec<&str> {
        let mut names = Vec::new();
        self.collect_names(&mut names);
        names
    }
}

impl Parameter {
    pub(super) fn collect_names<'a>(&'a self, names: &mut Vec<&'a str>) {
        self.pattern.collect_names(names);
    }

    pub(super) fn is_simple(&self) -> bool {
        matches!(self.pattern, ParameterPattern::Name(_)) && self.default.is_none()
    }
}

#[derive(Clone, Debug)]
pub(super) struct Function {
    pub source: (Arc<str>, std::ops::Range<usize>),
    pub name: Option<String>,
    pub offset: usize,
    pub parameters: Vec<Parameter>,
    pub rest: Option<ParameterPattern>,
    pub body: Arc<[Stmt]>,
    pub arrow: bool,
    pub strict: bool,
    pub constructible: bool,
    pub needs_arguments: bool,
    pub kind: FunctionKind,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum FunctionKind {
    #[default]
    Ordinary,
    Async,
    Generator,
    AsyncGenerator,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Suspension {
    Await,
    Yield,
    YieldStar,
}

#[derive(Clone, Debug)]
pub(super) struct Class {
    pub source: (Arc<str>, std::ops::Range<usize>),
    pub name: Option<String>,
    pub heritage: Option<Box<Expr>>,
    pub constructor: Option<Arc<Function>>,
    pub elements: Vec<ClassElement>,
}

#[derive(Clone, Debug)]
pub(super) struct ClassElement {
    pub key: Expr,
    pub value: ClassElementValue,
    pub is_static: bool,
}

#[derive(Clone, Debug)]
pub(super) enum ClassElementValue {
    Method(Arc<Function>, Option<bool>),
    Field(Option<Arc<Expr>>),
    StaticBlock(Arc<[Stmt]>),
}

#[derive(Clone, Debug)]
pub(super) enum Property {
    Data(Expr),
    /// `__proto__: value` sets the prototype instead of defining a property.
    Proto(Expr),
    Spread,
    Method(Arc<Function>),
    Accessor {
        get: bool,
        function: Arc<Function>,
    },
}

#[derive(Clone, Debug)]
pub(super) enum IterationTarget {
    Binding(BindingKind, Box<Declarator>),
    Assignment(Box<Expr>),
}

#[derive(Clone, Debug)]
pub(super) enum Stmt {
    Empty,
    Expression(Expr),
    Bindings(BindingKind, Vec<Declarator>),
    Function(Arc<Function>),
    Block(Arc<[Stmt]>),
    If(Expr, Box<Stmt>, Option<Box<Stmt>>),
    While(Expr, Box<Stmt>),
    DoWhile(Expr, Box<Stmt>),
    Switch(Box<Expr>, Vec<(Option<Expr>, usize)>, Arc<[Stmt]>),
    For {
        initializer: Option<Box<Stmt>>,
        condition: Option<Box<Expr>>,
        update: Option<Box<Expr>>,
        body: Box<Stmt>,
    },
    ForIn(IterationTarget, Box<Expr>, Box<Stmt>),
    ForOf(IterationTarget, Box<Expr>, Box<Stmt>, bool),
    Return(Option<Expr>),
    With(Expr, Box<Stmt>),
    Label(Vec<u32>, Box<Stmt>),
    Break(Option<u32>),
    Continue(Option<u32>),
    Throw(Expr),
    Try {
        body: Arc<[Stmt]>,
        catch: Option<(Option<Box<ParameterPattern>>, Arc<[Stmt]>)>,
        finally: Option<Arc<[Stmt]>>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum AssignmentMode {
    Sloppy,
    StrictBinding,
    StrictProperty,
}
impl AssignmentMode {
    fn new(strict: bool, binding: bool) -> Self {
        if !strict {
            Self::Sloppy
        } else if binding {
            Self::StrictBinding
        } else {
            Self::StrictProperty
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ImportPhase {
    Evaluation,
    Deferred,
    Source,
}

/// Where a call appears. A direct `eval` needs the strictness of that code.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct CallSite {
    pub offset: usize,
    pub strict: bool,
}

#[derive(Clone, Debug)]
pub(super) enum Expr {
    Number(f64),
    BigInt(super::BigInt),
    String(JsString),
    // Keep uncommon, large payloads out of every expression node.
    RegExp(Box<super::runtime::regexp::Pattern>),
    Boolean(bool),
    Null,
    This,
    NewTarget,
    ImportMeta,
    Import(ImportPhase, Box<Expr>, Option<Box<Expr>>),
    Name(String),
    PrivateName(String),
    PrivateIn(String, Box<Expr>),
    Group(Box<Expr>),
    Spread(Box<Expr>),
    Array(Vec<Option<Expr>>),
    Object(Vec<(Expr, Property)>),
    Function(Arc<Function>),
    Class(Box<Class>),
    SuperCall(Vec<Expr>),
    SuperMember(Box<Expr>),
    Member(Box<Expr>, Box<Expr>, usize),
    Call(Box<Expr>, Vec<Expr>, CallSite),
    OptionalChain(Box<Expr>, Vec<ChainPart>),
    Template(Arc<Template>),
    TaggedTemplate(Box<Expr>, Arc<Template>),
    Construct(Box<Expr>, Vec<Expr>, usize),
    Unary(Op, Box<Expr>),
    Suspend(Suspension, Box<Expr>),
    Binary(Op, Box<Expr>, Box<Expr>),
    Assignment(Op, AssignmentMode, Box<Expr>, Box<Expr>),
    Update(Op, bool, AssignmentMode, Box<Expr>),
    Conditional(Box<Expr>, Box<Expr>, Box<Expr>),
    Sequence(Vec<Expr>),
}

#[derive(Clone, Debug)]
pub(super) struct Template {
    pub chunks: Vec<TemplateChunk>,
    pub substitutions: Vec<Expr>,
}

#[derive(Clone, Debug)]
pub(super) enum ChainPart {
    Member {
        key: Expr,
        optional: bool,
        offset: usize,
    },
    Call {
        arguments: Vec<Expr>,
        optional: bool,
        offset: usize,
    },
}

#[derive(Clone, Copy, Default)]
struct Context {
    function: bool,
    loop_body: bool,
    switch_body: bool,
    label_base: usize,
}

pub(super) fn parse(source: &str) -> Result<Arc<[Stmt]>, Error> {
    parse_script(source).map(|(statements, _)| statements)
}

pub(super) fn parse_script(source: &str) -> Result<(Arc<[Stmt]>, bool), Error> {
    parse_owned(source).map(|(statements, strict)| (statements.into(), strict))
}

/// Parse the source of an `eval` call. Direct calls inherit strict mode.
pub(super) fn parse_eval(source: &str, strict: bool) -> Result<(Vec<Stmt>, bool), Error> {
    let mut parser = Parser::new(source);
    parser.strict = strict;
    let (statements, use_strict) = parser.directive_statements(Context::default(), false)?;
    Ok((statements, strict || use_strict))
}

// One-shot evaluations can consume the parser's buffer without copying
// top-level statements into a reference-counted allocation.
pub(super) fn parse_once(source: &str) -> Result<Vec<Stmt>, Error> {
    parse_owned(source).map(|(statements, _)| statements)
}

fn parse_owned(source: &str) -> Result<(Vec<Stmt>, bool), Error> {
    let mut parser = Parser::new(source);
    parser.directive_statements(Context::default(), false)
}

pub(super) fn parse_dynamic_function(parameters: &str, body: &str) -> Result<Arc<Function>, Error> {
    // A function body is parsed inside the surrounding braces. A hashbang
    // is only permitted at the beginning of a Script or Module source.
    if body.starts_with("#!") {
        return Err(Error::syntax(0, "hashbang in function body"));
    }
    let source: Arc<str> = format!("function anonymous({parameters}\n) {{\n{body}\n}}").into();
    let formal_source = format!("({parameters}\n)");
    let mut formal = Parser::new(&formal_source);
    formal.new_target_allowed = true;
    let (parameters, rest) = formal.parameters()?;
    if formal.current().kind != Kind::Eof {
        return Err(formal.error("unexpected token after function parameters"));
    }
    let mut body = Parser::new(body);
    body.new_target_allowed = true;
    let (statements, use_strict) = body.directive_statements(
        Context {
            function: true,
            ..Context::default()
        },
        false,
    )?;
    if use_strict {
        if rest.is_some() || parameters.iter().any(|parameter| !parameter.is_simple()) {
            return Err(body.error("use strict directive with a non-simple parameter list"));
        }
        if duplicate_parameters(&parameters, rest.as_ref()) {
            return Err(body.error("duplicate parameter in a strict parameter list"));
        }
        body.check_strict_parameters(&parameters, rest.as_ref())?;
    }
    Ok(Arc::new(Function {
        source: (source.clone(), 0..source.len()),
        name: Some("anonymous".into()),
        offset: 0,
        parameters,
        rest,
        body: statements.into(),
        arrow: false,
        constructible: true,
        needs_arguments: true,
        strict: use_strict,
        kind: FunctionKind::Ordinary,
    }))
}

// Coarse token classes preserve syntax context without recording identifiers,
// string literals, templates, or page-provided numbers.
fn diagnostic_token_kind(kind: &Kind) -> &'static str {
    match kind {
        Kind::Word { .. } => "identifier",
        Kind::Private(_) => "private-name",
        Kind::Number(_) => "number",
        Kind::BigInt(_) => "bigint",
        Kind::String(_) => "string",
        Kind::Template { .. } => "template",
        Kind::Punct(value) => value,
        Kind::Invalid(_) => "invalid",
        Kind::Eof => "end",
    }
}

struct Parser<'a> {
    shared_source: Option<Arc<str>>,
    previous_end: usize,
    source: &'a str,
    tokens: VecDeque<Token>,
    lexer: Lexer<'a>,
    remaining_depth: usize,
    labels: Vec<(String, u32, bool)>,
    next_label: u32,
    rejected_arrow_heads: HashSet<usize>,
    super_context: Option<bool>,
    arguments_references: usize,
    function_kind: FunctionKind,
    new_target_allowed: bool,
    private_names: Vec<PrivateContext>,
    forbid_arguments: bool,
    static_block: bool,
    strict: bool,
    diagnostic_previous: &'static str,
}

#[derive(Default)]
struct PrivateContext {
    declarations: crate::hash::HashMap<String, (bool, u8)>,
    references: Vec<(String, usize)>,
}

impl<'a> Parser<'a> {
    fn new(source: &'a str) -> Self {
        Self {
            source,
            shared_source: None,
            previous_end: 0,
            tokens: VecDeque::new(),
            lexer: Lexer::new(source),
            remaining_depth: MAX_SYNTAX_DEPTH,
            labels: Vec::new(),
            next_label: 0,
            rejected_arrow_heads: HashSet::default(),
            super_context: None,
            arguments_references: 0,
            function_kind: FunctionKind::Ordinary,
            new_target_allowed: false,
            private_names: Vec::new(),
            forbid_arguments: false,
            static_block: false,
            strict: false,
            diagnostic_previous: "start",
        }
    }

    fn current(&mut self) -> &Token {
        if self.tokens.is_empty() {
            self.tokens.push_back(self.lexer.token());
        }
        let token = self.tokens.front_mut().unwrap();
        if self.strict && token.legacy_literal {
            token.kind =
                Kind::Invalid(Error::syntax(token.offset, "legacy literal in strict mode"));
            token.legacy_literal = false;
        }
        token
    }

    fn look(&mut self, distance: usize) -> Option<&Token> {
        while self.tokens.len() <= distance {
            // Until the parser consumes a slash, the following source may be a pattern.
            if self.tokens.back().is_some_and(|token| {
                matches!(
                    token.kind,
                    Kind::Punct("/" | "/=") | Kind::Eof | Kind::Invalid(_)
                )
            }) {
                return None;
            }
            self.tokens.push_back(self.lexer.token());
        }
        self.tokens.get(distance)
    }

    fn record_syntax_error(&mut self, offset: usize) {
        if crate::diagnostics::enabled() {
            let previous = self.diagnostic_previous;
            let token = self.current();
            crate::diagnostics::record(
                "js-syntax",
                &format!(
                    "byte:{}:previous:{}:token:{}",
                    offset,
                    previous,
                    diagnostic_token_kind(&token.kind)
                ),
            );
        }
    }

    fn syntax_error(&mut self, offset: usize, text: impl Into<String>) -> Error {
        self.record_syntax_error(offset);
        Error::syntax(offset, text)
    }

    fn error(&mut self, text: impl Into<String>) -> Error {
        let token = self.current();
        let offset = token.offset;
        if let Kind::Invalid(error) = &token.kind {
            let error = error.clone();
            self.record_syntax_error(offset);
            error
        } else {
            self.syntax_error(offset, text)
        }
    }

    // Source ranges share the script allocation. Use the last consumed
    // token's end, excluding trailing trivia even with parser lookahead.
    fn source_text(&mut self, start: usize) -> (Arc<str>, std::ops::Range<usize>) {
        let source = self
            .shared_source
            .get_or_insert_with(|| Arc::from(self.source));
        (source.clone(), start..self.previous_end)
    }

    fn bump(&mut self) -> Kind {
        if self.current().kind == Kind::Eof {
            return Kind::Eof;
        }
        let token = self.tokens.pop_front().expect("current token exists");
        self.previous_end = token.end;
        let kind = token.kind;
        if crate::diagnostics::enabled() {
            self.diagnostic_previous = diagnostic_token_kind(&kind);
        }
        if matches!(&kind, Kind::Word { value, .. } if matches!(value.as_str(), "arguments" | "eval"))
        {
            self.arguments_references += 1;
        }
        kind
    }

    fn punct(&mut self, text: &str) -> bool {
        matches!(self.current().kind, Kind::Punct(value) if value == text)
    }

    fn word(&mut self, text: &str) -> bool {
        matches!(&self.current().kind, Kind::Word { value, escaped: false } if value == text)
    }

    fn eat(&mut self, text: &str) -> bool {
        let matched = match &self.current().kind {
            Kind::Punct(value) => *value == text,
            Kind::Word {
                value,
                escaped: false,
            } => value == text,
            _ => false,
        };
        if matched {
            self.bump();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, text: &str) -> Result<(), Error> {
        if self.eat(text) {
            Ok(())
        } else {
            Err(self.error(format!("expected {text}")))
        }
    }

    fn enclosed<T>(
        &mut self,
        body: impl FnOnce(&mut Self) -> Result<T, Error>,
    ) -> Result<T, Error> {
        if self.remaining_depth == 0 {
            return Err(self.error("syntax nesting limit exceeded"));
        }
        self.remaining_depth -= 1;
        let result = with_js_stack(|| body(self));
        self.remaining_depth += 1;
        result
    }

    fn identifier_allowed(&self, name: &str) -> bool {
        !reserved(name)
            && !(self.strict
                && matches!(
                    name,
                    "yield"
                        | "implements"
                        | "interface"
                        | "package"
                        | "private"
                        | "protected"
                        | "public"
                        | "static"
                        | "let"
                ))
            && !(name == "yield"
                && (!self.private_names.is_empty()
                    || matches!(
                        self.function_kind,
                        FunctionKind::Generator | FunctionKind::AsyncGenerator
                    )))
            && !(name == "await"
                && (self.lexer.module_goal
                    || self.static_block
                    || matches!(
                        self.function_kind,
                        FunctionKind::Async | FunctionKind::AsyncGenerator
                    )))
    }

    fn identifier(&mut self) -> Result<String, Error> {
        let offset = self.current().offset;
        match self.bump() {
            Kind::Word { value, .. } if self.identifier_allowed(&value) => Ok(value),
            Kind::Punct(token) => {
                Err(self.syntax_error(offset, format!("expected an identifier, found {token:?}")))
            }
            Kind::Invalid(error) => {
                self.record_syntax_error(offset);
                Err(error)
            }
            _ => Err(self.syntax_error(offset, "expected an identifier")),
        }
    }

    fn semicolon(&mut self) -> Result<(), Error> {
        if self.eat(";")
            || self.punct("}")
            || self.current().kind == Kind::Eof
            || self.current().newline
        {
            Ok(())
        } else {
            Err(self.error("expected a semicolon or line terminator"))
        }
    }

    fn statements(&mut self, context: Context, block: bool) -> Result<Vec<Stmt>, Error> {
        let mut statements = Vec::new();
        let mut resources = resources::Resources::default();
        while self.current().kind != Kind::Eof && !(block && self.punct("}")) {
            statements.push(self.resource_statement(context, &mut resources)?);
        }
        self.validate_declarations(&statements, true)?;
        Ok(resources.finish(statements))
    }

    fn directive_statements(
        &mut self,
        context: Context,
        block: bool,
    ) -> Result<(Vec<Stmt>, bool), Error> {
        let mut statements = Vec::new();
        let mut resources = resources::Resources::default();
        let mut directives = true;
        let mut legacy_directive = None;
        let mut use_strict = false;
        while self.current().kind != Kind::Eof && !(block && self.punct("}")) {
            let offset = self.current().offset;
            if directives && self.current().legacy_literal {
                legacy_directive.get_or_insert(offset);
            }
            let statement = if block {
                self.resource_statement(context, &mut resources)?
            } else {
                self.statement(context)?
            };
            directives &= matches!(&statement, Stmt::Expression(Expr::String(_)))
                && matches!(self.source.as_bytes().get(offset), Some(b'\'' | b'"'));
            if directives {
                let start = &self.source[offset..];
                if start.starts_with("'use strict'") || start.starts_with("\"use strict\"") {
                    if let Some(start) = legacy_directive {
                        return Err(self.syntax_error(
                            start,
                            "legacy escape in strict mode directive prologue",
                        ));
                    }
                    use_strict = true;
                    self.strict = true;
                }
            }
            statements.push(statement);
        }
        self.validate_declarations(&statements, false)?;
        Ok((resources.finish(statements), use_strict))
    }

    fn function_block(&mut self, context: Context) -> Result<(Arc<[Stmt]>, bool), Error> {
        self.expect("{")?;
        let (statements, use_strict) = self.directive_statements(context, true)?;
        self.expect("}")?;
        Ok((statements.into(), use_strict))
    }

    fn block(&mut self, context: Context) -> Result<Arc<[Stmt]>, Error> {
        self.expect("{")?;
        let statements = self.statements(context, true)?;
        self.expect("}")?;
        Ok(statements.into())
    }

    fn statement(&mut self, context: Context) -> Result<Stmt, Error> {
        self.enclosed(|parser| parser.statement_inner(context))
    }

    fn if_branch(&mut self, context: Context) -> Result<Stmt, Error> {
        // Annex B permits ordinary function declarations here in sloppy scripts.
        if self.word("let")
            && !self.strict
            && !self.look(1).is_some_and(|t| t.kind == Kind::Punct("["))
        {
            let value = self.expression(1)?;
            self.semicolon()?;
            return Ok(Stmt::Expression(value));
        }
        if self.word("const")
            || self.word("let")
            || self.word("class")
            || self.async_function_start()
            || (self.word("function")
                && (self.strict
                    || self
                        .look(1)
                        .is_some_and(|t| matches!(t.kind, Kind::Punct("*")))))
        {
            return Err(self.error("declaration requires a block in an if branch"));
        }
        let statement = self.statement(context)?;
        if matches!(&statement,Stmt::Label(_,inner) if matches!(inner.as_ref(),Stmt::Function(_))) {
            return Err(self.error("labelled function is not an if branch"));
        }
        Ok(statement)
    }

    fn statement_inner(&mut self, context: Context) -> Result<Stmt, Error> {
        if self.label_start() {
            return self.labelled_statement(context);
        }
        if self.punct("{") {
            return Ok(Stmt::Block(self.block(context)?));
        }
        if self.eat(";") {
            return Ok(Stmt::Empty);
        }
        if let Some(kind) = self.binding_kind() {
            let bindings = self.declarators(kind, true)?;
            self.semicolon()?;
            return Ok(Stmt::Bindings(kind, bindings));
        }
        let function_start = self.current().offset;
        if self.eat("function") {
            let kind = self.ordinary_function_kind();
            return Ok(Stmt::Function(self.function(true, kind, function_start)?));
        }
        if self.async_function_start() {
            self.bump();
            self.bump();
            let kind = if self.eat("*") {
                FunctionKind::AsyncGenerator
            } else {
                FunctionKind::Async
            };
            return Ok(Stmt::Function(self.function(true, kind, function_start)?));
        }
        if self.word("class") {
            let start = self.current().offset;
            self.bump();
            let class = self.class(true, start)?;
            let name = class.name.clone().unwrap();
            return Ok(Stmt::Bindings(
                BindingKind::Let,
                vec![Declarator {
                    pattern: ParameterPattern::Name(name),
                    init: Some(Expr::Class(Box::new(class))),
                }],
            ));
        }
        if self.eat("if") {
            let condition = self.parenthesized()?;
            let then = Box::new(self.if_branch(context)?);
            let otherwise = if self.eat("else") {
                Some(Box::new(self.if_branch(context)?))
            } else {
                None
            };
            return Ok(Stmt::If(condition, then, otherwise));
        }
        if self.eat("while") {
            let condition = self.parenthesized()?;
            let body = self.statement(Context {
                loop_body: true,
                ..context
            })?;
            return Ok(Stmt::While(condition, Box::new(body)));
        }
        if self.eat("do") {
            let body = self.iteration_body(context)?;
            self.expect("while")?;
            let condition = self.parenthesized()?;
            self.eat(";");
            return Ok(Stmt::DoWhile(condition, body));
        }
        if self.eat("switch") {
            let expression = self.parenthesized()?;
            self.expect("{")?;
            let mut cases = Vec::new();
            let mut body = Vec::new();
            let mut default = false;
            while !self.punct("}") {
                let test = if self.eat("case") {
                    Some(self.expression(1)?)
                } else if self.eat("default") && !default {
                    default = true;
                    None
                } else {
                    return Err(self.error("expected a case or a single default clause"));
                };
                self.expect(":")?;
                cases.push((test, body.len()));
                while !(self.word("case") || self.word("default") || self.punct("}")) {
                    body.push(self.statement(Context {
                        switch_body: true,
                        ..context
                    })?);
                }
            }
            self.expect("}")?;
            self.validate_declarations(&body, true)?;
            return Ok(Stmt::Switch(Box::new(expression), cases, body.into()));
        }
        if self.eat("for") {
            return self.for_statement(context);
        }
        if self.eat("return") {
            if !context.function {
                return Err(self.error("return is only valid inside a function"));
            }
            let expression = if self.current().newline
                || self.punct(";")
                || self.punct("}")
                || self.current().kind == Kind::Eof
            {
                None
            } else {
                Some(self.expression(1)?)
            };
            self.semicolon()?;
            return Ok(Stmt::Return(expression));
        }
        if self.word("debugger") {
            self.bump();
            self.semicolon()?;
            return Ok(Stmt::Empty);
        }
        if self.word("break") || self.word("continue") {
            let is_break = self.eat("break");
            if !is_break {
                self.expect("continue")?;
            }
            let label =
                if !self.current().newline && matches!(self.current().kind, Kind::Word { .. }) {
                    let name = self.identifier()?;
                    Some(
                        self.labels[context.label_base..]
                            .iter()
                            .rev()
                            .find_map(|(label, id, iteration)| {
                                (label == &name && (is_break || *iteration)).then_some(*id)
                            })
                            .ok_or_else(|| self.error("control statement has no matching label"))?,
                    )
                } else {
                    if !(context.loop_body || is_break && context.switch_body) {
                        return Err(self.error("unlabelled control statement outside its target"));
                    }
                    None
                };
            self.semicolon()?;
            return Ok(if is_break {
                Stmt::Break(label)
            } else {
                Stmt::Continue(label)
            });
        }
        if self.eat("throw") {
            if self.current().newline {
                return Err(self.error("line terminator after throw"));
            }
            let value = self.expression(1)?;
            self.semicolon()?;
            return Ok(Stmt::Throw(value));
        }
        if self.eat("with") {
            if self.strict {
                return Err(self.error("with is not allowed in strict mode"));
            }
            let object = self.parenthesized()?;
            let body = self.statement(context)?;
            return Ok(Stmt::With(object, Box::new(body)));
        }
        if self.eat("try") {
            let body = self.block(context)?;
            let catch = if self.eat("catch") {
                let parameter = if self.eat("(") {
                    let name = self.parameter_pattern()?;
                    let mut seen = HashSet::default();
                    for binding in name.names() {
                        if !seen.insert(binding)
                            || self.strict && matches!(binding, "arguments" | "eval")
                        {
                            return Err(self.error("invalid catch binding"));
                        }
                    }
                    self.expect(")")?;
                    Some(Box::new(name))
                } else {
                    None
                };
                Some((parameter, self.block(context)?))
            } else {
                None
            };
            let finally = if self.eat("finally") {
                Some(self.block(context)?)
            } else {
                None
            };
            if catch.is_none() && finally.is_none() {
                return Err(self.error("try requires catch or finally"));
            }
            return Ok(Stmt::Try {
                body,
                catch,
                finally,
            });
        }
        let value = self.expression(1)?;
        self.semicolon()?;
        Ok(Stmt::Expression(value))
    }

    fn label_start(&mut self) -> bool {
        matches!(&self.current().kind, Kind::Word { value, .. } if !reserved(value))
            && self
                .look(1)
                .is_some_and(|token| token.kind == Kind::Punct(":"))
    }

    fn labelled_statement(&mut self, context: Context) -> Result<Stmt, Error> {
        let start = self.labels.len();
        while self.label_start() {
            let name = self.identifier()?;
            self.expect(":")?;
            if self.labels[context.label_base..]
                .iter()
                .any(|(existing, _, _)| existing == &name)
            {
                return Err(self.error("duplicate statement label"));
            }
            self.next_label = self
                .next_label
                .checked_add(1)
                .ok_or_else(|| self.error("too many labels"))?;
            self.labels.push((name, self.next_label, false));
        }
        let iteration = self.word("for") || self.word("while") || self.word("do");
        let ids: Vec<_> = self.labels[start..]
            .iter_mut()
            .map(|(_, id, loop_target)| {
                *loop_target = iteration;
                *id
            })
            .collect();
        let statement = self.statement(context);
        self.labels.truncate(start);
        let body = statement?;
        if matches!(
            body,
            Stmt::Bindings(BindingKind::Let | BindingKind::Const, _)
        ) {
            return Err(self.error("lexical declaration cannot be labelled"));
        }
        Ok(Stmt::Label(ids, Box::new(body)))
    }

    fn binding_kind(&mut self) -> Option<BindingKind> {
        if self.eat("var") {
            Some(BindingKind::Var)
        } else if self.eat("let") {
            Some(BindingKind::Let)
        } else if self.eat("const") {
            Some(BindingKind::Const)
        } else {
            None
        }
    }

    fn declarators(&mut self, kind: BindingKind, allow_in: bool) -> Result<Vec<Declarator>, Error> {
        let mut bindings = Vec::new();
        loop {
            let pattern = self.parameter_pattern()?;
            let init = if self.eat("=") {
                Some(self.expression_with_in(2, allow_in)?)
            } else {
                None
            };
            let for_in_binding =
                !allow_in && bindings.is_empty() && (self.word("in") || self.word("of"));
            if (kind == BindingKind::Const || !matches!(pattern, ParameterPattern::Name(_)))
                && init.is_none()
                && !for_in_binding
            {
                return Err(self.error("binding requires an initializer"));
            }
            bindings.push(Declarator { pattern, init });
            if !self.eat(",") {
                bindings.shrink_to_fit();
                return Ok(bindings);
            }
        }
    }

    fn for_statement(&mut self, context: Context) -> Result<Stmt, Error> {
        let awaited = self.eat("await");
        if awaited
            && !matches!(
                self.function_kind,
                FunctionKind::Async | FunctionKind::AsyncGenerator
            )
        {
            return Err(self.error("for await is only allowed in async functions"));
        }
        self.expect("(")?;
        let let_reference = self.word("let")
            && self.look(1).is_some_and(|token| {
                matches!(&token.kind, Kind::Word { value, escaped: false } if value == "in")
                    || matches!(token.kind, Kind::Punct("." | ";" | "="))
            });
        let binding = if let_reference {
            None
        } else {
            self.binding_kind()
        };
        let initializer = if let Some(kind) = binding {
            let mut declarations = self.declarators(kind, false)?;
            if let Some(iterate) = self.for_each_operator() {
                if declarations.len() != 1
                    || ((iterate || kind != BindingKind::Var) && declarations[0].init.is_some())
                    || (kind != BindingKind::Var
                        && matches!(&declarations[0].pattern, ParameterPattern::Name(name) if name == "let"))
                {
                    return Err(self.error("invalid declaration in for-in/of"));
                }
                return self.for_each_body(
                    context,
                    IterationTarget::Binding(kind, Box::new(declarations.pop().unwrap())),
                    iterate,
                    awaited,
                );
            }
            Some(Box::new(Stmt::Bindings(kind, declarations)))
        } else if !self.punct(";") {
            let async_head = self.word("async");
            let target = self.expression_with_in(1, false)?;
            if let Some(iterate) = self.for_each_operator() {
                if !(is_target(&target) || is_assignment_pattern(&target))
                    || (iterate
                        && async_head
                        && matches!(&target, Expr::Name(name) if name == "async"))
                {
                    return Err(self.error("invalid assignment target in for-in/of"));
                }
                return self.for_each_body(
                    context,
                    IterationTarget::Assignment(Box::new(target)),
                    iterate,
                    awaited,
                );
            }
            Some(Box::new(Stmt::Expression(target)))
        } else {
            None
        };
        if awaited {
            return Err(self.error("for await requires a for-of loop"));
        }
        self.expect(";")?;
        let condition = if self.punct(";") {
            None
        } else {
            Some(Box::new(self.expression(1)?))
        };
        self.expect(";")?;
        let update = if self.punct(")") {
            None
        } else {
            Some(Box::new(self.expression(1)?))
        };
        self.expect(")")?;
        let body = self.iteration_body(context)?;
        Ok(Stmt::For {
            initializer,
            condition,
            update,
            body,
        })
    }

    // The for-of iterable is an AssignmentExpression. A comma expression needs parentheses.
    fn for_each_operator(&mut self) -> Option<bool> {
        if self.eat("in") {
            Some(false)
        } else if self.eat("of") {
            Some(true)
        } else {
            None
        }
    }

    fn for_each_body(
        &mut self,
        context: Context,
        target: IterationTarget,
        iterate: bool,
        awaited: bool,
    ) -> Result<Stmt, Error> {
        if awaited && !iterate {
            return Err(self.error("for await requires an of clause"));
        }
        let input = Box::new(self.expression(if iterate { 2 } else { 1 })?);
        self.expect(")")?;
        let body = self.iteration_body(context)?;
        if let IterationTarget::Binding(BindingKind::Let | BindingKind::Const, declaration) =
            &target
        {
            let mut names = Vec::new();
            collect_var_names(std::slice::from_ref(body.as_ref()), &mut names);
            if declaration
                .pattern
                .names()
                .iter()
                .any(|name| names.contains(name))
            {
                return Err(self.error("loop body redeclares the iteration binding"));
            }
        }
        Ok(if iterate {
            Stmt::ForOf(target, input, body, awaited)
        } else {
            Stmt::ForIn(target, input, body)
        })
    }

    fn iteration_body(&mut self, context: Context) -> Result<Box<Stmt>, Error> {
        let body = self.statement(Context {
            loop_body: true,
            ..context
        })?;
        if matches!(
            body,
            Stmt::Bindings(BindingKind::Let | BindingKind::Const, _) | Stmt::Function(_)
        ) {
            return Err(self.error("expected a statement as the loop body"));
        }
        Ok(Box::new(body))
    }

    fn parenthesized(&mut self) -> Result<Expr, Error> {
        self.expect("(")?;
        let value = self.expression(1)?;
        self.expect(")")?;
        Ok(value)
    }

    fn async_function_start(&mut self) -> bool {
        self.word("async") && self.look(1).is_some_and(|token|
            !token.newline && matches!(&token.kind, Kind::Word { value, escaped: false } if value == "function")
        )
    }

    fn ordinary_function_kind(&mut self) -> FunctionKind {
        if self.eat("*") {
            FunctionKind::Generator
        } else {
            FunctionKind::Ordinary
        }
    }

    fn method_kind(&mut self) -> FunctionKind {
        if self.punct("*") {
            return self.ordinary_function_kind();
        }
        if !self.word("async")
            || !self.look(1).is_some_and(|token| {
                !token.newline
                    && matches!(
                        token.kind,
                        Kind::Word { .. }
                            | Kind::Private(_)
                            | Kind::String(_)
                            | Kind::Number(_)
                            | Kind::Punct("[" | "*")
                    )
            })
        {
            return FunctionKind::Ordinary;
        }
        self.bump();
        if self.eat("*") {
            FunctionKind::AsyncGenerator
        } else {
            FunctionKind::Async
        }
    }

    fn method_body(
        &mut self,
        kind: FunctionKind,
        parameters: &[Parameter],
        rest: Option<&ParameterPattern>,
    ) -> Result<(Arc<[Stmt]>, bool), Error> {
        let previous = std::mem::replace(&mut self.function_kind, kind);
        let allowed = std::mem::replace(&mut self.new_target_allowed, true);
        let strict_before = self.strict;
        let body = self.function_block(Context {
            label_base: self.labels.len(),
            function: true,
            ..Context::default()
        });
        self.strict = strict_before;
        self.function_kind = previous;
        self.new_target_allowed = allowed;
        let (body, use_strict) = body?;
        if use_strict && (rest.is_some() || parameters.iter().any(|p| !p.is_simple())) {
            return Err(self.error("use strict directive with a non-simple parameter list"));
        }
        if use_strict {
            self.check_strict_parameters(parameters, rest)?;
        }
        Ok((body, strict_before || use_strict))
    }

    fn function(
        &mut self,
        needs_name: bool,
        kind: FunctionKind,
        start: usize,
    ) -> Result<Arc<Function>, Error> {
        let previous = self.super_context.take();
        let previous_kind = std::mem::replace(&mut self.function_kind, FunctionKind::Ordinary);
        let allowed = std::mem::replace(&mut self.new_target_allowed, true);
        let forbid_arguments = std::mem::take(&mut self.forbid_arguments);
        let static_block = std::mem::take(&mut self.static_block);
        let result = self.function_body(needs_name, kind, start);
        self.forbid_arguments = forbid_arguments;
        self.static_block = static_block;
        self.new_target_allowed = allowed;
        self.super_context = previous;
        self.function_kind = previous_kind;
        result
    }

    fn token_offset(&self) -> usize {
        self.tokens.front().map_or(0, |token| token.offset)
    }

    fn function_body(
        &mut self,
        needs_name: bool,
        kind: FunctionKind,
        start: usize,
    ) -> Result<Arc<Function>, Error> {
        let offset = self.token_offset();
        let arguments_references = self.arguments_references;
        let name = if needs_name || !self.punct("(") {
            Some(self.identifier()?)
        } else {
            None
        };
        let strict_before = self.strict;
        let (parameters, rest) = self.parameters()?;
        self.function_kind = kind;
        let (body, use_strict) = self.function_block(Context {
            label_base: self.labels.len(),
            function: true,
            loop_body: false,
            switch_body: false,
        })?;
        let body_strict = self.strict;
        self.strict = strict_before;
        // Only arrow functions share the enclosing arguments object.
        let needs_arguments =
            std::mem::replace(&mut self.arguments_references, arguments_references)
                != arguments_references;
        if use_strict
            && (rest.is_some() || parameters.iter().any(|parameter| !parameter.is_simple()))
        {
            return Err(self.error("use strict directive with a non-simple parameter list"));
        }
        if body_strict && !strict_before {
            // "use strict" inside the body also governs its parameter list.
            if duplicate_parameters(&parameters, rest.as_ref()) {
                return Err(self.error("duplicate parameter in a strict parameter list"));
            }
            self.check_strict_parameters(&parameters, rest.as_ref())?;
        }
        Ok(Arc::new(Function {
            source: self.source_text(start),
            name,
            offset,
            parameters,
            rest,
            body,
            arrow: false,
            strict: body_strict,
            constructible: kind == FunctionKind::Ordinary,
            needs_arguments,
            kind,
        }))
    }

    fn declare_private(
        &mut self,
        name: &str,
        is_static: bool,
        accessor: Option<bool>,
        offset: usize,
    ) -> Result<(), Error> {
        if name == "constructor" {
            return Err(self.syntax_error(offset, "a private element cannot be named #constructor"));
        }
        let kind = match accessor {
            Some(true) => 1,
            Some(false) => 2,
            None => 3,
        };
        let entry = self
            .private_names
            .last_mut()
            .unwrap()
            .declarations
            .entry(name.to_owned())
            .or_insert((is_static, 0));
        if entry.0 != is_static || entry.1 & kind != 0 {
            return Err(self.syntax_error(offset, format!("duplicate private declaration #{name}")));
        }
        entry.1 |= kind;
        Ok(())
    }

    fn reference_private(&mut self, name: &str, offset: usize) -> Result<(), Error> {
        let Some(context) = self.private_names.last_mut() else {
            return Err(self.syntax_error(offset, format!("private name #{name} is not declared")));
        };
        context.references.push((name.to_owned(), offset));
        Ok(())
    }

    fn finish_private_context(&mut self) -> Result<(), Error> {
        let context = self.private_names.pop().unwrap();
        for (name, offset) in context.references {
            if !context.declarations.contains_key(&name) {
                self.reference_private(&name, offset)?;
            }
        }
        Ok(())
    }

    fn class(&mut self, declaration: bool, start: usize) -> Result<Class, Error> {
        // Every part of a class is strict mode code, including its heritage.
        let strict = std::mem::replace(&mut self.strict, true);
        let class = self.class_parts(declaration, start);
        self.strict = strict;
        class
    }

    fn class_parts(&mut self, declaration: bool, start: usize) -> Result<Class, Error> {
        self.enclosed(|parser| {
            let name = if declaration || !(parser.word("extends") || parser.punct("{")) {
                Some(parser.identifier()?)
            } else {
                None
            };
            let heritage = if parser.eat("extends") {
                Some(Box::new(parser.expression(19)?))
            } else {
                None
            };
            parser.expect("{")?;
            parser.private_names.push(PrivateContext::default());
            let mut constructor = None;
            let mut elements = Vec::new();
            while !parser.punct("}") {
                if parser.eat(";") {
                    continue;
                }
                if parser.word("static")
                    && parser
                        .look(1)
                        .is_some_and(|token| token.kind == Kind::Punct("{"))
                {
                    parser.bump();
                    let previous = parser.super_context.replace(false);
                    let kind = std::mem::replace(&mut parser.function_kind, FunctionKind::Ordinary);
                    let allowed = std::mem::replace(&mut parser.new_target_allowed, true);
                    let forbid_arguments = std::mem::replace(&mut parser.forbid_arguments, true);
                    let static_block = std::mem::replace(&mut parser.static_block, true);
                    let block = parser.block(Context {
                        label_base: parser.labels.len(),
                        ..Context::default()
                    });
                    parser.super_context = previous;
                    parser.function_kind = kind;
                    parser.new_target_allowed = allowed;
                    parser.forbid_arguments = forbid_arguments;
                    parser.static_block = static_block;
                    let block = block?;
                    parser.validate_static_declarations(&block)?;
                    elements.push(ClassElement {
                        key: Expr::Null,
                        value: ClassElementValue::StaticBlock(block),
                        is_static: true,
                    });
                    continue;
                }
                let is_static = parser.word("static")
                    && parser.look(1).is_some_and(|token| {
                        matches!(
                            token.kind,
                            Kind::Word { .. }
                                | Kind::Private(_)
                                | Kind::String(_)
                                | Kind::Number(_)
                                | Kind::Punct("[" | "*")
                        )
                    });
                if is_static {
                    parser.bump();
                }
                let method_start = parser.current().offset;
                let kind = parser.method_kind();
                let accessor = match &parser.current().kind {
                    Kind::Word {
                        value,
                        escaped: false,
                    } if kind == FunctionKind::Ordinary && (value == "get" || value == "set") => {
                        let getter = value == "get";
                        parser
                            .look(1)
                            .filter(|token| {
                                matches!(
                                    token.kind,
                                    Kind::Word { .. }
                                        | Kind::Private(_)
                                        | Kind::String(_)
                                        | Kind::Number(_)
                                        | Kind::Punct("[")
                                )
                            })
                            .map(|_| getter)
                    }
                    _ => None,
                };
                if accessor.is_some() {
                    parser.bump();
                }
                let computed = parser.punct("[");
                let key = if let Kind::Private(name) = parser.current().kind.clone() {
                    let offset = parser.current().offset;
                    parser.bump();
                    parser.declare_private(&name, is_static, accessor, offset)?;
                    Expr::PrivateName(name)
                } else {
                    parser.property_name()?.0
                };
                let named = |name: &str| {
                    !computed && matches!(&key, Expr::String(key) if *key == JsString::from(name))
                };
                let is_constructor = !is_static && named("constructor");
                if is_constructor
                    && (constructor.is_some()
                        || accessor.is_some()
                        || kind != FunctionKind::Ordinary)
                {
                    return Err(parser.error("invalid or duplicate class constructor"));
                }
                if is_static && named("prototype") {
                    return Err(parser.error("a static class element cannot be named prototype"));
                }
                if kind == FunctionKind::Ordinary && accessor.is_none() && !parser.punct("(") {
                    if named("constructor") {
                        return Err(parser.error("a class field cannot be named constructor"));
                    }
                    let initializer = if parser.eat("=") {
                        let previous = parser.super_context.replace(false);
                        let forbid_arguments =
                            std::mem::replace(&mut parser.forbid_arguments, true);
                        let result = parser.expression(2);
                        parser.super_context = previous;
                        parser.forbid_arguments = forbid_arguments;
                        Some(Arc::new(result?))
                    } else {
                        None
                    };
                    parser.semicolon()?;
                    elements.push(ClassElement {
                        key,
                        value: ClassElementValue::Field(initializer),
                        is_static,
                    });
                    continue;
                }
                let previous = parser
                    .super_context
                    .replace(is_constructor && heritage.is_some());
                let function_kind = std::mem::replace(&mut parser.function_kind, kind);
                let forbid_arguments = std::mem::take(&mut parser.forbid_arguments);
                let static_block = std::mem::take(&mut parser.static_block);
                let result = (|| {
                    let arguments_references = parser.arguments_references;
                    let (parameters, rest) = parser.parameters()?;
                    // Parse with the method's reserved words in scope, then
                    // reject suspension outside nested function bodies.
                    if kind != FunctionKind::Ordinary
                        && super::runtime::parameters_suspend(&parameters, rest.as_ref())
                    {
                        return Err(parser.error("class method parameters cannot suspend"));
                    }
                    if duplicate_parameters(&parameters, rest.as_ref()) {
                        return Err(parser.error("duplicate class method parameter"));
                    }
                    if accessor
                        .is_some_and(|get| rest.is_some() || parameters.len() != usize::from(!get))
                    {
                        return Err(parser.error("accessor has the wrong number of parameters"));
                    }
                    let (body, strict) = parser.method_body(kind, &parameters, rest.as_ref())?;
                    Ok(Function {
                        source: parser.source_text(method_start),
                        name: None,
                        offset: 0,
                        parameters,
                        rest,
                        body,
                        arrow: false,
                        strict,
                        constructible: is_constructor,
                        needs_arguments: parser.arguments_references != arguments_references,
                        kind,
                    })
                })();
                parser.super_context = previous;
                parser.function_kind = function_kind;
                parser.forbid_arguments = forbid_arguments;
                parser.static_block = static_block;
                let function = result?;
                if is_constructor {
                    constructor = Some(Arc::new(function));
                } else {
                    elements.push(ClassElement {
                        key,
                        value: ClassElementValue::Method(Arc::new(function), accessor),
                        is_static,
                    });
                }
            }
            parser.expect("}")?;
            parser.finish_private_context()?;
            Ok(Class {
                source: parser.source_text(start),
                name,
                heritage,
                constructor,
                elements,
            })
        })
    }

    // All clauses in a switch share one lexical scope. Check conflicts
    // during parsing, including in dead code and never-called functions.
    fn validate_declarations(&mut self, body: &[Stmt], block: bool) -> Result<(), Error> {
        let mut lexical = HashSet::default();
        let mut sloppy_functions = HashSet::default();
        for statement in body {
            match statement {
                Stmt::Bindings(BindingKind::Let | BindingKind::Const, bindings) => {
                    for name in bindings.iter().flat_map(|binding| binding.pattern.names()) {
                        if !lexical.insert(name) {
                            return Err(
                                self.error(format!("duplicate lexical declaration of {name}"))
                            );
                        }
                    }
                }
                Stmt::Function(function) if block => {
                    let Some(name) = function.name.as_deref() else {
                        continue;
                    };
                    // Annex B allows duplicate ordinary functions in sloppy blocks.
                    if !self.strict
                        && function.kind == FunctionKind::Ordinary
                        && !sloppy_functions.insert(name)
                    {
                        continue;
                    }
                    if !lexical.insert(name) {
                        return Err(self.error(format!("duplicate lexical declaration of {name}")));
                    }
                }
                _ => {}
            }
        }
        if lexical.is_empty() {
            return Ok(());
        }
        let mut vars = Vec::new();
        collect_var_names_without_functions(body, &mut vars);
        if !block {
            for statement in body {
                if let Stmt::Function(function) = statement
                    && let Some(name) = &function.name
                {
                    vars.push(name);
                }
            }
        }
        if let Some(name) = vars.into_iter().find(|name| lexical.contains(name)) {
            return Err(self.error(format!("conflicting variable declaration of {name}")));
        }
        Ok(())
    }

    fn validate_static_declarations(&mut self, body: &[Stmt]) -> Result<(), Error> {
        let mut vars = Vec::new();
        collect_var_names(body, &mut vars);
        let mut lexical = HashSet::default();
        for statement in body {
            if let Stmt::Bindings(BindingKind::Let | BindingKind::Const, bindings) = statement {
                for name in bindings.iter().flat_map(|binding| binding.pattern.names()) {
                    if vars.contains(&name) || !lexical.insert(name) {
                        return Err(
                            self.error(format!("duplicate static block declaration of {name}"))
                        );
                    }
                }
            }
        }
        Ok(())
    }

    fn parameters(&mut self) -> Result<(Vec<Parameter>, Option<ParameterPattern>), Error> {
        self.expect("(")?;
        let mut parameters = Vec::new();
        let mut rest = None;
        while !self.punct(")") {
            if self.eat("...") {
                rest = Some(self.parameter_pattern()?);
                break;
            }
            let pattern = self.parameter_pattern()?;
            parameters.push(self.parameter_default(pattern)?);
            if !self.eat(",") {
                break;
            }
        }
        self.expect(")")?;
        if (self.strict
            || rest.is_some()
            || parameters.iter().any(|parameter| !parameter.is_simple()))
            && duplicate_parameters(&parameters, rest.as_ref())
        {
            return Err(self.error("duplicate parameter in a strict or non-simple parameter list"));
        }
        if self.strict {
            self.check_strict_parameters(&parameters, rest.as_ref())?;
        }
        parameters.shrink_to_fit();
        Ok((parameters, rest))
    }

    fn check_strict_parameters(
        &mut self,
        parameters: &[Parameter],
        rest: Option<&ParameterPattern>,
    ) -> Result<(), Error> {
        let mut names = Vec::new();
        for parameter in parameters {
            parameter.collect_names(&mut names);
        }
        if let Some(rest) = rest {
            rest.collect_names(&mut names);
        }
        if strict_parameter_error(&names) {
            return Err(self.error("eval and arguments cannot be parameter names in strict mode"));
        }
        Ok(())
    }

    fn parameter_pattern(&mut self) -> Result<ParameterPattern, Error> {
        self.enclosed(|parser| {
            if parser.eat("[") {
                let mut elements = Vec::new();
                let mut rest = None;
                while !parser.punct("]") {
                    if parser.eat(",") {
                        elements.push(None);
                        continue;
                    }
                    if parser.eat("...") {
                        rest = Some(Box::new(parser.parameter_pattern()?));
                        break;
                    }
                    let pattern = parser.parameter_pattern()?;
                    elements.push(Some(parser.parameter_default(pattern)?));
                    if !parser.eat(",") {
                        break;
                    }
                }
                parser.expect("]")?;
                return Ok(ParameterPattern::Array(elements, rest));
            }
            if !parser.eat("{") {
                return parser.identifier().map(ParameterPattern::Name);
            }
            let mut properties = Vec::new();
            let mut rest = None;
            while !parser.punct("}") {
                if parser.eat("...") {
                    rest = Some(parser.identifier()?);
                    break;
                }
                let (key, shorthand, _) = parser.property_name()?;
                let pattern = if parser.eat(":") {
                    parser.parameter_pattern()?
                } else {
                    ParameterPattern::Name(
                        shorthand.ok_or_else(|| parser.error("expected a binding name"))?,
                    )
                };
                properties.push((Arc::new(key), parser.parameter_default(pattern)?));
                if !parser.eat(",") {
                    break;
                }
            }
            parser.expect("}")?;
            Ok(ParameterPattern::Object(properties, rest))
        })
    }

    fn parameter_default(&mut self, pattern: ParameterPattern) -> Result<Parameter, Error> {
        let default = if self.eat("=") {
            Some(Arc::new(self.expression(2)?))
        } else {
            None
        };
        Ok(Parameter { pattern, default })
    }

    fn arrow_head(&mut self) -> ArrowHead {
        let punctuation =
            |token: &Token, text: &str| matches!(token.kind, Kind::Punct(value) if value == text);
        if matches!(&self.current().kind, Kind::Word { value, .. } if !reserved(value)) {
            return if self
                .look(1)
                .is_some_and(|token| !token.newline && punctuation(token, "=>"))
            {
                ArrowHead::Simple
            } else {
                ArrowHead::None
            };
        }
        if !self.punct("(") {
            return ArrowHead::None;
        }
        let mut position = 1;
        loop {
            let Some(token) = self.look(position) else {
                return ArrowHead::None;
            };
            if punctuation(token, ")") {
                return if self
                    .look(position + 1)
                    .is_some_and(|token| !token.newline && punctuation(token, "=>"))
                {
                    ArrowHead::Simple
                } else {
                    ArrowHead::None
                };
            }
            let rest = punctuation(token, "...");
            if !rest && (punctuation(token, "{") || punctuation(token, "[")) {
                return ArrowHead::WithDefaults;
            }
            let parameter = if rest {
                self.look(position + 1)
            } else {
                Some(token)
            };
            if rest
                && parameter.is_some_and(|token| punctuation(token, "[") || punctuation(token, "{"))
            {
                return ArrowHead::WithDefaults;
            }
            if !parameter.is_some_and(
                |token| matches!(&token.kind, Kind::Word { value, .. } if !reserved(value)),
            ) {
                return ArrowHead::None;
            }
            position += 1 + usize::from(rest);
            if rest
                && !self
                    .look(position)
                    .is_some_and(|token| punctuation(token, ")"))
            {
                return ArrowHead::None;
            }
            if !rest
                && self
                    .look(position)
                    .is_some_and(|token| punctuation(token, "="))
            {
                return ArrowHead::WithDefaults;
            }
            if self
                .look(position)
                .is_some_and(|token| punctuation(token, ","))
            {
                position += 1;
            } else if !self
                .look(position)
                .is_some_and(|token| punctuation(token, ")"))
            {
                return ArrowHead::None;
            }
        }
    }

    fn arrow_parameters(
        &mut self,
    ) -> Result<Option<(Vec<Parameter>, Option<ParameterPattern>)>, Error> {
        match self.arrow_head() {
            ArrowHead::None => Ok(None),
            ArrowHead::Simple if self.punct("(") => self.parameters().map(Some),
            ArrowHead::Simple => Ok(Some((
                vec![Parameter {
                    pattern: ParameterPattern::Name(self.identifier()?),
                    default: None,
                }],
                None,
            ))),
            ArrowHead::WithDefaults => {
                let offset = self.current().offset;
                if self.rejected_arrow_heads.contains(&offset) {
                    return Ok(None);
                }
                let tokens = self.tokens.clone();
                let lexer = self.lexer.clone();
                let previous_end = self.previous_end;
                let label_count = self.labels.len();
                let next_label = self.next_label;
                if let Ok(parameters) = self.parameters()
                    && self.punct("=>")
                    && !self.current().newline
                {
                    return Ok(Some(parameters));
                }
                self.rejected_arrow_heads.insert(offset);
                self.tokens = tokens;
                self.lexer = lexer;
                self.previous_end = previous_end;
                self.labels.truncate(label_count);
                self.next_label = next_label;
                Ok(None)
            }
        }
    }

    fn async_arrow_start(&mut self) -> bool {
        if !self.word("async") {
            return false;
        }
        let Some(next) = self.look(1).filter(|token| !token.newline) else {
            return false;
        };
        match &next.kind {
            Kind::Word { value, .. } if !reserved(value) => self
                .look(2)
                .is_some_and(|token| !token.newline && token.kind == Kind::Punct("=>")),
            Kind::Punct("(") => {
                let mut depth = 1;
                for index in 2..=8192 {
                    match self.look(index).map(|token| &token.kind) {
                        Some(Kind::Punct("(")) => depth += 1,
                        Some(Kind::Punct(")")) => {
                            depth -= 1;
                            if depth == 0 {
                                return self.look(index + 1).is_some_and(|token| {
                                    !token.newline && token.kind == Kind::Punct("=>")
                                });
                            }
                        }
                        Some(Kind::Invalid(_) | Kind::Eof) | None => return false,
                        _ => {}
                    }
                }
                false
            }
            _ => false,
        }
    }

    fn expression(&mut self, minimum: u8) -> Result<Expr, Error> {
        self.expression_with_in(minimum, true)
    }

    fn expression_with_in(&mut self, minimum: u8, allow_in: bool) -> Result<Expr, Error> {
        self.enclosed(|parser| {
            let first = parser.expression_inner(minimum.max(2), allow_in)?;
            if minimum > 1 || !parser.eat(",") {
                return Ok(first);
            }
            let mut items = vec![first];
            loop {
                items.push(parser.expression_inner(2, allow_in)?);
                if !parser.eat(",") {
                    return Ok(Expr::Sequence(items));
                }
            }
        })
    }

    fn expression_inner(&mut self, minimum: u8, allow_in: bool) -> Result<Expr, Error> {
        let mut left = self.prefix(minimum, allow_in)?;
        if let Expr::PrivateName(name) = left {
            let (left_binding, right_binding) = binding("in").unwrap();
            if !allow_in || minimum > left_binding || !self.eat("in") {
                return Err(self.error("a private name must be followed by 'in'"));
            }
            let right = self.expression_with_in(right_binding, allow_in)?;
            left = Expr::PrivateIn(name, Box::new(right));
        }
        for _ in 0..256 {
            let punct = match self.current().kind {
                Kind::Template { initial: true, .. } if minimum <= 20 => {
                    if matches!(left, Expr::OptionalChain(..)) {
                        return Err(self.error("optional chain cannot be a template tag"));
                    }
                    let offset = self.current().offset;
                    let start = self.bump();
                    let template = self.template(start, offset, true)?;
                    left = Expr::TaggedTemplate(Box::new(left), template);
                    continue;
                }
                Kind::Punct(punct) => punct,
                Kind::Word {
                    ref value,
                    escaped: false,
                } if value == "in" && allow_in => "in",
                Kind::Word {
                    ref value,
                    escaped: false,
                } if value == "instanceof" => "instanceof",
                _ => return Ok(left),
            };
            match punct {
                "?." if minimum == 20 => {
                    return Err(self
                        .error("optional chain cannot be used as an unparenthesized constructor"));
                }
                "." | "[" | "(" | "?."
                    if minimum <= 19 || (minimum == 20 && matches!(punct, "." | "[")) =>
                {
                    let offset = self.current().offset;
                    self.bump();
                    let optional = punct == "?.";
                    let form = if optional {
                        if self.eat("(") {
                            "("
                        } else if self.eat("[") {
                            "["
                        } else {
                            "."
                        }
                    } else {
                        punct
                    };
                    let part = self.postfix(form, optional, offset)?;
                    left = match left {
                        Expr::OptionalChain(base, mut parts) => {
                            parts.push(part);
                            Expr::OptionalChain(base, parts)
                        }
                        base if optional => Expr::OptionalChain(Box::new(base), vec![part]),
                        base => match part {
                            ChainPart::Member { key, offset, .. } => {
                                Expr::Member(Box::new(base), Box::new(key), offset)
                            }
                            ChainPart::Call {
                                arguments, offset, ..
                            } => {
                                let site = CallSite {
                                    offset,
                                    strict: self.strict,
                                };
                                Expr::Call(Box::new(base), arguments, site)
                            }
                        },
                    };
                }
                "++" | "--" if minimum <= 17 && !self.current().newline => {
                    self.bump();
                    let name = target_name(&left);
                    if !is_target(&left)
                        || (self.strict && matches!(name, Some("eval" | "arguments")))
                    {
                        return Err(self.error("invalid update target"));
                    }
                    left = Expr::Update(
                        punct,
                        false,
                        AssignmentMode::new(self.strict, name.is_some()),
                        Box::new(left),
                    );
                }
                "?" if minimum <= 3 => {
                    self.bump();
                    let yes = self.expression(2)?;
                    self.expect(":")?;
                    let no = self.expression_with_in(2, allow_in)?;
                    left = Expr::Conditional(Box::new(left), Box::new(yes), Box::new(no));
                }
                _ => {
                    let Some((left_binding, right_binding)) = binding(punct) else {
                        return Ok(left);
                    };
                    if left_binding < minimum {
                        return Ok(left);
                    }
                    self.bump();
                    if punct == "**" && matches!(left, Expr::Unary(_, _)) {
                        return Err(
                            self.error("unparenthesized unary expression before exponentiation")
                        );
                    }
                    let right = self.expression_with_in(right_binding, allow_in)?;
                    let mixed = |expression: &Expr, tests: &[&str]| matches!(expression, Expr::Binary(op, _, _) if tests.contains(op));
                    if (punct == "??"
                        && (mixed(&left, &["||", "&&"]) || mixed(&right, &["||", "&&"])))
                        || (matches!(punct, "||" | "&&")
                            && (mixed(&left, &["??"]) || mixed(&right, &["??"])))
                    {
                        return Err(self.error("nullish coalescing and logical operators require parentheses when combined"));
                    }
                    if left_binding == 2
                        && self.strict
                        && matches!(target_name(&left), Some("eval" | "arguments"))
                    {
                        return Err(self.syntax_error(
                            self.token_offset(),
                            "assigning to eval or arguments in strict mode",
                        ));
                    }
                    left = match left_binding {
                        2 if is_target(&left) || (punct == "=" && is_assignment_pattern(&left)) => {
                            Expr::Assignment(
                                punct,
                                AssignmentMode::new(self.strict, target_name(&left).is_some()),
                                Box::new(left),
                                Box::new(right),
                            )
                        }
                        2 => return Err(self.error("invalid assignment target")),
                        _ => Expr::Binary(punct, Box::new(left), Box::new(right)),
                    };
                }
            }
        }
        Err(self.error("expression chain limit exceeded"))
    }

    fn postfix(&mut self, form: &str, optional: bool, offset: usize) -> Result<ChainPart, Error> {
        let key = match form {
            "." => {
                let offset = self.current().offset;
                let error = self.error("expected a property name");
                match self.bump() {
                    Kind::Word { value, .. } => Expr::String(value.as_str().into()),
                    Kind::Private(name) => {
                        self.reference_private(&name, offset)?;
                        Expr::PrivateName(name)
                    }
                    _ => return Err(error),
                }
            }
            "[" => {
                let key = self.expression(1)?;
                self.expect("]")?;
                key
            }
            "(" => {
                return Ok(ChainPart::Call {
                    arguments: self.arguments()?,
                    optional,
                    offset,
                });
            }
            _ => unreachable!(),
        };
        Ok(ChainPart::Member {
            key,
            optional,
            offset,
        })
    }

    fn template(
        &mut self,
        start: Kind,
        mut offset: usize,
        tagged: bool,
    ) -> Result<Arc<Template>, Error> {
        let mut kind = start;
        let mut chunks = Vec::new();
        let mut substitutions = Vec::new();
        loop {
            let Kind::Template { chunk, tail, .. } = kind else {
                return Err(
                    self.syntax_error(offset, "expected the end of a template substitution")
                );
            };
            if !tagged && chunk.cooked.is_none() {
                return Err(self.syntax_error(offset, "invalid escape in template literal"));
            }
            chunks.push(chunk);
            if tail {
                return Ok(Arc::new(Template {
                    chunks,
                    substitutions,
                }));
            }
            substitutions.push(self.expression(1)?);
            offset = self.current().offset;
            if !matches!(self.current().kind, Kind::Template { initial: false, .. }) {
                return Err(self.error("expected the end of a template substitution"));
            }
            kind = self.bump();
        }
    }

    fn prefix(&mut self, minimum: u8, allow_in: bool) -> Result<Expr, Error> {
        let start = self.current().offset;
        if self.async_function_start() {
            self.bump();
            self.bump();
            let kind = if self.eat("*") {
                FunctionKind::AsyncGenerator
            } else {
                FunctionKind::Async
            };
            return self.function(false, kind, start).map(Expr::Function);
        }
        let kind = if minimum <= 2 && self.async_arrow_start() {
            self.bump();
            FunctionKind::Async
        } else {
            FunctionKind::Ordinary
        };
        if minimum <= 2
            && let Some((parameters, rest)) = self.arrow_parameters()?
        {
            if duplicate_parameters(&parameters, rest.as_ref()) {
                return Err(self.error("duplicate arrow function parameter"));
            }
            self.expect("=>")?;
            let previous_kind = std::mem::replace(&mut self.function_kind, kind);
            let strict_before = self.strict;
            let body = if self.punct("{") {
                self.function_block(Context {
                    label_base: self.labels.len(),
                    function: true,
                    loop_body: false,
                    switch_body: false,
                })
            } else {
                self.expression_with_in(2, allow_in)
                    .map(|expression| (vec![Stmt::Return(Some(expression))].into(), false))
            };
            self.strict = strict_before;
            self.function_kind = previous_kind;
            let (body, use_strict) = body?;
            if use_strict && (rest.is_some() || parameters.iter().any(|p| !p.is_simple())) {
                return Err(self.error("use strict directive with a non-simple parameter list"));
            }
            if use_strict {
                self.check_strict_parameters(&parameters, rest.as_ref())?;
            }
            return Ok(Expr::Function(Arc::new(Function {
                source: self.source_text(start),
                offset: start,
                name: None,
                parameters,
                rest,
                body,
                arrow: true,
                strict: strict_before || use_strict,
                constructible: false,
                needs_arguments: false,
                kind,
            })));
        }
        let offset = self.current().offset;
        match self.bump() {
            Kind::Invalid(error) => {
                self.record_syntax_error(offset);
                Err(error)
            }
            Kind::Punct("/" | "/=") => {
                let (source, flags) = self.lexer.regexp(offset)?;
                self.previous_end = self.lexer.position();
                super::runtime::regexp::Pattern::parse(source, flags)
                    .map(Box::new)
                    .map(Expr::RegExp)
                    .map_err(|error| self.syntax_error(offset, error.message))
            }
            Kind::Word {
                value,
                escaped: false,
            } if value == "function" => {
                let kind = self.ordinary_function_kind();
                Ok(Expr::Function(self.function(false, kind, start)?))
            }
            Kind::Word {
                value,
                escaped: false,
            } if value == "await"
                && matches!(
                    self.function_kind,
                    FunctionKind::Async | FunctionKind::AsyncGenerator
                ) =>
            {
                Ok(Expr::Suspend(
                    Suspension::Await,
                    Box::new(self.expression(17)?),
                ))
            }
            Kind::Word {
                value,
                escaped: false,
            } if value == "yield"
                && matches!(
                    self.function_kind,
                    FunctionKind::Generator | FunctionKind::AsyncGenerator
                ) =>
            {
                if minimum > 2 {
                    return Err(
                        self.syntax_error(offset, "yield must be used as an assignment expression")
                    );
                }
                if !self.current().newline && self.eat("*") {
                    let value = self.expression_with_in(2, allow_in)?;
                    return Ok(Expr::Suspend(Suspension::YieldStar, Box::new(value)));
                }
                let value = if self.current().newline
                    || matches!(
                        self.current().kind,
                        Kind::Eof | Kind::Punct(";" | "}" | ")" | "]" | "," | ":")
                    ) {
                    Expr::Unary("void", Box::new(Expr::Number(0.0)))
                } else {
                    self.expression_with_in(2, allow_in)?
                };
                Ok(Expr::Suspend(Suspension::Yield, Box::new(value)))
            }
            Kind::Word {
                value,
                escaped: false,
            } if value == "class" => self.class(false, offset).map(Box::new).map(Expr::Class),
            Kind::Word {
                value,
                escaped: false,
            } if value == "super" => {
                let Some(allow_call) = self.super_context else {
                    return Err(self.syntax_error(offset, "super is not available here"));
                };
                if allow_call && self.eat("(") {
                    Ok(Expr::SuperCall(self.arguments()?))
                } else if self.eat("[") {
                    let key = self.expression(1)?;
                    self.expect("]")?;
                    Ok(Expr::SuperMember(Box::new(key)))
                } else if self.eat(".") {
                    match self.bump() {
                        Kind::Word { value, .. } => Ok(Expr::SuperMember(Box::new(Expr::String(
                            value.as_str().into(),
                        )))),
                        _ => Err(self.error("expected a super property name")),
                    }
                } else {
                    Err(self.syntax_error(offset, "invalid use of super"))
                }
            }
            Kind::Word {
                value,
                escaped: false,
            } if value == "new" => {
                if self.eat(".") {
                    if !self.eat("target") || !self.new_target_allowed {
                        return Err(self.error("invalid new.target expression"));
                    }
                    return Ok(Expr::NewTarget);
                }
                let constructor = self.expression(20)?;
                let arguments = if self.eat("(") {
                    self.arguments()?
                } else {
                    Vec::new()
                };
                Ok(Expr::Construct(Box::new(constructor), arguments, offset))
            }
            Kind::Word {
                value,
                escaped: false,
            } if matches!(value.as_str(), "typeof" | "void" | "delete") => {
                let op = match value.as_str() {
                    "typeof" => "typeof",
                    "void" => "void",
                    _ => "delete",
                };
                let operand = self.expression(17)?;
                if op == "delete" && private_access(&operand) {
                    return Err(self.syntax_error(offset, "private members cannot be deleted"));
                }
                if op == "delete"
                    && self.strict
                    && matches!(&operand, Expr::Name(name) if name != "this")
                {
                    return Err(self.syntax_error(offset, "deleting a binding in strict mode"));
                }
                let op = if op == "delete" && self.strict {
                    "delete.strict"
                } else {
                    op
                };
                Ok(Expr::Unary(op, Box::new(operand)))
            }
            Kind::Private(name) => {
                self.reference_private(&name, offset)?;
                Ok(Expr::PrivateName(name))
            }
            Kind::Word {
                value,
                escaped: false,
            } if value == "this" => Ok(Expr::This),
            Kind::Word {
                value,
                escaped: false,
            } if value == "null" => Ok(Expr::Null),
            Kind::Word {
                value,
                escaped: false,
            } if matches!(value.as_str(), "true" | "false") => Ok(Expr::Boolean(value == "true")),
            Kind::Word {
                value,
                escaped: false,
            } if value == "import" => {
                let phase = if self.eat(".") {
                    if self.eat("source") {
                        ImportPhase::Source
                    } else if self.eat("defer") {
                        ImportPhase::Deferred
                    } else {
                        if !self.lexer.module_goal {
                            return Err(
                                self.syntax_error(offset, "import.meta is only valid in modules")
                            );
                        }
                        self.expect("meta")?;
                        return Ok(Expr::ImportMeta);
                    }
                } else {
                    ImportPhase::Evaluation
                };
                // ImportCall is a CallExpression. It cannot be the direct
                // operand of new, even if a member access follows the call.
                if minimum == 20 {
                    return Err(self.syntax_error(offset, "an import call cannot follow new"));
                }
                self.expect("(")?;
                let specifier = self.expression(2)?;
                let options = if self.eat(",") && !self.punct(")") {
                    let options = self.expression(2)?;
                    self.eat(",");
                    Some(Box::new(options))
                } else {
                    None
                };
                self.expect(")")?;
                Ok(Expr::Import(phase, Box::new(specifier), options))
            }
            Kind::Word { value, .. } if self.identifier_allowed(&value) => {
                if self.forbid_arguments && value == "arguments" {
                    return Err(self.syntax_error(
                        offset,
                        "arguments is not available in class initialization",
                    ));
                }
                Ok(Expr::Name(value))
            }
            start @ Kind::Template { initial: true, .. } => {
                self.template(start, offset, false).map(Expr::Template)
            }
            Kind::Number(value) => Ok(Expr::Number(value)),
            Kind::BigInt(value) => Ok(Expr::BigInt(value)),
            Kind::String(value) => Ok(Expr::String(value)),
            Kind::Punct("(") => {
                let value = self.expression(1)?;
                self.expect(")")?;
                Ok(Expr::Group(Box::new(value)))
            }
            Kind::Punct("[") => self.array(),
            Kind::Punct("{") => self.object(),
            Kind::Punct(op @ ("+" | "-" | "!" | "~")) => {
                Ok(Expr::Unary(op, Box::new(self.expression(17)?)))
            }
            Kind::Punct(op @ ("++" | "--")) => {
                let target = self.expression(18)?;
                let name = target_name(&target);
                if !is_target(&target)
                    || (self.strict && matches!(name, Some("eval" | "arguments")))
                {
                    return Err(self.syntax_error(offset, "invalid update target"));
                }
                Ok(Expr::Update(
                    op,
                    true,
                    AssignmentMode::new(self.strict, name.is_some()),
                    Box::new(target),
                ))
            }
            _ => Err(self.syntax_error(offset, "expected an expression")),
        }
    }

    fn arguments(&mut self) -> Result<Vec<Expr>, Error> {
        let mut arguments = Vec::new();
        while !self.punct(")") {
            arguments.push(self.list_item()?);
            if !self.eat(",") {
                break;
            }
        }
        self.expect(")")?;
        // These lists stay alive with the function AST. Small calls otherwise
        // retain spare slots for several full expressions each.
        arguments.shrink_to_fit();
        Ok(arguments)
    }

    fn array(&mut self) -> Result<Expr, Error> {
        let mut entries = Vec::new();
        while !self.punct("]") {
            if self.eat(",") {
                entries.push(None);
                continue;
            }
            entries.push(Some(self.list_item()?));
            if !self.eat(",") {
                break;
            }
        }
        self.expect("]")?;
        entries.shrink_to_fit();
        Ok(Expr::Array(entries))
    }

    fn list_item(&mut self) -> Result<Expr, Error> {
        if self.eat("...") {
            Ok(Expr::Spread(Box::new(self.expression(2)?)))
        } else {
            self.expression(2)
        }
    }

    fn object(&mut self) -> Result<Expr, Error> {
        let mut entries = Vec::new();
        while !self.punct("}") {
            if self.eat("...") {
                entries.push((self.expression(2)?, Property::Spread));
                if !self.eat(",") {
                    break;
                }
                continue;
            }
            let method_start = self.current().offset;
            let kind = self.method_kind();
            let accessor = match &self.current().kind {
                Kind::Word { value, .. }
                    if kind == FunctionKind::Ordinary && (value == "get" || value == "set") =>
                {
                    let getter = value == "get";
                    let has_name = self.look(1).is_some_and(|token| {
                        matches!(
                            token.kind,
                            Kind::Word { .. }
                                | Kind::String(_)
                                | Kind::Number(_)
                                | Kind::Punct("[")
                        )
                    });
                    has_name.then_some(getter)
                }
                _ => None,
            };
            if accessor.is_some() {
                self.bump();
            }
            let (key, shorthand, computed) = self.property_name()?;
            let value = if kind != FunctionKind::Ordinary || accessor.is_some() || self.punct("(") {
                let arguments_references = self.arguments_references;
                let parent_super = self.super_context.replace(false);
                let parent_kind =
                    std::mem::replace(&mut self.function_kind, FunctionKind::Ordinary);
                let (parameters, rest) = self.parameters()?;
                if accessor
                    .is_some_and(|get| rest.is_some() || parameters.len() != usize::from(!get))
                {
                    return Err(self.error("accessor has the wrong number of parameters"));
                }
                let (body, strict) = self.method_body(kind, &parameters, rest.as_ref())?;
                self.function_kind = parent_kind;
                self.super_context = parent_super;
                let function = Arc::new(Function {
                    source: self.source_text(method_start),
                    name: None,
                    offset: 0,
                    parameters,
                    rest,
                    body,
                    arrow: false,
                    strict,
                    constructible: false,
                    needs_arguments: self.arguments_references != arguments_references,
                    kind,
                });
                match accessor {
                    Some(get) => Property::Accessor { get, function },
                    None => Property::Method(function),
                }
            } else if self.eat(":") {
                let value = self.expression(2)?;
                if !computed
                    && matches!(&key, Expr::String(name) if name.to_string_lossy() == "__proto__")
                {
                    Property::Proto(value)
                } else {
                    Property::Data(value)
                }
            } else if let Some(name) = shorthand {
                if self.eat("=") {
                    // `{ key = default }` is only valid in an assignment
                    // pattern; parsing it as `key: key = default` keeps the
                    // cover grammar working without a second pass.
                    let target = Expr::Name(name.clone());
                    let default = self.expression(2)?;
                    Property::Data(Expr::Assignment(
                        "=",
                        AssignmentMode::new(self.strict, target_name(&target).is_some()),
                        Box::new(target),
                        Box::new(default),
                    ))
                } else {
                    Property::Data(Expr::Name(name))
                }
            } else {
                return Err(self.error("expected : after object property name"));
            };
            entries.push((key, value));
            if !self.eat(",") {
                break;
            }
        }
        self.expect("}")?;
        entries.shrink_to_fit();
        Ok(Expr::Object(entries))
    }

    fn property_name(&mut self) -> Result<(Expr, Option<String>, bool), Error> {
        let error = self.error("expected an object property name");
        Ok(match self.bump() {
            Kind::Word { value, .. } => {
                let key = Expr::String(value.as_str().into());
                (key, (!reserved(&value)).then_some(value), false)
            }
            Kind::String(value) => (Expr::String(value), None, false),
            Kind::Number(value) => (Expr::Number(value), None, false),
            Kind::BigInt(value) => (Expr::BigInt(value), None, false),
            Kind::Punct("[") => {
                let key = self.expression(2)?;
                self.expect("]")?;
                (key, None, true)
            }
            _ => return Err(error),
        })
    }
}

fn strict_parameter_error(names: &[&str]) -> bool {
    names
        .iter()
        .any(|name| matches!(*name, "eval" | "arguments"))
}

fn duplicate_parameters(parameters: &[Parameter], rest: Option<&ParameterPattern>) -> bool {
    let mut names = Vec::new();
    for parameter in parameters {
        parameter.collect_names(&mut names);
    }
    if let Some(rest) = rest {
        rest.collect_names(&mut names);
    }
    let mut seen = HashSet::default();
    names.into_iter().any(|name| !seen.insert(name))
}

pub(super) fn collect_var_names<'a>(statements: &'a [Stmt], vars: &mut Vec<&'a str>) {
    collect_var_names_impl(statements, vars, true);
}

pub(super) fn collect_strict_var_names<'a>(statements: &'a [Stmt], vars: &mut Vec<&'a str>) {
    // Annex B hoisting of block functions only applies to non-strict code.
    collect_var_names_without_functions(statements, vars);
    for statement in statements {
        if let Stmt::Function(function) = statement
            && let Some(name) = function.name.as_deref()
        {
            vars.push(name);
        }
    }
}

fn collect_var_names_without_functions<'a>(statements: &'a [Stmt], vars: &mut Vec<&'a str>) {
    collect_var_names_impl(statements, vars, false);
}

fn collect_var_names_impl<'a>(
    statements: &'a [Stmt],
    vars: &mut Vec<&'a str>,
    include_functions: bool,
) {
    for statement in statements {
        match statement {
            Stmt::Bindings(BindingKind::Var, declarations) => {
                for declaration in declarations {
                    declaration.pattern.collect_names(vars);
                }
            }
            // Annex B: a function declaration inside a block also creates a
            // var-scoped binding in the enclosing function.
            Stmt::Function(function) if include_functions => {
                if let Some(name) = function.name.as_deref() {
                    vars.push(name);
                }
            }
            Stmt::Block(block) | Stmt::Switch(_, _, block) => {
                collect_var_names_impl(block, vars, include_functions)
            }
            Stmt::If(_, then, otherwise) => {
                collect_var_names_impl(
                    std::slice::from_ref(then.as_ref()),
                    vars,
                    include_functions,
                );
                if let Some(block) = otherwise {
                    collect_var_names_impl(
                        std::slice::from_ref(block.as_ref()),
                        vars,
                        include_functions,
                    );
                }
            }
            Stmt::While(_, body) | Stmt::DoWhile(_, body) | Stmt::Label(_, body) => {
                collect_var_names_impl(std::slice::from_ref(body.as_ref()), vars, include_functions)
            }
            Stmt::ForIn(target, _, body) | Stmt::ForOf(target, _, body, _) => {
                if let IterationTarget::Binding(BindingKind::Var, declaration) = target {
                    declaration.pattern.collect_names(vars);
                }
                collect_var_names_impl(
                    std::slice::from_ref(body.as_ref()),
                    vars,
                    include_functions,
                );
            }
            Stmt::For {
                initializer, body, ..
            } => {
                if let Some(initializer) = initializer {
                    collect_var_names_impl(
                        std::slice::from_ref(initializer.as_ref()),
                        vars,
                        include_functions,
                    );
                }
                collect_var_names_impl(
                    std::slice::from_ref(body.as_ref()),
                    vars,
                    include_functions,
                );
            }
            Stmt::Try {
                body,
                catch,
                finally,
            } => {
                collect_var_names_impl(body, vars, include_functions);
                if let Some((_, handler)) = catch {
                    collect_var_names_impl(handler, vars, include_functions);
                }
                if let Some(block) = finally {
                    collect_var_names_impl(block, vars, include_functions);
                }
            }
            _ => {}
        }
    }
}

fn private_access(expr: &Expr) -> bool {
    match expr {
        Expr::Group(inner) => private_access(inner),
        Expr::Member(_, key, _) => matches!(key.as_ref(), Expr::PrivateName(_)),
        Expr::OptionalChain(_, chain) => matches!(
            chain.last(),
            Some(ChainPart::Member {
                key: Expr::PrivateName(_),
                ..
            })
        ),
        _ => false,
    }
}

fn target_name(mut expr: &Expr) -> Option<&str> {
    while let Expr::Group(inner) = expr {
        expr = inner;
    }
    if let Expr::Name(name) = expr {
        Some(name.as_str())
    } else {
        None
    }
}

fn is_target(expr: &Expr) -> bool {
    match expr {
        Expr::Name(_) | Expr::Member(..) | Expr::SuperMember(_) => true,
        Expr::Group(inner) => is_target(inner),
        _ => false,
    }
}

pub(super) fn is_assignment_pattern(expr: &Expr) -> bool {
    fn target(expr: &Expr) -> bool {
        is_target(expr) || is_assignment_pattern(expr)
    }
    fn element(expr: &Expr) -> bool {
        match expr {
            Expr::Assignment("=", _, left, _) => target(left),
            expr => target(expr),
        }
    }
    match expr {
        Expr::Array(entries) => entries
            .iter()
            .enumerate()
            .all(|(index, entry)| match entry {
                Some(Expr::Spread(rest)) => index + 1 == entries.len() && target(rest),
                Some(expr) => element(expr),
                None => true,
            }),
        Expr::Object(properties) => {
            properties
                .iter()
                .enumerate()
                .all(|(index, (key, property))| match property {
                    Property::Data(expr) => element(expr),
                    Property::Spread => index + 1 == properties.len() && is_target(key),
                    Property::Proto(_) => false,
                    _ => false,
                })
        }
        _ => false,
    }
}

fn binding(op: Op) -> Option<(u8, u8)> {
    let (precedence, right) = match op {
        "=" | "+=" | "-=" | "*=" | "/=" | "%=" | "**=" | "<<=" | ">>=" | ">>>=" | "&=" | "^="
        | "|=" | "&&=" | "||=" | "??=" => (2, true),
        "??" | "||" => (4, false),
        "&&" => (5, false),
        "|" => (6, false),
        "^" => (7, false),
        "&" => (8, false),
        "==" | "!=" | "===" | "!==" => (9, false),
        "<" | ">" | "<=" | ">=" | "in" | "instanceof" => (10, false),
        "<<" | ">>" | ">>>" => (11, false),
        "+" | "-" => (12, false),
        "*" | "/" | "%" => (13, false),
        "**" => (16, true),
        _ => return None,
    };
    Some((precedence, precedence + u8::from(!right)))
}

fn reserved(word: &str) -> bool {
    matches!(
        word,
        "break"
            | "case"
            | "catch"
            | "class"
            | "const"
            | "continue"
            | "debugger"
            | "default"
            | "delete"
            | "do"
            | "else"
            | "enum"
            | "export"
            | "extends"
            | "false"
            | "finally"
            | "for"
            | "function"
            | "if"
            | "import"
            | "in"
            | "instanceof"
            | "new"
            | "null"
            | "return"
            | "super"
            | "switch"
            | "this"
            | "throw"
            | "true"
            | "try"
            | "typeof"
            | "var"
            | "void"
            | "while"
            | "with"
    )
}
