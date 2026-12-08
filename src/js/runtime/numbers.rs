use super::{
    Error, ErrorKind, Native, ObjectId, ObjectKind, Realm, RuntimeResult, Value,
    intl::FormatMethod, number_text, properties::Attributes, to_u32,
};
use crate::js::lexer::{line_terminator, whitespace};

const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    ParseInt,
    ParseFloat,
    IsFinite,
    IsNaN,
    IsInteger,
    IsSafeInteger,
    ToLocaleString,
    ToFixed,
    ToExponential,
    ToPrecision,
    ToString,
}

impl Realm {
    pub(super) fn install_number_methods(&mut self, number: ObjectId, prototype: ObjectId) {
        let locale_string =
            self.function_builtin("toLocaleString", 0, Native::Number(Method::ToLocaleString));
        self.install_builtin_method(prototype, "toLocaleString", locale_string);
        let to_string = self.function_builtin("toString", 1, Native::Number(Method::ToString));
        self.install_builtin_method(prototype, "toString", to_string);
        let fixed = self.function_builtin("toFixed", 1, Native::Number(Method::ToFixed));
        self.install_builtin_method(prototype, "toFixed", fixed);
        let exponential =
            self.function_builtin("toExponential", 1, Native::Number(Method::ToExponential));
        self.install_builtin_method(prototype, "toExponential", exponential);
        let precision =
            self.function_builtin("toPrecision", 1, Native::Number(Method::ToPrecision));
        self.install_builtin_method(prototype, "toPrecision", precision);
        let constructor = &mut self.objects[number.0];
        for (key, value) in [
            ("EPSILON", f64::EPSILON),
            ("MAX_VALUE", f64::MAX),
            ("MIN_VALUE", f64::from_bits(1)),
            ("MAX_SAFE_INTEGER", MAX_SAFE_INTEGER),
            ("MIN_SAFE_INTEGER", -MAX_SAFE_INTEGER),
            ("NaN", f64::NAN),
            ("POSITIVE_INFINITY", f64::INFINITY),
            ("NEGATIVE_INFINITY", f64::NEG_INFINITY),
        ] {
            constructor
                .properties
                .insert(key.into(), Value::Number(value));
            constructor
                .descriptors
                .insert(key.into(), Attributes::data(false, false, false));
        }
        for (name, method, length) in [
            ("parseInt", Method::ParseInt, 2.0),
            ("parseFloat", Method::ParseFloat, 1.0),
            ("isFinite", Method::IsFinite, 1.0),
            ("isNaN", Method::IsNaN, 1.0),
            ("isInteger", Method::IsInteger, 1.0),
            ("isSafeInteger", Method::IsSafeInteger, 1.0),
        ] {
            let function = self.builtin(ObjectKind::Native(Native::Number(method)));
            let native = &mut self.objects[function.0];
            native
                .properties
                .insert("name".into(), Value::String(name.into()));
            native
                .properties
                .insert("length".into(), Value::Number(length));
            for key in ["name", "length"] {
                native
                    .descriptors
                    .insert(key.into(), Attributes::data(false, false, true));
            }
            self.install_builtin_method(number, name, function);
            if matches!(method, Method::ParseInt | Method::ParseFloat) {
                self.install_builtin_method(ObjectId(0), name, function);
            }
        }
    }

    pub(super) fn number_native(
        &mut self,
        method: Method,
        receiver: Value,
        args: Vec<Value>,
    ) -> RuntimeResult<Value> {
        if matches!(
            method,
            Method::ToLocaleString
                | Method::ToFixed
                | Method::ToExponential
                | Method::ToPrecision
                | Method::ToString
        ) {
            let value = match receiver {
                Value::Number(value) => value,
                Value::Object(id)
                    if matches!(self.objects[id.0].kind, ObjectKind::Boxed(Value::Number(_))) =>
                {
                    let ObjectKind::Boxed(Value::Number(value)) = self.objects[id.0].kind else {
                        unreachable!()
                    };
                    value
                }
                _ => return Err(Error::new(ErrorKind::Type, "Number receiver required").into()),
            };
            if matches!(method, Method::ToString) {
                let radix = match args.first() {
                    None | Some(Value::Undefined) => 10.0,
                    Some(radix) => self.as_number(radix.clone())?.trunc(),
                };
                if !(2.0..=36.0).contains(&radix) {
                    return Err(Error::new(ErrorKind::Range, "invalid number radix").into());
                }
                let output = if radix == 10.0 || !value.is_finite() {
                    number_text(value)
                } else {
                    format_radix(value, radix as u8)
                };
                self.charge(1 + output.len() / 8)?;
                return Ok(Value::String(output.as_str().into()));
            }
            if matches!(method, Method::ToFixed) {
                let digits = self.as_number(args.first().cloned().unwrap_or(Value::Undefined))?;
                let digits = if digits.is_nan() { 0.0 } else { digits.trunc() };
                if !(0.0..=100.0).contains(&digits) {
                    return Err(
                        Error::new(ErrorKind::Range, "invalid number of fraction digits").into(),
                    );
                }
                if !value.is_finite() || value.abs() >= 1e21 {
                    return self.as_string(Value::Number(value)).map(Value::String);
                }
                return Ok(Value::String(
                    fixed_decimal(value, digits as usize).as_str().into(),
                ));
            }
            if matches!(method, Method::ToExponential) {
                let digits = args.first().cloned().unwrap_or(Value::Undefined);
                if !value.is_finite() {
                    return Ok(Value::String(number_text(value).as_str().into()));
                }
                if matches!(digits, Value::Undefined) {
                    let text = format!("{value:e}");
                    return Ok(Value::String(text.as_str().into()));
                }
                let digits = self.as_number(digits)?;
                let digits = if digits.is_nan() { 0.0 } else { digits.trunc() };
                if !(0.0..=100.0).contains(&digits) {
                    return Err(Error::new(
                        ErrorKind::Range,
                        "invalid number of fraction digits",
                    )
                    .into());
                }
                let text = format!("{value:.*e}", digits as usize);
                return Ok(Value::String(text.as_str().into()));
            }
            if matches!(method, Method::ToPrecision) {
                let precision = args.first().cloned().unwrap_or(Value::Undefined);
                if matches!(precision, Value::Undefined) {
                    return self.as_string(Value::Number(value)).map(Value::String);
                }
                let precision = self.as_number(precision)?;
                if !value.is_finite() {
                    return Ok(Value::String(number_text(value).as_str().into()));
                }
                if !(1.0..=100.0).contains(&precision) {
                    return Err(Error::new(ErrorKind::Range, "invalid precision").into());
                }
                let text = format!("{value:.*}", (precision as usize).saturating_sub(1));
                return Ok(Value::String(text.as_str().into()));
            }
            let grouping = match args.get(1) {
                Some(options @ Value::Object(_)) => {
                    self.read_property(options, &"useGrouping".into())? != Value::Boolean(false)
                }
                _ => true,
            };
            let formatter = self.construct_intl_format(FormatMethod::NumberConstructor, args)?;
            let formatted = self.intl_format_native(
                FormatMethod::NumberFormat,
                formatter,
                vec![Value::Number(value)],
            )?;
            return Ok(if grouping {
                let Value::String(text) = formatted else {
                    unreachable!()
                };
                Value::String(group_decimal(&text.to_string_lossy()).as_str().into())
            } else {
                formatted
            });
        }
        let mut args = args.into_iter();
        let value = args.next().unwrap_or(Value::Undefined);
        if matches!(method, Method::ParseInt | Method::ParseFloat) {
            let text = self.as_string(value)?.to_string_lossy();
            self.charge(1 + text.len() / 8)?;
            let text = text.trim_start_matches(|ch| whitespace(ch) || line_terminator(ch));
            let value = if matches!(method, Method::ParseInt) {
                let radix = to_u32(self.as_number(args.next().unwrap_or(Value::Undefined))?) as i32;
                parse_integer(text, radix)
            } else {
                parse_decimal(text)
            };
            return Ok(Value::Number(value));
        }
        let Value::Number(value) = value else {
            return Ok(Value::Boolean(false));
        };
        Ok(Value::Boolean(match method {
            Method::IsFinite => value.is_finite(),
            Method::IsNaN => value.is_nan(),
            Method::IsInteger => value.is_finite() && value.fract() == 0.0,
            Method::IsSafeInteger => value.abs() <= MAX_SAFE_INTEGER && value.fract() == 0.0,
            _ => unreachable!(),
        }))
    }
}

fn format_radix(value: f64, radix: u8) -> String {
    const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let base = f64::from(radix);
    let magnitude = value.abs();
    let mut integer = magnitude.trunc();
    let mut fraction = magnitude - integer;
    let mut fractional_digits = Vec::new();
    if fraction != 0.0 {
        // Stop once the emitted prefix is within half an ULP of the input.
        let mut delta = (0.5 * (magnitude.next_up() - magnitude)).max(f64::from_bits(1));
        while fraction >= delta {
            fraction *= base;
            delta *= base;
            let digit = fraction as u8;
            fractional_digits.push(digit);
            fraction -= f64::from(digit);
            if (fraction > 0.5 || (fraction == 0.5 && digit % 2 == 1)) && fraction + delta > 1.0 {
                while let Some(last) = fractional_digits.pop() {
                    if last + 1 < radix {
                        fractional_digits.push(last + 1);
                        break;
                    }
                }
                if fractional_digits.is_empty() {
                    integer += 1.0;
                }
                break;
            }
        }
    }

    // When the low digits are below binary64 precision, emit zeros and
    // divide into the range where the remaining units can be distinguished.
    let mut whole = Vec::new();
    while integer / base >= MAX_SAFE_INTEGER + 1.0 {
        integer /= base;
        whole.push(0);
    }
    loop {
        let remainder = integer % base;
        whole.push(remainder as u8);
        integer = (integer - remainder) / base;
        if integer == 0.0 {
            break;
        }
    }

    let mut output = String::new();
    if value < 0.0 {
        output.push('-');
    }
    output.extend(
        whole
            .into_iter()
            .rev()
            .map(|digit| char::from(DIGITS[digit as usize])),
    );
    if !fractional_digits.is_empty() {
        output.push('.');
        output.extend(
            fractional_digits
                .into_iter()
                .map(|digit| char::from(DIGITS[digit as usize])),
        );
    }
    output
}

fn fixed_decimal(value: f64, precision: usize) -> String {
    use std::fmt::Write;
    let magnitude = value.abs();
    let mut output = String::new();
    if value < 0.0 {
        output.push('-');
    }
    write!(output, "{magnitude:.precision$}").unwrap();
    let bits = magnitude.to_bits();
    let exponent = (bits >> 52) as i32;
    let mantissa = (bits & ((1 << 52) - 1)) | if exponent == 0 { 0 } else { 1 << 52 };
    let trailing = mantissa.trailing_zeros();
    // The JS rule rounds exact decimal ties upward in magnitude. The Rust
    // formatter rounded a tie down if its lower neighbor was even.
    if mantissa != 0
        && exponent - 1075 + trailing as i32 == -(precision as i32) - 1
        && (mantissa >> trailing) % 4 == 1
    {
        let last = output.pop().unwrap();
        output.push(char::from(last as u8 + 1));
    }
    output
}

fn group_decimal(text: &str) -> String {
    let start = usize::from(text.starts_with('-'));
    let digits = text.as_bytes()[start..]
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if digits <= 3 {
        return text.to_owned();
    }
    let mut result = String::with_capacity(text.len() + digits / 3);
    result.push_str(&text[..start]);
    for index in 0..digits {
        if index > 0 && (digits - index) % 3 == 0 {
            result.push(',');
        }
        result.push(char::from(text.as_bytes()[start + index]));
    }
    result.push_str(&text[start + digits..]);
    result
}

fn parse_integer(text: &str, mut radix: i32) -> f64 {
    let (text, sign) = match text.as_bytes().first() {
        Some(b'-') => (&text[1..], -1.0),
        Some(b'+') => (&text[1..], 1.0),
        _ => (text, 1.0),
    };
    let hex = matches!(text.as_bytes().get(..2), Some(b"0x" | b"0X"));
    if hex && matches!(radix, 0 | 16) {
        radix = 16;
    } else if radix == 0 {
        radix = 10;
    }
    if !(2..=36).contains(&radix) {
        return f64::NAN;
    }
    let text = if hex && radix == 16 { &text[2..] } else { text };
    let digits = text
        .bytes()
        .take_while(|byte| char::from(*byte).is_digit(radix as u32))
        .count();
    if digits == 0 {
        return f64::NAN;
    }
    let digits = &text[..digits];
    let absolute = if radix == 10 {
        digits.parse::<f64>().unwrap_or(f64::INFINITY)
    } else {
        radix_integer(digits, radix as u32)
    };
    absolute * sign
}

// Accumulate at most the 1024 bits a finite binary64 can represent,
// then round the integer to the nearest binary64 with ties to even.
fn radix_integer(text: &str, radix: u32) -> f64 {
    let mut words = [0u32; 32];
    let mut used = 1;
    for digit in text.chars().map(|ch| ch.to_digit(radix).unwrap()) {
        let mut carry = u64::from(digit);
        for word in &mut words[..used] {
            carry += u64::from(*word) * u64::from(radix);
            *word = carry as u32;
            carry >>= 32;
        }
        if carry != 0 {
            if used == words.len() {
                return f64::INFINITY;
            }
            words[used] = carry as u32;
            used += 1;
        }
    }
    let bits = used * 32 - words[used - 1].leading_zeros() as usize;
    let shift = bits.saturating_sub(53);
    let bit = |index: usize| u64::from((words[index / 32] >> (index % 32)) & 1);
    let mut significant = 0u64;
    for index in (shift..bits).rev() {
        significant = (significant << 1) | bit(index);
    }
    if shift > 0
        && bit(shift - 1) != 0
        && (significant & 1 != 0 || (0..shift - 1).any(|index| bit(index) != 0))
    {
        significant += 1;
    }
    significant as f64 * 2.0f64.powi(shift as i32)
}

fn parse_decimal(text: &str) -> f64 {
    let bytes = text.as_bytes();
    let mut end = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    if text[end..].starts_with("Infinity") {
        return if bytes.first() == Some(&b'-') {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
    }
    let start = end;
    end += ascii_digits(&bytes[end..]);
    let whole = end - start;
    let mut fraction = 0;
    if bytes.get(end) == Some(&b'.') {
        end += 1;
        fraction = ascii_digits(&bytes[end..]);
        end += fraction;
    }
    if whole + fraction == 0 {
        return f64::NAN;
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let mut exponent = end + 1;
        exponent += usize::from(matches!(bytes.get(exponent), Some(b'+' | b'-')));
        let digits = ascii_digits(&bytes[exponent..]);
        if digits != 0 {
            end = exponent + digits;
        }
    }
    text[..end].parse().unwrap_or(f64::NAN)
}

fn ascii_digits(bytes: &[u8]) -> usize {
    bytes
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count()
}
