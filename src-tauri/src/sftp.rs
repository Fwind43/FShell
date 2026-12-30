//! Remote files over the SSH connection a terminal already has.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use russh::ChannelMsg;
use russh_sftp::client::error::Error;
use russh_sftp::client::{Config, SftpSession};
use russh_sftp::protocol::FileAttributes;
use serde::Serialize;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::task::JoinSet;

use crate::session::Session;

const CHUNK: usize = 256 * 1024;
const REPORT_EVERY: Duration = Duration::from_millis(100);
const PART: &str = ".fshell-part";

#[derive(Serialize)]
pub struct Entry {
    name: String,
    dir: bool,
    link: bool,
    size: u64,
    mtime: Option<u32>,
    mode: Option<u32>,
    /// False when the name is not UTF-8, so the UI cannot refer to it safely.
    usable: bool,
}

#[derive(Serialize)]
pub struct Listing {
    path: String,
    entries: Vec<Entry>,
}

/// Returns the session's SFTP channel, opening it on first use.
pub async fn open(session: &Session) -> Result<Arc<SftpSession>> {
    let mut slot = session.sftp.lock().await;
    if let Some(sftp) = slot.as_ref() {
        // The server may end this channel while the terminal lives on.
        let probe = sftp.canonicalize(".").await;
        if !matches!(probe, Err(Error::UnexpectedBehavior(_) | Error::IO(_))) {
            return Ok(sftp.clone());
        }
        *slot = None;
    }
    let handle = session
        .ssh
        .lock()
        .clone()
        .ok_or_else(|| anyhow!("The session is not connected."))?;
    let mut channel = handle.channel_open_session().await?;
    channel.request_subsystem(true, "sftp").await?;
    // The call above only sends the request. Without SFTP nobody would answer later.
    loop {
        match channel.wait().await {
            Some(ChannelMsg::Success) => break,
            Some(ChannelMsg::Failure | ChannelMsg::Eof | ChannelMsg::Close) | None => {
                bail!("The server does not offer SFTP.")
            }
            Some(_) => {}
        }
    }
    let config = Config {
        max_concurrent_reads: 64,
        max_concurrent_writes: 64,
        request_timeout_secs: 60,
        ..Config::default()
    };
    let sftp = SftpSession::new_with_config(channel.into_stream(), config)
        .await
        .context("SFTP did not start")?;
    let sftp = Arc::new(sftp);
    *slot = Some(sftp.clone());
    Ok(sftp)
}

/// Lists a directory. An empty path means the home directory.
pub async fn list(sftp: &Arc<SftpSession>, path: &str) -> Result<Listing> {
    let path = sftp
        .canonicalize(if path.is_empty() { "." } else { path })
        .await?;
    let mut entries = Vec::new();
    let mut links = JoinSet::new();
    for item in sftp.read_dir(&path).await? {
        let raw = item.file_name();
        if raw.as_bytes() == b"." || raw.as_bytes() == b".." {
            continue;
        }
        let meta = item.metadata();
        if meta.is_symlink() {
            let (sftp, target, index) = (sftp.clone(), item.path(), entries.len());
            links.spawn(async move { (index, sftp.metadata(target).await) });
        }
        entries.push(Entry {
            name: raw.to_string_lossy().into_owned(),
            dir: meta.is_dir(),
            link: meta.is_symlink(),
            size: meta.size.unwrap_or(0),
            mtime: meta.mtime,
            mode: meta.permissions,
            usable: raw.to_str().is_ok(),
        });
    }
    // A link shows as whatever it points to. Broken links keep their own data.
    while let Some(done) = links.join_next().await {
        if let (index, Ok(meta)) = done? {
            entries[index].dir = meta.is_dir();
            entries[index].size = meta.size.unwrap_or(0);
        }
    }
    let path = path
        .to_str()
        .context("The directory name is not UTF-8")?
        .to_owned();
    Ok(Listing { path, entries })
}

/// Deletes a file or a whole directory. Links are removed, never followed.
pub async fn remove(sftp: &SftpSession, path: &str) -> Result<()> {
    if !sftp.symlink_metadata(path).await?.is_dir() {
        return Ok(sftp.remove_file(path).await?);
    }
    let mut dirs = vec![path.into()];
    let mut next = 0;
    while next < dirs.len() {
        for item in sftp.read_dir(&dirs[next]).await? {
            let raw = item.file_name();
            if raw.as_bytes() == b"." || raw.as_bytes() == b".." {
                continue;
            }
            if item.file_type().is_dir() {
                dirs.push(item.path());
            } else {
                sftp.remove_file(item.path()).await?;
            }
        }
        next += 1;
    }
    // Parents were found before their children.
    for dir in dirs.iter().rev() {
        sftp.remove_dir(dir).await?;
    }
    Ok(())
}

/// Renames without replacing anything that is already there.
pub async fn rename(sftp: &SftpSession, from: &str, to: &str) -> Result<()> {
    if sftp.symlink_metadata(to).await.is_ok() {
        bail!("{to} already exists.");
    }
    Ok(sftp.rename(from, to).await?)
}

async fn copy(
    from: &mut (impl AsyncRead + Unpin),
    to: &mut (impl AsyncWrite + Unpin),
    total: u64,
    progress: &(impl Fn(u64, u64) + Sync),
) -> Result<u64> {
    let mut buf = vec![0; CHUNK];
    let mut done = 0;
    let mut reported = Instant::now();
    progress(0, total);
    loop {
        let n = from.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        to.write_all(&buf[..n]).await?;
        done += n as u64;
        if reported.elapsed() >= REPORT_EVERY {
            reported = Instant::now();
            progress(done, total);
        }
    }
    to.flush().await?;
    if done < total {
        bail!("The file ended early, after {done} of {total} bytes.");
    }
    progress(done, total);
    Ok(done)
}

fn local_part(path: &Path) -> Result<PathBuf> {
    let mut name = OsString::from(path.file_name().context("Not a file path")?);
    name.push(PART);
    Ok(path.with_file_name(name))
}

/// Downloads next to the destination first, so a failure never leaves a
/// half-written file under the real name.
pub async fn download(
    sftp: &SftpSession,
    remote: &str,
    local: &Path,
    overwrite: bool,
    cancel: impl std::future::Future<Output = ()>,
    progress: impl Fn(u64, u64) + Sync,
) -> Result<()> {
    if !overwrite && tokio::fs::try_exists(local).await? {
        bail!("{} already exists.", local.display());
    }
    let part = local_part(local)?;
    let work = async {
        let total = sftp.metadata(remote).await?.size.unwrap_or(0);
        let mut from = sftp.open(remote).await?;
        let mut to = tokio::fs::File::create(&part).await?;
        copy(&mut from, &mut to, total, &progress).await?;
        drop(to);
        tokio::fs::rename(&part, local).await?;
        Ok(())
    };
    let result = tokio::select! {
        result = work => result,
        _ = cancel => Err(anyhow!("Cancelled.")),
    };
    if result.is_err() {
        let _ = tokio::fs::remove_file(&part).await;
    }
    result
}

/// Uploads under a temporary name, then swaps it in.
pub async fn upload(
    sftp: &SftpSession,
    local: &Path,
    remote: &str,
    overwrite: bool,
    cancel: impl std::future::Future<Output = ()>,
    progress: impl Fn(u64, u64) + Sync,
) -> Result<()> {
    let existing = sftp.metadata(remote).await.ok();
    if existing.is_some() && !overwrite {
        bail!("{remote} already exists.");
    }
    if existing.as_ref().is_some_and(|m| m.is_dir()) {
        bail!("{remote} is a directory.");
    }
    // Replace what a link points to, not the link itself.
    let target = match existing {
        Some(_) => sftp
            .canonicalize(remote)
            .await?
            .into_string()
            .map_err(|_| anyhow!("The file name is not UTF-8"))?,
        None => remote.to_owned(),
    };
    let part = format!("{target}{PART}");
    let work = async {
        let mut from = tokio::fs::File::open(local).await?;
        let meta = from.metadata().await?;
        if !meta.is_file() {
            bail!("{} is not a file.", local.display());
        }
        let mut to = sftp.create(&part).await?;
        copy(&mut from, &mut to, meta.len(), &progress).await?;
        to.shutdown().await?;
        if let Some(mode) = existing.as_ref().and_then(|m| m.permissions) {
            let mut attrs = FileAttributes::empty();
            attrs.permissions = Some(mode & 0o7777);
            sftp.set_metadata(&part, attrs).await?;
        }
        if existing.is_none() {
            sftp.rename(&part, &target).await?;
        } else if !sftp.posix_rename(&part, &target).await? {
            // Plain SFTP rename refuses to replace a file.
            sftp.remove_file(&target).await?;
            sftp.rename(&part, &target)
                .await
                .with_context(|| format!("The upload was kept as {part}"))?;
        }
        Ok(())
    };
    tokio::select! {
        result = work => {
            // Keep the data if the old file is already gone.
            if result.is_err() && (existing.is_none() || sftp.metadata(&target).await.is_ok()) {
                let _ = sftp.remove_file(&part).await;
            }
            result
        }
        _ = cancel => {
            if existing.is_none() || sftp.metadata(&target).await.is_ok() {
                let _ = sftp.remove_file(&part).await;
            }
            Err(anyhow!("Cancelled."))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn part_file_stays_beside_its_target() {
        let part = local_part(Path::new("dir/a.tar.gz")).unwrap();
        assert_eq!(part, Path::new("dir/a.tar.gz.fshell-part"));
        assert!(local_part(Path::new("..")).is_err());
    }

    #[tokio::test]
    async fn copy_moves_everything_and_detects_truncation() {
        let data: Vec<u8> = (0..CHUNK * 2 + 7).map(|i| i as u8).collect();
        let total = data.len() as u64;
        let mut out = Vec::new();
        let done = copy(&mut &data[..], &mut out, total, &|_, _| {}).await.unwrap();
        assert_eq!(done, total);
        assert_eq!(out, data);

        let short = copy(&mut &data[..], &mut Vec::new(), total + 1, &|_, _| {}).await;
        assert!(short.is_err());
    }
}
