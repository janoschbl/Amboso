//! What survives a restart. Tokens live in the system keyring; everything else is one JSON file.

use std::collections::HashMap;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};

use crate::api::{Subject, Tokens, User};

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub server: Option<String>,
    /// Who was signed in and how the server calls itself, so that the next start need not ask.
    pub me: Option<User>,
    pub issuer: Option<String>,
    pub light: bool,
    pub tabs: Vec<Subject>,
    pub active_tab: Option<usize>,
    /// Notification id to the `updated_at` that was already announced.
    pub seen: Option<HashMap<i64, String>>,
    /// Pull requests put aside in the inbox, by path, until somebody says something newer.
    pub hidden: HashMap<String, i64>,
    pub side_width: Option<f32>,
    /// The inbox shows what was read too, unless this is set.
    pub unread_only: bool,
    /// The groups of the inbox that are folded up.
    pub fold_waiting: bool,
    pub fold_news: bool,
    /// Local clones for T3 Code that were picked by hand, by repository.
    pub folders: HashMap<String, PathBuf>,
    pub review: Review,
}

/// What the files of a pull request leave out. Everything is on until it is switched off.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Review {
    /// Changes that repeat an earlier one word for word.
    pub hide_same: bool,
    /// Changes that only repeat a rename.
    pub hide_renames: bool,
    pub hide_by_hand: bool,
    /// Code with an open comment stays, whatever else is hidden.
    pub keep_comments: bool,
    /// Lock files and huge ones start folded.
    pub fold_bulky: bool,
}

impl Default for Review {
    fn default() -> Self {
        Self {
            hide_same: true,
            hide_renames: true,
            hide_by_hand: true,
            keep_comments: true,
            fold_bulky: true,
        }
    }
}

/// The views read it from here, the shell keeps it up to date.
impl gpui_kit::Global for Review {}

impl Review {
    pub fn get(cx: &gpui_kit::App) -> Self {
        cx.try_global::<Self>().copied().unwrap_or_default()
    }
}

pub fn config_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("AMBOSO_CONFIG_DIR") {
        return dir.into();
    }
    directories::ProjectDirs::from("", "", "amboso")
        .map(|dirs| dirs.config_dir().to_owned())
        .unwrap_or_else(|| PathBuf::from(".amboso"))
}

/// Write to a sibling and rename, so a crash never leaves half a file. Only the user may read it.
pub fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().context("no parent folder")?;
    fs::create_dir_all(dir)?;
    let temp = path.with_extension("tmp");
    let _ = fs::remove_file(&temp);
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(&temp)?.write_all(bytes)?;
    fs::rename(&temp, path)?;
    Ok(())
}

impl Settings {
    pub fn load() -> Self {
        fs::read(config_dir().join("settings.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let result = serde_json::to_vec_pretty(self)
            .map_err(Into::into)
            .and_then(|bytes| write_private(&config_dir().join("settings.json"), &bytes));
        if let Err(error) = result {
            eprintln!("amboso: could not save settings: {error:#}");
        }
    }
}

/// A separate config folder also means a file instead of the shared keyring, so a test
/// instance never touches the real login.
fn use_keyring() -> bool {
    std::env::var_os("AMBOSO_CONFIG_DIR").is_none()
}

fn entry(server: &str) -> Option<keyring::Entry> {
    use_keyring().then(|| keyring::Entry::new("amboso", server).ok())?
}

fn token_file() -> PathBuf {
    config_dir().join("tokens.json")
}

fn read_token_file() -> HashMap<String, Tokens> {
    fs::read(token_file()).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

pub fn load_tokens(server: &str) -> Option<Tokens> {
    // The file only has a login when the keyring refused the latest one, so it is the newer of the two.
    read_token_file().remove(server).or_else(|| {
        entry(server)
            .and_then(|entry| entry.get_password().ok())
            .and_then(|json| serde_json::from_str(&json).ok())
    })
}

pub fn save_tokens(server: &str, tokens: &Tokens) -> Result<()> {
    if let Some(entry) = entry(server) {
        if entry.set_password(&serde_json::to_string(tokens)?).is_ok() {
            return forget_in_file(server);
        }
        eprintln!("amboso: no system keyring, storing the login in a private file");
    }
    let mut all = read_token_file();
    all.insert(server.to_owned(), tokens.clone());
    write_private(&token_file(), &serde_json::to_vec(&all)?)
}

fn forget_in_file(server: &str) -> Result<()> {
    let mut all = read_token_file();
    if all.remove(server).is_some() {
        write_private(&token_file(), &serde_json::to_vec(&all)?)?;
    }
    Ok(())
}

pub fn delete_tokens(server: &str) {
    if let Some(entry) = entry(server) {
        let _ = entry.delete_credential();
    }
    if let Err(error) = forget_in_file(server) {
        eprintln!("amboso: could not remove the stored login: {error:#}");
    }
}
