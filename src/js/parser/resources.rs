// Lower declarations to existing lexical bindings and try/finally. The
// internal names cannot be written as identifiers in JavaScript source.
use super::*;

#[derive(Default)]
pub(super) struct Resources(Vec<(usize, bool)>);

fn call(offset: usize, args: Vec<Expr>) -> Expr {
    Expr::Call(
        Box::new(Expr::Name("\0resource".into())),
        args,
        CallSite {
            offset,
            strict: true,
        },
    )
}

impl Resources {
    pub(super) fn finish(self, mut body: Vec<Stmt>) -> Vec<Stmt> {
        for (offset, asynchronous) in self.0.into_iter().rev() {
            let stack = format!("\0stack{offset}");
            let error = format!("\0error{offset}");
            let dispose = call(offset, vec![Expr::Name(stack.clone())]);
            let dispose = if asynchronous {
                Expr::Suspend(Suspension::Await, Box::new(dispose))
            } else {
                dispose
            };
            let save = call(
                offset,
                vec![
                    Expr::Name(stack.clone()),
                    Expr::Name(error.clone()),
                    Expr::Boolean(true),
                ],
            );
            body = vec![
                Stmt::Bindings(
                    BindingKind::Const,
                    vec![Declarator {
                        pattern: ParameterPattern::Name(stack),
                        init: Some(call(offset, vec![Expr::Boolean(asynchronous)])),
                    }],
                ),
                Stmt::Try {
                    body: body.into(),
                    catch: Some((
                        Some(Box::new(ParameterPattern::Name(error))),
                        vec![Stmt::Expression(save)].into(),
                    )),
                    finally: Some(vec![Stmt::Expression(dispose)].into()),
                },
            ];
        }
        body
    }
}

impl Parser<'_> {
    pub(super) fn resource_statement(
        &mut self,
        context: Context,
        resources: &mut Resources,
    ) -> Result<Stmt, Error> {
        let asynchronous = self.word("await")
            && self.look(1).is_some_and(|t| {
                !t.newline && matches!(&t.kind, Kind::Word{value,escaped:false} if value=="using")
            });
        if !(asynchronous || self.word("using"))
            || !self
                .look(1 + usize::from(asynchronous))
                .is_some_and(|t| !t.newline && matches!(&t.kind, Kind::Word { .. }))
        {
            return self.statement(context);
        }
        let offset = self.current().offset;
        if asynchronous {
            if !matches!(
                self.function_kind,
                FunctionKind::Async | FunctionKind::AsyncGenerator
            ) {
                return Err(self.error("await using requires an async context"));
            }
            self.expect("await")?;
        }
        self.expect("using")?;
        let mut bindings = self.declarators(BindingKind::Const, true)?;
        self.semicolon()?;
        if resources.0.len() >= 64 {
            return Err(self.error("too many resource scopes"));
        }
        resources.0.push((offset, asynchronous));
        for binding in &mut bindings {
            if !matches!(&binding.pattern,ParameterPattern::Name(name) if name!="let") {
                return Err(self.error("using requires a binding identifier"));
            }
            binding.init = Some(call(
                offset,
                vec![
                    Expr::Name(format!("\0stack{offset}")),
                    binding.init.take().unwrap(),
                ],
            ));
        }
        Ok(Stmt::Bindings(BindingKind::Const, bindings))
    }
}
