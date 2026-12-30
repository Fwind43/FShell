//! Local shells through the platform PTY (ConPTY on Windows).

use std::io::{Read, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Result;
use bytes::Bytes;
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use tokio::sync::mpsc;

use crate::session::{Cmd, DataSink, Event, Session, QUEUE};

/// ConPTY starts by asking for the cursor position, and its conhost never exits
/// if FShell closes before the answer. So the answer is sent up front, and the
/// query is hidden from the terminal: a second answer would reach the shell as F3.
const CURSOR_QUERY: &[u8] = b"\x1b[6n";
const CURSOR_REPLY: &[u8] = b"\x1b[1;1R";

static OPEN: AtomicUsize = AtomicUsize::new(0);

/// Counts a terminal as open until it is dropped.
struct Open;

impl Open {
    fn new() -> Self {
        OPEN.fetch_add(1, Ordering::AcqRel);
        Self
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        OPEN.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Waits until every closed session has released its terminal. If FShell exits
/// before that, ConPTY sometimes leaves a conhost behind for good.
pub fn wait_closed(limit: Duration) -> bool {
    let start = Instant::now();
    while OPEN.load(Ordering::Acquire) > 0 {
        if start.elapsed() >= limit {
            return false;
        }
        thread::sleep(Duration::from_millis(5));
    }
    true
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize {
        cols: cols.max(1),
        rows: rows.max(1),
        pixel_width: 0,
        pixel_height: 0,
    }
}

#[cfg(windows)]
fn default_shell() -> String {
    let has_pwsh = std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("pwsh.exe").is_file()));
    if has_pwsh { "pwsh.exe" } else { "powershell.exe" }.into()
}

#[cfg(not(windows))]
fn default_shell() -> String {
    std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into())
}

/// Apps opened from the macOS Finder get a bare PATH and no locale. A login
/// shell, as in Terminal, reads the user's PATH from the profile files.
fn default_command() -> CommandBuilder {
    if !cfg!(target_os = "macos") {
        return CommandBuilder::new(default_shell());
    }
    let mut command = CommandBuilder::new_default_prog();
    if ["LC_ALL", "LC_CTYPE", "LANG"].iter().all(|name| std::env::var_os(name).is_none()) {
        command.env("LANG", "en_US.UTF-8");
    }
    command
}

fn home() -> Option<std::ffi::OsString> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
}

pub async fn run(
    session: Arc<Session>,
    mut cmds: mpsc::UnboundedReceiver<Cmd>,
    shell: Option<String>,
    cols: u16,
    rows: u16,
    out: DataSink,
) -> Result<Option<u32>> {
    let open = Open::new();
    let pair = native_pty_system().openpty(size(cols, rows))?;
    let mut writer = pair.master.take_writer()?;
    if cfg!(windows) {
        writer.write_all(CURSOR_REPLY)?;
        writer.flush()?;
    }
    let mut command = shell.map_or_else(default_command, CommandBuilder::new);
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    if let Some(dir) = home() {
        command.cwd(dir);
    }
    let mut child = pair.slave.spawn_command(command)?;
    drop(pair.slave);

    let mut killer = child.clone_killer();
    let mut reader = pair.master.try_clone_reader()?;
    let master = pair.master;
    session.emit(Event::Connected);

    let (tx, rx) = mpsc::channel(QUEUE);
    thread::spawn(move || {
        let mut buf = vec![0u8; 64 * 1024];
        let mut first = cfg!(windows);
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 {
                break;
            }
            let mut data = &buf[..n];
            if std::mem::take(&mut first) {
                data = data.strip_prefix(CURSOR_QUERY).unwrap_or(data);
            }
            // Closing a ConPTY can block until its output is read, so keep
            // reading there. Elsewhere, letting go is what hangs up the terminal.
            if !data.is_empty()
                && tx.blocking_send(Bytes::copy_from_slice(data)).is_err()
                && !cfg!(windows)
            {
                break;
            }
        }
    });

    // Owns the master: ConPTY only reports end of output once it is dropped.
    thread::spawn(move || {
        while let Some(cmd) = cmds.blocking_recv() {
            match cmd {
                Cmd::Input(data) => {
                    if writer.write_all(&data).and_then(|_| writer.flush()).is_err() {
                        break;
                    }
                }
                Cmd::Resize { cols, rows } => {
                    let _ = master.resize(size(cols, rows));
                }
                Cmd::Close => break,
            }
        }
        let _ = killer.kill();
        drop(writer);
        drop(master);
        drop(open);
    });

    let (code_tx, code_rx) = tokio::sync::oneshot::channel();
    let waiter = session.clone();
    thread::spawn(move || {
        let code = child.wait().ok().map(|s| s.exit_code());
        waiter.send(Cmd::Close);
        let _ = code_tx.send(code);
    });

    session.pump(rx, out).await;
    Ok(code_rx.await.ok().flatten())
}

#[cfg(test)]
mod tests {
    use super::*;
    use parking_lot::Mutex;

    #[tokio::test]
    async fn shell_echoes_and_reports_exit_code() {
        let (shell, line, expected) = if cfg!(windows) {
            ("cmd.exe", "echo a%OS%b\r", "aWindows_NTb")
        } else {
            ("/bin/sh", "echo a$((1+1))b\r", "a2b")
        };
        let (session, cmds) = Session::new(Arc::new(|_| {}));
        let seen = Arc::new(Mutex::new(String::new()));
        let out: DataSink = {
            let (seen, session) = (seen.clone(), session.clone());
            Arc::new(move |b| {
                session.flow.ack(b.len());
                seen.lock().push_str(&String::from_utf8_lossy(&b));
            })
        };
        let job = tokio::spawn(run(session.clone(), cmds, Some(shell.into()), 80, 24, out));
        tokio::time::sleep(Duration::from_millis(500)).await;
        session.send(Cmd::Input(Bytes::from(line)));
        for _ in 0..100 {
            if seen.lock().contains(expected) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let text = seen.lock().clone();
        assert!(text.contains(expected), "got {text:?}");
        assert!(!text.contains("\x1b[6n"), "got {text:?}");
        session.send(Cmd::Input(Bytes::from_static(b"exit 3\r")));
        let code = tokio::time::timeout(Duration::from_secs(10), job).await;
        assert_eq!(code.expect("shell did not exit").unwrap().unwrap(), Some(3));
    }

    #[tokio::test]
    async fn closing_during_output_releases_the_terminal() {
        let (shell, line) = if cfg!(windows) {
            ("cmd.exe", "for /l %i in (1,1,10000000) do @echo flood\r")
        } else {
            ("/bin/sh", "while :; do echo flood; done\r")
        };
        let (session, cmds) = Session::new(Arc::new(|_| {}));
        let bytes = Arc::new(AtomicUsize::new(0));
        let out: DataSink = {
            let bytes = bytes.clone();
            // Never acknowledged, so output backs up as it does behind a busy UI.
            Arc::new(move |b| {
                bytes.fetch_add(b.len(), Ordering::AcqRel);
            })
        };
        let job = tokio::spawn(run(session.clone(), cmds, Some(shell.into()), 80, 24, out));
        session.send(Cmd::Input(Bytes::from(line)));
        for _ in 0..100 {
            if bytes.load(Ordering::Acquire) > 4096 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(bytes.load(Ordering::Acquire) > 4096, "no flood");
        assert!(OPEN.load(Ordering::Acquire) > 0);
        session.close();
        let closed = tokio::task::spawn_blocking(|| wait_closed(Duration::from_secs(20))).await;
        assert!(closed.unwrap(), "terminal still open");
        let ended = tokio::time::timeout(Duration::from_secs(10), job).await;
        ended.expect("session did not end").unwrap().unwrap();
    }
}
