use crate::{Child, Privilege};
use std::ffi::{OsStr, OsString};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::process::{self, ExitStatus, Output};

/// How to request elevation when the current process is not elevated.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub enum Prompt {
    /// Use normal sudo authentication on Unix or UAC on Windows.
    #[default]
    Auto,
    /// Use non-interactive sudo. On Windows fail with
    /// [PermissionDenied](ErrorKind::PermissionDenied) before requesting UAC.
    /// This controls the elevation helper only. The program can still prompt.
    Never,
    /// Request a desktop authentication agent (polkit, AppleScript or UAC).
    Gui,
    /// Ignore cached sudo credentials for this invocation. System policy
    /// can still allow passwordless access. Unsupported with UAC.
    Fresh,
}

/// The mechanism selected for an invocation.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub enum Backend {
    /// Already elevated. Launch the executable directly.
    Direct,
    /// Unix sudo.
    Sudo,
    /// Linux pkexec with an external authentication agent.
    Polkit,
    /// macOS administrator authorization through osascript.
    AppleScript,
    /// Windows ShellExecuteEx with the runas verb.
    Uac,
}

impl Backend {
    fn select(level: Privilege, prompt: Prompt) -> io::Result<Self> {
        if level.is_elevated() {
            return Ok(Self::Direct);
        }
        match prompt {
            Prompt::Auto | Prompt::Gui if cfg!(windows) => Ok(Self::Uac),
            Prompt::Never if cfg!(windows) => Err(io::Error::new(
                ErrorKind::PermissionDenied,
                "UAC requires interaction",
            )),
            Prompt::Gui if cfg!(target_os = "linux") => Ok(Self::Polkit),
            Prompt::Gui if cfg!(target_os = "macos") => Ok(Self::AppleScript),
            Prompt::Auto | Prompt::Never | Prompt::Fresh
                if cfg!(unix)
                    && !cfg!(any(
                        target_os = "android",
                        target_os = "ios",
                        target_os = "tvos",
                        target_os = "watchos",
                        target_os = "visionos"
                    )) =>
            {
                Ok(Self::Sudo)
            }
            _ => Err(io::Error::new(
                ErrorKind::Unsupported,
                "unsupported elevation prompt",
            )),
        }
    }

    /// Whether this backend can capture stdout and stderr with [Command::output].
    pub const fn supports_output(self) -> bool {
        matches!(self, Self::Direct | Self::Sudo | Self::Polkit)
    }
}

/// A reusable request to execute a trusted program with elevated privileges.
///
/// Each invocation checks the current privilege again. Already elevated
/// processes launch directly, regardless of prompt policy. The caller's
/// privileges are never changed. Arguments are passed individually. Programs
/// with their own command languages still require appropriate input validation.
///
/// # Errors
///
/// Invalid paths and embedded NULs yield [InvalidInput](ErrorKind::InvalidInput)
/// before authentication. Unsupported options yield [Unsupported](ErrorKind::Unsupported).
/// Launch and wait failures are I/O errors. Once a helper starts, its nonzero
/// exit status may mean authorization failed or the target program failed.
#[derive(Clone, Debug)]
#[must_use = "a command does nothing until spawned or run with status or output"]
pub struct Command {
    program: PathBuf,
    args: Vec<OsString>,
    dir: Option<PathBuf>,
    prompt: Prompt,
    #[cfg(windows)]
    pub(crate) hidden: bool,
}

impl Command {
    /// Specify an absolute path to an executable (.exe on Windows).
    /// No PATH search or file association lookup is requested.
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            dir: None,
            prompt: Prompt::Auto,
            #[cfg(windows)]
            hidden: false,
        }
    }

    /// Start a builder for the running executable without copying any arguments.
    /// Only use this when the path returned by [std::env::current_exe] and its
    /// parent directories are trusted. Check privileges in the child to avoid
    /// a relaunch loop.
    pub fn current_exe() -> io::Result<Self> {
        std::env::current_exe().map(Self::new)
    }

    /// Append one literal argument. Empty arguments are preserved.
    /// The AppleScript backend requires UTF-8. On Windows the elevated
    /// program should parse arguments using Microsoft C runtime conventions.
    pub fn arg(&mut self, arg: impl AsRef<OsStr>) -> &mut Self {
        self.args.push(arg.as_ref().to_owned());
        self
    }

    /// Append arguments in iterator order.
    pub fn args<I, S>(&mut self, args: I) -> &mut Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        self.args
            .extend(args.into_iter().map(|s| s.as_ref().to_owned()));
        self
    }

    /// Set the absolute starting directory for a direct launch, sudo or UAC.
    /// Sudo policy can override it. Unsupported with polkit and AppleScript.
    pub fn current_dir(&mut self, dir: impl AsRef<Path>) -> &mut Self {
        self.dir = Some(dir.as_ref().to_owned());
        self
    }

    /// Select the authentication policy. The default is [Prompt::Auto].
    pub fn prompt(&mut self, prompt: Prompt) -> &mut Self {
        self.prompt = prompt;
        self
    }

    /// Request a hidden program window through UAC, or suppress console
    /// creation on direct launches. This cannot hide the UAC prompt.
    #[cfg(windows)]
    pub fn hide_window(&mut self, hidden: bool) -> &mut Self {
        self.hidden = hidden;
        self
    }

    /// Return the program path as supplied.
    pub fn get_program(&self) -> &Path {
        &self.program
    }

    /// Iterate over the program arguments, excluding helper arguments.
    pub fn get_args(&self) -> impl ExactSizeIterator<Item = &OsStr> {
        self.args.iter().map(OsString::as_os_str)
    }

    /// Return the configured directory, if any.
    pub fn get_current_dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    /// Return the requested prompt policy, including the default.
    pub fn get_prompt(&self) -> Prompt {
        self.prompt
    }

    fn inputs(&self) -> impl Iterator<Item = &OsStr> {
        std::iter::once(self.program.as_os_str())
            .chain(self.get_args())
            .chain(self.dir.as_deref().map(Path::as_os_str))
    }

    /// Validate the request and report the selected mechanism without launching
    /// or authenticating. This does not check helper availability or permission.
    pub fn backend(&self) -> io::Result<Backend> {
        if !self.program.is_absolute()
            || self.program.file_name().is_none()
            || self.dir.as_ref().is_some_and(|dir| !dir.is_absolute())
        {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                "expected absolute executable and directory paths",
            ));
        }
        if self.inputs().any(|s| s.as_encoded_bytes().contains(&0)) {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                "embedded NUL in command",
            ));
        }
        #[cfg(windows)]
        crate::windows::validate(&self.program)?;
        let backend = Backend::select(Privilege::current()?, self.prompt)?;
        if self.dir.is_some() && matches!(backend, Backend::Polkit | Backend::AppleScript) {
            return Err(io::Error::new(
                ErrorKind::Unsupported,
                "desktop helper controls its working directory",
            ));
        }
        if backend == Backend::AppleScript && self.inputs().any(|s| s.to_str().is_none()) {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                "AppleScript requires UTF-8 paths and arguments",
            ));
        }
        Ok(backend)
    }

    /// Launch the program or its elevation helper. Authentication can block
    /// during launch. Wait on the returned [Child] to collect the result.
    pub fn spawn(&self) -> io::Result<Child> {
        let backend = self.backend()?;
        #[cfg(windows)]
        if backend == Backend::Uac {
            return crate::windows::spawn(self).map(Child::uac);
        }
        #[cfg(target_os = "macos")]
        if backend == Backend::AppleScript {
            return crate::macos::spawn(self).map(Child::applescript);
        }
        self.process(backend)?.spawn().map(Child::process)
    }

    /// Launch and wait. Standard streams are inherited where supported.
    /// UAC may start a separate console. AppleScript discards program output.
    pub fn status(&self) -> io::Result<ExitStatus> {
        self.spawn()?.wait()
    }

    /// Capture stdout and stderr with closed stdin. Supported for direct
    /// execution, sudo and polkit. The helper can include diagnostics or
    /// change stream handling. UAC and AppleScript return [Unsupported](ErrorKind::Unsupported)
    /// before launch. Use [Prompt::Never] to avoid an authentication prompt.
    pub fn output(&self) -> io::Result<Output> {
        self.process(self.backend()?)?.output()
    }

    fn process(&self, backend: Backend) -> io::Result<process::Command> {
        let mut cmd = match backend {
            Backend::Direct => process::Command::new(&self.program),
            #[cfg(unix)]
            Backend::Sudo => crate::unix::sudo(self),
            #[cfg(target_os = "linux")]
            Backend::Polkit => crate::unix::polkit(self),
            _ => {
                return Err(io::Error::new(
                    ErrorKind::Unsupported,
                    "this backend cannot capture output",
                ))
            }
        };
        if let Some(dir) = &self.dir {
            cmd.current_dir(dir);
        }
        #[cfg(windows)]
        if self.hidden {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        }
        cmd.args(&self.args);
        Ok(cmd)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elevated_launch_skips_all_helpers() {
        for prompt in [Prompt::Auto, Prompt::Never, Prompt::Fresh, Prompt::Gui] {
            for level in [Privilege::Elevated, Privilege::SetuidRoot] {
                assert_eq!(Backend::select(level, prompt).unwrap(), Backend::Direct);
            }
        }
    }

    #[test]
    fn desktop_capture_is_explicit() {
        let request = Command::current_exe().unwrap();
        for backend in [Backend::AppleScript, Backend::Uac] {
            assert!(!backend.supports_output());
            assert_eq!(
                request.process(backend).unwrap_err().kind(),
                ErrorKind::Unsupported
            );
        }
        assert!(Backend::Direct.supports_output());
        #[cfg(target_os = "macos")]
        assert_eq!(
            Backend::select(Privilege::Standard, Prompt::Gui).unwrap(),
            Backend::AppleScript
        );
    }

    #[cfg(windows)]
    #[test]
    fn uac_requires_interaction() {
        let select = |prompt| Backend::select(Privilege::Standard, prompt);
        assert_eq!(
            select(Prompt::Never).unwrap_err().kind(),
            ErrorKind::PermissionDenied
        );
        assert_eq!(
            select(Prompt::Fresh).unwrap_err().kind(),
            ErrorKind::Unsupported
        );
        assert_eq!(select(Prompt::Auto).unwrap(), Backend::Uac);
        assert_eq!(select(Prompt::Gui).unwrap(), Backend::Uac);
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn sudo_preserves_argument_boundaries_and_non_unicode() {
        use std::os::unix::ffi::OsStrExt;
        for (prompt, flag) in [
            (Prompt::Auto, None),
            (Prompt::Never, Some("-n")),
            (Prompt::Fresh, Some("-k")),
        ] {
            let backend = Backend::select(Privilege::Standard, prompt).unwrap();
            assert_eq!(backend, Backend::Sudo);
            let bytes = OsStr::from_bytes(b"\xff");
            let mut request = Command::new("/trusted/a b");
            request
                .prompt(prompt)
                .args(["-v", "", "a'b", "$(echo bad)"])
                .arg(bytes);
            let cmd = request.process(backend).unwrap();
            assert_eq!(cmd.get_program(), "/usr/bin/sudo");
            let expected = flag
                .into_iter()
                .chain([
                    "-u",
                    "#0",
                    "--",
                    "/trusted/a b",
                    "-v",
                    "",
                    "a'b",
                    "$(echo bad)",
                ])
                .map(OsStr::new)
                .chain([bytes]);
            assert!(cmd.get_args().eq(expected));
        }
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn direct_launch_inherits_no_helper_arguments_and_keeps_streams_separate() {
        let mut request = Command::new("/bin/sh");
        request.current_dir("/").args([
            "-c",
            r#"pwd; printf '%s' "$1" >&2; exit 23"#,
            "probe",
            "a b",
        ]);
        let output = request.process(Backend::Direct).unwrap().output().unwrap();
        assert_eq!(output.status.code(), Some(23));
        assert_eq!(output.stdout, b"/\n");
        assert_eq!(output.stderr, b"a b");
        let missing = Command::new("/dev/null/missing")
            .process(Backend::Direct)
            .unwrap()
            .spawn();
        assert!(missing.is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn gui_does_not_fall_back_to_a_text_agent() {
        let backend = Backend::select(Privilege::Standard, Prompt::Gui).unwrap();
        assert_eq!(backend, Backend::Polkit);
        let cmd = Command::new("/bin/id").arg("-u").process(backend).unwrap();
        assert_eq!(cmd.get_program(), "/usr/bin/pkexec");
        assert!(cmd.get_args().eq([
            "--disable-internal-agent",
            "--user",
            "root",
            "/bin/id",
            "-u"
        ]));
    }
}
