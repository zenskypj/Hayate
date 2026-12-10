use hayate::js::{Limits, Realm, Value};

fn check(source: &str) -> Value {
    Realm::new(Limits::default()).evaluate(source).unwrap()
}

#[test]
fn temporal_instant_round_trips_and_compares() {
    assert_eq!(
        check(
            r#"
        const epoch = Temporal.Instant.fromEpochMilliseconds(0);
        const later = Temporal.Instant.from('2024-01-15T12:34:56.789Z');
        const shifted = later.add(Temporal.Duration.from({hours: 1}));
        epoch.toString() === '1970-01-01T00:00:00Z' &&
            epoch.epochMilliseconds === 0 && epoch.epochNanoseconds === 0n &&
            later.epochMilliseconds === 1705322096789 &&
            later.epochNanoseconds === 1705322096789000000n &&
            Temporal.Instant.compare(epoch, later) === -1 &&
            later.equals(Temporal.Instant.from('2024-01-15T12:34:56.789Z')) &&
            shifted.toString() === '2024-01-15T13:34:56.789Z' &&
            Temporal.Instant.fromEpochMilliseconds(-1).toString() === '1969-12-31T23:59:59.999Z' &&
            typeof Temporal.Now.instant().epochNanoseconds === 'bigint' &&
            Temporal.Now.epochMilliseconds() > 0 &&
            typeof Temporal.Now.timeZoneId() === 'string'
        "#,
        ),
        Value::Boolean(true)
    );
}

#[test]
fn temporal_duration_and_plain_values_use_the_iso_calendar() {
    assert_eq!(
        check(
            r#"
        const duration = Temporal.Duration.from({hours: 1, minutes: 30});
        const date = Temporal.PlainDate.from('2024-02-29');
        const time = Temporal.PlainTime.from('13:45:30.5');
        const errors = [];
        for (const use of [
            () => Temporal.Now.instant().valueOf(),
            () => Temporal.PlainDate.from('2023-02-29'),
        ]) {
            try { use(); errors.push('none'); } catch (error) { errors.push(error.name); }
        }
        duration.toString() === 'PT1H30M' && duration.hours === 1 && duration.minutes === 30 &&
            duration.sign === 1 && duration.blank === false &&
            duration.negated().toString() === '-PT1H30M' &&
            Temporal.Duration.from('P1DT2H').days === 1 &&
            date.toString() === '2024-02-29' && date.year === 2024 && date.month === 2 &&
            date.monthCode === 'M02' && date.day === 29 && date.dayOfWeek === 4 &&
            date.dayOfYear === 60 && date.daysInMonth === 29 && date.daysInYear === 366 &&
            date.calendarId === 'iso8601' && date.equals(Temporal.PlainDate.from({year: 2024, month: 2, day: 29})) &&
            Temporal.PlainDate.compare('2024-01-01', '2024-01-02') === -1 &&
            time.toString() === '13:45:30.5' && time.hour === 13 && time.millisecond === 500 &&
            Temporal.PlainTime.compare('01:00', '02:00') === -1 &&
            errors.join(',') === 'TypeError,RangeError' &&
            Temporal.Now.plainDateISO().year >= 2024 &&
            Temporal.Now.plainTimeISO().hour >= 0
        "#,
        ),
        Value::Boolean(true)
    );
}
#[test]
fn temporal_plain_date_time_and_arithmetic_work() {
    assert_eq!(
        check(
            r#"
        const date = Temporal.PlainDate.from('2024-01-31');
        const next = date.add(Temporal.Duration.from({months: 1}));
        const back = next.subtract(Temporal.Duration.from({days: 1}));
        const time = Temporal.PlainTime.from('23:30');
        const rolled = time.add(Temporal.Duration.from({hours: 1}));
        const dateTime = date.toPlainDateTime(Temporal.PlainTime.from('12:34:56.789'));
        const parsed = Temporal.PlainDateTime.from('2024-02-29T13:45:30.5');
        next.toString() === '2024-02-29' && back.toString() === '2024-02-28' &&
            rolled.toString() === '00:30:00' &&
            dateTime.toString() === '2024-01-31T12:34:56.789' &&
            dateTime.toPlainDate().toString() === '2024-01-31' &&
            dateTime.toPlainTime().toString() === '12:34:56.789' &&
            parsed.year === 2024 && parsed.month === 2 && parsed.day === 29 &&
            parsed.hour === 13 && parsed.minute === 45 && parsed.second === 30 &&
            parsed.millisecond === 500 && parsed.dayOfWeek === 4 &&
            Temporal.PlainDateTime.compare(parsed, '2024-03-01T00:00') === -1 &&
            parsed.add(Temporal.Duration.from({days: 1, hours: 12})).toString() ===
                '2024-03-02T01:45:30.5' &&
            parsed.equals(Temporal.PlainDateTime.from(parsed)) &&
            Temporal.Now.plainDateTimeISO().year >= 2024
        "#,
        ),
        Value::Boolean(true)
    );
}
