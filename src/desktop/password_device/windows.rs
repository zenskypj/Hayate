use std::ptr::{null, null_mut};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use windows_sys::{
    Win32::{
        Foundation::{FreeLibrary, HMODULE, HWND},
        Networking::WindowsWebServices::*,
        System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
    },
    core::w,
};

use super::*;
use crate::desktop::gtk::{gdk_win32_window_get_handle, gtk_widget_get_window};

const RP_WIDE: *const u16 = w!("kaze-vault.invalid");
const UV_AND_UP: u8 = 0x05;

// Load the system library on demand so the master password remains available on
// Windows releases where the WebAuthn DLL is absent.
macro_rules! webauthn {
    ($($field:ident: $symbol:literal($($argument:ty),*) $(-> $output:ty)?;)*) => {
        struct Api {
            library: HMODULE,
            $($field: unsafe extern "system" fn($($argument),*) $(-> $output)?,)*
        }

        impl Api {
            fn open() -> Option<Self> {
                unsafe {
                    let library = LoadLibraryExW(w!("webauthn.dll"), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
                    if library.is_null() { return None; }
                    $(let Some($field) = GetProcAddress(library, $symbol.as_ptr().cast()) else {
                        FreeLibrary(library);
                        return None;
                    };)*
                    Some(Self {
                        library,
                        $($field: std::mem::transmute::<_, unsafe extern "system" fn($($argument),*) $(-> $output)?>($field),)*
                    })
                }
            }

            fn available(&self, window: *mut Widget) -> bool {
                let mut available = 0;
                unsafe {
                    !window_handle(window).is_null()
                        && (self.version)() >= WEBAUTHN_API_VERSION_6
                        && (self.platform_authenticator)(&mut available) >= 0
                        && available != 0
                }
            }
        }

        impl Drop for Api {
            fn drop(&mut self) {
                unsafe { FreeLibrary(self.library); }
            }
        }
    };
}

webauthn! {
    version: c"WebAuthNGetApiVersionNumber"() -> u32;
    platform_authenticator: c"WebAuthNIsUserVerifyingPlatformAuthenticatorAvailable"(*mut i32) -> i32;
    make_credential: c"WebAuthNAuthenticatorMakeCredential"(
        HWND, *const WEBAUTHN_RP_ENTITY_INFORMATION, *const WEBAUTHN_USER_ENTITY_INFORMATION,
        *const WEBAUTHN_COSE_CREDENTIAL_PARAMETERS, *const WEBAUTHN_CLIENT_DATA,
        *const WEBAUTHN_AUTHENTICATOR_MAKE_CREDENTIAL_OPTIONS, *mut *mut WEBAUTHN_CREDENTIAL_ATTESTATION
    ) -> i32;
    get_assertion: c"WebAuthNAuthenticatorGetAssertion"(
        HWND, *const u16, *const WEBAUTHN_CLIENT_DATA,
        *const WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS, *mut *mut WEBAUTHN_ASSERTION
    ) -> i32;
    free_attestation: c"WebAuthNFreeCredentialAttestation"(*const WEBAUTHN_CREDENTIAL_ATTESTATION);
    free_assertion: c"WebAuthNFreeAssertion"(*const WEBAUTHN_ASSERTION);
}

fn supported_api(window: *mut Widget) -> Result<Api> {
    Api::open()
        .filter(|api| api.available(window))
        .ok_or_else(|| "この端末で Windows Hello の WebAuthn を利用できません。".into())
}

fn window_handle(window: *mut Widget) -> HWND {
    unsafe {
        let gdk = gtk_widget_get_window(window);
        if gdk.is_null() {
            null_mut()
        } else {
            gdk_win32_window_get_handle(gdk)
        }
    }
}

pub(super) fn available(window: *mut Widget) -> bool {
    supported_api(window).is_ok()
}

fn client_data(kind: &str) -> Result<Vec<u8>> {
    let challenge = URL_SAFE_NO_PAD.encode(random::<32>()?);
    Ok(serde_json::json!({
        "type": kind,
        "challenge": challenge,
        "origin": format!("https://{RP}"),
        "crossOrigin": false,
    })
    .to_string()
    .into_bytes())
}

fn client(bytes: &mut [u8]) -> WEBAUTHN_CLIENT_DATA {
    WEBAUTHN_CLIENT_DATA {
        dwVersion: WEBAUTHN_CLIENT_DATA_CURRENT_VERSION,
        cbClientDataJSON: bytes.len() as u32,
        pbClientDataJSON: bytes.as_mut_ptr(),
        pwszHashAlgId: WEBAUTHN_HASH_ALGORITHM_SHA_256,
    }
}

pub(super) fn register(window: *mut Widget, _: &str) -> Result<Vec<u8>> {
    let api = supported_api(window)?;
    let rp = WEBAUTHN_RP_ENTITY_INFORMATION {
        dwVersion: WEBAUTHN_RP_ENTITY_INFORMATION_CURRENT_VERSION,
        pwszId: RP_WIDE,
        pwszName: w!("Hayate"),
        pwszIcon: null(),
    };
    let mut id = random::<32>()?;
    let user = WEBAUTHN_USER_ENTITY_INFORMATION {
        dwVersion: WEBAUTHN_USER_ENTITY_INFORMATION_CURRENT_VERSION,
        cbId: id.len() as u32,
        pbId: id.as_mut_ptr(),
        pwszName: w!("Hayate vault"),
        pwszDisplayName: w!("Hayate vault"),
        pwszIcon: null(),
    };
    let mut algorithms = [
        WEBAUTHN_COSE_CREDENTIAL_PARAMETER {
            dwVersion: WEBAUTHN_COSE_CREDENTIAL_PARAMETER_CURRENT_VERSION,
            pwszCredentialType: WEBAUTHN_CREDENTIAL_TYPE_PUBLIC_KEY,
            lAlg: WEBAUTHN_COSE_ALGORITHM_ECDSA_P256_WITH_SHA256,
        },
        WEBAUTHN_COSE_CREDENTIAL_PARAMETER {
            dwVersion: WEBAUTHN_COSE_CREDENTIAL_PARAMETER_CURRENT_VERSION,
            pwszCredentialType: WEBAUTHN_CREDENTIAL_TYPE_PUBLIC_KEY,
            lAlg: WEBAUTHN_COSE_ALGORITHM_RSASSA_PKCS1_V1_5_WITH_SHA256,
        },
    ];
    let algorithms = WEBAUTHN_COSE_CREDENTIAL_PARAMETERS {
        cCredentialParameters: algorithms.len() as u32,
        pCredentialParameters: algorithms.as_mut_ptr(),
    };
    let options = WEBAUTHN_AUTHENTICATOR_MAKE_CREDENTIAL_OPTIONS {
        dwVersion: WEBAUTHN_AUTHENTICATOR_MAKE_CREDENTIAL_OPTIONS_VERSION_6,
        dwTimeoutMilliseconds: 60_000,
        dwAuthenticatorAttachment: WEBAUTHN_AUTHENTICATOR_ATTACHMENT_PLATFORM,
        dwUserVerificationRequirement: WEBAUTHN_USER_VERIFICATION_REQUIREMENT_REQUIRED,
        dwAttestationConveyancePreference: WEBAUTHN_ATTESTATION_CONVEYANCE_PREFERENCE_NONE,
        bEnablePrf: 1,
        ..Default::default()
    };
    let mut json = client_data("webauthn.create")?;
    let mut result = null_mut();
    unsafe {
        let status = (api.make_credential)(
            window_handle(window),
            &rp,
            &user,
            &algorithms,
            &client(&mut json),
            &options,
            &mut result,
        );
        if status < 0 || result.is_null() {
            return Err("Windows Hello の登録が完了しませんでした。".into());
        }
        let response = &*result;
        let id = if response.dwVersion >= WEBAUTHN_CREDENTIAL_ATTESTATION_VERSION_5
            && response.bPrfEnabled != 0
            && !response.pbCredentialId.is_null()
            && (1..=1024).contains(&response.cbCredentialId)
        {
            Some(
                std::slice::from_raw_parts(
                    response.pbCredentialId,
                    response.cbCredentialId as usize,
                )
                .to_vec(),
            )
        } else {
            None
        };
        (api.free_attestation)(result);
        id.ok_or_else(|| {
            "この Windows Hello の認証器は鍵の復号に必要な PRF に対応していません。".into()
        })
    }
}

pub(super) fn secret(window: *mut Widget, id: &[u8], salt: &[u8; 32], _: &str) -> Result<Secret> {
    let api = supported_api(window)?;
    if !(1..=1024).contains(&id.len()) {
        return Err("Windows Hello の資格情報 ID が無効です。".into());
    }
    let mut id = id.to_vec();
    let mut credential = WEBAUTHN_CREDENTIAL {
        dwVersion: WEBAUTHN_CREDENTIAL_CURRENT_VERSION,
        cbId: id.len() as u32,
        pbId: id.as_mut_ptr(),
        pwszCredentialType: WEBAUTHN_CREDENTIAL_TYPE_PUBLIC_KEY,
    };
    let mut salt = *salt;
    let mut input = WEBAUTHN_HMAC_SECRET_SALT {
        cbFirst: salt.len() as u32,
        pbFirst: salt.as_mut_ptr(),
        ..Default::default()
    };
    let mut salts = WEBAUTHN_HMAC_SECRET_SALT_VALUES {
        pGlobalHmacSalt: &mut input,
        ..Default::default()
    };
    let options = WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS {
        dwVersion: WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS_VERSION_6,
        dwTimeoutMilliseconds: 60_000,
        dwAuthenticatorAttachment: WEBAUTHN_AUTHENTICATOR_ATTACHMENT_PLATFORM,
        dwUserVerificationRequirement: WEBAUTHN_USER_VERIFICATION_REQUIREMENT_REQUIRED,
        CredentialList: WEBAUTHN_CREDENTIALS {
            cCredentials: 1,
            pCredentials: &mut credential,
        },
        pHmacSecretSaltValues: &mut salts,
        ..Default::default()
    };
    let mut json = client_data("webauthn.get")?;
    let mut result = null_mut();
    unsafe {
        let status = (api.get_assertion)(
            window_handle(window),
            RP_WIDE,
            &client(&mut json),
            &options,
            &mut result,
        );
        if status < 0 || result.is_null() {
            return Err("Windows Hello で解除できませんでした。".into());
        }
        let response = &*result;
        let mut output = Zeroizing::new([0; 32]);
        let valid = response.dwVersion >= WEBAUTHN_ASSERTION_VERSION_3
            && response.cbAuthenticatorData >= 33
            && !response.pbAuthenticatorData.is_null()
            && *response.pbAuthenticatorData.add(32) & UV_AND_UP == UV_AND_UP
            && response.pHmacSecret.as_ref().is_some_and(|secret| {
                if secret.cbFirst != 32 || secret.pbFirst.is_null() {
                    return false;
                }
                output.copy_from_slice(std::slice::from_raw_parts(secret.pbFirst, 32));
                true
            });
        (api.free_assertion)(result);
        if valid {
            Ok(output)
        } else {
            Err("本人確認済みの PRF 出力を取得できませんでした。".into())
        }
    }
}
