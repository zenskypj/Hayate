//! Legacy RegExp state is scoped to a realm. Retain the input once and
//! materialize substrings only if a script reads a legacy accessor.

use super::*;

#[derive(Clone, Copy, Debug)]
pub(in crate::js::runtime) enum LegacyProperty {
    Input,
    Capture(usize),
    LastParen,
    LeftContext,
    RightContext,
}

pub(in crate::js::runtime) struct LegacyMatch {
    text: JsString,
    input: Option<JsString>,
    captures: [(usize, usize); 10],
    last_paren: (usize, usize),
    valid: bool,
}

impl LegacyMatch {
    fn empty() -> Self {
        Self {
            text: JsString::from_slice(&[]),
            input: None,
            captures: [(0, 0); 10],
            last_paren: (0, 0),
            valid: true,
        }
    }

    fn record(&mut self, text: &JsString, count: usize, at: impl Fn(usize) -> (usize, usize)) {
        self.valid = true;
        self.text = text.clone();
        self.input = None;
        let saved = count.min(self.captures.len());
        for (index, slot) in self.captures[..saved].iter_mut().enumerate() {
            *slot = at(index);
        }
        self.captures[saved..].fill((0, 0));
        self.last_paren = if count == 1 {
            (0, 0)
        } else if count <= self.captures.len() {
            self.captures[count - 1]
        } else {
            at(count - 1)
        };
    }

    fn get(&self, prop: LegacyProperty) -> RuntimeResult<Value> {
        if matches!(prop, LegacyProperty::Input)
            && let Some(input) = &self.input
        {
            return Ok(Value::String(input.clone()));
        }
        if !self.valid {
            return Err(Error::new(ErrorKind::Type, "invalidated RegExp match").into());
        }
        let (start, end) = match prop {
            LegacyProperty::Input => return Ok(Value::String(self.text.clone())),
            LegacyProperty::LastParen => self.last_paren,
            LegacyProperty::LeftContext => (0, self.captures[0].0),
            LegacyProperty::RightContext => (self.captures[0].1, self.text.units().len()),
            LegacyProperty::Capture(index) => self.captures[index],
        };
        Ok(Value::String(JsString::from_slice(
            &self.text.units()[start..end],
        )))
    }
}

impl Realm {
    pub(super) fn install_regexp_legacy(&mut self, constructor: ObjectId) {
        use LegacyProperty::*;
        for (prop, names) in [
            (Input, ["input", "$_"]),
            (Capture(0), ["lastMatch", "$&"]),
            (LastParen, ["lastParen", "$+"]),
            (LeftContext, ["leftContext", "$`"]),
            (RightContext, ["rightContext", "$'"]),
        ] {
            for name in names {
                let method = Method::Legacy(prop);
                if matches!(prop, Input) {
                    let get =
                        self.function_builtin(&format!("get {name}"), 0, Native::RegExp(method));
                    let set = self.function_builtin(
                        &format!("set {name}"),
                        1,
                        Native::RegExp(Method::SetInput),
                    );
                    let mut desc = Attributes::accessor(Value::Object(get), Value::Object(set));
                    desc.enumerable = false;
                    self.symbol_property(constructor, name.into(), Value::Undefined, desc);
                } else {
                    self.regexp_getter(constructor, name.into(), name, method);
                }
            }
        }
        for index in 1..=9 {
            let name = format!("${index}");
            self.regexp_getter(
                constructor,
                name.as_str().into(),
                &name,
                Method::Legacy(Capture(index)),
            );
        }
    }

    fn legacy_match(&mut self) -> &mut LegacyMatch {
        self.intrinsics
            .regexp_match
            .get_or_insert_with(|| Box::new(LegacyMatch::empty()))
    }

    pub(super) fn regexp_legacy(
        &mut self,
        method: Method,
        receiver: Value,
        input: Value,
    ) -> RuntimeResult<Value> {
        if receiver != Value::Object(self.intrinsics.regexp_constructor.unwrap()) {
            return Err(Error::new(ErrorKind::Type, "expected the RegExp constructor").into());
        }
        if let Method::Legacy(prop) = method {
            return self.legacy_match().get(prop);
        }
        let input = self.as_string(input)?;
        self.legacy_match().input = Some(input);
        Ok(Value::Undefined)
    }

    fn legacy_match_for(&mut self, id: ObjectId) -> Option<&mut LegacyMatch> {
        let object = &self.objects[id.0];
        if object.realm != self.intrinsics.id {
            return None;
        }
        if matches!(object.kind, ObjectKind::RegExp { legacy: false, .. }) {
            *self.legacy_match() = LegacyMatch {
                valid: false,
                ..LegacyMatch::empty()
            };
            return None;
        }
        Some(self.legacy_match())
    }

    pub(super) fn remember_regexp_match(
        &mut self,
        id: ObjectId,
        text: &JsString,
        captures: &fancy_regex::Captures<'_, str>,
        offsets: &UnitOffsets<'_>,
    ) {
        if let Some(state) = self.legacy_match_for(id) {
            state.record(text, captures.len(), |i| {
                captures.get(i).map_or((0, 0), |m| {
                    (offsets.position(m.start()), offsets.position(m.end()))
                })
            });
        }
    }

    pub(super) fn remember_separator(&mut self, text: &JsString, span: (usize, usize)) {
        // The optimized split path uses an implicit intrinsic sticky clone.
        self.legacy_match().record(text, 1, |_| span);
    }

    pub(super) fn remember_split(
        &mut self,
        text: &JsString,
        captures: &fancy_regex::Captures<'_, str>,
        offsets: &UnitOffsets<'_>,
    ) {
        self.legacy_match().record(text, captures.len(), |i| {
            captures.get(i).map_or((0, 0), |m| {
                (offsets.position(m.start()), offsets.position(m.end()))
            })
        });
    }

    pub(super) fn compile_regexp(
        &mut self,
        id: ObjectId,
        input: Value,
        flags: Value,
    ) -> RuntimeResult<Value> {
        let object = &self.objects[id.0];
        if object.realm != self.intrinsics.id
            || !matches!(object.kind, ObjectKind::RegExp { legacy: true, .. })
        {
            return Err(Error::new(ErrorKind::Type, "incompatible RegExp.compile receiver").into());
        }
        let pattern = if let Value::Object(source) = input
            && let ObjectKind::RegExp { pattern, .. } = &self.objects[source.0].kind
        {
            if flags != Value::Undefined {
                return Err(Error::new(
                    ErrorKind::Type,
                    "cannot override flags when compiling a RegExp",
                )
                .into());
            }
            pattern.clone()
        } else {
            let source = self.regexp_text(input)?;
            let flags = self.regexp_text(flags)?;
            Arc::new(Pattern::parse(source, flags)?)
        };
        // Updating the internal slots precedes the observable lastIndex
        // reset, even when that write throws for a frozen object.
        self.objects[id.0].kind = ObjectKind::RegExp {
            pattern,
            legacy: true,
        };
        self.assign_property_checked(id, LAST_INDEX.clone(), Value::Number(0.0), true)?;
        Ok(Value::Object(id))
    }
}
