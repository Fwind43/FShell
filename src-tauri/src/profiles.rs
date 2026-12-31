//! Saved SSH, Telnet and serial sessions. Passwords live in the system credential store, never in the file.

use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::forward::Forward;
use crate::serial::SerialOptions;
use crate::ssh::{same_route, Jump, Learned, SshOptions};
use crate::store::JsonFile;

#[cfg(not(target_os = "android"))]
use keyring as credentials;
#[cfg(target_os = "android")]
use keyring_core as credentials;

const SERVICE: &str = "FShell";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub group: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    #[serde(default)]
    pub key_path: Option<String>,
    #[serde(default)]
    pub x11: bool,
    #[serde(default)]
    pub has_password: bool,
    /// The passphrase of `key_path` is stored too.
    #[serde(default)]
    pub has_passphrase: bool,
    /// Set for serial sessions, which leave the SSH fields empty.
    #[serde(default)]
    pub serial: Option<SerialOptions>,
    /// Telnet sessions use only `host` and `port`.
    #[serde(default)]
    pub telnet: bool,
    /// Remote desktop sessions use the address, the user and the jump hosts.
    #[serde(default)]
    pub rdp: bool,
    #[serde(default)]
    pub vnc: bool,
    /// Opened on every connection. Once saved, only `set_forwards` changes them.
    #[serde(default)]
    pub forwards: Vec<Forward>,
    /// Passed through in this order on the way to `host`.
    #[serde(default)]
    pub jumps: Vec<Jump>,
}

pub struct Profiles(JsonFile<Vec<Profile>>);

#[cfg(not(target_os = "android"))]
fn entry(id: &str) -> Result<credentials::Entry> {
    credentials::Entry::new(SERVICE, id).context("Cannot open the system credential store")
}

/// Android has no default store, so the first use installs one backed by its Keystore.
#[cfg(target_os = "android")]
fn entry(id: &str) -> Result<credentials::Entry> {
    static INSTALL: parking_lot::Mutex<()> = parking_lot::Mutex::new(());
    {
        let _guard = INSTALL.lock();
        if credentials::get_default_store().is_none() {
            let store = android_native_keyring_store::Store::new()
                .context("Cannot open the system credential store")?;
            credentials::set_default_store(store);
        }
    }
    credentials::Entry::new(SERVICE, id).context("Cannot open the system credential store")
}

/// Where the passphrase of a session's private key is stored.
fn key_entry(id: &str) -> String {
    format!("{id}:key")
}

/// Where the password of a jump host is stored. It belongs to that address only.
fn jump_entry(id: &str, jump: &Jump) -> String {
    format!("{id}:jump:{}", jump.place())
}

fn store(id: &str, secret: &str) -> Result<()> {
    entry(id)?
        .set_password(secret)
        .context("Cannot save the password")
}

fn read(id: &str) -> Result<Option<String>> {
    match entry(id)?.get_password() {
        Ok(secret) => Ok(Some(secret)),
        Err(credentials::Error::NoEntry) => Ok(None),
        Err(e) => Err(e).context("Cannot read the saved password"),
    }
}

fn erase(id: &str) -> Result<()> {
    match entry(id)?.delete_credential() {
        Ok(()) | Err(credentials::Error::NoEntry) => Ok(()),
        Err(e) => Err(e).context("Cannot remove the saved password"),
    }
}

/// Erases the secrets of `old` that `kept` no longer claims.
fn forget_jumps(id: &str, old: &[Jump], kept: &[Jump]) -> Result<()> {
    for jump in old {
        let same = || kept.iter().filter(|k| k.place() == jump.place());
        let entry = jump_entry(id, jump);
        if jump.has_password && !same().any(|k| k.has_password) {
            erase(&entry)?;
        }
        if jump.has_passphrase && !same().any(|k| k.has_passphrase) {
            erase(&key_entry(&entry))?;
        }
    }
    Ok(())
}

impl Profiles {
    pub fn load(path: PathBuf) -> Result<Self> {
        Ok(Self(JsonFile::load(path)?))
    }

    pub fn list(&self) -> Vec<Profile> {
        self.0.read(Clone::clone)
    }

    /// `None` keeps the stored password, an empty one removes it and the key passphrase.
    pub fn save(&self, mut profile: Profile, password: Option<String>) -> Result<()> {
        profile.has_password = match password.as_deref() {
            None => self
                .0
                .read(|all| all.iter().any(|p| p.id == profile.id && p.has_password)),
            Some("") => {
                erase(&profile.id)?;
                false
            }
            Some(password) => {
                store(&profile.id, password)?;
                true
            }
        };
        let old_key = self.0.read(|all| {
            let old = all.iter().find(|p| p.id == profile.id && p.has_passphrase);
            old.map(|p| p.key_path.clone())
        });
        profile.has_passphrase =
            old_key.as_ref() == Some(&profile.key_path) && password.as_deref() != Some("");
        if old_key.is_some() && !profile.has_passphrase {
            erase(&key_entry(&profile.id))?;
        }
        let old_jumps = self.jumps(&profile.id);
        let same_user = self
            .0
            .read(|all| all.iter().any(|p| p.id == profile.id && p.user == profile.user));
        for jump in &mut profile.jumps {
            let place = jump.place();
            let old = old_jumps
                .iter()
                .filter(|old| same_user || !old.user.is_empty())
                .find(|old| old.place() == place && password.as_deref() != Some(""));
            jump.has_password = old.is_some_and(|old| old.has_password);
            jump.has_passphrase =
                old.is_some_and(|old| old.has_passphrase && old.key_path == jump.key_path);
        }
        forget_jumps(&profile.id, &old_jumps, &profile.jumps)?;
        // A new session keeps what it was sent with, so a duplicate has them too.
        if self.0.read(|all| all.iter().any(|p| p.id == profile.id)) {
            profile.forwards = self.forwards(&profile.id);
        }
        self.0
            .update(|all| match all.iter_mut().find(|p| p.id == profile.id) {
                Some(old) => *old = profile,
                None => all.push(profile),
            })
    }

    /// Adds the sessions that are not saved yet, in one write. Returns how many that were.
    pub fn import(&self, found: Vec<Profile>) -> Result<usize> {
        let mut added = 0;
        self.0.update(|all| {
            for new in found {
                // The user may have been filled in since an earlier import.
                let same = |old: &Profile| {
                    (&old.name, &old.group, &old.host, old.port)
                        == (&new.name, &new.group, &new.host, new.port)
                        && (new.user.is_empty() || old.user == new.user)
                        && old.telnet == new.telnet
                        && old.rdp == new.rdp
                        && old.vnc == new.vnc
                        && old.serial.as_ref().map(|s| &s.path)
                            == new.serial.as_ref().map(|s| &s.path)
                };
                if !all.iter().any(same) {
                    all.push(new);
                    added += 1;
                }
            }
        })?;
        Ok(added)
    }

    pub fn forwards(&self, id: &str) -> Vec<Forward> {
        self.0.read(|all| {
            let found = all.iter().find(|p| p.id == id);
            found.map(|p| p.forwards.clone()).unwrap_or_default()
        })
    }

    pub fn set_forwards(&self, id: &str, forwards: Vec<Forward>) -> Result<()> {
        if !self.0.read(|all| all.iter().any(|p| p.id == id)) {
            bail!("This session is no longer saved.");
        }
        self.0.update(|all| {
            if let Some(profile) = all.iter_mut().find(|p| p.id == id) {
                profile.forwards = forwards;
            }
        })
    }

    pub fn delete(&self, id: &str) -> Result<()> {
        if self.0.read(|all| all.iter().any(|p| p.id == id && p.has_password)) {
            erase(id)?;
        }
        if self
            .0
            .read(|all| all.iter().any(|p| p.id == id && p.has_passphrase))
        {
            erase(&key_entry(id))?;
        }
        forget_jumps(id, &self.jumps(id), &[])?;
        self.0.update(|all| all.retain(|p| p.id != id))
    }

    fn holds_password_for(&self, id: &str, to: &SshOptions) -> bool {
        self.0.read(|all| {
            all.iter().any(|p| {
                p.id == id
                    && p.has_password
                && p.rdp == to.rdp
                && p.vnc == to.vnc
                    && p.host == to.host
                    && p.port == to.port
                    && p.user == to.user
                    && same_route(&p.jumps, &to.jumps)
            })
        })
    }

    /// Released only for the exact destination it was saved with.
    pub fn password(&self, id: &str, to: &SshOptions) -> Result<Option<String>> {
        if !self.holds_password_for(id, to) {
            return Ok(None);
        }
        read(id)
    }

    /// Released only for the key file it unlocks.
    pub fn passphrase(&self, id: &str, to: &SshOptions) -> Result<Option<String>> {
        let held = self.0.read(|all| {
            all.iter()
                .any(|p| p.id == id && p.has_passphrase && p.key_path == to.key_path)
        });
        if held {
            read(&key_entry(id))
        } else {
            Ok(None)
        }
    }

    fn jumps(&self, id: &str) -> Vec<Jump> {
        self.0.read(|all| {
            let saved = all.iter().find(|p| p.id == id);
            saved.map(|p| p.jumps.clone()).unwrap_or_default()
        })
    }

    /// The secrets of the jump hosts, in their order. Released only for the saved way.
    pub fn jump_secrets(&self, id: &str, to: &SshOptions) -> Result<Vec<Learned>> {
        let saved = self.jumps(id);
        let same_user = self
            .0
            .read(|all| all.iter().any(|p| p.id == id && p.user == to.user));
        if !same_user || !same_route(&saved, &to.jumps) {
            return Ok(Vec::new());
        }
        let secrets = saved.iter().map(|jump| {
            let entry = jump_entry(id, jump);
            let password = if jump.has_password { read(&entry)? } else { None };
            let passphrase = if jump.has_passphrase { read(&key_entry(&entry))? } else { None };
            Ok(Learned { password, passphrase })
        });
        secrets.collect()
    }

    /// Stores what a login just proved right and returns the id of the session holding it.
    /// An address that is not saved yet becomes a session.
    /// `route` holds the jump hosts in their order and then the server.
    pub fn remember(
        &self,
        id: Option<&str>,
        to: &SshOptions,
        mut route: Vec<Learned>,
    ) -> Result<String> {
        let mut profile = self.home_for(id, to)?;
        let learned = route.pop().unwrap_or_default();
        for (jump, learned) in profile.jumps.iter_mut().zip(&route) {
            let entry = jump_entry(&profile.id, jump);
            if let Some(password) = &learned.password {
                store(&entry, password)?;
                jump.has_password = true;
            }
            if let Some(passphrase) = &learned.passphrase {
                store(&key_entry(&entry), passphrase)?;
                jump.has_passphrase = true;
            }
        }
        if let Some(password) = &learned.password {
            store(&profile.id, password)?;
            profile.has_password = true;
        }
        if let Some(passphrase) = &learned.passphrase {
            store(&key_entry(&profile.id), passphrase)?;
            profile.has_passphrase = true;
        }
        let id = profile.id.clone();
        self.0
            .update(|all| match all.iter_mut().find(|p| p.id == profile.id) {
                Some(old) => {
                    old.has_password |= learned.password.is_some();
                    old.has_passphrase |= learned.passphrase.is_some();
                    for jump in &mut old.jumps {
                        let place = jump.place();
                        for new in profile.jumps.iter().filter(|new| new.place() == place) {
                            jump.has_password |= new.has_password;
                            jump.has_passphrase |= new.has_passphrase;
                        }
                    }
                }
                None => all.push(profile),
            })?;
        Ok(id)
    }

    fn home_for(&self, id: Option<&str>, to: &SshOptions) -> Result<Profile> {
        let key_path = to.key_path.clone().filter(|p| !p.is_empty());
        let found = self.0.read(|all| {
            let mut fitting = all.iter().filter(|p| {
                p.serial.is_none()
                    && !p.telnet
                    && p.rdp == to.rdp
                    && p.vnc == to.vnc
                    && p.host == to.host
                    && p.port == to.port
                    && p.user == to.user
                    && p.key_path == key_path
                    && same_route(&p.jumps, &to.jumps)
            });
            fitting.find(|p| id.is_none_or(|id| p.id == id)).cloned()
        });
        if let Some(profile) = found {
            return Ok(profile);
        }
        if id.is_some() {
            bail!("This session was changed or deleted, so the password was not saved.");
        }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
        Ok(Profile {
            id: format!("{:x}", now.as_nanos()),
            name: format!("{}@{}", to.user, to.host),
            group: String::new(),
            host: to.host.clone(),
            port: to.port,
            user: to.user.clone(),
            key_path,
            x11: to.x11,
            has_password: false,
            has_passphrase: false,
            serial: None,
            telnet: false,
            rdp: to.rdp,
            vnc: to.vnc,
            forwards: Vec::new(),
            jumps: to
                .jumps
                .iter()
                .map(|jump| Jump {
                    has_password: false,
                    has_passphrase: false,
                    ..jump.clone()
                })
                .collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(id: &str, host: &str) -> Profile {
        Profile {
            id: id.into(),
            name: id.into(),
            group: String::new(),
            host: host.into(),
            port: 22,
            user: "root".into(),
            key_path: None,
            x11: false,
            has_password: false,
            has_passphrase: false,
            serial: None,
            telnet: false,
            rdp: false,
            vnc: false,
            forwards: Vec::new(),
            jumps: Vec::new(),
        }
    }

    #[test]
    fn another_way_to_the_same_address_is_another_session() {
        let dir = std::env::temp_dir().join(format!("fshell-way-{}", std::process::id()));
        let store = Profiles::load(dir.join("sessions.json")).unwrap();
        let jump = Jump {
            host: "gate".into(),
            port: 22,
            user: "me".into(),
            key_path: None,
            has_password: true,
            has_passphrase: false,
        };
        let mut saved = profile("a", "one");
        saved.jumps = vec![jump.clone()];
        store.0.update(|all| all.push(saved.clone())).unwrap();
        let mut to = SshOptions {
            host: saved.host.clone(),
            port: saved.port,
            user: saved.user.clone(),
            password: None,
            key_path: saved.key_path.clone(),
            x11: false,
            passphrase: None,
            forwards: Vec::new(),
            jumps: vec![jump],
            jump_secrets: Vec::new(),
            rdp: false,
            vnc: false,
        };
        assert_eq!(store.home_for(None, &to).unwrap().id, "a");
        to.jumps[0].host = "other".into();
        assert!(store.home_for(Some("a"), &to).is_err());
        assert!(store.jump_secrets("a", &to).unwrap().is_empty());
        let new = store.home_for(None, &to).unwrap();
        assert_ne!(new.id, "a");
        assert!(!new.jumps[0].has_password);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn forwards_survive_an_edit_and_a_reload() {
        let dir = std::env::temp_dir().join(format!("fshell-kept-{}", std::process::id()));
        let path = dir.join("sessions.json");
        let store = Profiles::load(path.clone()).unwrap();
        store.0.update(|all| all.push(profile("a", "one"))).unwrap();
        let kept = vec![Forward {
            kind: crate::forward::Kind::Local,
            bind: "127.0.0.1".into(),
            port: 8080,
            host: "db".into(),
            host_port: 5432,
        }];
        store.set_forwards("a", kept.clone()).unwrap();
        assert!(store.set_forwards("gone", Vec::new()).is_err());
        store.save(profile("a", "two"), None).unwrap();
        let reloaded = Profiles::load(path).unwrap();
        assert_eq!(reloaded.list()[0].host, "two");
        assert_eq!(reloaded.forwards("a"), kept);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reads_files_from_before_serial_sessions() {
        let old = r#"{"id":"a","name":"a","host":"one","port":22,"user":"root"}"#;
        assert_eq!(serde_json::from_str::<Profile>(old).unwrap(), profile("a", "one"));
    }

    #[test]
    fn saves_replaces_deletes_and_reloads() {
        let dir = std::env::temp_dir().join(format!("fshell-profiles-{}", std::process::id()));
        let path = dir.join("sessions.json");
        let store = Profiles::load(path.clone()).unwrap();
        store.save(profile("a", "one"), None).unwrap();
        store.save(profile("b", "two"), None).unwrap();
        store.save(profile("a", "three"), None).unwrap();
        store.delete("b").unwrap();
        let reloaded = Profiles::load(path).unwrap();
        assert_eq!(reloaded.list(), vec![profile("a", "three")]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn password_is_bound_to_its_destination() {
        let dir = std::env::temp_dir().join(format!("fshell-bound-{}", std::process::id()));
        let store = Profiles::load(dir.join("sessions.json")).unwrap();
        let mut saved = profile("a", "one");
        saved.has_password = true;
        store.0.update(|all| all.push(saved)).unwrap();
        let mut to = SshOptions {
            host: "one".into(),
            port: 22,
            user: "root".into(),
            password: None,
            key_path: None,
            x11: false,
            passphrase: None,
            forwards: Vec::new(),
            jumps: Vec::new(),
            jump_secrets: Vec::new(),
            rdp: false,
            vnc: false,
        };
        // Remembering reuses the session that fits and never one that points elsewhere.
        assert_eq!(store.home_for(Some("a"), &to).unwrap().id, "a");
        assert_eq!(store.home_for(None, &to).unwrap().id, "a");
        assert!(store.home_for(Some("b"), &to).is_err());
        assert!(store.holds_password_for("a", &to));
        assert!(!store.holds_password_for("b", &to));
        to.host = "evil".into();
        assert!(!store.holds_password_for("a", &to));
        assert!(store.home_for(Some("a"), &to).is_err());
        let new = store.home_for(None, &to).unwrap();
        assert_eq!((new.name.as_str(), new.has_password), ("root@evil", false));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
