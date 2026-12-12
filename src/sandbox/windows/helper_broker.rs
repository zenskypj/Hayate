//! Run page decoder requests in the desktop's capability-free worker.

use std::{
    ffi::OsString,
    fs::File,
    io::{self, Read, Write},
    os::windows::io::{FromRawHandle, OwnedHandle, RawHandle},
    sync::{Mutex, OnceLock},
};

const MAX_INPUT: usize = 64 * 1024 * 1024;
const MAX_OUTPUT: usize = 128 * 1024 * 1024;
const FAILED: u32 = u32::MAX;
const HEADER_BYTES: usize = 9;

static CLIENT: OnceLock<Mutex<Client>> = OnceLock::new();

struct Client {
    requests: File,
    replies: File,
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid decoder broker packet")
}

/// The raw handles are the only two broker endpoints inherited at process creation.
pub(super) fn connect(arguments: &[OsString]) -> io::Result<&[OsString]> {
    let (arguments, handles) = arguments
        .split_at_checked(arguments.len().checked_sub(2).ok_or_else(invalid)?)
        .ok_or_else(invalid)?;
    let parse = |argument: &OsString| {
        argument
            .to_str()
            .and_then(|value| value.parse::<usize>().ok())
            .filter(|&handle| handle != 0 && handle != usize::MAX)
            .ok_or_else(invalid)
    };
    let requests = parse(&handles[0])?;
    let replies = parse(&handles[1])?;
    if requests == replies || CLIENT.get().is_some() {
        return Err(invalid());
    }
    let (requests, replies) = unsafe {
        (
            OwnedHandle::from_raw_handle(requests as RawHandle),
            OwnedHandle::from_raw_handle(replies as RawHandle),
        )
    };
    CLIENT
        .set(Mutex::new(Client {
            requests: File::from(requests),
            replies: File::from(replies),
        }))
        .map_err(|_| invalid())?;
    Ok(arguments)
}

pub(super) fn capture(arguments: &[OsString], input: &[u8], limit: usize) -> io::Result<Vec<u8>> {
    let kind = match arguments {
        [operation, stdin] if operation == "--tokenize-css" && stdin == "-" => 1,
        [operation, stdin] if operation == "--decode-image" && stdin == "-" => 2,
        [operation, stdin] if operation == "--render-pdf" && stdin == "-" => 3,
        _ => return Err(invalid()),
    };
    if input.len() > MAX_INPUT {
        return Err(invalid());
    }
    let operation = match kind {
        1 => "CSS",
        2 => "image",
        _ => "PDF",
    };
    let start = std::time::Instant::now();
    crate::console_log::event(
        "Windows broker",
        format_args!("{operation} queued bytes={}", input.len()),
    );
    let limit = limit.min(MAX_OUTPUT);
    let mut client = CLIENT
        .get()
        .ok_or_else(invalid)?
        .lock()
        .map_err(|_| invalid())?;
    let acquired = std::time::Instant::now();
    crate::console_log::event(
        "Windows broker",
        format_args!(
            "{operation} acquired after {}ms",
            start.elapsed().as_millis()
        ),
    );
    let mut header = [0; HEADER_BYTES];
    header[0] = kind;
    header[1..5].copy_from_slice(&(input.len() as u32).to_le_bytes());
    header[5..].copy_from_slice(&(limit as u32).to_le_bytes());
    client.requests.write_all(&header)?;
    client.requests.write_all(input)?;
    let mut length = [0; 4];
    client.replies.read_exact(&mut length)?;
    let length = u32::from_le_bytes(length);
    if length == FAILED {
        crate::console_log::event(
            "Windows broker",
            format_args!(
                "{operation} failed after {}ms",
                acquired.elapsed().as_millis()
            ),
        );
        return Err(io::Error::other("isolated decoder failed"));
    }
    if length as usize > limit {
        return Err(invalid());
    }
    let mut output = vec![0; length as usize];
    client.replies.read_exact(&mut output)?;
    drop(client);
    crate::console_log::event(
        "Windows broker",
        format_args!(
            "{operation} complete {}ms bytes={length}",
            acquired.elapsed().as_millis()
        ),
    );
    Ok(output)
}

pub(super) fn serve(mut requests: impl Read, mut replies: impl Write) -> io::Result<()> {
    loop {
        let mut header = [0; HEADER_BYTES];
        if requests.read(&mut header[..1])? == 0 {
            return Ok(());
        }
        requests.read_exact(&mut header[1..])?;
        let operation = match header[0] {
            1 => "--tokenize-css",
            2 => "--decode-image",
            3 => "--render-pdf",
            _ => return Err(invalid()),
        };
        let length = u32::from_le_bytes(header[1..5].try_into().unwrap()) as usize;
        let limit = u32::from_le_bytes(header[5..].try_into().unwrap()) as usize;
        if length > MAX_INPUT || limit > MAX_OUTPUT {
            return Err(invalid());
        }
        let mut input = vec![0; length];
        requests.read_exact(&mut input)?;
        match crate::sandbox::capture(&[operation.into(), "-".into()], &input, limit) {
            Ok(bytes) => {
                replies.write_all(&(bytes.len() as u32).to_le_bytes())?;
                replies.write_all(&bytes)?;
            }
            Err(_) => replies.write_all(&FAILED.to_le_bytes())?,
        }
    }
}
