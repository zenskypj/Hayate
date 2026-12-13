//! Time zone conversions use the same bundled IANA database as Intl.
use super::*;
use jiff::{
    Timestamp, Zoned,
    civil::DateTime,
    fmt::temporal::DateTimeParser,
    tz::{Disambiguation, Offset, OffsetConflict, TimeZone},
};

#[derive(Clone, Copy, Debug)]
pub(in crate::js::runtime) enum NowField {
    ZoneId,
    ToDate,
    ToTime,
    ToDateTime,
}
#[derive(Clone, Copy, Debug)]
pub(in crate::js::runtime) enum ZonedMethod {
    Now,
    NowField(NowField),
    From,
    FromDate,
    FromDateTime,
    FromInstant,
    Compare,
    Date(DateField),
    Time(TimeField),
    Offset,
    OffsetNanos,
    ZoneId,
    HoursInDay,
    EpochMillis,
    EpochNanos,
    ToInstant,
    ToDate,
    ToTime,
    ToDateTime,
    WithCalendar,
    With,
    Until,
    Since,
    Round,
    WithTimeZone,
    WithPlainTime,
    Transition,
    StartOfDay,
    Add,
    Subtract,
    Equals,
    String,
    Json,
    ValueOf,
}

fn invalid() -> Error {
    Error::new(
        ErrorKind::Range,
        "invalid zoned date-time, offset or time zone",
    )
}
fn checked<T>(r: Result<T, jiff::Error>) -> RuntimeResult<T> {
    r.map_err(|_| invalid().into())
}

fn offset_text(offset: Offset) -> String {
    let seconds = offset.seconds();
    let n = seconds.unsigned_abs();
    let sign = if seconds < 0 { '-' } else { '+' };
    let mut text = format!("{sign}{:02}:{:02}", n / 3600, n / 60 % 60);
    if n % 60 != 0 {
        text.push_str(&format!(":{:02}", n % 60));
    }
    text
}
fn zone_id(zone: &TimeZone) -> String {
    if let Some(name) = zone.iana_name() {
        name.to_owned()
    } else if let Ok(offset) = zone.to_fixed_offset() {
        offset_text(offset)
    } else {
        "UTC".to_owned()
    }
}
fn parse_offset(s: &str) -> RuntimeResult<Offset> {
    if !s.starts_with(['+', '-']) {
        return Err(invalid().into());
    }
    checked(checked(DateTimeParser::new().parse_time_zone(s))?.to_fixed_offset())
}
fn zone_from_string(value: Value) -> RuntimeResult<TimeZone> {
    let Value::String(s) = value else {
        return Err(Error::new(ErrorKind::Type, "expected a time zone identifier").into());
    };
    let s = s.to_string_lossy();
    if s.starts_with(['+', '-']) {
        if !matches!(s.len(), 3 | 5 | 6) {
            return Err(invalid().into());
        }
        let offset = parse_offset(&s)?;
        if offset.seconds().abs() >= 86400 || offset.seconds() % 60 != 0 {
            return Err(invalid().into());
        }
        Ok(TimeZone::fixed(offset))
    } else {
        let tz = checked(TimeZone::get(&s))?;
        if tz.is_unknown() {
            return Err(invalid().into());
        }
        Ok(tz)
    }
}
pub(super) fn local(z: &Zoned) -> (IsoDate, IsoTime) {
    let n = z.subsec_nanosecond();
    (
        (z.year().into(), z.month() as u8, z.day() as u8),
        (
            z.hour() as u8,
            z.minute() as u8,
            z.second() as u8,
            (n / 1_000_000) as u16,
            (n / 1000 % 1000) as u16,
            (n % 1000) as u16,
        ),
    )
}
fn civil((y, m, d): IsoDate, t: IsoTime) -> RuntimeResult<DateTime> {
    checked(DateTime::new(
        i16::try_from(y).map_err(|_| invalid())?,
        m as i8,
        d as i8,
        t.0 as i8,
        t.1 as i8,
        t.2 as i8,
        i32::from(t.3) * 1_000_000 + i32::from(t.4) * 1000 + i32::from(t.5),
    ))
}
fn at(nanos: i128, tz: TimeZone) -> RuntimeResult<Zoned> {
    Ok(checked(Timestamp::from_nanosecond(nanos))?.to_zoned(tz))
}

fn native_zoned(z: &Zoned, calendar: Calendar) -> RuntimeResult<temporal_rs::ZonedDateTime> {
    let zone = date_result(temporal_rs::TimeZone::try_from_identifier_str(&zone_id(
        z.time_zone(),
    )))?;
    date_result(temporal_rs::ZonedDateTime::try_new(
        z.timestamp().as_nanosecond(),
        zone,
        calendar,
    ))
}

impl Realm {
    pub(super) fn duration_relative(
        &mut self,
        options: &Value,
    ) -> RuntimeResult<Option<temporal_rs::options::RelativeTo>> {
        use temporal_rs::options::RelativeTo;
        if *options == Value::Undefined {
            return Ok(None);
        }
        if !matches!(options, Value::Object(_)) {
            return Err(Error::new(ErrorKind::Type, "expected options").into());
        }
        let relative = self.read_property(options, &"relativeTo".into())?;
        let date = match &relative {
            Value::Undefined => return Ok(None),
            Value::String(text) => {
                let text = text.to_string_lossy();
                calendar::check_annotations(&text)?;
                date_result(RelativeTo::try_from_str_with_provider(
                    &text,
                    &*temporal_rs::provider::COMPILED_TZ_PROVIDER,
                ))?
            }
            Value::Object(id) => {
                if let ObjectKind::Temporal(t) = &self.objects[id.0].kind {
                    match &**t {
                        TemporalValue::ZonedDateTime(z, c) => native_zoned(z, c.clone())?.into(),
                        TemporalValue::PlainDate(d) => d.clone().into(),
                        TemporalValue::PlainDateTime(d) => d.to_plain_date().into(),
                        _ => {
                            return Err(
                                Error::new(ErrorKind::Type, "expected a relative date").into()
                            );
                        }
                    }
                } else {
                    let d = self.calendar_datetime(relative.clone(), &Value::Undefined)?;
                    let offset = self.read_property(&relative, &"offset".into())?;
                    let zone = self.read_property(&relative, &"timeZone".into())?;
                    if zone == Value::Undefined {
                        d.to_plain_date().into()
                    } else {
                        let zone = self.temporal_zone(zone)?;
                        let dt = civil(calendar::iso(&d.to_plain_date()), calendar::time(&d))?;
                        let z = if offset == Value::Undefined {
                            checked(zone.to_zoned(dt))?
                        } else {
                            let offset = parse_offset(&self.as_string(offset)?.to_string_lossy())?;
                            checked(
                                checked(OffsetConflict::Reject.resolve(dt, offset, zone))?
                                    .disambiguate(Disambiguation::Compatible),
                            )?
                        };
                        native_zoned(&z, d.calendar().clone())?.into()
                    }
                }
            }
            _ => return Err(Error::new(ErrorKind::Type, "expected a relative date").into()),
        };
        Ok(Some(date))
    }

    pub(super) fn install_zoned(&mut self, parent: ObjectId) -> RuntimeResult<()> {
        use ZonedMethod as Op;
        let op = Method::Zoned;
        self.install_temporal_namespace(
            parent,
            Constructor::ZonedDateTime,
            &[("from", 1, op(Op::From)), ("compare", 2, op(Op::Compare))],
            &[
                ("toString", 0, op(Op::String)),
                ("toJSON", 0, op(Op::Json)),
                ("toLocaleString", 0, op(Op::Json)),
                ("valueOf", 0, op(Op::ValueOf)),
                ("equals", 1, op(Op::Equals)),
                ("add", 1, op(Op::Add)),
                ("subtract", 1, op(Op::Subtract)),
                ("with", 1, op(Op::With)),
                ("until", 1, op(Op::Until)),
                ("since", 1, op(Op::Since)),
                ("round", 1, op(Op::Round)),
                ("startOfDay", 0, op(Op::StartOfDay)),
                ("getTimeZoneTransition", 1, op(Op::Transition)),
                ("withPlainTime", 0, op(Op::WithPlainTime)),
                ("withCalendar", 1, op(Op::WithCalendar)),
                ("withTimeZone", 1, op(Op::WithTimeZone)),
                ("toInstant", 0, op(Op::ToInstant)),
                ("toPlainDate", 0, op(Op::ToDate)),
                ("toPlainTime", 0, op(Op::ToTime)),
                ("toPlainDateTime", 0, op(Op::ToDateTime)),
            ],
            &[
                ("epochMilliseconds", op(Op::EpochMillis)),
                ("epochNanoseconds", op(Op::EpochNanos)),
                ("timeZoneId", op(Op::ZoneId)),
                ("offset", op(Op::Offset)),
                ("offsetNanoseconds", op(Op::OffsetNanos)),
                ("hoursInDay", op(Op::HoursInDay)),
                ("hour", op(Op::Time(TimeField::Hour))),
                ("minute", op(Op::Time(TimeField::Minute))),
                ("second", op(Op::Time(TimeField::Second))),
                ("millisecond", op(Op::Time(TimeField::Millisecond))),
                ("microsecond", op(Op::Time(TimeField::Microsecond))),
                ("nanosecond", op(Op::Time(TimeField::Nanosecond))),
            ],
        )?;
        Ok(())
    }

    fn temporal_zone(&mut self, value: Value) -> RuntimeResult<TimeZone> {
        if let Value::Object(id) = &value
            && let ObjectKind::Temporal(t) = &self.objects[id.0].kind
            && let TemporalValue::ZonedDateTime(z, _) = &**t
        {
            return Ok(z.time_zone().clone());
        }
        if let Value::String(text) = &value {
            let text = text.to_string_lossy();
            if let Ok(parts) = DateTimeParser::new().parse_pieces(&text) {
                if let Some(annotation) = parts.time_zone_annotation() {
                    return checked(annotation.to_time_zone());
                }
                let main = text.split('[').next().unwrap_or_default();
                if main.ends_with(['Z', 'z']) {
                    return checked(TimeZone::get("UTC"));
                }
                // Even a zero seconds component is invalid in a zone identifier.
                if parts.offset().is_some()
                    && let Some(pos) = main.rfind(['+', '-'])
                {
                    return zone_from_string(Value::String(main[pos..].into()));
                }
                return Err(invalid().into());
            }
        }
        zone_from_string(value)
    }

    pub(super) fn construct_zoned(&mut self, args: Vec<Value>) -> RuntimeResult<Value> {
        let mut args = args.into_iter();
        let n = self
            .to_bigint(args.next().unwrap_or(Value::Undefined))?
            .to_i128()
            .ok_or_else(invalid)?;
        let zone = zone_from_string(args.next().unwrap_or(Value::Undefined))?;
        let cal = calendar::id(args.next().unwrap_or(Value::Undefined))?;
        self.temporal_object(TemporalValue::ZonedDateTime(at(n, zone)?, cal))
    }

    fn disambiguation(&mut self, options: &Value) -> RuntimeResult<Disambiguation> {
        Ok(
            match self
                .temporal_option(options, "disambiguation", "compatible")?
                .as_str()
            {
                "compatible" => Disambiguation::Compatible,
                "earlier" => Disambiguation::Earlier,
                "later" => Disambiguation::Later,
                "reject" => Disambiguation::Reject,
                _ => return Err(invalid().into()),
            },
        )
    }

    fn to_zoned(&mut self, value: Value, options: &Value) -> RuntimeResult<(Zoned, Calendar)> {
        let ambiguity = self.disambiguation(options)?;
        let conflict = match self.temporal_option(options, "offset", "reject")?.as_str() {
            "reject" => OffsetConflict::Reject,
            "use" => OffsetConflict::AlwaysOffset,
            "ignore" => OffsetConflict::AlwaysTimeZone,
            "prefer" => OffsetConflict::PreferOffset,
            _ => return Err(invalid().into()),
        };
        match &value {
            Value::String(s) => {
                let text = s.to_string_lossy();
                calendar::check_annotations(&text)?;
                let mut cal = Calendar::ISO;
                for annotation in text.split('[').skip(1) {
                    if let Some(id) = annotation
                        .trim_start_matches('!')
                        .strip_prefix("u-ca=")
                        .and_then(|s| s.strip_suffix(']'))
                    {
                        cal = date_result(Calendar::try_from_utf8(id.as_bytes()))?;
                        break;
                    }
                }
                Ok((
                    checked(
                        DateTimeParser::new()
                            .disambiguation(ambiguity)
                            .offset_conflict(conflict)
                            .parse_zoned(&text),
                    )?,
                    cal,
                ))
            }
            Value::Object(id) => {
                if let ObjectKind::Temporal(t) = &self.objects[id.0].kind
                    && let TemporalValue::ZonedDateTime(z, cal) = &**t
                {
                    return Ok((z.clone(), cal.clone()));
                }
                let d = self.calendar_datetime(value.clone(), options)?;
                let (date, time) = (calendar::iso(&d.to_plain_date()), calendar::time(&d));
                let dt = civil(date, time)?;
                let zone = self.read_property(&value, &"timeZone".into())?;
                let zone = self.temporal_zone(zone)?;
                let offset = self.read_property(&value, &"offset".into())?;
                let ambiguous = if offset == Value::Undefined {
                    zone.to_ambiguous_zoned(dt)
                } else {
                    let offset = parse_offset(&self.as_string(offset)?.to_string_lossy())?;
                    checked(conflict.resolve(dt, offset, zone))?
                };
                Ok((
                    checked(ambiguous.disambiguate(ambiguity))?,
                    d.calendar().clone(),
                ))
            }
            _ => Err(Error::new(ErrorKind::Type, "expected a zoned date-time").into()),
        }
    }

    fn shift_zoned(
        &mut self,
        z: &Zoned,
        cal: &Calendar,
        d: Duration,
        options: &Value,
    ) -> RuntimeResult<Zoned> {
        // Calendar units preserve local wall time. Clock units then advance the instant.
        let overflow = self.calendar_overflow(options)?;
        let mut n = z.timestamp().as_nanosecond();
        if (d.years, d.months, d.weeks, d.days) != (0, 0, 0, 0) {
            let (date, time) = local(z);
            let start = date_result(PlainDate::try_new(date.0, date.1, date.2, cal.clone()))?;
            let delta = date_result(temporal_rs::Duration::new(
                d.years, d.months, d.weeks, d.days, 0, 0, 0, 0, 0, 0,
            ))?;
            let date = calendar::iso(&date_result(start.add(&delta, Some(overflow)))?);
            n = checked(z.time_zone().to_zoned(civil(date, time)?))?
                .timestamp()
                .as_nanosecond();
        }
        at(n + d.time_nanoseconds(), z.time_zone().clone())
    }

    pub(super) fn zoned_native(
        &mut self,
        op: ZonedMethod,
        receiver: Value,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        use ZonedMethod as Op;
        let mut args = args.into_iter();
        let arg = args.next().unwrap_or(Value::Undefined);
        let options = args.next().unwrap_or(Value::Undefined);

        let mut cal = Calendar::ISO;
        let z = match op {
            Op::Now | Op::NowField(_) => {
                let zone = if arg == Value::Undefined {
                    TimeZone::system()
                } else {
                    self.temporal_zone(arg.clone())?
                };
                at(now_nanoseconds(), zone)?
            }
            Op::From => {
                let (z, c) = self.to_zoned(arg.clone(), &options)?;
                cal = c;
                z
            }
            Op::Compare => {
                let a = self.to_zoned(arg.clone(), &Value::Undefined)?;
                let b = self.to_zoned(options, &Value::Undefined)?;
                return Ok(Value::Number(
                    a.0.timestamp().cmp(&b.0.timestamp()) as i8 as f64
                ));
            }
            Op::FromInstant => at(
                self.instant_receiver(receiver)?,
                self.temporal_zone(arg.clone())?,
            )?,
            Op::FromDateTime => {
                let (date, time) = self.plain_date_time_receiver(receiver.clone())?;
                cal = self.calendar_argument(receiver)?;
                let tz = self.temporal_zone(arg.clone())?;
                checked(
                    tz.to_ambiguous_zoned(civil(date, time)?)
                        .disambiguate(self.disambiguation(&options)?),
                )?
            }
            Op::FromDate => {
                let date = self.plain_date_receiver(receiver.clone())?;
                cal = self.calendar_argument(receiver)?;
                let (zone, time) = if matches!(arg, Value::Object(_)) {
                    let zone = self.read_property(&arg, &"timeZone".into())?;
                    if zone == Value::Undefined {
                        (arg.clone(), Value::Undefined)
                    } else {
                        (zone, self.read_property(&arg, &"plainTime".into())?)
                    }
                } else {
                    (arg.clone(), Value::Undefined)
                };
                let zone = self.temporal_zone(zone)?;
                let t = if time == Value::Undefined {
                    IsoTime::default()
                } else {
                    self.to_plain_time(time)?
                };
                checked(zone.to_zoned(civil(date, t)?))?
            }
            _ => match self.temporal_receiver(&receiver)? {
                TemporalValue::ZonedDateTime(z, c) => {
                    cal = c.clone();
                    z.clone()
                }
                _ => {
                    return Err(Error::new(
                        ErrorKind::Type,
                        "expected a Temporal.ZonedDateTime receiver",
                    )
                    .into());
                }
            },
        };
        let (date, time) = local(&z);
        let n = z.timestamp().as_nanosecond();

        let plain_date = || date_result(PlainDate::try_new(date.0, date.1, date.2, cal.clone()));
        let result = match op {
            Op::NowField(NowField::ZoneId) | Op::ZoneId => {
                Value::String(zone_id(z.time_zone()).as_str().into())
            }
            Op::NowField(NowField::ToDate) | Op::ToDate => {
                return self.temporal_object(TemporalValue::PlainDate(plain_date()?));
            }
            Op::NowField(NowField::ToTime) | Op::ToTime => {
                return self.temporal_plain_time(time.0, time.1, time.2, time.3, time.4, time.5);
            }
            Op::NowField(NowField::ToDateTime) | Op::ToDateTime => {
                return self.temporal_object(TemporalValue::PlainDateTime(calendar::datetime(
                    &plain_date()?,
                    time,
                )?));
            }
            Op::ToInstant => return self.temporal_instant(n),
            Op::Date(field) => calendar::field(&plain_date()?, field),
            Op::Time(field) => time_field(time, field),
            Op::EpochMillis => Value::Number(n.div_euclid(1_000_000) as f64),
            Op::EpochNanos => return epoch_bigint(n),
            Op::Offset => Value::String(offset_text(z.offset()).as_str().into()),
            Op::OffsetNanos => Value::Number(f64::from(z.offset().seconds()) * 1e9),
            Op::HoursInDay => {
                let start = checked(z.start_of_day())?;
                let next = checked(checked(z.date().tomorrow())?.to_zoned(z.time_zone().clone()))?;
                Value::Number(
                    (next.timestamp().as_nanosecond() - start.timestamp().as_nanosecond()) as f64
                        / 3.6e12,
                )
            }
            Op::String | Op::Json => {
                use temporal_rs::options::DisplayCalendar;
                let display = if matches!(op, Op::Json) {
                    DisplayCalendar::Auto
                } else {
                    self.calendar_display(&arg)?
                };
                let mut text = z.to_string();
                if matches!(display, DisplayCalendar::Always | DisplayCalendar::Critical)
                    || (matches!(display, DisplayCalendar::Auto) && cal != Calendar::ISO)
                {
                    let flag = if matches!(display, DisplayCalendar::Critical) {
                        "!"
                    } else {
                        ""
                    };
                    text.push_str(&format!("[{flag}u-ca={}]", cal.identifier()));
                }
                Value::String(text.as_str().into())
            }
            Op::Until | Op::Since => {
                let start = native_zoned(&z, cal)?;
                let (other, calendar) = self.to_zoned(arg, &Value::Undefined)?;
                let end = native_zoned(&other, calendar)?;
                let opts = self.difference_options(&options)?;
                return self.calendar_difference(date_result(if matches!(op, Op::Until) {
                    start.until(&end, opts)
                } else {
                    start.since(&end, opts)
                })?);
            }
            Op::Round | Op::With => {
                let start = native_zoned(&z, cal.clone())?;
                let next = if matches!(op, Op::Round) {
                    date_result(start.round(self.round_options(&arg)?))?
                } else {
                    self.check_calendar_patch(&arg)?;
                    let (fields, negative) =
                        self.calendar_fields(&arg, &cal, FieldSet::DateTime)?;
                    let mut patch = temporal_rs::fields::ZonedDateTimeFields::new();
                    patch.calendar_fields = fields.calendar_fields;
                    patch.time = fields.time;
                    let offset = self.read_property(&arg, &"offset".into())?;
                    if offset != Value::Undefined {
                        let Value::String(text) = self.to_primitive(offset, "string")? else {
                            return Err(
                                Error::new(ErrorKind::Type, "expected an offset string").into()
                            );
                        };
                        patch.offset = Some(date_result(temporal_rs::UtcOffset::from_utf8(
                            text.to_string_lossy().as_bytes(),
                        ))?);
                    }
                    let disambiguation = self
                        .temporal_option(&options, "disambiguation", "compatible")?
                        .parse()
                        .map_err(|_| invalid())?;
                    let offset = self
                        .temporal_option(&options, "offset", "prefer")?
                        .parse()
                        .map_err(|_| invalid())?;
                    let overflow = self.time_overflow(&options, negative)?;
                    date_result(start.with(
                        patch,
                        Some(disambiguation),
                        Some(offset),
                        Some(overflow),
                    ))?
                };
                return self.temporal_object(TemporalValue::ZonedDateTime(
                    at(next.epoch_nanoseconds().as_i128(), z.time_zone().clone())?,
                    cal,
                ));
            }
            Op::WithCalendar => {
                let next = self.calendar_argument(arg)?;
                return self.temporal_object(TemporalValue::ZonedDateTime(z, next));
            }
            Op::ValueOf => {
                return Err(Error::new(
                    ErrorKind::Type,
                    "cannot convert a ZonedDateTime to a number",
                )
                .into());
            }
            Op::Equals => {
                let (other, other_cal) = self.to_zoned(arg, &Value::Undefined)?;
                Value::Boolean(
                    cal == other_cal
                        && z.timestamp() == other.timestamp()
                        && z.time_zone() == other.time_zone(),
                )
            }
            Op::Transition => {
                let direction = match arg {
                    Value::String(s) => s.to_string_lossy(),
                    Value::Object(_) => self.temporal_option(&arg, "direction", "")?,
                    _ => {
                        return Err(
                            Error::new(ErrorKind::Type, "expected a transition direction").into(),
                        );
                    }
                };
                let tz = z.time_zone();
                let transition = match direction.as_str() {
                    "next" => tz.following(z.timestamp()).next(),
                    "previous" => tz.preceding(z.timestamp()).next(),
                    "" => {
                        return Err(
                            Error::new(ErrorKind::Type, "missing transition direction").into()
                        );
                    }
                    _ => return Err(invalid().into()),
                };
                let Some(transition) = transition else {
                    return Ok(Value::Null);
                };
                return self.temporal_object(TemporalValue::ZonedDateTime(
                    transition.timestamp().to_zoned(tz.clone()),
                    cal,
                ));
            }
            Op::WithPlainTime if arg != Value::Undefined => {
                let time = self.to_plain_time(arg)?;
                let next = checked(z.time_zone().to_zoned(civil(date, time)?))?;
                return self.temporal_object(TemporalValue::ZonedDateTime(next, cal));
            }
            Op::WithTimeZone => {
                let tz = self.temporal_zone(arg)?;
                return self
                    .temporal_object(TemporalValue::ZonedDateTime(z.with_time_zone(tz), cal));
            }
            Op::StartOfDay | Op::WithPlainTime => {
                return self.temporal_object(TemporalValue::ZonedDateTime(
                    checked(z.start_of_day())?,
                    cal,
                ));
            }
            Op::Add | Op::Subtract => {
                let d = self.to_duration(arg)?;
                let next = self.shift_zoned(
                    &z,
                    &cal,
                    if matches!(op, Op::Subtract) {
                        d.negated()
                    } else {
                        d
                    },
                    &options,
                )?;
                return self.temporal_object(TemporalValue::ZonedDateTime(next, cal));
            }
            _ => return self.temporal_object(TemporalValue::ZonedDateTime(z, cal)),
        };
        Ok(result)
    }
}
