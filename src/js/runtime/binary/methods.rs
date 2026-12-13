//! Typed array algorithms use the view's internal length and element type,
//! independent of shadowing properties and the generic Array methods.
use super::super::{array_methods::stable_sort, iterators::Method as IteratorMethod};
use super::{
    Error, ErrorKind, Method, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value, View,
    relative,
};

#[derive(Clone, Copy, Debug)]
pub(in crate::js::runtime) enum Operation {
    At,
    Includes,
    LastIndexOf,
    Join,
    ToLocaleString,
    Iterator(IteratorMethod),
    Map,
    Filter,
    Every,
    Any,
    ForEach,
    Find,
    FindIndex,
    FindLast,
    FindLastIndex,
    Reduce,
    ReduceRight,
    Slice,
    Reverse,
    ToReversed,
    With,
    Sort,
    ToSorted,
}

impl Realm {
    pub(super) fn install_view_methods(&mut self, prototype: ObjectId) {
        use Operation::*;
        for (name, length, op) in [
            ("at", 1, At),
            ("includes", 1, Includes),
            ("lastIndexOf", 1, LastIndexOf),
            ("join", 1, Join),
            ("toLocaleString", 0, ToLocaleString),
            ("entries", 0, Iterator(IteratorMethod::ArrayEntries)),
            ("keys", 0, Iterator(IteratorMethod::ArrayKeys)),
            ("values", 0, Iterator(IteratorMethod::ArrayValues)),
            ("map", 1, Map),
            ("filter", 1, Filter),
            ("every", 1, Every),
            ("some", 1, Any),
            ("forEach", 1, ForEach),
            ("find", 1, Find),
            ("findIndex", 1, FindIndex),
            ("findLast", 1, FindLast),
            ("findLastIndex", 1, FindLastIndex),
            ("reduce", 1, Reduce),
            ("reduceRight", 1, ReduceRight),
            ("slice", 2, Slice),
            ("reverse", 0, Reverse),
            ("toReversed", 0, ToReversed),
            ("with", 2, With),
            ("sort", 1, Sort),
            ("toSorted", 1, ToSorted),
        ] {
            let function =
                self.function_builtin(name, length, Native::TypedArray(Method::Operation(op)));
            self.install_builtin_method(prototype, name, function);
            if name == "values" {
                self.install_iterator_alias(prototype, function);
            }
        }
        if let Some(Value::Object(to_string)) =
            self.own_property(self.intrinsics.array_prototype.unwrap(), &"toString".into())
        {
            self.install_builtin_method(prototype, "toString", to_string);
        }
    }

    // A subarray shares the buffer by default. Other species constructors
    // take a single length and must return at least that many elements.
    pub(super) fn typed_species(
        &mut self,
        id: ObjectId,
        view: View,
        length: usize,
        offset: Option<usize>,
    ) -> RuntimeResult<(Value, View)> {
        let species = self.binary_species(id)?;
        let result = if species.nullish() {
            if let Some(offset) = offset {
                self.require_view(View {
                    offset,
                    length,
                    ..view
                })?;
                self.byte_view(View {
                    offset,
                    length,
                    ..view
                })?
            } else {
                self.new_typed_like(view, length)?
            }
        } else {
            let mut args = Vec::new();
            if let Some(offset) = offset {
                args.push(Value::Object(view.buffer));
                args.push(Value::Number(offset as f64));
            }
            if offset.is_none() || !view.tracking {
                args.push(Value::Number(length as f64));
            }
            self.construct(species, args)?
        };
        let target =
            self.validate_typed_result(&result, if offset.is_some() { 0 } else { length })?;
        if offset.is_none() {
            self.require_mutable_buffer(target.buffer)?;
        }
        if target.element.bigint() != view.element.bigint() {
            return Err(Error::new(ErrorKind::Type, "incompatible typed array species").into());
        }
        Ok((result, target))
    }

    fn new_typed_like(&mut self, view: View, length: usize) -> RuntimeResult<Value> {
        let buffer = self.array_buffer(vec![0; length * view.element.size()])?;
        self.byte_view(View {
            buffer,
            offset: 0,
            length,
            tracking: false,
            element: view.element,
        })
    }

    fn view_item(&self, view: View, index: usize) -> Value {
        self.typed_element(view, index).unwrap_or(Value::Undefined)
    }

    pub(super) fn view_operation(
        &mut self,
        op: Operation,
        id: ObjectId,
        view: View,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        use Operation::*;
        if matches!(op, Reverse | Sort) {
            self.require_mutable_buffer(view.buffer)?;
        }
        let len = view.length;
        let receiver = Value::Object(id);
        let first = args.first().cloned().unwrap_or(Value::Undefined);
        let second = args.get(1).cloned().unwrap_or(Value::Undefined);
        match op {
            Iterator(method) => self.iterator_native(method, receiver, args),
            Join => self.join_array(id, len as i64, first),
            ToLocaleString => self.array_locale_string(id, len, first, second),
            At | With => {
                let n = self.as_number(first)?.trunc();
                let index = if n.is_nan() {
                    0.0
                } else if n < 0.0 {
                    len as f64 + n
                } else {
                    n
                };
                if matches!(op, At) {
                    return Ok(if index < 0.0 {
                        Value::Undefined
                    } else {
                        self.view_item(view, index as usize)
                    });
                }
                let replacement = view.element.encode(self, second)?;
                if index < 0.0 || index >= self.view_length(view) as f64 {
                    return Err(Error::new(ErrorKind::Range, "invalid typed array index").into());
                }
                self.charge(1 + len / 8)?;
                let size = view.element.size();
                let source = self.view_bytes(self.require_view(view)?);
                let mut bytes = source[..source.len().min(len * size)].to_vec();
                if bytes.len() < len * size {
                    let missing = view.element.encode(self, Value::Undefined)?;
                    while bytes.len() < len * size {
                        bytes.extend_from_slice(&missing[..size]);
                    }
                }
                if index < len as f64 {
                    let start = index as usize * size;
                    bytes[start..start + size].copy_from_slice(&replacement[..size]);
                }
                let buffer = self.array_buffer(bytes)?;
                self.byte_view(View {
                    buffer,
                    offset: 0,
                    tracking: false,
                    ..view
                })
            }
            Includes | LastIndexOf => {
                let last = matches!(op, LastIndexOf);
                let miss = if last {
                    Value::Number(-1.0)
                } else {
                    Value::Boolean(false)
                };
                if len == 0 {
                    return Ok(miss);
                }
                let n = if last && args.len() < 2 {
                    len as f64 - 1.0
                } else {
                    self.as_number(second)?.trunc()
                };
                let n = if n.is_nan() {
                    0.0
                } else if n < 0.0 {
                    len as f64 + n
                } else {
                    n
                };
                if last && n < 0.0 {
                    return Ok(miss);
                }
                // fromIndex may have shrunk the backing store. lastIndexOf
                // skips missing indices, while includes visits them as undefined.
                let start = if last {
                    let available = len.min(self.view_length(view));
                    if available == 0 {
                        return Ok(miss);
                    }
                    (n as usize).min(available - 1)
                } else {
                    n as usize
                };
                let count = if last {
                    start + 1
                } else {
                    len.saturating_sub(start)
                };
                for step in 0..count {
                    self.charge(1)?;
                    let i = if last { start - step } else { start + step };
                    let Some(value) = self.typed_element(view, i) else {
                        return Ok(if !last && first == Value::Undefined {
                            Value::Boolean(true)
                        } else {
                            miss
                        });
                    };
                    if first == value
                        || (!last
                            && matches!((&first,value),(Value::Number(a),Value::Number(b)) if a.is_nan()&&b.is_nan()))
                    {
                        return Ok(if last {
                            Value::Number(i as f64)
                        } else {
                            Value::Boolean(true)
                        });
                    }
                }
                Ok(miss)
            }
            Slice => {
                let start = relative(self.as_number(first)?, len);
                let end = if second == Value::Undefined {
                    len
                } else {
                    relative(self.as_number(second)?, len)
                };
                let count = end.saturating_sub(start);
                let (result, target) = self.typed_species(id, view, count, None)?;
                if count > 0 {
                    let end = end.min(self.require_view(view)?.length);
                    let count = end.saturating_sub(start);
                    if count == 0 {
                        return Ok(result);
                    }
                    self.charge(count)?;
                    if target.element == view.element {
                        let size = view.element.size();
                        let from = view.offset + start * size;
                        let to = target.offset;
                        let n = count * size;
                        let alias = view.buffer == target.buffer
                            || matches!(
                                (&self.objects[view.buffer.0].kind, &self.objects[target.buffer.0].kind),
                                (ObjectKind::SharedArrayBuffer(a), ObjectKind::SharedArrayBuffer(b)) if std::sync::Arc::ptr_eq(a,b)
                            );
                        if alias && to > from && to < from + n {
                            // TypedArray.prototype.slice performs forward byte
                            // copies even when species returns an overlapping view.
                            match &mut self.objects[view.buffer.0].kind {
                                ObjectKind::ArrayBuffer(bytes) => {
                                    for i in 0..n {
                                        bytes[to + i] = bytes[from + i];
                                    }
                                }
                                ObjectKind::SharedArrayBuffer(store) => {
                                    let mut byte = [0];
                                    for i in 0..n {
                                        store.read(from + i, &mut byte);
                                        store.write(to + i, &byte);
                                    }
                                }
                                _ => unreachable!("validated buffers"),
                            }
                        } else {
                            let bytes = self.view_bytes(self.require_view(view)?)
                                [start * size..end * size]
                                .to_vec();
                            self.write_view_bytes(target, 0, &bytes);
                        }
                    } else {
                        for i in 0..count {
                            self.write_typed_element(target, i, self.view_item(view, start + i))?;
                        }
                    }
                }
                Ok(result)
            }
            Reverse | ToReversed => {
                self.charge(1 + len / 8)?;
                let size = view.element.size();
                if matches!(op, Reverse) {
                    if let super::ObjectKind::SharedArrayBuffer(store) =
                        &self.objects[view.buffer.0].kind
                    {
                        let mut left = [0; 8];
                        let mut right = [0; 8];
                        for i in 0..len / 2 {
                            let a = view.offset + i * size;
                            let b = view.offset + (len - i - 1) * size;
                            store.read(a, &mut left[..size]);
                            store.read(b, &mut right[..size]);
                            store.write(a, &right[..size]);
                            store.write(b, &left[..size]);
                        }
                        return Ok(receiver);
                    }
                    let bytes = self.byte_view_mut(view);
                    for i in 0..len / 2 {
                        let (left, right) = bytes.split_at_mut((len - i - 1) * size);
                        left[i * size..(i + 1) * size].swap_with_slice(&mut right[..size]);
                    }
                    Ok(receiver)
                } else {
                    let mut bytes = Vec::with_capacity(view.byte_length());
                    for item in self.view_bytes(view).rchunks_exact(size) {
                        bytes.extend_from_slice(item);
                    }
                    let buffer = self.array_buffer(bytes)?;
                    self.byte_view(View {
                        buffer,
                        offset: 0,
                        tracking: false,
                        ..view
                    })
                }
            }
            Sort | ToSorted => {
                if first != Value::Undefined && !self.callable(&first) {
                    return Err(Error::new(ErrorKind::Type, "invalid comparator").into());
                }
                self.charge(len)?;
                let result = if matches!(op, Sort) {
                    receiver
                } else {
                    self.new_typed_like(view, len)?
                };
                let target = self.validate_typed_result(&result, len)?;
                let mut values: Vec<_> = (0..len).map(|i| self.view_item(view, i)).collect();
                let mut scratch = values.clone();
                stable_sort(&mut values, &mut scratch, &mut |a, b| {
                    self.charge(1)?;
                    if first != Value::Undefined {
                        let n =
                            self.call(first.clone(), Value::Undefined, vec![a.clone(), b.clone()])?;
                        return Ok(!(self.as_number(n)? > 0.0));
                    }
                    Ok(match (a, b) {
                        (Value::Number(x), Value::Number(y)) => {
                            y.is_nan() || (!x.is_nan() && !x.total_cmp(y).is_gt())
                        }
                        (Value::BigInt(x), Value::BigInt(y)) => !x.cmp(y).is_gt(),
                        _ => unreachable!(),
                    })
                })?;
                for (i, value) in values.into_iter().enumerate() {
                    self.write_typed_element(target, i, value)?;
                }
                Ok(result)
            }
            _ => self.view_callback(op, id, view, first, args.get(1).cloned()),
        }
    }

    fn view_callback(
        &mut self,
        op: Operation,
        id: ObjectId,
        view: View,
        callback: Value,
        arg: Option<Value>,
    ) -> RuntimeResult<Value> {
        use Operation::*;
        if !self.callable(&callback) {
            return Err(Error::new(ErrorKind::Type, "expected callback").into());
        }
        let reverse = matches!(op, ReduceRight | FindLast | FindLastIndex);
        let mapped = if matches!(op, Map) {
            Some(self.typed_species(id, view, view.length, None)?)
        } else {
            None
        };
        let mut kept = Vec::new();
        let this = arg.clone().unwrap_or(Value::Undefined);
        let mut acc = arg;
        for offset in 0..view.length {
            self.charge(1)?;
            let i = if reverse {
                view.length - 1 - offset
            } else {
                offset
            };
            let index = Value::Number(i as f64);
            let value = self.view_item(view, i);
            if matches!(op, Reduce | ReduceRight) {
                acc = Some(match acc {
                    Some(previous) => self.call(
                        callback.clone(),
                        Value::Undefined,
                        vec![previous, value, index, Value::Object(id)],
                    )?,
                    None => value,
                });
                continue;
            }
            let result = self.call(
                callback.clone(),
                this.clone(),
                vec![value.clone(), index.clone(), Value::Object(id)],
            )?;
            match op {
                Map => self.write_typed_element(mapped.as_ref().unwrap().1, i, result)?,
                Filter if result.truthy() => kept.push(value),
                Every if !result.truthy() => return Ok(Value::Boolean(false)),
                Any if result.truthy() => return Ok(Value::Boolean(true)),
                Find | FindLast if result.truthy() => return Ok(value),
                FindIndex | FindLastIndex if result.truthy() => return Ok(index),
                _ => {}
            }
        }
        match op {
            Map => Ok(mapped.unwrap().0),
            Filter => {
                let (result, target) = self.typed_species(id, view, kept.len(), None)?;
                for (i, value) in kept.into_iter().enumerate() {
                    self.write_typed_element(target, i, value)?;
                }
                Ok(result)
            }
            Every => Ok(Value::Boolean(true)),
            Any => Ok(Value::Boolean(false)),
            FindIndex | FindLastIndex => Ok(Value::Number(-1.0)),
            Reduce | ReduceRight => {
                acc.ok_or_else(|| Error::new(ErrorKind::Type, "missing initial value").into())
            }
            _ => Ok(Value::Undefined),
        }
    }
}
