//! Check the identity of an elevated child without requesting a prompt.
use privilege::{Command, Prompt};
use std::io;
use std::process::ExitCode;

fn main() -> io::Result<ExitCode> {
    #[cfg(windows)]
    let mut cmd = Command::new(r"C:\Windows\System32\whoami.exe");
    #[cfg(not(windows))]
    let mut cmd = Command::new("/usr/bin/id");

    let output = cmd.prompt(Prompt::Never).output()?;
    if !output.status.success() {
        eprintln!(
            "{}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
        return Ok(ExitCode::FAILURE);
    }
    print!("{}", String::from_utf8_lossy(&output.stdout));
    Ok(ExitCode::SUCCESS)
}
