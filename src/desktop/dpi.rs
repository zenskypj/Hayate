//! GTK uses one drawing unit per physical pixel on Windows. Keep preferences
//! and browser zoom in logical units, including in the sandboxed page process.
#[cfg(windows)]
pub(crate) fn factor() -> f64 {
    use std::sync::OnceLock;
    static SCALE: OnceLock<f64> = OnceLock::new();
    *SCALE.get_or_init(|| {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetDpiForSystem() -> u32;
        }
        let dpi = unsafe { GetDpiForSystem() };
        if dpi == 0 { 1.0 } else { f64::from(dpi) / 96.0 }
    })
}

#[cfg(not(windows))]
pub(crate) fn factor() -> f64 {
    1.0
}

pub(crate) fn page(zoom: u16) -> f64 {
    factor() * f64::from(zoom) / 100.0
}
pub(super) fn px(value: i32) -> i32 {
    if value <= 0 {
        value
    } else {
        (f64::from(value) * factor()).round() as i32
    }
}
pub(super) fn logical(value: i32) -> i32 {
    (f64::from(value) / factor()).round() as i32
}

// Scale the bundled GTK stylesheet before inserting user-supplied font names.
pub(super) fn stylesheet(css: String, scale: f64) -> String {
    if scale == 1.0 {
        return css;
    }
    let pixels = regex::Regex::new(r"([0-9]+(?:\.[0-9]+)?)px\b").unwrap();
    pixels
        .replace_all(&css, |c: &regex::Captures<'_>| {
            let n = c[1].parse::<f64>().unwrap();
            format!("{}px", (n * scale).round())
        })
        .into_owned()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn physical_style_sizes() {
        assert_eq!(
            stylesheet(
                "margin: -4px 8px; font-size: 16px; opacity: 0.5".into(),
                1.25
            ),
            "margin: -5px 10px; font-size: 20px; opacity: 0.5"
        );
        assert_eq!(
            stylesheet("padding: 6px 4px".into(), 1.5),
            "padding: 9px 6px"
        );
        assert_eq!(px(-1), -1);
        assert_eq!(logical(px(380)), 380);
    }
}
