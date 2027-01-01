//! What survives a restart. Tokens live in the system keyring; everything else is one JSON file.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};

use crate::api::{Subject, Tokens, User};

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub server: Option<String>,
    /// Under which name the login is stored. Nobody is signed in without one.
    pub key: Option<String>,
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
    /// Local clones for T3 Code that were picked by hand, by the web address of the repository.
    pub folders: HashMap<String, PathBuf>,
    pub review: Review,
    /// Everybody else who is signed in. The fields above are about the account that is open.
    pub others: Vec<Account>,
}

/// One login on one server, and what belongs to it alone.
#[derive(Clone, Default, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Account {
    pub server: String,
    pub key: String,
    pub me: User,
    pub issuer: Option<String>,
    pub tabs: Vec<Subject>,
    pub active_tab: Option<usize>,
    pub seen: Option<HashMap<i64, String>>,
    pub hidden: HashMap<String, i64>,
}

impl Account {
    /// The server without what every address has in common.
    pub fn host(&self) -> &str {
        self.server.split_once("://").map_or(&self.server, |(_, host)| host)
    }

    pub fn is(&self, server: &str, login: &str) -> bool {
        self.server == server && self.me.login.eq_ignore_ascii_case(login)
    }

    /// Whether a link leads to this server.
    pub fn owns(&self, link: &str) -> bool {
        [Some(&self.server), self.issuer.as_ref()]
            .into_iter()
            .flatten()
            .any(|base| link.strip_prefix(base.as_str()).is_some_and(|rest| rest.starts_with('/')))
    }
}

/// The name for a new login. Two people on one server do not share it.
pub fn account_key(server: &str, login: &str) -> String {
    format!("{login}@{server}")
}

pub fn folder_key(server: &str, repo: &str) -> String {
    format!("{server}/{repo}")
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
    if cfg!(test) {
        return std::env::temp_dir().join(format!("amboso-test-config-{}", std::process::id()));
    }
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
            .and_then(|bytes| Self::read(&bytes))
            .unwrap_or_default()
    }

    fn read(bytes: &[u8]) -> Option<Self> {
        let mut settings: Self = serde_json::from_slice(bytes).ok()?;
        // Older versions had a single account and stored its login under the address.
        if settings.key.is_none() && settings.others.is_empty() {
            settings.key = settings.server.clone();
        }
        // With a single server the name of the repository was enough.
        if let Some(server) = settings.server.clone() {
            settings.folders = settings
                .folders
                .into_iter()
                .map(|(repo, folder)| match repo.contains("://") {
                    true => (repo, folder),
                    false => (folder_key(&server, &repo), folder),
                })
                .collect();
        }
        Some(settings)
    }

    /// The account that is open, unless nobody is signed in.
    pub fn account(&self) -> Option<Account> {
        Some(Account {
            server: self.server.clone()?,
            key: self.key.clone()?,
            me: self.me.clone()?,
            issuer: self.issuer.clone(),
            tabs: self.tabs.clone(),
            active_tab: self.active_tab,
            seen: self.seen.clone(),
            hidden: self.hidden.clone(),
        })
    }

    /// Everybody who is signed in, always in the same order.
    pub fn accounts(&self) -> Vec<Account> {
        let mut all: Vec<Account> = self.account().into_iter().chain(self.others.iter().cloned()).collect();
        all.sort_by(|a, b| (a.host(), &a.me.login).cmp(&(b.host(), &b.me.login)));
        all
    }

    fn open(&mut self, account: Account) {
        self.server = Some(account.server);
        self.key = Some(account.key);
        self.me = Some(account.me);
        self.issuer = account.issuer;
        self.tabs = account.tabs;
        self.active_tab = account.active_tab;
        self.seen = account.seen;
        self.hidden = account.hidden;
    }

    /// Open the account with this key and put the open one aside. `false` if there is none.
    pub fn switch(&mut self, key: &str) -> bool {
        let Some(index) = self.others.iter().position(|account| account.key == key) else { return false };
        let next = self.others.remove(index);
        self.others.extend(self.account());
        self.open(next);
        true
    }

    /// Somebody signed in. Who was here before keeps what they had.
    pub fn enter(&mut self, server: &str, key: &str, me: &User) {
        if self.key.as_deref() == Some(key) {
            self.key = Some(key.to_owned());
        } else if !self.switch(key) {
            self.others.extend(self.account());
            self.open(Account { server: server.to_owned(), key: key.to_owned(), ..Account::default() });
        }
        self.me = Some(me.clone());
    }

    /// The open account signs out. Its server stays as a suggestion for the next time.
    pub fn leave(&mut self) {
        let server = self.server.take();
        self.open(Account::default());
        (self.server, self.key, self.me) = (server, None, None);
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
    !cfg!(test) && std::env::var_os("AMBOSO_CONFIG_DIR").is_none()
}

/// `key` names the account, see `account_key`.
fn entry(key: &str) -> Option<keyring::Entry> {
    use_keyring().then(|| keyring::Entry::new("amboso", key).ok())?
}

fn token_file() -> PathBuf {
    config_dir().join("tokens.json")
}

fn read_token_file() -> HashMap<String, Tokens> {
    fs::read(token_file()).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

pub fn load_tokens(key: &str) -> Option<Tokens> {
    // The file only has a login when the keyring refused the latest one, so it is the newer of the two.
    read_token_file().remove(key).or_else(|| {
        entry(key)
            .and_then(|entry| entry.get_password().ok())
            .and_then(|json| serde_json::from_str(&json).ok())
    })
}

/// How often each account signed in or out. A request that is still on its way may renew the login
/// from before that, and it must not come back.
///
/// The lock is held for every change, because without a keyring all accounts are in one file.
static ROUNDS: Mutex<BTreeMap<String, u64>> = Mutex::new(BTreeMap::new());

fn rounds() -> MutexGuard<'static, BTreeMap<String, u64>> {
    ROUNDS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Ask for it before `load_tokens`, and give it back to `renew_tokens`.
pub fn round(key: &str) -> u64 {
    rounds().get(key).copied().unwrap_or_default()
}

/// Somebody signed in. Returns the round of this login.
pub fn save_tokens(key: &str, tokens: &Tokens) -> Result<u64> {
    let mut rounds = rounds();
    write_tokens(key, tokens)?;
    let round = rounds.entry(key.to_owned()).or_default();
    *round += 1;
    Ok(*round)
}

/// The same login with new tokens. Nothing happens if it is not the current one any more.
pub fn renew_tokens(key: &str, round: u64, tokens: &Tokens) -> Result<()> {
    let rounds = rounds();
    if rounds.get(key).copied().unwrap_or_default() != round {
        return Ok(());
    }
    write_tokens(key, tokens)
}

fn write_tokens(key: &str, tokens: &Tokens) -> Result<()> {
    if let Some(entry) = entry(key) {
        if entry.set_password(&serde_json::to_string(tokens)?).is_ok() {
            return forget_in_file(key);
        }
        eprintln!("amboso: no system keyring, storing the login in a private file");
    }
    let mut all = read_token_file();
    all.insert(key.to_owned(), tokens.clone());
    write_private(&token_file(), &serde_json::to_vec(&all)?)
}

fn forget_in_file(key: &str) -> Result<()> {
    let mut all = read_token_file();
    if all.remove(key).is_some() {
        write_private(&token_file(), &serde_json::to_vec(&all)?)?;
    }
    Ok(())
}

pub fn delete_tokens(key: &str) {
    let mut rounds = rounds();
    *rounds.entry(key.to_owned()).or_default() += 1;
    if let Some(entry) = entry(key) {
        let _ = entry.delete_credential();
    }
    if let Err(error) = forget_in_file(key) {
        eprintln!("amboso: could not remove the stored login: {error:#}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(login: &str) -> User {
        User { login: login.into(), ..User::default() }
    }

    fn tab(repo: &str) -> Subject {
        Subject { repo: repo.into(), number: 1, ..Subject::default() }
    }

    #[test]
    fn settings_of_an_older_version_keep_their_account() {
        let old = br#"{"server":"https://a","me":{"login":"me","full_name":"","avatar_url":""},
            "issuer":"https://a","seen":{"7":"x"},"folders":{"o/r":"/code/r"}}"#;
        let settings = Settings::read(old).unwrap();
        let account = settings.account().unwrap();
        // The login is still where the older version put it.
        assert_eq!((account.key.as_str(), account.me.login.as_str()), ("https://a", "me"));
        assert_eq!(account.seen.unwrap()[&7], "x");
        assert!(settings.folders.contains_key("https://a/o/r"));
        // Reading what was written changes nothing any more.
        let again = Settings::read(&serde_json::to_vec(&settings).unwrap()).unwrap();
        assert_eq!((again.folders.clone(), again.account()), (settings.folders.clone(), settings.account()));
    }

    #[test]
    fn every_account_gets_back_what_it_had() {
        let mut settings = Settings::read(br#"{"server":"https://a"}"#).unwrap();
        settings.me = Some(user("me"));
        settings.tabs = vec![tab("a/a")];
        settings.active_tab = Some(0);
        settings.seen = Some(HashMap::from([(7, "x".into())]));
        settings.hidden = HashMap::from([("p".into(), 3)]);
        let first = settings.account();

        let key = account_key("https://b", "me");
        settings.enter("https://b", &key, &user("me"));
        assert!(settings.tabs.is_empty() && settings.seen.is_none() && settings.hidden.is_empty());
        settings.tabs = vec![tab("b/b")];
        let second = settings.account();
        // Also through the file.
        let mut settings = Settings::read(&serde_json::to_vec(&settings).unwrap()).unwrap();

        let order = settings.accounts();
        for _ in 0..2 {
            assert!(settings.switch("https://a"));
            assert_eq!((settings.account(), settings.accounts()), (first.clone(), order.clone()));
            assert!(settings.switch(&key));
            assert_eq!((settings.account(), settings.accounts()), (second.clone(), order.clone()));
        }
        assert!(!settings.switch("https://nobody") && !settings.switch(&key));
        assert_eq!(settings.account(), second);

        // Signing in again as somebody who is here already does not add them twice.
        settings.enter("https://a", "https://a", &user("me"));
        assert_eq!((settings.account(), settings.accounts().len()), (first.clone(), 2));
        // A second person on the same server.
        settings.enter("https://a", &account_key("https://a", "ada"), &user("ada"));
        assert_eq!(settings.accounts().len(), 3);
        settings.leave();
        assert_eq!((settings.account(), settings.accounts().len()), (None, 2));
        // The other account on that server must not be taken for the one that has just left.
        assert_eq!((settings.server.as_deref(), settings.key.as_deref()), (Some("https://a"), None));
        assert!(settings.switch("https://a"));
        assert_eq!((settings.account(), settings.others.len()), (first, 1));
    }

    #[test]
    fn a_link_belongs_to_one_server() {
        let account = |server: &str, issuer: Option<&str>| Account {
            server: server.into(),
            issuer: issuer.map(Into::into),
            ..Account::default()
        };
        assert!(account("https://a", None).owns("https://a/o/r/pulls/1"));
        assert!(account("https://a", Some("https://c")).owns("https://c/o/r/pulls/1"));
        assert!(!account("https://a", None).owns("https://a.evil.org/o/r"));
        assert!(!account("https://a", None).owns("https://b/o/r"));
    }
}

#[cfg(test)]
mod login_tests {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use crate::api::{self, Client, Tokens};
    use crate::store;

    /// Hands out logins and remembers how often each refresh token was spent.
    fn login_server(wait: Duration) -> (String, Arc<Mutex<HashMap<String, usize>>>) {
        let spent: Arc<Mutex<HashMap<String, usize>>> = Arc::default();
        let seen = spent.clone();
        let base = crate::fake::serve(move |_, body| {
            let body = String::from_utf8_lossy(body);
            let Some((_, token)) = body.split_once("refresh_token=") else {
                return r#"{"login":"me"}"#.into();
            };
            *seen.lock().unwrap().entry(token.to_owned()).or_default() += 1;
            std::thread::sleep(wait);
            format!(r#"{{"access_token":"a-{token}+","refresh_token":"{token}x","expires_in":3600}}"#)
        });
        (base, spent)
    }

    fn expired(refresh: &str) -> Tokens {
        Tokens { access: "old".into(), refresh: refresh.into(), expires: Some(chrono::DateTime::UNIX_EPOCH) }
    }

    fn signed_in(base: &str, key: &str, refresh: &str) -> Arc<Client> {
        api::keep_tokens_with(store::renew_tokens);
        let round = store::save_tokens(key, &expired(refresh)).unwrap();
        Arc::new(Client::new(base.into(), base.into(), expired(refresh)).with_key(key.into(), round))
    }

    #[test]
    fn many_requests_spend_a_refresh_token_once() {
        let (base, spent) = login_server(Duration::from_millis(30));
        let client = signed_in(&base, "once", "once");
        std::thread::scope(|scope| {
            for _ in 0..16 {
                scope.spawn(|| client.me().unwrap());
            }
        });
        assert_eq!(*spent.lock().unwrap(), HashMap::from([("once".to_owned(), 1)]));
        assert_eq!(store::load_tokens("once").unwrap().refresh, "oncex");
    }

    /// A request still renews the login while somebody signs out.
    #[test]
    fn a_login_does_not_come_back_after_signing_out() {
        let (base, spent) = login_server(Duration::from_millis(300));
        let client = signed_in(&base, "out", "out");
        let busy = std::thread::spawn(move || client.me().map(drop));
        while !spent.lock().unwrap().contains_key("out") {
            std::thread::sleep(Duration::from_millis(5));
        }
        store::delete_tokens("out");
        busy.join().unwrap().unwrap();
        let left = store::load_tokens("out").map(|tokens| tokens.refresh);
        assert_eq!(left, None, "the login is on the disk again");

        // Signed in again meanwhile: the new login is the one that stays.
        let client = signed_in(&base, "again", "again");
        let busy = std::thread::spawn(move || client.me().map(drop));
        while !spent.lock().unwrap().contains_key("again") {
            std::thread::sleep(Duration::from_millis(5));
        }
        let newer = signed_in(&base, "again", "newer");
        busy.join().unwrap().unwrap();
        assert_eq!(store::load_tokens("again").unwrap().refresh, "newer");
        newer.me().unwrap();
        assert_eq!(store::load_tokens("again").unwrap().refresh, "newerx");
    }

    /// Without a keyring all logins are in one file.
    #[test]
    fn logins_renewed_at_the_same_time_all_stay() {
        let (base, _) = login_server(Duration::ZERO);
        for round in 0..20 {
            let names: Vec<String> = (0..6).map(|n| format!("user{n}r{round}")).collect();
            let clients: Vec<_> = names.iter().map(|name| signed_in(&base, name, name)).collect();
            let start = std::sync::Barrier::new(clients.len());
            std::thread::scope(|scope| {
                for client in &clients {
                    scope.spawn(|| {
                        start.wait();
                        client.me().unwrap();
                    });
                }
            });
            for name in &names {
                let kept = store::load_tokens(name).map(|tokens| tokens.refresh);
                assert_eq!(kept, Some(format!("{name}x")), "round {round}");
                store::delete_tokens(name);
            }
        }
    }
}
