//! Blocking Forgejo REST client. Call it from the background executor.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use chrono::{DateTime, Utc};
use gpui_kit::http_client::{self, AsyncBody, HttpClient};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};
use ureq::http;

use crate::i18n::t;
use crate::markdown::Media;
use crate::video::Part;
use crate::{auth, markdown, store};

const PAGE: usize = 50;
const MAX_PAGES: usize = 40;
const BODY_LIMIT: u64 = 64 * 1024 * 1024;

#[derive(Clone, Serialize, Deserialize)]
pub struct Tokens {
    pub access: String,
    /// Empty for a personal access token, which does not expire this way.
    #[serde(default)]
    pub refresh: String,
    #[serde(default)]
    pub expires: Option<DateTime<Utc>>,
}

/// Forgejo writes `null` where a list or text is empty.
fn null<'de, D: Deserializer<'de>, T: Default + Deserialize<'de>>(d: D) -> Result<T, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct User {
    pub login: String,
    #[serde(deserialize_with = "null")]
    pub full_name: String,
    #[serde(deserialize_with = "null")]
    pub avatar_url: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default, Debug)]
pub enum Kind {
    #[default]
    Pull,
    Issue,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default, Debug)]
pub enum State {
    #[default]
    Open,
    Draft,
    Closed,
    Merged,
}

/// What a tab shows.
#[derive(Clone, PartialEq, Serialize, Deserialize, Default, Debug)]
pub struct Subject {
    pub repo: String,
    /// 0 is the repository itself.
    pub number: u64,
    #[serde(default)]
    pub kind: Kind,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub state: State,
}

impl Subject {
    pub fn same(&self, other: &Subject) -> bool {
        self.number == other.number && self.repo.eq_ignore_ascii_case(&other.repo)
    }

    pub fn path(&self) -> String {
        match (self.number, self.kind) {
            (0, _) => self.repo.clone(),
            (number, Kind::Pull) => format!("{}/pulls/{number}", self.repo),
            (number, Kind::Issue) => format!("{}/issues/{number}", self.repo),
        }
    }
}

/// One thing somebody wrote in a pull request or issue.
#[derive(Clone, PartialEq, Default, Debug)]
pub struct Message {
    /// 0 is the description.
    pub id: i64,
    pub login: String,
    pub text: String,
}

/// What a menu or button is about: all of a subject, or one message in it.
#[derive(Clone, PartialEq, Default, Debug)]
pub struct Spot {
    pub subject: Subject,
    pub message: Option<Message>,
}

impl From<&Subject> for Spot {
    fn from(subject: &Subject) -> Self {
        Self { subject: subject.clone(), message: None }
    }
}

impl Spot {
    pub fn same(&self, other: &Spot) -> bool {
        let id = |spot: &Spot| spot.message.as_ref().map(|message| message.id);
        self.subject.same(&other.subject) && id(self) == id(other)
    }

    pub fn path(&self) -> String {
        match &self.message {
            Some(message) if message.id != 0 => {
                format!("{}#issuecomment-{}", self.subject.path(), message.id)
            }
            _ => self.subject.path(),
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Repo {
    pub full_name: String,
    #[serde(deserialize_with = "null")]
    pub description: String,
    #[serde(deserialize_with = "null")]
    pub open_issues_count: u64,
    #[serde(deserialize_with = "null")]
    pub open_pr_counter: u64,
    pub private: bool,
    pub archived: bool,
    pub allow_merge_commits: bool,
    pub allow_rebase: bool,
    pub allow_rebase_explicit: bool,
    pub allow_squash_merge: bool,
    pub allow_fast_forward_only_merge: bool,
    #[serde(deserialize_with = "null")]
    pub default_merge_style: String,
    #[serde(deserialize_with = "null")]
    pub permissions: Permissions,
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Permissions {
    pub push: bool,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct NotificationSubject {
    #[serde(deserialize_with = "null")]
    pub title: String,
    #[serde(deserialize_with = "null")]
    pub url: String,
    #[serde(deserialize_with = "null")]
    pub html_url: String,
    #[serde(deserialize_with = "null")]
    pub latest_comment_url: String,
    #[serde(rename = "type", deserialize_with = "null")]
    pub kind: String,
    #[serde(deserialize_with = "null")]
    pub state: String,
}

#[derive(Clone, Deserialize)]
pub struct Notification {
    pub id: i64,
    pub repository: Repo,
    #[serde(default)]
    pub subject: NotificationSubject,
    #[serde(default)]
    pub unread: bool,
    pub updated_at: DateTime<Utc>,
    /// Filled in afterwards.
    #[serde(skip)]
    pub preview: Option<Preview>,
}

/// The newest thing behind a notification.
#[derive(Clone)]
pub struct Preview {
    pub user: User,
    pub text: String,
    /// Where it is in the conversation.
    pub event: Option<i64>,
    pub mention: bool,
}

/// Something a person said in a pull request.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub id: i64,
    pub login: String,
    pub avatar_url: String,
    pub text: String,
    pub time: DateTime<Utc>,
    pub mention: bool,
}

/// The conversation of a pull request, seen by one user.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Talk {
    pub took_part: bool,
    pub last: Option<Word>,
}

/// An open pull request in which the next word is yours.
#[derive(Clone, PartialEq)]
pub struct Waiting {
    pub issue: Issue,
    /// `None` when a review is requested and nobody has said anything yet.
    pub last: Option<Word>,
    pub review: bool,
}

impl Waiting {
    /// Changes when somebody says something new.
    pub fn stamp(&self) -> i64 {
        self.last.as_ref().map_or(0, |word| word.id)
    }

    pub fn time(&self) -> DateTime<Utc> {
        self.last.as_ref().map_or(self.issue.updated_at, |word| word.time)
    }
}

/// Newest entry of a conversation by path and `updated_at`, so only changed ones are read again.
pub type Talks = Mutex<std::collections::HashMap<String, (DateTime<Utc>, Talk)>>;

pub struct Pulls {
    pub requested: Vec<Issue>,
    pub created: Vec<Issue>,
    pub assigned: Vec<Issue>,
    /// Reviewed, commented or mentioned in, and in none of the lists above.
    pub involved: Vec<Issue>,
    pub waiting: Vec<Waiting>,
    /// Keep only comment-only matches between repository scans.
    pub commented: Vec<Issue>,
}

impl Notification {
    /// `None` for commits and repository notices, which have no page in the app.
    pub fn target(&self) -> Option<Subject> {
        let number = self.subject.url.rsplit('/').next()?.parse().ok()?;
        let kind = match self.subject.kind.as_str() {
            "Pull" => Kind::Pull,
            "Issue" => Kind::Issue,
            _ => return None,
        };
        Some(Subject {
            repo: self.repository.full_name.clone(),
            number,
            kind,
            title: self.subject.title.clone(),
            state: match self.subject.state.as_str() {
                "merged" => State::Merged,
                "closed" => State::Closed,
                _ => State::Open,
            },
        })
    }

    pub fn stamp(&self) -> String {
        self.updated_at.to_rfc3339()
    }
}

fn comment_anchor(url: &str) -> Option<i64> {
    url.rsplit_once("#issuecomment-")?.1.parse().ok()
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Label {
    pub name: String,
    pub color: String,
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PullMeta {
    pub merged: bool,
    pub draft: bool,
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct RepoMeta {
    pub full_name: String,
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Attachment {
    pub name: String,
    pub browser_download_url: String,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct Issue {
    pub number: u64,
    #[serde(default)]
    pub title: String,
    #[serde(default, deserialize_with = "null")]
    pub body: String,
    #[serde(default, deserialize_with = "null")]
    pub assets: Vec<Attachment>,
    #[serde(default, deserialize_with = "null")]
    pub user: User,
    #[serde(default)]
    pub state: String,
    #[serde(default, deserialize_with = "null")]
    pub labels: Vec<Label>,
    #[serde(default, deserialize_with = "null")]
    pub assignees: Vec<User>,
    #[serde(default)]
    pub comments: u64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    #[serde(default)]
    pub pull_request: Option<PullMeta>,
    #[serde(default, deserialize_with = "null")]
    pub repository: RepoMeta,
}

impl Issue {
    pub fn subject(&self, repo: &str) -> Subject {
        let repo = if self.repository.full_name.is_empty() { repo } else { &self.repository.full_name };
        Subject {
            repo: repo.to_owned(),
            number: self.number,
            kind: if self.pull_request.is_some() { Kind::Pull } else { Kind::Issue },
            title: self.title.clone(),
            state: match (&self.pull_request, self.state.as_str()) {
                (Some(PullMeta { merged: true, .. }), _) => State::Merged,
                (_, "closed") => State::Closed,
                (Some(PullMeta { draft: true, .. }), _) => State::Draft,
                _ => State::Open,
            },
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Branch {
    #[serde(rename = "ref")]
    pub name: String,
    pub label: String,
    pub sha: String,
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Pull {
    pub mergeable: bool,
    pub merged: bool,
    #[serde(deserialize_with = "null")]
    pub merge_commit_sha: String,
    #[serde(deserialize_with = "null")]
    pub additions: u64,
    #[serde(deserialize_with = "null")]
    pub deletions: u64,
    #[serde(deserialize_with = "null")]
    pub changed_files: u64,
    #[serde(deserialize_with = "null")]
    pub requested_reviewers: Vec<User>,
    pub base: Branch,
    pub head: Branch,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct Event {
    pub id: i64,
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default, deserialize_with = "null")]
    pub user: User,
    #[serde(default, deserialize_with = "null")]
    pub body: String,
    #[serde(default, deserialize_with = "null")]
    pub assets: Vec<Attachment>,
    pub created_at: DateTime<Utc>,
    #[serde(default, deserialize_with = "null")]
    pub review_id: i64,
    #[serde(default)]
    pub label: Option<Label>,
    #[serde(default, deserialize_with = "null")]
    pub old_title: String,
    #[serde(default, deserialize_with = "null")]
    pub new_title: String,
    #[serde(default)]
    pub assignee: Option<User>,
    #[serde(default, deserialize_with = "null")]
    pub removed_assignee: bool,
    #[serde(default)]
    pub ref_issue: Option<Issue>,
    /// The comment in `ref_issue` that mentions this.
    #[serde(default)]
    pub ref_comment: Option<RefComment>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct RefComment {
    pub id: i64,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct Review {
    pub id: i64,
    #[serde(default, deserialize_with = "null")]
    pub user: User,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub dismissed: bool,
    #[serde(default)]
    pub comments_count: u64,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct ReviewComment {
    pub id: i64,
    #[serde(default, deserialize_with = "null")]
    pub user: User,
    #[serde(default, deserialize_with = "null")]
    pub body: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub diff_hunk: String,
    /// Line in the commit that wrote it, 0 when the comment is on a removed line. Later commits may
    /// have moved it, and only `diff_hunk` says what it is about.
    #[serde(default, deserialize_with = "null")]
    pub position: u32,
    #[serde(default, deserialize_with = "null")]
    pub original_position: u32,
    #[serde(default, deserialize_with = "null")]
    pub pull_request_review_id: i64,
    #[serde(default)]
    pub resolver: Option<User>,
    pub created_at: DateTime<Utc>,
}

#[derive(Clone, Deserialize)]
pub struct Commit {
    pub sha: String,
    pub commit: CommitInfo,
    #[serde(default, deserialize_with = "null")]
    pub author: User,
}

#[derive(Clone, Deserialize)]
pub struct CommitInfo {
    #[serde(default)]
    pub message: String,
    pub author: Signature,
}

#[derive(Clone, Deserialize)]
pub struct Signature {
    #[serde(default)]
    pub name: String,
    pub date: DateTime<Utc>,
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Check {
    pub context: String,
    pub status: String,
    #[serde(deserialize_with = "null")]
    pub description: String,
    #[serde(deserialize_with = "null")]
    pub target_url: String,
}

#[derive(Default, Deserialize)]
struct CombinedStatus {
    #[serde(default, deserialize_with = "null")]
    statuses: Vec<Check>,
}

/// Everything a pull request or issue tab needs, loaded together.
#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct Details {
    pub issue: Issue,
    pub pull: Option<Pull>,
    pub repo: Repo,
    pub events: Vec<Event>,
    pub reviews: Vec<Review>,
    pub review_comments: Vec<ReviewComment>,
    pub checks: Vec<Check>,
}

#[derive(Debug)]
pub struct SignedOut;

impl std::fmt::Display for SignedOut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(t(
            "Die Anmeldung ist abgelaufen. Bitte melde dich neu an.",
            "Your sign-in has expired. Please sign in again.",
        ))
    }
}

impl std::error::Error for SignedOut {}

fn agent() -> &'static ureq::Agent {
    static AGENT: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(45)))
            .timeout_connect(Some(Duration::from_secs(10)))
            .http_status_as_error(false)
            .user_agent(concat!("amboso/", env!("CARGO_PKG_VERSION")))
            .build()
            .into()
    })
}

struct Reply {
    status: u16,
    headers: http::HeaderMap,
    body: Vec<u8>,
}

fn send(method: &str, url: &str, headers: &[(&str, &str)], body: Option<Vec<u8>>) -> Result<Reply> {
    let mut request = http::Request::builder().method(method).uri(url);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let mut response = match body {
        Some(body) => agent().run(request.body(body)?),
        None if matches!(method, "GET" | "DELETE") => agent().run(request.body(())?),
        None => agent().run(request.body(Vec::new())?),
    }
    .context(t("Der Server ist nicht erreichbar", "The server cannot be reached"))?;
    let bytes = response.body_mut().with_config().limit(BODY_LIMIT).read_to_vec()?;
    Ok(Reply { status: response.status().as_u16(), headers: response.headers().clone(), body: bytes })
}

fn check(reply: Reply) -> Result<Reply> {
    if (200..300).contains(&reply.status) {
        return Ok(reply);
    }
    let detail = serde_json::from_slice::<Value>(&reply.body)
        .ok()
        .and_then(|value| {
            ["message", "error_description", "error"]
                .iter()
                .find_map(|key| value[*key].as_str().filter(|text| !text.is_empty()).map(str::to_owned))
        })
        .unwrap_or_default();
    bail!("{} {}. {detail}", t("Der Server meldet Fehler", "The server reports error"), reply.status)
}

pub fn get_json(url: &str) -> Result<Value> {
    let reply = check(send("GET", url, &[("Accept", "application/json")], None)?)?;
    Ok(serde_json::from_slice(&reply.body)?)
}

pub fn token_request(base: &str, form: &[(&str, &str)]) -> Result<Tokens> {
    #[derive(Deserialize)]
    struct Answer {
        access_token: String,
        #[serde(default)]
        refresh_token: String,
        #[serde(default)]
        expires_in: i64,
    }
    let body = url::form_urlencoded::Serializer::new(String::new()).extend_pairs(form).finish();
    let reply = send(
        "POST",
        &format!("{base}/login/oauth/access_token"),
        &[("Content-Type", "application/x-www-form-urlencoded"), ("Accept", "application/json")],
        Some(body.into_bytes()),
    )?;
    // Only a clear "no" from the server ends a session, an outage must not.
    if matches!(reply.status, 400 | 401) {
        return Err(anyhow!(SignedOut));
    }
    let answer: Answer = serde_json::from_slice(&check(reply)?.body)?;
    Ok(Tokens {
        access: answer.access_token,
        refresh: answer.refresh_token,
        expires: (answer.expires_in > 0).then(|| Utc::now() + chrono::Duration::seconds(answer.expires_in)),
    })
}

#[derive(Deserialize)]
pub struct Reaction {
    pub content: String,
    pub user: User,
}

pub struct Client {
    pub base: String,
    pub issuer: String,
    /// The name this login is stored under.
    pub key: String,
    /// Which login of this account it is, see `store::round`.
    round: u64,
    tokens: Mutex<Tokens>,
}

impl Client {
    pub fn new(base: String, issuer: String, tokens: Tokens) -> Self {
        Self { key: base.clone(), base, issuer, round: 0, tokens: Mutex::new(tokens) }
    }

    pub fn with_key(self, key: String, round: u64) -> Self {
        Self { key, round, ..self }
    }

    fn lock(&self) -> MutexGuard<'_, Tokens> {
        self.tokens.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The current token. Holding the lock while refreshing keeps parallel requests from
    /// spending the same one-time refresh token twice.
    fn access_token(&self, rejected: Option<&str>) -> Result<String> {
        let mut tokens = self.lock();
        let expired = tokens.expires.is_some_and(|at| at < Utc::now() + chrono::Duration::seconds(60));
        let refused = rejected.is_some_and(|token| token == tokens.access);
        if !expired && !refused {
            return Ok(tokens.access.clone());
        }
        if tokens.refresh.is_empty() {
            return Err(anyhow!(SignedOut));
        }
        let fresh = token_request(
            &self.base,
            &[
                ("client_id", auth::CLIENT_ID),
                ("grant_type", "refresh_token"),
                ("refresh_token", &tokens.refresh),
            ],
        )?;
        *tokens = fresh;
        if let Err(error) = store::renew_tokens(&self.key, self.round, &tokens) {
            eprintln!("amboso: could not store the renewed login: {error:#}");
        }
        Ok(tokens.access.clone())
    }

    fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Vec<u8>> {
        self.request(method, path, "application/json", body.map(serde_json::to_vec).transpose()?)
    }

    fn request(
        &self,
        method: &str,
        path: &str,
        content_type: &str,
        body: Option<Vec<u8>>,
    ) -> Result<Vec<u8>> {
        let url = format!("{}/api/v1{path}", self.base);
        let mut rejected = None;
        loop {
            let token = self.access_token(rejected.as_deref())?;
            let reply = send(
                method,
                &url,
                &[("Authorization", &format!("Bearer {token}")), ("Content-Type", content_type)],
                body.clone(),
            )?;
            if reply.status == 401 {
                if rejected.is_some() {
                    return Err(anyhow!(SignedOut));
                }
                rejected = Some(token);
                continue;
            }
            return Ok(check(reply)?.body);
        }
    }

    fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        serde_json::from_slice(&self.call("GET", path, None)?)
            .with_context(|| format!("{path}: {}", t("unerwartete Antwort", "unexpected answer")))
    }

    /// All pages of a list. Servers may cap the page size, so only an empty page is the end.
    fn get_all<T: DeserializeOwned>(&self, path: &str) -> Result<Vec<T>> {
        let separator = if path.contains('?') { '&' } else { '?' };
        let mut all = Vec::new();
        let mut size = None;
        for page in 1..=MAX_PAGES {
            let batch: Option<Vec<T>> = self.get(&format!("{path}{separator}page={page}&limit={PAGE}"))?;
            let batch = batch.unwrap_or_default();
            let count = batch.len();
            all.extend(batch);
            if count == 0 || count < *size.get_or_insert(count) || (page == 1 && count < 10) {
                break;
            }
        }
        Ok(all)
    }

    pub fn me(&self) -> Result<User> {
        self.get("/user")
    }

    pub fn notifications(&self, read_too: bool) -> Result<Vec<Notification>> {
        if read_too {
            return self.get(&format!("/notifications?all=true&limit={PAGE}"));
        }
        self.get_all("/notifications?status-types=unread&status-types=pinned")
    }

    /// Who wrote the newest comment, how it starts and where it is.
    pub fn preview(&self, notification: &Notification, me: &str) -> Option<Preview> {
        #[derive(Deserialize)]
        struct Comment {
            #[serde(default, deserialize_with = "null")]
            user: User,
            #[serde(default, deserialize_with = "null")]
            body: String,
        }
        let mention = |body: &str| markdown::mentions(body, me);
        // The server only names the newest plain comment, even if the news is a review or a merge.
        if let Some(target) = notification.target() {
            let since = notification.updated_at - chrono::Duration::minutes(2);
            let path = format!(
                "/repos/{}/issues/{}/timeline?limit=50&since={}",
                target.repo,
                target.number,
                since.format("%Y-%m-%dT%H:%M:%SZ")
            );
            let events: Option<Vec<Event>> = self.get(&path).ok();
            let talked_before = !notification.subject.latest_comment_url.is_empty();
            let newest = events
                .into_iter()
                .flatten()
                // Your own answer right after it is not the news.
                .filter(|event| event.user.login != me)
                .filter_map(|event| Some((news_text(&event, talked_before)?, event)))
                .next_back();
            if let Some((text, event)) = newest {
                return Some(Preview {
                    text,
                    event: Some(event.id),
                    mention: mention(&event.body),
                    user: event.user,
                });
            }
        }
        let latest = &notification.subject.latest_comment_url;
        let url = [latest, &notification.subject.url].into_iter().find(|url| !url.is_empty())?;
        let path = url.split_once("/api/v1")?.1;
        let comment: Comment = self.get(path).ok()?;
        Some(Preview {
            text: first_words(&comment.body),
            event: latest.rsplit_once("/comments/").and_then(|(_, id)| id.parse().ok()),
            mention: mention(&comment.body),
            user: comment.user,
        })
    }

    pub fn mark_read(&self, id: i64) -> Result<()> {
        self.call("PATCH", &format!("/notifications/threads/{id}?to-status=read"), None).map(drop)
    }

    pub fn mark_all_read(&self, until: DateTime<Utc>) -> Result<()> {
        let query = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("last_read_at", &until.to_rfc3339())
            .append_pair("to-status", "read")
            .finish();
        self.call("PUT", &format!("/notifications?{query}"), None).map(drop)
    }

    /// `filter` is one of the flags of `/repos/issues/search`, such as `review_requested`.
    pub fn search(&self, kind: Kind, filter: &str) -> Result<Vec<Issue>> {
        let kind = if kind == Kind::Pull { "pulls" } else { "issues" };
        self.get(&format!("/repos/issues/search?type={kind}&state=open&{filter}=true&limit={PAGE}"))
    }

    pub fn comment_candidates(&self, repos: &[Repo]) -> Vec<Issue> {
        // Repositories you belong to, not everything that is public on the server.
        let busy: Vec<&Repo> = repos.iter().filter(|repo| repo.open_pr_counter > 0).take(60).collect();
        let others = side_by_side(&busy, |repo| {
            let mut items = self.repo_items(&repo.full_name, Kind::Pull, true).unwrap_or_default();
            for item in &mut items {
                item.repository.full_name = repo.full_name.clone();
            }
            items
        });
        others.into_iter().flatten().filter(|issue| issue.comments > 0).collect()
    }

    /// Every open pull request you have to do with, and those that wait for you. The server can
    /// filter by review and mention, but not by "has commented". That comes from the conversations.
    pub fn pulls(&self, me: &str, others: &[Issue], talks: &Talks) -> Result<Pulls> {
        let (requested, created, assigned, mut involved) = std::thread::scope(|scope| {
            let search = |filter: &'static str| scope.spawn(move || self.search(Kind::Pull, filter));
            let jobs = ["review_requested", "created", "assigned", "reviewed", "mentioned"].map(search);
            let [requested, created, assigned, reviewed, mentioned] = jobs.map(join);
            let mut involved = reviewed?;
            involved.extend(mentioned?);
            anyhow::Ok((requested?, created?, assigned?, involved))
        })?;
        let has = |list: &[Issue], issue: &Issue| {
            list.iter().any(|other| other.subject("").same(&issue.subject("")))
        };
        let mut all: Vec<Issue> = Vec::new();
        for issue in requested.iter().chain(&created).chain(&assigned).chain(&involved) {
            if !has(&all, issue) {
                all.push(issue.clone());
            }
        }
        let sure = all.len();
        for issue in others {
            if !has(&all, issue) {
                all.push(issue.clone());
            }
        }
        let read = side_by_side(&all, |issue| self.talk(issue, me, talks));
        let mut waiting = Vec::new();
        let mut commented = Vec::new();
        for (index, (issue, talk)) in all.iter().zip(read).enumerate() {
            // One unreadable conversation must not empty the lists.
            let Ok(talk) = talk else { continue };
            if index >= sure {
                if !talk.took_part {
                    continue;
                }
                commented.push(issue.clone());
                involved.push(issue.clone());
            }
            let review = has(&requested, issue);
            if review || talk.last.as_ref().is_some_and(|word| word.login != me) {
                waiting.push(Waiting { issue: issue.clone(), last: talk.last, review });
            }
        }
        waiting.sort_by_key(|item| std::cmp::Reverse(item.time()));
        let mut rest: Vec<Issue> = Vec::new();
        for issue in involved {
            if ![&requested, &created, &assigned, &rest].iter().any(|list| has(list, &issue)) {
                rest.push(issue);
            }
        }
        rest.sort_by_key(|issue| std::cmp::Reverse(issue.updated_at));
        Ok(Pulls { requested, created, assigned, involved: rest, waiting, commented })
    }

    fn talk(&self, issue: &Issue, me: &str, talks: &Talks) -> Result<Talk> {
        let subject = issue.subject("");
        let known = talks.lock().unwrap_or_else(PoisonError::into_inner).get(&subject.path()).cloned();
        if let Some((_, talk)) = known.filter(|(at, _)| *at == issue.updated_at) {
            return Ok(talk);
        }
        let events: Vec<Event> =
            self.get_all(&format!("/repos/{}/issues/{}/timeline", subject.repo, subject.number))?;
        let talk = read_talk(&events, me);
        talks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(subject.path(), (issue.updated_at, talk.clone()));
        Ok(talk)
    }

    pub fn search_text(&self, text: &str) -> Result<Vec<Issue>> {
        let query = url::form_urlencoded::Serializer::new(String::new()).append_pair("q", text).finish();
        self.get(&format!("/repos/issues/search?state=all&limit=20&{query}"))
    }

    /// Who and what a comment in `repo` most likely names: its people, and the newest pull requests
    /// and issues.
    pub fn suggestions(&self, repo: &str) -> Result<(Vec<User>, Vec<Issue>)> {
        std::thread::scope(|scope| {
            // Some servers show these only to members. The search for people still works then.
            let people = scope.spawn(|| self.get::<Vec<User>>(&format!("/repos/{repo}/assignees")));
            let issues = self.get(&format!("/repos/{repo}/issues?state=all&limit={PAGE}"))?;
            let mut people = join(people).unwrap_or_default();
            people.extend(self.find_people("").unwrap_or_default());
            Ok((people, issues))
        })
    }

    pub fn find_people(&self, text: &str) -> Result<Vec<User>> {
        #[derive(Deserialize)]
        struct Found {
            data: Vec<User>,
        }
        let query = url::form_urlencoded::Serializer::new(String::new()).append_pair("q", text).finish();
        self.get(&format!("/users/search?limit=20&{query}")).map(|found: Found| found.data)
    }

    pub fn find_in_repo(&self, repo: &str, text: &str) -> Result<Vec<Issue>> {
        let query = url::form_urlencoded::Serializer::new(String::new()).append_pair("q", text).finish();
        self.get(&format!("/repos/{repo}/issues?state=all&limit=20&{query}"))
    }

    pub fn find_number(&self, repo: &str, number: u64) -> Result<Issue> {
        self.get(&format!("/repos/{repo}/issues/{number}"))
    }

    pub fn repos(&self) -> Result<Vec<Repo>> {
        let mut repos: Vec<Repo> = self.get_all("/user/repos")?;
        repos.retain(|repo| !repo.archived);
        repos.sort_by_key(|repo| repo.full_name.to_lowercase());
        Ok(repos)
    }

    pub fn repo_items(&self, repo: &str, kind: Kind, open: bool) -> Result<Vec<Issue>> {
        let kind = if kind == Kind::Pull { "pulls" } else { "issues" };
        let state = if open { "open" } else { "closed" };
        self.get(&format!("/repos/{repo}/issues?type={kind}&state={state}&limit={PAGE}"))
    }

    pub fn details(&self, repo: &str, number: u64) -> Result<Details> {
        let issue_path = format!("/repos/{repo}/issues/{number}");
        let pull_path = format!("/repos/{repo}/pulls/{number}");
        // Independent requests side by side: this decides how fast a tab opens.
        std::thread::scope(|scope| {
            let events = scope.spawn(|| self.get_all::<Event>(&format!("{issue_path}/timeline")));
            let repo_info = scope.spawn(|| self.get::<Repo>(&format!("/repos/{repo}")));
            let issue: Issue = self.get(&issue_path)?;
            let (mut pull, mut reviews, mut review_comments, mut checks) = (None, vec![], vec![], vec![]);
            if issue.pull_request.is_some() {
                let review_job = scope.spawn(|| {
                    let reviews: Vec<Review> = self.get_all(&format!("{pull_path}/reviews"))?;
                    let mut comments = Vec::new();
                    for review in reviews.iter().filter(|review| review.comments_count > 0) {
                        let list: Option<Vec<ReviewComment>> =
                            self.get(&format!("{pull_path}/reviews/{}/comments", review.id))?;
                        comments.extend(list.unwrap_or_default());
                    }
                    comments.sort_by_key(|comment: &ReviewComment| comment.created_at);
                    anyhow::Ok((reviews, comments))
                });
                let data: Pull = self.get(&pull_path)?;
                // Checks are extra information. A server without them must not break the tab.
                checks = self
                    .get::<CombinedStatus>(&format!("/repos/{repo}/commits/{}/status", data.head.sha))
                    .unwrap_or_default()
                    .statuses;
                pull = Some(data);
                (reviews, review_comments) = join(review_job)?;
            }
            Ok(Details {
                issue,
                pull,
                repo: join(repo_info)?,
                events: join(events)?,
                reviews,
                review_comments,
                checks,
            })
        })
    }

    /// A cheap look at whether an open tab is out of date: a comment, review or push changes the
    /// issue itself, checks do not.
    pub fn changed(&self, repo: &str, seen: &Details) -> Result<bool> {
        let issue: Issue = self.get(&format!("/repos/{repo}/issues/{}", seen.issue.number))?;
        if issue.updated_at != seen.issue.updated_at || issue.comments != seen.issue.comments {
            return Ok(true);
        }
        let Some(pull) = &seen.pull else { return Ok(false) };
        let status = self.get::<CombinedStatus>(&format!("/repos/{repo}/commits/{}/status", pull.head.sha));
        Ok(status.is_ok_and(|status| status.statuses != seen.checks))
    }

    pub fn commits(&self, repo: &str, number: u64) -> Result<Vec<Commit>> {
        self.get_all(&format!("/repos/{repo}/pulls/{number}/commits?files=false&verification=false"))
    }

    /// The commit that the changes lead to, and the changes. Its lines are what comments are about.
    /// It is empty if the server does not tell, as it does when the target branch is gone.
    pub fn diff(&self, repo: &str, number: u64) -> Result<(String, String)> {
        #[derive(Deserialize)]
        struct Newest {
            sha: String,
        }
        // Not the head of the pull request: after a push that one is ahead of the diff for a moment.
        let head = || {
            let path = format!("/repos/{repo}/pulls/{number}/commits?limit=1&files=false&verification=false");
            let commits: Option<Vec<Newest>> = self.get(&path).unwrap_or_default();
            commits.unwrap_or_default().into_iter().next().map(|commit| commit.sha).unwrap_or_default()
        };
        let mut before = head();
        for _ in 0..5 {
            let bytes = self.call("GET", &format!("/repos/{repo}/pulls/{number}.diff"), None)?;
            let after = head();
            if before == after {
                return Ok((after, String::from_utf8_lossy(&bytes).into_owned()));
            }
            // Something was pushed in between, so nobody knows which one this diff is of.
            before = after;
        }
        bail!(t("Hier wird gerade ständig gepusht.", "Somebody keeps pushing here right now."))
    }

    /// Returns the id of the new comment.
    pub fn comment(&self, repo: &str, number: u64, body: &str) -> Result<i64> {
        let path = format!("/repos/{repo}/issues/{number}/comments");
        let reply: Value =
            serde_json::from_slice(&self.call("POST", &path, Some(&json!({ "body": body })))?)?;
        reply["id"].as_i64().filter(|id| *id > 0).context("Missing comment ID")
    }

    pub fn reactions(
        &self,
        repo: &str,
        number: u64,
        id: i64,
        change: Option<(&str, bool)>,
    ) -> Result<Vec<Reaction>> {
        let target = if id == 0 { number.to_string() } else { format!("comments/{id}") };
        let path = format!("/repos/{repo}/issues/{target}/reactions");
        if let Some((name, remove)) = change {
            self.call(if remove { "DELETE" } else { "POST" }, &path, Some(&json!({"content": name})))?;
        }
        Ok(self.get::<Option<Vec<Reaction>>>(&path)?.unwrap_or_default())
    }

    pub fn delete_comment(&self, repo: &str, id: i64) -> Result<()> {
        self.call("DELETE", &format!("/repos/{repo}/issues/comments/{id}"), None).map(drop)
    }

    pub fn edit_comment(&self, repo: &str, id: i64, body: &str) -> Result<()> {
        self.call("PATCH", &format!("/repos/{repo}/issues/comments/{id}"), Some(&json!({"body":body})))
            .map(drop)
    }

    pub fn upload_image(&self, repo: &str, id: i64, path: &std::path::Path) -> Result<String> {
        let name = path.file_name().and_then(|n| n.to_str()).context("Invalid filename")?;
        self.upload_image_data(repo, id, name, std::fs::File::open(path)?)
    }

    pub fn upload_image_data(
        &self,
        repo: &str,
        id: i64,
        name: &str,
        source: impl std::io::Read,
    ) -> Result<String> {
        use std::io::Read;
        let path = std::path::Path::new(name);
        let ext = path.extension().and_then(|x| x.to_str()).unwrap_or_default().to_ascii_lowercase();
        let mime = match ext.as_str() {
            "jpg" | "jpeg" => "jpeg",
            "svg" => "svg+xml",
            "png" | "webp" | "gif" | "bmp" | "avif" => &ext,
            _ => bail!("{}", t("Bitte ein Bild auswählen", "Choose an image file")),
        };
        let name = name.replace(['"', '\\', '\r', '\n'], "_");
        let boundary = format!("amboso{:016x}", getrandom::u64().map_err(|e| anyhow!("{e}"))?);
        let mut data=format!("--{boundary}\r\nContent-Disposition: form-data; name=\"attachment\"; filename=\"{name}\"\r\nContent-Type: image/{mime}\r\n\r\n").into_bytes();
        let size = source.take(BODY_LIMIT + 1).read_to_end(&mut data)?;
        anyhow::ensure!(
            size > 0 && size as u64 <= BODY_LIMIT,
            "{}",
            t("Bild ist leer oder zu groß", "Image is empty or too large")
        );
        data.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        let asset: Attachment = serde_json::from_slice(&self.request(
            "POST",
            &format!("/repos/{repo}/issues/comments/{id}/assets"),
            &format!("multipart/form-data; boundary={boundary}"),
            Some(data),
        )?)?;
        let url = url::Url::parse(&asset.browser_download_url)?;
        anyhow::ensure!(matches!(url.scheme(), "http" | "https"), "Invalid attachment URL");
        Ok(format!(
            "![{}]({})",
            name.replace(['[', ']', '\\'], "_"),
            url.as_str().replace('(', "%28").replace(')', "%29")
        ))
    }

    /// `event` is `APPROVED`, `REQUEST_CHANGES` or `COMMENT`. `commit` is the one that was looked at:
    /// without it the server takes the newest, which may have other lines and code nobody has seen.
    pub fn review(
        &self,
        repo: &str,
        number: u64,
        event: &str,
        body: &str,
        commit: &str,
        line: Option<&LineRef>,
    ) -> Result<()> {
        let comments: Vec<Value> = line
            .map(|line| {
                json!({
                    "path": line.path, "body": body,
                    "new_position": line.new, "old_position": line.old,
                })
            })
            .into_iter()
            .collect();
        let body = if line.is_some() { "" } else { body };
        self.call(
            "POST",
            &format!("/repos/{repo}/pulls/{number}/reviews"),
            Some(&json!({ "event": event, "body": body, "commit_id": commit, "comments": comments })),
        )
        .map(drop)
    }

    /// `head` makes the server refuse when somebody pushed since the page was loaded.
    pub fn merge(&self, repo: &str, number: u64, style: &str, head: &str) -> Result<()> {
        self.call(
            "POST",
            &format!("/repos/{repo}/pulls/{number}/merge"),
            Some(&json!({ "Do": style, "head_commit_id": head })),
        )
        .map(drop)
    }

    pub fn set_open(&self, repo: &str, number: u64, open: bool) -> Result<()> {
        let state = if open { "open" } else { "closed" };
        self.call("PATCH", &format!("/repos/{repo}/issues/{number}"), Some(&json!({ "state": state })))
            .map(drop)
    }

    /// Links may carry the server's own idea of its address. Bring them to the one we use.
    pub fn localize(&self, url: &str) -> String {
        match url.strip_prefix(&self.issuer) {
            Some(rest) if rest.is_empty() || rest.starts_with(['/', '?', '#']) => {
                format!("{}{rest}", self.base)
            }
            _ => url.to_owned(),
        }
    }

    /// The pull request, issue or repository behind a link to this server, and the comment in it.
    pub fn parse_link(&self, url: &str) -> Option<(Subject, Option<i64>)> {
        let url = self.localize(url);
        let rest = url.strip_prefix(&self.base)?.strip_prefix('/')?;
        let path = rest.split(['?', '#']).next()?;
        let parts: Vec<&str> = path.trim_end_matches('/').split('/').collect();
        let [owner, name, section, number, ..] = parts[..] else { return None };
        let kind = match section {
            "pulls" => Kind::Pull,
            "issues" => Kind::Issue,
            _ => return None,
        };
        let subject = Subject {
            repo: format!("{owner}/{name}"),
            number: number.parse().ok().filter(|number| *number > 0)?,
            kind,
            ..Subject::default()
        };
        // Files and commits of a pull request are web pages, except when a comment is meant.
        let anchor = comment_anchor(rest);
        (parts.len() == 4 || anchor.is_some()).then_some((subject, anchor))
    }

    /// The path of a link to this server.
    fn own_path(&self, url: &str) -> Option<String> {
        let url = self.localize(url);
        url.strip_prefix(&self.base).filter(|rest| rest.starts_with('/')).map(str::to_owned)
    }

    /// Loads something a comment shows. Only our own server gets the token.
    fn fetch(&self, url: &str, headers: &[(&str, &str)]) -> Result<Reply> {
        let token;
        let mut headers = headers.to_vec();
        if self.own_path(url).is_some() {
            token = format!("Bearer {}", self.access_token(None)?);
            headers.push(("Authorization", &token));
        }
        send("GET", &self.localize(url), &headers, None)
    }

    /// The bytes of a file from `start` on, or all of them if the server knows no parts.
    pub fn fetch_part(&self, url: &str, start: u64, length: u64) -> Result<Part> {
        let range = format!("bytes={start}-{}", start + length.max(1) - 1);
        let reply = check(self.fetch(url, &[("Range", &range)])?)?;
        if reply.status != 206 {
            return Ok(Part { start: 0, total: reply.body.len() as u64, bytes: reply.body });
        }
        let (start, total) = reply
            .headers
            .get("content-range")
            .and_then(|value| content_range(value.to_str().ok()?))
            .with_context(|| t("unerwartete Antwort", "unexpected answer"))?;
        Ok(Part { start, total, bytes: reply.body })
    }

    /// Whether a link leads to an attachment on this server. Its address does not say what it is.
    pub fn is_attachment(&self, url: &str) -> bool {
        self.own_path(url).is_some_and(|path| path.contains("/attachments/"))
    }

    /// Whether a link leads to the page about a file in a repository, not to the file.
    pub fn is_file_page(&self, url: &str) -> bool {
        self.own_path(url).is_some_and(|path| path.split('/').nth(3) == Some("src"))
    }

    /// Asks the server what an attachment is.
    pub fn media(&self, url: &str) -> Result<Option<Media>> {
        let reply = check(self.fetch(url, &[("Range", "bytes=0-0")])?)?;
        let kind = reply.headers.get("content-type").and_then(|kind| kind.to_str().ok()).unwrap_or_default();
        Ok(match kind.split('/').next() {
            Some("image") => Some(Media::Image),
            Some("video") => Some(Media::Video),
            _ => None,
        })
    }
}

/// First byte and size of the whole file in `bytes 0-99/1234`.
fn content_range(value: &str) -> Option<(u64, u64)> {
    let (range, total) = value.trim().strip_prefix("bytes ")?.split_once('/')?;
    Some((range.split_once('-')?.0.trim().parse().ok()?, total.trim().parse().ok()?))
}

/// Runs `work` for every item, a few at a time, and keeps the order.
fn side_by_side<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut done: Vec<(usize, R)> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..items.len().min(8))
            .map(|_| {
                scope.spawn(|| {
                    let mut mine = Vec::new();
                    loop {
                        let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(item) = items.get(index) else { return mine };
                        mine.push((index, work(item)));
                    }
                })
            })
            .collect();
        workers.into_iter().filter_map(|worker| worker.join().ok()).flatten().collect()
    });
    done.sort_by_key(|(index, _)| *index);
    done.into_iter().map(|(_, result)| result).collect()
}

/// Comments and reviews count as words. A push does not answer a question.
fn read_talk(events: &[Event], me: &str) -> Talk {
    let mut talk = Talk::default();
    for event in events {
        let text = match event.kind.as_str() {
            "review" => news_text(event, true).unwrap_or_default(),
            "comment" | "code" => first_words(&event.body),
            _ => continue,
        };
        talk.took_part |= event.user.login == me;
        if talk.last.as_ref().is_none_or(|last| last.time <= event.created_at) {
            talk.last = Some(Word {
                id: event.id,
                login: event.user.login.clone(),
                avatar_url: event.user.avatar_url.clone(),
                text,
                time: event.created_at,
                mention: markdown::mentions(&event.body, me),
            });
        }
    }
    talk
}

fn first_words(text: &str) -> String {
    text.split_whitespace().take(40).collect::<Vec<_>>().join(" ")
}

/// What a notification says about an event. `None` for everything that is not worth a line.
fn news_text(event: &Event, talked_before: bool) -> Option<String> {
    let text = match event.kind.as_str() {
        "comment" | "review" if !event.body.trim().is_empty() => return Some(first_words(&event.body)),
        "review" => t("Hat den Code angesehen", "Reviewed the code"),
        "merge_pull" => t("Hat gemergt", "Merged this"),
        "close" => t("Hat geschlossen", "Closed this"),
        "reopen" => t("Hat wieder geöffnet", "Reopened this"),
        // On a new pull request the description says more than the push that came with it.
        "pull_push" if talked_before => t("Hat Commits gepusht", "Pushed commits"),
        _ => return None,
    };
    Some(text.to_owned())
}

fn join<T>(job: std::thread::ScopedJoinHandle<'_, Result<T>>) -> Result<T> {
    job.join().unwrap_or_else(|_| Err(anyhow!("a request crashed")))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineRef {
    pub path: String,
    /// Exactly one of them is not 0.
    pub new: u32,
    pub old: u32,
}

/// Loads avatars, pictures and previews of videos in comments for GPUI. The token goes to our server only.
pub struct ImageHttp(pub Mutex<Option<Arc<Client>>>);

impl HttpClient for ImageHttp {
    fn user_agent(&self) -> Option<&http_client::http::HeaderValue> {
        None
    }

    fn proxy(&self) -> Option<&http_client::Url> {
        None
    }

    fn send(
        &self,
        request: http_client::http::Request<AsyncBody>,
    ) -> futures::future::BoxFuture<'static, anyhow::Result<http_client::Response<AsyncBody>>> {
        let client = self.0.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let url = request.uri().to_string();
        let (sender, receiver) = futures::channel::oneshot::channel();
        std::thread::spawn(move || {
            let reply = match client {
                Some(client) => match markdown::poster_source(&url).map(str::to_owned) {
                    Some(video) => {
                        let fetch = Arc::new(move |start, length| client.fetch_part(&video, start, length));
                        let body = crate::video::poster(fetch);
                        Ok(Reply { status: 200, headers: http::HeaderMap::new(), body })
                    }
                    None => client.fetch(&url, &[]),
                },
                None => self::send("GET", &url, &[], None),
            };
            let _ = sender.send(reply);
        });
        Box::pin(async move {
            let reply = receiver.await??;
            let mut response = http_client::Response::builder().status(reply.status);
            if let Some(kind) = reply.headers.get("content-type") {
                response = response.header("content-type", kind.as_bytes());
            }
            Ok(response.body(AsyncBody::from(reply.body))?)
        })
    }
}

/// Answers every request of a test with what `answer` makes of its first line and its body.
#[cfg(test)]
pub fn serve(answer: impl Fn(&str, &[u8]) -> String + Send + Sync + 'static) -> String {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let answer = std::sync::Arc::new(answer);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let (mut stream, answer) = (stream.unwrap(), answer.clone());
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut head = String::new();
                while !head.ends_with("\r\n\r\n") {
                    if reader.read_line(&mut head).unwrap_or(0) == 0 {
                        return;
                    }
                }
                let size = head.lines().find_map(|line| {
                    line.to_lowercase().strip_prefix("content-length: ").and_then(|size| size.parse().ok())
                });
                let mut body = vec![0; size.unwrap_or(0)];
                reader.read_exact(&mut body).unwrap();
                let text = answer(head.lines().next().unwrap(), &body);
                // No answer stands for a server that fails.
                let status = if text.is_empty() { 500 } else { 200 };
                let size = text.len();
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Length: {size}\r\nConnection: close\r\n\r\n{text}"
                );
            });
        }
    });
    base
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use super::{Client, Event, Kind, Notification, Tokens, read_talk, side_by_side};
    use crate::store;

    fn event(id: i64, kind: &str, user: &str, body: &str) -> Event {
        serde_json::from_value(serde_json::json!({
            "id": id, "type": kind, "user": { "login": user }, "body": body,
            "created_at": format!("2026-12-27T20:{:02}:00Z", id),
        }))
        .unwrap()
    }

    #[test]
    fn parts_of_a_file() {
        assert_eq!(super::content_range("bytes 0-99/1234"), Some((0, 1234)));
        assert_eq!(super::content_range("bytes 100-1233/1234"), Some((100, 1234)));
        for other in ["bytes */1234", "bytes 0-99/*", "0-99/1234", ""] {
            assert_eq!(super::content_range(other), None, "{other}");
        }
        let tokens = Tokens { access: "x".into(), refresh: String::new(), expires: None };
        let client = Client::new("https://g".into(), "https://web".into(), tokens);
        assert!(client.is_attachment("https://g/attachments/a"));
        assert!(client.is_attachment("https://web/o/r/attachments/a"));
        assert!(!client.is_attachment("https://g.evil/attachments/a"));
        assert!(client.is_file_page("https://g/o/r/src/branch/main/a.mp4"));
        assert!(!client.is_file_page("https://g/o/r/raw/branch/main/a.mp4"));
    }

    #[test]
    fn attachment_links_use_the_original_image_name() {
        let issue: super::Issue = serde_json::from_value(serde_json::json!({
            "number": 2, "created_at": "2026-12-28T01:20:12Z", "updated_at": "2026-12-28T01:20:12Z",
            "body": "[Vorher](/attachments/abc) · [Download](/attachments/def)",
            "assets": [
                {"name": "before390.PNG", "browser_download_url": "https://g/attachments/abc"},
                {"name": "notes.pdf", "browser_download_url": "https://g/attachments/def"}
            ]
        }))
        .unwrap();
        let body = crate::markdown::prepare(&issue.body, "https://g", "o/r");
        let images: Vec<_> = issue
            .assets
            .iter()
            .filter(|a| body.contains(&a.browser_download_url) && crate::markdown::image_name(&a.name))
            .map(|a| a.browser_download_url.as_str())
            .collect();
        assert_eq!(images, ["https://g/attachments/abc"]);
    }

    #[test]
    fn the_last_word_decides() {
        let last = |events: &[Event]| read_talk(events, "me").last.map(|word| (word.id, word.login));
        let question = event(1, "comment", "marlow", "und?");
        assert_eq!(last(std::slice::from_ref(&question)), Some((1, "marlow".into())));
        // Pushes, labels and mentions elsewhere are no answer.
        let noise = ["pull_push", "label", "commit_ref"].map(|kind| event(2, kind, "me", "x"));
        assert_eq!(last(&[&[question.clone()][..], &noise].concat()), Some((1, "marlow".into())));
        let answered = [question.clone(), event(3, "comment", "me", "ja")];
        assert_eq!(last(&answered), Some((3, "me".into())));
        assert!(read_talk(&answered, "me").took_part);
        assert!(!read_talk(&[question], "me").took_part);
        // A review without a text is a word as well.
        assert_eq!(last(&[event(4, "review", "ada", "")]), Some((4, "ada".into())));
        assert_eq!(last(&[]), None);
        assert!(read_talk(&[event(5, "comment", "ada", "hi @Me!")], "me").last.unwrap().mention);
    }

    #[test]
    fn parallel_work_keeps_the_order() {
        let items: Vec<usize> = (0..500).collect();
        assert_eq!(side_by_side(&items, |n| n * 2), items.iter().map(|n| n * 2).collect::<Vec<_>>());
        assert!(side_by_side(&[] as &[usize], |n| *n).is_empty());
    }

    #[test]
    fn comment_image_edit_and_delete() {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let client = client(&base, &base);
        let server = std::thread::spawn(move || {
            for (method, path, response) in [
                ("POST", "7/comments", r#"{"id":42}"#),
                ("POST", "comments/42/assets", r#"{"browser_download_url":"https://g/attachments/abc"}"#),
                ("PATCH", "comments/42", "{}"),
                ("GET", "7/reactions", "[]"),
                ("POST", "comments/42/reactions", "{}"),
                ("GET", "comments/42/reactions", r#"[{"content":"heart","user":{"login":"ada"}}]"#),
                ("DELETE", "comments/42/reactions", ""),
                ("GET", "comments/42/reactions", "null"),
                ("DELETE", "comments/42", ""),
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(&stream);
                let mut headers = String::new();
                while !headers.ends_with("\r\n\r\n") {
                    assert!(reader.read_line(&mut headers).unwrap() > 0)
                }
                assert!(headers.starts_with(&format!("{method} /api/v1/repos/o/r/issues/{path} ")));
                let size = headers
                    .lines()
                    .find_map(|line| line.to_lowercase().strip_prefix("content-length: ")?.parse().ok())
                    .unwrap_or(0);
                let mut bytes = vec![0; size];
                reader.read_exact(&mut bytes).unwrap();
                if path.ends_with("assets") {
                    assert!(headers.contains("multipart/form-data; boundary="));
                    assert!(
                        String::from_utf8_lossy(&bytes).contains(r#"name="attachment"; filename="app.png""#)
                    );
                    assert!(bytes.windows(8).any(|w| w == b"\x89PNG\r\n\x1a\n"));
                } else if path.ends_with("reactions") && method != "GET" {
                    assert_eq!(
                        serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(),
                        serde_json::json!({"content":"heart"})
                    );
                } else if method == "PATCH" {
                    assert_eq!(
                        serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["body"],
                        "![app.png](https://g/attachments/abc)"
                    );
                }
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
                    response.len()
                )
                .unwrap();
            }
        });
        let id = client.comment("o/r", 7, "hello").unwrap();
        let markdown = client.upload_image("o/r", id, std::path::Path::new("assets/app.png")).unwrap();
        client.edit_comment("o/r", id, &markdown).unwrap();
        assert!(client.reactions("o/r", 7, 0, None).unwrap().is_empty());
        let added = client.reactions("o/r", 7, id, Some(("heart", false))).unwrap();
        assert_eq!(added[0].user.login, "ada");
        assert!(client.reactions("o/r", 7, id, Some(("heart", true))).unwrap().is_empty());
        client.delete_comment("o/r", id).unwrap();
        server.join().unwrap();
    }

    fn client(base: &str, issuer: &str) -> Client {
        Client::new(
            base.into(),
            issuer.into(),
            Tokens { access: "x".into(), refresh: String::new(), expires: None },
        )
    }

    #[test]
    fn links_to_this_server_become_tabs() {
        let client = client("https://git.a.net", "https://git.b.net");
        let (subject, comment) = client.parse_link("https://git.b.net/o/r/pulls/50#issuecomment-7").unwrap();
        assert_eq!((subject.repo.as_str(), subject.number, subject.kind), ("o/r", 50, Kind::Pull));
        assert_eq!(comment, Some(7));
        assert_eq!(client.parse_link("https://git.a.net/o/r/issues/3").unwrap().0.kind, Kind::Issue);
        assert!(client.parse_link("https://git.a.net/o/r/pulls/3/files#issuecomment-9").is_some());
        for other in [
            "https://git.a.net/o/r",
            "https://git.a.net/o/r/pulls/3/files",
            "https://git.a.net/o/r/issues/new",
            "https://git.a.net.evil.org/o/r/pulls/1",
            "https://git.b.net.evil.org/o/r/pulls/1",
            "https://github.com/o/r/pulls/1",
        ] {
            assert!(client.parse_link(other).is_none(), "{other}");
        }
    }

    #[test]
    fn subpath_servers() {
        let client = client("https://x.org/git", "https://x.org/git");
        assert_eq!(client.parse_link("https://x.org/git/o/r/pulls/1").unwrap().0.repo, "o/r");
        assert!(client.parse_link("https://x.org/o/r/pulls/1").is_none());
    }

    #[test]
    fn notification_without_comment_or_state() {
        let json = r#"{"id":1,"repository":{"full_name":"o/r","permissions":null},"unread":true,
            "updated_at":"2026-12-27T23:14:01+01:00","subject":{"title":"T","type":"Commit",
            "url":"https://x/api/v1/repos/o/r/git/commits/abc","latest_comment_url":"","state":null}}"#;
        let notification: Notification = serde_json::from_str(json).unwrap();
        assert!(notification.target().is_none());
    }

    /// Hands out logins and remembers how often each refresh token was spent.
    fn login_server(wait: Duration) -> (String, Arc<Mutex<HashMap<String, usize>>>) {
        let spent: Arc<Mutex<HashMap<String, usize>>> = Arc::default();
        let seen = spent.clone();
        let base = super::serve(move |_, body| {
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
