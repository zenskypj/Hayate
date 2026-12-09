use std::time::{SystemTime, UNIX_EPOCH};

use time::{
    Date, Month, OffsetDateTime, SignedDuration, UtcOffset, format_description::well_known::Rfc2822,
};

use super::{
    Error, ErrorKind, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    properties::Attributes, symbols::WellKnown,
};

const DAY_MS: f64 = 86_400_000.0;

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Constructor,
    Now,
    Parse,
    Utc,
    GetTime,
    SetTime,
    SetDate(bool),
    SetClock(ClockField, bool),
    Iso,
    Json,
    ToString,
    UtcString,
    Get(Field, bool),
    ToPrimitive,
    ToLocaleString,
    ToLocaleDateString,
    ToLocaleTimeString,
    ToDateString,
    ToTimeString,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Field {
    Year,
    Month,
    Date,
    Day,
    Hours,
    Minutes,
    Seconds,
    Milliseconds,
    Offset,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum ClockField {
    Hours,
    Minutes,
    Seconds,
    Milliseconds,
}

impl Realm {
    pub(super) fn install_date(&mut self) {
        let constructor = self.date_function("Date", 7, Method::Constructor);
        let prototype = self.builtin(ObjectKind::Date(f64::NAN));
        self.link_constructor(constructor, prototype);
        self.define_global("Date", constructor);
        for (owner, name, length, method) in [
            (constructor, "now", 0, Method::Now),
            (constructor, "parse", 1, Method::Parse),
            (constructor, "UTC", 7, Method::Utc),
            (prototype, "getTime", 0, Method::GetTime),
            (prototype, "setTime", 1, Method::SetTime),
            (prototype, "setDate", 1, Method::SetDate(false)),
            (prototype, "setUTCDate", 1, Method::SetDate(true)),
            (prototype, "toISOString", 0, Method::Iso),
            (prototype, "toJSON", 1, Method::Json),
            (prototype, "toString", 0, Method::ToString),
            (prototype, "toUTCString", 0, Method::UtcString),
            (prototype, "toLocaleString", 0, Method::ToLocaleString),
            (
                prototype,
                "toLocaleDateString",
                0,
                Method::ToLocaleDateString,
            ),
            (
                prototype,
                "toLocaleTimeString",
                0,
                Method::ToLocaleTimeString,
            ),
            (prototype, "toDateString", 0, Method::ToDateString),
            (prototype, "toTimeString", 0, Method::ToTimeString),
            (prototype, "toGMTString", 0, Method::UtcString),
            (
                prototype,
                "getTimezoneOffset",
                0,
                Method::Get(Field::Offset, false),
            ),
        ] {
            let function = self.date_function(name, length, method);
            self.install_builtin_method(owner, name, function);
        }
        let value_of = self.date_function("valueOf", 0, Method::GetTime);
        self.install_builtin_method(prototype, "valueOf", value_of);
        for (suffix, field) in [
            ("FullYear", Field::Year),
            ("Month", Field::Month),
            ("Date", Field::Date),
            ("Day", Field::Day),
            ("Hours", Field::Hours),
            ("Minutes", Field::Minutes),
            ("Seconds", Field::Seconds),
            ("Milliseconds", Field::Milliseconds),
        ] {
            for (prefix, utc) in [("get", false), ("getUTC", true)] {
                let name = format!("{prefix}{suffix}");
                let function = self.date_function(&name, 0, Method::Get(field, utc));
                self.install_builtin_method(prototype, &name, function);
            }
        }
        for (suffix, field, length) in [
            ("Hours", ClockField::Hours, 4),
            ("Minutes", ClockField::Minutes, 3),
            ("Seconds", ClockField::Seconds, 2),
            ("Milliseconds", ClockField::Milliseconds, 1),
        ] {
            for (prefix, utc) in [("set", false), ("setUTC", true)] {
                let name = format!("{prefix}{suffix}");
                let function = self.date_function(&name, length, Method::SetClock(field, utc));
                self.install_builtin_method(prototype, &name, function);
            }
        }
        let primitive = self.date_function("[Symbol.toPrimitive]", 1, Method::ToPrimitive);
        let key = self.symbol_key(WellKnown::ToPrimitive);
        self.objects[prototype.0]
            .properties
            .insert(key.clone(), Value::Object(primitive));
        self.objects[prototype.0]
            .descriptors
            .insert(key, Attributes::data(false, false, true));
    }

    fn date_function(&mut self, name: &str, length: u8, method: Method) -> ObjectId {
        let function = self.builtin(ObjectKind::Native(Native::Date(method)));
        let object = &mut self.objects[function.0];
        for (key, value) in [
            ("name", Value::String(name.into())),
            ("length", Value::Number(f64::from(length))),
        ] {
            object.properties.insert(key.into(), value);
            object
                .descriptors
                .insert(key.into(), Attributes::data(false, false, true));
        }
        function
    }

    pub(super) fn construct_date(
        &mut self,
        constructor: ObjectId,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let value = match arguments.as_slice() {
            [] => epoch_millis(),
            [value] if self.date_value(value).is_some() => self.date_value(value).unwrap(),
            [value] => {
                let value = self.to_primitive(value.clone(), "default")?;
                match value {
                    Value::String(text) => self.parse_date_text(text)?,
                    value => self.as_number(value)?,
                }
            }
            _ => self.date_components(arguments, false)?,
        };
        let prototype = self.read_property(&Value::Object(constructor), &"prototype".into())?;
        let date = self.object(ObjectKind::Date(time_clip(value)))?;
        if let Value::Object(prototype) = prototype {
            self.objects[date.0].prototype = Some(prototype);
        }
        Ok(Value::Object(date))
    }

    fn date_value(&self, receiver: &Value) -> Option<f64> {
        let Value::Object(id) = receiver else {
            return None;
        };
        match self.objects[id.0].kind {
            ObjectKind::Date(value) => Some(value),
            _ => None,
        }
    }

    fn parse_date_text(&mut self, text: super::JsString) -> RuntimeResult<f64> {
        self.charge(1 + text.units().len())?;
        let text = text.to_string_lossy();
        Ok(parse_iso(&text, self.web_time_zone.as_ref())
            .or_else(|| OffsetDateTime::parse(&text, &Rfc2822).ok().map(millis))
            .map_or(f64::NAN, time_clip))
    }

    fn date_components(&mut self, arguments: Vec<Value>, utc: bool) -> RuntimeResult<f64> {
        let mut values = [f64::NAN, 0., 1., 0., 0., 0., 0.];
        for (slot, value) in values.iter_mut().zip(arguments) {
            let number = self.as_number(value)?;
            *slot = number.trunc();
        }
        let [mut year, month, day, hour, minute, second, millisecond] = values;
        if !values.iter().all(|value| value.is_finite()) {
            return Ok(f64::NAN);
        }
        if (0.0..=99.0).contains(&year) {
            year += 1900.0;
        }
        year += (month / 12.0).floor();
        let month = month.rem_euclid(12.0) as u8 + 1;
        let Some(first) =
            Date::from_calendar_date(year as i32, Month::try_from(month).unwrap(), 1).ok()
        else {
            return Ok(f64::NAN);
        };
        let wall = millis(first.midnight().assume_utc())
            + (day - 1.0) * DAY_MS
            + (hour * 3600.0 + minute * 60.0 + second) * 1000.0
            + millisecond;
        Ok(time_clip(if utc {
            wall
        } else {
            wall_to_utc(wall, self.web_time_zone.as_ref())
        }))
    }

    pub(super) fn date_native(
        &mut self,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let mut arguments = arguments.into_iter();
        match method {
            Method::Constructor => {
                return Ok(Value::String(
                    local_string(epoch_millis(), self.web_time_zone.as_ref())
                        .as_str()
                        .into(),
                ));
            }
            Method::Now => return Ok(Value::Number(epoch_millis().trunc())),
            Method::Parse => {
                let text = self.as_string(arguments.next().unwrap_or(Value::Undefined))?;
                return self.parse_date_text(text).map(Value::Number);
            }
            Method::Utc => {
                return self
                    .date_components(arguments.collect(), true)
                    .map(Value::Number);
            }
            Method::Json => {
                let receiver = Value::Object(self.to_object(receiver)?);
                let numeric = self.to_primitive(receiver.clone(), "number")?;
                if matches!(numeric, Value::Number(value) if !value.is_finite()) {
                    return Ok(Value::Null);
                }
                let format = self.read_property(&receiver, &"toISOString".into())?;
                return self.call(format, receiver, Vec::new());
            }
            Method::ToLocaleString | Method::ToLocaleDateString | Method::ToLocaleTimeString => {
                let args: Vec<Value> = arguments.collect();
                let Some(millis) = self.date_value(&receiver) else {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "Date method called on incompatible receiver",
                    )
                    .into());
                };
                if !millis.is_finite() {
                    return Ok(Value::String("Invalid Date".into()));
                }
                let locale = match args.first() {
                    Some(Value::String(tag)) => tag.to_string_lossy(),
                    Some(Value::Object(_)) => {
                        let tag = self.as_string(args[0].clone())?;
                        tag.to_string_lossy()
                    }
                    _ => self.web_preferences.preferred_language(),
                };
                let options = args.get(1).cloned().unwrap_or(Value::Undefined);
                let options = if options.nullish() {
                    None
                } else {
                    Some(self.to_object(options)?)
                };
                let defaults = match method {
                    Method::ToLocaleDateString => super::intl::DateDefaults::Date,
                    Method::ToLocaleTimeString => super::intl::DateDefaults::Time,
                    _ => super::intl::DateDefaults::Both,
                };
                let text = self.format_date_locale(millis, locale, options, defaults)?;
                return Ok(Value::String(text.as_str().into()));
            }
            Method::ToDateString | Method::ToTimeString => {
                let Some(millis) = self.date_value(&receiver) else {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "Date method called on incompatible receiver",
                    )
                    .into());
                };
                if !millis.is_finite() {
                    return Ok(Value::String("Invalid Date".into()));
                }
                let locale = "en-US".to_owned();
                let options = self.format_date_locale(
                    millis,
                    locale,
                    None,
                    if matches!(method, Method::ToDateString) {
                        super::intl::DateDefaults::Date
                    } else {
                        super::intl::DateDefaults::Time
                    },
                )?;
                return Ok(Value::String(options.as_str().into()));
            }
            Method::ToPrimitive => {
                if !matches!(receiver, Value::Object(_)) {
                    return Err(invalid_receiver());
                }
                let hint = arguments.next().unwrap_or(Value::Undefined);
                let Value::String(hint) = hint else {
                    return Err(Error::new(ErrorKind::Type, "invalid Date conversion hint").into());
                };
                let prefer_string = match hint.to_string_lossy().as_str() {
                    "default" | "string" => true,
                    "number" => false,
                    _ => {
                        return Err(
                            Error::new(ErrorKind::Type, "invalid Date conversion hint").into()
                        );
                    }
                };
                return self.ordinary_primitive(receiver, prefer_string);
            }
            _ => {}
        }
        let value = self.date_value(&receiver).ok_or_else(invalid_receiver)?;
        match method {
            Method::GetTime => Ok(Value::Number(value)),
            Method::SetTime => {
                let value =
                    time_clip(self.as_number(arguments.next().unwrap_or(Value::Undefined))?);
                let Value::Object(id) = receiver else {
                    unreachable!()
                };
                self.objects[id.0].kind = ObjectKind::Date(value);
                Ok(Value::Number(value))
            }
            Method::SetDate(utc) => {
                let day = self.as_number(arguments.next().unwrap_or(Value::Undefined))?;
                let value = if let Some(date) = timestamp(value) {
                    let zone = self.web_time_zone.as_ref();
                    let wall = if utc {
                        value
                    } else {
                        value + f64::from(local_offset(date, zone).whole_seconds()) * 1000.0
                    };
                    let date = if utc {
                        date
                    } else {
                        date.to_offset(local_offset(date, zone))
                    };
                    let adjusted = wall + (day.trunc() - f64::from(date.day())) * DAY_MS;
                    time_clip(if utc {
                        adjusted
                    } else {
                        wall_to_utc(adjusted, zone)
                    })
                } else {
                    f64::NAN
                };
                let Value::Object(id) = receiver else {
                    unreachable!()
                };
                self.objects[id.0].kind = ObjectKind::Date(value);
                Ok(Value::Number(value))
            }
            Method::SetClock(field, utc) => {
                let first = match field {
                    ClockField::Hours => 0,
                    ClockField::Minutes => 1,
                    ClockField::Seconds => 2,
                    ClockField::Milliseconds => 3,
                };
                let mut supplied = [None; 4];
                supplied[first] =
                    Some(self.as_number(arguments.next().unwrap_or(Value::Undefined))?);
                for (slot, argument) in supplied[first + 1..].iter_mut().zip(arguments) {
                    *slot = Some(self.as_number(argument)?);
                }
                let Some(date) = timestamp(value) else {
                    return Ok(Value::Number(f64::NAN));
                };
                let zone = self.web_time_zone.as_ref();
                let date = if utc {
                    date
                } else {
                    date.to_offset(local_offset(date, zone))
                };
                let defaults = [
                    f64::from(date.hour()),
                    f64::from(date.minute()),
                    f64::from(date.second()),
                    f64::from(date.millisecond()),
                ];
                let [hour, minute, second, millisecond] =
                    core::array::from_fn(|i| supplied[i].unwrap_or(defaults[i]).trunc());
                let time = hour * 3_600_000.0 + minute * 60_000.0 + second * 1000.0 + millisecond;
                let wall = millis(date.date().midnight().assume_utc()) + time;
                let clipped = time_clip(if utc { wall } else { wall_to_utc(wall, zone) });
                let Value::Object(id) = receiver else {
                    unreachable!()
                };
                self.objects[id.0].kind = ObjectKind::Date(clipped);
                Ok(Value::Number(clipped))
            }
            Method::Iso => {
                let Some(date) = timestamp(value) else {
                    return Err(Error::new(ErrorKind::Range, "Invalid time value").into());
                };
                let year = if (0..=9999).contains(&date.year()) {
                    format!("{:04}", date.year())
                } else {
                    format!("{:+07}", date.year())
                };
                let iso = format!(
                    "{year}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
                    u8::from(date.month()),
                    date.day(),
                    date.hour(),
                    date.minute(),
                    date.second(),
                    date.millisecond(),
                );
                Ok(Value::String(iso.as_str().into()))
            }
            Method::ToString => Ok(Value::String(
                local_string(value, self.web_time_zone.as_ref())
                    .as_str()
                    .into(),
            )),
            Method::UtcString => {
                let text = timestamp(value).map_or_else(|| "Invalid Date".to_owned(), utc_string);
                Ok(Value::String(text.as_str().into()))
            }
            Method::Get(field, utc) => {
                Ok(Value::Number(timestamp(value).map_or(f64::NAN, |date| {
                    let date = if utc {
                        date
                    } else {
                        date.to_offset(local_offset(date, self.web_time_zone.as_ref()))
                    };
                    match field {
                        Field::Year => f64::from(date.year()),
                        Field::Month => f64::from(u8::from(date.month()) - 1),
                        Field::Date => f64::from(date.day()),
                        Field::Day => f64::from(date.weekday().number_days_from_sunday()),
                        Field::Hours => f64::from(date.hour()),
                        Field::Minutes => f64::from(date.minute()),
                        Field::Seconds => f64::from(date.second()),
                        Field::Milliseconds => f64::from(date.millisecond()),
                        Field::Offset => -f64::from(date.offset().whole_seconds()) / 60.0,
                    }
                })))
            }
            _ => unreachable!(),
        }
    }
}

fn invalid_receiver() -> super::Fault {
    Error::new(ErrorKind::Type, "Date receiver required").into()
}

pub(super) fn epoch_millis() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or_else(
        |error| -(error.duration().as_secs_f64() * 1000.0),
        |time| time.as_secs_f64() * 1000.0,
    )
}

fn time_clip(value: f64) -> f64 {
    if value.abs() <= 8.64e15 {
        value.trunc() + 0.0
    } else {
        f64::NAN
    }
}

fn timestamp(value: f64) -> Option<OffsetDateTime> {
    value
        .is_finite()
        .then(|| OffsetDateTime::from_unix_timestamp_nanos((value as i128) * 1_000_000).ok())
        .flatten()
}

fn millis(date: OffsetDateTime) -> f64 {
    (date.unix_timestamp_nanos() / 1_000_000) as f64
}

pub(super) fn local_offset(date: OffsetDateTime, zone: Option<&jiff::tz::TimeZone>) -> UtcOffset {
    if let Some(zone) = zone {
        let instant = date.unix_timestamp().clamp(
            jiff::Timestamp::MIN.as_second(),
            jiff::Timestamp::MAX.as_second(),
        );
        let instant = jiff::Timestamp::from_second(instant).unwrap();
        UtcOffset::from_whole_seconds(zone.to_offset(instant).seconds()).unwrap_or(UtcOffset::UTC)
    } else {
        UtcOffset::local_offset_at(date).unwrap_or(UtcOffset::UTC)
    }
}

fn wall_to_utc(wall: f64, zone: Option<&jiff::tz::TimeZone>) -> f64 {
    let local_offset = |date| local_offset(date, zone);
    let Some(date) = timestamp(wall) else {
        return f64::NAN;
    };
    let before = date
        .checked_sub(SignedDuration::days(1))
        .map_or_else(|| local_offset(date), local_offset);
    let after = date
        .checked_add(SignedDuration::days(1))
        .map_or_else(|| local_offset(date), local_offset);
    let earlier = wall - f64::from(before.whole_seconds()) * 1000.0;
    let later = wall - f64::from(after.whole_seconds()) * 1000.0;
    if before == after || timestamp(earlier).is_some_and(|date| local_offset(date) == before) {
        earlier
    } else if timestamp(later).is_some_and(|date| local_offset(date) == after) {
        later
    } else {
        earlier
    }
}

fn parse_iso(text: &str, zone: Option<&jiff::tz::TimeZone>) -> Option<f64> {
    let (date, time) = text
        .split_once('T')
        .map_or((text, None), |(date, time)| (date, Some(time)));
    let extended = date.starts_with(['+', '-']);
    let (year, rest) = date.split_at_checked(if extended { 7 } else { 4 })?;
    let digits = if extended { &year[1..] } else { year };
    if !digits.bytes().all(|byte| byte.is_ascii_digit()) || year == "-000000" {
        return None;
    }
    let (month, day) = if rest.is_empty() {
        (1, 1)
    } else {
        let rest = rest.strip_prefix('-')?;
        let (month, day) = rest
            .split_once('-')
            .map_or((rest, None), |(month, day)| (month, Some(day)));
        (
            fixed_digits(month, 2)? as u8,
            day.map_or(Some(1), |day| fixed_digits(day, 2))?,
        )
    };
    if !(1..=31).contains(&day) {
        return None;
    }
    let date =
        Date::from_calendar_date(year.parse().ok()?, Month::try_from(month).ok()?, 1).ok()?;
    let base = millis(date.midnight().assume_utc()) + f64::from(day - 1) * DAY_MS;
    let Some(time) = time else {
        return Some(base);
    };
    let (time, offset) = if let Some(time) = time.strip_suffix('Z') {
        (time, Some(0))
    } else if let Some(index) = time.find(['+', '-']) {
        let (time, zone) = time.split_at(index);
        let (hours, minutes) = zone[1..]
            .split_once(':')
            .or_else(|| zone[1..].split_at_checked(2))?;
        let hours = fixed_digits(hours, 2)?;
        let minutes = fixed_digits(minutes, 2)?;
        if hours > 23 || minutes > 59 {
            return None;
        }
        let sign = if zone.starts_with('-') { -1 } else { 1 };
        (time, Some(sign * i32::from(hours * 60 + minutes)))
    } else {
        (time, None)
    };
    let (hour, rest) = time.split_once(':')?;
    let (minute, tail) = rest
        .split_once(':')
        .map_or((rest, None), |(minute, tail)| (minute, Some(tail)));
    let hour = fixed_digits(hour, 2)?;
    let minute = fixed_digits(minute, 2)?;
    let (second, fraction) = if let Some(tail) = tail {
        let (second, fraction) = tail
            .split_once('.')
            .map_or((tail, None), |(second, fraction)| (second, Some(fraction)));
        (
            fixed_digits(second, 2)?,
            fraction.map_or(Some(0), |fraction| fixed_digits(fraction, 3))?,
        )
    } else {
        (0, 0)
    };
    if hour > 24 || minute > 59 || second > 59 || (hour == 24 && (minute | second | fraction) != 0)
    {
        return None;
    }
    let wall = base
        + (f64::from(hour) * 3600.0 + f64::from(minute) * 60.0 + f64::from(second)) * 1000.0
        + f64::from(fraction);
    Some(match offset {
        Some(offset) => wall - f64::from(offset) * 60_000.0,
        None => wall_to_utc(wall, zone),
    })
}

fn fixed_digits(text: &str, length: usize) -> Option<u16> {
    if text.len() == length && text.bytes().all(|byte| byte.is_ascii_digit()) {
        text.parse().ok()
    } else {
        None
    }
}

fn utc_string(date: OffsetDateTime) -> String {
    format!(
        "{}, {:02} {} {:04} {:02}:{:02}:{:02} GMT",
        &date.weekday().to_string()[..3],
        date.day(),
        &date.month().to_string()[..3],
        date.year(),
        date.hour(),
        date.minute(),
        date.second(),
    )
}

fn local_string(value: f64, zone: Option<&jiff::tz::TimeZone>) -> String {
    let Some(date) = timestamp(value) else {
        return "Invalid Date".to_owned();
    };
    let offset = local_offset(date, zone);
    let date = date.to_offset(offset);
    let minutes = offset.whole_minutes();
    let sign = if minutes < 0 { '-' } else { '+' };
    format!(
        "{} {} {:02} {:04} {:02}:{:02}:{:02} GMT{sign}{:02}{:02}",
        &date.weekday().to_string()[..3],
        &date.month().to_string()[..3],
        date.day(),
        date.year(),
        date.hour(),
        date.minute(),
        date.second(),
        minutes.unsigned_abs() / 60,
        minutes.unsigned_abs() % 60,
    )
}
