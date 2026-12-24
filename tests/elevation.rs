//! Opt-in smoke tests for hosts configured for non-interactive elevation.
#![cfg(any(target_os = "linux", target_os = "macos"))]

use privilege::{Backend, Command, Prompt};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;

#[test]
#[ignore = "requires non-interactive sudo access to id, printf and false"]
fn noninteractive_sudo() {
    let mut cmd = Command::new("/usr/bin/id");
    cmd.prompt(Prompt::Never).arg("-u");
    assert_eq!(cmd.backend().unwrap(), Backend::Sudo);
    let output = cmd.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"0\n");

    let output = Command::new("/usr/bin/printf")
        .prompt(Prompt::Never)
        .args(["<%s>", "", "two words", "a'b", "$(echo bad)", "-n"])
        .arg(OsStr::from_bytes(b"\xff"))
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, b"<><two words><a'b><$(echo bad)><-n><\xff>");

    let mut child = Command::new("/usr/bin/false")
        .prompt(Prompt::Never)
        .spawn()
        .unwrap();
    assert_ne!(child.id(), 0);
    let status = child.wait().unwrap();
    assert_eq!(status.code(), Some(1));
    assert_eq!(child.try_wait().unwrap(), Some(status));
    assert_eq!(child.wait().unwrap(), status);
}
