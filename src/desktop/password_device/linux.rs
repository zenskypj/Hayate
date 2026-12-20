use std::{
    ffi::{CStr, c_char, c_int, c_void},
    ptr::{self, NonNull},
};

use super::*;

const RP: &CStr = c"kaze-vault.invalid";
const HMAC_SECRET: c_int = 1;
const ENABLED: c_int = 2;
const ES256: c_int = -7;
const DEVICE_LIMIT: usize = 16;

macro_rules! libfido {
    ($($function:ident($($argument:ty),*) $(-> $result:ty)?;)*) => {
        struct Api {
            library: NonNull<c_void>,
            $($function: unsafe extern "C" fn($($argument),*) $(-> $result)?,)*
        }

        impl Api {
            fn open() -> Result<Self> {
                unsafe {
                    let library = NonNull::new(libc::dlopen(c"libfido2.so.1".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL))
                        .ok_or(crate::ui!("libfido2 を読み込めません。", "Could not load libfido2."))?;
                    $(let $function = libc::dlsym(library.as_ptr(), concat!(stringify!($function), "\0").as_ptr().cast());
                    if $function.is_null() {
                        libc::dlclose(library.as_ptr());
                        return Err(crate::ui!("libfido2 の必要な機能を利用できません。", "Required libfido2 features unavailable.").into());
                    })*
                    Ok(Self { library, $($function: std::mem::transmute::<*mut c_void, unsafe extern "C" fn($($argument),*) $(-> $result)?>($function),)* })
                }
            }
        }

        impl Drop for Api {
            fn drop(&mut self) {
                unsafe { libc::dlclose(self.library.as_ptr()); }
            }
        }
    };
}

libfido! {
    fido_init(c_int);
    fido_dev_info_new(usize) -> *mut c_void;
    fido_dev_info_manifest(*mut c_void, usize, *mut usize) -> c_int;
    fido_dev_info_ptr(*const c_void, usize) -> *const c_void;
    fido_dev_info_path(*const c_void) -> *const c_char;
    fido_dev_info_free(*mut *mut c_void, usize);
    fido_dev_new() -> *mut c_void;
    fido_dev_free(*mut *mut c_void);
    fido_dev_open(*mut c_void, *const c_char) -> c_int;
    fido_dev_close(*mut c_void) -> c_int;
    fido_dev_is_fido2(*const c_void) -> bool;
    fido_dev_set_timeout(*mut c_void, c_int) -> c_int;
    fido_cred_new() -> *mut c_void;
    fido_cred_free(*mut *mut c_void);
    fido_cred_set_type(*mut c_void, c_int) -> c_int;
    fido_cred_set_clientdata_hash(*mut c_void, *const u8, usize) -> c_int;
    fido_cred_set_rp(*mut c_void, *const c_char, *const c_char) -> c_int;
    fido_cred_set_user(*mut c_void, *const u8, usize, *const c_char, *const c_char, *const c_char) -> c_int;
    fido_cred_set_extensions(*mut c_void, c_int) -> c_int;
    fido_cred_set_uv(*mut c_void, c_int) -> c_int;
    fido_dev_make_cred(*mut c_void, *mut c_void, *const c_char) -> c_int;
    fido_cred_id_ptr(*const c_void) -> *const u8;
    fido_cred_id_len(*const c_void) -> usize;
    fido_assert_new() -> *mut c_void;
    fido_assert_free(*mut *mut c_void);
    fido_assert_set_clientdata_hash(*mut c_void, *const u8, usize) -> c_int;
    fido_assert_set_rp(*mut c_void, *const c_char) -> c_int;
    fido_assert_allow_cred(*mut c_void, *const u8, usize) -> c_int;
    fido_assert_set_extensions(*mut c_void, c_int) -> c_int;
    fido_assert_set_hmac_secret(*mut c_void, *const u8, usize) -> c_int;
    fido_assert_set_uv(*mut c_void, c_int) -> c_int;
    fido_assert_set_up(*mut c_void, c_int) -> c_int;
    fido_dev_get_assert(*mut c_void, *mut c_void, *const c_char) -> c_int;
    fido_assert_count(*const c_void) -> usize;
    fido_assert_flags(*const c_void, usize) -> u8;
    fido_assert_hmac_secret_ptr(*const c_void, usize) -> *const u8;
    fido_assert_hmac_secret_len(*const c_void, usize) -> usize;
}

struct Handle {
    ptr: *mut c_void,
    free: unsafe extern "C" fn(*mut *mut c_void),
}

impl Handle {
    fn new(ptr: *mut c_void, free: unsafe extern "C" fn(*mut *mut c_void)) -> Result<Self> {
        if ptr.is_null() {
            return Err(crate::ui!(
                "認証器の初期化に失敗しました。",
                "Authenticator initialization failed."
            )
            .into());
        }
        Ok(Self { ptr, free })
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { (self.free)(&mut self.ptr) };
    }
}

pub(super) fn available(_: *mut Widget) -> bool {
    Api::open().is_ok()
}

fn check(code: c_int) -> Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(crate::ui_format!(
            "セキュリティキーで認証できませんでした（FIDO2: {code}）。",
            "Security key authentication failed (FIDO2: {code})."
        ))
    }
}

fn with_device<T>(operation: impl FnOnce(&Api, *mut c_void) -> Result<T>) -> Result<T> {
    let api = Api::open()?;
    unsafe {
        (api.fido_init)(2);
        let mut entries = (api.fido_dev_info_new)(DEVICE_LIMIT);
        if entries.is_null() {
            return Err(crate::ui!(
                "認証器の一覧を取得できません。",
                "Could not list authenticators."
            )
            .into());
        }
        let mut count = 0;
        let result = (api.fido_dev_info_manifest)(entries, DEVICE_LIMIT, &mut count);
        let path = if result == 0 && count == 1 {
            let entry = (api.fido_dev_info_ptr)(entries, 0);
            if entry.is_null() {
                None
            } else {
                let path = (api.fido_dev_info_path)(entry);
                (!path.is_null()).then(|| CStr::from_ptr(path).to_owned())
            }
        } else {
            None
        };
        (api.fido_dev_info_free)(&mut entries, DEVICE_LIMIT);
        check(result)?;
        let path = path.ok_or(crate::ui!(
            "FIDO2 対応のセキュリティキーを1本だけ接続してください。",
            "Connect exactly one FIDO2 security key."
        ))?;
        let device = Handle::new((api.fido_dev_new)(), api.fido_dev_free)?;
        check((api.fido_dev_set_timeout)(device.ptr, 25_000))?;
        check((api.fido_dev_open)(device.ptr, path.as_ptr()))?;
        let result = if (api.fido_dev_is_fido2)(device.ptr) {
            operation(&api, device.ptr)
        } else {
            Err(crate::ui!(
                "このキーは FIDO2 に対応していません。",
                "This key does not support FIDO2."
            )
            .into())
        };
        (api.fido_dev_close)(device.ptr);
        result
    }
}

fn with_pin<T>(pin: &str, operation: impl FnOnce(*const c_char) -> Result<T>) -> Result<T> {
    if pin.is_empty() || pin.as_bytes().contains(&0) {
        return Err(crate::ui!(
            "セキュリティキーの PIN を入力してください。",
            "Enter the security key PIN."
        )
        .into());
    }
    let mut bytes = Zeroizing::new(pin.as_bytes().to_vec());
    bytes.push(0);
    operation(bytes.as_ptr().cast())
}

pub(super) fn register(_: *mut Widget, pin: &str) -> Result<Vec<u8>> {
    with_pin(pin, |pin| {
        with_device(|api, device| unsafe {
            let credential = Handle::new((api.fido_cred_new)(), api.fido_cred_free)?;
            let user = random::<32>()?;
            let challenge = random::<32>()?;
            check((api.fido_cred_set_type)(credential.ptr, ES256))?;
            check((api.fido_cred_set_clientdata_hash)(
                credential.ptr,
                challenge.as_ptr(),
                challenge.len(),
            ))?;
            check((api.fido_cred_set_rp)(
                credential.ptr,
                RP.as_ptr(),
                c"Hayate".as_ptr(),
            ))?;
            check((api.fido_cred_set_user)(
                credential.ptr,
                user.as_ptr(),
                user.len(),
                c"Hayate vault".as_ptr(),
                c"Hayate vault".as_ptr(),
                ptr::null(),
            ))?;
            check((api.fido_cred_set_extensions)(credential.ptr, HMAC_SECRET))?;
            check((api.fido_cred_set_uv)(credential.ptr, ENABLED))?;
            check((api.fido_dev_make_cred)(device, credential.ptr, pin))?;
            let id = (api.fido_cred_id_ptr)(credential.ptr);
            let len = (api.fido_cred_id_len)(credential.ptr);
            if id.is_null() || !(1..=1024).contains(&len) {
                return Err(crate::ui!(
                    "認証器から資格情報 ID を取得できませんでした。",
                    "Could not retrieve the credential ID."
                )
                .into());
            }
            Ok(std::slice::from_raw_parts(id, len).to_vec())
        })
    })
}

pub(super) fn secret(_: *mut Widget, id: &[u8], salt: &[u8; 32], pin: &str) -> Result<Secret> {
    with_pin(pin, |pin| {
        with_device(|api, device| unsafe {
            let assertion = Handle::new((api.fido_assert_new)(), api.fido_assert_free)?;
            let challenge = random::<32>()?;
            check((api.fido_assert_set_clientdata_hash)(
                assertion.ptr,
                challenge.as_ptr(),
                challenge.len(),
            ))?;
            check((api.fido_assert_set_rp)(assertion.ptr, RP.as_ptr()))?;
            check((api.fido_assert_allow_cred)(
                assertion.ptr,
                id.as_ptr(),
                id.len(),
            ))?;
            check((api.fido_assert_set_extensions)(assertion.ptr, HMAC_SECRET))?;
            check((api.fido_assert_set_hmac_secret)(
                assertion.ptr,
                salt.as_ptr(),
                salt.len(),
            ))?;
            check((api.fido_assert_set_uv)(assertion.ptr, ENABLED))?;
            check((api.fido_assert_set_up)(assertion.ptr, ENABLED))?;
            check((api.fido_dev_get_assert)(device, assertion.ptr, pin))?;
            if (api.fido_assert_count)(assertion.ptr) != 1
                || (api.fido_assert_flags)(assertion.ptr, 0) & 0x05 != 0x05
                || (api.fido_assert_hmac_secret_len)(assertion.ptr, 0) != 32
            {
                return Err(crate::ui!(
                    "本人確認済みの秘密を取得できませんでした。",
                    "Could not retrieve the verified secret."
                )
                .into());
            }
            let value = (api.fido_assert_hmac_secret_ptr)(assertion.ptr, 0);
            if value.is_null() {
                return Err(crate::ui!(
                    "認証器が秘密を返しませんでした。",
                    "The authenticator returned no secret."
                )
                .into());
            }
            let mut output = Zeroizing::new([0; 32]);
            output.copy_from_slice(std::slice::from_raw_parts(value, 32));
            Ok(output)
        })
    })
}
