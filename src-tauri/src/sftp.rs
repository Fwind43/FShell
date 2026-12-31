//! Remote files over the SSH connection a terminal already has.

use std::collections::HashSet;
use std::ffi::OsString;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use futures_util::{stream, StreamExt};
use parking_lot::Mutex;
use russh::ChannelMsg;
use russh_sftp::client::error::Error;
use russh_sftp::client::{Config, SftpSession};
use russh_sftp::protocol::FileAttributes;
use serde::Serialize;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::watch;
use tokio::task::JoinSet;

use crate::session::Session;

const CHUNK: usize = 256 * 1024;
const REPORT_EVERY: Duration = Duration::from_millis(100);
const PART: &str = ".fshell-part";
/// The most text the editor opens.
const EDIT_LIMIT: u64 = 2 * 1024 * 1024;
/// How many files or folders of a tree are worked on at once.
const PARALLEL: usize = 8;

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

/// Reads a file for the editor. Only what can be written back unchanged is accepted.
pub async fn read_text(sftp: &SftpSession, path: &str) -> Result<String> {
    // Opening a pipe or a device could wait forever.
    let kind = sftp.metadata(path).await?.permissions.unwrap_or(0) & 0o170000;
    if kind != 0 && kind != 0o100000 {
        bail!("{path} is not a file.");
    }
    let mut bytes = Vec::new();
    let file = sftp.open(path).await?;
    file.take(EDIT_LIMIT + 1).read_to_end(&mut bytes).await?;
    if bytes.len() as u64 > EDIT_LIMIT {
        bail!("{path} is larger than 2 MB. Download it to edit it.");
    }
    if bytes.contains(&0) {
        bail!("{path} is not a text file.");
    }
    String::from_utf8(bytes)
        .map_err(|_| anyhow!("{path} is not UTF-8 text. Download it to edit it."))
}

/// Saves a file from the editor. With `before`, it must still hold that text.
pub async fn write_text(
    sftp: &SftpSession,
    path: &str,
    before: Option<&str>,
    text: &str,
) -> Result<()> {
    if let Some(before) = before {
        if !sftp.try_exists(path).await? || read_text(sftp, path).await? != before {
            bail!("{path} changed on the server since it was opened.");
        }
    }
    let Ok(meta) = sftp.metadata(path).await else {
        return write_all(sftp.create(path).await?, text).await;
    };
    // Replace what a link points to, not the link itself.
    let target = sftp
        .canonicalize(path)
        .await?
        .into_string()
        .map_err(|_| anyhow!("The file name is not UTF-8"))?;
    let part = format!("{target}{PART}");
    if let Ok(file) = sftp.create(&part).await {
        if keep_owner(sftp, &part, &meta).await.is_ok() {
            if let Err(error) = write_all(file, text).await {
                let _ = sftp.remove_file(&part).await;
                return Err(error);
            }
            if matches!(sftp.posix_rename(&part, &target).await, Ok(true)) {
                return Ok(());
            }
        }
        let _ = sftp.remove_file(&part).await;
    }
    // The folder is read-only, or a new file would get another owner.
    write_all(sftp.create(&target).await?, text).await
}

async fn write_all(mut file: impl AsyncWrite + Unpin, text: &str) -> Result<()> {
    file.write_all(text.as_bytes()).await?;
    file.shutdown().await?;
    Ok(())
}

/// Gives a new file the owner and mode of the one it replaces.
async fn keep_owner(sftp: &SftpSession, part: &str, old: &FileAttributes) -> Result<()> {
    let new = sftp.metadata(part).await?;
    if (new.uid, new.gid) != (old.uid, old.gid) {
        let mut attrs = FileAttributes::empty();
        attrs.uid = old.uid;
        attrs.gid = old.gid;
        sftp.set_metadata(part, attrs).await?;
    }
    if let Some(mode) = old.permissions {
        let mut attrs = FileAttributes::empty();
        attrs.permissions = Some(mode & 0o7777);
        sftp.set_metadata(part, attrs).await?;
    }
    Ok(())
}

/// What copying a folder involves, found before anything is written.
struct Tree<D> {
    /// Folders to create, parents before children.
    levels: Vec<Vec<D>>,
    files: Vec<Item>,
    /// What cannot be copied, and why.
    skipped: Vec<String>,
}

struct Item {
    remote: String,
    local: PathBuf,
    size: u64,
}

fn remote_join(dir: &str, name: &str) -> String {
    format!("{}/{name}", dir.trim_end_matches('/'))
}

/// The local name for a remote file. The server chooses remote names, so one
/// must never lead out of the destination folder.
fn local_name(raw: &str, windows: bool) -> Option<String> {
    if raw.is_empty() || raw == "." || raw == ".." || raw.contains(['/', '\0']) {
        return None;
    }
    if !windows {
        return Some(raw.to_owned());
    }
    let mut name: String = raw
        .chars()
        .map(|c| if c.is_control() || "<>:\"\\|?*".contains(c) { '_' } else { c })
        .collect();
    let kept = name.trim_end_matches(['.', ' ']).len();
    let tail = name.len() - kept;
    name.truncate(kept);
    name.push_str(&"_".repeat(tail));
    let stem = name.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let numbered = stem.len() == 4
        && (stem.starts_with("COM") || stem.starts_with("LPT"))
        && stem.ends_with(|c: char| c.is_ascii_digit());
    if numbered || ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str()) {
        name.insert(0, '_');
    }
    Some(name)
}

async fn remote_tree(sftp: &SftpSession, remote: &str, local: &Path) -> Result<Tree<PathBuf>> {
    let mut tree = Tree { levels: vec![vec![local.to_owned()]], files: Vec::new(), skipped: Vec::new() };
    let mut taken = HashSet::new();
    let mut level = vec![(remote.to_owned(), local.to_owned())];
    let mut top = true;
    while !level.is_empty() {
        let listed: Vec<_> = stream::iter(std::mem::take(&mut level))
            .map(|(from, to)| async move {
                let items = sftp.read_dir(from.as_str()).await;
                (from, to, items)
            })
            .buffered(PARALLEL)
            .collect()
            .await;
        let mut dirs = Vec::new();
        for (from, to, items) in listed {
            let items = match items {
                Ok(items) => items,
                Err(error) if top => return Err(error.into()),
                Err(error) => {
                    tree.skipped.push(format!("{from}: {error}"));
                    continue;
                }
            };
            for item in items {
                let raw = item.file_name();
                if raw.as_bytes() == b"." || raw.as_bytes() == b".." {
                    continue;
                }
                let shown = remote_join(&from, &raw.to_string_lossy());
                let Some(name) = raw.to_str().ok().and_then(|raw| local_name(raw, cfg!(windows))) else {
                    tree.skipped.push(format!("{shown}: the name cannot be used here"));
                    continue;
                };
                let target = to.join(name);
                let mut meta = item.metadata();
                if meta.is_symlink() {
                    match sftp.metadata(shown.as_str()).await {
                        Ok(found) if !found.is_dir() => meta = found,
                        // Following folder links could loop forever.
                        Ok(_) => {
                            tree.skipped.push(format!("{shown}: link to a folder"));
                            continue;
                        }
                        Err(error) => {
                            tree.skipped.push(format!("{shown}: {error}"));
                            continue;
                        }
                    }
                }
                // Opening a pipe or a device could block forever.
                if !meta.is_dir() && !meta.file_type().is_file() {
                    tree.skipped.push(format!("{shown}: not a regular file"));
                    continue;
                }
                // Two remote names can be one local name, such as "A" and "a".
                let key = target.to_string_lossy().into_owned();
                let key = if cfg!(any(windows, target_os = "macos")) { key.to_lowercase() } else { key };
                if !taken.insert(key) {
                    tree.skipped.push(format!("{shown}: another file has the same name here"));
                    continue;
                }
                if meta.is_dir() {
                    dirs.push(target.clone());
                    level.push((shown, target));
                } else {
                    tree.files.push(Item { remote: shown, local: target, size: meta.size.unwrap_or(0) });
                }
            }
        }
        tree.levels.push(dirs);
        top = false;
    }
    Ok(tree)
}

fn local_tree(local: &Path, remote: &str) -> Result<Tree<String>> {
    let mut tree = Tree { levels: vec![vec![remote.to_owned()]], files: Vec::new(), skipped: Vec::new() };
    let mut level = vec![(local.to_owned(), remote.to_owned())];
    let mut top = true;
    while !level.is_empty() {
        let mut dirs = Vec::new();
        for (from, to) in std::mem::take(&mut level) {
            let items = match std::fs::read_dir(&from).and_then(|items| items.collect::<std::io::Result<Vec<_>>>()) {
                Ok(items) => items,
                Err(error) if top => return Err(error.into()),
                Err(error) => {
                    tree.skipped.push(format!("{}: {error}", from.display()));
                    continue;
                }
            };
            for item in items {
                let path = item.path();
                let name = item.file_name();
                let Some(name) = name.to_str() else {
                    tree.skipped.push(format!("{}: the name is not valid Unicode", path.display()));
                    continue;
                };
                let target = remote_join(&to, name);
                let found = item.file_type().and_then(|kind| Ok((kind.is_symlink(), std::fs::metadata(&path)?)));
                match found {
                    Err(error) => tree.skipped.push(format!("{}: {error}", path.display())),
                    // Following folder links could loop forever.
                    Ok((true, meta)) if meta.is_dir() => {
                        tree.skipped.push(format!("{}: link to a folder", path.display()));
                    }
                    Ok((_, meta)) if meta.is_dir() => {
                        dirs.push(target.clone());
                        level.push((path, target));
                    }
                    Ok((_, meta)) if meta.is_file() => {
                        tree.files.push(Item { remote: target, local: path, size: meta.len() });
                    }
                    Ok(_) => tree.skipped.push(format!("{}: not a regular file", path.display())),
                }
            }
        }
        tree.levels.push(dirs);
        top = false;
    }
    Ok(tree)
}

/// Copies the files of a tree. One that fails is noted and the rest go on.
async fn copy_files(
    sftp: &SftpSession,
    files: Vec<Item>,
    up: bool,
    overwrite: bool,
    cancel: impl Future<Output = ()>,
    progress: &(impl Fn(u64, u64) + Sync),
) -> Result<Vec<String>> {
    let total = files.iter().map(|file| file.size).sum();
    let sum = AtomicU64::new(0);
    let reported = Mutex::new(Instant::now());
    let (stop, stopped) = watch::channel(false);
    let (sum, reported, stopped) = (&sum, &reported, &stopped);
    progress(0, total);
    let jobs = stream::iter(files)
        .map(|file| async move {
            if *stopped.borrow() {
                return None;
            }
            let mut stopped = stopped.clone();
            let cancel = async move {
                let _ = stopped.wait_for(|stop| *stop).await;
            };
            let last = AtomicU64::new(0);
            let report = |done: u64, _: u64| {
                let all = sum.fetch_add(done - last.swap(done, Ordering::Relaxed), Ordering::Relaxed);
                let mut reported = reported.lock();
                if reported.elapsed() >= REPORT_EVERY {
                    *reported = Instant::now();
                    progress(all, total);
                }
            };
            let result = if up {
                upload(sftp, &file.local, &file.remote, overwrite, cancel, report).await
            } else {
                download(sftp, &file.remote, &file.local, overwrite, cancel, report).await
            };
            result.err().map(|error| format!("{}: {error:#}", file.remote))
        })
        .buffer_unordered(PARALLEL);
    tokio::pin!(jobs, cancel);
    let mut cancelled = false;
    let mut failed = Vec::new();
    loop {
        tokio::select! {
            _ = &mut cancel, if !cancelled => {
                // Files under way still have to remove their partial copies.
                cancelled = true;
                stop.send_replace(true);
            }
            next = jobs.next() => match next {
                Some(failure) => failed.extend(failure),
                None => break,
            }
        }
    }
    if cancelled {
        bail!("Cancelled.");
    }
    progress(sum.load(Ordering::Relaxed), total);
    Ok(failed)
}

/// Downloads a folder. With `overwrite` it merges into one that is already there.
/// Returns what could not be copied.
pub async fn download_dir(
    sftp: &SftpSession,
    remote: &str,
    local: &Path,
    overwrite: bool,
    cancel: impl Future<Output = ()>,
    progress: impl Fn(u64, u64) + Sync,
) -> Result<Vec<String>> {
    tokio::pin!(cancel);
    let prepare = async {
        if !overwrite && tokio::fs::try_exists(local).await? {
            bail!("The folder {} already exists.", local.display());
        }
        let tree = remote_tree(sftp, remote, local).await?;
        for dir in tree.levels.iter().flatten() {
            tokio::fs::create_dir_all(dir)
                .await
                .with_context(|| format!("Cannot create {}", dir.display()))?;
        }
        Ok(tree)
    };
    let tree = tokio::select! {
        tree = prepare => tree?,
        _ = &mut cancel => bail!("Cancelled."),
    };
    let mut skipped = tree.skipped;
    skipped.extend(copy_files(sftp, tree.files, false, overwrite, cancel, &progress).await?);
    Ok(skipped)
}

/// Uploads a folder, with the same rules as `download_dir`.
pub async fn upload_dir(
    sftp: &SftpSession,
    local: &Path,
    remote: &str,
    overwrite: bool,
    cancel: impl Future<Output = ()>,
    progress: impl Fn(u64, u64) + Sync,
) -> Result<Vec<String>> {
    tokio::pin!(cancel);
    let prepare = async {
        if !overwrite && sftp.symlink_metadata(remote).await.is_ok() {
            bail!("The folder {remote} already exists.");
        }
        let (from, to) = (local.to_owned(), remote.to_owned());
        let mut tree = tokio::task::spawn_blocking(move || local_tree(&from, &to)).await??;
        for level in std::mem::take(&mut tree.levels) {
            let made: Vec<Result<()>> = stream::iter(level)
                .map(|dir| async move {
                    let Err(error) = sftp.create_dir(dir.as_str()).await else {
                        return Ok(());
                    };
                    // When merging, the folder may well be there.
                    match sftp.metadata(dir.as_str()).await {
                        Ok(meta) if meta.is_dir() => Ok(()),
                        _ => Err(anyhow!("Cannot create {dir}: {error}")),
                    }
                })
                .buffer_unordered(PARALLEL)
                .collect()
                .await;
            made.into_iter().collect::<Result<()>>()?;
        }
        Ok(tree)
    };
    let tree = tokio::select! {
        tree = prepare => tree?,
        _ = &mut cancel => bail!("Cancelled."),
    };
    let mut skipped = tree.skipped;
    skipped.extend(copy_files(sftp, tree.files, true, overwrite, cancel, &progress).await?);
    Ok(skipped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_names_stay_inside_the_destination() {
        for bad in ["", ".", "..", "../x", "/etc/passwd", "a/b", "a\0b"] {
            assert_eq!(local_name(bad, true), None);
            assert_eq!(local_name(bad, false), None);
        }
        assert_eq!(local_name(r"..\..\evil", true).unwrap(), ".._.._evil");
        assert_eq!(local_name("C:x", true).unwrap(), "C_x");
        assert_eq!(local_name("nul.txt", true).unwrap(), "_nul.txt");
        assert_eq!(local_name("com1", true).unwrap(), "_com1");
        assert_eq!(local_name("end. .", true).unwrap(), "end___");
        assert_eq!(local_name("a:b", false).unwrap(), "a:b");
        assert_eq!(local_name("中 文.txt", true).unwrap(), "中 文.txt");
    }

    #[test]
    fn local_tree_lists_parents_first_and_keeps_empty_folders() {
        let root = std::env::temp_dir().join(format!("fshell-tree-{}", std::process::id()));
        std::fs::create_dir_all(root.join("a/b")).unwrap();
        std::fs::create_dir_all(root.join("empty")).unwrap();
        std::fs::write(root.join("a/b/f"), b"123").unwrap();
        let tree = local_tree(&root, "/r/");
        std::fs::remove_dir_all(&root).unwrap();
        let mut tree = tree.unwrap();
        tree.levels[1].sort();
        assert_eq!(tree.levels[1], ["/r/a", "/r/empty"]);
        assert_eq!(tree.levels[2], ["/r/a/b"]);
        assert_eq!((tree.files[0].remote.as_str(), tree.files[0].size), ("/r/a/b/f", 3));
        assert!(tree.skipped.is_empty());
    }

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
