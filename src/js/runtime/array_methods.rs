use super::{
    Error, ErrorKind, Native, ObjectId, ObjectKind, PropertyKey, Realm, Reference, RuntimeResult,
    Value, properties::Attributes, symbols::WellKnown,
};

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    At,
    Includes,
    IndexOf,
    Find,
    FindIndex,
    FindLast,
    FindLastIndex,
    ForEach,
    Any,
    Every,
    Map,
    Filter,
    Reduce,
    ReduceRight,
    Sort,
    Splice,
    Slice,
    Shift,
    Unshift,
    Reverse,
    Fill,
    CopyWithin,
    ToLocaleString,
    Flat,
    FlatMap,
    LastIndexOf,
    ToSorted,
    ToReversed,
    ToSpliced,
    With,
}

impl Realm {
    pub(super) fn install_array_symbols(&mut self, constructor: ObjectId, prototype: ObjectId) {
        let getter = self.function_builtin("get [Symbol.species]", 0, Native::ArraySpecies);
        let mut attrs = Attributes::getter(Value::Object(getter));
        attrs.enumerable = false;
        self.symbol_property(
            constructor,
            self.symbol_key(WellKnown::Species),
            Value::Undefined,
            attrs,
        );
        let excluded = self.builtin(ObjectKind::Ordinary);
        self.objects[excluded.0].prototype = None;
        for name in [
            "at",
            "copyWithin",
            "entries",
            "fill",
            "find",
            "findIndex",
            "findLast",
            "findLastIndex",
            "flat",
            "flatMap",
            "includes",
            "keys",
            "toReversed",
            "toSorted",
            "toSpliced",
            "values",
        ] {
            self.objects[excluded.0]
                .properties
                .insert(name.into(), Value::Boolean(true));
        }
        self.symbol_property(
            prototype,
            self.symbol_key(WellKnown::Unscopables),
            Value::Object(excluded),
            Attributes::data(false, false, true),
        );
    }

    pub(super) fn is_array_value(&mut self, value: &Value) -> RuntimeResult<bool> {
        let Value::Object(mut id) = *value else {
            return Ok(false);
        };
        while let Some((target, handler)) = self.proxy_parts(id) {
            self.charge(1)?;
            if handler.nullish() {
                return Err(Error::new(ErrorKind::Type, "revoked proxy").into());
            }
            id = target;
        }
        Ok(matches!(self.objects[id.0].kind, ObjectKind::Array(_)))
    }

    pub(super) fn array_of(
        &mut self,
        constructor: Value,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let length = args.len() as i64;
        let array = self.array_from_target(constructor, false, length)?;
        for (index, value) in (0..).zip(args) {
            self.create_data_property(array, index_key(index), value)?;
        }
        self.assign_property_checked(array, "length".into(), Value::Number(length as f64), true)?;
        Ok(Value::Object(array))
    }

    fn array_species_create(&mut self, original: ObjectId, length: i64) -> RuntimeResult<ObjectId> {
        let source = Value::Object(original);
        if self.is_array_value(&source)? {
            let mut constructor = self.read_property(&source, &"constructor".into())?;
            if let Value::Object(id) = constructor {
                // An intrinsic Array from another realm defaults to the
                // current realm's Array without consulting its species.
                constructor = if self.objects[id.0].realm != self.intrinsics.id
                    && matches!(self.objects[id.0].kind, ObjectKind::Native(Native::Array))
                {
                    Value::Undefined
                } else {
                    let species =
                        self.read_property(&constructor, &self.symbol_key(WellKnown::Species))?;
                    if species == Value::Null {
                        Value::Undefined
                    } else {
                        species
                    }
                };
            }
            if constructor != Value::Undefined {
                let Value::Object(id) = constructor else {
                    return Err(Error::new(ErrorKind::Type, "invalid array constructor").into());
                };
                if !self.is_constructible(id)? {
                    return Err(
                        Error::new(ErrorKind::Type, "array species must be a constructor").into(),
                    );
                }
                return self.array_from_target(constructor, false, length);
            }
        }
        self.array_from_target(Value::Undefined, false, length)
    }

    pub(super) fn concat_arrays(
        &mut self,
        receiver: Value,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let object = self.to_object(receiver)?;
        let result = self.array_species_create(object, 0)?;
        let mut next = 0_i64;
        for value in std::iter::once(Value::Object(object)).chain(args) {
            let spread = if let Value::Object(id) = value {
                let flag =
                    self.read_property(&value, &self.symbol_key(WellKnown::IsConcatSpreadable))?;
                let spread = if flag == Value::Undefined {
                    self.is_array_value(&value)?
                } else {
                    flag.truthy()
                };
                spread.then_some(id)
            } else {
                None
            };
            let count = match spread {
                Some(id) => self.array_like_length(id)?,
                None => 1,
            };
            if next + count > 9_007_199_254_740_991 {
                return Err(
                    Error::new(ErrorKind::Type, "concat exceeds the safe integer limit").into(),
                );
            }
            if let Some(id) = spread {
                for index in 0..count {
                    let key = index_key(index);
                    if self.has_property(id, &key)? {
                        let element = self.read_property(&value, &key)?;
                        self.create_data_property(result, index_key(next + index), element)?;
                    }
                }
            } else {
                self.create_data_property(result, index_key(next), value)?;
            }
            next += count;
        }
        self.assign_property_checked(result, "length".into(), Value::Number(next as f64), true)?;
        Ok(Value::Object(result))
    }

    pub(super) fn install_array_methods(&mut self, prototype: ObjectId) {
        use Method::*;
        for (name, method) in [
            ("at", At),
            ("includes", Includes),
            ("indexOf", IndexOf),
            ("find", Find),
            ("findIndex", FindIndex),
            ("findLast", FindLast),
            ("findLastIndex", FindLastIndex),
            ("forEach", ForEach),
            ("some", Any),
            ("every", Every),
            ("map", Map),
            ("filter", Filter),
            ("reduce", Reduce),
            ("reduceRight", ReduceRight),
            ("sort", Sort),
            ("splice", Splice),
            ("slice", Slice),
            ("shift", Shift),
            ("unshift", Unshift),
            ("reverse", Reverse),
            ("fill", Fill),
            ("copyWithin", CopyWithin),
            ("toLocaleString", ToLocaleString),
            ("flat", Flat),
            ("flatMap", FlatMap),
            ("lastIndexOf", LastIndexOf),
            ("toSorted", ToSorted),
            ("toReversed", ToReversed),
            ("toSpliced", ToSpliced),
            ("with", With),
        ] {
            let function = self.builtin(ObjectKind::Native(Native::ArrayMethod(method)));
            let object = &mut self.objects[function.0];
            object
                .properties
                .insert("name".into(), Value::String(name.into()));
            object.properties.insert(
                "length".into(),
                Value::Number(match method {
                    CopyWithin | Slice | Splice | ToSpliced => 2.0,
                    Shift | Reverse | Flat | ToReversed | ToLocaleString => 0.0,
                    With => 2.0,
                    _ => 1.0,
                }),
            );
            for key in ["name", "length"] {
                object
                    .descriptors
                    .insert(key.into(), Attributes::data(false, false, true));
            }
            self.install_builtin_method(prototype, name, function);
        }
    }

    pub(super) fn array_method(
        &mut self,
        method: Method,
        receiver: Value,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        use Method::{
            At, Flat, FlatMap, Includes, IndexOf, LastIndexOf, Reduce, ReduceRight, Sort,
            ToReversed, ToSorted, ToSpliced, With,
        };
        if matches!(method, ToSorted | ToReversed | ToSpliced | With) {
            return self.copying_array_method(method, receiver, args);
        }
        if matches!(method, Sort) {
            return self.sort_array(
                receiver,
                args.into_iter().next().unwrap_or(Value::Undefined),
            );
        }
        let object = self.to_object(receiver)?;
        let receiver = Value::Object(object);
        let length = self.array_like_length(object)?;
        if matches!(method, Method::Reverse) {
            return self.reverse_array(object, length);
        }
        if matches!(method, Method::Splice) {
            return self.splice_array(object, length, args);
        }
        if matches!(method, Method::Unshift) {
            let count = args.len() as i64;
            let end = length + count;
            if end > 9_007_199_254_740_991 {
                return Err(Error::new(
                    ErrorKind::Type,
                    "array-like length exceeds the safe integer limit",
                )
                .into());
            }
            if count != 0 {
                self.charge(usize::try_from(length).unwrap_or(usize::MAX))?;
                for index in (0..length).rev() {
                    self.move_array_index(object, index, index + count)?;
                }
                for (index, value) in (0..).zip(args) {
                    self.assign_property_checked(object, index_key(index), value, true)?;
                }
            }
            self.assign_property_checked(object, "length".into(), Value::Number(end as f64), true)?;
            return Ok(Value::Number(end as f64));
        }
        if matches!(method, Method::Shift) {
            let end = (length - 1).max(0);
            let value = if length == 0 {
                Value::Undefined
            } else {
                self.charge(usize::try_from(length).unwrap_or(usize::MAX))?;
                // Dense queues have no holes or inherited indices. Keep exotic
                // arrays and non-default descriptors on the observable path.
                let array = &mut self.objects[object.0];
                if let ObjectKind::Array(len) = &mut array.kind
                    && array.descriptors.is_empty()
                    && let super::own_properties::OwnProperties::Dense(values) =
                        &mut array.properties
                    && values.len() == *len as usize
                {
                    let first = values.remove(0);
                    *len -= 1;
                    self.update_adopted_styles_array(object);
                    return Ok(first);
                }
                let value = self.read_property(&receiver, &"0".into())?;
                for index in 1..length {
                    self.move_array_index(object, index, index - 1)?;
                }
                self.delete_array_index(object, end)?;
                value
            };
            self.assign_property_checked(object, "length".into(), Value::Number(end as f64), true)?;
            return Ok(value);
        }
        let mut args = args.into_iter();
        let first = args.next().unwrap_or(Value::Undefined);
        let second = args.next();
        match method {
            Method::ToLocaleString => self.array_locale_string(
                object,
                length as usize,
                first,
                second.unwrap_or(Value::Undefined),
            ),
            Method::CopyWithin => {
                let target = self.array_slice_index(first, length)?;
                let start = self.array_slice_index(second.unwrap_or(Value::Undefined), length)?;
                let end = match args.next() {
                    None | Some(Value::Undefined) => length,
                    Some(value) => self.array_slice_index(value, length)?,
                };
                let count = (end - start).min(length - target).max(0);
                self.charge(usize::try_from(count).unwrap_or(usize::MAX))?;
                let backwards = start < target && target < start + count;
                for i in 0..count {
                    let offset = if backwards { count - 1 - i } else { i };
                    self.move_array_index(object, start + offset, target + offset)?;
                }
                Ok(receiver)
            }
            Method::Fill => {
                let start = self.array_slice_index(second.unwrap_or(Value::Undefined), length)?;
                let end = match args.next() {
                    None | Some(Value::Undefined) => length,
                    Some(value) => self.array_slice_index(value, length)?,
                };
                self.charge(usize::try_from((end - start).max(0)).unwrap_or(usize::MAX))?;
                for index in start..end {
                    self.assign_property_checked(object, index_key(index), first.clone(), true)?;
                }
                Ok(receiver)
            }
            Method::Slice => {
                let start = self.array_slice_index(first, length)?;
                let end = match second {
                    None | Some(Value::Undefined) => length,
                    Some(value) => self.array_slice_index(value, length)?,
                };
                let count = (end - start).max(0);
                let result = self.array_species_create(object, count)?;
                for (target, source) in (0..).zip(start..end) {
                    let key = index_key(source);
                    if self.has_property(object, &key)? {
                        let value = self.read_property(&receiver, &key)?;
                        self.create_data_property(result, index_key(target), value)?;
                    }
                }
                self.assign_property_checked(
                    result,
                    "length".into(),
                    Value::Number(count as f64),
                    true,
                )?;
                Ok(Value::Object(result))
            }
            At => {
                let index = integer_or_zero(self.as_number(first)?);
                let index = relative_index(index, length);
                if !(0.0..length as f64).contains(&index) {
                    return Ok(Value::Undefined);
                }
                self.read_property(&receiver, &index_key(index as i64))
            }
            Includes | IndexOf => self.search_array(method, object, length, first, second),
            LastIndexOf => self.last_index_of(object, length, first, second),
            Flat => self.flat_array(object, length, first),
            _ if !self.callable(&first) => {
                Err(Error::new(ErrorKind::Type, "array callback is not callable").into())
            }
            FlatMap => {
                self.flat_map_array(object, length, first, second.unwrap_or(Value::Undefined))
            }
            Reduce | ReduceRight => self.reduce_array(method, object, length, first, second),
            _ => self.visit_array(
                method,
                object,
                length,
                first,
                second.unwrap_or(Value::Undefined),
            ),
        }
    }

    pub(super) fn array_like_length(&mut self, object: ObjectId) -> RuntimeResult<i64> {
        if let ObjectKind::Array(length) = self.objects[object.0].kind {
            return Ok(i64::from(length));
        }
        let length = self.get(&Reference::Property(Value::Object(object), "length".into()))?;
        Ok(integer_or_zero(self.as_number(length)?).clamp(0.0, 9_007_199_254_740_991.0) as i64)
    }

    pub(super) fn array_locale_string(
        &mut self,
        object: ObjectId,
        length: usize,
        locales: Value,
        options: Value,
    ) -> RuntimeResult<Value> {
        if !self.joining_arrays.insert(object.0) {
            return Ok(Value::String("".into()));
        }
        let result = (|| {
            let mut units = Vec::new();
            for i in 0..length {
                self.charge(1)?;
                if i > 0 {
                    units.push(u16::from(b','));
                }
                let value = self.read_property(&Value::Object(object), &index_key(i as i64))?;
                if !value.nullish() {
                    let method = self.read_property(&value, &"toLocaleString".into())?;
                    let text = self.call(method, value, vec![locales.clone(), options.clone()])?;
                    units.extend_from_slice(self.as_string(text)?.units());
                }
                if units.len() > self.limits.value_units() {
                    return Err(Error::new(ErrorKind::Limit, "string exceeds limit").into());
                }
            }
            Ok(Value::String(super::JsString::from_units(units)))
        })();
        self.joining_arrays.remove(&object.0);
        result
    }

    fn reverse_array(&mut self, object: ObjectId, length: i64) -> RuntimeResult<Value> {
        let receiver = Value::Object(object);
        self.charge(usize::try_from(length / 2).unwrap_or(usize::MAX))?;
        for left in 0..length / 2 {
            let right = length - left - 1;
            let left_key = index_key(left);
            let right_key = index_key(right);
            let left_value = if self.has_property(object, &left_key)? {
                Some(self.read_property(&receiver, &left_key)?)
            } else {
                None
            };
            let right_value = if self.has_property(object, &right_key)? {
                Some(self.read_property(&receiver, &right_key)?)
            } else {
                None
            };
            match (left_value, right_value) {
                (Some(left_value), Some(right_value)) => {
                    self.assign_property_checked(object, left_key, right_value, true)?;
                    self.assign_property_checked(object, right_key, left_value, true)?;
                }
                (None, Some(value)) => {
                    self.assign_property_checked(object, left_key, value, true)?;
                    self.delete_array_index(object, right)?;
                }
                (Some(value), None) => {
                    self.delete_array_index(object, left)?;
                    self.assign_property_checked(object, right_key, value, true)?;
                }
                (None, None) => {}
            }
        }
        Ok(receiver)
    }

    fn array_from_target(
        &mut self,
        constructor: Value,
        iterable: bool,
        length: i64,
    ) -> RuntimeResult<ObjectId> {
        let array = if let Value::Object(id) = constructor
            && !(matches!(self.objects[id.0].kind, ObjectKind::Native(Native::Array))
                && self.objects[id.0].realm == self.intrinsics.id)
            && self.is_constructible(id)?
        {
            let args = if iterable {
                Vec::new()
            } else {
                vec![Value::Number(length as f64)]
            };
            let Value::Object(array) = self.construct(constructor, args)? else {
                unreachable!()
            };
            array
        } else {
            let length = u32::try_from(length)
                .map_err(|_| Error::new(ErrorKind::Range, "invalid array length"))?;
            self.object(ObjectKind::Array(length))?
        };
        Ok(array)
    }

    pub(super) fn array_from_async(
        &mut self,
        constructor: Value,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let tree = super::scripts::ARRAY_FROM_ASYNC.parse()?;
        let [super::Stmt::Function(function)] = tree.as_ref() else {
            unreachable!("expected one async helper")
        };
        let helper = self.function_object(super::Closure {
            function: function.clone(),
            scope: self.intrinsics.scope,
        })?;
        let mut params = vec![constructor];
        params.extend(args.into_iter().take(3));
        params.resize(4, Value::Undefined);
        for native in [
            Native::PrepareArrayFromAsync,
            Native::Reflect(super::proxy::ReflectMethod::Apply),
            Native::ObjectProperty(super::properties::Method::Define),
        ] {
            params.push(Value::Object(self.object(ObjectKind::Native(native))?));
        }
        params.push(Value::Object(
            self.intrinsics.error_constructors["TypeError"],
        ));
        self.call(helper, Value::Undefined, params)
    }

    // Run setup inside the async function so lookup and construction errors
    // reject its promise, even before the first suspension.
    pub(super) fn prepare_array_from_async(&mut self, args: Vec<Value>) -> RuntimeResult<Value> {
        let [constructor, input, mapper] = args.as_slice() else {
            return Err(Error::new(ErrorKind::Type, "invalid Array.fromAsync arguments").into());
        };
        if *mapper != Value::Undefined && !self.callable(mapper) {
            return Err(Error::new(ErrorKind::Type, "mapper is not callable").into());
        }
        let mut method = self.read_property(input, &self.symbol_key(WellKnown::AsyncIterator))?;
        let asynchronous = !method.nullish();
        if !asynchronous {
            method = self.read_property(input, &self.symbol_key(WellKnown::Iterator))?;
        }
        let iterable = !method.nullish();
        if iterable && !self.callable(&method) {
            return Err(Error::new(ErrorKind::Type, "iterator method is not callable").into());
        }
        let length = if iterable {
            0
        } else {
            let source = self.to_object(input.clone())?;
            self.array_like_length(source)?
        };
        let output = self.array_from_target(constructor.clone(), iterable, length)?;
        let (iterator, next) = if iterable {
            let it = self.iterate_with_method(input.clone(), method)?;
            (Value::Object(it.object), it.next)
        } else {
            (Value::Undefined, Value::Undefined)
        };
        self.array_from_values(vec![
            Value::Object(output),
            Value::Number(length as f64),
            iterator,
            next,
            Value::Boolean(asynchronous),
        ])
    }

    pub(super) fn array_from(
        &mut self,
        constructor: Value,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let mut args = args.into_iter();
        let input = args.next().unwrap_or(Value::Undefined);
        let mapper = args.next().unwrap_or(Value::Undefined);
        let this = args.next().unwrap_or(Value::Undefined);
        if mapper != Value::Undefined && !self.callable(&mapper) {
            return Err(Error::new(ErrorKind::Type, "Array.from mapper is not callable").into());
        }
        let source = self.to_object(input.clone())?;
        let method = self.read_property(&input, &self.symbol_key(WellKnown::Iterator))?;
        let iterable = !method.nullish();
        if iterable && !self.callable(&method) {
            return Err(Error::new(ErrorKind::Type, "value is not iterable").into());
        }
        let length = if iterable {
            0
        } else {
            self.array_like_length(source)?
        };
        let intrinsic = matches!(constructor, Value::Object(id) if matches!(self.objects[id.0].kind, ObjectKind::Native(Native::Array)) && self.objects[id.0].realm == self.intrinsics.id);
        let array = self.array_from_target(constructor, iterable, length)?;
        let put = |realm: &mut Self, index: i64, value: Value| {
            let value = if mapper == Value::Undefined {
                value
            } else {
                realm.call(
                    mapper.clone(),
                    this.clone(),
                    vec![value, Value::Number(index as f64)],
                )?
            };
            realm.create_data_property(array, index_key(index), value)
        };
        let length = if iterable {
            let mut index = 0;
            let mut iterator = self.iterate_with_method(input, method)?;
            if intrinsic
                && mapper == Value::Undefined
                && let Some(values) = iterator.dense_values(self)?
            {
                self.populate_array(array, values.into_iter())?;
                return Ok(Value::Object(array));
            }
            while let Some(value) = iterator.next(self)? {
                if let Err(error) = put(self, index, value) {
                    let _ = iterator.close(self);
                    return Err(error);
                }
                index += 1;
            }
            index
        } else {
            self.charge(usize::try_from(length).unwrap_or(usize::MAX))?;
            for index in 0..length {
                let value = self.get(&Reference::Property(
                    Value::Object(source),
                    index_key(index),
                ))?;
                put(self, index, value)?;
            }
            length
        };
        self.assign_property_checked(array, "length".into(), Value::Number(length as f64), true)?;
        Ok(Value::Object(array))
    }

    fn array_slice_index(&mut self, value: Value, length: i64) -> RuntimeResult<i64> {
        let index = integer_or_zero(self.as_number(value)?);
        Ok(relative_index(index, length).clamp(0.0, length as f64) as i64)
    }

    pub(super) fn array_end_method(
        &mut self,
        method: Native,
        receiver: Value,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let object = self.to_object(receiver)?;
        let length = self.array_like_length(object)?;
        match method {
            Native::ArrayPush => {
                let end = length + args.len() as i64;
                if end > 9_007_199_254_740_991 {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "array-like length exceeds the safe integer limit",
                    )
                    .into());
                }
                for (index, value) in (length..end).zip(args) {
                    self.assign_property_checked(object, index_key(index), value, true)?;
                }
                self.assign_property_checked(
                    object,
                    "length".into(),
                    Value::Number(end as f64),
                    true,
                )?;
                Ok(Value::Number(end as f64))
            }
            Native::ArrayPop => {
                let end = (length - 1).max(0);
                let value = if length == 0 {
                    Value::Undefined
                } else {
                    let value = self.read_property(&Value::Object(object), &index_key(end))?;
                    self.delete_array_index(object, end)?;
                    value
                };
                self.assign_property_checked(
                    object,
                    "length".into(),
                    Value::Number(end as f64),
                    true,
                )?;
                Ok(value)
            }
            Native::ArrayJoin => {
                if !self.joining_arrays.insert(object.0) {
                    return Ok(Value::String("".into()));
                }
                let result = self.join_array(
                    object,
                    length,
                    args.into_iter().next().unwrap_or(Value::Undefined),
                );
                self.joining_arrays.remove(&object.0);
                result
            }
            _ => unreachable!(),
        }
    }

    fn splice_array(
        &mut self,
        object: ObjectId,
        length: i64,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let mut args = args.into_iter();
        let start_arg = args.next();
        let start = match start_arg {
            Some(ref value) => self.array_slice_index(value.clone(), length)?,
            None => 0,
        };
        let removed = match args.next() {
            Some(value) => {
                integer_or_zero(self.as_number(value)?).clamp(0.0, (length - start) as f64) as i64
            }
            None if start_arg.is_some() => length - start,
            None => 0,
        };
        let inserted = args.len() as i64;
        let end = length - removed + inserted;
        if end > 9_007_199_254_740_991 {
            return Err(Error::new(
                ErrorKind::Type,
                "array-like length exceeds the safe integer limit",
            )
            .into());
        }
        let result = self.array_species_create(object, removed)?;
        let moves = if inserted == removed {
            removed
        } else {
            length - start
        };
        self.charge(usize::try_from(moves).unwrap_or(usize::MAX))?;
        for index in 0..removed {
            let key = index_key(start + index);
            if self.has_property(object, &key)? {
                let value = self.read_property(&Value::Object(object), &key)?;
                self.create_data_property(result, index_key(index), value)?;
            }
        }
        self.assign_property_checked(result, "length".into(), Value::Number(removed as f64), true)?;
        let offset = inserted - removed;
        if offset < 0 {
            for index in start + removed..length {
                self.move_array_index(object, index, index + offset)?;
            }
            for index in (end..length).rev() {
                self.delete_array_index(object, index)?;
            }
        } else if offset > 0 {
            for index in (start + removed..length).rev() {
                self.move_array_index(object, index, index + offset)?;
            }
        }
        for (index, value) in (start..).zip(args) {
            self.assign_property_checked(object, index_key(index), value, true)?;
        }
        self.assign_property_checked(object, "length".into(), Value::Number(end as f64), true)?;
        Ok(Value::Object(result))
    }

    fn move_array_index(
        &mut self,
        object: ObjectId,
        source: i64,
        target: i64,
    ) -> RuntimeResult<()> {
        let key = index_key(source);
        let present = self.has_property(object, &key)?;
        if present {
            let value = self.read_property(&Value::Object(object), &key)?;
            self.assign_property_checked(object, index_key(target), value, true)
        } else {
            self.delete_array_index(object, target)
        }
    }

    fn delete_array_index(&mut self, object: ObjectId, index: i64) -> RuntimeResult<()> {
        let key = index_key(index);
        let deleted = self.internal_delete(object, &key)?;
        if deleted {
            Ok(())
        } else {
            Err(Error::new(ErrorKind::Type, "cannot delete an array index").into())
        }
    }

    fn sort_array(&mut self, receiver: Value, compare: Value) -> RuntimeResult<Value> {
        let default = compare == Value::Undefined;
        if !default && !self.callable(&compare) {
            return Err(Error::new(ErrorKind::Type, "array comparator is not callable").into());
        }
        let object = self.to_object(receiver)?;
        let receiver = Value::Object(object);
        let length = self.read_property(&receiver, &"length".into())?;
        let length = self
            .as_number(length)?
            .trunc()
            .clamp(0.0, 9_007_199_254_740_991.0) as i64;
        self.charge(length as usize)?;
        let mut values = Vec::new();
        for index in 0..length {
            let key = index_key(index);
            if self.has_property(object, &key)? {
                values.push(self.read_property(&receiver, &key)?);
            }
        }
        let mut scratch = values.clone();
        stable_sort(&mut values, &mut scratch, &mut |left, right| {
            self.charge(1)?;
            if matches!(right, Value::Undefined) {
                return Ok(true);
            }
            if matches!(left, Value::Undefined) {
                return Ok(false);
            }
            if default {
                let left = self.as_string(left.clone())?;
                let right = self.as_string(right.clone())?;
                self.charge(left.units().len().min(right.units().len()) / 16)?;
                return Ok(left <= right);
            }
            let compared = self.call(
                compare.clone(),
                Value::Undefined,
                vec![left.clone(), right.clone()],
            )?;
            Ok(!(self.as_number(compared)? > 0.0))
        })?;
        let count = values.len() as i64;
        for (index, value) in (0..count).zip(values) {
            self.assign_property_checked(object, index_key(index), value, true)?;
        }
        for index in count..length {
            self.delete_array_index(object, index)?;
        }
        Ok(receiver)
    }

    fn copying_array_method(
        &mut self,
        method: Method,
        receiver: Value,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        use Method::{ToReversed, ToSorted, ToSpliced, With};
        // toSorted validates the comparator before ToObject/LengthOfArrayLike.
        let first = args.first().cloned().unwrap_or(Value::Undefined);
        if matches!(method, ToSorted) && first != Value::Undefined && !self.callable(&first) {
            return Err(Error::new(ErrorKind::Type, "array comparator is not callable").into());
        }
        let object = self.to_object(receiver)?;
        let receiver = Value::Object(object);
        let length = self.array_like_length(object)?;
        match method {
            ToSorted => {
                let result = self.copying_array_result(length)?;
                let mut values = Vec::new();
                for index in 0..length {
                    // SortIndexedProperties uses read-through-holes here.
                    values.push(self.read_property(&receiver, &index_key(index))?);
                }
                let sorted = self.sorted_values(values, first)?;
                for (index, value) in (0..).zip(sorted) {
                    self.create_data_property(result, index_key(index), value)?;
                }
                Ok(Value::Object(result))
            }
            ToReversed => {
                let result = self.copying_array_result(length)?;
                if let Some(values) = self.packed_source(object, length) {
                    let copy = values.iter().rev().cloned().collect();
                    return self.finish_packed_copy(result, copy);
                }
                for index in 0..length {
                    let value = self.read_property(&receiver, &index_key(length - index - 1))?;
                    self.create_data_property(result, index_key(index), value)?;
                }
                Ok(Value::Object(result))
            }
            With => {
                let relative = integer_or_zero(self.as_number(first)?);
                let target = relative_index(relative, length);
                if !(0.0..length as f64).contains(&target) {
                    return Err(Error::new(
                        ErrorKind::Range,
                        "the index passed to with is out of range",
                    )
                    .into());
                }
                let result = self.copying_array_result(length)?;
                let target = target as i64;
                let replacement = args.get(1).cloned().unwrap_or(Value::Undefined);
                for index in 0..length {
                    let value = if index == target {
                        replacement.clone()
                    } else {
                        self.read_property(&receiver, &index_key(index))?
                    };
                    self.create_data_property(result, index_key(index), value)?;
                }
                Ok(Value::Object(result))
            }
            ToSpliced => {
                let start = self.array_slice_index(first, length)?;
                let delete = match args.len() {
                    0 => 0,
                    1 => length - start,
                    _ => {
                        let count = integer_or_zero(self.as_number(args[1].clone())?);
                        count.clamp(0.0, (length - start) as f64) as i64
                    }
                };
                let inserted = args.len().saturating_sub(2) as i64;
                let new_length = length - delete + inserted;
                if new_length > 9_007_199_254_740_991 {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "array-like length exceeds the safe integer limit",
                    )
                    .into());
                }
                let result = self.copying_array_result(new_length)?;
                // Recheck after argument coercions, which can mutate the source.
                if let Some(values) = self.packed_source(object, length) {
                    let mut copy = Vec::with_capacity(new_length as usize);
                    copy.extend_from_slice(&values[..start as usize]);
                    copy.extend(args.into_iter().skip(2));
                    copy.extend_from_slice(&values[(start + delete) as usize..]);
                    return self.finish_packed_copy(result, copy);
                }
                let mut target = 0;
                for source in 0..start {
                    let value = self.read_property(&receiver, &index_key(source))?;
                    self.create_data_property(result, index_key(target), value)?;
                    target += 1;
                }
                for value in args.into_iter().skip(2) {
                    self.create_data_property(result, index_key(target), value)?;
                    target += 1;
                }
                // Deleted indices are never read, even for a generic receiver
                // whose original length is larger than an Array can represent.
                for source in start + delete..length {
                    let value = self.read_property(&receiver, &index_key(source))?;
                    self.create_data_property(result, index_key(target), value)?;
                    target += 1;
                }
                Ok(Value::Object(result))
            }
            _ => unreachable!(),
        }
    }

    // A fresh copy immediately consumed by one indexed read cannot escape.
    // Require the actual builtin, a complete packed source and an own result
    // index. Otherwise a trap, coercion or inherited getter may observe it.
    pub(super) fn projected_copy(&self, operands: &[Value], key: &Value) -> Option<(Value, usize)> {
        let [Value::Object(source), Value::Object(callee), args @ ..] = operands else {
            return None;
        };
        let function = &self.objects[callee.0];
        let ObjectKind::Native(Native::ArrayMethod(method)) = function.kind else {
            return None;
        };
        if function.realm != self.intrinsics.id
            || self.call_depth >= self.limits.call_depth
            || self.allocation_profile.is_some()
        {
            return None;
        }
        let ObjectKind::Array(len) = self.objects[source.0].kind else {
            return None;
        };
        let values = self.packed_source(*source, i64::from(len))?;
        let Value::Number(index) = *key else {
            return None;
        };
        let i = index as usize;
        if i as f64 != index || i >= u32::MAX as usize {
            return None;
        }
        let len = values.len();
        let (value, size) = match method {
            Method::ToReversed => (values.get(len.checked_sub(i + 1)?)?, len),
            Method::ToSpliced => {
                let start = match args.first() {
                    None => 0,
                    Some(Value::Number(n)) => relative_index(integer_or_zero(*n), len as i64)
                        .clamp(0., len as f64)
                        as usize,
                    _ => return None,
                };
                let delete = match args.get(1) {
                    None if args.is_empty() => 0,
                    None => len - start,
                    Some(Value::Number(n)) => {
                        integer_or_zero(*n).clamp(0., (len - start) as f64) as usize
                    }
                    _ => return None,
                };
                let inserted = args.len().saturating_sub(2);
                let size = len - delete + inserted;
                if size > u32::MAX as usize || i >= size {
                    return None;
                }
                let value = if i < start {
                    &values[i]
                } else if i < start + inserted {
                    &args[2 + i - start]
                } else {
                    &values[i - inserted + delete]
                };
                (value, size)
            }
            _ => return None,
        };
        Some((value.clone(), size))
    }

    pub(super) fn charge_projected_copy(&mut self, size: usize) -> RuntimeResult<()> {
        // Match call_in_scope and copying_array_result. The virtual object
        // and its own properties consume the same allocation budget.
        self.schedule_mutation_observers()?;
        self.charge(1)?;
        self.allocate()?;
        self.charge(size)?;
        if self.limits.allocations.saturating_sub(self.allocations) < size {
            for _ in 0..size {
                self.allocate()?;
            }
        } else {
            self.allocations += size;
        }
        self.schedule_mutation_observers()
    }

    fn packed_source(&self, id: ObjectId, length: i64) -> Option<&[Value]> {
        let object = &self.objects[id.0];
        if matches!(object.kind, ObjectKind::Array(n) if i64::from(n) == length)
            && object.descriptors.is_empty()
            && let super::own_properties::OwnProperties::Dense(values) = &object.properties
            && values.len() == length as usize
        {
            Some(values)
        } else {
            None
        }
    }

    // Fresh arrays have default data attributes. Avoid storing a descriptor
    // and key for every index, but keep the normal property allocation budget.
    fn finish_packed_copy(&mut self, result: ObjectId, values: Vec<Value>) -> RuntimeResult<Value> {
        for _ in 0..values.len() {
            self.allocate()?;
            self.objects[result.0].charges += 1;
        }
        self.objects[result.0].properties =
            super::own_properties::OwnProperties::Dense(values.into());
        Ok(Value::Object(result))
    }

    fn copying_array_result(&mut self, length: i64) -> RuntimeResult<ObjectId> {
        // ArrayCreate checks its length before any source index is observed.
        let length = u32::try_from(length)
            .map_err(|_| Error::new(ErrorKind::Range, "invalid array length"))?;
        let result = self.object(ObjectKind::Array(length))?;
        self.charge(length as usize)?;
        Ok(result)
    }

    fn sorted_values(&mut self, values: Vec<Value>, compare: Value) -> RuntimeResult<Vec<Value>> {
        let default = compare == Value::Undefined;
        if !default && !self.callable(&compare) {
            return Err(Error::new(ErrorKind::Type, "array comparator is not callable").into());
        }
        let mut values = values;
        let mut scratch = values.clone();
        stable_sort(&mut values, &mut scratch, &mut |left, right| {
            self.charge(1)?;
            if matches!(right, Value::Undefined) {
                return Ok(true);
            }
            if matches!(left, Value::Undefined) {
                return Ok(false);
            }
            if default {
                let left = self.as_string(left.clone())?;
                let right = self.as_string(right.clone())?;
                self.charge(left.units().len().min(right.units().len()) / 16)?;
                return Ok(left <= right);
            }
            let compared = self.call(
                compare.clone(),
                Value::Undefined,
                vec![left.clone(), right.clone()],
            )?;
            Ok(!(self.as_number(compared)? > 0.0))
        })?;
        Ok(values)
    }

    fn search_array(
        &mut self,
        method: Method,
        object: ObjectId,
        length: i64,
        needle: Value,
        start: Option<Value>,
    ) -> RuntimeResult<Value> {
        let includes = matches!(method, Method::Includes);
        let missing = if includes {
            Value::Boolean(false)
        } else {
            Value::Number(-1.0)
        };
        if length == 0 {
            return Ok(missing);
        }
        let start = integer_or_zero(self.as_number(start.unwrap_or(Value::Undefined))?);
        let start = relative_index(start, length).clamp(0.0, length as f64) as i64;
        for index in start..length {
            self.charge(1)?;
            let key = index_key(index);
            if !includes && !self.has_property(object, &key)? {
                continue;
            }
            let value = self.read_property(&Value::Object(object), &key)?;
            if value == needle
                || includes
                    && matches!((&value, &needle), (Value::Number(a), Value::Number(b)) if a.is_nan() && b.is_nan())
            {
                return Ok(if includes {
                    Value::Boolean(true)
                } else {
                    Value::Number(index as f64)
                });
            }
        }
        Ok(missing)
    }

    fn last_index_of(
        &mut self,
        object: ObjectId,
        length: i64,
        needle: Value,
        start: Option<Value>,
    ) -> RuntimeResult<Value> {
        if length == 0 {
            return Ok(Value::Number(-1.0));
        }
        let mut index = match start {
            None | Some(Value::Undefined) => length - 1,
            Some(value) => {
                let start = integer_or_zero(self.as_number(value)?);
                let relative = if start < 0.0 {
                    length as f64 + start
                } else {
                    start
                };
                if relative < 0.0 {
                    return Ok(Value::Number(-1.0));
                }
                relative.min((length - 1) as f64) as i64
            }
        };
        while index >= 0 {
            self.charge(1)?;
            let key = index_key(index);
            if self.has_property(object, &key)? {
                let value = self.read_property(&Value::Object(object), &key)?;
                if value == needle {
                    return Ok(Value::Number(index as f64));
                }
            }
            index -= 1;
        }
        Ok(Value::Number(-1.0))
    }

    fn flat_array(&mut self, object: ObjectId, length: i64, depth: Value) -> RuntimeResult<Value> {
        let depth = match depth {
            Value::Undefined => 1.0,
            value => integer_or_zero(self.as_number(value)?),
        };
        self.flatten_array(object, length, depth, None)
    }

    fn flat_map_array(
        &mut self,
        object: ObjectId,
        length: i64,
        callback: Value,
        this_arg: Value,
    ) -> RuntimeResult<Value> {
        self.flatten_array(object, length, 1.0, Some((callback, this_arg)))
    }

    fn flatten_array(
        &mut self,
        object: ObjectId,
        length: i64,
        depth: f64,
        mapper: Option<(Value, Value)>,
    ) -> RuntimeResult<Value> {
        let output = self.array_species_create(object, 0)?;
        let mut next = 0_i64;
        // Explicit frames avoid consuming the native stack for cyclic input
        // and keep each write observable before the next indexed read.
        let mut frames = vec![(object, 0_i64, length, depth)];
        while let Some((source, index, end, depth)) = frames.pop() {
            if index >= end {
                continue;
            }
            self.charge(1)?;
            let top = frames.is_empty();
            frames.push((source, index + 1, end, depth));
            let key = index_key(index);
            if !self.has_property(source, &key)? {
                continue;
            }
            let mut value = self.read_property(&Value::Object(source), &key)?;
            if top && let Some((callback, this_arg)) = &mapper {
                value = self.call(
                    callback.clone(),
                    this_arg.clone(),
                    vec![value, Value::Number(index as f64), Value::Object(source)],
                )?;
            }
            if depth > 0.0
                && let Value::Object(id) = value
                && self.is_array_value(&value)?
            {
                if frames.len() >= self.limits.call_depth {
                    return Err(Error::new(ErrorKind::Limit, "array nesting limit exceeded").into());
                }
                frames.push((id, 0, self.array_like_length(id)?, depth - 1.0));
                continue;
            }
            if next >= 16_777_216 {
                return Err(Error::new(ErrorKind::Range, "flattened array is too large").into());
            }
            self.create_data_property(output, index_key(next), value)?;
            next += 1;
        }
        Ok(Value::Object(output))
    }

    fn array_from_values(&mut self, values: Vec<Value>) -> RuntimeResult<Value> {
        let length = u32::try_from(values.len())
            .map_err(|_| Error::new(ErrorKind::Range, "invalid array length"))?;
        let array = self.object(ObjectKind::Array(length))?;
        for (index, value) in values.into_iter().enumerate() {
            self.create_data_property(array, index_key(index as i64), value)?;
        }
        Ok(Value::Object(array))
    }

    fn visit_array(
        &mut self,
        method: Method,
        object: ObjectId,
        length: i64,
        callback: Value,
        this_arg: Value,
    ) -> RuntimeResult<Value> {
        use Method::{Any, Every, Filter, Find, FindIndex, FindLast, FindLastIndex, ForEach, Map};
        let visit_holes = matches!(method, Find | FindIndex | FindLast | FindLastIndex);
        let reverse = matches!(method, FindLast | FindLastIndex);
        let output = match method {
            Map => Some(self.array_species_create(object, length)?),
            Filter => Some(self.array_species_create(object, 0)?),
            _ => None,
        };
        let mut filtered = 0_i64;
        for offset in 0..length {
            self.charge(1)?;
            let index = if reverse { length - offset - 1 } else { offset };
            let key = index_key(index);
            if !visit_holes && !self.has_property(object, &key)? {
                continue;
            }
            let value = self.read_property(&Value::Object(object), &key)?;
            let result = self.call(
                callback.clone(),
                this_arg.clone(),
                vec![
                    value.clone(),
                    Value::Number(index as f64),
                    Value::Object(object),
                ],
            )?;
            match method {
                Find | FindLast if result.truthy() => return Ok(value),
                FindIndex | FindLastIndex if result.truthy() => {
                    return Ok(Value::Number(index as f64));
                }
                Any if result.truthy() => return Ok(Value::Boolean(true)),
                Every if !result.truthy() => return Ok(Value::Boolean(false)),
                Map => {
                    self.create_data_property(output.unwrap(), key, result)?;
                }
                Filter if result.truthy() => {
                    self.create_data_property(output.unwrap(), index_key(filtered), value)?;
                    filtered += 1;
                }
                _ => {}
            }
        }
        Ok(match method {
            FindIndex | FindLastIndex => Value::Number(-1.0),
            Any => Value::Boolean(false),
            Every => Value::Boolean(true),
            Map | Filter => Value::Object(output.unwrap()),
            Find | FindLast | ForEach => Value::Undefined,
            _ => unreachable!(),
        })
    }

    fn reduce_array(
        &mut self,
        method: Method,
        object: ObjectId,
        length: i64,
        callback: Value,
        mut accumulator: Option<Value>,
    ) -> RuntimeResult<Value> {
        let reverse = matches!(method, Method::ReduceRight);
        for offset in 0..length {
            self.charge(1)?;
            let index = if reverse { length - offset - 1 } else { offset };
            let key = index_key(index);
            if !self.has_property(object, &key)? {
                continue;
            }
            let value = self.read_property(&Value::Object(object), &key)?;
            accumulator = Some(match accumulator {
                Some(acc) => self.call(
                    callback.clone(),
                    Value::Undefined,
                    vec![
                        acc,
                        value,
                        Value::Number(index as f64),
                        Value::Object(object),
                    ],
                )?,
                None => value,
            });
        }
        accumulator.ok_or_else(|| {
            Error::new(
                ErrorKind::Type,
                "reduce requires an initial value for an empty array",
            )
            .into()
        })
    }
}

pub(super) fn stable_sort(
    values: &mut [Value],
    scratch: &mut [Value],
    before: &mut impl FnMut(&Value, &Value) -> RuntimeResult<bool>,
) -> RuntimeResult<()> {
    if values.len() < 2 {
        return Ok(());
    }
    let middle = values.len() / 2;
    let (left, right) = values.split_at_mut(middle);
    let (left_scratch, right_scratch) = scratch.split_at_mut(middle);
    stable_sort(left, left_scratch, before)?;
    stable_sort(right, right_scratch, before)?;
    let mut left = left.iter();
    let mut right = right.iter();
    let mut a = left.next();
    let mut b = right.next();
    for slot in scratch.iter_mut() {
        let take_left = match (a, b) {
            (Some(a), Some(b)) => before(a, b)?,
            _ => a.is_some(),
        };
        if take_left {
            slot.clone_from(a.unwrap());
            a = left.next();
        } else {
            slot.clone_from(b.unwrap());
            b = right.next();
        }
    }
    values.clone_from_slice(scratch);
    Ok(())
}

fn index_key(index: i64) -> PropertyKey {
    if let Ok(index) = usize::try_from(index) {
        PropertyKey::index(index)
    } else {
        index.to_string().as_str().into()
    }
}

fn integer_or_zero(number: f64) -> f64 {
    if number.is_nan() { 0.0 } else { number.trunc() }
}

fn relative_index(index: f64, length: i64) -> f64 {
    if index < 0.0 {
        length as f64 + index
    } else {
        index
    }
}
