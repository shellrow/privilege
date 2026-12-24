//! macOS desktop authorization. Keep the AppleScript source independent of
//! user input. Only a bounded exit code or a cancellation marker goes over
//! stdout, so waiting before reading it cannot fill the pipe.

use crate::Command;
use std::io::{self, ErrorKind, Read};
use std::os::unix::process::ExitStatusExt;
use std::process::{self, ExitStatus, Stdio};

const SCRIPT: &str = r#"on run argv
    set cmd to ""
    repeat with arg in argv
        set cmd to cmd & " " & quoted form of (contents of arg)
    end repeat
    try
        return do shell script (cmd & " </dev/null >/dev/null 2>&1; /usr/bin/printf '%d' \"$?\"") with administrator privileges
    on error number -128
        return "cancel"
    end try
end run"#;

fn prepare(request: &Command, script: &str) -> process::Command {
    let mut cmd = process::Command::new("/usr/bin/osascript");
    cmd.args(["-e", script])
        .arg(request.get_program())
        .args(request.get_args())
        .stdin(Stdio::null())
        .stdout(Stdio::piped());
    cmd
}

pub(super) fn spawn(request: &Command) -> io::Result<Process> {
    Process::start(prepare(request, SCRIPT))
}

#[derive(Debug)]
pub(super) struct Process {
    child: process::Child,
    result: Option<Result<ExitStatus, ErrorKind>>,
}

impl Process {
    fn start(mut cmd: process::Command) -> io::Result<Self> {
        Ok(Self {
            child: cmd.spawn()?,
            result: None,
        })
    }

    pub(super) fn id(&self) -> u32 {
        self.child.id()
    }

    pub(super) fn wait(&mut self) -> io::Result<ExitStatus> {
        let status = self.child.wait()?;
        self.finish(status)
    }

    pub(super) fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.child
            .try_wait()?
            .map(|status| self.finish(status))
            .transpose()
    }

    fn finish(&mut self, status: ExitStatus) -> io::Result<ExitStatus> {
        if !status.success() {
            return Err(io::Error::other(format!("osascript failed with {status}")));
        }
        if let Some(result) = self.result {
            return result.map_err(Into::into);
        }
        let mut message = String::new();
        self.child
            .stdout
            .take()
            .ok_or(ErrorKind::BrokenPipe)?
            .take(8)
            .read_to_string(&mut message)?;
        let result = match message.trim() {
            "cancel" => Err(ErrorKind::Interrupted),
            value => value
                .parse::<u8>()
                .map(|code| ExitStatus::from_raw(i32::from(code) << 8))
                .map_err(|_| ErrorKind::InvalidData),
        };
        self.result = Some(result);
        result.map_err(Into::into)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn script_preserves_arguments_and_target_status_without_authentication() {
        let script = SCRIPT.replace(" with administrator privileges", "");
        assert_ne!(script, SCRIPT);
        let mut cmd = Command::new("/bin/sh");
        cmd.args([
            "-c",
            r#"
                [ "$#" = 4 ] &&
                [ "$1" = "" ] &&
                [ "$2" = "a'b" ] &&
                [ "$3" = '$(echo bad)' ] &&
                [ "$4" = 'two words' ] && exit 37
            "#,
            "probe",
            "",
            "a'b",
            "$(echo bad)",
            "two words",
        ]);
        let mut child = Process::start(prepare(&cmd, &script)).unwrap();
        assert_eq!(child.wait().unwrap().code(), Some(37));
        assert_eq!(child.try_wait().unwrap().unwrap().code(), Some(37));
    }

    #[test]
    fn cancellation_is_an_error() {
        let mut child =
            Process::start(prepare(&Command::new("/bin/echo"), "return \"cancel\"")).unwrap();
        assert_eq!(child.wait().unwrap_err().kind(), ErrorKind::Interrupted);
    }
}
