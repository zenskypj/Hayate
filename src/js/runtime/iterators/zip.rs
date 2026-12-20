//! Joint iteration for Iterator.zip and Iterator.zipKeyed.
//! https://tc39.es/proposal-joint-iteration/
use super::{
    HelperKind, HelperState, Iterator, ObjectKind, Realm, RuntimeResult, Value, iterator_error,
};
use crate::js::runtime::{Error, ErrorKind, Fault, PropertyKey, gc::Mark};

#[derive(Debug, PartialEq)]
enum Mode {
    Shortest,
    Longest,
    Strict,
}

#[derive(Debug)]
pub(super) struct State {
    mode: Mode,
    // Exhausted sources keep their position for padding, but are not closed.
    active: Vec<Option<Iterator>>,
    padding: Vec<Value>,
    keys: Option<Vec<PropertyKey>>,
}

impl State {
    pub(super) fn trace(&self, mark: &mut Mark) {
        for source in self.active.iter().flatten() {
            mark.object(source.object);
            mark.value(&source.next);
        }
        for value in &self.padding {
            mark.value(value);
        }
        for key in self.keys.iter().flatten() {
            mark.property_key(key);
        }
    }

    pub(super) fn close<T>(
        &mut self,
        realm: &mut Realm,
        mut result: RuntimeResult<T>,
    ) -> RuntimeResult<T> {
        // IteratorCloseAll closes in reverse order. An existing throw wins
        // over a user-defined return() error, but host limits always escape.
        for source in self.active.drain(..).rev().flatten() {
            if let Err(fault) = source.close(realm) {
                if matches!(&fault, Fault::Error(err) if err.kind == ErrorKind::Limit) {
                    return Err(fault);
                }
                if result.is_ok() {
                    result = Err(fault);
                }
            }
        }
        result
    }

    fn add(&mut self, realm: &mut Realm, value: Value) -> RuntimeResult<()> {
        let source = realm.flattenable_iterator(value, false)?;
        self.active.push(Some(source));
        Ok(())
    }

    fn collect(&mut self, realm: &mut Realm, input: Value, padding: Value) -> RuntimeResult<()> {
        let Value::Object(id) = input else {
            return Err(iterator_error());
        };
        if self.keys.is_some() {
            for key in realm.own_keys(id, false)? {
                if realm.own_property_enumerability(id, &key)? != Some(true) {
                    continue;
                }
                let value = realm.read_property(&input, &key)?;
                if value != Value::Undefined {
                    self.add(realm, value)?;
                    self.keys.as_mut().unwrap().push(key);
                }
            }
        } else {
            let mut outer = realm.iterate(input)?;
            while let Some(value) = outer.next(realm)? {
                if let Err(fault) = self.add(realm, value) {
                    // Close inner iterators first, then the outer iterator.
                    let result: RuntimeResult<()> = self.close(realm, Err(fault));
                    return outer.close_abrupt(realm, result.unwrap_err());
                }
            }
        }
        if self.mode == Mode::Longest {
            if padding == Value::Undefined {
                self.padding.resize(self.active.len(), Value::Undefined);
            } else if let Some(keys) = &self.keys {
                for key in keys {
                    self.padding.push(realm.read_property(&padding, key)?);
                }
            } else {
                let mut source = realm.iterate(padding)?;
                for _ in 0..self.active.len() {
                    let Some(value) = source.next(realm)? else {
                        self.padding.resize(self.active.len(), Value::Undefined);
                        return Ok(());
                    };
                    self.padding.push(value);
                }
                source.close(realm)?;
            }
        }
        Ok(())
    }

    pub(super) fn next(&mut self, realm: &mut Realm) -> RuntimeResult<Option<Value>> {
        let mut values = Vec::with_capacity(self.active.len());
        let mut any = false;
        let mut finished = false;
        for i in 0..self.active.len() {
            let Some(mut source) = self.active[i].take() else {
                values.push(self.padding[i].clone());
                continue;
            };
            let value = match source.next(realm) {
                Ok(value) => value,
                Err(fault) => return self.close(realm, Err(fault)),
            };
            if let Some(value) = value {
                self.active[i] = Some(source);
                if finished {
                    return self.mismatch(realm);
                }
                values.push(value);
                any = true;
            } else {
                match self.mode {
                    Mode::Shortest => {
                        self.close(realm, Ok(()))?;
                        return Ok(None);
                    }
                    Mode::Strict if any => return self.mismatch(realm),
                    Mode::Strict => finished = true,
                    Mode::Longest => values.push(self.padding[i].clone()),
                }
            }
        }
        if !any {
            return Ok(None);
        }
        if let Some(keys) = &self.keys {
            let output = realm.object(ObjectKind::Ordinary)?;
            realm.objects[output.0].prototype = None;
            for (key, value) in keys.iter().cloned().zip(values) {
                realm.create_data_property(output, key, value)?;
            }
            Ok(Some(Value::Object(output)))
        } else {
            realm.array_values(values.into_iter()).map(Some)
        }
    }

    fn mismatch(&mut self, realm: &mut Realm) -> RuntimeResult<Option<Value>> {
        let error = Error::new(
            ErrorKind::Type,
            "iterators have different lengths in strict mode",
        );
        self.close(realm, Err(error.into()))
    }
}

impl Realm {
    pub(super) fn iterator_zip(&mut self, args: Vec<Value>, keyed: bool) -> RuntimeResult<Value> {
        let mut args = args.into_iter();
        let Some(input @ Value::Object(_)) = args.next() else {
            return Err(iterator_error());
        };
        let options = args.next().unwrap_or(Value::Undefined);
        let mut mode = Mode::Shortest;
        let mut padding = Value::Undefined;
        if options != Value::Undefined {
            if !matches!(options, Value::Object(_)) {
                return Err(iterator_error());
            }
            mode = match self.read_property(&options, &"mode".into())? {
                Value::Undefined => Mode::Shortest,
                Value::String(name) => match name.to_string_lossy().as_str() {
                    "longest" => Mode::Longest,
                    "shortest" => Mode::Shortest,
                    "strict" => Mode::Strict,
                    _ => return Err(iterator_error()),
                },
                _ => return Err(iterator_error()),
            };
            if mode == Mode::Longest {
                padding = self.read_property(&options, &"padding".into())?;
                if !matches!(padding, Value::Undefined | Value::Object(_)) {
                    return Err(iterator_error());
                }
            }
        }
        let mut zip = State {
            mode,
            active: Vec::new(),
            keys: keyed.then(Vec::new),
            padding: Vec::new(),
        };
        if let Err(fault) = zip.collect(self, input, padding) {
            return zip.close(self, Err(fault));
        }
        let mut state = HelperState::new(HelperKind::Zip);
        state.zip = Some(Box::new(zip));
        self.make_helper(state)
    }
}
