use std::rc::Rc;

use super::{
    BindingKind, Context, Declarator, Error, Expr, FunctionKind, Kind, ParameterPattern, Parser,
    Stmt,
};

pub(in crate::js) struct Module {
    pub body: Rc<[Stmt]>,
    pub imports: Vec<Import>,
    pub exports: Vec<Export>,
    pub requests: Vec<String>,
}

pub(in crate::js) struct Import {
    pub specifier: String,
    pub bindings: Vec<(ImportName, String)>,
}

#[derive(Clone)]
pub(in crate::js) enum ImportName {
    Named(String),
    Namespace,
}

pub(in crate::js) enum Export {
    Local {
        name: String,
        local: String,
    },
    Indirect {
        name: String,
        source: String,
        import: ImportName,
    },
    Star(String),
}

pub(in crate::js) fn parse(source: &str) -> Result<Module, Error> {
    let mut parser = Parser::new(source);
    parser.module_goal = true;
    let mut module = Module {
        body: Rc::from([]),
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
            module.requests.push(request.specifier.clone());
            module.imports.push(request);
        } else if parser.eat("export") {
            let previous = module.exports.len();
            parser.module_export(&mut body, &mut module.exports)?;
            if let Some(Export::Indirect { source, .. } | Export::Star(source)) =
                module.exports.get(previous)
            {
                module.requests.push(source.clone());
            }
        } else {
            body.push(parser.statement(Context::default())?);
        }
    }
    module.body = body.into();
    Ok(module)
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
            Kind::String(text) => text.to_string_lossy(),
            Kind::Word { value, .. } => value,
            _ => return Err(self.error("expected an import or export name")),
        };
        self.bump();
        Ok(name)
    }

    fn module_import(&mut self) -> Result<Import, Error> {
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
                        let name = self.module_name()?;
                        let local = if self.eat("as") {
                            self.identifier()?
                        } else if super::reserved(&name) {
                            return Err(self.error("reserved word in import binding"));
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
        let specifier = self.module_specifier()?;
        self.semicolon()?;
        Ok(Import {
            specifier,
            bindings,
        })
    }

    fn module_export(
        &mut self,
        body: &mut Vec<Stmt>,
        exports: &mut Vec<Export>,
    ) -> Result<(), Error> {
        if self.eat("*") {
            let name = self.eat("as").then(|| self.module_name()).transpose()?;
            self.expect("from")?;
            let source = self.module_specifier()?;
            exports.push(match name {
                Some(name) => Export::Indirect {
                    name,
                    source,
                    import: ImportName::Namespace,
                },
                None => Export::Star(source),
            });
            return self.semicolon();
        }
        if self.eat("{") {
            let mut names = Vec::new();
            while !self.eat("}") {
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
            let source = self
                .eat("from")
                .then(|| self.module_specifier())
                .transpose()?;
            exports.extend(names.into_iter().map(|(local, name)| match &source {
                Some(source) => Export::Indirect {
                    name,
                    source: source.clone(),
                    import: ImportName::Named(local),
                },
                None => Export::Local { name, local },
            }));
            return self.semicolon();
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
            return Ok(());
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
        Ok(())
    }

    fn module_default(&mut self) -> Result<Stmt, Error> {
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
            let mut function = self.function(false, kind)?;
            Rc::make_mut(&mut function)
                .name
                .get_or_insert_with(|| "default".into());
            return Ok(Stmt::Function(function));
        }
        let (name, kind, value) = if self.eat("class") {
            let class = self.class(false)?;
            (
                class.name.clone().unwrap_or_else(|| "default".into()),
                BindingKind::Let,
                Expr::Class(class),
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
