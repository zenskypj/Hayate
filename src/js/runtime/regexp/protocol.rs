//! Observable RegExp protocols. Use the contiguous string matcher when no
//! script can observe the intermediate match objects, and RegExpExec for
//! custom matchers, accessors and species constructors.

use super::*;

fn advance(text: &JsString, index: usize, unicode: bool) -> usize {
    if unicode
        && matches!(
            text.units().get(index..index.saturating_add(2)),
            Some([0xd800..=0xdbff, 0xdc00..=0xdfff])
        )
    {
        index + 2
    } else {
        index.saturating_add(1)
    }
}

impl Realm {
    // Inspect the descriptor without evaluating an exec getter. If it is
    // observable, the generic path performs Get at the prescribed time.
    fn native_regexp_exec(&self, prototype: ObjectId) -> bool {
        let object = &self.objects[prototype.0];
        let key = &*EXEC;
        !object
            .descriptors
            .get(key)
            .is_some_and(Attributes::is_accessor)
            && matches!(object.properties.get(key), Some(Value::Object(id))
                if self.objects[id.0].realm == self.intrinsics.id &&
                matches!(self.objects[id.0].kind, ObjectKind::Native(Native::RegExp(Method::Exec))))
    }

    pub(super) fn native_matcher(&self, id: ObjectId, flags: &str) -> Option<Arc<Pattern>> {
        let object = &self.objects[id.0];
        if let ObjectKind::RegExp { pattern, .. } = &object.kind
            && pattern.flags == flags
            && let Some(prototype) = object.prototype
            && Some(prototype) == self.intrinsics.regexp_prototype
            && object.properties.len() == 1
            && matches!(object.properties.get(&LAST_INDEX), Some(Value::Number(_)))
            && self.native_regexp_exec(prototype)
            && pattern.matching.is_some()
        {
            return Some(pattern.clone());
        }
        None
    }

    pub(super) fn replace_protocol(
        &mut self,
        id: ObjectId,
        input: Value,
        replacement: Value,
    ) -> RuntimeResult<Value> {
        let receiver = Value::Object(id);
        let text = self.as_string(input)?;
        let replacement = self.prepare_replacement(replacement)?;
        let flags = self.read_property(&receiver, &FLAGS)?;
        let flags = self.as_string(flags)?.to_string_lossy();
        if let Some(pattern) = self.native_matcher(id, &flags) {
            return self.replace_regexp(id, &pattern, text, replacement);
        }
        let global = flags.contains('g');
        let unicode = flags.contains(['u', 'v']);
        if global {
            self.assign_property_checked(id, LAST_INDEX.clone(), Value::Number(0.0), true)?;
        }
        let mark = self.gc_root_mark();
        let result = (|| {
            let mut results = Vec::new();
            loop {
                self.charge(1)?;
                let value = self.regexp_exec(receiver.clone(), text.clone())?;
                let Value::Object(found) = value else { break };
                if results.len() >= self.limits.value_units() {
                    return Err(Error::new(ErrorKind::Limit, "too many replacement matches").into());
                }
                self.gc_protect(value.clone());
                results.push(found);
                if !global {
                    break;
                }
                let matched = self.read_property(&value, &PropertyKey::index(0))?;
                let matched = self.as_string(matched)?;
                self.advance_empty_match(id, &text, &matched, unicode)?;
            }
            self.replace_exec_results(text, replacement, &results)
        })();
        self.gc_release(mark);
        result
    }

    pub(super) fn split_protocol(
        &mut self,
        id: ObjectId,
        input: Value,
        limit: Value,
    ) -> RuntimeResult<Value> {
        let receiver = Value::Object(id);
        let text = self.as_string(input)?;
        let constructor = self.regexp_species(&receiver)?;
        let flags = self.read_property(&receiver, &FLAGS)?;
        let flags = self.as_string(flags)?;
        let flags_text = flags.to_string_lossy();
        let unicode = flags_text.contains(['u', 'v']);
        let object = &self.objects[id.0];
        if let ObjectKind::RegExp { pattern, .. } = &object.kind
            && constructor == Value::Object(self.intrinsics.regexp_constructor.unwrap())
            && pattern.flags == flags_text
            && !matches!(limit, Value::Object(_))
            && object.prototype == self.intrinsics.regexp_prototype
            && let Some(prototype) = object.prototype
            && self.native_regexp_exec(prototype)
            && pattern.matching.is_some()
        {
            // The implicit sticky clone is unobservable only if its IsRegExp
            // lookup (including Symbol.match) cannot invoke a getter.
            let key = self.symbol_key(WellKnown::Match);
            let proto = &self.objects[prototype.0];
            if !object
                .descriptors
                .get(&key)
                .is_some_and(Attributes::is_accessor)
                && !proto
                    .descriptors
                    .get(&key)
                    .is_some_and(Attributes::is_accessor)
                && proto.properties.contains_key(&key)
            {
                let pattern = pattern.clone();
                let limit = self.split_limit(limit)?;
                return self.split_regexp(
                    pattern.matching.as_ref().unwrap(),
                    text,
                    pattern.encoding,
                    limit,
                );
            }
        }
        let new_flags = if flags_text.contains('y') {
            flags
        } else {
            if flags.units().len() >= self.string_units {
                return Err(Error::new(ErrorKind::Limit, "RegExp flags too long").into());
            }
            let mut units = flags.units().to_vec();
            units.push(b'y' as u16);
            JsString::from_units(units)
        };
        let splitter = self.construct(constructor, vec![receiver, Value::String(new_flags)])?;
        let Value::Object(splitter_id) = splitter else {
            return Err(Error::new(ErrorKind::Type, "RegExp species returned a primitive").into());
        };
        let limit = self.split_limit(limit)?;
        if limit == 0 {
            return self.array_values(std::iter::empty());
        }
        if text.units().is_empty() {
            let result = self.regexp_exec(splitter, text.clone())?;
            return self.array_values(
                (result == Value::Null)
                    .then_some(Value::String(text))
                    .into_iter(),
            );
        }
        let mark = self.gc_root_mark();
        self.gc_protect(splitter.clone());
        let result = (|| {
            let mut parts = Vec::new();
            let (mut start, mut cursor, mut copied) = (0, 0, 0usize);
            let units = text.units();
            while cursor < units.len() {
                self.charge(1)?;
                self.assign_property_checked(
                    splitter_id,
                    LAST_INDEX.clone(),
                    Value::Number(cursor as f64),
                    true,
                )?;
                let hit = self.regexp_exec(splitter.clone(), text.clone())?;
                if let Value::Object(result) = hit {
                    let last = self.read_property(&splitter, &LAST_INDEX)?;
                    let end = (self.as_number(last)? as usize).min(units.len());
                    if end != start {
                        // A custom exec can move lastIndex backwards and have
                        // the same (possibly large) slice copied repeatedly.
                        copied = copied.saturating_add(cursor - start);
                        if copied > self.string_units || parts.len() >= self.limits.value_units() {
                            return Err(
                                Error::new(ErrorKind::Limit, "split result too large").into()
                            );
                        }
                        parts.push(Value::String(JsString::from_slice(&units[start..cursor])));
                        if parts.len() == limit {
                            return self.array_values(parts.into_iter());
                        }
                        let length =
                            usize::try_from(self.array_like_length(result)?).unwrap_or(usize::MAX);
                        for i in 1..length {
                            self.charge(1)?;
                            if parts.len() >= self.limits.value_units() {
                                return Err(Error::new(
                                    ErrorKind::Limit,
                                    "too many split captures",
                                )
                                .into());
                            }
                            let value = self.read_property(&hit, &PropertyKey::index(i))?;
                            if matches!(value, Value::Object(_)) {
                                self.gc_protect(value.clone());
                            }
                            parts.push(value);
                            if parts.len() == limit {
                                return self.array_values(parts.into_iter());
                            }
                        }
                        start = end;
                        cursor = end;
                        continue;
                    }
                }
                cursor = advance(&text, cursor, unicode);
            }
            if copied.saturating_add(units.len() - start) > self.string_units
                || parts.len() >= self.limits.value_units()
            {
                return Err(Error::new(ErrorKind::Limit, "split result too large").into());
            }
            parts.push(Value::String(JsString::from_slice(&units[start..])));
            self.array_values(parts.into_iter())
        })();
        self.gc_release(mark);
        result
    }

    pub(in crate::js::runtime) fn advance_empty_match(
        &mut self,
        matcher: ObjectId,
        text: &JsString,
        matched: &JsString,
        unicode: bool,
    ) -> RuntimeResult<()> {
        if matched.units().is_empty() {
            let index = self.read_property(&Value::Object(matcher), &LAST_INDEX)?;
            let index = self.as_number(index)?.clamp(0.0, 9_007_199_254_740_991.0) as usize;
            self.assign_property_checked(
                matcher,
                LAST_INDEX.clone(),
                Value::Number(advance(text, index, unicode) as f64),
                true,
            )?;
        }
        Ok(())
    }
}
