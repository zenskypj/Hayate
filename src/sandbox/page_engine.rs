//! Filesystem and address-space restrictions for the networked Linux page worker.

use std::{
    io,
    path::{Path, PathBuf},
};

use landlock::{
    ABI, Access, AccessFs, CompatLevel, Compatible, Ruleset, RulesetAttr, RulesetCreatedAttr,
    RulesetStatus, path_beneath_rules,
};

pub(crate) fn restrict(profile: Option<&Path>, temporary: Option<&Path>) -> io::Result<()> {
    // Request every restriction through ABI 3 (including truncation), but let
    // older kernels enforce the subset they support: ABI 3 needs Linux 6.2+,
    // while Debian 12 (6.1) and Ubuntu 22.04 (5.15) still have Landlock.
    let abi = ABI::V3;
    let executable = std::env::current_exe()?;
    let binary_dir = executable
        .parent()
        .ok_or_else(|| io::Error::other("missing engine binary directory"))?;
    let mut runtime = vec![
        executable.clone(),
        binary_dir.join("kaze-css-worker"),
        PathBuf::from("/usr/lib"),
        PathBuf::from("/usr/lib64"),
        PathBuf::from("/usr/local/lib"),
        PathBuf::from("/lib"),
        PathBuf::from("/lib64"),
    ];
    if let Some(paths) = std::env::var_os("LD_LIBRARY_PATH") {
        runtime.extend(
            std::env::split_paths(&paths)
                .filter(|path| path.is_absolute() && path != Path::new("/")),
        );
    }
    let mut read_only: Vec<PathBuf> = [
        "/etc/ld.so.cache",
        "/etc/ld.so.preload",
        "/etc/resolv.conf",
        "/etc/hosts",
        "/etc/nsswitch.conf",
        "/etc/gai.conf",
        "/etc/localtime",
        "/etc/fonts",
        "/etc/ssl/certs",
        "/usr/share/fonts",
        "/usr/local/share/fonts",
        "/usr/share/fontconfig",
        "/usr/share/zoneinfo",
        "/var/cache/fontconfig",
    ]
    .into_iter()
    .map(PathBuf::from)
    .collect();
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        read_only.extend([
            home.join(".fonts"),
            home.join(".local/share/fonts"),
            home.join(".config/fontconfig"),
        ]);
    }
    for variable in ["XDG_DATA_HOME", "XDG_DATA_DIRS"] {
        if let Some(paths) = std::env::var_os(variable) {
            read_only.extend(
                std::env::split_paths(&paths)
                    .filter(|path| path.is_absolute())
                    .map(|path| path.join("fonts")),
            );
        }
    }
    read_only.extend([
        binary_dir.join("fonts"),
        binary_dir.join("../share/kaze/fonts"),
        binary_dir.join("../../packaging/fonts"),
    ]);

    let writable = AccessFs::from_all(abi) & !landlock::AccessFs::Execute;
    let status = (|| -> Result<_, landlock::RulesetError> {
        Ruleset::default()
            .set_compatibility(CompatLevel::BestEffort)
            .handle_access(AccessFs::from_all(abi))?
            .create()?
            .add_rules(path_beneath_rules(runtime, AccessFs::from_read(abi)))?
            .add_rules(path_beneath_rules(
                read_only,
                AccessFs::ReadFile | AccessFs::ReadDir,
            ))?
            .add_rules(path_beneath_rules(
                [profile, temporary].into_iter().flatten(),
                writable,
            ))?
            .add_rules(path_beneath_rules(
                ["/dev/null"],
                AccessFs::ReadFile | AccessFs::WriteFile,
            ))?
            .restrict_self()
    })()
    .map_err(io::Error::other)?;
    if !matches!(
        status.ruleset,
        RulesetStatus::FullyEnforced | RulesetStatus::PartiallyEnforced
    ) || !status.no_new_privs
    {
        return Err(io::Error::other(
            "page engine needs Landlock (Linux 5.13+ with landlock enabled); filesystem sandbox was not enforced",
        ));
    }

    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // Keep stricter limits inherited from the launcher.
    if unsafe { libc::getrlimit(libc::RLIMIT_AS, &mut limit) } != 0 {
        return Err(io::Error::last_os_error());
    }
    limit.rlim_max = limit.rlim_max.min(3 * 1024 * 1024 * 1024);
    limit.rlim_cur = limit.rlim_cur.min(limit.rlim_max);
    if unsafe { libc::setrlimit(libc::RLIMIT_AS, &limit) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_engine_cannot_read_or_modify_files_outside_allowed_directories() {
        const TEST_NAME: &str = "sandbox::page_engine::tests::page_engine_cannot_read_or_modify_files_outside_allowed_directories";
        const FIXTURE: &str = "KAZE_SANDBOX_TEST_FIXTURE";
        if let Some(path) = std::env::var_os(FIXTURE) {
            let path = PathBuf::from(path);
            let allowed = path.join("allowed");
            let outside = path.join("outside.txt");
            restrict(Some(&allowed), None).unwrap();
            assert_eq!(
                std::fs::read(allowed.join("input.txt")).unwrap(),
                b"allowed"
            );
            std::fs::write(allowed.join("output.txt"), b"allowed").unwrap();
            assert_eq!(
                std::fs::read(&outside).unwrap_err().kind(),
                io::ErrorKind::PermissionDenied
            );
            assert_eq!(
                std::fs::write(&outside, b"outside").unwrap_err().kind(),
                io::ErrorKind::PermissionDenied
            );
            return;
        }
        let fixture = tempfile::tempdir().unwrap();
        std::fs::create_dir(fixture.path().join("allowed")).unwrap();
        std::fs::write(fixture.path().join("allowed/input.txt"), b"allowed").unwrap();
        std::fs::write(fixture.path().join("outside.txt"), b"outside").unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", TEST_NAME])
            .env(FIXTURE, fixture.path())
            .status()
            .unwrap();
        assert!(status.success());
    }
}
