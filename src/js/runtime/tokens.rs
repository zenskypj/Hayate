use indexmap::IndexSet;

use super::{
    Error, ErrorKind, Fault, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    properties::Attributes, to_u32,
};
use crate::html::NodeId;

#[derive(Clone, Copy, Debug)]
pub(super) enum Iteration {
    Keys,
    Values,
    Entries,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Constructor,
    GetClass,
    SetClass,
    Length,
    Value,
    SetValue,
    Item,
    Contains,
    Add,
    Remove,
    Toggle,
    Replace,
    Supports,
    ForEach,
    Iterate(Iteration),
    Next,
}

#[derive(Debug)]
pub(super) struct TokenIterator {
    list: ObjectId,
    index: usize,
    kind: Iteration,
}

impl TokenIterator {
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        mark.object(self.list);
    }
}

impl Realm {
    pub(super) fn install_tokens(&mut self, element: ObjectId) -> [ObjectId; 2] {
        let prototype = self.builtin(ObjectKind::Ordinary);
        let tag = self.symbol_key(super::symbols::WellKnown::ToStringTag);
        self.objects[prototype.0]
            .properties
            .insert(tag.clone(), Value::String("DOMTokenList".into()));
        self.objects[prototype.0]
            .descriptors
            .insert(tag, Attributes::data(false, false, true));
        let iterator = self.builtin(ObjectKind::Ordinary);
        self.objects[iterator.0].prototype = self.intrinsics.iterator_prototype;
        for (name, proto) in [("DOMTokenList", prototype), ("Element", element)] {
            let constructor = self.token_function(name, 0, Method::Constructor);
            self.link_constructor(constructor, proto);
            self.install_builtin_method(ObjectId::GLOBAL, name, constructor);
        }
        for (owner, name, method, setter) in [
            (
                element,
                "classList",
                Method::GetClass,
                Some(Method::SetClass),
            ),
            (prototype, "length", Method::Length, None),
            (prototype, "value", Method::Value, Some(Method::SetValue)),
        ] {
            let get = self.token_function(&format!("get {name}"), 0, method);
            let set = setter.map_or(Value::Undefined, |method| {
                Value::Object(self.token_function(&format!("set {name}"), 1, method))
            });
            let object = &mut self.objects[owner.0];
            object.properties.insert(name.into(), Value::Undefined);
            object
                .descriptors
                .insert(name.into(), Attributes::accessor(Value::Object(get), set));
        }
        let stringify = self.token_function("toString", 0, Method::Value);
        self.install_builtin_method(prototype, "toString", stringify);
        for (owner, name, len, method) in [
            (prototype, "item", 1, Method::Item),
            (prototype, "contains", 1, Method::Contains),
            (prototype, "add", 0, Method::Add),
            (prototype, "remove", 0, Method::Remove),
            (prototype, "toggle", 1, Method::Toggle),
            (prototype, "replace", 2, Method::Replace),
            (prototype, "supports", 1, Method::Supports),
            (prototype, "forEach", 1, Method::ForEach),
            (prototype, "keys", 0, Method::Iterate(Iteration::Keys)),
            (prototype, "values", 0, Method::Iterate(Iteration::Values)),
            (prototype, "entries", 0, Method::Iterate(Iteration::Entries)),
            (iterator, "next", 0, Method::Next),
        ] {
            let function = self.token_function(name, len, method);
            let object = &mut self.objects[owner.0];
            object
                .properties
                .insert(name.into(), Value::Object(function));
            object.descriptors.insert(
                name.into(),
                Attributes::data(true, owner == prototype, true),
            );
            if owner == prototype && name == "values" {
                self.install_iterator_alias(prototype, function);
            }
        }
        [prototype, iterator]
    }

    fn token_function(&mut self, name: &str, len: u16, method: Method) -> ObjectId {
        let id = self.builtin(ObjectKind::Native(Native::Tokens(method)));
        let object = &mut self.objects[id.0];
        object.properties.insert("name".into(), string(name));
        object
            .properties
            .insert("length".into(), Value::Number(f64::from(len)));
        for property in ["name", "length"] {
            object
                .descriptors
                .insert(property.into(), Attributes::data(false, false, true));
        }
        id
    }

    pub(super) fn class_attribute(&self, node: NodeId) -> &str {
        self.dom
            .as_ref()
            .unwrap()
            .document
            .node(node)
            .attribute("class")
            .unwrap_or_default()
    }

    pub(super) fn token_at(&self, node: NodeId, index: usize) -> Option<Value> {
        let raw = self.class_attribute(node);
        if index >= raw.len() {
            return None;
        }
        let parts = ordered(raw);
        parts.get_index(index).map(|text| string(text))
    }

    pub(super) fn token_count(&self, node: NodeId) -> usize {
        ordered(self.class_attribute(node)).len()
    }

    fn class_list(&mut self, node: NodeId) -> RuntimeResult<Value> {
        if let Some(&id) = self.dom.as_ref().unwrap().class_lists.get(&node) {
            return Ok(Value::Object(id));
        }
        let id = self.object(ObjectKind::DomTokenList(node))?;
        let dom = self.dom.as_mut().unwrap();
        self.objects[id.0].prototype = Some(dom.token_prototypes[0]);
        dom.class_lists.insert(node, id);
        Ok(Value::Object(id))
    }

    fn update_class(&mut self, node: NodeId, value: String) -> RuntimeResult<Value> {
        self.allocate()?;
        self.dom
            .as_mut()
            .unwrap()
            .document
            .set_attribute(node, "class".into(), Some(value));
        Ok(Value::Undefined)
    }

    pub(super) fn new_token_iterator(
        &mut self,
        list: ObjectId,
        kind: Iteration,
    ) -> RuntimeResult<ObjectId> {
        let id = self.object(ObjectKind::TokenIterator(TokenIterator {
            list,
            index: 0,
            kind,
        }))?;
        self.objects[id.0].prototype = Some(self.dom.as_ref().unwrap().token_prototypes[1]);
        Ok(id)
    }

    pub(super) fn token_iterator_next(&mut self, id: ObjectId) -> RuntimeResult<Option<Value>> {
        let ObjectKind::TokenIterator(TokenIterator { list, index, kind }) =
            self.objects[id.0].kind
        else {
            return Err(type_error("incompatible DOMTokenList iterator receiver"));
        };
        let ObjectKind::DomTokenList(node) = self.objects[list.0].kind else {
            unreachable!()
        };
        self.charge(1 + self.class_attribute(node).len() / 8)?;
        let Some(token) = self.token_at(node, index) else {
            return Ok(None);
        };
        let value = match kind {
            Iteration::Keys => Value::Number(index as f64),
            Iteration::Values => token,
            Iteration::Entries => {
                self.array_values([Value::Number(index as f64), token].into_iter())?
            }
        };
        if let ObjectKind::TokenIterator(iterator) = &mut self.objects[id.0].kind {
            iterator.index += 1;
        }
        Ok(Some(value))
    }

    pub(super) fn token_native(
        &mut self,
        method: Method,
        receiver: Value,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        if matches!(method, Method::Constructor) {
            return Err(type_error("illegal DOM constructor"));
        }
        let Value::Object(id) = receiver else {
            return Err(type_error("incompatible DOM receiver"));
        };
        if matches!(method, Method::GetClass | Method::SetClass) {
            let ObjectKind::DomNode(node) = self.objects[id.0].kind else {
                return Err(type_error("expected an element"));
            };
            if self
                .dom
                .as_ref()
                .unwrap()
                .document
                .node(node)
                .name()
                .is_none()
            {
                return Err(type_error("expected an element"));
            }
            if matches!(method, Method::GetClass) {
                return self.class_list(node);
            }
            let text = self.token_text(first(args)?)?;
            return self.update_class(node, text);
        }
        if matches!(method, Method::Next) {
            let value = self.token_iterator_next(id)?;
            let result = self.object(ObjectKind::Ordinary)?;
            self.set_property(result, "done".into(), Value::Boolean(value.is_none()))?;
            self.set_property(result, "value".into(), value.unwrap_or(Value::Undefined))?;
            return Ok(Value::Object(result));
        }
        let ObjectKind::DomTokenList(node) = self.objects[id.0].kind else {
            return Err(type_error("expected a DOMTokenList"));
        };
        match method {
            Method::Length => {
                self.charge(1 + self.class_attribute(node).len() / 8)?;
                Ok(Value::Number(self.token_count(node) as f64))
            }
            Method::Value => {
                self.charge(1 + self.class_attribute(node).len() / 8)?;
                Ok(string(self.class_attribute(node)))
            }
            Method::SetValue => {
                let value = self.token_text(first(args)?)?;
                self.update_class(node, value)
            }
            Method::Item => {
                let index = to_u32(self.as_number(first(args)?)?) as usize;
                self.charge(1 + self.class_attribute(node).len() / 8)?;
                Ok(self.token_at(node, index).unwrap_or(Value::Null))
            }
            Method::Contains => {
                let text = self.token_text(first(args)?)?;
                self.charge(1 + self.class_attribute(node).len() / 8)?;
                Ok(Value::Boolean(
                    split(self.class_attribute(node)).any(|token| token == text),
                ))
            }
            Method::Supports => {
                self.token_text(first(args)?)?;
                Err(type_error("class has no predefined supported tokens"))
            }
            Method::Iterate(kind) => self.new_token_iterator(id, kind).map(Value::Object),
            Method::ForEach => self.token_for_each(id, node, args),
            Method::Add | Method::Remove | Method::Toggle | Method::Replace => {
                self.change_tokens(node, method, args)
            }
            _ => unreachable!(),
        }
    }

    fn token_for_each(
        &mut self,
        id: ObjectId,
        node: NodeId,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let mut args = args.into_iter();
        let callback = args.next().unwrap_or(Value::Undefined);
        if !self.callable(&callback) {
            return Err(type_error("expected a callback"));
        }
        let this = args.next().unwrap_or(Value::Undefined);
        let mut index = 0;
        loop {
            self.charge(1 + self.class_attribute(node).len() / 8)?;
            let Some(token) = self.token_at(node, index) else {
                break;
            };
            self.call(
                callback.clone(),
                this.clone(),
                vec![token, Value::Number(index as f64), Value::Object(id)],
            )?;
            index += 1;
        }
        Ok(Value::Undefined)
    }

    fn change_tokens(
        &mut self,
        node: NodeId,
        method: Method,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let (names, force) = match method {
            Method::Toggle => {
                let mut args = args.into_iter();
                let token = args.next().ok_or_else(|| type_error("missing token"))?;
                let force = args
                    .next()
                    .filter(|value| !matches!(value, Value::Undefined))
                    .map(|value| value.truthy());
                (vec![self.token_text(token)?], force)
            }
            Method::Replace if args.len() < 2 => {
                return Err(type_error("replace requires two tokens"));
            }
            Method::Replace => (
                args.into_iter()
                    .take(2)
                    .map(|value| self.token_text(value))
                    .collect::<RuntimeResult<Vec<_>>>()?,
                None,
            ),
            _ => (
                args.into_iter()
                    .map(|value| self.token_text(value))
                    .collect::<RuntimeResult<Vec<_>>>()?,
                None,
            ),
        };
        const EMPTY: (&str, &str) = ("SyntaxError", "the token is empty");
        let invalid = if matches!(method, Method::Replace) && names.iter().any(String::is_empty) {
            Some(EMPTY)
        } else {
            names.iter().find_map(|token| {
                if token.is_empty() {
                    Some(EMPTY)
                } else if token.chars().any(space) {
                    Some((
                        "InvalidCharacterError",
                        "the token contains ASCII whitespace",
                    ))
                } else {
                    None
                }
            })
        };
        if let Some((name, message)) = invalid {
            return Err(Fault::Throw(
                self.dom_exception(name.into(), message.into())?,
            ));
        }
        self.charge(1 + self.class_attribute(node).len() / 8)?;
        let mut set = ordered(self.class_attribute(node));
        let result = match method {
            Method::Add => {
                set.extend(names.iter().map(String::as_str));
                Value::Undefined
            }
            Method::Remove => {
                for token in &names {
                    set.shift_remove(token.as_str());
                }
                Value::Undefined
            }
            Method::Toggle => {
                let token = names[0].as_str();
                let present = set.contains(token);
                let add = force.unwrap_or(!present);
                if present == add {
                    return Ok(Value::Boolean(add));
                }
                if add {
                    set.insert(token);
                } else {
                    set.shift_remove(token);
                }
                Value::Boolean(add)
            }
            Method::Replace => {
                let token = names[0].as_str();
                let replacement = names[1].as_str();
                if !set.contains(token) {
                    return Ok(Value::Boolean(false));
                }
                set = set
                    .into_iter()
                    .map(|item| if item == token { replacement } else { item })
                    .collect();
                Value::Boolean(true)
            }
            _ => unreachable!(),
        };
        if !set.is_empty()
            || self
                .dom
                .as_ref()
                .unwrap()
                .document
                .node(node)
                .attribute("class")
                .is_some()
        {
            let value = set.into_iter().collect::<Vec<_>>().join(" ");
            self.update_class(node, value)?;
        }
        Ok(result)
    }

    fn token_text(&mut self, value: Value) -> RuntimeResult<String> {
        let value = self.as_string(value)?.to_string_lossy();
        self.charge(1 + value.len() / 8)?;
        Ok(value)
    }
}

fn first(args: Vec<Value>) -> RuntimeResult<Value> {
    args.into_iter()
        .next()
        .ok_or_else(|| type_error("missing token argument"))
}

fn type_error(message: &str) -> Fault {
    Error::new(ErrorKind::Type, message).into()
}

fn string(value: &str) -> Value {
    Value::String(value.into())
}

fn space(character: char) -> bool {
    matches!(character, ' ' | '\t' | '\n' | '\r' | '\x0c')
}

fn split(text: &str) -> impl Iterator<Item = &str> {
    text.split(space).filter(|token| !token.is_empty())
}

fn ordered(text: &str) -> IndexSet<&str> {
    split(text).collect()
}
