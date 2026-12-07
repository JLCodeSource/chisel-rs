//! The control pipe on Windows (decision 0011 §8): `\\.\pipe\<name>`, with a DACL that
//! admits the current user alone, no remote clients, and a check that each peer's process
//! runs as that user. The Unix socket's 0600 and `peer_cred` are the same two steps.

use std::ffi::c_void;
use std::io;
use std::os::windows::io::AsRawHandle;
use std::ptr::null_mut;
use std::sync::Arc;
use std::time::Duration;

use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::System::Pipes::GetNamedPipeClientProcessId;
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};

use super::pipe::{owner_only_sddl, pipe_path};
use super::{Client, session};

/// `ERROR_ACCESS_DENIED`: what a first instance gets when the pipe already exists.
const ACCESS_DENIED: i32 = 5;

/// The listening control pipe. The pipe goes when the last instance of it is dropped.
pub struct Control {
    path: String,
    sid: String,
    descriptor: Descriptor,
    listening: NamedPipeServer,
}

/// A security descriptor made by `ConvertStringSecurityDescriptorToSecurityDescriptorW`.
struct Descriptor(*mut c_void);

// SAFETY: the descriptor is immutable, plain memory that nothing aliases mutably.
unsafe impl Send for Descriptor {}

impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: allocated by the conversion call, which wants LocalFree.
        unsafe { LocalFree(self.0) };
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Closes a handle when dropped.
struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: an open handle this value owns.
        unsafe { CloseHandle(self.0) };
    }
}

/// The user a process token belongs to, as the string form of its SID.
fn token_user(process: HANDLE) -> io::Result<String> {
    let mut token: HANDLE = null_mut();
    // SAFETY: `token` is a valid out-pointer; `process` is a process handle with query access.
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let token = Handle(token);
    let mut len = 0;
    // SAFETY: the first call only asks how much room TOKEN_USER needs.
    unsafe { GetTokenInformation(token.0, TokenUser, null_mut(), 0, &mut len) };
    // u64 words, so the buffer is aligned for TOKEN_USER.
    let mut buf = vec![0u64; (len as usize).div_ceil(8).max(1)];
    // SAFETY: `buf` holds `len` bytes.
    let got =
        unsafe { GetTokenInformation(token.0, TokenUser, buf.as_mut_ptr().cast(), len, &mut len) };
    if got == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: filled in by the call above; the SID it points at lives in `buf`.
    let sid = unsafe { (*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid };
    let mut text: *mut u16 = null_mut();
    // SAFETY: `sid` is valid; `text` receives a LocalAlloc'd NUL-terminated string.
    if unsafe { ConvertSidToStringSidW(sid, &mut text) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `text` is NUL-terminated, and freed once read.
    let out = unsafe {
        let len = (0..).take_while(|&i| *text.add(i) != 0).count();
        let out = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        LocalFree(text.cast());
        out
    };
    Ok(out)
}

/// The user this process runs as.
fn current_user() -> io::Result<String> {
    // SAFETY: the pseudo-handle for this process, which needs no closing.
    token_user(unsafe { GetCurrentProcess() })
}

/// The user of the process at the other end of `pipe`.
fn peer_user(pipe: &NamedPipeServer) -> io::Result<String> {
    let mut pid = 0;
    // SAFETY: `pipe` is a connected server end; `pid` is a valid out-pointer.
    if unsafe { GetNamedPipeClientProcessId(pipe.as_raw_handle(), &mut pid) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: plain call; a null handle is an error, checked next.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return Err(io::Error::last_os_error());
    }
    token_user(Handle(process).0)
}

impl Control {
    /// Creates the pipe `name`, for this user alone. A pipe that is already served is an error.
    pub fn bind(name: &str) -> Result<Control, String> {
        let fail = |e: &dyn std::fmt::Display| format!("control pipe {name}: {e}");
        let path = pipe_path(name).map_err(|e| fail(&e))?;
        let sid = current_user().map_err(|e| fail(&e))?;
        let sddl = owner_only_sddl(&sid).map_err(|e| fail(&e))?;
        let mut raw = null_mut();
        // SAFETY: `wide` is NUL-terminated; `raw` receives a LocalAlloc'd descriptor.
        let made = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                wide(&sddl).as_ptr(),
                SDDL_REVISION_1,
                &mut raw,
                null_mut(),
            )
        };
        if made == 0 {
            return Err(fail(&io::Error::last_os_error()));
        }
        let descriptor = Descriptor(raw);
        let listening = instance(&path, &descriptor, true).map_err(|e| match e.raw_os_error() {
            Some(ACCESS_DENIED) => fail(&"in use by another process"),
            _ => fail(&e),
        })?;
        Ok(Control {
            path,
            sid,
            descriptor,
            listening,
        })
    }

    /// Serves connections until the task is dropped. Only peers running as this user are
    /// answered.
    pub async fn serve(mut self, client: Arc<Client>) {
        loop {
            if self.listening.connect().await.is_err() {
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
            // The next instance is up before this one is handed over, so the pipe is never
            // without a listener.
            let Ok(next) = instance(&self.path, &self.descriptor, false) else {
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            };
            let conn = std::mem::replace(&mut self.listening, next);
            if peer_user(&conn).is_ok_and(|peer| peer == self.sid) {
                tokio::spawn(session(conn, Arc::clone(&client)));
            }
        }
    }
}

/// One instance of the pipe, with the owner-only descriptor and no remote clients.
fn instance(path: &str, descriptor: &Descriptor, first: bool) -> io::Result<NamedPipeServer> {
    let mut attributes = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: 0,
    };
    let mut options = ServerOptions::new();
    options
        .first_pipe_instance(first)
        .reject_remote_clients(true);
    // SAFETY: `attributes` is a valid SECURITY_ATTRIBUTES for the call, and the descriptor in
    // it outlives the call.
    unsafe { options.create_with_security_attributes_raw(path, (&raw mut attributes).cast()) }
}

/// Connects to the control pipe `name` of a running client.
pub fn connect(name: &str) -> Result<std::fs::File, String> {
    let path = pipe_path(name)?;
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .map_err(|e| e.to_string())
}
