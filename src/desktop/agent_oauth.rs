//! OpenAI's public desktop OAuth flow for ChatGPT plan inference.

use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as BASE64};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use url::Url;
use zeroize::Zeroize;

use super::agent_client::{ModelMessage, Stream, ToolCall, agent, decode, supports_vision};

const AUTH: &str = "https://auth.openai.com";
const RESOURCE: &str = "https://api.openai.com/v1";
const TOKEN: &str = "https://auth.openai.com/api/accounts/oauth/token";
const DISCOVERY: &str = "https://auth.openai.com/.well-known/openid-configuration";
const CALLBACK: &str = "/auth/callback";
const SCOPE: &str = "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
const NAMESPACE: &str = "hayate_browser";
static OAUTH_STORE: Mutex<()> = Mutex::new(());

#[derive(Clone, Default, Deserialize, Serialize)]
struct Store {
    host: String,
    active: String,
    accounts: BTreeMap<String, Account>,
}

#[derive(Clone, Deserialize, Serialize)]
struct Account {
    subject: String,
    email: String,
    #[serde(default)]
    id_token: String,
    #[serde(default)]
    access_token: String,
    #[serde(default)]
    refresh_token: String,
    #[serde(default)]
    scopes: String,
    #[serde(default)]
    expires: u64,
}

impl Drop for Account {
    fn drop(&mut self) {
        self.id_token.zeroize();
        self.access_token.zeroize();
        self.refresh_token.zeroize();
    }
}

#[derive(Deserialize)]
struct Tokens {
    access_token: String,
    refresh_token: Option<String>,
    id_token: Option<String>,
    scope: Option<String>,
    token_type: String,
    expires_in: u64,
}

impl Drop for Tokens {
    fn drop(&mut self) {
        self.access_token.zeroize();
        self.refresh_token.zeroize();
        self.id_token.zeroize();
    }
}

impl Store {
    fn path() -> Result<std::path::PathBuf, String> {
        credentials_directory().map(|root| root.join("chatgpt-account.dat"))
    }

    fn load() -> Result<Self, String> {
        let Some(bytes) = load_protected(&Self::path()?)? else {
            return Ok(Self::default());
        };
        serde_json::from_slice(&bytes).map_err(|_| {
            crate::ui!(
                "ChatGPT の認証情報が無効です。",
                "Invalid ChatGPT credentials."
            )
            .into()
        })
    }

    fn save(&self) -> Result<(), String> {
        let path = Self::path()?;
        let bytes = zeroize::Zeroizing::new(serde_json::to_vec(self).map_err(|_| {
            crate::ui!(
                "ChatGPT の認証情報を作成できません。",
                "Could not create ChatGPT credentials."
            )
        })?);
        save_protected(&path, &bytes)
    }
}

pub(super) fn credentials_directory() -> Result<std::path::PathBuf, String> {
    #[cfg(windows)]
    let directory = super::profile_directory();
    #[cfg(not(windows))]
    let directory = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(std::path::PathBuf::from)
                .filter(|path| path.is_absolute())
                .map(|path| path.join(".config"))
        })
        // Keep credentials in the pre-rename directory.
        .map(|path| path.join("kaze"));
    directory.ok_or_else(|| {
        crate::ui!(
            "Hayate のプロファイルが見つかりません。",
            "Hayate profile not found."
        )
        .into()
    })
}

pub(super) fn load_protected(path: &Path) -> Result<Option<zeroize::Zeroizing<Vec<u8>>>, String> {
    let info = match fs::symlink_metadata(path) {
        Ok(info) if info.is_file() && info.len() <= 1024 * 1024 => info,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        _ => {
            return Err(crate::ui!(
                "認証情報ファイルを確認できません。",
                "Could not verify the credentials file."
            )
            .into());
        }
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if info.permissions().mode() & 0o077 != 0 {
            return Err(crate::ui!(
                "認証情報ファイルのアクセス権限を 0600 にしてください。",
                "Set credentials file permissions to 0600."
            )
            .into());
        }
    }
    #[cfg(not(unix))]
    let _ = info;
    let file =
        zeroize::Zeroizing::new(fs::read(path).map_err(|_| {
            crate::ui!("認証情報を読み込めません。", "Could not read credentials.")
        })?);
    protect(&file, false).map(zeroize::Zeroizing::new).map(Some)
}

pub(super) fn save_protected(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let bytes = zeroize::Zeroizing::new(protect(bytes, true)?);
    save_private(path, &bytes)
        .map_err(|_| crate::ui!("認証情報を保存できません。", "Could not save credentials.").into())
}

pub(super) fn save_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| std::io::Error::other("missing profile directory"))?;
    fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

#[cfg(not(windows))]
fn protect(bytes: &[u8], _: bool) -> Result<Vec<u8>, String> {
    Ok(bytes.to_vec())
}

#[cfg(windows)]
fn protect(bytes: &[u8], encrypt: bool) -> Result<Vec<u8>, String> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    };
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    let result = unsafe {
        if encrypt {
            CryptProtectData(
                &input,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
    };
    if result == 0 || output.pbData.is_null() {
        return Err(crate::ui!(
            "Windows で認証情報を保護または復号できません。",
            "Windows could not protect or decrypt credentials."
        )
        .into());
    }
    let storage = unsafe { std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize) };
    let bytes = storage.to_vec();
    storage.zeroize();
    unsafe { LocalFree(output.pbData.cast()) };
    Ok(bytes)
}

#[derive(Clone)]
pub(super) struct Session(Arc<Mutex<Store>>);

impl Session {
    pub fn load() -> Result<Option<Self>, String> {
        let store = Store::load()?;
        Ok(store
            .accounts
            .get(&store.active)
            .filter(|account| !account.refresh_token.is_empty())
            .map(|_| Self(Arc::new(Mutex::new(store.clone())))))
    }

    pub fn registrations() -> Result<(String, Vec<(String, String)>), String> {
        let store = Store::load()?;
        let accounts = store
            .accounts
            .iter()
            .enumerate()
            .map(|(index, (id, account))| {
                let display = if account.email.is_empty() {
                    "ChatGPT"
                } else {
                    &account.email
                };
                (id.clone(), format!("{display} ({})", index + 1))
            })
            .collect();
        Ok((store.active, accounts))
    }

    pub fn select(client: &str) -> Result<Option<Self>, String> {
        let _guard = OAUTH_STORE.try_lock().map_err(|_| {
            crate::ui!(
                "ChatGPT の認証情報を更新中です。少し待ってから再試行してください。",
                "Refreshing ChatGPT credentials. Try again shortly."
            )
        })?;
        let mut store = Store::load()?;
        let account = store.accounts.get(client).ok_or(crate::ui!(
            "ChatGPT アカウントが見つかりません。",
            "ChatGPT account not found."
        ))?;
        let connected = !account.refresh_token.is_empty();
        store.active = client.to_owned();
        store.save()?;
        Ok(connected.then(|| Self(Arc::new(Mutex::new(store)))))
    }

    pub fn email(&self) -> String {
        self.0
            .lock()
            .ok()
            .and_then(|store| {
                store
                    .accounts
                    .get(&store.active)
                    .map(|account| account.email.clone())
            })
            .unwrap_or_default()
    }

    fn access(&self) -> Result<zeroize::Zeroizing<String>, String> {
        let mut store = self.0.lock().map_err(|_| {
            crate::ui!(
                "ChatGPT の認証情報を開けません。",
                "Could not open ChatGPT credentials."
            )
        })?;
        let client = store.active.clone();
        let _guard = OAUTH_STORE.lock().map_err(|_| {
            crate::ui!(
                "ChatGPT の認証情報を開けません。",
                "Could not open ChatGPT credentials."
            )
        })?;
        let mut current = Store::load()?;
        let account = current.accounts.get_mut(&client).ok_or(crate::ui!(
            "ChatGPT にサインインしてください。",
            "Sign in to ChatGPT."
        ))?;
        if account.refresh_token.is_empty() {
            return Err(
                crate::ui!("ChatGPT にサインインしてください。", "Sign in to ChatGPT.").into(),
            );
        }
        if account.expires > now() + 60 && !account.access_token.is_empty() {
            return Ok(zeroize::Zeroizing::new(account.access_token.clone()));
        }
        let refreshed = exchange(&[
            ("grant_type", "refresh_token"),
            ("client_id", &client),
            ("refresh_token", &account.refresh_token),
            ("resource", RESOURCE),
        ])?;
        let mut updated = account.clone();
        updated.apply(refreshed)?;
        let access = zeroize::Zeroizing::new(updated.access_token.clone());
        *account = updated.clone();
        current.save()?;
        store.accounts.insert(client, updated);
        Ok(access)
    }

    pub fn sign_out(self) -> Result<(), String> {
        let session = self.0.lock().map_err(|_| {
            crate::ui!(
                "ChatGPT の認証情報を開けません。",
                "Could not open ChatGPT credentials."
            )
        })?;
        let client = session.active.clone();
        let _guard = OAUTH_STORE.lock().map_err(|_| {
            crate::ui!(
                "ChatGPT の認証情報を開けません。",
                "Could not open ChatGPT credentials."
            )
        })?;
        let mut store = Store::load()?;
        let account = store.accounts.get_mut(&client).ok_or(crate::ui!(
            "ChatGPT にサインインしていません。",
            "Not signed in to ChatGPT."
        ))?;
        let revoked = (|| {
            let metadata = metadata()?;
            let url = auth_url(&metadata["revocation_endpoint"])?;
            let body = form(&[
                ("token", &account.refresh_token),
                ("token_type_hint", "refresh_token"),
                ("client_id", &client),
            ]);
            let response = agent(10)
                .post(url.as_str())
                .header("Content-Type", "application/x-www-form-urlencoded")
                .send(body.as_bytes())
                .map_err(|_| {
                    crate::ui!(
                        "ChatGPT でセッションを失効できませんでした。",
                        "Could not revoke the ChatGPT session."
                    )
                })?;
            if !response.status().is_success() {
                return Err(crate::ui!(
                    "ChatGPT でセッションを失効できませんでした。",
                    "Could not revoke the ChatGPT session."
                ));
            }
            Ok(())
        })();
        account.id_token.zeroize();
        account.access_token.zeroize();
        account.refresh_token.zeroize();
        account.expires = 0;
        store.save()?;
        revoked.map_err(str::to_owned)
    }

    fn catalog(&self) -> Result<Vec<Value>, String> {
        let access = self.access()?;
        let response: Value = decode(
            "ChatGPT",
            agent(15)
                .get(format!("{RESOURCE}/models"))
                .header("Authorization", format!("Bearer {}", *access))
                .call(),
        )?;
        response["models"].as_array().cloned().ok_or_else(|| {
            crate::ui!(
                "ChatGPT のモデル一覧を読み取れませんでした。",
                "Could not read the ChatGPT model list."
            )
            .into()
        })
    }

    pub fn models(&self) -> Result<Vec<String>, String> {
        Ok(self
            .catalog()?
            .iter()
            .filter(|entry| entry["visibility"] == "list")
            .filter_map(|entry| entry["slug"].as_str().map(str::to_owned))
            .collect())
    }

    pub fn vision(&self, model: &str) -> bool {
        self.catalog().is_ok_and(|models| {
            models
                .iter()
                .any(|entry| entry["slug"] == model && supports_vision(entry))
        })
    }

    pub fn chat(
        &self,
        model: &str,
        messages: &[Value],
        tools: &[Value],
        stream: &Stream,
    ) -> Result<ModelMessage, String> {
        let access = self.access()?;
        responses(
            "ChatGPT",
            "https://api.openai.com/v1/responses",
            &access,
            model,
            messages,
            tools,
            stream,
        )
    }
}

pub(super) fn responses(
    name: &str,
    endpoint: &str,
    access: &str,
    model: &str,
    messages: &[Value],
    tools: &[Value],
    stream: &Stream,
) -> Result<ModelMessage, String> {
    let body = response_body(model, messages, tools);
    stream.check()?;
    let request = stream
        .http
        .post(endpoint)
        .header("Content-Type", "application/json")
        .header("Accept", "text/event-stream");
    let request = if access.is_empty() {
        request
    } else {
        request.header("Authorization", format!("Bearer {access}"))
    };
    let mut reply = request.send(body.to_string().as_bytes()).map_err(|_| {
        crate::ui_format!(
            "{name} に接続できませんでした。",
            "Could not connect to {name}."
        )
    })?;
    if !reply.status().is_success() {
        return Err(crate::ui_format!(
            "{name} が HTTP {} を返しました。",
            "{name} returned HTTP {}.",
            reply.status().as_u16()
        ));
    }
    let reader = BufReader::new(reply.body_mut().as_reader().take(4 * 1024 * 1024));
    parse_stream(reader, stream)
}

impl Account {
    fn apply(&mut self, mut tokens: Tokens) -> Result<(), String> {
        let scopes = tokens.scope.take().unwrap_or_else(|| self.scopes.clone());
        if !scopes
            .split_whitespace()
            .any(|scope| scope == "chatgpt.tokens.use.direct")
            || !tokens.token_type.eq_ignore_ascii_case("Bearer")
            || tokens.access_token.is_empty()
        {
            return Err(crate::ui!(
                "ChatGPT プランの利用が承認されていません。",
                "Access to the ChatGPT plan was not authorized."
            )
            .into());
        }
        self.access_token.zeroize();
        self.access_token = std::mem::take(&mut tokens.access_token);
        if let Some(refresh) = tokens.refresh_token.take() {
            self.refresh_token.zeroize();
            self.refresh_token = refresh;
        }
        self.scopes = scopes;
        self.expires = now().saturating_add(tokens.expires_in);
        Ok(())
    }
}

pub(super) struct Attempt {
    listener: TcpListener,
    pub address: Url,
    redirect: String,
    state: String,
    nonce: String,
    verifier: zeroize::Zeroizing<String>,
    store: Store,
    prior: Option<String>,
}

impl Attempt {
    pub fn start(switch: bool) -> Result<Self, String> {
        let _guard = OAUTH_STORE.try_lock().map_err(|_| {
            crate::ui!(
                "ChatGPT の認証情報を更新中です。少し待ってから再試行してください。",
                "Refreshing ChatGPT credentials. Try again shortly."
            )
        })?;
        let mut store = Store::load()?;
        if store.host.is_empty() {
            let mut bytes = [0u8; 16];
            getrandom::getrandom(&mut bytes).map_err(|_| {
                crate::ui!(
                    "認証の乱数を生成できません。",
                    "Could not generate authentication randomness."
                )
            })?;
            bytes[6] = (bytes[6] & 15) | 64;
            bytes[8] = (bytes[8] & 63) | 128;
            let hex = bytes
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>();
            store.host = format!(
                "urn:uuid:{}-{}-{}-{}-{}",
                &hex[..8],
                &hex[8..12],
                &hex[12..16],
                &hex[16..20],
                &hex[20..]
            );
            store.save()?;
        }
        let prior =
            (!switch && store.accounts.contains_key(&store.active)).then(|| store.active.clone());
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|_| {
            crate::ui!(
                "サインインの受信ポートを開けません。",
                "Could not open the sign-in port."
            )
        })?;
        listener.set_nonblocking(true).map_err(|_| {
            crate::ui!("サインインを準備できません。", "Could not prepare sign-in.")
        })?;
        let port = listener
            .local_addr()
            .map_err(|_| {
                crate::ui!(
                    "サインインの受信ポートを確認できません。",
                    "Could not determine the sign-in port."
                )
            })?
            .port();
        let redirect = format!("http://127.0.0.1:{port}{CALLBACK}");
        let state = random()?;
        let nonce = random()?;
        let verifier = zeroize::Zeroizing::new(random()?);
        let challenge = BASE64.encode(Sha256::digest(verifier.as_bytes()));
        let mut address = Url::parse("https://auth.openai.com/api/accounts/authorize")
            .expect("fixed OAuth endpoint");
        address.query_pairs_mut().extend_pairs([
            (
                "client_id",
                prior.as_deref().unwrap_or("dynamic_agent_client"),
            ),
            ("ext_agent_host_id", &store.host),
            ("agent_name_hint", "Hayate"),
            ("response_type", "code"),
            ("redirect_uri", &redirect),
            ("scope", SCOPE),
            ("resource", RESOURCE),
            ("state", &state),
            ("nonce", &nonce),
            ("code_challenge_method", "S256"),
            ("code_challenge", &challenge),
        ]);
        if let Some(account) = prior.as_ref().and_then(|client| store.accounts.get(client)) {
            if !account.id_token.is_empty() {
                address
                    .query_pairs_mut()
                    .append_pair("id_token_hint", &account.id_token);
            }
        }
        Ok(Self {
            listener,
            address,
            redirect,
            state,
            nonce,
            verifier,
            store,
            prior,
        })
    }

    pub fn complete(self, cancel: &AtomicBool) -> Result<Session, String> {
        let (client, code) = self.callback(cancel)?;
        let mut tokens = exchange(&[
            ("grant_type", "authorization_code"),
            ("client_id", &client),
            ("code", &code),
            ("code_verifier", &self.verifier),
            ("redirect_uri", &self.redirect),
            ("resource", RESOURCE),
        ])?;
        let id = tokens.id_token.take().ok_or(crate::ui!(
            "ChatGPT の ID トークンがありません。",
            "Missing ChatGPT ID token."
        ))?;
        let claims = verify_id(&id, &client, &self.nonce, &tokens.access_token)?;
        let subject = claims["sub"]
            .as_str()
            .filter(|value| !value.is_empty())
            .ok_or(crate::ui!(
                "ChatGPT のアカウント ID がありません。",
                "Missing ChatGPT account ID."
            ))?;
        if self
            .store
            .accounts
            .get(&client)
            .is_some_and(|account| account.subject != subject)
        {
            return Err(crate::ui!(
                "サインインした ChatGPT アカウントが一致しません。",
                "The signed-in ChatGPT account does not match."
            )
            .into());
        }
        let mut account = Account {
            subject: subject.into(),
            email: claims["email"].as_str().unwrap_or_default().into(),
            id_token: id,
            refresh_token: String::new(),
            access_token: String::new(),
            scopes: String::new(),
            expires: 0,
        };
        account.apply(tokens)?;
        if account.refresh_token.is_empty() {
            return Err(crate::ui!(
                "ChatGPT の更新トークンがありません。",
                "Missing ChatGPT refresh token."
            )
            .into());
        }
        if cancel.load(Ordering::Acquire) {
            return Err(crate::ui!(
                "ChatGPT サインインを取り消しました。",
                "ChatGPT sign-in canceled."
            )
            .into());
        }
        let _guard = OAUTH_STORE.lock().map_err(|_| {
            crate::ui!(
                "ChatGPT の認証情報を開けません。",
                "Could not open ChatGPT credentials."
            )
        })?;
        let mut current = Store::load()?;
        if current.host != self.store.host {
            return Err(crate::ui!(
                "ChatGPT の認証設定が変更されました。もう一度サインインしてください。",
                "ChatGPT authentication settings changed. Sign in again."
            )
            .into());
        }
        current.accounts.insert(client.clone(), account);
        current.active = client;
        current.save()?;
        Ok(Session(Arc::new(Mutex::new(current))))
    }

    fn callback(&self, cancel: &AtomicBool) -> Result<(String, String), String> {
        let deadline = Instant::now() + Duration::from_secs(300);
        while Instant::now() < deadline && !cancel.load(Ordering::Acquire) {
            match self.listener.accept() {
                Ok((mut stream, address)) if address.ip().is_loopback() => {
                    let decision = read_callback(
                        &mut stream,
                        &self.redirect,
                        &self.state,
                        self.prior.as_deref(),
                    );
                    let (http, text) = match &decision {
                        Some(Ok(_)) => (
                            "200 OK",
                            crate::ui!(
                                "認証情報を受け取りました。Hayate に戻ってください。",
                                "Credentials received. Return to Hayate."
                            ),
                        ),
                        Some(Err(_)) => (
                            "400 Bad Request",
                            crate::ui!(
                                "サインインを完了できませんでした。Hayate に戻ってください。",
                                "Sign-in failed. Return to Hayate."
                            ),
                        ),
                        None => (
                            "400 Bad Request",
                            crate::ui!(
                                "このサインイン要求は無効です。",
                                "Invalid sign-in request."
                            ),
                        ),
                    };
                    let reply = format!(
                        "HTTP/1.1 {http}\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{text}",
                        text.len()
                    );
                    let _ = stream.set_write_timeout(Some(Duration::from_secs(1)));
                    let _ = stream.write_all(reply.as_bytes());
                    if let Some(decision) = decision {
                        return decision;
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(80))
                }
                Err(_) => {
                    return Err(crate::ui!(
                        "サインインの受信に失敗しました。",
                        "Could not receive the sign-in response."
                    )
                    .into());
                }
                _ => {}
            }
        }
        Err(crate::ui!(
            "ChatGPT サインインが取り消されたか時間切れになりました。",
            "ChatGPT sign-in canceled or timed out."
        )
        .into())
    }
}

fn read_callback(
    stream: &mut TcpStream,
    redirect: &str,
    state: &str,
    prior: Option<&str>,
) -> Option<Result<(String, String), String>> {
    stream.set_read_timeout(Some(Duration::from_secs(1))).ok()?;
    let mut request = String::new();
    BufReader::new(stream.take(8192))
        .read_line(&mut request)
        .ok()?;
    let mut fields = request.split_whitespace();
    if fields.next()? != "GET" {
        return None;
    }
    callback_values(fields.next()?, redirect, state, prior)
}

fn callback_values(
    target: &str,
    redirect: &str,
    state: &str,
    prior: Option<&str>,
) -> Option<Result<(String, String), String>> {
    if !target.starts_with("/auth/callback?") {
        return None;
    }
    let url = Url::parse(redirect).ok()?.join(target).ok()?;
    let mut values = BTreeMap::new();
    for (key, value) in url.query_pairs() {
        if values.insert(key, value).is_some() {
            return None;
        }
    }
    if values.get("state")?.as_ref() != state {
        return None;
    }
    if values.contains_key("error") {
        return Some(Err(crate::ui!(
            "ChatGPT の認証が承認されませんでした。",
            "ChatGPT authorization denied."
        )
        .into()));
    }
    let received = values.get("client_id").map(|id| id.as_ref());
    let client = match (prior, received) {
        (Some(prior), None) => prior,
        (Some(prior), Some(client)) if prior == client => prior,
        (None, Some(client)) if client.starts_with("oaiapp_") && client.len() <= 256 => client,
        _ => {
            return Some(Err(crate::ui!(
                "ChatGPT のクライアント ID が一致しません。",
                "ChatGPT client ID mismatch."
            )
            .into()));
        }
    };
    values
        .get("code")
        .filter(|code| !code.is_empty())
        .map(|code| Ok((client.into(), code.to_string())))
}

fn random() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::getrandom(&mut bytes).map_err(|_| {
        crate::ui!(
            "認証の乱数を生成できません。",
            "Could not generate authentication randomness."
        )
    })?;
    Ok(BASE64.encode(bytes))
}

fn form(values: &[(&str, &str)]) -> zeroize::Zeroizing<String> {
    zeroize::Zeroizing::new(
        url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(values.iter().copied())
            .finish(),
    )
}

fn exchange(values: &[(&str, &str)]) -> Result<Tokens, String> {
    decode(
        crate::ui!("ChatGPT 認証", "ChatGPT authentication"),
        agent(20)
            .post(TOKEN)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .send(form(values).as_bytes()),
    )
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn metadata() -> Result<Value, &'static str> {
    let document: Value = decode(
        crate::ui!("ChatGPT 認証", "ChatGPT authentication"),
        agent(10).get(DISCOVERY).call(),
    )
    .map_err(|_| {
        crate::ui!(
            "OpenAI の認証設定を取得できませんでした。",
            "Could not get OpenAI authentication settings."
        )
    })?;
    if document["issuer"] != AUTH {
        return Err(crate::ui!(
            "OpenAI の認証発行元が一致しません。",
            "OpenAI authentication issuer mismatch."
        ));
    }
    Ok(document)
}

fn auth_url(value: &Value) -> Result<Url, &'static str> {
    let url = value
        .as_str()
        .and_then(|value| Url::parse(value).ok())
        .ok_or(crate::ui!(
            "OpenAI の認証 URL が無効です。",
            "Invalid OpenAI authentication URL."
        ))?;
    if url.origin().ascii_serialization() != AUTH
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(crate::ui!(
            "OpenAI の認証 URL が無効です。",
            "Invalid OpenAI authentication URL."
        ));
    }
    Ok(url)
}

fn verify_id(token: &str, client: &str, nonce: &str, access: &str) -> Result<Value, String> {
    let invalid = crate::ui!(
        "ChatGPT の ID トークンを検証できませんでした。",
        "Could not verify the ChatGPT ID token."
    );
    let (signed, sig) = token.rsplit_once('.').ok_or(invalid)?;
    let (header, claims) = signed.split_once('.').ok_or(invalid)?;
    let header: Value = serde_json::from_slice(&BASE64.decode(header).map_err(|_| invalid)?)
        .map_err(|_| invalid)?;
    let signature = BASE64.decode(sig).map_err(|_| invalid)?;
    let key_id = header["kid"].as_str().ok_or(invalid)?;
    if header["alg"] != "RS256" {
        return Err(invalid.into());
    }
    let keys = auth_url(&metadata()?["jwks_uri"])?;
    let jwks: Value = decode("OpenAI JWKS", agent(10).get(keys.as_str()).call())?;
    let key = jwks["keys"]
        .as_array()
        .ok_or(invalid)?
        .iter()
        .find(|key| key["kid"] == key_id && key["kty"] == "RSA")
        .ok_or(invalid)?;
    let n = BASE64
        .decode(key["n"].as_str().ok_or(invalid)?)
        .map_err(|_| invalid)?;
    let e = BASE64
        .decode(key["e"].as_str().ok_or(invalid)?)
        .map_err(|_| invalid)?;
    ring::signature::RsaPublicKeyComponents { n: &n, e: &e }
        .verify(
            &ring::signature::RSA_PKCS1_2048_8192_SHA256,
            signed.as_bytes(),
            &signature,
        )
        .map_err(|_| invalid)?;
    let claims: Value = serde_json::from_slice(&BASE64.decode(claims).map_err(|_| invalid)?)
        .map_err(|_| invalid)?;
    let aud = &claims["aud"];
    let audience = aud == client
        || aud.as_array().is_some_and(|audiences| {
            audiences.iter().any(|aud| aud == client)
                && (audiences.len() == 1 || claims["azp"] == client)
        });
    let access_hash = BASE64.encode(&Sha256::digest(access.as_bytes())[..16]);
    if claims["iss"] != AUTH
        || !audience
        || claims["nonce"] != nonce
        || claims["exp"]
            .as_u64()
            .is_none_or(|expires| expires <= now())
        || claims["nbf"]
            .as_u64()
            .is_some_and(|not_before| not_before > now() + 60)
        || claims["at_hash"]
            .as_str()
            .is_some_and(|hash| hash != access_hash)
    {
        return Err(invalid.into());
    }
    Ok(claims)
}

fn response_body(model: &str, messages: &[Value], tools: &[Value]) -> Value {
    let mut instructions = Vec::new();
    let mut input = Vec::new();
    for message in messages {
        let role = message["role"].as_str().unwrap_or_default();
        if role == "system" {
            instructions.extend(message["content"].as_str());
        } else if role == "tool" {
            input.push(json!({"type":"function_call_output","call_id":message["tool_call_id"],"output":message["content"]}));
        } else {
            let mut content = Vec::new();
            if role == "assistant" {
                if let Some(text) = message["content"].as_str().filter(|text| !text.is_empty()) {
                    input.push(json!({"role":"assistant","content":text}));
                }
            } else if let Some(text) = message["content"].as_str().filter(|text| !text.is_empty()) {
                content.push(json!({"type":"input_text","text":text}));
            }
            for part in message["content"].as_array().into_iter().flatten() {
                if let Some(text) = part["text"].as_str() {
                    content.push(json!({"type":"input_text","text":text}));
                }
                if let Some(image) = part["image_url"]["url"].as_str() {
                    content.push(json!({"type":"input_image","image_url":image,"detail":"auto"}));
                }
            }
            if !content.is_empty() {
                input.push(json!({"type":"message","role":role,"content":content}));
            }
            for call in message["tool_calls"].as_array().into_iter().flatten() {
                input.push(json!({"type":"function_call","namespace":NAMESPACE,"call_id":call["id"],"name":call["function"]["name"],"arguments":call["function"]["arguments"]}));
            }
        }
    }
    let mut body = json!({"model":model,"input":input,"instructions":instructions.join("\n"),"store":false,"stream":true});
    if !tools.is_empty() {
        let functions: Vec<_> = tools.iter().map(|tool| json!({
            "type":"function","name":tool["function"]["name"],"description":tool["function"]["description"],
            "parameters":tool["function"]["parameters"],"strict":true,
        })).collect();
        body["tools"] = json!([{"type":"namespace","name":NAMESPACE,"description":"User-authorized Hayate browser actions","tools":functions}]);
        body["parallel_tool_calls"] = json!(false);
    }
    body
}

fn parse_stream(stream: impl BufRead, output: &Stream) -> Result<ModelMessage, String> {
    for line in stream.lines() {
        let line = line.map_err(|_| {
            crate::ui!(
                "ChatGPT の応答が中断されました。",
                "ChatGPT response interrupted."
            )
        })?;
        let Some(data) = line.strip_prefix("data:") else {
            continue;
        };
        if data.trim() == "[DONE]" {
            break;
        }
        let event: Value = serde_json::from_str(data.trim()).map_err(|_| {
            crate::ui!(
                "ChatGPT の応答形式が無効です。",
                "Invalid ChatGPT response format."
            )
        })?;
        match event["type"].as_str() {
            Some("response.output_text.delta" | "response.refusal.delta") => {
                if let Some(delta) = event["delta"].as_str() {
                    output.push(delta);
                }
            }
            Some("response.completed") => {
                let mut text = Vec::new();
                let mut calls = Vec::new();
                for item in event["response"]["output"].as_array().into_iter().flatten() {
                    if item["type"] == "message" {
                        for part in item["content"].as_array().into_iter().flatten() {
                            text.extend(part["text"].as_str().or_else(|| part["refusal"].as_str()));
                        }
                    } else if item["type"] == "function_call" {
                        if item["namespace"]
                            .as_str()
                            .is_some_and(|name| name != NAMESPACE)
                        {
                            return Err(crate::ui!(
                                "ChatGPT の操作名前空間が無効です。",
                                "Invalid ChatGPT action namespace."
                            )
                            .into());
                        }
                        calls.push(ToolCall::new(
                            &item["call_id"],
                            &item["name"],
                            item["arguments"]
                                .as_str()
                                .ok_or(crate::ui!(
                                    "ChatGPT の操作引数が無効です。",
                                    "Invalid ChatGPT action arguments."
                                ))?
                                .into(),
                        )?);
                    }
                }
                return Ok(ModelMessage {
                    content: Some(text.join("\n")),
                    tool_calls: Some(calls),
                    reasoning_content: None,
                });
            }
            Some("response.failed" | "response.incomplete" | "error") => {
                return Err(crate::ui!(
                    "ChatGPT の応答が完了しませんでした。",
                    "Incomplete ChatGPT response."
                )
                .into());
            }
            _ => {}
        }
    }
    Err(crate::ui!(
        "ChatGPT の応答が途中で終了しました。",
        "ChatGPT response ended early."
    )
    .into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn callback_rejects_unbound_and_mismatched_client() {
        let redirect = "http://127.0.0.1:34512/auth/callback";
        assert!(
            callback_values(
                "/auth/callback?state=wrong&code=abc",
                redirect,
                "right",
                Some("oaiapp_one")
            )
            .is_none()
        );
        assert!(
            callback_values(
                "/auth/callback?state=right&code=abc&client_id=oaiapp_two",
                redirect,
                "right",
                Some("oaiapp_one")
            )
            .unwrap()
            .is_err()
        );
        let (client, code) = callback_values(
            "/auth/callback?state=right&code=abc&client_id=oaiapp_one",
            redirect,
            "right",
            None,
        )
        .unwrap()
        .unwrap();
        assert_eq!((client.as_str(), code.as_str()), ("oaiapp_one", "abc"));
    }

    #[test]
    fn response_requires_completion_and_preserves_tool_id() {
        let output = Stream::new();
        assert!(
            parse_stream(
                &b"data: {\"type\":\"response.output_text.delta\",\"delta\":\"partial\"}\n"[..],
                &output
            )
            .is_err()
        );
        assert_eq!(output.take(), "partial");
        let completed = json!({"type":"response.completed","response":{"output":[
            {"type":"function_call","namespace":NAMESPACE,"name":"read_page","call_id":"call_1","arguments":"{}"}
        ]}});
        let message = parse_stream(format!("data: {completed}\n\n").as_bytes(), &output).unwrap();
        assert_eq!(message.tool_calls.unwrap()[0].id, "call_1");
    }
}
