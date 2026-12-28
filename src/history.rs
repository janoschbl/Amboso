//! The last known state of every conversation that was opened or got ready to be, so that a tab
//! shows it at once and only has to add what is new, and which changes were hidden in it. They stay
//! until somebody signs out. Every account has a folder of its own.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use sha2::{Digest as _, Sha256};

use crate::api::{Client, Details};
use crate::store;

/// How often everything was forgotten. A write that was asked for before that must not come back.
static ROUND: Mutex<u64> = Mutex::new(0);

fn lock() -> MutexGuard<'static, u64> {
    ROUND.lock().unwrap_or_else(PoisonError::into_inner)
}

fn dir() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join(format!("amboso-test-{}", std::process::id()));
    }
    if std::env::var_os("AMBOSO_CONFIG_DIR").is_some() {
        return store::config_dir().join("history");
    }
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let Some(dirs) = directories::ProjectDirs::from("", "", "amboso") else {
            return store::config_dir().join("history");
        };
        let dir = dirs.data_local_dir().join("history");
        move_here(&dirs.cache_dir().join("history"), &dir);
        dir
    })
    .clone()
}

/// They used to be in the cache folder, which anybody may empty at any time.
fn move_here(old: &Path, dir: &Path) {
    if dir.exists() || !old.exists() {
        return;
    }
    let result = dir.parent().map_or(Ok(()), fs::create_dir_all).and_then(|()| fs::rename(old, dir));
    if let Err(error) = result {
        eprintln!("amboso: could not move the kept conversations: {error}");
    }
}

fn hash(text: &str) -> String {
    Sha256::digest(text).iter().map(|byte| format!("{byte:02x}")).collect()
}

fn folder(account: &str) -> PathBuf {
    dir().join(&hash(account)[..16])
}

/// Older versions had one account and no folders. What they left belongs to `account`.
pub fn adopt(account: &str) {
    let Ok(entries) = fs::read_dir(dir()) else { return };
    let old: Vec<PathBuf> =
        entries.flatten().map(|entry| entry.path()).filter(|path| path.extension().is_some()).collect();
    if old.is_empty() {
        return;
    }
    let folder = folder(account);
    let moved = fs::create_dir_all(&folder).and_then(|()| {
        old.iter().try_for_each(|path| fs::rename(path, folder.join(path.file_name().unwrap_or_default())))
    });
    if let Err(error) = moved {
        eprintln!("amboso: could not move the kept conversations: {error}");
    }
}

/// Where one conversation is kept, as one user of one server sees it.
#[derive(Clone)]
pub struct Place {
    path: PathBuf,
    round: u64,
}

impl Place {
    pub fn new(client: &Client, me: &str, repo: &str, number: u64) -> Self {
        Self::of(&client.key, &client.base, me, repo, number)
    }

    fn of(account: &str, server: &str, me: &str, repo: &str, number: u64) -> Self {
        let name = hash(&format!("{server}\n{me}\n{}\n{number}", repo.to_lowercase()));
        Self { path: folder(account).join(name + ".json"), round: *lock() }
    }

    /// `None` as well when another version of the app wrote something this one cannot read.
    pub fn load(&self) -> Option<Details> {
        serde_json::from_slice(&fs::read(&self.path).ok()?).ok()
    }

    /// Blocking, call it from the background executor.
    pub fn save(&self, details: &Details) {
        self.write(&self.path, details);
    }

    fn hidden_path(&self) -> PathBuf {
        self.path.with_extension("hidden.json")
    }

    /// The changes that were hidden or brought back by hand, by their key.
    pub fn load_hidden(&self) -> HashMap<String, bool> {
        fs::read(self.hidden_path())
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save_hidden(&self, hidden: &HashMap<String, bool>) {
        self.write(&self.hidden_path(), hidden);
    }

    fn write(&self, path: &Path, what: &impl serde::Serialize) {
        let result = serde_json::to_vec(what).map_err(Into::into).and_then(|bytes| {
            let round = lock();
            if *round != self.round {
                return Ok(());
            }
            store::write_private(path, &bytes)
        });
        if let Err(error) = result {
            eprintln!("amboso: could not keep a conversation: {error:#}");
        }
    }
}

/// For signing out: nothing of the account stays on the disk.
pub fn forget(account: &str) {
    remove(&folder(account));
}

/// Nobody is signed in any more.
pub fn forget_all() {
    remove(&dir());
}

fn remove(dir: &Path) {
    let mut round = lock();
    *round += 1;
    if let Err(error) = fs::remove_dir_all(dir)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        eprintln!("amboso: could not remove the kept conversations: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_in_the_cache_moves_once() {
        let root = std::env::temp_dir().join(format!("amboso-move-{}", std::process::id()));
        let (old, new) = (root.join("cache/history"), root.join("data/amboso/history"));
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("a.json"), "1").unwrap();
        move_here(&old, &new);
        assert!(!old.exists() && new.join("a.json").exists());
        // An older version was started again. Its files must not replace the newer ones.
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("b.json"), "2").unwrap();
        move_here(&old, &new);
        assert!(new.join("a.json").exists() && !new.join("b.json").exists());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn every_account_and_conversation_has_its_own_place() {
        let path = |server, me, repo, number| Place::of("key", server, me, repo, number).path;
        let one = path("https://a", "me", "o/r", 1);
        assert_eq!(one, path("https://a", "me", "O/R", 1));
        for other in [
            path("https://b", "me", "o/r", 1),
            path("https://a", "ada", "o/r", 1),
            path("https://a", "me", "o/s", 1),
            path("https://a", "me", "o/r", 11),
        ] {
            assert_ne!(one, other);
        }
    }

    #[test]
    fn signing_out_leaves_the_other_accounts_alone() {
        let place = |account| Place::of(account, "https://a", "me", "o/r", 1);
        let hidden = HashMap::from([("k".to_owned(), true)]);
        // Written by an older version, right into the main folder.
        let old = Place { path: dir().join(place("one").path.file_name().unwrap()), ..place("one") };
        old.save_hidden(&hidden);
        adopt("one");
        place("two").save_hidden(&hidden);
        assert_eq!((place("one").load_hidden(), old.load_hidden().len()), (hidden.clone(), 0));
        forget("one");
        assert!(place("one").load_hidden().is_empty());
        assert_eq!(place("two").load_hidden(), hidden);
    }
}
