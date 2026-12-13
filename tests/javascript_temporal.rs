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

#[test]
fn temporal_constructors_create_branded_values() {
    assert_eq!(
        check(
            r#"
        const date = new Temporal.PlainDate('2024', 2.9, 29, 'ISO8601');
        const time = new Temporal.PlainTime(12, undefined, 30, 4, 5, 6);
        const dt = new Temporal.PlainDateTime(2024, 2, 29, 12, 0, 30, 4, 5, 6, 'iso8601');
        const duration = new Temporal.Duration(0, 0, 0, 1, 2, 3, 4, 5, 6, 7);
        const instant = new Temporal.Instant(100000000n);
        date instanceof Temporal.PlainDate && time instanceof Temporal.PlainTime &&
            dt instanceof Temporal.PlainDateTime && duration instanceof Temporal.Duration &&
            instant instanceof Temporal.Instant && instant.toString() === '1970-01-01T00:00:00.1Z' &&
            dt.equals(date.toPlainDateTime(time)) && dt.toString() === '2024-02-29T12:00:30.004005006' &&
            duration.toString() === 'P1DT2H3M4.005006007S' &&
            new Temporal.Duration().blank && new Temporal.PlainTime().hour === 0 &&
            new Temporal.PlainDateTime(2024, 2, 29).equals(date.toPlainDateTime()) &&
            Temporal.PlainDate.length === 3 && Temporal.PlainDateTime.length === 3 &&
            Temporal.Instant.length === 1 && Temporal.Duration.length === 0 && Temporal.PlainTime.length === 0
        "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn temporal_constructors_reject_invalid_inputs() {
    assert_eq!(
        check(
            r#"
        const errors = [];
        for (const call of [
            () => Temporal.PlainTime(),
            () => new Temporal.Instant(1),
            () => new Temporal.PlainDate(2024, 1, 1, null),
            () => new Temporal.Duration(1, -1),
            () => new Temporal.Duration(0.5),
            () => new Temporal.PlainDate(2023, 2, 29),
            () => new Temporal.PlainDate(2024, 1),
            () => new Temporal.PlainDate(2024, 1, 1, 'unknown'),
            () => new Temporal.PlainTime(-1),
            () => new Temporal.PlainTime(24),
            () => new Temporal.PlainDateTime(2024, 2, 29, 0, 0, 0, 1000),
            () => new Temporal.PlainDateTime(-271821, 4, 19),
            () => new Temporal.PlainDate(275760, 9, 14),
            () => new Temporal.Instant(8640000000000000000001n),
            () => Temporal.Instant.fromEpochMilliseconds(0.5)
        ]) {
            try { call(); errors.push('none'); } catch (error) { errors.push(error.name); }
        }
        errors.join(',') === 'TypeError,TypeError,TypeError,' + 'RangeError,'.repeat(11) + 'RangeError'
        "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn temporal_iso_week_year_and_leap_year() {
    assert_eq!(
        check(
            r#"
        const jan = new Temporal.PlainDate(2021, 1, 1);
        const dec = new Temporal.PlainDateTime(2018, 12, 31, 23);
        jan.weekOfYear === 53 && jan.yearOfWeek === 2020 &&
            jan.add({ days: 3 }).weekOfYear === 1 &&
            dec.weekOfYear === 1 && dec.yearOfWeek === 2019 &&
            jan.daysInWeek === 7 && dec.monthsInYear === 12 &&
            new Temporal.PlainDate(2000, 1, 1).inLeapYear === true &&
            new Temporal.PlainDateTime(1900, 1, 1).inLeapYear === false
        "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn temporal_epoch_precision_and_limits() {
    assert_eq!(
        check(
            r#"
        const last = new Temporal.Instant(8640000000000000000000n);
        const first = Temporal.Instant.fromEpochNanoseconds(-8640000000000000000000n);
        last.toString() === '+275760-09-13T00:00:00Z' &&
            first.toString() === '-271821-04-20T00:00:00Z' &&
            first.epochNanoseconds === -8640000000000000000000n &&
            new Temporal.Instant(-1n).epochMilliseconds === -1 &&
            Temporal.Instant.fromEpochMilliseconds(8639999999999999).epochNanoseconds ===
                8639999999999999000000n &&
            new Temporal.PlainDateTime(-271821, 4, 19, 0, 0, 0, 0, 0, 1).nanosecond === 1
        "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn temporal_date_time_reads_fields_without_string_coercion() {
    assert_eq!(
        check(
            r#"
        const dt = Temporal.PlainDateTime.from({
            year: 2024, month: 2, day: 29, hour: 27, minute: -1, nanosecond: 123,
            toString() { throw new Error('unexpected string conversion'); }
        });
        dt.equals(new Temporal.PlainDateTime(2024, 2, 29, 23, 0, 0, 0, 0, 123)) &&
            Temporal.PlainTime.from({second: 71}).second === 59
        "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn temporal_plain_year_month_arithmetic_and_conversions() {
    assert_eq!(
        check(
            r#"
        const ym = new Temporal.PlainYearMonth(2024, 2);
        const fromBag = Temporal.PlainYearMonth.from({year: 2024, monthCode: 'M02'});
        ym instanceof Temporal.PlainYearMonth && ym.equals(fromBag) &&
            ym.toString() === '2024-02' && ym.daysInMonth === 29 &&
            ym.daysInYear === 366 && ym.inLeapYear && ym.monthsInYear === 12 &&
            ym.monthCode === 'M02' && ym.calendarId === 'iso8601' &&
            ym.add({months: 11}).toString() === '2025-01' &&
            ym.subtract({years: 1}).daysInMonth === 28 &&
            ym.with({month: 12}).toString() === '2024-12' &&
            Temporal.PlainYearMonth.compare(ym, '2024-03') === -1 &&
            ym.toPlainDate({day: 31}).toString() === '2024-02-29' &&
            new Temporal.PlainDate(2024, 2, 29).toPlainYearMonth().equals(ym) &&
            new Temporal.PlainDateTime(2024, 2, 10).toPlainYearMonth().equals(ym)
    "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn temporal_plain_month_day_handles_leap_days() {
    assert_eq!(
        check(
            r#"
        const md = new Temporal.PlainMonthDay(2, 29);
        md instanceof Temporal.PlainMonthDay && md.monthCode === 'M02' &&
            md.day === 29 && md.toString() === '02-29' &&
            md.equals('--02-29') && md.equals('2024-02-29') &&
            md.equals(Temporal.PlainMonthDay.from({month: 2, day: 29})) &&
            md.toPlainDate({year: 2023}).toString() === '2023-02-28' &&
            md.toPlainDate({year: 2024}).toPlainMonthDay().equals(md) &&
            new Temporal.PlainDateTime(2024, 2, 29).toPlainMonthDay().equals(md) &&
            md.with({day: 15}).toString() === '02-15' &&
            JSON.stringify(md) === '"02-29"'
    "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn temporal_zoned_instant_conversions() {
    assert_eq!(
        check(
            r#"
        const z = new Temporal.ZonedDateTime(123456789n, 'Asia/Tokyo');
        const utc = z.withTimeZone('UTC');
        z instanceof Temporal.ZonedDateTime && z.timeZoneId === 'Asia/Tokyo' &&
            z.toString() === '1970-01-01T09:00:00.123456789+09:00[Asia/Tokyo]' &&
            z.epochMilliseconds === 123 && z.epochNanoseconds === 123456789n &&
            z.offset === '+09:00' && z.offsetNanoseconds === 32400000000000 &&
            z.calendarId === 'iso8601' && z.dayOfWeek === 4 && z.hoursInDay === 24 &&
            z.toPlainDate().toString() === '1970-01-01' &&
            z.toPlainTime().toString() === '09:00:00.123456789' &&
            z.toPlainDateTime().toZonedDateTime('Asia/Tokyo').equals(z) &&
            z.toInstant().toZonedDateTimeISO('Asia/Tokyo').equals(z) &&
            Temporal.Instant.from(z).equals(z.toInstant()) &&
            utc.hour === 0 && utc.offset === '+00:00' && !utc.equals(z) &&
            Temporal.ZonedDateTime.compare(utc, z) === 0 &&
            Temporal.ZonedDateTime.from(z.toString()).equals(z) &&
            Temporal.Now.zonedDateTimeISO('Asia/Tokyo').timeZoneId === 'Asia/Tokyo'
    "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn temporal_zoned_calendar_days_and_elapsed_hours_differ_across_dst() {
    assert_eq!(
        check(
            r#"
        const z = Temporal.ZonedDateTime.from('2024-03-09T12:00:00-05:00[America/New_York]');
        const day = z.add({days: 1});
        const hours = z.add({hours: 24});
        day.hour === 12 && hours.hour === 13 && day.offset === '-04:00' &&
            day.hoursInDay === 23 && day.startOfDay().offset === '-05:00' &&
            day.subtract({days: 1}).equals(z) &&
            day.epochMilliseconds - z.epochMilliseconds === 23 * 3600000 &&
            new Temporal.PlainDate(2024, 11, 3).toZonedDateTime('America/New_York').hoursInDay === 25
    "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn temporal_zoned_ambiguous_times_and_fixed_offsets() {
    assert_eq!(
        check(
            r#"
        const zone = 'America/New_York';
        const fold = new Temporal.PlainDateTime(2024, 11, 3, 1, 30);
        const earlier = fold.toZonedDateTime(zone);
        const later = fold.toZonedDateTime(zone, {disambiguation: 'later'});
        const bag = Temporal.ZonedDateTime.from({timeZone: zone, year: 2024, month: 11,
            day: 3, hour: 1, minute: 30, offset: '-05:00'});
        const gap = Temporal.ZonedDateTime.from('2024-03-10T02:30[America/New_York]');
        const fixed = new Temporal.PlainDate(2024, 2, 29).toZonedDateTime({
            timeZone: '+05:30', plainTime: '12:34'
        });
        earlier.offset === '-04:00' && later.offset === '-05:00' &&
            later.equals(bag) && gap.hour === 3 && gap.minute === 30 &&
            fixed.timeZoneId === '+05:30' && fixed.hour === 12 &&
            fixed.toInstant().toString() === '2024-02-29T07:04:00Z'
    "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn temporal_partial_and_zoned_errors() {
    assert_eq!(
        check(
            r#"
        const errors = [];
        for (const call of [
            () => Temporal.PlainMonthDay(2, 29),
            () => new Temporal.ZonedDateTime(0, 'UTC'),
            () => new Temporal.PlainMonthDay(2, 30),
            () => Temporal.PlainMonthDay.from('02-30'),
            () => Temporal.PlainYearMonth.from('2024-13'),
            () => Temporal.PlainYearMonth.from({year: 2024, month: 13}, {overflow:'reject'}),
            () => new Temporal.ZonedDateTime(0n, 'Invalid/Zone'),
            () => Temporal.ZonedDateTime.from('2024-02-29T00:00Z'),
            () => Temporal.ZonedDateTime.from('2024-03-10T02:30[America/New_York]', {disambiguation:'reject'}),
            () => Temporal.ZonedDateTime.from('2024-03-10T12:00-05:00[America/New_York]')
        ]) {
            try { call(); errors.push('none'); } catch (error) { errors.push(error.name); }
        }
        errors.join(',') === 'TypeError,TypeError,' + 'RangeError,'.repeat(7) + 'RangeError'
    "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn temporal_month_differences_and_zone_transitions() {
    assert_eq!(
        check(
            r#"
        const start = Temporal.PlainYearMonth.from('2023-12');
        const end = Temporal.PlainYearMonth.from('2025-02');
        const ny = Temporal.ZonedDateTime.from('2024-01-01T12:00[America/New_York]');
        const spring = ny.getTimeZoneTransition('next');
        const autumn = spring.getTimeZoneTransition({direction: 'next'});
        start.until(end).toString() === 'P1Y2M' &&
            start.since(end, {largestUnit:'month'}).toString() === '-P14M' &&
            spring.toInstant().toString() === '2024-03-10T07:00:00Z' &&
            autumn.getTimeZoneTransition('previous').equals(spring) &&
            spring.withPlainTime('09:30').minute === 30 &&
            spring.withPlainTime().equals(spring.startOfDay()) &&
            ny.withTimeZone('UTC').getTimeZoneTransition('next') === null
    "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn temporal_iso_date_bags_validate_month_codes_and_required_fields() {
    assert_eq!(
        check(
            r#"
        const leap = { year: 2024, monthCode: 'M02', day: 31 };
        const date = Temporal.PlainDate.from(leap);
        let errors = [];
        for (const fields of [
            { year: 2024, day: 2 },
            { year: 2024, monthCode: 2, day: 2 },
            { year: 2024, monthCode: 'M02', month: 3, day: 2 }
        ]) {
            try { Temporal.PlainDateTime.from(fields); }
            catch (e) { errors.push(e.name); }
        }
        date.toString() === '2024-02-29' &&
            errors.join(',') === 'TypeError,TypeError,RangeError'
    "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn temporal_date_overflow_rejects_invalid_fields_and_unknown_options() {
    assert_eq!(
        check(
            r#"
        const invalid = { year: 2023, month: 2, day: 29 };
        let errors = [];
        for (const type of [Temporal.PlainDate, Temporal.PlainDateTime]) {
            try { type.from(invalid, { overflow: 'reject' }); }
            catch (e) { errors.push(e.name); }
            try { type.from('2023-02-28', { overflow: 'invalid' }); }
            catch (e) { errors.push(e.name); }
        }
        errors.length === 4 && errors.every(name => name === 'RangeError')
    "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn calendars_keep_leap_months_and_local_dates_across_conversions() {
    assert_eq!(
        check(
            r#"
        const leap = Temporal.PlainDate.from({
            calendar: 'hebrew', year: 5784, monthCode: 'M05L', day: 1
        });
        const next = leap.add({months: 1});
        const zoned = leap.toZonedDateTime('UTC');
        leap.monthCode === 'M05L' && next.monthCode === 'M06' &&
            leap.until(next, {largestUnit: 'month'}).months === 1 &&
            leap.withCalendar('iso8601').toString() === '2024-02-10' &&
            leap.toPlainYearMonth().calendarId === 'hebrew' &&
            leap.toPlainMonthDay().monthCode === 'M05L' &&
            zoned.withTimeZone('Asia/Tokyo').calendarId === 'hebrew' &&
            zoned.add({months: 1}).toPlainDate().equals(next) &&
            zoned.withCalendar('buddhist').year === 2567 &&
            Temporal.ZonedDateTime.from(zoned.toString()).equals(zoned)
    "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn temporal_rounding_difference_and_constrained_fields() {
    assert_eq!(
        check(
            r#"
        const time = Temporal.PlainTime.from('T123045.500');
        const instant = Temporal.Instant.from('2024-01-01T12:30:45.5Z');
        let rejected = false;
        try { Temporal.PlainTime.from({hour: -1}, {overflow: 'reject'}) }
        catch (e) { rejected = e instanceof RangeError }
        rejected && time.with({hour: 1}).toString({fractionalSecondDigits: 3}) === '01:30:45.500' &&
            time.round('minute').toString() === '12:31:00' &&
            time.until('13:30:45.5').hours === 1 &&
            instant.round('second').since(instant, {largestUnit:'millisecond'}).milliseconds === 500 &&
            Temporal.PlainDateTime.from('2024-02-29T23:59:59.8').round('second').day === 1 &&
            Temporal.Duration.from('PT1.5H').minutes === 30
    "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn calendar_fields_are_read_only_when_needed() {
    assert_eq!(
        check(
            r#"
        const ym = Temporal.PlainYearMonth.from({
            get day() { throw new Error('unexpected day access'); },
            year: 2024, month: 2
        });
        const date = ym.toPlainDate({
            get year() { throw new Error('unexpected year access'); },
            day: 29
        });
        const z = date.toZonedDateTime('UTC');
        let errors = 0;
        try { Temporal.PlainDateTime.from({year:2024, month:2, day:29, minute:-1}, {overflow:'reject'}) }
        catch (e) { if (e instanceof RangeError) errors++ }
        try { date.with(date) } catch (e) { if (e instanceof TypeError) errors++ }
        try { Temporal.PlainDate.from('2024-02-29[u-ca=islamic]') }
        catch (e) { if (e instanceof RangeError) errors++ }
        errors === 3 && Temporal.PlainDate.from(z).equals(date) &&
            Temporal.PlainDateTime.from(z).equals(z.toPlainDateTime()) &&
            date.toLocaleString('en-US').length > 0
    "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn duration_text_cannot_wrap_when_narrowed() {
    assert_eq!(
        check(
            r#"
        let count = 0;
        for (const sign of ["", "-"]) {
            for (const [prefix, unit] of [["P","D"], ["PT","H"], ["PT","M"], ["PT","S"]]) {
                try { Temporal.Duration.from(sign + prefix + "18446744073709551615" + unit); }
                catch (e) { if (e instanceof RangeError) count++; }
            }
        }
        count === 8 && Temporal.Duration.from("PT9007199254740991S").seconds === 9007199254740991
    "#
        ),
        Value::Boolean(true)
    );
}

#[test]
fn calendar_relative_arithmetic_and_dst() {
    assert_eq!(
        check(
            r#"
        const start = Temporal.ZonedDateTime.from("2024-03-10T00:00-05:00[America/New_York]");
        const day = Temporal.Duration.from({days: 1});
        const duration = Temporal.Duration.from("PT1H30M");
        duration.add("PT30M").hours === 2 && duration.subtract("PT30M").hours === 1 &&
        duration.with({minutes: 10}).minutes === 10 && duration.round("hour").hours === 2 &&
        day.total({relativeTo: start, unit: "hours"}) === 23 &&
        start.until(start.add(day)).hours === 23 &&
        start.with({minute: 37}).round("hour").hour === 1 &&
        Temporal.Duration.compare(day, "PT24H", {relativeTo: start}) < 0
    "#
        ),
        Value::Boolean(true)
    );
}
