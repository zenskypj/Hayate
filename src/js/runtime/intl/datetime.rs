//! `Intl.DateTimeFormat` with a compact CLDR-style data set.
//!
//! Ten locales carry month and weekday names; every other language falls back
//! to English names while keeping its own date order.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Width {
    Long,
    Short,
    Narrow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Num {
    Numeric,
    TwoDigit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Month {
    Numeric,
    TwoDigit,
    Long,
    Short,
    Narrow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Style {
    Full,
    Long,
    Medium,
    Short,
}

#[derive(Clone, Debug)]
pub(crate) struct Options {
    pub locale: String,
    pub zone: jiff::tz::TimeZone,
    pub(super) weekday: Option<Width>,
    pub(super) year: Option<Num>,
    pub(super) month: Option<Month>,
    pub(super) day: Option<Num>,
    pub(super) hour: Option<Num>,
    pub(super) minute: Option<Num>,
    pub(super) second: Option<Num>,
    pub fractional: Option<u8>,
    pub hour12: Option<bool>,
    pub day_period: bool,
    pub(super) time_zone_name: Option<Width>,
}

impl Options {
    pub(crate) fn new(locale: String, zone: jiff::tz::TimeZone) -> Self {
        Self {
            locale,
            zone,
            weekday: None,
            year: None,
            month: None,
            day: None,
            hour: None,
            minute: None,
            second: None,
            fractional: None,
            hour12: None,
            day_period: false,
            time_zone_name: None,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.weekday.is_none()
            && self.year.is_none()
            && self.month.is_none()
            && self.day.is_none()
            && self.hour.is_none()
            && self.minute.is_none()
            && self.second.is_none()
            && self.fractional.is_none()
            && !self.day_period
            && self.time_zone_name.is_none()
    }

    /// `dateStyle`/`timeStyle` expand into the component fields here.
    pub(super) fn apply_styles(&mut self, date_style: Option<Style>, time_style: Option<Style>) {
        if let Some(style) = date_style {
            self.weekday = matches!(style, Style::Full).then_some(Width::Long);
            self.year = Some(if matches!(style, Style::Short) {
                Num::TwoDigit
            } else {
                Num::Numeric
            });
            self.month = Some(match style {
                Style::Full | Style::Long => Month::Long,
                Style::Medium => Month::Short,
                Style::Short => Month::Numeric,
            });
            self.day = Some(Num::Numeric);
        }
        if let Some(style) = time_style {
            self.hour = Some(Num::Numeric);
            self.minute = Some(Num::TwoDigit);
            self.second =
                matches!(style, Style::Full | Style::Long | Style::Medium).then_some(Num::TwoDigit);
            if matches!(style, Style::Full) {
                self.time_zone_name = Some(Width::Long);
            } else if matches!(style, Style::Long) {
                self.time_zone_name = Some(Width::Short);
            }
        }
    }

    fn hour12(&self, data: &LocaleData) -> bool {
        self.hour12.unwrap_or(data.hour12)
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Order {
    MonthDayYear,
    DayMonthYear,
    YearMonthDay,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Words {
    MonthFirst,
    Germanic,
    Romance,
    Iberian,
    Cjk,
    Korean,
    Italian,
}

pub(crate) struct LocaleData {
    pub order: Order,
    pub separator: &'static str,
    pub hour12: bool,
    pub words: Words,
    pub months_long: [&'static str; 12],
    pub months_short: [&'static str; 12],
    pub weekdays_long: [&'static str; 7],
    pub weekdays_short: [&'static str; 7],
    pub am: &'static str,
    pub pm: &'static str,
}

const ENGLISH_MONTHS: [&'static str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const ENGLISH_SHORT: [&'static str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const ENGLISH_WEEKDAYS: [&'static str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
const ENGLISH_WEEKDAYS_SHORT: [&'static str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

const GERMAN_MONTHS: [&'static str; 12] = [
    "Januar",
    "Februar",
    "März",
    "April",
    "Mai",
    "Juni",
    "Juli",
    "August",
    "September",
    "Oktober",
    "November",
    "Dezember",
];
const GERMAN_SHORT: [&'static str; 12] = [
    "Jan.", "Feb.", "März", "Apr.", "Mai", "Juni", "Juli", "Aug.", "Sept.", "Okt.", "Nov.", "Dez.",
];
const GERMAN_WEEKDAYS: [&'static str; 7] = [
    "Sonntag",
    "Montag",
    "Dienstag",
    "Mittwoch",
    "Donnerstag",
    "Freitag",
    "Samstag",
];
const GERMAN_WEEKDAYS_SHORT: [&'static str; 7] = ["So", "Mo", "Di", "Mi", "Do", "Fr", "Sa"];

const FRENCH_MONTHS: [&'static str; 12] = [
    "janvier",
    "février",
    "mars",
    "avril",
    "mai",
    "juin",
    "juillet",
    "août",
    "septembre",
    "octobre",
    "novembre",
    "décembre",
];
const FRENCH_SHORT: [&'static str; 12] = [
    "janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.",
    "déc.",
];
const FRENCH_WEEKDAYS: [&'static str; 7] = [
    "dimanche", "lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi",
];
const FRENCH_WEEKDAYS_SHORT: [&'static str; 7] =
    ["dim.", "lun.", "mar.", "mer.", "jeu.", "ven.", "sam."];

const SPANISH_MONTHS: [&'static str; 12] = [
    "enero",
    "febrero",
    "marzo",
    "abril",
    "mayo",
    "junio",
    "julio",
    "agosto",
    "septiembre",
    "octubre",
    "noviembre",
    "diciembre",
];
const SPANISH_SHORT: [&'static str; 12] = [
    "ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sept", "oct", "nov", "dic",
];
const SPANISH_WEEKDAYS: [&'static str; 7] = [
    "domingo",
    "lunes",
    "martes",
    "miércoles",
    "jueves",
    "viernes",
    "sábado",
];
const SPANISH_WEEKDAYS_SHORT: [&'static str; 7] = ["dom", "lun", "mar", "mié", "jue", "vie", "sáb"];

const ITALIAN_MONTHS: [&'static str; 12] = [
    "gennaio",
    "febbraio",
    "marzo",
    "aprile",
    "maggio",
    "giugno",
    "luglio",
    "agosto",
    "settembre",
    "ottobre",
    "novembre",
    "dicembre",
];
const ITALIAN_SHORT: [&'static str; 12] = [
    "gen", "feb", "mar", "apr", "mag", "giu", "lug", "ago", "set", "ott", "nov", "dic",
];
const ITALIAN_WEEKDAYS: [&'static str; 7] = [
    "domenica",
    "lunedì",
    "martedì",
    "mercoledì",
    "giovedì",
    "venerdì",
    "sabato",
];
const ITALIAN_WEEKDAYS_SHORT: [&'static str; 7] = ["dom", "lun", "mar", "mer", "gio", "ven", "sab"];

const PORTUGUESE_MONTHS: [&'static str; 12] = [
    "janeiro",
    "fevereiro",
    "março",
    "abril",
    "maio",
    "junho",
    "julho",
    "agosto",
    "setembro",
    "outubro",
    "novembro",
    "dezembro",
];
const PORTUGUESE_SHORT: [&'static str; 12] = [
    "jan.", "fev.", "mar.", "abr.", "mai.", "jun.", "jul.", "ago.", "set.", "out.", "nov.", "dez.",
];
const PORTUGUESE_WEEKDAYS: [&'static str; 7] = [
    "domingo",
    "segunda-feira",
    "terça-feira",
    "quarta-feira",
    "quinta-feira",
    "sexta-feira",
    "sábado",
];
const PORTUGUESE_WEEKDAYS_SHORT: [&'static str; 7] =
    ["dom.", "seg.", "ter.", "qua.", "qui.", "sex.", "sáb."];

const RUSSIAN_MONTHS: [&'static str; 12] = [
    "января",
    "февраля",
    "марта",
    "апреля",
    "мая",
    "июня",
    "июля",
    "августа",
    "сентября",
    "октября",
    "ноября",
    "декабря",
];
const RUSSIAN_SHORT: [&'static str; 12] = [
    "янв.",
    "февр.",
    "мар.",
    "апр.",
    "мая",
    "июн.",
    "июл.",
    "авг.",
    "сент.",
    "окт.",
    "нояб.",
    "дек.",
];
const RUSSIAN_WEEKDAYS: [&'static str; 7] = [
    "воскресенье",
    "понедельник",
    "вторник",
    "среда",
    "четверг",
    "пятница",
    "суббота",
];
const RUSSIAN_WEEKDAYS_SHORT: [&'static str; 7] = ["вс", "пн", "вт", "ср", "чт", "пт", "сб"];

const JAPANESE_MONTHS: [&'static str; 12] = [
    "1月", "2月", "3月", "4月", "5月", "6月", "7月", "8月", "9月", "10月", "11月", "12月",
];
const JAPANESE_WEEKDAYS: [&'static str; 7] = [
    "日曜日",
    "月曜日",
    "火曜日",
    "水曜日",
    "木曜日",
    "金曜日",
    "土曜日",
];
const JAPANESE_WEEKDAYS_SHORT: [&'static str; 7] = ["日", "月", "火", "水", "木", "金", "土"];

const CHINESE_MONTHS: [&'static str; 12] = [
    "一月",
    "二月",
    "三月",
    "四月",
    "五月",
    "六月",
    "七月",
    "八月",
    "九月",
    "十月",
    "十一月",
    "十二月",
];
const CHINESE_WEEKDAYS: [&'static str; 7] = [
    "星期日",
    "星期一",
    "星期二",
    "星期三",
    "星期四",
    "星期五",
    "星期六",
];
const CHINESE_WEEKDAYS_SHORT: [&'static str; 7] =
    ["周日", "周一", "周二", "周三", "周四", "周五", "周六"];

const KOREAN_MONTHS: [&'static str; 12] = [
    "1월", "2월", "3월", "4월", "5월", "6월", "7월", "8월", "9월", "10월", "11월", "12월",
];
const KOREAN_WEEKDAYS: [&'static str; 7] = [
    "일요일",
    "월요일",
    "화요일",
    "수요일",
    "목요일",
    "금요일",
    "토요일",
];
const KOREAN_WEEKDAYS_SHORT: [&'static str; 7] = ["일", "월", "화", "수", "목", "금", "토"];

fn english() -> LocaleData {
    LocaleData {
        order: Order::MonthDayYear,
        separator: "/",
        hour12: true,
        words: Words::MonthFirst,
        months_long: ENGLISH_MONTHS,
        months_short: ENGLISH_SHORT,
        weekdays_long: ENGLISH_WEEKDAYS,
        weekdays_short: ENGLISH_WEEKDAYS_SHORT,
        am: "AM",
        pm: "PM",
    }
}

pub(crate) fn data(locale: &str) -> LocaleData {
    let language = locale.split(['-', '_']).next().unwrap_or("en");
    let region = locale.split(['-', '_']).nth(1).unwrap_or("");
    match language {
        "en" => {
            let mut data = english();
            if region != "US" {
                data.order = Order::DayMonthYear;
                data.hour12 = region == "AU" || region == "CA" || region == "IN" || region == "NZ";
            }
            data
        }
        "ja" => LocaleData {
            order: Order::YearMonthDay,
            separator: "/",
            hour12: false,
            words: Words::Cjk,
            months_long: JAPANESE_MONTHS,
            months_short: JAPANESE_MONTHS,
            weekdays_long: JAPANESE_WEEKDAYS,
            weekdays_short: JAPANESE_WEEKDAYS_SHORT,
            am: "午前",
            pm: "午後",
        },
        "zh" => LocaleData {
            order: Order::YearMonthDay,
            separator: "/",
            hour12: false,
            words: Words::Cjk,
            months_long: CHINESE_MONTHS,
            months_short: CHINESE_MONTHS,
            weekdays_long: CHINESE_WEEKDAYS,
            weekdays_short: CHINESE_WEEKDAYS_SHORT,
            am: "上午",
            pm: "下午",
        },
        "ko" => LocaleData {
            order: Order::YearMonthDay,
            separator: ". ",
            hour12: true,
            words: Words::Korean,
            months_long: KOREAN_MONTHS,
            months_short: KOREAN_MONTHS,
            weekdays_long: KOREAN_WEEKDAYS,
            weekdays_short: KOREAN_WEEKDAYS_SHORT,
            am: "오전",
            pm: "오후",
        },
        "de" => LocaleData {
            order: Order::DayMonthYear,
            separator: ".",
            hour12: false,
            words: Words::Germanic,
            months_long: GERMAN_MONTHS,
            months_short: GERMAN_SHORT,
            weekdays_long: GERMAN_WEEKDAYS,
            weekdays_short: GERMAN_WEEKDAYS_SHORT,
            am: "AM",
            pm: "PM",
        },
        "fr" => LocaleData {
            order: Order::DayMonthYear,
            separator: "/",
            hour12: false,
            words: Words::Romance,
            months_long: FRENCH_MONTHS,
            months_short: FRENCH_SHORT,
            weekdays_long: FRENCH_WEEKDAYS,
            weekdays_short: FRENCH_WEEKDAYS_SHORT,
            am: "AM",
            pm: "PM",
        },
        "es" => LocaleData {
            order: Order::DayMonthYear,
            separator: "/",
            hour12: false,
            words: Words::Iberian,
            months_long: SPANISH_MONTHS,
            months_short: SPANISH_SHORT,
            weekdays_long: SPANISH_WEEKDAYS,
            weekdays_short: SPANISH_WEEKDAYS_SHORT,
            am: "a. m.",
            pm: "p. m.",
        },
        "it" => LocaleData {
            order: Order::DayMonthYear,
            separator: "/",
            hour12: false,
            words: Words::Italian,
            months_long: ITALIAN_MONTHS,
            months_short: ITALIAN_SHORT,
            weekdays_long: ITALIAN_WEEKDAYS,
            weekdays_short: ITALIAN_WEEKDAYS_SHORT,
            am: "AM",
            pm: "PM",
        },
        "pt" => LocaleData {
            order: Order::DayMonthYear,
            separator: "/",
            hour12: false,
            words: Words::Iberian,
            months_long: PORTUGUESE_MONTHS,
            months_short: PORTUGUESE_SHORT,
            weekdays_long: PORTUGUESE_WEEKDAYS,
            weekdays_short: PORTUGUESE_WEEKDAYS_SHORT,
            am: "AM",
            pm: "PM",
        },
        "ru" => LocaleData {
            order: Order::DayMonthYear,
            separator: ".",
            hour12: false,
            words: Words::Germanic,
            months_long: RUSSIAN_MONTHS,
            months_short: RUSSIAN_SHORT,
            weekdays_long: RUSSIAN_WEEKDAYS,
            weekdays_short: RUSSIAN_WEEKDAYS_SHORT,
            am: "AM",
            pm: "PM",
        },
        _ => {
            let mut data = english();
            data.order = Order::DayMonthYear;
            data.hour12 = false;
            data
        }
    }
}

/// A single formatted piece, used by `formatToParts`.
#[derive(Clone, Debug)]
pub(super) struct Part {
    pub kind: &'static str,
    pub value: String,
}

pub(crate) struct DateParts {
    pub year: i32,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    pub nanosecond: u32,
    pub weekday: usize,
    pub offset_seconds: i32,
}

pub(crate) fn parts_for(
    options: &Options,
    epoch_millis: f64,
) -> Result<DateParts, super::super::Error> {
    if !epoch_millis.is_finite() || epoch_millis.abs() > 8.64e15 {
        return Err(super::super::Error::new(
            super::super::super::ErrorKind::Range,
            "Invalid time value",
        ));
    }
    let seconds = (epoch_millis / 1000.0).floor() as i64;
    let date = time::OffsetDateTime::from_unix_timestamp(seconds).map_err(|_| {
        super::super::Error::new(super::super::super::ErrorKind::Range, "invalid time value")
    })?;
    let offset = super::super::date::local_offset(date, Some(&options.zone));
    let local = date.to_offset(offset);
    let weekday = match local.weekday() {
        time::Weekday::Sunday => 0,
        time::Weekday::Monday => 1,
        time::Weekday::Tuesday => 2,
        time::Weekday::Wednesday => 3,
        time::Weekday::Thursday => 4,
        time::Weekday::Friday => 5,
        time::Weekday::Saturday => 6,
    };
    let nanos = ((epoch_millis - (seconds as f64) * 1000.0) * 1_000_000.0).round() as u32;
    Ok(DateParts {
        year: local.year(),
        month: u8::from(local.month()),
        day: local.day(),
        hour: local.hour(),
        minute: local.minute(),
        second: local.second(),
        nanosecond: nanos.min(999_999_999),
        weekday,
        offset_seconds: offset.whole_seconds(),
    })
}

fn pad2(value: u8) -> String {
    format!("{value:02}")
}

fn format_year(year: i32, style: Num) -> String {
    let text = if (0..=9_999).contains(&year) {
        format!("{year:04}")
    } else {
        let sign = if year < 0 { "-" } else { "+" };
        format!("{sign}{:06}", year.abs())
    };
    if matches!(style, Num::TwoDigit) {
        text[text.len().saturating_sub(2)..].to_owned()
    } else {
        text
    }
}

fn month_name(data: &LocaleData, month: u8) -> &'static str {
    let index = usize::from(month.saturating_sub(1)).min(11);
    data.months_long[index]
}

fn month_short(data: &LocaleData, month: u8) -> &'static str {
    let index = usize::from(month.saturating_sub(1)).min(11);
    data.months_short[index]
}

fn weekday_name(data: &LocaleData, weekday: usize, width: Width) -> &'static str {
    match width {
        Width::Long => data.weekdays_long[weekday],
        Width::Short => data.weekdays_short[weekday],
        Width::Narrow => {
            let short = data.weekdays_short[weekday];
            &short[..short.ceil_char_boundary(1.min(short.len()))]
        }
    }
}

fn time_parts(options: &Options, data: &LocaleData, parts: &DateParts) -> Vec<Part> {
    let mut output = Vec::new();
    let hour12 = options.hour12(data);
    let (hour, period) = if hour12 {
        let hour = parts.hour % 12;
        let hour = if hour == 0 { 12 } else { hour };
        let period = if parts.hour < 12 { data.am } else { data.pm };
        (hour, Some(period))
    } else {
        (parts.hour, None)
    };
    if let Some(style) = options.hour {
        let text = if matches!(style, Num::TwoDigit) {
            pad2(hour)
        } else {
            hour.to_string()
        };
        output.push(Part {
            kind: "hour",
            value: text,
        });
    }
    if options.minute.is_some() {
        if !output.is_empty() {
            output.push(Part {
                kind: "literal",
                value: ":".into(),
            });
        }
        output.push(Part {
            kind: "minute",
            value: pad2(parts.minute),
        });
    }
    if options.second.is_some() {
        if !output.is_empty() {
            output.push(Part {
                kind: "literal",
                value: ":".into(),
            });
        }
        output.push(Part {
            kind: "second",
            value: pad2(parts.second),
        });
    }
    if let Some(digits) = options.fractional {
        let digits = digits.min(9);
        let text = format!("{:09}", parts.nanosecond % 1_000_000_000);
        output.push(Part {
            kind: "fractionalSecond",
            value: format!(".{}", &text[..digits as usize]),
        });
    }
    if let Some(period) = period {
        let space = if output.is_empty() { "" } else { " " };
        output.push(Part {
            kind: "literal",
            value: space.into(),
        });
        output.push(Part {
            kind: "dayPeriod",
            value: period.to_owned(),
        });
    }
    if let Some(width) = options.time_zone_name {
        let seconds = parts.offset_seconds;
        let sign = if seconds < 0 { "-" } else { "+" };
        let minutes = seconds.abs() / 60;
        let text = match width {
            Width::Long => format!("GMT{sign}{:02}:{:02}", minutes / 60, minutes % 60),
            _ => format!("GMT{sign}{:02}:{:02}", minutes / 60, minutes % 60),
        };
        output.push(Part {
            kind: "literal",
            value: " ".into(),
        });
        output.push(Part {
            kind: "timeZoneName",
            value: text,
        });
    }
    output
}

fn date_parts(options: &Options, data: &LocaleData, parts: &DateParts) -> Vec<Part> {
    let mut output: Vec<Part> = Vec::new();
    let month = options.month.unwrap_or(Month::Numeric);
    let month_text = match month {
        Month::Long | Month::Narrow => Part {
            kind: "month",
            value: month_name(data, parts.month).to_owned(),
        },
        Month::Short => Part {
            kind: "month",
            value: month_short(data, parts.month).to_owned(),
        },
        Month::TwoDigit => Part {
            kind: "month",
            value: pad2(parts.month),
        },
        Month::Numeric => Part {
            kind: "month",
            value: parts.month.to_string(),
        },
    };
    let day = Part {
        kind: "day",
        value: match options.day {
            Some(Num::TwoDigit) => pad2(parts.day),
            _ => parts.day.to_string(),
        },
    };
    let year = Part {
        kind: "year",
        value: format_year(parts.year, options.year.unwrap_or(Num::Numeric)),
    };
    let weekday = options.weekday.map(|width| Part {
        kind: "weekday",
        value: weekday_name(data, parts.weekday, width).to_owned(),
    });
    let words = data.words;
    let text_month = matches!(month, Month::Long | Month::Short | Month::Narrow);
    let (ordered, separator) = match data.order {
        Order::MonthDayYear => (vec![month_text, day, year], data.separator.to_owned()),
        Order::DayMonthYear => (vec![day, month_text, year], data.separator.to_owned()),
        Order::YearMonthDay => (vec![year, month_text, day], data.separator.to_owned()),
    };
    let joined = |items: Vec<Part>| -> Vec<Part> {
        let mut output = Vec::new();
        for (index, item) in items.into_iter().enumerate() {
            if index > 0 {
                let literal = match words {
                    Words::MonthFirst => {
                        if !text_month {
                            separator.clone()
                        } else if index == 1 {
                            " ".to_owned()
                        } else {
                            ", ".to_owned()
                        }
                    }
                    Words::Germanic | Words::Romance | Words::Italian => {
                        if text_month && index == 1 {
                            " ".to_owned()
                        } else {
                            separator.clone()
                        }
                    }
                    Words::Iberian => {
                        if text_month {
                            " de ".to_owned()
                        } else {
                            separator.clone()
                        }
                    }
                    Words::Cjk | Words::Korean => {
                        if text_month {
                            String::new()
                        } else {
                            separator.clone()
                        }
                    }
                };
                output.push(Part {
                    kind: "literal",
                    value: literal,
                });
            }
            output.push(item);
        }
        output
    };
    let mut body = joined(ordered);
    // CJK unit suffixes and the trailing dot of German-style day numbers.
    if matches!(data.words, Words::Cjk | Words::Korean) && text_month {
        let unit_year = if matches!(data.words, Words::Korean) {
            "년 "
        } else {
            "年"
        };
        let unit_month = if matches!(data.words, Words::Korean) {
            "월 "
        } else {
            "月"
        };
        let unit_day = if matches!(data.words, Words::Korean) {
            "일"
        } else {
            "日"
        };
        let mut rebuilt = Vec::new();
        for part in body {
            let suffix = match part.kind {
                "year" => unit_year,
                "month" => unit_month,
                "day" => unit_day,
                _ => "",
            };
            rebuilt.push(Part {
                kind: part.kind,
                value: part.value,
            });
            if !suffix.is_empty() {
                rebuilt.push(Part {
                    kind: "literal",
                    value: suffix.to_owned(),
                });
            }
        }
        body = rebuilt;
    } else if matches!(data.words, Words::Germanic) && text_month {
        if let Some(day_part) = body.iter_mut().find(|part| part.kind == "day") {
            day_part.value.push('.');
        }
    }
    if let Some(weekday) = weekday {
        let mut with_weekday = vec![weekday];
        with_weekday.push(Part {
            kind: "literal",
            value: ", ".into(),
        });
        with_weekday.extend(body);
        output.extend(with_weekday);
    } else {
        output.extend(body);
    }
    output
}

pub(crate) fn format_parts(
    options: &Options,
    epoch_millis: f64,
) -> Result<Vec<Part>, super::super::Error> {
    let parts = parts_for(options, epoch_millis)?;
    let data = data(&options.locale);
    let mut output = Vec::new();
    if options.year.is_some()
        || options.month.is_some()
        || options.day.is_some()
        || options.weekday.is_some()
    {
        output.extend(date_parts(options, &data, &parts));
    }
    if options.hour.is_some()
        || options.minute.is_some()
        || options.second.is_some()
        || options.fractional.is_some()
        || options.time_zone_name.is_some()
    {
        if !output.is_empty() {
            let separator = if matches!(data.words, Words::MonthFirst) {
                ", "
            } else {
                " "
            };
            output.push(Part {
                kind: "literal",
                value: separator.into(),
            });
        }
        output.extend(time_parts(options, &data, &parts));
    }
    Ok(output)
}

pub(crate) fn format(options: &Options, epoch_millis: f64) -> Result<String, super::super::Error> {
    Ok(format_parts(options, epoch_millis)?
        .into_iter()
        .map(|part| part.value)
        .collect())
}
