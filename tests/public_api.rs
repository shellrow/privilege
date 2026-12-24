use privilege::{is_elevated, require_elevated, Backend, Command, Privilege, Prompt};
use std::ffi::OsStr;
use std::io::ErrorKind;
use std::path::Path;

#[test]
fn reports_process_privilege() {
    let level = Privilege::current().unwrap();
    assert_eq!(level.is_elevated(), is_elevated().unwrap());
    if level.is_elevated() {
        require_elevated().unwrap();
    } else {
        assert_eq!(
            require_elevated().unwrap_err().kind(),
            ErrorKind::PermissionDenied
        );
    }
    #[cfg(unix)]
    {
        let id = std::process::Command::new("/usr/bin/id")
            .arg("-u")
            .output()
            .unwrap();
        assert!(id.status.success());
        assert_eq!(level.is_elevated(), id.stdout == b"0\n");
    }
}

#[test]
fn builder_is_reusable_and_preserves_arguments() {
    let mut cmd = Command::current_exe().unwrap();
    assert_eq!(cmd.get_program(), std::env::current_exe().unwrap());
    assert_eq!(cmd.get_args().len(), 0);
    assert_eq!(cmd.get_prompt(), Prompt::Auto);
    let dir = std::env::current_dir().unwrap();
    cmd.arg("")
        .args(["two words", "--"])
        .args((1..3).map(|n| n.to_string()))
        .current_dir(&dir)
        .prompt(Prompt::Never);
    assert_eq!(cmd.get_current_dir(), Some(dir.as_path()));
    assert!(cmd
        .get_args()
        .eq(["", "two words", "--", "1", "2"].map(OsStr::new)));
    let mut second = cmd.clone();
    second.arg("extra");
    assert_eq!(cmd.get_args().len(), 5);
    assert_eq!(second.get_args().len(), 6);
}

#[test]
fn invalid_input_fails_before_authentication() {
    for program in ["", "program", "./program", "name=value"] {
        let cmd = Command::new(program);
        assert_eq!(cmd.backend().unwrap_err().kind(), ErrorKind::InvalidInput);
        assert_eq!(cmd.status().unwrap_err().kind(), ErrorKind::InvalidInput);
    }
    let exe = std::env::current_exe().unwrap();
    let mut invalid = exe.clone().into_os_string();
    invalid.push("\0.exe");
    for cmd in [
        Command::new(Path::new(&invalid)),
        Command::new(&exe).arg("before\0after").clone(),
        Command::new(&exe).current_dir("relative").clone(),
        Command::new(&exe).current_dir(&invalid).clone(),
    ] {
        assert_eq!(cmd.spawn().unwrap_err().kind(), ErrorKind::InvalidInput);
        assert_eq!(cmd.output().unwrap_err().kind(), ErrorKind::InvalidInput);
    }
}

#[test]
fn noninteractive_execution_never_requests_a_dialog() {
    let mut cmd = Command::current_exe().unwrap();
    cmd.prompt(Prompt::Never).arg("--list");
    if is_elevated().unwrap() {
        assert_eq!(cmd.backend().unwrap(), Backend::Direct);
        let output = cmd.output().unwrap();
        assert!(output.status.success());
        assert!(!output.stdout.is_empty());
        let mut child = cmd.spawn().unwrap();
        assert_ne!(child.id(), 0);
        let status = child.wait().unwrap();
        assert!(status.success());
        assert_eq!(child.try_wait().unwrap(), Some(status));
        assert_eq!(child.wait().unwrap(), status);
    } else {
        #[cfg(windows)]
        assert_eq!(cmd.spawn().unwrap_err().kind(), ErrorKind::PermissionDenied);
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        assert_eq!(cmd.backend().unwrap(), Backend::Sudo);
    }
}

#[cfg(windows)]
#[test]
fn rejects_file_associations_and_scripts() {
    for file in [
        r"C:\script.cmd",
        r"C:\installer.bat",
        r"C:\file.txt",
        r"C:\no_extension",
    ] {
        assert_eq!(
            Command::new(file).backend().unwrap_err().kind(),
            ErrorKind::InvalidInput
        );
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn desktop_options_are_checked_before_launch() {
    if is_elevated().unwrap() {
        return;
    }
    let mut cmd = Command::new("/usr/bin/id");
    cmd.prompt(Prompt::Gui);
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::ffi::OsStrExt;
        assert_eq!(cmd.output().unwrap_err().kind(), ErrorKind::Unsupported);
        assert_eq!(
            cmd.clone()
                .arg(OsStr::from_bytes(b"\xff"))
                .backend()
                .unwrap_err()
                .kind(),
            ErrorKind::InvalidInput
        );
    }
    assert_eq!(
        cmd.current_dir("/").backend().unwrap_err().kind(),
        ErrorKind::Unsupported
    );
}
