//! The phone app asks by name and gets JSON back. Every call blocks, so the app makes them on a
//! background thread. See `android.rs` for the way in.

mod view;

#[cfg(target_os = "android")]
mod android;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use amboso_core::api::{
    self, Client, Details, Issue, Kind, LineRef, Notification, Preview, Repo, SignedOut, Tokens,
};
use amboso_core::auth;
use anyhow::{Context as _, Result, bail};
use chrono::{DateTime, Utc};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use view::{RepoRow, Row};

/// Where copies of what was loaded are kept.
static FOLDER: OnceLock<PathBuf> = OnceLock::new();
static SESSION: Mutex<Option<Arc<Session>>> = Mutex::new(None);
static ATTEMPT: Mutex<Option<(auth::Server, auth::Attempt)>> = Mutex::new(None);
/// Ends the sign-in that waits. A new one gets a new flag.
static CANCEL: Mutex<Option<Arc<AtomicBool>>> = Mutex::new(None);

struct Session {
    client: Client,
    me: String,
    talks: api::Talks,
    repos: Mutex<Vec<Repo>>,
    /// Pull requests found only through a comment, from the last look at every repository.
    commented: Mutex<Vec<Issue>>,
    looks: Mutex<u32>,
    previews: Mutex<HashMap<(i64, DateTime<Utc>), Option<Preview>>>,
    seen: Mutex<HashMap<String, Details>>,
}

/// Names the folder for copies. The first one stays.
pub fn keep_in(folder: &Path) {
    let _ = FOLDER.set(folder.to_owned());
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the app keeps, encrypted, to be signed in the next time.
#[derive(Serialize, Deserialize, Clone)]
struct Account {
    server: String,
    issuer: String,
    login: String,
    #[serde(default)]
    avatar: String,
    tokens: Tokens,
}

fn key(server: &str, login: &str) -> String {
    format!("{login}@{server}")
}

fn session() -> Result<Arc<Session>> {
    lock(&SESSION).clone().context(SignedOut)
}

fn open(account: &Account) {
    let client = Client::new(account.server.clone(), account.issuer.clone(), account.tokens.clone())
        .with_key(key(&account.server, &account.login), 0);
    *lock(&SESSION) = Some(Arc::new(Session {
        client,
        me: account.login.clone(),
        talks: Default::default(),
        repos: Default::default(),
        commented: Default::default(),
        looks: Default::default(),
        previews: Default::default(),
        seen: Default::default(),
    }));
}

fn enter(server: auth::Server, tokens: Tokens) -> Result<Account> {
    let client = Client::new(server.base.clone(), server.issuer.clone(), tokens.clone());
    let me = client.me()?;
    let account = Account {
        server: server.base,
        issuer: server.issuer,
        login: me.login,
        avatar: me.avatar_url,
        tokens,
    };
    open(&account);
    Ok(account)
}

/// The answer to `name`, as the app reads it.
pub fn call(name: &str, args: &str) -> String {
    // A bug in here should cost one answer, not the app.
    let result = std::panic::catch_unwind(|| answer(name, args))
        .unwrap_or_else(|_| Err(anyhow::anyhow!("{name} crashed")));
    match result {
        Ok(text) => format!("{{\"ok\":{text}}}"),
        Err(error) => {
            let over = error.chain().any(|cause| cause.is::<SignedOut>()) || error.is::<SignedOut>();
            json!({ "error": error.to_string(), "signed_out": over }).to_string()
        }
    }
}

/// What can be shown again before the server has answered.
const KEPT: [&str; 7] = ["inbox", "pulls", "issues", "repos", "repo_items", "conversation", "files"];

fn answer(name: &str, args: &str) -> Result<String> {
    if let Some(name) = name.strip_prefix("kept/") {
        let session = session()?;
        let place = place(&session, name, args);
        return Ok(place.and_then(|place| std::fs::read_to_string(place).ok()).unwrap_or("null".into()));
    }
    let value: Value = serde_json::from_str(args)?;
    let text = run(name, value)?;
    if KEPT.contains(&name)
        && let Ok(session) = session()
        && let Some(place) = place(&session, name, args)
    {
        // A copy that cannot be written is only a slower start.
        let _ = write(&place, text.as_bytes());
    }
    Ok(text)
}

fn hash(text: &str) -> String {
    Sha256::digest(text).iter().take(16).map(|byte| format!("{byte:02x}")).collect()
}

fn folder(server: &str, me: &str) -> Option<PathBuf> {
    Some(FOLDER.get()?.join(hash(&key(server, me))))
}

fn place(session: &Session, name: &str, args: &str) -> Option<PathBuf> {
    Some(folder(&session.client.base, &session.me)?.join(hash(&format!("{name} {args}"))))
}

fn write(place: &Path, bytes: &[u8]) -> Result<()> {
    std::fs::create_dir_all(place.parent().context("no folder")?)?;
    // Two calls may write the same place at once, and each needs a file of its own.
    static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let fresh = place.with_extension(COUNT.fetch_add(1, Ordering::Relaxed).to_string());
    std::fs::write(&fresh, bytes)?;
    std::fs::rename(&fresh, place)?;
    Ok(())
}

fn get<T: DeserializeOwned>(args: &Value, name: &str) -> Result<T> {
    serde_json::from_value(args[name].clone()).with_context(|| format!("argument {name}"))
}

fn text(value: &impl Serialize) -> Result<String> {
    Ok(serde_json::to_string(value)?)
}

fn run(name: &str, args: Value) -> Result<String> {
    let string = |name: &str| get::<String>(&args, name);
    match name {
        // Signing in. These work without a session.
        "sign_in" => {
            let server = auth::discover(&string("address")?)?;
            let attempt = auth::begin(&server)?;
            let url = attempt.url.clone();
            *lock(&ATTEMPT) = Some((server, attempt));
            return text(&url);
        }
        "signed_in" => {
            let (server, attempt) = lock(&ATTEMPT).take().context("no sign-in was started")?;
            let cancel = Arc::new(AtomicBool::new(false));
            if let Some(old) = lock(&CANCEL).replace(cancel.clone()) {
                old.store(true, Ordering::Relaxed);
            }
            let tokens = attempt.wait(&cancel, Some("amboso://signed-in"))?;
            return text(&enter(server, tokens)?);
        }
        "cancel" => {
            if let Some(cancel) = lock(&CANCEL).take() {
                cancel.store(true, Ordering::Relaxed);
            }
            return text(&());
        }
        "use_token" => {
            let server = auth::discover(&string("address")?)?;
            let tokens =
                Tokens { access: string("token")?.trim().into(), refresh: String::new(), expires: None };
            return text(&enter(server, tokens)?);
        }
        "resume" => {
            open(&serde_json::from_value(args)?);
            return text(&());
        }
        "sign_out" => {
            if let Some(session) = lock(&SESSION).take()
                && let Some(folder) = folder(&session.client.base, &session.me)
            {
                let _ = std::fs::remove_dir_all(folder);
            }
            return text(&());
        }
        _ => {}
    }
    let session = session()?;
    let client = &session.client;
    let repo = || string("repo");
    let number = || get::<u64>(&args, "number");
    match name {
        "inbox" => text(&session.inbox()?),
        "news" => text(&session.news()?),
        "read" => text(&client.mark_read(get(&args, "id")?)?),
        "read_all" => {
            // Only what the app has shown, not what came in meanwhile.
            let until = DateTime::from_timestamp_millis(get(&args, "until")?).context("argument until")?;
            text(&client.mark_all_read(until)?)
        }
        "pulls" => {
            let pulls = session.pulls()?;
            let rows = |list: &[Issue]| list.iter().map(|issue| Row::issue(issue, "")).collect::<Vec<_>>();
            text(&json!({
                "requested": rows(&pulls.requested), "created": rows(&pulls.created),
                "assigned": rows(&pulls.assigned), "involved": rows(&pulls.involved),
            }))
        }
        "issues" => {
            let filters = ["assigned", "created", "mentioned"];
            let lists = api::side_by_side(&filters, |filter| client.search(Kind::Issue, filter));
            let mut seen = std::collections::HashSet::new();
            let mut out = serde_json::Map::new();
            for (filter, list) in filters.iter().zip(lists) {
                let mut rows: Vec<Row> = list?.iter().map(|issue| Row::issue(issue, "")).collect();
                rows.retain(|row| seen.insert(row.key.clone()));
                out.insert((*filter).into(), serde_json::to_value(rows)?);
            }
            text(&out)
        }
        "repos" => {
            let repos = client.repos()?;
            let rows: Vec<RepoRow> = repos.iter().map(RepoRow::from).collect();
            *lock(&session.repos) = repos;
            text(&rows)
        }
        "repo_items" => {
            let repo = repo()?;
            let kind = if string("kind")? == "pull" { Kind::Pull } else { Kind::Issue };
            let items = client.repo_items(&repo, kind, get(&args, "open")?)?;
            text(&items.iter().map(|issue| Row::issue(issue, &repo)).collect::<Vec<_>>())
        }
        "search" => {
            let found = client.search_text(&string("text")?)?;
            text(&found.iter().map(|issue| Row::issue(issue, "")).collect::<Vec<_>>())
        }
        "conversation" => session.conversation(&repo()?, number()?),
        // `null` while nothing has changed.
        "fresh" => {
            let (repo, number) = (repo()?, number()?);
            let known = lock(&session.seen).get(&format!("{repo}#{number}")).cloned();
            match known {
                Some(details) if !client.changed(&repo, &details)? => Ok("null".into()),
                _ => session.conversation(&repo, number),
            }
        }
        "files" => {
            let (head, diff) = client.diff(&repo()?, number()?)?;
            text(&view::files(&head, &diff))
        }
        "commits" => {
            let repo = repo()?;
            let mut commits = client.commits(&repo, number()?)?;
            commits.sort_by_key(|commit| std::cmp::Reverse(commit.commit.author.date));
            text(&commits.iter().map(|commit| view::commit(commit, &client.base, &repo)).collect::<Vec<_>>())
        }
        "comment" => text(&client.comment(&repo()?, number()?, &string("body")?)?),
        "edit" => text(&client.edit_comment(&repo()?, get(&args, "id")?, &string("body")?)?),
        "delete" => text(&client.delete_comment(&repo()?, get(&args, "id")?)?),
        "review" => {
            let line = match args["path"].as_str() {
                Some(path) => {
                    Some(LineRef { path: path.into(), new: get(&args, "new")?, old: get(&args, "old")? })
                }
                None => None,
            };
            let event = string("event")?;
            // The commit that was on screen, not one that was pushed since.
            let commit = string("commit")?;
            text(&client.review(&repo()?, number()?, &event, &string("body")?, &commit, line.as_ref())?)
        }
        "merge" => text(&client.merge(&repo()?, number()?, &string("style")?, &string("sha")?)?),
        "set_open" => text(&client.set_open(&repo()?, number()?, get(&args, "open")?)?),
        "rename" => text(&client.rename(&repo()?, number()?, &string("title")?)?.title),
        "remove_wip" => text(&client.remove_wip(&repo()?, number()?)?.title),
        "suggest" => {
            let people = client.find_people(&string("text")?)?;
            text(&people.iter().map(view::Person::from).collect::<Vec<_>>())
        }
        "link" => text(&client.parse_link(&string("url")?).map(|(subject, anchor)| {
            json!({ "repo": subject.repo, "number": subject.number, "anchor": anchor.unwrap_or(0) })
        })),
        _ => bail!("nothing is called {name}"),
    }
}

impl Session {
    fn pulls(&self) -> Result<api::Pulls> {
        // Looking through every repository is expensive, so it happens on every tenth look.
        let look = {
            let mut looks = lock(&self.looks);
            *looks += 1;
            *looks - 1
        };
        if look % 10 == 0 {
            let repos = self.client.repos()?;
            *lock(&self.commented) = self.client.comment_candidates(&repos);
            *lock(&self.repos) = repos;
        }
        let others = lock(&self.commented).clone();
        let pulls = self.client.pulls(&self.me, &others, &self.talks)?;
        if look % 10 == 0 {
            *lock(&self.commented) = pulls.commented.clone();
        }
        Ok(pulls)
    }

    fn notifications(&self, read_too: bool) -> Result<Vec<Notification>> {
        let mut list = self.client.notifications(read_too)?;
        let previews = api::side_by_side(&list, |item| {
            let key = (item.id, item.updated_at);
            if let Some(known) = lock(&self.previews).get(&key) {
                return known.clone();
            }
            let preview = self.client.preview(item, &self.me);
            lock(&self.previews).insert(key, preview.clone());
            preview
        });
        for (item, preview) in list.iter_mut().zip(previews) {
            item.preview = preview;
        }
        list.sort_by_key(|item| std::cmp::Reverse(item.updated_at));
        Ok(list)
    }

    fn inbox(&self) -> Result<Value> {
        let (pulls, notifications) = std::thread::scope(|scope| {
            let pulls = scope.spawn(|| self.pulls());
            let notifications = self.notifications(true);
            (pulls.join().unwrap_or_else(|_| bail!("a request crashed")), notifications)
        });
        let notifications = notifications?;
        // The same pull request does not need two rows, but reading it settles its notification.
        let mut waiting: Vec<Row> = pulls?.waiting.iter().map(Row::waiting).collect();
        let mut rows: Vec<Row> = notifications.iter().map(Row::notification).collect();
        for row in &mut waiting {
            if let Some(twin) =
                rows.iter().position(|other| other.number == row.number && other.repo == row.repo)
            {
                row.id = if rows[twin].unread { rows[twin].id } else { 0 };
                row.mention |= rows[twin].mention;
                rows.remove(twin);
            }
        }
        Ok(json!({ "waiting": waiting, "notifications": rows }))
    }

    /// Unread notifications nobody was told about yet, and the ids of all unread ones. The first
    /// time it only takes note of them.
    fn news(&self) -> Result<Value> {
        static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
        let _guard = lock(&ONE_AT_A_TIME);
        let place = place(self, "told", "").context("no folder")?;
        let told: Option<HashMap<i64, i64>> =
            std::fs::read(&place).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok());
        let list = self.client.notifications(false)?;
        let stamp = |item: &Notification| item.updated_at.timestamp_millis();
        let mut now: HashMap<i64, i64> = list.iter().map(|item| (item.id, stamp(item))).collect();
        let mut rows = Vec::new();
        if let Some(told) = &told {
            let new: Vec<&Notification> =
                list.iter().filter(|item| told.get(&item.id).is_none_or(|at| *at < stamp(item))).collect();
            let previews = api::side_by_side(&new, |item| self.client.preview(item, &self.me));
            for (item, preview) in new.into_iter().zip(previews) {
                let item = Notification { preview, ..item.clone() };
                rows.push(Row::notification(&item));
            }
            // Read ones may become unread again without anything new in them.
            for (id, at) in told {
                now.entry(*id).or_insert(*at);
            }
        }
        write(&place, &serde_json::to_vec(&now)?)?;
        let unread: Vec<i64> = list.iter().map(|item| item.id).collect();
        Ok(json!({ "rows": rows, "unread": unread }))
    }

    fn conversation(&self, repo: &str, number: u64) -> Result<String> {
        let details = self.client.details(repo, number)?;
        let out = text(&view::conversation(&details, &self.client.base, repo, &self.me))?;
        lock(&self.seen).insert(format!("{repo}#{number}"), details);
        Ok(out)
    }
}

/// An avatar or a picture in a comment.
pub fn picture(url: &str) -> Option<Vec<u8>> {
    let reply = session().ok()?.client.fetch(url, &[]).ok()?;
    (reply.status == 200).then_some(reply.body)
}
