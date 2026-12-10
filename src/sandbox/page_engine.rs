//! Filesystem and address-space restrictions for the networked Linux page worker.

use std::{
    io,
    os::unix::fs::FileTypeExt,
    path::{Path, PathBuf},
};

use landlock::{
    ABI, Access, AccessFs, CompatLevel, Compatible, Ruleset, RulesetAttr, RulesetCreatedAttr,
    RulesetStatus, path_beneath_rules,
};

pub(crate) fn restrict(profile: Option<&Path>, temporary: Option<&Path>) -> io::Result<()> {
    // Apply device ioctl restrictions where supported. Older kernels enforce
    // the subset they support, including the existing filesystem rules.
    let abi = ABI::V5;
    let executable = std::env::current_exe()?;
    let binary_dir = executable
        .parent()
        .ok_or_else(|| io::Error::other("missing engine binary directory"))?;
    let mut runtime = vec![
        executable.clone(),
        binary_dir.join("hayate-css-worker"),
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
        "/usr/share/vulkan/icd.d",
        "/usr/local/share/vulkan/icd.d",
        "/etc/vulkan/icd.d",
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
        binary_dir.join("../share/hayate/fonts"),
        binary_dir.join("../../packaging/fonts"),
    ]);

    // Vulkan only needs unprivileged DRM render nodes. Display/KMS device
    // nodes (cardN) stay outside the page worker's device access.
    let render_nodes = std::fs::read_dir("/dev/dri")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            entry.file_type().is_ok_and(|kind| kind.is_char_device())
                && entry
                    .file_name()
                    .to_str()
                    .and_then(|name| name.strip_prefix("renderD"))
                    .is_some_and(|suffix| {
                        !suffix.is_empty() && suffix.bytes().all(|byte| byte.is_ascii_digit())
                    })
        })
        .map(|entry| entry.path())
        .collect::<Vec<_>>();
    let writable = AccessFs::from_all(abi) & !(AccessFs::Execute | AccessFs::IoctlDev);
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
            .add_rules(path_beneath_rules(["/dev/dri"], AccessFs::ReadDir))?
            .add_rules(path_beneath_rules(
                render_nodes,
                AccessFs::ReadFile | AccessFs::WriteFile | AccessFs::IoctlDev,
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
