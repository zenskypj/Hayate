use std::cmp::Ordering;

use icu_collator::{
    CollatorBorrowed, CollatorPreferences,
    options::{AlternateHandling, CaseLevel, CollatorOptions, MaxVariable, Strength},
    preferences::{CollationCaseFirst, CollationNumericOrdering},
};
use icu_locale::{
    Locale,
    extensions::unicode::{Key, Value as KeywordValue},
};

use super::{
    Attributes, CANONICALIZER, Error, ErrorKind, Native, ObjectId, ObjectKind, Realm,
    RuntimeResult, Value, WellKnown, parse_locale,
};

#[derive(Clone, Copy, Debug)]
pub(in crate::js::runtime) enum Method {
    Constructor(ObjectId),
    CompareAccessor,
    Compare(ObjectId),
    ResolvedOptions,
}

#[derive(Debug)]
pub(in crate::js::runtime) struct Instance {
    collator: CollatorBorrowed<'static>,
    locale: String,
    usage: String,
    collation: String,
    compare: Option<ObjectId>,
}

impl Instance {
    pub(in crate::js::runtime) fn trace(&self, mark: &mut super::super::gc::Mark) {
        if let Some(compare) = self.compare {
            mark.object(compare);
        }
    }
}

impl Realm {
    pub(super) fn install_collator(&mut self, intl: ObjectId) {
        let prototype = self.builtin(ObjectKind::Ordinary);
        let constructor = self.function_builtin(
            "Collator",
            0,
            Native::IntlCollator(Method::Constructor(prototype)),
        );
        self.link_constructor(constructor, prototype);
        let getter = self.function_builtin(
            "get compare",
            0,
            Native::IntlCollator(Method::CompareAccessor),
        );
        self.objects[prototype.0].descriptors.insert(
            "compare".into(),
            Attributes::accessor(Value::Object(getter), Value::Undefined),
        );
        let resolved_options = self.function_builtin(
            "resolvedOptions",
            0,
            Native::IntlCollator(Method::ResolvedOptions),
        );
        self.install_builtin_method(prototype, "resolvedOptions", resolved_options);
        let tag = self.symbol_key(WellKnown::ToStringTag);
        self.objects[prototype.0]
            .properties
            .insert(tag.clone(), Value::String("Intl.Collator".into()));
        self.objects[prototype.0]
            .descriptors
            .insert(tag, Attributes::data(false, false, true));
        self.install_builtin_method(intl, "Collator", constructor);
    }

    pub(in crate::js::runtime) fn construct_collator(
        &mut self,
        prototype: ObjectId,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let mut args = arguments.into_iter();
        let instance = self.create_collator(
            args.next().unwrap_or(Value::Undefined),
            args.next().unwrap_or(Value::Undefined),
        )?;
        let id = self.object(ObjectKind::IntlCollator(Box::new(instance)))?;
        self.objects[id.0].prototype = Some(prototype);
        Ok(Value::Object(id))
    }

    fn create_collator(&mut self, locales: Value, options: Value) -> RuntimeResult<Instance> {
        let mut locale = self.first_requested_locale(locales)?;
        let options = if options == Value::Undefined {
            None
        } else {
            Some(Value::Object(self.to_object(options)?))
        };
        let usage = self
            .collator_option(&options, "usage", &["sort", "search"])?
            .unwrap_or_else(|| "sort".into());
        self.collator_option(&options, "localeMatcher", &["lookup", "best fit"])?;
        let collation = self.collator_option(&options, "collation", &[])?;
        let co: Key = "co".parse().unwrap();
        let collation_value = collation
            .map(|value| {
                if !value.split('-').all(|part| {
                    (3..=8).contains(&part.len())
                        && part.bytes().all(|ch| ch.is_ascii_alphanumeric())
                }) {
                    return Err(Error::new(ErrorKind::Range, "invalid collation"));
                }
                value
                    .parse::<KeywordValue>()
                    .map_err(|_| Error::new(ErrorKind::Range, "invalid collation"))
            })
            .transpose()?;
        let numeric = self.collator_property(&options, "numeric")?;
        let case_first =
            self.collator_option(&options, "caseFirst", &["upper", "lower", "false"])?;
        let sensitivity = self.collator_option(
            &options,
            "sensitivity",
            &["base", "accent", "case", "variant"],
        )?;
        let punctuation = self.collator_property(&options, "ignorePunctuation")?;
        if let Some(value) = collation_value {
            locale.extensions.unicode.keywords.set(co, value);
        }
        // The search tailoring is a locale preference in ICU.
        let mut resolved_locale = locale.clone();
        let keywords = &mut resolved_locale.extensions.unicode.keywords;
        let kn = "kn".parse::<Key>().unwrap();
        if numeric != Value::Undefined
            && keywords.get(&kn).is_some_and(|value| {
                let value = value.to_string();
                numeric.truthy() != (value.is_empty() || value == "true")
            })
        {
            keywords.remove(kn);
        }
        let kf = "kf".parse::<Key>().unwrap();
        if let Some(case_first) = &case_first
            && keywords
                .get(&kf)
                .is_some_and(|value| value.to_string() != *case_first)
        {
            keywords.remove(kf);
        }
        if usage == "search" {
            locale
                .extensions
                .unicode
                .keywords
                .set(co, "search".parse().unwrap());
        }
        let mut prefs = CollatorPreferences::from(&locale);
        let collation = if usage == "sort" && prefs.collation_type.is_some() {
            locale
                .extensions
                .unicode
                .keywords
                .get(&co)
                .map_or_else(|| "default".into(), ToString::to_string)
        } else {
            "default".into()
        };
        if numeric != Value::Undefined {
            prefs.numeric_ordering = Some(if numeric.truthy() {
                CollationNumericOrdering::True
            } else {
                CollationNumericOrdering::False
            });
        }
        if let Some(case_first) = case_first {
            prefs.case_first = Some(match case_first.as_str() {
                "upper" => CollationCaseFirst::Upper,
                "lower" => CollationCaseFirst::Lower,
                _ => CollationCaseFirst::False,
            });
        }
        let mut config = CollatorOptions::default();
        if let Some(sensitivity) = sensitivity {
            let (strength, case) = match sensitivity.as_str() {
                "base" => (Strength::Primary, CaseLevel::Off),
                "accent" => (Strength::Secondary, CaseLevel::Off),
                "case" => (Strength::Primary, CaseLevel::On),
                _ => (Strength::Tertiary, CaseLevel::Off),
            };
            config.strength = Some(strength);
            config.case_level = Some(case);
        }
        if punctuation != Value::Undefined {
            config.alternate_handling = Some(if punctuation.truthy() {
                AlternateHandling::Shifted
            } else {
                AlternateHandling::NonIgnorable
            });
            config.max_variable = Some(MaxVariable::Punctuation);
        }
        let collator = CollatorBorrowed::try_new(prefs, config).map_err(|error| {
            Error::new(ErrorKind::Range, format!("cannot create collator: {error}"))
        })?;
        Ok(Instance {
            collator,
            locale: resolved_locale.to_string(),
            usage,
            collation,
            compare: None,
        })
    }

    pub(in crate::js::runtime) fn first_requested_locale(
        &mut self,
        locales: Value,
    ) -> RuntimeResult<Locale> {
        let mut first = None;
        let object = match locales {
            Value::Undefined => None,
            value @ Value::String(_) => {
                first = Some(self.collator_parse_locale(value)?);
                None
            }
            Value::Object(id) if matches!(self.objects[id.0].kind, ObjectKind::IntlLocale(_)) => {
                first = Some(self.collator_parse_locale(Value::Object(id))?);
                None
            }
            value => Some(self.to_object(value)?),
        };
        if let Some(object) = object {
            let length = self.array_like_length(object)?;
            for index in 0..length {
                self.charge(1)?;
                let name = index.to_string();
                let key = name.as_str().into();
                if !self.has_property(object, &key)? {
                    continue;
                }
                let entry = self.read_property(&Value::Object(object), &key)?;
                let locale = self.collator_parse_locale(entry)?;
                first.get_or_insert(locale);
            }
        }
        Ok(first
            .or_else(|| self.web_preferences.language.as_deref()?.parse().ok())
            .unwrap_or_else(default_locale))
    }

    fn collator_parse_locale(&mut self, value: Value) -> RuntimeResult<Locale> {
        if let Value::Object(id) = &value
            && let ObjectKind::IntlLocale(locale) = &self.objects[id.0].kind
        {
            return Ok((**locale).clone());
        }
        if !matches!(value, Value::String(_) | Value::Object(_)) {
            return Err(Error::new(ErrorKind::Type, "locale must be a string or an object").into());
        }
        let tag = self.as_string(value)?;
        self.charge(1 + tag.units().len())?;
        let mut locale = parse_locale(&tag.to_string_lossy())?;
        CANONICALIZER.canonicalize(&mut locale);
        Ok(locale)
    }

    fn collator_property(&mut self, options: &Option<Value>, key: &str) -> RuntimeResult<Value> {
        match options {
            Some(options) => self.read_property(options, &key.into()),
            None => Ok(Value::Undefined),
        }
    }

    fn collator_option(
        &mut self,
        options: &Option<Value>,
        key: &str,
        allowed: &[&str],
    ) -> RuntimeResult<Option<String>> {
        let value = self.collator_property(options, key)?;
        if value == Value::Undefined {
            return Ok(None);
        }
        let value = self.as_string(value)?.to_string_lossy();
        if !allowed.is_empty() && !allowed.contains(&value.as_str()) {
            return Err(
                Error::new(ErrorKind::Range, format!("invalid collator option {key}")).into(),
            );
        }
        Ok(Some(value))
    }

    pub(in crate::js::runtime) fn collator_native(
        &mut self,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        if let Method::Constructor(prototype) = method {
            return self.construct_collator(prototype, arguments);
        }
        if let Method::Compare(id) = method {
            let mut args = arguments.into_iter();
            let left = self.as_string(args.next().unwrap_or(Value::Undefined))?;
            let right = self.as_string(args.next().unwrap_or(Value::Undefined))?;
            self.charge(1 + left.units().len() + right.units().len())?;
            let ObjectKind::IntlCollator(instance) = &self.objects[id.0].kind else {
                unreachable!();
            };
            return Ok(ordering(
                instance.collator.compare_utf16(left.units(), right.units()),
            ));
        }
        let Value::Object(id) = receiver else {
            return Err(invalid_receiver().into());
        };
        let ObjectKind::IntlCollator(instance) = &self.objects[id.0].kind else {
            return Err(invalid_receiver().into());
        };
        if matches!(method, Method::CompareAccessor) {
            if let Some(compare) = instance.compare {
                return Ok(Value::Object(compare));
            }
            let compare = self.function_builtin("", 2, Native::IntlCollator(Method::Compare(id)));
            let ObjectKind::IntlCollator(instance) = &mut self.objects[id.0].kind else {
                unreachable!();
            };
            instance.compare = Some(compare);
            return Ok(Value::Object(compare));
        }

        let resolved = instance.collator.resolved_options();
        let sensitivity = match (resolved.strength, resolved.case_level) {
            (Strength::Primary, CaseLevel::On) => "case",
            (Strength::Primary, _) => "base",
            (Strength::Secondary, _) => "accent",
            _ => "variant",
        };
        let case_first = match resolved.case_first {
            CollationCaseFirst::Upper => "upper",
            CollationCaseFirst::Lower => "lower",
            _ => "false",
        };
        let values = [
            ("locale", Value::String(instance.locale.as_str().into())),
            ("usage", Value::String(instance.usage.as_str().into())),
            ("sensitivity", Value::String(sensitivity.into())),
            (
                "ignorePunctuation",
                Value::Boolean(resolved.alternate_handling == AlternateHandling::Shifted),
            ),
            (
                "collation",
                Value::String(instance.collation.as_str().into()),
            ),
            (
                "numeric",
                Value::Boolean(resolved.numeric == CollationNumericOrdering::True),
            ),
            ("caseFirst", Value::String(case_first.into())),
        ];
        let object = self.object(ObjectKind::Ordinary)?;
        self.objects[object.0]
            .properties
            .extend(values.into_iter().map(|(key, value)| (key.into(), value)));
        Ok(Value::Object(object))
    }

    pub(in crate::js::runtime) fn compare_localized(
        &mut self,
        left: super::super::JsString,
        right: Value,
        locales: Value,
        options: Value,
    ) -> RuntimeResult<Value> {
        let right = self.as_string(right)?;
        let instance = self.create_collator(locales, options)?;
        self.charge(1 + left.units().len() + right.units().len())?;
        Ok(ordering(
            instance.collator.compare_utf16(left.units(), right.units()),
        ))
    }
}

fn invalid_receiver() -> Error {
    Error::new(ErrorKind::Type, "Intl.Collator receiver required")
}

fn ordering(value: Ordering) -> Value {
    Value::Number(f64::from(value as i8))
}

fn default_locale() -> Locale {
    ["LC_ALL", "LC_COLLATE", "LANG"]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|value| !value.is_empty())
        .and_then(|value| {
            let tag = value.split(['.', '@']).next()?.replace('_', "-");
            parse_locale(&tag).ok()
        })
        .unwrap_or_else(|| Locale::try_from_str("en-US").unwrap())
}
