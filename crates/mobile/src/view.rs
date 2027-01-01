//! What the phone draws: small, flat, and with every text already read.

use amboso_core::api::{
    Commit, Details, Issue, Kind, Notification, Repo, ReviewComment, State, Subject, User, Waiting,
};
use amboso_core::blocks::{self, Block};
use amboso_core::diff::{self, Change, FileChange};
use amboso_core::i18n::t;
use amboso_core::story::{self, Link, Tone};
use amboso_core::{code, markdown};
use serde::Serialize;

#[derive(Serialize)]
pub struct Person {
    pub login: String,
    pub avatar: String,
}

impl From<&User> for Person {
    fn from(user: &User) -> Self {
        Self { login: user.login.clone(), avatar: user.avatar_url.clone() }
    }
}

fn kind(kind: Kind) -> &'static str {
    if kind == Kind::Pull { "pull" } else { "issue" }
}

fn state(state: State) -> &'static str {
    match state {
        State::Open => "open",
        State::Draft => "draft",
        State::Closed => "closed",
        State::Merged => "merged",
    }
}

#[derive(Serialize, Default)]
pub struct Row {
    /// Stays the same while the row is about the same thing.
    pub key: String,
    /// Of the notification, 0 for everything else.
    pub id: i64,
    pub repo: String,
    pub number: u64,
    pub kind: &'static str,
    pub state: &'static str,
    pub title: String,
    pub time: i64,
    pub who: String,
    pub avatar: String,
    pub text: String,
    pub mention: bool,
    pub review: bool,
    pub unread: bool,
    /// The entry of the conversation this is about.
    pub anchor: i64,
    pub comments: u64,
    pub url: String,
}

impl Row {
    fn new(subject: &Subject) -> Self {
        Self {
            key: subject.path(),
            repo: subject.repo.clone(),
            number: subject.number,
            kind: kind(subject.kind),
            state: state(subject.state),
            title: subject.title.clone(),
            ..Self::default()
        }
    }

    pub fn issue(issue: &Issue, repo: &str) -> Self {
        Self {
            time: issue.updated_at.timestamp_millis(),
            who: issue.user.login.clone(),
            avatar: issue.user.avatar_url.clone(),
            comments: issue.comments,
            ..Self::new(&issue.subject(repo))
        }
    }

    pub fn waiting(item: &Waiting) -> Self {
        let mut row = Self::issue(&item.issue, "");
        row.key = format!("waiting/{}", row.key);
        row.time = item.time().timestamp_millis();
        row.review = item.review;
        row.unread = true;
        if let Some(word) = &item.last {
            row.who = word.login.clone();
            row.avatar = word.avatar_url.clone();
            row.text = word.text.clone();
            row.mention = word.mention;
            row.anchor = word.id;
        }
        row
    }

    pub fn notification(item: &Notification) -> Self {
        let mut row = match item.target() {
            Some(subject) => Self::new(&subject),
            // A commit or a notice about a repository. It opens in the browser.
            None => Self {
                repo: item.repository.full_name.clone(),
                kind: "other",
                state: "open",
                title: item.subject.title.clone(),
                url: item.subject.html_url.clone(),
                ..Self::default()
            },
        };
        row.key = format!("notification/{}", item.id);
        row.id = item.id;
        row.time = item.updated_at.timestamp_millis();
        row.unread = item.unread;
        if let Some(preview) = &item.preview {
            row.who = preview.user.login.clone();
            row.avatar = preview.user.avatar_url.clone();
            row.text = preview.text.clone();
            row.mention = preview.mention;
            row.anchor = preview.event.unwrap_or(0);
        }
        row
    }
}

#[derive(Serialize)]
pub struct RepoRow {
    pub name: String,
    pub about: String,
    pub pulls: u64,
    pub issues: u64,
    pub private: bool,
}

impl From<&Repo> for RepoRow {
    fn from(repo: &Repo) -> Self {
        Self {
            name: repo.full_name.clone(),
            about: repo.description.clone(),
            pulls: repo.open_pr_counter,
            issues: repo.open_issues_count,
            private: repo.private,
        }
    }
}

#[derive(Serialize)]
pub struct Remark {
    pub id: i64,
    pub path: String,
    pub code: Vec<Line>,
    pub person: Person,
    pub time: i64,
    pub blocks: Vec<Block>,
    pub mention: bool,
    pub resolved: bool,
}

#[derive(Serialize)]
pub struct Entry {
    pub id: i64,
    pub speech: bool,
    pub icon: &'static str,
    pub tone: &'static str,
    pub person: Person,
    pub action: String,
    pub time: i64,
    pub blocks: Vec<Block>,
    pub links: Vec<Link>,
    pub remarks: Vec<Remark>,
    pub mention: bool,
    pub own: bool,
    /// As it was written, to edit or copy it.
    pub source: String,
}

#[derive(Serialize)]
pub struct Verdict {
    pub person: Person,
    /// Empty when somebody was asked and has not answered.
    pub state: String,
}

#[derive(Serialize)]
pub struct CheckRow {
    pub name: String,
    pub status: String,
    pub text: String,
    pub url: String,
}

#[derive(Serialize)]
pub struct LabelRow {
    pub name: String,
    pub color: String,
}

#[derive(Serialize)]
pub struct Style {
    pub id: &'static str,
    pub label: &'static str,
}

#[derive(Serialize)]
pub struct Conversation {
    pub repo: String,
    pub number: u64,
    pub kind: &'static str,
    pub state: &'static str,
    pub title: String,
    pub url: String,
    pub base: String,
    pub head: String,
    pub sha: String,
    pub added: u64,
    pub removed: u64,
    pub files: u64,
    pub mergeable: bool,
    pub can_push: bool,
    pub own: bool,
    pub styles: Vec<Style>,
    pub style: String,
    pub entries: Vec<Entry>,
    pub verdicts: Vec<Verdict>,
    pub checks: Vec<CheckRow>,
    pub labels: Vec<LabelRow>,
    pub assignees: Vec<Person>,
    pub participants: Vec<Person>,
}

fn tone(tone: Tone) -> &'static str {
    match tone {
        Tone::Quiet => "quiet",
        Tone::Good => "good",
        Tone::Bad => "bad",
        Tone::Warn => "warn",
        Tone::Merged => "merged",
    }
}

pub fn conversation(details: &Details, base: &str, repo: &str, me: &str) -> Conversation {
    let issue = &details.issue;
    let subject = issue.subject(repo);
    let read = |text: &str| blocks::read(text, base, repo, me);
    let mut entries = vec![Entry {
        id: 0,
        speech: true,
        icon: story::SPEECH,
        tone: "quiet",
        person: (&issue.user).into(),
        action: t("hat das geöffnet", "opened this").into(),
        time: issue.created_at.timestamp_millis(),
        blocks: read(if issue.body.trim().is_empty() {
            t("*Keine Beschreibung*", "*No description*")
        } else {
            &issue.body
        }),
        links: Vec::new(),
        remarks: Vec::new(),
        mention: markdown::mentions(&issue.body, me),
        own: issue.user.login == me,
        source: issue.body.clone(),
    }];
    for event in &details.events {
        let Some(note) = story::describe(event, details) else { continue };
        let says = matches!(event.kind.as_str(), "comment" | "review") && !event.body.trim().is_empty();
        let remarks = details
            .review_comments
            .iter()
            .filter(|comment| event.kind == "review" && comment.pull_request_review_id == event.review_id)
            .map(|comment| remark(comment, &read, me))
            .collect();
        entries.push(Entry {
            id: event.id,
            speech: note.icon == story::SPEECH,
            icon: note.icon,
            tone: tone(note.tone),
            person: (&event.user).into(),
            action: note.text,
            time: event.created_at.timestamp_millis(),
            blocks: if says { read(&event.body) } else { Vec::new() },
            links: story::links(event, details, base, repo),
            remarks,
            mention: says && markdown::mentions(&event.body, me),
            own: event.user.login == me,
            source: if says { event.body.clone() } else { String::new() },
        });
    }
    let pull = details.pull.clone().unwrap_or_default();
    Conversation {
        repo: subject.repo.clone(),
        number: subject.number,
        kind: kind(subject.kind),
        state: state(subject.state),
        title: subject.title.clone(),
        url: format!("{base}/{}", subject.path()),
        base: pull.base.name,
        head: pull.head.name,
        sha: pull.head.sha,
        added: pull.additions,
        removed: pull.deletions,
        files: pull.changed_files,
        mergeable: pull.mergeable,
        can_push: details.repo.permissions.push,
        own: issue.user.login == me,
        styles: story::merge_styles(&details.repo)
            .into_iter()
            .map(|(id, label)| Style { id, label })
            .collect(),
        style: details.repo.default_merge_style.clone(),
        entries,
        verdicts: story::reviewers(details)
            .into_iter()
            .map(|(user, review)| Verdict {
                person: (&user).into(),
                state: review.map(|review| review.state.clone()).unwrap_or_default(),
            })
            .collect(),
        checks: details
            .checks
            .iter()
            .map(|check| CheckRow {
                name: check.context.clone(),
                status: check.status.clone(),
                text: check.description.clone(),
                url: if check.target_url.starts_with('/') {
                    format!("{base}{}", check.target_url)
                } else {
                    check.target_url.clone()
                },
            })
            .collect(),
        labels: issue
            .labels
            .iter()
            .map(|label| LabelRow { name: label.name.clone(), color: label.color.clone() })
            .collect(),
        assignees: issue.assignees.iter().map(Person::from).collect(),
        participants: story::participants(details).iter().map(Person::from).collect(),
    }
}

fn remark(comment: &ReviewComment, read: &impl Fn(&str) -> Vec<Block>, me: &str) -> Remark {
    let language = diff::language(&comment.path);
    let lines: Vec<&str> = comment.diff_hunk.lines().filter(|line| !line.starts_with("@@")).collect();
    let mut open = false;
    Remark {
        id: comment.id,
        path: comment.path.clone(),
        code: lines[lines.len().saturating_sub(4)..]
            .iter()
            .map(|line| {
                let (sign, text) = match line.chars().next() {
                    Some(sign @ ('+' | '-' | ' ')) => (sign, &line[1..]),
                    _ => (' ', *line),
                };
                let text = text.replace('\t', "    ");
                Line { c: sign, o: 0, n: 0, s: code::spans(&text, language, &mut open), t: text }
            })
            .collect(),
        person: (&comment.user).into(),
        time: comment.created_at.timestamp_millis(),
        blocks: read(&comment.body),
        mention: markdown::mentions(&comment.body, me),
        resolved: comment.resolver.is_some(),
    }
}

/// One line of code. The names are short because there are thousands of them.
#[derive(Serialize)]
pub struct Line {
    /// `+`, `-`, a space, or `@` for the line that starts a section.
    pub c: char,
    pub o: u32,
    pub n: u32,
    pub t: String,
    pub s: Vec<u32>,
}

#[derive(Serialize)]
pub struct FileView {
    /// The commit that the changes lead to, for comments on them.
    pub head: String,
    pub path: String,
    pub old_path: String,
    pub change: &'static str,
    pub binary: bool,
    pub added: usize,
    pub removed: usize,
    /// How many lines are left out because no phone should show them.
    pub more: usize,
    pub lines: Vec<Line>,
}

const MOST_LINES: usize = 3000;

pub fn files(head: &str, text: &str) -> Vec<FileView> {
    let mut files = diff::parse::<()>(text);
    diff::shorten(&mut files);
    files.into_iter().map(|one| file(head, one)).collect()
}

fn file(head: &str, file: diff::File<()>) -> FileView {
    let language = diff::language(&file.path);
    let colours = file.added + file.removed <= 6000;
    let mut lines = Vec::new();
    for hunk in &file.hunks {
        let start =
            Line { c: '@', o: hunk.old_start, n: hunk.new_start, t: hunk.context.clone(), s: Vec::new() };
        lines.push(start);
        // A remark that is open on one side must not colour the other.
        let (mut old, mut new) = (false, false);
        for line in &hunk.lines {
            let spans = match line.change {
                _ if !colours => Vec::new(),
                Change::Removed => code::spans(&line.text, language, &mut old),
                Change::Added => code::spans(&line.text, language, &mut new),
                Change::Same => {
                    code::spans(&line.text, language, &mut old);
                    code::spans(&line.text, language, &mut new)
                }
            };
            lines.push(Line {
                c: match line.change {
                    Change::Added => '+',
                    Change::Removed => '-',
                    Change::Same => ' ',
                },
                o: line.old,
                n: line.new,
                t: line.text.clone(),
                s: spans,
            });
        }
    }
    let more = lines.len().saturating_sub(MOST_LINES);
    lines.truncate(MOST_LINES);
    FileView {
        head: head.to_owned(),
        change: match file.change {
            FileChange::Added => "added",
            FileChange::Removed => "removed",
            FileChange::Moved => "moved",
            FileChange::Changed => "changed",
        },
        path: file.path,
        old_path: file.old_path,
        binary: file.binary,
        added: file.added,
        removed: file.removed,
        more,
        lines,
    }
}

#[derive(Serialize)]
pub struct CommitRow {
    pub sha: String,
    pub title: String,
    pub body: String,
    pub person: Person,
    pub time: i64,
    pub url: String,
}

pub fn commit(commit: &Commit, base: &str, repo: &str) -> CommitRow {
    let (title, body) = commit.commit.message.split_once('\n').unwrap_or((&commit.commit.message, ""));
    let mut person = Person::from(&commit.author);
    if person.login.is_empty() {
        person.login = commit.commit.author.name.clone();
    }
    CommitRow {
        sha: commit.sha.clone(),
        title: title.trim().to_owned(),
        body: body.trim().to_owned(),
        person,
        time: commit.commit.author.date.timestamp_millis(),
        url: format!("{base}/{repo}/commit/{}", commit.sha),
    }
}
