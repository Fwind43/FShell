//! Recorded typing that can be played back in any terminal.

use std::path::PathBuf;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::store::JsonFile;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Macro {
    pub id: String,
    pub name: String,
    /// What the terminal would send, control characters included.
    pub text: String,
}

pub struct Macros(JsonFile<Vec<Macro>>);

impl Macros {
    pub fn load(path: PathBuf) -> Result<Self> {
        Ok(Self(JsonFile::load(path)?))
    }

    pub fn list(&self) -> Vec<Macro> {
        self.0.read(Clone::clone)
    }

    /// Replaces the one with the same id, or adds it at the end.
    pub fn save(&self, new: Macro) -> Result<()> {
        self.0.update(|all| match all.iter_mut().find(|m| m.id == new.id) {
            Some(old) => *old = new,
            None => all.push(new),
        })
    }

    pub fn delete(&self, id: &str) -> Result<()> {
        self.0.update(|all| all.retain(|m| m.id != id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_replaces_and_deletes() {
        let dir = std::env::temp_dir().join(format!("fshell-macros-{}", std::process::id()));
        let path = dir.join("macros.json");
        let make = |id: &str, text: &str| Macro {
            id: id.into(),
            name: "n".into(),
            text: text.into(),
        };
        let store = Macros::load(path.clone()).unwrap();
        store.save(make("a", "ls\r")).unwrap();
        store.save(make("b", "\u{1b}[A\u{3}")).unwrap();
        store.save(make("a", "pwd\r")).unwrap();
        let again = Macros::load(path).unwrap();
        assert_eq!(again.list(), [make("a", "pwd\r"), make("b", "\u{1b}[A\u{3}")]);
        again.delete("a").unwrap();
        assert_eq!(again.list(), [make("b", "\u{1b}[A\u{3}")]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
