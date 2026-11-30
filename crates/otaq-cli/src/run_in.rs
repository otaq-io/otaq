//! `otaq run-in <dir> -- <command> <args…>` (tuq 140): starts a command in a folder, as if started there. Claude Code
//! ignores an MCP server's `cwd` (`ideas/home-folders/repo-config-orchestration-probe.md`, M1), so a repo's server in a
//! session started above the repos is started through this command, in its repo's folder.
//!
//! An MCP stdio server speaks over stdin and stdout, so nothing sits between the tool and the command:
//! - **macOS and Linux:** the folder becomes the working folder (and `PWD`), and the command replaces this process
//!   (`exec`): the same process, the same stdin, stdout and stderr, its exit code and signals the tool's own.
//! - **Windows** has no `exec`: the command starts with this process's own stdin, stdout and stderr handles (inherited,
//!   never copied through), this process waits for it and exits with its exit code. It is put in a job object that
//!   kills it when this process ends, so a tool that stops its server (by ending this process) stops the command too. A
//!   bare name is found on PATH with `PATHEXT` and an npm launcher (`npx.cmd`) is read and what it runs started, as
//!   Otaq starts the agent tools ([`otaq_core::tools::cmd_shim`]): `"command": "npx"` works as it does elsewhere.
//!
//! A relative program with a folder in it (`./bin/server`) is the folder's. A command that can't start exits 127
//! (126 when it isn't runnable), its reason on stderr, as a shell does.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use otaq_core::naming::COMMAND_NAME;

/// Runs `command` in `dir`; the exit code to end with (on macOS and Linux only when the command couldn't start).
pub fn run(dir: &Path, command: &[OsString]) -> i32 {
    let Some((program, args)) = command.split_first() else {
        eprintln!("{COMMAND_NAME} run-in: no command to run");
        return 127;
    };
    let dir = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());
    if !dir.is_dir() {
        eprintln!("{COMMAND_NAME} run-in: {} isn't a folder", dir.display());
        return 127;
    }
    let program = in_folder(&dir, program);
    start(&dir, &program, args)
}

/// A program named with a folder in it, relative, is the folder's (`./bin/server` → `<dir>/bin/server`); a bare
/// name is found on PATH, and an absolute path stays.
fn in_folder(dir: &Path, program: &OsString) -> OsString {
    let text = program.to_string_lossy();
    let has_folder = text.contains('/') || (cfg!(windows) && text.contains('\\'));
    let path = Path::new(program);
    if has_folder && path.is_relative() {
        dir.join(path).into_os_string()
    } else {
        program.clone()
    }
}

fn failed(program: &OsString, error: &std::io::Error) -> i32 {
    eprintln!(
        "{COMMAND_NAME} run-in: can't start {}: {error}",
        PathBuf::from(program).display()
    );
    if error.kind() == std::io::ErrorKind::PermissionDenied {
        126
    } else {
        127
    }
}

#[cfg(unix)]
fn start(dir: &Path, program: &OsString, args: &[OsString]) -> i32 {
    use std::os::unix::process::CommandExt;
    if let Err(e) = std::env::set_current_dir(dir) {
        eprintln!("{COMMAND_NAME} run-in: can't enter {}: {e}", dir.display());
        return 127;
    }
    // Only returns when the command couldn't start.
    let error = std::process::Command::new(program)
        .args(args)
        .env("PWD", dir)
        .exec();
    failed(program, &error)
}

#[cfg(windows)]
fn start(dir: &Path, program: &OsString, args: &[OsString]) -> i32 {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut command = otaq_core::tools::cmd_shim::command(program, &path)
        .unwrap_or_else(|_| std::process::Command::new(program));
    command.args(args).current_dir(dir);
    let job = windows::KillOnClose::new();
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => return failed(program, &e),
    };
    if let Some(job) = &job {
        job.assign(&child);
    }
    match child.wait() {
        Ok(status) => status.code().unwrap_or(1),
        Err(e) => {
            eprintln!(
                "{COMMAND_NAME} run-in: lost {}: {e}",
                PathBuf::from(program).display()
            );
            1
        }
    }
}

#[cfg(windows)]
mod windows {
    use std::os::windows::io::AsRawHandle;

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };

    /// A job object whose processes end when its last handle closes: this process's, when it ends.
    pub struct KillOnClose(HANDLE);

    impl KillOnClose {
        /// `None` when Windows refused one: the command then runs without it.
        pub fn new() -> Option<Self> {
            // SAFETY: plain Win32 calls on a handle this function owns; the info struct is fully initialised.
            unsafe {
                let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if job.is_null() {
                    return None;
                }
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let set = SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    (&raw const info).cast(),
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
                if set == 0 {
                    CloseHandle(job);
                    return None;
                }
                Some(Self(job))
            }
        }

        /// Puts `child` in the job; a refusal leaves it outside, running.
        pub fn assign(&self, child: &std::process::Child) {
            // SAFETY: both handles are open for the call.
            unsafe {
                AssignProcessToJobObject(self.0, child.as_raw_handle() as HANDLE);
            }
        }
    }

    // The handle stays open until this process ends: closing it ends the command, so it is never closed by hand.
}
