//! Finds an X server on this Windows computer, or starts an installed VcXsrv.

use std::io;
use std::net::Ipv4Addr;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, SystemTime};

use anyhow::{anyhow, bail, Context, Result};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpSocket, TcpStream};
use tokio::sync::Mutex;
use tokio::time::{sleep, timeout, Instant};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};

use crate::x11::PROTOCOL;

const READY_TIMEOUT: Duration = Duration::from_secs(15);
/// How long a server may let in everyone before it is replaced.
const OPEN_TIMEOUT: Duration = Duration::from_millis(1500);
const MAX_STARTS: u32 = 3;
/// Windows takes two seconds to report a closed local port, an open one answers at once.
const PROBE_TIMEOUT: Duration = Duration::from_millis(300);
const REPLY_TIMEOUT: Duration = Duration::from_secs(2);

/// The VcXsrv started by FShell. All sessions share it.
struct Server {
    child: Child,
    port: u16,
    cookie: [u8; 16],
    /// Has to exist until the server has read it: a server that never got a
    /// cookie lets in every local program.
    auth: PathBuf,
    /// Ends the server even when FShell crashes.
    _job: Option<OwnedHandle>,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.auth);
    }
}

static SERVER: Mutex<Option<Server>> = Mutex::const_new(None);

/// Returns the port of a running X server and its cookie, which is empty for a
/// server that FShell did not start.
pub async fn find_or_start() -> Result<(u16, Vec<u8>)> {
    let mut slot = SERVER.lock().await;
    if let Some(server) = slot.as_mut() {
        if matches!(server.child.try_wait(), Ok(None)) {
            return Ok((server.port, server.cookie.to_vec()));
        }
        slot.take();
    }
    if answers(6000).await {
        return Ok((6000, Vec::new()));
    }
    let exe = installed().ok_or_else(|| {
        anyhow!("No X server is running. To install one: winget install marha.VcXsrv")
    })?;
    let server = start(&exe).await?;
    let found = (server.port, server.cookie.to_vec());
    *slot = Some(server);
    Ok(found)
}

/// Ends the server that FShell started, if any.
pub fn stop() {
    if let Ok(mut slot) = SERVER.try_lock() {
        slot.take();
    }
}

fn installed() -> Option<PathBuf> {
    if let Some(exe) = std::env::var_os("FSHELL_VCXSRV") {
        return Some(exe.into());
    }
    let roots = ["ProgramFiles", "ProgramFiles(x86)"].into_iter().filter_map(std::env::var_os);
    roots.map(|root| Path::new(&root).join(r"VcXsrv\vcxsrv.exe")).find(|exe| exe.is_file())
}

async fn answers(port: u16) -> bool {
    let connect = TcpStream::connect((Ipv4Addr::LOCALHOST, port));
    matches!(timeout(PROBE_TIMEOUT, connect).await, Ok(Ok(_)))
}

/// Only binds. Listening could make the Windows firewall ask about FShell.
fn is_free(port: u16) -> bool {
    TcpSocket::new_v4().is_ok_and(|s| s.bind((Ipv4Addr::UNSPECIFIED, port).into()).is_ok())
}

/// VcXsrv reads the cookie file as text: 0x1a ends the file and 0x0d 0x0a
/// becomes one byte. With either in the cookie it lets in every local program.
fn new_cookie() -> Result<[u8; 16]> {
    let mut cookie = [0; 16];
    loop {
        getrandom::fill(&mut cookie).map_err(|e| anyhow!("No random numbers: {e}"))?;
        if !cookie.iter().any(|byte| matches!(byte, 0x0d | 0x1a)) {
            return Ok(cookie);
        }
    }
}

/// Replaces a server that lets in everyone, for example because another program
/// kept it from reading the cookie file.
async fn start(exe: &Path) -> Result<Server> {
    let deadline = Instant::now() + READY_TIMEOUT;
    for attempt in 1..=MAX_STARTS {
        if let Some(server) = start_once(exe, attempt, deadline).await? {
            return Ok(server);
        }
    }
    bail!("VcXsrv kept letting in programs without the cookie, so it was stopped")
}

/// Returns None after stopping a server that lets in clients without the cookie.
async fn start_once(exe: &Path, attempt: u32, deadline: Instant) -> Result<Option<Server>> {
    // Leaves the low numbers to X servers that the user starts.
    let number = (20..100).find(|n| is_free(6000 + n)).context("No free X display")?;
    let cookie = new_cookie()?;
    let auth = std::env::temp_dir().join(format!("fshell-{}-{attempt}.xauth", std::process::id()));
    std::fs::write(&auth, xauth_entry(&cookie)).context("Cannot write the X cookie")?;

    let mut command = Command::new(exe);
    command.arg(format!(":{number}"));
    // Without -noreset it exits as soon as the last window closes. It cannot
    // listen on this computer only, so the cookie is what keeps others out.
    command.args(["-multiwindow", "-notrayicon", "-noclipboard", "-silent-dup-error"]);
    command.args(["-noreset", "-nolisten", "inet6", "-auth"]).arg(&auth);
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if let Some(dir) = exe.parent() {
        command.current_dir(dir);
    }
    let child = match command.spawn() {
        Ok(child) => child,
        Err(e) => {
            let _ = std::fs::remove_file(&auth);
            bail!("Cannot start {}: {e}", exe.display());
        }
    };
    let job = end_with_fshell(&child).ok();
    let mut server = Server { child, port: 6000 + number, cookie, auth, _job: job };

    let mut open_since = None;
    let mut reloads = 0;
    loop {
        let access = access_without_cookie(server.port).await;
        if access == Some(false) {
            return Ok(Some(server));
        }
        if let Some(status) = server.child.try_wait()? {
            bail!("VcXsrv ended while starting ({status})");
        }
        if access == Some(true) {
            let since = *open_since.get_or_insert_with(Instant::now);
            if since.elapsed() >= OPEN_TIMEOUT {
                return Ok(None);
            }
            reloads += 1;
            // Fails while another program holds the file. The next round tries again.
            let _ = mark_changed(&server.auth, reloads);
        }
        if Instant::now() >= deadline {
            bail!("VcXsrv did not start in time");
        }
        sleep(Duration::from_millis(50)).await;
    }
}

/// Whether the server lets in a client that has no cookie, or None without an
/// answer. It reads the cookie file at the first client, and when that fails,
/// for example because a virus scanner holds the file, it lets in local programs.
async fn access_without_cookie(port: u16) -> Option<bool> {
    let connect = TcpStream::connect((Ipv4Addr::LOCALHOST, port));
    let mut stream = timeout(PROBE_TIMEOUT, connect).await.ok()?.ok()?;
    let ask = async {
        // Little endian, protocol 11.0, no authorization name and data.
        stream.write_all(&[b'l', 0, 11, 0, 0, 0, 0, 0, 0, 0, 0, 0]).await?;
        stream.read_u8().await
    };
    let reply = timeout(REPLY_TIMEOUT, ask).await.ok()?.ok()?;
    Some(reply != 0)
}

/// The server reads the file again only when its time, in whole seconds, has grown.
fn mark_changed(auth: &Path, reloads: u64) -> io::Result<()> {
    let time = SystemTime::now() + Duration::from_secs(reloads);
    std::fs::File::options().write(true).open(auth)?.set_modified(time)
}

/// One entry of an Xauthority file that is valid for every address and display.
fn xauth_entry(cookie: &[u8]) -> Vec<u8> {
    let mut out = vec![0xff, 0xff];
    for part in [b"".as_slice(), b"", PROTOCOL.as_bytes(), cookie] {
        out.extend((part.len() as u16).to_be_bytes());
        out.extend(part);
    }
    out
}

fn end_with_fshell(child: &Child) -> io::Result<OwnedHandle> {
    let check = |ok: i32| if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(()) };
    // SAFETY: the handles are open during the calls and `limits` has the type
    // and size that this information class asks for.
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = OwnedHandle::from_raw_handle(job);
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        check(SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of_val(&limits) as u32,
        ))?;
        check(AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()))?;
        Ok(job)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_an_xauth_entry_for_any_display() {
        let entry = xauth_entry(&[7; 16]);
        assert_eq!(entry[..8], [0xff, 0xff, 0, 0, 0, 0, 0, 18]);
        assert_eq!(&entry[8..26], PROTOCOL.as_bytes());
        assert_eq!(entry[26..28], [0, 16]);
        assert_eq!(entry[28..], [7; 16]);
    }

    #[test]
    fn cookies_survive_reading_as_text() {
        for _ in 0..2000 {
            let cookie = new_cookie().unwrap();
            assert!(!cookie.contains(&0x1a) && !cookie.contains(&0x0d));
        }
    }

    #[tokio::test]
    async fn tells_whether_a_client_without_cookie_gets_in() {
        let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            for reply in [1, 0] {
                let (mut client, _) = listener.accept().await.unwrap();
                let mut request = [0; 12];
                client.read_exact(&mut request).await.unwrap();
                client.write_all(&[reply]).await.unwrap();
            }
        });
        assert_eq!(access_without_cookie(port).await, Some(true));
        assert_eq!(access_without_cookie(port).await, Some(false));
        assert_eq!(access_without_cookie(port).await, None);
    }
}
