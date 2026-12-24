//! Relaunch only the operation that requires elevation.
use privilege::{is_elevated, require_elevated, Command};
use std::io;
use std::process::ExitCode;

fn main() -> io::Result<ExitCode> {
    if std::env::args_os().nth(1).as_deref() == Some("--worker".as_ref()) || is_elevated()? {
        require_elevated()?;
        println!("Elevated worker is ready.");
        return Ok(ExitCode::SUCCESS);
    }

    // Only use a trusted installation path. Pass an explicit worker argument
    // instead of replaying potentially untrusted input from the command line.
    let status = Command::current_exe()?.arg("--worker").status()?;
    if status.success() {
        Ok(ExitCode::SUCCESS)
    } else {
        eprintln!("Worker or authorization helper failed with {status}");
        Ok(ExitCode::FAILURE)
    }
}
