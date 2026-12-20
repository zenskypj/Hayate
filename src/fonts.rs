//! Registration of the browser's fallback fonts with fontconfig.

use std::{
    collections::HashSet,
    ffi::{CString, c_char, c_int, c_void},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

const UI_FONT: &str = "NotoSansJP-Regular.otf";
const BUNDLED: &[&str] = &[
    UI_FONT,
    "BIZUDPGothic-Regular.ttf",
    "LINESeedJP-Regular.ttf",
    "NotoSansCJK-Chinese-Regular.ttc",
];

#[cfg(not(target_os = "android"))]
#[cfg_attr(
    not(windows),
    link(name = "libfontconfig.so.1", kind = "dylib", modifiers = "+verbatim")
)]
#[cfg_attr(windows, link(name = "libfontconfig-1", kind = "raw-dylib"))]
unsafe extern "C" {
    fn FcInit() -> c_int;
    fn FcConfigAppFontAddFile(config: *const c_void, file: *const c_char) -> c_int;
    #[cfg(windows)]
    fn FcConfigAppFontAddDir(config: *const c_void, dir: *const c_char) -> c_int;
}

static INITIALIZED: OnceLock<()> = OnceLock::new();
static REGISTERED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

/// Registers bundled fallback fonts and the system font directories on Windows.
#[cfg(target_os = "android")]
pub fn initialize() {}

#[cfg(not(target_os = "android"))]
pub fn initialize() {
    INITIALIZED.get_or_init(|| {
        unsafe { FcInit() };
        for name in BUNDLED {
            if let Some(path) = bundled_font(name) {
                register(&path);
            }
        }
        #[cfg(windows)]
        {
            if let Ok(windows) = std::env::var("WINDIR") {
                add_dir(&Path::new(&windows).join("Fonts"));
            }
            if let Ok(local) = std::env::var("LOCALAPPDATA") {
                add_dir(
                    &Path::new(&local)
                        .join("Microsoft")
                        .join("Windows")
                        .join("Fonts"),
                );
            }
        }
    });
}

// GTK can use Pango's Win32 backend instead of fontconfig. Register only the
// bundled UI faces, privately for the desktop process, before GTK initializes.
#[cfg(windows)]
pub(crate) fn register_ui_font() {
    for name in BUNDLED.iter().take(3) {
        if let Some(path) = bundled_font(name) {
            register_windows_face(&path);
        }
    }
}

#[cfg(windows)]
fn register_windows_face(path: &Path) {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn AddFontResourceExW(path: *const u16, flags: u32, reserved: *mut c_void) -> c_int;
    }
    const FR_PRIVATE: u32 = 0x10;
    {
        let path: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        unsafe { AddFontResourceExW(path.as_ptr(), FR_PRIVATE, std::ptr::null_mut()) };
    }
}

fn is_registered(path: &Path) -> bool {
    REGISTERED
        .get()
        .and_then(|set| set.lock().ok())
        .is_some_and(|set| set.contains(path.to_string_lossy().as_ref()))
}

#[cfg(target_os = "android")]
pub(crate) fn register(_: &Path) -> bool {
    false
}

#[cfg(not(target_os = "android"))]
pub(crate) fn register(path: &Path) -> bool {
    let key = path.to_string_lossy().into_owned();
    let registered = REGISTERED.get_or_init(|| Mutex::new(HashSet::new()));
    let Ok(mut set) = registered.lock() else {
        return false;
    };
    if set.contains(&key) {
        return true;
    }
    let Ok(file) = CString::new(key.as_bytes()) else {
        return false;
    };
    let success = unsafe { FcConfigAppFontAddFile(std::ptr::null(), file.as_ptr()) != 0 };
    if success {
        set.insert(key);
    }
    success
}

#[cfg(windows)]
fn add_dir(path: &Path) {
    if !path.is_dir() {
        return;
    }
    let Ok(directory) = CString::new(path.to_string_lossy().as_bytes()) else {
        return;
    };
    unsafe { FcConfigAppFontAddDir(std::ptr::null(), directory.as_ptr()) };
}

fn bundled_font(name: &str) -> Option<PathBuf> {
    let executable = std::env::current_exe().ok()?;
    let directory = executable.parent()?;
    [
        directory.join("fonts").join(name),
        directory.join("../share/hayate/fonts").join(name),
        directory.join("../../packaging/fonts").join(name),
        PathBuf::from("packaging/fonts").join(name),
    ]
    .into_iter()
    .find(|path| path.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_font_is_present_and_registers() {
        initialize();
        for name in BUNDLED {
            let path = bundled_font(name).unwrap();
            assert!(register(&path));
        }
    }
}

pub mod ui;
pub(crate) use web::installed_names;
mod web;
pub(crate) use web::{DOCUMENT_FONT_LIMIT, FONT_LIMIT, FontFace, FontFile, ScriptFonts, WebFonts};
