//! Finds the folder the shell of a session is in, without typing anything into it.

use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use russh::ChannelMsg;
use tokio::time::timeout;

use crate::session::Session;

/// The shell and this command have the same parent, the server process of the connection.
/// Exits with 0 and no output while another program has the terminal, and with 3 where the
/// answer cannot be found. On one line and without single quotes or exclamation marks, so any login shell takes it.
const SCRIPT: &str = concat!(
    "exec 2>/dev/null; cd /proc || exit 3; ",
    "for d in [0-9]*; do ",
    "read -r s < $d/stat || continue; set -- ${s##*) }; ",
    "[ \"$2\" = \"$PPID\" ] || continue; [ \"$5\" = 0 ] && continue; ",
    "[ \"$6\" = \"$3\" ] || { d=$6; c=; read -r c < $d/comm; ",
    "case $c in sh|bash|zsh|fish|dash|ash|ksh|mksh|csh|tcsh) ;; *) exit 0 ;; esac; }; ",
    "cd -P /proc/$d/cwd || exit 0; p=$(pwd -P); [ -d \"$p\" ] && printf %s \"$p\"; exit 0; ",
    "done; exit 3",
);
const LIMIT: usize = 16 * 1024;

/// `None` means the shell is busy. An error means this server cannot tell.
pub async fn find(session: &Session) -> Result<Option<String>> {
    timeout(Duration::from_secs(5), ask(session))
        .await
        .context("The server did not answer.")?
}

async fn ask(session: &Session) -> Result<Option<String>> {
    let handle = session
        .ssh
        .lock()
        .clone()
        .ok_or_else(|| anyhow!("The session is not connected."))?;
    let mut channel = handle.channel_open_session().await?;
    channel.exec(true, format!("exec sh -c '{SCRIPT}'")).await?;
    let mut found = Vec::new();
    let mut code = None;
    while let Some(msg) = channel.wait().await {
        match msg {
            ChannelMsg::Data { data } => {
                found.extend_from_slice(&data);
                if found.len() > LIMIT {
                    bail!("The answer is too long.");
                }
            }
            ChannelMsg::ExitStatus { exit_status } => code = Some(exit_status),
            ChannelMsg::Failure => bail!("The server does not run commands."),
            _ => {}
        }
    }
    if code != Some(0) {
        bail!("The server cannot tell the folder of the shell.");
    }
    let found = String::from_utf8(found)?;
    Ok(found.starts_with('/').then_some(found))
}

#[cfg(test)]
mod tests {
    use super::SCRIPT;

    #[test]
    fn script_survives_quoting_by_any_login_shell() {
        assert!(!SCRIPT.contains(['\'', '\n', '!']));
    }
}
