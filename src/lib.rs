//! Inspect process privileges and launch a separate elevated program.
//!
//! ```
//! use privilege::{is_elevated, Privilege};
//!
//! let level = Privilege::current()?;
//! println!("Current privilege: {level:?}");
//! assert_eq!(is_elevated()?, level.is_elevated());
//! # Ok::<(), std::io::Error>(())
//! ```
//!
//! [Command] requires an absolute executable path. Use [Prompt::Never] for
//! unattended jobs. A nonzero exit status can come from the authentication
//! helper or the program itself. Always check it.
//!
//! ```no_run
//! use privilege::{Command, Prompt};
//!
//! # #[cfg(unix)] {
//! let output = Command::new("/usr/bin/id")
//!     .arg("-u")
//!     .prompt(Prompt::Never)
//!     .output()?;
//! if output.status.success() {
//!     println!("{}", String::from_utf8_lossy(&output.stdout));
//! }
//! # }
//! # Ok::<(), std::io::Error>(())
//! ```
//!
//! Elevation never changes the calling process. Only run trusted executables
//! from protected locations, with trusted arguments and working directories.
//! A privilege check is a snapshot. It cannot establish permission to access
//! a particular resource or authenticate a caller.

#![deny(missing_docs, unsafe_op_in_unsafe_fn)]

use std::io;

// Compile the README examples as part of the regular doctest suite.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;

mod child;
mod command;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

pub use child::Child;
pub use command::{Backend, Command, Prompt};

/// The privilege of the current process at the time of the query.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub enum Privilege {
    /// Nonzero effective UID on Unix, or a non-elevated Windows process token.
    Standard,
    /// Real and effective UID zero on Unix, or an elevated Windows process token.
    Elevated,
    /// Effective UID zero and a nonzero real UID on Unix, regardless of cause.
    SetuidRoot,
}

impl Privilege {
    /// Query the process afresh, including when the calling thread impersonates
    /// a different user on Windows. Token query errors are propagated.
    ///
    /// On Unix this checks UIDs, without inspecting capabilities, namespaces,
    /// sandbox restrictions or group membership.
    pub fn current() -> io::Result<Self> {
        #[cfg(unix)]
        {
            // SAFETY: Both functions take no arguments and always return a UID.
            let (real, effective) = unsafe { (libc::getuid(), libc::geteuid()) };
            Ok(Self::from_uids(real, effective))
        }
        #[cfg(windows)]
        {
            windows::current()
        }
        #[cfg(not(any(unix, windows)))]
        {
            Err(io::ErrorKind::Unsupported.into())
        }
    }

    #[cfg(unix)]
    fn from_uids(real: libc::uid_t, effective: libc::uid_t) -> Self {
        match (real, effective) {
            (0, 0) => Self::Elevated,
            (_, 0) => Self::SetuidRoot,
            _ => Self::Standard,
        }
    }

    /// Whether this snapshot indicates effective root or an elevated token.
    pub const fn is_elevated(self) -> bool {
        matches!(self, Self::Elevated | Self::SetuidRoot)
    }
}

/// Query whether the current process is elevated. See [Privilege::current].
pub fn is_elevated() -> io::Result<bool> {
    Privilege::current().map(Privilege::is_elevated)
}

/// Return [PermissionDenied](io::ErrorKind::PermissionDenied) for a standard
/// process. Propagate query failures without starting a process or prompting.
pub fn require_elevated() -> io::Result<()> {
    if is_elevated()? {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "elevated privileges required",
        ))
    }
}

#[cfg(all(test, unix))]
#[test]
fn effective_uid_determines_elevation() {
    assert_eq!(Privilege::from_uids(0, 0), Privilege::Elevated);
    assert_eq!(Privilege::from_uids(1000, 0), Privilege::SetuidRoot);
    assert!(Privilege::SetuidRoot.is_elevated());
    for real in [0, 1000, 2000] {
        assert_eq!(Privilege::from_uids(real, 1000), Privilege::Standard);
    }
}
