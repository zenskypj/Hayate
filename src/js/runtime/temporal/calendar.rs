//! Convert JavaScript property bags once, in observable property order. Calendar
//! arithmetic stays in temporal_rs so a leap month is not treated as an ISO month.
use super::*;
use temporal_rs::{
    MonthCode, TemporalError,
    fields::DateTimeFields,
    options::{DifferenceSettings, DisplayCalendar, Overflow},
    partial::{PartialDate, PartialDateTime},
};

pub(super) fn checked<T>(result: Result<T, TemporalError>) -> RuntimeResult<T> {
    result.map_err(|err| {
        let kind = match err.kind() {
            temporal_rs::error::ErrorKind::Type => ErrorKind::Type,
            temporal_rs::error::ErrorKind::Syntax => ErrorKind::Syntax,
            _ => ErrorKind::Range,
        };
        Error::new(kind, err.to_string()).into()
    })
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum FieldSet {
    Date,
    DateTime,
    YearMonth,
    Year,
    Day,
}

pub(super) fn check_annotations(text: &str) -> RuntimeResult<()> {
    for item in text.split('[').skip(1) {
        let Some(item) = item.strip_suffix(']') else {
            continue;
        };
        let annotation = item.strip_prefix('!').unwrap_or(item);
        if let Some(name) = annotation.strip_prefix("u-ca=") {
            check_identifier(name)?;
        } else if !annotation.contains('=')
            && !annotation.starts_with(['+', '-'])
            && annotation.split('/').any(|part| {
                !part.starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '.' | '_'))
            })
        {
            return Err(Error::new(ErrorKind::Range, "invalid time zone annotation").into());
        }
    }
    Ok(())
}

fn check_identifier(name: &str) -> RuntimeResult<()> {
    // Intl accepts the fallback identifier, Temporal requires a specific calendar.
    if name.eq_ignore_ascii_case("islamic") {
        return Err(Error::new(ErrorKind::Range, "ambiguous calendar identifier").into());
    }
    Ok(())
}

pub(super) fn id(value: Value) -> RuntimeResult<Calendar> {
    match value {
        Value::Undefined => Ok(Calendar::ISO),
        Value::String(text) => {
            let name = text.to_string_lossy();
            check_identifier(&name)?;
            checked(Calendar::try_from_utf8(name.as_bytes()))
        }
        _ => Err(Error::new(ErrorKind::Type, "calendar must be a string").into()),
    }
}

pub(super) fn iso(date: &PlainDate) -> IsoDate {
    let d = date.with_calendar(Calendar::ISO);
    (d.year(), d.month(), d.day())
}

pub(super) fn time(d: &PlainDateTime) -> IsoTime {
    (
        d.hour(),
        d.minute(),
        d.second(),
        d.millisecond(),
        d.microsecond(),
        d.nanosecond(),
    )
}

pub(super) fn datetime(d: &PlainDate, t: IsoTime) -> RuntimeResult<PlainDateTime> {
    let (y, m, day) = iso(d);
    checked(PlainDateTime::try_new(
        y,
        m,
        day,
        t.0,
        t.1,
        t.2,
        t.3,
        t.4,
        t.5,
        d.calendar().clone(),
    ))
}

pub(super) fn field(d: &PlainDate, field: DateField) -> Value {
    use DateField::*;
    match field {
        CalendarId => Value::String(d.calendar().identifier().into()),
        Era => d
            .era()
            .map_or(Value::Undefined, |s| Value::String(s.as_str().into())),
        EraYear => d
            .era_year()
            .map_or(Value::Undefined, |i| Value::Number(i.into())),
        Year => Value::Number(d.year().into()),
        Month => Value::Number(d.month().into()),
        MonthCode => Value::String(d.month_code().as_str().into()),
        Day => Value::Number(d.day().into()),
        DayOfYear => Value::Number(d.day_of_year().into()),
        DayOfWeek => Value::Number(d.day_of_week().into()),
        DaysInMonth => Value::Number(d.days_in_month().into()),
        DaysInWeek => Value::Number(d.days_in_week().into()),
        DaysInYear => Value::Number(d.days_in_year().into()),
        InLeapYear => Value::Boolean(d.in_leap_year()),
        MonthsInYear => Value::Number(d.months_in_year().into()),
        WeekOfYear => d
            .week_of_year()
            .map_or(Value::Undefined, |i| Value::Number(i.into())),
        YearOfWeek => d
            .year_of_week()
            .map_or(Value::Undefined, |i| Value::Number(i.into())),
    }
}

impl Realm {
    pub(super) fn calendar_overflow(&mut self, options: &Value) -> RuntimeResult<Overflow> {
        match self
            .temporal_option(options, "overflow", "constrain")?
            .as_str()
        {
            "constrain" => Ok(Overflow::Constrain),
            "reject" => Ok(Overflow::Reject),
            _ => Err(Error::new(ErrorKind::Range, "invalid overflow option").into()),
        }
    }

    pub(super) fn calendar_display(&mut self, options: &Value) -> RuntimeResult<DisplayCalendar> {
        match self
            .temporal_option(options, "calendarName", "auto")?
            .as_str()
        {
            "auto" => Ok(DisplayCalendar::Auto),
            "always" => Ok(DisplayCalendar::Always),
            "never" => Ok(DisplayCalendar::Never),
            "critical" => Ok(DisplayCalendar::Critical),
            _ => Err(Error::new(ErrorKind::Range, "invalid calendarName").into()),
        }
    }

    pub(super) fn time_overflow(
        &mut self,
        options: &Value,
        negative: bool,
    ) -> RuntimeResult<Overflow> {
        let mode = self.calendar_overflow(options)?;
        if negative && matches!(mode, Overflow::Reject) {
            return Err(Error::new(ErrorKind::Range, "negative clock field").into());
        }
        Ok(mode)
    }

    pub(super) fn calendar_fields(
        &mut self,
        bag: &Value,
        cal: &Calendar,
        set: FieldSet,
    ) -> RuntimeResult<(DateTimeFields, bool)> {
        let mut negative = false;
        let mut fields = DateTimeFields::default();
        let date = &mut fields.calendar_fields;
        let time = &mut fields.time;
        for key in [
            "day",
            "era",
            "eraYear",
            "hour",
            "microsecond",
            "millisecond",
            "minute",
            "month",
            "monthCode",
            "nanosecond",
            "second",
            "year",
        ] {
            if (set == FieldSet::Day && key != "day")
                || (set == FieldSet::Year && !matches!(key, "year" | "era" | "eraYear"))
                || (set == FieldSet::YearMonth && key == "day")
                || (set != FieldSet::DateTime
                    && matches!(
                        key,
                        "hour" | "microsecond" | "millisecond" | "minute" | "nanosecond" | "second"
                    ))
                || (cal.is_iso() && matches!(key, "era" | "eraYear"))
            {
                continue;
            }
            let v = self.read_property(bag, &key.into())?;
            if v == Value::Undefined {
                continue;
            }
            if matches!(key, "monthCode" | "era") {
                let Value::String(s) = self.to_primitive(v, "string")? else {
                    return Err(Error::new(ErrorKind::Type, "expected a string field").into());
                };
                let s = s.to_string_lossy();
                if key == "monthCode" {
                    date.month_code = Some(checked(MonthCode::try_from_utf8(s.as_bytes()))?);
                } else {
                    date.era = Some(
                        s.parse()
                            .map_err(|_| Error::new(ErrorKind::Range, "invalid era"))?,
                    );
                }
                continue;
            }
            let i = self.temporal_integer(v)?;
            if i < 1 && matches!(key, "month" | "day") {
                return Err(Error::new(ErrorKind::Range, "expected a positive date field").into());
            }
            negative |= i < 0 && !matches!(key, "year" | "eraYear");
            let small = Some(i.clamp(0, 255) as u8);
            let subsecond = Some(i.clamp(0, 65535) as u16);
            match key {
                "year" => date.year = Some(i),
                "eraYear" => date.era_year = Some(i),
                "day" => date.day = small,
                "month" => date.month = small,
                "hour" => time.hour = small,
                "minute" => time.minute = small,
                "second" => time.second = small,
                "millisecond" => time.millisecond = subsecond,
                "microsecond" => time.microsecond = subsecond,
                "nanosecond" => time.nanosecond = subsecond,
                _ => unreachable!(),
            }
        }
        Ok((fields, negative))
    }

    pub(super) fn calendar_date(
        &mut self,
        value: Value,
        options: &Value,
    ) -> RuntimeResult<PlainDate> {
        let result = match &value {
            Value::String(s) => {
                let text = s.to_string_lossy();
                check_annotations(&text)?;
                checked(PlainDate::from_utf8(text.as_bytes()))?
            }
            Value::Object(id) => {
                if let ObjectKind::Temporal(t) = &self.objects[id.0].kind {
                    match &**t {
                        TemporalValue::PlainDate(d) => d.clone(),
                        TemporalValue::PlainDateTime(d) => d.to_plain_date(),
                        TemporalValue::ZonedDateTime(z, c) => {
                            let ((y, m, d), _) = zoned::local(z);
                            checked(PlainDate::try_new(y, m, d, c.clone()))?
                        }
                        _ => return Err(Error::new(ErrorKind::Type, "expected a date").into()),
                    }
                } else {
                    let calendar = id_from_bag(self, &value)?;
                    let fields = self.calendar_fields(&value, &calendar, FieldSet::Date)?.0;
                    let overflow = self.calendar_overflow(options)?;
                    let mut partial = PartialDate::default();
                    partial.calendar = calendar;
                    partial.calendar_fields = fields.calendar_fields;
                    return checked(PlainDate::from_partial(partial, Some(overflow)));
                }
            }
            _ => return Err(Error::new(ErrorKind::Type, "expected a date").into()),
        };
        self.calendar_overflow(options)?;
        Ok(result)
    }

    pub(super) fn calendar_datetime(
        &mut self,
        value: Value,
        options: &Value,
    ) -> RuntimeResult<PlainDateTime> {
        let result = match &value {
            Value::String(s) => {
                let text = s.to_string_lossy();
                check_annotations(&text)?;
                checked(PlainDateTime::from_utf8(text.as_bytes()))?
            }
            Value::Object(id) => {
                if let ObjectKind::Temporal(t) = &self.objects[id.0].kind {
                    match &**t {
                        TemporalValue::PlainDateTime(d) => d.clone(),
                        TemporalValue::PlainDate(d) => checked(d.to_plain_date_time(None))?,
                        TemporalValue::ZonedDateTime(z, c) => {
                            let ((y, m, d), t) = zoned::local(z);
                            datetime(&checked(PlainDate::try_new(y, m, d, c.clone()))?, t)?
                        }
                        _ => return Err(Error::new(ErrorKind::Type, "expected a date-time").into()),
                    }
                } else {
                    let calendar = id_from_bag(self, &value)?;
                    let (fields, negative) =
                        self.calendar_fields(&value, &calendar, FieldSet::DateTime)?;
                    let mut partial = PartialDateTime::default();
                    partial.calendar = calendar;
                    partial.fields = fields;
                    return checked(PlainDateTime::from_partial(
                        partial,
                        Some(self.time_overflow(options, negative)?),
                    ));
                }
            }
            _ => return Err(Error::new(ErrorKind::Type, "expected a date-time").into()),
        };
        self.calendar_overflow(options)?;
        Ok(result)
    }

    pub(super) fn duration_for_calendar(
        &mut self,
        arg: Value,
    ) -> RuntimeResult<temporal_rs::Duration> {
        let d = self.to_duration(arg)?;
        let ms = i64::try_from(d.milliseconds)
            .map_err(|_| Error::new(ErrorKind::Range, "milliseconds out of range"))?;
        checked(temporal_rs::Duration::new(
            d.years,
            d.months,
            d.weeks,
            d.days,
            d.hours,
            d.minutes,
            d.seconds,
            ms,
            d.microseconds,
            d.nanoseconds,
        ))
    }

    pub(super) fn difference_options(
        &mut self,
        options: &Value,
    ) -> RuntimeResult<DifferenceSettings> {
        let mut settings = DifferenceSettings::default();
        let largest = self.temporal_option(options, "largestUnit", "auto")?;
        if largest != "auto" {
            settings.largest_unit = Some(
                largest
                    .parse()
                    .map_err(|_| Error::new(ErrorKind::Range, "invalid largestUnit"))?,
            );
        }
        if let Value::Object(_) = options {
            let inc = self.read_property(options, &"roundingIncrement".into())?;
            if inc != Value::Undefined {
                settings.increment = Some(checked(
                    temporal_rs::options::RoundingIncrement::try_from(self.as_number(inc)?),
                )?);
            }
        }
        let mode = self.temporal_option(options, "roundingMode", "trunc")?;
        settings.rounding_mode = Some(
            mode.parse()
                .map_err(|_| Error::new(ErrorKind::Range, "invalid roundingMode"))?,
        );
        if let Value::Object(_) = options {
            let unit = self.read_property(options, &"smallestUnit".into())?;
            if unit != Value::Undefined {
                settings.smallest_unit = Some(
                    self.as_string(unit)?
                        .to_string_lossy()
                        .parse()
                        .map_err(|_| Error::new(ErrorKind::Range, "invalid smallestUnit"))?,
                );
            }
        }
        Ok(settings)
    }

    pub(super) fn calendar_difference(&mut self, d: temporal_rs::Duration) -> RuntimeResult<Value> {
        self.temporal_duration(d.into())
    }
}

impl From<temporal_rs::Duration> for Duration {
    fn from(d: temporal_rs::Duration) -> Self {
        Self {
            years: d.years(),
            months: d.months(),
            weeks: d.weeks(),
            days: d.days(),
            hours: d.hours(),
            minutes: d.minutes(),
            seconds: d.seconds(),
            milliseconds: d.milliseconds().into(),
            microseconds: d.microseconds(),
            nanoseconds: d.nanoseconds(),
        }
    }
}

impl TemporalValue {
    fn calendar_slot(&self) -> Option<&Calendar> {
        match self {
            Self::PlainDate(d) => Some(d.calendar()),
            Self::PlainDateTime(d) => Some(d.calendar()),
            Self::YearMonth(d) => Some(d.calendar()),
            Self::MonthDay(d) => Some(d.calendar()),
            Self::ZonedDateTime(_, cal) => Some(cal),
            _ => None,
        }
    }
}

pub(super) fn id_from_bag(realm: &mut Realm, value: &Value) -> RuntimeResult<Calendar> {
    if let Value::Object(obj) = value
        && let ObjectKind::Temporal(t) = &realm.objects[obj.0].kind
        && let Some(calendar) = t.calendar_slot()
    {
        return Ok(calendar.clone());
    }
    let calendar = realm.read_property(value, &"calendar".into())?;
    if calendar == Value::Undefined {
        Ok(Calendar::ISO)
    } else {
        realm.calendar_argument(calendar)
    }
}

impl Realm {
    pub(super) fn calendar_argument(&self, value: Value) -> RuntimeResult<Calendar> {
        if let Value::Object(obj) = value
            && let ObjectKind::Temporal(t) = &self.objects[obj.0].kind
            && let Some(calendar) = t.calendar_slot()
        {
            return Ok(calendar.clone());
        }
        if value == Value::Undefined {
            return Err(Error::new(ErrorKind::Type, "missing calendar").into());
        }
        if let Value::String(s) = &value {
            let name = s.to_string_lossy();
            check_identifier(&name)?;
            check_annotations(&name)?;
            return checked(name.parse::<Calendar>());
        }
        id(value)
    }

    pub(super) fn check_calendar_patch(&mut self, value: &Value) -> RuntimeResult<()> {
        let Value::Object(obj) = value else {
            return Err(Error::new(ErrorKind::Type, "expected an object").into());
        };
        if matches!(&self.objects[obj.0].kind, ObjectKind::Temporal(t)
            if t.calendar_slot().is_some() || matches!(&**t, TemporalValue::PlainTime{..}))
            || self.read_property(value, &"calendar".into())? != Value::Undefined
            || self.read_property(value, &"timeZone".into())? != Value::Undefined
        {
            return Err(Error::new(ErrorKind::Type, "invalid calendar patch").into());
        }
        Ok(())
    }
}

impl Realm {
    pub(super) fn round_options(
        &mut self,
        options: &Value,
    ) -> RuntimeResult<temporal_rs::options::RoundingOptions> {
        use temporal_rs::options::{RoundingIncrement, RoundingOptions};
        let mut opts = RoundingOptions::default();
        let unit = match options {
            Value::String(s) => s.to_string_lossy(),
            Value::Object(_) => {
                let inc = self.read_property(options, &"roundingIncrement".into())?;
                if inc != Value::Undefined {
                    opts.increment =
                        Some(checked(RoundingIncrement::try_from(self.as_number(inc)?))?)
                }
                opts.rounding_mode = Some(
                    self.temporal_option(options, "roundingMode", "halfExpand")?
                        .parse()
                        .map_err(|_| Error::new(ErrorKind::Range, "invalid roundingMode"))?,
                );
                let v = self.read_property(options, &"smallestUnit".into())?;
                if v == Value::Undefined {
                    return Err(Error::new(ErrorKind::Type, "missing smallestUnit").into());
                }
                self.as_string(v)?.to_string_lossy()
            }
            _ => return Err(Error::new(ErrorKind::Type, "expected rounding options").into()),
        };
        opts.smallest_unit = Some(
            unit.parse()
                .map_err(|_| Error::new(ErrorKind::Range, "invalid smallestUnit"))?,
        );
        Ok(opts)
    }

    pub(super) fn time_format_options(
        &mut self,
        options: &Value,
    ) -> RuntimeResult<temporal_rs::options::ToStringRoundingOptions> {
        use temporal_rs::{options::ToStringRoundingOptions, parsers::Precision};
        let mut opts = ToStringRoundingOptions::default();
        if *options == Value::Undefined {
            return Ok(opts);
        }
        if !matches!(options, Value::Object(_)) {
            return Err(Error::new(ErrorKind::Type, "expected an options object").into());
        }
        let precision = self.read_property(options, &"fractionalSecondDigits".into())?;
        opts.precision = match precision {
            Value::Undefined => Precision::Auto,
            Value::Number(n) if (0.0..10.0).contains(&n) => Precision::Digit(n as u8),
            v if self.as_string(v.clone())?.to_string_lossy() == "auto" => Precision::Auto,
            _ => return Err(Error::new(ErrorKind::Range, "invalid fractionalSecondDigits").into()),
        };
        opts.rounding_mode = Some(
            self.temporal_option(options, "roundingMode", "trunc")?
                .parse()
                .map_err(|_| Error::new(ErrorKind::Range, "invalid roundingMode"))?,
        );
        let unit = self.read_property(options, &"smallestUnit".into())?;
        if unit != Value::Undefined {
            opts.smallest_unit = Some(
                self.as_string(unit)?
                    .to_string_lossy()
                    .parse()
                    .map_err(|_| Error::new(ErrorKind::Range, "invalid smallestUnit"))?,
            );
        }
        Ok(opts)
    }
}
