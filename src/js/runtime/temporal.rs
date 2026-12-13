//! Temporal values, calendar arithmetic and time zone conversions.

use super::{
    Error, ErrorKind, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    properties::Attributes,
};
use crate::js::BigInt;
use std::time::{SystemTime, UNIX_EPOCH};
mod calendar;
use calendar::{FieldSet, checked as date_result};
use temporal_rs::{Calendar, Instant, PlainDate, PlainDateTime, PlainTime};
mod partial;
mod zoned;
use partial::{Partial, PartialMethod};
use zoned::ZonedMethod;
type IsoDate = (i32, u8, u8);
type IsoTime = (u8, u8, u8, u16, u16, u16);

const NANOS_PER_SECOND: i128 = 1_000_000_000;
const NANOS_PER_DAY: i128 = 86_400 * NANOS_PER_SECOND;
const DURATION_NANOS_LIMIT: i128 = (1 << 53) * NANOS_PER_SECOND;

#[derive(Clone, Debug)]
pub(super) enum TemporalValue {
    YearMonth(temporal_rs::PlainYearMonth),
    MonthDay(temporal_rs::PlainMonthDay),
    ZonedDateTime(jiff::Zoned, Calendar),
    Instant(i128),
    Duration(Duration),
    PlainDate(PlainDate),
    PlainTime {
        hour: u8,
        minute: u8,
        second: u8,
        millisecond: u16,
        microsecond: u16,
        nanosecond: u16,
    },
    PlainDateTime(PlainDateTime),
}

#[derive(Clone, Debug, Default)]
pub(super) struct Duration {
    years: i64,
    months: i64,
    weeks: i64,
    days: i64,
    hours: i64,
    minutes: i64,
    seconds: i64,
    milliseconds: i128,
    microseconds: i128,
    nanoseconds: i128,
}

impl Duration {
    fn fields(&self) -> [i128; 10] {
        [
            i128::from(self.years),
            i128::from(self.months),
            i128::from(self.weeks),
            i128::from(self.days),
            i128::from(self.hours),
            i128::from(self.minutes),
            i128::from(self.seconds),
            self.milliseconds,
            self.microseconds,
            self.nanoseconds,
        ]
    }

    fn sign(&self) -> i32 {
        let non_zero: Vec<i128> = self
            .fields()
            .into_iter()
            .filter(|value| *value != 0)
            .collect();
        if non_zero.is_empty() {
            return 0;
        }
        if non_zero.iter().all(|value| *value < 0) {
            -1
        } else if non_zero.iter().all(|value| *value > 0) {
            1
        } else {
            0
        }
    }

    fn negated(&self) -> Self {
        Self {
            years: -self.years,
            months: -self.months,
            weeks: -self.weeks,
            days: -self.days,
            hours: -self.hours,
            minutes: -self.minutes,
            seconds: -self.seconds,
            milliseconds: -self.milliseconds,
            microseconds: -self.microseconds,
            nanoseconds: -self.nanoseconds,
        }
    }

    fn seconds_nanoseconds(&self) -> i128 {
        i128::from(self.seconds) * NANOS_PER_SECOND
            + self.milliseconds * 1_000_000
            + self.microseconds * 1_000
            + self.nanoseconds
    }

    fn time_nanoseconds(&self) -> i128 {
        i128::from(self.hours) * 3_600 * NANOS_PER_SECOND
            + i128::from(self.minutes) * 60 * NANOS_PER_SECOND
            + self.seconds_nanoseconds()
    }

    fn total_nanoseconds(&self) -> i128 {
        let day = i128::from(self.days) + i128::from(self.weeks) * 7;
        day * NANOS_PER_DAY + self.time_nanoseconds()
    }

    fn is_valid(&self) -> bool {
        let fields = self.fields();
        let sign = fields
            .iter()
            .copied()
            .find(|value| *value != 0)
            .unwrap_or(0)
            .signum();
        if fields
            .iter()
            .any(|&value| value != 0 && value.signum() != sign)
        {
            return false;
        }
        if fields[..3]
            .iter()
            .any(|value| value.unsigned_abs() >= 1 << 32)
        {
            return false;
        }
        let nanos = i128::from(self.days) * NANOS_PER_DAY + self.time_nanoseconds();
        nanos.abs() < DURATION_NANOS_LIMIT
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum DurationField {
    Years = 0,
    Months = 1,
    Weeks = 2,
    Days = 3,
    Hours = 4,
    Minutes = 5,
    Seconds = 6,
    Milliseconds = 7,
    Microseconds = 8,
    Nanoseconds = 9,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum DateField {
    Year,
    Month,
    MonthCode,
    Day,
    DayOfWeek,
    DayOfYear,
    WeekOfYear,
    YearOfWeek,
    DaysInWeek,
    MonthsInYear,
    InLeapYear,
    DaysInMonth,
    DaysInYear,
    CalendarId,
    Era,
    EraYear,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum TimeField {
    Hour,
    Minute,
    Second,
    Millisecond,
    Microsecond,
    Nanosecond,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Constructor {
    Instant,
    Duration,
    PlainDate,
    PlainTime,
    PlainDateTime,
    Partial(Partial),
    ZonedDateTime,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Constructor(Constructor),
    Partial(Partial, PartialMethod),
    Zoned(ZonedMethod),
    InstantFrom,
    InstantFromEpochMilliseconds,
    InstantFromEpochNanoseconds,
    InstantToString,
    InstantToJson,
    InstantEpochMilliseconds,
    InstantEpochNanoseconds,
    InstantEquals,
    InstantValueOf,
    InstantCompare,
    InstantUntil,
    InstantSince,
    InstantRound,
    InstantAdd,
    InstantSubtract,
    NowInstant,
    NowEpochMilliseconds,
    DurationFrom,
    DurationAdd,
    DurationSubtract,
    DurationWith,
    DurationRound,
    DurationTotal,
    DurationToString,
    DurationToJson,
    DurationValueOf,
    DurationNegated,
    DurationAbs,
    DurationCompare,
    DurationSign,
    DurationBlank,
    DurationField(DurationField),
    PlainDateFrom,
    PlainDateUntil,
    PlainDateSince,
    PlainDateWith,
    PlainDateWithCalendar,
    PlainDateToString,
    PlainDateToJson,
    PlainDateEquals,
    PlainDateValueOf,
    PlainDateCompare,
    PlainDateField(DateField),
    PlainTimeFrom,
    PlainTimeToString,
    PlainTimeToJson,
    PlainTimeEquals,
    PlainTimeValueOf,
    PlainTimeCompare,
    PlainTimeField(TimeField),
    PlainDateAdd,
    PlainDateSubtract,
    PlainDateToPlainDateTime,
    PlainTimeUntil,
    PlainTimeSince,
    PlainTimeRound,
    PlainTimeWith,
    PlainTimeAdd,
    PlainTimeSubtract,
    PlainTimeToPlainDateTime,
    PlainDateTimeFrom,
    PlainDateTimeUntil,
    PlainDateTimeSince,
    PlainDateTimeWith,
    PlainDateTimeWithCalendar,
    PlainDateTimeToString,
    PlainDateTimeToJson,
    PlainDateTimeEquals,
    PlainDateTimeValueOf,
    PlainDateTimeCompare,
    PlainDateTimeRound,
    PlainDateTimeAdd,
    PlainDateTimeSubtract,
    PlainDateTimeField(DateTimeField),
    PlainDateTimeToPlainDate,
    PlainDateTimeToPlainTime,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum DateTimeField {
    Date(DateField),
    Hour,
    Minute,
    Second,
    Millisecond,
    Microsecond,
    Nanosecond,
}

impl Realm {
    pub(super) fn install_temporal(&mut self) {
        let _ = self.install_temporal_inner();
    }

    fn install_temporal_inner(&mut self) -> RuntimeResult<()> {
        let temporal = self.object(ObjectKind::Ordinary)?;
        self.define_global("Temporal", temporal);

        self.install_temporal_namespace(
            temporal,
            Constructor::Instant,
            &[
                ("from", 1, Method::InstantFrom),
                (
                    "fromEpochMilliseconds",
                    1,
                    Method::InstantFromEpochMilliseconds,
                ),
                (
                    "fromEpochNanoseconds",
                    1,
                    Method::InstantFromEpochNanoseconds,
                ),
                ("compare", 2, Method::InstantCompare),
            ],
            &[
                ("toString", 0, Method::InstantToString),
                ("toJSON", 0, Method::InstantToJson),
                ("toLocaleString", 0, Method::InstantToString),
                (
                    "toZonedDateTimeISO",
                    1,
                    Method::Zoned(ZonedMethod::FromInstant),
                ),
                ("equals", 1, Method::InstantEquals),
                ("valueOf", 0, Method::InstantValueOf),
                ("until", 1, Method::InstantUntil),
                ("since", 1, Method::InstantSince),
                ("round", 1, Method::InstantRound),
                ("add", 1, Method::InstantAdd),
                ("subtract", 1, Method::InstantSubtract),
            ],
            &[
                ("epochMilliseconds", Method::InstantEpochMilliseconds),
                ("epochNanoseconds", Method::InstantEpochNanoseconds),
            ],
        )?;

        self.install_temporal_namespace(
            temporal,
            Constructor::Duration,
            &[
                ("from", 1, Method::DurationFrom),
                ("compare", 2, Method::DurationCompare),
            ],
            &[
                ("toString", 0, Method::DurationToString),
                ("toJSON", 0, Method::DurationToJson),
                ("toLocaleString", 0, Method::DurationToJson),
                ("valueOf", 0, Method::DurationValueOf),
                ("negated", 0, Method::DurationNegated),
                ("abs", 0, Method::DurationAbs),
                ("add", 1, Method::DurationAdd),
                ("subtract", 1, Method::DurationSubtract),
                ("with", 1, Method::DurationWith),
                ("round", 1, Method::DurationRound),
                ("total", 1, Method::DurationTotal),
            ],
            &[
                ("years", Method::DurationField(DurationField::Years)),
                ("months", Method::DurationField(DurationField::Months)),
                ("weeks", Method::DurationField(DurationField::Weeks)),
                ("days", Method::DurationField(DurationField::Days)),
                ("hours", Method::DurationField(DurationField::Hours)),
                ("minutes", Method::DurationField(DurationField::Minutes)),
                ("seconds", Method::DurationField(DurationField::Seconds)),
                (
                    "milliseconds",
                    Method::DurationField(DurationField::Milliseconds),
                ),
                (
                    "microseconds",
                    Method::DurationField(DurationField::Microseconds),
                ),
                (
                    "nanoseconds",
                    Method::DurationField(DurationField::Nanoseconds),
                ),
                ("sign", Method::DurationSign),
                ("blank", Method::DurationBlank),
            ],
        )?;

        self.install_temporal_namespace(
            temporal,
            Constructor::PlainDate,
            &[
                ("from", 1, Method::PlainDateFrom),
                ("compare", 2, Method::PlainDateCompare),
            ],
            &[
                ("toString", 0, Method::PlainDateToString),
                ("toJSON", 0, Method::PlainDateToJson),
                ("toLocaleString", 0, Method::PlainDateToJson),
                ("toZonedDateTime", 1, Method::Zoned(ZonedMethod::FromDate)),
                (
                    "toPlainYearMonth",
                    0,
                    Method::Partial(Partial::YearMonth, PartialMethod::FromDate),
                ),
                (
                    "toPlainMonthDay",
                    0,
                    Method::Partial(Partial::MonthDay, PartialMethod::FromDate),
                ),
                ("equals", 1, Method::PlainDateEquals),
                ("valueOf", 0, Method::PlainDateValueOf),
                ("until", 1, Method::PlainDateUntil),
                ("since", 1, Method::PlainDateSince),
                ("with", 1, Method::PlainDateWith),
                ("withCalendar", 1, Method::PlainDateWithCalendar),
                ("add", 1, Method::PlainDateAdd),
                ("subtract", 1, Method::PlainDateSubtract),
                ("toPlainDateTime", 0, Method::PlainDateToPlainDateTime),
            ],
            &[],
        )?;

        self.install_temporal_namespace(
            temporal,
            Constructor::PlainTime,
            &[
                ("from", 1, Method::PlainTimeFrom),
                ("compare", 2, Method::PlainTimeCompare),
            ],
            &[
                ("toString", 0, Method::PlainTimeToString),
                ("toJSON", 0, Method::PlainTimeToJson),
                ("toLocaleString", 0, Method::PlainTimeToJson),
                ("equals", 1, Method::PlainTimeEquals),
                ("valueOf", 0, Method::PlainTimeValueOf),
                ("until", 1, Method::PlainTimeUntil),
                ("since", 1, Method::PlainTimeSince),
                ("round", 1, Method::PlainTimeRound),
                ("with", 1, Method::PlainTimeWith),
                ("add", 1, Method::PlainTimeAdd),
                ("subtract", 1, Method::PlainTimeSubtract),
                ("toPlainDateTime", 0, Method::PlainTimeToPlainDateTime),
            ],
            &[
                ("hour", Method::PlainTimeField(TimeField::Hour)),
                ("minute", Method::PlainTimeField(TimeField::Minute)),
                ("second", Method::PlainTimeField(TimeField::Second)),
                (
                    "millisecond",
                    Method::PlainTimeField(TimeField::Millisecond),
                ),
                (
                    "microsecond",
                    Method::PlainTimeField(TimeField::Microsecond),
                ),
                ("nanosecond", Method::PlainTimeField(TimeField::Nanosecond)),
            ],
        )?;

        self.install_temporal_namespace(
            temporal,
            Constructor::PlainDateTime,
            &[
                ("from", 1, Method::PlainDateTimeFrom),
                ("compare", 2, Method::PlainDateTimeCompare),
            ],
            &[
                ("toString", 0, Method::PlainDateTimeToString),
                ("toJSON", 0, Method::PlainDateTimeToJson),
                ("toLocaleString", 0, Method::PlainDateTimeToJson),
                (
                    "toZonedDateTime",
                    1,
                    Method::Zoned(ZonedMethod::FromDateTime),
                ),
                (
                    "toPlainYearMonth",
                    0,
                    Method::Partial(Partial::YearMonth, PartialMethod::FromDateTime),
                ),
                (
                    "toPlainMonthDay",
                    0,
                    Method::Partial(Partial::MonthDay, PartialMethod::FromDateTime),
                ),
                ("equals", 1, Method::PlainDateTimeEquals),
                ("valueOf", 0, Method::PlainDateTimeValueOf),
                ("until", 1, Method::PlainDateTimeUntil),
                ("since", 1, Method::PlainDateTimeSince),
                ("with", 1, Method::PlainDateTimeWith),
                ("withCalendar", 1, Method::PlainDateTimeWithCalendar),
                ("round", 1, Method::PlainDateTimeRound),
                ("add", 1, Method::PlainDateTimeAdd),
                ("subtract", 1, Method::PlainDateTimeSubtract),
                ("toPlainDate", 0, Method::PlainDateTimeToPlainDate),
                ("toPlainTime", 0, Method::PlainDateTimeToPlainTime),
            ],
            &[
                ("hour", Method::PlainDateTimeField(DateTimeField::Hour)),
                ("minute", Method::PlainDateTimeField(DateTimeField::Minute)),
                ("second", Method::PlainDateTimeField(DateTimeField::Second)),
                (
                    "millisecond",
                    Method::PlainDateTimeField(DateTimeField::Millisecond),
                ),
                (
                    "microsecond",
                    Method::PlainDateTimeField(DateTimeField::Microsecond),
                ),
                (
                    "nanosecond",
                    Method::PlainDateTimeField(DateTimeField::Nanosecond),
                ),
            ],
        )?;

        self.install_partial_dates(temporal)?;
        self.install_zoned(temporal)?;
        let now = self.object(ObjectKind::Ordinary)?;
        for (name, method) in [
            ("zonedDateTimeISO", Method::Zoned(ZonedMethod::Now)),
            ("instant", Method::NowInstant),
            ("epochMilliseconds", Method::NowEpochMilliseconds),
            (
                "timeZoneId",
                Method::Zoned(ZonedMethod::NowField(zoned::NowField::ZoneId)),
            ),
            (
                "plainDateISO",
                Method::Zoned(ZonedMethod::NowField(zoned::NowField::ToDate)),
            ),
            (
                "plainTimeISO",
                Method::Zoned(ZonedMethod::NowField(zoned::NowField::ToTime)),
            ),
            (
                "plainDateTimeISO",
                Method::Zoned(ZonedMethod::NowField(zoned::NowField::ToDateTime)),
            ),
        ] {
            let function = self.function_builtin(name, 0, Native::Temporal(method));
            self.install_builtin_method(now, name, function);
        }
        self.set_property(temporal, "Now".into(), Value::Object(now))?;
        Ok(())
    }

    fn install_temporal_namespace(
        &mut self,
        parent: ObjectId,
        kind: Constructor,
        statics: &[(&str, u8, Method)],
        methods: &[(&str, u8, Method)],
        getters: &[(&str, Method)],
    ) -> RuntimeResult<ObjectId> {
        let prototype = self.builtin(ObjectKind::Ordinary);
        let (name, length) = match kind {
            Constructor::Partial(Partial::YearMonth) => ("PlainYearMonth", 2),
            Constructor::Partial(Partial::MonthDay) => ("PlainMonthDay", 2),
            Constructor::ZonedDateTime => ("ZonedDateTime", 2),
            Constructor::Instant => ("Instant", 1),
            Constructor::Duration => ("Duration", 0),
            Constructor::PlainDate => ("PlainDate", 3),
            Constructor::PlainTime => ("PlainTime", 0),
            Constructor::PlainDateTime => ("PlainDateTime", 3),
        };
        let constructor =
            self.function_builtin(name, length, Native::Temporal(Method::Constructor(kind)));
        self.link_constructor(constructor, prototype);
        self.set_property(parent, name.into(), Value::Object(constructor))?;
        for (method_name, length, method) in statics {
            let function = self.function_builtin(method_name, *length, Native::Temporal(*method));
            self.install_builtin_method(constructor, method_name, function);
        }
        for (method_name, length, method) in methods {
            let function = self.function_builtin(method_name, *length, Native::Temporal(*method));
            self.install_builtin_method(prototype, method_name, function);
        }
        if matches!(
            kind,
            Constructor::PlainDate | Constructor::PlainDateTime | Constructor::ZonedDateTime
        ) {
            for (property, field) in [
                ("year", DateField::Year),
                ("month", DateField::Month),
                ("monthCode", DateField::MonthCode),
                ("day", DateField::Day),
                ("dayOfWeek", DateField::DayOfWeek),
                ("dayOfYear", DateField::DayOfYear),
                ("weekOfYear", DateField::WeekOfYear),
                ("yearOfWeek", DateField::YearOfWeek),
                ("daysInWeek", DateField::DaysInWeek),
                ("daysInMonth", DateField::DaysInMonth),
                ("daysInYear", DateField::DaysInYear),
                ("monthsInYear", DateField::MonthsInYear),
                ("inLeapYear", DateField::InLeapYear),
                ("calendarId", DateField::CalendarId),
                ("era", DateField::Era),
                ("eraYear", DateField::EraYear),
            ] {
                let method = if matches!(kind, Constructor::PlainDate) {
                    Method::PlainDateField(field)
                } else if matches!(kind, Constructor::ZonedDateTime) {
                    Method::Zoned(ZonedMethod::Date(field))
                } else {
                    Method::PlainDateTimeField(DateTimeField::Date(field))
                };
                self.install_temporal_getter(prototype, property, method);
            }
        }
        for &(property, method) in getters {
            self.install_temporal_getter(prototype, property, method);
        }
        match kind {
            Constructor::Partial(Partial::YearMonth) => {
                self.intrinsics.temporal_plain_year_month_prototype = Some(prototype)
            }
            Constructor::Partial(Partial::MonthDay) => {
                self.intrinsics.temporal_plain_month_day_prototype = Some(prototype)
            }
            Constructor::ZonedDateTime => {
                self.intrinsics.temporal_zoned_date_time_prototype = Some(prototype)
            }
            Constructor::Instant => self.intrinsics.temporal_instant_prototype = Some(prototype),
            Constructor::Duration => self.intrinsics.temporal_duration_prototype = Some(prototype),
            Constructor::PlainDate => {
                self.intrinsics.temporal_plain_date_prototype = Some(prototype)
            }
            Constructor::PlainTime => {
                self.intrinsics.temporal_plain_time_prototype = Some(prototype)
            }
            Constructor::PlainDateTime => {
                self.intrinsics.temporal_plain_date_time_prototype = Some(prototype)
            }
        }
        Ok(prototype)
    }

    fn install_temporal_getter(&mut self, prototype: ObjectId, property: &str, method: Method) {
        let getter = self.function_builtin("get", 0, Native::Temporal(method));
        let mut attributes = Attributes::getter(Value::Object(getter));
        attributes.enumerable = false;
        self.objects[prototype.0]
            .descriptors
            .insert(property.into(), attributes);
    }

    fn duration_field_number(&mut self, index: usize, field: Value) -> RuntimeResult<i128> {
        let number = self.as_number(field)?;
        if !number.is_finite() || number.fract() != 0.0 {
            return Err(Error::new(ErrorKind::Range, "duration fields must be integers").into());
        }
        // Bound each field before narrowing or scaling. is_valid checks
        // the exact combined duration below.
        let storage_limit = if index < 7 {
            i64::MAX as f64
        } else {
            DURATION_NANOS_LIMIT as f64
        };
        if number.abs() >= storage_limit {
            return Err(
                Error::new(ErrorKind::Range, "duration exceeds the supported range").into(),
            );
        }
        Ok(number as i128)
    }

    fn duration_from_fields(values: [i128; 10]) -> RuntimeResult<Duration> {
        let duration = Duration {
            years: values[0] as i64,
            months: values[1] as i64,
            weeks: values[2] as i64,
            days: values[3] as i64,
            hours: values[4] as i64,
            minutes: values[5] as i64,
            seconds: values[6] as i64,
            milliseconds: values[7],
            microseconds: values[8],
            nanoseconds: values[9],
        };
        if duration.is_valid() {
            Ok(duration)
        } else {
            Err(Error::new(ErrorKind::Range, "invalid duration").into())
        }
    }

    fn temporal_option(
        &mut self,
        options: &Value,
        key: &str,
        default: &str,
    ) -> RuntimeResult<String> {
        if *options == Value::Undefined {
            return Ok(default.to_owned());
        }
        if !matches!(options, Value::Object(_)) {
            return Err(Error::new(ErrorKind::Type, "expected an options object").into());
        }
        let v = self.read_property(options, &key.into())?;
        if v == Value::Undefined {
            Ok(default.to_owned())
        } else {
            Ok(self.as_string(v)?.to_string_lossy())
        }
    }

    fn temporal_integer(&mut self, value: Value) -> RuntimeResult<i32> {
        let number = self.as_number(value)?;
        if !number.is_finite() {
            return Err(
                Error::new(ErrorKind::Range, "expected a finite date or time field").into(),
            );
        }
        Ok(number.trunc() as i32)
    }
    pub(super) fn construct_temporal(
        &mut self,
        kind: Constructor,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        if let Constructor::Partial(part) = kind {
            return self.construct_partial(part, arguments);
        }
        if matches!(kind, Constructor::ZonedDateTime) {
            return self.construct_zoned(arguments);
        }
        let mut args = arguments.into_iter();
        if matches!(kind, Constructor::Instant) {
            return self.instant_from_epoch_nanoseconds(args.next().unwrap_or(Value::Undefined));
        }
        if matches!(kind, Constructor::Duration) {
            let mut fields = [0; 10];
            for (index, value) in args.take(10).enumerate() {
                if value != Value::Undefined {
                    fields[index] = self.duration_field_number(index, value)?;
                }
            }
            return self.temporal_duration(Self::duration_from_fields(fields)?);
        }
        let date = if matches!(kind, Constructor::PlainTime) {
            None
        } else {
            Some((
                self.temporal_integer(args.next().unwrap_or(Value::Undefined))?,
                self.temporal_integer(args.next().unwrap_or(Value::Undefined))?,
                self.temporal_integer(args.next().unwrap_or(Value::Undefined))?,
            ))
        };
        let mut fields = [0; 6];
        if !matches!(kind, Constructor::PlainDate) {
            for (field, value) in fields.iter_mut().zip(args.by_ref()) {
                if value != Value::Undefined {
                    *field = self.temporal_integer(value)?;
                }
            }
        }
        let calendar = if date.is_some() {
            calendar::id(args.next().unwrap_or(Value::Undefined))?
        } else {
            Calendar::ISO
        };
        if fields
            .iter()
            .zip([23, 59, 59, 999, 999, 999])
            .any(|(&v, max)| !(0..=max).contains(&v))
        {
            return Err(Error::new(ErrorKind::Range, "invalid time fields").into());
        }
        let [h, m, s, ms, us, ns] = fields;
        let time = (h as u8, m as u8, s as u8, ms as u16, us as u16, ns as u16);
        let Some((year, month, day)) = date else {
            return self.temporal_plain_time(time.0, time.1, time.2, time.3, time.4, time.5);
        };
        let invalid = || Error::new(ErrorKind::Range, "invalid date fields");
        let month = u8::try_from(month).map_err(|_| invalid())?;
        let day = u8::try_from(day).map_err(|_| invalid())?;
        let date = date_result(PlainDate::try_new(year, month, day, calendar))?;
        if matches!(kind, Constructor::PlainDate) {
            self.temporal_object(TemporalValue::PlainDate(date))
        } else {
            self.temporal_object(TemporalValue::PlainDateTime(calendar::datetime(
                &date, time,
            )?))
        }
    }

    fn instant_from_epoch_nanoseconds(&mut self, value: Value) -> RuntimeResult<Value> {
        let big = self.to_bigint(value)?;
        let nanos = big
            .to_i128()
            .ok_or_else(|| Error::new(ErrorKind::Range, "invalid epoch nanoseconds"))?;
        self.temporal_instant(nanos)
    }

    pub(super) fn temporal_native(
        &mut self,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        match method {
            Method::Constructor(_) => {
                Err(Error::new(ErrorKind::Type, "Temporal constructors require new").into())
            }
            Method::Partial(kind, op) => self.partial_native(kind, op, receiver, arguments),
            Method::Zoned(op) => self.zoned_native(op, receiver, arguments),
            Method::NowInstant => self.temporal_instant(now_nanoseconds()),
            Method::NowEpochMilliseconds => {
                Ok(Value::Number((now_nanoseconds() / 1_000_000) as f64))
            }
            Method::InstantFrom => {
                let value = arguments.into_iter().next().unwrap_or(Value::Undefined);
                let instant = self.to_instant(value)?;
                self.temporal_instant(instant)
            }
            Method::InstantFromEpochMilliseconds => {
                let value = arguments.into_iter().next().unwrap_or(Value::Undefined);
                let millis = self.as_number(value)?;
                if !millis.is_finite()
                    || millis.fract() != 0.0
                    || millis.abs() > 8_640_000_000_000_000.0
                {
                    return Err(Error::new(ErrorKind::Range, "invalid epoch milliseconds").into());
                }
                let nanos = millis as i128 * 1_000_000;
                self.temporal_instant(nanos)
            }
            Method::InstantFromEpochNanoseconds => {
                let value = arguments.into_iter().next().unwrap_or(Value::Undefined);
                self.instant_from_epoch_nanoseconds(value)
            }
            Method::InstantToString | Method::InstantToJson => {
                let nanos = self.instant_receiver(receiver)?;
                Ok(Value::String(instant_to_string(nanos).as_str().into()))
            }
            Method::InstantEpochMilliseconds => {
                let nanos = self.instant_receiver(receiver)?;
                Ok(Value::Number(nanos.div_euclid(1_000_000) as f64))
            }
            Method::InstantEpochNanoseconds => {
                let nanos = self.instant_receiver(receiver)?;
                epoch_bigint(nanos)
            }
            Method::InstantEquals => {
                let nanos = self.instant_receiver(receiver)?;
                let value = arguments.into_iter().next().unwrap_or(Value::Undefined);
                Ok(Value::Boolean(self.to_instant(value)? == nanos))
            }
            Method::InstantValueOf => Err(Error::new(
                ErrorKind::Type,
                "cannot convert an Instant to a primitive value",
            )
            .into()),
            Method::InstantCompare => {
                let left = arguments.first().cloned().unwrap_or(Value::Undefined);
                let right = arguments.get(1).cloned().unwrap_or(Value::Undefined);
                let left = self.to_instant(left)?;
                let right = self.to_instant(right)?;
                Ok(Value::Number(match left.cmp(&right) {
                    std::cmp::Ordering::Less => -1.0,
                    std::cmp::Ordering::Equal => 0.0,
                    std::cmp::Ordering::Greater => 1.0,
                }))
            }
            Method::InstantUntil | Method::InstantSince | Method::InstantRound => {
                let start = date_result(Instant::try_new(self.instant_receiver(receiver)?))?;
                let arg = arguments.first().cloned().unwrap_or(Value::Undefined);
                if matches!(method, Method::InstantRound) {
                    let t = date_result(start.round(self.round_options(&arg)?))?;
                    return self.temporal_instant(t.epoch_nanoseconds().as_i128());
                }
                let other = date_result(Instant::try_new(self.to_instant(arg)?))?;
                let opts =
                    self.difference_options(arguments.get(1).unwrap_or(&Value::Undefined))?;
                self.calendar_difference(date_result(if matches!(method, Method::InstantSince) {
                    start.since(&other, opts)
                } else {
                    start.until(&other, opts)
                })?)
            }
            Method::PlainDateTimeRound => {
                let d = self.plain_datetime_value(receiver)?;
                let opts = self.round_options(arguments.first().unwrap_or(&Value::Undefined))?;
                self.temporal_object(TemporalValue::PlainDateTime(date_result(d.round(opts))?))
            }
            Method::InstantAdd | Method::InstantSubtract => {
                let nanos = self.instant_receiver(receiver)?;
                let value = arguments.into_iter().next().unwrap_or(Value::Undefined);
                let duration = self.to_duration(value)?;
                if duration.years != 0
                    || duration.months != 0
                    || duration.weeks != 0
                    || duration.days != 0
                {
                    return Err(Error::new(
                        ErrorKind::Range,
                        "calendar units cannot be added to an Instant",
                    )
                    .into());
                }
                let delta = duration.total_nanoseconds();
                let delta = if matches!(method, Method::InstantSubtract) {
                    -delta
                } else {
                    delta
                };
                let result = nanos + delta;
                self.temporal_instant(result)
            }
            Method::DurationFrom => {
                let value = arguments.into_iter().next().unwrap_or(Value::Undefined);
                let duration = self.to_duration(value)?;
                self.temporal_duration(duration)
            }
            Method::DurationWith => {
                let fields = self.duration_receiver(receiver)?.fields();
                let result = self.duration_bag(
                    arguments.into_iter().next().unwrap_or(Value::Undefined),
                    fields,
                )?;
                self.temporal_duration(result)
            }
            Method::DurationAdd
            | Method::DurationSubtract
            | Method::DurationRound
            | Method::DurationTotal => {
                self.duration_receiver(receiver.clone())?;
                let first = self.duration_for_calendar(receiver)?;
                let arg = arguments.into_iter().next().unwrap_or(Value::Undefined);
                if matches!(method, Method::DurationRound | Method::DurationTotal) {
                    return self.duration_measure(
                        first,
                        arg,
                        matches!(method, Method::DurationTotal),
                    );
                }
                let other = self.duration_for_calendar(arg)?;
                self.calendar_difference(date_result(if matches!(method, Method::DurationAdd) {
                    first.add(&other)
                } else {
                    first.subtract(&other)
                })?)
            }
            Method::DurationToString
                if arguments.first().is_some_and(|v| *v != Value::Undefined) =>
            {
                self.duration_receiver(receiver.clone())?;
                let duration = self.duration_for_calendar(receiver)?;
                let options = self.time_format_options(&arguments[0])?;
                Ok(Value::String(
                    date_result(duration.as_temporal_string(options))?
                        .as_str()
                        .into(),
                ))
            }
            Method::DurationToString | Method::DurationToJson => {
                let duration = self.duration_receiver(receiver)?;
                Ok(Value::String(duration_to_string(&duration).as_str().into()))
            }
            Method::DurationValueOf => Err(Error::new(
                ErrorKind::Type,
                "cannot convert a Duration to a primitive value",
            )
            .into()),
            Method::DurationNegated => {
                let duration = self.duration_receiver(receiver)?;
                self.temporal_duration(duration.negated())
            }
            Method::DurationAbs => {
                let duration = self.duration_receiver(receiver)?;
                let duration = if duration.sign() < 0 {
                    duration.negated()
                } else {
                    duration
                };
                self.temporal_duration(duration)
            }
            Method::DurationCompare => {
                let left = arguments.first().cloned().unwrap_or(Value::Undefined);
                let right = arguments.get(1).cloned().unwrap_or(Value::Undefined);
                let left = self.duration_for_calendar(left)?;
                let right = self.duration_for_calendar(right)?;
                let relative =
                    self.duration_relative(arguments.get(2).unwrap_or(&Value::Undefined))?;
                Ok(Value::Number(
                    match date_result(left.compare(&right, relative))? {
                        std::cmp::Ordering::Less => -1.0,
                        std::cmp::Ordering::Equal => 0.0,
                        std::cmp::Ordering::Greater => 1.0,
                    },
                ))
            }
            Method::DurationSign => Ok(Value::Number(f64::from(
                self.duration_receiver(receiver)?.sign(),
            ))),
            Method::DurationBlank => Ok(Value::Boolean(
                self.duration_receiver(receiver)?.sign() == 0,
            )),
            Method::DurationField(field) => {
                let duration = self.duration_receiver(receiver)?;
                let value = duration.fields()[field as usize];
                Ok(Value::Number(value as f64))
            }
            Method::PlainDateFrom => {
                let value = arguments.first().cloned().unwrap_or(Value::Undefined);
                let d = self.calendar_date(value, arguments.get(1).unwrap_or(&Value::Undefined))?;
                self.temporal_object(TemporalValue::PlainDate(d))
            }
            Method::PlainDateToString | Method::PlainDateToJson => {
                let d = self.plain_date_value(receiver)?;
                let display = if matches!(method, Method::PlainDateToJson) {
                    temporal_rs::options::DisplayCalendar::Auto
                } else {
                    self.calendar_display(arguments.first().unwrap_or(&Value::Undefined))?
                };
                let text = d.to_ixdtf_string(display);
                Ok(Value::String(text.as_str().into()))
            }
            Method::PlainDateEquals => {
                let d = self.plain_date_value(receiver)?;
                let other = self.calendar_date(
                    arguments.into_iter().next().unwrap_or(Value::Undefined),
                    &Value::Undefined,
                )?;
                Ok(Value::Boolean(d == other))
            }
            Method::PlainDateValueOf => Err(Error::new(
                ErrorKind::Type,
                "cannot convert a PlainDate to a primitive value",
            )
            .into()),
            Method::PlainDateCompare => {
                let left = arguments.first().cloned().unwrap_or(Value::Undefined);
                let right = arguments.get(1).cloned().unwrap_or(Value::Undefined);
                let left = self.calendar_date(left, &Value::Undefined)?;
                let right = self.calendar_date(right, &Value::Undefined)?;
                Ok(Value::Number(match left.compare_iso(&right) {
                    std::cmp::Ordering::Less => -1.0,
                    std::cmp::Ordering::Equal => 0.0,
                    std::cmp::Ordering::Greater => 1.0,
                }))
            }
            Method::PlainDateField(field) => {
                let date = self.plain_date_value(receiver)?;
                Ok(calendar::field(&date, field))
            }
            Method::PlainTimeFrom => {
                let value = arguments.first().cloned().unwrap_or(Value::Undefined);
                let (hour, minute, second, millisecond, microsecond, nanosecond) =
                    self.time_input(value, arguments.get(1).unwrap_or(&Value::Undefined))?;
                self.temporal_plain_time(hour, minute, second, millisecond, microsecond, nanosecond)
            }
            Method::PlainTimeToString | Method::PlainTimeToJson => {
                let time = self.plain_time_receiver(receiver)?;
                let opts = if matches!(method, Method::PlainTimeToJson) {
                    Default::default()
                } else {
                    self.time_format_options(arguments.first().unwrap_or(&Value::Undefined))?
                };
                Ok(Value::String(
                    date_result(native_time(time)?.to_ixdtf_string(opts))?
                        .as_str()
                        .into(),
                ))
            }
            Method::PlainTimeEquals => {
                let time = self.plain_time_receiver(receiver)?;
                let value = arguments.into_iter().next().unwrap_or(Value::Undefined);
                Ok(Value::Boolean(self.to_plain_time(value)? == time))
            }
            Method::PlainTimeValueOf => Err(Error::new(
                ErrorKind::Type,
                "cannot convert a PlainTime to a primitive value",
            )
            .into()),
            Method::PlainTimeCompare => {
                let left = arguments.first().cloned().unwrap_or(Value::Undefined);
                let right = arguments.get(1).cloned().unwrap_or(Value::Undefined);
                let left = self.to_plain_time(left)?;
                let right = self.to_plain_time(right)?;
                Ok(Value::Number(match left.cmp(&right) {
                    std::cmp::Ordering::Less => -1.0,
                    std::cmp::Ordering::Equal => 0.0,
                    std::cmp::Ordering::Greater => 1.0,
                }))
            }
            Method::PlainDateAdd
            | Method::PlainDateSubtract
            | Method::PlainDateWith
            | Method::PlainDateWithCalendar
            | Method::PlainDateSince
            | Method::PlainDateUntil => {
                let d = self.plain_date_value(receiver)?;
                let mut args = arguments.into_iter();
                let arg = args.next().unwrap_or(Value::Undefined);
                let options = args.next().unwrap_or(Value::Undefined);
                let result = match method {
                    Method::PlainDateWithCalendar => d.with_calendar(self.calendar_argument(arg)?),
                    Method::PlainDateWith => {
                        self.check_calendar_patch(&arg)?;
                        let fields = self.calendar_fields(&arg, d.calendar(), FieldSet::Date)?.0;
                        date_result(d.with(
                            fields.calendar_fields,
                            Some(self.calendar_overflow(&options)?),
                        ))?
                    }
                    Method::PlainDateSince | Method::PlainDateUntil => {
                        let other = self.calendar_date(arg, &Value::Undefined)?;
                        let settings = self.difference_options(&options)?;
                        let diff = if matches!(method, Method::PlainDateSince) {
                            d.since(&other, settings)
                        } else {
                            d.until(&other, settings)
                        };
                        return self.calendar_difference(date_result(diff)?);
                    }
                    _ => {
                        let dur = self.duration_for_calendar(arg)?;
                        let overflow = Some(self.calendar_overflow(&options)?);
                        date_result(if matches!(method, Method::PlainDateSubtract) {
                            d.subtract(&dur, overflow)
                        } else {
                            d.add(&dur, overflow)
                        })?
                    }
                };
                self.temporal_object(TemporalValue::PlainDate(result))
            }
            Method::PlainDateToPlainDateTime => {
                let date = self.plain_date_value(receiver)?;
                let time = arguments
                    .into_iter()
                    .next()
                    .map(|value| self.to_plain_time(value))
                    .transpose()?
                    .unwrap_or((0, 0, 0, 0, 0, 0));
                self.temporal_object(TemporalValue::PlainDateTime(calendar::datetime(
                    &date, time,
                )?))
            }
            Method::PlainTimeAdd
            | Method::PlainTimeSubtract
            | Method::PlainTimeWith
            | Method::PlainTimeRound
            | Method::PlainTimeSince
            | Method::PlainTimeUntil => {
                let time = native_time(self.plain_time_receiver(receiver)?)?;
                let arg = arguments.first().cloned().unwrap_or(Value::Undefined);
                let options = arguments.get(1).unwrap_or(&Value::Undefined);
                let result = date_result(match method {
                    Method::PlainTimeRound => time.round(self.round_options(&arg)?),
                    Method::PlainTimeWith => {
                        self.check_calendar_patch(&arg)?;
                        let t = self.read_time_fields(&arg, options, Some(time_tuple(&time)))?;
                        native_time(t)?;
                        return self.temporal_plain_time(t.0, t.1, t.2, t.3, t.4, t.5);
                    }
                    Method::PlainTimeSince | Method::PlainTimeUntil => {
                        let other = native_time(self.to_plain_time(arg)?)?;
                        let opts = self.difference_options(options)?;
                        return self.calendar_difference(date_result(
                            if matches!(method, Method::PlainTimeSince) {
                                time.since(&other, opts)
                            } else {
                                time.until(&other, opts)
                            },
                        )?);
                    }
                    Method::PlainTimeAdd => time.add(&self.duration_for_calendar(arg)?),
                    _ => time.subtract(&self.duration_for_calendar(arg)?),
                })?;
                let t = time_tuple(&result);
                self.temporal_plain_time(t.0, t.1, t.2, t.3, t.4, t.5)
            }
            Method::PlainTimeToPlainDateTime => {
                let time = self.plain_time_receiver(receiver)?;
                let date = self.calendar_date(
                    arguments.into_iter().next().unwrap_or(Value::Undefined),
                    &Value::Undefined,
                )?;
                self.temporal_object(TemporalValue::PlainDateTime(calendar::datetime(
                    &date, time,
                )?))
            }
            Method::PlainDateTimeFrom => {
                let value = arguments.first().cloned().unwrap_or(Value::Undefined);
                let d =
                    self.calendar_datetime(value, arguments.get(1).unwrap_or(&Value::Undefined))?;
                self.temporal_object(TemporalValue::PlainDateTime(d))
            }
            Method::PlainDateTimeToString | Method::PlainDateTimeToJson => {
                let d = self.plain_datetime_value(receiver)?;
                let display = if matches!(method, Method::PlainDateTimeToJson) {
                    temporal_rs::options::DisplayCalendar::Auto
                } else {
                    self.calendar_display(arguments.first().unwrap_or(&Value::Undefined))?
                };
                let opts = if matches!(method, Method::PlainDateTimeToJson) {
                    Default::default()
                } else {
                    self.time_format_options(arguments.first().unwrap_or(&Value::Undefined))?
                };
                let text = date_result(d.to_ixdtf_string(opts, display))?;
                Ok(Value::String(text.as_str().into()))
            }
            Method::PlainDateTimeEquals => {
                let d = self.plain_datetime_value(receiver)?;
                let other = self.calendar_datetime(
                    arguments.into_iter().next().unwrap_or(Value::Undefined),
                    &Value::Undefined,
                )?;
                Ok(Value::Boolean(d == other))
            }
            Method::PlainDateTimeValueOf => Err(Error::new(
                ErrorKind::Type,
                "cannot convert a PlainDateTime to a primitive value",
            )
            .into()),
            Method::PlainDateTimeCompare => {
                let left = arguments.first().cloned().unwrap_or(Value::Undefined);
                let right = arguments.get(1).cloned().unwrap_or(Value::Undefined);
                let left = self.calendar_datetime(left, &Value::Undefined)?;
                let right = self.calendar_datetime(right, &Value::Undefined)?;
                Ok(Value::Number(match left.compare_iso(&right) {
                    std::cmp::Ordering::Less => -1.0,
                    std::cmp::Ordering::Equal => 0.0,
                    std::cmp::Ordering::Greater => 1.0,
                }))
            }
            Method::PlainDateTimeAdd
            | Method::PlainDateTimeSubtract
            | Method::PlainDateTimeWith
            | Method::PlainDateTimeWithCalendar
            | Method::PlainDateTimeSince
            | Method::PlainDateTimeUntil => {
                let d = self.plain_datetime_value(receiver)?;
                let mut args = arguments.into_iter();
                let arg = args.next().unwrap_or(Value::Undefined);
                let options = args.next().unwrap_or(Value::Undefined);
                let result = match method {
                    Method::PlainDateTimeWithCalendar => {
                        d.with_calendar(self.calendar_argument(arg)?)
                    }
                    Method::PlainDateTimeWith => {
                        self.check_calendar_patch(&arg)?;
                        let (fields, negative) =
                            self.calendar_fields(&arg, d.calendar(), FieldSet::DateTime)?;
                        let overflow = self.time_overflow(&options, negative)?;
                        date_result(d.with(fields, Some(overflow)))?
                    }
                    Method::PlainDateTimeSince | Method::PlainDateTimeUntil => {
                        let other = self.calendar_datetime(arg, &Value::Undefined)?;
                        let settings = self.difference_options(&options)?;
                        let diff = if matches!(method, Method::PlainDateTimeSince) {
                            d.since(&other, settings)
                        } else {
                            d.until(&other, settings)
                        };
                        return self.calendar_difference(date_result(diff)?);
                    }
                    _ => {
                        let dur = self.duration_for_calendar(arg)?;
                        let overflow = Some(self.calendar_overflow(&options)?);
                        date_result(if matches!(method, Method::PlainDateTimeSubtract) {
                            d.subtract(&dur, overflow)
                        } else {
                            d.add(&dur, overflow)
                        })?
                    }
                };
                self.temporal_object(TemporalValue::PlainDateTime(result))
            }
            Method::PlainDateTimeField(field) => {
                let d = self.plain_datetime_value(receiver)?;
                let time = calendar::time(&d);
                Ok(match field {
                    DateTimeField::Date(field) => calendar::field(&d.to_plain_date(), field),
                    DateTimeField::Hour => Value::Number(f64::from(time.0)),
                    DateTimeField::Minute => Value::Number(f64::from(time.1)),
                    DateTimeField::Second => Value::Number(f64::from(time.2)),
                    DateTimeField::Millisecond => Value::Number(f64::from(time.3)),
                    DateTimeField::Microsecond => Value::Number(f64::from(time.4)),
                    DateTimeField::Nanosecond => Value::Number(f64::from(time.5)),
                })
            }
            Method::PlainDateTimeToPlainDate => {
                let d = self.plain_datetime_value(receiver)?;
                self.temporal_object(TemporalValue::PlainDate(d.to_plain_date()))
            }
            Method::PlainDateTimeToPlainTime => {
                let (_, time) = self.plain_date_time_receiver(receiver)?;
                self.temporal_plain_time(time.0, time.1, time.2, time.3, time.4, time.5)
            }
            Method::PlainTimeField(field) => {
                let time = self.plain_time_receiver(receiver)?;
                Ok(time_field(time, field))
            }
        }
    }

    pub(super) fn temporal_instant(&mut self, nanos: i128) -> RuntimeResult<Value> {
        self.check_instant_range(nanos)?;
        self.temporal_object(TemporalValue::Instant(nanos))
    }

    fn temporal_duration(&mut self, duration: Duration) -> RuntimeResult<Value> {
        self.temporal_object(TemporalValue::Duration(duration))
    }

    fn temporal_plain_time(
        &mut self,
        hour: u8,
        minute: u8,
        second: u8,
        millisecond: u16,
        microsecond: u16,
        nanosecond: u16,
    ) -> RuntimeResult<Value> {
        self.temporal_object(TemporalValue::PlainTime {
            hour,
            minute,
            second,
            millisecond,
            microsecond,
            nanosecond,
        })
    }

    fn temporal_object(&mut self, value: TemporalValue) -> RuntimeResult<Value> {
        let prototype = match &value {
            TemporalValue::YearMonth(_) => self.intrinsics.temporal_plain_year_month_prototype,
            TemporalValue::MonthDay(_) => self.intrinsics.temporal_plain_month_day_prototype,
            TemporalValue::ZonedDateTime(..) => self.intrinsics.temporal_zoned_date_time_prototype,
            TemporalValue::Instant(_) => self.intrinsics.temporal_instant_prototype,
            TemporalValue::Duration(_) => self.intrinsics.temporal_duration_prototype,
            TemporalValue::PlainDate(_) => self.intrinsics.temporal_plain_date_prototype,
            TemporalValue::PlainTime { .. } => self.intrinsics.temporal_plain_time_prototype,
            TemporalValue::PlainDateTime(_) => self.intrinsics.temporal_plain_date_time_prototype,
        };
        let id = self.object(ObjectKind::Temporal(Box::new(value)))?;
        self.objects[id.0].prototype = prototype;
        Ok(Value::Object(id))
    }

    fn instant_receiver(&mut self, value: Value) -> RuntimeResult<i128> {
        match self.temporal_receiver(&value)? {
            TemporalValue::Instant(nanos) => Ok(*nanos),
            _ => Err(Error::new(ErrorKind::Type, "receiver is not a Temporal.Instant").into()),
        }
    }

    fn duration_receiver(&mut self, value: Value) -> RuntimeResult<Duration> {
        match self.temporal_receiver(&value)? {
            TemporalValue::Duration(duration) => Ok(duration.clone()),
            _ => Err(Error::new(ErrorKind::Type, "receiver is not a Temporal.Duration").into()),
        }
    }

    fn plain_date_value(&mut self, value: Value) -> RuntimeResult<PlainDate> {
        match self.temporal_receiver(&value)? {
            TemporalValue::PlainDate(d) => Ok(d.clone()),
            _ => Err(Error::new(ErrorKind::Type, "expected a Temporal.PlainDate").into()),
        }
    }

    fn plain_datetime_value(&mut self, value: Value) -> RuntimeResult<PlainDateTime> {
        match self.temporal_receiver(&value)? {
            TemporalValue::PlainDateTime(d) => Ok(d.clone()),
            _ => Err(Error::new(ErrorKind::Type, "expected a Temporal.PlainDateTime").into()),
        }
    }

    fn plain_date_receiver(&mut self, value: Value) -> RuntimeResult<IsoDate> {
        Ok(calendar::iso(&self.plain_date_value(value)?))
    }

    fn plain_date_time_receiver(&mut self, value: Value) -> RuntimeResult<(IsoDate, IsoTime)> {
        let d = self.plain_datetime_value(value)?;
        Ok((calendar::iso(&d.to_plain_date()), calendar::time(&d)))
    }

    fn plain_time_receiver(&mut self, value: Value) -> RuntimeResult<(u8, u8, u8, u16, u16, u16)> {
        match self.temporal_receiver(&value)? {
            TemporalValue::PlainTime {
                hour,
                minute,
                second,
                millisecond,
                microsecond,
                nanosecond,
            } => Ok((
                *hour,
                *minute,
                *second,
                *millisecond,
                *microsecond,
                *nanosecond,
            )),
            _ => Err(Error::new(ErrorKind::Type, "receiver is not a Temporal.PlainTime").into()),
        }
    }

    fn temporal_receiver(&mut self, value: &Value) -> RuntimeResult<&TemporalValue> {
        let Value::Object(id) = value else {
            return Err(Error::new(ErrorKind::Type, "receiver is not a Temporal object").into());
        };
        match &self.objects[id.0].kind {
            ObjectKind::Temporal(temporal) => Ok(&**temporal),
            _ => Err(Error::new(ErrorKind::Type, "receiver is not a Temporal object").into()),
        }
    }

    fn check_instant_range(&mut self, nanos: i128) -> RuntimeResult<()> {
        if !(-8_640_000_000_000_000_000_000i128..=8_640_000_000_000_000_000_000i128)
            .contains(&nanos)
        {
            return Err(
                Error::new(ErrorKind::Range, "instant is outside the supported range").into(),
            );
        }
        Ok(())
    }

    fn to_instant(&mut self, value: Value) -> RuntimeResult<i128> {
        match &value {
            Value::Object(id) => {
                if let ObjectKind::Temporal(temporal) = &self.objects[id.0].kind {
                    match &**temporal {
                        TemporalValue::Instant(nanos) => return Ok(*nanos),
                        TemporalValue::ZonedDateTime(z, _) => {
                            return Ok(z.timestamp().as_nanosecond());
                        }
                        _ => (),
                    }
                }
                let primitive = self.normalized(value, true)?;
                if let Value::String(text) = primitive {
                    return parse_instant(&text.to_string_lossy()).ok_or_else(|| {
                        Error::new(ErrorKind::Range, "invalid Temporal.Instant string").into()
                    });
                }
            }
            Value::String(text) => {
                return parse_instant(&text.to_string_lossy()).ok_or_else(|| {
                    Error::new(ErrorKind::Range, "invalid Temporal.Instant string").into()
                });
            }
            _ => {}
        }
        Err(Error::new(
            ErrorKind::Type,
            "cannot convert the value to a Temporal.Instant",
        )
        .into())
    }

    fn duration_bag(&mut self, value: Value, mut values: [i128; 10]) -> RuntimeResult<Duration> {
        if !matches!(value, Value::Object(_)) {
            return Err(Error::new(ErrorKind::Type, "expected a duration property bag").into());
        }

        let mut present = false;
        for (index, name) in [
            (3, "days"),
            (4, "hours"),
            (7, "milliseconds"),
            (8, "microseconds"),
            (5, "minutes"),
            (1, "months"),
            (9, "nanoseconds"),
            (6, "seconds"),
            (2, "weeks"),
            (0, "years"),
        ] {
            let field = self.read_property(&value, &name.into())?;
            if field == Value::Undefined {
                continue;
            }
            present = true;
            values[index] = self.duration_field_number(index, field)?;
        }
        if present {
            return Self::duration_from_fields(values);
        }
        Err(Error::new(ErrorKind::Type, "missing duration fields").into())
    }

    fn duration_unit(&mut self, value: Value) -> RuntimeResult<temporal_rs::options::Unit> {
        self.as_string(value)?
            .to_string_lossy()
            .parse()
            .ok()
            .filter(|unit| *unit != temporal_rs::options::Unit::Auto)
            .ok_or_else(|| Error::new(ErrorKind::Range, "invalid duration unit").into())
    }

    fn duration_measure(
        &mut self,
        d: temporal_rs::Duration,
        options: Value,
        total: bool,
    ) -> RuntimeResult<Value> {
        use temporal_rs::options::{RoundingIncrement, RoundingOptions, Unit};
        let mut opts = RoundingOptions::default();
        let mut relative = None;
        match &options {
            Value::String(_) => opts.smallest_unit = Some(self.duration_unit(options)?),
            Value::Object(_) => {
                let mut largest = Value::Undefined;
                if !total {
                    largest = self.read_property(&options, &"largestUnit".into())?;
                    if largest != Value::Undefined {
                        opts.largest_unit = Some(
                            self.as_string(largest.clone())?
                                .to_string_lossy()
                                .parse()
                                .map_err(|_| Error::new(ErrorKind::Range, "invalid largestUnit"))?,
                        );
                    }
                }
                relative = self.duration_relative(&options)?;
                if !total {
                    let inc = self.read_property(&options, &"roundingIncrement".into())?;
                    if inc != Value::Undefined {
                        opts.increment = Some(date_result(RoundingIncrement::try_from(
                            self.as_number(inc)?,
                        ))?);
                    }
                    opts.rounding_mode = Some(
                        self.temporal_option(&options, "roundingMode", "halfExpand")?
                            .parse()
                            .map_err(|_| Error::new(ErrorKind::Range, "invalid roundingMode"))?,
                    );
                }
                let key = if total { "unit" } else { "smallestUnit" };
                let unit = self.read_property(&options, &key.into())?;
                if unit != Value::Undefined {
                    opts.smallest_unit = Some(self.duration_unit(unit)?);
                } else if largest == Value::Undefined {
                    return Err(Error::new(
                        if total {
                            ErrorKind::Type
                        } else {
                            ErrorKind::Range
                        },
                        "missing duration unit",
                    )
                    .into());
                } else {
                    opts.smallest_unit = Some(Unit::Nanosecond);
                }
            }
            _ => return Err(Error::new(ErrorKind::Type, "expected a unit or options").into()),
        }
        if total {
            let unit = opts
                .smallest_unit
                .ok_or_else(|| Error::new(ErrorKind::Type, "missing unit"))?;
            return Ok(Value::Number(
                date_result(d.total(unit, relative))?.as_inner(),
            ));
        }
        self.calendar_difference(date_result(d.round(opts, relative))?)
    }

    fn to_duration(&mut self, value: Value) -> RuntimeResult<Duration> {
        match &value {
            Value::Object(id) => {
                if let ObjectKind::Temporal(temporal) = &self.objects[id.0].kind
                    && let TemporalValue::Duration(duration) = &**temporal
                {
                    return Ok(duration.clone());
                }
                return self.duration_bag(value, [0; 10]);
            }
            Value::String(text) => {
                return parse_duration(&text.to_string_lossy()).ok_or_else(|| {
                    Error::new(ErrorKind::Range, "invalid Temporal.Duration string").into()
                });
            }
            _ => {}
        }
        Err(Error::new(
            ErrorKind::Type,
            "cannot convert the value to a Temporal.Duration",
        )
        .into())
    }

    fn read_time_fields(
        &mut self,
        value: &Value,
        options: &Value,
        base: Option<IsoTime>,
    ) -> RuntimeResult<IsoTime> {
        let (h, m, s, ms, us, ns) = base.unwrap_or_default();
        let mut fields = [h as u16, m as u16, s as u16, ms, us, ns];
        let mut present = false;
        let mut constrained = false;
        for (index, name, max) in [
            (0, "hour", 23),
            (4, "microsecond", 999),
            (3, "millisecond", 999),
            (1, "minute", 59),
            (5, "nanosecond", 999),
            (2, "second", 59),
        ] {
            let v = self.read_property(value, &name.into())?;
            if v == Value::Undefined {
                continue;
            }
            let n = self.temporal_integer(v)?;
            present = true;
            constrained |= !(0..=max).contains(&n);
            fields[index] = n.clamp(0, max) as u16;
        }
        if !present {
            return Err(Error::new(ErrorKind::Type, "missing time fields").into());
        }
        if matches!(
            self.calendar_overflow(options)?,
            temporal_rs::options::Overflow::Reject
        ) && constrained
        {
            return Err(Error::new(ErrorKind::Range, "time field out of range").into());
        }
        let [h, m, s, ms, us, ns] = fields;
        Ok((h as u8, m as u8, s as u8, ms, us, ns))
    }

    fn to_plain_time(&mut self, value: Value) -> RuntimeResult<IsoTime> {
        self.time_input(value, &Value::Undefined)
    }

    fn time_input(&mut self, value: Value, options: &Value) -> RuntimeResult<IsoTime> {
        let result = match &value {
            Value::String(s) => time_tuple(&date_result(PlainTime::from_utf8(
                s.to_string_lossy().as_bytes(),
            ))?),
            Value::Object(id) => {
                if let ObjectKind::Temporal(t) = &self.objects[id.0].kind {
                    match &**t {
                        TemporalValue::PlainTime { .. } => self.plain_time_receiver(value)?,
                        TemporalValue::PlainDateTime(d) => calendar::time(d),
                        TemporalValue::ZonedDateTime(z, _) => zoned::local(z).1,
                        _ => return self.read_time_fields(&value, options, None),
                    }
                } else {
                    return self.read_time_fields(&value, options, None);
                }
            }
            _ => return Err(Error::new(ErrorKind::Type, "expected a time").into()),
        };
        self.calendar_overflow(options)?;
        Ok(result)
    }
}

fn native_time(t: IsoTime) -> RuntimeResult<PlainTime> {
    date_result(PlainTime::try_new(t.0, t.1, t.2, t.3, t.4, t.5))
}

fn time_tuple(t: &PlainTime) -> IsoTime {
    (
        t.hour(),
        t.minute(),
        t.second(),
        t.millisecond(),
        t.microsecond(),
        t.nanosecond(),
    )
}

fn plain_time_from_nanos(nanos: i128) -> (u8, u8, u8, u16, u16, u16) {
    let total = i64::try_from(nanos).unwrap_or(0);
    (
        (total / 3_600_000_000_000) as u8,
        ((total / 60_000_000_000) % 60) as u8,
        ((total / 1_000_000_000) % 60) as u8,
        ((total / 1_000_000) % 1_000) as u16,
        ((total / 1_000) % 1_000) as u16,
        (total % 1_000) as u16,
    )
}

fn epoch_bigint(nanos: i128) -> RuntimeResult<Value> {
    let negative = nanos < 0;
    let digits = nanos.unsigned_abs().to_string();
    let mut big = BigInt::parse_digits(&digits, 10)
        .ok_or_else(|| Error::new(ErrorKind::Range, "instant out of range"))?;
    if negative {
        big = big.neg();
    }
    Ok(Value::BigInt(big))
}

fn now_nanoseconds() -> i128 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(elapsed) => elapsed.as_nanos() as i128,
        Err(error) => -(error.duration().as_nanos() as i128),
    }
}

fn time_field(time: IsoTime, field: TimeField) -> Value {
    match field {
        TimeField::Hour => Value::Number(f64::from(time.0)),
        TimeField::Minute => Value::Number(f64::from(time.1)),
        TimeField::Second => Value::Number(f64::from(time.2)),
        TimeField::Millisecond => Value::Number(f64::from(time.3)),
        TimeField::Microsecond => Value::Number(f64::from(time.4)),
        TimeField::Nanosecond => Value::Number(f64::from(time.5)),
    }
}
fn civil_from_days(days: i64) -> (i32, u8, u8) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    (
        (year + i64::from(month <= 2)) as i32,
        month as u8,
        day as u8,
    )
}

fn instant_to_string(nanos: i128) -> String {
    let date = civil_from_days(nanos.div_euclid(NANOS_PER_DAY) as i64);
    let time = plain_time_from_nanos(nanos.rem_euclid(NANOS_PER_DAY));
    format!(
        "{}T{}Z",
        plain_date_to_string(date),
        plain_time_to_string(time)
    )
}

fn trimmed_fraction(nanos: i64) -> String {
    if nanos == 0 {
        return String::new();
    }
    let digits = format!("{:09}", nanos.abs());
    format!(".{}", digits.trim_end_matches('0'))
}

fn plain_date_to_string(date: (i32, u8, u8)) -> String {
    let (year, month, day) = date;
    if (0..=9_999).contains(&year) {
        format!("{year:04}-{month:02}-{day:02}")
    } else {
        let sign = if year < 0 { "-" } else { "+" };
        format!("{sign}{:06}-{month:02}-{day:02}", year.abs())
    }
}

fn plain_time_to_string(time: (u8, u8, u8, u16, u16, u16)) -> String {
    let (hour, minute, second, millisecond, microsecond, nanosecond) = time;
    let nanos =
        i64::from(millisecond) * 1_000_000 + i64::from(microsecond) * 1_000 + i64::from(nanosecond);
    format!(
        "{hour:02}:{minute:02}:{second:02}{}",
        trimmed_fraction(nanos)
    )
}

fn duration_to_string(duration: &Duration) -> String {
    if duration.sign() == 0 {
        return "PT0S".to_owned();
    }
    let mut text = String::new();
    if duration.sign() < 0 {
        text.push('-');
    }
    text.push('P');
    for (value, unit) in [
        (duration.years, "Y"),
        (duration.months, "M"),
        (duration.weeks, "W"),
        (duration.days, "D"),
    ] {
        if value != 0 {
            text.push_str(&format!("{}{unit}", value.abs()));
        }
    }
    let mut time = String::new();
    for (value, unit) in [(duration.hours, "H"), (duration.minutes, "M")] {
        if value != 0 {
            time.push_str(&format!("{}{unit}", value.unsigned_abs()));
        }
    }
    let second_nanos = duration.seconds_nanoseconds().abs();
    if second_nanos != 0 {
        let seconds = second_nanos / NANOS_PER_SECOND;
        let fraction = trimmed_fraction((second_nanos % NANOS_PER_SECOND) as i64);
        time.push_str(&format!("{seconds}{fraction}S"));
    }
    if !time.is_empty() {
        text.push('T');
        text.push_str(&time);
    }
    text
}

fn parse_instant(text: &str) -> Option<i128> {
    Some(
        Instant::from_utf8(text.as_bytes())
            .ok()?
            .epoch_nanoseconds()
            .as_i128(),
    )
}

fn parse_duration(text: &str) -> Option<Duration> {
    // The ISO parser narrows unsigned components to i64 before applying
    // the sign. No valid duration component can exceed this bound.
    for digits in text
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
    {
        digits.parse::<i64>().ok()?;
    }
    Some(Duration::from(
        temporal_rs::Duration::from_utf8(text.as_bytes()).ok()?,
    ))
}
