//! Chrome fonts. The renderer may write the profile, so only accept Google
//! Fonts blobs whose Git object ID matches our bundled catalog.
use crate::browser::settings::Settings;
use serde::{Deserialize, Serialize};
use std::{io::Write, path::PathBuf, time::Duration};

const CATALOG: &str = include_str!("google-fonts.tsv");

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiFont {
    pub source: String,
    pub family: String,
}

fn google_faces() -> impl Iterator<Item = (&'static str, &'static str, &'static str)> {
    CATALOG.lines().skip(1).filter_map(|line| {
        let mut columns = line.split('\t');
        Some((columns.next()?, columns.next()?, columns.next()?))
    })
}

pub(crate) fn google_names() -> Vec<&'static str> {
    google_faces().map(|face| face.0).collect()
}

pub(super) fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= 96
        && name
            .chars()
            .all(|ch| ch.is_alphanumeric() || " -_.".contains(ch))
}

fn verified(bytes: &[u8], id: &str) -> bool {
    let mut digest = ring::digest::Context::new(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY);
    digest.update(format!("blob {}\0", bytes.len()).as_bytes());
    digest.update(bytes);
    digest
        .finish()
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>()
        == id
        && super::web::supported_data(bytes)
}

fn cached(path: &std::path::Path, id: &str) -> Option<Vec<u8>> {
    let info = path.symlink_metadata().ok()?;
    if !info.is_file() || info.len() > super::FONT_LIMIT as u64 {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    verified(&bytes, id).then_some(bytes)
}

fn store(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().unwrap();
    std::fs::create_dir_all(dir)?;
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    temp.write_all(bytes)?;
    temp.persist(path)?;
    Ok(())
}

fn cache_path(id: &str) -> Option<PathBuf> {
    Some(Settings::path()?.with_file_name(format!("ui-font-{id}.ttf")))
}

fn download(file: &str, id: &str) -> Option<Vec<u8>> {
    let commit = CATALOG.lines().next()?;
    let url = format!("https://raw.githubusercontent.com/google/fonts/{commit}/{file}");
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(18)))
        .build()
        .into();
    let mut response = agent.get(&url).call().ok()?;
    if !response.status().is_success() {
        return None;
    }
    let bytes = response
        .body_mut()
        .with_config()
        .limit(super::FONT_LIMIT as u64)
        .read_to_vec()
        .ok()?;
    verified(&bytes, id).then_some(bytes)
}

impl UiFont {
    pub(crate) fn key(&self) -> &str {
        match self.source.as_str() {
            "biz" | "line" | "system" | "local" | "google" => &self.source,
            _ => "noto",
        }
    }

    // Called only for a trusted settings submission. Startup never downloads.
    pub(crate) fn prepare(&mut self) -> Result<(), &'static str> {
        match self.key() {
            "local" => {
                let name = super::web::installed_names()
                    .iter()
                    .find(|name| name.eq_ignore_ascii_case(&self.family))
                    .ok_or(crate::ui!(
                        "指定したフォントが端末に見つかりません。候補から選んでください。",
                        "Font not found on this device. Choose a suggestion."
                    ))?;
                self.family.clone_from(name);
            }
            "google" => {
                let (name, file, id) = google_faces()
                    .find(|face| face.0.eq_ignore_ascii_case(&self.family))
                    .ok_or(crate::ui!(
                        "Google Fonts の一覧にない書体です。候補から選んでください。",
                        "Font not listed in Google Fonts. Choose a suggestion."
                    ))?;
                self.family = name.into();
                let path = cache_path(id).ok_or(crate::ui!(
                    "フォントを保存する場所がありません。",
                    "No font save location."
                ))?;
                if cached(&path, id).is_none() {
                    let bytes = download(file, id).ok_or(crate::ui!(
                        "フォントを取得できません。接続を確認して再度保存してください。",
                        "Could not download font. Check your connection and save again."
                    ))?;
                    store(&path, &bytes).map_err(|_| {
                        crate::ui!("フォントを保存できませんでした。", "Could not save font.")
                    })?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn load_google(&self, desktop: bool) -> Option<()> {
        let (_, _, id) = google_faces().find(|face| face.0 == self.family)?;
        let path = cache_path(id)?;
        let path = if desktop {
            // Never pass a renderer-writable path to desktop font parsers.
            let private = crate::desktop::profile_directory()?
                .join("ui-fonts")
                .join(format!("{id}.ttf"));
            if cached(&private, id).is_none() {
                store(&private, &cached(&path, id)?).ok()?;
            }
            private
        } else {
            path
        };
        if super::is_registered(&path) {
            return Some(());
        }
        if !desktop {
            cached(&path, id)?;
        }
        if !super::register(&path) {
            return None;
        }
        #[cfg(windows)]
        if desktop {
            super::register_windows_face(&path);
        }
        crate::raster::refresh_ui_fonts();
        Some(())
    }

    pub(crate) fn css(&self, desktop: bool) -> String {
        let family = match self.key() {
            "system" => {
                return if desktop {
                    "inherit"
                } else {
                    "system-ui, sans-serif"
                }
                .into();
            }
            "biz" => "BIZ UDPGothic",
            "line" => "LINE Seed JP",
            "local" if valid_name(&self.family) => &self.family,
            "google" if valid_name(&self.family) && self.load_google(desktop).is_some() => {
                &self.family
            }
            _ => "Noto Sans JP",
        };
        let fallback = if family == "Noto Sans JP" {
            ""
        } else {
            r#""Noto Sans JP", "#
        };
        format!(r#""{family}", {fallback}"Noto Sans CJK JP", "Yu Gothic UI", sans-serif"#)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_presets_match_catalog() {
        for family in ["BIZ UDPGothic", "LINE Seed JP"] {
            let (_, file, id) = google_faces().find(|face| face.0 == family).unwrap();
            let path = super::super::bundled_font(file.rsplit('/').next().unwrap()).unwrap();
            assert!(cached(&path, id).is_some());
            assert!(!verified(b"invalid", id));
        }
        assert!(google_names().iter().all(|name| valid_name(name)));
    }

    #[test]
    fn custom_font_cannot_inject_css_or_fetch_arbitrary_urls() {
        for source in ["local", "google"] {
            let mut font = UiFont {
                source: source.into(),
                family: "</style>https://example.org".into(),
            };
            assert!(font.prepare().is_err());
            assert_eq!(font.css(false), UiFont::default().css(false));
        }
    }

    #[test]
    #[ignore = "requires network access to the Google Fonts repository"]
    fn fetch_google_font() {
        let (_, file, id) = google_faces()
            .find(|face| face.0 == "Zen Maru Gothic")
            .unwrap();
        assert!(download(file, id).is_some());
    }
}
