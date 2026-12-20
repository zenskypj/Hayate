//! Arbitrary-precision integers for the `BigInt` primitive.
//!
//! Values are sign plus little-endian base 2^32 limbs with no trailing zero
//! limbs; zero is `negative: false, limbs: []`. Bitwise operators and shifts
//! use two's complement semantics like the language requires.

use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct BigInt {
    negative: bool,
    limbs: Arc<[u32]>,
}

pub(super) mod persistent {
    use super::BigInt;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    pub fn serialize<S: Serializer>(v: &BigInt, s: S) -> Result<S::Ok, S::Error> {
        (v.negative, &v.limbs).serialize(s)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<BigInt, D::Error> {
        let (negative, limbs) = <(bool, Vec<u32>)>::deserialize(d)?;
        Ok(BigInt::from_magnitude(limbs, negative))
    }
}

impl Default for BigInt {
    fn default() -> Self {
        Self::zero()
    }
}

impl BigInt {
    pub fn zero() -> Self {
        Self {
            negative: false,
            limbs: Arc::default(),
        }
    }

    pub fn from_i64(value: i64) -> Self {
        if value < 0 {
            let magnitude = value.unsigned_abs();
            let mut result = Self::from_u64(magnitude);
            result.negative = !result.is_zero();
            result
        } else {
            Self::from_u64(value as u64)
        }
    }

    pub fn from_u64(value: u64) -> Self {
        let limbs = [value as u32, (value >> 32) as u32];
        let count = usize::from(value != 0) + usize::from(limbs[1] != 0);
        Self {
            negative: false,
            limbs: Arc::from(&limbs[..count]),
        }
    }

    pub fn is_zero(&self) -> bool {
        self.limbs.is_empty()
    }

    pub fn is_negative(&self) -> bool {
        self.negative
    }

    pub fn is_odd(&self) -> bool {
        self.limbs.first().is_some_and(|limb| limb & 1 == 1)
    }

    /// Low two's-complement bits for the BigInt buffer element conversions.
    pub(super) fn wrapping_u64(&self) -> u64 {
        let low = u64::from(self.limbs.first().copied().unwrap_or(0));
        let high = u64::from(self.limbs.get(1).copied().unwrap_or(0));
        let bits = low | (high << 32);
        if self.negative {
            bits.wrapping_neg()
        } else {
            bits
        }
    }

    pub(super) fn to_i128(&self) -> Option<i128> {
        let mut value = 0i128;
        for &limb in self.limbs.iter().rev() {
            let digit = i128::from(limb);
            value = value.checked_mul(1 << 32)?.checked_add(if self.negative {
                -digit
            } else {
                digit
            })?;
        }
        Some(value)
    }

    pub fn to_i64(&self) -> Option<i64> {
        if self.limbs.len() > 2 {
            return None;
        }
        let magnitude = self.limbs.first().copied().unwrap_or(0) as u64
            | (self.limbs.get(1).copied().unwrap_or(0) as u64) << 32;
        if self.negative {
            if magnitude > 1 << 63 {
                return None;
            }
            Some((magnitude as i64).wrapping_neg())
        } else {
            i64::try_from(magnitude).ok()
        }
    }

    pub fn neg(&self) -> Self {
        if self.is_zero() {
            return Self::zero();
        }
        Self {
            negative: !self.negative,
            limbs: self.limbs.clone(),
        }
    }

    pub fn abs(&self) -> Self {
        Self {
            negative: false,
            limbs: self.limbs.clone(),
        }
    }

    /// Parses ASCII digits in `radix` (2..=36) without a sign.
    pub fn parse_digits(text: &str, radix: u32) -> Option<Self> {
        if text.is_empty() || !(2..=36).contains(&radix) {
            return None;
        }
        let mut limbs = Vec::new();
        for ch in text.chars() {
            let digit = ch.to_digit(radix)?;
            Self::accumulate_digit(&mut limbs, radix, digit);
        }
        Some(Self::from_magnitude(limbs, false))
    }

    pub fn to_string_radix(&self, radix: u32) -> String {
        if self.is_zero() {
            return "0".to_owned();
        }
        let radix = radix.clamp(2, 36);
        let mut magnitude = self.limbs.to_vec();
        let mut digits = Vec::new();
        while !magnitude.is_empty() {
            let remainder = div_small(&mut magnitude, radix);
            digits.push(char::from_digit(remainder, radix).unwrap());
        }
        if self.negative {
            digits.push('-');
        }
        digits.iter().rev().collect()
    }

    pub fn cmp_abs(&self, other: &Self) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        match self.limbs.len().cmp(&other.limbs.len()) {
            Ordering::Equal => {}
            order => return order,
        }
        for index in (0..self.limbs.len()).rev() {
            match self.limbs[index].cmp(&other.limbs[index]) {
                Ordering::Equal => {}
                order => return order,
            }
        }
        Ordering::Equal
    }

    pub fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        match (self.negative, other.negative) {
            (false, true) => Ordering::Greater,
            (true, false) => Ordering::Less,
            (false, false) => self.cmp_abs(other),
            (true, true) => other.cmp_abs(self),
        }
    }

    pub fn add(&self, other: &Self) -> Self {
        match (self.negative, other.negative) {
            (false, false) => Self::from_magnitude(add_magnitude(&self.limbs, &other.limbs), false),
            (true, true) => Self::from_magnitude(add_magnitude(&self.limbs, &other.limbs), true),
            _ => match self.cmp_abs(other) {
                std::cmp::Ordering::Greater => {
                    Self::from_magnitude(sub_magnitude(&self.limbs, &other.limbs), self.negative)
                }
                std::cmp::Ordering::Less => {
                    Self::from_magnitude(sub_magnitude(&other.limbs, &self.limbs), other.negative)
                }
                std::cmp::Ordering::Equal => Self::zero(),
            },
        }
    }

    pub fn sub(&self, other: &Self) -> Self {
        self.add(&other.neg())
    }

    pub fn mul(&self, other: &Self) -> Self {
        if self.is_zero() || other.is_zero() {
            return Self::zero();
        }
        let mut product = vec![0u32; self.limbs.len() + other.limbs.len()];
        for (left_index, &left) in self.limbs.iter().enumerate() {
            let mut carry = 0u64;
            for (right_index, &right) in other.limbs.iter().enumerate() {
                let index = left_index + right_index;
                let total = u64::from(left) * u64::from(right) + u64::from(product[index]) + carry;
                product[index] = total as u32;
                carry = total >> 32;
            }
            let mut index = left_index + other.limbs.len();
            while carry != 0 {
                let total = u64::from(product[index]) + carry;
                product[index] = total as u32;
                carry = total >> 32;
                index += 1;
            }
        }
        Self::from_magnitude(product, self.negative != other.negative)
    }

    /// Truncating division. `None` when the divisor is zero.
    pub fn div_rem(&self, other: &Self) -> Option<(Self, Self)> {
        if other.is_zero() {
            return None;
        }
        let (quotient, remainder) = div_rem_magnitude(&self.limbs, &other.limbs);
        Some((
            Self::from_magnitude(quotient, self.negative != other.negative),
            Self::from_magnitude(remainder, self.negative),
        ))
    }

    pub fn pow(&self, exponent: &Self) -> Option<Self> {
        if exponent.negative {
            return None;
        }
        let mut count = exponent.to_u64()?;
        let mut base = self.clone();
        let mut result = Self::from_u64(1);
        if base.bit_length().saturating_mul(count as usize) > 4_000_000 {
            return None;
        }
        while count > 0 {
            if count & 1 == 1 {
                result = result.mul(&base);
            }
            count >>= 1;
            if count > 0 {
                base = base.mul(&base);
            }
        }
        Some(result)
    }

    /// Exact conversion of a finite float with no fractional part.
    pub fn from_f64_integer(value: f64) -> Option<Self> {
        if !value.is_finite() || value.fract() != 0.0 {
            return None;
        }
        if value == 0.0 {
            return Some(Self::zero());
        }
        let bits = value.to_bits();
        let negative = bits >> 63 == 1;
        let exponent = ((bits >> 52) & 0x7ff) as i32 - 1023;
        let mantissa = (bits & ((1u64 << 52) - 1)) | (1u64 << 52);
        let mut magnitude = Self::from_u64(mantissa);
        let shift = exponent - 52;
        magnitude = if shift >= 0 {
            magnitude.shl(shift as u64)
        } else {
            magnitude.shr((-shift) as u64)
        };
        Some(if negative { magnitude.neg() } else { magnitude })
    }

    /// Nearest float, used by `Number(bigint)` and comparisons.
    pub fn to_f64(&self) -> f64 {
        let mut value = 0.0f64;
        for &limb in self.limbs.iter().rev() {
            value = value * 4_294_967_296.0 + f64::from(limb);
        }
        if self.negative { -value } else { value }
    }

    pub fn bit_length(&self) -> usize {
        match self.limbs.last() {
            None => 0,
            Some(&top) => self.limbs.len() * 32 - top.leading_zeros() as usize,
        }
    }

    pub fn shl(&self, count: u64) -> Self {
        if self.is_zero() || count == 0 {
            return self.clone();
        }
        let limb_shift = (count / 32) as usize;
        let bit_shift = (count % 32) as u32;
        let mut limbs = vec![0u32; limb_shift + self.limbs.len() + 1];
        if bit_shift == 0 {
            for (index, &limb) in self.limbs.iter().enumerate() {
                limbs[limb_shift + index] = limb;
            }
        } else {
            let mut carry = 0u32;
            for (index, &limb) in self.limbs.iter().enumerate() {
                limbs[limb_shift + index] = (limb << bit_shift) | carry;
                carry = limb >> (32 - bit_shift);
            }
            limbs[limb_shift + self.limbs.len()] = carry;
        }
        Self::from_magnitude(limbs, self.negative)
    }

    /// Arithmetic right shift (floor division by 2^count).
    pub fn shr(&self, count: u64) -> Self {
        if count == 0 {
            return self.clone();
        }
        if self.negative {
            let magnitude = self.abs();
            let one = Self::from_u64(1);
            let ceil = magnitude
                .add(&one.shl(count).sub(&one))
                .shr_magnitude(count);
            return Self::from_magnitude(ceil, true);
        }
        Self::from_magnitude(self.shr_magnitude(count), false)
    }

    fn shr_magnitude(&self, count: u64) -> Vec<u32> {
        let limb_shift = (count / 32) as usize;
        let bit_shift = (count % 32) as u32;
        if limb_shift >= self.limbs.len() {
            return Vec::new();
        }
        let mut limbs = vec![0u32; self.limbs.len() - limb_shift];
        if bit_shift == 0 {
            for (index, &limb) in self.limbs[limb_shift..].iter().enumerate() {
                limbs[index] = limb;
            }
        } else {
            for index in 0..limbs.len() {
                let low = self.limbs[limb_shift + index] >> bit_shift;
                let high = self
                    .limbs
                    .get(limb_shift + index + 1)
                    .map_or(0, |limb| limb << (32 - bit_shift));
                limbs[index] = low | high;
            }
        }
        Self::trim(&mut limbs);
        limbs
    }

    pub fn bit_and(&self, other: &Self) -> Self {
        let width = self.limbs.len().max(other.limbs.len()) + 1;
        let left = self.to_twos(width);
        let right = other.to_twos(width);
        let limbs: Vec<u32> = left
            .iter()
            .zip(&right)
            .map(|(left, right)| left & right)
            .collect();
        Self::from_twos(limbs)
    }

    pub fn bit_or(&self, other: &Self) -> Self {
        let width = self.limbs.len().max(other.limbs.len()) + 1;
        let left = self.to_twos(width);
        let right = other.to_twos(width);
        let limbs: Vec<u32> = left
            .iter()
            .zip(&right)
            .map(|(left, right)| left | right)
            .collect();
        Self::from_twos(limbs)
    }

    pub fn bit_xor(&self, other: &Self) -> Self {
        let width = self.limbs.len().max(other.limbs.len()) + 1;
        let left = self.to_twos(width);
        let right = other.to_twos(width);
        let limbs: Vec<u32> = left
            .iter()
            .zip(&right)
            .map(|(left, right)| left ^ right)
            .collect();
        Self::from_twos(limbs)
    }

    pub fn bit_not(&self) -> Self {
        self.neg().sub(&Self::from_u64(1))
    }

    pub fn to_u64(&self) -> Option<u64> {
        if self.negative || self.limbs.len() > 2 {
            return None;
        }
        Some(
            self.limbs.first().copied().unwrap_or(0) as u64
                | (self.limbs.get(1).copied().unwrap_or(0) as u64) << 32,
        )
    }

    fn from_magnitude(mut limbs: Vec<u32>, negative: bool) -> Self {
        Self::trim(&mut limbs);
        let negative = negative && !limbs.is_empty();
        Self {
            negative,
            limbs: limbs.into(),
        }
    }

    fn trim(limbs: &mut Vec<u32>) {
        while limbs.last() == Some(&0) {
            limbs.pop();
        }
    }

    fn to_twos(&self, width: usize) -> Vec<u32> {
        let mut limbs = self.limbs.to_vec();
        limbs.resize(width, 0);
        if !self.negative {
            return limbs;
        }
        // Two's complement: invert and add one over the same width.
        for limb in &mut limbs {
            *limb = !*limb;
        }
        let mut carry = 1u64;
        for limb in &mut limbs {
            let total = u64::from(*limb) + carry;
            *limb = total as u32;
            carry = total >> 32;
        }
        limbs
    }

    fn from_twos(mut limbs: Vec<u32>) -> Self {
        let negative = limbs.last().is_some_and(|limb| limb & 0x8000_0000 != 0);
        if !negative {
            return Self::from_magnitude(limbs, false);
        }
        for limb in &mut limbs {
            *limb = !*limb;
        }
        let mut carry = 1u64;
        for limb in &mut limbs {
            let total = u64::from(*limb) + carry;
            *limb = total as u32;
            carry = total >> 32;
        }
        Self::from_magnitude(limbs, true)
    }

    fn accumulate_digit(limbs: &mut Vec<u32>, factor: u32, digit: u32) {
        let mut carry = u64::from(digit);
        for limb in limbs.iter_mut() {
            let total = u64::from(*limb) * u64::from(factor) + carry;
            *limb = total as u32;
            carry = total >> 32;
        }
        if carry != 0 {
            limbs.push(carry as u32);
        }
    }
}

fn add_magnitude(left: &[u32], right: &[u32]) -> Vec<u32> {
    let length = left.len().max(right.len());
    let mut result = Vec::with_capacity(length + 1);
    let mut carry = 0u64;
    for index in 0..length {
        let total = u64::from(left.get(index).copied().unwrap_or(0))
            + u64::from(right.get(index).copied().unwrap_or(0))
            + carry;
        result.push(total as u32);
        carry = total >> 32;
    }
    if carry != 0 {
        result.push(carry as u32);
    }
    result
}

/// `left - right` for `left >= right`.
fn sub_magnitude(left: &[u32], right: &[u32]) -> Vec<u32> {
    let mut result = Vec::with_capacity(left.len());
    let mut borrow = 0i64;
    for index in 0..left.len() {
        let difference =
            i64::from(left[index]) - i64::from(right.get(index).copied().unwrap_or(0)) - borrow;
        if difference < 0 {
            result.push((difference + (1i64 << 32)) as u32);
            borrow = 1;
        } else {
            result.push(difference as u32);
            borrow = 0;
        }
    }
    result
}

fn div_rem_magnitude(dividend: &[u32], divisor: &[u32]) -> (Vec<u32>, Vec<u32>) {
    let mut quotient = vec![0u32; dividend.len()];
    let mut remainder: Vec<u32> = Vec::new();
    let bits = dividend.len() * 32;
    for bit in (0..bits).rev() {
        // remainder = remainder << 1 | dividend bit
        let mut carry = if (dividend[bit / 32] >> (bit % 32)) & 1 == 1 {
            1u32
        } else {
            0
        };
        for limb in &mut remainder {
            let next = *limb >> 31;
            *limb = (*limb << 1) | carry;
            carry = next;
        }
        if carry != 0 {
            remainder.push(carry);
        }
        BigInt::trim(&mut remainder);
        if cmp_magnitude(&remainder, divisor) != std::cmp::Ordering::Less {
            remainder = sub_magnitude(&remainder, divisor);
            quotient[bit / 32] |= 1 << (bit % 32);
        }
    }
    BigInt::trim(&mut quotient);
    (quotient, remainder)
}

fn cmp_magnitude(left: &[u32], right: &[u32]) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    if left.len() != right.len() {
        return left.len().cmp(&right.len());
    }
    for index in (0..left.len()).rev() {
        match left[index].cmp(&right[index]) {
            Ordering::Equal => {}
            order => return order,
        }
    }
    Ordering::Equal
}

fn div_small(limbs: &mut Vec<u32>, divisor: u32) -> u32 {
    let mut remainder = 0u64;
    for index in (0..limbs.len()).rev() {
        let total = (remainder << 32) | u64::from(limbs[index]);
        limbs[index] = (total / u64::from(divisor)) as u32;
        remainder = total % u64::from(divisor);
    }
    BigInt::trim(limbs);
    remainder as u32
}

#[cfg(test)]
mod tests {
    use super::BigInt;

    fn value(text: &str) -> BigInt {
        let (negative, digits) = match text.strip_prefix('-') {
            Some(digits) => (true, digits),
            None => (false, text),
        };
        let magnitude = BigInt::parse_digits(digits, 10).unwrap();
        if negative { magnitude.neg() } else { magnitude }
    }

    #[test]
    fn parses_and_prints_decimal() {
        assert_eq!(value("0").to_string_radix(10), "0");
        assert_eq!(
            value("123456789012345678901234567890").to_string_radix(10),
            "123456789012345678901234567890"
        );
        assert_eq!(value("-42").to_string_radix(10), "-42");
    }

    #[test]
    fn arithmetic_matches_small_integers() {
        assert_eq!(value("2").add(&value("3")).to_string_radix(10), "5");
        assert_eq!(value("2").sub(&value("5")).to_string_radix(10), "-3");
        assert_eq!(value("-7").mul(&value("6")).to_string_radix(10), "-42");
        assert_eq!(
            value("-7")
                .div_rem(&value("2"))
                .unwrap()
                .0
                .to_string_radix(10),
            "-3"
        );
        assert_eq!(
            value("-7")
                .div_rem(&value("2"))
                .unwrap()
                .1
                .to_string_radix(10),
            "-1"
        );
        assert_eq!(
            value("2").pow(&value("10")).unwrap().to_string_radix(10),
            "1024"
        );
    }

    #[test]
    fn bitwise_uses_twos_complement() {
        assert_eq!(
            value("-1").bit_and(&value("255")).to_string_radix(10),
            "255"
        );
        assert_eq!(value("-2").bit_or(&value("1")).to_string_radix(10), "-1");
        assert_eq!(value("-1").bit_not().to_string_radix(10), "0");
        assert_eq!(
            value("1").shl(64).to_string_radix(10),
            "18446744073709551616"
        );
        assert_eq!(value("-1").shr(1).to_string_radix(10), "-1");
        assert_eq!(value("-8").shr(2).to_string_radix(10), "-2");
    }

    #[test]
    fn divisions_by_zero_and_negative_powers_fail() {
        assert!(value("1").div_rem(&BigInt::zero()).is_none());
        assert!(value("2").pow(&value("-1")).is_none());
    }
}
