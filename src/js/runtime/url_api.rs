use url::{Url, form_urlencoded, quirks};

use super::{
    Error, ErrorKind, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    properties::Attributes,
};

#[derive(Clone, Copy, Debug)]
pub(super) enum Interface {
    Url,
    Params,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Field {
    Href,
    Origin,
    Protocol,
    Username,
    Password,
    Host,
    Hostname,
    Port,
    Pathname,
    Search,
    Hash,
    SearchParams,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Iteration {
    Entries,
    Keys,
    Values,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Constructor(Interface),
    Get(Field),
    Set(Field),
    CanParse,
    Parse,
    UrlString,
    ParamsString,
    Size,
    Append,
    Delete,
    GetParam,
    GetAll,
    Has,
    SetParam,
    Sort,
    ForEach,
    Iterate(Iteration),
    Next,
}

#[derive(Debug)]
pub(super) struct WebUrl {
    value: Url,
    params: ObjectId,
}

type Pairs = Vec<(String, String)>;

#[derive(Debug)]
pub(super) struct SearchParams {
    pairs: Pairs,
    owner: Option<ObjectId>,
}

#[derive(Debug)]
pub(super) struct ParamsIterator {
    params: ObjectId,
    kind: Iteration,
    next: usize,
}

impl WebUrl {
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        mark.object(self.params);
    }
}

impl SearchParams {
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        if let Some(owner) = self.owner {
            mark.object(owner);
        }
    }
}

impl ParamsIterator {
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        mark.object(self.params);
    }
}

impl Realm {
    pub(super) fn install_url_api(&mut self) {
        let prototypes = std::array::from_fn(|_| self.builtin(ObjectKind::Ordinary));
        self.intrinsics.url_prototypes = Some(prototypes);
        let [url, params, iterator] = prototypes;
        self.objects[iterator.0].prototype = self.intrinsics.iterator_prototype;
        for (name, interface, prototype, length) in [
            ("URL", Interface::Url, url, 1),
            ("URLSearchParams", Interface::Params, params, 0),
        ] {
            let constructor = self.url_function(name, length, Method::Constructor(interface));
            self.link_constructor(constructor, prototype);
            let global = &mut self.objects[0];
            global
                .properties
                .insert(name.into(), Value::Object(constructor));
            global
                .descriptors
                .insert(name.into(), Attributes::data(true, false, true));
            if matches!(interface, Interface::Url) {
                self.install_url_method(constructor, "canParse", 1, Method::CanParse);
                self.install_url_method(constructor, "parse", 1, Method::Parse);
            }
        }
        for (name, field) in [
            ("href", Field::Href),
            ("origin", Field::Origin),
            ("protocol", Field::Protocol),
            ("username", Field::Username),
            ("password", Field::Password),
            ("host", Field::Host),
            ("hostname", Field::Hostname),
            ("port", Field::Port),
            ("pathname", Field::Pathname),
            ("search", Field::Search),
            ("hash", Field::Hash),
            ("searchParams", Field::SearchParams),
        ] {
            let get = self.url_function(&format!("get {name}"), 0, Method::Get(field));
            let set = if matches!(field, Field::Origin | Field::SearchParams) {
                Value::Undefined
            } else {
                Value::Object(self.url_function(&format!("set {name}"), 1, Method::Set(field)))
            };
            let object = &mut self.objects[url.0];
            object.properties.insert(name.into(), Value::Undefined);
            object
                .descriptors
                .insert(name.into(), Attributes::accessor(Value::Object(get), set));
        }
        let size = self.url_function("get size", 0, Method::Size);
        let object = &mut self.objects[params.0];
        object.properties.insert("size".into(), Value::Undefined);
        object
            .descriptors
            .insert("size".into(), Attributes::getter(Value::Object(size)));
        for (prototype, name, length, method) in [
            (url, "toString", 0, Method::UrlString),
            (url, "toJSON", 0, Method::UrlString),
            (params, "toString", 0, Method::ParamsString),
            (params, "append", 2, Method::Append),
            (params, "delete", 1, Method::Delete),
            (params, "get", 1, Method::GetParam),
            (params, "getAll", 1, Method::GetAll),
            (params, "has", 1, Method::Has),
            (params, "set", 2, Method::SetParam),
            (params, "sort", 0, Method::Sort),
            (params, "forEach", 1, Method::ForEach),
            (params, "entries", 0, Method::Iterate(Iteration::Entries)),
            (params, "keys", 0, Method::Iterate(Iteration::Keys)),
            (params, "values", 0, Method::Iterate(Iteration::Values)),
            (iterator, "next", 0, Method::Next),
        ] {
            self.install_url_method(prototype, name, length, method);
        }
        if let Some(Value::Object(entries)) = self.own_property(params, &"entries".into()) {
            self.install_iterator_alias(params, entries);
        }
    }

    fn url_function(&mut self, name: &str, length: u16, method: Method) -> ObjectId {
        let id = self.builtin(ObjectKind::Native(Native::Url(method)));
        let object = &mut self.objects[id.0];
        object.properties.insert("name".into(), string(name));
        object
            .properties
            .insert("length".into(), Value::Number(f64::from(length)));
        for key in ["name", "length"] {
            object
                .descriptors
                .insert(key.into(), Attributes::data(false, false, true));
        }
        id
    }

    fn install_url_method(&mut self, prototype: ObjectId, name: &str, length: u16, method: Method) {
        let function = self.url_function(name, length, method);
        let object = &mut self.objects[prototype.0];
        object
            .properties
            .insert(name.into(), Value::Object(function));
        object
            .descriptors
            .insert(name.into(), Attributes::data(true, true, true));
    }

    pub(super) fn construct_url(
        &mut self,
        interface: Interface,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        match interface {
            Interface::Url => {
                let value = self
                    .parse_url(args)?
                    .ok_or_else(|| Error::new(ErrorKind::Type, "invalid URL"))?;
                self.new_url(value)
            }
            Interface::Params => {
                let first = args.into_iter().next().unwrap_or(Value::Undefined);
                let pairs = self.parse_params(first)?;
                self.new_params(pairs).map(Value::Object)
            }
        }
    }

    fn parse_url(&mut self, args: Vec<Value>) -> RuntimeResult<Option<Url>> {
        require(&args, 1)?;
        let mut args = args.into_iter();
        let href = self.url_string(args.next().unwrap())?;
        let base = args
            .next()
            .filter(|value| !matches!(value, Value::Undefined));
        let url = if let Some(base) = base {
            let base = self.url_string(base)?;
            Url::parse(&base).and_then(|base| base.join(&href))
        } else {
            Url::parse(&href)
        };
        Ok(url.ok().map(normalize_opaque_path))
    }

    fn parse_params(&mut self, value: Value) -> RuntimeResult<Pairs> {
        match value {
            Value::Undefined => Ok(Vec::new()),
            Value::Object(id) => {
                let iterator = self.read_property(
                    &value,
                    &self.symbol_key(super::symbols::WellKnown::Iterator),
                )?;
                if !iterator.nullish() {
                    let mut pairs = Vec::new();
                    let mut source = self.iterate_with_method(value, iterator)?;
                    while let Some(pair) = source.next(self)? {
                        if !matches!(pair, Value::Object(_)) {
                            return Err(
                                Error::new(ErrorKind::Type, "expected a name-value pair").into()
                            );
                        }
                        let mut pair = self.iterate(pair)?;
                        let name = pair.next(self)?;
                        let value = pair.next(self)?;
                        let extra = pair.next(self)?;
                        let (Some(name), Some(value), None) = (name, value, extra) else {
                            return Err(
                                Error::new(ErrorKind::Type, "expected a name-value pair").into()
                            );
                        };
                        pairs.push((self.url_string(name)?, self.url_string(value)?));
                    }
                    Ok(pairs)
                } else {
                    let mut pairs = crate::hash::IndexMap::default();
                    for key in self.enumerable_own_keys(id) {
                        self.charge(1)?;
                        let item = self.read_property(&Value::Object(id), &key.clone().into())?;
                        pairs.insert(key.to_string_lossy(), self.url_string(item)?);
                    }
                    Ok(pairs.into_iter().collect())
                }
            }
            primitive => {
                let text = self.url_string(primitive)?;
                Ok(parse_pairs(text.strip_prefix('?').unwrap_or(&text)))
            }
        }
    }

    fn new_url(&mut self, value: Url) -> RuntimeResult<Value> {
        let params = self.new_params(parse_pairs(value.query().unwrap_or_default()))?;
        let id = self.object(ObjectKind::WebUrl(Box::new(WebUrl { value, params })))?;
        self.objects[id.0].prototype = Some(self.intrinsics.url_prototypes.unwrap()[0]);
        self.params_mut(params).owner = Some(id);
        Ok(Value::Object(id))
    }

    fn new_params(&mut self, pairs: Pairs) -> RuntimeResult<ObjectId> {
        let id = self.object(ObjectKind::SearchParams(Box::new(SearchParams {
            pairs,
            owner: None,
        })))?;
        self.objects[id.0].prototype = Some(self.intrinsics.url_prototypes.unwrap()[1]);
        Ok(id)
    }

    pub(super) fn new_params_iterator(
        &mut self,
        params: ObjectId,
        kind: Iteration,
    ) -> RuntimeResult<ObjectId> {
        let id = self.object(ObjectKind::ParamsIterator(ParamsIterator {
            params,
            kind,
            next: 0,
        }))?;
        self.objects[id.0].prototype = Some(self.intrinsics.url_prototypes.unwrap()[2]);
        Ok(id)
    }

    pub(super) fn params_iterator_next(&mut self, id: ObjectId) -> RuntimeResult<Option<Value>> {
        let ObjectKind::ParamsIterator(ParamsIterator { params, kind, next }) =
            self.objects[id.0].kind
        else {
            return Err(Error::new(
                ErrorKind::Type,
                "incompatible URLSearchParams iterator receiver",
            )
            .into());
        };
        let Some((key, value)) = self.params(params).pairs.get(next) else {
            return Ok(None);
        };
        let value = match kind {
            Iteration::Keys => string(key),
            Iteration::Values => string(value),
            Iteration::Entries => {
                let pair = [string(key), string(value)];
                self.array_values(pair.into_iter())?
            }
        };
        if let ObjectKind::ParamsIterator(iterator) = &mut self.objects[id.0].kind {
            iterator.next += 1;
        }
        Ok(Some(value))
    }

    pub(super) fn url_native(
        &mut self,
        method: Method,
        receiver: Value,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        match method {
            Method::Constructor(_) => Err(Error::new(
                ErrorKind::Type,
                "URL interfaces must be constructed with new",
            )
            .into()),
            Method::CanParse => Ok(Value::Boolean(self.parse_url(args)?.is_some())),
            Method::Parse => match self.parse_url(args)? {
                Some(value) => self.new_url(value),
                None => Ok(Value::Null),
            },
            Method::Get(_) | Method::Set(_) | Method::UrlString => {
                self.url_fields(method, receiver, args)
            }
            Method::Next => {
                let Value::Object(id) = receiver else {
                    return Err(brand_error());
                };
                let next = self.params_iterator_next(id)?;
                let result = self.object(ObjectKind::Ordinary)?;
                self.set_property(result, "done".into(), Value::Boolean(next.is_none()))?;
                self.set_property(result, "value".into(), next.unwrap_or(Value::Undefined))?;
                Ok(Value::Object(result))
            }
            _ => self.params_method(method, receiver, args),
        }
    }

    fn url_fields(
        &mut self,
        method: Method,
        receiver: Value,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let Value::Object(id) = receiver else {
            return Err(brand_error());
        };
        let ObjectKind::WebUrl(url) = &self.objects[id.0].kind else {
            return Err(brand_error());
        };
        let value = &url.value;
        match method {
            Method::UrlString => Ok(string(value.as_str())),
            Method::Get(field) => Ok(match field {
                Field::Href => string(quirks::href(value)),
                Field::Origin => string(&quirks::origin(value)),
                Field::Protocol => string(quirks::protocol(value)),
                Field::Username => string(quirks::username(value)),
                Field::Password => string(quirks::password(value)),
                Field::Host => string(quirks::host(value)),
                Field::Hostname => string(quirks::hostname(value)),
                Field::Port => string(quirks::port(value)),
                Field::Pathname => string(quirks::pathname(value)),
                Field::Search => string(quirks::search(value)),
                Field::Hash => string(quirks::hash(value)),
                Field::SearchParams => Value::Object(url.params),
            }),
            Method::Set(field) => {
                require(&args, 1)?;
                let new = self.url_string(args.into_iter().next().unwrap())?;
                let ObjectKind::WebUrl(url) = &mut self.objects[id.0].kind else {
                    unreachable!()
                };
                let value = &mut url.value;
                match field {
                    Field::Href => {
                        let parsed = Url::parse(&new)
                            .map_err(|_| Error::new(ErrorKind::Type, "invalid URL"))?;
                        *value = normalize_opaque_path(parsed);
                    }
                    Field::Search => quirks::set_search(value, &new),
                    Field::Pathname => quirks::set_pathname(value, &new),
                    Field::Hash => quirks::set_hash(value, &new),
                    field => {
                        let _ = match field {
                            Field::Protocol => quirks::set_protocol(value, &new),
                            Field::Username => quirks::set_username(value, &new),
                            Field::Password => quirks::set_password(value, &new),
                            Field::Host => quirks::set_host(value, &new),
                            Field::Hostname => quirks::set_hostname(value, &new),
                            Field::Port => quirks::set_port(value, &new),
                            _ => unreachable!(),
                        };
                    }
                }
                if matches!(field, Field::Href | Field::Search) {
                    let pairs = parse_pairs(value.query().unwrap_or_default());
                    let params = url.params;
                    self.params_mut(params).pairs = pairs;
                }
                Ok(Value::Undefined)
            }
            _ => unreachable!(),
        }
    }

    fn params_method(
        &mut self,
        method: Method,
        receiver: Value,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let Value::Object(id) = receiver else {
            return Err(brand_error());
        };
        if !matches!(self.objects[id.0].kind, ObjectKind::SearchParams(_)) {
            return Err(brand_error());
        }
        match method {
            Method::ParamsString => {
                let text = self.params_serialized(id)?;
                return Ok(string(&text));
            }
            Method::Size => return Ok(Value::Number(self.params(id).pairs.len() as f64)),
            Method::Iterate(kind) => return self.new_params_iterator(id, kind).map(Value::Object),
            Method::ForEach => return self.params_for_each(id, args),
            Method::Sort => {
                let len = self.params(id).pairs.len();
                self.charge(len.saturating_mul((usize::BITS - len.leading_zeros()) as usize))?;
                self.charge(1 + self.params_bytes(id) / 8)?;
                self.params_mut(id)
                    .pairs
                    .sort_by(|(a, _), (b, _)| a.encode_utf16().cmp(b.encode_utf16()));
                self.sync_params(id);
                return Ok(Value::Undefined);
            }
            _ => {}
        }
        require(
            &args,
            if matches!(method, Method::Append | Method::SetParam) {
                2
            } else {
                1
            },
        )?;
        let mut args = args.into_iter();
        let name = self.url_string(args.next().unwrap())?;
        let value = match method {
            Method::Append | Method::SetParam => Some(self.url_string(args.next().unwrap())?),
            Method::Delete | Method::Has => args
                .next()
                .filter(|value| !matches!(value, Value::Undefined))
                .map(|value| self.url_string(value))
                .transpose()?,
            _ => None,
        };
        self.charge(self.params(id).pairs.len())?;
        if matches!(method, Method::Append | Method::Delete | Method::SetParam)
            && self.params(id).owner.is_some()
        {
            let extra = name
                .len()
                .saturating_add(value.as_ref().map_or(0, String::len));
            self.charge(1 + self.params_bytes(id).saturating_add(extra) / 8)?;
        }
        let pairs = &mut self.params_mut(id).pairs;
        match method {
            Method::GetParam => {
                return Ok(pairs
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map_or(Value::Null, |(_, value)| string(value)));
            }
            Method::GetAll => {
                let values: Vec<_> = pairs
                    .iter()
                    .filter(|(key, _)| *key == name)
                    .map(|(_, value)| string(value))
                    .collect();
                return self.array_values(values.into_iter());
            }
            Method::Has => {
                return Ok(Value::Boolean(pairs.iter().any(|(key, item)| {
                    *key == name && value.as_ref().is_none_or(|value| value == item)
                })));
            }
            Method::Delete => pairs.retain(|(key, item)| {
                *key != name || value.as_ref().is_some_and(|value| value != item)
            }),
            Method::Append => pairs.push((name, value.unwrap())),
            Method::SetParam => {
                let mut value = value;
                pairs.retain_mut(|(key, item)| {
                    if *key != name {
                        return true;
                    }
                    if let Some(value) = value.take() {
                        *item = value;
                        true
                    } else {
                        false
                    }
                });
                if let Some(value) = value {
                    pairs.push((name, value));
                }
            }
            _ => unreachable!(),
        }
        self.sync_params(id);
        Ok(Value::Undefined)
    }

    fn params_for_each(&mut self, id: ObjectId, args: Vec<Value>) -> RuntimeResult<Value> {
        let mut args = args.into_iter();
        let callback = args.next().unwrap_or(Value::Undefined);
        if !self.callable(&callback) {
            return Err(Error::new(ErrorKind::Type, "expected a callback").into());
        }
        let this = args.next().unwrap_or(Value::Undefined);
        let mut index = 0;
        while let Some((name, value)) = self.params(id).pairs.get(index) {
            let arguments = vec![string(value), string(name), Value::Object(id)];
            self.call(callback.clone(), this.clone(), arguments)?;
            index += 1;
        }
        Ok(Value::Undefined)
    }

    fn params(&self, id: ObjectId) -> &SearchParams {
        let ObjectKind::SearchParams(params) = &self.objects[id.0].kind else {
            unreachable!()
        };
        params
    }

    fn params_mut(&mut self, id: ObjectId) -> &mut SearchParams {
        let ObjectKind::SearchParams(params) = &mut self.objects[id.0].kind else {
            unreachable!()
        };
        params
    }

    fn params_bytes(&self, id: ObjectId) -> usize {
        self.params(id)
            .pairs
            .iter()
            .map(|(key, value)| key.len().saturating_add(value.len()).saturating_add(2))
            .fold(0usize, usize::saturating_add)
    }

    pub(super) fn params_serialized(&mut self, id: ObjectId) -> RuntimeResult<String> {
        self.charge(1 + self.params_bytes(id) / 8)?;
        Ok(serialize(&self.params(id).pairs))
    }

    fn sync_params(&mut self, id: ObjectId) {
        let params = self.params(id);
        if let Some(owner) = params.owner {
            let query = serialize(&params.pairs);
            let ObjectKind::WebUrl(url) = &mut self.objects[owner.0].kind else {
                unreachable!()
            };
            url.value.set_query((!query.is_empty()).then_some(&query));
        }
    }

    fn url_string(&mut self, value: Value) -> RuntimeResult<String> {
        let value = self.as_string(value)?.to_string_lossy();
        self.charge(1 + value.len() / 8)?;
        Ok(value)
    }
}

fn require(args: &[Value], count: usize) -> RuntimeResult<()> {
    if args.len() < count {
        Err(Error::new(ErrorKind::Type, "missing required URL argument").into())
    } else {
        Ok(())
    }
}

fn brand_error() -> super::Fault {
    Error::new(ErrorKind::Type, "incompatible URL receiver").into()
}

fn string(text: &str) -> Value {
    Value::String(text.into())
}

fn parse_pairs(text: &str) -> Pairs {
    form_urlencoded::parse(text.as_bytes())
        .into_owned()
        .collect()
}

fn serialize(pairs: &[(String, String)]) -> String {
    let mut serializer = form_urlencoded::Serializer::new(String::new());
    serializer.extend_pairs(
        pairs
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str())),
    );
    serializer.finish()
}

// In an opaque path only the final space immediately before a query
// or fragment is escaped. Preserve it when URLSearchParams clears the query.
fn normalize_opaque_path(url: Url) -> Url {
    if url.cannot_be_a_base()
        && url.path().ends_with(' ')
        && (url.query().is_some() || url.fragment().is_some())
    {
        let end = url[..url::Position::AfterPath].len();
        let mut text = url.as_str().to_owned();
        text.replace_range(end - 1..end, "%20");
        return Url::parse(&text).unwrap_or(url);
    }
    url
}
