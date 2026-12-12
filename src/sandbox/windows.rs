use std::{
    ffi::{OsStr, OsString, c_void},
    io::{self, PipeReader, PipeWriter, Read, Write},
    mem::{size_of, size_of_val},
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::ExitStatusExt,
    },
    path::{Component, Path, PathBuf},
    process::ExitStatus,
    ptr::{null, null_mut},
};

use windows_sys::Win32::{
    Foundation::{
        DUPLICATE_SAME_ACCESS, DuplicateHandle, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, HANDLE,
        INVALID_HANDLE_VALUE, LocalFree, WAIT_OBJECT_0, WAIT_TIMEOUT,
    },
    Security::{
        Authorization::{
            ConvertSidToStringSidW, EXPLICIT_ACCESS_W, GRANT_ACCESS, GetSecurityInfo,
            SE_FILE_OBJECT, SetEntriesInAclW, SetSecurityInfo, TRUSTEE_IS_SID, TRUSTEE_W,
        },
        DACL_SECURITY_INFORMATION, FreeSid,
        Isolation::{
            CreateAppContainerProfile, DeriveAppContainerSidFromAppContainerName,
            GetAppContainerFolderPath,
        },
        NO_INHERITANCE, PSID, SECURITY_CAPABILITIES,
    },
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, CreateFileW, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_EXECUTE,
        FILE_GENERIC_READ, FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TRAVERSE,
        GetFileInformationByHandle, OPEN_EXISTING, READ_CONTROL, WRITE_DAC,
    },
    System::{
        Com::CoTaskMemFree, JobObjects::*, SystemInformation::GetSystemWindowsDirectoryW,
        Threading::*,
    },
};

mod helper_broker;
mod media_codec;
pub use media_codec::{WindowsCodec, WindowsCodecFrame, WindowsCodecMode};
mod page;
mod restriction;

pub(crate) use page::{
    PageProcess, initialize_page_worker, page_directory, set_page_worker_directory,
    start_page_worker,
};
pub use page::{check_installed_page_worker, run_probe as run_page_probe};

pub(super) fn capture_page_helper(
    arguments: &[OsString],
    input: &[u8],
    limit: usize,
) -> Option<io::Result<Vec<u8>>> {
    page::is_page_worker().then(|| helper_broker::capture(arguments, input, limit))
}

const PROFILE: &str = "Kaze.Browser.Worker";
const TIMEOUT_MS: u32 = 5_000;
const CSS_WORKER: &str = "hayate-css-worker.exe";

struct Profile(PSID);

impl Profile {
    fn open(name: &str) -> io::Result<Self> {
        let name = wide(name.as_ref());
        let mut sid = null_mut();
        // The caller owns the SID returned by either profile API.
        let mut status = unsafe {
            CreateAppContainerProfile(
                name.as_ptr(),
                name.as_ptr(),
                name.as_ptr(),
                null(),
                0,
                &mut sid,
            )
        };
        if status as u32 == 0x8007_0000 | ERROR_ALREADY_EXISTS {
            status = unsafe { DeriveAppContainerSidFromAppContainerName(name.as_ptr(), &mut sid) };
        }
        if status < 0 || sid.is_null() {
            return Err(io::Error::other(format!(
                "AppContainer profile error 0x{:08x}",
                status as u32
            )));
        }
        Ok(Self(sid))
    }

    fn derive(name: &str) -> io::Result<Self> {
        let name = wide(name.as_ref());
        let mut sid = null_mut();
        let status = unsafe { DeriveAppContainerSidFromAppContainerName(name.as_ptr(), &mut sid) };
        if status < 0 || sid.is_null() {
            return Err(io::Error::other(format!(
                "derive AppContainer SID: 0x{:08x}",
                status as u32
            )));
        }
        Ok(Self(sid))
    }

    fn local_app_data(&self) -> io::Result<PathBuf> {
        let mut sid = null_mut();
        check(unsafe { ConvertSidToStringSidW(self.0, &mut sid) })?;
        let _sid = LocalAllocation(sid.cast());
        let mut folder = null_mut();
        let status = unsafe { GetAppContainerFolderPath(sid, &mut folder) };
        if status < 0 || folder.is_null() {
            return Err(io::Error::other(format!(
                "GetAppContainerFolderPath: 0x{:08x}",
                status as u32
            )));
        }
        let value = unsafe {
            let mut len = 0;
            while *folder.add(len) != 0 {
                len += 1;
            }
            let value = OsString::from_wide(std::slice::from_raw_parts(folder, len));
            CoTaskMemFree(folder.cast());
            value
        };
        let mut path = PathBuf::from(value);
        if !path.is_absolute() {
            return Err(io::Error::other(
                "AppContainer local data path is not absolute",
            ));
        }
        if !path
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("AC"))
        {
            path.push("AC");
        }
        Ok(path)
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        unsafe { FreeSid(self.0) };
    }
}

struct LocalAllocation(*mut c_void);

impl Drop for LocalAllocation {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { LocalFree(self.0) };
        }
    }
}

fn win32_status(status: u32) -> io::Result<()> {
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(status as i32))
    }
}

fn grant_worker_access(path: &Path, profile: &Profile, permissions: u32) -> io::Result<()> {
    grant_access(path, profile, permissions, NO_INHERITANCE, false)
}

fn grant_access(
    path: &Path,
    profile: &Profile,
    permissions: u32,
    inheritance: u32,
    writable_directory: bool,
) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::WRITE_OWNER;

    let name = wide(path.as_os_str());
    let raw = unsafe {
        CreateFileW(
            name.as_ptr(),
            READ_CONTROL
                | WRITE_DAC
                | FILE_READ_ATTRIBUTES
                | if writable_directory { WRITE_OWNER } else { 0 },
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            null_mut(),
        )
    };
    if raw == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    let handle = own(raw)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    check(unsafe { GetFileInformationByHandle(handle.as_raw_handle(), &mut info) })?;
    if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::other("worker install path is a reparse point"));
    }
    let mut descriptor = LocalAllocation(null_mut());
    let mut old_acl = null_mut();
    win32_status(unsafe {
        GetSecurityInfo(
            handle.as_raw_handle(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            &mut old_acl,
            null_mut(),
            &mut descriptor.0,
        )
    })?;
    if old_acl.is_null() {
        return Err(io::Error::other(
            "worker install path has no discretionary ACL",
        ));
    }
    let access = EXPLICIT_ACCESS_W {
        grfAccessPermissions: permissions,
        grfAccessMode: GRANT_ACCESS,
        grfInheritance: inheritance,
        Trustee: TRUSTEE_W {
            TrusteeForm: TRUSTEE_IS_SID,
            ptstrName: profile.0.cast(),
            ..Default::default()
        },
    };
    let mut acl = null_mut();
    win32_status(unsafe { SetEntriesInAclW(1, &access, old_acl, &mut acl) })?;
    let _owned_acl = LocalAllocation(acl.cast());
    win32_status(unsafe {
        SetSecurityInfo(
            handle.as_raw_handle(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            acl,
            null(),
        )
    })?;
    if writable_directory {
        page::label_writable_directory(&handle)?;
    }
    Ok(())
}

/// Configure the installed runtime for the unprivileged processing worker.
pub fn prepare_installed_worker() -> io::Result<()> {
    let exe = std::env::current_exe()?;
    let bin = exe
        .parent()
        .filter(|path| path.file_name().is_some_and(|name| name == "bin"))
        .ok_or_else(|| io::Error::other("expected the installed Hayate bin directory"))?;
    let root = bin
        .parent()
        .ok_or_else(|| io::Error::other("expected the Hayate installation directory"))?;
    let profile = Profile::open(PROFILE)?;
    grant_runtime(bin, root, &exe, &profile)?;
    media_codec::prepare(bin, root)?;
    page::prepare_installed_worker(bin, root, &exe)?;
    let probe = crate::sandbox::capture(
        &["--tokenize-css".into(), "-".into()],
        b"html { color: red }",
        8192,
    )?;
    if probe.is_empty() {
        return Err(io::Error::other("installed CSS worker returned no tokens"));
    }
    page::check_installed_page_worker()
}

fn grant_runtime(bin: &Path, root: &Path, exe: &Path, profile: &Profile) -> io::Result<()> {
    let access = FILE_GENERIC_READ | FILE_GENERIC_EXECUTE;
    let grant = |path: &Path, rights| {
        grant_worker_access(path, profile, rights)
            .map_err(|error| io::Error::other(format!("Grant worker access to {path:?}: {error}")))
    };
    grant(root, FILE_TRAVERSE)?;
    grant(bin, access)?;
    grant(&bin.join(CSS_WORKER), access)?;
    grant(exe, access)?;
    let runtime = std::fs::read_to_string(bin.join("sandbox-runtime.txt"))?;
    for dll in runtime.lines() {
        let path = Path::new(dll);
        if dll.contains(':')
            || !matches!(
                path.components().collect::<Vec<_>>().as_slice(),
                [Component::Normal(_)]
            )
            || !path
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("dll"))
        {
            return Err(io::Error::other("invalid installed runtime library name"));
        }
        grant(&bin.join(path), access)?;
    }
    // The page worker reads the bundled fonts and the fontconfig files. The
    // AppContainer must be able to traverse the parents as well: without a
    // traverse ACE on `share`/`etc`, CreateFileW fails with
    // ERROR_PATH_NOT_FOUND even when the file itself is granted.
    for directory in ["share", "share/hayate", "etc"] {
        let path = root.join(directory);
        if path.is_dir() {
            grant(&path, FILE_TRAVERSE)?;
        }
    }
    for directory in ["share/hayate/fonts", "etc/fonts"] {
        let path = root.join(directory);
        if path.is_dir() {
            grant_tree(&path, profile, 2)?;
        }
    }
    Ok(())
}

/// Grants read access to a data tree, walking it so the AppContainer can open
/// the exact files it needs rather than relying on inherited ACEs.
fn grant_tree(path: &Path, profile: &Profile, depth: usize) -> io::Result<()> {
    grant_worker_access(path, profile, FILE_GENERIC_READ | FILE_TRAVERSE)
        .map_err(|error| io::Error::other(format!("Grant worker access to {path:?}: {error}")))?;
    if depth == 0 {
        return Ok(());
    }
    let Ok(entries) = std::fs::read_dir(path) else {
        return Ok(());
    };
    for entry in entries {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            grant_tree(&entry.path(), profile, depth - 1)?;
        } else if kind.is_file() {
            grant_worker_access(&entry.path(), profile, FILE_GENERIC_READ).map_err(|error| {
                io::Error::other(format!(
                    "Grant worker access to {:?}: {error}",
                    entry.path()
                ))
            })?;
        }
    }
    Ok(())
}

struct Attributes {
    storage: Vec<usize>,
}

impl Attributes {
    fn new(count: u32) -> io::Result<Self> {
        let mut bytes = 0;
        // The initial query calculates the required buffer size.
        unsafe { InitializeProcThreadAttributeList(null_mut(), count, 0, &mut bytes) };
        if bytes == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut storage = vec![0; bytes.div_ceil(size_of::<usize>())];
        check(unsafe {
            InitializeProcThreadAttributeList(storage.as_mut_ptr().cast(), count, 0, &mut bytes)
        })?;
        Ok(Self { storage })
    }

    fn list(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.storage.as_mut_ptr().cast()
    }

    fn set<T>(&mut self, attribute: u32, value: &T) -> io::Result<()> {
        self.set_slice(attribute, std::slice::from_ref(value))
    }

    fn set_slice<T>(&mut self, attribute: u32, values: &[T]) -> io::Result<()> {
        // The values must stay alive until CreateProcessW returns.
        check(unsafe {
            UpdateProcThreadAttribute(
                self.list(),
                0,
                attribute as usize,
                values.as_ptr().cast(),
                size_of_val(values),
                null_mut(),
                null(),
            )
        })
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        unsafe { DeleteProcThreadAttributeList(self.list()) };
    }
}

fn check(result: i32) -> io::Result<()> {
    if result != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn own(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() {
        Err(io::Error::last_os_error())
    } else {
        // All callers transfer ownership of a returned process, job, token or duplicate handle.
        Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
    }
}

fn inheritable(handle: &impl AsRawHandle) -> io::Result<OwnedHandle> {
    let process = unsafe { GetCurrentProcess() };
    let mut duplicate = null_mut();
    check(unsafe {
        DuplicateHandle(
            process,
            handle.as_raw_handle(),
            process,
            &mut duplicate,
            0,
            1,
            DUPLICATE_SAME_ACCESS,
        )
    })?;
    own(duplicate)
}

fn wide(value: &OsStr) -> Vec<u16> {
    value.encode_wide().chain([0]).collect()
}

fn worker_environment(profile: &Profile, page: bool) -> io::Result<(Vec<u16>, tempfile::TempDir)> {
    let local = profile.local_app_data()?;
    let temp = local.join("Temp");
    std::fs::create_dir_all(&temp)?;
    // Use only the AppContainer's existing writable area. The desktop owns
    // this directory so abrupt worker termination also removes downloaded
    // fonts and other temporary page data, including private windows.
    let temporary = tempfile::Builder::new()
        .prefix("hayate-worker-")
        .tempdir_in(&temp)?;
    let mut windows = vec![0u16; 260];
    let mut len = unsafe { GetSystemWindowsDirectoryW(windows.as_mut_ptr(), windows.len() as u32) };
    if len as usize >= windows.len() {
        windows.resize(len as usize + 1, 0);
        len = unsafe { GetSystemWindowsDirectoryW(windows.as_mut_ptr(), windows.len() as u32) };
    }
    if len == 0 || len as usize >= windows.len() {
        return Err(io::Error::other(format!(
            "GetSystemWindowsDirectoryW: {}",
            io::Error::last_os_error()
        )));
    }
    let environment = environment_block(
        local.as_os_str(),
        &windows[..len as usize],
        temporary.path().as_os_str(),
        page && crate::diagnostics::enabled(),
        page && crate::diagnostics::full_urls_enabled(),
        crate::desktop::is_private(),
    );
    Ok((environment, temporary))
}

fn environment_block(
    local: &OsStr,
    windows: &[u16],
    temp: &OsStr,
    diagnostics: bool,
    full_urls: bool,
    private: bool,
) -> Vec<u16> {
    let local = local.encode_wide().collect::<Vec<_>>();
    let temp = temp.encode_wide().collect::<Vec<_>>();
    let mut block = Vec::new();
    // CreateProcessW expects a sorted UTF-16 environment with a double NUL terminator.
    // Only collection flags reach a page worker. The parent-owned log path and
    // unrelated host environment are never included in the capability sandbox.
    for (entry, include) in [
        ("KAZE_LOG=unsupported", diagnostics && !private),
        ("KAZE_LOG_URLS=full", diagnostics && full_urls && !private),
        ("KAZE_PRIVATE=1", private),
    ] {
        if include {
            block.extend(entry.encode_utf16());
            block.push(0);
        }
    }
    for (key, value) in [
        ("KAZE_WORKER_TEMP=", temp.as_slice()),
        ("LOCALAPPDATA=", local.as_slice()),
        ("SystemRoot=", windows),
        ("TEMP=", temp.as_slice()),
        ("TMP=", temp.as_slice()),
        ("WINDIR=", windows),
    ] {
        block.extend(key.encode_utf16());
        block.extend_from_slice(value);
        block.push(0);
    }
    block.push(0);
    block
}

fn quote(argument: &OsStr, command: &mut Vec<u16>) {
    command.push(b'"' as u16);
    let mut escapes = 0;
    for unit in argument.encode_wide() {
        if unit == b'\\' as u16 {
            escapes += 1;
            continue;
        }
        if unit == b'"' as u16 {
            command.extend(std::iter::repeat_n(b'\\' as u16, escapes + 1));
        }
        command.extend(std::iter::repeat_n(b'\\' as u16, escapes));
        escapes = 0;
        command.push(unit);
    }
    command.extend(std::iter::repeat_n(b'\\' as u16, escapes * 2));
    command.push(b'"' as u16);
}

fn job() -> io::Result<OwnedHandle> {
    let job = own(unsafe { CreateJobObjectW(null(), null()) })?;
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
        | JOB_OBJECT_LIMIT_PROCESS_TIME
        | JOB_OBJECT_LIMIT_PROCESS_MEMORY;
    limits.BasicLimitInformation.ActiveProcessLimit = 1;
    limits.BasicLimitInformation.PerProcessUserTimeLimit = 30_000_000;
    limits.ProcessMemoryLimit = 512 * 1024 * 1024;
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

struct WorkerProcess {
    process: OwnedHandle,
    _job: OwnedHandle,
    pid: u32,
    _temporary: tempfile::TempDir,
}

impl Drop for WorkerProcess {
    fn drop(&mut self) {
        // Release the child's file handles before TempDir removes its files.
        // Killing an already-exited job is harmless and keeps error paths safe.
        unsafe {
            TerminateJobObject(self._job.as_raw_handle(), 1);
            WaitForSingleObject(self.process.as_raw_handle(), TIMEOUT_MS);
        }
    }
}

impl WorkerProcess {
    fn wait(&self, timeout: u32) -> io::Result<ExitStatus> {
        match unsafe { WaitForSingleObject(self.process.as_raw_handle(), timeout) } {
            WAIT_OBJECT_0 => {
                let mut code = 0;
                check(unsafe { GetExitCodeProcess(self.process.as_raw_handle(), &mut code) })?;
                Ok(ExitStatus::from_raw(code))
            }
            WAIT_TIMEOUT => Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "worker exceeded its wall-clock limit",
            )),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

struct Spawned {
    child: WorkerProcess,
    stdin: PipeWriter,
    stdout: PipeReader,
    stderr: PipeReader,
}

fn spawn(
    executable: &Path,
    arguments: &[OsString],
    profile: &Profile,
    capabilities: &mut [windows_sys::Win32::Security::SID_AND_ATTRIBUTES],
    job: OwnedHandle,
    inherited: &[HANDLE],
) -> io::Result<Spawned> {
    let application = wide(executable.as_os_str());
    let directory = executable.parent().map(|path| wide(path.as_os_str()));
    let mut command = Vec::new();
    quote(executable.as_os_str(), &mut command);
    for argument in arguments {
        command.push(b' ' as u16);
        quote(argument, &mut command);
    }
    command.push(0);
    let (reader, stdin) = io::pipe()?;
    let (stdout, out_writer) = io::pipe()?;
    let (stderr, err_writer) = io::pipe()?;
    let child_stdin = inheritable(&reader)?;
    let child_stdout = inheritable(&out_writer)?;
    let child_stderr = inheritable(&err_writer)?;
    drop((reader, out_writer, err_writer));

    let mut handles = vec![
        child_stdin.as_raw_handle(),
        child_stdout.as_raw_handle(),
        child_stderr.as_raw_handle(),
    ];
    handles.extend_from_slice(inherited);
    let security = SECURITY_CAPABILITIES {
        AppContainerSid: profile.0,
        Capabilities: if capabilities.is_empty() {
            null_mut()
        } else {
            capabilities.as_mut_ptr()
        },
        CapabilityCount: capabilities.len() as u32,
        ..Default::default()
    };
    let mut attributes = Attributes::new(2)?;
    attributes.set(PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, &security)?;
    attributes.set_slice(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &handles)?;
    let mut startup = STARTUPINFOEXW::default();
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdInput = handles[0];
    startup.StartupInfo.hStdOutput = handles[1];
    startup.StartupInfo.hStdError = handles[2];
    startup.lpAttributeList = attributes.list();
    let mut child = PROCESS_INFORMATION::default();
    let (environment, temporary) = worker_environment(profile, !capabilities.is_empty())?;
    check(unsafe {
        CreateProcessW(
            application.as_ptr(),
            command.as_mut_ptr(),
            null(),
            null(),
            1,
            EXTENDED_STARTUPINFO_PRESENT
                | CREATE_UNICODE_ENVIRONMENT
                | CREATE_NO_WINDOW
                | CREATE_SUSPENDED,
            environment.as_ptr().cast(),
            directory.as_ref().map_or(null(), |path| path.as_ptr()),
            &startup.StartupInfo,
            &mut child,
        )
    })
    .map_err(|error| io::Error::other(format!("CreateProcessW (AppContainer): {error}")))?;
    let process = own(child.hProcess)?;
    let thread = own(child.hThread)?;
    let start = (|| {
        check(unsafe { AssignProcessToJobObject(job.as_raw_handle(), process.as_raw_handle()) })
            .map_err(|error| io::Error::other(format!("AssignProcessToJobObject: {error}")))?;
        restriction::require_profile(process.as_raw_handle(), job.as_raw_handle(), profile.0)?;
        if unsafe { ResumeThread(thread.as_raw_handle()) } == u32::MAX {
            return Err(io::Error::other(format!(
                "ResumeThread: {}",
                io::Error::last_os_error()
            )));
        }
        Ok(())
    })();
    if let Err(error) = start {
        unsafe { TerminateProcess(process.as_raw_handle(), 1) };
        return Err(error);
    }
    Ok(Spawned {
        child: WorkerProcess {
            process,
            _job: job,
            pid: child.dwProcessId,
            _temporary: temporary,
        },
        stdin,
        stdout,
        stderr,
    })
}

pub(super) fn launch(
    arguments: &[OsString],
    input: &[u8],
    output: Option<&mut (dyn Write + Send)>,
) -> io::Result<ExitStatus> {
    let browser = std::env::current_exe()?;
    let helper = browser.with_file_name(CSS_WORKER);
    let dedicated = arguments == ["--tokenize-css", "-"] && helper.is_file();
    let (executable, arguments) = if dedicated {
        (helper, Vec::new())
    } else {
        (
            browser,
            std::iter::once("--sandbox-worker".into())
                .chain(arguments.iter().cloned())
                .collect(),
        )
    };
    if page::is_page_worker() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "page decoders require the broker",
        ));
    }
    // Only create the decoder profile on the first successful launch setup.
    // Each request still gets its own isolated process and owned SID.
    static READY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let profile = if READY.load(std::sync::atomic::Ordering::Acquire) {
        Profile::derive(PROFILE)?
    } else {
        let profile = Profile::open(PROFILE)?;
        READY.store(true, std::sync::atomic::Ordering::Release);
        profile
    };
    let Spawned {
        child,
        mut stdin,
        mut stdout,
        stderr,
    } = spawn(&executable, &arguments, &profile, &mut [], job()?, &[])?;

    std::thread::scope(|scope| {
        let input_writer = scope.spawn(move || stdin.write_all(input));
        let output_reader = scope.spawn(move || match output {
            Some(output) => io::copy(&mut stdout, output),
            None => io::copy(&mut stdout, &mut io::stdout()),
        });
        let error_reader = scope.spawn(move || {
            let mut message = Vec::new();
            stderr.take(4096).read_to_end(&mut message)?;
            Ok::<_, io::Error>(message)
        });
        let status = child.wait(TIMEOUT_MS);
        drop(child);
        let written = input_writer
            .join()
            .expect("input pipe writer did not panic");
        let output = output_reader
            .join()
            .expect("output pipe reader did not panic");
        let message = error_reader
            .join()
            .expect("error pipe reader did not panic");
        let status = status?;
        if status.success() {
            written?;
            output?;
            message?;
        } else {
            let diagnostics = message.unwrap_or_default();
            if !diagnostics.is_empty() {
                return Err(io::Error::other(format!(
                    "worker returned {status}: {}",
                    String::from_utf8_lossy(&diagnostics).trim()
                )));
            }
        }
        Ok(status)
    })
}

pub(super) fn restrict() -> io::Result<()> {
    restriction::restrict()
}
