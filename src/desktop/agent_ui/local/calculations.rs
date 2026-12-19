//! Local deterministic calculations. No script interpreter or provider.
use super::*;
use jiff::civil::Date;
use regex::Regex;
use std::sync::LazyLock;

#[derive(Default)]
pub(super) struct Calculator {
    value: Option<f64>,
    date: Option<Date>,
}
fn display(n: f64) -> String {
    if n == 0. {
        return "0".into();
    }
    if n.abs() < 1e-9 || n.abs() >= 1e15 {
        return format!("{n:e}");
    }
    format!("{n:.10}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_owned()
}

// Standard arithmetic precedence. Bound nesting separately from composer length.
struct Expression<'a>(&'a str);
impl Expression<'_> {
    fn take(&mut self, c: char) -> bool {
        if let Some(rest) = self.0.strip_prefix(c) {
            self.0 = rest;
            true
        } else {
            false
        }
    }
    fn parse(&mut self, min: u8, depth: u8) -> Option<f64> {
        if depth > 24 {
            return None;
        }
        let mut value = if self.take('(') {
            let n = self.parse(0, depth + 1)?;
            if !self.take(')') {
                return None;
            }
            n
        } else if self.take('-') {
            -self.parse(3, depth + 1)?
        } else {
            let end = self
                .0
                .find(|c: char| !c.is_ascii_digit() && c != '.')
                .unwrap_or(self.0.len());
            let n = self.0[..end].parse::<f64>().ok()?;
            self.0 = &self.0[end..];
            n
        };
        while let Some(op) = self.0.chars().next() {
            let prec = match op {
                '+' | '-' => 1,
                '*' | '/' => 2,
                _ => break,
            };
            if prec < min {
                break;
            }
            self.take(op);
            let rhs = self.parse(prec + 1, depth + 1)?;
            value = match op {
                '+' => value + rhs,
                '-' => value - rhs,
                '*' => value * rhs,
                _ => value / rhs,
            };
        }
        Some(value)
    }
}

fn calculate(input: &str, previous: Option<f64>) -> Option<StringOrValue> {
    static PERCENT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^([0-9]+(?:\.[0-9]+)?|それ|前の答え)(?:の|を|から)([0-9]+(?:\.[0-9]+)?)%(引き|オフ|増し|増やして|減らして)?$").unwrap()
    });
    static MORE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:それ|その答え|前の答え)(?:を|に|から)([0-9]+(?:\.[0-9]+)?)(倍にして|倍して|で割って|を足して|足して|を引いて|引いて|をかけて|かけて)$").unwrap()
    });
    let mut s = input;
    for suffix in [
        "を計算して",
        "を計算",
        "はいくつ",
        "はいくら",
        "は何",
        "は",
        "=",
    ] {
        if let Some(v) = s.strip_suffix(suffix) {
            s = v;
            break;
        }
    }
    if let Some(m) = PERCENT.captures(s) {
        let base = m[1].parse::<f64>().ok().or(previous)?;
        let ratio = m[2].parse::<f64>().ok()? / 100.;
        return Some(StringOrValue::Value(match m.get(3).map(|m| m.as_str()) {
            Some("増し" | "増やして") => base * (1. + ratio),
            Some(_) => base * (1. - ratio),
            None => base * ratio,
        }));
    }
    if let Some(m) = MORE.captures(s) {
        let base = previous?;
        let n = m[1].parse::<f64>().ok()?;
        return Some(StringOrValue::Value(match &m[2] {
            "で割って" => base / n,
            "を足して" | "足して" => base + n,
            "を引いて" | "引いて" => base - n,
            _ => base * n,
        }));
    }
    let explicit = s.starts_with("計算:") || s.starts_with("計算して:");
    let s = s
        .strip_prefix("計算:")
        .or_else(|| s.strip_prefix("計算して:"))
        .unwrap_or(s);
    let mut formula = s.to_owned();
    for (word, op) in [
        ("たす", "+"),
        ("足す", "+"),
        ("ひく", "-"),
        ("引く", "-"),
        ("かける", "*"),
        ("掛ける", "*"),
        ("わる", "/"),
        ("割る", "/"),
        ("×", "*"),
        ("÷", "/"),
        ("−", "-"),
    ] {
        formula = formula.replace(word, op)
    }
    if !formula.contains(['+', '-', '*', '/'])
        || !formula
            .chars()
            .all(|c| c.is_ascii_digit() || "()+-*/.".contains(c))
    {
        return None;
    }
    if !explicit
        && formula.matches(['-', '/']).count() == 2
        && formula.chars().take(4).all(|c| c.is_ascii_digit())
    {
        return None;
    }
    let mut expr = Expression(&formula);
    match expr.parse(0, 0) {
        Some(n) if expr.0.is_empty() => Some(StringOrValue::Value(n)),
        _ => Some(StringOrValue::Error(
            "式を確認してください。括弧と四則演算が使えます。",
        )),
    }
}
enum StringOrValue {
    Value(f64),
    Error(&'static str),
}

fn date_query(s: &str, today: Date, previous: Option<Date>) -> Option<Date> {
    static OFFSET: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"^(今日|明日|昨日|その日|そこ|それ)?(?:から|の)?([0-9]{1,4}|[一二三四五六七八九十]{1,3})(日|週間)(後|前)$"
    ).unwrap()
    });
    static SPECIFIC: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^([0-9]{4})年([0-9]{1,2})月([0-9]{1,2})日$").unwrap());
    static WEEK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(先週|今週|来週|再来週)(?:の)?([月火水木金土日])曜(?:日)?$").unwrap()
    });
    if let Some(m) = SPECIFIC.captures(s) {
        return Date::new(m[1].parse().ok()?, m[2].parse().ok()?, m[3].parse().ok()?).ok();
    }
    let mut date = today;
    let delta = if let Some(m) = OFFSET.captures(s) {
        let extra = match m.get(1).map(|v| v.as_str()) {
            Some("明日") => 1,
            Some("昨日") => -1,
            Some("その日" | "そこ" | "それ") => {
                date = previous?;
                0
            }
            _ => 0,
        };
        extra
            + (number(&m[2])? as i64)
                * if &m[3] == "週間" { 7 } else { 1 }
                * if &m[4] == "後" { 1 } else { -1 }
    } else if let Some(m) = WEEK.captures(s) {
        let week = match &m[1] {
            "先週" => -7,
            "今週" => 0,
            "来週" => 7,
            _ => 14,
        };
        let target = "月火水木金土日".chars().position(|c| m[2].starts_with(c))? as i64;
        week + target - i64::from(today.weekday().to_monday_zero_offset())
    } else {
        match s {
            "あさって" | "明後日" => 2,
            "明日" | "あした" => 1,
            "昨日" | "きのう" => -1,
            "一昨日" | "おととい" => -2,
            "今日" | "きょう" => 0,
            "その日" => return previous,
            _ => return None,
        }
    };
    date.checked_add(jiff::Span::new().days(delta)).ok()
}

impl Calculator {
    pub(super) fn prompts(&self) -> &'static [&'static str] {
        if self.date.is_some() {
            &["その日まであと何日？", "その日から3日後は？"]
        } else if self.value.is_some() {
            &["それを2倍にして", "それの10%は？", "それを3で割って"]
        } else {
            &[]
        }
    }
    pub(super) fn reply(&mut self, input: &str, today: Date) -> Option<String> {
        let s = folded(input.trim_end_matches(['!', '！', '?', '？', '。']));
        if let Some(result) = calculate(&s, self.value) {
            let value = match result {
                StringOrValue::Value(n) => n,
                StringOrValue::Error(error) => return Some(error.into()),
            };
            if !value.is_finite() {
                return Some("0で割る計算や、扱える範囲を超えた計算はできません。".into());
            }
            self.date = None;
            self.value = Some(value);
            return Some(format!("答えは {} です。", display(value)));
        }
        let end = [
            "まであと何日",
            "まで何日",
            "までは何日",
            "は何曜日",
            "って何曜日",
            "は何曜",
            "は何月何日",
            "は何日",
            "の日付を教えて",
            "は",
            "っていつ",
            "はいつ",
        ]
        .into_iter()
        .find(|end| s.ends_with(end))?;
        let target = date_query(s.strip_suffix(end)?, today, self.date)?;
        self.date = Some(target);
        self.value = None;
        let day = ["月", "火", "水", "木", "金", "土", "日"]
            [target.weekday().to_monday_zero_offset() as usize];
        let mut result = format!(
            "{}年{}月{}日（{day}）です。",
            target.year(),
            target.month(),
            target.day()
        );
        if end.starts_with("まで") {
            let days = today.until(target).ok()?.get_days();
            result.push_str(&match days {
                0 => "今日です。".into(),
                d if d > 0 => format!("あと{d}日です。"),
                d => format!("今日から{}日前です。", -d),
            })
        }
        Some(result)
    }
}

#[test]
fn math_and_dates() {
    let mut c = Calculator::default();
    let today = Date::new(2024, 2, 28).unwrap();
    for (s, want) in [
        ("（１２＋３）×４−２", "58"),
        ("それを2倍にして", "116"),
        ("200の15％引き", "170"),
        ("1+2×3", "7"),
        ("1/0", "0で割"),
        ("それに5を足して", "12"),
        ("明日は何曜日？", "2月29日（木）"),
        ("その日から3日後は？", "3月3日（日）"),
        ("来週の月曜は何日？", "3月4日"),
        ("その日まであと何日？", "あと5日"),
        ("2024年3月2日まで何日？", "あと3日"),
    ] {
        assert!(c.reply(s, today).is_some_and(|v| v.contains(want)), "{s}")
    }
    for s in [
        "タブを2つ開いて",
        "倍率を125%にして",
        "1+2を検索して",
        "来週の月曜は忙しい",
        "2024-01-01",
        "その結果を表示して",
    ] {
        assert!(c.reply(s, today).is_none(), "{s}")
    }
}
