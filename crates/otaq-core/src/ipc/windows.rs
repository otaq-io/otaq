//! Windows: a named pipe whose security descriptor grants access only to the current user (d0027), with remote
//! clients rejected and the client's account checked again on every connection.
//!
//! The descriptor names the user's SID and the logon SID of the service's own sign-in session. A restricted token
//! (Codex's Windows sandbox runs an agent's commands with one) is checked twice, once with its own SIDs and once
//! with its restricting SIDs; the user's SID passes the first check and the logon SID, which such a sandbox keeps
//! among its restricting SIDs, the second. Without it an agent's `otaq` in that sandbox was refused (0.4 issue 9).
//!
//! A named pipe has one instance per connection: the listener keeps one instance waiting, hands it out when a
//! client connects and creates the next one, always with the same descriptor.

use std::ffi::c_void;
use std::io;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::time::{Duration, Instant};

use tokio::net::windows::named_pipe::{
    ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
};
use windows_sys::Win32::Foundation::{CloseHandle, ERROR_PIPE_BUSY, HANDLE, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    ConvertSecurityDescriptorToStringSecurityDescriptorW, ConvertSidToStringSidW,
    ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1,
    SE_KERNEL_OBJECT,
};
use windows_sys::Win32::Security::{
    DACL_SECURITY_INFORMATION, GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES,
    TOKEN_GROUPS, TOKEN_INFORMATION_CLASS, TOKEN_QUERY, TOKEN_USER, TokenLogonSid, TokenUser,
};
use windows_sys::Win32::System::Pipes::GetNamedPipeClientProcessId;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};

use crate::naming;

pub type ServerStream = NamedPipeServer;
pub type ClientStream = NamedPipeClient;
/// An OS account: its SID in string form (`S-1-5-21-…`).
pub type UserId = String;

/// How long a client keeps trying while every pipe instance is busy (the service creates the next one at once).
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// The pipe that stands for the socket path: `\\.\pipe\otaq-<hash of the path>`. The path is compared
/// case-insensitively, as Windows paths are.
pub fn pipe_name(path: &Path) -> String {
    let key = path.to_string_lossy().to_lowercase();
    // FNV-1a: stable across builds and processes, which `DefaultHasher` doesn't promise.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in key.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!(r"\\.\pipe\{}-{hash:016x}", naming::COMMAND_NAME)
}

/// The service's pipe: the instance waiting for the next client.
pub struct Listener {
    name: String,
    security: UserOnly,
    waiting: NamedPipeServer,
}

impl Listener {
    /// Creates the pipe for `path`. Fails if the pipe already exists (`first_pipe_instance`), so no other process
    /// can sit on the name before the service.
    pub fn bind(path: &Path) -> io::Result<Self> {
        let name = pipe_name(path);
        let security = UserOnly::for_current_user()?;
        let waiting = create(&name, &security, true)?;
        Ok(Self {
            name,
            security,
            waiting,
        })
    }

    pub async fn accept(&mut self) -> io::Result<ServerStream> {
        let connected = self.waiting.connect().await;
        // Whatever happened to this instance, the next client gets a fresh one.
        let next = create(&self.name, &self.security, false)?;
        let instance = std::mem::replace(&mut self.waiting, next);
        connected.map(|()| instance)
    }

    /// The waiting instance's access list in SDDL (`D:P(A;;FA;;;S-1-5-21-…)(A;;FA;;;S-1-5-5-…)`), for the ACL
    /// inspection test.
    pub fn dacl_sddl(&self) -> io::Result<String> {
        dacl_sddl(handle(&self.waiting))
    }
}

fn create(name: &str, security: &UserOnly, first: bool) -> io::Result<NamedPipeServer> {
    let mut attributes = SECURITY_ATTRIBUTES {
        nLength: u32::try_from(std::mem::size_of::<SECURITY_ATTRIBUTES>()).expect("small"),
        lpSecurityDescriptor: security.0,
        bInheritHandle: 0,
    };
    // SAFETY: `attributes` points at a valid security descriptor that outlives this call.
    unsafe {
        ServerOptions::new()
            .first_pipe_instance(first)
            .reject_remote_clients(true)
            .create_with_security_attributes_raw(name, (&raw mut attributes).cast::<c_void>())
    }
}

pub async fn connect(path: &Path) -> io::Result<ClientStream> {
    let name = pipe_name(path);
    let deadline = Instant::now() + BUSY_TIMEOUT;
    loop {
        match ClientOptions::new().open(&name) {
            Err(e)
                if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32)
                    && Instant::now() < deadline =>
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            other => return other,
        }
    }
}

/// The process on the other end of the pipe (CLI-01).
pub fn peer_pid(stream: &ServerStream) -> Option<u32> {
    let mut pid = 0;
    // SAFETY: a valid pipe handle and an out parameter.
    let ok = unsafe { GetNamedPipeClientProcessId(handle(stream), &mut pid) };
    (ok != 0 && pid != 0).then_some(pid)
}

/// The account of the process on the other end.
pub fn peer_user(stream: &ServerStream) -> io::Result<UserId> {
    let pid = peer_pid(stream).ok_or_else(io::Error::last_os_error)?;
    // SAFETY: plain handle-returning call; the handle is closed below.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return Err(io::Error::last_os_error());
    }
    let user = process_user(process);
    // SAFETY: the handle came from OpenProcess.
    unsafe { CloseHandle(process) };
    user
}

/// The account this process runs as.
pub fn current_user() -> UserId {
    // SAFETY: the pseudo handle of the current process needs no closing.
    process_user(unsafe { GetCurrentProcess() }).expect("the current process's token is readable")
}

/// The logon SID (`S-1-5-5-…`) of this process's sign-in session, or `None` when its token has none.
pub fn current_logon_sid() -> Option<String> {
    // SAFETY: the pseudo handle of the current process needs no closing.
    match with_token(unsafe { GetCurrentProcess() }, token_logon_sid) {
        Ok(logon) => logon,
        Err(e) => {
            tracing::debug!(error = %e, "no logon SID: the pipe grants the user's SID alone");
            None
        }
    }
}

fn handle(stream: &impl AsRawHandle) -> HANDLE {
    stream.as_raw_handle().cast()
}

/// The SID string of the account a process runs as.
fn process_user(process: HANDLE) -> io::Result<UserId> {
    with_token(process, token_user_sid)
}

/// Runs `read` on `process`'s token, opened for queries.
fn with_token<T>(process: HANDLE, read: impl FnOnce(HANDLE) -> io::Result<T>) -> io::Result<T> {
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: out parameter for a token handle, closed below.
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let result = read(token);
    // SAFETY: the handle came from OpenProcessToken.
    unsafe { CloseHandle(token) };
    result
}

/// A token's information of class `class`, in a buffer of u64s (aligned for the structures it holds).
fn token_information(token: HANDLE, class: TOKEN_INFORMATION_CLASS) -> io::Result<Vec<u64>> {
    let mut len = 0u32;
    // SAFETY: a size query with no buffer; it fails with ERROR_INSUFFICIENT_BUFFER and sets `len`.
    unsafe { GetTokenInformation(token, class, std::ptr::null_mut(), 0, &mut len) };
    if len == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut buffer = vec![0u64; (len as usize).div_ceil(8)];
    // SAFETY: the buffer holds at least `len` bytes.
    let ok =
        unsafe { GetTokenInformation(token, class, buffer.as_mut_ptr().cast(), len, &mut len) };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(buffer)
}

fn token_user_sid(token: HANDLE) -> io::Result<UserId> {
    let buffer = token_information(token, TokenUser)?;
    // SAFETY: the call filled a TOKEN_USER at the start of the buffer.
    let user = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
    // SAFETY: the SID points into `buffer`, which is alive.
    unsafe { sid_string(user.User.Sid) }
}

/// The token's logon SID; `None` when it has none (a token that isn't from a sign-in, such as some services').
fn token_logon_sid(token: HANDLE) -> io::Result<Option<String>> {
    let buffer = match token_information(token, TokenLogonSid) {
        Ok(buffer) => buffer,
        Err(e) => {
            tracing::debug!(error = %e, "the token has no logon SID");
            return Ok(None);
        }
    };
    // SAFETY: the call filled a TOKEN_GROUPS at the start of the buffer.
    let groups = unsafe { &*buffer.as_ptr().cast::<TOKEN_GROUPS>() };
    if groups.GroupCount == 0 {
        return Ok(None);
    }
    // SAFETY: GroupCount ≥ 1, so the first entry is filled; its SID points into `buffer`, which is alive.
    unsafe { sid_string(groups.Groups[0].Sid) }.map(Some)
}

/// A SID in string form (`S-1-…`).
///
/// # Safety
/// `sid` points at a valid SID.
unsafe fn sid_string(sid: windows_sys::Win32::Security::PSID) -> io::Result<String> {
    let mut text: *mut u16 = std::ptr::null_mut();
    // SAFETY: a valid SID (the caller's promise); the string is freed with LocalFree.
    if unsafe { ConvertSidToStringSidW(sid, &mut text) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(take_local_string(text))
}

/// Reads a NUL-terminated wide string allocated by the system and frees it.
fn take_local_string(text: *mut u16) -> String {
    let mut len = 0;
    // SAFETY: the system returned a NUL-terminated string.
    while unsafe { *text.add(len) } != 0 {
        len += 1;
    }
    // SAFETY: `len` characters were just read.
    let string = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, len) });
    // SAFETY: allocated with LocalAlloc by the system call that returned it.
    unsafe { LocalFree(text.cast()) };
    string
}

/// A security descriptor that grants full access to one account and nobody else: no Administrators, no
/// SYSTEM, no Everyone. `P` (protected) keeps inherited entries out. It also names the service's logon SID, which
/// only processes of that one sign-in session carry, so the account's own sandboxed processes (restricted tokens)
/// get in too (see the module's comment).
pub struct UserOnly(PSECURITY_DESCRIPTOR);

// SAFETY: the descriptor is created once, never changed, and freed only on drop.
unsafe impl Send for UserOnly {}
// SAFETY: as above; the system only reads it.
unsafe impl Sync for UserOnly {}

impl UserOnly {
    pub fn for_current_user() -> io::Result<Self> {
        Self::for_user(&current_user(), current_logon_sid().as_deref())
    }

    fn for_user(sid: &str, logon: Option<&str>) -> io::Result<Self> {
        let sddl: Vec<u16> = pipe_sddl(sid, logon).encode_utf16().chain([0]).collect();
        let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        // SAFETY: a NUL-terminated SDDL string; the descriptor is freed on drop.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(descriptor))
    }
}

impl Drop for UserOnly {
    fn drop(&mut self) {
        // SAFETY: allocated with LocalAlloc by ConvertStringSecurityDescriptorToSecurityDescriptorW.
        unsafe { LocalFree(self.0) };
    }
}

/// The descriptor the pipe is created with: the owner is `sid`; the access entries are `sid` and, when there is
/// one, the `logon` SID of the service's sign-in session.
pub fn pipe_sddl(sid: &str, logon: Option<&str>) -> String {
    let logon = logon
        .map(|logon| format!("(A;;GA;;;{logon})"))
        .unwrap_or_default();
    format!("O:{sid}D:P(A;;GA;;;{sid}){logon}")
}

/// The access list a kernel object carries, in SDDL.
fn dacl_sddl(object: HANDLE) -> io::Result<String> {
    let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: out parameters; the descriptor is freed below.
    let status = unsafe {
        GetSecurityInfo(
            object,
            SE_KERNEL_OBJECT,
            DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut descriptor,
        )
    };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    let result = descriptor_dacl_sddl(descriptor);
    // SAFETY: allocated by GetSecurityInfo.
    unsafe { LocalFree(descriptor) };
    result
}

/// `sddl`'s access list as Windows writes it back: SIDs that have an SDDL alias come back as the alias (the
/// built-in Administrator's `S-1-5-21-…-500` as `LA`), so it compares equal to what [`Listener::dacl_sddl`] reads.
pub fn dacl_sddl_as_written(sddl: &str) -> io::Result<String> {
    let wide: Vec<u16> = sddl.encode_utf16().chain([0]).collect();
    let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: a NUL-terminated SDDL string; the descriptor is freed below.
    let ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            wide.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let result = descriptor_dacl_sddl(descriptor);
    // SAFETY: allocated with LocalAlloc by ConvertStringSecurityDescriptorToSecurityDescriptorW.
    unsafe { LocalFree(descriptor) };
    result
}

/// A descriptor's access list in SDDL. The caller frees the descriptor.
fn descriptor_dacl_sddl(descriptor: PSECURITY_DESCRIPTOR) -> io::Result<String> {
    let mut text: *mut u16 = std::ptr::null_mut();
    // SAFETY: a valid descriptor; the string is freed by take_local_string.
    let ok = unsafe {
        ConvertSecurityDescriptorToStringSecurityDescriptorW(
            descriptor,
            SDDL_REVISION_1,
            DACL_SECURITY_INFORMATION,
            &mut text,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(take_local_string(text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_pipe_per_data_folder() {
        let a = pipe_name(Path::new(r"C:\Users\me\.cb\x.sock"));
        assert!(a.starts_with(r"\\.\pipe\"), "{a}");
        assert_eq!(a, pipe_name(Path::new(r"c:\users\ME\.cb\x.sock")));
        assert_ne!(a, pipe_name(Path::new(r"C:\Temp\home\x.sock")));
    }

    #[test]
    fn the_descriptor_names_the_logon_sid_when_there_is_one() {
        assert_eq!(
            pipe_sddl("S-1-5-21-1", None),
            "O:S-1-5-21-1D:P(A;;GA;;;S-1-5-21-1)"
        );
        assert_eq!(
            pipe_sddl("S-1-5-21-1", Some("S-1-5-5-0-9")),
            "O:S-1-5-21-1D:P(A;;GA;;;S-1-5-21-1)(A;;GA;;;S-1-5-5-0-9)"
        );
    }

    #[test]
    fn the_current_user_is_a_sid() {
        assert!(current_user().starts_with("S-1-"), "{}", current_user());
    }
}
