# privilege

[![Crates.io](https://img.shields.io/crates/v/privilege.svg)](https://crates.io/crates/privilege)
[![Documentation](https://docs.rs/privilege/badge.svg)](https://docs.rs/privilege)
[![License](https://img.shields.io/crates/l/privilege.svg)](LICENSE)

Check process privileges and run a separate elevated executable on Linux, macOS and Windows. The caller keeps its original privileges. Authentication stays with the operating system.

## Check privileges

```rust,no_run
use privilege::{is_elevated, require_elevated, Privilege};

fn main() -> std::io::Result<()> {
    println!("Process privilege: {:?}", Privilege::current()?);
    if is_elevated()? {
        println!("Already elevated");
    }
    // Refuse to continue as a standard user, without prompting.
    require_elevated()
}
```

On Unix, `Elevated` means real and effective UID 0. `SetuidRoot` means only the effective UID is 0. Both count as elevated. On Windows, the query reads the process token's [TokenElevation](https://learn.microsoft.com/en-us/windows/win32/api/winnt/ns-winnt-token_elevation) flag. A filtered administrator token can report `Standard`. An OS query failure is an I/O error.

These checks are snapshots. They do not inspect a Windows thread's impersonation token, Linux capabilities, namespaces, sandbox policy or access to a specific resource. Check the result of the privileged operation itself.

## Run an elevated command

Use an absolute path to a trusted executable. Pass each argument separately.

```rust,no_run
use privilege::{Command, Prompt};
use std::io;

fn main() -> io::Result<()> {
    #[cfg(windows)]
    let mut cmd = Command::new(r"C:\Windows\System32\whoami.exe");
    #[cfg(unix)]
    let mut cmd = Command::new("/usr/bin/id");

    cmd.prompt(Prompt::Auto);
    println!("Selected backend: {:?}", cmd.backend()?);
    let status = cmd.status()?;
    if !status.success() {
        return Err(io::Error::other(format!("Authorization or program failed with {status}")));
    }
    Ok(())
}
```

- `status()` launches and waits. Standard streams are inherited where supported.
- `spawn()` returns a `Child` with `id()`, `try_wait()` and `wait()`. Authentication can block during launch. The PID can belong to a helper. Wait for the child even if you no longer need its result.
- `output()` closes stdin and buffers stdout and stderr, including helper diagnostics. Check `cmd.backend()?.supports_output()` before choosing how to run. Authentication can still use a terminal or desktop agent.
- `Command::current_exe()?` builds a request for the running executable with **no arguments**. See the [worker example](examples/relaunch.rs) for a guarded relaunch.

## Authentication and platform behavior

Every launch checks privileges again. **Already elevated processes always run directly**, including with `Prompt::Fresh`. Direct launches support output capture and an absolute working directory. For standard processes the policy is as follows.

| Prompt | Linux | macOS | Windows |
| --- | --- | --- | --- |
| `Auto` (default) | sudo | sudo | UAC |
| `Never` | sudo -n | sudo -n | `PermissionDenied` |
| `Fresh` | sudo -k | sudo -k | `Unsupported` |
| `Gui` | polkit | AppleScript | UAC |

`Never` suppresses authentication prompts from the elevation mechanism. The target program can still ask for input. `Fresh` ignores cached sudo credentials for this invocation. Passwordless policy can still apply. The library never retries through a different backend.

| Backend | Capture output | Set working directory | Requirements and limitations |
| --- | --- | --- | --- |
| `Direct` | Yes | Yes | Inherits the caller's environment and credentials. |
| `Sudo` | Yes | Yes | Uses [sudo](https://manpages.ubuntu.com/manpages/noble/man8/sudo.8.html) at `/usr/bin/sudo` with target UID 0. Policy can change the directory, environment or terminal behavior. |
| `Polkit` | Yes | No | Uses [pkexec](https://polkit.pages.freedesktop.org/polkit/pkexec.1.html) at `/usr/bin/pkexec` with the internal text agent disabled. Requires an external agent when authentication is needed. |
| `AppleScript` | No | No | Uses `/usr/bin/osascript` and [administrator privileges](https://developer.apple.com/library/archive/technotes/tn2065/_index.html). Requires UTF-8 arguments. The helper quotes each argument, closes stdin, discards program output and reports a shell exit code. |
| `Uac` | No | Yes | Uses [ShellExecuteExW](https://learn.microsoft.com/en-us/windows/win32/api/shellapi/nf-shellapi-shellexecuteexw) with `runas`. The program may open a separate console. `hide_window(true)` cannot hide the consent dialog. |

### Handle both kinds of failure

1. Check the `io::Result`. Invalid input, unsupported options, process query failures and helper launch failures are errors. Windows preserves the native launch error, including UAC cancellation (1223). AppleScript cancellation returns `Interrupted` and a failed script returns an I/O error.
2. Check `status.success()`. When sudo or pkexec starts, a nonzero exit code may come from authorization, program startup or the target program. For example, pkexec uses 126 for dismissal and 127 for authorization failure, and programs can return the same codes.

### Security considerations

- Use executables, parent directories and working directories protected from untrusted modification. An absolute path alone cannot prevent file replacement. Apply the same rule to the path returned by [current_exe](https://doc.rust-lang.org/std/env/fn.current_exe.html).
- Trust and validate arguments according to the target program. On Windows use a native `.exe` that follows [C runtime argument conventions](https://learn.microsoft.com/en-us/cpp/c-language/parsing-c-command-line-arguments). Command interpreters and programs with custom parsers can interpret arguments as code.
- Keep passwords and secrets out of arguments and debug logs. Elevate only a narrowly scoped operation. Applications that already run with special privileges, including setuid binaries, must secure their inherited environment and descriptors.

## Examples and tests

Run `cargo run --example check_privilege` to inspect the current process. The [non-interactive example](examples/noninteractive.rs) runs an identity check without asking for authentication. The [root shell example](examples/root_shell.rs) starts a full administrator shell and should only be used in a trusted terminal. Windows examples assume the system is installed under `C:\Windows`.

`cargo test` runs without requesting elevation. Run `cargo test -- --include-ignored` only on a test host configured for non-interactive sudo from a standard Unix account, or from an already elevated Windows terminal. The opt-in tests exercise actual sudo or Windows runas launches.
