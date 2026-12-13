//! Partial dates retain both the calendar and the ISO reference date.
use super::*;
use temporal_rs::{
    PlainMonthDay, PlainYearMonth,
    options::{DisplayCalendar, Overflow},
    partial::{PartialDate, PartialYearMonth},
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::js::runtime) enum Partial {
    YearMonth,
    MonthDay,
}
#[derive(Clone, Copy, Debug)]
pub(in crate::js::runtime) enum PartialMethod {
    From,
    FromDate,
    FromDateTime,
    Compare,
    Field(DateField),
    String,
    Json,
    Equals,
    ValueOf,
    ToDate,
    Add,
    Subtract,
    Until,
    Since,
    With,
}

impl Realm {
    pub(super) fn install_partial_dates(&mut self, parent: ObjectId) -> RuntimeResult<()> {
        use PartialMethod as Op;
        for kind in [Partial::YearMonth, Partial::MonthDay] {
            let op = |method| Method::Partial(kind, method);
            let mut statics = vec![("from", 1, op(Op::From))];
            let mut methods = vec![
                ("toString", 0, op(Op::String)),
                ("toJSON", 0, op(Op::Json)),
                ("toLocaleString", 0, op(Op::Json)),
                ("equals", 1, op(Op::Equals)),
                ("valueOf", 0, op(Op::ValueOf)),
                ("toPlainDate", 1, op(Op::ToDate)),
                ("with", 1, op(Op::With)),
            ];
            let mut fields = vec![
                ("calendarId", DateField::CalendarId),
                ("monthCode", DateField::MonthCode),
            ];
            if kind == Partial::YearMonth {
                statics.push(("compare", 2, op(Op::Compare)));
                methods.extend([
                    ("until", 1, op(Op::Until)),
                    ("since", 1, op(Op::Since)),
                    ("add", 1, op(Op::Add)),
                    ("subtract", 1, op(Op::Subtract)),
                ]);
                fields.extend([
                    ("era", DateField::Era),
                    ("eraYear", DateField::EraYear),
                    ("year", DateField::Year),
                    ("month", DateField::Month),
                    ("daysInMonth", DateField::DaysInMonth),
                    ("daysInYear", DateField::DaysInYear),
                    ("inLeapYear", DateField::InLeapYear),
                    ("monthsInYear", DateField::MonthsInYear),
                ]);
            } else {
                fields.push(("day", DateField::Day));
            }
            let prototype = self.install_temporal_namespace(
                parent,
                Constructor::Partial(kind),
                &statics,
                &methods,
                &[],
            )?;
            for (name, field) in fields {
                self.install_temporal_getter(prototype, name, op(Op::Field(field)));
            }
        }
        Ok(())
    }

    pub(super) fn construct_partial(
        &mut self,
        kind: Partial,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let mut args = args.into_iter();
        let a = self.temporal_integer(args.next().unwrap_or(Value::Undefined))?;
        let b = self.temporal_integer(args.next().unwrap_or(Value::Undefined))?;
        let calendar = calendar::id(args.next().unwrap_or(Value::Undefined))?;
        let reference = match args.next() {
            None | Some(Value::Undefined) => None,
            Some(v) => Some(self.temporal_integer(v)?),
        };
        let byte =
            |i| u8::try_from(i).map_err(|_| Error::new(ErrorKind::Range, "invalid date field"));
        let value = match kind {
            Partial::YearMonth => TemporalValue::YearMonth(date_result(PlainYearMonth::try_new(
                a,
                byte(b)?,
                reference.map(byte).transpose()?,
                calendar,
            ))?),
            Partial::MonthDay => {
                TemporalValue::MonthDay(date_result(PlainMonthDay::new_with_overflow(
                    byte(a)?,
                    byte(b)?,
                    calendar,
                    Overflow::Reject,
                    reference,
                ))?)
            }
        };
        self.temporal_object(value)
    }

    fn partial_input(
        &mut self,
        kind: Partial,
        value: Value,
        options: &Value,
    ) -> RuntimeResult<TemporalValue> {
        use TemporalValue::{MonthDay, YearMonth};
        let result = match value {
            Value::String(ref s) => {
                let text = s.to_string_lossy();
                calendar::check_annotations(&text)?;
                match kind {
                    Partial::YearMonth => {
                        YearMonth(date_result(PlainYearMonth::from_utf8(text.as_bytes()))?)
                    }
                    Partial::MonthDay => {
                        MonthDay(date_result(PlainMonthDay::from_utf8(text.as_bytes()))?)
                    }
                }
            }
            Value::Object(id) => {
                if let ObjectKind::Temporal(t) = &self.objects[id.0].kind {
                    let result = match (&**t, kind) {
                        (YearMonth(d), Partial::YearMonth) => Some(YearMonth(d.clone())),
                        (MonthDay(d), Partial::MonthDay) => Some(MonthDay(d.clone())),
                        _ => None,
                    };
                    if let Some(result) = result {
                        self.calendar_overflow(options)?;
                        return Ok(result);
                    }
                }
                let calendar = calendar::id_from_bag(self, &value)?;
                let fields = self
                    .calendar_fields(
                        &value,
                        &calendar,
                        if kind == Partial::YearMonth {
                            FieldSet::YearMonth
                        } else {
                            FieldSet::Date
                        },
                    )?
                    .0
                    .calendar_fields;
                let overflow = Some(self.calendar_overflow(options)?);
                return Ok(match kind {
                    Partial::YearMonth => {
                        let mut partial = PartialYearMonth::default();
                        partial.calendar = calendar;
                        partial.calendar_fields = fields.into();
                        YearMonth(date_result(PlainYearMonth::from_partial(
                            partial, overflow,
                        ))?)
                    }
                    Partial::MonthDay => {
                        let mut partial = PartialDate::default();
                        partial.calendar = calendar;
                        partial.calendar_fields = fields;
                        MonthDay(date_result(PlainMonthDay::from_partial(partial, overflow))?)
                    }
                });
            }
            _ => return Err(Error::new(ErrorKind::Type, "expected a partial date").into()),
        };
        self.calendar_overflow(options)?;
        Ok(result)
    }

    pub(super) fn partial_native(
        &mut self,
        kind: Partial,
        op: PartialMethod,
        receiver: Value,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        use PartialMethod as Op;
        use TemporalValue::{MonthDay, YearMonth};
        let mut args = args.into_iter();
        let arg = args.next().unwrap_or(Value::Undefined);
        let options = args.next().unwrap_or(Value::Undefined);
        let invalid = || Error::new(ErrorKind::Type, "invalid partial date receiver");
        let result = match op {
            Op::From => self.partial_input(kind, arg, &options)?,
            Op::FromDate | Op::FromDateTime => {
                let d = if matches!(op, Op::FromDate) {
                    self.plain_date_value(receiver)?
                } else {
                    self.plain_datetime_value(receiver)?.to_plain_date()
                };
                match kind {
                    Partial::YearMonth => YearMonth(date_result(d.to_plain_year_month())?),
                    Partial::MonthDay => MonthDay(date_result(d.to_plain_month_day())?),
                }
            }
            Op::Compare => {
                let YearMonth(a) = self.partial_input(kind, arg, &Value::Undefined)? else {
                    return Err(invalid().into());
                };
                let YearMonth(b) = self.partial_input(kind, options, &Value::Undefined)? else {
                    return Err(invalid().into());
                };
                return Ok(Value::Number(a.compare_iso(&b) as i8 as f64));
            }
            _ => {
                let d = self.temporal_receiver(&receiver)?.clone();
                let cal = match (&d, kind) {
                    (YearMonth(d), Partial::YearMonth) => d.calendar(),
                    (MonthDay(d), Partial::MonthDay) => d.calendar(),
                    _ => return Err(invalid().into()),
                };
                match op {
                    Op::String | Op::Json => {
                        let display = if matches!(op, Op::Json) {
                            DisplayCalendar::Auto
                        } else {
                            self.calendar_display(&arg)?
                        };
                        let text = match d {
                            YearMonth(d) => d.to_ixdtf_string(display),
                            MonthDay(d) => d.to_ixdtf_string(display),
                            _ => unreachable!(),
                        };
                        return Ok(Value::String(text.as_str().into()));
                    }
                    Op::Field(f) => {
                        use DateField::*;
                        return Ok(match (&d, f) {
                            (_, CalendarId) => Value::String(cal.identifier().into()),
                            (YearMonth(d), Era) => d
                                .era()
                                .map_or(Value::Undefined, |e| Value::String(e.as_str().into())),
                            (YearMonth(d), EraYear) => d
                                .era_year()
                                .map_or(Value::Undefined, |y| Value::Number(y.into())),
                            (YearMonth(d), Year) => Value::Number(d.year().into()),
                            (YearMonth(d), Month) => Value::Number(d.month().into()),
                            (YearMonth(d), DaysInYear) => Value::Number(d.days_in_year().into()),
                            (YearMonth(d), DaysInMonth) => Value::Number(d.days_in_month().into()),
                            (YearMonth(d), MonthsInYear) => {
                                Value::Number(d.months_in_year().into())
                            }
                            (YearMonth(d), InLeapYear) => Value::Boolean(d.in_leap_year()),
                            (YearMonth(d), MonthCode) => {
                                Value::String(d.month_code().as_str().into())
                            }
                            (MonthDay(d), MonthCode) => {
                                Value::String(d.month_code().as_str().into())
                            }
                            (MonthDay(d), Day) => Value::Number(d.day().into()),
                            _ => return Err(invalid().into()),
                        });
                    }
                    Op::Equals => {
                        let other = self.partial_input(kind, arg, &Value::Undefined)?;
                        return Ok(Value::Boolean(match (d, other) {
                            (YearMonth(a), YearMonth(b)) => a == b,
                            (MonthDay(a), MonthDay(b)) => a == b,
                            _ => false,
                        }));
                    }
                    Op::ToDate | Op::With => {
                        if matches!(op, Op::With) {
                            self.check_calendar_patch(&arg)?;
                        }
                        if !matches!(arg, Value::Object(_)) {
                            return Err(invalid().into());
                        }
                        let set = match (&d, op) {
                            (YearMonth(_), Op::ToDate) => FieldSet::Day,
                            (MonthDay(_), Op::ToDate) => FieldSet::Year,
                            (YearMonth(_), _) => FieldSet::YearMonth,
                            _ => FieldSet::Date,
                        };
                        let fields = self.calendar_fields(&arg, cal, set)?.0.calendar_fields;
                        if matches!(op, Op::ToDate) {
                            let date = match d {
                                MonthDay(d) => d.to_plain_date(Some(fields)),
                                YearMonth(d) => d.to_plain_date(Some(fields)),
                                _ => unreachable!(),
                            };
                            return self
                                .temporal_object(TemporalValue::PlainDate(date_result(date)?));
                        }
                        let overflow = Some(self.calendar_overflow(&options)?);
                        match d {
                            YearMonth(d) => {
                                YearMonth(date_result(d.with(fields.into(), overflow))?)
                            }
                            MonthDay(d) => MonthDay(date_result(d.with(fields, overflow))?),
                            _ => unreachable!(),
                        }
                    }
                    Op::Until | Op::Since => {
                        let YearMonth(d) = d else {
                            return Err(invalid().into());
                        };
                        let YearMonth(other) = self.partial_input(kind, arg, &Value::Undefined)?
                        else {
                            return Err(invalid().into());
                        };
                        let settings = self.difference_options(&options)?;
                        let diff = if matches!(op, Op::Since) {
                            d.since(&other, settings)
                        } else {
                            d.until(&other, settings)
                        };
                        return self.calendar_difference(date_result(diff)?);
                    }
                    Op::Add | Op::Subtract => {
                        let YearMonth(d) = d else {
                            return Err(invalid().into());
                        };
                        let dur = self.duration_for_calendar(arg)?;
                        let overflow = self.calendar_overflow(&options)?;
                        YearMonth(date_result(if matches!(op, Op::Subtract) {
                            d.subtract(&dur, overflow)
                        } else {
                            d.add(&dur, overflow)
                        })?)
                    }
                    _ => return Err(invalid().into()),
                }
            }
        };
        self.temporal_object(result)
    }
}
