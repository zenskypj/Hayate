#[cfg(windows)]
#[path = "../sandbox/windows/restriction.rs"]
mod restriction;
#[cfg(windows)]
#[path = "../css/tokenizer.rs"]
mod tokenizer;
#[cfg(windows)]
#[path = "../css/worker_protocol.rs"]
mod worker_protocol;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    use std::{io, process::ExitCode};
    let result = restriction::restrict().and_then(|()| {
        worker_protocol::run_stylesheet_worker(io::stdin().lock(), io::stdout().lock())
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("CSS worker: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    std::process::ExitCode::FAILURE
}
