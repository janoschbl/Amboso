//! What the history of a pull request or issue says, in words both apps use.

use crate::api::{Details, Event, Repo, Review, User};
use crate::i18n::t;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tone {
    Quiet,
    Good,
    Bad,
    Warn,
    Merged,
}

/// The icon of an event that is a comment, not a line about something that happened.
pub const SPEECH: &str = "comment";

pub struct Note {
    /// Name of an Octicon.
    pub icon: &'static str,
    pub tone: Tone,
    pub text: String,
}

/// A pull request, issue or commit that a line in the history is about.
#[derive(Clone, PartialEq, Debug, serde::Serialize)]
pub struct Link {
    pub label: String,
    pub url: String,
}

pub fn merge_styles(repo: &Repo) -> Vec<(&'static str, &'static str)> {
    [
        (repo.allow_merge_commits, "merge", t("Merge-Commit", "Merge commit")),
        (repo.allow_squash_merge, "squash", t("Zu einem Commit zusammenfassen", "Squash")),
        (repo.allow_rebase, "rebase", t("Rebase, dann Fast-Forward", "Rebase, then fast-forward")),
        (
            repo.allow_rebase_explicit,
            "rebase-merge",
            t("Rebase mit Merge-Commit", "Rebase with merge commit"),
        ),
        (repo.allow_fast_forward_only_merge, "fast-forward-only", t("Nur Fast-Forward", "Fast-forward only")),
    ]
    .into_iter()
    .filter_map(|(allowed, id, label)| allowed.then_some((id, label)))
    .collect()
}

/// Everybody who wrote something, the author first.
pub fn participants(details: &Details) -> Vec<User> {
    let spoke = details
        .events
        .iter()
        .filter(|event| match event.kind.as_str() {
            "comment" | "code" => true,
            // A review nobody has sent yet is not out in the open.
            "review" => !details
                .reviews
                .iter()
                .any(|review| review.id == event.review_id && review.state == "PENDING"),
            _ => false,
        })
        .map(|event| &event.user);
    let mut people: Vec<User> = Vec::new();
    for user in std::iter::once(&details.issue.user).chain(spoke) {
        if !user.login.is_empty() && !people.iter().any(|other| other.login == user.login) {
            people.push(user.clone());
        }
    }
    people
}

/// The newest verdict of everybody, then who was asked and has not answered yet.
pub fn reviewers(details: &Details) -> Vec<(User, Option<&Review>)> {
    let mut people: Vec<(User, Option<&Review>)> = Vec::new();
    let author = &details.issue.user.login;
    for review in details.reviews.iter().filter(|review| !review.dismissed && review.user.login != *author) {
        let state = review.state.as_str();
        // Somebody who was asked, or asked again, has not answered yet.
        let verdict = match state {
            "APPROVED" | "REQUEST_CHANGES" | "COMMENT" => Some(review),
            "REQUEST_REVIEW" => None,
            _ => continue,
        };
        match people.iter_mut().find(|(user, _)| user.login == review.user.login) {
            // A later remark does not take back an approval.
            Some((_, old)) if state != "COMMENT" => *old = verdict,
            Some(_) => {}
            None => people.push((review.user.clone(), verdict)),
        }
    }
    let requested = details.pull.iter().flat_map(|pull| &pull.requested_reviewers);
    for user in requested {
        // The server also lists people here who have answered.
        if !people.iter().any(|(other, _)| other.login == user.login) {
            people.push((user.clone(), None));
        }
    }
    people
}

/// `None` for what is shown elsewhere or not at all.
pub fn describe(event: &Event, details: &Details) -> Option<Note> {
    let note = |icon, tone, text: &str| Some(Note { icon, tone, text: text.to_owned() });
    let quiet = Tone::Quiet;
    let pull = details.pull.is_some();
    match event.kind.as_str() {
        "comment" => note(SPEECH, quiet, ""),
        "review" => {
            let state = details
                .reviews
                .iter()
                .find(|review| review.id == event.review_id)
                .map(|review| review.state.as_str());
            match state {
                Some("APPROVED") => note("check-circle-fill", Tone::Good, t("hat freigegeben", "approved")),
                Some("REQUEST_CHANGES") => {
                    note("x-circle-fill", Tone::Bad, t("möchte Änderungen", "requested changes"))
                }
                // Drafts of a review nobody has sent yet.
                Some("PENDING") => None,
                _ => note("eye", quiet, t("hat den Code kommentiert", "reviewed")),
            }
        }
        "pull_push" => {
            let push: serde_json::Value = serde_json::from_str(&event.body).unwrap_or_default();
            let count = push["commit_ids"].as_array().map_or(0, Vec::len);
            if push["is_force_push"].as_bool() == Some(true) {
                return note(
                    "repo-push",
                    Tone::Warn,
                    t("hat den Branch überschrieben", "force-pushed the branch"),
                );
            }
            let text = match count {
                1 => t("hat einen Commit gepusht", "pushed a commit").to_owned(),
                _ => format!("{} {count} {}", t("hat", "pushed"), t("Commits gepusht", "commits")),
            };
            note("git-commit", quiet, &text)
        }
        "close" => note(
            if pull { "git-pull-request-closed" } else { "issue-closed" },
            Tone::Bad,
            t("hat geschlossen", "closed this"),
        ),
        "reopen" => note(
            if pull { "git-pull-request" } else { "issue-opened" },
            Tone::Good,
            t("hat wieder geöffnet", "reopened this"),
        ),
        "merge_pull" => note("git-merge", Tone::Merged, t("hat gemergt", "merged this")),
        "label" => {
            let label = event.label.as_ref()?.name.clone();
            let text = if event.body == "1" {
                format!("{} {label}{}", t("hat das Label", "added the label"), t(" gesetzt", ""))
            } else {
                format!("{} {label}{}", t("hat das Label", "removed the label"), t(" entfernt", ""))
            };
            note("tag", quiet, &text)
        }
        "assignees" => {
            let name = event.assignee.as_ref().map(|user| user.login.clone()).unwrap_or_default();
            let text = if event.removed_assignee {
                format!("{} {name}{}", t("hat", "unassigned"), t(" die Zuweisung entzogen", ""))
            } else {
                format!("{} {name}{}", t("hat das", "assigned"), t(" zugewiesen", ""))
            };
            note("person", quiet, &text)
        }
        "review_request" => {
            let name = event.assignee.as_ref().map(|user| user.login.clone()).unwrap_or_default();
            let text = if event.removed_assignee {
                format!(
                    "{} {name}{}",
                    t("hat die Review-Anfrage an", "removed the review request for"),
                    t(" zurückgezogen", "")
                )
            } else {
                format!("{} {name}{}", t("hat", "requested a review from"), t(" um ein Review gebeten", ""))
            };
            note("eye", quiet, &text)
        }
        "change_title" => note(
            "pencil",
            quiet,
            &format!(
                "{} „{}“ → „{}“",
                t("hat den Titel geändert:", "changed the title:"),
                event.old_title,
                event.new_title
            ),
        ),
        "delete_branch" => note("git-branch", quiet, t("hat den Branch gelöscht", "deleted the branch")),
        "lock" => note("lock", quiet, t("hat die Diskussion gesperrt", "locked the conversation")),
        "unlock" => note("lock", quiet, t("hat die Diskussion entsperrt", "unlocked the conversation")),
        "commit_ref" => {
            note("git-commit", quiet, t("hat das in einem Commit erwähnt", "mentioned this in a commit"))
        }
        "issue_ref" | "pull_ref" | "comment_ref" => {
            note("link-external", quiet, t("hat das erwähnt in", "mentioned this in"))
        }
        "milestone" => note("tag", quiet, t("hat den Meilenstein geändert", "changed the milestone")),
        // The code comments themselves are shown inside their review.
        "code" => None,
        // Something newer than this app: better a plain name than a hole in the history.
        other => note("dot-fill", quiet, &other.replace('_', " ")),
    }
}

/// More commits than this in one push are a link to all of them.
const MOST_COMMITS: usize = 8;

/// Where a line in the history leads to. Pull requests and issues open here, commits in the browser.
pub fn links(event: &Event, details: &Details, base: &str, repo: &str) -> Vec<Link> {
    let short = |sha: &str| sha.chars().take(8).collect::<String>();
    let commit = |sha: &str| Link { label: short(sha), url: format!("{base}/{repo}/commit/{sha}") };
    match event.kind.as_str() {
        "pull_push" => {
            let push: serde_json::Value = serde_json::from_str(&event.body).unwrap_or_default();
            let shas: Vec<&str> =
                push["commit_ids"].as_array().into_iter().flatten().filter_map(|sha| sha.as_str()).collect();
            if push["is_force_push"].as_bool() == Some(true) {
                // The branch before and after.
                let [old, new] = shas[..] else { return Vec::new() };
                return vec![Link {
                    label: format!("{} → {}", short(old), short(new)),
                    url: format!("{base}/{repo}/compare/{old}..{new}"),
                }];
            }
            let mut links: Vec<Link> = shas.iter().take(MOST_COMMITS).map(|sha| commit(sha)).collect();
            if shas.len() > MOST_COMMITS {
                links.push(Link {
                    label: format!("+{}", shas.len() - MOST_COMMITS),
                    url: format!("{base}/{repo}/pulls/{}/commits", details.issue.number),
                });
            }
            links
        }
        "merge_pull" => details
            .pull
            .iter()
            .filter(|pull| !pull.merge_commit_sha.is_empty())
            .map(|pull| commit(&pull.merge_commit_sha))
            .collect(),
        "commit_ref" => commit_link(&event.body, base).into_iter().collect(),
        "issue_ref" | "pull_ref" | "comment_ref" => event
            .ref_issue
            .iter()
            .map(|issue| {
                let subject = issue.subject(repo);
                let anchor = event.ref_comment.as_ref().filter(|comment| comment.id > 0);
                let anchor = anchor.map(|comment| format!("#issuecomment-{}", comment.id));
                Link {
                    label: format!("{}#{} {}", subject.repo, subject.number, subject.title),
                    url: format!("{base}/{}{}", subject.path(), anchor.unwrap_or_default()),
                }
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// The server names a commit as `<a href="/owner/name/commit/sha">Its title</a>`.
fn commit_link(html: &str, base: &str) -> Option<Link> {
    let (path, rest) = html.split_once("href=\"")?.1.split_once('"')?;
    let title = rest.split_once('>')?.1.rsplit_once("</a>")?.0;
    // The path may start with the folder the server runs in, which `base` has as well.
    let mut parts = path.rsplit('/');
    let (sha, section, name, owner) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    if section != "commit" || sha.is_empty() || !sha.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let title = title
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&#34;", "\"")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&");
    let label = if title.trim().is_empty() { sha.chars().take(8).collect() } else { title };
    Some(Link { label, url: format!("{base}/{owner}/{name}/commit/{sha}") })
}
