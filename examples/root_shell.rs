//! Start an interactive administrator shell from a trusted terminal.
use privilege::Command;
use std::io;
use std::process::ExitCode;

fn main() -> io::Result<ExitCode> {
    // Do not select a privileged shell from the caller's SHELL or PATH.
    #[cfg(unix)]
    let status = Command::new("/bin/sh").status()?;
    #[cfg(windows)]
    let status = Command::new(r"C:\Windows\System32\cmd.exe")
        .arg("/D")
        .status()?;
    #[cfg(not(any(unix, windows)))]
    return Err(io::ErrorKind::Unsupported.into());

    #[cfg(any(unix, windows))]
    Ok(if status.success() {
        ExitCode::SUCCESS
    } else {
        eprintln!("Shell or authorization helper failed with {status}");
        ExitCode::FAILURE
    })
}
