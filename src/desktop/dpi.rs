//! Keep Windows chrome scaling independent of page zoom and worker rendering.
#[cfg(any(windows, test))]
fn chrome_scale(dpi: u32) -> f64 {
    // Apply half the extra system scaling, up to 125% for the browser UI.
    (1.0 + f64::from(dpi.saturating_sub(96)) / 192.0).min(1.25)
}

#[cfg(windows)]
pub(crate) fn factor() -> f64 {
    use std::sync::OnceLock;
    static SCALE: OnceLock<f64> = OnceLock::new();
    *SCALE.get_or_init(|| {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetDpiForSystem() -> u32;
        }
        chrome_scale(unsafe { GetDpiForSystem() })
    })
}

#[cfg(not(windows))]
pub(crate) fn factor() -> f64 {
    1.0
}

pub(crate) fn page(zoom: u16) -> f64 {
    f64::from(zoom) / 100.0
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
    fn chrome_scaling_and_page_zoom_are_independent() {
        assert_eq!(chrome_scale(0), 1.0);
        assert_eq!(chrome_scale(96), 1.0);
        assert_eq!(chrome_scale(120), 1.125);
        assert_eq!(chrome_scale(144), 1.25);
        assert_eq!(chrome_scale(192), 1.25);
        assert_eq!(page(100), 1.0);
        assert_eq!(page(150), 1.5);
    }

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
