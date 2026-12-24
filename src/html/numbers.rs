//! HTML attribute microsyntaxes. These consume a numeric prefix. Parsing the
//! whole attribute as a Rust number loses legacy suffixes and accepts exponents
//! in places where the HTML algorithm stops at the letter 'e'.

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Dimension {
    pub value: f64,
    pub percent: bool,
}

impl Dimension {
    pub fn css(self) -> String {
        format!("{}{}", self.value, if self.percent { "%" } else { "px" })
    }
}

pub(crate) fn dimension(value: &str) -> Option<Dimension> {
    let input = value.trim_ascii_start();
    let mut end = input.bytes().take_while(u8::is_ascii_digit).count();
    if end == 0 {
        return None;
    }
    if input.as_bytes().get(end) == Some(&b'.') {
        end += 1;
        end += input[end..].bytes().take_while(u8::is_ascii_digit).count();
    }
    let number = input[..end].parse::<f64>().ok()?;
    number.is_finite().then(|| Dimension {
        value: number,
        percent: input.as_bytes().get(end) == Some(&b'%'),
    })
}

pub(crate) fn integer(value: &str) -> Option<i32> {
    let value = value.trim_ascii_start();
    let digits = value.strip_prefix(['+', '-']).unwrap_or(value);
    let end = digits.bytes().take_while(u8::is_ascii_digit).count();
    value[..value.len() - digits.len() + end].parse().ok()
}

pub(crate) fn non_negative_integer(value: &str) -> Option<u32> {
    let value = value.trim_ascii_start();
    let digits = value.strip_prefix(['+', '-']).unwrap_or(value);
    let end = digits.bytes().take_while(u8::is_ascii_digit).count();
    let number = digits[..end].parse::<u32>().ok()?;
    (number == 0 || !value.starts_with('-')).then_some(number)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dimensions_and_pixel_lengths_have_different_grammars() {
        for (value, css) in [
            (" 00523 ", "523px"),
            ("200.%", "200%"),
            ("200.25%abc", "200.25%"),
            ("200 %", "200px"),
            ("12.5em", "12.5px"),
            ("20e2", "20px"),
            ("0%", "0%"),
        ] {
            assert_eq!(dimension(value).unwrap().css(), css, "{value}");
        }
        for value in ["-0", "+0", ".5%", "", " +200in", "-2", "１２", " 10"] {
            assert!(dimension(value).is_none(), "{value}");
        }
        assert_eq!(non_negative_integer(" +2.5%"), Some(2));
        assert_eq!(non_negative_integer("-0"), Some(0));
        assert_eq!(non_negative_integer("-2"), None);
        assert_eq!(non_negative_integer("-+2"), None);
    }
}
