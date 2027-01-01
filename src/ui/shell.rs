//! The window: title bar, rail, list, tabs, and the polling that feeds them.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{TitleBar, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::issue::{Drafts, IssueEvent, IssueView, Jump};
use super::login::{LoginEvent, LoginView, account_label};
use super::press::{Area, NextArea, Press, PreviousArea, RowDown, RowUp, Scroller, Walk};
use super::repo::RepoView;
use super::settings::{Changed, Preferences};
use super::viewer::Viewer;
use super::{
    AskT3, CopyLink, CopyText, OpenLink, OpenSubject, OpenWeb, PickFolder, Prepare, PutAside, RunT3, aim,
    avatar, empty, error_line, icon, issue_row, list_row, mention_mark, meta, meta_box, numbered,
    subject_icon, subject_menu,
};
use crate::api::{
    Client, Issue, Kind, Message, Notification, Preview, Repo, SignedOut, Spot, Subject, Talks, User, Waiting,
};
use crate::history::Place;
use crate::i18n::{ago, t};
use crate::images::ImageHttp;
use crate::instance::{self, Errand};
use crate::markdown::{IMAGE_LINK, Media, VIDEO_LINK, media_name};
use crate::store::{self, Settings};
use crate::theme::{self, c, p};
use crate::{notify, notify::Announcement, t3};

actions!(
    amboso,
    [
        TogglePalette,
        PaletteUp,
        PaletteDown,
        CloseTab,
        ReopenTab,
        NextTab,
        PreviousTab,
        Refresh,
        ShowInbox,
        ShowPulls,
        ShowIssues,
        ShowRepos,
        ToggleTheme,
        ToggleSettings,
        AddAccount,
        SignOut,
        Quit
    ]
);

#[derive(Clone, PartialEq, Action)]
#[action(namespace = amboso, no_json)]
pub struct GoToTab(pub usize);

/// Open another account that is signed in, by its key.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = amboso, no_json)]
pub struct SwitchAccount(pub String);

const POLL: Duration = Duration::from_secs(30);
/// How often the open tab looks for news, and how many looks until it reads everything again.
const LIVE: Duration = Duration::from_secs(3);
const LOOKS_PER_READ: usize = 10;
/// One turn of the refresh arrows.
const TURN: Duration = Duration::from_millis(700);
/// Your own answers on the web do not notify you, so the lists are read again now and then.
const POLLS_PER_LIST: usize = 4;

/// Width of a tab with room, and the one below which its title would be nothing but dots.
const TAB: f32 = 220.;
const TAB_TITLE: f32 = 118.;

const RAIL: f32 = 68.;
const SIDE: f32 = 330.;
const SIDE_MIN: f32 = 190.;
const SIDE_MAX: f32 = 600.;
/// What the open tab keeps at least.
const MAIN_MIN: f32 = 420.;

/// Dragged while the list changes its width.
struct SideEdge;

struct Nothing;

impl Render for Nothing {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("secondary-k", TogglePalette, None),
        KeyBinding::new("up", PaletteUp, Some("Palette > Input")),
        KeyBinding::new("down", PaletteDown, Some("Palette > Input")),
        KeyBinding::new("escape", TogglePalette, Some("Palette > Input")),
        KeyBinding::new("secondary-w", CloseTab, None),
        KeyBinding::new("secondary-shift-t", ReopenTab, None),
        KeyBinding::new("ctrl-tab", NextTab, None),
        KeyBinding::new("ctrl-shift-tab", PreviousTab, None),
        KeyBinding::new("secondary-r", Refresh, None),
        KeyBinding::new("alt-1", ShowInbox, None),
        KeyBinding::new("alt-2", ShowPulls, None),
        KeyBinding::new("alt-3", ShowIssues, None),
        KeyBinding::new("alt-4", ShowRepos, None),
        KeyBinding::new("secondary-,", ToggleSettings, None),
        KeyBinding::new("secondary-q", Quit, None),
    ]);
    cx.bind_keys((1..=9).map(|n| KeyBinding::new(&format!("secondary-{n}"), GoToTab(n - 1), None)));
}

#[derive(Clone, Copy, PartialEq)]
enum Section {
    Inbox,
    Pulls,
    Issues,
    Repos,
}

type Groups = Vec<(&'static str, Vec<Issue>)>;

enum Page {
    Issue(Entity<IssueView>),
    Repo(Entity<RepoView>),
}

/// Loaded because the mouse went there, and not opened yet.
struct Ready {
    subject: Subject,
    page: Page,
    since: Instant,
}

/// So many are kept ready, and for so long. After that they are on the disk anyway.
const READY: usize = 6;
const READY_FOR: Duration = Duration::from_secs(60);

struct Tab {
    subject: Subject,
    /// Restored tabs load when they are first looked at.
    page: Option<Page>,
    _events: Option<Subscription>,
    /// Of its button in the strip.
    handle: FocusHandle,
}

impl Tab {
    fn new(subject: Subject, cx: &mut App) -> Self {
        Self { subject, page: None, _events: None, handle: cx.focus_handle() }
    }
}

/// The parts of the window in their order. F6 goes from one to the next.
struct Areas {
    title: Area,
    rail: Area,
    side: Area,
    strip: Area,
    /// What can be done without a connection or a login.
    stuck: Area,
}

#[derive(Clone, Copy, PartialEq)]
enum Group {
    Waiting,
    News,
}

impl Group {
    fn title(self) -> &'static str {
        match self {
            Group::Waiting => t("Wartet auf deine Antwort", "Waiting for your answer"),
            Group::News => t("Benachrichtigungen", "Notifications"),
        }
    }
}

/// A row of the inbox.
#[derive(Clone, PartialEq)]
enum Entry {
    /// The head of a group, with how many are in it.
    Title(Group, usize),
    /// Index into `waiting`, and whether there is an unread notification for it.
    Waiting(usize, bool),
    /// Index into the notifications.
    News(usize),
}

struct Session {
    client: Arc<Client>,
    me: User,
}

struct Palette {
    input: Entity<InputState>,
    /// The one picked with the arrow keys. The first one without that.
    chosen: Option<Subject>,
    /// What the server found last. While it searches that is for the words before these.
    found: Vec<Issue>,
    scroll: ScrollHandle,
    search: Search,
    before: Option<FocusHandle>,
    area: Area,
    _events: Subscription,
}

impl Palette {
    /// Where the chosen one is now. New results may have come in above it.
    fn at(&self, items: &[Subject]) -> usize {
        let chosen = self.chosen.as_ref();
        chosen.and_then(|chosen| items.iter().position(|item| item.same(chosen))).unwrap_or_default()
    }
}

enum Search {
    /// Too few letters to ask the server.
    Idle,
    Running {
        _task: Task<()>,
    },
    Done,
    Failed(SharedString),
}

/// Getting the stored login ready.
enum Resume {
    No,
    /// Again and again while there is no connection.
    Running {
        _task: Task<()>,
    },
    /// The keyring does not give it out. Asking again would only open its window again, so that is
    /// up to the user.
    Unreadable(SharedString),
}

/// What lies on top of everything else. One at a time, and none when something else is to be seen.
enum Cover {
    None,
    Palette(Palette),
    /// Asks the server whether a link leads to something for the viewer.
    LookingUp {
        _task: Task<()>,
    },
    Viewer {
        view: Entity<Viewer>,
        _events: Subscription,
    },
    Settings {
        view: Entity<Preferences>,
        _events: [Subscription; 2],
    },
}

impl Cover {
    fn palette(&self) -> Option<&Palette> {
        if let Self::Palette(palette) = self { Some(palette) } else { None }
    }

    fn palette_mut(&mut self) -> Option<&mut Palette> {
        if let Self::Palette(palette) = self { Some(palette) } else { None }
    }
}

/// Reading the lists of the side bar.
enum Lists {
    Idle,
    /// `again`: something changed since this one was started.
    Loading {
        _task: Task<()>,
        again: bool,
    },
}

pub struct Shell {
    images: Arc<ImageHttp>,
    settings: Settings,
    login: Option<(Entity<LoginView>, Subscription)>,
    session: Option<Session>,
    /// The accounts that were open since the start. Each has one client for good, so that two never
    /// spend the same one-time refresh token.
    clients: HashMap<String, Arc<Client>>,
    resume: Resume,
    section: Section,
    notifications: Vec<Notification>,
    /// Newest comments by notification, so a poll does not fetch them again.
    previews: HashMap<(i64, String), Preview>,
    /// Open pull requests in which somebody else had the last word.
    waiting: Vec<Waiting>,
    talks: Arc<Talks>,
    inbox_list: ListState,
    inbox_entries: RefCell<Vec<Entry>>,
    /// What the list was measured with: every row with everything that decides its height.
    inbox_rows: RefCell<Vec<String>>,
    /// The newest notifications, the read ones among them. `None` until they are there.
    read: Option<Vec<Notification>>,
    pulls: Option<Groups>,
    issues: Option<Groups>,
    repos: Option<Vec<Repo>>,
    /// Why the last try to read the lists went wrong. Those that were read before stay.
    lists_error: Option<SharedString>,
    offline: Option<SharedString>,
    tabs: Vec<Tab>,
    active: Option<usize>,
    closed: Vec<Subject>,
    ready: Vec<Ready>,
    /// Reads the listed conversations before anybody asks for them.
    ahead: Option<Task<()>>,
    /// The ones that were looked at for that, as they were then.
    looked_at: HashSet<String>,
    tab_scroll: ScrollHandle,
    cover: Cover,
    /// Closed while something was on its way from them. They stay until the answer is there, so that
    /// nothing is sent twice and no error gets lost.
    sending: Vec<(Entity<IssueView>, Subscription)>,
    clicked: UnboundedSender<Errand>,
    /// Asked for before the sign-in was through.
    errands: Vec<Errand>,
    /// One line at the bottom of the window, and whether it is an error.
    notice: Option<(SharedString, bool)>,
    notice_end: Option<Task<()>>,
    /// Pull requests on their way to T3 Code. A second click must not start a second agent.
    handing_over: Vec<Spot>,
    poll: Option<Task<()>>,
    polls_started: u64,
    /// The newest poll that has answered. An older one that answers after it knows less.
    newest_poll: u64,
    /// Marked as read here, as they were then. A poll may have been on its way already, and the
    /// server needs a moment.
    marked: HashMap<i64, String>,
    lists: Lists,
    live_lists: Option<Task<()>>,
    commented: Arc<Vec<Issue>>,
    live: Option<Task<()>>,
    /// Number of the running turn of the refresh arrows.
    spin: Option<usize>,
    turns: usize,
    focus: FocusHandle,
    areas: Areas,
    /// By section.
    rail_items: [FocusHandle; 4],
    inbox_walk: Walk,
    /// The list of the other sections.
    side_rows: Area,
}

impl Shell {
    pub fn new(
        images: Arc<ImageHttp>,
        (clicked, mut errands): (UnboundedSender<Errand>, UnboundedReceiver<Errand>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let settings = Settings::load();
        theme::apply(!settings.light, cx);
        cx.set_global(settings.review);
        cx.spawn_in(window, async move |this, cx| {
            // The first one is how this app was started. Its window is new and in front already.
            let mut first = true;
            while let Some(errand) = errands.next().await {
                let started = std::mem::take(&mut first);
                let _ = this.update_in(cx, |this, window, cx| {
                    if !started {
                        raise(window, cx);
                    }
                    this.run_errand(errand, window, cx);
                });
            }
        })
        .detach();
        // A row is gone, a button is off, a page was left: on with what was around it, or else with
        // the open tab. Without this the focus is nowhere and nobody can see that.
        cx.on_focus_lost(window, |this, window, cx| {
            let page = this.active.and_then(|index| this.tabs.get(index)).and_then(|tab| tab.page.as_ref());
            if matches!(page, Some(Page::Issue(view)) if view.read(cx).keeps_focus(window, cx)) {
                return;
            }
            let around = window.focus_lost_restore_target(cx).filter(|handle| *handle != this.focus);
            match around {
                Some(handle) => handle.focus(window, cx),
                None => this.focus_home(window, cx),
            }
        })
        .detach();
        let inbox_list = ListState::new(0, ListAlignment::Top, px(400.));
        let mut this = Self {
            areas: Areas {
                title: Area::new(cx),
                rail: Area::new(cx),
                side: Area::new(cx),
                strip: Area::new(cx),
                stuck: Area::new(cx),
            },
            rail_items: std::array::from_fn(|_| cx.focus_handle()),
            inbox_walk: Walk::new(&inbox_list, |_, _| true, cx),
            side_rows: Area::new(cx),
            images,
            login: None,
            session: None,
            clients: HashMap::new(),
            resume: Resume::No,
            section: Section::Inbox,
            notifications: Vec::new(),
            previews: HashMap::new(),
            waiting: Vec::new(),
            talks: Arc::default(),
            inbox_list,
            inbox_entries: RefCell::default(),
            inbox_rows: RefCell::default(),
            read: None,
            pulls: None,
            issues: None,
            repos: None,
            lists_error: None,
            offline: None,
            tabs: Vec::new(),
            active: None,
            closed: Vec::new(),
            ready: Vec::new(),
            ahead: None,
            looked_at: HashSet::new(),
            tab_scroll: ScrollHandle::new(),
            cover: Cover::None,
            sending: Vec::new(),
            clicked,
            errands: Vec::new(),
            notice: None,
            notice_end: None,
            handing_over: Vec::new(),
            poll: None,
            polls_started: 0,
            newest_poll: 0,
            marked: HashMap::new(),
            lists: Lists::Idle,
            live_lists: None,
            commented: Arc::default(),
            live: None,
            spin: None,
            turns: 0,
            focus: cx.focus_handle(),
            settings,
        };
        this.focus.focus(window, cx);
        if let Some(account) = this.settings.account() {
            crate::history::adopt(&account.key);
        }
        this.resume(window, cx);
        this
    }

    /// Sign in with the stored login. Reading the keyring can wait for the user, so off the UI thread.
    fn resume(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(server), Some(key)) = (self.settings.server.clone(), self.settings.key.clone()) else {
            return self.show_login(None, window, cx);
        };
        let known = self.settings.me.clone().zip(self.settings.issuer.clone());
        if let Some((client, (me, _))) = self.clients.get(&key).cloned().zip(known.clone()) {
            return self.start(client, me, window, cx);
        }
        // Dropped as soon as somebody else is asked for, so an answer never opens the wrong account.
        self.resume = Resume::Running {
            _task: cx.spawn_in(window, async move |this, cx| {
                loop {
                    let (server, key, known) = (server.clone(), key.clone(), known.clone());
                    let job = cx.background_executor().spawn(async move {
                        let round = store::round(&key);
                        let Some(tokens) = store::load_tokens(&key)? else { anyhow::bail!(SignedOut) };
                        // Same person as the last time: start with what is kept. The first poll finds out
                        // whether the server still agrees.
                        if let Some((me, issuer)) = known {
                            return Ok((
                                Arc::new(Client::new(server, issuer, tokens).with_key(key, round)),
                                me,
                            ));
                        }
                        let issuer = crate::auth::discover(&server)
                            .map_or_else(|_| server.clone(), |server| server.issuer);
                        let client = Client::new(server, issuer, tokens).with_key(key, round);
                        let me = client.me()?;
                        Ok((Arc::new(client), me))
                    });
                    let result = job.await;
                    let again = this.update_in(cx, |this, window, cx| match result {
                        Ok((client, me)) => {
                            this.start(client, me, window, cx);
                            false
                        }
                        Err(error) if error.is::<SignedOut>() => {
                            this.show_login(Some(error.to_string().into()), window, cx);
                            false
                        }
                        Err(error) if error.is::<store::Unreadable>() => {
                            this.resume = Resume::Unreadable(error.to_string().into());
                            this.enter_stuck(window, cx);
                            cx.notify();
                            false
                        }
                        Err(error) => {
                            // The login may still be good. Keep trying instead of asking for it again.
                            this.offline = Some(format!("{error:#}").into());
                            this.enter_stuck(window, cx);
                            cx.notify();
                            true
                        }
                    });
                    if !again.unwrap_or(false) {
                        return;
                    }
                    cx.background_executor().timer(Duration::from_secs(10)).await;
                }
            }),
        };
    }

    /// `error` says why the open account has to sign in again. Without one it is still good, and is
    /// offered next to the others.
    fn show_login(&mut self, error: Option<SharedString>, window: &mut Window, cx: &mut Context<Self>) {
        self.end_session(window, cx);
        let key = self.settings.key.clone();
        let ended = error.is_some();
        if let Some(key) = key.as_ref().filter(|_| ended) {
            self.clients.remove(key);
        }
        let accounts: Vec<_> = self
            .settings
            .accounts()
            .into_iter()
            .map(|account| {
                let offered = !ended || key.as_ref() != Some(&account.key);
                (account, offered)
            })
            .collect();
        // Whoever adds an account does not want the server they are on already.
        let adding = !ended && self.settings.me.is_some();
        let server = self.settings.server.clone().filter(|_| !adding);
        let view = cx.new(|cx| LoginView::new(server, error, accounts, window, cx));
        let events = cx.subscribe_in(&view, window, |this, _, event, window, cx| match event {
            LoginEvent::SignedIn(client, me) => {
                raise(window, cx);
                this.start(client.clone(), me.clone(), window, cx);
            }
            LoginEvent::Pick(key) => this.switch(key, window, cx),
            LoginEvent::Remove => this.sign_out(window, cx),
        });
        self.login = Some((view, events));
        cx.notify();
    }

    /// Open another account that is signed in, or go back to the open one from the login page.
    fn switch(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.settings.key.as_deref() == Some(key);
        if open && self.session.is_some() || !open && !self.settings.switch(key) {
            return;
        }
        self.end_session(window, cx);
        self.login = None;
        self.settings.save();
        self.resume(window, cx);
        cx.notify();
    }

    /// Whether an answer still is about the open account.
    fn is_open(&self, client: &Arc<Client>) -> bool {
        self.session.as_ref().is_some_and(|session| Arc::ptr_eq(&session.client, client))
    }

    fn end_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for tab in std::mem::take(&mut self.tabs) {
            self.keep_draft(tab, window, cx);
        }
        self.session = None;
        self.resume = Resume::No;
        self.ready.clear();
        self.spin = None;
        *self.images.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        self.poll = None;
        self.lists = Lists::Idle;
        self.lists_error = None;
        self.marked.clear();
        self.live_lists = None;
        self.commented = Arc::default();
        self.live = None;
        self.cover = Cover::None;
        self.notifications.clear();
        self.previews.clear();
        self.waiting.clear();
        self.talks = Arc::default();
        self.offline = None;
        (self.read, self.pulls, self.issues, self.repos) = (None, None, None, None);
        self.closed.clear();
        self.ahead = None;
        self.looked_at.clear();
        self.active = None;
    }

    fn start(&mut self, client: Arc<Client>, me: User, window: &mut Window, cx: &mut Context<Self>) {
        self.settings.enter(&client.base, &client.key, &me);
        self.settings.issuer = Some(client.issuer.clone());
        self.clients.insert(client.key.clone(), client.clone());
        self.check_account(client.clone(), cx);
        *self.images.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(client.clone());
        self.session = Some(Session { client, me });
        self.login = None;
        self.resume = Resume::No;
        self.offline = None;
        self.tabs = self.settings.tabs.iter().map(|subject| Tab::new(subject.clone(), cx)).collect();
        self.active = None;
        if let Some(index) = self.settings.active_tab.filter(|index| *index < self.tabs.len()) {
            self.activate(index, Jump::Default, window, cx);
        }
        self.focus_home(window, cx);
        self.save();
        // Those for somebody else were given up when this account was chosen instead.
        for errand in std::mem::take(&mut self.errands) {
            if errand.account.is_empty() || Some(&errand.account) == self.settings.key.as_ref() {
                self.run_errand(errand, window, cx);
            }
        }
        self.load_lists(cx);
        self.live = Some(cx.spawn(async move |this, cx| {
            for look in 1_usize.. {
                cx.background_executor().timer(LIVE).await;
                let full = look.is_multiple_of(LOOKS_PER_READ);
                if this.update(cx, |this, cx| this.watch(full, cx)).is_err() {
                    return;
                }
            }
        }));
        self.poll = Some(cx.spawn_in(window, async move |this, cx| {
            for round in 0_usize.. {
                if round > 0 && round.is_multiple_of(POLLS_PER_LIST) {
                    let _ = this.update(cx, |this, cx| this.load_lists(cx));
                }
                let Ok(Some(job)) = this.update(cx, |this, cx| this.fetch_notifications(cx)) else {
                    return;
                };
                let fetched = job.await;
                if this.update_in(cx, |this, window, cx| this.polled(fetched, window, cx)).is_err() {
                    return;
                }
                cx.background_executor().timer(POLL).await;
            }
        }));
        cx.notify();
    }

    /// A new name or picture, or another address of the server, since they were remembered.
    fn check_account(&mut self, client: Arc<Client>, cx: &mut Context<Self>) {
        let job = cx.background_executor().spawn(async move {
            let issuer = crate::auth::discover(&client.base).ok().map(|server| server.issuer);
            (client.me().ok(), issuer, client)
        });
        cx.spawn(async move |this, cx| {
            let (me, issuer, client) = job.await;
            let _ = this.update(cx, |this, cx| {
                let Some(session) = this.session.as_mut().filter(|now| Arc::ptr_eq(&now.client, &client))
                else {
                    return;
                };
                if let Some(me) = me {
                    this.settings.me = Some(me.clone());
                    session.me = me;
                }
                // Links are read with it from the next start on.
                if issuer.is_some() {
                    this.settings.issuer = issuer;
                }
                this.settings.save();
                cx.notify();
            });
        })
        .detach();
    }

    /// The mouse is about to click on this. Load it now, so that the click finds it done.
    fn prepare(&mut self, subject: &Subject, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = &self.session else { return };
        self.ready.retain(|ready| ready.since.elapsed() < READY_FOR);
        let open = self.tabs.iter().any(|tab| tab.page.is_some() && tab.subject.same(subject));
        if open || self.ready.iter().any(|ready| ready.subject.same(subject)) {
            return;
        }
        let (client, subject, me) = (session.client.clone(), subject.clone(), session.me.login.clone());
        let page = if subject.number == 0 {
            Page::Repo(cx.new(|cx| RepoView::new(client, subject.repo.clone(), cx)))
        } else {
            Page::Issue(cx.new(|cx| IssueView::prepare(client, subject.clone(), me, window, cx)))
        };
        if self.ready.len() >= READY {
            self.ready.remove(0);
        }
        self.ready.push(Ready { subject, page, since: Instant::now() });
    }

    /// Keep a copy of everything that is listed, one after the other, so that even the first click
    /// on it does not wait. Only what is missing or older than the list is asked for.
    fn keep_listed(&mut self, cx: &mut Context<Self>) {
        if self.ahead.is_some() {
            return;
        }
        let Some(session) = &self.session else { return };
        let listed = |issue: &Issue| (issue.subject(""), Some(issue.updated_at));
        let groups = |groups: &Option<Groups>| -> Vec<_> {
            groups.iter().flatten().flat_map(|(_, issues)| issues.iter().map(listed)).collect()
        };
        let mut wanted: Vec<_> = self.waiting.iter().map(|item| listed(&item.issue)).collect();
        wanted.extend(groups(&self.pulls));
        wanted.extend(
            self.inbox_items()
                .iter()
                .filter_map(|item| Some((item.target()?, item.unread.then_some(item.updated_at)))),
        );
        wanted.extend(self.tabs.iter().map(|tab| (tab.subject.clone(), None)));
        wanted.extend(groups(&self.issues));
        wanted.retain(|(subject, time)| {
            subject.number > 0 && self.looked_at.insert(format!("{} {time:?}", subject.path()))
        });
        if wanted.is_empty() {
            return;
        }
        let (client, me) = (session.client.clone(), session.me.login.clone());
        self.ahead = Some(cx.spawn(async move |this, cx| {
            for (subject, time) in wanted {
                let client = client.clone();
                let place = Place::new(&client, &me, &subject.repo, subject.number);
                let job = cx.background_executor().spawn(async move {
                    let kept = place.load();
                    if kept.is_some_and(|kept| time.is_none_or(|time| kept.issue.updated_at >= time)) {
                        return;
                    }
                    // One that cannot be read is simply loaded when it is opened.
                    if let Ok(details) = client.details(&subject.repo, subject.number) {
                        place.save(&details);
                    }
                });
                job.await;
            }
            let _ = this.update(cx, |this, _| this.ahead = None);
        }));
    }

    fn watch(&mut self, full: bool, cx: &mut Context<Self>) {
        self.refresh_section(cx);
        if let Some(Page::Issue(view)) = self.active.and_then(|index| self.tabs[index].page.as_ref()) {
            view.update(cx, |view, cx| view.watch(full, cx));
        }
    }

    /// Turn the refresh arrows until everything is there, always ending a whole turn.
    fn turn(&mut self, cx: &mut Context<Self>) {
        if self.spin.is_some() {
            return;
        }
        self.turns += 1;
        self.spin = Some(self.turns);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TURN).await;
                let again = this.update(cx, |this, cx| {
                    let page = this.active.and_then(|index| this.tabs[index].page.as_ref());
                    let busy = matches!(this.lists, Lists::Loading { .. })
                        || match page {
                            Some(Page::Issue(view)) => view.read(cx).loading(),
                            Some(Page::Repo(view)) => view.read(cx).loading(),
                            None => false,
                        };
                    this.turns += 1;
                    this.spin = busy.then_some(this.turns);
                    cx.notify();
                    busy
                });
                if !again.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    fn save(&mut self) {
        // Without a session there are no tabs on the screen, but the account still has some.
        if self.session.is_some() {
            self.settings.tabs = self.tabs.iter().map(|tab| tab.subject.clone()).collect();
            self.settings.active_tab = self.active;
        }
        self.settings.save();
    }

    /// Something the user wanted did not work. Whether the server is there at all is for the polls
    /// to say.
    fn failed(&mut self, error: &anyhow::Error, window: &mut Window, cx: &mut Context<Self>) {
        if error.is::<SignedOut>() {
            self.show_login(Some(error.to_string().into()), window, cx);
        } else {
            let what = t("Als gelesen markieren ging nicht.", "Marking as read failed.");
            self.say(format!("{what} {error:#}"), true, cx);
        }
    }

    /// The unread ones, and the newest of all kinds when the inbox shows the read ones too.
    fn fetch_notifications(&mut self, cx: &mut Context<Self>) -> Option<Task<Fetched>> {
        let client = self.session.as_ref()?.client.clone();
        let read_too = !self.settings.unread_only;
        self.polls_started += 1;
        let number = self.polls_started;
        Some(cx.background_executor().spawn(async move {
            let unread = client.notifications(false);
            let recent = read_too.then(|| client.notifications(true).ok()).flatten();
            Fetched { number, unread, recent }
        }))
    }

    fn poll_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(job) = self.fetch_notifications(cx) else { return };
        let Some(client) = self.session.as_ref().map(|session| session.client.clone()) else { return };
        cx.spawn_in(window, async move |this, cx| {
            let fetched = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.is_open(&client) {
                    this.polled(fetched, window, cx);
                }
            });
        })
        .detach();
    }

    fn polled(&mut self, fetched: Fetched, window: &mut Window, cx: &mut Context<Self>) {
        let Fetched { number, unread, mut recent } = fetched;
        if number < self.newest_poll {
            return;
        }
        self.newest_poll = number;
        let mut list = match unread {
            Ok(list) => list,
            Err(error) if error.is::<SignedOut>() => {
                return self.show_login(Some(error.to_string().into()), window, cx);
            }
            Err(error) => {
                self.offline = Some(format!("{error:#}").into());
                return cx.notify();
            }
        };
        self.offline = None;
        let stamps: HashMap<i64, String> = list.iter().map(|item| (item.id, item.stamp())).collect();
        // The first run only remembers, it does not announce everything at once.
        let fresh: Vec<Notification> = match &self.settings.seen {
            None => Vec::new(),
            Some(seen) => list
                .iter()
                .filter(|item| item.unread && seen.get(&item.id) != stamps.get(&item.id))
                .cloned()
                .collect(),
        };
        if self.settings.seen.as_ref() != Some(&stamps) {
            self.settings.seen = Some(stamps);
            self.settings.save();
        }
        keep_marked(&mut self.marked, &mut list, recent.iter_mut().flatten());
        self.notifications = list;
        if let Some(recent) = recent {
            self.read = Some(merged(&self.notifications, recent));
        }
        self.fill_previews();

        // Somebody looking at the page already sees the news. Everybody else gets told.
        let watched =
            self.active.filter(|_| window.is_window_active()).map(|index| self.tabs[index].subject.clone());
        let mut announce = Vec::new();
        if !fresh.is_empty() {
            self.load_lists(cx);
        }
        for item in fresh {
            let Some(target) = item.target() else {
                announce.push(item);
                continue;
            };
            for tab in self.tabs.iter().filter(|tab| tab.subject.same(&target)) {
                if let Some(Page::Issue(view)) = &tab.page {
                    view.update(cx, |view, cx| view.refresh(cx));
                }
            }
            if watched.as_ref().is_some_and(|subject| subject.same(&target)) {
                self.mark_read(item.id, window, cx);
            } else {
                announce.push(item);
            }
        }
        self.fetch_previews(announce, window, cx);
        self.keep_listed(cx);
        cx.notify();
    }

    fn fill_previews(&mut self) {
        for item in self.notifications.iter_mut().chain(self.read.iter_mut().flatten()) {
            if item.preview.is_none() {
                item.preview = self.previews.get(&(item.id, item.stamp())).cloned();
            }
        }
    }

    /// Fetch the newest comments, then announce. A notification without its text helps nobody.
    fn fetch_previews(&mut self, announce: Vec<Notification>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = &self.session else { return };
        let (client, me) = (session.client.clone(), session.me.login.clone());
        let mut wanted = announce.clone();
        let mut taken: HashSet<i64> = announce.iter().map(|item| item.id).collect();
        wanted.extend(
            self.notifications
                .iter()
                .chain(self.read.iter().flatten())
                .filter(|item| item.preview.is_none() && taken.insert(item.id))
                .take(30)
                .cloned(),
        );
        if wanted.is_empty() {
            return;
        }
        let asked = client.clone();
        let job = cx.background_executor().spawn(async move {
            wanted
                .iter()
                .filter_map(|item| Some(((item.id, item.stamp()), asked.preview(item, &me)?)))
                .collect::<HashMap<_, _>>()
        });
        let clicked = self.clicked.clone();
        cx.spawn_in(window, async move |this, cx| {
            let previews = job.await;
            let _ = this.update_in(cx, |this, _, cx| {
                // Told in any case, somebody who has switched to another account meanwhile would miss it.
                for item in announce.iter().take(5) {
                    notify::show(
                        announcement(&client, item, previews.get(&(item.id, item.stamp()))),
                        clicked.clone(),
                    );
                }
                if announce.len() > 5 {
                    let title = format!(
                        "{} {}",
                        announce.len() - 5,
                        t("weitere neue Benachrichtigungen", "more new notifications")
                    );
                    let click = Errand {
                        link: instance::INBOX.into(),
                        account: client.key.clone(),
                        ..Errand::default()
                    };
                    notify::show(Announcement { click, title, body: String::new() }, clicked.clone());
                }
                if this.is_open(&client) {
                    this.previews.extend(previews);
                    this.fill_previews();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn issue_groups(client: &Client) -> anyhow::Result<Groups> {
        std::thread::scope(|scope| {
            let search = |filter: &'static str| scope.spawn(move || client.search(Kind::Issue, filter));
            [
                (t("Dir zugewiesen", "Assigned to you"), search("assigned")),
                (t("Von dir", "By you"), search("created")),
                (t("Du wurdest erwähnt", "You were mentioned"), search("mentioned")),
            ]
            .into_iter()
            .map(|(title, job)| {
                let issues = job.join().unwrap_or_else(|_| Err(anyhow::anyhow!("{title}")))?;
                Ok((title, issues))
            })
            .collect()
        })
    }

    fn set_pulls(&mut self, pulls: crate::api::Pulls) -> bool {
        self.commented = Arc::new(pulls.commented);
        let groups = vec![
            (t("Dein Review ist gefragt", "Your review is requested"), pulls.requested),
            (t("Von dir", "By you"), pulls.created),
            (t("Dir zugewiesen", "Assigned to you"), pulls.assigned),
            (t("Du bist beteiligt", "You're involved"), pulls.involved),
        ];
        if self.pulls.as_ref() == Some(&groups) && self.waiting == pulls.waiting {
            return false;
        }
        self.waiting = pulls.waiting;
        self.pulls = Some(groups);
        true
    }

    // Only search the visible section on the three-second clock. Reuse the last
    // repository scan for conversations that Forgejo cannot search by participant.
    fn refresh_section(&mut self, cx: &mut Context<Self>) {
        let loading = matches!(self.lists, Lists::Loading { .. });
        if self.live_lists.is_some() || loading || self.section == Section::Inbox {
            return;
        }
        let Some(session) = &self.session else { return };
        let section = self.section;
        let (client, me, talks) = (session.client.clone(), session.me.login.clone(), self.talks.clone());
        let commented = self.commented.clone();
        let job = cx.background_executor().spawn(async move {
            let mut error = None;
            let (pulls, issues, repos) = match section {
                Section::Pulls => (read(client.pulls(&me, &commented, &talks), &mut error), None, None),
                Section::Issues => (None, read(Self::issue_groups(&client), &mut error), None),
                Section::Repos => (None, None, read(client.repos(), &mut error)),
                Section::Inbox => unreachable!(),
            };
            (pulls, issues, repos, error)
        });
        self.live_lists = Some(cx.spawn(async move |this, cx| {
            let (pulls, issues, repos, error) = job.await;
            let _ = this.update(cx, |this, cx| {
                this.live_lists = None;
                if this.lists_error != error {
                    this.lists_error = error;
                    cx.notify();
                }
                let changed = pulls.is_some_and(|pulls| this.set_pulls(pulls));
                if changed
                    || issues.is_some() && issues != this.issues
                    || repos.is_some() && repos != this.repos
                {
                    if issues.is_some() {
                        this.issues = issues;
                    }
                    if repos.is_some() {
                        this.repos = repos;
                    }
                    cx.notify();
                }
            });
        }));
    }

    fn load_lists(&mut self, cx: &mut Context<Self>) {
        // Starting over with every change would never come to an end on a slow server.
        if let Lists::Loading { again, .. } = &mut self.lists {
            *again = true;
            return;
        }
        let Some(session) = &self.session else { return };
        let (client, me, talks) = (session.client.clone(), session.me.login.clone(), self.talks.clone());
        self.live_lists = None;
        let job = cx.background_executor().spawn(async move {
            std::thread::scope(|scope| {
                let mut error = None;
                let issues = scope.spawn(|| Self::issue_groups(&client));
                let repos = read(client.repos(), &mut error);
                let commented = repos.as_deref().map(|repos| client.comment_candidates(repos));
                let pulls =
                    commented.as_deref().and_then(|items| read(client.pulls(&me, items, &talks), &mut error));
                let issues = issues.join().ok().and_then(|issues| read(issues, &mut error));
                (pulls, issues, repos, error)
            })
        });
        let task = cx.spawn(async move |this, cx| {
            let (pulls, issues, repos, error) = job.await;
            let _ = this.update(cx, |this, cx| {
                let done = std::mem::replace(&mut this.lists, Lists::Idle);
                if matches!(done, Lists::Loading { again: true, .. }) {
                    this.load_lists(cx);
                }
                this.lists_error = error;
                if let Some(pulls) = pulls {
                    this.set_pulls(pulls);
                }
                if issues.is_some() {
                    this.issues = issues;
                }
                if repos.is_some() {
                    this.repos = repos;
                }
                this.fill_previews();
                this.keep_listed(cx);
                cx.notify();
            });
        });
        self.lists = Lists::Loading { _task: task, again: false };
    }

    /// What a click on a notification or a second start of the app asked for.
    fn run_errand(&mut self, errand: Errand, window: &mut Window, cx: &mut Context<Self>) {
        if errand.link.is_empty() {
            return;
        }
        // It would take the place of a login that arrives in a moment. `start` goes on with it.
        if self.login.as_ref().is_some_and(|(login, _)| login.read(cx).is_storing()) {
            return self.errands.push(errand);
        }
        let accounts = self.settings.accounts();
        // A link from outside does not say whose it is. The open account comes first.
        let open = self.settings.account();
        let account = if errand.account.is_empty() && !open.is_some_and(|open| open.owns(&errand.link)) {
            accounts.iter().find(|account| account.owns(&errand.link)).map(|account| account.key.clone())
        } else {
            Some(errand.account.clone()).filter(|key| !key.is_empty())
        };
        if let Some(key) = account
            && self.settings.key.as_ref() != Some(&key)
        {
            if accounts.iter().any(|account| account.key == key) {
                self.errands.push(Errand { account: key.clone(), ..errand });
                self.switch(&key, window, cx);
            } else if errand.link != instance::INBOX {
                // Signed out since. The number of the notification means nothing to anybody else.
                self.open_link(&errand.link, window, cx);
            }
            return;
        }
        if self.session.is_none() {
            self.errands.push(errand);
            // Only the page for adding an account is in the way.
            if let Some(key) = self.settings.key.clone().filter(|key| self.clients.contains_key(key)) {
                self.switch(&key, window, cx);
            }
            return;
        }
        if errand.link == instance::INBOX {
            self.cover = Cover::None;
            self.section = Section::Inbox;
            self.focus_home(window, cx);
            cx.notify();
            return;
        }
        let target = self.session.as_ref().and_then(|session| session.client.parse_link(&errand.link));
        match target {
            // To the message the notification was about, even if there are newer ones by now.
            Some((mut subject, comment)) => {
                subject.title = subject.path();
                self.open(subject, comment.map_or(Jump::News, Jump::Comment), window, cx);
            }
            None => self.open_link(&errand.link, window, cx),
        }
        if errand.notification != 0 {
            self.mark_read(errand.notification, window, cx);
        }
    }

    fn open_notification(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let item =
            self.notifications.iter().chain(self.read.iter().flatten()).find(|item| item.id == id).cloned();
        let Some(item) = item else {
            // The collective notification, or one that was read elsewhere in the meantime.
            self.section = Section::Inbox;
            cx.notify();
            return;
        };
        match item.target() {
            Some(subject) => {
                let event = item.preview.as_ref().and_then(|preview| preview.event);
                self.open(subject, event.map_or(Jump::News, Jump::Comment), window, cx);
            }
            None => {
                let url = if item.subject.html_url.is_empty() {
                    self.session.as_ref().map(|s| format!("{}/{}", s.client.base, item.repository.full_name))
                } else {
                    Some(item.subject.html_url.clone())
                };
                if let Some(url) = url {
                    cx.open_url(&url);
                }
            }
        }
        if item.unread {
            self.mark_read(id, window, cx);
        }
    }

    fn mark_read(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = &self.session else { return };
        let client = session.client.clone();
        for item in self.read.iter_mut().flatten().filter(|item| item.id == id) {
            item.unread = false;
        }
        for item in self.notifications.iter().filter(|item| item.id == id) {
            self.marked.insert(id, item.stamp());
        }
        self.notifications.retain(|item| item.id != id);
        let asked = client.clone();
        let job = cx.background_executor().spawn(async move { asked.mark_read(id) });
        cx.spawn_in(window, async move |this, cx| {
            if let Err(error) = job.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    if this.is_open(&client) {
                        this.marked.remove(&id);
                        this.failed(&error, window, cx);
                        this.poll_now(window, cx);
                    }
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn mark_all_read(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = &self.session else { return };
        // Only what is on screen: something newer must not disappear unseen.
        let Some(until) = self.notifications.iter().map(|item| item.updated_at).max() else { return };
        let client = session.client.clone();
        let asked = client.clone();
        let job = cx.background_executor().spawn(async move { asked.mark_all_read(until) });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                _ if !this.is_open(&client) => {}
                Ok(()) => {
                    this.poll_now(window, cx);
                    this.load_lists(cx);
                }
                Err(error) => this.failed(&error, window, cx),
            });
        })
        .detach();
    }

    pub fn open(&mut self, subject: Subject, jump: Jump, window: &mut Window, cx: &mut Context<Self>) {
        // A repository tab was only the way here. The pull request takes its place.
        let way = self.active.filter(|index| {
            let from = &self.tabs[*index].subject;
            subject.number > 0 && from.number == 0 && from.repo.eq_ignore_ascii_case(&subject.repo)
        });
        if let Some(mut index) = self.tabs.iter().position(|tab| tab.subject.same(&subject)) {
            if let Some(way) = way {
                self.tabs.remove(way);
                index -= usize::from(way < index);
            }
            return self.activate(index, jump, window, cx);
        }
        if let Some(way) = way {
            self.tabs[way] = Tab::new(subject, cx);
            return self.activate(way, jump, window, cx);
        }
        let index = self.active.map_or(self.tabs.len(), |active| active + 1);
        self.tabs.insert(index, Tab::new(subject, cx));
        self.activate(index, jump, window, cx);
    }

    /// The open tab in the strip, or the section next to the list. Always something to be seen.
    fn focus_home(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.is_none() {
            return self.focus.focus(window, cx);
        }
        let tab = self.active.and_then(|index| self.tabs.get(index)).map(|tab| &tab.handle);
        tab.unwrap_or(&self.rail_items[self.section as usize]).focus(window, cx);
    }

    /// The buttons there are new, or back after another try. Nothing else can have the focus.
    fn enter_stuck(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.areas.stuck.has_focus(window, cx) {
            self.areas.stuck.enter(window, cx);
        }
    }

    /// On to the next part of the window. Long lists would be a long way otherwise.
    fn step_area(&self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if gpui_kit::base::active_focus_trap(window, cx).is_some() {
            return;
        }
        let areas = &self.areas;
        let mut all = vec![areas.title.clone(), areas.rail.clone(), areas.side.clone()];
        if let Some(index) = self.active {
            all.push(areas.strip.clone());
            match &self.tabs[index].page {
                Some(Page::Issue(view)) => all.extend(view.read(cx).areas()),
                Some(Page::Repo(view)) => all.extend(view.read(cx).areas()),
                None => {}
            }
        }
        let count = all.len() as isize;
        let now = all.iter().position(|area| area.has_focus(window, cx));
        let next = match (now, forward) {
            (Some(now), _) => (now as isize + if forward { 1 } else { -1 }).rem_euclid(count),
            (None, true) => 0,
            (None, false) => count - 1,
        };
        all[next as usize].enter(window, cx);
    }

    fn activate(&mut self, index: usize, mut jump: Jump, window: &mut Window, cx: &mut Context<Self>) {
        self.cover = Cover::None;
        // News in a tab: go there, and they count as read, however the tab was reached.
        let news = self.tabs.get(index).and_then(|tab| {
            let same = |item: &&Notification| item.target().is_some_and(|target| target.same(&tab.subject));
            self.notifications.iter().filter(|item| item.unread).find(same).cloned()
        });
        if let Some(item) = news {
            if jump == Jump::Default {
                jump = Jump::News;
            }
            self.mark_read(item.id, window, cx);
        }
        let (Some(session), Some(tab)) = (&self.session, self.tabs.get_mut(index)) else { return };
        if let (Some(Page::Issue(view)), true) = (&tab.page, jump != Jump::Default) {
            view.update(cx, |view, cx| view.jump_to(jump, cx));
        } else if let Some(Page::Issue(view)) = &tab.page {
            // It may have been a while since this tab was looked at.
            view.update(cx, |view, cx| view.watch(true, cx));
        } else if tab.page.is_none() {
            let (client, subject, me) =
                (session.client.clone(), tab.subject.clone(), session.me.login.clone());
            let ready = self.ready.iter().position(|ready| ready.subject.same(&subject));
            let sending = self.sending.iter().position(|(view, _)| view.read(cx).is_for(&client, &subject));
            if let Some((view, _)) = sending.map(|index| self.sending.remove(index)) {
                tab._events = Some(cx.subscribe_in(&view, window, Self::issue_event));
                view.update(cx, |view, cx| view.jump_to(jump, cx));
                tab.page = Some(Page::Issue(view));
            } else if let Some(ready) = ready.map(|index| self.ready.remove(index)) {
                match &ready.page {
                    Page::Issue(view) => {
                        tab._events = Some(cx.subscribe_in(view, window, Self::issue_event));
                        view.update(cx, |view, cx| {
                            view.wake(jump, cx);
                            view.restore_draft(window, cx);
                        });
                    }
                    Page::Repo(view) if ready.since.elapsed() > LIVE => {
                        view.update(cx, |view, cx| view.refresh(cx));
                    }
                    Page::Repo(_) => {}
                }
                tab.page = Some(ready.page);
            } else if subject.number == 0 {
                tab.page = Some(Page::Repo(cx.new(|cx| RepoView::new(client, subject.repo, cx))));
            } else {
                let view = cx.new(|cx| {
                    let mut view = IssueView::new(client, subject, me, jump, window, cx);
                    view.restore_draft(window, cx);
                    view
                });
                tab._events = Some(cx.subscribe_in(&view, window, Self::issue_event));
                tab.page = Some(Page::Issue(view));
            }
        }
        self.active = Some(index);
        self.tab_scroll.scroll_to_item(index);
        self.focus_home(window, cx);
        self.save();
        cx.notify();
    }

    fn issue_event(
        &mut self,
        view: &Entity<IssueView>,
        event: &IssueEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            IssueEvent::Preview(image) => {
                let viewer = cx.new(|cx| {
                    Viewer::from_picture(super::viewer::Picture::Preview(image.clone()), window, cx)
                });
                self.show_viewer(viewer, cx);
            }
            IssueEvent::Subject(subject) => {
                let tab = self
                    .tabs
                    .iter_mut()
                    .find(|tab| matches!(&tab.page, Some(Page::Issue(page)) if page == view));
                if let Some(tab) = tab
                    && tab.subject != *subject
                {
                    tab.subject = subject.clone();
                    self.save();
                    cx.notify();
                }
            }
            IssueEvent::SignedOut => self.show_login(Some(SignedOut.to_string().into()), window, cx),
            IssueEvent::Changed => self.load_lists(cx),
            IssueEvent::Answered => {}
        }
    }

    /// The tab is gone. What was written in it and not sent is there when it is opened again.
    fn keep_draft(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        let Tab { subject, page: Some(Page::Issue(view)), .. } = tab else { return };
        if !view.read(cx).sends() {
            return view.update(cx, |view, cx| view.keep_draft(cx));
        }
        let events = cx.subscribe_in(&view, window, move |this, view, event, _, cx| match event {
            IssueEvent::Changed => this.load_lists(cx),
            IssueEvent::Answered => {
                this.sending.retain(|(other, _)| other != view);
                view.update(cx, |view, cx| view.keep_draft(cx));
                if let Some(error) = view.read(cx).send_error() {
                    this.say(format!("{}#{}: {error}", subject.repo, subject.number), true, cx);
                }
            }
            _ => {}
        });
        self.sending.push((view, events));
    }

    fn close(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.tabs.len() {
            return;
        }
        self.cover = Cover::None;
        let tab = self.tabs.remove(index);
        self.closed.push(tab.subject.clone());
        self.keep_draft(tab, window, cx);
        self.active = match self.active {
            Some(active) if active > index => Some(active - 1),
            Some(active) if active == index => {
                (!self.tabs.is_empty()).then(|| index.min(self.tabs.len() - 1))
            }
            other => other,
        };
        match self.active {
            Some(active) => self.activate(active, Jump::Default, window, cx),
            None => {
                self.focus_home(window, cx);
                self.save();
                cx.notify();
            }
        }
    }

    fn step(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(active) = self.active {
            let next = (active as isize + by).rem_euclid(self.tabs.len() as isize);
            self.activate(next as usize, Jump::Default, window, cx);
        }
    }

    fn show_viewer(&mut self, viewer: Entity<Viewer>, cx: &mut Context<Self>) {
        let events = cx.subscribe(&viewer, |this, _, _: &DismissEvent, cx| {
            this.cover = Cover::None;
            cx.notify();
        });
        self.cover = Cover::Viewer { view: viewer, _events: events };
        cx.notify();
    }

    fn toggle_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Cover::Settings { view: preferences, .. } = &self.cover {
            return preferences.clone().update(cx, |preferences, cx| preferences.close(window, cx));
        }
        if self.session.is_none() {
            return;
        }
        // Gives the focus back first, so that the settings can do the same later.
        match self.cover {
            Cover::Palette(_) => self.toggle_palette(window, cx),
            Cover::Viewer { .. } => self.focus_home(window, cx),
            _ => {}
        }
        let review = self.settings.review;
        let preferences = cx.new(|cx| Preferences::new(review, window, cx));
        let events = [
            cx.subscribe(&preferences, |this, _, Changed(review): &Changed, cx| {
                this.settings.review = *review;
                this.settings.save();
                cx.set_global(*review);
                this.ready.clear();
                for tab in &this.tabs {
                    if let Some(Page::Issue(view)) = &tab.page {
                        view.update(cx, |view, cx| view.review_changed(cx));
                    }
                }
            }),
            cx.subscribe(&preferences, |this, _, _: &DismissEvent, cx| {
                this.cover = Cover::None;
                cx.notify();
            }),
        ];
        self.cover = Cover::Settings { view: preferences, _events: events };
        cx.notify();
    }

    pub fn open_link(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (embedded, src) = match (url.strip_prefix(IMAGE_LINK), url.strip_prefix(VIDEO_LINK)) {
            (Some(src), _) => (Some(Media::Image), src),
            (_, Some(src)) => (Some(Media::Video), src),
            _ => (None, url),
        };
        if src.starts_with("https://") || src.starts_with("http://") {
            let client = self.session.as_ref().map(|session| session.client.clone());
            let page = self.active.and_then(|index| self.tabs[index].page.as_ref());
            let media = embedded
                .or_else(|| match page {
                    Some(Page::Issue(view)) => view.read(cx).attached(src),
                    _ => None,
                })
                .or_else(|| {
                    media_name(src)
                        .filter(|_| !client.as_ref().is_some_and(|client| client.is_file_page(src)))
                });
            if let Some(media) = media {
                return self.view_media(media, src, window, cx);
            }
            if let Some(client) = client.filter(|client| client.is_attachment(src)) {
                return self.look_up(client, src.to_owned(), window, cx);
            }
        }
        let target = self.session.as_ref().and_then(|session| session.client.parse_link(url));
        match target {
            Some((mut subject, comment)) => {
                subject.title = subject.path();
                self.open(subject, comment.map_or(Jump::Default, Jump::Comment), window, cx);
            }
            // Comments are written by other people: hand over web and mail links, nothing else.
            None if ["https://", "http://", "mailto:"].iter().any(|scheme| url.starts_with(scheme)) => {
                cx.open_url(url)
            }
            None => {}
        }
    }

    fn view_media(&mut self, media: Media, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        let viewer = match (media, &self.session) {
            (Media::Video, Some(session)) => {
                let client = session.client.clone();
                cx.new(|cx| Viewer::video(client, url, window, cx))
            }
            _ => cx.new(|cx| Viewer::new(url, window, cx)),
        };
        self.show_viewer(viewer, cx);
    }

    /// The server does not name the attachments of comments in a conversation, so it has to be asked
    /// what this one is.
    fn look_up(&mut self, client: Arc<Client>, url: String, window: &mut Window, cx: &mut Context<Self>) {
        let job = cx.background_executor().spawn({
            let url = url.clone();
            async move { client.media(&url) }
        });
        self.cover = Cover::LookingUp {
            _task: cx.spawn_in(window, async move |this, cx| {
                let media = job.await;
                let _ = this.update_in(cx, |this, window, cx| match media {
                    Ok(Some(media)) => this.view_media(media, &url, window, cx),
                    _ => {
                        this.cover = Cover::None;
                        cx.open_url(&url)
                    }
                });
            }),
        };
    }

    fn url(&self, spot: &Spot) -> Option<String> {
        self.session.as_ref().map(|session| format!("{}/{}", session.client.base, spot.path()))
    }

    fn say(&mut self, text: impl Into<SharedString>, error: bool, cx: &mut Context<Self>) {
        self.notice = Some((text.into(), error));
        let time = Duration::from_secs(if error { 15 } else { 5 });
        self.notice_end = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(time).await;
            let _ = this.update(cx, |this, cx| {
                this.notice = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Opens a draft in T3 Code, or with `run` a thread that starts right away.
    fn hand_over(&mut self, mut spot: Spot, run: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(url), Some(session)) = (self.url(&spot), &self.session) else { return };
        if self.handing_over.iter().any(|other| other.same(&spot)) {
            return;
        }
        let subject = &mut spot.subject;
        if subject.title.is_empty() {
            subject.title = subject.path();
        }
        let client = session.client.clone();
        let server = client.base.clone();
        let chosen = self
            .settings
            .folders
            .get(&store::folder_key(&server, &subject.repo))
            .filter(|folder| folder.is_dir())
            .cloned();
        self.handing_over.push(spot.clone());
        self.say(t("T3 Code wird geöffnet…", "Opening T3 Code…"), false, cx);
        let job = cx.background_executor().spawn({
            let spot = spot.clone();
            async move {
                let subject = &spot.subject;
                let folder = chosen.or_else(|| t3::find_folder(&subject.repo, &server));
                let folder = folder.as_deref();
                if !run {
                    return Ok(Some(t3::draft(&t3::question(&spot, &url, folder), folder)));
                }
                // Working needs the code. Without a clone the user is asked where it is.
                let Some(folder) = folder else { return Ok(None) };
                let title = format!("{}#{}: {}", subject.repo, subject.number, subject.title);
                t3::start(&t3::order(&spot, &url, Some(folder)), folder, &title).map(Some)
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result: anyhow::Result<Option<String>> = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.handing_over.retain(|other| !other.same(&spot));
                match result {
                    Ok(Some(link)) => {
                        cx.open_url(&link);
                        focus_window("class:com.t3tools.T3Code".into(), cx);
                        let text = if run {
                            t("Der Agent arbeitet in T3 Code.", "The agent is working in T3 Code.")
                        } else {
                            t("Der Entwurf liegt in T3 Code.", "The draft is in T3 Code.")
                        };
                        this.say(text, false, cx);
                    }
                    Ok(None) if this.is_open(&client) => this.pick_folder(spot, true, window, cx),
                    Ok(None) => {}
                    Err(error) => this.say(format!("{error:#}"), true, cx),
                }
            });
        })
        .detach();
    }

    /// `then_run` goes on with "Do in T3 Code" once a folder is chosen.
    fn pick_folder(&mut self, spot: Spot, then_run: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.session.as_ref().map(|session| session.client.clone()) else { return };
        let question = format!("{} {}", t("Lokaler Klon von", "Local clone of"), spot.subject.repo);
        self.say(question.clone(), false, cx);
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(question.into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let picked = picked.await;
            let _ = this.update_in(cx, |this, window, cx| match picked {
                Ok(Ok(Some(folders))) => {
                    let Some(folder) = folders.into_iter().next() else { return };
                    this.say(format!("{}: {}", spot.subject.repo, folder.display()), false, cx);
                    this.settings.folders.insert(store::folder_key(&client.base, &spot.subject.repo), folder);
                    this.save();
                    if then_run && this.is_open(&client) {
                        this.hand_over(spot, true, window, cx);
                    }
                }
                Ok(Err(error)) => this.say(format!("{error:#}"), true, cx),
                _ => {}
            });
        })
        .detach();
    }

    /// Out of the inbox until somebody says something new.
    fn put_aside(&mut self, subject: &Subject, window: &mut Window, cx: &mut Context<Self>) {
        for item in self.waiting.iter().filter(|item| item.issue.subject("").same(subject)) {
            self.settings.hidden.insert(subject.path(), item.stamp());
        }
        let read: Vec<i64> = self
            .notifications
            .iter()
            .filter(|item| item.target().is_some_and(|target| target.same(subject)))
            .map(|item| item.id)
            .collect();
        for id in read {
            self.mark_read(id, window, cx);
        }
        self.save();
        cx.notify();
    }

    pub fn act(&mut self, action: &dyn Action, window: &mut Window, cx: &mut Context<Self>) {
        let any = action.as_any();
        if any.is::<Quit>() {
            return cx.quit();
        }
        if self.session.is_none() {
            return;
        }
        if let Some(Prepare(subject)) = any.downcast_ref() {
            return self.prepare(subject, window, cx);
        }
        let previous_section = self.section;
        if let Some(OpenLink(url)) = any.downcast_ref() {
            self.open_link(url, window, cx);
        } else if let Some(OpenSubject(subject)) = any.downcast_ref() {
            self.open(subject.clone(), Jump::Default, window, cx);
        } else if let Some(AskT3(spot)) = any.downcast_ref() {
            self.hand_over(spot.clone(), false, window, cx);
        } else if let Some(RunT3(spot)) = any.downcast_ref() {
            self.hand_over(spot.clone(), true, window, cx);
        } else if let Some(PickFolder(subject)) = any.downcast_ref() {
            self.pick_folder(subject.into(), false, window, cx);
        } else if let Some(PutAside(subject)) = any.downcast_ref() {
            self.put_aside(subject, window, cx);
        } else if let Some(CopyLink(spot)) = any.downcast_ref() {
            if let Some(url) = self.url(spot) {
                cx.write_to_clipboard(ClipboardItem::new_string(url));
                self.say(t("Link kopiert", "Link copied"), false, cx);
            }
        } else if let Some(CopyText(text)) = any.downcast_ref() {
            cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
            self.say(t("Text kopiert", "Text copied"), false, cx);
        } else if let Some(OpenWeb(spot)) = any.downcast_ref() {
            if let Some(url) = self.url(spot) {
                cx.open_url(&url);
            }
        } else if let Some(GoToTab(index)) = any.downcast_ref() {
            self.activate(*index, Jump::Default, window, cx);
        } else if any.is::<TogglePalette>() {
            self.toggle_palette(window, cx);
        } else if any.is::<NextArea>() {
            self.step_area(true, window, cx);
        } else if any.is::<PreviousArea>() {
            self.step_area(false, window, cx);
        } else if any.is::<PaletteUp>() {
            self.palette_step(-1, window, cx);
        } else if any.is::<PaletteDown>() {
            self.palette_step(1, window, cx);
        } else if any.is::<CloseTab>() {
            if let Some(active) = self.active {
                self.close(active, window, cx);
            }
        } else if any.is::<ReopenTab>() {
            if let Some(subject) = self.closed.pop() {
                self.open(subject, Jump::Default, window, cx);
            }
        } else if any.is::<NextTab>() {
            self.step(1, window, cx);
        } else if any.is::<PreviousTab>() {
            self.step(-1, window, cx);
        } else if any.is::<Refresh>() {
            self.refresh(window, cx);
        } else if any.is::<ShowInbox>() {
            self.section = Section::Inbox;
        } else if any.is::<ShowPulls>() {
            self.section = Section::Pulls;
        } else if any.is::<ShowIssues>() {
            self.section = Section::Issues;
        } else if any.is::<ShowRepos>() {
            self.section = Section::Repos;
        } else if any.is::<ToggleTheme>() {
            self.settings.light = !self.settings.light;
            theme::apply(!self.settings.light, cx);
            for tab in &self.tabs {
                if let Some(Page::Issue(view)) = &tab.page {
                    view.update(cx, |view, cx| view.theme_changed(cx));
                }
            }
            self.save();
        } else if any.is::<ToggleSettings>() {
            self.toggle_settings(window, cx);
        } else if any.is::<SignOut>() {
            self.sign_out(window, cx);
        } else if any.is::<AddAccount>() {
            self.show_login(None, window, cx);
        } else if let Some(SwitchAccount(key)) = any.downcast_ref() {
            self.switch(key, window, cx);
        }
        if self.section != previous_section {
            self.refresh_section(cx);
        }
        cx.notify();
    }

    /// Only the open account. The next one takes its place, if there is one.
    fn sign_out(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.end_session(window, cx);
        if let Some(key) = self.settings.key.clone() {
            Drafts::forget(&key, cx);
            self.sending.retain(|(view, _)| view.read(cx).account() != key);
            store::delete_tokens(&key);
            crate::history::forget(&key);
            self.clients.remove(&key);
        }
        self.settings.leave();
        self.settings.save();
        match self.settings.accounts().first() {
            Some(next) => {
                let (key, name) = (next.key.clone(), format!("{} · {}", next.me.login, next.host()));
                self.switch(&key, window, cx);
                self.say(
                    format!("{} {name}", t("Abgemeldet. Jetzt offen:", "Signed out. Now open:")),
                    false,
                    cx,
                );
            }
            None => {
                crate::history::forget_all();
                self.show_login(None, window, cx);
            }
        }
    }

    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.active.and_then(|index| self.tabs[index].page.as_ref()) {
            Some(Page::Issue(view)) => view.update(cx, |view, cx| view.refresh(cx)),
            Some(Page::Repo(view)) => view.update(cx, |view, cx| view.refresh(cx)),
            None => {}
        }
        self.load_lists(cx);
        self.turn(cx);
        self.poll_now(window, cx);
    }

    fn toggle_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let covered = match std::mem::replace(&mut self.cover, Cover::None) {
            Cover::Palette(palette) => {
                return match palette.before {
                    Some(before) => before.focus(window, cx),
                    None => self.focus_home(window, cx),
                };
            }
            Cover::None | Cover::LookingUp { .. } => false,
            Cover::Viewer { .. } | Cover::Settings { .. } => true,
        };
        // What had the focus in the viewer or the settings is gone now.
        let before = window.focused(cx).filter(|_| !covered);
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t(
                "PRs, Issues und Repos suchen",
                "Search pull requests, issues and repositories",
            ))
        });
        input.update(cx, |input, cx| input.focus(window, cx));
        let _events =
            cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => this.palette_search(cx),
                InputEvent::PressEnter { .. } => {
                    let items = this.palette_items(cx);
                    let Some(at) = this.cover.palette().map(|palette| palette.at(&items)) else {
                        return;
                    };
                    if let Some(subject) = items.into_iter().nth(at) {
                        this.pick(subject, window, cx);
                    }
                }
                _ => {}
            });
        self.cover = Cover::Palette(Palette {
            input,
            chosen: None,
            found: Vec::new(),
            scroll: ScrollHandle::new(),
            search: Search::Idle,
            before,
            area: Area::new(cx),
            _events,
        });
    }

    /// The address in the search field, if somebody pasted one of this server.
    fn pasted_link(&self, cx: &App) -> Option<(Subject, Option<i64>)> {
        let text = self.cover.palette()?.input.read(cx).value();
        self.session.as_ref()?.client.parse_link(text.trim())
    }

    fn pick(&mut self, subject: Subject, window: &mut Window, cx: &mut Context<Self>) {
        let comment = self.pasted_link(cx).and_then(|(_, comment)| comment);
        self.open(subject, comment.map_or(Jump::Default, Jump::Comment), window, cx);
    }

    fn palette_step(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.palette_items(cx);
        let count = items.len();
        if let Some(palette) = self.cover.palette_mut()
            && count > 0
        {
            let at = (palette.at(&items) as isize + by).rem_euclid(count as isize) as usize;
            palette.scroll.scroll_to_item(at);
            let next = &items[at];
            palette.chosen = Some(next.clone());
            self.prepare(next, window, cx);
        }
    }

    fn palette_search(&mut self, cx: &mut Context<Self>) {
        let (Some(palette), Some(session)) = (self.cover.palette_mut(), &self.session) else { return };
        palette.chosen = None;
        let text = palette.input.read(cx).value().trim().to_owned();
        cx.notify();
        if text.chars().count() < 2 {
            palette.found.clear();
            palette.search = Search::Idle;
            return;
        }
        let client = session.client.clone();
        palette.search = Search::Running {
            _task: cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(220)).await;
                let result = cx.background_executor().spawn(async move { client.search_text(&text) }).await;
                let _ = this.update(cx, |this, cx| {
                    let Some(palette) = this.cover.palette_mut() else { return };
                    (palette.found, palette.search) = match result {
                        Ok(found) => (found, Search::Done),
                        Err(error) => (Vec::new(), Search::Failed(format!("{error:#}").into())),
                    };
                    cx.notify();
                });
            }),
        };
    }

    /// What is already known comes first, then what the server found.
    fn palette_items(&self, cx: &App) -> Vec<Subject> {
        let Some(palette) = self.cover.palette() else { return Vec::new() };
        if let Some((mut subject, _)) = self.pasted_link(cx) {
            subject.title = subject.path();
            return vec![subject];
        }
        let query = palette.input.read(cx).value().to_lowercase();
        let words: Vec<&str> = query.split_whitespace().collect();
        let fits = |subject: &Subject| {
            let text = format!("{} #{} {}", subject.repo, subject.number, subject.title).to_lowercase();
            words.iter().all(|word| text.contains(word))
        };
        let groups = self.pulls.iter().chain(&self.issues).flatten();
        let known = self
            .tabs
            .iter()
            .map(|tab| tab.subject.clone())
            .chain(self.notifications.iter().filter_map(Notification::target))
            .chain(groups.flat_map(|(_, issues)| issues.iter().map(|issue| issue.subject(""))))
            .chain(self.repos.iter().flatten().map(repo_subject))
            .filter(fits);
        // Until the answer is there, those for the words before only count if they fit these too.
        let old = matches!(palette.search, Search::Running { .. });
        let found =
            palette.found.iter().map(|issue| issue.subject("")).filter(|subject| !old || fits(subject));
        let mut items: Vec<Subject> = Vec::new();
        for subject in known.chain(found) {
            if !items.iter().any(|item| item.same(&subject)) {
                items.push(subject);
            }
        }
        items.truncate(40);
        items
    }

    fn title_bar(&self, session: &Session, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let me = session.me.clone();
        let light = self.settings.light;
        let bar = TitleBar::new()
            .h(px(44.))
            .on_close_window(|_, _, cx| cx.quit())
            .child(
                h_flex()
                    .gap(px(10.))
                    // 12 + 210 + 420 + 210 fits the narrowest window, which is 860 wide.
                    .w(px(210.))
                    .child(icon("amboso").size(px(20.)).text_color(c(p().accent)))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Amboso"))
                    .when(self.offline.is_some(), |this| {
                        let reason = self.offline.clone().unwrap_or_default();
                        this.child(
                            meta(t("Keine Verbindung", "No connection"))
                                .id("offline")
                                .text_color(c(p().amber))
                                .tooltip(move |window, cx| {
                                    gpui_kit::component::tooltip::Tooltip::new(reason.clone())
                                        .build(window, cx)
                                }),
                        )
                    }),
            )
            .child(
                Press::new("search", t("Suchen", "Search"))
                    .w(px(420.))
                    .h(px(30.))
                    .pl(px(8.))
                    .pr(px(10.))
                    .gap(px(8.))
                    .rounded(px(6.))
                    .bg(c(p().surface))
                    .hover(|style| style.bg(c(p().row_hover)))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(icon("search"))
                    .child(div().flex_1().text_color(c(p().text_muted)).child(t("Suchen", "Search")))
                    .child(meta("Ctrl K"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_palette(window, cx);
                        cx.notify();
                    })),
            )
            .child(
                h_flex()
                    .w(px(210.))
                    .pr(px(12.))
                    .gap(px(6.))
                    .justify_end()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        Press::icon(
                            "theme",
                            if light { "moon" } else { "sun" },
                            if light { t("Dunkel", "Dark") } else { t("Hell", "Light") },
                        )
                        .on_click(|_, window, cx| window.dispatch_action(Box::new(ToggleTheme), cx)),
                    )
                    .child(
                        Press::icon("settings", "gear", t("Einstellungen", "Settings"))
                            .on_click(|_, window, cx| window.dispatch_action(Box::new(ToggleSettings), cx)),
                    )
                    .child(
                        Press::icon("sign-out", "sign-out", t("Abmelden", "Sign out"))
                            .on_click(|_, window, cx| window.dispatch_action(Box::new(SignOut), cx)),
                    )
                    .child(self.account_button(&me)),
            );
        self.areas.title.wrap(div().w_full().flex_none().child(bar))
    }

    /// Your picture. A click on it lists the accounts.
    fn account_button(&self, me: &User) -> impl IntoElement + use<> {
        let (accounts, open) = (self.settings.accounts(), self.settings.key.clone());
        Button::new("accounts")
            .ghost()
            .size(px(30.))
            // The usual padding of a button leaves only a strip of the picture.
            .p_0()
            .rounded(px(15.))
            .child(avatar(me, 26.))
            .tooltip(t("Konto wechseln", "Switch account"))
            .accessibility_label(t("Konto wechseln", "Switch account"))
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let menu = accounts.iter().fold(menu.min_w(px(240.)), |menu, account| {
                    let label = account.clone();
                    menu.item(
                        PopupMenuItem::element(move |_, _| account_label(&label).py(px(4.)))
                            .checked(open.as_ref() == Some(&account.key))
                            .action(Box::new(SwitchAccount(account.key.clone()))),
                    )
                });
                menu.separator().menu(t("Konto hinzufügen…", "Add account…"), Box::new(AddAccount))
            })
    }

    fn rail(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let unread = self
            .entries(&self.notifications)
            .iter()
            .filter(|entry| match entry {
                Entry::Title(..) => false,
                Entry::Waiting(..) => true,
                Entry::News(index) => self.notifications[*index].unread,
            })
            .count();
        let items = [
            (Section::Inbox, "inbox", t("Eingang", "Inbox"), unread),
            (Section::Pulls, "git-pull-request", "Pulls", 0),
            (Section::Issues, "issue-opened", "Issues", 0),
            (Section::Repos, "repo", "Repos", 0),
        ];
        let rail = v_flex().w(px(RAIL)).flex_none().px(px(6.)).gap(px(4.)).children(items.into_iter().map(
            |(section, name, label, count)| {
                let active = self.section == section;
                let color = c(if active { p().accent_text } else { p().text_muted });
                let name_of = match count {
                    0 => label.to_owned(),
                    count => format!("{label}, {count} {}", t("neu", "new")),
                };
                Press::new(name, name_of)
                    .track(&self.rail_items[section as usize])
                    .aria_selected(active)
                    .flex_col()
                    .relative()
                    .w_full()
                    .py(px(9.))
                    .gap(px(5.))
                    .rounded(px(8.))
                    .when(active, |this| this.bg(c(p().raised)))
                    .when(!active, |this| this.hover(|style| style.bg(c(p().surface))))
                    .child(icon(name).size(px(20.)).text_color(color))
                    .child(div().text_size(px(11.)).line_height(px(14.)).text_color(color).child(label))
                    .when(count > 0, |this| {
                        this.child(
                            div()
                                .absolute()
                                .top(px(3.))
                                // Grows away from the icon, so three digits do not hide it.
                                .left(px(31.))
                                .min_w(px(17.))
                                .h(px(17.))
                                .px(px(3.))
                                .rounded_full()
                                .bg(c(p().accent))
                                .text_color(c(p().on_accent))
                                .text_size(px(10.5))
                                .line_height(px(17.))
                                .text_center()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(if count > 99 { "99+".into() } else { count.to_string() }),
                        )
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.section = section;
                        this.refresh_section(cx);
                        cx.notify();
                    }))
            },
        ));
        self.areas.rail.wrap(rail)
    }

    fn side_width(&self, window: &Window) -> Pixels {
        let room = f32::from(window.viewport_size().width) - RAIL - MAIN_MIN;
        px(self.settings.side_width.unwrap_or(SIDE).min(room).max(SIDE_MIN))
    }

    /// The gap between list and tab. Drag it or move it with the arrow keys. A double click or the
    /// Enter key brings back the normal width.
    fn side_edge(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let width = f32::from(self.side_width(window));
        let widen = |by: f32| {
            move |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                this.settings.side_width = Some((width + by).clamp(SIDE_MIN, SIDE_MAX));
                this.save();
                cx.notify();
            }
        };
        let (wider, narrower) = (widen(20.), widen(-20.));
        Press::new("side-edge", t("Breite der Liste", "Width of the list"))
            .role(Role::Splitter)
            .aria_numeric_value(f64::from(width))
            .aria_min_numeric_value(f64::from(SIDE_MIN))
            .aria_max_numeric_value(f64::from(SIDE_MAX))
            .key_context("Arrows")
            .on_action(cx.listener(move |this, _: &RowDown, window, cx| wider(this, window, cx)))
            .on_action(cx.listener(move |this, _: &RowUp, window, cx| narrower(this, window, cx)))
            .rounded(px(3.))
            .group("side-edge")
            .w(px(6.))
            .h_full()
            .flex_none()
            .justify_center()
            .cursor_col_resize()
            .child(
                div()
                    .w(px(2.))
                    .h(px(48.))
                    .rounded_full()
                    .group_hover("side-edge", |style| style.bg(c(p().border_strong))),
            )
            .on_drag(SideEdge, |_, _, _, cx| cx.new(|_| Nothing))
            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                if event.click_count() == 2 || matches!(event, ClickEvent::Keyboard(_)) {
                    this.settings.side_width = None;
                    cx.notify();
                }
                this.save();
            }))
    }

    fn side(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let title = match self.section {
            Section::Inbox => t("Eingang", "Inbox"),
            Section::Pulls => "Pull Requests",
            Section::Issues => "Issues",
            Section::Repos => t("Repositorys", "Repositories"),
        };
        let me = self.session.as_ref().map_or("", |session| &session.me.login);
        let current = self.active.map(|index| self.tabs[index].subject.clone());
        let is_current = |subject: &Subject| current.as_ref().is_some_and(|current| current.same(subject));
        let body: Vec<AnyElement> = match self.section {
            Section::Inbox => Vec::new(),
            Section::Pulls => groups(self.pulls.as_ref(), &self.lists_error, me, &is_current),
            Section::Issues => groups(self.issues.as_ref(), &self.lists_error, me, &is_current),
            Section::Repos => match &self.repos {
                None => vec![list_placeholder(&self.lists_error)],
                Some(repos) if repos.is_empty() => {
                    vec![
                        empty(t("Du hast noch keine Repositorys.", "You have no repositories yet."))
                            .into_any_element(),
                    ]
                }
                Some(repos) => repos
                    .iter()
                    .map(|repo| {
                        let subject = repo_subject(repo);
                        let menu = subject.clone();
                        let open = repo.open_pr_counter;
                        let name = SharedString::from(repo.full_name.clone());
                        list_row(name.clone(), name, is_current(&subject))
                            .child(aim::subject(&subject))
                            .child(icon(if repo.private { "lock" } else { "repo" }).mt(px(2.)))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(div().truncate().child(repo.full_name.clone()))
                                    .when(!repo.description.is_empty(), |this| {
                                        this.child(meta_box().truncate().child(repo.description.clone()))
                                    }),
                            )
                            .when(open > 0, |this| {
                                this.child(
                                    h_flex()
                                        .gap(px(4.))
                                        .pt(px(2.))
                                        .child(icon("git-pull-request").size(px(14.)))
                                        .child(meta(open.to_string())),
                                )
                            })
                            .on_click(move |_, window, cx| {
                                window.dispatch_action(Box::new(OpenSubject(subject.clone())), cx);
                            })
                            .menu(move |this, _, _| subject_menu(this, &menu))
                            .into_any_element()
                    })
                    .collect(),
            },
        };
        let side = v_flex()
            .w(self.side_width(window))
            .flex_none()
            .h_full()
            .rounded(px(10.))
            .bg(c(p().surface))
            .overflow_hidden()
            .child(
                h_flex()
                    .flex_none()
                    .h(px(52.))
                    .pl(px(18.))
                    .pr(px(12.))
                    .gap(px(2.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(17.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .when(self.section == Section::Inbox, |this| {
                        let show_read = !self.settings.unread_only;
                        this.child(
                            Press::icon(
                                "show-read",
                                "eye",
                                if show_read {
                                    t("Nur ungelesene zeigen", "Show unread only")
                                } else {
                                    t("Gelesene auch zeigen", "Show read ones too")
                                },
                            )
                            .when(show_read, |this| this.bg(c(p().raised)))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.settings.unread_only = !this.settings.unread_only;
                                this.save();
                                this.read = None;
                                this.poll_now(window, cx);
                                cx.notify();
                            })),
                        )
                        .child(
                            Press::icon(
                                "read-all",
                                "check",
                                t("Alle als gelesen markieren", "Mark all as read"),
                            )
                            .on_click(cx.listener(|this, _, window, cx| this.mark_all_read(window, cx))),
                        )
                    })
                    .child(
                        Press::icon_box("refresh", t("Aktualisieren", "Refresh"))
                            .active(|style| style.bg(c(p().border_strong)))
                            .child(match self.spin {
                                Some(turn) => icon("sync")
                                    .with_animation(
                                        ("turn", turn),
                                        Animation::new(TURN).with_easing(ease_in_out),
                                        |arrows, done| {
                                            arrows
                                                .with_transformation(Transformation::rotate(percentage(done)))
                                        },
                                    )
                                    .into_any_element(),
                                None => icon("sync").into_any_element(),
                            })
                            .on_click(|_, window, cx| window.dispatch_action(Box::new(Refresh), cx)),
                    ),
            )
            .child(if self.section == Section::Inbox {
                div().flex_1().min_h_0().px(px(8.)).child(self.inbox(cx)).into_any_element()
            } else {
                // One scroll position per section.
                let rows = Scroller::new(("side", self.section as usize))
                    .size_full()
                    .px(px(8.))
                    .pb(px(8.))
                    .children(body);
                self.side_rows.rows(div().flex_1().min_h_0().child(rows)).into_any_element()
            });
        self.areas.side.wrap(side)
    }

    /// The unread ones alone until the read ones are there.
    fn inbox_items(&self) -> &[Notification] {
        match &self.read {
            Some(read) if !self.settings.unread_only => read,
            _ => &self.notifications,
        }
    }

    fn folded(&mut self, group: Group) -> &mut bool {
        match group {
            Group::Waiting => &mut self.settings.fold_waiting,
            Group::News => &mut self.settings.fold_news,
        }
    }

    /// Who waits for you comes first, then the rest of the news. Nothing is listed twice.
    fn entries(&self, items: &[Notification]) -> Vec<Entry> {
        let targets: Vec<Option<Subject>> = items.iter().map(Notification::target).collect();
        let mut waiting = Vec::new();
        let mut covered = Vec::new();
        for (index, item) in self.waiting.iter().enumerate() {
            let subject = item.issue.subject("");
            let news: Vec<usize> = (0..items.len())
                .filter(|index| targets[*index].as_ref().is_some_and(|target| target.same(&subject)))
                .collect();
            let unread = news.iter().any(|index| items[*index].unread);
            let aside = self.settings.hidden.get(&subject.path()) == Some(&item.stamp());
            if !aside {
                waiting.push(Entry::Waiting(index, unread));
                covered.extend(news);
            }
        }
        let news: Vec<Entry> =
            (0..items.len()).filter(|index| !covered.contains(index)).map(Entry::News).collect();
        let mut entries = Vec::new();
        for (group, mut rows) in [(Group::Waiting, waiting), (Group::News, news)] {
            if !rows.is_empty() {
                entries.push(Entry::Title(group, rows.len()));
                entries.append(&mut rows);
            }
        }
        entries
    }

    /// Only the visible rows are built. Somebody back from a holiday has hundreds.
    fn inbox(&self, cx: &mut Context<Self>) -> AnyElement {
        let items = self.inbox_items();
        let mut entries = self.entries(items);
        entries.retain(|entry| match entry {
            Entry::Title(..) => true,
            Entry::Waiting(..) => !self.settings.fold_waiting,
            Entry::News(_) => !self.settings.fold_news,
        });
        if entries.is_empty() {
            return empty(t("Nichts Neues.", "Nothing new.")).into_any_element();
        }
        let rows: Vec<String> = entries
            .iter()
            .map(|entry| match entry {
                Entry::Title(group, count) => format!("{} {count}", group.title()),
                Entry::Waiting(index, unread) => {
                    let item = &self.waiting[*index];
                    let subject = item.issue.subject("");
                    format!("{} {} {unread} {}", subject.path(), item.stamp(), subject.title)
                }
                Entry::News(index) => {
                    let item = &items[*index];
                    format!("{} {} {}", item.id, item.stamp(), item.preview.is_some())
                }
            })
            .collect();
        self.inbox_entries.replace(entries);
        if *self.inbox_rows.borrow() != rows {
            let before = self.inbox_list.logical_scroll_top();
            self.inbox_list.reset(rows.len());
            self.inbox_list.scroll_to(before);
            self.inbox_rows.replace(rows);
        }
        let rows = list(self.inbox_list.clone(), cx.processor(Self::inbox_row)).size_full();
        self.inbox_walk.wrap(true, div().size_full().child(rows)).into_any_element()
    }

    fn inbox_row(&mut self, index: usize, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let entry = self.inbox_entries.borrow().get(index).cloned();
        let row = match entry {
            Some(Entry::Title(group, count)) => self.group_head(index, group, count, cx),
            Some(Entry::Waiting(index, unread)) => self.waiting_row(index, unread, cx),
            Some(Entry::News(index)) => self.news_row(index, cx),
            None => div().into_any_element(),
        };
        self.inbox_walk.row(index, row)
    }

    /// Click to fold the group away, and again to get it back.
    fn group_head(&mut self, index: usize, group: Group, count: usize, cx: &mut Context<Self>) -> AnyElement {
        let folded = *self.folded(group);
        div()
            .pt(px(if index == 0 { 0. } else { 12. }))
            .pb(px(2.))
            .child(
                Press::new(("group", group as usize), format!("{}, {count}", group.title()))
                    .aria_expanded(!folded)
                    .w_full()
                    .gap(px(10.))
                    .px(px(10.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .hover(|style| style.bg(c(p().row_hover)))
                    // The margin makes it as wide as the icons of the rows, so the title is above their text.
                    .child(
                        icon(if folded { "chevron-right" } else { "chevron-down" }).size(px(12.)).mr(px(4.)),
                    )
                    .child(
                        meta(group.title()).flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(meta(count.to_string()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let folded = this.folded(group);
                        *folded = !*folded;
                        this.save();
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    fn is_active(&self, subject: &Subject) -> bool {
        self.active.is_some_and(|index| self.tabs[index].subject.same(subject))
    }

    fn waiting_row(&self, index: usize, unread: bool, cx: &mut Context<Self>) -> AnyElement {
        let Some(item) = self.waiting.get(index) else { return div().into_any_element() };
        let subject = item.issue.subject("");
        let me = self.session.as_ref().map_or("", |session| &session.me.login);
        // Your own words are not what this waits for.
        let last = item.last.as_ref().filter(|word| word.login != me);
        let says = last.map(|word| {
            let user =
                User { login: word.login.clone(), avatar_url: word.avatar_url.clone(), ..User::default() };
            (user, word.text.clone(), word.mention)
        });
        let note = item.review.then(|| t("Dein Review ist gefragt", "Your review is requested"));
        let jump = last.map_or(Jump::Default, |word| Jump::Comment(word.id));
        let (target, aside, menu) = (subject.clone(), subject.clone(), subject.clone());
        inbox_card(
            // Not its place, which changes with everything new.
            SharedString::from(format!("waiting-{}-{}", subject.repo, subject.number)),
            format!("#{} {}, {}", subject.number, subject.title, subject.repo),
            self.is_active(&subject),
            subject_icon(&subject),
            subject.repo.clone(),
            item.time(),
            numbered(subject.number, &subject.title),
            unread,
            note,
            says,
        )
        .child(aim::subject(&subject))
        .on_click(cx.listener(move |this, _, window, cx| this.open(target.clone(), jump, window, cx)))
        .on_mouse_down(
            MouseButton::Middle,
            cx.listener(move |this, _, window, cx| this.put_aside(&aside, window, cx)),
        )
        .menu(move |this, _, _| {
            subject_menu(this, &menu).separator().menu(
                t("Ausblenden, bis es etwas Neues gibt", "Hide until something new"),
                Box::new(PutAside(menu.clone())),
            )
        })
        .into_any_element()
    }

    fn news_row(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(item) = self.inbox_items().get(index) else {
            return div().into_any_element();
        };
        let id = item.id;
        let target = item.target();
        let mark = match &target {
            Some(subject) => subject_icon(subject),
            None if item.subject.kind == "Commit" => icon("git-commit"),
            None => icon("repo"),
        };
        let title = match &target {
            Some(subject) => numbered(subject.number, &subject.title),
            None => div().child(item.subject.title.clone()),
        };
        let says = item
            .preview
            .as_ref()
            .map(|preview| (preview.user.clone(), preview.text.clone(), preview.mention));
        let row = inbox_card(
            ("notification", id as usize),
            match &target {
                Some(subject) => format!("#{} {}, {}", subject.number, subject.title, subject.repo),
                None => format!("{}, {}", item.subject.title, item.repository.full_name),
            },
            target.as_ref().is_some_and(|target| self.is_active(target)),
            mark,
            item.repository.full_name.clone(),
            item.updated_at,
            title,
            item.unread,
            None,
            says,
        )
        .children(target.as_ref().map(aim::subject))
        .on_click(cx.listener(move |this, _, window, cx| this.open_notification(id, window, cx)))
        .on_mouse_down(
            MouseButton::Middle,
            cx.listener(move |this, _, window, cx| this.mark_read(id, window, cx)),
        );
        match target {
            Some(subject) => {
                // What the middle mouse button does without opening it.
                let (view, unread) = (cx.entity(), item.unread);
                row.menu(move |this, _, _| {
                    let view = view.clone();
                    subject_menu(this, &subject).when(unread, |menu| {
                        let label = t("Als gelesen markieren", "Mark as read");
                        menu.separator().item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                            view.update(cx, |this, cx| this.mark_read(id, window, cx));
                        }))
                    })
                })
                .into_any_element()
            }
            None => row.into_any_element(),
        }
    }

    fn tab_strip(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let shell = cx.entity();
        let room = super::ROOM.load(std::sync::atomic::Ordering::Relaxed) as f32;
        let titles = room / self.tabs.len().max(1) as f32 > TAB_TITLE;
        let strip = Scroller::row("tabs")
            .track(&self.tab_scroll)
            .size_full()
            .px(px(8.))
            .gap(px(2.))
            .border_b_1()
            .border_color(c(p().border))
            .children(self.tabs.iter().enumerate().map(|(index, tab)| {
                let active = self.active == Some(index);
                let subject = &tab.subject;
                // The number stands on its own, so it is still there when the tab gets narrow.
                let number = (subject.number > 0).then(|| format!("#{}", subject.number));
                let label = match (subject.number, subject.title.is_empty()) {
                    (0, _) | (_, true) => subject.repo.clone(),
                    _ => subject.title.clone(),
                };
                let news = self
                    .notifications
                    .iter()
                    .any(|item| item.unread && item.target().is_some_and(|target| target.same(subject)));
                let tip = SharedString::from(match subject.number {
                    0 => subject.repo.clone(),
                    number => format!("{} #{number}  {}", subject.repo, subject.title),
                });
                let shell = shell.clone();
                let menu_subject = subject.clone();
                let fill = if active { p().raised } else { p().row_hover };
                let close_label = format!("{}: {tip}", t("Schließen", "Close"));
                let press = Press::new(("tab", index), tip.clone())
                    .role(Role::Tab)
                    .aria_selected(active)
                    .track(&tab.handle)
                    .size_full()
                    .overflow_hidden()
                    .px(px(8.))
                    // The cross lies there.
                    .when(active, |this| this.pr(px(34.)))
                    .gap(px(6.))
                    .rounded(px(6.))
                    .text_color(c(if active { p().text } else { p().text_muted }))
                    .when(active, |this| this.bg(c(p().raised)))
                    .when(!active, |this| this.group_hover("tab", |style| style.bg(c(p().row_hover))))
                    .tip(tip)
                    .child(aim::subject(subject))
                    .child(subject_icon(subject))
                    .children(number.as_ref().map(|number| {
                        div()
                            .flex_none()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c(if active { p().text } else { p().text_soft }))
                            .child(number.clone())
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .when(titles || subject.number == 0, |this| this.child(label)),
                    )
                    .when(news, |this| {
                        this.child(div().size(px(7.)).flex_none().rounded_full().bg(c(p().accent)))
                    })
                    .on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.activate(index, Jump::Default, window, cx)
                        }),
                    )
                    .menu(move |menu, _, _| {
                        let item = |label, run: fn(&mut Shell, usize, &mut Window, &mut Context<Shell>)| {
                            let shell = shell.clone();
                            PopupMenuItem::new(label).on_click(move |_, window, cx| {
                                shell.update(cx, |shell, cx| run(shell, index, window, cx));
                            })
                        };
                        menu.item(item(t("Schließen", "Close"), Self::close))
                            .item(item(t("Andere schließen", "Close others"), |shell, index, window, cx| {
                                let keep = shell.tabs.remove(index);
                                shell.closed.extend(shell.tabs.drain(..).map(|tab| tab.subject));
                                shell.tabs.push(keep);
                                shell.activate(0, Jump::Default, window, cx);
                            }))
                            .separator()
                            .map(|menu| subject_menu(menu, &menu_subject))
                    });
                let close =
                    Press::icon_box(("close", index), close_label)
                        .absolute()
                        .top(px(5.))
                        .size(px(20.))
                        .rounded(px(4.))
                        .hover(|style| style.bg(c(p().border_strong)))
                        .child(icon("x").size(px(14.)))
                        // Takes no room in the others, it lies on top of the title.
                        .map(|this| {
                            if active {
                                this.right(px(8.))
                            } else {
                                this.right(px(5.)).bg(c(fill)).shy("tab")
                            }
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            // The tab is right behind it.
                            cx.stop_propagation();
                            this.close(index, window, cx);
                        }));
                div()
                    .group("tab")
                    .relative()
                    // Like in a browser: all tabs get narrower together, and only then they scroll.
                    .flex_basis(px(TAB))
                    .flex_shrink(1.)
                    .min_w(px(match &number {
                        // Icon, number, dot or cross.
                        Some(number) => 54. + 9. * number.len() as f32 + if active { 14. } else { 0. },
                        None => TAB_TITLE,
                    }))
                    .h(px(30.))
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |this, _, window, cx| this.close(index, window, cx)),
                    )
                    .child(press)
                    .child(close)
            }));
        self.areas.strip.wrap(div().flex_none().w_full().h(px(40.)).child(strip))
    }

    fn main(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let page = self.active.and_then(|index| self.tabs[index].page.as_ref());
        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .rounded(px(10.))
            .bg(c(p().surface))
            .overflow_hidden()
            .when(!self.tabs.is_empty(), |this| this.child(self.tab_strip(cx)))
            .child(div().flex_1().min_h_0().w_full().map(|this| match page {
                Some(Page::Issue(view)) => this.child(view.clone()),
                Some(Page::Repo(view)) => this.child(view.clone()),
                None => this.child(welcome()),
            }))
    }

    fn palette_view(&self, palette: &Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let items = self.palette_items(cx);
        let (none, at) = (items.is_empty(), palette.at(&items));
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .justify_center()
            .items_start()
            .pt(px(84.))
            .bg(black().opacity(0.45))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.toggle_palette(window, cx);
                    cx.notify();
                }),
            )
            .child(
                palette.area.trap(
                    v_flex()
                        .id("palette")
                        .key_context("Palette")
                        .w(px(620.))
                        .max_h(px(520.))
                        .rounded(px(10.))
                        .bg(c(p().popup))
                        .overflow_hidden()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex_none()
                                .p(px(8.))
                                .border_b_1()
                                .border_color(c(p().border_strong))
                                .child(Input::new(&palette.input).appearance(false).prefix(icon("search"))),
                        )
                        .child(
                            v_flex()
                                .id("results")
                                .flex_1()
                                .min_h_0()
                                .p(px(6.))
                                .overflow_y_scroll()
                                .track_scroll(&palette.scroll)
                                .when(none, |this| {
                                    this.children(
                                        match palette.search {
                                            Search::Idle => {
                                                Some(t("Tippe, um zu suchen.", "Type to search."))
                                            }
                                            Search::Running { .. } => Some(t("Sucht…", "Searching…")),
                                            Search::Done => Some(t("Nichts gefunden.", "Nothing found.")),
                                            Search::Failed(_) => None,
                                        }
                                        .map(empty),
                                    )
                                })
                                .children(items.into_iter().enumerate().map(|(index, subject)| {
                                    let place = match subject.number {
                                        0 => String::new(),
                                        number => format!("{} #{number}", subject.repo),
                                    };
                                    let title =
                                        if subject.number == 0 { &subject.repo } else { &subject.title };
                                    // The focus stays in the text field, the arrow keys choose.
                                    Press::new(index, format!("{title} {place}"))
                                        .role(Role::ListBoxOption)
                                        .aria_selected(index == at)
                                        .leave_focus()
                                        .relative()
                                        .flex_none()
                                        .h(px(36.))
                                        .px(px(10.))
                                        .gap(px(10.))
                                        .rounded(px(6.))
                                        .when(index == at, |this| this.bg(c(p().popup_hover)))
                                        .hover(|style| style.bg(c(p().popup_hover)))
                                        .child(aim::subject(&subject))
                                        .child(subject_icon(&subject))
                                        .child(div().flex_1().min_w_0().truncate().child(title.clone()))
                                        .child(meta(place).flex_none())
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.pick(subject.clone(), window, cx);
                                        }))
                                }))
                                // Below what is known without the server.
                                .children(match &palette.search {
                                    Search::Failed(error) => Some(error_line(error.clone()).p(px(10.))),
                                    _ => None,
                                }),
                        ),
                ),
            )
    }
}

/// One entry of the inbox: where and when, the title, and what was said last.
#[allow(clippy::too_many_arguments)]
fn inbox_card(
    id: impl Into<ElementId>,
    label: String,
    active: bool,
    mark: Svg,
    repo: String,
    time: chrono::DateTime<chrono::Utc>,
    title: Div,
    unread: bool,
    note: Option<&'static str>,
    says: Option<(User, String, bool)>,
) -> Press {
    let mention = says.as_ref().is_some_and(|(_, _, mention)| *mention);
    list_row(id, label, active).child(div().pt(px(2.)).child(mark)).child(
        v_flex()
            .flex_1()
            .min_w_0()
            .gap(px(2.))
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(meta_box().flex_1().min_w_0().truncate().child(repo))
                    .child(meta(ago(time)).flex_none()),
            )
            .child(
                title
                    .line_height(px(20.))
                    .line_clamp(2)
                    .text_ellipsis()
                    .text_color(c(if unread { p().text } else { p().text_soft }))
                    .when(unread, |this| this.font_weight(FontWeight::SEMIBOLD)),
            )
            .when_some(note, |this, note| this.child(meta(note)))
            .when_some(says, |this, (user, text, _)| {
                this.child(
                    h_flex().mt(px(2.)).gap(px(6.)).child(avatar(&user, 16.)).child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .text_color(c(p().text_muted))
                            .child(if text.is_empty() {
                                user.login.clone()
                            } else {
                                format!("{}: {text}", user.login)
                            }),
                    ),
                )
            })
            .when(mention, |this| this.child(mention_mark())),
    )
}

fn repo_subject(repo: &Repo) -> Subject {
    Subject { repo: repo.full_name.clone(), title: repo.full_name.clone(), ..Subject::default() }
}

struct Fetched {
    /// Which poll it was, counted from the start of the app.
    number: u64,
    unread: anyhow::Result<Vec<Notification>>,
    recent: Option<Vec<Notification>>,
}

/// Hides what was marked as read here and still comes back as unread, because the server had not
/// heard of it yet. Once it has, or if there is something newer in the same place, the server is right.
fn keep_marked<'a>(
    marked: &mut HashMap<i64, String>,
    unread: &mut Vec<Notification>,
    recent: impl Iterator<Item = &'a mut Notification>,
) {
    marked.retain(|id, stamp| unread.iter().any(|item| item.id == *id && item.stamp() == *stamp));
    unread.retain(|item| !marked.contains_key(&item.id));
    for item in recent.filter(|item| marked.contains_key(&item.id)) {
        item.unread = false;
    }
}

/// All unread ones, and the read ones among the newest, newest first. `recent` may be a moment
/// older or newer than `unread`, so what it calls unread does not count.
fn merged(unread: &[Notification], recent: Vec<Notification>) -> Vec<Notification> {
    let known: HashSet<i64> = unread.iter().map(|item| item.id).collect();
    let mut all = unread.to_vec();
    all.extend(recent.into_iter().filter(|item| !item.unread && !known.contains(&item.id)));
    all.sort_by_key(|item| std::cmp::Reverse(item.updated_at));
    all
}

fn announcement(client: &Client, item: &Notification, preview: Option<&Preview>) -> Announcement {
    let what = match item.subject.state.as_str() {
        _ if preview.is_some_and(|preview| preview.mention) => t("Erwähnt dich", "Mentions you"),
        "merged" => t("Gemergt", "Merged"),
        "closed" => t("Geschlossen", "Closed"),
        _ => t("Neu", "New"),
    };
    let target = item.target();
    let place = match &target {
        Some(subject) => format!("#{} {}", subject.number, subject.repo),
        None => item.repository.full_name.clone(),
    };
    let mut body = item.subject.title.clone();
    if let Some(preview) = preview.filter(|preview| !preview.text.is_empty()) {
        let short: String = preview.text.chars().take(140).collect();
        body.push_str(&format!("\n{}: {short}", preview.user.login));
    }
    let link = match target {
        Some(subject) => {
            let event = preview.and_then(|preview| preview.event);
            let message = event.map(|id| Message { id, ..Message::default() });
            format!("{}/{}", client.base, Spot { subject, message }.path())
        }
        // Commits and notices about repositories are web pages.
        None if item.subject.html_url.is_empty() => format!("{}/{}", client.base, item.repository.full_name),
        None => item.subject.html_url.clone(),
    };
    let click = Errand { link, notification: item.id, account: client.key.clone() };
    Announcement { click, title: format!("{what}: {place}"), body }
}

/// The value, or the first thing that went wrong.
fn read<T>(result: anyhow::Result<T>, error: &mut Option<SharedString>) -> Option<T> {
    result.map_err(|why| error.get_or_insert_with(|| format!("{why:#}").into()).clone()).ok()
}

/// In place of a list that was never read.
fn list_placeholder(error: &Option<SharedString>) -> AnyElement {
    match error {
        Some(error) => error_line(format!("{} {error}", t("Laden ging nicht.", "Loading failed.")))
            .px(px(10.))
            .into_any_element(),
        None => empty(t("Lädt…", "Loading…")).into_any_element(),
    }
}

fn groups(
    groups: Option<&Groups>,
    error: &Option<SharedString>,
    me: &str,
    is_current: &dyn Fn(&Subject) -> bool,
) -> Vec<AnyElement> {
    let Some(groups) = groups else { return vec![list_placeholder(error)] };
    if groups.iter().all(|(_, issues)| issues.is_empty()) {
        return vec![empty(t("Gerade ist nichts offen.", "Nothing is open right now.")).into_any_element()];
    }
    groups
        .iter()
        .filter(|(_, issues)| !issues.is_empty())
        .enumerate()
        .map(|(group, (title, issues))| {
            v_flex()
                .when(group > 0, |this| this.mt(px(18.)))
                .child(meta(*title).px(px(10.)).pb(px(6.)).font_weight(FontWeight::SEMIBOLD))
                .children(issues.iter().map(|issue| {
                    let subject = issue.subject("");
                    let active = is_current(&subject);
                    let id = SharedString::from(format!("{group}-{}-{}", subject.repo, subject.number));
                    issue_row(id, issue, "", true, me, active)
                }))
                .into_any_element()
        })
        .collect()
}

fn welcome() -> impl IntoElement {
    let key = |keys: &'static str, what: &'static str| {
        h_flex().gap(px(16.)).child(meta(keys).w(px(110.)).text_color(c(p().text))).child(meta(what))
    };
    div().size_full().flex().items_center().justify_center().child(
        v_flex()
            .gap(px(10.))
            .child(div().pb(px(6.)).text_color(c(p().text_soft)).child(t("Kein Tab offen", "No tab open")))
            .child(key("Ctrl K", t("Suchen und öffnen", "Search and open")))
            .child(key("Ctrl Tab", t("Nächster Tab", "Next tab")))
            .child(key("Ctrl 1 … 9", t("Direkt zu einem Tab", "Straight to a tab")))
            .child(key("Ctrl W", t("Tab schließen", "Close tab")))
            .child(key("Ctrl Shift T", t("Tab zurückholen", "Bring a tab back")))
            .child(key("Alt 1 … 4", t("Eingang, Pulls, Issues, Repos", "Inbox, pulls, issues, repos")))
            .child(key("F6", t("Nächster Bereich im Fenster", "Next part of the window")))
            .child(key(
                "Shift F10",
                t("Menü wie mit der rechten Maustaste", "Menu of the right mouse button"),
            )),
    )
}

/// Bring the window to the front. Hyprland ignores the usual request from a background app
/// unless `focus_on_activate` is set, so it is asked directly as well.
fn raise(window: &mut Window, cx: &mut Context<Shell>) {
    window.activate_window();
    focus_window(format!("pid:{}", std::process::id()), cx);
}

/// `rule` picks the window the way Hyprland does. Does nothing elsewhere.
fn focus_window(rule: String, cx: &mut Context<Shell>) {
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_none() {
        return;
    }
    cx.background_executor()
        .spawn(async move {
            // Hyprland speaks Lua since 0.55, older ones know the plain words.
            let lua = format!("hl.dsp.focus({{ window = \"{rule}\" }})");
            let plain = format!("focuswindow {rule}");
            for dispatch in [vec![lua.as_str()], plain.split(' ').collect()] {
                let done = std::process::Command::new("hyprctl").arg("dispatch").args(dispatch).output();
                if done.is_ok_and(|out| out.stdout.trim_ascii() == b"ok") {
                    break;
                }
            }
        })
        .detach();
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        aim::clear();
        let base = v_flex()
            .size_full()
            .track_focus(&self.focus)
            .bg(c(p().background))
            .text_color(c(p().text))
            .text_size(px(14.))
            .line_height(px(21.))
            .font_family(theme::UI_FONT);
        if let Some((login, _)) = &self.login {
            return base.child(TitleBar::new().on_close_window(|_, _, cx| cx.quit())).child(login.clone());
        }
        let Some(session) = &self.session else {
            let locked = match &self.resume {
                Resume::Unreadable(error) => Some(error.clone()),
                _ => None,
            };
            return base.child(TitleBar::new().on_close_window(|_, _, cx| cx.quit())).child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(match locked.as_ref().or(self.offline.as_ref()) {
                    Some(error) => v_flex()
                        .w(px(420.))
                        .gap(px(12.))
                        .child(error_line(error.clone()))
                        .child(meta(if locked.is_some() {
                            t(
                                "Du wurdest nicht abgemeldet. Ist der Schlüsselbund gesperrt, entsperre ihn.",
                                "You have not been signed out. If the keyring is locked, unlock it.",
                            )
                        } else {
                            t(
                                "Amboso versucht es alle 10 Sekunden noch einmal.",
                                "Amboso tries again every 10 seconds.",
                            )
                        }))
                        .child(
                            self.areas.stuck.wrap(
                                h_flex()
                                    .gap(px(8.))
                                    .when(locked.is_some(), |this| {
                                        this.child(
                                            Button::new("read-again")
                                                .primary()
                                                .h(px(28.))
                                                .px(px(12.))
                                                .label(t("Nochmal versuchen", "Try again"))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.resume(window, cx);
                                                    cx.notify();
                                                })),
                                        )
                                    })
                                    .child(
                                        Button::new("other-server")
                                            .h(px(28.))
                                            .px(px(12.))
                                            .label(t("Anders anmelden", "Sign in differently"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.show_login(None, window, cx)
                                            })),
                                    ),
                            ),
                        ),
                    None => empty(t("Verbinde…", "Connecting…")),
                }),
            );
        };
        let room = window.viewport_size().width - self.side_width(window) - px(RAIL + 12.);
        super::ROOM.store(f32::from(room).max(0.) as u32, std::sync::atomic::Ordering::Relaxed);
        base.child(self.title_bar(session, cx))
            .child(
                h_flex()
                    .items_start()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .pr(px(6.))
                    .pb(px(6.))
                    .on_drag_move(cx.listener(|this, event: &DragMoveEvent<SideEdge>, _, cx| {
                        let left = event.event.position.x - event.bounds.left();
                        // The pointer holds the middle of the gap.
                        this.settings.side_width =
                            Some((f32::from(left) - RAIL - 3.).clamp(SIDE_MIN, SIDE_MAX));
                        cx.notify();
                    }))
                    .on_drop(cx.listener(|this, _: &SideEdge, _, _| this.save()))
                    .child(self.rail(cx))
                    .child(self.side(window, cx))
                    .child(self.side_edge(window, cx))
                    .child(self.main(cx)),
            )
            .children((!matches!(self.cover, Cover::None | Cover::LookingUp { .. })).then(aim::cover))
            .children(self.cover.palette().map(|palette| self.palette_view(palette, cx)))
            .children(self.notice.clone().map(|(text, error)| {
                div().absolute().bottom(px(76.)).left_0().right_0().flex().justify_center().child(
                    // A button, because a click puts it away.
                    Press::new("notice", text.clone())
                        .occlude()
                        .max_w(px(560.))
                        .px(px(14.))
                        .py(px(9.))
                        .rounded(px(8.))
                        .bg(c(p().popup))
                        .border_1()
                        .border_color(c(p().border_strong))
                        .map(|this| if error { this.child(error_line(text)) } else { this.child(text) })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.notice = None;
                            cx.notify();
                        })),
                )
            }))
            .map(|this| match &self.cover {
                Cover::Settings { view: preferences, .. } => this.child(preferences.clone()),
                Cover::Viewer { view: viewer, .. } => this.child(viewer.clone()),
                _ => this,
            })
            .child(aim::watch())
    }
}

#[cfg(test)]
mod tests {
    use super::{Notification, Preview, announcement, keep_marked, merged};
    use crate::api::{Client, Kind, Tokens, User};

    fn item(id: i64, minute: u32, unread: bool, kind: &str) -> Notification {
        serde_json::from_value(serde_json::json!({
            "id": id, "unread": unread, "updated_at": format!("2026-12-27T20:{minute:02}:00Z"),
            "repository": { "full_name": "o/r" },
            "subject": { "type": kind, "title": "T", "url": format!("https://x/api/v1/repos/o/r/issues/{id}") },
        }))
        .unwrap()
    }

    #[test]
    fn a_notification_link_leads_back_to_its_message() {
        for base in ["https://x.org", "https://x.org/git"] {
            let tokens = Tokens { access: "x".into(), refresh: String::new(), expires: None };
            let client = Client::new(base.into(), base.into(), tokens);
            for (kind, expected) in [("Pull", Kind::Pull), ("Issue", Kind::Issue)] {
                for event in [None, Some(77)] {
                    let user = User::default();
                    let preview = Preview { user, text: String::new(), event, mention: false };
                    let click = announcement(&client, &item(3, 1, true, kind), Some(&preview)).click;
                    let (subject, comment) = client.parse_link(&click.link).unwrap();
                    assert_eq!((subject.repo.as_str(), subject.number, subject.kind), ("o/r", 3, expected));
                    assert_eq!((comment, click.notification), (event, 3));
                }
            }
        }
    }

    #[test]
    fn read_and_unread_are_listed_once_and_newest_first() {
        let unread = [item(1, 30, true, "Pull"), item(2, 10, true, "Pull")];
        // 2 was answered since, 4 was read elsewhere after the unread ones came.
        let recent = vec![item(3, 20, false, "Pull"), item(2, 10, false, "Pull"), item(4, 40, true, "Pull")];
        let ids: Vec<(i64, bool)> = merged(&unread, recent).iter().map(|i| (i.id, i.unread)).collect();
        assert_eq!(ids, [(1, true), (3, false), (2, true)]);
    }

    #[test]
    fn a_late_poll_does_not_bring_back_what_was_read() {
        let (old, newer) = (item(1, 10, true, "Pull"), item(1, 20, true, "Pull"));
        let mut marked = std::collections::HashMap::from([(1, old.stamp())]);
        // Asked before the click, answered after it.
        let (mut unread, mut recent) = (vec![old.clone(), item(2, 5, true, "Pull")], vec![old.clone()]);
        keep_marked(&mut marked, &mut unread, recent.iter_mut());
        assert_eq!(unread.iter().map(|item| item.id).collect::<Vec<_>>(), [2]);
        assert!(!recent[0].unread && marked.len() == 1);
        // Somebody wrote again.
        let mut unread = vec![newer];
        keep_marked(&mut marked, &mut unread, [].iter_mut());
        assert_eq!((unread.len(), marked.len()), (1, 0));
        // Marked as unread somewhere else, after the server had heard of it.
        marked.insert(1, old.stamp());
        keep_marked(&mut marked, &mut Vec::new(), [].iter_mut());
        let mut unread = vec![old];
        keep_marked(&mut marked, &mut unread, [].iter_mut());
        assert_eq!(unread.len(), 1);
    }
}

#[cfg(test)]
mod states {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

    use gpui_kit::{Entity, TestAppContext, VisualTestContext};

    use super::super::issue::states::{Answer, Log, add_picture, comment, edit, field, posts, server};
    use super::{
        Cover, Errand, Fetched, IssueView, Jump, Lists, Notification, Page, Search, Section, Settings, Shell,
    };
    use crate::api::{Client, Kind, Subject, Tokens, User};
    use crate::images::ImageHttp;

    /// They share one settings file.
    static ONE: Mutex<()> = Mutex::new(());

    struct Test<'a> {
        shell: Entity<Shell>,
        cx: &'a mut VisualTestContext,
        log: Log,
        _one: MutexGuard<'static, ()>,
    }

    fn start(cx: &mut TestAppContext, answer: Arc<Answer>) -> Test<'_> {
        let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
        Settings::default().save();
        cx.update(gpui_kit::init);
        cx.executor().allow_parking();
        let log = Log::default();
        let base = server(log.clone(), answer);
        let (shell, cx) = cx.add_window_view(|window, cx| {
            let (clicked, errands) = futures::channel::mpsc::unbounded();
            Shell::new(Arc::new(ImageHttp(Mutex::new(None))), (clicked, errands), window, cx)
        });
        let tokens = Tokens { access: "x".into(), refresh: String::new(), expires: None };
        let client = Arc::new(Client::new(base.clone(), base, tokens).with_key("me".into(), 0));
        let mut test = Test { shell, cx, log, _one };
        test.cx.run_until_parked();
        test.go(|shell, window, cx| {
            // Clicked before the sign-in is through.
            for number in [1, 2] {
                let link = format!("{}/o/r/issues/{number}", client.base);
                shell.run_errand(Errand { link, ..Errand::default() }, window, cx);
            }
            let me = User { login: "me".into(), ..User::default() };
            shell.start(client, me, window, cx);
        });
        test
    }

    impl Test<'_> {
        fn go<R>(
            &mut self,
            then: impl FnOnce(&mut Shell, &mut gpui_kit::Window, &mut gpui_kit::Context<Shell>) -> R,
        ) -> R {
            let shell = self.shell.clone();
            self.cx.update(|window, cx| shell.update(cx, |shell, cx| then(shell, window, cx)))
        }

        fn view(&mut self) -> Entity<IssueView> {
            self.go(|shell, _, _| match &shell.tabs[shell.active.unwrap()].page {
                Some(Page::Issue(view)) => view.clone(),
                _ => panic!("no conversation"),
            })
        }

        fn open(&mut self) -> Entity<IssueView> {
            self.go(|shell, window, cx| {
                let subject = Subject {
                    repo: "o/r".into(),
                    number: 7,
                    kind: Kind::Pull,
                    title: "T".into(),
                    ..Subject::default()
                };
                shell.open(subject, Jump::Default, window, cx);
            });
            self.view()
        }

        fn close(&mut self) {
            self.go(|shell, window, cx| shell.close(shell.active.unwrap(), window, cx));
        }

        fn field(&mut self, view: &Entity<IssueView>) -> (String, Option<i64>, usize) {
            view.read_with(self.cx, field)
        }

        fn write(&mut self, view: &Entity<IssueView>, text: &str) {
            self.cx.update(|window, cx| view.update(cx, |view, cx| comment(view, text, window, cx)));
        }
    }

    #[gpui_kit::test]
    fn a_tab_that_is_still_sending_comes_back_as_it_was(cx: &mut TestAppContext) {
        let mut test = start(cx, Arc::new(|_, _| None));
        let view = test.open();
        test.cx.run_until_parked();
        // Nothing is answered before the next `run_until_parked`.
        test.write(&view, "hello");
        test.close();
        let again = test.open();
        assert!(again == view && again.read_with(test.cx, |view, _| view.sends()));
        // A second click meanwhile does nothing.
        test.write(&again, "hello");
        test.cx.run_until_parked();
        assert_eq!(test.field(&again), (String::new(), None, 0));
        assert_eq!(posts(&test.log, "/issues/7/comments").len(), 1);

        // And the same when it is opened only after the answer.
        test.write(&again, "hello again");
        test.close();
        test.cx.run_until_parked();
        assert!(test.go(|shell, _, _| shell.sending.is_empty() && shell.notice.is_none()));
        let third = test.open();
        assert!(third != view);
        assert_eq!(test.field(&third).0, "");
        assert_eq!(posts(&test.log, "/issues/7/comments").len(), 2);
    }

    #[gpui_kit::test]
    fn what_fails_after_its_tab_was_closed_is_said_and_kept(cx: &mut TestAppContext) {
        let down = Arc::new(AtomicBool::new(true));
        let now = down.clone();
        let fails = move |line: &str, _: &str| {
            let part = line.starts_with("POST") && (line.contains("/assets") || line.contains("/issues/7/"));
            (part && now.load(Ordering::SeqCst)).then(|| (500, "{}".to_owned()))
        };
        let mut test = start(cx, Arc::new(fails));
        let view = test.open();
        test.cx.run_until_parked();
        test.write(&view, "hello");
        test.close();
        test.cx.run_until_parked();
        let (notice, error) = test.go(|shell, _, _| shell.notice.clone()).unwrap();
        assert!(error && notice.contains("o/r#7") && notice.contains("500"), "{notice}");
        let view = test.open();
        assert_eq!(test.field(&view), ("hello".into(), None, 0));
    }

    /// The comment is there, its picture is not. The next try must not be a second comment.
    #[gpui_kit::test]
    fn a_picture_that_fails_after_its_tab_was_closed_belongs_to_its_comment(cx: &mut TestAppContext) {
        let fails = |line: &str, _: &str| (line.contains("/assets")).then(|| (500, "{}".to_owned()));
        let mut test = start(cx, Arc::new(fails));
        let view = test.open();
        test.cx.run_until_parked();
        view.update(test.cx, |view, _| add_picture(view));
        test.write(&view, "look");
        test.close();
        test.cx.run_until_parked();
        let view = test.open();
        assert_eq!(test.field(&view), ("look".into(), Some(5), 1));
        test.write(&view, "look");
        test.cx.run_until_parked();
        assert_eq!(posts(&test.log, "/issues/7/comments").len(), 1);
    }

    #[gpui_kit::test]
    fn a_half_written_answer_outlives_an_edit_and_its_tab(cx: &mut TestAppContext) {
        let mut test = start(cx, Arc::new(|_, _| None));
        let view = test.open();
        test.cx.run_until_parked();
        view.update(test.cx, |view, _| edit(view, "my long answer"));
        test.write(&view, "changed");
        test.close();
        test.cx.run_until_parked();
        let view = test.open();
        assert_eq!(test.field(&view), ("my long answer".into(), None, 0));
        // The same without anything on its way, and through another account and back.
        test.go(|shell, window, cx| shell.end_session(window, cx));
        test.go(|shell, window, cx| {
            let client = shell.clients["me"].clone();
            shell.start(client, User { login: "me".into(), ..User::default() }, window, cx);
        });
        let view = test.open();
        assert_eq!(test.field(&view).0, "my long answer");
    }

    #[gpui_kit::test]
    fn only_one_thing_lies_on_top(cx: &mut TestAppContext) {
        let mut test = start(cx, Arc::new(|_, _| None));
        test.cx.run_until_parked();
        let look_up =
            |shell: &mut Shell, window: &mut gpui_kit::Window, cx: &mut gpui_kit::Context<Shell>| {
                let client = shell.session.as_ref().unwrap().client.clone();
                shell.look_up(client, "https://x/a".into(), window, cx);
            };
        test.go(|shell, window, cx| {
            // All clicks on notifications counted.
            assert_eq!(shell.tabs.iter().map(|tab| tab.subject.number).collect::<Vec<_>>(), [1, 2]);
            look_up(shell, window, cx);
            shell.toggle_settings(window, cx);
            assert!(matches!(shell.cover, Cover::Settings { .. }));
        });
        // The answer about the link comes too late to cover the settings.
        test.cx.run_until_parked();
        test.go(|shell, window, cx| {
            assert!(matches!(shell.cover, Cover::Settings { .. }));
            shell.toggle_palette(window, cx);
            assert!(shell.cover.palette().is_some());
            shell.step(1, window, cx);
            assert!(
                matches!(shell.cover, Cover::None)
                    && shell.tabs[shell.active.unwrap()].handle.is_focused(window)
            );
            shell.toggle_palette(window, cx);
            shell.toggle_settings(window, cx);
            assert!(matches!(shell.cover, Cover::Settings { .. }));
            shell.close(0, window, cx);
            assert!(matches!(shell.cover, Cover::None));
        });
    }

    #[gpui_kit::test]
    fn an_old_poll_that_answers_late_does_not_count(cx: &mut TestAppContext) {
        let mut test = start(cx, Arc::new(|_, _| None));
        test.cx.run_until_parked();
        let poll = |number, ids: &[i64]| {
            let item = |id: &i64| -> Notification {
                serde_json::from_value(serde_json::json!({
                    "id": id, "unread": true, "updated_at": "2026-12-27T20:00:00Z",
                    "repository": { "full_name": "o/r" },
                    "subject": { "type": "Issue", "title": "T", "url": format!("https://x/api/v1/repos/o/r/issues/{id}") },
                }))
                .unwrap()
            };
            Fetched { number, unread: Ok(ids.iter().map(item).collect()), recent: None }
        };
        let ids = test.go(|shell, window, cx| {
            shell.settings.seen = None;
            shell.polled(poll(100, &[30, 31]), window, cx);
            shell.polled(poll(99, &[30]), window, cx);
            let before = shell.notifications.len();
            // Read here, while a poll from before that is still on its way.
            shell.mark_read(30, window, cx);
            shell.polled(poll(101, &[30, 31]), window, cx);
            (before, shell.notifications.iter().map(|item| item.id).collect::<Vec<_>>())
        });
        assert_eq!(ids, (2, vec![31]));
    }

    #[gpui_kit::test]
    fn lists_and_search_say_when_they_fail(cx: &mut TestAppContext) {
        let down = Arc::new(AtomicBool::new(true));
        let now = down.clone();
        let fails = move |line: &str, _: &str| {
            // The repositories are there, only the search is not.
            if line.contains("/repos?") {
                return Some((200, "[]".to_owned()));
            }
            line.contains("/issues/search").then(|| match now.load(Ordering::SeqCst) {
                true => (500, "{}".to_owned()),
                false => (200, "[]".to_owned()),
            })
        };
        let mut test = start(cx, Arc::new(fails));
        // Asked for again while the first is running: once more after it, and then it is over.
        test.go(|shell, _, cx| {
            shell.section = Section::Issues;
            shell.load_lists(cx);
            assert!(matches!(shell.lists, Lists::Loading { again: true, .. }));
        });
        test.cx.run_until_parked();
        test.go(|shell, window, cx| {
            assert!(matches!(shell.lists, Lists::Idle) && shell.issues.is_none());
            assert!(shell.lists_error.as_ref().unwrap().contains("500"));
            shell.toggle_palette(window, cx);
            let input = shell.cover.palette().unwrap().input.clone();
            input.update(cx, |input, cx| input.set_value("zebra", window, cx));
            shell.palette_search(cx);
            assert!(matches!(shell.cover.palette().unwrap().search, Search::Running { .. }));
        });
        test.cx.executor().advance_clock(std::time::Duration::from_millis(300));
        test.cx.run_until_parked();
        test.go(|shell, _, _| {
            assert!(
                matches!(&shell.cover.palette().unwrap().search, Search::Failed(why) if why.contains("500"))
            );
        });
        down.store(false, Ordering::SeqCst);
        test.go(|shell, _, cx| shell.load_lists(cx));
        test.cx.run_until_parked();
        test.go(|shell, _, _| assert!(shell.issues.is_some()));
    }

    /// Nobody would take the login if its page was gone.
    #[gpui_kit::test]
    fn a_click_on_a_notification_waits_for_a_login_that_is_being_stored(cx: &mut TestAppContext) {
        let mut test = start(cx, Arc::new(|_, _| None));
        test.go(|shell, window, cx| {
            shell.show_login(None, window, cx);
            let login = shell.login.as_ref().unwrap().0.clone();
            for storing in [true, false] {
                login.update(cx, |login, _| login.set_storing(storing));
                let link = "http://127.0.0.1:1/o/r/issues/9".to_owned();
                shell.run_errand(Errand { link, account: "me".into(), ..Errand::default() }, window, cx);
                assert_eq!(shell.login.is_some(), storing);
                assert_eq!(shell.errands.len() == 1, storing, "it waits for the login");
            }
        });
    }

    /// The parts of the window that F6 goes through are not there yet.
    #[gpui_kit::test]
    fn the_sign_in_keeps_the_focus(cx: &mut TestAppContext) {
        let mut test = start(cx, Arc::new(|_, _| None));
        test.go(|shell, window, cx| shell.show_login(None, window, cx));
        test.cx.run_until_parked();
        let before = test.cx.update(|window, cx| window.focused(cx));
        assert!(before.is_some());
        for action in [&super::NextArea as &dyn gpui_kit::Action, &super::PreviousArea] {
            test.go(|shell, window, cx| shell.act(action, window, cx));
            test.cx.run_until_parked();
            assert!(test.cx.update(|window, cx| window.focused(cx)) == before);
        }
        test.go(|shell, window, _| assert!(!shell.focus.is_focused(window), "in the field for the address"));
    }

    #[gpui_kit::test]
    fn a_locked_keyring_offers_its_buttons(cx: &mut TestAppContext) {
        let mut test = start(cx, Arc::new(|_, _| None));
        test.go(|shell, window, cx| {
            shell.end_session(window, cx);
            shell.resume = super::Resume::Unreadable("locked".into());
            shell.enter_stuck(window, cx);
            cx.notify();
        });
        test.cx.run_until_parked();
        test.go(|shell, window, cx| {
            let stuck = &shell.areas.stuck;
            assert!(stuck.has_focus(window, cx) && !stuck.is_focused(window));
        });
    }
}
