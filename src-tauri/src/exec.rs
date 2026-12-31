//! Runs a short script on the server of a session, beside its shell.

use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use russh::ChannelMsg;
use tokio::time::timeout;

use crate::session::Session;

const LIMIT: usize = 16 * 1024;

/// Gives the exit code and the output. The script must be on one line and without single
/// quotes or exclamation marks, so any login shell takes it.
pub async fn run(session: &Session, script: &str) -> Result<(Option<u32>, String)> {
    timeout(Duration::from_secs(5), ask(session, script))
        .await
        .context("The server did not answer.")?
}

async fn ask(session: &Session, script: &str) -> Result<(Option<u32>, String)> {
    let handle = session
        .ssh
        .lock()
        .clone()
        .ok_or_else(|| anyhow!("The session is not connected."))?;
    let mut channel = handle.channel_open_session().await?;
    channel.exec(true, format!("exec sh -c '{script}'")).await?;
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
    Ok((code, String::from_utf8(found)?))
}
