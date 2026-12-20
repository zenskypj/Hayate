//! UI strings are chosen before formatting. Never translate user data, web content,
//! saved keys, URLs or security checks. Each desktop/page process reads the same
//! profile preference, independently of the language advertised to websites.
use std::sync::atomic::{AtomicBool, Ordering};

static ENGLISH: AtomicBool = AtomicBool::new(false);

#[doc(hidden)]
pub fn english() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}

pub(crate) fn set_english(value: bool) {
    ENGLISH.store(value, Ordering::Relaxed);
}

#[macro_export]
macro_rules! ui {
    ($ja:expr, $en:expr $(,)?) => {
        if $crate::ui::english() { $en } else { $ja }
    };
}

macro_rules! ui_format {
    ($ja:literal, $en:literal $($args:tt)*) => {
        $crate::ui!(format!($ja $($args)*), format!($en $($args)*))
    };
}
pub(crate) use ui_format;

macro_rules! ui_write {
    ($out:expr, $ja:literal, $en:literal $($args:tt)*) => {
        $crate::ui!(write!($out, $ja $($args)*), write!($out, $en $($args)*))
    };
}
pub(crate) use ui_write;

macro_rules! ui_eprintln {
    ($ja:literal, $en:literal $($args:tt)*) => {
        $crate::ui!(eprintln!($ja $($args)*), eprintln!($en $($args)*))
    };
}
pub(crate) use ui_eprintln;
