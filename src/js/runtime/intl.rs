use icu_locale::{
    Direction, Locale, LocaleCanonicalizer, LocaleDirectionality, LocaleExpander,
    extensions::unicode::{Key, Value as KeywordValue},
    subtags::Variants,
};

use super::{
    Error, ErrorKind, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    properties::Attributes, symbols::WellKnown,
};

pub(super) mod collator;
mod datetime;
pub(super) mod segmenter;

const CANONICALIZER: LocaleCanonicalizer = LocaleCanonicalizer::new_extended();
const EXPANDER: LocaleExpander = LocaleExpander::new_extended();
const DIRECTIONALITY: LocaleDirectionality = LocaleDirectionality::new_extended();

const KEYWORDS: [(&str, &str); 7] = [
    ("calendar", "ca"),
    ("collation", "co"),
    ("hourCycle", "hc"),
    ("caseFirst", "kf"),
    ("numeric", "kn"),
    ("numberingSystem", "nu"),
    ("firstDayOfWeek", "fw"),
];

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Constructor,
    BaseName,
    Language,
    Script,
    Region,
    Variants,
    Keyword(&'static str),
    ToString,
    Maximize,
    Minimize,
    TextInfo,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum FormatMethod {
    NumberConstructor,
    NumberFormat,
    NumberResolvedOptions,
    NumberFormatToParts,
    DateConstructor,
    DateFormat,
    DateResolvedOptions,
    DateFormatToParts,
    RelativeConstructor,
    RelativeFormat,
    ListConstructor,
    ListFormat,
    ListParts,
    ListOptions,
    CanonicalLocales,
    SupportedLocalesOf,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum DateDefaults {
    Both,
    Date,
    Time,
}

#[derive(Clone, Debug)]
pub(super) enum Formatter {
    Number {
        locale: String,
        compact: bool,
        percent: bool,
        currency: Option<(String, String)>,
        grouping: bool,
        minimum: usize,
        maximum: Option<usize>,
    },
    Date(Box<datetime::Options>),
    Relative {
        japanese: bool,
        auto: bool,
    },
    List {
        locale: String,
        kind: String,
        style: String,
    },
}

impl Realm {
    pub(super) fn install_intl(&mut self) {
        let intl = self.builtin(ObjectKind::Ordinary);
        let prototype = self.builtin(ObjectKind::Ordinary);
        self.intrinsics.locale_prototype = Some(prototype);
        let constructor = self.locale_function("Locale", Method::Constructor, 1.0);
        self.link_constructor(constructor, prototype);
        self.objects[constructor.0]
            .descriptors
            .insert("prototype".into(), Attributes::data(false, false, false));
        self.install_builtin_method(intl, "Locale", constructor);
        for (name, method) in [
            ("baseName", Method::BaseName),
            ("language", Method::Language),
            ("script", Method::Script),
            ("region", Method::Region),
            ("variants", Method::Variants),
        ]
        .into_iter()
        .chain(KEYWORDS.map(|(name, key)| (name, Method::Keyword(key))))
        {
            let getter = self.locale_function(&format!("get {name}"), method, 0.0);
            let mut attributes = Attributes::getter(Value::Object(getter));
            attributes.enumerable = false;
            self.objects[prototype.0]
                .descriptors
                .insert(name.into(), attributes);
        }
        for (name, method) in [
            ("toString", Method::ToString),
            ("maximize", Method::Maximize),
            ("minimize", Method::Minimize),
            ("getTextInfo", Method::TextInfo),
        ] {
            let function = self.locale_function(name, method, 0.0);
            self.install_builtin_method(prototype, name, function);
        }
        let tag = self.symbol_key(WellKnown::ToStringTag);
        for (object, name) in [(intl, "Intl"), (prototype, "Intl.Locale")] {
            self.objects[object.0]
                .properties
                .insert(tag.clone(), Value::String(name.into()));
            self.objects[object.0]
                .descriptors
                .insert(tag.clone(), Attributes::data(false, false, true));
        }
        let canonical = self.function_builtin(
            "getCanonicalLocales",
            1,
            Native::IntlFormat(FormatMethod::CanonicalLocales),
        );
        self.install_builtin_method(intl, "getCanonicalLocales", canonical);
        self.define_global("Intl", intl);
        self.install_collator(intl);
        self.install_segmenter(intl);
        for (name, constructor, method) in [
            (
                "NumberFormat",
                FormatMethod::NumberConstructor,
                FormatMethod::NumberFormat,
            ),
            (
                "DateTimeFormat",
                FormatMethod::DateConstructor,
                FormatMethod::DateFormat,
            ),
            (
                "RelativeTimeFormat",
                FormatMethod::RelativeConstructor,
                FormatMethod::RelativeFormat,
            ),
            (
                "ListFormat",
                FormatMethod::ListConstructor,
                FormatMethod::ListFormat,
            ),
        ] {
            let prototype = self.builtin(ObjectKind::Ordinary);
            let constructor_id = self.function_builtin(name, 0, Native::IntlFormat(constructor));
            self.link_constructor(constructor_id, prototype);
            self.objects[constructor_id.0]
                .descriptors
                .insert("prototype".into(), Attributes::data(false, false, false));
            self.objects[prototype.0].properties.insert(
                tag.clone(),
                Value::String(format!("Intl.{name}").as_str().into()),
            );
            self.objects[prototype.0]
                .descriptors
                .insert(tag.clone(), Attributes::data(false, false, true));
            let arity = if matches!(method, FormatMethod::RelativeFormat) {
                2
            } else {
                1
            };
            let format = self.function_builtin("format", arity, Native::IntlFormat(method));
            if matches!(constructor, FormatMethod::ListConstructor) {
                for (key, len, op) in [
                    ("formatToParts", 1, FormatMethod::ListParts),
                    ("resolvedOptions", 0, FormatMethod::ListOptions),
                ] {
                    let func = self.function_builtin(key, len, Native::IntlFormat(op));
                    self.install_builtin_method(prototype, key, func);
                }
            }
            self.install_builtin_method(prototype, "format", format);
            if matches!(constructor, FormatMethod::NumberConstructor) {
                self.intrinsics.number_format_prototype = Some(prototype);
                for (name, arity, method) in [
                    ("resolvedOptions", 0, FormatMethod::NumberResolvedOptions),
                    ("formatToParts", 1, FormatMethod::NumberFormatToParts),
                ] {
                    let function = self.function_builtin(name, arity, Native::IntlFormat(method));
                    self.install_builtin_method(prototype, name, function);
                }
            }
            if matches!(constructor, FormatMethod::DateConstructor) {
                let parts = self.builtin(ObjectKind::Native(Native::IntlFormat(
                    FormatMethod::DateFormatToParts,
                )));
                self.objects[parts.0]
                    .properties
                    .insert("name".into(), Value::String("formatToParts".into()));
                self.install_builtin_method(prototype, "formatToParts", parts);
                let resolved = self.builtin(ObjectKind::Native(Native::IntlFormat(
                    FormatMethod::DateResolvedOptions,
                )));
                self.objects[resolved.0]
                    .properties
                    .insert("name".into(), Value::String("resolvedOptions".into()));
                self.install_builtin_method(prototype, "resolvedOptions", resolved);
            }
            let supported = self.function_builtin(
                "supportedLocalesOf",
                1,
                Native::IntlFormat(FormatMethod::SupportedLocalesOf),
            );
            self.install_builtin_method(constructor_id, "supportedLocalesOf", supported);
            self.install_builtin_method(intl, name, constructor_id);
        }
    }

    pub(super) fn format_date_locale(
        &mut self,
        millis: f64,
        locale: String,
        options: Option<ObjectId>,
        defaults: DateDefaults,
    ) -> RuntimeResult<String> {
        let zone = self
            .web_time_zone
            .clone()
            .unwrap_or_else(jiff::tz::TimeZone::system);
        let options = self.date_options(locale, zone, options, defaults)?;
        Ok(datetime::format(&options, millis)?)
    }

    fn date_options(
        &mut self,
        locale: String,
        zone: jiff::tz::TimeZone,
        options: Option<ObjectId>,
        defaults: DateDefaults,
    ) -> RuntimeResult<datetime::Options> {
        use datetime::{Month, Num, Style, Width};
        let mut out = datetime::Options::new(locale, zone);
        let mut date_style = None;
        let mut time_style = None;
        if let Some(id) = options {
            let object = Value::Object(id);
            macro_rules! text {
                ($name:expr) => {{
                    let value = self.read_property(&object, &$name.into())?;
                    if value == Value::Undefined {
                        None
                    } else {
                        let text = self.as_string(value)?.to_string_lossy();
                        Some(text)
                    }
                }};
            }
            if let Some(text) = text!("weekday") {
                out.weekday = Some(match text.as_str() {
                    "long" => Width::Long,
                    "short" => Width::Short,
                    "narrow" => Width::Narrow,
                    _ => return Err(Error::new(ErrorKind::Range, "invalid weekday").into()),
                });
            }
            if let Some(text) = text!("year") {
                out.year = Some(match text.as_str() {
                    "numeric" => Num::Numeric,
                    "2-digit" => Num::TwoDigit,
                    _ => return Err(Error::new(ErrorKind::Range, "invalid year").into()),
                });
            }
            if let Some(text) = text!("month") {
                out.month = Some(match text.as_str() {
                    "numeric" => Month::Numeric,
                    "2-digit" => Month::TwoDigit,
                    "long" => Month::Long,
                    "short" => Month::Short,
                    "narrow" => Month::Narrow,
                    _ => return Err(Error::new(ErrorKind::Range, "invalid month").into()),
                });
            }
            if let Some(text) = text!("day") {
                out.day = Some(match text.as_str() {
                    "numeric" => Num::Numeric,
                    "2-digit" => Num::TwoDigit,
                    _ => return Err(Error::new(ErrorKind::Range, "invalid day").into()),
                });
            }
            for (name, slot) in [
                ("hour", &mut out.hour),
                ("minute", &mut out.minute),
                ("second", &mut out.second),
            ] {
                if let Some(text) = text!(name) {
                    *slot = Some(match text.as_str() {
                        "numeric" => Num::Numeric,
                        "2-digit" => Num::TwoDigit,
                        _ => return Err(Error::new(ErrorKind::Range, "invalid time field").into()),
                    });
                }
            }
            let value = self.read_property(&object, &"fractionalSecondDigits".into())?;
            if value != Value::Undefined {
                let digits = self.as_number(value)?;
                if !(1.0..=3.0).contains(&digits) {
                    return Err(
                        Error::new(ErrorKind::Range, "invalid fractionalSecondDigits").into(),
                    );
                }
                out.fractional = Some(digits as u8);
            }
            let value = self.read_property(&object, &"hour12".into())?;
            if value != Value::Undefined {
                out.hour12 = Some(value.truthy());
            }
            if text!("dayPeriod").is_some() {
                out.day_period = true;
            }
            if let Some(text) = text!("timeZoneName") {
                out.time_zone_name = Some(match text.as_str() {
                    "long" => Width::Long,
                    _ => Width::Short,
                });
            }
            let style = |realm: &mut Realm, name: &str| -> RuntimeResult<Option<Style>> {
                let value = realm.read_property(&object, &name.into())?;
                if value == Value::Undefined {
                    return Ok(None);
                }
                let text = realm.as_string(value)?.to_string_lossy();
                Ok(Some(match text.as_str() {
                    "full" => Style::Full,
                    "long" => Style::Long,
                    "medium" => Style::Medium,
                    "short" => Style::Short,
                    _ => return Err(Error::new(ErrorKind::Range, "invalid style").into()),
                }))
            };
            date_style = style(self, "dateStyle")?;
            time_style = style(self, "timeStyle")?;
        }
        out.apply_styles(date_style, time_style);
        if out.is_empty() {
            if !matches!(defaults, DateDefaults::Time) {
                out.year = Some(Num::Numeric);
                out.month = Some(Month::Numeric);
                out.day = Some(Num::Numeric);
            }
            if !matches!(defaults, DateDefaults::Date) {
                out.hour = Some(Num::Numeric);
                out.minute = Some(Num::TwoDigit);
                out.second = Some(Num::TwoDigit);
            }
        }
        Ok(out)
    }

    /// Canonicalizes the requested BCP 47 tags for `supportedLocalesOf`.
    fn canonical_locales(&mut self, value: &Value) -> RuntimeResult<Vec<String>> {
        let object = match value {
            Value::Undefined => return Ok(Vec::new()),
            Value::String(_) => {
                return Ok(vec![self.collator_parse_locale(value.clone())?.to_string()]);
            }
            Value::Object(id) if matches!(self.objects[id.0].kind, ObjectKind::IntlLocale(_)) => {
                return Ok(vec![self.collator_parse_locale(value.clone())?.to_string()]);
            }
            _ => self.to_object(value.clone())?,
        };
        let length = self.array_like_length(object)?;
        let mut seen = crate::hash::HashSet::default();
        let mut result = Vec::new();
        for i in 0..length {
            self.charge(1)?;
            let key = i.to_string().as_str().into();
            if !self.has_property(object, &key)? {
                continue;
            }
            let entry = self.read_property(&Value::Object(object), &key)?;
            let tag = self.collator_parse_locale(entry)?.to_string();
            if seen.insert(tag.clone()) {
                result.push(tag);
            }
        }
        Ok(result)
    }

    fn requested_locales(&mut self, value: &Value) -> RuntimeResult<Vec<String>> {
        let mut tags = self.canonical_locales(value)?;
        tags.retain(|tag| {
            let Ok(locale) = Locale::try_from_str(tag) else {
                return false;
            };
            let mut language = icu_locale::LanguageIdentifier::from(locale.id.language);
            EXPANDER.maximize(&mut language);
            language.script.is_some()
        });
        Ok(tags)
    }

    fn locale_function(&mut self, name: &str, method: Method, length: f64) -> ObjectId {
        let function = self.builtin(ObjectKind::Native(Native::IntlLocale(method)));
        let object = &mut self.objects[function.0];
        for (key, value) in [
            ("name", Value::String(name.into())),
            ("length", Value::Number(length)),
        ] {
            object.properties.insert(key.into(), value);
            object
                .descriptors
                .insert(key.into(), Attributes::data(false, false, true));
        }
        function
    }

    pub(super) fn construct_locale(&mut self, args: Vec<Value>) -> RuntimeResult<Value> {
        let mut args = args.into_iter();
        let tag = args.next().unwrap_or(Value::Undefined);
        let mut locale = if let Value::Object(id) = tag
            && let ObjectKind::IntlLocale(locale) = &self.objects[id.0].kind
        {
            (**locale).clone()
        } else if matches!(tag, Value::String(_) | Value::Object(_)) {
            let tag = self.as_string(tag)?;
            self.charge(1 + tag.units().len())?;
            parse_locale(&tag.to_string_lossy())?
        } else {
            return Err(Error::new(ErrorKind::Type, "Intl.Locale requires a language tag").into());
        };
        CANONICALIZER.canonicalize(&mut locale);
        if let Some(options) = args.next().filter(|value| *value != Value::Undefined) {
            let options = Value::Object(self.to_object(options)?);
            self.locale_options(&mut locale, &options)?;
            CANONICALIZER.canonicalize(&mut locale);
        }
        self.locale_object(locale)
    }

    fn locale_options(&mut self, locale: &mut Locale, options: &Value) -> RuntimeResult<()> {
        for name in ["language", "script", "region", "variants"] {
            let value = self.read_property(options, &name.into())?;
            if value == Value::Undefined {
                continue;
            }
            let text = self.as_string(value)?.to_string_lossy();
            self.charge(1 + text.len())?;
            match name {
                "language" if valid_language(&text) => {
                    locale.id.language = text.parse().map_err(|_| invalid_locale())?;
                }
                "script" => locale.id.script = Some(text.parse().map_err(|_| invalid_locale())?),
                "region" => locale.id.region = Some(text.parse().map_err(|_| invalid_locale())?),
                "variants" => {
                    let mut variants = Variants::new();
                    for part in text.split('-') {
                        if !variants.push(part.parse().map_err(|_| invalid_locale())?) {
                            return Err(invalid_locale().into());
                        }
                    }
                    locale.id.variants = variants;
                }
                _ => return Err(invalid_locale().into()),
            }
        }
        for (name, key) in KEYWORDS {
            let value = self.read_property(options, &name.into())?;
            if value == Value::Undefined {
                continue;
            }
            let text = if name == "numeric" {
                value.truthy().to_string()
            } else {
                self.as_string(value)?.to_string_lossy()
            };
            self.charge(1 + text.len())?;
            let text = match name {
                "hourCycle" if !matches!(text.as_str(), "h11" | "h12" | "h23" | "h24") => {
                    return Err(invalid_locale().into());
                }
                "caseFirst" if !matches!(text.as_str(), "upper" | "lower" | "false") => {
                    return Err(invalid_locale().into());
                }
                "firstDayOfWeek" => match text.as_str() {
                    "1" => "mon",
                    "2" => "tue",
                    "3" => "wed",
                    "4" => "thu",
                    "5" => "fri",
                    "6" => "sat",
                    "0" | "7" => "sun",
                    _ => &text,
                },
                _ => &text,
            };
            if !text.split('-').all(|part| {
                (3..=8).contains(&part.len())
                    && part.bytes().all(|byte| byte.is_ascii_alphanumeric())
            }) {
                return Err(invalid_locale().into());
            }
            let value = KeywordValue::try_from_str(text).map_err(|_| invalid_locale())?;
            locale
                .extensions
                .unicode
                .keywords
                .set(locale_key(key), value);
        }
        Ok(())
    }

    fn locale_object(&mut self, locale: Locale) -> RuntimeResult<Value> {
        let id = self.object(ObjectKind::IntlLocale(Box::new(locale)))?;
        self.objects[id.0].prototype = self.intrinsics.locale_prototype;
        Ok(Value::Object(id))
    }

    pub(super) fn locale_native(
        &mut self,
        method: Method,
        receiver: Value,
    ) -> RuntimeResult<Value> {
        if matches!(method, Method::Constructor) {
            return Err(Error::new(ErrorKind::Type, "Intl.Locale requires new").into());
        }
        let Value::Object(id) = receiver else {
            return Err(locale_receiver().into());
        };
        let ObjectKind::IntlLocale(locale) = &self.objects[id.0].kind else {
            return Err(locale_receiver().into());
        };
        let string = |text: String| Value::String(text.as_str().into());
        Ok(match method {
            Method::Constructor => unreachable!(),
            Method::BaseName => string(locale.id.to_string()),
            Method::Language => string(locale.id.language.to_string()),
            Method::Script => locale
                .id
                .script
                .map_or(Value::Undefined, |script| string(script.to_string())),
            Method::Region => locale
                .id
                .region
                .map_or(Value::Undefined, |region| string(region.to_string())),
            Method::Variants => {
                if locale.id.variants.is_empty() {
                    Value::Undefined
                } else {
                    string(
                        locale
                            .id
                            .variants
                            .iter()
                            .map(ToString::to_string)
                            .collect::<Vec<_>>()
                            .join("-"),
                    )
                }
            }
            Method::Keyword(key) => {
                let value = locale.extensions.unicode.keywords.get(&locale_key(key));
                if key == "kn" {
                    Value::Boolean(value.is_some_and(|value| value.get_subtag(0).is_none()))
                } else {
                    value.map_or(Value::Undefined, |value| {
                        if value.get_subtag(0).is_none() {
                            Value::String("true".into())
                        } else {
                            string(value.to_string())
                        }
                    })
                }
            }
            Method::ToString => string(locale.to_string()),
            Method::Maximize | Method::Minimize => {
                let mut locale = (**locale).clone();
                if matches!(method, Method::Maximize) {
                    EXPANDER.maximize(&mut locale.id);
                } else {
                    EXPANDER.minimize(&mut locale.id);
                }
                return self.locale_object(locale);
            }
            Method::TextInfo => {
                let direction = match DIRECTIONALITY.get(&locale.id) {
                    Some(Direction::RightToLeft) => "rtl",
                    _ => "ltr",
                };
                let result = self.object(ObjectKind::Ordinary)?;
                self.create_data_property(
                    result,
                    "direction".into(),
                    Value::String(direction.into()),
                )?;
                Value::Object(result)
            }
        })
    }

    pub(super) fn construct_intl_format(
        &mut self,
        method: FormatMethod,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let list_locale = if matches!(method, FormatMethod::ListConstructor) {
            Some(
                self.requested_locales(args.first().unwrap_or(&Value::Undefined))?
                    .into_iter()
                    .next()
                    .unwrap_or_else(|| self.web_preferences.preferred_language()),
            )
        } else {
            None
        };
        let options = args.get(1).cloned().unwrap_or(Value::Undefined);
        let options = if options == Value::Undefined {
            None
        } else {
            Some(self.to_object(options)?)
        };
        let formatter = match method {
            FormatMethod::NumberConstructor => {
                let locale = self
                    .requested_locales(args.first().unwrap_or(&Value::Undefined))?
                    .into_iter()
                    .next()
                    .unwrap_or_else(|| self.web_preferences.preferred_language());
                let mut compact = false;
                let mut percent = false;
                let mut currency = None;
                let mut grouping = true;
                let mut minimum = 0;
                let mut explicit_minimum = false;
                let mut maximum = None;
                if let Some(id) = options {
                    let style = self.read_property(&Value::Object(id), &"style".into())?;
                    let style = self.as_string(style)?.to_string_lossy();
                    percent = style == "percent";
                    if style == "currency" {
                        let code = self.read_property(&Value::Object(id), &"currency".into())?;
                        if code == Value::Undefined {
                            return Err(Error::new(ErrorKind::Type, "currency is required").into());
                        }
                        let code = self.as_string(code)?.to_string_lossy().to_ascii_uppercase();
                        if code.len() != 3 || !code.bytes().all(|b| b.is_ascii_uppercase()) {
                            return Err(Error::new(ErrorKind::Range, "Invalid currency").into());
                        }
                        let display =
                            self.read_property(&Value::Object(id), &"currencyDisplay".into())?;
                        let display = if display == Value::Undefined {
                            "symbol".into()
                        } else {
                            self.as_string(display)?.to_string_lossy()
                        };
                        if !matches!(
                            display.as_str(),
                            "symbol" | "code" | "name" | "narrowSymbol"
                        ) {
                            return Err(
                                Error::new(ErrorKind::Range, "Invalid currencyDisplay").into()
                            );
                        }
                        currency = Some((code, display));
                    }
                    let notation = self.read_property(&Value::Object(id), &"notation".into())?;
                    compact = self.as_string(notation)?.to_string_lossy() == "compact";
                    for key in ["minimumFractionDigits", "maximumFractionDigits"] {
                        let v = self.read_property(&Value::Object(id), &key.into())?;
                        if v != Value::Undefined {
                            let digits = self.as_number(v)?;
                            if !(0.0..=100.0).contains(&digits) || digits < minimum as f64 {
                                return Err(Error::new(
                                    ErrorKind::Range,
                                    "Invalid number of fraction digits",
                                )
                                .into());
                            }
                            if key == "minimumFractionDigits" {
                                explicit_minimum = true;
                                minimum = digits as usize;
                            } else {
                                maximum = Some(digits as usize);
                            }
                        }
                    }
                    let group = self.read_property(&Value::Object(id), &"useGrouping".into())?;
                    grouping = group == Value::Undefined || group.truthy();
                }
                if let Some((code, _)) = &currency {
                    let digits = match code.as_str() {
                        "JPY" | "KRW" | "VND" | "CLP" => 0,
                        "BHD" | "JOD" | "KWD" | "OMR" | "TND" => 3,
                        _ => 2,
                    };
                    if !explicit_minimum {
                        minimum = digits.min(maximum.unwrap_or(digits));
                    }
                    maximum.get_or_insert(digits.max(minimum));
                }
                Formatter::Number {
                    locale,
                    compact,
                    percent,
                    currency,
                    grouping,
                    minimum,
                    maximum,
                }
            }
            FormatMethod::DateConstructor => {
                let locale = match args.first() {
                    Some(Value::String(value)) => {
                        parse_locale(&value.to_string_lossy())?.to_string()
                    }
                    Some(Value::Object(_)) => {
                        let tag = self.as_string(args.first().cloned().unwrap())?;
                        parse_locale(&tag.to_string_lossy())?.to_string()
                    }
                    _ => self.web_preferences.preferred_language(),
                };
                let zone = match options {
                    Some(options) => {
                        let option =
                            self.read_property(&Value::Object(options), &"timeZone".into())?;
                        if option == Value::Undefined {
                            self.web_time_zone
                                .clone()
                                .unwrap_or_else(jiff::tz::TimeZone::system)
                        } else {
                            let name = self.as_string(option)?.to_string_lossy();
                            jiff::tz::TimeZone::get(&name)
                                .map_err(|_| Error::new(ErrorKind::Range, "Invalid time zone"))?
                        }
                    }
                    None => self
                        .web_time_zone
                        .clone()
                        .unwrap_or_else(jiff::tz::TimeZone::system),
                };
                Formatter::Date(Box::new(self.date_options(
                    locale,
                    zone,
                    options,
                    DateDefaults::Date,
                )?))
            }
            FormatMethod::RelativeConstructor => {
                let locales = self.requested_locales(args.first().unwrap_or(&Value::Undefined))?;
                let locale = locales
                    .into_iter()
                    .next()
                    .unwrap_or_else(|| self.web_preferences.preferred_language());
                let mut auto = false;
                if let Some(id) = options {
                    let numeric = self.read_property(&Value::Object(id), &"numeric".into())?;
                    if numeric != Value::Undefined {
                        auto = match self.as_string(numeric)?.to_string_lossy().as_str() {
                            "auto" => true,
                            "always" => false,
                            _ => {
                                return Err(
                                    Error::new(ErrorKind::Range, "Invalid numeric option").into()
                                );
                            }
                        };
                    }
                }
                Formatter::Relative {
                    japanese: locale.split('-').next() == Some("ja"),
                    auto,
                }
            }
            FormatMethod::ListConstructor => {
                let options = options.map(Value::Object);
                self.collator_option(&options, "localeMatcher", &["lookup", "best fit"])?;
                let kind = self
                    .collator_option(&options, "type", &["conjunction", "disjunction", "unit"])?
                    .unwrap_or_else(|| "conjunction".into());
                let style = self
                    .collator_option(&options, "style", &["long", "short", "narrow"])?
                    .unwrap_or_else(|| "long".into());
                let locale = parse_locale(&list_locale.unwrap())?.id.to_string();
                Formatter::List {
                    locale,
                    kind,
                    style,
                }
            }
            _ => return Err(Error::new(ErrorKind::Type, "Intl formatter requires new").into()),
        };
        let object = self.object(ObjectKind::IntlFormat(formatter))?;
        let format_method = match method {
            FormatMethod::NumberConstructor => {
                self.objects[object.0].prototype = self.intrinsics.number_format_prototype;
                return Ok(Value::Object(object));
            }
            FormatMethod::DateConstructor => FormatMethod::DateFormat,
            FormatMethod::RelativeConstructor => return Ok(Value::Object(object)),
            FormatMethod::ListConstructor => return Ok(Value::Object(object)),
            _ => unreachable!(),
        };
        let function = self.builtin(ObjectKind::Native(Native::IntlFormat(format_method)));
        self.set_property(object, "format".into(), Value::Object(function))?;
        if matches!(method, FormatMethod::DateConstructor) {
            let resolved = self.function_builtin(
                "resolvedOptions",
                0,
                Native::IntlFormat(FormatMethod::DateResolvedOptions),
            );
            self.install_builtin_method(object, "resolvedOptions", resolved);
        }
        Ok(Value::Object(object))
    }

    pub(super) fn intl_format_native(
        &mut self,
        method: FormatMethod,
        receiver: Value,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        if matches!(
            method,
            FormatMethod::DateConstructor | FormatMethod::NumberConstructor
        ) {
            return self.construct_intl_format(method, args);
        }
        if matches!(
            method,
            FormatMethod::SupportedLocalesOf | FormatMethod::CanonicalLocales
        ) {
            let requested = args.first().cloned().unwrap_or(Value::Undefined);
            let locales = if matches!(method, FormatMethod::CanonicalLocales) {
                self.canonical_locales(&requested)?
            } else {
                let locales = self.requested_locales(&requested)?;
                if let Some(value) = args.get(1).filter(|v| **v != Value::Undefined) {
                    let options = Some(Value::Object(self.to_object(value.clone())?));
                    self.collator_option(&options, "localeMatcher", &["lookup", "best fit"])?;
                }
                locales
            };
            return self.array_values(
                locales
                    .into_iter()
                    .map(|tag| Value::String(tag.as_str().into())),
            );
        }
        let Value::Object(id) = receiver else {
            return Err(Error::new(ErrorKind::Type, "Intl formatter receiver required").into());
        };
        let ObjectKind::IntlFormat(formatter) = &self.objects[id.0].kind else {
            return Err(Error::new(ErrorKind::Type, "Intl formatter receiver required").into());
        };
        let formatter = formatter.clone();
        match (method, &formatter) {
            (
                FormatMethod::NumberResolvedOptions,
                Formatter::Number {
                    locale,
                    compact,
                    currency,
                    percent,
                    grouping,
                    minimum,
                    maximum,
                },
            ) => {
                let result = self.object(ObjectKind::Ordinary)?;
                for (key, value) in [
                    ("locale", locale.as_str()),
                    ("numberingSystem", "latn"),
                    (
                        "style",
                        if currency.is_some() {
                            "currency"
                        } else if *percent {
                            "percent"
                        } else {
                            "decimal"
                        },
                    ),
                    ("notation", if *compact { "compact" } else { "standard" }),
                ] {
                    self.create_data_property(result, key.into(), Value::String(value.into()))?;
                }
                if let Some((code, display)) = currency {
                    self.create_data_property(
                        result,
                        "currency".into(),
                        Value::String(code.as_str().into()),
                    )?;
                    self.create_data_property(
                        result,
                        "currencyDisplay".into(),
                        Value::String(display.as_str().into()),
                    )?;
                }
                let group = if *grouping {
                    Value::String(if *compact { "min2" } else { "auto" }.into())
                } else {
                    Value::Boolean(false)
                };
                self.create_data_property(result, "useGrouping".into(), group)?;
                self.create_data_property(
                    result,
                    "minimumFractionDigits".into(),
                    Value::Number(*minimum as f64),
                )?;
                let max = maximum
                    .unwrap_or(if *percent || *compact { 0 } else { 3 })
                    .max(*minimum);
                self.create_data_property(
                    result,
                    "maximumFractionDigits".into(),
                    Value::Number(max as f64),
                )?;
                Ok(Value::Object(result))
            }
            (
                FormatMethod::NumberFormat | FormatMethod::NumberFormatToParts,
                Formatter::Number {
                    currency,
                    locale,
                    compact,
                    percent,
                    grouping,
                    minimum,
                    maximum,
                    ..
                },
            ) => {
                let mut value =
                    self.as_number(args.first().cloned().unwrap_or(Value::Undefined))?;
                if *percent {
                    value *= 100.0;
                }
                let suffix = if *compact && value.is_finite() && value.abs() >= 1000.0 {
                    let (d, s) = if value.abs() >= 1_000_000.0 {
                        (1_000_000.0, "M")
                    } else {
                        (1_000.0, "K")
                    };
                    value /= d;
                    s
                } else {
                    ""
                };
                let mut parts = Vec::new();
                if value.is_sign_negative() && !value.is_nan() {
                    parts.push(("minusSign", "-"));
                }
                if let Some((code, display)) = currency
                    && display != "name"
                {
                    let symbol = match (code.as_str(), display.as_str()) {
                        (_, "code") => code.as_str(),
                        ("JPY", _) if locale.split('-').next() == Some("ja") => "￥",
                        ("JPY", _) => "¥",
                        ("USD", _) => "$",
                        ("EUR", _) => "€",
                        ("GBP", _) => "£",
                        _ => code.as_str(),
                    };
                    parts.push(("currency", symbol));
                    if symbol == code {
                        parts.push(("literal", " "));
                    }
                }
                let default_precision = if *compact {
                    usize::from(value.abs() < 10.0)
                } else if *percent {
                    0
                } else {
                    3
                };
                let precision = maximum.unwrap_or(default_precision).max(*minimum);
                let digits = super::numbers::fixed_decimal(value.abs(), precision);
                if value.is_nan() {
                    parts.push(("nan", "NaN"));
                } else if value.is_infinite() {
                    parts.push(("infinity", "∞"));
                } else {
                    let (integer, fraction) = digits.split_once('.').unwrap_or((&digits, ""));
                    let mut rest = integer;
                    if *grouping && (!*compact || rest.len() >= 5) {
                        while rest.len() > 3 {
                            let (first, tail) = rest.split_at((rest.len() - 1) % 3 + 1);
                            parts.push(("integer", first));
                            parts.push(("group", ","));
                            rest = tail;
                        }
                    }
                    parts.push(("integer", rest));
                    let fraction = &fraction[..fraction.trim_end_matches('0').len().max(*minimum)];
                    if !fraction.is_empty() {
                        parts.push(("decimal", "."));
                        parts.push(("fraction", fraction));
                    }
                }
                if !suffix.is_empty() {
                    parts.push(("compact", suffix));
                }
                if *percent {
                    parts.push(("percentSign", "%"));
                }
                if let Some((code, display)) = currency
                    && display == "name"
                {
                    parts.push(("literal", " "));
                    parts.push((
                        "currency",
                        if code == "JPY" && locale.starts_with("ja") {
                            "円"
                        } else {
                            code.as_str()
                        },
                    ));
                }
                if matches!(method, FormatMethod::NumberFormat) {
                    let output: String = parts.into_iter().map(|(_, text)| text).collect();
                    return Ok(Value::String(output.as_str().into()));
                }
                let mut values = Vec::with_capacity(parts.len());
                for (kind, text) in parts {
                    let part = self.object(ObjectKind::Ordinary)?;
                    self.create_data_property(part, "type".into(), Value::String(kind.into()))?;
                    self.create_data_property(part, "value".into(), Value::String(text.into()))?;
                    values.push(Value::Object(part));
                }
                self.array_values(values.into_iter())
            }
            (FormatMethod::DateFormat, Formatter::Date(options)) => {
                let value = match args.first() {
                    None | Some(Value::Undefined) => super::date::epoch_millis(),
                    Some(value) => self.as_number(value.clone())?,
                };
                let text = datetime::format(options, value)?;
                Ok(Value::String(text.as_str().into()))
            }
            (FormatMethod::DateResolvedOptions, Formatter::Date(options)) => {
                let object = self.object(ObjectKind::Ordinary)?;
                let mut fields = vec![
                    ("locale", Value::String(options.locale.as_str().into())),
                    ("calendar", Value::String("gregory".into())),
                    ("numberingSystem", Value::String("latn".into())),
                    (
                        "timeZone",
                        Value::String(options.zone.iana_name().unwrap_or("UTC").into()),
                    ),
                    ("hour12", Value::Boolean(options.hour12.unwrap_or(true))),
                ];
                if options.year.is_some() {
                    fields.push(("year", Value::String("numeric".into())));
                }
                if options.month.is_some() {
                    fields.push(("month", Value::String("numeric".into())));
                }
                if options.day.is_some() {
                    fields.push(("day", Value::String("numeric".into())));
                }
                for (name, present) in [
                    ("hour", options.hour.is_some()),
                    ("minute", options.minute.is_some()),
                    ("second", options.second.is_some()),
                ] {
                    if present {
                        fields.push((name, Value::String("numeric".into())));
                    }
                }
                for (name, value) in fields {
                    self.set_property(object, name.into(), value)?;
                }
                Ok(Value::Object(object))
            }
            (FormatMethod::DateFormatToParts, Formatter::Date(options)) => {
                let value = match args.first() {
                    None | Some(Value::Undefined) => super::date::epoch_millis(),
                    Some(value) => self.as_number(value.clone())?,
                };
                let parts = datetime::format_parts(options, value)?;
                let mut values = Vec::with_capacity(parts.len());
                for part in parts {
                    let object = self.object(ObjectKind::Ordinary)?;
                    self.set_property(object, "type".into(), Value::String(part.kind.into()))?;
                    self.set_property(
                        object,
                        "value".into(),
                        Value::String(part.value.as_str().into()),
                    )?;
                    values.push(Value::Object(object));
                }
                self.array_values(values.into_iter())
            }
            (FormatMethod::RelativeFormat, Formatter::Relative { japanese, auto }) => {
                let number = self.as_number(args.first().cloned().unwrap_or(Value::Undefined))?;
                let unit = self
                    .as_string(args.get(1).cloned().unwrap_or(Value::Undefined))?
                    .to_string_lossy();
                let text = relative_time(number, &unit, *japanese, *auto)?;
                Ok(Value::String(text.as_str().into()))
            }
            (
                FormatMethod::ListOptions,
                Formatter::List {
                    locale,
                    kind,
                    style,
                },
            ) => {
                let object = self.object(ObjectKind::Ordinary)?;
                for (key, value) in [("locale", locale), ("type", kind), ("style", style)] {
                    self.create_data_property(
                        object,
                        key.into(),
                        Value::String(value.as_str().into()),
                    )?;
                }
                Ok(Value::Object(object))
            }
            (
                FormatMethod::ListFormat | FormatMethod::ListParts,
                Formatter::List {
                    locale,
                    kind,
                    style,
                },
            ) => {
                let mut values = Vec::new();
                if let Some(input) = args.first().filter(|v| **v != Value::Undefined) {
                    let mut iter = self.iterate(input.clone())?;
                    while let Some(value) = iter.next(self)? {
                        let Value::String(item) = value else {
                            let _ = iter.close(self);
                            return Err(Error::new(
                                ErrorKind::Type,
                                "list elements must be strings",
                            )
                            .into());
                        };
                        self.charge(1 + item.units().len())?;
                        values.push(item);
                    }
                }
                let mut parts = Vec::new();
                let mut output = Vec::new();
                let count = values.len();
                for (i, item) in values.into_iter().enumerate() {
                    let sep = list_separator(locale, kind, style, i + 1 == count, count);
                    for (key, value) in [("literal", super::JsString::from(sep)), ("element", item)]
                    {
                        if key == "literal" && i == 0 {
                            continue;
                        }
                        if matches!(method, FormatMethod::ListParts) {
                            let part = self.object(ObjectKind::Ordinary)?;
                            self.create_data_property(
                                part,
                                "type".into(),
                                Value::String(key.into()),
                            )?;
                            self.create_data_property(part, "value".into(), Value::String(value))?;
                            parts.push(Value::Object(part));
                        } else {
                            output.extend_from_slice(value.units());
                        }
                    }
                }
                if matches!(method, FormatMethod::ListParts) {
                    self.array_values(parts.into_iter())
                } else {
                    Ok(Value::String(super::JsString::from_units(output)))
                }
            }
            _ => Err(Error::new(ErrorKind::Type, "Intl formatter method mismatch").into()),
        }
    }
}

fn parse_locale(tag: &str) -> Result<Locale, Error> {
    if tag.contains('_') || !tag.split('-').next().is_some_and(valid_language) {
        return Err(invalid_locale());
    }
    Locale::try_from_str(tag).map_err(|_| invalid_locale())
}

fn valid_language(language: &str) -> bool {
    matches!(language.len(), 2..=3 | 5..=8)
        && language.bytes().all(|byte| byte.is_ascii_alphabetic())
}

fn locale_key(key: &str) -> Key {
    key.parse().expect("known Unicode locale keyword")
}

fn invalid_locale() -> Error {
    Error::new(ErrorKind::Range, "invalid language tag or locale option")
}

fn locale_receiver() -> Error {
    Error::new(ErrorKind::Type, "Intl.Locale receiver required")
}

fn relative_time(value: f64, unit: &str, japanese: bool, auto: bool) -> Result<String, Error> {
    if !value.is_finite() {
        return Err(Error::new(ErrorKind::Range, "Non-finite relative time"));
    }
    let unit = unit.strip_suffix('s').unwrap_or(unit);
    let (suffix, words, ja_words) = match unit {
        "second" => ("秒", ["", "now", ""], ["", "今", ""]),
        "minute" => ("分", ["", "this minute", ""], ["", "1 分以内", ""]),
        "hour" => ("時間", ["", "this hour", ""], ["", "1 時間以内", ""]),
        "day" => (
            "日",
            ["yesterday", "today", "tomorrow"],
            ["昨日", "今日", "明日"],
        ),
        "week" => (
            "週間",
            ["last week", "this week", "next week"],
            ["先週", "今週", "来週"],
        ),
        "month" => (
            "か月",
            ["last month", "this month", "next month"],
            ["先月", "今月", "来月"],
        ),
        "quarter" => (
            "四半期",
            ["last quarter", "this quarter", "next quarter"],
            ["前四半期", "今四半期", "翌四半期"],
        ),
        "year" => (
            "年",
            ["last year", "this year", "next year"],
            ["昨年", "今年", "来年"],
        ),
        _ => return Err(Error::new(ErrorKind::Range, "Invalid relative time unit")),
    };
    if auto && value.abs() <= 1.0 && value.fract() == 0.0 {
        let word = (if japanese { ja_words } else { words })[(value + 1.0) as usize];
        if !word.is_empty() {
            return Ok(word.to_owned());
        }
    }
    let count = value.abs();
    let past = value.is_sign_negative();
    if japanese {
        let direction = if past { "前" } else { "後" };
        return Ok(format!("{count} {suffix}{direction}"));
    }
    let plural = if count == 1.0 { "" } else { "s" };
    let time = format!("{count} {unit}{plural}");
    Ok(if past {
        format!("{time} ago")
    } else {
        format!("in {time}")
    })
}

// English fallback and Japanese list patterns. Keep literals identical for formatToParts.
fn list_separator(locale: &str, kind: &str, style: &str, last: bool, count: usize) -> &'static str {
    if locale.split('-').next() == Some("ja") {
        return if last && kind == "disjunction" {
            "または"
        } else {
            "、"
        };
    }
    if kind == "unit" {
        return if style == "narrow" { " " } else { ", " };
    }
    if !last {
        return ", ";
    }
    let comma = count > 2 && !locale.starts_with("en-GB");
    match (kind, style, comma) {
        ("disjunction", _, true) => ", or ",
        ("disjunction", _, false) => " or ",
        (_, "short", true) => ", & ",
        (_, "short", false) => " & ",
        (_, "narrow", _) => ", ",
        (_, _, true) => ", and ",
        _ => " and ",
    }
}
