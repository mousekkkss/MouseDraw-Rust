#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(any(windows, test))]
mod cadence;
#[cfg(windows)]
mod desk;
#[cfg(windows)]
mod keys;
#[cfg(windows)]
mod clipboard;
#[cfg(windows)]
mod metrics;
#[cfg(windows)]
mod native;
#[cfg(any(windows, test))]
mod samples;
#[cfg(any(windows, test))]
mod wake;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    match desk::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            native::alert(&error);
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    eprintln!("MouseDraw-Rust Windows requires a Windows target.");
    std::process::ExitCode::FAILURE
}
