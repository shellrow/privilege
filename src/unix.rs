use crate::{Command, Prompt};
use std::process;

// Do not look up an authentication helper in the caller's PATH.
pub(super) fn sudo(request: &Command) -> process::Command {
    let mut cmd = process::Command::new("/usr/bin/sudo");
    match request.get_prompt() {
        Prompt::Never => {
            cmd.arg("-n");
        }
        Prompt::Fresh => {
            cmd.arg("-k");
        }
        _ => {}
    }
    // Pin the target UID even if the configured runas_default is another user.
    cmd.args(["-u", "#0", "--"]).arg(request.get_program());
    cmd
}

#[cfg(target_os = "linux")]
pub(super) fn polkit(request: &Command) -> process::Command {
    let mut cmd = process::Command::new("/usr/bin/pkexec");
    cmd.args(["--disable-internal-agent", "--user", "root"])
        .arg(request.get_program());
    cmd
}
