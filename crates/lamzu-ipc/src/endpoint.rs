//! Where the agent listens (SPEC Â§4.4), and how to listen and connect.
//!
//! | Platform | Endpoint |
//! |---|---|
//! | Windows | named pipe `\\.\pipe\lamzuctl-<user SID>` |
//! | Linux & other Unix | `$XDG_RUNTIME_DIR/lamzuctl.sock` |
//! | macOS | `~/Library/Caches/lamzuctl/lamzuctl.sock` |
//!
//! `LAMZU_IPC_ENDPOINT` overrides it (a pipe name or full `\\.\pipe\` path
//! on Windows, a socket path on Unix), so tests and a development agent do
//! not collide with the real one.
//!
//! **Security.**
//! - Windows: the pipe rejects remote clients (interprocess sets
//!   `PIPE_REJECT_REMOTE_CLIENTS` by default) and gets a protected DACL that
//!   grants access to the current user's SID only (`D:P(A;;GA;;;<SID>)`),
//!   so other users, including other sessions on the machine, cannot open
//!   it. The SID in the name keeps users from colliding.
//! - Unix: the socket file is created with mode 0600 (interprocess applies
//!   the mode at bind time); on macOS its directory is created 0700.

use std::io;
#[cfg(unix)]
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use interprocess::ConnectWaitMode;
use interprocess::local_socket::prelude::*;
use interprocess::local_socket::{
    ConnectOptions, GenericFilePath, Listener, ListenerOptions, Name, Stream,
};

/// Environment variable overriding the endpoint.
pub const ENDPOINT_ENV: &str = "LAMZU_IPC_ENDPOINT";

/// The endpoint to use: [`ENDPOINT_ENV`] if set, else the per-user default.
pub fn endpoint() -> io::Result<String> {
    match std::env::var(ENDPOINT_ENV) {
        Ok(v) if !v.is_empty() => Ok(normalize(&v)),
        _ => default_endpoint(),
    }
}

#[cfg(windows)]
fn normalize(v: &str) -> String {
    if v.starts_with(r"\\") {
        v.to_string()
    } else {
        format!(r"\\.\pipe\{v}")
    }
}

#[cfg(not(windows))]
fn normalize(v: &str) -> String {
    v.to_string()
}

/// The per-user default endpoint (see the module docs).
#[cfg(windows)]
pub fn default_endpoint() -> io::Result<String> {
    Ok(format!(r"\\.\pipe\lamzuctl-{}", win::current_user_sid()?))
}

/// The per-user default endpoint (see the module docs).
#[cfg(target_os = "macos")]
pub fn default_endpoint() -> io::Result<String> {
    let home = std::env::var_os("HOME")
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME is not set"))?;
    let path = PathBuf::from(home).join("Library/Caches/lamzuctl/lamzuctl.sock");
    Ok(path.to_string_lossy().into_owned())
}

/// The per-user default endpoint (see the module docs).
#[cfg(all(unix, not(target_os = "macos")))]
pub fn default_endpoint() -> io::Result<String> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "XDG_RUNTIME_DIR is not set; set LAMZU_IPC_ENDPOINT to a socket path",
        )
    })?;
    Ok(PathBuf::from(dir)
        .join("lamzuctl.sock")
        .to_string_lossy()
        .into_owned())
}

fn name(endpoint: &str) -> io::Result<Name<'_>> {
    endpoint.to_fs_name::<GenericFilePath>()
}

/// Bind the agent's listener. The caller must already hold the agent's
/// single-instance lock: on Unix a leftover socket file is replaced.
pub fn listen(endpoint: &str) -> io::Result<Listener> {
    let options = ListenerOptions::new().name(name(endpoint)?);

    #[cfg(windows)]
    let options = {
        use interprocess::os::windows::local_socket::ListenerOptionsExt;
        options.security_descriptor(win::current_user_only()?)
    };

    #[cfg(unix)]
    let options = {
        use interprocess::os::unix::local_socket::ListenerOptionsExt;
        if let Some(dir) = std::path::Path::new(endpoint).parent() {
            create_private_dir(dir)?;
        }
        options.mode(0o600).try_overwrite(true)
    };

    options.create_sync()
}

#[cfg(unix)]
fn create_private_dir(dir: &std::path::Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    if dir.as_os_str().is_empty() || dir.exists() {
        return Ok(());
    }
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
}

/// Connect to the agent, waiting at most `timeout`. A missing agent fails
/// immediately (`NotFound` / `ConnectionRefused`).
pub fn connect(endpoint: &str, timeout: Duration) -> io::Result<Stream> {
    ConnectOptions::new()
        .name(name(endpoint)?)
        .wait_mode(ConnectWaitMode::Timeout(timeout))
        .connect_sync()
}

/// A shareable connection: clones read from and write to the same stream
/// (`&Stream` is `Read + Write`), so one thread can block reading while
/// another writes. Writers must serialize whole lines themselves.
#[derive(Clone)]
pub struct Conn(Arc<Stream>);

impl Conn {
    /// Wrap a connected stream.
    pub fn new(stream: Stream) -> Self {
        Self(Arc::new(stream))
    }
}

impl io::Read for Conn {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        (&*self.0).read(buf)
    }
}

impl io::Write for Conn {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        (&*self.0).write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        (&*self.0).flush()
    }
}

/// Win32 lookups for the pipe name and DACL. The only `unsafe` code in this
/// crate.
#[cfg(windows)]
#[allow(unsafe_code)]
mod win {
    use std::io;

    use interprocess::os::windows::security_descriptor::SecurityDescriptor;
    use widestring::U16CString;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, LocalFree};
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    /// The current process user's SID as a string (`S-1-5-21-...`).
    pub fn current_user_sid() -> io::Result<String> {
        let mut token: HANDLE = std::ptr::null_mut();
        // SAFETY: GetCurrentProcess returns a pseudo-handle; `token` is a
        // valid out-pointer.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let result = sid_of_token(token);
        // SAFETY: `token` was opened above and is closed exactly once.
        unsafe { CloseHandle(token) };
        result
    }

    fn sid_of_token(token: HANDLE) -> io::Result<String> {
        // TOKEN_USER plus the SID it points to; 256 bytes is ample (a SID
        // is at most 68 bytes). u64 storage keeps it pointer-aligned.
        let mut buf = [0u64; 32];
        let mut len = 0u32;
        // SAFETY: `buf` is writable for `size_of_val(&buf)` bytes and
        // suitably aligned for TOKEN_USER; `len` is a valid out-pointer.
        let ok = unsafe {
            GetTokenInformation(
                token,
                TokenUser,
                buf.as_mut_ptr().cast(),
                std::mem::size_of_val(&buf) as u32,
                &mut len,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: GetTokenInformation(TokenUser) filled `buf` with a
        // TOKEN_USER whose SID pointer points into `buf`.
        let sid = unsafe { (*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid };
        let mut wide: *mut u16 = std::ptr::null_mut();
        // SAFETY: `sid` is a valid SID; `wide` receives a LocalAlloc'd,
        // NUL-terminated string that is freed below.
        if unsafe { ConvertSidToStringSidW(sid, &mut wide) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `wide` is a valid NUL-terminated UTF-16 string.
        let s = unsafe { widestring::U16CStr::from_ptr_str(wide) }.to_string_lossy();
        // SAFETY: allocated by ConvertSidToStringSidW with LocalAlloc.
        unsafe { LocalFree(wide.cast()) };
        Ok(s)
    }

    /// A security descriptor whose protected DACL allows only the current
    /// user (no inherited ACEs, no Everyone/Administrators entries).
    pub fn current_user_only() -> io::Result<SecurityDescriptor> {
        let sddl = format!("D:P(A;;GA;;;{})", current_user_sid()?);
        let wide = U16CString::from_str(&sddl)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
        SecurityDescriptor::deserialize(&wide)
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn sid_and_descriptor() {
            let sid = super::current_user_sid().unwrap();
            assert!(sid.starts_with("S-1-"), "{sid}");
            super::current_user_only().unwrap();
        }
    }
}
