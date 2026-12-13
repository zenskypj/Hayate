use std::f64::consts;

use super::{
    Error, ErrorKind, Native, ObjectKind, Realm, RuntimeResult, Value, properties::Attributes,
    to_u32,
};

#[derive(Clone, Copy, Debug)]
pub(super) enum Method {
    Unary(fn(f64) -> f64),
    Binary(fn(f64, f64) -> f64),
    Maximum,
    Minimum,
    Hypot,
    Random,
    SumPrecise,
}

impl Realm {
    pub(super) fn install_math(&mut self) {
        use Method::*;
        let math = self.builtin(ObjectKind::Math);
        for (name, value) in [
            ("E", consts::E),
            ("LN2", consts::LN_2),
            ("LN10", consts::LN_10),
            ("LOG2E", consts::LOG2_E),
            ("LOG10E", consts::LOG10_E),
            ("PI", consts::PI),
            ("SQRT1_2", consts::FRAC_1_SQRT_2),
            ("SQRT2", consts::SQRT_2),
        ] {
            let object = &mut self.objects[math.0];
            object.properties.insert(name.into(), Value::Number(value));
            object
                .descriptors
                .insert(name.into(), Attributes::data(false, false, false));
        }
        for (name, method) in [
            ("abs", Unary(f64::abs)),
            ("acos", Unary(f64::acos)),
            ("acosh", Unary(f64::acosh)),
            ("asin", Unary(f64::asin)),
            ("asinh", Unary(f64::asinh)),
            ("atan", Unary(f64::atan)),
            ("atan2", Binary(f64::atan2)),
            ("atanh", Unary(f64::atanh)),
            ("cbrt", Unary(f64::cbrt)),
            ("ceil", Unary(f64::ceil)),
            ("clz32", Unary(|x| f64::from(to_u32(x).leading_zeros()))),
            ("cos", Unary(f64::cos)),
            ("cosh", Unary(f64::cosh)),
            ("exp", Unary(f64::exp)),
            ("expm1", Unary(f64::exp_m1)),
            ("floor", Unary(f64::floor)),
            ("f16round", Unary(round_binary16)),
            ("f16round", Unary(super::binary::float16::round)),
            ("fround", Unary(|x| f64::from(x as f32))),
            ("hypot", Hypot),
            (
                "imul",
                Binary(|a, b| f64::from(to_u32(a).wrapping_mul(to_u32(b)) as i32)),
            ),
            ("log", Unary(f64::ln)),
            ("log1p", Unary(f64::ln_1p)),
            ("log10", Unary(f64::log10)),
            ("log2", Unary(f64::log2)),
            ("max", Maximum),
            ("min", Minimum),
            ("pow", Binary(power)),
            ("random", Random),
            ("round", Unary(round)),
            (
                "sign",
                Unary(|x| {
                    if x == 0.0 || x.is_nan() {
                        x
                    } else {
                        x.signum()
                    }
                }),
            ),
            ("sin", Unary(f64::sin)),
            ("sinh", Unary(f64::sinh)),
            ("sqrt", Unary(f64::sqrt)),
            ("sumPrecise", SumPrecise),
            ("tan", Unary(f64::tan)),
            ("tanh", Unary(f64::tanh)),
            ("trunc", Unary(f64::trunc)),
        ] {
            let length = match method {
                Random => 0.0,
                Unary(_) | SumPrecise => 1.0,
                _ => 2.0,
            };
            let function = self.builtin(ObjectKind::Native(Native::Math(method)));
            let object = &mut self.objects[function.0];
            object
                .properties
                .insert("name".into(), Value::String(name.into()));
            object
                .properties
                .insert("length".into(), Value::Number(length));
            for key in ["name", "length"] {
                object
                    .descriptors
                    .insert(key.into(), Attributes::data(false, false, true));
            }
            self.install_builtin_method(math, name, function);
        }
        self.define_global("Math", math);
    }

    pub(super) fn math_native(
        &mut self,
        method: Method,
        mut arguments: Vec<Value>,
    ) -> RuntimeResult<Value> {
        let number = match method {
            Method::SumPrecise => {
                self.sum_precise(arguments.into_iter().next().unwrap_or(Value::Undefined))?
            }
            Method::Random => {
                let mut bytes = [0; 8];
                getrandom::getrandom(&mut bytes)
                    .map_err(|_| Error::new(ErrorKind::Type, "random source unavailable"))?;
                let bits = u64::from_le_bytes(bytes) >> 11;
                bits as f64 / 9_007_199_254_740_992.0
            }
            Method::Unary(apply) => {
                apply(self.as_number(arguments.into_iter().next().unwrap_or(Value::Undefined))?)
            }
            Method::Binary(apply) => {
                let mut values = arguments.into_iter();
                let x = self.as_number(values.next().unwrap_or(Value::Undefined))?;
                let y = self.as_number(values.next().unwrap_or(Value::Undefined))?;
                apply(x, y)
            }
            Method::Hypot | Method::Maximum | Method::Minimum => {
                self.charge(arguments.len())?;
                let values = arguments
                    .drain(..)
                    .map(|value| self.as_number(value))
                    .collect::<RuntimeResult<Vec<_>>>()?;
                match method {
                    Method::Hypot => hypot(&values),
                    Method::Maximum => extremum(&values, true),
                    Method::Minimum => extremum(&values, false),
                    _ => unreachable!(),
                }
            }
        };
        Ok(Value::Number(number))
    }

    fn sum_precise(&mut self, items: Value) -> RuntimeResult<f64> {
        use crate::js::BigInt;

        let mut iterator = self.iterate(items)?;
        // Every binary64 number is an integer multiple of 2^-1074. An
        // exact integer accumulator avoids intermediate rounding/overflow;
        // it needs at most 2151 bits even at the specification's item limit.
        let mut sum = BigInt::zero();
        let mut count = 0_u64;
        let mut negative_zero_only = true;
        let (mut positive_infinity, mut negative_infinity, mut nan) = (false, false, false);
        while let Some(value) = iterator.next(self)? {
            if count >= 9_007_199_254_740_991 {
                let _ = iterator.close(self);
                return Err(Error::new(
                    ErrorKind::Range,
                    "Math.sumPrecise iteration limit exceeded",
                )
                .into());
            }
            let Value::Number(number) = value else {
                let _ = iterator.close(self);
                return Err(Error::new(
                    ErrorKind::Type,
                    "Math.sumPrecise requires Number elements",
                )
                .into());
            };
            count += 1;
            if number.to_bits() != (-0.0_f64).to_bits() {
                negative_zero_only = false;
            }
            if number.is_nan() {
                nan = true;
            } else if number == f64::INFINITY {
                positive_infinity = true;
            } else if number == f64::NEG_INFINITY {
                negative_infinity = true;
            } else if number != 0.0 && !nan && !positive_infinity && !negative_infinity {
                let bits = number.to_bits();
                let exponent = (bits >> 52) & 0x7ff;
                let significand = bits & ((1_u64 << 52) - 1);
                let value = if exponent == 0 {
                    BigInt::from_u64(significand)
                } else {
                    BigInt::from_u64(significand | (1_u64 << 52)).shl(exponent - 1)
                };
                self.charge(1 + sum.bit_length().max(value.bit_length()) / 32)?;
                sum = if number.is_sign_negative() {
                    sum.sub(&value)
                } else {
                    sum.add(&value)
                };
            }
        }
        Ok(if nan || positive_infinity && negative_infinity {
            f64::NAN
        } else if positive_infinity {
            f64::INFINITY
        } else if negative_infinity {
            f64::NEG_INFINITY
        } else if negative_zero_only {
            -0.0
        } else {
            round_precise_sum(&sum)
        })
    }
}

fn round_precise_sum(sum: &crate::js::BigInt) -> f64 {
    use crate::js::BigInt;
    use std::cmp::Ordering;

    let sign = if sum.is_negative() { 1_u64 << 63 } else { 0 };
    let magnitude = sum.abs();
    let length = magnitude.bit_length();
    if length <= 52 {
        return f64::from_bits(sign | magnitude.to_u64().unwrap());
    }
    let mut shift = (length - 53) as u64;
    let high = magnitude.shr(shift);
    let mut significand = high.to_u64().unwrap();
    if shift > 0 {
        let remainder = magnitude.sub(&high.shl(shift));
        let half = BigInt::from_u64(1).shl(shift - 1);
        if remainder.cmp(&half) == Ordering::Greater
            || remainder.cmp(&half) == Ordering::Equal && significand & 1 != 0
        {
            significand += 1;
            if significand == 1_u64 << 53 {
                significand >>= 1;
                shift += 1;
            }
        }
    }
    if shift >= 2046 {
        return f64::from_bits(sign | f64::INFINITY.to_bits());
    }
    f64::from_bits(sign | ((shift + 1) << 52) | (significand & ((1_u64 << 52) - 1)))
}

fn round_binary16(x: f64) -> f64 {
    const MIN_NORMAL: f64 = 1.0 / 16_384.0;
    const SUBNORMAL_STEP: f64 = 1.0 / 16_777_216.0;
    let magnitude = x.abs();
    if !magnitude.is_finite() {
        return x;
    }
    if magnitude >= 65_520.0 {
        return f64::INFINITY.copysign(x);
    }
    let quantum = if magnitude < MIN_NORMAL {
        SUBNORMAL_STEP
    } else {
        // Binary16 has ten stored fraction bits. Scale by the exact step
        // at this exponent so rounding never goes through a binary32 value.
        let biased_exponent = magnitude.to_bits() >> 52;
        f64::from_bits((biased_exponent - 10) << 52)
    };
    ((magnitude / quantum).round_ties_even() * quantum).copysign(x)
}

fn round(x: f64) -> f64 {
    if !x.is_finite() || x == 0.0 {
        return x;
    }
    let lower = x.floor();
    let rounded = if x - lower < 0.5 { lower } else { lower + 1.0 };
    rounded.copysign(x)
}

pub(super) fn power(base: f64, exponent: f64) -> f64 {
    if exponent.is_nan() || exponent.is_infinite() && base.abs() == 1.0 {
        return f64::NAN;
    }
    if exponent == 0.0 {
        return 1.0;
    }
    base.powf(exponent)
}

fn hypot(values: &[f64]) -> f64 {
    if values.iter().any(|value| value.is_infinite()) {
        return f64::INFINITY;
    }
    if values.iter().any(|value| value.is_nan()) {
        return f64::NAN;
    }
    let largest = values.iter().map(|value| value.abs()).fold(0.0, f64::max);
    if largest == 0.0 {
        return 0.0;
    }
    let sum: f64 = values.iter().map(|value| (value / largest).powi(2)).sum();
    sum.sqrt() * largest
}

fn extremum(values: &[f64], max: bool) -> f64 {
    let mut best = if max {
        f64::NEG_INFINITY
    } else {
        f64::INFINITY
    };
    for &value in values {
        if value.is_nan() {
            return value;
        }
        let better = if max { value > best } else { value < best };
        if better || value == 0.0 && best == 0.0 && value.is_sign_positive() == max {
            best = value;
        }
    }
    best
}
