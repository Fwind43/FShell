//! Local shells through the platform PTY (ConPTY on Windows).

use std::io::{Read, Write};
use std::sync::Arc;
use std::thread;

use anyhow::Result;
use bytes::Bytes;
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use tokio::sync::mpsc;

use crate::session::{Cmd, DataSink, Event, Session, QUEUE};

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
    let pair = native_pty_system().openpty(size(cols, rows))?;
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
    let mut writer = pair.master.take_writer()?;
    let master = pair.master;
    session.emit(Event::Connected);

    let (tx, rx) = mpsc::channel(QUEUE);
    thread::spawn(move || {
        let mut buf = vec![0u8; 64 * 1024];
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 || tx.blocking_send(Bytes::copy_from_slice(&buf[..n])).is_err() {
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
    use std::time::Duration;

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
                let text = String::from_utf8_lossy(&b).into_owned();
                // ConPTY may wait for the terminal to report its cursor.
                if text.contains("\x1b[6n") {
                    session.send(Cmd::Input(Bytes::from_static(b"\x1b[1;1R")));
                }
                seen.lock().push_str(&text);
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
        assert!(seen.lock().contains(expected), "got {:?}", seen.lock());
        session.send(Cmd::Input(Bytes::from_static(b"exit 3\r")));
        let code = tokio::time::timeout(Duration::from_secs(10), job).await;
        assert_eq!(code.expect("shell did not exit").unwrap().unwrap(), Some(3));
    }
}
