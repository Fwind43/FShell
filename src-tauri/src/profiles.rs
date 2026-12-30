//! Saved SSH and serial sessions. Passwords live in the system credential store, never in the file.

use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::forward::Forward;
use crate::serial::SerialOptions;
use crate::ssh::SshOptions;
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

    /// `None` keeps the stored password, an empty one removes it.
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
                entry(&profile.id)?
                    .set_password(password)
                    .context("Cannot save the password")?;
                true
            }
        };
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
        match entry(id)?.get_password() {
            Ok(password) => Ok(Some(password)),
            Err(credentials::Error::NoEntry) => Ok(None),
            Err(e) => Err(e).context("Cannot read the saved password"),
        }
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
            forwards: Vec::new(),
        };
        assert!(store.holds_password_for("a", &to));
        assert!(!store.holds_password_for("b", &to));
        to.host = "evil".into();
        assert!(!store.holds_password_for("a", &to));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
