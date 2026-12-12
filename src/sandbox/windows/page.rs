//! The Windows page engine's token, job, and writable profile.

use std::{
    fs,
    io::{self, PipeReader, PipeWriter, Read},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

use windows_sys::Win32::{
    Security::{
        Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW, CONTAINER_INHERIT_ACE,
        CreateWellKnownSid, GetSecurityDescriptorSacl, LABEL_SECURITY_INFORMATION,
        OBJECT_INHERIT_ACE, SECURITY_MAX_SID_SIZE, SID_AND_ATTRIBUTES,
        WinCapabilityInternetClientSid, WinCapabilityPrivateNetworkClientServerSid,
    },
    Storage::FileSystem::{FILE_DELETE_CHILD, FILE_GENERIC_WRITE},
    System::{
        SystemServices::SE_GROUP_ENABLED,
        Threading::{
            INFINITE, OpenProcess, PROCESS_CREATE_THREAD, PROCESS_DUP_HANDLE, PROCESS_VM_READ,
            PROCESS_VM_WRITE,
        },
    },
};

use super::*;

const PAGE_PROFILE: &str = "Kaze.Browser.PageEngine";
const PAGE_DIRECTORY: &str = "page-data";
const PAGE_LIMIT: usize = 3 * 1024 * 1024 * 1024;
static PAGE_WORKER: AtomicBool = AtomicBool::new(false);
static WORKER_DIRECTORY: OnceLock<PathBuf> = OnceLock::new();

pub(crate) fn initialize_page_worker(arguments: &[OsString]) -> io::Result<&[OsString]> {
    restriction::restrict()?;
    let profile = Profile::derive(PAGE_PROFILE)?;
    restriction::require_profile(unsafe { GetCurrentProcess() }, null_mut(), profile.0)?;
    // AppContainer can rewrite TEMP/GetTempPath under its own LocalAppData.
    // Keep Rust temporary files inside the exact directory the parent created
    // and will remove, without changing its ACL or granting any new capability.
    let temporary = std::env::var_os("KAZE_WORKER_TEMP")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| io::Error::other("missing parent-provided worker temp path"))?;
    if !existing_directory(&temporary)? {
        return Err(io::Error::other(
            "parent-provided worker temp directory is missing",
        ));
    }
    tempfile::env::override_temp_dir(&temporary)
        .map_err(|_| io::Error::other("worker temp path is already initialized"))?;
    helper_broker::connect(arguments)
}

pub(crate) fn set_page_worker_directory(directory: Option<&Path>) -> io::Result<()> {
    if let Some(directory) = directory {
        if !directory.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "relative page data path",
            ));
        }
        WORKER_DIRECTORY
            .set(directory.to_path_buf())
            .map_err(|_| io::Error::other("page data path is already initialized"))?;
    }
    PAGE_WORKER.store(true, Ordering::Release);
    Ok(())
}

pub(super) fn is_page_worker() -> bool {
    PAGE_WORKER.load(Ordering::Acquire)
}

pub(crate) fn page_directory(root: &Path) -> io::Result<Option<PathBuf>> {
    if is_page_worker() {
        return Ok(WORKER_DIRECTORY.get().cloned());
    }
    let destination = root.join(PAGE_DIRECTORY);
    if existing_directory(&destination)? {
        return Ok(Some(destination));
    }
    fs::create_dir_all(root)?;
    let profile = Profile::open(PAGE_PROFILE)?;
    let staging = tempfile::Builder::new()
        .prefix(".page-data-")
        .tempdir_in(root)?;
    make_writable(staging.path(), &profile)?;
    populate_directory(root, staging.path())?;
    match fs::rename(staging.path(), &destination) {
        Ok(()) => Ok(Some(destination)),
        // A concurrent launch may have finished migrating the same profile.
        Err(_) if existing_directory(&destination)? => Ok(Some(destination)),
        Err(error) => Err(error),
    }
}

fn existing_directory(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(info) if info.is_dir() && info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 => {
            Ok(true)
        }
        Ok(_) => Err(io::Error::other(
            "page data path must be a regular directory",
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn populate_directory(root: &Path, staging: &Path) -> io::Result<()> {
    for name in ["webstorage", "extensions"] {
        fs::create_dir(staging.join(name))?;
    }
    let settings = root.join("settings.json");
    if settings.try_exists()? {
        fs::write(staging.join("settings.json"), fs::read(settings)?)?;
    }
    // SQLite creates consistent snapshots, including committed WAL contents.
    for name in [
        "webstorage/local.sqlite3",
        "extensions/registry.sqlite3",
        "apps.sqlite3",
    ] {
        let source = root.join(name);
        if !source.try_exists()? {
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
        let target = staging.join(name);
        let target = target
            .to_str()
            .ok_or_else(|| io::Error::other("invalid Unicode in page data path"))?;
        database
            .execute("VACUUM INTO ?1", [target])
            .map_err(io::Error::other)?;
    }
    Ok(())
}

fn make_writable(path: &Path, profile: &Profile) -> io::Result<()> {
    grant_access(
        path,
        profile,
        FILE_GENERIC_READ | FILE_GENERIC_WRITE | FILE_TRAVERSE | FILE_DELETE_CHILD,
        OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE,
        true,
    )
}

pub(super) fn label_writable_directory(directory: &OwnedHandle) -> io::Result<()> {
    let label = wide(OsStr::new("S:(ML;OICI;NW;;;LW)"));
    let mut descriptor = LocalAllocation(null_mut());
    let mut present = 0;
    let mut defaulted = 0;
    let mut sacl = null_mut();
    check(unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            label.as_ptr(),
            1,
            &mut descriptor.0,
            null_mut(),
        )
    })?;
    check(unsafe {
        GetSecurityDescriptorSacl(descriptor.0, &mut present, &mut sacl, &mut defaulted)
    })?;
    win32_status(unsafe {
        SetSecurityInfo(
            directory.as_raw_handle(),
            SE_FILE_OBJECT,
            LABEL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            null_mut(),
            sacl,
        )
    })
}

pub(super) fn prepare_installed_worker(bin: &Path, root: &Path, exe: &Path) -> io::Result<()> {
    let profile = Profile::open(PAGE_PROFILE)?;
    grant_runtime(bin, root, exe, &profile)?;
    let fonts = root.join("share").join("hayate").join("fonts");
    for directory in [root.join("share"), root.join("share").join("hayate")] {
        grant_worker_access(&directory, &profile, FILE_TRAVERSE)?;
    }
    grant_worker_access(&fonts, &profile, FILE_GENERIC_READ | FILE_TRAVERSE)?;
    for name in [
        "fonts.conf",
        "NotoSansJP-Regular.otf",
        "BIZUDPGothic-Regular.ttf",
        "LINESeedJP-Regular.ttf",
        "NotoSansCJK-Chinese-Regular.ttc",
    ] {
        grant_worker_access(&fonts.join(name), &profile, FILE_GENERIC_READ)?;
    }
    Ok(())
}

fn page_job() -> io::Result<OwnedHandle> {
    let job = own(unsafe { CreateJobObjectW(null(), null()) })?;
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_JOB_MEMORY
        | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
        | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // The desktop launches decoders separately. Page workers may not create children.
    limits.BasicLimitInformation.ActiveProcessLimit = 1;
    limits.JobMemoryLimit = PAGE_LIMIT;
    check(unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            size_of_val(&limits) as u32,
        )
    })?;
    Ok(job)
}

fn spawn_page(executable: &Path, arguments: &[OsString], profile: &Profile) -> io::Result<Spawned> {
    // DWORD-aligned SID buffers with the documented maximum SID capacity.
    let mut storage = [[0u32; (SECURITY_MAX_SID_SIZE as usize).div_ceil(size_of::<u32>())]; 2];
    let mut capabilities = [SID_AND_ATTRIBUTES::default(); 2];
    for ((kind, sid), capability) in [
        WinCapabilityInternetClientSid,
        WinCapabilityPrivateNetworkClientServerSid,
    ]
    .into_iter()
    .zip(&mut storage)
    .zip(&mut capabilities)
    {
        let mut size = size_of_val(sid) as u32;
        check(unsafe { CreateWellKnownSid(kind, null_mut(), sid.as_mut_ptr().cast(), &mut size) })?;
        *capability = SID_AND_ATTRIBUTES {
            Sid: sid.as_mut_ptr().cast(),
            Attributes: SE_GROUP_ENABLED as u32,
        };
    }
    let (requests, writer) = io::pipe()?;
    let (reader, replies) = io::pipe()?;
    let writer = inheritable(&writer)?;
    let reader = inheritable(&reader)?;
    let inherited = [writer.as_raw_handle(), reader.as_raw_handle()];
    let mut arguments = arguments.to_vec();
    arguments.extend(inherited.map(|handle| OsString::from((handle as usize).to_string())));
    let worker = spawn(
        executable,
        &arguments,
        profile,
        &mut capabilities,
        page_job()?,
        &inherited,
    )?;
    drop((writer, reader));
    std::thread::Builder::new()
        .name("hayate-decoder-broker".into())
        .spawn(move || {
            let _ = helper_broker::serve(requests, replies);
        })?;
    Ok(worker)
}

pub(crate) struct PageProcess(WorkerProcess);

impl PageProcess {
    pub(crate) fn id(&self) -> u32 {
        self.0.pid
    }

    pub(crate) fn kill(&self) -> io::Result<()> {
        check(unsafe { TerminateJobObject(self.0._job.as_raw_handle(), 1) })
    }

    pub(crate) fn wait(&self) -> io::Result<ExitStatus> {
        self.wait_timeout(INFINITE)
    }

    pub(crate) fn wait_timeout(&self, milliseconds: u32) -> io::Result<ExitStatus> {
        self.0.wait(milliseconds)
    }
}

pub(crate) fn start_page_worker(
    executable: &Path,
    directory: Option<&Path>,
) -> io::Result<(PageProcess, PipeReader, PipeWriter)> {
    let profile = Profile::open(PAGE_PROFILE)?;
    let mut arguments = vec!["--engine-worker".into()];
    arguments.extend(directory.map(|directory| directory.as_os_str().to_os_string()));
    let Spawned {
        child,
        stdout,
        stdin,
        mut stderr,
    } = spawn_page(executable, &arguments, &profile)?;
    std::thread::Builder::new()
        .name("hayate-engine-errors".into())
        .spawn(move || {
            let _ = io::copy(&mut stderr, &mut io::stderr());
        })?;
    Ok((PageProcess(child), stdout, stdin))
}

/// Test the installed worker against real NTFS permissions and process access.
pub fn check_installed_page_worker() -> io::Result<()> {
    let executable = std::env::current_exe()?;
    let profile = Profile::open(PAGE_PROFILE)?;
    let root = tempfile::tempdir()?;
    let writable = root.path().join("page");
    fs::create_dir(&writable)?;
    make_writable(&writable, &profile)?;
    fs::create_dir(writable.join("nested"))?;
    fs::write(writable.join("nested/existing.txt"), b"before")?;
    let protected = root.path().join("parent-only.txt");
    fs::write(&protected, b"parent")?;
    let args = [
        "--page-sandbox-probe".into(),
        writable.as_os_str().to_os_string(),
        protected.as_os_str().to_os_string(),
        std::process::id().to_string().into(),
    ];
    let Spawned {
        child,
        stdin,
        stdout,
        stderr,
    } = spawn_page(&executable, &args, &profile)?;
    drop((stdin, stdout));
    let temporary = child._temporary.path().to_path_buf();
    let status = child.wait(TIMEOUT_MS);
    let wrote_temporary = fs::read(temporary.join("page-temp-probe.txt"))
        .ok()
        .as_deref()
        == Some(b"temporary");
    drop(child);
    let mut diagnostics = String::new();
    stderr.take(4096).read_to_string(&mut diagnostics)?;
    if !status?.success() {
        return Err(io::Error::other(format!(
            "page worker isolation probe: {}",
            diagnostics.trim()
        )));
    }
    if fs::read(&protected)? != b"parent"
        || fs::read(writable.join("created.txt"))? != b"worker"
        || fs::read(writable.join("nested/existing.txt"))? != b"updated"
        || !wrote_temporary
        || temporary.exists()
    {
        return Err(io::Error::other(
            "page worker isolation probe returned unexpected data",
        ));
    }
    crate::desktop::check_installed_page_protocol()
}

pub fn run_probe(arguments: &[OsString]) -> io::Result<()> {
    let arguments = initialize_page_worker(arguments)
        .map_err(|error| io::Error::other(format!("initialize page probe: {error}")))?;
    let [directory, protected, parent] = arguments else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid isolation probe arguments",
        ));
    };
    let directory = Path::new(directory);
    set_page_worker_directory(Some(directory))?;
    let protected = Path::new(protected);
    for result in [
        fs::read(protected).map(drop),
        fs::OpenOptions::new().write(true).open(protected).map(drop),
    ] {
        if !matches!(result, Err(error) if error.kind() == io::ErrorKind::PermissionDenied) {
            return Err(io::Error::other(
                "page worker could access the parent-only file",
            ));
        }
    }
    let parent: u32 = parent
        .to_str()
        .and_then(|value| value.parse().ok())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid parent PID"))?;
    for access in [
        PROCESS_VM_READ,
        PROCESS_VM_WRITE,
        PROCESS_DUP_HANDLE,
        PROCESS_CREATE_THREAD,
    ] {
        let handle = unsafe { OpenProcess(access, 0, parent) };
        if !handle.is_null() {
            drop(own(handle)?);
            return Err(io::Error::other(
                "page worker acquired sensitive access to the browser process",
            ));
        }
        if io::Error::last_os_error().kind() != io::ErrorKind::PermissionDenied {
            return Err(io::Error::last_os_error());
        }
    }
    let executable = std::env::current_exe()?;
    let fonts = executable
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| io::Error::other("missing installation directory"))?
        .join("share/hayate/fonts/fonts.conf");
    fs::File::open(&fonts).map_err(|error| io::Error::other(format!("read {fonts:?}: {error}")))?;
    if !matches!(fs::OpenOptions::new().append(true).open(fonts), Err(error) if error.kind() == io::ErrorKind::PermissionDenied)
    {
        return Err(io::Error::other("page worker runtime is not read-only"));
    }
    let created = directory.join("created.txt");
    fs::write(&created, b"worker")
        .map_err(|error| io::Error::other(format!("write probe file {created:?}: {error}")))?;
    let temp = tempfile::env::temp_dir().join("page-temp-probe.txt");
    fs::write(&temp, b"temporary").map_err(|error| {
        io::Error::other(format!("write temporary probe file {temp:?}: {error}"))
    })?;
    let nested = directory.join("nested/existing.txt");
    if fs::read(&nested)
        .map_err(|error| io::Error::other(format!("read probe file {nested:?}: {error}")))?
        != b"before"
    {
        return Err(io::Error::other(
            "page worker could not read existing shared data",
        ));
    }
    fs::write(&nested, b"updated")
        .map_err(|error| io::Error::other(format!("update probe file {nested:?}: {error}")))?;
    let sheet = crate::sandbox::capture(
        &["--tokenize-css".into(), "-".into()],
        b"p { color: red }",
        8192,
    )
    .map_err(|error| io::Error::other(format!("run nested CSS probe: {error}")))?;
    if sheet.is_empty() {
        return Err(io::Error::other("nested CSS worker returned no tokens"));
    }
    Ok(())
}
