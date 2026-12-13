//! IEEE 754 binary16 storage. Round once from the JavaScript binary64
//! value. Going through f32 can round a value next to a midpoint to the
//! midpoint itself and then round it in the wrong direction.
pub(super) fn encode(value: f64) -> u16 {
    let sign = ((value.to_bits() >> 48) as u16) & 0x8000;
    let magnitude = value.abs();
    if magnitude.is_nan() {
        return 0x7e00;
    }
    if magnitude >= 65_520.0 {
        return sign | 0x7c00;
    }
    if magnitude < 1.0 / 16_384.0 {
        // A subnormal is an integral multiple of 2^-24. Rounding up to
        // 1024 naturally produces the smallest normal encoding.
        return sign | (magnitude * 16_777_216.0).round_ties_even() as u16;
    }
    let bits = magnitude.to_bits();
    let exponent = (bits >> 52) as u16 - (1023 - 15);
    let fraction = bits & ((1 << 52) - 1);
    let rounded = (fraction + ((1 << 41) - 1) + ((fraction >> 42) & 1)) >> 42;
    sign | ((exponent << 10) + rounded as u16)
}

pub(super) fn decode(bits: u16) -> f64 {
    let sign = (u64::from(bits & 0x8000)) << 48;
    let exponent = (bits >> 10) & 31;
    let fraction = u64::from(bits & 1023);
    if exponent == 0 {
        let magnitude = fraction as f64 / 16_777_216.0;
        return f64::from_bits(sign | magnitude.to_bits());
    }
    let exponent = if exponent == 31 {
        2047
    } else {
        u64::from(exponent) + 1023 - 15
    };
    f64::from_bits(sign | (exponent << 52) | (fraction << 42))
}

pub(in crate::js::runtime) fn round(value: f64) -> f64 {
    decode(encode(value))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn binary16_round_trips_every_non_nan_encoding() {
        for bits in 0..=u16::MAX {
            let number = decode(bits);
            if !number.is_nan() {
                assert_eq!(encode(number), bits)
            }
        }
    }
    #[test]
    fn midpoints_round_to_even_without_an_intermediate_rounding() {
        let midpoint = 1.0 + 1.0 / 2048.0;
        assert_eq!(round(midpoint), 1.0);
        assert_eq!(round(midpoint.next_up()), 1.0 + 1.0 / 1024.0);
        assert_eq!(round(-0.0).to_bits(), (-0.0f64).to_bits());
        assert_eq!(round(65520.0), f64::INFINITY);
        assert_eq!(round(65520.0f64.next_down()), 65504.);
    }
}
