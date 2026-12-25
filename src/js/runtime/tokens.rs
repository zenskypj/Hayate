use crate::hash::IndexSet;

use super::{
    Error, ErrorKind, Fault, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    properties::Attributes, to_u32,
};
use crate::html::NodeId;

pub(super) type TokenSource = (NodeId, &'static str);

pub(super) fn reflected(node: &crate::html::Node, property: &str) -> Option<&'static str> {
    use crate::html::Namespace::*;
    Some(match (node.namespace()?, node.name()?, property) {
        (Html, "a" | "area" | "link", "relList") | (Svg | MathMl, "a", "relList") => "rel",
        (Html, "link", "sizes") => "sizes",
        (Html, "output", "htmlFor") => "for",
        (Html, "iframe", "sandbox") => "sandbox",
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Constructor,
    GetClass,
    SetClass,
    GetPart,
    SetPart,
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
}
impl Realm {
    pub(super) fn install_tokens(&mut self, element: ObjectId) -> ObjectId {
        let prototype = self.builtin(ObjectKind::Ordinary);
        let tag = self.symbol_key(super::symbols::WellKnown::ToStringTag);
        self.objects[prototype.0]
            .properties
            .insert(tag.clone(), Value::String("DOMTokenList".into()));
        self.objects[prototype.0]
            .descriptors
            .insert(tag, Attributes::data(false, false, true));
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
            (element, "part", Method::GetPart, Some(Method::SetPart)),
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
        for (name, len, method) in [
            ("item", 1, Method::Item),
            ("contains", 1, Method::Contains),
            ("add", 0, Method::Add),
            ("remove", 0, Method::Remove),
            ("toggle", 1, Method::Toggle),
            ("replace", 2, Method::Replace),
            ("supports", 1, Method::Supports),
        ] {
            let function = self.token_function(name, len, method);
            self.install_builtin_method(prototype, name, function);
            self.objects[prototype.0]
                .descriptors
                .insert(name.into(), Attributes::data(true, true, true));
        }
        let array = self.intrinsics.array_prototype.unwrap();
        for name in ["keys", "values", "entries", "forEach"] {
            let Some(Value::Object(function)) = self.own_property(array, &name.into()) else {
                unreachable!()
            };
            self.install_builtin_method(prototype, name, function);
            if name == "values" {
                self.install_iterator_alias(prototype, function);
            }
        }
        prototype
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

    pub(super) fn token_attribute(&self, node: TokenSource) -> &str {
        self.dom
            .as_ref()
            .unwrap()
            .document
            .node(node.0)
            .attribute(node.1)
            .unwrap_or_default()
    }

    pub(super) fn token_at(&self, node: TokenSource, index: usize) -> Option<Value> {
        let raw = self.token_attribute(node);
        if index >= raw.len() {
            return None;
        }
        let parts = ordered(raw);
        parts.get_index(index).map(|text| string(text))
    }

    pub(super) fn token_count(&self, node: TokenSource) -> usize {
        ordered(self.token_attribute(node)).len()
    }

    pub(super) fn token_list(&mut self, node: TokenSource) -> RuntimeResult<Value> {
        if let Some(&id) = self.dom.as_ref().unwrap().token_lists.get(&node) {
            return Ok(Value::Object(id));
        }
        let id = self.object(ObjectKind::DomTokenList(node))?;
        let dom = self.dom.as_mut().unwrap();
        self.objects[id.0].prototype = Some(dom.token_prototype);
        dom.token_lists.insert(node, id);
        Ok(Value::Object(id))
    }

    fn update_tokens(&mut self, node: TokenSource, value: String) -> RuntimeResult<Value> {
        self.allocate()?;
        self.dom
            .as_mut()
            .unwrap()
            .document
            .set_attribute(node.0, node.1.into(), Some(value));
        Ok(Value::Undefined)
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
        if matches!(
            method,
            Method::GetClass | Method::SetClass | Method::GetPart | Method::SetPart
        ) {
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
            let name = if matches!(method, Method::GetPart | Method::SetPart) {
                "part"
            } else {
                "class"
            };
            if matches!(method, Method::GetClass | Method::GetPart) {
                return self.token_list((node, name));
            }
            let text = self.token_text(first(args)?)?;
            return self.update_tokens((node, name), text);
        }
        let ObjectKind::DomTokenList(node) = self.objects[id.0].kind else {
            return Err(type_error("expected a DOMTokenList"));
        };
        match method {
            Method::Length => {
                self.charge(1 + self.token_attribute(node).len() / 8)?;
                Ok(Value::Number(self.token_count(node) as f64))
            }
            Method::Value => {
                self.charge(1 + self.token_attribute(node).len() / 8)?;
                Ok(string(self.token_attribute(node)))
            }
            Method::SetValue => {
                let value = self.token_text(first(args)?)?;
                self.update_tokens(node, value)
            }
            Method::Item => {
                let index = to_u32(self.as_number(first(args)?)?) as usize;
                self.charge(1 + self.token_attribute(node).len() / 8)?;
                Ok(self.token_at(node, index).unwrap_or(Value::Null))
            }
            Method::Contains => {
                let text = self.token_text(first(args)?)?;
                self.charge(1 + self.token_attribute(node).len() / 8)?;
                Ok(Value::Boolean(
                    split(self.token_attribute(node)).any(|token| token == text),
                ))
            }
            Method::Supports => {
                let value = self.token_text(first(args)?)?.to_ascii_lowercase();
                let supported = match node.1 {
                    "rel" => {
                        matches!(value.as_str(), "noopener" | "noreferrer" | "opener")
                            || self.dom.as_ref().unwrap().document.node(node.0).name()
                                == Some("link")
                                && matches!(
                                    value.as_str(),
                                    "stylesheet" | "preload" | "modulepreload" | "icon"
                                )
                    }
                    "sandbox" => matches!(
                        value.as_str(),
                        "allow-forms"
                            | "allow-modals"
                            | "allow-pointer-lock"
                            | "allow-popups"
                            | "allow-same-origin"
                            | "allow-scripts"
                            | "allow-top-navigation"
                            | "allow-downloads"
                            | "allow-popups-to-escape-sandbox"
                            | "allow-top-navigation-by-user-activation"
                    ),
                    _ => {
                        return Err(type_error(
                            "This attribute has no predefined supported tokens",
                        ));
                    }
                };
                Ok(Value::Boolean(supported))
            }
            Method::Add | Method::Remove | Method::Toggle | Method::Replace => {
                self.change_tokens(node, method, args)
            }
            _ => unreachable!(),
        }
    }

    fn change_tokens(
        &mut self,
        node: TokenSource,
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
        self.charge(1 + self.token_attribute(node).len() / 8)?;
        let mut set = ordered(self.token_attribute(node));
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
                .node(node.0)
                .attribute(node.1)
                .is_some()
        {
            let value = set.into_iter().collect::<Vec<_>>().join(" ");
            self.update_tokens(node, value)?;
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
