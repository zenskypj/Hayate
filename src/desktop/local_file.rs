//! Only explicit desktop input can grant access to a local document.
use super::session::Action;
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{io::Read, path::Path};
use url::Url;

const LIMIT: u64 = crate::pdf::INPUT_LIMIT as u64;

pub(super) fn input(value: String, startup: bool) -> Action {
    let text = value.trim();
    let path = Path::new(&value);
    let url = if text
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("file:"))
    {
        Url::parse(text).ok()
    } else if path.is_absolute()
        || text.starts_with("./")
        || text.starts_with("../")
        || text.starts_with(r"\\")
        || (startup && !text.contains("://") && path.is_file())
    {
        std::path::absolute(path)
            .ok()
            .and_then(|p| Url::from_file_path(p).ok())
    } else {
        return Action::Address(value, None);
    };
    open(url, false)
}

pub(super) fn open(url: Option<Url>, reload: bool) -> Action {
    let result = url
        .ok_or_else(|| crate::ui!("無効なファイル URL です。", "Invalid file URL.").to_owned())
        .and_then(|url| read(&url).map(|data| (url, data)));
    Action::Local(result, reload)
}

fn read(url: &Url) -> Result<String, String> {
    let invalid = || {
        crate::ui!(
            "ローカルファイルを指定してください。",
            "Choose a local file."
        )
        .to_owned()
    };
    if url.scheme() != "file" || url.host().is_some() || url.as_str().len() > 32768 {
        return Err(invalid());
    }
    let path = url.to_file_path().map_err(|_| invalid())?;
    #[cfg(windows)]
    if !matches!(path.components().next(), Some(std::path::Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_)))
        || path.to_string_lossy()[2..].contains(':')
    {
        return Err(invalid());
    }
    let error = |e: std::io::Error| {
        format!(
            "{} {e}",
            crate::ui!("ファイルを開けません。", "Could not open file.")
        )
    };
    let metadata = path.metadata().map_err(error)?;
    if !metadata.is_file() {
        return Err(invalid());
    }
    let large = || {
        crate::ui!(
            "ファイルは 32 MiB 以下にしてください。",
            "The file must be 32 MiB or smaller."
        )
        .to_owned()
    };
    if metadata.len() > LIMIT {
        return Err(large());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(error)?
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(error)?;
    if bytes.len() as u64 > LIMIT {
        return Err(large());
    }
    Ok(STANDARD.encode(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::{Browse, BrowseResult, Network};
    use std::sync::atomic::AtomicBool;

    #[test]
    fn local_file_argument_and_url_render_with_links() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("日本語 # 100%.HTML");
        std::fs::write(
            &path,
            r#"<!doctype html><a id="next" href="next.html#part">Next</a>"#,
        )
        .unwrap();
        let url = Url::from_file_path(&path).unwrap();
        for value in [path.to_str().unwrap(), url.as_str()] {
            let Action::Local(Ok((target, data)), false) = input(value.into(), true) else {
                panic!()
            };
            assert_eq!(target, url);
            let network = Network::default();
            let stop = AtomicBool::new(false);
            assert!(network.load(target.clone(), &stop).is_err());
            let BrowseResult::Page(page) = network
                .browse(Browse::Local(target, &data), None, &stop)
                .unwrap()
            else {
                panic!()
            };
            let id = page.document().element_by_id("next").unwrap();
            assert_eq!(page.link(id), Some(url.join("next.html#part").unwrap()));
        }
    }

    #[test]
    fn local_file_rejects_remote_hosts_directories_and_large_inputs() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("big.txt");
        std::fs::File::create(&path)
            .unwrap()
            .set_len(LIMIT + 1)
            .unwrap();
        for value in [
            "file://server/share/foo.html",
            dir.path().to_str().unwrap(),
            path.to_str().unwrap(),
        ] {
            assert!(matches!(
                input(value.into(), false),
                Action::Local(Err(_), _)
            ));
        }
        for value in ["https://example.org/", "example.org", "search terms"] {
            assert!(matches!(
                input(value.into(), true),
                Action::Address(_, None)
            ));
        }
    }
}
