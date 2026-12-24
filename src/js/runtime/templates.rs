use std::sync::Arc;

use super::{
    Error, ErrorKind, Expr, JsString, Native, ObjectId, ObjectKind, Realm, RuntimeResult, ScopeId,
    Value, parser::Template, properties::Attributes,
};

#[derive(Default)]
pub(super) struct Sites {
    entries: crate::hash::HashMap<*const Template, (Arc<Template>, ObjectId)>,
}

impl Sites {
    pub(super) fn trace(&self, mark: &mut super::gc::Mark) {
        for (_, object) in self.entries.values() {
            mark.object(*object);
        }
    }
}

impl Realm {
    pub(super) fn install_string_raw(&mut self, constructor: ObjectId) {
        let raw = self.builtin(ObjectKind::Native(Native::StringRaw));
        let function = &mut self.objects[raw.0];
        function
            .properties
            .insert("name".into(), Value::String("raw".into()));
        function
            .properties
            .insert("length".into(), Value::Number(1.0));
        for property in ["name", "length"] {
            function
                .descriptors
                .insert(property.into(), Attributes::data(false, false, true));
        }
        let string = &mut self.objects[constructor.0];
        string.properties.insert("raw".into(), Value::Object(raw));
        string
            .descriptors
            .insert("raw".into(), Attributes::data(true, false, true));
    }

    pub(super) fn string_raw(&mut self, arguments: Vec<Value>) -> RuntimeResult<Value> {
        let mut arguments = arguments.into_iter();
        let template = arguments.next().unwrap_or(Value::Undefined);
        let raw = self.read_property(&template, &"raw".into())?;
        let length = self.read_property(&raw, &"length".into())?;
        let length = self.as_number(length)?.clamp(0.0, 9_007_199_254_740_991.0) as usize;
        let mut units = Vec::new();
        for index in 0..length {
            self.charge(1)?;
            let piece = self.read_property(&raw, &index.to_string().as_str().into())?;
            let piece = self.as_string(piece)?;
            self.append_template_text(&mut units, &piece)?;
            if index + 1 < length
                && let Some(substitution) = arguments.next()
            {
                let text = self.as_string(substitution)?;
                self.append_template_text(&mut units, &text)?;
            }
        }
        Ok(Value::String(JsString::from_units(units)))
    }

    pub(super) fn evaluate_template(
        &mut self,
        scope: ScopeId,
        template: &Template,
    ) -> RuntimeResult<Value> {
        let literal_units = template
            .chunks
            .iter()
            .map(|chunk| chunk.cooked.as_ref().unwrap().units().len())
            .sum::<usize>();
        let capacity = literal_units
            .saturating_add(template.substitutions.len() * 4)
            .min(self.limits.value_units());
        let mut units = Vec::with_capacity(capacity);
        for (index, chunk) in template.chunks.iter().enumerate() {
            if index > 0 {
                let value = self.eval(scope, &template.substitutions[index - 1])?;
                // Small integer substitutions share the canonical decimal
                // spelling already used for array indices (including -0).
                if let Value::Number(n) = value
                    && f64::from(n as u32) == n
                    && let Some(super::PropertyKey::String(text)) =
                        super::PropertyKey::cached_index(n as usize)
                {
                    self.append_template_text(&mut units, text)?;
                } else {
                    let text = self.as_string(value)?;
                    self.append_template_text(&mut units, &text)?;
                }
            }
            self.append_template_text(&mut units, chunk.cooked.as_ref().unwrap())?;
        }
        Ok(Value::String(JsString::from_units(units)))
    }

    /// Join a template whose substitutions are already strings.
    pub(super) fn join_template(
        &mut self,
        template: &Template,
        texts: &[Value],
    ) -> RuntimeResult<Value> {
        let mut units = Vec::new();
        for (index, chunk) in template.chunks.iter().enumerate() {
            if index > 0
                && let Value::String(text) = &texts[index - 1]
            {
                self.append_template_text(&mut units, text)?;
            }
            self.append_template_text(&mut units, chunk.cooked.as_ref().unwrap())?;
        }
        Ok(Value::String(JsString::from_units(units)))
    }

    pub(super) fn evaluate_tagged_template(
        &mut self,
        scope: ScopeId,
        tag: &Expr,
        template: &Arc<Template>,
    ) -> RuntimeResult<Value> {
        let operand = self.operand(scope, tag)?;
        let function = operand.value(self)?;
        let mut arguments = Vec::with_capacity(1 + template.substitutions.len());
        arguments.push(Value::Object(self.template_object(template)?));
        for substitution in &template.substitutions {
            arguments.push(self.eval(scope, substitution)?);
        }
        self.call(function, operand.receiver(), arguments)
    }

    fn template_object(&mut self, template: &Arc<Template>) -> RuntimeResult<ObjectId> {
        let site = Arc::as_ptr(template);
        if let Some((_, object)) = self.template_sites.entries.get(&site) {
            return Ok(*object);
        }

        let raw_values = template
            .chunks
            .iter()
            .map(|chunk| Value::String(chunk.raw.clone()));
        let Value::Object(raw) = self.array_values(raw_values)? else {
            unreachable!()
        };
        self.freeze_template_array(raw);

        let cooked_values = template
            .chunks
            .iter()
            .map(|chunk| chunk.cooked.clone().map_or(Value::Undefined, Value::String));
        let Value::Object(cooked) = self.array_values(cooked_values)? else {
            unreachable!()
        };
        let object = &mut self.objects[cooked.0];
        object.properties.insert("raw".into(), Value::Object(raw));
        self.freeze_template_array(cooked);
        self.objects[cooked.0]
            .descriptors
            .insert("raw".into(), Attributes::data(false, false, false));

        // Keep the syntax node alive so a later script cannot reuse its address.
        self.template_sites
            .entries
            .insert(site, (Arc::clone(template), cooked));
        Ok(cooked)
    }

    fn freeze_template_array(&mut self, id: ObjectId) {
        let object = &mut self.objects[id.0];
        object.extensible = false;
        for key in object.properties.keys() {
            object
                .descriptors
                .insert(key.into_owned(), Attributes::data(false, true, false));
        }
        object
            .descriptors
            .insert("length".into(), Attributes::data(false, false, false));
    }

    fn append_template_text(
        &mut self,
        output: &mut Vec<u16>,
        text: &JsString,
    ) -> RuntimeResult<()> {
        let units = text.units();
        if output.len().saturating_add(units.len()) > self.limits.value_units() {
            return Err(Error::new(
                ErrorKind::Limit,
                "template output exceeds the code unit limit",
            )
            .into());
        }
        self.charge(1 + units.len() / 32)?;
        output.extend_from_slice(units);
        Ok(())
    }
}
