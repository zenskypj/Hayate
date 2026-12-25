mod zip;

use super::{
    Error, ErrorKind, Fault, JsString, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    properties::Attributes, symbols::WellKnown,
};

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    ArrayKeys,
    ArrayValues,
    ArrayEntries,
    String,
    Next,
    RegExpNext,
    Identity,
    PrototypeGet(bool),
    PrototypeSet(bool),
    From,
    WrapNext,
    WrapReturn,
    Zip,
    ZipKeyed,
    Map,
    Filter,
    Take,
    Drop,
    FlatMap,
    ToArray,
    ForEach,
    Some,
    Every,
    Find,
    Reduce,
    Iterator,
    Concat,
    Return,
    Throw,
    Includes,
    Join,
    Chunks,
    Windows,
    Dispose,
}

/// State of a lazy iterator helper (`map`/`filter`/`take`/`drop`/`flatMap`)
/// or of the wrapper produced by `Iterator.from`.
#[derive(Clone, Debug)]
pub(super) enum HelperKind {
    Running,
    Zip,
    Map(Value),
    Filter(Value),
    Take(f64),
    Drop(f64),
    FlatMap(Value),
    Concat,
    Chunks(f64),
    Windows(f64, bool),
    Done,
}

#[derive(Debug)]
pub(super) struct HelperState {
    kind: HelperKind,
    source: Option<(ObjectId, Value)>,
    inner: Option<(ObjectId, Value)>,
    sources: Vec<Value>,
    buffer: Vec<Value>,
    zip: Option<Box<zip::State>>,
    started: bool,
    index: f64,
}

impl HelperState {
    fn new(kind: HelperKind) -> Self {
        Self {
            kind,
            source: None,
            inner: None,
            zip: None,
            started: false,
            sources: Vec::new(),
            buffer: Vec::new(),
            index: 0.0,
        }
    }
}

#[derive(Debug)]
pub(super) enum Cursor {
    WebEntries {
        object: Option<ObjectId>,
        index: usize,
        mode: Method,
    },
    RegexMatches {
        matcher: Option<ObjectId>,
        text: JsString,
        global: bool,
        unicode: bool,
    },
    Array {
        object: Option<ObjectId>,
        index: usize,
        mode: Method,
    },
    String {
        text: JsString,
        offset: usize,
    },
    Helper(Box<HelperState>),
    Wrapper(Iterator),
}

#[derive(Debug)]
pub(super) struct Iterator {
    pub(super) object: ObjectId,
    pub(super) next: Value,
}

impl HelperState {
    fn trace(&self, mark: &mut super::gc::Mark) {
        if let Some(zip) = &self.zip {
            zip.trace(mark);
        }
        match &self.kind {
            HelperKind::Map(callback)
            | HelperKind::Filter(callback)
            | HelperKind::FlatMap(callback) => mark.value(callback),
            _ => {}
        }
        for (object, value) in self.source.iter().chain(self.inner.iter()) {
            mark.object(*object);
            mark.value(value);
        }
        for value in self.sources.iter().chain(self.buffer.iter()) {
            mark.value(value);
        }
    }
}

impl Cursor {
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        match self {
            Self::RegexMatches { matcher, .. } => {
                if let Some(id) = matcher {
                    mark.object(*id);
                }
            }
            Self::WebEntries { object, .. } | Self::Array { object, .. } => {
                if let Some(id) = object {
                    mark.object(*id);
                }
            }
            Self::String { .. } => {}
            Self::Helper(state) => state.trace(mark),
            Self::Wrapper(source) => {
                mark.object(source.object);
                mark.value(&source.next);
            }
        }
    }
}

impl Realm {
    pub(super) fn install_iterators(&mut self, array: ObjectId) {
        let prototype = self.builtin(ObjectKind::Ordinary);
        let identity = self.iterator_builtin("[Symbol.iterator]", Method::Identity);
        self.install_iterator_alias(prototype, identity);
        self.intrinsics.iterator_prototype = Some(prototype);

        let cursor = self.builtin(ObjectKind::Ordinary);
        self.objects[cursor.0].prototype = Some(prototype);
        let next = self.iterator_builtin("next", Method::Next);
        self.install_builtin_method(cursor, "next", next);
        self.intrinsics.cursor_prototype = Some(cursor);

        let regexp = self.builtin(ObjectKind::Ordinary);
        self.objects[regexp.0].prototype = Some(prototype);
        let next = self.iterator_builtin("next", Method::RegExpNext);
        self.install_builtin_method(regexp, "next", next);
        self.symbol_property(
            regexp,
            self.symbol_key(WellKnown::ToStringTag),
            Value::String("RegExp String Iterator".into()),
            Attributes::data(false, false, true),
        );
        self.intrinsics.regexp_cursor_prototype = Some(regexp);

        // Web IDL pair iterators expose an enumerable next method.
        let web = self.builtin(ObjectKind::Ordinary);
        self.objects[web.0].prototype = Some(prototype);
        let next = self.iterator_builtin("next", Method::Next);
        self.install_builtin_method(web, "next", next);
        self.objects[web.0]
            .descriptors
            .insert("next".into(), Attributes::data(true, true, true));
        self.intrinsics.web_cursor_prototype = Some(web);

        for (name, method) in [
            ("keys", Method::ArrayKeys),
            ("values", Method::ArrayValues),
            ("entries", Method::ArrayEntries),
        ] {
            let function = self.iterator_builtin(name, method);
            self.install_builtin_method(array, name, function);
            if matches!(method, Method::ArrayValues) {
                self.install_iterator_alias(array, function);
            }
        }
        let string = self.intrinsics.primitive_prototypes[1].unwrap();
        let function = self.iterator_builtin("[Symbol.iterator]", Method::String);
        self.install_iterator_alias(string, function);

        let constructor = self.function_builtin("Iterator", 0, Native::Iterator(Method::Iterator));
        self.link_constructor(constructor, prototype);
        self.define_global("Iterator", constructor);
        self.intrinsics.iterator_constructor = Some(constructor);
        self.objects[prototype.0]
            .properties
            .shift_remove(&"constructor".into());
        for (key, name, tag) in [
            ("constructor".into(), "constructor", false),
            (
                self.symbol_key(WellKnown::ToStringTag),
                "[Symbol.toStringTag]",
                true,
            ),
        ] {
            let get = self.function_builtin(
                &format!("get {name}"),
                0,
                Native::Iterator(Method::PrototypeGet(tag)),
            );
            let set = self.function_builtin(
                &format!("set {name}"),
                1,
                Native::Iterator(Method::PrototypeSet(tag)),
            );
            let mut descriptor = Attributes::accessor(Value::Object(get), Value::Object(set));
            descriptor.enumerable = false;
            self.objects[prototype.0]
                .descriptors
                .insert(key, descriptor);
        }
        for (name, length, method) in [
            ("map", 1, Method::Map),
            ("filter", 1, Method::Filter),
            ("take", 1, Method::Take),
            ("drop", 1, Method::Drop),
            ("flatMap", 1, Method::FlatMap),
            ("reduce", 1, Method::Reduce),
            ("toArray", 0, Method::ToArray),
            ("forEach", 1, Method::ForEach),
            ("some", 1, Method::Some),
            ("every", 1, Method::Every),
            ("find", 1, Method::Find),
            ("includes", 1, Method::Includes),
            ("join", 1, Method::Join),
            ("chunks", 1, Method::Chunks),
            ("windows", 1, Method::Windows),
        ] {
            let function = self.function_builtin(name, length, Native::Iterator(method));
            self.install_builtin_method(prototype, name, function);
        }
        let from = self.function_builtin("from", 1, Native::Iterator(Method::From));
        self.install_builtin_method(constructor, "from", from);
        let concat = self.function_builtin("concat", 0, Native::Iterator(Method::Concat));
        self.install_builtin_method(constructor, "concat", concat);
        for (name, method) in [("zip", Method::Zip), ("zipKeyed", Method::ZipKeyed)] {
            let function = self.function_builtin(name, 1, Native::Iterator(method));
            self.install_builtin_method(constructor, name, function);
        }
        let wrapper = self.builtin(ObjectKind::Ordinary);
        self.objects[wrapper.0].prototype = Some(prototype);
        self.intrinsics.iterator_wrapper_prototype = Some(wrapper);
        for (name, method) in [("next", Method::WrapNext), ("return", Method::WrapReturn)] {
            let function = self.function_builtin(name, 0, Native::Iterator(method));
            self.install_builtin_method(wrapper, name, function);
        }
        let helper = self.builtin(ObjectKind::Ordinary);
        self.objects[helper.0].prototype = Some(prototype);
        self.intrinsics.helper_prototype = Some(helper);
        for (name, length, method) in [
            ("next", 0, Method::Next),
            ("return", 0, Method::Return),
            ("throw", 1, Method::Throw),
        ] {
            let function = self.function_builtin(name, length, Native::Iterator(method));
            self.install_builtin_method(helper, name, function);
        }
        let dispose =
            self.function_builtin("[Symbol.dispose]", 0, Native::Iterator(Method::Dispose));
        self.symbol_property(
            prototype,
            self.symbol_key(WellKnown::Dispose),
            Value::Object(dispose),
            Attributes::data(true, false, true),
        );
        self.symbol_property(
            helper,
            self.symbol_key(WellKnown::ToStringTag),
            Value::String("Iterator Helper".into()),
            Attributes::data(false, false, true),
        );
    }

    pub(super) fn install_iterator_alias(&mut self, owner: ObjectId, function: ObjectId) {
        let key = self.symbol_key(WellKnown::Iterator);
        self.objects[owner.0]
            .properties
            .insert(key.clone(), Value::Object(function));
        self.objects[owner.0]
            .descriptors
            .insert(key, Attributes::data(true, false, true));
    }

    fn iterator_builtin(&mut self, name: &str, method: Method) -> ObjectId {
        let function = self.builtin(ObjectKind::Native(Native::Iterator(method)));
        let object = &mut self.objects[function.0];
        object
            .properties
            .insert("name".into(), Value::String(name.into()));
        object
            .properties
            .insert("length".into(), Value::Number(0.0));
        for name in ["name", "length"] {
            object
                .descriptors
                .insert(name.into(), Attributes::data(false, false, true));
        }
        function
    }

    pub(super) fn iterator_native(
        &mut self,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        match method {
            Method::Identity => return Ok(receiver),
            Method::PrototypeGet(tag) => {
                return Ok(if tag {
                    Value::String("Iterator".into())
                } else {
                    Value::Object(self.intrinsics.iterator_constructor.unwrap())
                });
            }
            Method::PrototypeSet(tag) => {
                let Value::Object(id) = receiver else {
                    return Err(iterator_error());
                };
                if Some(id) == self.intrinsics.iterator_prototype {
                    return Err(iterator_error());
                }
                let key = if tag {
                    self.symbol_key(WellKnown::ToStringTag)
                } else {
                    "constructor".into()
                };
                let value = arguments.into_iter().next().unwrap_or(Value::Undefined);
                if self.own_property_enumerability(id, &key)?.is_some() {
                    self.assign_property_checked(id, key, value, true)?;
                } else {
                    self.create_data_property(id, key, value)?;
                }
                return Ok(Value::Undefined);
            }
            Method::Iterator => {
                return Err(Error::new(ErrorKind::Type, "Iterator is not a constructor").into());
            }
            Method::Next | Method::RegExpNext => {
                let Value::Object(id) = receiver else {
                    return Err(iterator_error());
                };
                if matches!(method, Method::RegExpNext)
                    != matches!(
                        self.objects[id.0].kind,
                        ObjectKind::Iterator(Cursor::RegexMatches { .. })
                    )
                {
                    return Err(iterator_error());
                }
                let value = self.cursor_next(id)?;
                let result = self.object(ObjectKind::Ordinary)?;
                let done = value.is_none();
                self.set_property(result, "value".into(), value.unwrap_or(Value::Undefined))?;
                self.set_property(result, "done".into(), Value::Boolean(done))?;
                return Ok(Value::Object(result));
            }
            Method::String => {
                if receiver.nullish() {
                    return Err(iterator_error());
                }
                let cursor = Cursor::String {
                    text: self.as_string(receiver)?,
                    offset: 0,
                };
                return self.new_cursor(cursor);
            }
            Method::ArrayKeys | Method::ArrayValues | Method::ArrayEntries => {
                let cursor = Cursor::Array {
                    object: Some(self.to_object(receiver)?),
                    index: 0,
                    mode: method,
                };
                return self.new_cursor(cursor);
            }
            Method::From => {
                let value = arguments.into_iter().next().unwrap_or(Value::Undefined);
                let source = self.flattenable_iterator(value, true)?;
                if self.prototype_chain_contains(
                    source.object,
                    self.intrinsics.iterator_prototype.unwrap(),
                )? {
                    return Ok(Value::Object(source.object));
                }
                let id = self.object(ObjectKind::Iterator(Cursor::Wrapper(source)))?;
                self.objects[id.0].prototype = self.intrinsics.iterator_wrapper_prototype;
                return Ok(Value::Object(id));
            }
            Method::WrapNext | Method::WrapReturn => {
                let Value::Object(id) = receiver else {
                    return Err(iterator_error());
                };
                let ObjectKind::Iterator(Cursor::Wrapper(source)) = &self.objects[id.0].kind else {
                    return Err(iterator_error());
                };
                let receiver = Value::Object(source.object);
                let callee = if matches!(method, Method::WrapNext) {
                    source.next.clone()
                } else {
                    let method = self.read_property(&receiver, &"return".into())?;
                    if method.nullish() {
                        return self.iterator_done();
                    }
                    method
                };
                return self.call(callee, receiver, Vec::new());
            }
            Method::Zip | Method::ZipKeyed => {
                return self.iterator_zip(arguments, matches!(method, Method::ZipKeyed));
            }
            Method::Join => {
                let Value::Object(id) = receiver else {
                    return Err(iterator_error());
                };
                let separator = match arguments.into_iter().next() {
                    None | Some(Value::Undefined) => JsString::from(","),
                    Some(value) => self
                        .as_string(value)
                        .inspect_err(|_| self.close_masked(id))?,
                };
                let mut iterator = self.iterator_direct(receiver)?;
                let mut units = Vec::new();
                let mut first = true;
                while let Some(value) = iterator.next(self)? {
                    if !first {
                        units.extend_from_slice(separator.units());
                    }
                    first = false;
                    if !value.nullish() {
                        let text = self
                            .as_string(value)
                            .or_else(|fault| iterator.close_abrupt(self, fault))?;
                        units.extend_from_slice(text.units());
                    }
                    if units.len() > self.limits.value_units() {
                        return Err(
                            Error::new(ErrorKind::Limit, "iterator result is too long").into()
                        );
                    }
                }
                return Ok(Value::String(JsString::from_units(units)));
            }
            Method::Includes => {
                let Value::Object(id) = receiver else {
                    return Err(iterator_error());
                };
                let search = arguments.first().cloned().unwrap_or(Value::Undefined);
                let skipped = match arguments.get(1).cloned().unwrap_or(Value::Undefined) {
                    Value::Undefined => 0.0,
                    Value::Number(n) if n.is_infinite() || n.fract() == 0.0 => {
                        if n < 0.0 || (n.is_finite() && n > 9_007_199_254_740_991.0) {
                            self.close_masked(id);
                            return Err(Error::new(
                                ErrorKind::Range,
                                "skippedElements is out of range",
                            )
                            .into());
                        }
                        n
                    }
                    _ => {
                        self.close_masked(id);
                        return Err(Error::new(
                            ErrorKind::Type,
                            "skippedElements must be integral",
                        )
                        .into());
                    }
                };
                let mut iterator = self.iterator_direct(receiver)?;
                let mut count = 0.0;
                while count < skipped {
                    if !iterator.skip_value(self)? {
                        return Ok(Value::Boolean(false));
                    }
                    count += 1.0;
                }
                while let Some(value) = iterator.next(self)? {
                    let same = match (&value, &search) {
                        (Value::Number(left), Value::Number(right)) => {
                            left == right || (left.is_nan() && right.is_nan())
                        }
                        _ => value == search,
                    };
                    if same {
                        iterator.close(self)?;
                        return Ok(Value::Boolean(true));
                    }
                }
                return Ok(Value::Boolean(false));
            }
            Method::Dispose => {
                let return_method = self.read_property(&receiver, &"return".into())?;
                if !return_method.nullish() {
                    self.call(return_method, receiver, Vec::new())?;
                }
                return Ok(Value::Undefined);
            }
            Method::Return => {
                let Value::Object(id) = receiver else {
                    return Err(iterator_error());
                };
                self.close_helper(id)?;
                return self.iterator_done();
            }
            Method::Throw => {
                let Value::Object(id) = receiver else {
                    return Err(iterator_error());
                };
                let value = arguments.into_iter().next().unwrap_or(Value::Undefined);
                self.close_helper(id)?;
                let message = self.as_string(value)?;
                return Err(Error::new(ErrorKind::Thrown, message.to_string_lossy()).into());
            }
            Method::Concat => {
                let mut state = HelperState::new(HelperKind::Concat);
                for value in arguments {
                    if !matches!(value, Value::Object(_)) {
                        return Err(iterator_error());
                    }
                    let method =
                        self.read_property(&value, &self.symbol_key(WellKnown::Iterator))?;
                    if !self.callable(&method) {
                        return Err(iterator_error());
                    }
                    state.sources.push(value);
                    state.buffer.push(method);
                }
                return self.make_helper(state);
            }
            Method::Map | Method::Filter | Method::FlatMap => {
                let callback = self.callback_argument(&receiver, &arguments)?;
                let source = self.iterator_direct(receiver)?;
                let kind = match method {
                    Method::Map => HelperKind::Map(callback),
                    Method::Filter => HelperKind::Filter(callback),
                    _ => HelperKind::FlatMap(callback),
                };
                return self.helper_cursor(kind, source);
            }
            Method::Take | Method::Drop => {
                let Value::Object(object) = receiver else {
                    return Err(iterator_error());
                };
                let limit = arguments.first().cloned().unwrap_or(Value::Undefined);
                let limit = match self.as_number(limit) {
                    Err(fault) => {
                        self.close_masked(object);
                        return Err(fault);
                    }
                    Ok(limit)
                        if !limit.is_nan()
                            && limit.trunc() >= 0.0
                            && !(limit.is_finite() && limit > 9_007_199_254_740_991.0) =>
                    {
                        limit.trunc()
                    }
                    _ => {
                        self.close_masked(object);
                        return Err(Error::new(
                            ErrorKind::Range,
                            "count must be a non-negative safe integer",
                        )
                        .into());
                    }
                };
                let source = self.iterator_direct(Value::Object(object))?;
                let kind = if matches!(method, Method::Take) {
                    HelperKind::Take(limit)
                } else {
                    HelperKind::Drop(limit)
                };
                return self.helper_cursor(kind, source);
            }
            Method::Chunks | Method::Windows => {
                let Value::Object(object) = receiver else {
                    return Err(iterator_error());
                };
                let size = match arguments.first() {
                    Some(Value::Number(size))
                        if size.is_finite()
                            && size.fract() == 0.0
                            && *size >= 1.0
                            && *size <= 4_294_967_295.0 =>
                    {
                        *size
                    }
                    Some(Value::Number(n)) if n.is_finite() && n.fract() == 0.0 => {
                        self.close_masked(object);
                        return Err(
                            Error::new(ErrorKind::Range, "size must be in 1..2^32-1").into()
                        );
                    }
                    _ => {
                        self.close_masked(object);
                        return Err(
                            Error::new(ErrorKind::Type, "size must be an integral number").into(),
                        );
                    }
                };
                let discard = if matches!(method, Method::Windows) {
                    match arguments.get(1).cloned().unwrap_or(Value::Undefined) {
                        Value::Undefined => true,
                        Value::String(text) => match text.to_string_lossy().as_str() {
                            "only-full" => true,
                            "allow-partial" => false,
                            _ => {
                                self.close_masked(object);
                                return Err(Error::new(
                                    ErrorKind::Type,
                                    "undersized must be 'only-full' or 'allow-partial'",
                                )
                                .into());
                            }
                        },
                        _ => {
                            self.close_masked(object);
                            return Err(Error::new(
                                ErrorKind::Type,
                                "undersized must be 'only-full' or 'allow-partial'",
                            )
                            .into());
                        }
                    }
                } else {
                    true
                };
                let source = self.iterator_direct(Value::Object(object))?;
                let kind = if matches!(method, Method::Chunks) {
                    HelperKind::Chunks(size)
                } else {
                    HelperKind::Windows(size, discard)
                };
                return self.helper_cursor(kind, source);
            }
            Method::ToArray => {
                let mut iterator = self.iterator_direct(receiver)?;
                let mut values = Vec::new();
                while let Some(value) = iterator.next(self)? {
                    values.push(value);
                }
                return self.array_values(values.into_iter());
            }
            Method::ForEach => {
                let callback = self.callback_argument(&receiver, &arguments)?;
                let mut iterator = self.iterator_direct(receiver)?;
                let mut index = 0.0;
                while let Some(value) = iterator.next(self)? {
                    self.call(
                        callback.clone(),
                        Value::Undefined,
                        vec![value, Value::Number(index)],
                    )
                    .or_else(|fault| iterator.close_abrupt(self, fault))?;
                    index += 1.0;
                }
                return Ok(Value::Undefined);
            }
            Method::Some | Method::Every | Method::Find => {
                let callback = self.callback_argument(&receiver, &arguments)?;
                let mut iterator = self.iterator_direct(receiver)?;
                let mut index = 0.0;
                while let Some(value) = iterator.next(self)? {
                    let keeps = self
                        .call(
                            callback.clone(),
                            Value::Undefined,
                            vec![value.clone(), Value::Number(index)],
                        )
                        .or_else(|fault| iterator.close_abrupt(self, fault))?
                        .truthy();
                    index += 1.0;
                    let stop = match method {
                        Method::Some => keeps,
                        Method::Every => !keeps,
                        _ => keeps,
                    };
                    if stop {
                        let result = match method {
                            Method::Some => Value::Boolean(true),
                            Method::Every => Value::Boolean(false),
                            _ => value,
                        };
                        iterator.close(self)?;
                        return Ok(result);
                    }
                }
                return Ok(match method {
                    Method::Some => Value::Boolean(false),
                    Method::Every => Value::Boolean(true),
                    _ => Value::Undefined,
                });
            }
            Method::Reduce => {
                let callback = self.callback_argument(&receiver, &arguments)?;
                let mut iterator = self.iterator_direct(receiver)?;
                let provided = arguments.len() >= 2;
                let mut accumulator = arguments.get(1).cloned().unwrap_or(Value::Undefined);
                let mut seeded = provided;
                let mut index = 0.0;
                while let Some(value) = iterator.next(self)? {
                    if seeded {
                        accumulator = self
                            .call(
                                callback.clone(),
                                Value::Undefined,
                                vec![accumulator, value, Value::Number(index)],
                            )
                            .or_else(|fault| iterator.close_abrupt(self, fault))?;
                    } else {
                        accumulator = value;
                        seeded = true;
                    }
                    index += 1.0;
                }
                if !seeded {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "Reduce of empty iterator with no initial value",
                    )
                    .into());
                }
                return Ok(accumulator);
            }
        }
    }

    fn iterator_direct(&mut self, value: Value) -> RuntimeResult<Iterator> {
        let Value::Object(object) = value else {
            return Err(iterator_error());
        };
        let next = self.read_property(&Value::Object(object), &"next".into())?;
        Ok(Iterator { object, next })
    }

    fn flattenable_iterator(&mut self, value: Value, strings: bool) -> RuntimeResult<Iterator> {
        if !(matches!(value, Value::Object(_)) || strings && matches!(value, Value::String(_))) {
            return Err(iterator_error());
        }
        let method = self.read_property(&value, &self.symbol_key(WellKnown::Iterator))?;
        if method.nullish() {
            self.iterator_direct(value)
        } else {
            self.iterate_with_method(value, method)
        }
    }

    fn callback_argument(&mut self, receiver: &Value, arguments: &[Value]) -> RuntimeResult<Value> {
        let Value::Object(object) = receiver else {
            return Err(iterator_error());
        };
        let callback = arguments.first().cloned().unwrap_or(Value::Undefined);
        if !self.callable(&callback) {
            self.close_masked(*object);
            return Err(Error::new(ErrorKind::Type, "iterator helper requires a function").into());
        }
        Ok(callback)
    }

    fn helper_cursor(&mut self, kind: HelperKind, source: Iterator) -> RuntimeResult<Value> {
        let mut state = HelperState::new(kind);
        state.source = Some((source.object, source.next));
        self.make_helper(state)
    }

    fn make_helper(&mut self, state: HelperState) -> RuntimeResult<Value> {
        let id = self.object(ObjectKind::Iterator(Cursor::Helper(Box::new(state))))?;
        self.objects[id.0].prototype = self.intrinsics.helper_prototype;
        Ok(Value::Object(id))
    }

    fn iterator_done(&mut self) -> RuntimeResult<Value> {
        let result = self.object(ObjectKind::Ordinary)?;
        self.set_property(result, "value".into(), Value::Undefined)?;
        self.set_property(result, "done".into(), Value::Boolean(true))?;
        Ok(Value::Object(result))
    }

    fn close_masked(&mut self, object: ObjectId) {
        let receiver = Value::Object(object);
        let Ok(method) = self.read_property(&receiver, &"return".into()) else {
            return;
        };
        if method.nullish() {
            return;
        }
        let _ = self.call(method, receiver, Vec::new());
    }

    fn enter_helper(&mut self, id: ObjectId) -> RuntimeResult<HelperState> {
        let ObjectKind::Iterator(Cursor::Helper(slot)) = &mut self.objects[id.0].kind else {
            return Err(iterator_error());
        };
        if matches!(slot.kind, HelperKind::Running) {
            return Err(Error::new(ErrorKind::Type, "iterator helper is already running").into());
        }
        Ok(std::mem::replace(
            &mut **slot,
            HelperState::new(HelperKind::Running),
        ))
    }

    fn leave_helper(&mut self, id: ObjectId, state: HelperState) {
        if let ObjectKind::Iterator(Cursor::Helper(slot)) = &mut self.objects[id.0].kind {
            **slot = state;
        }
    }

    fn close_helper(&mut self, id: ObjectId) -> RuntimeResult<()> {
        let mut state = self.enter_helper(id)?;
        // Before the first yield, return() completes the generator before
        // invoking user-supplied return methods on the sources.
        if !state.started {
            self.leave_helper(id, HelperState::new(HelperKind::Done));
        }
        let mut result = Ok(());
        if let Some(mut zip) = state.zip.take() {
            result = zip.close(self, result);
        }
        for (object, next) in state.inner.into_iter().chain(state.source) {
            let iterator = Iterator { object, next };
            result = match result {
                Ok(()) => iterator.close(self),
                Err(fault) => iterator.close_abrupt(self, fault),
            };
        }
        self.leave_helper(id, HelperState::new(HelperKind::Done));
        result
    }

    fn helper_next(&mut self, cursor: ObjectId) -> RuntimeResult<Option<Value>> {
        let mut state = self.enter_helper(cursor)?;
        state.started = true;
        let outcome = self.advance_helper(&mut state);
        if !matches!(outcome, Ok(Some(_))) || matches!(state.kind, HelperKind::Done) {
            state = HelperState::new(HelperKind::Done);
        }
        self.leave_helper(cursor, state);
        outcome
    }

    fn advance_helper(&mut self, state: &mut HelperState) -> RuntimeResult<Option<Value>> {
        loop {
            let kind = state.kind.clone();
            match kind {
                HelperKind::Done => return Ok(None),
                HelperKind::Running => return Err(iterator_error()),
                HelperKind::Zip => return state.zip.as_mut().unwrap().next(self),
                HelperKind::Map(callback) => {
                    let Some(source) = state.source.clone() else {
                        state.kind = HelperKind::Done;
                        return Ok(None);
                    };
                    let mut iterator = Iterator {
                        object: source.0,
                        next: source.1,
                    };
                    let Some(value) = iterator.next(self)? else {
                        state.kind = HelperKind::Done;
                        return Ok(None);
                    };
                    let index = Value::Number(state.index);
                    state.index += 1.0;
                    let mapped = match self.call(callback, Value::Undefined, vec![value, index]) {
                        Ok(mapped) => mapped,
                        Err(fault) => {
                            state.kind = HelperKind::Done;
                            let _ = iterator.close(self);
                            return Err(fault);
                        }
                    };
                    return Ok(Some(mapped));
                }
                HelperKind::Filter(callback) => {
                    let Some(source) = state.source.clone() else {
                        state.kind = HelperKind::Done;
                        return Ok(None);
                    };
                    let mut iterator = Iterator {
                        object: source.0,
                        next: source.1,
                    };
                    let Some(value) = iterator.next(self)? else {
                        state.kind = HelperKind::Done;
                        return Ok(None);
                    };
                    let index = Value::Number(state.index);
                    state.index += 1.0;
                    let keeps =
                        match self.call(callback, Value::Undefined, vec![value.clone(), index]) {
                            Ok(kept) => kept.truthy(),
                            Err(fault) => {
                                state.kind = HelperKind::Done;
                                let _ = iterator.close(self);
                                return Err(fault);
                            }
                        };
                    if keeps {
                        return Ok(Some(value));
                    }
                }
                HelperKind::Take(limit) => {
                    if state.index >= limit {
                        state.kind = HelperKind::Done;
                        if let Some((object, next)) = state.source.take() {
                            Iterator { object, next }.close(self)?;
                        }
                        return Ok(None);
                    }
                    let Some(source) = state.source.clone() else {
                        state.kind = HelperKind::Done;
                        return Ok(None);
                    };
                    let mut iterator = Iterator {
                        object: source.0,
                        next: source.1,
                    };
                    let value = iterator.next(self)?;
                    if value.is_none() {
                        state.kind = HelperKind::Done;
                        return Ok(None);
                    }
                    state.index += 1.0;
                    return Ok(value);
                }
                HelperKind::Drop(count) => {
                    let Some(source) = state.source.clone() else {
                        state.kind = HelperKind::Done;
                        return Ok(None);
                    };
                    let mut iterator = Iterator {
                        object: source.0,
                        next: source.1,
                    };
                    while state.index < count {
                        if !iterator.skip_value(self)? {
                            state.kind = HelperKind::Done;
                            return Ok(None);
                        }
                        state.index += 1.0;
                    }
                    let value = iterator.next(self)?;
                    if value.is_none() {
                        state.kind = HelperKind::Done;
                    }
                    return Ok(value);
                }
                HelperKind::Chunks(size) => {
                    state.buffer.clear();
                    while (state.buffer.len() as f64) < size {
                        let Some(source) = state.source.clone() else {
                            state.kind = HelperKind::Done;
                            break;
                        };
                        let mut iterator = Iterator {
                            object: source.0,
                            next: source.1,
                        };
                        match iterator.next(self)? {
                            Some(value) => state.buffer.push(value),
                            None => {
                                state.kind = HelperKind::Done;
                                break;
                            }
                        }
                    }
                    if state.buffer.is_empty() {
                        state.kind = HelperKind::Done;
                        return Ok(None);
                    }
                    let values = std::mem::take(&mut state.buffer);
                    return self.array_values(values.into_iter()).map(Some);
                }
                HelperKind::Windows(size, discard) => {
                    let size = size as usize;
                    loop {
                        if state.buffer.len() >= size {
                            let values = std::mem::take(&mut state.buffer);
                            state.buffer = values[1..].to_vec();
                            return self.array_values(values.into_iter()).map(Some);
                        }
                        let Some(source) = state.source.clone() else {
                            state.kind = HelperKind::Done;
                            break;
                        };
                        let mut iterator = Iterator {
                            object: source.0,
                            next: source.1,
                        };
                        match iterator.next(self)? {
                            Some(value) => state.buffer.push(value),
                            None => {
                                state.kind = HelperKind::Done;
                                break;
                            }
                        }
                    }
                    if !discard && !state.buffer.is_empty() {
                        let values = std::mem::take(&mut state.buffer);
                        return self.array_values(values.into_iter()).map(Some);
                    }
                    return Ok(None);
                }
                HelperKind::Concat => loop {
                    if let Some(inner) = state.inner.clone() {
                        let mut iterator = Iterator {
                            object: inner.0,
                            next: inner.1,
                        };
                        if let Some(value) = iterator.next(self)? {
                            return Ok(Some(value));
                        }
                        state.inner = None;
                        state.index += 1.0;
                    }
                    let position = state.index as usize;
                    let Some(item) = state.sources.get(position).cloned() else {
                        state.kind = HelperKind::Done;
                        return Ok(None);
                    };
                    let iterator =
                        self.iterate_with_method(item, state.buffer[position].clone())?;
                    state.inner = Some((iterator.object, iterator.next));
                },
                HelperKind::FlatMap(callback) => {
                    if let Some(inner) = state.inner.clone() {
                        let mut iterator = Iterator {
                            object: inner.0,
                            next: inner.1,
                        };
                        match iterator.next(self) {
                            Ok(Some(value)) => return Ok(Some(value)),
                            Ok(None) => state.inner = None,
                            Err(fault) => {
                                let (object, next) = state.source.take().unwrap();
                                return Iterator { object, next }.close_abrupt(self, fault);
                            }
                        }
                    }
                    let Some(source) = state.source.clone() else {
                        state.kind = HelperKind::Done;
                        return Ok(None);
                    };
                    let mut iterator = Iterator {
                        object: source.0,
                        next: source.1,
                    };
                    let Some(value) = iterator.next(self)? else {
                        state.kind = HelperKind::Done;
                        return Ok(None);
                    };
                    let index = Value::Number(state.index);
                    state.index += 1.0;
                    let produced = match self.call(callback, Value::Undefined, vec![value, index]) {
                        Ok(produced) => produced,
                        Err(fault) => {
                            state.kind = HelperKind::Done;
                            let _ = iterator.close(self);
                            return Err(fault);
                        }
                    };
                    let inner = match self.flattenable_iterator(produced, false) {
                        Ok(inner) => inner,
                        Err(fault) => return iterator.close_abrupt(self, fault),
                    };
                    state.inner = Some((inner.object, inner.next));
                }
            }
        }
    }

    pub(super) fn new_cursor(&mut self, cursor: Cursor) -> RuntimeResult<Value> {
        let prototype = match cursor {
            Cursor::RegexMatches { .. } => self.intrinsics.regexp_cursor_prototype,
            Cursor::WebEntries { .. } => self.intrinsics.web_cursor_prototype,
            _ => self.intrinsics.cursor_prototype,
        };
        let id = self.object(ObjectKind::Iterator(cursor))?;
        self.objects[id.0].prototype = prototype;
        Ok(Value::Object(id))
    }

    pub(super) fn iterate(&mut self, value: Value) -> RuntimeResult<Iterator> {
        let method = self.read_property(&value, &self.symbol_key(WellKnown::Iterator))?;
        self.iterate_with_method(value, method)
    }

    /// `for await` prefers `@@asyncIterator` and falls back to the synchronous
    /// iterator, which the caller awaits value by value.
    pub(super) fn async_iterate(&mut self, value: Value) -> RuntimeResult<(Iterator, bool)> {
        let method = self.read_property(&value, &self.symbol_key(WellKnown::AsyncIterator))?;
        if !method.nullish() {
            return Ok((self.iterate_with_method(value, method)?, true));
        }
        Ok((self.iterate(value)?, false))
    }

    pub(super) fn iterate_with_method(
        &mut self,
        value: Value,
        method: Value,
    ) -> RuntimeResult<Iterator> {
        if !self.callable(&method) {
            return Err(Error::new(ErrorKind::Type, "value is not iterable").into());
        }
        let Value::Object(object) = self.call(method, value, Vec::new())? else {
            return Err(iterator_error());
        };
        let next = self.read_property(&Value::Object(object), &"next".into())?;
        Ok(Iterator { object, next })
    }

    fn cursor_next(&mut self, cursor: ObjectId) -> RuntimeResult<Option<Value>> {
        if matches!(
            self.objects[cursor.0].kind,
            ObjectKind::Iterator(Cursor::Helper(_))
        ) {
            return self.helper_next(cursor);
        }
        match &mut self.objects[cursor.0].kind {
            ObjectKind::Iterator(Cursor::RegexMatches {
                matcher,
                text,
                global,
                unicode,
            }) => {
                let Some(matcher) = *matcher else {
                    return Ok(None);
                };
                let (text, global, unicode) = (text.clone(), *global, *unicode);
                let result = self.regexp_exec(Value::Object(matcher), text.clone())?;
                if result == Value::Null || !global {
                    if let ObjectKind::Iterator(Cursor::RegexMatches { matcher, .. }) =
                        &mut self.objects[cursor.0].kind
                    {
                        *matcher = None;
                    }
                } else {
                    let matched = self.read_property(&result, &"0".into())?;
                    let matched = self.as_string(matched)?;
                    self.advance_empty_match(matcher, &text, &matched, unicode)?;
                }
                Ok((result != Value::Null).then_some(result))
            }
            ObjectKind::Iterator(Cursor::WebEntries {
                object,
                index,
                mode,
            }) => {
                let Some(source) = *object else {
                    return Ok(None);
                };
                let (position, mode) = (*index, *mode);
                let pair = self.web_entry_at(source, position)?;
                let ObjectKind::Iterator(Cursor::WebEntries { object, index, .. }) =
                    &mut self.objects[cursor.0].kind
                else {
                    unreachable!()
                };
                let Some((key, value)) = pair else {
                    *object = None;
                    return Ok(None);
                };
                *index += 1;
                Ok(Some(match mode {
                    Method::ArrayKeys => key,
                    Method::ArrayValues => value,
                    _ => self.array_values([key, value].into_iter())?,
                }))
            }
            ObjectKind::Iterator(Cursor::Array {
                object,
                index,
                mode,
            }) => {
                let Some(object) = *object else {
                    return Ok(None);
                };
                let index = *index;
                let mode = *mode;
                let value = Value::Object(object);
                let length = if let ObjectKind::TypedArray(view) = self.objects[object.0].kind {
                    self.require_view(view)?.length as f64
                } else {
                    self.array_like_length(object)? as f64
                };
                let ObjectKind::Iterator(Cursor::Array {
                    object: source,
                    index: next,
                    ..
                }) = &mut self.objects[cursor.0].kind
                else {
                    unreachable!()
                };
                if index >= length as usize {
                    *source = None;
                    return Ok(None);
                }
                *next = index + 1;
                let key = Value::Number(index as f64);
                if matches!(mode, Method::ArrayKeys) {
                    return Ok(Some(key));
                }
                let entry = self.indexed_read(&value, key.clone(), 0)?;
                if matches!(mode, Method::ArrayEntries) {
                    return self.array_values([key, entry].into_iter()).map(Some);
                }
                Ok(Some(entry))
            }
            ObjectKind::Iterator(Cursor::String { text, offset }) => {
                let units = text.units();
                let Some(&unit) = units.get(*offset) else {
                    return Ok(None);
                };
                let pair = (0xd800..=0xdbff).contains(&unit)
                    && units
                        .get(*offset + 1)
                        .is_some_and(|low| (0xdc00..=0xdfff).contains(low));
                let end = *offset + if pair { 2 } else { 1 };
                let value = Value::String(JsString::from_units(units[*offset..end].to_vec()));
                *offset = end;
                Ok(Some(value))
            }
            _ => Err(iterator_error()),
        }
    }
}

impl Iterator {
    // Used only by consumers that cannot run user code while collecting.
    // Resolve the iterator and its next method normally, including getters.
    // A hole, a descriptor, a custom next or an already-started iterator
    // requires the fully observable iteration path.
    pub(super) fn dense_values(&self, realm: &mut Realm) -> RuntimeResult<Option<Vec<Value>>> {
        let Value::Object(method) = self.next else {
            return Ok(None);
        };
        if !matches!(
            realm.objects[method.0].kind,
            ObjectKind::Native(Native::Iterator(Method::Next))
        ) {
            return Ok(None);
        }
        let ObjectKind::Iterator(Cursor::Array {
            object: Some(id),
            index: 0,
            mode: Method::ArrayValues,
        }) = realm.objects[self.object.0].kind
        else {
            return Ok(None);
        };
        let array = &realm.objects[id.0];
        let ObjectKind::Array(length) = array.kind else {
            return Ok(None);
        };
        if length < 8 || !array.descriptors.is_empty() || length as usize != array.properties.len()
        {
            return Ok(None);
        }
        let mut result = Vec::with_capacity(length as usize);
        result.extend_from_slice(array.properties.dense_values());
        for (index, (key, value)) in array.properties.stored_entries().enumerate() {
            if super::array_index(key.units()) != Some(index as u32) {
                return Ok(None);
            }
            result.push(value.clone());
        }
        realm.charge(1 + result.len())?;
        let ObjectKind::Iterator(Cursor::Array { object, index, .. }) =
            &mut realm.objects[self.object.0].kind
        else {
            unreachable!()
        };
        *object = None;
        *index = length as usize;
        Ok(Some(result))
    }

    fn skip_value(&mut self, realm: &mut Realm) -> RuntimeResult<bool> {
        realm.charge(1)?;
        let result = realm.call(self.next.clone(), Value::Object(self.object), Vec::new())?;
        if !matches!(result, Value::Object(_)) {
            return Err(iterator_error());
        }
        Ok(!realm.read_property(&result, &"done".into())?.truthy())
    }

    pub(super) fn next(&mut self, realm: &mut Realm) -> RuntimeResult<Option<Value>> {
        realm.charge(1)?;
        if let Value::Object(next) = self.next
            && matches!(
                realm.objects[next.0].kind,
                ObjectKind::Native(Native::Iterator(Method::Next))
            )
        {
            return realm.cursor_next(self.object);
        }
        let result = realm.call(self.next.clone(), Value::Object(self.object), Vec::new())?;
        if !matches!(result, Value::Object(_)) {
            return Err(iterator_error());
        }
        if realm.read_property(&result, &"done".into())?.truthy() {
            return Ok(None);
        }
        realm.read_property(&result, &"value".into()).map(Some)
    }

    fn close_abrupt<T>(&self, realm: &mut Realm, fault: Fault) -> RuntimeResult<T> {
        if let Err(Fault::Error(error)) = self.close(realm)
            && error.kind == ErrorKind::Limit
        {
            return Err(error.into());
        }
        Err(fault)
    }

    pub(super) fn close(&self, realm: &mut Realm) -> RuntimeResult<()> {
        let receiver = Value::Object(self.object);
        let method = realm.read_property(&receiver, &"return".into())?;
        if !method.nullish()
            && !matches!(realm.call(method, receiver, Vec::new())?, Value::Object(_))
        {
            return Err(iterator_error());
        }
        Ok(())
    }
}

fn iterator_error() -> super::Fault {
    Error::new(ErrorKind::Type, "invalid iterator or iterator result").into()
}
