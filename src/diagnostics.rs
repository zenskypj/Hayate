//! Opt-in, local aggregation of unsupported features. Renderers only collect
//! bounded records; the desktop parent owns the JSONL file and validates IPC
//! records again. No page text, cookie, raw CSS value or exception text is saved.
use std::{
    cell::RefCell,
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

const MAX_RECORDS: usize = 2048;
const MAX_NAME: usize = 160;
const MAX_URL: usize = 2048;
static MODULE_ENABLED: AtomicBool = AtomicBool::new(true);
static ENABLED: AtomicBool = AtomicBool::new(false);
static CONFIG: OnceLock<Config> = OnceLock::new();
static WRITER: Mutex<()> = Mutex::new(());

struct Config {
    output: PathBuf,
    full_urls: bool,
    worker: bool,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Record {
    pub url: String,
    pub kind: String,
    pub name: String,
    pub count: u64,
}

#[derive(Default)]
struct Accumulator {
    url: String,
    records: BTreeMap<(String, String, String), u64>,
}

thread_local! { static CURRENT: RefCell<Accumulator> = RefCell::new(Accumulator::default()); }

/// Called once by main, before it starts any workers. Private browsing never
/// persists this diagnostic history, including when normal browsing opted in.
pub fn initialize(worker: bool, private: bool) {
    let enabled = !private
        && std::env::var("KAZE_LOG")
            .is_ok_and(|value| value.split(',').any(|part| part.trim() == "unsupported"));
    let output = std::env::var_os("KAZE_UNSUPPORTED_LOG")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            crate::desktop::profile_directory()
                .map(|root| root.join("unsupported.jsonl"))
                .unwrap_or_else(|| PathBuf::from("hayate-unsupported.jsonl"))
        });
    let _ = CONFIG.set(Config {
        output,
        full_urls: std::env::var("KAZE_LOG_URLS").is_ok_and(|value| value == "full"),
        worker,
    });
    ENABLED.store(enabled, Ordering::Relaxed);
}

pub(crate) fn set_module_enabled(active: bool) {
    MODULE_ENABLED.store(active, Ordering::Relaxed);
    if !active {
        CURRENT.with(|current| *current.borrow_mut() = Accumulator::default());
    }
}

#[inline]
pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
        && MODULE_ENABLED.load(Ordering::Relaxed)
        && !crate::desktop::is_private()
}

/// Windows workers learn that their profile is private only after the inherited
/// broker handles have been removed from their arguments. Revoke collection at
/// that point as well as checking privacy at every collection/append boundary.
pub(crate) fn disable_for_private() {
    ENABLED.store(false, Ordering::Relaxed);
    CURRENT.with(|current| *current.borrow_mut() = Accumulator::default());
}

#[cfg(windows)]
pub(crate) fn full_urls_enabled() -> bool {
    enabled() && CONFIG.get().is_some_and(|config| config.full_urls)
}

pub fn set_page_url(url: &url::Url) {
    if !enabled() {
        return;
    }
    let full = CONFIG.get().is_some_and(|config| config.full_urls);
    let key = normalized_url(url.as_str(), full);
    CURRENT.with(|current| current.borrow_mut().url = key);
}

/// Names must be identifiers or coarse categories, never arbitrary source or
/// error messages. Invalid inputs are discarded rather than copied to disk.
#[inline]
pub fn record(kind: &str, name: &str) {
    if !enabled() {
        return;
    }
    if !valid_kind(kind) || !valid_name(name) {
        return;
    }
    CURRENT.with(|current| {
        let mut current = current.borrow_mut();
        if current.url.is_empty() {
            return;
        }
        let key = (current.url.clone(), kind.to_owned(), name.to_owned());
        if current.records.len() >= MAX_RECORDS && !current.records.contains_key(&key) {
            return;
        }
        let count = current.records.entry(key).or_default();
        *count = count.saturating_add(1);
    });
}

pub fn has_pending() -> bool {
    enabled() && CURRENT.with(|current| !current.borrow().records.is_empty())
}

pub fn drain() -> Vec<Record> {
    if !enabled() {
        return Vec::new();
    }
    CURRENT.with(|current| {
        let mut records = std::mem::take(&mut current.borrow_mut().records)
            .into_iter()
            .map(|((url, kind, name), count)| Record {
                url,
                kind,
                name,
                count,
            })
            .collect::<Vec<_>>();
        records.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
        records
    })
}

/// A thread with inherited page context can collect independently and send its
/// records through an existing parent-owned channel; recording never opens a file.
pub fn append(records: &[Record]) -> io::Result<()> {
    if !enabled() {
        return Ok(());
    }
    let Some(config) = CONFIG.get().filter(|config| !config.worker) else {
        return Ok(());
    };
    if records.is_empty() {
        return Ok(());
    }
    let _lock = WRITER
        .lock()
        .map_err(|_| io::Error::other("diagnostic writer unavailable"))?;
    append_to(&config.output, records, config.full_urls)
}

fn append_to(path: &Path, records: &[Record], full_urls: bool) -> io::Result<()> {
    if let Some(parent) = path.parent().filter(|path| !path.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    for record in records.iter().take(MAX_RECORDS) {
        if !valid_kind(&record.kind) || !valid_name(&record.name) || record.count == 0 {
            continue;
        }
        let safe = Record {
            url: normalized_url(&record.url, full_urls),
            kind: record.kind.clone(),
            name: record.name.clone(),
            count: record.count.min(1_000_000_000),
        };
        let mut line = serde_json::to_vec(&safe)?;
        line.push(b'\n');
        file.write_all(&line)?;
    }
    Ok(())
}

/// Headless commands flush their main-thread aggregate on every return path.
/// Sandboxed workers have no file-writing capability here.
pub struct FlushOnExit;
impl Drop for FlushOnExit {
    fn drop(&mut self) {
        if let Err(error) = append(&drain()) {
            eprintln!("Hayate diagnostic log: {error}");
        }
    }
}

fn normalized_url(value: &str, full: bool) -> String {
    if value.len() > 8 * MAX_URL {
        return "opaque".into();
    }
    let Ok(mut url) = url::Url::parse(value) else {
        return "opaque".into();
    };
    let result = if !matches!(url.scheme(), "http" | "https") {
        format!("{}:", url.scheme())
    } else if !full || value.len() > MAX_URL {
        url.origin().ascii_serialization()
    } else {
        let _ = url.set_username("");
        let _ = url.set_password(None);
        url.set_fragment(None);
        url.to_string()
    };
    if result.len() > MAX_URL {
        "opaque".into()
    } else {
        result
    }
}

fn valid_kind(kind: &str) -> bool {
    matches!(
        kind,
        "css-property" | "css-at-rule" | "js-global" | "js-method" | "js-syntax" | "load-error"
    )
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME
        && name.chars().all(|ch| {
            ch.is_alphanumeric()
                || matches!(
                    ch,
                    '_' | '-'
                        | '$'
                        | '.'
                        | ':'
                        | '@'
                        | '+'
                        | '='
                        | '/'
                        | '?'
                        | '!'
                        | '<'
                        | '>'
                        | '*'
                        | '%'
                        | '('
                        | ')'
                        | '['
                        | ']'
                        | '{'
                        | '}'
                        | ','
                        | ';'
                        | '&'
                        | '|'
                        | '^'
                        | '~'
                )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origin_redaction_removes_path_query_credentials_and_fragment() {
        assert_eq!(
            normalized_url(
                "https://user:secret@example.test/a?token=private#text",
                false
            ),
            "https://example.test"
        );
        assert_eq!(
            normalized_url("file:///home/user/private.txt", true),
            "file:"
        );
        assert_eq!(normalized_url("data:text/plain,private", true), "data:");
    }

    #[test]
    fn explicit_full_url_still_removes_credentials_and_fragment() {
        assert_eq!(
            normalized_url("https://user:secret@example.test/a?q=x#private", true),
            "https://example.test/a?q=x"
        );
    }

    #[test]
    fn renderer_urls_are_bounded_even_when_the_origin_is_oversized() {
        assert_eq!(
            normalized_url(&format!("https://{}.test/", "a".repeat(MAX_URL)), false),
            "opaque"
        );
        assert_eq!(
            normalized_url(
                &format!("https://example.test/{}", "a".repeat(9 * MAX_URL)),
                true
            ),
            "opaque"
        );
    }

    #[test]
    fn late_private_worker_initialization_discards_pending_diagnostics() {
        const CHILD: &str = "KAZE_TEST_PRIVATE_DIAGNOSTICS";
        if std::env::var_os(CHILD).is_none() {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("private.jsonl");
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "diagnostics::tests::late_private_worker_initialization_discards_pending_diagnostics"])
                .env(CHILD, "1")
                .env("RUST_TEST_THREADS", "1")
                .env("KAZE_LOG", "unsupported")
                .env("KAZE_UNSUPPORTED_LOG", &path)
                .env_remove("KAZE_PRIVATE")
                .status()
                .unwrap();
            assert!(status.success());
            assert!(!path.exists());
            return;
        }
        initialize(false, false);
        set_page_url(&url::Url::parse("https://example.test/private").unwrap());
        record("js-global", "BeforeWorkerProfileWasKnown");
        assert!(has_pending());
        disable_for_private();
        record("js-global", "AfterPrivateWorkerStarted");
        assert!(!enabled());
        assert!(!has_pending());
        assert!(drain().is_empty());
        append(&[Record {
            url: "https://example.test".into(),
            kind: "js-global".into(),
            name: "InjectedWorkerRecord".into(),
            count: 1,
        }])
        .unwrap();
    }

    #[test]
    fn parent_validates_renderer_records_and_writes_json_lines() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("unsupported.jsonl");
        let records = [
            Record {
                url: "https://example.test/private?q=secret".into(),
                kind: "css-property".into(),
                name: "unknown-layout".into(),
                count: 3,
            },
            Record {
                url: "https://example.test/".into(),
                kind: "message".into(),
                name: "arbitrary".into(),
                count: 1,
            },
            Record {
                url: "https://example.test/".into(),
                kind: "js-global".into(),
                name: "cookie value".into(),
                count: 1,
            },
        ];
        append_to(&path, &records, false).unwrap();
        let data = fs::read_to_string(&path).unwrap();
        assert_eq!(data.lines().count(), 1);
        let record: Record = serde_json::from_str(data.trim()).unwrap();
        assert_eq!(record.url, "https://example.test");
        assert_eq!(record.count, 3);
        assert!(!data.contains("secret"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }
}
