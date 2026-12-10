//! First stage of the `Temporal` API: `Now`, `Instant`, `Duration`,
//! `PlainDate` and `PlainTime`. Date arithmetic is ISO calendar only.

use super::{
    Error, ErrorKind, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    properties::Attributes,
};
use crate::js::BigInt;
use std::time::{SystemTime, UNIX_EPOCH};
use time::OffsetDateTime;

const NANOS_PER_SECOND: i128 = 1_000_000_000;
const NANOS_PER_DAY: i128 = 86_400 * NANOS_PER_SECOND;
const DURATION_NANOS_LIMIT: i128 = (1 << 53) * NANOS_PER_SECOND;

#[derive(Clone, Debug)]
pub(super) enum TemporalValue {
    Instant(i128),
    Duration(Duration),
    PlainDate {
        year: i32,
        month: u8,
        day: u8,
    },
    PlainTime {
        hour: u8,
        minute: u8,
        second: u8,
        millisecond: u16,
        microsecond: u16,
        nanosecond: u16,
    },
    PlainDateTime {
        year: i32,
        month: u8,
        day: u8,
        hour: u8,
        minute: u8,
        second: u8,
        millisecond: u16,
        microsecond: u16,
        nanosecond: u16,
    },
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
    DaysInMonth,
    DaysInYear,
    CalendarId,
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
pub(super) enum Method {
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
    InstantAdd,
    InstantSubtract,
    NowInstant,
    NowEpochMilliseconds,
    NowTimeZoneId,
    NowPlainDateIso,
    NowPlainTimeIso,
    DurationFrom,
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
    PlainTimeAdd,
    PlainTimeSubtract,
    PlainTimeToPlainDateTime,
    PlainDateTimeFrom,
    PlainDateTimeToString,
    PlainDateTimeToJson,
    PlainDateTimeEquals,
    PlainDateTimeValueOf,
    PlainDateTimeCompare,
    PlainDateTimeAdd,
    PlainDateTimeSubtract,
    PlainDateTimeField(DateTimeField),
    PlainDateTimeToPlainDate,
    PlainDateTimeToPlainTime,
    NowPlainDateTimeIso,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum DateTimeField {
    Year,
    Month,
    MonthCode,
    Day,
    DayOfWeek,
    DayOfYear,
    DaysInMonth,
    DaysInYear,
    CalendarId,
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
            "Instant",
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
                ("equals", 1, Method::InstantEquals),
                ("valueOf", 0, Method::InstantValueOf),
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
            "Duration",
            &[
                ("from", 1, Method::DurationFrom),
                ("compare", 2, Method::DurationCompare),
            ],
            &[
                ("toString", 0, Method::DurationToString),
                ("toJSON", 0, Method::DurationToJson),
                ("toLocaleString", 0, Method::DurationToString),
                ("valueOf", 0, Method::DurationValueOf),
                ("negated", 0, Method::DurationNegated),
                ("abs", 0, Method::DurationAbs),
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
            "PlainDate",
            &[
                ("from", 1, Method::PlainDateFrom),
                ("compare", 2, Method::PlainDateCompare),
            ],
            &[
                ("toString", 0, Method::PlainDateToString),
                ("toJSON", 0, Method::PlainDateToJson),
                ("toLocaleString", 0, Method::PlainDateToString),
                ("equals", 1, Method::PlainDateEquals),
                ("valueOf", 0, Method::PlainDateValueOf),
                ("add", 1, Method::PlainDateAdd),
                ("subtract", 1, Method::PlainDateSubtract),
                ("toPlainDateTime", 0, Method::PlainDateToPlainDateTime),
            ],
            &[
                ("year", Method::PlainDateField(DateField::Year)),
                ("month", Method::PlainDateField(DateField::Month)),
                ("monthCode", Method::PlainDateField(DateField::MonthCode)),
                ("day", Method::PlainDateField(DateField::Day)),
                ("dayOfWeek", Method::PlainDateField(DateField::DayOfWeek)),
                ("dayOfYear", Method::PlainDateField(DateField::DayOfYear)),
                (
                    "daysInMonth",
                    Method::PlainDateField(DateField::DaysInMonth),
                ),
                ("daysInYear", Method::PlainDateField(DateField::DaysInYear)),
                ("calendarId", Method::PlainDateField(DateField::CalendarId)),
            ],
        )?;

        self.install_temporal_namespace(
            temporal,
            "PlainTime",
            &[
                ("from", 1, Method::PlainTimeFrom),
                ("compare", 2, Method::PlainTimeCompare),
            ],
            &[
                ("toString", 0, Method::PlainTimeToString),
                ("toJSON", 0, Method::PlainTimeToJson),
                ("toLocaleString", 0, Method::PlainTimeToString),
                ("equals", 1, Method::PlainTimeEquals),
                ("valueOf", 0, Method::PlainTimeValueOf),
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
            "PlainDateTime",
            &[
                ("from", 1, Method::PlainDateTimeFrom),
                ("compare", 2, Method::PlainDateTimeCompare),
            ],
            &[
                ("toString", 0, Method::PlainDateTimeToString),
                ("toJSON", 0, Method::PlainDateTimeToJson),
                ("toLocaleString", 0, Method::PlainDateTimeToString),
                ("equals", 1, Method::PlainDateTimeEquals),
                ("valueOf", 0, Method::PlainDateTimeValueOf),
                ("add", 1, Method::PlainDateTimeAdd),
                ("subtract", 1, Method::PlainDateTimeSubtract),
                ("toPlainDate", 0, Method::PlainDateTimeToPlainDate),
                ("toPlainTime", 0, Method::PlainDateTimeToPlainTime),
            ],
            &[
                ("year", Method::PlainDateTimeField(DateTimeField::Year)),
                ("month", Method::PlainDateTimeField(DateTimeField::Month)),
                (
                    "monthCode",
                    Method::PlainDateTimeField(DateTimeField::MonthCode),
                ),
                ("day", Method::PlainDateTimeField(DateTimeField::Day)),
                (
                    "dayOfWeek",
                    Method::PlainDateTimeField(DateTimeField::DayOfWeek),
                ),
                (
                    "dayOfYear",
                    Method::PlainDateTimeField(DateTimeField::DayOfYear),
                ),
                (
                    "daysInMonth",
                    Method::PlainDateTimeField(DateTimeField::DaysInMonth),
                ),
                (
                    "daysInYear",
                    Method::PlainDateTimeField(DateTimeField::DaysInYear),
                ),
                (
                    "calendarId",
                    Method::PlainDateTimeField(DateTimeField::CalendarId),
                ),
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

        let now = self.object(ObjectKind::Ordinary)?;
        for (name, method) in [
            ("instant", Method::NowInstant),
            ("epochMilliseconds", Method::NowEpochMilliseconds),
            ("timeZoneId", Method::NowTimeZoneId),
            ("plainDateISO", Method::NowPlainDateIso),
            ("plainTimeISO", Method::NowPlainTimeIso),
            ("plainDateTimeISO", Method::NowPlainDateTimeIso),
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
        name: &str,
        statics: &[(&str, u8, Method)],
        methods: &[(&str, u8, Method)],
        getters: &[(&str, Method)],
    ) -> RuntimeResult<ObjectId> {
        let prototype = self.builtin(ObjectKind::Ordinary);
        let constructor = self.function_builtin(name, 0, Native::Temporal(Method::InstantValueOf));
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
        for (property, method) in getters {
            let getter = self.function_builtin("get", 0, Native::Temporal(*method));
            let mut attributes = Attributes::getter(Value::Object(getter));
            attributes.enumerable = false;
            self.objects[prototype.0]
                .descriptors
                .insert((*property).into(), attributes);
        }
        match name {
            "Instant" => self.temporal_instant_prototype = Some(prototype),
            "Duration" => self.temporal_duration_prototype = Some(prototype),
            "PlainDate" => self.temporal_plain_date_prototype = Some(prototype),
            "PlainTime" => self.temporal_plain_time_prototype = Some(prototype),
            "PlainDateTime" => self.temporal_plain_date_time_prototype = Some(prototype),
            _ => {}
        }
        Ok(prototype)
    }

    pub(super) fn temporal_native(
        &mut self,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        match method {
            Method::NowInstant => self.temporal_instant(now_nanoseconds()),
            Method::NowEpochMilliseconds => {
                Ok(Value::Number((now_nanoseconds() / 1_000_000) as f64))
            }
            Method::NowTimeZoneId => Ok(Value::String(system_time_zone().as_str().into())),
            Method::NowPlainDateIso => {
                let (year, month, day) = self.local_date(now_nanoseconds());
                self.temporal_plain_date(year, month, day)
            }
            Method::NowPlainTimeIso => {
                let nanos = self.local_nanos_of_day(now_nanoseconds());
                self.temporal_plain_time_from_nanos(nanos)
            }
            Method::InstantFrom => {
                let value = arguments.into_iter().next().unwrap_or(Value::Undefined);
                let instant = self.to_instant(value)?;
                self.temporal_instant(instant)
            }
            Method::InstantFromEpochMilliseconds => {
                let value = arguments.into_iter().next().unwrap_or(Value::Undefined);
                let millis = self.as_number(value)?;
                if !millis.is_finite() {
                    return Err(Error::new(ErrorKind::Range, "invalid epoch milliseconds").into());
                }
                let nanos = (millis * 1_000_000.0).round() as i128;
                self.check_instant_range(nanos)?;
                self.temporal_instant(nanos)
            }
            Method::InstantFromEpochNanoseconds => {
                let value = arguments.into_iter().next().unwrap_or(Value::Undefined);
                let big = self.to_bigint(value)?;
                let nanos = big
                    .to_i64()
                    .map(i128::from)
                    .ok_or_else(|| Error::new(ErrorKind::Range, "invalid epoch nanoseconds"))?;
                self.check_instant_range(nanos)?;
                self.temporal_instant(nanos)
            }
            Method::InstantToString | Method::InstantToJson => {
                let nanos = self.instant_receiver(receiver)?;
                Ok(Value::String(instant_to_string(nanos).as_str().into()))
            }
            Method::InstantEpochMilliseconds => {
                let nanos = self.instant_receiver(receiver)?;
                Ok(Value::Number((nanos / 1_000_000) as f64))
            }
            Method::InstantEpochNanoseconds => {
                let nanos = self.instant_receiver(receiver)?;
                let negative = nanos < 0;
                let digits = nanos.unsigned_abs().to_string();
                let mut big = BigInt::parse_digits(&digits, 10)
                    .ok_or_else(|| Error::new(ErrorKind::Range, "instant out of range"))?;
                if negative {
                    big = big.neg();
                }
                Ok(Value::BigInt(big))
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
                self.check_instant_range(result)?;
                self.temporal_instant(result)
            }
            Method::DurationFrom => {
                let value = arguments.into_iter().next().unwrap_or(Value::Undefined);
                let duration = self.to_duration(value)?;
                self.temporal_duration(duration)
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
                let left = self.to_duration(left)?.total_nanoseconds();
                let right = self.to_duration(right)?.total_nanoseconds();
                Ok(Value::Number(match left.cmp(&right) {
                    std::cmp::Ordering::Less => -1.0,
                    std::cmp::Ordering::Equal => 0.0,
                    std::cmp::Ordering::Greater => 1.0,
                }))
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
                let value = arguments.into_iter().next().unwrap_or(Value::Undefined);
                let (year, month, day) = self.to_plain_date(value)?;
                self.temporal_plain_date(year, month, day)
            }
            Method::PlainDateToString | Method::PlainDateToJson => {
                let date = self.plain_date_receiver(receiver)?;
                Ok(Value::String(plain_date_to_string(date).as_str().into()))
            }
            Method::PlainDateEquals => {
                let date = self.plain_date_receiver(receiver)?;
                let value = arguments.into_iter().next().unwrap_or(Value::Undefined);
                Ok(Value::Boolean(self.to_plain_date(value)? == date))
            }
            Method::PlainDateValueOf => Err(Error::new(
                ErrorKind::Type,
                "cannot convert a PlainDate to a primitive value",
            )
            .into()),
            Method::PlainDateCompare => {
                let left = arguments.first().cloned().unwrap_or(Value::Undefined);
                let right = arguments.get(1).cloned().unwrap_or(Value::Undefined);
                let left = self.to_plain_date(left)?;
                let right = self.to_plain_date(right)?;
                Ok(Value::Number(match left.cmp(&right) {
                    std::cmp::Ordering::Less => -1.0,
                    std::cmp::Ordering::Equal => 0.0,
                    std::cmp::Ordering::Greater => 1.0,
                }))
            }
            Method::PlainDateField(field) => {
                let date = self.plain_date_receiver(receiver)?;
                Ok(match field {
                    DateField::Year => Value::Number(f64::from(date.0)),
                    DateField::Month => Value::Number(f64::from(date.1)),
                    DateField::MonthCode => {
                        Value::String(format!("M{:02}", date.1).as_str().into())
                    }
                    DateField::Day => Value::Number(f64::from(date.2)),
                    DateField::DayOfWeek => {
                        let days = days_from_civil(date.0, date.1, date.2);
                        Value::Number(((days + 3).rem_euclid(7) as f64) + 1.0)
                    }
                    DateField::DayOfYear => {
                        let start = days_from_civil(date.0, 1, 1);
                        Value::Number((days_from_civil(date.0, date.1, date.2) - start + 1) as f64)
                    }
                    DateField::DaysInMonth => {
                        Value::Number(f64::from(days_in_month(date.0, date.1)))
                    }
                    DateField::DaysInYear => {
                        Value::Number(if is_leap_year(date.0) { 366.0 } else { 365.0 })
                    }
                    DateField::CalendarId => Value::String("iso8601".into()),
                })
            }
            Method::PlainTimeFrom => {
                let value = arguments.into_iter().next().unwrap_or(Value::Undefined);
                let (hour, minute, second, millisecond, microsecond, nanosecond) =
                    self.to_plain_time(value)?;
                self.temporal_plain_time(hour, minute, second, millisecond, microsecond, nanosecond)
            }
            Method::PlainTimeToString | Method::PlainTimeToJson => {
                let time = self.plain_time_receiver(receiver)?;
                Ok(Value::String(plain_time_to_string(time).as_str().into()))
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
            Method::NowPlainDateTimeIso => {
                let (year, month, day) = self.local_date(now_nanoseconds());
                let nanos = self.local_nanos_of_day(now_nanoseconds());
                let time = plain_time_from_nanos(nanos);
                self.temporal_plain_date_time((year, month, day), time)
            }
            Method::PlainDateAdd | Method::PlainDateSubtract => {
                let date = self.plain_date_receiver(receiver)?;
                let value = arguments.into_iter().next().unwrap_or(Value::Undefined);
                let duration = self.to_duration(value)?;
                let sign = if matches!(method, Method::PlainDateSubtract) {
                    -1
                } else {
                    1
                };
                let result = apply_date_duration(date, &duration, sign)?;
                self.temporal_plain_date(result.0, result.1, result.2)
            }
            Method::PlainDateToPlainDateTime => {
                let date = self.plain_date_receiver(receiver)?;
                let time = arguments
                    .into_iter()
                    .next()
                    .map(|value| self.to_plain_time(value))
                    .transpose()?
                    .unwrap_or((0, 0, 0, 0, 0, 0));
                self.temporal_plain_date_time(date, time)
            }
            Method::PlainTimeAdd | Method::PlainTimeSubtract => {
                let time = self.plain_time_receiver(receiver)?;
                let value = arguments.into_iter().next().unwrap_or(Value::Undefined);
                let duration = self.to_duration(value)?;
                if duration.years != 0
                    || duration.months != 0
                    || duration.weeks != 0
                    || duration.days != 0
                {
                    return Err(Error::new(
                        ErrorKind::Range,
                        "time units cannot include date units",
                    )
                    .into());
                }
                let sign = if matches!(method, Method::PlainTimeSubtract) {
                    -1
                } else {
                    1
                };
                let (result, _) = apply_time_duration(time, &duration, sign)?;
                self.temporal_plain_time(result.0, result.1, result.2, result.3, result.4, result.5)
            }
            Method::PlainTimeToPlainDateTime => {
                let time = self.plain_time_receiver(receiver)?;
                let date = arguments
                    .into_iter()
                    .next()
                    .map(|value| self.to_plain_date(value))
                    .transpose()?
                    .unwrap_or((1970, 1, 1));
                self.temporal_plain_date_time(date, time)
            }
            Method::PlainDateTimeFrom => {
                let value = arguments.into_iter().next().unwrap_or(Value::Undefined);
                let (date, time) = self.to_plain_date_time(value)?;
                self.temporal_plain_date_time(date, time)
            }
            Method::PlainDateTimeToString | Method::PlainDateTimeToJson => {
                let (date, time) = self.plain_date_time_receiver(receiver)?;
                Ok(Value::String(
                    format!(
                        "{}T{}",
                        plain_date_to_string(date),
                        plain_time_to_string(time)
                    )
                    .as_str()
                    .into(),
                ))
            }
            Method::PlainDateTimeEquals => {
                let current = self.plain_date_time_receiver(receiver)?;
                let value = arguments.into_iter().next().unwrap_or(Value::Undefined);
                Ok(Value::Boolean(self.to_plain_date_time(value)? == current))
            }
            Method::PlainDateTimeValueOf => Err(Error::new(
                ErrorKind::Type,
                "cannot convert a PlainDateTime to a primitive value",
            )
            .into()),
            Method::PlainDateTimeCompare => {
                let left = arguments.first().cloned().unwrap_or(Value::Undefined);
                let right = arguments.get(1).cloned().unwrap_or(Value::Undefined);
                let left = self.to_plain_date_time(left)?;
                let right = self.to_plain_date_time(right)?;
                Ok(Value::Number(match left.cmp(&right) {
                    std::cmp::Ordering::Less => -1.0,
                    std::cmp::Ordering::Equal => 0.0,
                    std::cmp::Ordering::Greater => 1.0,
                }))
            }
            Method::PlainDateTimeAdd | Method::PlainDateTimeSubtract => {
                let (date, time) = self.plain_date_time_receiver(receiver)?;
                let value = arguments.into_iter().next().unwrap_or(Value::Undefined);
                let duration = self.to_duration(value)?;
                let sign = if matches!(method, Method::PlainDateTimeSubtract) {
                    -1
                } else {
                    1
                };
                let date = add_calendar_units(date, &duration, sign);
                let (time, days) = apply_time_duration(time, &duration, sign)?;
                let date = add_days(date, days);
                self.temporal_plain_date_time(date, time)
            }
            Method::PlainDateTimeField(field) => {
                let (date, time) = self.plain_date_time_receiver(receiver)?;
                Ok(match field {
                    DateTimeField::Year => Value::Number(f64::from(date.0)),
                    DateTimeField::Month => Value::Number(f64::from(date.1)),
                    DateTimeField::MonthCode => {
                        Value::String(format!("M{:02}", date.1).as_str().into())
                    }
                    DateTimeField::Day => Value::Number(f64::from(date.2)),
                    DateTimeField::DayOfWeek => {
                        let days = days_from_civil(date.0, date.1, date.2);
                        Value::Number(((days + 3).rem_euclid(7) as f64) + 1.0)
                    }
                    DateTimeField::DayOfYear => {
                        let start = days_from_civil(date.0, 1, 1);
                        Value::Number((days_from_civil(date.0, date.1, date.2) - start + 1) as f64)
                    }
                    DateTimeField::DaysInMonth => {
                        Value::Number(f64::from(days_in_month(date.0, date.1)))
                    }
                    DateTimeField::DaysInYear => {
                        Value::Number(if is_leap_year(date.0) { 366.0 } else { 365.0 })
                    }
                    DateTimeField::CalendarId => Value::String("iso8601".into()),
                    DateTimeField::Hour => Value::Number(f64::from(time.0)),
                    DateTimeField::Minute => Value::Number(f64::from(time.1)),
                    DateTimeField::Second => Value::Number(f64::from(time.2)),
                    DateTimeField::Millisecond => Value::Number(f64::from(time.3)),
                    DateTimeField::Microsecond => Value::Number(f64::from(time.4)),
                    DateTimeField::Nanosecond => Value::Number(f64::from(time.5)),
                })
            }
            Method::PlainDateTimeToPlainDate => {
                let (date, _) = self.plain_date_time_receiver(receiver)?;
                self.temporal_plain_date(date.0, date.1, date.2)
            }
            Method::PlainDateTimeToPlainTime => {
                let (_, time) = self.plain_date_time_receiver(receiver)?;
                self.temporal_plain_time(time.0, time.1, time.2, time.3, time.4, time.5)
            }
            Method::PlainTimeField(field) => {
                let time = self.plain_time_receiver(receiver)?;
                Ok(match field {
                    TimeField::Hour => Value::Number(f64::from(time.0)),
                    TimeField::Minute => Value::Number(f64::from(time.1)),
                    TimeField::Second => Value::Number(f64::from(time.2)),
                    TimeField::Millisecond => Value::Number(f64::from(time.3)),
                    TimeField::Microsecond => Value::Number(f64::from(time.4)),
                    TimeField::Nanosecond => Value::Number(f64::from(time.5)),
                })
            }
        }
    }

    fn temporal_instant(&mut self, nanos: i128) -> RuntimeResult<Value> {
        self.temporal_object(TemporalValue::Instant(nanos))
    }

    fn temporal_duration(&mut self, duration: Duration) -> RuntimeResult<Value> {
        self.temporal_object(TemporalValue::Duration(duration))
    }

    fn temporal_plain_date(&mut self, year: i32, month: u8, day: u8) -> RuntimeResult<Value> {
        self.temporal_object(TemporalValue::PlainDate { year, month, day })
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

    fn temporal_plain_time_from_nanos(&mut self, nanos_of_day: i128) -> RuntimeResult<Value> {
        let total = i64::try_from(nanos_of_day).unwrap_or(0);
        let millisecond = (total / 1_000_000) % 1_000;
        let microsecond = (total / 1_000) % 1_000;
        let nanosecond = total % 1_000;
        self.temporal_plain_time(
            (total / 3_600_000_000_000) as u8,
            ((total / 60_000_000_000) % 60) as u8,
            ((total / 1_000_000_000) % 60) as u8,
            millisecond as u16,
            microsecond as u16,
            nanosecond as u16,
        )
    }

    fn temporal_object(&mut self, value: TemporalValue) -> RuntimeResult<Value> {
        let prototype = match &value {
            TemporalValue::Instant(_) => self.temporal_instant_prototype,
            TemporalValue::Duration(_) => self.temporal_duration_prototype,
            TemporalValue::PlainDate { .. } => self.temporal_plain_date_prototype,
            TemporalValue::PlainTime { .. } => self.temporal_plain_time_prototype,
            TemporalValue::PlainDateTime { .. } => self.temporal_plain_date_time_prototype,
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

    fn plain_date_receiver(&mut self, value: Value) -> RuntimeResult<(i32, u8, u8)> {
        match self.temporal_receiver(&value)? {
            TemporalValue::PlainDate { year, month, day } => Ok((*year, *month, *day)),
            _ => Err(Error::new(ErrorKind::Type, "receiver is not a Temporal.PlainDate").into()),
        }
    }

    fn plain_date_time_receiver(
        &mut self,
        value: Value,
    ) -> RuntimeResult<((i32, u8, u8), (u8, u8, u8, u16, u16, u16))> {
        match self.temporal_receiver(&value)? {
            TemporalValue::PlainDateTime {
                year,
                month,
                day,
                hour,
                minute,
                second,
                millisecond,
                microsecond,
                nanosecond,
            } => Ok((
                (*year, *month, *day),
                (
                    *hour,
                    *minute,
                    *second,
                    *millisecond,
                    *microsecond,
                    *nanosecond,
                ),
            )),
            _ => {
                Err(Error::new(ErrorKind::Type, "receiver is not a Temporal.PlainDateTime").into())
            }
        }
    }

    fn to_plain_date_time(
        &mut self,
        value: Value,
    ) -> RuntimeResult<((i32, u8, u8), (u8, u8, u8, u16, u16, u16))> {
        if let Value::Object(id) = &value
            && let ObjectKind::Temporal(temporal) = &self.objects[id.0].kind
            && let TemporalValue::PlainDateTime {
                year,
                month,
                day,
                hour,
                minute,
                second,
                millisecond,
                microsecond,
                nanosecond,
            } = &**temporal
        {
            return Ok((
                (*year, *month, *day),
                (
                    *hour,
                    *minute,
                    *second,
                    *millisecond,
                    *microsecond,
                    *nanosecond,
                ),
            ));
        }
        let text = match &value {
            Value::String(text) => Some(text.to_string_lossy()),
            Value::Object(_) => {
                let primitive = self.normalized(value.clone(), true)?;
                match primitive {
                    Value::String(text) => Some(text.to_string_lossy()),
                    _ => None,
                }
            }
            _ => None,
        };
        if let Some(text) = text {
            let (date_part, time_part) = text.split_once('T').unwrap_or((&text, ""));
            let date = parse_date(date_part).ok_or_else(|| {
                Error::new(ErrorKind::Range, "invalid Temporal.PlainDateTime string")
            })?;
            let time = if time_part.is_empty() {
                (0, 0, 0, 0, 0, 0)
            } else {
                parse_time(time_part).ok_or_else(|| {
                    Error::new(ErrorKind::Range, "invalid Temporal.PlainDateTime string")
                })?
            };
            return Ok((date, time));
        }
        if let Value::Object(_) = &value {
            let year = self.read_property(&value, &"year".into())?;
            if !year.nullish() {
                let year = self.as_number(year)? as i32;
                let month = self.read_property(&value, &"month".into())?;
                let month = self.as_number(month)? as u8;
                let day = self.read_property(&value, &"day".into())?;
                let day = self.as_number(day)? as u8;
                let mut time = [0.0f64; 6];
                for (index, name) in [
                    "hour",
                    "minute",
                    "second",
                    "millisecond",
                    "microsecond",
                    "nanosecond",
                ]
                .into_iter()
                .enumerate()
                {
                    let field = self.read_property(&value, &name.into())?;
                    if !field.nullish() {
                        time[index] = self.as_number(field)?;
                    }
                }
                let date = check_date(year, month, day)
                    .ok_or_else(|| Error::new(ErrorKind::Range, "invalid date fields"))?;
                return Ok((
                    date,
                    (
                        time[0] as u8,
                        time[1] as u8,
                        time[2] as u8,
                        time[3] as u16,
                        time[4] as u16,
                        time[5] as u16,
                    ),
                ));
            }
        }
        Err(Error::new(
            ErrorKind::Type,
            "cannot convert the value to a Temporal.PlainDateTime",
        )
        .into())
    }

    fn temporal_plain_date_time(
        &mut self,
        date: (i32, u8, u8),
        time: (u8, u8, u8, u16, u16, u16),
    ) -> RuntimeResult<Value> {
        self.temporal_object(TemporalValue::PlainDateTime {
            year: date.0,
            month: date.1,
            day: date.2,
            hour: time.0,
            minute: time.1,
            second: time.2,
            millisecond: time.3,
            microsecond: time.4,
            nanosecond: time.5,
        })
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
                if let ObjectKind::Temporal(temporal) = &self.objects[id.0].kind
                    && let TemporalValue::Instant(nanos) = &**temporal
                {
                    return Ok(*nanos);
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

    fn to_duration(&mut self, value: Value) -> RuntimeResult<Duration> {
        match &value {
            Value::Object(id) => {
                if let ObjectKind::Temporal(temporal) = &self.objects[id.0].kind
                    && let TemporalValue::Duration(duration) = &**temporal
                {
                    return Ok(duration.clone());
                }
                let mut values = [0i128; 10];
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
                    let number = self.as_number(field)?;
                    if !number.is_finite() || number.fract() != 0.0 {
                        return Err(Error::new(
                            ErrorKind::Range,
                            "duration fields must be integers",
                        )
                        .into());
                    }
                    // Bound each field before narrowing or scaling. is_valid checks
                    // the exact combined duration below.
                    let storage_limit = if index < 7 {
                        i64::MAX as f64
                    } else {
                        DURATION_NANOS_LIMIT as f64
                    };
                    if number.abs() >= storage_limit {
                        return Err(Error::new(
                            ErrorKind::Range,
                            "duration exceeds the supported range",
                        )
                        .into());
                    }
                    values[index] = number as i128;
                }
                if present {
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
                    return if duration.is_valid() {
                        Ok(duration)
                    } else {
                        Err(Error::new(ErrorKind::Range, "invalid duration").into())
                    };
                }
                return Err(Error::new(ErrorKind::Type, "missing duration fields").into());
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

    fn to_plain_date(&mut self, value: Value) -> RuntimeResult<(i32, u8, u8)> {
        match &value {
            Value::Object(id) => {
                if let ObjectKind::Temporal(temporal) = &self.objects[id.0].kind
                    && let TemporalValue::PlainDate { year, month, day } = &**temporal
                {
                    return Ok((*year, *month, *day));
                }
                let year = self.read_property(&value, &"year".into())?;
                if !year.nullish() {
                    let month = self.read_property(&value, &"month".into())?;
                    let day = self.read_property(&value, &"day".into())?;
                    let year = self.as_number(year)? as i32;
                    let month = self.as_number(month)? as u8;
                    let day = self.as_number(day)? as u8;
                    if !(1..=12).contains(&month) || day < 1 || day > days_in_month(year, month) {
                        return Err(Error::new(ErrorKind::Range, "invalid date fields").into());
                    }
                    return Ok((year, month, day));
                }
                let primitive = self.normalized(value, true)?;
                if let Value::String(text) = primitive {
                    return parse_date(&text.to_string_lossy()).ok_or_else(|| {
                        Error::new(ErrorKind::Range, "invalid Temporal.PlainDate string").into()
                    });
                }
            }
            Value::String(text) => {
                return parse_date(&text.to_string_lossy()).ok_or_else(|| {
                    Error::new(ErrorKind::Range, "invalid Temporal.PlainDate string").into()
                });
            }
            _ => {}
        }
        Err(Error::new(
            ErrorKind::Type,
            "cannot convert the value to a Temporal.PlainDate",
        )
        .into())
    }

    fn to_plain_time(&mut self, value: Value) -> RuntimeResult<(u8, u8, u8, u16, u16, u16)> {
        match &value {
            Value::Object(id) => {
                if let ObjectKind::Temporal(temporal) = &self.objects[id.0].kind
                    && let TemporalValue::PlainTime {
                        hour,
                        minute,
                        second,
                        millisecond,
                        microsecond,
                        nanosecond,
                    } = &**temporal
                {
                    return Ok((
                        *hour,
                        *minute,
                        *second,
                        *millisecond,
                        *microsecond,
                        *nanosecond,
                    ));
                }
                let mut fields = [None; 6];
                let mut present = false;
                for (index, name) in [
                    "hour",
                    "minute",
                    "second",
                    "millisecond",
                    "microsecond",
                    "nanosecond",
                ]
                .into_iter()
                .enumerate()
                {
                    let field = self.read_property(&value, &name.into())?;
                    if field.nullish() {
                        continue;
                    }
                    present = true;
                    fields[index] = Some(self.as_number(field)?);
                }
                if present {
                    let value = |index: usize| fields[index].unwrap_or(0.0);
                    return Ok((
                        value(0) as u8,
                        value(1) as u8,
                        value(2) as u8,
                        value(3) as u16,
                        value(4) as u16,
                        value(5) as u16,
                    ));
                }
                let primitive = self.normalized(value, true)?;
                if let Value::String(text) = primitive {
                    return parse_time(&text.to_string_lossy()).ok_or_else(|| {
                        Error::new(ErrorKind::Range, "invalid Temporal.PlainTime string").into()
                    });
                }
            }
            Value::String(text) => {
                return parse_time(&text.to_string_lossy()).ok_or_else(|| {
                    Error::new(ErrorKind::Range, "invalid Temporal.PlainTime string").into()
                });
            }
            _ => {}
        }
        Err(Error::new(
            ErrorKind::Type,
            "cannot convert the value to a Temporal.PlainTime",
        )
        .into())
    }

    fn local_date(&mut self, nanos: i128) -> (i32, u8, u8) {
        let local = nanos + i128::from(self.local_offset_seconds(nanos)) * NANOS_PER_SECOND;
        let days = local.div_euclid(NANOS_PER_DAY);
        civil_from_days(i64::try_from(days).unwrap_or(0))
    }

    fn local_nanos_of_day(&mut self, nanos: i128) -> i128 {
        let local = nanos + i128::from(self.local_offset_seconds(nanos)) * NANOS_PER_SECOND;
        local.rem_euclid(NANOS_PER_DAY)
    }

    fn local_offset_seconds(&mut self, nanos: i128) -> i32 {
        let seconds = i64::try_from(nanos.div_euclid(NANOS_PER_SECOND)).unwrap_or(0);
        let Ok(date) = OffsetDateTime::from_unix_timestamp(seconds) else {
            return 0;
        };
        super::date::local_offset(date, None).whole_seconds()
    }
}

fn apply_date_duration(
    date: (i32, u8, u8),
    duration: &Duration,
    sign: i64,
) -> RuntimeResult<(i32, u8, u8)> {
    if duration.hours != 0
        || duration.minutes != 0
        || duration.seconds != 0
        || duration.milliseconds != 0
        || duration.microseconds != 0
        || duration.nanoseconds != 0
    {
        return Err(
            Error::new(ErrorKind::Range, "calendar units cannot include time units").into(),
        );
    }
    Ok(add_calendar_units(date, duration, sign))
}

fn add_calendar_units(date: (i32, u8, u8), duration: &Duration, sign: i64) -> (i32, u8, u8) {
    let months = (duration.years * 12 + duration.months) * sign;
    let total = i64::from(date.0) * 12 + i64::from(date.1) - 1 + months;
    let year = total.div_euclid(12) as i32;
    let month = (total.rem_euclid(12) + 1) as u8;
    let day = date.2.min(days_in_month(year, month));
    let days = (duration.days + duration.weeks * 7) * sign;
    add_days((year, month, day), days)
}

fn add_days(date: (i32, u8, u8), days: i64) -> (i32, u8, u8) {
    if days == 0 {
        return date;
    }
    let shifted = days_from_civil(date.0, date.1, date.2) + days;
    civil_from_days(shifted)
}

fn apply_time_duration(
    time: (u8, u8, u8, u16, u16, u16),
    duration: &Duration,
    sign: i64,
) -> RuntimeResult<((u8, u8, u8, u16, u16, u16), i64)> {
    let current = i128::from(time.0) * 3_600 * NANOS_PER_SECOND
        + i128::from(time.1) * 60 * NANOS_PER_SECOND
        + i128::from(time.2) * NANOS_PER_SECOND
        + i128::from(time.3) * 1_000_000
        + i128::from(time.4) * 1_000
        + i128::from(time.5);
    let total = current + duration.time_nanoseconds() * i128::from(sign);
    let days = i64::try_from(total.div_euclid(NANOS_PER_DAY))
        .map_err(|_| Error::new(ErrorKind::Range, "duration exceeds the supported range"))?;
    Ok((plain_time_from_nanos(total.rem_euclid(NANOS_PER_DAY)), days))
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

fn now_nanoseconds() -> i128 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(elapsed) => elapsed.as_nanos() as i128,
        Err(error) => -(error.duration().as_nanos() as i128),
    }
}

fn system_time_zone() -> String {
    match std::env::var("TZ") {
        Ok(zone) if !zone.is_empty() && !zone.starts_with(':') => zone,
        _ => "UTC".to_owned(),
    }
}

fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

fn days_from_civil(year: i32, month: u8, day: u8) -> i64 {
    let year = i64::from(year) - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month = i64::from(month);
    let day = i64::from(day);
    let day_of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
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
    let seconds = nanos.div_euclid(NANOS_PER_SECOND);
    let fraction = nanos.rem_euclid(NANOS_PER_SECOND) as i64;
    let days = seconds.div_euclid(86_400);
    let seconds_of_day = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(i64::try_from(days).unwrap_or(0));
    let hour = seconds_of_day / 3_600;
    let minute = (seconds_of_day % 3_600) / 60;
    let second = seconds_of_day % 60;
    format!(
        "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}{}Z",
        fraction_suffix(fraction)
    )
}

fn fraction_suffix(fraction: i64) -> String {
    if fraction == 0 {
        return String::new();
    }
    if fraction % 1_000_000 == 0 {
        format!(".{:03}", fraction / 1_000_000)
    } else if fraction % 1_000 == 0 {
        format!(".{:06}", fraction / 1_000)
    } else {
        format!(".{fraction:09}")
    }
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

fn parse_date(text: &str) -> Option<(i32, u8, u8)> {
    let text = text.trim();
    let (date_part, _) = text.split_once('T').unwrap_or((text, ""));
    let date_part = date_part.trim();
    if let Some(rest) = date_part.strip_prefix('+') {
        return parse_extended_date(rest, 6, false);
    }
    if let Some(rest) = date_part.strip_prefix('-') {
        return parse_extended_date(rest, 6, true);
    }
    if date_part.len() == 10 {
        let year: i32 = date_part.get(0..4)?.parse().ok()?;
        let month: u8 = date_part.get(5..7)?.parse().ok()?;
        let day: u8 = date_part.get(8..10)?.parse().ok()?;
        return check_date(year, month, day);
    }
    if date_part.len() == 8 {
        let year: i32 = date_part.get(0..4)?.parse().ok()?;
        let month: u8 = date_part.get(4..6)?.parse().ok()?;
        let day: u8 = date_part.get(6..8)?.parse().ok()?;
        return check_date(year, month, day);
    }
    None
}

fn parse_extended_date(rest: &str, digits: usize, negative: bool) -> Option<(i32, u8, u8)> {
    if rest.len() < digits + 6 {
        return None;
    }
    let year: i32 = rest.get(0..digits)?.parse().ok()?;
    let month: u8 = rest.get(digits + 1..digits + 3)?.parse().ok()?;
    let day: u8 = rest.get(digits + 4..digits + 6)?.parse().ok()?;
    check_date(if negative { -year } else { year }, month, day)
}

fn check_date(year: i32, month: u8, day: u8) -> Option<(i32, u8, u8)> {
    if !(1..=12).contains(&month) || day < 1 || day > days_in_month(year, month) {
        return None;
    }
    Some((year, month, day))
}

fn parse_time(text: &str) -> Option<(u8, u8, u8, u16, u16, u16)> {
    let text = text.trim();
    let time_part = match text.split_once('T') {
        Some((_, time)) => time,
        None => text,
    };
    let time_part = time_part.trim_end_matches('Z');
    let clock = match time_part.find(['+', '-']) {
        Some(index) => &time_part[..index],
        None => time_part,
    };
    let mut parts = clock.split(':');
    let hour: u8 = parts.next()?.parse().ok()?;
    let minute: u8 = parts.next()?.parse().ok()?;
    let second_part = parts.next().unwrap_or("0");
    let (second, fraction) = match second_part.split_once('.') {
        Some((second, fraction)) => (second.parse().ok()?, Some(fraction)),
        None => (second_part.parse().ok()?, None),
    };
    if hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let nanos = fraction
        .map(|digits| {
            let digits: String = digits.chars().take(9).collect();
            let value: i64 = digits.parse().ok()?;
            Some(value * 10i64.pow(9 - digits.len() as u32))
        })
        .unwrap_or(Some(0))?;
    Some((
        hour,
        minute,
        second,
        (nanos / 1_000_000) as u16,
        ((nanos / 1_000) % 1_000) as u16,
        (nanos % 1_000) as u16,
    ))
}

fn parse_instant(text: &str) -> Option<i128> {
    let text = text.trim();
    let text = match text.find('[') {
        Some(index) => &text[..index],
        None => text,
    };
    let (date_part, time_part) = text.split_once('T')?;
    let date = parse_date(date_part)?;
    let (clock, offset) = split_offset(time_part)?;
    let time = parse_time(clock)?;
    let nanos = i128::from(time.0) * 3_600 * NANOS_PER_SECOND
        + i128::from(time.1) * 60 * NANOS_PER_SECOND
        + i128::from(time.2) * NANOS_PER_SECOND
        + i128::from(time.3) * 1_000_000
        + i128::from(time.4) * 1_000
        + i128::from(time.5);
    let days = days_from_civil(date.0, date.1, date.2);
    Some(i128::from(days) * NANOS_PER_DAY + nanos - i128::from(offset) * NANOS_PER_SECOND)
}

/// Splits a time string into the clock part and its UTC offset in seconds.
/// An offset (`Z` or `±HH:MM`) is required for an instant string.
fn split_offset(text: &str) -> Option<(&str, i32)> {
    let text = text.trim();
    if let Some(clock) = text.strip_suffix('Z').or_else(|| text.strip_suffix('z')) {
        return Some((clock, 0));
    }
    let index = text.rfind(['+', '-'])?;
    let (clock, offset) = text.split_at(index);
    let negative = offset.starts_with('-');
    let body = &offset[1..];
    let (hours, minutes) = match body.split_once(':') {
        Some((hours, minutes)) => (hours, minutes),
        None if body.len() == 4 => (&body[..2], &body[2..]),
        None if body.len() == 2 => (body, "0"),
        None => return None,
    };
    let hours: i32 = hours.parse().ok()?;
    let minutes: i32 = minutes.parse().ok()?;
    if minutes > 59 {
        return None;
    }
    let seconds = hours * 3_600 + minutes * 60;
    Some((clock, if negative { -seconds } else { seconds }))
}

fn parse_duration(text: &str) -> Option<Duration> {
    let text = text.trim();
    if text == "PT0S" || text == "P0D" {
        return Some(Duration::default());
    }
    let negative = text.starts_with('-');
    let body = text.trim_start_matches(|ch| ch == '-' || ch == '+');
    let mut chars = body.chars().peekable();
    if chars.next()? != 'P' {
        return None;
    }
    let mut duration = Duration::default();
    let mut in_time = false;
    let mut number = String::new();
    for ch in chars {
        if ch.is_ascii_digit() {
            number.push(ch);
            continue;
        }
        if ch == 'T' {
            in_time = true;
            continue;
        }
        let value: i64 = number.parse().ok()?;
        number.clear();
        match (ch, in_time) {
            ('Y', false) => duration.years = value,
            ('M', false) => duration.months = value,
            ('W', false) => duration.weeks = value,
            ('D', false) => duration.days = value,
            ('H', true) => duration.hours = value,
            ('M', true) => duration.minutes = value,
            ('S', true) => duration.seconds = value,
            _ => return None,
        }
    }
    if !number.is_empty() {
        return None;
    }
    if negative {
        duration = duration.negated();
    }
    duration.is_valid().then_some(duration)
}
