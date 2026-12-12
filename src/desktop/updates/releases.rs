use std::{
    fs::{File, OpenOptions, TryLockError},
    io::{self, Read},
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use semver::Version;
use serde::{Deserialize, Serialize};
use url::Url;

pub(super) const VERSION: &str = env!("CARGO_PKG_VERSION");
const RELEASES_URL: &str = "https://api.github.com/repos/zenskypj/Hayate/releases?per_page=30";
const DOWNLOAD_ROOT: &str = "https://github.com/zenskypj/Hayate/releases/download/";
pub(super) const DAILY_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Distribution {
    AppImage,
    Debian,
    Windows,
}

impl Distribution {
    pub(super) fn current() -> Option<Self> {
        let exe = std::env::current_exe().ok()?;
        let marker = exe.parent()?.parent()?.join("share/hayate/distribution");
        let mut content = String::new();
        File::open(marker)
            .ok()?
            .take(32)
            .read_to_string(&mut content)
            .ok()?;
        match content.trim() {
            "appimage" if cfg!(all(target_os = "linux", target_arch = "x86_64")) => {
                Some(Self::AppImage)
            }
            "deb" if cfg!(all(target_os = "linux", target_arch = "x86_64")) => Some(Self::Debian),
            "windows-installer" if cfg!(all(windows, target_arch = "x86_64")) => {
                Some(Self::Windows)
            }
            _ => None,
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::AppImage => "Linux x86-64 · .AppImage",
            Self::Debian => "Debian / Ubuntu amd64 · .deb",
            Self::Windows => "Windows x64 · .exe",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::AppImage => "appimage",
            Self::Debian => "deb",
            Self::Windows => "windows",
        }
    }

    fn matches(self, filename: &str) -> bool {
        let (prefixes, suffix): (&[&str], _) = match self {
            Self::AppImage => (&["HayateBrowser-", "Hayate-"], "-x86_64.AppImage"),
            Self::Debian => (&["hayate-browser_"], "_amd64.deb"),
            Self::Windows => (&["HayateBrowser-", "Hayate-"], "-Windows-x64.exe"),
        };
        prefixes.iter().any(|prefix| {
            filename.strip_prefix(*prefix).is_some_and(|rest| {
                rest.ends_with(suffix)
                    && rest
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"._+-".contains(&byte))
            })
        })
    }
}

#[derive(Debug)]
pub(super) struct Update {
    pub version: Version,
    pub filename: String,
    pub download: Url,
}

pub(super) enum Outcome {
    Skipped(Duration),
    Busy,
    Checked {
        update: Option<Update>,
        notify: bool,
    },
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: Url,
    state: String,
    size: u64,
}

#[derive(Default, Deserialize, Serialize)]
struct State {
    last_attempt: Option<u64>,
    notified: Option<String>,
}

impl State {
    fn wait(&self, now: u64) -> Duration {
        self.last_attempt
            .and_then(|last| now.checked_sub(last))
            .map(|elapsed| DAILY_INTERVAL.saturating_sub(Duration::from_secs(elapsed)))
            .unwrap_or_default()
    }

    fn save(&self, file: &Path) -> io::Result<()> {
        let mut staged = tempfile::NamedTempFile::new_in(file.parent().unwrap())?;
        serde_json::to_writer(staged.as_file_mut(), self)?;
        staged.as_file().sync_all()?;
        staged.persist(file)?;
        Ok(())
    }
}

pub(super) fn check(
    profile: Option<&Path>,
    distribution: Distribution,
    manual: bool,
) -> io::Result<Outcome> {
    let Some(profile) = profile else {
        return fetch(distribution).map(|update| Outcome::Checked {
            update,
            notify: false,
        });
    };
    let name = distribution.key();
    let lock_path = profile.join(format!("release-check-{name}.lock"));
    crate::browser::storage::open_profile(&lock_path)?;
    let lock = OpenOptions::new().read(true).write(true).open(lock_path)?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Ok(Outcome::Busy),
        Err(error) => return Err(error.into()),
    }
    let file = profile.join(format!("release-check-{name}.json"));
    let mut state: State = File::open(&file)
        .ok()
        .and_then(|input| serde_json::from_reader(input.take(4096)).ok())
        .unwrap_or_default();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_secs();
    let wait = state.wait(now);
    if !manual && !wait.is_zero() {
        return Ok(Outcome::Skipped(wait));
    }
    state.last_attempt = Some(now);
    state.save(&file)?;
    let update = fetch(distribution)?;
    let notify = if let Some(candidate) = &update {
        let version = candidate.version.to_string();
        let new_notification = !manual && state.notified.as_deref() != Some(&version);
        if new_notification || manual {
            state.notified = Some(version);
            state.save(&file)?;
        }
        new_notification
    } else {
        false
    };
    Ok(Outcome::Checked { update, notify })
}

fn fetch(distribution: Distribution) -> io::Result<Option<Update>> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .max_redirects(0)
        .build()
        .into();
    let mut response = agent
        .get(RELEASES_URL)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", concat!("Hayate/", env!("CARGO_PKG_VERSION")))
        .call()
        .map_err(io::Error::other)?;
    if response.status() != 200 {
        return Err(io::Error::other("Unexpected GitHub releases response"));
    }
    let bytes = response
        .body_mut()
        .with_config()
        .limit(2 * 1024 * 1024)
        .read_to_vec()
        .map_err(io::Error::other)?;
    let releases: Vec<Release> = serde_json::from_slice(&bytes)?;
    let installed = Version::parse(VERSION).map_err(io::Error::other)?;
    Ok(select(releases, &installed, distribution))
}

fn select(
    releases: Vec<Release>,
    installed: &Version,
    distribution: Distribution,
) -> Option<Update> {
    releases
        .into_iter()
        .filter(|release| !release.draft)
        .filter_map(|release| {
            let version = Version::parse(release.tag_name.strip_prefix('v')?).ok()?;
            if !version.cmp_precedence(installed).is_gt() {
                return None;
            }
            let asset = release.assets.into_iter().find(|asset| {
                asset.state == "uploaded"
                    && asset.size != 0
                    && distribution.matches(&asset.name)
                    && asset.browser_download_url.as_str()
                        == format!("{DOWNLOAD_ROOT}{}/{}", release.tag_name, asset.name)
            })?;
            Some(Update {
                version,
                filename: asset.name,
                download: asset.browser_download_url,
            })
        })
        .max_by(|left, right| left.version.cmp_precedence(&right.version))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, name: &str) -> Release {
        Release {
            tag_name: tag.into(),
            draft: false,
            assets: vec![Asset {
                name: name.into(),
                browser_download_url: Url::parse(&format!("{DOWNLOAD_ROOT}{tag}/{name}")).unwrap(),
                state: "uploaded".into(),
                size: 1024,
            }],
        }
    }

    #[test]
    fn selects_only_the_newest_uploaded_release_for_the_installed_package() {
        let mut draft = release("v1.0.0", "hayate-browser_1.0.0_amd64.deb");
        draft.draft = true;
        let mut incomplete = release("v0.9.0", "hayate-browser_0.9.0_amd64.deb");
        incomplete.assets[0].state = "starter".into();
        let mut external = release("v0.8.0", "hayate-browser_0.8.0_amd64.deb");
        external.assets[0].browser_download_url =
            Url::parse("https://example.com/file.deb").unwrap();
        let installed = Version::parse("0.2.9").unwrap();
        let candidate = select(
            vec![
                release("v0.2.9", "hayate-browser_0.2.9_amd64.deb"),
                release("v0.2.10", "hayate-browser_0.2.10_amd64.deb"),
                release("v0.2.11", "hayate-browser_0.2.11_amd64.deb"),
                release("v0.2.12", "hayate-browser_0.2.12_arm64.deb"),
                release("v0.3.0", "HayateBrowser-0.3.0-x86_64.AppImage"),
                release("v0.4.0", "HayateBrowser-0.4.0-Windows-x64.exe"),
                draft,
                incomplete,
                external,
            ],
            &installed,
            Distribution::Debian,
        )
        .unwrap();
        assert_eq!(candidate.version.to_string(), "0.2.11");
        assert_eq!(candidate.filename, "hayate-browser_0.2.11_amd64.deb");
        assert!(
            select(
                vec![release("v0.2.9", "HayateBrowser-0.2.9-x86_64.AppImage")],
                &installed,
                Distribution::AppImage,
            )
            .is_none()
        );
    }

    #[test]
    fn automatic_checks_share_a_persisted_24_hour_interval() {
        let directory = tempfile::tempdir().unwrap();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let state = State {
            last_attempt: Some(now),
            notified: None,
        };
        assert_eq!(state.wait(now + 1), DAILY_INTERVAL - Duration::from_secs(1));
        assert!(state.wait(now + DAILY_INTERVAL.as_secs()).is_zero());
        assert!(state.wait(now - 1).is_zero());
        state
            .save(&directory.path().join("release-check-deb.json"))
            .unwrap();
        assert!(matches!(
            check(Some(directory.path()), Distribution::Debian, false).unwrap(),
            Outcome::Skipped(_)
        ));
    }
}
