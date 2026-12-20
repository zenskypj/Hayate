//! An enrolled authenticator yields a secret used to decrypt a separate key envelope.

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[path = "password_device/linux.rs"]
mod platform;
#[cfg(windows)]
#[path = "password_device/windows.rs"]
mod platform;
#[cfg(any(windows, test))]
#[path = "password_device/prompt.rs"]
mod prompt;

#[cfg(not(any(windows, all(target_os = "linux", target_arch = "x86_64"))))]
mod platform {
    use super::*;
    pub(super) fn available(_: *mut Widget) -> bool {
        false
    }
    pub(super) fn register(_: *mut Widget, _: &str) -> Result<Vec<u8>> {
        Err(crate::ui!(
            "端末認証を利用できません。",
            "Device authentication unavailable."
        )
        .into())
    }
    pub(super) fn secret(_: *mut Widget, _: &[u8], _: &[u8; 32], _: &str) -> Result<Secret> {
        Err(crate::ui!(
            "端末認証を利用できません。",
            "Device authentication unavailable."
        )
        .into())
    }
}

use super::Widget;
use super::password_vault::{DeviceSlot, Result, Unlocked, Vault, random};
use zeroize::Zeroizing;

#[cfg(windows)]
const RP: &str = "kaze-vault.invalid";
pub(super) const PLATFORM: &str = if cfg!(windows) {
    "windows-webauthn-prf-v1"
} else {
    "linux-fido2-hmac-v1"
};
pub(super) fn label() -> &'static str {
    crate::ui!(
        if cfg!(windows) {
            "Windows Hello"
        } else {
            "FIDO2 セキュリティキー"
        },
        if cfg!(windows) {
            "Windows Hello"
        } else {
            "FIDO2 security key"
        }
    )
}
pub(super) const NEEDS_PIN: bool = cfg!(target_os = "linux");
type Secret = Zeroizing<[u8; 32]>;

pub(super) fn available(window: *mut Widget) -> bool {
    platform::available(window)
}

pub(super) fn register(window: *mut Widget, vault: &Unlocked<'_>, pin: &str) -> Result<()> {
    let salt = random()?;
    let id = platform::register(window, pin)?;
    let secret = platform::secret(window, &id, &salt, pin)?;
    vault.register_device(PLATFORM, &id, &salt, &secret)
}

pub(super) fn unlock<'a>(
    window: *mut Widget,
    vault: &'a Vault,
    slot: DeviceSlot,
    pin: &str,
) -> Result<Unlocked<'a>> {
    let secret = platform::secret(window, &slot.id, &slot.salt, pin)?;
    vault.unlock_device(slot, &secret)
}
