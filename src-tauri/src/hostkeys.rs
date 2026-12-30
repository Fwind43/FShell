//! Trusted host keys, stored as one JSON object keyed by `host:port`.

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::Result;

use crate::store::JsonFile;

#[derive(Debug, PartialEq, Eq)]
pub enum Trust {
    Known,
    Unknown,
    Changed,
}

pub struct HostKeys(JsonFile<BTreeMap<String, String>>);

fn id(host: &str, port: u16) -> String {
    format!("{}:{port}", host.to_ascii_lowercase())
}

impl HostKeys {
    pub fn load(path: PathBuf) -> Result<Self> {
        Ok(Self(JsonFile::load(path)?))
    }

    pub fn check(&self, host: &str, port: u16, key: &str) -> Trust {
        self.0.read(|keys| match keys.get(&id(host, port)) {
            None => Trust::Unknown,
            Some(known) if known == key => Trust::Known,
            Some(_) => Trust::Changed,
        })
    }

    pub fn trust(&self, host: &str, port: u16, key: String) -> Result<()> {
        self.0.update(|keys| {
            keys.insert(id(host, port), key);
        })
    }

    pub fn forget(&self, host: &str, port: u16) -> Result<()> {
        self.0.update(|keys| {
            keys.remove(&id(host, port));
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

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
