//! A pull request or issue tab: conversation, changed files, commits.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use anyhow::Context as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState, TextareaState};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::text::{RangeHighlight, TextViewState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Disableable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::press::{Area, Press, RowDown, RowUp, Scroller, Seen, Walk};
use super::suggest::{AttachmentEvent, Composer, PendingImage};
use super::{
    AskT3, RunT3, aim, avatar, empty, error_line, icon, link_menu, markdown, mention_mark, menu_icon,
    message_menu, meta, meta_box, state_look, subject_menu, text_tab,
};
use crate::api::{
    Client, Commit, Details, Event, Issue, Kind, LineRef, Message, ReviewComment, SignedOut, Spot, State,
    Subject, User,
};
use crate::diff::{self, Change, File, FileChange};
use crate::history::Place;
use crate::i18n::{ago, t};
use crate::markdown::{Media, media_name, mention_ranges, mentions, prepare};
use crate::similar::{self, Similar};
use crate::store::Review;
use crate::theme::{self, MONO_FONT, c, ca, p};
use amboso_core::story::{self, Link, Tone, links, merge_styles, participants, reviewers};

actions!(rename, [CancelRename]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("escape", CancelRename, Some("Rename > Input")),
        KeyBinding::new("escape", CancelRename, Some("Rename")),
    ]);
}

/// Where a freshly opened tab lands.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Jump {
    /// Nowhere in particular: a new tab starts at the end of the conversation, or at the top when
    /// nobody has said anything yet. A tab that is already open stays where it is.
    Default,
    Comment(i64),
    /// The newest thing somebody else did. The server's notifications only name the newest plain
    /// comment, which is an old one when the news is a review, a merge or a push.
    News,
    End,
}

impl PendingImage {
    /// Click handlers run outside rendering, so they cannot register a view with use_asset.
    fn preview(&self, window: &mut Window, cx: &mut App) -> Option<Arc<RenderImage>> {
        match self {
            PendingImage::Clipboard { image, .. } => image.clone().get_render_image(window, cx),
            PendingImage::File(path) => window
                .get_asset::<ImgResourceLoader>(&Resource::Path(path.clone().into()), cx)
                .and_then(Result::ok),
        }
    }
}

pub enum IssueEvent {
    Preview(Arc<RenderImage>),
    /// Title or state are known or have changed.
    Subject(Subject),
    SignedOut,
    /// Something changed on the server that lists and notifications show.
    Changed,
    /// Nothing is on its way any more. What did not get there is in the fields again.
    Answered,
}

impl EventEmitter<IssueEvent> for IssueView {}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Conversation,
    Files,
    Commits,
}

struct Inline {
    comment: ReviewComment,
    mention: bool,
    text: Entity<TextViewState>,
}

impl Inline {
    fn message(&self) -> Message {
        let comment = &self.comment;
        let line = match quoted(comment).last() {
            Some(line) => line.new.max(line.old),
            None => comment.position.max(comment.original_position),
        };
        Message {
            id: comment.id,
            login: comment.user.login.clone(),
            text: format!("{}:{line}\n{}", comment.path, comment.body),
        }
    }
}

enum RowKind {
    /// The description, a comment, or the text of a review.
    Speech,
    /// One line about something that happened.
    Note { icon: &'static str, color: u32 },
}

struct Row {
    id: i64,
    kind: RowKind,
    user: User,
    /// What the user did, after the name.
    action: String,
    /// What it was about, after the action.
    links: Vec<Link>,
    time: chrono::DateTime<chrono::Utc>,
    text: Option<Entity<TextViewState>>,
    source: String,
    /// Names you, in the text or in a comment on the code.
    mention: bool,
    inline: Vec<Inline>,
}

impl Row {
    /// Somebody said something, in contrast to labels, pushes and the like.
    fn speaks(&self) -> bool {
        match self.kind {
            RowKind::Speech => true,
            RowKind::Note { .. } => self.text.is_some() || !self.inline.is_empty(),
        }
    }

    /// With the comments on the code, because a review often consists of nothing else.
    fn message(&self) -> Message {
        let mut parts = vec![self.source.trim().to_owned()];
        parts.extend(self.inline.iter().map(|inline| inline.message().text));
        parts.retain(|part| !part.is_empty());
        Message { id: self.id, login: self.user.login.clone(), text: parts.join("\n\n") }
    }
}

/// Everything about a row that can change its height.
#[derive(PartialEq)]
struct Look {
    id: i64,
    action: String,
    links: Vec<Link>,
    source: String,
    inline: Vec<(i64, String)>,
}

impl Row {
    fn look(&self) -> Look {
        Look {
            id: self.id,
            action: self.action.clone(),
            links: self.links.clone(),
            source: self.source.clone(),
            inline: self.inline.iter().map(|one| (one.comment.id, one.comment.body.clone())).collect(),
        }
    }
}

/// Tell a list what changed, leaving the equal start and end alone. Returns the first new row when
/// rows were added.
fn update_list<T: PartialEq>(list: &ListState, old: &[T], new: &[T]) -> Option<usize> {
    let (start, old_end, new_end) = differing(old, new);
    if old_end - start == new_end - start {
        if start < old_end {
            list.remeasure_items(start..old_end);
        }
        return None;
    }
    list.splice(start..old_end, new_end - start);
    (new.len() > old.len()).then_some(start)
}

/// `old[start..old_end]` became `new[start..new_end]`.
fn differing<T: PartialEq>(old: &[T], new: &[T]) -> (usize, usize, usize) {
    let start = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let end = old[start..].iter().rev().zip(new[start..].iter().rev()).take_while(|(a, b)| a == b).count();
    (start, old.len() - end, new.len() - end)
}

/// How a hunk is shown in the list of changes.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Sight {
    Shown,
    /// An open remark or the comment being written keeps it on screen.
    Pinned,
    /// It repeats what was shown before.
    Same,
    /// Hidden by hand, no review needed.
    Done,
}

impl Sight {
    fn hidden(self) -> bool {
        matches!(self, Sight::Same | Sight::Done)
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum DiffRow {
    /// How much is hidden, above all files.
    Summary,
    File(usize),
    /// Hunks of a file in a row that are hidden for the same reason, from the first to the last.
    Hidden(usize, usize, usize),
    Hunk(usize, usize),
    Line(usize, usize, usize),
    /// Index into `threads`.
    Thread(usize),
    Compose,
    Note(usize),
}

struct Thread {
    line: LineRef,
    comments: Vec<Inline>,
}

struct Files {
    /// The commit that `files` lead to.
    head: String,
    files: Vec<File>,
    collapsed: HashSet<usize>,
    threads: Vec<Thread>,
    rows: Vec<DiffRow>,
    similar: Similar,
    /// By file, then by hunk.
    sights: Vec<Vec<Sight>>,
}

const REACTIONS: [(&str, &str); 8] = [
    ("+1", "👍"),
    ("-1", "👎"),
    ("laugh", "😆"),
    ("hooray", "🎉"),
    ("confused", "😕"),
    ("heart", "❤️"),
    ("rocket", "🚀"),
    ("eyes", "👀"),
];

pub struct IssueView {
    reactions: HashMap<i64, Vec<crate::api::Reaction>>,
    reacting: HashSet<i64>,
    client: Arc<Client>,
    pub subject: Subject,
    me: String,
    page: Page,
    details: Option<Details>,
    /// Got ready before anybody asked for it, and not on screen yet.
    asleep: bool,
    /// What a sleeping view will show, and the texts of it that are read already.
    pending: Option<Details>,
    ahead: Vec<Row>,
    ahead_load: Option<Task<()>>,
    /// Where the conversation is kept for the next time.
    place: Place,
    /// `details` are what was kept, and the server has not answered yet.
    from_disk: bool,
    error: Option<SharedString>,
    load: Option<Task<()>>,
    jump: Option<Jump>,
    highlight: Option<i64>,
    rows: Vec<Row>,
    list: ListState,
    files: Option<Result<Files, SharedString>>,
    files_load: Option<Task<()>>,
    colours: Option<Task<()>>,
    /// The files are on their way, their colours may still follow after that.
    files_coming: bool,
    /// Something was pushed while a comment on a line was being written.
    files_stale: bool,
    /// The head of the last diff that was on screen.
    seen: String,
    /// The newest head, and how often a diff that is older than it was read again.
    tries: (String, u32),
    /// Why the files on screen could not be read again.
    files_error: Option<SharedString>,
    diff_list: ListState,
    /// Changes hidden (or brought back, if false) by hand, by their key.
    hidden: HashMap<String, bool>,
    /// Show the hidden ones for now.
    show_hidden: bool,
    review: Review,
    commits: Option<Result<Vec<Commit>, SharedString>>,
    commits_load: Option<Task<()>>,
    composer: Entity<TextareaState>,
    /// `composer` with its suggestions.
    field: Entity<Composer>,
    /// The line a new review comment is written for.
    line: Option<LineRef>,
    line_composer: Entity<TextareaState>,
    line_field: Entity<Composer>,
    editing: Option<i64>,
    confirm_delete: Option<i64>,
    images: Vec<PendingImage>,
    draft: Option<(String, Vec<PendingImage>)>,
    work: Work,
    /// The new title while it is being written, and what listens to the Enter key in it.
    renaming: Option<(Entity<InputState>, Subscription)>,
    /// The commit that was newest when the merge was asked for. Set while that question is open.
    merging: Option<String>,
    merge_style: Option<&'static str>,
    areas: Areas,
    walk: Walk,
    diff_walk: Walk,
    /// The row of the diff that the arrow keys have reached. Tab would take forever from line to
    /// line, so it only stops here and at the start of every change.
    cursor: Option<usize>,
    /// The line in that row, to find it again when rows come and go above it.
    cursor_line: Option<LineRef>,
    /// The comment whose buttons are in `areas.delete` and `areas.confirm`.
    deleting: Option<i64>,
    /// Of the ways to merge, in their order.
    merge_choices: [FocusHandle; 5],
    _subscriptions: Vec<Subscription>,
}

/// Parts of the tab, to go there with F6 and to have a place for the focus when its control is gone.
struct Areas {
    head: Area,
    reply: Area,
    side: Area,
    names: Area,
    commits: Area,
    /// Around the field for a comment on a line.
    line: Area,
    title: Area,
    wip: Area,
    merge_button: Area,
    merge: Area,
    delete: Area,
    confirm: Area,
    /// In the one picker that is open.
    emoji: Area,
}

impl Areas {
    fn new(cx: &mut App) -> Self {
        let mut area = || Area::new(cx);
        Self {
            head: area(),
            reply: area(),
            side: area(),
            names: area(),
            commits: area(),
            line: area(),
            title: area(),
            wip: area(),
            merge_button: area(),
            merge: area(),
            delete: area(),
            confirm: area(),
            emoji: area(),
        }
    }
}

/// How many entries are read in one go before the click. More would make the mouse stutter.
const AHEAD: usize = 8;

impl IssueView {
    pub fn new(
        client: Arc<Client>,
        subject: Subject,
        me: String,
        jump: Jump,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self::blank(client, subject, me, window, cx);
        this.wake(jump, cx);
        this
    }

    /// Load everything for a tab that is probably opened next. `wake` puts it on screen.
    pub fn prepare(
        client: Arc<Client>,
        subject: Subject,
        me: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self::blank(client, subject, me, window, cx);
        if let Some(details) = this.place.load() {
            this.read_ahead(details, cx);
        }
        this.refresh(cx);
        this
    }

    /// Reading the texts takes the longest, so it is done bit by bit between the frames.
    fn read_ahead(&mut self, details: Details, cx: &mut Context<Self>) {
        self.pending = Some(details.clone());
        self.ahead_load = Some(cx.spawn(async move |this, cx| {
            let mut part = Details { events: Vec::new(), ..details.clone() };
            for events in details.events.chunks(AHEAD) {
                part.events.extend_from_slice(events);
                let read = this.update(cx, |this, cx| {
                    let old = std::mem::take(&mut this.ahead);
                    this.ahead = build_rows(&part, &this.client, &this.subject.repo, &this.me, old, cx);
                });
                if read.is_err() {
                    return;
                }
                cx.background_executor().timer(std::time::Duration::from_millis(8)).await;
            }
        }));
    }

    /// The click has come.
    pub fn wake(&mut self, jump: Jump, cx: &mut Context<Self>) {
        self.asleep = false;
        self.ahead_load = None;
        self.jump = Some(jump);
        self.error = None;
        // Read right here, so that already the first frame has it. What was got ready may miss
        // the newest message as well, so it counts as kept until the server has answered again.
        if let Some(details) = self.pending.take().or_else(|| self.place.load()) {
            self.show(details, true, cx);
        }
        if self.load.is_none() {
            self.refresh(cx);
        }
        cx.notify();
    }

    fn blank(
        client: Arc<Client>,
        subject: Subject,
        me: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let composer = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 12)
                .placeholder(t("Kommentar schreiben", "Write a comment"))
        });
        let line_composer = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 12)
                .placeholder(t("Kommentar zu dieser Zeile", "Comment on this line"))
        });
        let mut _subscriptions = vec![
            cx.subscribe_in(&composer, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { secondary: true, .. }) {
                    this.send(Send::Comment, window, cx);
                }
            }),
            cx.subscribe_in(&line_composer, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { secondary: true, .. }) {
                    this.send(Send::Line, window, cx);
                }
            }),
        ];
        let mut field = |input: &Entity<TextareaState>, above: bool| {
            let (client, repo, me, input) = (client.clone(), subject.repo.clone(), me.clone(), input.clone());
            cx.new(|cx| Composer::new(client, repo, me, input, above, cx))
        };
        let (field, line_field) = (field(&composer, true), field(&line_composer, false));
        _subscriptions.push(cx.subscribe(&field, |this, _, event: &AttachmentEvent, cx| {
            if this.work.runs() {
                return;
            }
            match event {
                AttachmentEvent::Pick => this.pick_images(cx),
                AttachmentEvent::Paste(images) => {
                    this.work.forget(Send::at_field);
                    for image in images {
                        if !this.images.contains(image) {
                            this.images.push(image.clone());
                        }
                    }
                    cx.notify();
                }
            }
        }));
        let place = Place::new(&client, &me, &subject.repo, subject.number);
        let list = ListState::new(0, ListAlignment::Top, px(800.));
        let diff_list = ListState::new(0, ListAlignment::Top, px(600.));
        let view = cx.weak_entity();
        let walk = Walk::new(
            &list,
            move |index, cx| view.upgrade().is_some_and(|view| view.read(cx).row_stops(index)),
            cx,
        );
        let view = cx.weak_entity();
        let diff_walk = Walk::new(
            &diff_list,
            move |index, cx| view.upgrade().is_some_and(|view| view.read(cx).diff_row_stops(index)),
            cx,
        );
        Self {
            reactions: HashMap::new(),
            reacting: HashSet::new(),
            client,
            subject,
            me,
            page: Page::Conversation,
            details: None,
            asleep: true,
            pending: None,
            ahead: Vec::new(),
            ahead_load: None,
            from_disk: false,
            error: None,
            load: None,
            jump: None,
            highlight: None,
            rows: Vec::new(),
            list,
            files: None,
            files_load: None,
            colours: None,
            files_coming: false,
            files_stale: false,
            diff_list,
            seen: String::new(),
            tries: (String::new(), 0),
            files_error: None,
            hidden: place.load_hidden(),
            show_hidden: false,
            review: Review::get(cx),
            commits: None,
            commits_load: None,
            composer,
            field,
            line: None,
            line_composer,
            line_field,
            editing: None,
            confirm_delete: None,
            images: Vec::new(),
            draft: None,
            work: Work::Idle,
            renaming: None,
            merging: None,
            merge_style: None,
            areas: Areas::new(cx),
            walk,
            diff_walk,
            cursor: None,
            cursor_line: None,
            deleting: None,
            merge_choices: std::array::from_fn(|_| cx.focus_handle()),
            place,
            _subscriptions,
        }
    }

    /// The parts that are on screen, in their order.
    pub fn areas(&self) -> Vec<Area> {
        let (areas, wide) = (&self.areas, Self::wide());
        let mut all = vec![areas.head.clone()];
        let Some(details) = &self.details else { return all };
        match self.page {
            Page::Conversation => {
                all.extend([self.walk.area.clone(), areas.reply.clone()]);
                if wide && details.checks.iter().any(|check| !check.target_url.is_empty()) {
                    all.push(areas.side.clone());
                }
            }
            Page::Files if matches!(self.files, Some(Ok(_))) => {
                all.extend(wide.then(|| areas.names.clone()));
                all.push(self.diff_walk.area.clone());
            }
            Page::Commits if matches!(self.commits, Some(Ok(_))) => all.push(areas.commits.clone()),
            _ => {}
        }
        all
    }

    /// A comment on a line goes on when the mouse has scrolled it away and back.
    pub fn keeps_focus(&self, window: &Window, cx: &App) -> bool {
        self.line_composer.focus_handle(cx).is_focused(window) && self.shows_line_field()
    }

    /// Whether the field for a comment on a line has a place, on screen or scrolled away.
    fn shows_line_field(&self) -> bool {
        let Some(Ok(state)) = self.files.as_ref().filter(|_| self.page == Page::Files) else { return false };
        state.rows.contains(&DiffRow::Compose)
    }

    /// Room for a column beside the page.
    fn wide() -> bool {
        super::ROOM.load(std::sync::atomic::Ordering::Relaxed) > 760
    }

    /// Whether an entry of the conversation has anything to press.
    fn row_stops(&self, index: usize) -> bool {
        self.rows.get(index).is_some_and(|row| row.speaks() || !row.links.is_empty())
    }

    fn diff_row_stops(&self, index: usize) -> bool {
        let Some(Ok(state)) = &self.files else { return false };
        match state.rows.get(index) {
            Some(DiffRow::Line(_, _, line)) => *line == 0 || self.cursor == Some(index),
            Some(&DiffRow::Hunk(file, hunk)) => {
                self.review.hide_by_hand && state.sights[file][hunk] == Sight::Shown
            }
            Some(DiffRow::Note(_)) | None => false,
            Some(_) => true,
        }
    }

    /// To the line above or below, past everything that is no line.
    fn step_line(&mut self, from: usize, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Ok(state)) = &self.files else { return };
        let is_line = |index: &usize| matches!(state.rows[*index], DiffRow::Line(..));
        // Somebody may press faster than the list is drawn.
        let from = self.diff_walk.target().unwrap_or(from).min(state.rows.len().saturating_sub(1));
        let next =
            if down { (from + 1..state.rows.len()).find(is_line) } else { (0..from).rev().find(is_line) };
        if let Some(next) = next {
            self.go_to_line(next, window, cx);
        }
    }

    fn go_to_line(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.cursor = Some(index);
        if let Some(Ok(state)) = &self.files
            && let Some(&DiffRow::Line(file, hunk, line)) = state.rows.get(index)
        {
            self.cursor_line = Some(line_ref(&state.files[file], hunk, line));
        }
        self.diff_walk.go(index, true, window);
        cx.notify();
    }

    /// The colours of the code belong to the theme it was read with.
    pub fn theme_changed(&mut self, cx: &mut Context<Self>) {
        self.colour(cx);
        cx.notify();
    }

    /// The settings are different now.
    pub fn review_changed(&mut self, cx: &mut Context<Self>) {
        let before = std::mem::replace(&mut self.review, Review::get(cx));
        if let Some(Ok(state)) = &mut self.files
            && before.fold_bulky != self.review.fold_bulky
        {
            let bulky = (0..state.files.len()).filter(|index| is_bulky(&state.files[*index]));
            if self.review.fold_bulky {
                state.collapsed.extend(bulky);
            } else {
                bulky.for_each(|index| {
                    state.collapsed.remove(&index);
                });
            }
        }
        self.rebuild_diff(cx);
        cx.notify();
    }

    /// Go to a comment in a tab that already exists, with the newest data.
    pub fn jump_to(&mut self, jump: Jump, cx: &mut Context<Self>) {
        self.jump = Some(jump);
        self.page = Page::Conversation;
        self.refresh(cx);
        cx.notify();
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let (client, repo, number) = (self.client.clone(), self.subject.repo.clone(), self.subject.number);
        let job = cx.background_executor().spawn(async move { client.details(&repo, number) });
        self.load = Some(cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.load = None;
                match result {
                    Ok(details) => this.arrived(details, cx),
                    Err(error) => {
                        if error.is::<SignedOut>() {
                            cx.emit(IssueEvent::SignedOut);
                        }
                        this.error = Some(format!("{error:#}").into());
                        // With something to read, people read on. Going there later would take them
                        // away from it.
                        if let (Some(Jump::Comment(id)), true) = (this.jump, this.details.is_some()) {
                            let row = this.row_of(id);
                            if let Some(index) = row {
                                this.go_to_row(index);
                            }
                            // What is kept on disk may just not have the comment yet.
                            if row.is_some() || !this.from_disk {
                                this.jump = None;
                            }
                        }
                    }
                }
                cx.notify();
            });
        }));
    }

    /// Forgejo attachment URLs contain a UUID, so use the original file name.
    pub fn attached(&self, url: &str) -> Option<Media> {
        let details = self.details.as_ref()?;
        details
            .issue
            .assets
            .iter()
            .chain(details.events.iter().flat_map(|event| &event.assets))
            .find(|asset| self.client.localize(&asset.browser_download_url) == self.client.localize(url))
            .and_then(|asset| media_name(&asset.name))
    }

    pub fn loading(&self) -> bool {
        self.load.is_some()
    }

    /// Take over what happened on the server without being asked. `full` reads everything even if
    /// the cheap look would see no difference, because an edited comment does not show there.
    pub fn watch(&mut self, full: bool, cx: &mut Context<Self>) {
        if self.load.is_some() || self.work.runs() {
            return;
        }
        // The first read went wrong, so there is nothing yet to compare with.
        let Some(seen) = self.details.clone() else {
            if full {
                self.refresh(cx);
            }
            return;
        };
        let unread = matches!(self.files, Some(Err(_))) || self.files_error.is_some();
        if full && unread && self.page == Page::Files && !self.files_coming {
            self.files_stale = true;
            self.reload_stale_files(cx);
        }
        // After a failed read the cheap look is not enough to say that all is well again.
        let full = full || self.error.is_some();
        let (client, repo) = (self.client.clone(), self.subject.repo.clone());
        let job = cx.background_executor().spawn(async move {
            if !full && !client.changed(&repo, &seen)? {
                return Ok(None);
            }
            client.details(&repo, seen.issue.number).map(Some)
        });
        self.load = Some(cx.spawn(async move |this, cx| {
            let result: anyhow::Result<Option<Details>> = job.await;
            let _ = this.update(cx, |this, cx| {
                this.load = None;
                match result {
                    // Nothing on screen moves unless something really is different.
                    Ok(Some(details)) => {
                        let different = this.details.as_ref() != Some(&details);
                        if different || this.from_disk || this.error.is_some() {
                            this.arrived(details, cx);
                            cx.notify();
                        }
                        if different {
                            cx.emit(IssueEvent::Changed);
                        }
                    }
                    Err(error) if error.is::<SignedOut>() => cx.emit(IssueEvent::SignedOut),
                    // The next look tries again, the shell says when the server is gone.
                    _ => {}
                }
            });
        }));
    }

    /// Fresh from the server: show it and keep it for the next time.
    fn arrived(&mut self, details: Details, cx: &mut Context<Self>) {
        let (place, copy) = (self.place.clone(), details.clone());
        cx.background_executor().spawn(async move { place.save(&copy) }).detach();
        if self.asleep {
            if self.pending.as_ref() != Some(&details) {
                self.read_ahead(details, cx);
            }
            return;
        }
        self.show(details, false, cx);
    }

    fn show(&mut self, details: Details, from_disk: bool, cx: &mut Context<Self>) {
        self.error = None;
        let after_kept = std::mem::replace(&mut self.from_disk, from_disk);
        // The kept conversation has no reactions. What is there was read a moment ago.
        if !after_kept {
            self.reactions.retain(|id, _| self.reacting.contains(id));
        }
        let subject = details.issue.subject(&self.subject.repo);
        if subject != self.subject {
            self.subject = subject.clone();
        }
        if subject.state != State::Open {
            self.merging = None;
        }
        cx.emit(IssueEvent::Subject(subject));

        let head = |details: &Details| details.pull.as_ref().map(|pull| pull.head.sha.clone());
        let pushed = match (&self.details, &self.files) {
            (Some(old), _) => head(old) != head(&details),
            (None, Some(Ok(state))) => head(&details).is_some_and(|head| head != state.head),
            _ => false,
        };

        // Somebody who is at the end wants to see what comes next.
        let at_end = self.at_end();
        let mut old = std::mem::take(&mut self.rows);
        let old_looks: Vec<Look> = old.iter().map(Row::look).collect();
        old.append(&mut self.ahead);
        self.rows = build_rows(&details, &self.client, &self.subject.repo, &self.me, old, cx);
        let looks: Vec<Look> = self.rows.iter().map(Row::look).collect();
        // Only what differs is measured again, so the reading position stays where it is.
        let added = update_list(&self.list, &old_looks, &looks);
        // Who spoke last is the most likely one to be answered.
        let mut near: Vec<User> = Vec::new();
        let said = self.rows.iter().rev().flat_map(|row| {
            row.inline.iter().map(|inline| &inline.comment.user).chain(std::iter::once(&row.user))
        });
        for user in said {
            if !near.iter().any(|other| other.login == user.login) {
                near.push(user.clone());
            }
        }
        for field in [&self.field, &self.line_field] {
            field.update(cx, |field, _| field.set_near(near.clone()));
        }
        self.details = Some(details);

        match self.jump.take() {
            Some(Jump::Comment(id)) => match self.row_of(id) {
                Some(index) => self.go_to_row(index),
                None => {
                    // Deleted by now, or something the history leaves out. What was kept may only
                    // be too old to have it.
                    self.jump = from_disk.then_some(Jump::Comment(id));
                    self.go_to_row(self.news_row());
                }
            },
            Some(Jump::News) => {
                self.jump = from_disk.then_some(Jump::News);
                let index = self.news_row();
                // Going to the same news twice would undo any scrolling since then.
                if !after_kept || self.rows.get(index).map(|row| row.id) != self.highlight {
                    self.go_to_row(index);
                }
            }
            Some(Jump::End) => self.go_to_row(self.rows.len().saturating_sub(1)),
            Some(Jump::Default) => {
                let said = self.rows.iter().skip(1).any(|row| row.text.is_some() || !row.inline.is_empty());
                if said {
                    // Past the last entry: the list stops with that one at the bottom.
                    self.list.scroll_to(ListOffset { item_ix: self.rows.len(), offset_in_item: px(0.) });
                }
            }
            None => {
                if let Some(first) = added.filter(|_| at_end) {
                    self.go_to_row(first);
                }
            }
        }

        if pushed {
            self.files_stale = true;
            if self.page != Page::Commits {
                (self.commits, self.commits_load) = (None, None);
            }
        }
        if self.files.as_ref().is_some_and(Result::is_err) {
            self.files = None;
        }
        self.reload_stale_files(cx);
        match self.page {
            Page::Files if self.files.is_none() && !self.files_coming => self.load_files(cx),
            Page::Commits if pushed || self.commits.is_none() => self.load_commits(cx),
            _ => self.rebuild_diff(cx),
        }
    }

    /// The old diff stays on screen until the new one is there. It does not change under a comment
    /// that is being written, because its line numbers belong to the old one.
    fn reload_stale_files(&mut self, cx: &mut Context<Self>) {
        if !self.files_stale || self.line.is_some() {
            return;
        }
        self.files_stale = false;
        if self.page == Page::Files {
            self.load_files(cx);
        } else {
            self.drop_files();
        }
    }

    fn drop_files(&mut self) {
        (self.files, self.files_load, self.colours, self.files_coming) = (None, None, None, false);
        self.files_error = None;
    }

    /// Whether the newest entry is on screen.
    fn at_end(&self) -> bool {
        let Some(last) = self.list.item_count().checked_sub(1) else { return false };
        let view = self.list.viewport_bounds();
        self.list.bounds_for_item(last).is_some_and(|item| item.bottom() <= view.bottom() + px(24.))
    }

    /// Comments inside a review have ids of their own but no row of their own.
    fn row_of(&self, id: i64) -> Option<usize> {
        self.rows
            .iter()
            .position(|row| row.id == id || row.inline.iter().any(|inline| inline.comment.id == id))
    }

    fn news_row(&self) -> usize {
        let others = || self.rows.iter().enumerate().rev().filter(|(_, row)| row.user.login != self.me);
        let Some((last, newest)) = others().next() else { return self.rows.len().saturating_sub(1) };
        // Closing, labels and the like often come together with a text, and the text matters more.
        others()
            .take_while(|(_, row)| newest.time - row.time < chrono::Duration::minutes(2))
            .find(|(_, row)| row.text.is_some() || !row.inline.is_empty())
            .map_or(last, |(index, _)| index)
    }

    fn go_to_row(&mut self, index: usize) {
        self.highlight = self.rows.get(index).map(|row| row.id);
        // Exactly to its top. Scrolling a bit further up, by pixels, goes wrong in a new tab: the
        // rows above are not measured yet, and the list ends up at the very end instead.
        self.list.scroll_to(ListOffset { item_ix: index, offset_in_item: px(0.) });
    }

    fn turn_to(&mut self, page: Page, cx: &mut Context<Self>) {
        self.page = page;
        self.look();
        if page == Page::Files {
            self.catch_up(cx);
        }
        self.fetch(page, cx);
        cx.notify();
    }

    /// Reads the changes again if they are old and nobody does it already, because `wait_for_newer` has
    /// given up. Only for a click, as a closed pull request may be behind for good.
    fn catch_up(&mut self, cx: &mut Context<Self>) {
        if self.is_behind() && !self.files_coming {
            self.tries = Default::default();
            self.files_stale = true;
            self.reload_stale_files(cx);
        }
    }

    /// What a page needs, unless it is there or on its way.
    fn fetch(&mut self, page: Page, cx: &mut Context<Self>) {
        match page {
            Page::Files if !matches!(self.files, Some(Ok(_))) && !self.files_coming => {
                self.files = None;
                self.load_files(cx);
            }
            Page::Files if self.files_error.is_some() && !self.files_coming => {
                self.files_stale = true;
                self.reload_stale_files(cx);
            }
            Page::Commits if !matches!(self.commits, Some(Ok(_))) && self.commits_load.is_none() => {
                self.commits = None;
                self.load_commits(cx);
            }
            _ => {}
        }
    }

    fn load_files(&mut self, cx: &mut Context<Self>) {
        let (client, repo, number) = (self.client.clone(), self.subject.repo.clone(), self.subject.number);
        self.files_coming = true;
        let newest = self.newest().to_owned();
        let job = cx.background_executor().spawn(async move {
            let (mut head, diff) = client.diff(&repo, number)?;
            if head.is_empty() {
                head = newest;
            }
            let mut files = diff::parse(&diff);
            let similar = similar::find(&files, is_bulky);
            diff::shorten(&mut files);
            anyhow::Ok((head, files, similar))
        });
        self.files_load = Some(cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.files_coming = false;
                this.files_error = None;
                if let (Err(error), Some(Ok(_))) = (&result, &this.files) {
                    this.files_error = Some(format!("{error:#}").into());
                    cx.notify();
                    return;
                }
                // A comment was begun while this was on its way. It is read again after that.
                if this.line.is_some() && matches!(this.files, Some(Ok(_))) {
                    this.files_stale = true;
                    return;
                }
                // What was opened or closed by hand stays that way after a push.
                let before: HashMap<String, bool> = match &this.files {
                    Some(Ok(state)) => state
                        .files
                        .iter()
                        .enumerate()
                        .map(|(index, file)| (file.path.clone(), state.collapsed.contains(&index)))
                        .collect(),
                    _ => HashMap::new(),
                };
                this.files = Some(match result {
                    Ok((head, files, similar)) => {
                        let collapsed = files
                            .iter()
                            .enumerate()
                            .filter(|(_, file)| {
                                before
                                    .get(&file.path)
                                    .copied()
                                    .unwrap_or_else(|| this.review.fold_bulky && is_bulky(file))
                            })
                            .map(|(index, _)| index)
                            .collect();
                        Ok(Files {
                            head,
                            files,
                            collapsed,
                            threads: Vec::new(),
                            rows: Vec::new(),
                            similar,
                            sights: Vec::new(),
                        })
                    }
                    Err(error) => Err(format!("{error:#}").into()),
                });
                this.look();
                this.rebuild_diff(cx);
                this.colour(cx);
                cx.notify();
            });
            // Right after a push the server still has the diff from before it. Not for ever, because
            // the branch of a closed pull request may move on without it.
            let Ok(Some(wait)) = this.update(cx, |this, _| this.wait_for_newer()) else { return };
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |this, cx| {
                this.files_stale = true;
                this.reload_stale_files(cx);
            });
        }));
    }

    /// The newest commit that is known here. The diff may be of an older one.
    fn newest(&self) -> &str {
        let pull = self.details.as_ref().and_then(|details| details.pull.as_ref());
        pull.map_or("", |pull| pull.head.sha.as_str())
    }

    /// Whether something was pushed that the diff does not have.
    fn is_behind(&self) -> bool {
        let newest = self.newest();
        matches!(&self.files, Some(Ok(state)) if !newest.is_empty() && state.head != newest)
    }

    /// How long to wait before the diff is read again, if it is older than the newest commit.
    fn wait_for_newer(&mut self) -> Option<std::time::Duration> {
        if !self.is_behind() {
            return None;
        }
        let newest = self.newest().to_owned();
        if self.tries.0 != newest {
            self.tries = (newest, 0);
        }
        self.tries.1 += 1;
        (self.tries.1 <= 5).then(|| std::time::Duration::from_secs(1 << (self.tries.1 - 1)))
    }

    /// Remembers which changes are on screen.
    fn look(&mut self) {
        if let (Page::Files, Some(Ok(state))) = (self.page, &self.files) {
            self.seen = state.head.clone();
        }
    }

    /// Reading can start before the colours are there.
    fn colour(&mut self, cx: &mut Context<Self>) {
        let Some(Ok(state)) = &self.files else { return };
        let (mut files, theme) = (state.files.clone(), theme::highlight_theme());
        let job = cx.background_executor().spawn(async move {
            diff::highlight(&mut files, &theme);
            files
        });
        self.colours = Some(cx.spawn(async move |this, cx| {
            let files = job.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(Ok(state)) = &mut this.files {
                    state.files = files;
                    cx.notify();
                }
            });
        }));
    }

    fn load_commits(&mut self, cx: &mut Context<Self>) {
        let (client, repo, number) = (self.client.clone(), self.subject.repo.clone(), self.subject.number);
        let job = cx.background_executor().spawn(async move { client.commits(&repo, number) });
        self.commits_load = Some(cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.commits_load = None;
                this.commits = Some(result.map_err(|error| format!("{error:#}").into()));
                cx.notify();
            });
        }));
    }

    /// Put files, lines, review threads and the open composer into one flat list.
    fn rebuild_diff(&mut self, cx: &mut Context<Self>) {
        let (Some(Ok(state)), Some(details)) = (&mut self.files, &self.details) else { return };
        let mut old: HashMap<i64, Inline> = std::mem::take(&mut state.threads)
            .into_iter()
            .flat_map(|thread| thread.comments)
            .map(|inline| (inline.comment.id, inline))
            .collect();
        let mut threads: Vec<Thread> = Vec::new();
        for comment in &details.review_comments {
            let line = line_of(&state.files, comment);
            let mention = mentions(&comment.body, &self.me);
            let text = match old.remove(&comment.id).filter(|inline| inline.comment.body == comment.body) {
                Some(inline) => inline.text,
                None => speech(&comment.body, &self.client.base, &self.subject.repo, &self.me, cx),
            };
            let inline = Inline { comment: comment.clone(), mention, text };
            match threads.iter_mut().find(|thread| thread.line == line) {
                Some(thread) => thread.comments.push(inline),
                None => threads.push(Thread { line, comments: vec![inline] }),
            }
        }
        state.threads = threads;
        state.sights = sights(state, self.review, &self.hidden, self.line.as_ref());
        let rows = diff_rows(state, self.show_hidden, self.line.as_ref());
        // Freshly read files have no rows yet, and the same numbers may mean other lines.
        if state.rows.is_empty() {
            let before = self.diff_list.logical_scroll_top();
            self.diff_list.reset(rows.len());
            self.diff_list.scroll_to(before);
        } else {
            update_list(&self.diff_list, &state.rows, &rows);
            for (index, row) in rows.iter().enumerate() {
                if matches!(row, DiffRow::Thread(_)) {
                    self.diff_list.remeasure_items(index..index + 1);
                }
            }
        }
        state.rows = rows;
        self.cursor = self.cursor_line.as_ref().and_then(|line| row_of(state, line));
    }

    /// Hide changes that need no review, or bring them back.
    fn hide(
        &mut self,
        file: usize,
        hunks: std::ops::RangeInclusive<usize>,
        head: &str,
        hide: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(Ok(state)) = &self.files else { return };
        // The click was meant for the diff that was on screen, and another one may have come since.
        let keys = state.similar.keys.get(file).and_then(|keys| keys.get(hunks.clone()));
        let Some(keys) = keys.filter(|_| state.head == head) else { return };
        for (key, sight) in keys.iter().zip(&state.sights[file][hunks]) {
            // What is hidden or pinned already stays as it is, so that hiding a whole file does
            // not touch the reason why something in it is gone.
            if *sight == Sight::Shown || !hide {
                self.hidden.insert(key.clone(), hide);
            }
        }
        self.place.save_hidden(&self.hidden);
        self.rebuild_diff(cx);
        cx.notify();
    }

    /// The same for a button, which is gone after that. The focus goes to what took its place,
    /// because the button to undo it is there.
    fn press_hide(
        &mut self,
        file: usize,
        hunks: std::ops::RangeInclusive<usize>,
        head: &str,
        hide: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (first, whole) = (*hunks.start(), hunks.end() > hunks.start());
        self.hide(file, hunks, head, hide, cx);
        if let Some(Ok(state)) = &self.files
            && state.head == head
            && self.diff_walk.area.has_focus(window, cx)
        {
            let index = state.rows.iter().position(|row| match *row {
                DiffRow::File(f) => whole && hide && f == file,
                DiffRow::Hidden(f, from, to) => f == file && (from..=to).contains(&first),
                DiffRow::Hunk(f, hunk) => f == file && hunk == first,
                _ => false,
            });
            if let Some(index) = index {
                self.diff_walk.go(index, true, window);
            }
        }
    }

    fn write_on_line(&mut self, line: Option<LineRef>, window: &mut Window, cx: &mut Context<Self>) {
        let before = std::mem::replace(&mut self.line, line);
        self.work.forget(|what| what == Send::Line);
        self.rebuild_diff(cx);
        if self.line.is_some() {
            self.line_composer.update(cx, |composer, cx| composer.focus(window, cx));
        } else if self.line_composer.focus_handle(cx).is_focused(window)
            || self.areas.line.has_focus(window, cx)
            || self.diff_walk.area.is_focused(window)
        {
            self.diff_walk.area.focus(window, cx);
            // Back to the line it was about, unless somebody has scrolled on from there.
            let (first, last) = self.diff_walk.visible();
            let index = before.zip(self.files.as_ref().and_then(|files| files.as_ref().ok()));
            let index = index.and_then(|(before, state)| row_of(state, &before));
            if let Some(index) = index.filter(|index| (first..=last).contains(index)) {
                self.go_to_line(index, window, cx);
            }
        }
        self.reload_stale_files(cx);
        cx.notify();
    }

    fn pick_images(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(t("Bilder anhängen", "Attach images").into()),
        });
        let target = self.editing;
        cx.spawn(async move |this, cx| {
            let result = picked.await;
            let _ = this.update(cx, |this, cx| {
                if this.work.runs() || this.editing != target {
                    return;
                }
                match result {
                    Ok(Ok(Some(paths))) => {
                        this.work.forget(Send::at_field);
                        for path in paths {
                            if path
                                .extension()
                                .and_then(|e| e.to_str())
                                .is_some_and(|ext| crate::markdown::image_name(&format!("x.{ext}")))
                            {
                                let image = PendingImage::File(path);
                                if !this.images.contains(&image) {
                                    this.images.push(image)
                                }
                            } else {
                                let why = t("Bitte nur Bilder auswählen", "Choose image files only");
                                this.work = Work::Failed(Send::Comment, why.into());
                            }
                        }
                    }
                    Ok(Err(e)) => this.work = Work::Failed(Send::Comment, e.to_string().into()),
                    _ => return,
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn finish_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing = None;
        let (body, images) = self.draft.take().unwrap_or_default();
        self.images = images;
        self.composer.update(cx, |input, cx| input.set_value(body, window, cx));
        self.work.forget(Send::at_field);
        self.back_to_composer(window, cx);
        cx.notify();
    }

    /// The button that was pressed goes off or away. The text field beside it stays.
    fn back_to_composer(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.areas.reply.has_focus(window, cx) {
            self.composer.update(cx, |input, cx| input.focus(window, cx));
        }
    }

    fn save_comment(&mut self, mut body: String, window: &mut Window, cx: &mut Context<Self>) {
        let (client, repo, number) = (self.client.clone(), self.subject.repo.clone(), self.subject.number);
        let mut id = self.editing;
        let mut images = self.images.clone();
        let original = self.composer.read(cx).value().to_string();
        self.back_to_composer(window, cx);
        self.work = Work::Running(Send::Comment);
        cx.notify();
        let job = cx.background_executor().spawn(async move {
            let result = (|| -> anyhow::Result<()> {
                let comment = match id {
                    Some(id) => id,
                    None => {
                        let new =
                            client.comment(&repo, number, if body.is_empty() { "📷" } else { &body })?;
                        id = Some(new);
                        new
                    }
                };
                while let Some(image) = images.first() {
                    let markdown = match image {
                        PendingImage::File(path) => client.upload_image(&repo, comment, path)?,
                        PendingImage::Clipboard { name, image } => {
                            client.upload_image_data(&repo, comment, name, image.bytes.as_slice())?
                        }
                    };
                    if !body.is_empty() {
                        body.push_str("\n\n")
                    }
                    body.push_str(&markdown);
                    images.remove(0);
                }
                client.edit_comment(&repo, comment, &body)
            })();
            (result, id, body, images)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (result, id, body, images) = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.work = Work::Idle;
                let current = this.composer.read(cx).value().to_string();
                if current != original {
                    let added = body.strip_prefix(original.trim()).unwrap_or_default();
                    if !added.is_empty() {
                        let updated = format!("{current}\n\n{}", added.trim_start());
                        this.composer.update(cx, |input, cx| input.set_value(updated, window, cx));
                    }
                }
                match result {
                    Ok(()) => {
                        if current == original {
                            this.finish_edit(window, cx)
                        } else {
                            this.editing = id;
                            this.images.clear();
                        }
                        this.jump = id.map(Jump::Comment);
                    }
                    Err(e) => {
                        this.editing = id;
                        this.images = images;
                        if current == original && body != original.trim() {
                            this.composer.update(cx, |input, cx| input.set_value(body, window, cx));
                        }
                        this.work = Work::Failed(Send::Comment, format!("{e:#}").into());
                    }
                }
                if id.is_some() {
                    this.refresh(cx);
                    cx.emit(IssueEvent::Changed);
                }
                cx.emit(IssueEvent::Answered);
                cx.notify();
            });
        })
        .detach();
    }

    fn delete_comment(&mut self, id: i64, cx: &mut Context<Self>) {
        if self.work.runs() {
            return;
        }
        self.confirm_delete = None;
        self.work = Work::Running(Send::Delete);
        let client = self.client.clone();
        let repo = self.subject.repo.clone();
        let job = cx.background_executor().spawn(async move { client.delete_comment(&repo, id) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.work = Work::Idle;
                match result {
                    Ok(()) => {
                        this.refresh(cx);
                        cx.emit(IssueEvent::Changed);
                    }
                    Err(e) => this.work = Work::Failed(Send::Delete, format!("{e:#}").into()),
                }
                cx.emit(IssueEvent::Answered);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn send(&mut self, what: Send, window: &mut Window, cx: &mut Context<Self>) {
        if self.work.runs() {
            return;
        }
        let input = if matches!(what, Send::Line) { &self.line_composer } else { &self.composer };
        let typed = input.read(cx).value().trim_end().to_owned();
        let body = typed.trim_start().to_owned();
        if matches!(what, Send::Comment)
            && (self.editing.is_some() || !self.images.is_empty())
            && (!body.is_empty() || !self.images.is_empty())
        {
            self.save_comment(body, window, cx);
            return;
        }
        // Forgejo refuses these without a text.
        if body.is_empty() && matches!(what, Send::Comment | Send::Line | Send::Reject) {
            input.update(cx, |input, cx| input.focus(window, cx));
            return;
        }
        let (client, repo, number) = (self.client.clone(), self.subject.repo.clone(), self.subject.number);
        let line = self.line.clone();
        let about = line.clone();
        let seen = self.seen();
        // Not the newest one: the server has to refuse what nobody has looked at.
        let head = self.merging.clone();
        match what {
            Send::Merge(_) => {}
            Send::Line => self.line_composer.update(cx, |input, cx| input.focus(window, cx)),
            _ => self.back_to_composer(window, cx),
        }
        self.work = Work::Running(what);
        cx.notify();
        let job = cx.background_executor().spawn(async move {
            match what {
                Send::Comment => return Ok((Some(client.comment(&repo, number, &body)?), None)),
                Send::Line => client.review(&repo, number, "COMMENT", &body, &seen, line.as_ref())?,
                Send::Approve => client.review(&repo, number, "APPROVED", &body, &seen, None)?,
                Send::Reject => client.review(&repo, number, "REQUEST_CHANGES", &body, &seen, None)?,
                Send::Merge(style) => {
                    client.merge(&repo, number, style, &head.context("nobody was asked")?)?
                }
                Send::Open(open) => {
                    // "Close with comment": the text goes first, like on the web.
                    if body.is_empty() {
                        client.set_open(&repo, number, open)?;
                    } else {
                        let comment = client.comment(&repo, number, &body)?;
                        return Ok((Some(comment), client.set_open(&repo, number, open).err()));
                    }
                }
                Send::Delete | Send::React | Send::Title => unreachable!("these have their own functions"),
            }
            anyhow::Ok((None, None))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.work = Work::Idle;
                match result {
                    Ok((comment, other_half)) => {
                        if matches!(what, Send::Merge(_)) {
                            this.merging = None;
                        }
                        if matches!(what, Send::Line) {
                            let done = take_out(&this.line_composer, &typed, window, cx);
                            // Somebody may be writing about another line by now.
                            if done && this.line == about {
                                this.write_on_line(None, window, cx);
                            }
                        } else if !matches!(what, Send::Merge(_)) {
                            take_out(&this.composer, &typed, window, cx);
                            let comment = comment.filter(|_| what == Send::Comment);
                            this.jump = Some(comment.map_or(Jump::End, Jump::Comment));
                        }
                        // The text has arrived and is gone from the field, so that the next try
                        // does not say it a second time.
                        if let Some(error) = other_half {
                            let why = match what {
                                Send::Open(true) => t(
                                    "Der Kommentar ist da, aber das Öffnen ging nicht.",
                                    "The comment was posted, but reopening failed.",
                                ),
                                _ => t(
                                    "Der Kommentar ist da, aber das Schließen ging nicht.",
                                    "The comment was posted, but closing failed.",
                                ),
                            };
                            this.work = Work::Failed(what, format!("{why} {error:#}").into());
                        }
                        this.refresh(cx);
                        cx.emit(IssueEvent::Changed);
                    }
                    Err(error) => {
                        this.work = Work::Failed(what, format!("{error:#}").into());
                        if this.areas.merge.is_focused(window) {
                            this.areas.merge.enter(window, cx);
                        }
                    }
                }
                cx.emit(IssueEvent::Answered);
                cx.notify();
            });
        })
        .detach();
    }

    fn start_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.subject.title.clone();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(t("Titel", "Title")));
        input.update(cx, |input, cx| {
            input.set_value(title, window, cx);
            input.focus(window, cx);
        });
        let enter = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.rename(window, cx);
            }
        });
        self.renaming = Some((input, enter));
        self.work.forget(|what| what == Send::Title);
        cx.notify();
    }

    fn stop_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.areas.title.has_focus(window, cx) {
            self.areas.title.enter(window, cx);
        }
        self.renaming = None;
        self.work.forget(|what| what == Send::Title);
        cx.notify();
    }

    fn rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((input, _)) = &self.renaming else { return };
        let title = input.read(cx).value().to_string();
        if title.trim() == self.subject.title.trim() {
            return self.stop_rename(window, cx);
        }
        let from = self.areas.title.clone();
        self.change_title(from, move |client, repo, number| client.rename(repo, number, &title), window, cx);
    }

    /// `from` has the button. It keeps the focus while the button is off.
    fn change_title(
        &mut self,
        from: Area,
        work: impl FnOnce(&Client, &str, u64) -> anyhow::Result<Issue> + std::marker::Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.work.runs() {
            return;
        }
        self.work = Work::Running(Send::Title);
        if from.has_focus(window, cx) {
            from.focus(window, cx);
        }
        cx.notify();
        let (client, repo, number) = (self.client.clone(), self.subject.repo.clone(), self.subject.number);
        let job = cx.background_executor().spawn(async move { work(&client, &repo, number) });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.work = Work::Idle;
                if from.has_focus(window, cx) {
                    if result.is_ok() { &this.areas.title } else { &from }.enter(window, cx);
                }
                match result {
                    Ok(issue) => {
                        this.renaming = None;
                        this.subject = issue.subject(&this.subject.repo);
                        cx.emit(IssueEvent::Subject(this.subject.clone()));
                        this.refresh(cx);
                        cx.emit(IssueEvent::Changed);
                    }
                    Err(error) => {
                        if error.is::<SignedOut>() {
                            cx.emit(IssueEvent::SignedOut);
                        }
                        this.work = Work::Failed(Send::Title, format!("{error:#}").into());
                    }
                }
                cx.emit(IssueEvent::Answered);
                cx.notify();
            });
        })
        .detach();
    }

    /// The title with a pencil next to it, or the field to write a new one.
    fn title(&self, may_edit: bool, cx: &mut Context<Self>) -> Div {
        let button = |id: &'static str| Button::new(id).h(px(28.)).px(px(10.));
        if let Some((input, _)) = &self.renaming {
            return h_flex()
                .key_context("Rename")
                .on_action(cx.listener(|this, _: &CancelRename, window, cx| this.stop_rename(window, cx)))
                .flex_1()
                .min_w_0()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(input).disabled(self.work.runs()).aria_label(t("Titel", "Title"))),
                )
                .child(
                    button("rename-save")
                        .primary()
                        .label(t("Speichern", "Save"))
                        .loading(self.work.is(|what| what == Send::Title))
                        .disabled(self.work.runs())
                        .on_click(cx.listener(|this, _, window, cx| this.rename(window, cx))),
                )
                .child(
                    button("rename-cancel")
                        .ghost()
                        .label(t("Abbrechen", "Cancel"))
                        .on_click(cx.listener(|this, _, window, cx| this.stop_rename(window, cx))),
                );
        }
        h_flex()
            .flex_1()
            .min_w_0()
            .items_start()
            .gap(px(4.))
            .child(
                div()
                    .min_w_0()
                    .pt(px(2.))
                    .text_size(px(17.))
                    .line_height(px(24.))
                    .line_clamp(2)
                    .text_ellipsis()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.subject.title.clone()),
            )
            .when(may_edit, |this| {
                this.child(
                    Button::new("rename")
                        .ghost()
                        .flex_none()
                        .size(px(28.))
                        .icon(menu_icon("pencil"))
                        .tooltip(t("Umbenennen", "Rename"))
                        .accessibility_label(t("Umbenennen", "Rename"))
                        .on_click(cx.listener(|this, _, window, cx| this.start_rename(window, cx))),
                )
            })
    }

    /// The commit that a review is about: the last one whose changes were on screen, even if more was
    /// pushed since. Without a look at the changes it is the newest one known here.
    fn seen(&self) -> String {
        if self.seen.is_empty() { self.newest().to_owned() } else { self.seen.clone() }
    }

    /// Two lines, so that the conversation gets the room: title and actions, then facts and pages.
    fn header(&self, wide: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (state_icon, color, state_text) = state_look(self.subject.kind, self.subject.state);
        let pull = self.details.as_ref().and_then(|details| details.pull.as_ref());
        let can_push = self.details.as_ref().is_some_and(|details| details.repo.permissions.push);
        let mergeable = self.subject.state == State::Open && pull.is_some() && can_push;
        let own = self.details.as_ref().is_some_and(|details| details.issue.user.login == self.me);
        let may_edit = own || can_push;
        let renaming = self.renaming.is_some();
        let repo = self.subject.repo.clone();
        let button = |id: &'static str| Button::new(id).h(px(28.)).px(px(10.));
        let (ask, run, menu) = (self.subject.clone(), self.subject.clone(), self.subject.clone());
        v_flex()
            .px(px(16.))
            .pt(px(10.))
            .border_b_1()
            .border_color(c(p().border))
            .child(
                h_flex()
                    .items_start()
                    .gap(px(8.))
                    // The icon at the end is above the end of the tabs, and its button goes past that.
                    .mr(px(-6.))
                    .child(self.areas.title.wrap(self.title(may_edit, cx)))
                    // The buttons keep their places while the title is written: a double click on "Save"
                    // must not land on the one that starts an agent.
                    .when(wide, |this| {
                        this.child(
                            button("ask-t3")
                                .label(t("In T3 fragen", "Ask in T3"))
                                .tooltip(t(
                                    "Entwurf in T3 Code öffnen und noch etwas dazuschreiben",
                                    "Open a draft in T3 Code and add to it",
                                ))
                                .on_click(move |_, window, cx| {
                                    window.dispatch_action(Box::new(AskT3((&ask).into())), cx);
                                }),
                        )
                        .child(
                            button("run-t3")
                                .label(t("In T3 erledigen", "Do in T3"))
                                .tooltip(t(
                                    "Ein Agent erledigt es sofort, pusht und antwortet hier",
                                    "An agent does it right away, pushes and answers here",
                                ))
                                .on_click(move |_, window, cx| {
                                    window.dispatch_action(Box::new(RunT3((&run).into())), cx);
                                }),
                        )
                    })
                    .when(self.subject.state == State::Draft && may_edit, |this| {
                        let button = button("remove-wip")
                            .label(t("WIP entfernen", "Remove WIP"))
                            .tooltip(t(
                                "Kein Entwurf mehr: nimmt „WIP:“ aus dem Titel",
                                "No longer a draft: takes “WIP:” out of the title",
                            ))
                            .loading(self.work.is(|what| what == Send::Title) && !renaming)
                            .disabled(self.work.runs() || renaming)
                            .on_click(cx.listener(|this, _, window, cx| {
                                let from = this.areas.wip.clone();
                                this.change_title(from, Client::remove_wip, window, cx);
                            }));
                        this.child(self.areas.wip.wrap(div().flex_none().child(button)))
                    })
                    .when(mergeable, |this| {
                        let merge = button("merge")
                            .primary()
                            .label(t("Mergen", "Merge"))
                            .on_click(cx.listener(|this, _, window, cx| this.ask_to_merge(window, cx)));
                        this.child(self.areas.merge_button.wrap(div().flex_none().child(merge)))
                    })
                    .child(
                        Button::new("share")
                            .ghost()
                            .size(px(28.))
                            .icon(menu_icon("share-android"))
                            .tooltip(t("Teilen und öffnen", "Share and open"))
                            .accessibility_label(t("Teilen und öffnen", "Share and open"))
                            .dropdown_menu_with_anchor(Anchor::TopRight, move |this, _, _| {
                                subject_menu(this, &menu)
                            }),
                    ),
            )
            .when_some(self.work.error(|what| what == Send::Title), |this, error| {
                this.child(error_line(error).pt(px(6.)))
            })
            .child(
                h_flex()
                    .min_h(px(34.))
                    .gap(px(14.))
                    .text_size(px(13.))
                    .text_color(c(p().text_muted))
                    .child(
                        h_flex()
                            .flex_none()
                            .gap(px(6.))
                            .text_color(c(color))
                            .child(icon(state_icon).text_color(c(color)))
                            .child(state_text),
                    )
                    .child(
                        Press::new("repo", format!("{} {repo}", t("Repository öffnen:", "Open repository:")))
                            .min_w_0()
                            .px(px(4.))
                            .mx(px(-4.))
                            .rounded(px(4.))
                            .hover(|style| style.text_color(c(p().text)))
                            .child(
                                div().min_w_0().truncate().child(format!("{repo} #{}", self.subject.number)),
                            )
                            .on_click(move |_, window, cx| {
                                let subject =
                                    Subject { title: repo.clone(), repo: repo.clone(), ..Subject::default() };
                                window.dispatch_action(Box::new(super::OpenSubject(subject)), cx);
                            }),
                    )
                    // The branches give way first.
                    .child(div().flex_1().min_w_0().flex_shrink(20.).when_some(pull, |this, pull| {
                        this.child(
                            h_flex()
                                .gap(px(6.))
                                .overflow_hidden()
                                .font_family(MONO_FONT)
                                .text_size(px(12.))
                                .child(div().min_w_0().truncate().child(pull.head.label.clone()))
                                .child(icon("arrow-right").size(px(12.)))
                                .child(div().flex_none().child(pull.base.label.clone())),
                        )
                    }))
                    .children(self.pages(cx)),
            )
    }

    /// Not while something was pushed that nobody has looked at here.
    fn may_merge(&self) -> bool {
        let pull = self.details.as_ref().and_then(|details| details.pull.as_ref());
        !self.work.runs()
            && pull.is_some_and(|pull| pull.mergeable && self.merging.as_ref() == Some(&pull.head.sha))
    }

    /// Opens the question, or closes it again.
    fn ask_to_merge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Not simply the newest commit: more may have been pushed since somebody looked.
        self.merging = if self.merging.is_some() { None } else { Some(self.seen()) };
        self.work.forget(|what| matches!(what, Send::Merge(_)));
        self.catch_up(cx);
        if self.merging.is_some() {
            self.areas.merge.enter(window, cx);
        } else if self.areas.head.has_focus(window, cx) {
            self.areas.merge_button.enter(window, cx);
        }
        cx.notify();
    }

    /// Asks once more before merging, right under the button that opened it.
    fn merge_bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let (details, head) = (self.details.as_ref()?, self.merging.as_ref()?);
        let pull = details.pull.as_ref()?;
        let styles = merge_styles(&details.repo);
        let chosen = self
            .merge_style
            .or_else(|| styles.iter().map(|(id, _)| *id).find(|id| *id == details.repo.default_merge_style))
            .or_else(|| styles.first().map(|(id, _)| *id));
        let all: Vec<&'static str> = styles.iter().map(|(id, _)| *id).collect();
        let choose = {
            let now = all.iter().position(|id| Some(*id) == chosen).unwrap_or(0);
            let handles = self.merge_choices.clone();
            Rc::new(move |this: &mut Self, by: isize, window: &mut Window, cx: &mut Context<Self>| {
                let next = (now as isize + by).rem_euclid(all.len().max(1) as isize) as usize;
                if let Some(id) = all.get(next) {
                    this.merge_style = Some(*id);
                    handles[next].focus(window, cx);
                    cx.notify();
                }
            })
        };
        let choose_back = choose.clone();
        let failing = details
            .checks
            .iter()
            .filter(|check| matches!(check.status.as_str(), "failure" | "error"))
            .count();
        Some(
            self.areas.merge.wrap(
                v_flex()
                    .id("merge-bar")
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        if event.keystroke.key == "escape" {
                            cx.stop_propagation();
                            this.ask_to_merge(window, cx);
                        }
                    }))
                    // Together the padding of the header, so its text is below the title.
                    .mx(px(6.))
                    .mt(px(12.))
                    .p(px(10.))
                    .gap(px(12.))
                    .rounded(px(8.))
                    .bg(c(p().raised))
                    .child(format!("{} {} {}", pull.head.label, t("mergen in", "into"), pull.base.label))
                    .when(!pull.mergeable, |this| {
                        this.child(error_line(t(
                    "Es gibt Konflikte, oder der Server prüft noch. So lässt sich das nicht mergen.",
                    "There are conflicts, or the server is still checking. This cannot be merged yet.",
                )))
                    })
                    .when(pull.head.sha != *head, |this| {
                        this.child(error_line(if self.line.is_some() {
                            // The diff does not change under that comment.
                            t(
                                "Inzwischen wurde gepusht. Schließ erst den Kommentar an der Zeile, dann kommen die neuen Änderungen.",
                                "Something was pushed meanwhile. Close the comment on the line first, then the new changes appear.",
                            )
                        } else {
                            t(
                                "Inzwischen wurde gepusht. Schau dir die Änderungen an und öffne das Mergen neu.",
                                "Something was pushed meanwhile. Look at the changes and open the merge again.",
                            )
                        }))
                    })
                    .when(failing > 0, |this| {
                        this.child(error_line(match failing {
                            1 => t("Ein Check ist fehlgeschlagen.", "One check has failed.").to_owned(),
                            _ => format!(
                                "{failing} {}",
                                t("Checks sind fehlgeschlagen.", "checks have failed.")
                            ),
                        }))
                    })
                    .child(
                        // One stop for all of them, as usual: the arrow keys choose.
                        h_flex()
                            .id("merge-styles")
                            .role(Role::RadioGroup)
                            .aria_label(t("Art des Merges", "How to merge"))
                            .key_context("Arrows")
                            .on_action(
                                cx.listener(move |this, _: &RowDown, window, cx| choose(this, 1, window, cx)),
                            )
                            .on_action(cx.listener(move |this, _: &RowUp, window, cx| {
                                choose_back(this, -1, window, cx)
                            }))
                            .flex_wrap()
                            .gap(px(16.))
                            .children(styles.into_iter().enumerate().map(|(index, (id, label))| {
                                let active = chosen == Some(id);
                                Press::new(id, label)
                                    .role(Role::RadioButton)
                                    .aria_toggled(if active { Toggled::True } else { Toggled::False })
                                    .track(&self.merge_choices[index])
                                    .tab_stop(active)
                                    .px(px(5.))
                                    .mx(px(-5.))
                                    .rounded(px(4.))
                                    .gap(px(8.))
                                    .text_color(c(if active { p().text } else { p().text_muted }))
                                    .child(
                                        div()
                                            .size(px(14.))
                                            .rounded_full()
                                            .border_1()
                                            .border_color(c(if active { p().accent } else { p().text_faint }))
                                            .when(active, |this| this.border_4()),
                                    )
                                    .child(label)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.merge_style = Some(id);
                                        cx.notify();
                                    }))
                            })),
                    )
                    .child(
                        h_flex()
                            .gap(px(8.))
                            .when_some(chosen, |this, style| {
                                this.child(
                                    Button::new("merge-now")
                                        .primary()
                                        .h(px(28.))
                                        .px(px(12.))
                                        .label(t("Jetzt mergen", "Merge now"))
                                        .loading(self.work.is(|what| matches!(what, Send::Merge(_))))
                                        .disabled(!self.may_merge())
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.send(Send::Merge(style), window, cx);
                                        })),
                                )
                            })
                            .child(
                                Button::new("merge-cancel")
                                    .ghost()
                                    .h(px(28.))
                                    .px(px(12.))
                                    .label(t("Abbrechen", "Cancel"))
                                    .on_click(
                                        cx.listener(|this, _, window, cx| this.ask_to_merge(window, cx)),
                                    ),
                            ),
                    )
                    .when_some(self.work.error(|what| matches!(what, Send::Merge(_))), |this, error| {
                        this.child(error_line(error))
                    }),
            ),
        )
    }

    fn pages(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let pull = self.details.as_ref()?.pull.as_ref()?;
        let view = cx.weak_entity();
        let page = |id: &'static str, label, count, page| {
            let view = view.clone();
            text_tab(id, label, count, self.page == page)
                .child(aim::target(id, move |_, cx| {
                    let _ = view.update(cx, |view, cx| view.fetch(page, cx));
                }))
                .on_click(cx.listener(move |this, _, _, cx| this.turn_to(page, cx)))
        };
        let files = Some(pull.changed_files as usize);
        Some(
            h_flex()
                .flex_none()
                .self_end()
                .gap(px(16.))
                .child(page("conversation", t("Verlauf", "Conversation"), None, Page::Conversation))
                .child(
                    page("files", t("Dateien", "Files"), files, Page::Files)
                        .child(diff_size(pull.additions as usize, pull.deletions as usize)),
                )
                .child(page("commits", "Commits", None, Page::Commits)),
        )
    }

    /// What the right mouse button offers on a message.
    fn menu_of(
        &self,
        message: Message,
        text: Option<&Entity<TextViewState>>,
    ) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + use<> {
        let spot = Spot { subject: self.subject.clone(), message: Some(message) };
        let text = text.cloned();
        move |menu, _, cx| {
            let selected = text.as_ref().map(|text| text.read(cx).selected_text()).unwrap_or_default();
            message_menu(menu, &spot, &selected)
        }
    }

    /// The button for that menu, for everybody who has no right mouse button at hand. It also has
    /// the links of the text, which only the mouse gets to otherwise.
    fn more_button(
        &self,
        id: (&'static str, u64),
        message: Message,
        text: Option<&Entity<TextViewState>>,
        source: &str,
    ) -> impl IntoElement + use<> {
        let (name, source) = (message.login.clone(), source.to_owned());
        let (base, repo) = (self.client.base.clone(), self.subject.repo.clone());
        let menu = self.menu_of(message, text);
        Press::icon_box(id, format!("{} {name}", t("Menü der Nachricht von", "Menu of the message by")))
            .h(px(22.))
            .child(icon("kebab-horizontal"))
            .keys_only()
            .dropdown_menu_with_anchor(Anchor::TopRight, move |this, window, cx| {
                let links = crate::links::links(&prepare(&source, &base, &repo));
                let this = menu(this, window, cx);
                if links.is_empty() { this } else { link_menu(this.separator(), &links).scrollable(true) }
            })
    }

    fn react(&mut self, id: i64, name: Option<&'static str>, cx: &mut Context<Self>) {
        if !self.reacting.insert(id) {
            return;
        }
        let client = self.client.clone();
        let repo = self.subject.repo.clone();
        let number = self.subject.number;
        let change = name.map(|name| {
            let mine = self
                .reactions
                .get(&id)
                .into_iter()
                .flatten()
                .any(|r| r.content == name && r.user.login == self.me);
            (name, mine)
        });
        let job = cx.background_executor().spawn(async move { client.reactions(&repo, number, id, change) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.reacting.remove(&id);
                match result {
                    Ok(items) => {
                        this.reactions.insert(id, items);
                    }
                    Err(error) => {
                        this.reactions.entry(id).or_default();
                        if change.is_some() {
                            // Everything else that is being sent or went wrong matters more.
                            this.work.forget(|what| what == Send::React);
                            if matches!(this.work, Work::Idle) {
                                this.work = Work::Failed(Send::React, format!("{error:#}").into());
                            }
                        }
                        if error.is::<SignedOut>() {
                            cx.emit(IssueEvent::SignedOut);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        if change.is_some() {
            cx.notify();
        }
    }

    fn reaction_bar(&self, id: i64, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        use gpui_kit::component::{Selectable as _, popover::Popover};
        let view = cx.weak_entity();
        let busy = self.reacting.contains(&id);
        let items = self.reactions.get(&id).map(Vec::as_slice).unwrap_or_default();
        let mine =
            REACTIONS.map(|(name, _)| items.iter().any(|r| r.content == name && r.user.login == self.me));
        let (emoji, inside) = (self.areas.emoji.clone(), self.areas.emoji.clone());
        let picker = Popover::new(("reactions", id as u64))
            .anchor(Anchor::TopRight)
            .on_open_change(move |open, window, cx| {
                if *open {
                    emoji.enter(window, cx);
                }
            })
            .trigger(
                Press::icon(("smile", id as u64), "smiley", t("Reagieren", "Add reaction"))
                    .size(px(26.))
                    .h(px(22.))
                    .shy("message"),
            )
            .content(move |_, _, cx| {
                let rows = v_flex().id("emoji").key_context("Buttons").children((0..2).map(|row| {
                    h_flex().children((row * 4..row * 4 + 4).map(|i| {
                        let (name, emoji) = REACTIONS[i];
                        let view = view.clone();
                        Button::new(name)
                            .accessibility_label(name)
                            .ghost()
                            .size(px(38.))
                            .p_0()
                            .selected(mine[i])
                            .child(div().text_size(px(19.)).child(emoji))
                            .on_click(cx.listener(move |state, _, window, cx| {
                                state.dismiss(window, cx);
                                let _ = view.update(cx, |this, cx| this.react(id, Some(name), cx));
                            }))
                    }))
                }));
                inside.trap(rows)
            });
        h_flex()
            // The padding of the first button, for when this is on a line of its own.
            .ml(px(-5.))
            .gap(px(2.))
            .children(REACTIONS.iter().enumerate().filter_map(|(i, &(name, emoji))| {
                let users: Vec<_> =
                    items.iter().filter(|r| r.content == name).map(|r| r.user.login.as_str()).collect();
                if users.is_empty() {
                    return None;
                }
                let label = format!("{emoji} {}", users.len());
                Some(
                    Button::new((name, id as u64))
                        .ghost()
                        .h(px(22.))
                        .px(px(5.))
                        .label(label)
                        .tooltip(users.join(", "))
                        .selected(mine[i])
                        // Not off, because that would take the focus away from it.
                        .when(busy, |this| this.opacity(0.5))
                        .on_click(cx.listener(move |this, _, _, cx| this.react(id, Some(name), cx))),
                )
            }))
            .child(picker)
    }

    fn row(&mut self, index: usize, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.rows.get(index) else { return div().into_any_element() };
        if matches!(row.kind, RowKind::Speech) && !self.reactions.contains_key(&row.id) {
            self.react(row.id, None, cx);
        }
        let row = &self.rows[index];
        let time = meta(ago(row.time));
        let name = div().font_weight(FontWeight::SEMIBOLD).child(row.user.login.clone());
        let speech = row.speaks();
        let line = h_flex()
            .flex_wrap()
            .gap_x(px(6.))
            // Above the text of the message: its padding and its border. There is no room to move the
            // message out instead, the picture is in the way.
            .pl(px(15.))
            .child(name)
            .when(!row.action.is_empty(), |this| {
                this.child(div().text_color(c(p().text_muted)).child(row.action.clone()))
            })
            .children(row.links.iter().enumerate().map(|(nth, link)| {
                let url = SharedString::from(link.url.clone());
                Press::new(("link", nth), link.label.clone())
                    .role(Role::Link)
                    .max_w_full()
                    .px(px(3.))
                    .mx(px(-3.))
                    .rounded(px(3.))
                    .text_color(c(p().accent_text))
                    .hover(|style| style.underline())
                    .child(link.label.clone())
                    .on_click(move |_, window, cx| {
                        window.dispatch_action(Box::new(super::OpenLink(url.clone())), cx)
                    })
            }))
            .child(time)
            .when(row.mention, |this| this.child(mention_mark()));
        let left = match row.kind {
            RowKind::Speech => avatar(&row.user, 32.),
            RowKind::Note { icon: name, color } => h_flex()
                .w(px(32.))
                .h(px(20.))
                .justify_center()
                .child(icon(name).text_color(c(color)))
                .into_any_element(),
        };
        let own = row.user.login == self.me;
        let id = row.id;
        let line = line.when(
            own && id > 0
                && matches!(row.kind, RowKind::Speech)
                && row.action.is_empty()
                && self.editing.is_none()
                && !self.work.runs(),
            |line| {
                let button = |key: &'static str| Button::new((key, id as u64)).ghost().h(px(22.)).px(px(6.));
                if self.confirm_delete == Some(id) {
                    let buttons = h_flex()
                        .gap(px(6.))
                        .child(button("cancel-delete").label(t("Abbrechen", "Cancel")).on_click(cx.listener(
                            |this, _, window, cx| {
                                this.confirm_delete = None;
                                this.areas.delete.enter(window, cx);
                                cx.notify()
                            },
                        )))
                        .child(
                            button("confirm-delete")
                                .label(t("Endgültig löschen", "Confirm delete"))
                                .on_click(cx.listener(move |this, _, _, cx| this.delete_comment(id, cx))),
                        );
                    line.child(self.areas.confirm.wrap(buttons))
                } else {
                    let source = row.source.clone();
                    line.child(button("edit").label(t("Bearbeiten", "Edit")).on_click(cx.listener(
                        move |this, _, window, cx| {
                            this.draft = Some((
                                this.composer.read(cx).value().to_string(),
                                std::mem::take(&mut this.images),
                            ));
                            this.editing = Some(id);
                            this.confirm_delete = None;
                            this.work.forget(Send::at_field);
                            this.composer.update(cx, |input, cx| {
                                input.set_value(source.clone(), window, cx);
                                input.focus(window, cx)
                            });
                            cx.notify();
                        },
                    )))
                    .child({
                        let delete =
                            div().flex_none().child(button("delete").label(t("Löschen", "Delete")).on_click(
                                cx.listener(move |this, _, window, cx| {
                                    this.confirm_delete = Some(id);
                                    this.deleting = Some(id);
                                    // Enter a second time must not delete it.
                                    this.areas.confirm.enter(window, cx);
                                    cx.notify()
                                }),
                            ));
                        if self.deleting == Some(id) { self.areas.delete.wrap(delete) } else { delete }
                    })
                }
            },
        );
        let line = line.when(matches!(row.kind, RowKind::Speech), |line| {
            line.child(div().flex_1()).child(self.reaction_bar(id, cx))
        });
        let line = line.when(speech, |line| {
            line.when(!matches!(row.kind, RowKind::Speech), |line| line.child(div().flex_1()))
                .child(self.more_button(("more", id as u64), row.message(), row.text.as_ref(), &row.source))
        });
        let highlighted = self.highlight == Some(row.id);
        let head = h_flex()
            .id(("message", index))
            .group("message")
            .items_start()
            .w_full()
            .gap(px(12.))
            .child(left)
            .child(v_flex().flex_1().min_w_0().gap(px(6.)).child(Seen::new("line", line)).when_some(
                row.text.as_ref(),
                |this, text| {
                    this.child(
                        div()
                            .px(px(14.))
                            .py(px(10.))
                            .rounded(px(10.))
                            .border_1()
                            .border_color(if highlighted { c(p().accent) } else { transparent_black() })
                            .bg(c(if own && row.id != 0 { p().own_comment } else { p().raised }))
                            .child(markdown(text)),
                    )
                },
            ));
        // Labels, pushes and the like say nothing of their own, so their menu is about the whole.
        let head = if speech {
            head.context_menu(self.menu_of(row.message(), row.text.as_ref())).into_any_element()
        } else {
            let subject = self.subject.clone();
            head.context_menu(move |menu, _, _| subject_menu(menu, &subject)).into_any_element()
        };
        // Comments on the code are beside the head and not in it, because menus inside each other
        // would all open.
        let whole = v_flex()
            .w_full()
            .px(px(16.))
            .pb(px(if speech { 14. } else { 10. }))
            .gap(px(6.))
            .child(head)
            .children(row.inline.iter().map(|inline| {
                v_flex()
                    .id(("code-message", inline.comment.id as u64))
                    .ml(px(44.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(c(if highlighted && row.text.is_none() {
                        p().accent
                    } else {
                        p().border_strong
                    }))
                    .overflow_hidden()
                    .child(
                        h_flex()
                            .px(px(14.))
                            .py(px(6.))
                            .gap(px(8.))
                            .child(meta(inline.comment.path.clone()).font_family(MONO_FONT))
                            .when(inline.mention, |this| this.child(mention_mark()))
                            .when(inline.comment.resolver.is_some(), |this| {
                                this.child(meta(t("Erledigt", "Resolved")))
                            })
                            .child(div().flex_1())
                            .child(self.more_button(
                                ("code-more", inline.comment.id as u64),
                                inline.message(),
                                Some(&inline.text),
                                &inline.comment.body,
                            )),
                    )
                    .child(hunk_tail(&inline.comment.diff_hunk))
                    .child(div().px(px(14.)).py(px(10.)).child(markdown(&inline.text)))
                    .context_menu(self.menu_of(inline.message(), Some(&inline.text)))
            }))
            .into_any_element();
        self.walk.row(index, whole)
    }

    fn conversation(&self, wide: bool, cx: &mut Context<Self>) -> AnyElement {
        let Some(details) = &self.details else { return div().into_any_element() };
        h_flex()
            .items_start()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(
                        self.walk
                            .wrap(
                                false,
                                div().relative().flex_1().min_h_0().child(
                                    list(self.list.clone(), cx.processor(Self::row)).size_full().pt(px(12.)),
                                ),
                            )
                            .vertical_scrollbar(&self.list),
                    )
                    .child(self.reply(cx)),
            )
            .when(wide, |this| {
                this.child(self.areas.side.wrap(div().flex_none().h_full().child(sidebar(details))))
            })
            .into_any_element()
    }

    /// One line until it needs more. What is rare or needs a text first is behind the last button.
    fn reply(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let has_text = !self.composer.read(cx).value().trim().is_empty();
        let open = matches!(self.subject.state, State::Open | State::Draft);
        let reviewable = open
            && self.subject.kind == Kind::Pull
            && self.details.as_ref().is_some_and(|details| details.issue.user.login != self.me);
        let view = cx.entity();
        let sending = self.work.runs();
        // The line and the merge have their own place for this, as long as they are open.
        let merging = self.merging.is_some();
        let error = self.work.error(|what| what.at_field() || matches!(what, Send::Merge(_)) && !merging);
        let editing = self.editing.is_some();
        let simple = !editing && self.images.is_empty();
        let merged = self.subject.state == State::Merged;
        let button = |id: &'static str| Button::new(id).h(px(36.)).px(px(12.));
        let reply = v_flex()
            .px(px(16.))
            .pt(px(6.))
            .pb(px(12.))
            .gap(px(8.))
            .when(!self.images.is_empty(), |panel| {
                panel.child(Scroller::row("pending-images").gap(px(8.)).children(
                    self.images.iter().enumerate().map(|(index, image)| {
                        let source: ImageSource = match image {
                            PendingImage::File(path) => path.clone().into(),
                            PendingImage::Clipboard { image, .. } => image.clone().into(),
                        };
                        let pending = image.clone();
                        let name = image.name().to_owned();
                        div()
                            .relative()
                            .flex_none()
                            .w(px(112.))
                            .h(px(80.))
                            .rounded(px(8.))
                            .overflow_hidden()
                            .bg(c(p().raised))
                            .border_1()
                            .border_color(c(p().border))
                            .child(
                                Press::new(
                                    ("preview-image", index),
                                    format!("{} {name}", t("Bild ansehen:", "Look at the image:")),
                                )
                                .size_full()
                                // Else the picture would lie on the ring.
                                .p(px(3.))
                                .rounded(px(7.))
                                .on_click(cx.listener(move |_, _, window, cx| {
                                    if let Some(image) = pending.preview(window, cx) {
                                        cx.emit(IssueEvent::Preview(image));
                                    }
                                }))
                                .child(
                                    img(source)
                                        .size_full()
                                        .object_fit(ObjectFit::Contain)
                                        .with_fallback(move || meta(name.clone()).into_any_element()),
                                ),
                            )
                            .child(
                                div().absolute().top(px(3.)).right(px(3.)).child(
                                    Press::icon(
                                        ("remove-image", index),
                                        "x",
                                        t("Bild entfernen", "Remove image"),
                                    )
                                    .size(px(22.))
                                    .rounded_full()
                                    .bg(c(p().raised))
                                    .when(!sending, |button| {
                                        button.on_click(cx.listener(move |this, _, window, cx| {
                                            this.images.remove(index);
                                            if index == this.images.len() {
                                                this.back_to_composer(window, cx);
                                            }
                                            cx.notify();
                                        }))
                                    }),
                                ),
                            )
                    }),
                ))
            })
            .when_some(error, |this, error| this.child(error_line(error)))
            .child(
                h_flex()
                    .items_end()
                    .gap(px(8.))
                    .child(div().flex_1().min_w_0().child(self.field.clone()))
                    .when(editing, |bar| {
                        bar.child(
                            button("cancel-edit")
                                .label(t("Abbrechen", "Cancel"))
                                .disabled(sending)
                                .on_click(cx.listener(|this, _, window, cx| this.finish_edit(window, cx))),
                        )
                    })
                    .when(reviewable && simple, |this| {
                        this.child(
                            button("approve").label(t("Freigeben", "Approve")).disabled(sending).on_click(
                                cx.listener(|this, _, window, cx| this.send(Send::Approve, window, cx)),
                            ),
                        )
                    })
                    .child(
                        button("comment")
                            .primary()
                            .label(if editing {
                                t("Speichern", "Save")
                            } else {
                                t("Kommentieren", "Comment")
                            })
                            .disabled(sending || (!has_text && self.images.is_empty()))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.send(Send::Comment, window, cx)),
                            ),
                    )
                    .when(!merged && simple, |this| {
                        this.child(
                            Button::new("more")
                                .size(px(36.))
                                .icon(menu_icon("kebab-horizontal"))
                                .tooltip(t("Mehr", "More"))
                                .accessibility_label(t("Mehr", "More"))
                                .disabled(sending)
                                .dropdown_menu_with_anchor(Anchor::BottomRight, move |menu, _, _| {
                                    let item = |label, what: Send| {
                                        let view = view.clone();
                                        PopupMenuItem::new(label).on_click(move |_, window, cx| {
                                            view.update(cx, |view, cx| view.send(what, window, cx));
                                        })
                                    };
                                    menu.when(reviewable, |menu| {
                                        menu.item(
                                            item(t("Änderungen anfordern", "Request changes"), Send::Reject)
                                                .disabled(!has_text),
                                        )
                                    })
                                    .item(item(
                                        match (open, has_text) {
                                            (true, false) => t("Schließen", "Close"),
                                            (true, true) => {
                                                t("Kommentieren und schließen", "Comment and close")
                                            }
                                            (false, false) => t("Wieder öffnen", "Reopen"),
                                            (false, true) => {
                                                t("Kommentieren und wieder öffnen", "Comment and reopen")
                                            }
                                        },
                                        Send::Open(!open),
                                    ))
                                }),
                        )
                    }),
            );
        self.areas.reply.wrap(reply)
    }

    fn files_page(&self, wide: bool, cx: &mut Context<Self>) -> AnyElement {
        let state = match &self.files {
            None => return empty(t("Lädt…", "Loading…")).px(px(16.)).into_any_element(),
            Some(Err(error)) => return error_line(error.clone()).px(px(16.)).py(px(20.)).into_any_element(),
            Some(Ok(state)) => state,
        };
        let names = state.files.iter().enumerate().map(|(index, file)| {
            let (folder, name) = file.path.rsplit_once('/').unwrap_or(("", &file.path));
            let sights = &state.sights[index];
            let nothing_left = !sights.is_empty() && sights.iter().all(|sight| sight.hidden());
            Press::new(index, file.path.clone())
                .w_full()
                .flex_none()
                .gap(px(8.))
                .px(px(8.))
                .py(px(5.))
                .rounded(px(6.))
                .hover(|style| style.bg(c(p().row_hover)))
                .child(file_icon(file.change))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(13.))
                                .when(nothing_left, |this| this.text_color(c(p().text_faint)))
                                .truncate()
                                .child(name.to_owned()),
                        )
                        .when(!folder.is_empty(), |this| {
                            this.child(meta_box().truncate().child(folder.to_owned()))
                        }),
                )
                .on_click(cx.listener(move |this, event, window, cx| {
                    let Some(Ok(state)) = &this.files else { return };
                    if let Some(row) = state.rows.iter().position(|row| *row == DiffRow::File(index)) {
                        this.diff_list.scroll_to(ListOffset { item_ix: row, offset_in_item: px(0.) });
                        if matches!(event, ClickEvent::Keyboard(_)) {
                            this.diff_walk.go(row, true, window);
                        }
                        cx.notify();
                    }
                }))
        });
        h_flex()
            .items_start()
            .flex_1()
            .min_h_0()
            .w_full()
            .when(wide, |this| {
                let names = Scroller::new("file-names")
                    .size_full()
                    .px(px(8.))
                    .py(px(10.))
                    .border_r_1()
                    .border_color(c(p().border))
                    .children(names);
                this.child(self.areas.names.rows(div().w(px(230.)).flex_none().h_full().child(names)))
            })
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .when_some(self.files_error.clone(), |this, error| {
                        let why = t(
                            "Diese Änderungen sind vielleicht veraltet. Das Laden der neuen ging nicht:",
                            "These changes may be out of date. Loading the new ones failed:",
                        );
                        this.child(error_line(format!("{why} {error}")).px(px(16.)).py(px(9.)))
                    })
                    .child(
                        self.diff_walk
                            .wrap(
                                false,
                                div().relative().flex_1().min_h_0().w_full().child(
                                    list(self.diff_list.clone(), cx.processor(Self::diff_row)).size_full(),
                                ),
                            )
                            .vertical_scrollbar(&self.diff_list),
                    ),
            )
            .into_any_element()
    }

    fn diff_row(&mut self, index: usize, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let row = self.diff_row_inside(index, cx);
        self.diff_walk.row(index, row)
    }

    fn diff_row_inside(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(Ok(state)) = &self.files else { return div().into_any_element() };
        match state.rows.get(index) {
            None => div().into_any_element(),
            Some(DiffRow::Summary) => {
                let count = |sight| state.sights.iter().flatten().filter(|one| **one == sight).count();
                h_flex()
                    .w_full()
                    .px(px(16.))
                    .py(px(9.))
                    .gap(px(12.))
                    .child(meta(hidden_summary(count(Sight::Same), count(Sight::Done))))
                    .child(
                        Press::quiet(
                            "show-hidden",
                            if self.show_hidden {
                                t("Wieder ausblenden", "Hide again")
                            } else {
                                t("Alle anzeigen", "Show all")
                            },
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_hidden = !this.show_hidden;
                            this.rebuild_diff(cx);
                            cx.notify();
                        })),
                    )
                    .into_any_element()
            }
            Some(&DiffRow::Hidden(file, first, last)) => Press::new(
                spot("hidden", &state.files[file], first_line(state, file, first)),
                format!("{}: {}", hidden_label(state, self.review, file, first, last), t("Anzeigen", "Show")),
            )
            .w_full()
            .px(px(16.))
            .py(px(7.))
            .gap(px(8.))
            .hover(|style| style.bg(c(p().raised)))
            .child(icon("chevron-right"))
            .child(meta(hidden_label(state, self.review, file, first, last)).flex_1().min_w_0().truncate())
            .child(meta(t("Anzeigen", "Show")).flex_none())
            .on_click({
                let head = state.head.clone();
                cx.listener(move |this, _, window, cx| {
                    this.press_hide(file, first..=last, &head, false, window, cx)
                })
            })
            .into_any_element(),
            Some(&DiffRow::File(file_index)) => {
                let file = &state.files[file_index];
                let collapsed = state.collapsed.contains(&file_index);
                let name = if file.change == FileChange::Moved && file.old_path != file.path {
                    format!("{} → {}", file.old_path, file.path)
                } else {
                    file.path.clone()
                };
                // The button fills the line, and what is to be seen lies on top of it. So the one
                // that hides the file is beside it and not inside.
                let fold = Press::new(spot("file", file, ""), name.clone())
                    .aria_expanded(!collapsed)
                    .absolute()
                    .inset_0()
                    .bg(c(p().raised))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(Ok(state)) = &mut this.files
                            && !state.collapsed.remove(&file_index)
                        {
                            state.collapsed.insert(file_index);
                        }
                        this.rebuild_diff(cx);
                        cx.notify();
                    }));
                let header = h_flex()
                    .relative()
                    .w_full()
                    .px(px(16.))
                    .py(px(9.))
                    .gap(px(8.))
                    .child(fold)
                    .child(icon(if collapsed { "chevron-right" } else { "chevron-down" }))
                    .child(file_icon(file.change))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(MONO_FONT)
                            .text_size(px(12.5))
                            .child(name),
                    )
                    .when(
                        self.review.hide_by_hand && state.sights[file_index].contains(&Sight::Shown),
                        |this| {
                            let (last, head) = (file.hunks.len() - 1, state.head.clone());
                            this.child(
                                Press::quiet(spot("hide-file", file, ""), t("Ausblenden", "Hide")).on_click(
                                    cx.listener(move |this, _, window, cx| {
                                        // The header itself folds the file.
                                        cx.stop_propagation();
                                        this.press_hide(file_index, 0..=last, &head, true, window, cx);
                                    }),
                                ),
                            )
                        },
                    )
                    .when(!file.binary, |this| this.child(diff_size(file.added, file.removed)));
                // The list measures its rows without their margins, so space goes inside.
                div().w_full().when(index > 0, |this| this.pt(px(20.))).child(header).into_any_element()
            }
            Some(&DiffRow::Note(file)) => empty(if state.files[file].binary {
                t("Binärdatei", "Binary file")
            } else {
                t("Kein Inhalt geändert", "No content changed")
            })
            .px(px(16.))
            .into_any_element(),
            Some(&DiffRow::Hunk(file, hunk)) => {
                let (at, sight) = (hunk, state.sights[file][hunk]);
                let id = spot("hide-hunk", &state.files[file], first_line(state, file, hunk));
                let hunk = &state.files[file].hunks[hunk];
                h_flex()
                    .w_full()
                    .px(px(16.))
                    .py(px(5.))
                    .gap(px(12.))
                    .child(
                        meta(format!(
                            "{} {}  {}",
                            t("Zeile", "Line"),
                            hunk.new_start.max(hunk.old_start),
                            hunk.context
                        ))
                        .font_family(MONO_FONT)
                        .text_color(c(p().text_faint))
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                    )
                    .child(match sight {
                        Sight::Shown if self.review.hide_by_hand => Press::quiet(id, t("Ausblenden", "Hide"))
                            .on_click({
                                let head = state.head.clone();
                                cx.listener(move |this, _, window, cx| {
                                    this.press_hide(file, at..=at, &head, true, window, cx)
                                })
                            })
                            .into_any_element(),
                        Sight::Shown | Sight::Pinned => div().into_any_element(),
                        Sight::Same => meta(t("Gleiche Änderung", "Same change")).into_any_element(),
                        Sight::Done => meta(t("Ausgeblendet", "Hidden")).into_any_element(),
                    })
                    .into_any_element()
            }
            Some(&DiffRow::Line(file, hunk, line)) => {
                let stops = line == 0 || self.cursor == Some(index);
                let target = line_ref(&state.files[file], hunk, line);
                let id = spot("line", &state.files[file], format_args!("{} {}", target.new, target.old));
                let line = &state.files[file].hunks[hunk].lines[line];
                let button = code_line(id, line)
                    .tab_stop(stops)
                    .hover(|style| style.bg(c(p().raised)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.write_on_line(Some(target.clone()), window, cx)
                    }));
                div()
                    .w_full()
                    .on_action(cx.listener(move |this, _: &RowDown, window, cx| {
                        this.step_line(index, true, window, cx)
                    }))
                    .on_action(cx.listener(move |this, _: &RowUp, window, cx| {
                        this.step_line(index, false, window, cx)
                    }))
                    .child(button)
                    .into_any_element()
            }
            Some(&DiffRow::Thread(thread)) => div()
                .w_full()
                .px(px(6.))
                .py(px(8.))
                .child(v_flex().w_full().p(px(10.)).gap(px(14.)).rounded(px(10.)).bg(c(p().raised)).children(
                    state.threads[thread].comments.iter().map(|inline| {
                        h_flex()
                            .id(("thread-message", inline.comment.id as u64))
                            .items_start()
                            .gap(px(10.))
                            .child(avatar(&inline.comment.user, 24.))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(4.))
                                    .child(
                                        h_flex()
                                            .gap(px(6.))
                                            .child(
                                                div()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(inline.comment.user.login.clone()),
                                            )
                                            .child(meta(ago(inline.comment.created_at)))
                                            .when(inline.mention, |this| this.child(mention_mark()))
                                            .when(inline.comment.resolver.is_some(), |this| {
                                                this.child(meta(t("Erledigt", "Resolved")))
                                            })
                                            .child(div().flex_1())
                                            .child(self.more_button(
                                                ("thread-more", inline.comment.id as u64),
                                                inline.message(),
                                                Some(&inline.text),
                                                &inline.comment.body,
                                            )),
                                    )
                                    .child(markdown(&inline.text)),
                            )
                            .context_menu(self.menu_of(inline.message(), Some(&inline.text)))
                    }),
                ))
                .into_any_element(),
            Some(DiffRow::Compose) => Seen::new(
                "compose",
                self.areas.line.wrap(
                    v_flex()
                        .relative()
                        .w_full()
                        .px(px(16.))
                        .py(px(8.))
                        .gap(px(8.))
                        .child(self.line_field.clone())
                        .when_some(self.work.error(|what| what == Send::Line), |this, error| {
                            this.child(error_line(error))
                        })
                        .child(
                            h_flex()
                                .justify_end()
                                .gap(px(8.))
                                .child(
                                    Button::new("line-cancel")
                                        .ghost()
                                        .h(px(28.))
                                        .px(px(12.))
                                        .label(t("Abbrechen", "Cancel"))
                                        // Cancelling would only hide that it is being sent.
                                        .disabled(self.work.is(|what| what == Send::Line))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.write_on_line(None, window, cx)
                                        })),
                                )
                                .child(
                                    Button::new("line-send")
                                        .primary()
                                        .h(px(28.))
                                        .px(px(12.))
                                        .label(t("Kommentieren", "Comment"))
                                        .loading(self.work.is(|what| what == Send::Line))
                                        .disabled(self.work.runs())
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.send(Send::Line, window, cx)
                                        })),
                                ),
                        ),
                ),
            )
            .into_any_element(),
        }
    }

    fn commits_page(&self) -> AnyElement {
        let commits = match &self.commits {
            None => return empty(t("Lädt…", "Loading…")).px(px(16.)).into_any_element(),
            Some(Err(error)) => return error_line(error.clone()).px(px(16.)).py(px(20.)).into_any_element(),
            Some(Ok(commits)) => commits,
        };
        let rows = Scroller::new("commits").size_full().px(px(6.)).py(px(10.)).children(
            commits.iter().enumerate().map(|(index, commit)| {
                let url = format!("{}/{}/commit/{}", self.client.base, self.subject.repo, commit.sha);
                let title = commit.commit.message.lines().next().unwrap_or_default().to_owned();
                let author = if commit.author.login.is_empty() {
                    &commit.commit.author.name
                } else {
                    &commit.author.login
                };
                super::list_row(index, format!("{title}, {author}"), false)
                    .child(avatar(&commit.author, 20.))
                    .child(div().flex_1().min_w_0().child(title))
                    .child(meta(format!("{author}, {}", ago(commit.commit.author.date))).pt(px(2.)))
                    .child(
                        meta(commit.sha.chars().take(8).collect::<String>())
                            .font_family(MONO_FONT)
                            .pt(px(2.)),
                    )
                    .on_click(move |_, _, cx| cx.open_url(&url))
            }),
        );
        self.areas.commits.rows(div().flex_1().min_h_0().w_full().child(rows)).into_any_element()
    }
}

impl Render for IssueView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let wide = Self::wide();
        // The page was left or the file folded, maybe with the field scrolled away. Nobody would see
        // what goes into it.
        if self.line_composer.focus_handle(cx).is_focused(window) && !self.shows_line_field() {
            let around = if self.page == Page::Files { &self.diff_walk.area } else { &self.areas.head };
            around.focus(window, cx);
        }
        let head = v_flex().w_full().flex_none().child(self.header(wide, cx)).children(self.merge_bar(cx));
        v_flex()
            .size_full()
            .child(self.areas.head.wrap(head))
            .when_some(self.error.clone(), |this, error| {
                this.child(
                    h_flex().px(px(16.)).py(px(20.)).gap(px(16.)).child(error_line(error).flex_1()).child(
                        Button::new("retry")
                            .h(px(28.))
                            .px(px(12.))
                            .label(t("Nochmal versuchen", "Try again"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.error = None;
                                this.refresh(cx);
                                cx.notify();
                            })),
                    ),
                )
            })
            .map(|this| match (&self.details, self.page) {
                (None, _) if self.error.is_none() => this.child(empty(t("Lädt…", "Loading…")).px(px(16.))),
                (None, _) => this,
                (Some(_), Page::Conversation) => this.child(self.conversation(wide, cx)),
                (Some(_), Page::Files) => this.child(self.files_page(wide, cx)),
                (Some(_), Page::Commits) => this.child(self.commits_page()),
            })
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Send {
    Comment,
    Line,
    Delete,
    React,
    /// A new title, or only without "WIP:".
    Title,
    Approve,
    Reject,
    Merge(&'static str),
    Open(bool),
}

impl Send {
    /// Its error is shown at the field for comments, and is over when somebody goes on there.
    fn at_field(self) -> bool {
        !matches!(self, Self::Line | Self::Merge(_) | Self::Title)
    }
}

/// What is on its way to the server, or why the last one did not get there. One at a time, and the
/// error always knows what it is about.
#[derive(Debug)]
enum Work {
    Idle,
    Running(Send),
    Failed(Send, SharedString),
}

impl Work {
    fn runs(&self) -> bool {
        matches!(self, Work::Running(_))
    }

    fn is(&self, this_one: impl FnOnce(Send) -> bool) -> bool {
        matches!(self, Work::Running(what) if this_one(*what))
    }

    fn error(&self, about: impl FnOnce(Send) -> bool) -> Option<SharedString> {
        match self {
            Work::Failed(what, error) if about(*what) => Some(error.clone()),
            _ => None,
        }
    }

    /// The error has been seen. What is still running stays.
    fn forget(&mut self, about: impl FnOnce(Send) -> bool) {
        if matches!(self, Work::Failed(what, _) if about(*what)) {
            *self = Work::Idle;
        }
    }
}

/// What was written in a tab that is gone, and not sent. It waits here until the tab is opened
/// again, and only as long as the app runs.
#[derive(Default)]
pub struct Drafts(HashMap<DraftKey, Draft>);

/// Account, repository and number.
type DraftKey = (String, String, u64);

#[derive(Default)]
struct Draft {
    text: String,
    images: Vec<PendingImage>,
    /// The comment that `text` belongs to, and what was in the field before it.
    editing: Option<i64>,
    before: Option<(String, Vec<PendingImage>)>,
    line: String,
}

impl Global for Drafts {}

impl Drafts {
    /// The account with this key signs out.
    pub fn forget(account: &str, cx: &mut App) {
        cx.default_global::<Self>().0.retain(|(key, ..), _| key != account);
    }
}

impl IssueView {
    fn draft_key(&self) -> DraftKey {
        (self.client.key.clone(), self.subject.repo.to_lowercase(), self.subject.number)
    }

    /// Whether something is on its way to the server.
    pub fn sends(&self) -> bool {
        self.work.runs()
    }

    pub fn send_error(&self) -> Option<SharedString> {
        self.work.error(|_| true)
    }

    pub fn account(&self) -> &str {
        &self.client.key
    }

    pub fn is_for(&self, client: &Arc<Client>, subject: &Subject) -> bool {
        Arc::ptr_eq(&self.client, client) && self.subject.same(subject)
    }

    /// The tab goes away. What was written in it stays for the next time.
    pub fn keep_draft(&mut self, cx: &mut Context<Self>) {
        let draft = Draft {
            text: self.composer.read(cx).value().to_string(),
            images: self.images.clone(),
            editing: self.editing,
            before: self.draft.clone(),
            line: self.line_composer.read(cx).value().to_string(),
        };
        let key = self.draft_key();
        let Draft { text, images, editing, line, .. } = &draft;
        if !text.is_empty() || !images.is_empty() || editing.is_some() || !line.is_empty() {
            cx.default_global::<Drafts>().0.insert(key, draft);
        }
    }

    /// The tab is opened again. A comment on a line is there as soon as a line is clicked.
    pub fn restore_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.draft_key();
        let Some(draft) = cx.default_global::<Drafts>().0.remove(&key) else { return };
        (self.images, self.editing, self.draft) = (draft.images, draft.editing, draft.before);
        self.composer.update(cx, |input, cx| input.set_value(draft.text, window, cx));
        self.line_composer.update(cx, |input, cx| input.set_value(draft.line, window, cx));
        cx.notify();
    }
}

/// Lock files and generated code hide what matters.
fn is_bulky(file: &File) -> bool {
    file.added + file.removed > 1500 || is_lock_file(&file.path)
}

fn is_lock_file(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.ends_with(".lock")
        || matches!(
            name,
            "package-lock.json" | "pnpm-lock.yaml" | "bun.lockb" | "go.sum" | "npm-shrinkwrap.json"
        )
}

fn file_icon(change: FileChange) -> Svg {
    let (name, color) = match change {
        FileChange::Added => ("file-added", p().green),
        FileChange::Removed => ("file-removed", p().red),
        FileChange::Moved => ("file-moved", p().text_muted),
        FileChange::Changed => ("file-diff", p().text_muted),
    };
    icon(name).text_color(c(color))
}

fn diff_size(added: usize, removed: usize) -> Div {
    h_flex()
        .flex_none()
        .gap(px(6.))
        .font_family(MONO_FONT)
        .text_size(px(12.))
        .child(div().text_color(c(p().green)).child(format!("+{added}")))
        .child(div().text_color(c(p().red)).child(format!("−{removed}")))
}

/// Takes what was sent out of a field and leaves what was typed since. True if nothing is left.
fn take_out(input: &Entity<TextareaState>, sent: &str, window: &mut Window, cx: &mut App) -> bool {
    let now = input.read(cx).value().to_string();
    let rest = now.strip_prefix(sent).filter(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace));
    let left = rest.map_or(now.as_str(), str::trim_start).to_owned();
    let empty = left.is_empty();
    if left != now {
        input.update(cx, |input, cx| {
            let end = left.len();
            input.set_value(left, window, cx);
            input.set_selected_range(end..end, cx);
        });
    }
    empty
}

/// The code a comment was written under. The last line is the one it is about.
fn quoted(comment: &ReviewComment) -> Vec<diff::Line> {
    let mut files = diff::parse(&format!("diff --git a/x b/x\n{}", comment.diff_hunk.trim_end_matches('\n')));
    diff::shorten(&mut files);
    files.pop().and_then(|mut file| file.hunks.pop()).map(|hunk| hunk.lines).unwrap_or_default()
}

/// Where a comment stands in the diff on screen: at the lines it quotes, as `position` counts in the
/// commit that wrote the line. At line 0, which is nowhere, when its code is gone.
fn line_of(files: &[File], comment: &ReviewComment) -> LineRef {
    let at = |new, old| LineRef { path: comment.path.clone(), new, old: if new == 0 { old } else { 0 } };
    let quoted = quoted(comment);
    let Some(last) = quoted.last() else { return at(comment.position, comment.original_position) };
    let number = |line: &diff::Line| line.new.max(line.old);
    // Without its old name a moved file is quoted as if all of it was new.
    let moved = comment.diff_hunk.starts_with("@@ -0,0 ");
    let same = |(a, b): &(&diff::Line, &diff::Line)| {
        a.text == b.text && (a.change == b.change || moved && a.change == Change::Same)
    };
    let hunks = files
        .iter()
        .filter(|file| file.path == comment.path || file.old_path == comment.path)
        .flat_map(|file| &file.hunks);
    let places: Vec<(usize, &diff::Line)> = hunks
        .flat_map(|hunk| (1..=hunk.lines.len()).map(|end| &hunk.lines[..end]))
        .filter_map(|lines| {
            let alike = lines.iter().rev().zip(quoted.iter().rev()).take_while(same).count();
            (alike > 0).then(|| (alike, &lines[lines.len() - 1]))
        })
        .collect();
    // A bracket, or a line that is there twice, may be another one. Then the line before it has to be
    // the same as well, or the number.
    let unique = places.len() == 1 && last.text.contains(char::is_alphanumeric);
    let enough = if unique { 1 } else { quoted.len().min(2) };
    let far = |line: &diff::Line| number(line).abs_diff(number(last));
    places
        .into_iter()
        .max_by_key(|(alike, line)| (*alike, std::cmp::Reverse(far(line))))
        .filter(|(alike, line)| *alike >= enough || far(line) == 0)
        .map_or_else(|| at(0, 0), |(_, line)| at(line.new, line.old))
}

fn line_ref(file: &File, hunk: usize, line: usize) -> LineRef {
    let line = &file.hunks[hunk].lines[line];
    LineRef { path: file.path.clone(), new: line.new, old: if line.new == 0 { line.old } else { 0 } }
}

/// The id of something in the diff. It is not the row: a comment that arrives above, or a push that
/// changes another file, would leave the focus where something else is by then.
fn spot(what: &str, file: &File, at: impl std::fmt::Display) -> SharedString {
    format!("{what} {at} {}", file.path).into()
}

/// What tells the changes of a file apart.
fn first_line(state: &Files, file: usize, hunk: usize) -> String {
    let hunk = &state.files[file].hunks[hunk];
    format!("{} {}", hunk.new_start, hunk.old_start)
}

/// The row of a line, if it is not hidden.
fn row_of(state: &Files, target: &LineRef) -> Option<usize> {
    state.rows.iter().position(|row| match *row {
        DiffRow::Line(file, hunk, line) => {
            let file = &state.files[file];
            file.path == target.path && is_at(target, &file.hunks[hunk].lines[line])
        }
        _ => false,
    })
}

fn is_at(target: &LineRef, line: &diff::Line) -> bool {
    if target.new > 0 { target.new == line.new } else { line.new == 0 && target.old == line.old }
}

fn sights(
    state: &Files,
    review: Review,
    by_hand: &HashMap<String, bool>,
    writing: Option<&LineRef>,
) -> Vec<Vec<Sight>> {
    let sight = |f: usize, h: usize| {
        let file = &state.files[f];
        let open = state
            .threads
            .iter()
            .filter(|_| review.keep_comments)
            .filter(|thread| thread.comments.iter().any(|inline| inline.comment.resolver.is_none()))
            .map(|thread| &thread.line);
        let mut holding =
            open.chain(writing).filter(|target| target.path == file.path || target.path == file.old_path);
        if holding.any(|target| file.hunks[h].lines.iter().any(|line| is_at(target, line))) {
            return Sight::Pinned;
        }
        match by_hand.get(&state.similar.keys[f][h]) {
            Some(true) if review.hide_by_hand => Sight::Done,
            // Brought back.
            Some(false) => Sight::Shown,
            _ if repeats(state, review, (f, h)).is_empty() => Sight::Shown,
            _ => Sight::Same,
        }
    };
    let hunks = |f: usize| (0..state.files[f].hunks.len()).map(|h| sight(f, h)).collect();
    (0..state.files.len()).map(hunks).collect()
}

/// Where all of a hunk was shown before, as far as the settings care.
fn repeats(state: &Files, review: Review, hunk: similar::Spot) -> &[similar::Spot] {
    state.similar.shown(review.hide_same, review.hide_renames, hunk)
}

fn hidden_summary(same: usize, done: usize) -> String {
    let all = same + done;
    let mut text = match all {
        1 => t("1 Änderung ausgeblendet", "1 change hidden").to_owned(),
        _ => format!("{all} {}", t("Änderungen ausgeblendet", "changes hidden")),
    };
    if same > 0 {
        text.push_str(&match (all, same) {
            (1, _) => t(", weil sie sich wiederholt", " because it repeats another").to_owned(),
            _ if same == all => t(", weil sie sich wiederholen", " because they repeat others").to_owned(),
            (_, 1) => t(", davon wiederholt sich 1", ", 1 repeats another").to_owned(),
            _ => format!(", {}{same}{}", t("davon wiederholen sich ", ""), t("", " repeat others")),
        });
    }
    text
}

fn hidden_label(state: &Files, review: Review, file: usize, first: usize, last: usize) -> String {
    let count = last - first + 1;
    if state.sights[file][first] == Sight::Done {
        return hidden_summary(0, count);
    }
    let what = match count {
        1 => t("Gleiche Änderung wie", "Same change as").to_owned(),
        _ => format!("{count} {}", t("gleiche Änderungen wie", "changes, the same as")),
    };
    let mut spots = (first..=last).flat_map(|hunk| repeats(state, review, (file, hunk)));
    let Some(&(f, h)) = spots.next() else { return what };
    let others: Vec<_> = spots.filter(|spot| **spot != (f, h)).collect();
    if !others.is_empty() {
        return match others.iter().all(|spot| spot.0 == f) && f != file {
            true => format!("{what} in {}", state.files[f].path),
            false => format!("{what} {}", t("weiter oben", "further up")),
        };
    }
    let hunk = &state.files[f].hunks[h];
    // The change itself, not the lines around it.
    let line = hunk.lines.iter().find(|line| line.change != Change::Same);
    let number = line.map_or(hunk.new_start, |line| line.new.max(line.old));
    if f == file {
        return format!("{what} {} {number}", t("in Zeile", "on line"));
    }
    format!("{what} in {}, {} {number}", state.files[f].path, t("Zeile", "line"))
}

fn diff_rows(state: &Files, show_hidden: bool, writing: Option<&LineRef>) -> Vec<DiffRow> {
    let mut rows = Vec::new();
    if state.sights.iter().flatten().any(|sight| sight.hidden()) {
        rows.push(DiffRow::Summary);
    }
    for (f, file) in state.files.iter().enumerate() {
        rows.push(DiffRow::File(f));
        if state.collapsed.contains(&f) {
            continue;
        }
        if file.hunks.is_empty() {
            rows.push(DiffRow::Note(f));
        }
        let threads: Vec<usize> = (0..state.threads.len())
            .filter(|thread| {
                let path = &state.threads[*thread].line.path;
                *path == file.path || *path == file.old_path
            })
            .collect();
        for (h, hunk) in file.hunks.iter().enumerate() {
            let sight = state.sights[f][h];
            if sight.hidden() && !show_hidden {
                match rows.last_mut() {
                    Some(DiffRow::Hidden(file, first, last))
                        if *file == f && state.sights[f][*first] == sight =>
                    {
                        *last = h;
                    }
                    _ => rows.push(DiffRow::Hidden(f, h, h)),
                }
                continue;
            }
            rows.push(DiffRow::Hunk(f, h));
            for (l, line) in hunk.lines.iter().enumerate() {
                rows.push(DiffRow::Line(f, h, l));
                rows.extend(
                    threads
                        .iter()
                        .filter(|thread| is_at(&state.threads[**thread].line, line))
                        .map(|thread| DiffRow::Thread(*thread)),
                );
                if writing.is_some_and(|target| target.path == file.path && is_at(target, line)) {
                    rows.push(DiffRow::Compose);
                }
            }
        }
    }
    rows
}

fn code_line(id: impl Into<ElementId>, line: &diff::Line) -> Press {
    let (sign, fill) = match line.change {
        Change::Added => ("+", Some(p().added)),
        Change::Removed => ("−", Some(p().removed)),
        Change::Same => (" ", None),
    };
    let number = |value: u32| {
        div().w(px(44.)).flex_none().text_right().text_color(c(p().text_faint)).child(if value == 0 {
            String::new()
        } else {
            value.to_string()
        })
    };
    Press::new(id, format!("{} {} {}", line.new.max(line.old), sign, line.text))
        .items_start()
        .w_full()
        .font_family(MONO_FONT)
        .text_size(px(12.5))
        .line_height(px(20.))
        .when_some(fill, |this, fill| this.bg(ca(fill)))
        .child(number(line.old))
        .child(number(line.new))
        .child(div().w(px(28.)).flex_none().text_center().text_color(c(p().text_muted)).child(sign))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .pr(px(14.))
                .child(StyledText::new(line.text.clone()).with_highlights(line.styles.iter().cloned())),
        )
}

/// The last lines of the hunk a review comment belongs to, as Forgejo shows it.
fn hunk_tail(hunk: &str) -> Div {
    let lines: Vec<&str> = hunk.lines().filter(|line| !line.starts_with("@@")).collect();
    v_flex()
        .w_full()
        .bg(ca(p().code))
        .py(px(6.))
        .font_family(MONO_FONT)
        .text_size(px(12.))
        .line_height(px(19.))
        .children(lines[lines.len().saturating_sub(4)..].iter().map(|line| {
            let fill = match line.as_bytes().first() {
                Some(b'+') => Some(p().added),
                Some(b'-') => Some(p().removed),
                _ => None,
            };
            div()
                .px(px(14.))
                .when_some(fill, |this, fill| this.bg(ca(fill)))
                .child((*line).replace('\t', "    "))
        }))
}

fn sidebar(details: &Details) -> impl IntoElement + use<> {
    let group =
        |title: &'static str| v_flex().gap(px(8.)).child(meta(title).font_weight(FontWeight::SEMIBOLD));
    let fact = |name: &str, color: u32, text: String, detail: String| {
        h_flex().items_start().gap(px(8.)).child(icon(name).text_color(c(color)).mt(px(2.))).child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(div().text_size(px(13.)).truncate().child(text))
                .when(!detail.is_empty(), |this| this.child(meta(detail))),
        )
    };
    let reviewers = reviewers(details);
    let participants = participants(details);
    let person = |user: &User| {
        h_flex()
            .gap(px(8.))
            .child(avatar(user, 20.))
            .child(div().flex_1().min_w_0().text_size(px(13.)).truncate().child(user.login.clone()))
    };
    Scroller::new("details")
        .flex()
        .flex_col()
        .w(px(204.))
        .flex_none()
        .h_full()
        .px(px(14.))
        .py(px(14.))
        .gap(px(20.))
        .border_l_1()
        .border_color(c(p().border))
        .when(!reviewers.is_empty(), |this| {
            this.child(group("Reviews").children(reviewers.into_iter().enumerate().map(
                |(index, (user, review))| {
                    let (name, color, text) = verdict_look(review);
                    person(&user).child(
                        div()
                            .id(("verdict", index))
                            .role(Role::Image)
                            .aria_label(text)
                            .child(icon(name).text_color(c(color)))
                            .tooltip(move |window, cx| Tooltip::new(text).build(window, cx)),
                    )
                },
            )))
        })
        .when(!details.checks.is_empty(), |this| {
            this.child(group("Checks").children(details.checks.iter().enumerate().map(|(index, check)| {
                let (name, color, text) = match check.status.as_str() {
                    "success" => ("check-circle-fill", p().green, t("Erfolgreich", "Passed")),
                    "failure" | "error" => ("x-circle-fill", p().red, t("Fehlgeschlagen", "Failed")),
                    "warning" => ("dot-fill", p().amber, t("Warnung", "Warning")),
                    "skipped" => ("skip", p().text_faint, t("Übersprungen", "Skipped")),
                    _ => ("dot-fill", p().amber, t("Läuft", "Running")),
                };
                let detail =
                    if check.description.is_empty() { text.to_owned() } else { check.description.clone() };
                let url = check.target_url.clone();
                let label = format!("{}, {text}", check.context);
                let fact = fact(name, color, check.context.clone(), detail);
                if url.is_empty() {
                    return fact.into_any_element();
                }
                Press::new(index, label)
                    .role(Role::Link)
                    .w_full()
                    .rounded(px(4.))
                    .child(fact.w_full())
                    .on_click(move |_, window, cx| {
                        window.dispatch_action(Box::new(super::OpenLink(url.clone().into())), cx);
                    })
                    .into_any_element()
            })))
        })
        .when(!details.issue.labels.is_empty(), |this| {
            this.child(group("Labels").children(details.issue.labels.iter().map(|label| {
                let color =
                    u32::from_str_radix(label.color.trim_start_matches('#'), 16).unwrap_or(p().text_muted);
                h_flex()
                    .gap(px(8.))
                    .child(div().mr(px(8.)).size(px(8.)).flex_none().rounded_full().bg(c(color)))
                    .child(div().text_size(px(13.)).truncate().child(label.name.clone()))
            })))
        })
        .when(!details.issue.assignees.is_empty(), |this| {
            this.child(
                group(t("Zugewiesen", "Assigned")).children(details.issue.assignees.iter().map(person)),
            )
        })
        .when(!participants.is_empty(), |this| {
            let title = match participants.len() {
                1 => t("1 Beteiligter", "1 participant").to_owned(),
                count => format!("{count} {}", t("Beteiligte", "participants")),
            };
            this.child(v_flex().gap(px(8.)).child(meta(title).font_weight(FontWeight::SEMIBOLD)).child(
                h_flex().flex_wrap().gap(px(6.)).children(participants.iter().enumerate().map(
                    |(index, user)| {
                        let login = SharedString::from(user.login.clone());
                        div()
                            .id(("participant", index))
                            .child(avatar(user, 24.))
                            .tooltip(move |window, cx| Tooltip::new(login.clone()).build(window, cx))
                    },
                )),
            ))
        })
}

fn verdict_look(review: Option<&crate::api::Review>) -> (&'static str, u32, &'static str) {
    let Some(review) = review else {
        return ("dot-fill", p().amber, t("Angefragt", "Requested"));
    };
    match review.state.as_str() {
        // Something was pushed since, so the newest changes have no approval.
        "APPROVED" if review.stale => (
            "check-circle",
            p().text_muted,
            t("Hat einen älteren Stand freigegeben", "Approved an older version"),
        ),
        "APPROVED" => ("check-circle-fill", p().green, t("Freigegeben", "Approved")),
        // Still in the way of a merge, so it stays red.
        "REQUEST_CHANGES" if review.stale => (
            "x-circle",
            p().red,
            t("Wollte Änderungen an einem älteren Stand", "Requested changes to an older version"),
        ),
        "REQUEST_CHANGES" => ("x-circle-fill", p().red, t("Will Änderungen", "Requested changes")),
        _ => ("comment", p().text_muted, t("Hat kommentiert", "Commented")),
    }
}

/// Rendered Markdown in which your own name is marked.
fn speech(
    body: &str,
    base: &str,
    repo: &str,
    me: &str,
    cx: &mut Context<IssueView>,
) -> Entity<TextViewState> {
    let source = prepare(body, base, repo);
    let text = cx.new(|cx| TextViewState::markdown(&source, cx));
    if mentions(body, me) {
        let me = me.to_owned();
        let mark = move |text: &mut TextViewState, cx: &mut Context<TextViewState>| {
            let rendered = text.rendered_text();
            let marks = mention_ranges(rendered.as_str(), &me)
                .into_iter()
                .map(|range| RangeHighlight::new(range, ca(p().selection)));
            let _ = text.set_range_highlights(marks, cx);
            !rendered.is_empty()
        };
        // Long texts are read in the background, so their marks come when they are done.
        if !text.update(cx, |text, cx| mark(text, cx)) {
            let mut done = false;
            cx.observe(&text, move |_, text, cx| {
                if !done {
                    done = text.update(cx, |text, cx| mark(text, cx));
                }
            })
            .detach();
        }
    }
    text
}

/// Text entities are kept while their text is unchanged, so a refresh neither flickers nor
/// drops a selection.
fn build_rows(
    details: &Details,
    client: &Client,
    repo: &str,
    me: &str,
    mut old: Vec<Row>,
    cx: &mut Context<IssueView>,
) -> Vec<Row> {
    let mut old_inline: HashMap<i64, (String, Entity<TextViewState>)> = old
        .iter_mut()
        .flat_map(|row| std::mem::take(&mut row.inline))
        .map(|inline| (inline.comment.id, (inline.comment.body, inline.text)))
        .collect();
    let mut text = |id: i64, body: &str, cx: &mut Context<IssueView>| {
        if body.trim().is_empty() {
            return None;
        }
        if let Some(row) = old.iter_mut().find(|row| row.id == id && row.source == body)
            && let Some(text) = row.text.take()
        {
            return Some(text);
        }
        Some(speech(body, &client.base, repo, me, cx))
    };
    let issue = &details.issue;
    let description = if issue.body.trim().is_empty() {
        t("*Keine Beschreibung*", "*No description*")
    } else {
        &issue.body
    };
    let mut rows = vec![Row {
        id: 0,
        kind: RowKind::Speech,
        user: issue.user.clone(),
        action: t("hat das geöffnet", "opened this").into(),
        links: Vec::new(),
        time: issue.created_at,
        text: text(0, description, cx),
        source: description.to_owned(),
        mention: mentions(description, me),
        inline: Vec::new(),
    }];
    for event in &details.events {
        let Some((kind, action)) = describe(event, details) else { continue };
        let shows_text = matches!(event.kind.as_str(), "comment" | "review");
        let inline: Vec<Inline> = if event.kind == "review" {
            details
                .review_comments
                .iter()
                .filter(|comment| comment.pull_request_review_id == event.review_id)
                .map(|comment| Inline {
                    comment: comment.clone(),
                    mention: mentions(&comment.body, me),
                    text: match old_inline.remove(&comment.id).filter(|(body, _)| *body == comment.body) {
                        Some((_, text)) => text,
                        None => speech(&comment.body, &client.base, repo, me, cx),
                    },
                })
                .collect()
        } else {
            Vec::new()
        };
        rows.push(Row {
            id: event.id,
            kind,
            user: event.user.clone(),
            action,
            links: links(event, details, &client.base, repo),
            time: event.created_at,
            text: if shows_text { text(event.id, &event.body, cx) } else { None },
            source: event.body.clone(),
            mention: shows_text && mentions(&event.body, me),
            inline,
        });
    }
    rows
}

/// How a line in the history looks here.
fn describe(event: &Event, details: &Details) -> Option<(RowKind, String)> {
    let note = story::describe(event, details)?;
    let color = match note.tone {
        Tone::Quiet => p().text_muted,
        Tone::Good => p().green,
        Tone::Bad => p().red,
        Tone::Warn => p().amber,
        Tone::Merged => p().merged,
    };
    let speech = note.icon == story::SPEECH;
    Some((if speech { RowKind::Speech } else { RowKind::Note { icon: note.icon, color } }, note.text))
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::{differing, p, reviewers, verdict_look};
    use crate::api::Details;

    /// Answers like a Forgejo with one issue, until it is told to be gone.
    fn server(comments: Arc<Mutex<Option<Vec<i64>>>>) -> String {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let (mut stream, comments) = (stream.unwrap(), comments.clone());
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut request = String::new();
                    while !request.ends_with("\r\n\r\n") {
                        if reader.read_line(&mut request).unwrap_or(0) == 0 {
                            return;
                        }
                    }
                    let ids = comments.lock().unwrap().clone();
                    let path = request.split(' ').nth(1).unwrap();
                    let (status, body) = match ids {
                        None => (502, serde_json::json!({})),
                        Some(_) if path.contains("/reactions") => (200, serde_json::json!([])),
                        Some(ids) if path.contains("/timeline") => {
                            let first = path.contains("page=1&");
                            (200, ids.iter().filter(|_| first).map(|id| event(*id)).collect())
                        }
                        Some(ids) if path.contains("/issues/7") => (200, issue(ids.len())),
                        Some(_) => (200, serde_json::json!({ "full_name": "o/r" })),
                    };
                    let body = body.to_string();
                    let _ = write!(
                        stream,
                        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                });
            }
        });
        base
    }

    fn event(id: i64) -> serde_json::Value {
        // Forgejo writes null where something is empty.
        serde_json::json!({
            "id": id, "type": "comment", "user": { "login": "ada" }, "body": format!("Text {id}"),
            "created_at": "2026-12-28T00:00:00Z", "assets": null, "review_id": null, "label": null,
            "old_title": null, "assignee": null, "ref_issue": null,
        })
    }

    fn issue(comments: usize) -> serde_json::Value {
        serde_json::json!({
            "number": 7, "title": "Title", "body": "Body", "user": { "login": "me" }, "state": "open",
            "comments": comments, "created_at": "2026-12-28T00:00:00Z", "labels": null,
            "updated_at": "2026-12-28T00:00:00Z",
        })
    }

    #[test]
    fn the_history_leads_to_what_it_names() {
        use super::links;
        let base = "https://git.test/sub";
        let details: Details = serde_json::from_value(serde_json::json!({
            "issue": issue(0), "pull": { "merge_commit_sha": "abcdef0123" }, "events": [], "reviews": [],
            "review_comments": [], "checks": [], "repo": { "full_name": "o/r" },
        }))
        .unwrap();
        let of = |kind: &str, more: serde_json::Value| {
            let mut json = event(1);
            json["type"] = kind.into();
            json.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            let links = links(&serde_json::from_value(json).unwrap(), &details, base, "o/r");
            links.into_iter().map(|link| (link.label, link.url)).collect::<Vec<_>>()
        };
        let one = |label: &str, path: &str| vec![(label.to_owned(), format!("{base}/{path}"))];
        let push = |force: bool, count: usize| {
            let shas: Vec<String> = (0..count).map(|n| format!("{n:040x}").chars().rev().collect()).collect();
            serde_json::json!({ "body": serde_json::json!({
                "is_force_push": force, "commit_ids": shas }).to_string() })
        };
        let (a, b) = (format!("0{}", "0".repeat(39)), format!("1{}", "0".repeat(39)));
        assert_eq!(of("pull_push", push(false, 1)), one("00000000", &format!("o/r/commit/{a}")));
        assert_eq!(of("pull_push", push(false, 8)).len(), 8);
        let many = of("pull_push", push(false, 30));
        assert_eq!((many.len(), &many[8..]), (9, &one("+22", "o/r/pulls/7/commits")[..]));
        assert_eq!(
            of("pull_push", push(true, 2)),
            one("00000000 → 10000000", &format!("o/r/compare/{a}..{b}"))
        );
        for broken in ["", "{}", r#"{"commit_ids":null}"#, r#"{"is_force_push":true,"commit_ids":[]}"#] {
            assert!(of("pull_push", serde_json::json!({ "body": broken })).is_empty());
        }
        assert_eq!(of("merge_pull", serde_json::json!({})), one("abcdef01", "o/r/commit/abcdef0123"));

        // Another repository, on a server in a folder.
        let body = "<a href=\"/sub/x/y/commit/ab12\">Fix &#39;a&#39; &amp;lt; &lt;b&gt;</a>";
        let found = of("commit_ref", serde_json::json!({ "body": body }));
        assert_eq!(found, one("Fix 'a' &lt; <b>", "x/y/commit/ab12"));
        for broken in ["", "Text", "<a href=\"/x/y/src/ab12\">T</a>", "<a href=\"javascript:x\">T</a>"] {
            assert!(of("commit_ref", serde_json::json!({ "body": broken })).is_empty());
        }

        let mut target = issue(0);
        target["repository"] = serde_json::json!({ "full_name": "x/y" });
        let named = serde_json::json!({ "ref_issue": target });
        assert_eq!(of("issue_ref", named), one("x/y#7 Title", "x/y/issues/7"));
        target["pull_request"] = serde_json::json!({ "merged": false });
        let named = serde_json::json!({ "ref_issue": target, "ref_comment": { "id": 5 } });
        assert_eq!(of("comment_ref", named), one("x/y#7 Title", "x/y/pulls/7#issuecomment-5"));
        // Something this account may not see.
        assert!(of("pull_ref", serde_json::json!({ "ref_issue": null, "ref_comment": null })).is_empty());
    }

    #[gpui_kit::test]
    fn a_kept_conversation_is_there_at_once(cx: &mut gpui_kit::TestAppContext) {
        use super::{IssueView, Jump};
        use crate::api::{Client, Kind, Subject, Tokens};
        use gpui_kit::*;

        cx.update(gpui_kit::init);
        cx.executor().allow_parking();
        let comments = Arc::new(Mutex::new(Some((1..=40).collect::<Vec<i64>>())));
        let base = server(comments.clone());
        let tokens = Tokens { access: "x".into(), refresh: String::new(), expires: None };
        let client = Arc::new(Client::new(base.clone(), base, tokens));
        let subject = Subject { repo: "o/r".into(), number: 7, kind: Kind::Issue, ..Default::default() };
        let open = |me: &str, jump: Jump, cx: &mut TestAppContext| {
            let (client, subject, me) = (client.clone(), subject.clone(), me.to_owned());
            // How many rows there are before anything was asked of the server.
            let at_once = std::rc::Rc::new(std::cell::Cell::new(0));
            let count = at_once.clone();
            let (view, window) = cx.add_window_view(move |window, cx| {
                let view = IssueView::new(client, subject, me, jump, window, cx);
                count.set(view.rows.len());
                view
            });
            window.run_until_parked();
            (view, window.window_handle(), at_once.get())
        };
        let rows = |view: &Entity<IssueView>, cx: &mut TestAppContext| {
            view.read_with(cx, |view, _| view.rows.iter().map(|row| row.id).collect::<Vec<_>>())
        };

        let (view, _, at_once) = open("me", Jump::Default, cx);
        assert_eq!((at_once, rows(&view, cx).len()), (0, 41), "the first time has to wait");

        // Two new ones: the old ones are there at once, the new ones follow at the bottom.
        *comments.lock().unwrap() = Some((1..=42).collect());
        let (view, _, at_once) = open("me", Jump::Default, cx);
        assert_eq!(at_once, 41);
        assert_eq!(rows(&view, cx), (0..=42).collect::<Vec<_>>());

        // A notification about a comment that was not there the last time.
        *comments.lock().unwrap() = Some((1..=43).collect());
        let (view, _, at_once) = open("me", Jump::Comment(43), cx);
        assert_eq!(at_once, 43);
        view.read_with(cx, |view, _| assert_eq!((view.highlight, view.jump), (Some(43), None)));
        *comments.lock().unwrap() = Some((1..=44).collect());
        let (view, _, _) = open("me", Jump::News, cx);
        view.read_with(cx, |view, _| assert_eq!((view.highlight, view.jump), (Some(44), None)));

        // Scrolling up before the server has answered is not undone by the answer.
        for jump in [Jump::Default, Jump::News, Jump::Comment(44)] {
            let (client, subject) = (client.clone(), subject.clone());
            let (view, window) = cx.add_window_view(move |window, cx| {
                let view = IssueView::new(client, subject, "me".into(), jump, window, cx);
                view.list.scroll_to(ListOffset { item_ix: 5, offset_in_item: px(0.) });
                view
            });
            window.run_until_parked();
            view.read_with(window, |view, _| {
                assert!(!view.from_disk);
                assert_eq!(view.list.logical_scroll_top().item_ix, 5, "{jump:?}");
            });
        }

        // Somebody else on this computer starts with nothing.
        assert_eq!(open("mika", Jump::Default, cx).2, 0);

        // Without a server the conversation is there, says so, and recovers by itself.
        *comments.lock().unwrap() = None;
        let (view, _, at_once) = open("me", Jump::Default, cx);
        assert_eq!(at_once, 45);
        view.read_with(cx, |view, _| assert!(view.error.is_some() && view.from_disk));
        // One was deleted meanwhile.
        *comments.lock().unwrap() = Some((2..=44).collect());
        view.update(cx, |view, cx| view.watch(false, cx));
        cx.run_until_parked();
        view.read_with(cx, |view, _| assert!(view.error.is_none() && !view.from_disk));
        assert_eq!(rows(&view, cx), std::iter::once(0).chain(2..=44).collect::<Vec<_>>());

        // Signing out leaves nothing, not even from a write that was already on its way.
        let (place, details) =
            view.read_with(cx, |view, _| (view.place.clone(), view.details.clone().unwrap()));
        assert!(place.load().is_some_and(|kept| kept == details));
        crate::history::forget(&client.key);
        place.save(&details);
        assert!(place.load().is_none());
    }

    /// The mouse was there first: the click finds everything, and nothing is asked for twice.
    #[gpui_kit::test]
    fn what_was_got_ready_is_there_on_the_click(cx: &mut gpui_kit::TestAppContext) {
        use super::{IssueView, Jump};
        use crate::api::{Client, Kind, Subject, Tokens};

        cx.update(gpui_kit::init);
        cx.executor().allow_parking();
        let comments = Arc::new(Mutex::new(Some((1..=40).collect::<Vec<i64>>())));
        let base = server(comments.clone());
        let tokens = Tokens { access: "x".into(), refresh: String::new(), expires: None };
        let client = Arc::new(Client::new(base.clone(), base, tokens));
        let subject = Subject { repo: "o/ready".into(), number: 7, kind: Kind::Issue, ..Default::default() };
        let (view, window) = cx
            .add_window_view(move |window, cx| IssueView::prepare(client, subject, "me".into(), window, cx));
        window.run_until_parked();
        for _ in 0..10 {
            window.executor().advance_clock(std::time::Duration::from_millis(10));
            window.run_until_parked();
        }
        view.read_with(window, |view, _| {
            assert!(view.asleep && view.rows.is_empty() && view.details.is_none());
            assert_eq!(view.ahead.len(), 41, "every text is read already");
            assert!(view.place.load().is_some(), "it is kept without ever being opened");
        });

        // One more arrives between the mouse and the click, and the click is about that one.
        *comments.lock().unwrap() = Some((1..=41).collect());
        let texts = view.read_with(window, |view, _| {
            view.ahead.iter().map(|row| row.text.as_ref().unwrap().entity_id()).collect::<Vec<_>>()
        });
        view.update(window, |view, cx| {
            view.wake(Jump::Comment(41), cx);
            assert_eq!(view.rows.len(), 41, "at once");
            let shown: Vec<_> = view.rows.iter().map(|row| row.text.as_ref().unwrap().entity_id()).collect();
            assert!(shown == texts, "nothing is read a second time");
        });
        window.run_until_parked();
        view.read_with(window, |view, _| {
            assert_eq!((view.rows.len(), view.highlight, view.jump), (42, Some(41), None));
            assert_eq!(view.list.item_count(), 42);
        });
    }

    #[gpui_kit::test]
    fn hidden_changes_stay_hidden_until_somebody_speaks_up(cx: &mut gpui_kit::TestAppContext) {
        use super::{DiffRow, Files, IssueView, Jump, Sight, is_bulky};
        use crate::api::{Client, Kind, LineRef, ReviewComment, Subject, Tokens};
        use gpui_kit::*;

        cx.update(gpui_kit::init);
        cx.executor().allow_parking();
        let base = server(Arc::new(Mutex::new(Some(vec![1]))));
        let tokens = Tokens { access: "x".into(), refresh: String::new(), expires: None };
        let client = Arc::new(Client::new(base.clone(), base, tokens));
        let subject = Subject { repo: "o/hide".into(), number: 7, kind: Kind::Issue, ..Default::default() };
        let hunk = |at: u32, old: &str, new: &str| format!("@@ -{at} +{at} @@\n-{old}\n+{new}\n");
        let file = |name: &str, hunks: &[String]| {
            format!("diff --git a/{name} b/{name}\n--- a/{name}\n+++ b/{name}\n{}", hunks.concat())
        };
        let (old, new) = ("let x = load();", "let x = load()?;");
        let read = |text: String| {
            let files = crate::diff::parse(&text);
            Files {
                head: String::new(),
                similar: crate::similar::find(&files, is_bulky),
                files,
                collapsed: Default::default(),
                threads: Vec::new(),
                rows: Vec::new(),
                sights: Vec::new(),
            }
        };
        let first = |last: &str| {
            let a = file("a", &[hunk(1, old, new), hunk(9, old, new), hunk(20, old, new)]);
            a + &file("b", &[hunk(5, "one = 1", last)])
        };
        let open = |text: String, cx: &mut TestAppContext| {
            let (client, subject) = (client.clone(), subject.clone());
            let (view, window) = cx.add_window_view(move |window, cx| {
                IssueView::new(client, subject, "me".into(), Jump::Default, window, cx)
            });
            window.run_until_parked();
            view.update(window, |view, cx| {
                view.files = Some(Ok(read(text)));
                view.rebuild_diff(cx);
            });
            view
        };
        let state = |view: &Entity<IssueView>, cx: &mut TestAppContext| {
            view.read_with(cx, |view, _| {
                let state = view.files.as_ref().unwrap().as_ref().ok().unwrap();
                assert_eq!(view.diff_list.item_count(), state.rows.len());
                let rows = state.rows.iter().filter(|row| !matches!(row, DiffRow::Line(..)));
                (state.sights.clone(), rows.copied().collect::<Vec<_>>())
            })
        };
        use DiffRow::{File, Hidden, Hunk, Summary};
        use Sight::{Done, Pinned, Same, Shown};

        let view = open(first("one = 2"), cx);
        let (sights, rows) = state(&view, cx);
        assert_eq!(sights, [vec![Shown, Same, Same], vec![Shown]]);
        assert_eq!(rows, [Summary, File(0), Hunk(0, 0), Hidden(0, 1, 2), File(1), Hunk(1, 0)]);

        // Bring the repeated ones back, and hide the other file.
        view.update(cx, |view, cx| view.hide(0, 1..=2, "", false, cx));
        view.update(cx, |view, cx| view.hide(1, 0..=0, "", true, cx));
        let (sights, rows) = state(&view, cx);
        assert_eq!(sights, [vec![Shown; 3], vec![Done]]);
        assert_eq!(rows, [Summary, File(0), Hunk(0, 0), Hunk(0, 1), Hunk(0, 2), File(1), Hidden(1, 0, 0)]);
        view.update(cx, |view, cx| {
            view.show_hidden = true;
            view.rebuild_diff(cx);
        });
        assert_eq!(state(&view, cx).1.last(), Some(&Hunk(1, 0)));

        // A new tab still knows, but not when something else was pushed there.
        let view = open(first("one = 2"), cx);
        assert_eq!(state(&view, cx).0, [vec![Shown; 3], vec![Done]]);
        let view = open(first("one = 3"), cx);
        assert_eq!(state(&view, cx).0, [vec![Shown; 3], vec![Shown]]);

        // An open comment brings the change back, a resolved one does not.
        let view = open(first("one = 2"), cx);
        let mut speak = |resolver: Option<crate::api::User>| {
            view.update(cx, |view, cx| {
                let comment: ReviewComment = serde_json::from_value(serde_json::json!({
                    "id": 9, "path": "b", "position": 5, "body": "Why?", "user": { "login": "ada" },
                    "created_at": "2026-12-28T00:00:00Z",
                }))
                .unwrap();
                view.details.as_mut().unwrap().review_comments = vec![ReviewComment { resolver, ..comment }];
                view.rebuild_diff(cx);
            });
            state(&view, cx).0[1][0]
        };
        assert_eq!(speak(Some(Default::default())), Done);
        assert_eq!(speak(None), Pinned);
        assert_eq!(speak(Some(Default::default())), Done);
        // So does a comment that is being written.
        view.update(cx, |view, cx| {
            view.line = Some(LineRef { path: "b".into(), new: 5, old: 0 });
            view.rebuild_diff(cx);
        });
        assert_eq!(state(&view, cx).0[1][0], Pinned);

        // Each setting on its own, and back again.
        view.update(cx, |view, _| {
            view.line = None;
            view.details.as_mut().unwrap().review_comments[0].resolver = None;
            view.hidden.retain(|_, hidden| *hidden);
        });
        let mut with = |change: fn(&mut crate::store::Review)| {
            let mut review = Default::default();
            change(&mut review);
            cx.update(|cx| cx.set_global(review));
            view.update(cx, |view, cx| view.review_changed(cx));
            state(&view, cx).0
        };
        assert_eq!(with(|_| {}), [vec![Shown, Same, Same], vec![Pinned]]);
        assert_eq!(with(|review| review.keep_comments = false), [vec![Shown, Same, Same], vec![Done]]);
        assert_eq!(with(|review| review.hide_same = false), [vec![Shown; 3], vec![Pinned]]);
        let by_hand = with(|review| {
            review.keep_comments = false;
            review.hide_by_hand = false;
        });
        assert_eq!(by_hand, [vec![Shown, Same, Same], vec![Shown]]);
        assert_eq!(with(|_| {}), [vec![Shown, Same, Same], vec![Pinned]]);

        // Folding only touches lock files, both ways.
        let mut text = first("one = 2");
        text += &file("x.lock", &[hunk(1, "a = 1", "a = 2")]);
        let view = open(text, cx);
        let mut folded = |fold_bulky| {
            cx.update(|cx| cx.set_global(crate::store::Review { fold_bulky, ..Default::default() }));
            view.update(cx, |view, cx| {
                view.review_changed(cx);
                let mut folded: Vec<_> =
                    view.files.as_ref().unwrap().as_ref().ok().unwrap().collapsed.iter().copied().collect();
                folded.sort();
                folded
            })
        };
        assert_eq!((folded(false), folded(true), folded(false)), (vec![], vec![2], vec![]));
    }

    #[gpui_kit::test]
    fn a_line_gets_a_comment_without_the_mouse(cx: &mut gpui_kit::TestAppContext) {
        use super::{DiffRow, Files, IssueView, Jump, Page, is_bulky};
        use crate::api::{Client, Kind, Subject, Tokens};
        use crate::ui::press::tests::press;
        use gpui_kit::*;

        cx.executor().allow_parking();
        let base = server(Arc::new(Mutex::new(Some(vec![1]))));
        let tokens = Tokens { access: "x".into(), refresh: String::new(), expires: None };
        let client = Arc::new(Client::new(base.clone(), base, tokens));
        let subject = Subject { repo: "o/lines".into(), number: 7, kind: Kind::Issue, ..Default::default() };
        let (view, window) = crate::ui::press::tests::open(cx, move |window, cx| {
            IssueView::new(client, subject, "me".into(), Jump::Default, window, cx)
        });
        window.run_until_parked();
        let long: String = (1..=100).map(|line| format!("+line {line}\n")).collect();
        let text = format!(
            "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -0,0 +1,100 @@\n{long}@@ -200 +300 @@\n-old\n+new\n"
        );
        view.update(window, |view, cx| {
            let files = crate::diff::parse(&text);
            view.page = Page::Files;
            view.files = Some(Ok(Files {
                head: String::new(),
                similar: crate::similar::find(&files, is_bulky),
                files,
                collapsed: Default::default(),
                threads: Vec::new(),
                rows: Vec::new(),
                sights: Vec::new(),
            }));
            view.rebuild_diff(cx);
            cx.notify();
        });
        window.run_until_parked();
        assert!(view.read_with(window, |view, _| view.details.is_some()));
        window.update(|window, cx| {
            let area = view.read(cx).diff_walk.area.clone();
            area.enter(window, cx);
        });
        window.run_until_parked();

        // The file, the button that hides it, the one of the change, and the first line. From there
        // the arrow keys go on.
        press(window, "tab tab tab");
        press(window, &["down"; 60].join(" "));
        let row =
            |view: &IssueView, index: usize| view.files.as_ref().unwrap().as_ref().ok().unwrap().rows[index];
        view.read_with(window, |view, _| {
            assert_eq!(row(view, view.cursor.unwrap()), DiffRow::Line(0, 0, 60));
        });
        press(window, "enter");
        view.read_with(window, |view, _| assert_eq!(view.line.as_ref().map(|line| line.new), Some(61)));
        window.update(|window, cx| {
            assert!(view.read(cx).line_composer.focus_handle(cx).is_focused(window));
        });
        // Back on the line after giving up, and from there on to the next change.
        window.update(|window, cx| view.update(cx, |view, cx| view.write_on_line(None, window, cx)));
        window.run_until_parked();
        // A comment arrives above it meanwhile. There is room for it below.
        press(window, &["down"; 9].join(" "));
        press(window, &["up"; 9].join(" "));
        view.update(window, |view, cx| {
            let comment = serde_json::json!({
                "id": 9, "path": "a", "position": 55, "body": "B", "user": { "login": "ada" },
                "created_at": "2026-12-28T00:00:00Z", "updated_at": "2026-12-28T00:00:00Z",
            });
            let details = view.details.as_mut().unwrap();
            details.review_comments.push(serde_json::from_value(comment).unwrap());
            let before = view.cursor.unwrap();
            view.rebuild_diff(cx);
            assert_eq!(view.cursor, Some(before + 1));
            cx.notify();
        });
        window.run_until_parked();
        press(window, "up enter");
        view.read_with(window, |view, _| assert_eq!(view.line.as_ref().map(|line| line.new), Some(60)));
        window.update(|window, cx| view.update(cx, |view, cx| view.write_on_line(None, window, cx)));
        window.run_until_parked();
        window.update(|window, cx| {
            let area = &view.read(cx).diff_walk.area;
            assert!(area.has_focus(window, cx) && !area.is_focused(window), "on the line, not around all");
        });
        // A push adds a file in front. The focus and the line that Enter writes on stay the same.
        let place = view.read_with(window, |view, _| view.cursor_line.clone());
        view.update(window, |view, cx| {
            let Some(Ok(state)) = &mut view.files else { panic!() };
            let first = "diff --git a/0 b/0\n--- a/0\n+++ b/0\n@@ -1 +1,2 @@\n-x\n+y\n+z\n";
            state.files = crate::diff::parse(&format!("{first}{text}"));
            state.similar = crate::similar::find(&state.files, is_bulky);
            state.rows.clear();
            view.rebuild_diff(cx);
            view.diff_list.scroll_to_reveal_item(view.cursor.unwrap());
            cx.notify();
        });
        window.run_until_parked();
        press(window, "enter");
        view.read_with(window, |view, _| assert_eq!(view.line, place));
        // Whoever has gone on while it was sent stays there.
        window.run_until_parked();
        let on_field = |view: &Entity<IssueView>, window: &mut VisualTestContext| {
            window.update(|window, cx| view.read(cx).line_composer.focus_handle(cx).is_focused(window))
        };
        assert!(on_field(&view, window));
        press(window, "shift-tab shift-tab");
        let gone_on = window.update(|window, cx| window.focused(cx));
        window.update(|window, cx| view.update(cx, |view, cx| view.write_on_line(None, window, cx)));
        window.run_until_parked();
        assert!(window.update(|window, cx| window.focused(cx)) == gone_on);
        press(window, "tab tab tab enter");
        view.read_with(window, |view, _| {
            assert_eq!(view.line.as_ref().map(|line| (line.new, line.old)), Some((0, 200)));
        });
        // The mouse turns to another page. Nothing may be typed into what is not there.
        assert!(on_field(&view, window));
        view.update(window, |view, cx| view.turn_to(Page::Conversation, cx));
        window.run_until_parked();
        assert!(!on_field(&view, window));
        assert!(window.update(|window, cx| view.read(cx).areas.head.has_focus(window, cx)));
    }

    #[gpui_kit::test]
    fn a_title_is_changed_without_the_mouse(cx: &mut gpui_kit::TestAppContext) {
        use super::{IssueView, Jump};
        use crate::api::{Client, Kind, State, Subject, Tokens};
        use crate::ui::press::tests::press;
        use gpui_kit::*;

        cx.executor().allow_parking();
        cx.update(super::bind_keys);
        let title = Arc::new(Mutex::new("WIP: Old".to_owned()));
        let down = Arc::new(Mutex::new(true));
        let base = {
            let (title, down) = (title.clone(), down.clone());
            crate::fake::serve(move |request, sent| {
                let path = request.split(' ').nth(1).unwrap().split('?').next().unwrap();
                let mut title = title.lock().unwrap();
                if request.starts_with("PATCH") {
                    if *down.lock().unwrap() {
                        return String::new();
                    }
                    let sent: serde_json::Value = serde_json::from_slice(sent).unwrap();
                    *title = sent["title"].as_str().unwrap().to_owned();
                }
                let time = "2026-12-28T00:00:00Z";
                let answer = match path {
                    _ if path.ends_with("/issues/7") => serde_json::json!({
                        "number": 7, "title": *title, "body": "B", "user": { "login": "me" }, "state": "open",
                        "comments": 0, "created_at": time, "updated_at": time,
                        "pull_request": { "merged": false, "draft": title.starts_with("WIP:") },
                    }),
                    _ if path.ends_with("/pulls/7") => serde_json::json!({ "head": {}, "base": {} }),
                    _ if path.ends_with("/r") => serde_json::json!({ "full_name": "o/r" }),
                    _ => serde_json::json!([]),
                };
                answer.to_string()
            })
        };
        let tokens = Tokens { access: "x".into(), refresh: String::new(), expires: None };
        let client = Arc::new(Client::new(base.clone(), base, tokens));
        let subject = Subject { repo: "o/r".into(), number: 7, kind: Kind::Pull, ..Default::default() };
        let (view, window) = crate::ui::press::tests::open(cx, move |window, cx| {
            IssueView::new(client, subject, "me".into(), Jump::Default, window, cx)
        });
        window.run_until_parked();
        // In the field, or on the one control that is there without it.
        let in_field = |window: &mut VisualTestContext| {
            window.update(|window, cx| {
                let view = view.read(cx);
                assert!(view.areas.title.has_focus(window, cx) && !view.areas.title.is_focused(window));
                let field = view.renaming.as_ref().map(|(input, _)| input.focus_handle(cx));
                field.is_some_and(|field| field.is_focused(window))
            })
        };

        window.update(|window, cx| view.read(cx).areas.title.clone().enter(window, cx));
        window.run_until_parked();
        for give_up in ["escape", "tab escape", "tab tab enter", "enter"] {
            press(window, "enter");
            assert!(in_field(window));
            press(window, give_up);
            assert!(!in_field(window), "{give_up}");
            assert!(view.read_with(window, |view, _| view.renaming.is_none()), "{give_up}");
        }

        press(window, "enter");
        window.simulate_input(" and new");
        press(window, "enter");
        assert!(in_field(window), "the server failed");
        assert!(
            view.read_with(window, |view, _| view.work.error(|what| what == super::Send::Title).is_some())
        );
        *down.lock().unwrap() = false;
        press(window, "tab enter");
        assert!(!in_field(window));
        assert_eq!(*title.lock().unwrap(), "WIP: Old and new");

        let wip = |window: &mut VisualTestContext| {
            window.update(|window, cx| view.read(cx).areas.wip.clone().enter(window, cx));
            window.run_until_parked();
            press(window, "enter");
        };
        *down.lock().unwrap() = true;
        wip(window);
        window.update(|window, cx| {
            let wip = &view.read(cx).areas.wip;
            assert!(wip.has_focus(window, cx) && !wip.is_focused(window), "the server failed");
        });
        *down.lock().unwrap() = false;
        wip(window);
        assert!(!in_field(window));
        assert_eq!(*title.lock().unwrap(), "Old and new");
        assert_eq!(view.read_with(window, |view, _| view.subject.state), State::Open);
    }

    #[gpui_kit::test]
    fn click_pending_thumbnail(cx: &mut gpui_kit::TestAppContext) {
        use super::PendingImage;
        use gpui_kit::*;
        struct Thumbnail {
            image: PendingImage,
            opened: bool,
        }
        impl Render for Thumbnail {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let source: ImageSource = match &self.image {
                    PendingImage::File(path) => path.clone().into(),
                    PendingImage::Clipboard { image, .. } => image.clone().into(),
                };
                div()
                    .id("thumb")
                    .size(px(80.))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.opened = this.image.preview(window, cx).is_some();
                    }))
                    .child(img(source).size_full())
            }
        }
        cx.update(gpui_kit::init);
        for image in [
            PendingImage::Clipboard {
                name: "paste.png".into(),
                image: Arc::new(Image::from_bytes(
                    ImageFormat::Png,
                    include_bytes!("../../assets/app.png").to_vec(),
                )),
            },
            PendingImage::File(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/app.png")),
        ] {
            let (thumb, window) = cx.add_window_view(move |_, _| Thumbnail { image, opened: false });
            window.run_until_parked();
            window.update(|window, cx| {
                let _ = window.draw(cx);
            });
            window.run_until_parked();
            window.simulate_click(point(px(30.), px(30.)), Modifiers::default());
            assert!(thumb.read_with(window, |thumb, _| thumb.opened));
        }
    }

    /// Every small old and new list: replacing the reported range must give the new one.
    #[test]
    fn a_review_that_was_asked_for_again_is_open() {
        let user = |login: &str| serde_json::json!({ "login": login });
        let review = |id: i64, login: &str, state: &str| {
            serde_json::from_value(serde_json::json!({ "id": id, "user": user(login), "state": state }))
                .unwrap()
        };
        let time = "2026-12-28T00:00:00Z";
        let details = Details {
            issue: serde_json::from_value(serde_json::json!({
                "number": 1, "user": user("me"), "created_at": time, "updated_at": time,
            }))
            .unwrap(),
            // As Forgejo sends it: mika has approved and is listed all the same.
            pull: serde_json::from_value(serde_json::json!({
                "requested_reviewers": [user("mika"), user("ada"), user("new")],
            }))
            .unwrap(),
            repo: Default::default(),
            events: Vec::new(),
            reviews: vec![
                review(1, "ada", "REQUEST_CHANGES"),
                review(2, "mika", "APPROVED"),
                review(3, "mika", "COMMENT"),
                review(6, "ada", "REQUEST_REVIEW"),
            ],
            review_comments: Vec::new(),
            checks: Vec::new(),
        };
        let states: Vec<(String, Option<&str>)> = reviewers(&details)
            .into_iter()
            .map(|(user, review)| (user.login, review.map(|review| review.state.as_str())))
            .collect();
        let expected = [("ada", None), ("mika", Some("APPROVED")), ("new", None)];
        assert_eq!(states, expected.map(|(login, state)| (login.to_owned(), state)));
    }

    #[test]
    fn an_outdated_verdict_does_not_look_like_a_new_one() {
        for (state, new, old) in [
            ("APPROVED", ("check-circle-fill", p().green), ("check-circle", p().text_muted)),
            ("REQUEST_CHANGES", ("x-circle-fill", p().red), ("x-circle", p().red)),
        ] {
            let look = |stale: bool| {
                let review = serde_json::json!({ "id": 1, "state": state, "stale": stale });
                verdict_look(Some(&serde_json::from_value(review).unwrap()))
            };
            assert_eq!((look(false).0, look(false).1), new);
            assert_eq!((look(true).0, look(true).1), old);
            assert_ne!(look(false).2, look(true).2);
        }
    }

    #[test]
    fn the_differing_range_turns_old_into_new() {
        let mut lists: Vec<Vec<u8>> = vec![Vec::new()];
        for index in 0.. {
            if lists[index].len() == 6 {
                break;
            }
            for item in 0..3 {
                let mut next = lists[index].clone();
                next.push(item);
                lists.push(next);
            }
        }
        for old in &lists {
            for new in &lists {
                let (start, old_end, new_end) = differing(old, new);
                let mut got = old.clone();
                got.splice(start..old_end, new[start..new_end].iter().copied());
                assert_eq!(&got, new, "{old:?} {new:?}");
                if new.starts_with(old) {
                    assert_eq!((start, old_end), (old.len(), old.len()), "appending touches nothing");
                }
            }
        }
    }

    /// The files page with a real server behind it.
    mod files_page {
        // GPUI has a `test` as well, which would take the place of the usual one.
        use core::prelude::v1::test;
        use std::sync::{Arc, Mutex};

        use super::super::*;
        use crate::api::Tokens;
        use crate::fake::serve;

        /// What the pull request of the test server looks like, and what was sent to it.
        #[derive(Default)]
        struct Pr {
            /// Of the branch, and of the changes. The second one follows a moment later.
            head: String,
            diff_head: String,
            diff: String,
            comments: serde_json::Value,
            sent: Vec<serde_json::Value>,
        }

        /// Answers like a Forgejo with one pull request.
        fn server(pr: Arc<Mutex<Pr>>) -> String {
            let time = "2026-12-28T00:00:00Z";
            serve(move |request, sent| {
                let mut pr = pr.lock().unwrap();
                let path = request.split(' ').nth(1).unwrap().split('?').next().unwrap();
                if request.starts_with("POST") {
                    pr.sent.push(serde_json::from_slice(sent).unwrap());
                    return serde_json::json!({ "id": 5 }).to_string();
                }
                if path.ends_with(".diff") {
                    return pr.diff.clone();
                }
                let count = pr.comments.as_array().map_or(0, Vec::len);
                let answer = match path.split_once("/repos/o/").unwrap().1.split_once('/') {
                    // As when the target branch is gone.
                    Some((_, "pulls/7/commits")) if pr.diff_head.is_empty() => return String::new(),
                    Some((_, "pulls/7/commits")) => serde_json::json!([{ "sha": pr.diff_head }]),
                    Some((_, "pulls/7")) => {
                        serde_json::json!({ "head": { "sha": pr.head }, "base": {}, "mergeable": true })
                    }
                    Some((_, "pulls/7/reviews/1/comments")) => pr.comments.clone(),
                    Some((_, "pulls/7/reviews")) => {
                        serde_json::json!([{ "id": 1, "user": {}, "state": "COMMENT", "comments_count": count }])
                    }
                    Some((_, "issues/7")) => serde_json::json!({
                        "number": 7, "title": "T", "body": "B", "user": { "login": "ada" }, "state": "open",
                        "comments": 0, "created_at": time, "updated_at": time, "pull_request": { "merged": false },
                    }),
                    Some((_, path)) if path.ends_with("timeline") || path.ends_with("reactions") => {
                        serde_json::json!([])
                    }
                    _ => serde_json::json!({ "full_name": "o/r" }),
                };
                answer.to_string()
            })
        }

        /// One changed line, in the file `f`.
        fn change(line: u32, new: &str) -> String {
            format!("diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -{line} +{line} @@\n-old\n+{new}\n")
        }

        /// The files page of a pull request whose line 20 was changed.
        fn open<'a>(
            repo: &str,
            cx: &'a mut TestAppContext,
        ) -> (Arc<Mutex<Pr>>, Entity<IssueView>, &'a mut VisualTestContext) {
            cx.update(gpui_kit::init);
            cx.executor().allow_parking();
            let pr = Pr {
                head: "one".into(),
                diff_head: "one".into(),
                diff: change(20, "first"),
                ..Default::default()
            };
            let pr = Arc::new(Mutex::new(pr));
            let base = server(pr.clone());
            let tokens = Tokens { access: "x".into(), refresh: String::new(), expires: None };
            let client = Arc::new(Client::new(base.clone(), base, tokens));
            let subject = Subject { repo: repo.into(), number: 7, kind: Kind::Pull, ..Default::default() };
            let (view, window) = cx.add_window_view(move |window, cx| {
                IssueView::new(client, subject, "me".into(), Jump::Default, window, cx)
            });
            window.run_until_parked();
            view.update(window, |view, cx| view.turn_to(Page::Files, cx));
            window.run_until_parked();
            assert_eq!(added(&view, window), ["first"]);
            (pr, view, window)
        }

        fn added(view: &Entity<IssueView>, cx: &mut VisualTestContext) -> Vec<String> {
            view.read_with(cx, |view, _| match &view.files {
                Some(Ok(state)) => {
                    let lines = state.files.iter().flat_map(|file| &file.hunks).flat_map(|hunk| &hunk.lines);
                    lines.filter(|line| line.change == Change::Added).map(|line| line.text.clone()).collect()
                }
                _ => Vec::new(),
            })
        }

        fn write(view: &Entity<IssueView>, line: Option<u32>, cx: &mut VisualTestContext) {
            let line = line.map(|new| LineRef { path: "f".into(), new, old: 0 });
            cx.update(|window, cx| view.update(cx, |view, cx| view.write_on_line(line, window, cx)));
        }

        fn type_in(input: Entity<TextareaState>, text: &str, cx: &mut VisualTestContext) {
            cx.update(|window, cx| {
                input.update(cx, |input, cx| input.set_value(text.to_owned(), window, cx))
            });
        }

        fn push(pr: &Arc<Mutex<Pr>>) {
            let mut pr = pr.lock().unwrap();
            (pr.head, pr.diff_head, pr.diff) = ("two".into(), "two".into(), change(25, "second"));
        }

        /// The new diff was on its way already when the comment was begun.
        #[gpui_kit::test]
        fn a_diff_never_changes_under_a_comment(cx: &mut TestAppContext) {
            let (pr, view, window) = open("o/race", cx);
            push(&pr);
            view.update(window, |view, cx| view.load_files(cx));
            write(&view, Some(20), window);
            window.run_until_parked();
            assert_eq!(added(&view, window), ["first"], "line 20 is of the first diff");
            write(&view, None, window);
            window.run_until_parked();
            assert_eq!(added(&view, window), ["second"], "the new one comes as soon as it can");
        }

        #[gpui_kit::test]
        fn another_theme_does_not_change_the_diff(cx: &mut TestAppContext) {
            let (pr, view, window) = open("o/theme", cx);
            write(&view, Some(20), window);
            push(&pr);
            view.update(window, |view, cx| view.theme_changed(cx));
            window.run_until_parked();
            assert_eq!(added(&view, window), ["first"]);
        }

        /// Somebody pushes, and then the comment or the verdict is sent.
        #[gpui_kit::test]
        fn a_review_names_the_commit_it_is_about(cx: &mut TestAppContext) {
            let (pr, view, window) = open("o/commit", cx);
            write(&view, Some(20), window);
            push(&pr);
            // The conversation knows the new commit already, the diff on screen is the old one.
            view.update(window, |view, cx| view.refresh(cx));
            window.run_until_parked();
            let send = |what, cx: &mut VisualTestContext| {
                cx.update(|window, cx| view.update(cx, |view, cx| view.send(what, window, cx)));
                cx.run_until_parked();
                pr.lock().unwrap().sent.pop().unwrap()
            };
            assert_eq!(send(Send::Approve, window)["commit_id"], "one");
            type_in(view.read_with(window, |view, _| view.line_composer.clone()), "Why?", window);
            let sent = send(Send::Line, window);
            assert_eq!(
                (&sent["commit_id"], &sent["comments"][0]["new_position"]),
                (&"one".into(), &20.into())
            );
            assert_eq!(added(&view, window), ["second"]);
            assert_eq!(send(Send::Approve, window)["commit_id"], "two");
        }

        /// The changes were read, and then something was pushed while the conversation is open.
        #[gpui_kit::test]
        fn an_approval_is_about_the_changes_that_were_read(cx: &mut TestAppContext) {
            let (pr, view, window) = open("o/approve", cx);
            view.update(window, |view, cx| view.turn_to(Page::Conversation, cx));
            push(&pr);
            view.update(window, |view, cx| view.refresh(cx));
            window.run_until_parked();
            window.update(|window, cx| view.update(cx, |view, cx| view.send(Send::Approve, window, cx)));
            window.run_until_parked();
            assert_eq!(pr.lock().unwrap().sent.pop().unwrap()["commit_id"], "one");
        }

        /// As above, but the next click is the merge button.
        #[gpui_kit::test]
        fn only_changes_that_were_read_are_merged(cx: &mut TestAppContext) {
            let (pr, view, window) = open("o/merge", cx);
            view.update(window, |view, cx| view.turn_to(Page::Conversation, cx));
            push(&pr);
            view.update(window, |view, cx| view.refresh(cx));
            window.run_until_parked();
            for (head, looked) in [("one", false), ("two", true)] {
                if looked {
                    view.update(window, |view, cx| view.turn_to(Page::Files, cx));
                    window.run_until_parked();
                }
                window.update(|window, cx| {
                    view.update(cx, |view, cx| {
                        view.ask_to_merge(window, cx);
                        assert_eq!(view.may_merge(), looked);
                        view.send(Send::Merge("merge"), window, cx);
                    })
                });
                window.run_until_parked();
                assert_eq!(pr.lock().unwrap().sent.pop().unwrap()["head_commit_id"], head);
            }
        }

        /// Nothing waits for the newer changes any more, and then a comment is begun.
        #[gpui_kit::test]
        fn the_new_changes_come_when_the_comment_in_their_way_is_closed(cx: &mut TestAppContext) {
            let (pr, view, window) = open("o/way", cx);
            pr.lock().unwrap().head = "two".into();
            view.update(window, |view, cx| view.refresh(cx));
            window.run_until_parked();
            for _ in 0..8 {
                window.executor().advance_clock(std::time::Duration::from_secs(20));
                window.run_until_parked();
            }
            push(&pr);
            write(&view, Some(20), window);
            window.update(|window, cx| view.update(cx, |view, cx| view.ask_to_merge(window, cx)));
            window.run_until_parked();
            assert_eq!(added(&view, window), ["first"]);
            write(&view, None, window);
            window.run_until_parked();
            assert_eq!(added(&view, window), ["second"]);
        }

        /// Somebody went back to the conversation before the newer changes were there.
        #[gpui_kit::test]
        fn changes_that_came_unseen_are_not_approved(cx: &mut TestAppContext) {
            let (pr, view, window) = open("o/unseen", cx);
            push(&pr);
            view.update(window, |view, cx| {
                view.load_files(cx);
                view.turn_to(Page::Conversation, cx);
            });
            window.run_until_parked();
            assert_eq!(added(&view, window), ["second"]);
            assert_eq!(view.read_with(window, |view, _| view.seen()), "one");
            view.update(window, |view, cx| view.turn_to(Page::Files, cx));
            assert_eq!(view.read_with(window, |view, _| view.seen()), "two");
        }

        /// The branch has the new commit at once, and the changes of the pull request a moment later.
        #[gpui_kit::test]
        fn a_diff_that_came_too_early_is_read_again(cx: &mut TestAppContext) {
            let (pr, view, window) = open("o/early", cx);
            let wait = |cx: &mut VisualTestContext, seconds| {
                cx.executor().advance_clock(std::time::Duration::from_secs(seconds));
                cx.run_until_parked();
            };
            pr.lock().unwrap().head = "two".into();
            view.update(window, |view, cx| view.refresh(cx));
            window.run_until_parked();
            // Twice still too early, and more news about the conversation in between.
            wait(window, 1);
            view.update(window, |view, cx| view.refresh(cx));
            wait(window, 2);
            assert_eq!(added(&view, window), ["first"]);
            push(&pr);
            wait(window, 4);
            assert_eq!(added(&view, window), ["second"]);
            // A closed pull request stays behind for good.
            pr.lock().unwrap().head = "three".into();
            view.update(window, |view, cx| view.refresh(cx));
            window.run_until_parked();
            (0..8).for_each(|_| wait(window, 20));
            pr.lock().unwrap().diff = change(30, "third");
            view.update(window, |view, cx| view.refresh(cx));
            (0..4).for_each(|_| wait(window, 20));
            assert_eq!(added(&view, window), ["second"], "read over and over");
            // But whoever asks for it gets it.
            pr.lock().unwrap().diff_head = "three".into();
            view.update(window, |view, cx| view.fetch(Page::Files, cx));
            window.run_until_parked();
            assert_eq!(added(&view, window), ["second"], "the mouse is only over the tab");
            view.update(window, |view, cx| view.turn_to(Page::Files, cx));
            window.run_until_parked();
            assert_eq!(added(&view, window), ["third"]);
            assert_eq!(view.read_with(window, |view, _| view.seen()), "three");
        }

        #[gpui_kit::test]
        fn the_changes_are_there_without_the_target_branch(cx: &mut TestAppContext) {
            let (pr, view, window) = open("o/gone", cx);
            push(&pr);
            pr.lock().unwrap().diff_head.clear();
            view.update(window, |view, cx| view.load_files(cx));
            window.run_until_parked();
            assert_eq!(added(&view, window), ["second"]);
            // The newest commit that was known when it was asked for.
            assert_eq!(view.read_with(window, |view, _| view.seen()), "one");
        }

        /// The server needs a moment, and people go on typing.
        #[gpui_kit::test]
        fn what_is_typed_while_sending_stays(cx: &mut TestAppContext) {
            let (_pr, view, window) = open("o/type", cx);
            let (text, line) =
                view.read_with(window, |view, _| (view.composer.clone(), view.line_composer.clone()));
            let value = |input: &Entity<TextareaState>, cx: &mut VisualTestContext| {
                input.read_with(cx, |input, _| input.value().to_string())
            };
            for (after, left) in [("first", ""), ("first\n\nand more", "and more"), ("else", "else")] {
                type_in(text.clone(), "first", window);
                window.update(|window, cx| view.update(cx, |view, cx| view.send(Send::Comment, window, cx)));
                type_in(text.clone(), after, window);
                window.run_until_parked();
                assert_eq!(value(&text, window), left);

                write(&view, Some(20), window);
                type_in(line.clone(), "first", window);
                window.update(|window, cx| view.update(cx, |view, cx| view.send(Send::Line, window, cx)));
                type_in(line.clone(), after, window);
                window.run_until_parked();
                assert_eq!(value(&line, window), left);
                assert_eq!(view.read_with(window, |view, _| view.line.is_some()), !left.is_empty());
            }
            // Another line was chosen meanwhile.
            write(&view, Some(20), window);
            type_in(line.clone(), "first", window);
            window.update(|window, cx| view.update(cx, |view, cx| view.send(Send::Line, window, cx)));
            write(&view, Some(21), window);
            type_in(line.clone(), "about 21", window);
            window.run_until_parked();
            assert_eq!(value(&line, window), "about 21");
            assert_eq!(view.read_with(window, |view, _| view.line.as_ref().map(|line| line.new)), Some(21));
        }

        /// A click that was aimed at the diff before this one.
        #[gpui_kit::test]
        fn a_late_click_on_an_old_diff_does_nothing(cx: &mut TestAppContext) {
            let (_pr, view, window) = open("o/late", cx);
            view.update(window, |view, cx| {
                view.hide(0, 1..=4, "one", true, cx);
                view.hide(0, 0..=0, "zero", true, cx);
                assert!(view.hidden.is_empty());
                view.hide(0, 0..=0, "one", true, cx);
                assert_eq!(view.hidden.len(), 1);
            });
        }

        /// As Forgejo 17 answers: `position` is the line in the commit that wrote it, here 20, while it
        /// is line 25 of the newest one.
        #[gpui_kit::test]
        fn a_comment_stands_at_the_code_it_is_about(cx: &mut TestAppContext) {
            let (pr, view, window) = open("o/place", cx);
            {
                let mut pr = pr.lock().unwrap();
                let same = |range: std::ops::Range<u32>| -> String {
                    range.map(|n| format!(" line {n}\n")).collect()
                };
                pr.diff = format!(
                    "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,3 +1,8 @@\n{}{}@@ -17,7 +22,7 @@\n{}-line 20\n+line 20 CHANGED\n{}",
                    (0..5).map(|n| format!("+NEW {n}\n")).collect::<String>(),
                    same(1..4),
                    same(17..20),
                    same(21..24),
                );
                pr.comments = serde_json::json!([{
                    "id": 9, "path": "f", "position": 20, "original_position": 0, "body": "Why?",
                    "user": { "login": "ada" }, "created_at": "2026-12-28T00:00:00Z", "pull_request_review_id": 1,
                    "diff_hunk": "@@ -18,3 +23,3 @@\n line 18\n line 19\n-line 20\n+line 20 CHANGED",
                }]);
            }
            view.update(window, |view, cx| {
                view.refresh(cx);
                view.load_files(cx);
            });
            window.run_until_parked();
            view.read_with(window, |view, _| {
                let state = view.files.as_ref().unwrap().as_ref().ok().unwrap();
                assert_eq!(state.sights[0], [Sight::Shown, Sight::Pinned], "an open comment keeps its code");
                let at =
                    state.rows.iter().position(|row| matches!(row, DiffRow::Thread(_))).expect("no thread");
                let DiffRow::Line(f, h, l) = state.rows[at - 1] else { panic!() };
                assert_eq!(state.files[f].hunks[h].lines[l].text, "line 20 CHANGED");
            });
        }

        /// Lines of the new file as in a hunk, and where a comment that quotes `hunk` stands in them.
        #[test]
        fn a_comment_moves_with_its_code_and_to_no_other() {
            let at = |diff: &str, hunk: &str| {
                let diff = format!("diff --git a/old b/f\n--- a/old\n+++ b/f\n{diff}");
                let comment: ReviewComment = serde_json::from_value(serde_json::json!({
                "id": 1, "path": "f", "position": 1, "created_at": "2026-12-28T00:00:00Z", "diff_hunk": hunk,
            }))
            .unwrap();
                line_of(&diff::parse(&diff), &comment).new
            };
            let diff = "@@ -1,2 +1,5 @@\n a\n+b\n+}\n c\n+return;\n@@ -20,1 +22,3 @@\n+x\n+return;\n d";
            assert_eq!(at(diff, "@@ -7,1 +7,2 @@\n a\n+b"), 2);
            assert_eq!(at(diff, "@@ -7,1 +7,3 @@\n a\n+b\n+}"), 3);
            // Its code is gone, and another bracket is not the same.
            assert_eq!(at(diff, "@@ -7,1 +7,3 @@\n a\n+gone\n+}"), 0);
            assert_eq!(at(diff, "@@ -7,1 +7,2 @@\n a\n+gone"), 0);
            // There twice: the line before it decides, or the number.
            assert_eq!(at(diff, "@@ -1,1 +1,3 @@\n a\n+x\n+return;"), 23);
            assert_eq!(at(diff, "@@ -1,1 +22,2 @@\n+other\n+return;"), 23);
            assert_eq!(at(diff, "@@ -1,1 +40,2 @@\n+other\n+return;"), 0);
            // Forgejo quotes a moved file as if all of it was new.
            assert_eq!(at(diff, "@@ -0,0 +1,4 @@\n+a\n+b\n+}\n+c"), 4);
        }
    }
}

#[cfg(test)]
pub(super) mod states {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    use gpui_kit::{App, AppContext as _, Context, Entity, TestAppContext, VisualTestContext, Window};

    use super::{Drafts, IssueView, Jump, Page, PendingImage, Send, Work};
    use crate::api::{Client, Kind, Subject, Tokens};

    pub type Log = Arc<Mutex<Vec<(String, String)>>>;
    pub type Answer = dyn Fn(&str, &str) -> Option<(u16, String)> + std::marker::Send + Sync;

    pub fn server(log: Log, answer: Arc<Answer>) -> String {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let (mut stream, log, answer) = (stream.unwrap(), log.clone(), answer.clone());
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut head = String::new();
                    while !head.ends_with("\r\n\r\n") {
                        if reader.read_line(&mut head).unwrap_or(0) == 0 {
                            return;
                        }
                    }
                    let length = head.lines().find_map(|line| {
                        let (key, value) = line.split_once(':')?;
                        key.eq_ignore_ascii_case("content-length").then(|| value.trim().parse().ok())?
                    });
                    let mut body = vec![0; length.unwrap_or(0)];
                    let _ = reader.read_exact(&mut body);
                    let line = head.lines().next().unwrap().trim_end_matches(" HTTP/1.1").to_owned();
                    let body = String::from_utf8_lossy(&body).into_owned();
                    log.lock().unwrap().push((line.clone(), body.clone()));
                    let (status, reply) = answer(&line, &body).unwrap_or_else(|| {
                        let pull = line.contains("/pulls/7 ") || line.ends_with("/pulls/7");
                        (200, match () {
                            _ if line.contains("/timeline") || line.contains("/reactions") => "[]".into(),
                            _ if line.contains("/reviews") || line.contains("/commits?") => "[]".into(),
                            _ if pull => r#"{"head":{"sha":"aaa"},"base":{},"mergeable":true}"#.into(),
                            _ if line.starts_with("POST") && line.ends_with("/comments") => r#"{"id":5}"#.into(),
                            _ if line.contains("/issues/7") => serde_json::json!({
                                "number": 7, "title": "T", "body": "B", "user": {"login": "ada"}, "state": "open",
                                "comments": 0, "created_at": "2026-12-28T00:00:00Z", "labels": null,
                                "updated_at": "2026-12-28T00:00:00Z", "pull_request": {"merged": false},
                            }).to_string(),
                            _ => r#"{"full_name":"o/r"}"#.into(),
                        })
                    });
                    let _ = write!(
                        stream,
                        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                        reply.len()
                    );
                });
            }
        });
        base
    }

    fn open<'a>(
        cx: &'a mut TestAppContext,
        name: &str,
        answer: Arc<Answer>,
    ) -> (Log, Entity<IssueView>, &'a mut VisualTestContext) {
        cx.update(gpui_kit::init);
        cx.executor().allow_parking();
        let log: Log = Arc::default();
        let base = server(log.clone(), answer);
        let tokens = Tokens { access: "x".into(), refresh: String::new(), expires: None };
        let client = Arc::new(Client::new(base.clone(), base, tokens));
        let subject =
            Subject { repo: format!("o/{name}"), number: 7, kind: Kind::Pull, ..Default::default() };
        let (view, window) = cx.add_window_view(move |window, cx| {
            IssueView::new(client, subject, "me".into(), Jump::Default, window, cx)
        });
        window.run_until_parked();
        (log, view, window)
    }

    /// Starts to send a new comment, or saves the one that is being edited.
    pub fn comment(view: &mut IssueView, text: &str, window: &mut Window, cx: &mut Context<IssueView>) {
        view.composer.update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
        view.send(Send::Comment, window, cx);
    }

    /// Opens the comment with number 5 for changes, with this left behind in the field.
    pub fn edit(view: &mut IssueView, before: &str) {
        (view.editing, view.draft) = (Some(5), Some((before.into(), Vec::new())));
    }

    pub fn add_picture(view: &mut IssueView) {
        let image = gpui_kit::Image::from_bytes(gpui_kit::ImageFormat::Png, vec![1]);
        view.images.push(PendingImage::Clipboard { name: "a.png".into(), image: Arc::new(image) });
    }

    /// The text in the field, the comment it belongs to, and how many pictures wait.
    pub fn field(view: &IssueView, cx: &App) -> (String, Option<i64>, usize) {
        (view.composer.read(cx).value().to_string(), view.editing, view.images.len())
    }

    pub fn posts(log: &Log, end: &str) -> Vec<String> {
        log.lock()
            .unwrap()
            .iter()
            .filter(|(l, _)| l.starts_with("POST") && l.ends_with(end))
            .map(|(_, b)| b.clone())
            .collect()
    }

    fn write(view: &Entity<IssueView>, text: &str, cx: &mut VisualTestContext) {
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.composer.update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
            });
        });
    }

    fn send(view: &Entity<IssueView>, what: Send, cx: &mut VisualTestContext) {
        cx.update(|window, cx| view.update(cx, |view, cx| view.send(what, window, cx)));
        cx.run_until_parked();
    }

    fn text(view: &Entity<IssueView>, cx: &mut VisualTestContext) -> String {
        view.read_with(cx, |view, cx| view.composer.read(cx).value().to_string())
    }

    #[gpui_kit::test]
    fn a_comment_is_not_posted_again_when_closing_fails(cx: &mut TestAppContext) {
        for (name, open_it) in [("close", false), ("reopen", true)] {
            let up = Arc::new(AtomicBool::new(false));
            let now = up.clone();
            let (log, view, cx) = open(
                cx,
                name,
                Arc::new(move |line, _| {
                    (line.starts_with("PATCH") && !now.load(Ordering::SeqCst)).then(|| (500, "{}".into()))
                }),
            );
            write(&view, "bye", cx);
            send(&view, Send::Open(open_it), cx);
            assert_eq!(text(&view, cx), "", "it has arrived");
            view.read_with(cx, |view, _| {
                assert!(view.work.error(|what| what == Send::Open(open_it)).unwrap().contains("500"));
            });
            send(&view, Send::Open(open_it), cx);
            up.store(true, Ordering::SeqCst);
            send(&view, Send::Open(open_it), cx);
            assert_eq!(posts(&log, "/comments").len(), 1);
            view.read_with(cx, |view, _| assert!(matches!(view.work, Work::Idle)));
        }
    }

    #[gpui_kit::test]
    fn a_comment_that_fails_stays_in_the_field(cx: &mut TestAppContext) {
        let (log, view, cx) =
            open(cx, "fails", Arc::new(|line, _| line.starts_with("POST").then(|| (500, "{}".into()))));
        write(&view, "bye", cx);
        send(&view, Send::Open(false), cx);
        assert_eq!(text(&view, cx), "bye");
        let patched = log.lock().unwrap().iter().any(|(line, _)| line.starts_with("PATCH"));
        assert!(!patched, "nothing is closed without its comment");
    }

    #[gpui_kit::test]
    fn a_title_that_cannot_be_saved_stays_in_its_field(cx: &mut TestAppContext) {
        let (_log, view, cx) =
            open(cx, "title", Arc::new(|line, _| line.starts_with("PATCH").then(|| (500, "{}".into()))));
        write(&view, "a comment", cx);
        cx.update(|window, cx| {
            view.update(cx, |view, cx| {
                view.start_rename(window, cx);
                let (input, _) = view.renaming.as_ref().unwrap();
                input.update(cx, |input, cx| input.set_value("Better", window, cx));
                view.rename(window, cx);
                assert!(view.sends(), "the tab must not be thrown away now");
            })
        });
        cx.run_until_parked();
        view.update_in(cx, |view, window, cx| {
            let (input, _) = view.renaming.as_ref().unwrap();
            assert_eq!(input.read(cx).value().to_string(), "Better");
            assert!(view.work.error(|what| what == Send::Title).unwrap().contains("500"));
            assert!(view.work.error(Send::at_field).is_none(), "the comment did not fail");
            view.stop_rename(window, cx);
            assert!(matches!(view.work, Work::Idle));
        });
        assert_eq!(text(&view, cx), "a comment");
    }

    #[gpui_kit::test]
    fn the_merge_question_has_its_own_errors(cx: &mut TestAppContext) {
        let fail = Arc::new(AtomicBool::new(true));
        let now = fail.clone();
        let (_, view, cx) = open(
            cx,
            "merge",
            Arc::new(move |line, _| {
                (line.starts_with("POST") && now.load(Ordering::SeqCst)).then(|| (500, "{}".into()))
            }),
        );
        view.update(cx, |view, _| view.merging = Some("aaa".into()));
        let errors = |view: &IssueView| {
            [Send::Comment, Send::Merge("merge")].map(|what| view.work.error(|other| other == what).is_some())
        };
        write(&view, "hm", cx);
        send(&view, Send::Comment, cx);
        view.read_with(cx, |view, _| {
            assert_eq!((view.merging.is_some(), errors(view)), (true, [true, false]))
        });
        send(&view, Send::Merge("merge"), cx);
        view.read_with(cx, |view, _| {
            assert_eq!((view.merging.is_some(), errors(view)), (true, [false, true]))
        });
        fail.store(false, Ordering::SeqCst);
        send(&view, Send::Comment, cx);
        view.read_with(cx, |view, _| {
            assert_eq!((view.merging.is_some(), errors(view)), (true, [false, false]));
        });

        // Somebody else merges or closes it, and there is nothing left to ask.
        view.update(cx, |view, cx| {
            let mut details = view.details.clone().unwrap();
            details.issue.state = "closed".into();
            view.show(details, false, cx);
            assert!(view.merging.is_none());
        });
    }

    #[gpui_kit::test]
    fn a_first_read_that_failed_is_made_up_for(cx: &mut TestAppContext) {
        let up = Arc::new(AtomicBool::new(false));
        let now = up.clone();
        let down = move |_: &str, _: &str| (!now.load(Ordering::SeqCst)).then(|| (502, "{}".to_owned()));
        let (_, view, cx) = open(cx, "first", Arc::new(down));
        view.read_with(cx, |view, _| assert!(view.details.is_none() && view.error.is_some()));
        up.store(true, Ordering::SeqCst);
        view.update(cx, |view, cx| view.watch(true, cx));
        cx.run_until_parked();
        view.read_with(cx, |view, _| assert!(view.details.is_some() && view.error.is_none()));
    }

    #[gpui_kit::test]
    fn a_jump_does_not_wait_for_the_connection(cx: &mut TestAppContext) {
        let up = Arc::new(AtomicBool::new(true));
        let now = up.clone();
        let down = move |_: &str, _: &str| (!now.load(Ordering::SeqCst)).then(|| (502, "{}".to_owned()));
        let (_, view, cx) = open(cx, "jump", Arc::new(down));
        up.store(false, Ordering::SeqCst);
        view.update(cx, |view, cx| view.jump_to(Jump::Comment(99), cx));
        cx.run_until_parked();
        view.read_with(cx, |view, _| assert!(view.error.is_some() && view.jump.is_none()));
    }

    #[gpui_kit::test]
    fn a_failed_reload_leaves_the_diff(cx: &mut TestAppContext) {
        let up = Arc::new(AtomicBool::new(true));
        let now = up.clone();
        let answer = move |line: &str, _: &str| {
            line.ends_with(".diff").then(|| match now.load(Ordering::SeqCst) {
                true => (200, "diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -1 +1 @@\n-x\n+y\n".to_owned()),
                false => (500, "{}".into()),
            })
        };
        let (log, view, cx) = open(cx, "reload", Arc::new(answer));
        view.update(cx, |view, cx| view.turn_to(Page::Files, cx));
        cx.run_until_parked();
        let look = |view: &Entity<IssueView>, cx: &mut VisualTestContext| {
            view.read_with(cx, |view, _| (matches!(view.files, Some(Ok(_))), view.files_error.is_some()))
        };
        assert_eq!(look(&view, cx), (true, false));
        let push = |sha: &str, view: &Entity<IssueView>, cx: &mut VisualTestContext| {
            let before = log.lock().unwrap().iter().filter(|(line, _)| line.ends_with(".diff")).count();
            view.update(cx, |view, cx| {
                let mut details = view.details.clone().unwrap();
                details.pull.as_mut().unwrap().head.sha = sha.into();
                view.show(details, false, cx);
            });
            cx.run_until_parked();
            log.lock().unwrap().iter().filter(|(line, _)| line.ends_with(".diff")).count() - before
        };
        up.store(false, Ordering::SeqCst);
        push("bbb", &view, cx);
        assert_eq!(look(&view, cx), (true, true));
        // The next full look reads it again.
        up.store(true, Ordering::SeqCst);
        view.update(cx, |view, cx| view.watch(true, cx));
        cx.run_until_parked();
        assert_eq!(look(&view, cx), (true, false));
        // Without a diff on screen a push still loads it once, not twice.
        view.update(cx, |view, _| view.drop_files());
        assert_eq!(push("ccc", &view, cx), 1);
    }

    #[gpui_kit::test]
    fn what_was_written_outlives_its_tab(cx: &mut TestAppContext) {
        let (_, view, cx) = open(cx, "draft", Arc::new(|_, _| None));
        write(&view, "half a thought", cx);
        let again = |view: &Entity<IssueView>, cx: &mut VisualTestContext| {
            view.update(cx, |view, cx| view.keep_draft(cx));
            let (client, subject) = view.read_with(cx, |view, _| (view.client.clone(), view.subject.clone()));
            let view = cx.update(|window, cx| {
                cx.new(|cx| {
                    let mut view = IssueView::new(client, subject, "me".into(), Jump::Default, window, cx);
                    view.restore_draft(window, cx);
                    view
                })
            });
            cx.run_until_parked();
            view
        };
        let second = again(&view, cx);
        assert_eq!(text(&second, cx), "half a thought");
        // Only once: the field is the one place for it now.
        write(&second, "", cx);
        let third = again(&second, cx);
        assert_eq!(text(&third, cx), "");

        // An edit goes on as an edit.
        write(&third, "changed", cx);
        third.update(cx, |view, _| {
            (view.editing, view.draft) = (Some(5), Some(("new one".into(), Vec::new())));
        });
        let fourth = again(&third, cx);
        assert_eq!(text(&fourth, cx), "changed");
        fourth.read_with(cx, |view, _| assert_eq!(view.editing, Some(5)));
        cx.update(|window, cx| fourth.update(cx, |view, cx| view.finish_edit(window, cx)));
        assert_eq!(text(&fourth, cx), "new one");

        // Nobody else gets to see it after signing out.
        write(&fourth, "secret", cx);
        fourth.update(cx, |view, cx| view.keep_draft(cx));
        let key = fourth.read_with(cx, |view, _| view.account().to_owned());
        cx.update(|_, cx| Drafts::forget(&key, cx));
        write(&fourth, "", cx);
        let last = again(&fourth, cx);
        assert_eq!(text(&last, cx), "");
    }
}
