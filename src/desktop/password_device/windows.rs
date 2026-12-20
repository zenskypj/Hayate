use std::{
    ptr::{null, null_mut},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use windows_sys::{
    Win32::{
        Foundation::{FreeLibrary, HWND},
        Networking::WindowsWebServices::*,
        System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
    },
    core::{GUID, w},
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
                        $($field: std::mem::transmute::<_, unsafe extern "system" fn($($argument),*) $(-> $output)?>($field),)*
                    })
                }
            }
        }
    };
}

webauthn! {
    version: c"WebAuthNGetApiVersionNumber"() -> u32;
    cancellation_id: c"WebAuthNGetCancellationId"(*mut GUID) -> i32;
    cancel: c"WebAuthNCancelCurrentOperation"(*const GUID) -> i32;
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

// Retain the DLL for the lifetime of the process, including Windows callbacks
// that may still be unwinding after a request returns.
fn supported_api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(|| {
        Api::open().filter(|api| unsafe { (api.version)() >= WEBAUTHN_API_VERSION_6 })
    })
    .as_ref()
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
    !window_handle(window).is_null() && supported_api().is_some()
}

fn authenticate<T: Send + 'static>(
    parent: *mut Widget,
    operation: impl FnOnce(&Api, HWND, &mut GUID) -> Result<T> + Send + 'static,
) -> Result<T> {
    let api = supported_api().ok_or(crate::ui!(
        "この端末では Windows Hello の PRF を利用できません。",
        "Windows Hello PRF is unavailable on this device."
    ))?;
    let mut request = GUID::default();
    if unsafe { (api.cancellation_id)(&mut request) } < 0 {
        return Err(crate::ui!(
            "Windows Hello の認証を開始できませんでした。",
            "Could not start Windows Hello verification."
        )
        .into());
    }
    let cancelled = Arc::new(AtomicBool::new(false));
    let stop = cancelled.clone();
    prompt::run(
        parent,
        |window| {
            let owner = window_handle(window) as usize;
            if owner == 0 {
                return Err(crate::ui!(
                    "Windows Hello の確認画面を開けませんでした。",
                    "Could not open the Windows Hello prompt."
                )
                .into());
            }
            Ok(move || {
                let mut available = 0;
                if unsafe { (api.platform_authenticator)(&mut available) } < 0 || available == 0 {
                    return Err(crate::ui!(
                        "Windows のサインイン オプションで Windows Hello を設定してください。",
                        "Set up Windows Hello under Windows sign-in options."
                    )
                    .into());
                }
                if cancelled.load(Ordering::Acquire) {
                    return Err(crate::ui!(
                        "本人確認をキャンセルしました。",
                        "Verification canceled."
                    )
                    .into());
                }
                operation(api, owner as HWND, &mut request)
            })
        },
        || {
            stop.store(true, Ordering::Release);
            unsafe { (api.cancel)(&request) };
        },
    )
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
    authenticate(window, make_credential)
}

fn make_credential(api: &Api, owner: HWND, request: &mut GUID) -> Result<Vec<u8>> {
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
    let mut enabled = 1i32;
    let mut extension = WEBAUTHN_EXTENSION {
        pwszExtensionIdentifier: WEBAUTHN_EXTENSIONS_IDENTIFIER_HMAC_SECRET,
        cbExtension: size_of_val(&enabled) as u32,
        pvExtension: (&raw mut enabled).cast(),
    };
    let options = WEBAUTHN_AUTHENTICATOR_MAKE_CREDENTIAL_OPTIONS {
        Extensions: WEBAUTHN_EXTENSIONS {
            cExtensions: 1,
            pExtensions: &mut extension,
        },
        pCancellationId: request,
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
            owner,
            &rp,
            &user,
            &algorithms,
            &client(&mut json),
            &options,
            &mut result,
        );
        if status < 0 || result.is_null() {
            return Err(crate::ui_format!(
                "Windows Hello の登録が完了しませんでした（0x{status:08X}）。",
                "Windows Hello registration incomplete (0x{status:08X})."
            ));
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
            crate::ui!(
                "この Windows Hello の認証器は鍵の復号に必要な PRF に対応していません。",
                "This Windows Hello authenticator lacks the PRF required to decrypt the key."
            )
            .into()
        })
    }
}

pub(super) fn secret(window: *mut Widget, id: &[u8], salt: &[u8; 32], _: &str) -> Result<Secret> {
    if !(1..=1024).contains(&id.len()) {
        return Err(crate::ui!(
            "Windows Hello の資格情報 ID が無効です。",
            "Invalid Windows Hello credential ID."
        )
        .into());
    }
    let id = id.to_vec();
    let salt = *salt;
    authenticate(window, move |api, owner, request| {
        get_assertion(api, owner, request, id, salt)
    })
}

fn get_assertion(
    api: &Api,
    owner: HWND,
    request: &mut GUID,
    mut id: Vec<u8>,
    mut salt: [u8; 32],
) -> Result<Secret> {
    let mut credential = WEBAUTHN_CREDENTIAL {
        dwVersion: WEBAUTHN_CREDENTIAL_CURRENT_VERSION,
        cbId: id.len() as u32,
        pbId: id.as_mut_ptr(),
        pwszCredentialType: WEBAUTHN_CREDENTIAL_TYPE_PUBLIC_KEY,
    };
    let mut input = WEBAUTHN_HMAC_SECRET_SALT {
        cbFirst: salt.len() as u32,
        pbFirst: salt.as_mut_ptr(),
        ..Default::default()
    };
    let mut salts = WEBAUTHN_HMAC_SECRET_SALT_VALUES {
        pGlobalHmacSalt: &mut input,
        ..Default::default()
    };
    let mut extended = WEBAUTHN_CREDENTIAL_EX {
        dwVersion: WEBAUTHN_CREDENTIAL_EX_CURRENT_VERSION,
        cbId: credential.cbId,
        pbId: credential.pbId,
        pwszCredentialType: credential.pwszCredentialType,
        dwTransports: WEBAUTHN_CTAP_TRANSPORT_INTERNAL,
    };
    let mut entry = &raw mut extended;
    let mut allowed = WEBAUTHN_CREDENTIAL_LIST {
        cCredentials: 1,
        ppCredentials: &mut entry,
    };
    let options = WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS {
        pCancellationId: request,
        pAllowCredentialList: &mut allowed,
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
        let status = (api.get_assertion)(owner, RP_WIDE, &client(&mut json), &options, &mut result);
        if status < 0 || result.is_null() {
            return Err(crate::ui_format!(
                "Windows Hello で解除できませんでした（0x{status:08X}）。マスターパスワードで解除できます。",
                "Windows Hello unlock failed (0x{status:08X}). Use your master password instead."
            ));
        }
        let response = &*result;
        let mut output = Zeroizing::new([0; 32]);
        let valid = response.dwVersion >= WEBAUTHN_ASSERTION_VERSION_3
            && response.Credential.cbId as usize == id.len()
            && !response.Credential.pbId.is_null()
            && std::slice::from_raw_parts(response.Credential.pbId, id.len()) == id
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
            Err(crate::ui!(
                "本人確認済みの PRF 出力を取得できませんでした。",
                "Could not retrieve verified PRF output."
            )
            .into())
        }
    }
}
