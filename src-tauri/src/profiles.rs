//! Saved SSH and serial sessions. Passwords live in the system credential store, never in the file.

use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::forward::Forward;
use crate::serial::SerialOptions;
use crate::ssh::{Learned, SshOptions};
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
    /// Opened on every connection. Once saved, only `set_forwards` changes them.
    #[serde(default)]
    pub forwards: Vec<Forward>,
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
        self.0.update(|all| all.retain(|p| p.id != id))
    }

    fn holds_password_for(&self, id: &str, to: &SshOptions) -> bool {
        self.0.read(|all| {
            all.iter().any(|p| {
                p.id == id
                    && p.has_password
                    && p.host == to.host
                    && p.port == to.port
                    && p.user == to.user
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

    /// Stores what a login just proved right and returns the id of the session holding it.
    /// An address that is not saved yet becomes a session.
    pub fn remember(&self, id: Option<&str>, to: &SshOptions, learned: Learned) -> Result<String> {
        let mut profile = self.home_for(id, to)?;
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
                    && p.host == to.host
                    && p.port == to.port
                    && p.user == to.user
                    && p.key_path == key_path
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
            forwards: Vec::new(),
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
            forwards: Vec::new(),
        }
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
