use super::{
    Error, ErrorKind, Native, ObjectKind, Realm, RuntimeResult, Value, properties::Attributes,
    symbols::WellKnown,
};
use crate::js::BigInt;

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Constructor,
    ToString,
    ValueOf,
    ToLocaleString,
    AsIntN,
    AsUintN,
}

impl Realm {
    pub(super) fn install_bigint(&mut self) {
        let prototype = self.builtin(ObjectKind::Ordinary);
        self.intrinsics.primitive_prototypes[4] = Some(prototype);
        let constructor = self.function_builtin("BigInt", 1, Native::BigInt(Method::Constructor));
        self.link_constructor(constructor, prototype);
        self.define_global("BigInt", constructor);
        for (name, length, method) in [
            ("toString", 0, Method::ToString),
            ("valueOf", 0, Method::ValueOf),
            ("toLocaleString", 0, Method::ToLocaleString),
        ] {
            let function = self.function_builtin(name, length, Native::BigInt(method));
            self.install_builtin_method(prototype, name, function);
        }
        for (name, method) in [("asIntN", Method::AsIntN), ("asUintN", Method::AsUintN)] {
            let function = self.function_builtin(name, 2, Native::BigInt(method));
            self.install_builtin_method(constructor, name, function);
        }
        self.symbol_property(
            prototype,
            self.symbol_key(WellKnown::ToStringTag),
            Value::String("BigInt".into()),
            Attributes::data(false, false, true),
        );
    }

    pub(super) fn bigint_native(
        &mut self,
        method: Method,
        receiver: Value,
        arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        if matches!(method, Method::Constructor) {
            let value = arguments.into_iter().next().unwrap_or(Value::Undefined);
            let primitive = self.normalized(value, false)?;
            if let Value::Number(number) = primitive {
                return BigInt::from_f64_integer(number)
                    .map(Value::BigInt)
                    .ok_or_else(|| {
                        Error::new(
                            ErrorKind::Range,
                            "the number cannot be represented as a BigInt",
                        )
                        .into()
                    });
            }
            return self.to_bigint(primitive).map(Value::BigInt);
        }
        if matches!(method, Method::AsIntN | Method::AsUintN) {
            let bits = arguments.first().cloned().unwrap_or(Value::Undefined);
            let bits = self.as_number(bits)?;
            let bits = if bits.is_nan() { 0.0 } else { bits.trunc() };
            if bits < 0.0 || bits > 9_007_199_254_740_991.0 {
                return Err(Error::new(ErrorKind::Range, "invalid bit count").into());
            }
            if bits > 1_000_000.0 {
                return Err(Error::new(ErrorKind::Range, "bit count is too large").into());
            }
            let bits = bits as u32;
            let value = arguments.get(1).cloned().unwrap_or(Value::Undefined);
            let value = self.to_bigint(value)?;
            if bits == 0 {
                return Ok(Value::BigInt(BigInt::zero()));
            }
            let modulus = BigInt::from_u64(1).shl(u64::from(bits));
            let mut remainder = value
                .div_rem(&modulus)
                .map(|pair| pair.1)
                .unwrap_or_default();
            if remainder.is_negative() {
                remainder = remainder.add(&modulus);
            }
            if matches!(method, Method::AsIntN) {
                let half = BigInt::from_u64(1).shl(u64::from(bits - 1));
                if remainder.cmp(&half) != std::cmp::Ordering::Less {
                    remainder = remainder.sub(&modulus);
                }
            }
            return Ok(Value::BigInt(remainder));
        }
        let big = self.bigint_receiver(receiver)?;
        match method {
            Method::ValueOf => Ok(Value::BigInt(big)),
            Method::ToString => {
                let radix = arguments.first().cloned().unwrap_or(Value::Undefined);
                let radix = if radix == Value::Undefined {
                    10.0
                } else {
                    self.as_number(radix)?
                };
                if !(2.0..=36.0).contains(&radix) || radix.fract() != 0.0 {
                    return Err(Error::new(ErrorKind::Range, "invalid radix").into());
                }
                Ok(Value::String(
                    big.to_string_radix(radix as u32).as_str().into(),
                ))
            }
            _ => Ok(Value::String(big.to_string_radix(10).as_str().into())),
        }
    }

    fn bigint_receiver(&mut self, receiver: Value) -> RuntimeResult<BigInt> {
        match receiver {
            Value::BigInt(big) => Ok(big),
            Value::Object(id) => match &self.objects[id.0].kind {
                ObjectKind::Boxed(Value::BigInt(big)) => Ok(big.clone()),
                _ => Err(Error::new(
                    ErrorKind::Type,
                    "BigInt method called on incompatible receiver",
                )
                .into()),
            },
            _ => Err(Error::new(
                ErrorKind::Type,
                "BigInt method called on incompatible receiver",
            )
            .into()),
        }
    }

    pub(super) fn to_bigint(&mut self, value: Value) -> RuntimeResult<BigInt> {
        match value {
            Value::BigInt(big) => Ok(big),
            Value::Boolean(true) => Ok(BigInt::from_u64(1)),
            Value::Boolean(false) => Ok(BigInt::zero()),
            Value::Number(_) => {
                Err(Error::new(ErrorKind::Type, "cannot convert a number to a BigInt").into())
            }
            Value::String(text) => {
                let text = text.to_string_lossy();
                self.charge(1 + text.len())?;
                string_to_bigint(&text).ok_or_else(|| {
                    Error::new(ErrorKind::Syntax, "cannot convert the string to a BigInt").into()
                })
            }
            Value::Undefined | Value::Null => Err(Error::new(
                ErrorKind::Type,
                "cannot convert undefined or null to a BigInt",
            )
            .into()),
            Value::Symbol(_) => {
                Err(Error::new(ErrorKind::Type, "cannot convert a symbol to a BigInt").into())
            }
            Value::Object(_) => {
                let primitive = self.to_primitive(value, "number")?;
                self.to_bigint(primitive)
            }
        }
    }

    pub(super) fn bigint_binary(
        &mut self,
        op: &str,
        left: Value,
        right: Value,
    ) -> RuntimeResult<Value> {
        use std::cmp::Ordering;
        if matches!(op, "<" | "<=" | ">" | ">=") {
            let order = match (&left, &right) {
                (Value::BigInt(left), Value::BigInt(right)) => Some(left.cmp(right)),
                (Value::BigInt(left), other) => self.compare_bigint_value(left, other)?,
                (other, Value::BigInt(right)) => self
                    .compare_bigint_value(right, other)?
                    .map(|order| order.reverse()),
                _ => None,
            };
            return Ok(Value::Boolean(order.is_some_and(|order| match op {
                "<" => order == Ordering::Less,
                "<=" => order != Ordering::Greater,
                ">" => order == Ordering::Greater,
                _ => order != Ordering::Less,
            })));
        }
        let (Value::BigInt(left), Value::BigInt(right)) = (&left, &right) else {
            return Err(Error::new(ErrorKind::Type, "cannot mix BigInt and other types").into());
        };
        let division_by_zero = || Error::new(ErrorKind::Range, "BigInt division by zero");
        let result = match op {
            "+" => left.add(right),
            "-" => left.sub(right),
            "*" => left.mul(right),
            "/" => left
                .div_rem(right)
                .map(|pair| pair.0)
                .ok_or_else(division_by_zero)?,
            "%" => left
                .div_rem(right)
                .map(|pair| pair.1)
                .ok_or_else(division_by_zero)?,
            "**" => left.pow(right).ok_or_else(|| {
                Error::new(ErrorKind::Range, "BigInt exponent must be non-negative")
            })?,
            "&" => left.bit_and(right),
            "|" => left.bit_or(right),
            "^" => left.bit_xor(right),
            ">>>" => {
                return Err(
                    Error::new(ErrorKind::Type, "BigInt has no unsigned right shift").into(),
                );
            }
            "<<" | ">>" => {
                let shift = right.to_i64().ok_or_else(|| {
                    Error::new(ErrorKind::Range, "BigInt shift count is too large")
                })?;
                let left_shift = if op == "<<" { shift >= 0 } else { shift < 0 };
                let magnitude = shift.unsigned_abs();
                if magnitude > 1_000_000 {
                    return Err(
                        Error::new(ErrorKind::Range, "BigInt shift count is too large").into(),
                    );
                }
                if left_shift {
                    left.shl(magnitude)
                } else {
                    left.shr(magnitude)
                }
            }
            _ => unreachable!(),
        };
        Ok(Value::BigInt(result))
    }

    pub(super) fn bigint_equal(&mut self, left: Value, right: Value) -> RuntimeResult<bool> {
        let (big, other) = match (&left, &right) {
            (Value::BigInt(big), other) => (big.clone(), other.clone()),
            (other, Value::BigInt(big)) => (big.clone(), other.clone()),
            _ => unreachable!(),
        };
        Ok(match other {
            Value::BigInt(other) => other == big,
            Value::Number(number) => {
                BigInt::from_f64_integer(number).is_some_and(|other| other == big)
            }
            Value::String(text) => {
                string_to_bigint(&text.to_string_lossy()).is_some_and(|other| other == big)
            }
            Value::Boolean(_) | Value::Null | Value::Undefined => false,
            Value::Symbol(_) => false,
            Value::Object(_) => unreachable!(),
        })
    }

    fn compare_bigint_value(
        &mut self,
        big: &BigInt,
        other: &Value,
    ) -> RuntimeResult<Option<std::cmp::Ordering>> {
        use std::cmp::Ordering;
        // IsLessThan parses an integer string exactly. Invalid syntax is unordered.
        if let Value::String(text) = other {
            self.charge(1 + text.units().len())?;
            return Ok(string_to_bigint(&text.to_string_lossy()).map(|n| big.cmp(&n)));
        }
        let number = self.as_number(other.clone())?;
        if !number.is_finite() {
            return Ok(0.0_f64.partial_cmp(&number));
        }
        let floor = BigInt::from_f64_integer(number.floor());
        Ok(floor.map(|floor| match big.cmp(&floor) {
            Ordering::Equal if number.fract() != 0.0 => Ordering::Less,
            order => order,
        }))
    }
}

pub(super) fn string_to_bigint(text: &str) -> Option<BigInt> {
    let text = text
        .trim_matches(|c| crate::js::lexer::whitespace(c) || crate::js::lexer::line_terminator(c));
    let (signed, negative, body) = match text.as_bytes().first() {
        Some(b'-') => (true, true, &text[1..]),
        Some(b'+') => (true, false, &text[1..]),
        _ => (false, false, text),
    };
    if body.is_empty() {
        return if text.is_empty() {
            Some(BigInt::zero())
        } else {
            None
        };
    }
    let (radix, digits) = match body.as_bytes().get(..2) {
        Some(b"0x" | b"0X") => (16, &body[2..]),
        Some(b"0o" | b"0O") => (8, &body[2..]),
        Some(b"0b" | b"0B") => (2, &body[2..]),
        _ => (10, body),
    };
    // StringToBigInt only allows a sign in front of plain decimal digits.
    if signed && radix != 10 {
        return None;
    }
    let magnitude = BigInt::parse_digits(digits, radix)?;
    Some(if negative { magnitude.neg() } else { magnitude })
}
