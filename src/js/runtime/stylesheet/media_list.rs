// https://drafts.csswg.org/cssom/#the-medialist-interface
use super::{
    Error, ErrorKind, Fault, Method, Native, ObjectId, ObjectKind, PropertyKey, Prototypes, Realm,
    RuntimeResult, Value, array_index, to_u32,
};
use crate::css::MediaQueries;

impl Realm {
    pub(super) fn install_media_list(&mut self, sheet: ObjectId, prototypes: &Prototypes) {
        for prototype in [sheet, prototypes["CSSMediaRule"]] {
            let get = self.function_builtin("get media", 0, Native::CssSheet(Method::Media(false)));
            let set = self.function_builtin("set media", 1, Native::CssSheet(Method::Media(true)));
            self.define_accessor(
                prototype,
                "media",
                Value::Object(get),
                Some(Value::Object(set)),
                true,
            );
        }
        for (name, length, method) in [
            ("item", 1, Method::Item),
            ("appendMedium", 1, Method::AppendMedium),
            ("deleteMedium", 1, Method::DeleteMedium),
            ("toString", 0, Method::MediaText(false)),
        ] {
            let function = self.function_builtin(name, length, Native::CssSheet(method));
            self.install_builtin_method(prototypes["MediaList"], name, function);
        }
    }

    pub(super) fn sheet_media(
        &mut self,
        owner: ObjectId,
        set: bool,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let cached = match &self.objects[owner.0].kind {
            ObjectKind::CssSheet(_, list) => *list,
            ObjectKind::CssRule(rule) if rule.kind == "CSSMediaRule" => rule.media,
            _ => return Err(Error::new(ErrorKind::Type, "Expected a sheet or media rule").into()),
        };
        if set {
            return self.media_list_native(owner, Method::MediaText(true), args);
        }
        if let Some(id) = cached {
            return Ok(Value::Object(id));
        }
        let id = self.object(ObjectKind::CssMediaList(owner))?;
        self.objects[id.0].prototype =
            Some(self.dom.as_ref().unwrap().rule_prototypes["MediaList"]);
        match &mut self.objects[owner.0].kind {
            ObjectKind::CssSheet(_, list) => *list = Some(id),
            ObjectKind::CssRule(rule) => rule.media = Some(id),
            _ => unreachable!(),
        }
        Ok(Value::Object(id))
    }

    // Read through the owner so changing the HTML media attribute or detaching
    // a rule is immediately reflected in existing script references.
    fn list_queries(&mut self, owner: ObjectId) -> RuntimeResult<Vec<String>> {
        let text = match &self.objects[owner.0].kind {
            ObjectKind::CssSheet(node, _) => self
                .dom
                .as_ref()
                .unwrap()
                .document
                .stylesheet_media(*node)
                .unwrap_or(""),
            ObjectKind::CssRule(rule) => rule.condition_text(),
            _ => unreachable!(),
        };
        let size = text.len();
        let queries = MediaQueries::parse(text).into_texts();
        self.charge(1 + size)?;
        Ok(queries)
    }

    fn set_list_queries(&mut self, owner: ObjectId, queries: Vec<String>) -> RuntimeResult<()> {
        let text = queries.join(", ");
        if let ObjectKind::CssSheet(node, _) = self.objects[owner.0].kind {
            self.update_sheet_source(node)?;
            let document = &mut self.dom.as_mut().unwrap().document;
            if let Some((media, _)) = document.constructed_stylesheets.get_mut(&node) {
                *media = Some(text);
            } else if let Some(sheet) = document.cssom_sheets.get_mut(&node) {
                sheet.media = Some(text);
            }
            document.revision = document.revision.wrapping_add(1);
        } else {
            self.live_rule_mut(owner).prelude = format!("@media {text}").trim_end().to_owned();
            self.sync_rule(owner);
        }
        Ok(())
    }

    pub(in crate::js::runtime) fn media_list_index(
        &mut self,
        owner: ObjectId,
        key: &PropertyKey,
    ) -> RuntimeResult<Option<Value>> {
        let Some(index) = array_index(key.units()) else {
            return Ok(None);
        };
        Ok(self
            .list_queries(owner)?
            .get(index as usize)
            .map(|text| Value::String(text.as_str().into())))
    }

    pub(super) fn media_list_native(
        &mut self,
        owner: ObjectId,
        method: Method,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        match method {
            Method::MediaText(false) => {
                return Ok(Value::String(
                    self.list_queries(owner)?.join(", ").as_str().into(),
                ));
            }
            Method::Length => return Ok(Value::Number(self.list_queries(owner)?.len() as f64)),
            _ => (),
        }
        let first = args
            .into_iter()
            .next()
            .ok_or_else(|| Error::new(ErrorKind::Type, "MediaList argument required"))?;
        if let Method::Item = method {
            let index = to_u32(self.as_number(first)?) as usize;
            return Ok(self
                .list_queries(owner)?
                .get(index)
                .map_or(Value::Null, |text| Value::String(text.as_str().into())));
        }
        let text = if matches!(method, Method::MediaText(true)) && first == Value::Null {
            String::new()
        } else {
            self.as_string(first)?.to_string_lossy()
        };
        self.charge(1 + text.len())?;
        let new = MediaQueries::parse(&text).into_texts();
        match method {
            Method::MediaText(true) => self.set_list_queries(owner, new)?,
            Method::AppendMedium | Method::DeleteMedium => {
                let [medium] = new.as_slice() else {
                    return Ok(Value::Undefined);
                };
                let mut entries = self.list_queries(owner)?;
                if matches!(method, Method::AppendMedium) {
                    if entries.contains(medium) {
                        return Ok(Value::Undefined);
                    }
                    entries.push(medium.clone());
                } else {
                    let previous = entries.len();
                    entries.retain(|item| item != medium);
                    if previous == entries.len() {
                        return Err(Fault::Throw(self.dom_exception(
                            "NotFoundError".into(),
                            "Media query not found".into(),
                        )?));
                    }
                }
                self.set_list_queries(owner, entries)?;
            }
            _ => return Err(Error::new(ErrorKind::Type, "Invalid MediaList method").into()),
        }
        Ok(Value::Undefined)
    }
}
