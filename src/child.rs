use std::io;
use std::process::{self, ExitStatus};

/// An elevated program or the helper responsible for running it.
///
/// As with [std::process::Child], dropping the handle neither waits for nor
/// terminates the process. Wait explicitly to avoid zombies on Unix.
#[derive(Debug)]
#[must_use = "wait for the child to collect its exit status"]
pub struct Child(Inner);

#[derive(Debug)]
enum Inner {
    Process(process::Child),
    #[cfg(windows)]
    Uac(crate::windows::Process),
    #[cfg(target_os = "macos")]
    AppleScript(crate::macos::Process),
}

impl Child {
    pub(crate) fn process(child: process::Child) -> Self {
        Self(Inner::Process(child))
    }

    #[cfg(windows)]
    pub(crate) fn uac(child: crate::windows::Process) -> Self {
        Self(Inner::Uac(child))
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn applescript(child: crate::macos::Process) -> Self {
        Self(Inner::AppleScript(child))
    }

    /// The ID of the process being waited on. With a Unix helper this can
    /// differ from the elevated program's ID.
    pub fn id(&self) -> u32 {
        match &self.0 {
            Inner::Process(child) => child.id(),
            #[cfg(windows)]
            Inner::Uac(child) => child.id(),
            #[cfg(target_os = "macos")]
            Inner::AppleScript(child) => child.id(),
        }
    }

    /// Wait for completion. Repeated calls return the same exit status.
    pub fn wait(&mut self) -> io::Result<ExitStatus> {
        match &mut self.0 {
            Inner::Process(child) => child.wait(),
            #[cfg(windows)]
            Inner::Uac(child) => child.wait(),
            #[cfg(target_os = "macos")]
            Inner::AppleScript(child) => child.wait(),
        }
    }

    /// Check for completion without waiting. Returns `Ok(None)` while running.
    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        match &mut self.0 {
            Inner::Process(child) => child.try_wait(),
            #[cfg(windows)]
            Inner::Uac(child) => child.try_wait(),
            #[cfg(target_os = "macos")]
            Inner::AppleScript(child) => child.try_wait(),
        }
    }
}
