//! Trusted host keys, stored as one JSON object keyed by `host:port`.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use anyhow::{Context, Result};
use parking_lot::Mutex;

#[derive(Debug, PartialEq, Eq)]
pub enum Trust {
    Known,
    Unknown,
    Changed,
}

pub struct HostKeys {
    path: PathBuf,
    keys: Mutex<BTreeMap<String, String>>,
}

fn id(host: &str, port: u16) -> String {
    format!("{}:{port}", host.to_ascii_lowercase())
}

impl HostKeys {
    /// A damaged file is an error: treating it as empty would drop all trust.
    pub fn load(path: PathBuf) -> Result<Self> {
        let keys = match fs::read(&path) {
            Ok(raw) => serde_json::from_slice(&raw)
                .with_context(|| format!("cannot parse {}", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
            Err(e) => return Err(e).with_context(|| format!("cannot read {}", path.display())),
        };
        Ok(Self {
            path,
            keys: Mutex::new(keys),
        })
    }

    pub fn check(&self, host: &str, port: u16, key: &str) -> Trust {
        match self.keys.lock().get(&id(host, port)) {
            None => Trust::Unknown,
            Some(known) if known == key => Trust::Known,
            Some(_) => Trust::Changed,
        }
    }

    pub fn trust(&self, host: &str, port: u16, key: String) -> Result<()> {
        self.update(|keys| {
            keys.insert(id(host, port), key);
        })
    }

    pub fn forget(&self, host: &str, port: u16) -> Result<()> {
        self.update(|keys| {
            keys.remove(&id(host, port));
        })
    }

    fn update(&self, change: impl FnOnce(&mut BTreeMap<String, String>)) -> Result<()> {
        let mut keys = self.keys.lock();
        let mut next = keys.clone();
        change(&mut next);
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = self.path.with_extension("tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(&next)?)?;
        fs::rename(&tmp, &self.path)?;
        *keys = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_changes_and_persists() {
        let dir = std::env::temp_dir().join(format!("fshell-hostkeys-{}", std::process::id()));
        let path = dir.join("hosts.json");
        let store = HostKeys::load(path.clone()).unwrap();
        assert_eq!(store.check("a", 22, "k1"), Trust::Unknown);
        store.trust("A", 22, "k1".into()).unwrap();

        let store = HostKeys::load(path.clone()).unwrap();
        assert_eq!(store.check("a", 22, "k1"), Trust::Known);
        assert_eq!(store.check("a", 22, "k2"), Trust::Changed);
        assert_eq!(store.check("a", 2222, "k1"), Trust::Unknown);
        store.forget("a", 22).unwrap();
        assert_eq!(store.check("a", 22, "k2"), Trust::Unknown);

        fs::write(&path, b"{broken").unwrap();
        assert!(HostKeys::load(path).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
