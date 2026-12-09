//! Parent and renderer data have distinct filesystem grants.

use std::{
    io,
    path::{Path, PathBuf},
};

#[cfg(not(windows))]
pub(super) fn page_directory(root: &Path) -> io::Result<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    let destination = root.join("page-data");
    match std::fs::symlink_metadata(&destination) {
        Ok(info) if info.is_dir() && !info.file_type().is_symlink() => return Ok(destination),
        Ok(_) => {
            return Err(io::Error::other(
                "page data path must be a regular directory",
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(root)?;
    let staging = tempfile::Builder::new()
        .prefix(".page-data-")
        .tempdir_in(root)?;
    for name in ["webstorage", "extensions"] {
        std::fs::create_dir(staging.path().join(name))?;
    }
    if root.join("settings.json").is_file() {
        std::fs::copy(
            root.join("settings.json"),
            staging.path().join("settings.json"),
        )?;
    }
    // VACUUM INTO takes a consistent snapshot even when the old database uses WAL.
    for name in [
        "webstorage/local.sqlite3",
        "extensions/registry.sqlite3",
        "apps.sqlite3",
    ] {
        let source = root.join(name);
        if !source.is_file() {
            continue;
        }
        let database = rusqlite::Connection::open_with_flags(
            source,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .map_err(io::Error::other)?;
        database
            .busy_timeout(std::time::Duration::from_secs(5))
            .map_err(io::Error::other)?;
        database
            .execute(
                "VACUUM INTO ?1",
                [staging.path().join(name).to_string_lossy().as_ref()],
            )
            .map_err(io::Error::other)?;
    }
    match std::fs::rename(staging.path(), &destination) {
        Ok(()) => Ok(destination),
        Err(_) if destination.is_dir() && !destination.is_symlink() => Ok(destination),
        Err(error) => Err(error),
    }
}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::*;
    #[test]
    fn migration_copies_only_page_owned_data() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("settings.json"), b"{}").unwrap();
        std::fs::write(dir.path().join("passwords.sqlite3"), b"private").unwrap();
        std::fs::write(dir.path().join("cookies.sqlite3"), b"private").unwrap();
        let page = page_directory(dir.path()).unwrap();
        assert!(page.join("settings.json").is_file());
        assert!(!page.join("passwords.sqlite3").exists());
        assert!(!page.join("cookies.sqlite3").exists());
        assert_eq!(page_directory(dir.path()).unwrap(), page);
    }
}
