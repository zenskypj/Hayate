mod audio;
pub mod browser;
mod console_log;
pub mod css;
#[cfg(not(target_os = "android"))]
pub mod desktop;
pub mod diagnostics;
pub mod extensions;
pub mod fonts;
mod hash;
pub mod html;
pub mod js;
pub mod layout;
pub mod pdf;
#[cfg_attr(target_os = "android", path = "android/raster.rs")]
pub mod raster;
pub mod resources;
pub mod sandbox;

#[cfg(target_os = "android")]
mod android;
#[cfg(target_os = "android")]
use android as desktop;

#[doc(hidden)]
pub mod ui;
pub(crate) use ui::{ui_eprintln, ui_format, ui_write};
