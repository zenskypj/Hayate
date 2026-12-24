use crate::hash::HashSet;
use std::sync::Arc;

use super::{
    BindingKind, Context, Declarator, Error, Expr, FunctionKind, ImportPhase, Kind,
    ParameterPattern, Parser, Stmt, collect_var_names_without_functions,
};

pub(in crate::js) struct Module {
    pub body: Arc<[Stmt]>,
    pub imports: Vec<Import>,
    pub exports: Vec<Export>,
    pub requests: Vec<ModuleRequest>,
}

#[derive(Clone)]
pub(in crate::js) struct ModuleRequest {
    pub specifier: String,
    pub phase: ImportPhase,
    pub attributes: Vec<(crate::js::JsString, crate::js::JsString)>,
}

pub(in crate::js) struct Import {
    pub request: ModuleRequest,
    pub bindings: Vec<(ImportName, String)>,
}

#[derive(Clone)]
pub(in crate::js) enum ImportName {
    Named(String),
    Namespace,
    DeferredNamespace,
}

pub(in crate::js) enum Export {
    Local {
        name: String,
        local: String,
    },
    Indirect {
        name: String,
        source: ModuleRequest,
        import: ImportName,
    },
    Star(ModuleRequest),
}

pub(in crate::js) fn parse(source: &str) -> Result<Module, Error> {
    let mut parser = Parser::new(source);
    parser.lexer.module_goal = true;
    // The outermost module grammar allows AwaitExpression and for-await.
    // Nested functions install their own grammar on entry.
    parser.function_kind = FunctionKind::Async;
    parser.strict = true;
    let mut module = Module {
        body: Arc::from([]),
        imports: Vec::new(),
        exports: Vec::new(),
        requests: Vec::new(),
    };
    let mut body = Vec::new();
    while parser.current().kind != Kind::Eof {
        if parser.word("import")
            && !parser
                .look(1)
                .is_some_and(|token| matches!(token.kind, Kind::Punct("(" | ".")))
        {
            parser.bump();
            let request = parser.module_import()?;
            module.requests.push(request.request.clone());
            module.imports.push(request);
        } else if parser.eat("export") {
            if let Some(source) = parser.module_export(&mut body, &mut module.exports)? {
                module.requests.push(source);
            }
        } else {
            body.push(parser.statement(Context::default())?);
        }
    }
    check_declarations(&mut parser, &module, &body)?;
    module.body = body.into();
    Ok(module)
}

fn check_declarations(
    parser: &mut Parser<'_>,
    module: &Module,
    body: &[Stmt],
) -> Result<(), Error> {
    let mut variables = Vec::new();
    collect_var_names_without_functions(body, &mut variables);
    let mut lexical = HashSet::default();
    let imports = module
        .imports
        .iter()
        .flat_map(|import| import.bindings.iter().map(|(_, local)| local.as_str()));
    let declarations = body.iter().flat_map(|statement| match statement {
        Stmt::Bindings(BindingKind::Let | BindingKind::Const, bindings) => bindings
            .iter()
            .flat_map(|binding| binding.pattern.names())
            .collect::<Vec<_>>(),
        Stmt::Function(function) => function.name.as_deref().into_iter().collect(),
        _ => Vec::new(),
    });
    for name in imports.chain(declarations) {
        if matches!(name, "arguments" | "eval") {
            return Err(parser.error("invalid strict mode binding"));
        }
        if variables.contains(&name) || !lexical.insert(name) {
            return Err(parser.error(format!("duplicate module declaration of {name}")));
        }
    }
    let mut exported = HashSet::default();
    for export in &module.exports {
        let name = match export {
            Export::Local { name, local } => {
                if !lexical.contains(local.as_str()) && !variables.contains(&local.as_str()) {
                    return Err(parser.error(format!("export of undeclared binding {local}")));
                }
                name
            }
            Export::Indirect { name, .. } => name,
            Export::Star(_) => continue,
        };
        if !exported.insert(name) {
            return Err(parser.error(format!("duplicate export {name}")));
        }
    }
    Ok(())
}

impl Parser<'_> {
    fn module_specifier(&mut self) -> Result<String, Error> {
        let Kind::String(text) = self.current().kind.clone() else {
            return Err(self.error("module specifier must be a string"));
        };
        self.bump();
        Ok(text.to_string_lossy())
    }

    fn module_name(&mut self) -> Result<String, Error> {
        let name = match self.current().kind.clone() {
            Kind::String(text) => String::from_utf16(text.units())
                .map_err(|_| self.error("invalid Unicode module export name"))?,
            Kind::Word { value, .. } => value,
            _ => return Err(self.error("expected an import or export name")),
        };
        self.bump();
        Ok(name)
    }

    fn module_request(&mut self) -> Result<ModuleRequest, Error> {
        let specifier = self.module_specifier()?;
        let mut attributes = Vec::new();
        if self.eat("with") {
            self.expect("{")?;
            let mut keys = HashSet::default();
            while !self.eat("}") {
                let key = match self.bump() {
                    Kind::String(value) => value,
                    Kind::Word { value, .. } => value.as_str().into(),
                    _ => return Err(self.error("expected an import attribute key")),
                };
                if !keys.insert(key.clone()) {
                    return Err(self.error("duplicate import attribute"));
                }
                self.expect(":")?;
                let Kind::String(value) = self.bump() else {
                    return Err(self.error("import attribute values must be strings"));
                };
                attributes.push((key, value));
                if !self.eat(",") {
                    self.expect("}")?;
                    break;
                }
            }
        }
        Ok(ModuleRequest {
            phase: ImportPhase::Evaluation,
            specifier,
            attributes,
        })
    }

    fn module_import(&mut self) -> Result<Import, Error> {
        if self.word("defer")
            && self
                .look(1)
                .is_some_and(|token| matches!(token.kind, Kind::Punct("*")))
        {
            self.bump();
            self.expect("*")?;
            self.expect("as")?;
            let local = self.identifier()?;
            self.expect("from")?;
            let mut request = self.module_request()?;
            request.phase = ImportPhase::Deferred;
            self.semicolon()?;
            return Ok(Import {
                request,
                bindings: vec![(ImportName::DeferredNamespace, local)],
            });
        }
        // "source" remains a valid default binding in import source from "x".
        if self.word("source") && self.look(2).is_some_and(|token| {
            matches!(&token.kind, Kind::Word { value, escaped: false } if value == "from")
        }) {
            self.bump();
            let local = self.identifier()?;
            self.expect("from")?;
            let mut request = self.module_request()?;
            request.phase = ImportPhase::Source;
            self.semicolon()?;
            return Ok(Import { request, bindings: vec![(ImportName::Named("source".into()), local)] });
        }
        let mut bindings = Vec::new();
        if !matches!(self.current().kind, Kind::String(_)) {
            let more = if !self.punct("{") && !self.punct("*") {
                bindings.push((ImportName::Named("default".into()), self.identifier()?));
                self.eat(",")
            } else {
                true
            };
            if more {
                if self.eat("*") {
                    self.expect("as")?;
                    bindings.push((ImportName::Namespace, self.identifier()?));
                } else {
                    self.expect("{")?;
                    while !self.eat("}") {
                        let quoted = matches!(self.current().kind, Kind::String(_));
                        let name = self.module_name()?;
                        let local = if self.eat("as") {
                            self.identifier()?
                        } else if quoted || !self.identifier_allowed(&name) {
                            return Err(self.error("invalid import binding"));
                        } else {
                            name.clone()
                        };
                        bindings.push((ImportName::Named(name), local));
                        if !self.eat(",") {
                            self.expect("}")?;
                            break;
                        }
                    }
                }
            }
            self.expect("from")?;
        }
        let request = self.module_request()?;
        self.semicolon()?;
        Ok(Import { request, bindings })
    }

    fn module_export(
        &mut self,
        body: &mut Vec<Stmt>,
        exports: &mut Vec<Export>,
    ) -> Result<Option<ModuleRequest>, Error> {
        if self.eat("*") {
            let name = self.eat("as").then(|| self.module_name()).transpose()?;
            self.expect("from")?;
            let request = self.module_request()?;
            exports.push(match name {
                Some(name) => Export::Indirect {
                    name,
                    source: request.clone(),
                    import: ImportName::Namespace,
                },
                None => Export::Star(request.clone()),
            });
            self.semicolon()?;
            return Ok(Some(request));
        }
        if self.eat("{") {
            let mut names = Vec::new();
            let mut quoted_binding = false;
            while !self.eat("}") {
                quoted_binding |= matches!(self.current().kind, Kind::String(_));
                let local = self.module_name()?;
                let name = if self.eat("as") {
                    self.module_name()?
                } else {
                    local.clone()
                };
                names.push((local, name));
                if !self.eat(",") {
                    self.expect("}")?;
                    break;
                }
            }
            let request = self
                .eat("from")
                .then(|| self.module_request())
                .transpose()?;
            if request.is_none() && quoted_binding {
                return Err(self.error("a local export must reference an identifier"));
            }
            exports.extend(names.into_iter().map(|(local, name)| match &request {
                Some(request) => Export::Indirect {
                    name,
                    source: request.clone(),
                    import: ImportName::Named(local),
                },
                None => Export::Local { name, local },
            }));
            self.semicolon()?;
            return Ok(request);
        }
        if self.eat("default") {
            let statement = self.module_default()?;
            let local = match &statement {
                Stmt::Function(function) => function.name.clone().unwrap(),
                Stmt::Bindings(_, bindings) => bindings[0].pattern.names()[0].to_owned(),
                _ => unreachable!(),
            };
            exports.push(Export::Local {
                name: "default".into(),
                local,
            });
            body.push(statement);
            return Ok(None);
        }
        let statement = self.statement(Context::default())?;
        match &statement {
            Stmt::Function(function) => {
                let name = function.name.clone().unwrap();
                exports.push(Export::Local {
                    local: name.clone(),
                    name,
                });
            }
            Stmt::Bindings(_, bindings) => {
                exports.extend(
                    bindings
                        .iter()
                        .flat_map(|binding| binding.pattern.names())
                        .map(|name| Export::Local {
                            name: name.to_owned(),
                            local: name.to_owned(),
                        }),
                );
            }
            _ => return Err(self.error("expected a declaration after export")),
        }
        body.push(statement);
        Ok(None)
    }

    fn module_default(&mut self) -> Result<Stmt, Error> {
        let start = self.current().offset;
        let function_kind = if self.eat("function") {
            Some(self.ordinary_function_kind())
        } else if self.async_function_start() {
            self.bump();
            self.bump();
            Some(if self.eat("*") {
                FunctionKind::AsyncGenerator
            } else {
                FunctionKind::Async
            })
        } else {
            None
        };
        if let Some(kind) = function_kind {
            let mut function = self.function(false, kind, start)?;
            Arc::make_mut(&mut function)
                .name
                .get_or_insert_with(|| "default".into());
            return Ok(Stmt::Function(function));
        }
        let (name, kind, value) = if self.word("class") {
            let start = self.current().offset;
            self.bump();
            let class = self.class(false, start)?;
            (
                class.name.clone().unwrap_or_else(|| "default".into()),
                BindingKind::Let,
                Expr::Class(Box::new(class)),
            )
        } else {
            let value = self.expression(2)?;
            self.semicolon()?;
            ("default".into(), BindingKind::Const, value)
        };
        Ok(Stmt::Bindings(
            kind,
            vec![Declarator {
                pattern: ParameterPattern::Name(name),
                init: Some(value),
            }],
        ))
    }
}
