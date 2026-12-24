use crate::{Command, Privilege};
use std::ffi::OsStr;
use std::io::{self, ErrorKind};
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::ExitStatusExt;
use std::path::Path;
use std::process::ExitStatus;
use std::ptr;

use windows_sys::core::w;
use windows_sys::Win32::Foundation::{WAIT_FAILED, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
};
use windows_sys::Win32::System::Com::{
    CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetExitCodeProcess, GetProcessId, OpenProcessToken, WaitForSingleObject,
    INFINITE,
};
use windows_sys::Win32::UI::Shell::{
    ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS,
    SHELLEXECUTEINFOW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_NORMAL};

pub(super) fn current() -> io::Result<Privilege> {
    let mut handle = ptr::null_mut();
    // SAFETY: The pseudo-handle is valid in this process and handle is writable.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut handle) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: A successful OpenProcessToken transfers a fresh handle to us.
    let token = unsafe { OwnedHandle::from_raw_handle(handle) };
    let mut elevation = TOKEN_ELEVATION::default();
    let mut written = 0;
    // SAFETY: The live token has query access. Both outputs point to writable,
    // aligned storage of the required type and size for TokenElevation.
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenElevation,
            (&raw mut elevation).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut written,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(if elevation.TokenIsElevated == 0 {
        Privilege::Standard
    } else {
        Privilege::Elevated
    })
}

pub(super) fn validate(program: &Path) -> io::Result<()> {
    if !program
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        || program.as_os_str().as_encoded_bytes().contains(&b'"')
    {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "expected a Windows .exe path",
        ));
    }
    Ok(())
}

// Input was checked for embedded NULs by Command::backend.
fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain([0]).collect()
}

// Use the Microsoft C runtime argv conventions. Only backslashes immediately
// preceding a literal quote or a closing delimiter require doubling.
fn parameters<'a>(args: impl Iterator<Item = &'a OsStr>) -> Vec<u16> {
    const SLASH: u16 = b'\\' as u16;
    const QUOTE: u16 = b'"' as u16;
    let mut out = Vec::new();
    for arg in args {
        if !out.is_empty() {
            out.push(b' ' as u16);
        }
        if !arg.is_empty()
            && !arg
                .as_encoded_bytes()
                .iter()
                .any(|b| matches!(b, b' ' | b'\t' | b'"'))
        {
            out.extend(arg.encode_wide());
            continue;
        }
        out.push(QUOTE);
        let mut slashes = 0;
        for unit in arg.encode_wide() {
            if unit == QUOTE {
                out.extend(std::iter::repeat_n(SLASH, slashes + 1));
            }
            out.push(unit);
            slashes = if unit == SLASH { slashes + 1 } else { 0 };
        }
        out.extend(std::iter::repeat_n(SLASH, slashes));
        out.push(QUOTE);
    }
    out.push(0);
    out
}

pub(super) fn spawn(request: &Command) -> io::Result<Process> {
    // A fresh STA avoids changing the caller's COM apartment or requiring a
    // message loop on a worker thread that already belongs to an MTA.
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .spawn_scoped(scope, || launch(request))?
            .join()
            .map_err(|_| io::Error::other("UAC worker panicked"))?
    })
}

fn launch(request: &Command) -> io::Result<Process> {
    let file = wide(request.get_program().as_os_str());
    let args = parameters(request.get_args());
    let dir = request.get_current_dir().map(|p| wide(p.as_os_str()));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI,
        lpVerb: w!("runas"),
        lpFile: file.as_ptr(),
        lpParameters: args.as_ptr(),
        lpDirectory: dir.as_ref().map_or(ptr::null(), |d| d.as_ptr()),
        nShow: if request.hidden { SW_HIDE } else { SW_NORMAL },
        ..Default::default()
    };
    // SAFETY: Null is required for the reserved parameter. Both successful
    // HRESULTs are balanced below on this same thread.
    let hr = unsafe {
        CoInitializeEx(
            ptr::null(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        )
    };
    if hr < 0 {
        return Err(io::Error::other(format!(
            "CoInitializeEx failed ({hr:#010x})"
        )));
    }
    // SAFETY: The initialized structure and all its NUL-terminated UTF-16
    // buffers remain alive for the synchronous call. Capture last error
    // before uninitializing COM, including ERROR_CANCELLED on UAC dismissal.
    let result = if unsafe { ShellExecuteExW(&mut info) } == 0 {
        Err(io::Error::last_os_error())
    } else if info.hProcess.is_null() {
        Err(io::Error::other("runas did not return a process handle"))
    } else {
        // SAFETY: SEE_MASK_NOCLOSEPROCESS transfers this handle to us once.
        Ok(unsafe { OwnedHandle::from_raw_handle(info.hProcess) })
    };
    // SAFETY: CoInitializeEx succeeded on this thread above.
    unsafe { CoUninitialize() };
    let handle = result?;
    // SAFETY: The owned process handle remains live during this query.
    let id = unsafe { GetProcessId(handle.as_raw_handle()) };
    if id == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Process { id, handle })
}

#[derive(Debug)]
pub(super) struct Process {
    id: u32,
    handle: OwnedHandle,
}

impl Process {
    pub(super) fn id(&self) -> u32 {
        self.id
    }

    pub(super) fn wait(&self) -> io::Result<ExitStatus> {
        self.poll(INFINITE)?
            .ok_or_else(|| ErrorKind::TimedOut.into())
    }

    pub(super) fn try_wait(&self) -> io::Result<Option<ExitStatus>> {
        self.poll(0)
    }

    fn poll(&self, timeout: u32) -> io::Result<Option<ExitStatus>> {
        let handle = self.handle.as_raw_handle();
        // SAFETY: The process handle is borrowed from self throughout the wait.
        match unsafe { WaitForSingleObject(handle, timeout) } {
            WAIT_OBJECT_0 => {
                let mut code = 0;
                // SAFETY: The handle is still live and code is a writable DWORD.
                if unsafe { GetExitCodeProcess(handle, &mut code) } == 0 {
                    Err(io::Error::last_os_error())
                } else {
                    Ok(Some(ExitStatus::from_raw(code)))
                }
            }
            WAIT_TIMEOUT => Ok(None),
            WAIT_FAILED => Err(io::Error::last_os_error()),
            _ => Err(io::Error::other("unexpected process wait result")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;

    #[test]
    fn parameters_preserve_utf16_and_escape_only_at_delimiters() {
        let args = [
            "",
            "plain",
            "a\tb",
            r"C:\Program Files\example\",
            r#"a\"b"#,
            "🦀",
        ];
        let expected = r#""" plain "a	b" "C:\Program Files\example\\" "a\\\"b" 🦀"#;
        assert_eq!(
            parameters(args.map(OsStr::new).into_iter()),
            wide(OsStr::new(expected))
        );
        let unpaired = OsString::from_wide(&[0xd800]);
        assert_eq!(parameters([unpaired.as_os_str()].into_iter()), [0xd800, 0]);
        assert_eq!(parameters(std::iter::empty()), [0]);
    }

    const PROBE: &str = "windows::tests::argument_probe";
    const ARGS: [&str; 7] = [
        "marker",
        "",
        "two words",
        "a\tb",
        r#"a\"b"#,
        r"C:\a b\",
        "🦀",
    ];

    #[test]
    fn argument_probe() {
        let args: Vec<_> = std::env::args().skip(1).collect();
        if args.starts_with(&["--exact".to_owned(), PROBE.to_owned(), "marker".to_owned()]) {
            assert_eq!(&args[2..], ARGS);
            crate::require_elevated().unwrap();
            std::process::exit(37);
        }
    }

    #[test]
    #[ignore = "requires an already elevated Windows test process"]
    fn runas_round_trip() {
        crate::require_elevated().unwrap();
        let mut cmd = Command::current_exe().unwrap();
        cmd.args(["--exact", PROBE]).args(ARGS).hide_window(true);
        let child = spawn(&cmd).unwrap();
        assert_ne!(child.id(), 0);
        assert_eq!(child.wait().unwrap().code(), Some(37));
        assert_eq!(child.try_wait().unwrap().unwrap().code(), Some(37));
    }

    #[test]
    #[ignore = "requires an already elevated Windows test process"]
    fn runas_launch_failure_keeps_os_error() {
        crate::require_elevated().unwrap();
        let missing = std::env::current_exe().unwrap().join("missing.exe");
        let err = spawn(&Command::new(missing)).unwrap_err();
        assert!(err.raw_os_error().is_some(), "{err}");
    }
}
