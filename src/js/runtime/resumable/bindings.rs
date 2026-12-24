//! Destructuring declarations can suspend between property reads, and their
//! array iterators must remain open until the last element is initialized.
use super::{
    BindingKind, Error, ErrorKind, Expr, JsIterator, ParameterPattern, PropertyKey, Realm,
    RuntimeResult, ScopeId, Value, expression_suspends,
};
use crate::hash::HashSet;
use crate::js::parser::Parameter;
use std::{sync::Arc, vec::IntoIter};

pub(super) fn suspends(pattern: &ParameterPattern) -> bool {
    let parameter = |item: &Parameter| {
        item.default.as_deref().is_some_and(expression_suspends) || suspends(&item.pattern)
    };
    match pattern {
        ParameterPattern::Name(_) => false,
        ParameterPattern::Object(properties, _) => properties
            .iter()
            .any(|(key, value)| expression_suspends(key) || parameter(value)),
        ParameterPattern::Array(items, rest) => {
            items.iter().flatten().any(parameter) || rest.as_deref().is_some_and(suspends)
        }
    }
}

#[derive(Debug)]
pub(super) struct Binding {
    pub(super) scope: ScopeId,
    kind: BindingKind,
    pending: Vec<Action>,
}

#[derive(Debug)]
enum Action {
    Pattern(ParameterPattern),
    Element(Parameter),
    Object {
        source: Value,
        remaining: IntoIter<(Arc<Expr>, Parameter)>,
        excluded: HashSet<PropertyKey>,
        rest: Option<String>,
    },
    Key(Parameter),
    Array {
        iterator: Option<JsIterator>,
        remaining: IntoIter<Option<Parameter>>,
        rest: Option<Box<ParameterPattern>>,
    },
}

impl Binding {
    pub(super) fn new(scope: ScopeId, kind: BindingKind, pattern: ParameterPattern) -> Self {
        Self {
            scope,
            kind,
            pending: vec![Action::Pattern(pattern)],
        }
    }

    pub(super) fn trace(&self, mark: &mut super::super::gc::Mark) {
        mark.scope(self.scope);
        for action in &self.pending {
            match action {
                Action::Object {
                    source, excluded, ..
                } => {
                    mark.value(source);
                    for key in excluded {
                        mark.property_key(key);
                    }
                }
                Action::Array {
                    iterator: Some(iterator),
                    ..
                } => {
                    mark.object(iterator.object);
                    mark.value(&iterator.next);
                }
                _ => {}
            }
        }
    }

    pub(super) fn close(&mut self, realm: &mut Realm) -> RuntimeResult<()> {
        let mut result = Ok(());
        while let Some(action) = self.pending.pop() {
            if let Action::Array {
                iterator: Some(iterator),
                ..
            } = action
            {
                result = result.and(iterator.close(realm));
            }
        }
        result
    }

    pub(super) fn advance(
        &mut self,
        realm: &mut Realm,
        mut value: Value,
    ) -> RuntimeResult<Option<Arc<Expr>>> {
        let scope = self.scope;
        let target = if self.kind == BindingKind::Var {
            realm.scopes[scope].variable_scope
        } else {
            scope
        };

        while let Some(action) = self.pending.pop() {
            realm.charge(1)?;
            match action {
                Action::Pattern(pattern) => match pattern {
                    ParameterPattern::Name(name) => {
                        realm.initialize_name(target, self.kind, &name, value)?;
                        value = Value::Undefined;
                    }
                    ParameterPattern::Object(properties, rest) => {
                        if value.nullish() {
                            return Err(Error::new(
                                ErrorKind::Type,
                                "cannot destructure null or undefined",
                            )
                            .into());
                        }
                        self.pending.push(Action::Object {
                            source: value,
                            remaining: properties.into_iter(),
                            excluded: HashSet::default(),
                            rest,
                        });
                        value = Value::Undefined;
                    }
                    ParameterPattern::Array(elements, rest) => {
                        let iterator = realm.iterate(value)?;
                        self.pending.push(Action::Array {
                            iterator: Some(iterator),
                            remaining: elements.into_iter(),
                            rest,
                        });
                        value = Value::Undefined;
                    }
                },
                Action::Object {
                    source,
                    mut remaining,
                    excluded,
                    rest,
                } => {
                    if let Some((key, parameter)) = remaining.next() {
                        self.pending.push(Action::Object {
                            source,
                            remaining,
                            excluded,
                            rest,
                        });
                        self.pending.push(Action::Key(parameter));
                        if expression_suspends(&key) {
                            return Ok(Some(key));
                        }
                        value = realm.eval(scope, &key)?;
                    } else if let Some(name) = rest {
                        let result = realm.object(super::ObjectKind::Ordinary)?;
                        realm.copy_data_properties(result, source, &excluded)?;
                        realm.initialize_name(target, self.kind, &name, Value::Object(result))?;
                    }
                }
                Action::Key(parameter) => {
                    let key = realm.to_property_key(value)?;
                    let Some(Action::Object {
                        source,
                        rest,
                        excluded,
                        ..
                    }) = self.pending.last_mut()
                    else {
                        unreachable!()
                    };
                    value = realm.get_member_value(source, &key)?;
                    if rest.is_some() {
                        excluded.insert(key);
                    }
                    self.pending.push(Action::Element(parameter));
                }
                Action::Array {
                    mut iterator,
                    mut remaining,
                    rest,
                } => {
                    if let Some(element) = remaining.next() {
                        let item = match &mut iterator {
                            Some(iter) => iter.next(realm)?,
                            None => None,
                        };
                        if item.is_none() {
                            iterator = None;
                        }
                        self.pending.push(Action::Array {
                            iterator,
                            remaining,
                            rest,
                        });
                        if let Some(parameter) = element {
                            value = item.unwrap_or(Value::Undefined);
                            self.pending.push(Action::Element(parameter));
                        }
                    } else if let Some(pattern) = rest {
                        let mut items = Vec::new();
                        if let Some(mut iter) = iterator {
                            while let Some(item) = iter.next(realm)? {
                                items.push(item);
                            }
                        }
                        value = realm.array_values(items.into_iter())?;
                        self.pending.push(Action::Pattern(*pattern));
                    } else if let Some(iter) = iterator {
                        iter.close(realm)?;
                    }
                }
                Action::Element(parameter) => {
                    if value == Value::Undefined
                        && let Some(expr) = parameter.default
                    {
                        if expression_suspends(&expr) {
                            self.pending.push(Action::Pattern(parameter.pattern));
                            return Ok(Some(expr));
                        }
                        value = realm.binding_initializer(scope, &parameter.pattern, &expr)?;
                    }
                    self.pending.push(Action::Pattern(parameter.pattern));
                }
            }
        }
        Ok(None)
    }
}
