use std::{
    io,
    mem::size_of,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::null_mut,
};

use windows_sys::Win32::{
    Foundation::HANDLE,
    Security::{
        EqualSid, GetTokenInformation, PSID, SECURITY_MAX_SID_SIZE, TOKEN_APPCONTAINER_INFORMATION,
        TOKEN_QUERY, TokenAppContainerSid, TokenIsAppContainer,
    },
    System::{
        JobObjects::IsProcessInJob,
        Threading::{GetCurrentProcess, OpenProcessToken},
    },
};

pub(super) fn restrict() -> io::Result<()> {
    verify(unsafe { GetCurrentProcess() }, null_mut(), None)
}

#[allow(dead_code)] // The standalone CSS executable only needs restrict().
pub(super) fn require_profile(process: HANDLE, job: HANDLE, sid: PSID) -> io::Result<()> {
    verify(process, job, Some(sid))
}

fn verify(process: HANDLE, job: HANDLE, expected_sid: Option<PSID>) -> io::Result<()> {
    let mut raw_token = null_mut();
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut raw_token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let token = unsafe { OwnedHandle::from_raw_handle(raw_token) };
    let mut app_container = 0u32;
    let mut size = 0;
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenIsAppContainer,
            (&mut app_container as *mut u32).cast(),
            size_of::<u32>() as u32,
            &mut size,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let mut in_job = 0;
    if unsafe { IsProcessInJob(process, job, &mut in_job) } == 0 {
        return Err(io::Error::last_os_error());
    }
    if app_container == 0 || in_job == 0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "worker must be launched in an AppContainer and a job",
        ));
    }
    if let Some(expected_sid) = expected_sid {
        // The returned TOKEN_APPCONTAINER_INFORMATION points into this aligned buffer.
        let mut data = [0usize;
            (size_of::<TOKEN_APPCONTAINER_INFORMATION>() + SECURITY_MAX_SID_SIZE as usize)
                .div_ceil(size_of::<usize>())];
        if unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                TokenAppContainerSid,
                data.as_mut_ptr().cast(),
                size_of_val(&data) as u32,
                &mut size,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        let actual = unsafe { *data.as_ptr().cast::<TOKEN_APPCONTAINER_INFORMATION>() };
        if actual.TokenAppContainer.is_null()
            || unsafe { EqualSid(actual.TokenAppContainer, expected_sid) } == 0
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "worker has the wrong AppContainer SID",
            ));
        }
    }
    Ok(())
}
