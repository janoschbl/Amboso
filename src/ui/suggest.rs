//! The text field for comments, with a list of people, pull requests and issues while you type
//! `@name`, `@pr12`, `@issue12` or `#12`.

use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::input::{
    InputEvent, InputGroup, InputGroupAddon, InputGroupAddonAlignment, InputGroupButton, Textarea,
    TextareaState,
};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{avatar, meta, subject_icon};
use crate::api::{Client, Issue, Kind, Subject, User};
use crate::theme::{c, p};

actions!(suggest, [Up, Down, Pick, Dismiss]);

const SHOWN: usize = 8;

/// Only while the list is open, so that the keys keep their usual meaning otherwise.
pub fn bind_keys(cx: &mut App) {
    let context = Some("Suggest > Input");
    cx.bind_keys([
        KeyBinding::new("up", Up, context),
        KeyBinding::new("down", Down, context),
        KeyBinding::new("enter", Pick, context),
        KeyBinding::new("tab", Pick, context),
        KeyBinding::new("escape", Dismiss, context),
    ]);
}

#[derive(Clone)]
enum Item {
    Person(User),
    Subject(Subject),
}

impl Item {
    fn text(&self) -> String {
        match self {
            Item::Person(user) => format!("@{} ", user.login),
            Item::Subject(subject) => format!("#{} ", subject.number),
        }
    }
}

pub enum AttachmentEvent {
    Pick,
    Paste(Vec<PendingImage>),
}

#[derive(Clone, PartialEq)]
pub enum PendingImage {
    File(std::path::PathBuf),
    Clipboard { name: String, image: Arc<Image> },
}

impl PendingImage {
    pub fn name(&self) -> &str {
        match self {
            Self::File(path) => path.file_name().and_then(|n| n.to_str()).unwrap_or_default(),
            Self::Clipboard { name, .. } => name,
        }
    }

    pub fn from_clipboard(item: &ClipboardItem) -> Vec<Self> {
        let mut images = Vec::new();
        for entry in item.entries() {
            match entry {
                ClipboardEntry::Image(image) => {
                    let name = format!("image-{:08x}.{}", image.id as u32, image.format.extension());
                    if crate::markdown::image_name(&name) && !image.bytes.is_empty() {
                        images.push(Self::Clipboard { name, image: Arc::new(image.clone()) });
                    }
                }
                ClipboardEntry::ExternalPaths(paths) => {
                    images.extend(
                        paths
                            .paths()
                            .iter()
                            .filter(|path| {
                                path.file_name()
                                    .and_then(|n| n.to_str())
                                    .is_some_and(crate::markdown::image_name)
                            })
                            .cloned()
                            .map(Self::File),
                    );
                }
                _ => {}
            }
        }
        images
    }
}

impl EventEmitter<AttachmentEvent> for Composer {}

pub struct Composer {
    client: Arc<Client>,
    repo: String,
    me: String,
    pub input: Entity<TextareaState>,
    /// The list opens over the field, or under it.
    above: bool,
    /// Who takes part in the conversation, the most likely ones to be named.
    near: Vec<User>,
    people: Vec<User>,
    subjects: Vec<Subject>,
    loaded: bool,
    /// What `selected` belongs to.
    query: String,
    selected: usize,
    /// Where the word starts for which the list was closed.
    dismissed: Option<usize>,
    load: Option<Task<()>>,
    search: Option<Task<()>>,
    _changes: Subscription,
}

impl Composer {
    pub fn new(
        client: Arc<Client>,
        repo: String,
        me: String,
        input: Entity<TextareaState>,
        above: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let _changes = cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.changed(cx);
            }
        });
        Self {
            client,
            repo,
            me,
            input,
            above,
            near: Vec::new(),
            people: Vec::new(),
            subjects: Vec::new(),
            loaded: false,
            query: String::new(),
            selected: 0,
            dismissed: None,
            load: None,
            search: None,
            _changes,
        }
    }

    pub fn set_near(&mut self, near: Vec<User>) {
        self.near = near;
    }

    fn word(&self, cx: &App) -> Option<(Range<usize>, String)> {
        let input = self.input.read(cx);
        let selection = input.selected_range();
        let text = input.value();
        (selection.start == selection.end).then_some(())?;
        let start = word_start(text.get(..selection.end)?)?;
        Some((start..selection.end, text[start..selection.end].to_owned()))
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        let Some((range, word)) = self.word(cx) else {
            self.dismissed = None;
            self.search = None;
            return;
        };
        if self.dismissed.is_some_and(|start| start != range.start) {
            self.dismissed = None;
        }
        if self.query != word {
            self.query = word.clone();
            self.selected = 0;
        }
        if !self.loaded && self.load.is_none() {
            let (client, repo) = (self.client.clone(), self.repo.clone());
            let job = cx.background_executor().spawn(async move { client.suggestions(&repo) });
            self.load = Some(cx.spawn(async move |this, cx| {
                let result = job.await;
                let _ = this.update(cx, |this, cx| {
                    this.load = None;
                    // Without an answer the next letter tries again.
                    if let Ok((people, issues)) = result {
                        this.loaded = true;
                        this.learned(people, issues, cx);
                    }
                });
            }));
        }
        let query = Query::new(&word);
        if query.text.is_empty() {
            self.search = None;
            return;
        }
        // What was loaded first is not everything there is.
        let (client, repo) = (self.client.clone(), self.repo.clone());
        self.search = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(200)).await;
            let (people, issues) = cx
                .background_executor()
                .spawn(async move {
                    let people = if query.people { client.find_people(&query.text) } else { Ok(Vec::new()) };
                    let number = query.number();
                    let issues = match number {
                        Some(number) => client.find_number(&repo, number).map(|issue| vec![issue]),
                        None if query.text.chars().count() > 1 => client.find_in_repo(&repo, &query.text),
                        None => Ok(Vec::new()),
                    };
                    (people.unwrap_or_default(), issues.unwrap_or_default())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.learned(people, issues, cx);
            });
        }));
    }

    /// The one that was chosen with the arrow keys stays chosen when others come in above it.
    fn learned(&mut self, people: Vec<User>, issues: Vec<Issue>, cx: &mut Context<Self>) {
        let chosen = self.items(cx).1.get(self.selected).filter(|_| self.selected > 0).map(Item::text);
        self.learn(people, issues);
        if let Some(chosen) = chosen {
            let now = self.items(cx).1.iter().position(|item| item.text() == chosen);
            self.selected = now.unwrap_or_default();
        }
        cx.notify();
    }

    fn learn(&mut self, people: Vec<User>, issues: Vec<Issue>) {
        for user in people {
            if !self.people.iter().any(|other| other.login == user.login) {
                self.people.push(user);
            }
        }
        for subject in issues.iter().map(|issue| issue.subject(&self.repo)) {
            if !self.subjects.iter().any(|other| other.number == subject.number) {
                self.subjects.push(subject);
            }
        }
        self.subjects.sort_by_key(|subject| std::cmp::Reverse(subject.number));
    }

    /// The word being typed and what fits it. Empty when there is nothing to show.
    fn items(&self, cx: &App) -> (Range<usize>, Vec<Item>) {
        let Some((range, word)) = self.word(cx).filter(|(range, _)| self.dismissed != Some(range.start))
        else {
            return (0..0, Vec::new());
        };
        let near = self.near.iter().chain(&self.people);
        (range, matching(&Query::new(&word), near, &self.subjects, &self.me))
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let count = self.items(cx).1.len().max(1) as isize;
        self.selected = (self.selected as isize + by).rem_euclid(count) as usize;
        cx.notify();
    }

    fn pick(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (range, items) = self.items(cx);
        let Some(item) = items.get(index.min(items.len().saturating_sub(1))) else { return };
        let mut text = item.text();
        self.input.update(cx, |input, cx| {
            // One space is enough when the word is changed later.
            if input.value()[range.end..].starts_with(char::is_whitespace) {
                text.pop();
            }
            input.set_selected_range(range, cx);
            input.replace(text, window, cx);
            input.focus(window, cx);
        });
        self.search = None;
        // Without a space behind it the finished word would open the list again.
        self.dismissed = self.word(cx).map(|(range, _)| range.start);
        cx.notify();
    }

    fn list(&self, items: Vec<Item>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let selected = self.selected.min(items.len() - 1);
        v_flex()
            .id("suggestions")
            .occlude()
            .absolute()
            .left_0()
            .w(px(420.))
            .max_w_full()
            .map(|this| if self.above { this.bottom_full().mb(px(6.)) } else { this.top_full().mt(px(6.)) })
            .p(px(6.))
            .rounded(px(10.))
            .border_1()
            .border_color(c(p().border_strong))
            .bg(c(p().popup))
            .children(items.into_iter().enumerate().map(|(index, item)| {
                let (mark, name, more) = match item {
                    Item::Person(user) => {
                        let name = if user.full_name.is_empty() { &user.login } else { &user.full_name };
                        let more = if user.full_name.is_empty() { "" } else { &user.login };
                        (avatar(&user, 20.), name.clone(), more.to_owned())
                    }
                    Item::Subject(subject) => (
                        h_flex().w(px(20.)).justify_center().child(subject_icon(&subject)).into_any_element(),
                        subject.title.clone(),
                        format!("#{}", subject.number),
                    ),
                };
                h_flex()
                    .id(index)
                    .flex_none()
                    .h(px(32.))
                    .px(px(8.))
                    .gap(px(8.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(index == selected, |this| this.bg(c(p().popup_hover)))
                    .hover(|style| style.bg(c(p().popup_hover)))
                    .child(mark)
                    .child(div().flex_1().min_w_0().truncate().child(name))
                    .child(meta(more).flex_none())
                    // On press, so that the field keeps the focus.
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            window.prevent_default();
                            this.pick(index, window, cx);
                        }),
                    )
            }))
    }
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.input.focus_handle(cx).is_focused(window);
        let items = if focused { self.items(cx).1 } else { Vec::new() };
        let open = !items.is_empty();
        div()
            .relative()
            .w_full()
            .when(open, |this| {
                this.key_context("Suggest")
                    .on_action(cx.listener(|this, _: &Up, _, cx| this.step(-1, cx)))
                    .on_action(cx.listener(|this, _: &Down, _, cx| this.step(1, cx)))
                    .on_action(cx.listener(|this, _: &Pick, window, cx| this.pick(this.selected, window, cx)))
                    .on_action(cx.listener(|this, _: &Dismiss, _, cx| {
                        this.dismissed = this.word(cx).map(|(range, _)| range.start);
                        cx.notify();
                    }))
            })
            .child(if self.above {
                let composer = cx.weak_entity();
                let attach = crate::i18n::t("Bild anhängen", "Attach image");
                InputGroup::new("comment-input")
                    // Override the group’s four-rem minimum so auto-grow starts at one line.
                    .input(Textarea::new(&self.input).min_h_0().on_paste(move |item, _, cx| {
                        let images = PendingImage::from_clipboard(item);
                        if images.is_empty() {
                            return false;
                        }
                        composer.update(cx, |_, cx| cx.emit(AttachmentEvent::Paste(images))).is_ok()
                    }))
                    .addon(
                        InputGroupAddon::new("attach").align(InputGroupAddonAlignment::InlineStart).child(
                            InputGroupButton::new("images")
                                .icon(super::menu_icon("plus"))
                                .accessibility_label(attach)
                                .tooltip(attach)
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(AttachmentEvent::Pick))),
                        ),
                    )
                    .into_any_element()
            } else {
                Textarea::new(&self.input).into_any_element()
            })
            .when(open, |this| this.child(deferred(self.list(items, cx)).with_priority(1)))
    }
}

/// Where the `@` or `#` of the word at the end of `text` is, unless it is code or part of a word.
fn word_start(text: &str) -> Option<usize> {
    let word = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '.');
    let start = text.trim_end_matches(word).len().checked_sub(1)?;
    matches!(text.as_bytes()[start], b'@' | b'#').then_some(())?;
    let before = &text[..start];
    let free = before.chars().next_back().is_none_or(|c| {
        c.is_whitespace() || matches!(c, '(' | '[' | ',' | ';' | ':' | '"' | '\'' | '*' | '_')
    });
    let (lines, line) = before.rsplit_once('\n').unwrap_or(("", before));
    let fences = lines.lines().filter(|line| line.trim_start().starts_with("```")).count();
    let ticks = line.matches('`').count();
    (free && fences % 2 == 0 && ticks % 2 == 0).then_some(start)
}

struct Query {
    /// In small letters, without the sign and without `pr` or `issue`.
    text: String,
    /// As typed, for names that start with `pr`.
    name: String,
    people: bool,
    /// `None` for both kinds.
    kind: Option<Kind>,
    /// A number was asked for, not any word.
    subjects: bool,
}

impl Query {
    fn new(word: &str) -> Self {
        let name = word.get(1..).unwrap_or_default().to_lowercase();
        if word.starts_with('#') {
            return Self { text: name.clone(), name, people: false, kind: None, subjects: true };
        }
        let prefixes = [("pull", Kind::Pull), ("pr", Kind::Pull), ("issue", Kind::Issue)];
        for (prefix, kind) in prefixes {
            if let Some(rest) = name.strip_prefix(prefix) {
                let rest = rest.trim_start_matches(['-', '_', '.']);
                if rest.chars().all(|c| c.is_ascii_digit()) {
                    let text = rest.to_owned();
                    return Self { text, name, people: false, kind: Some(kind), subjects: true };
                }
            }
        }
        Self { text: name.clone(), name, people: true, kind: None, subjects: false }
    }

    fn number(&self) -> Option<u64> {
        self.text.parse().ok().filter(|number| *number > 0)
    }
}

fn matching<'a>(
    query: &Query,
    people: impl Iterator<Item = &'a User>,
    subjects: &[Subject],
    me: &str,
) -> Vec<Item> {
    // Best first: the start of the login, the start of a part of the name, anywhere.
    let mut named: Vec<(usize, &User)> = Vec::new();
    for user in people.filter(|user| user.login != me && !user.login.is_empty()) {
        let (login, full) = (user.login.to_lowercase(), user.full_name.to_lowercase());
        let mut parts = login.split(['.', '-', '_']).chain(full.split_whitespace());
        let rank = if login.starts_with(&query.name) {
            0
        } else if parts.any(|part| part.starts_with(&query.name)) {
            1
        } else if login.contains(&query.name) || full.contains(&query.name) {
            2
        } else {
            continue;
        };
        if !named.iter().any(|(_, other)| other.login == user.login) {
            named.push((rank, user));
        }
    }
    named.sort_by_key(|(rank, _)| *rank);

    let mut found: Vec<(usize, &Subject)> = Vec::new();
    for subject in subjects.iter().filter(|subject| query.kind.is_none_or(|kind| kind == subject.kind)) {
        let number = subject.number.to_string();
        let words = query.kind.is_none() && query.text.chars().count() > 1;
        let rank = if number == query.text {
            0
        } else if number.starts_with(&query.text) && (query.subjects || !query.text.is_empty()) {
            1
        } else if words && subject.title.to_lowercase().contains(&query.text) {
            2
        } else {
            continue;
        };
        found.push((rank, subject));
    }
    found.sort_by_key(|(rank, _)| *rank);

    let named = named.into_iter().map(|(_, user)| Item::Person(user.clone()));
    let found = found.into_iter().map(|(_, subject)| Item::Subject(subject.clone()));
    if query.people {
        named.chain(found).take(SHOWN).collect()
    } else {
        found.chain(named_if(query, named)).take(SHOWN).collect()
    }
}

/// `@pr` may also be the start of a name.
fn named_if(query: &Query, named: impl Iterator<Item = Item>) -> impl Iterator<Item = Item> {
    named.take(if query.kind.is_some() { SHOWN } else { 0 })
}

#[cfg(test)]
mod tests {
    use super::{Item, Query, matching, word_start};
    use crate::api::{Kind, Subject, User};

    #[gpui_kit::test]
    fn paste_image_then_text(cx: &mut gpui_kit::TestAppContext) {
        use super::{AttachmentEvent, Composer, PendingImage, TextareaState};
        use crate::api::{Client, Tokens};
        use gpui_kit::{AppContext, ClipboardItem, Image, ImageFormat};
        use std::sync::{Arc, Mutex};

        cx.update(gpui_kit::init);
        let (field, cx) = cx.add_window_view(|window, cx| {
            let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 12));
            input.update(cx, |input, cx| input.focus(window, cx));
            let client = Client::new(
                "https://g".into(),
                "https://g".into(),
                Tokens { access: "x".into(), refresh: String::new(), expires: None },
            );
            Composer::new(Arc::new(client), "o/r".into(), "me".into(), input, true, cx)
        });
        let pasted = Arc::new(Mutex::new(Vec::new()));
        let received = pasted.clone();
        let image = Image::from_bytes(ImageFormat::Png, include_bytes!("../../assets/app.png").to_vec());
        cx.update(|window, cx| {
            cx.subscribe(&field, move |_, event: &AttachmentEvent, _| {
                if let AttachmentEvent::Paste(images) = event {
                    received.lock().unwrap().extend(images.clone());
                }
            })
            .detach();
            use gpui_kit::test::TestWindowExt;
            window.render_frame(cx);
            let frame = window.find("comment-input").bounds();
            let plus = window.find("attach").bounds();
            let editor = window.find(("input", field.read(cx).input.entity_id())).bounds();
            assert!(frame.size.height <= gpui_kit::px(44.), "{frame:?}");
            assert!((plus.center().y - editor.center().y).abs() <= gpui_kit::px(1.), "{plus:?} {editor:?}");
            cx.write_to_clipboard(ClipboardItem::new_image(&image));
        });
        let paste = if cfg!(target_os = "macos") { "cmd-v" } else { "ctrl-v" };
        cx.simulate_keystrokes(paste);
        cx.run_until_parked();
        assert!(
            matches!(pasted.lock().unwrap().as_slice(),[PendingImage::Clipboard{name,image: pasted}] if name.ends_with(".png") && pasted.bytes==image.bytes)
        );
        cx.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("hello".into())));
        cx.simulate_keystrokes(paste);
        cx.run_until_parked();
        assert_eq!(field.read_with(cx, |field, cx| field.input.read(cx).value().to_string()), "hello");
        assert_eq!(pasted.lock().unwrap().len(), 1);
    }

    #[test]
    fn words_are_found() {
        for (text, start) in [
            ("@", Some(0)),
            ("hi @mar", Some(3)),
            ("ä (@marlow.fo", Some(4)),
            ("a\n#12", Some(2)),
            ("`x` @a", Some(4)),
            ("```\nx\n```\n@a", Some(10)),
            ("", None),
            ("hi", None),
            ("mail@example.org", None),
            ("@a b", None),
            ("`@a", None),
            ("```\n@a", None),
            ("https://x/y#12", None),
            ("ü@ß", None),
        ] {
            assert_eq!(word_start(text), start, "{text}");
        }
    }

    #[test]
    fn what_fits_comes_in_order() {
        let user = |login: &str, full: &str| User {
            login: login.into(),
            full_name: full.into(),
            ..Default::default()
        };
        let people = [
            user("janosch", ""),
            user("ada", "Ada Prinz"),
            user("marlow.fox", "Marlow Fox"),
            user("priya", ""),
        ];
        let subject =
            |number, kind, title: &str| Subject { number, kind, title: title.into(), ..Default::default() };
        let subjects = [
            subject(1234, Kind::Pull, "Panel"),
            subject(123, Kind::Pull, "Marlow fixes it"),
            subject(12, Kind::Issue, "Oven"),
        ];
        let fits = |word: &str| {
            matching(&Query::new(word), people.iter(), &subjects, "janosch")
                .iter()
                .map(|item| item.text().trim().to_owned())
                .collect::<Vec<_>>()
                .join(" ")
        };
        for (word, expected) in [
            ("@", "@ada @marlow.fox @priya"),
            ("@fox", "@marlow.fox"),
            ("@Mar", "@marlow.fox #123"),
            ("@pr123", "#123 #1234"),
            ("@PR-123", "#123 #1234"),
            ("@pr", "#1234 #123 @priya @ada"),
            ("@pri", "@priya @ada"),
            ("@issue", "#12"),
            ("@12", "#12 #1234 #123"),
            ("#", "#1234 #123 #12"),
            ("#pan", "#1234"),
            ("@jan", ""),
            ("@zzz", ""),
        ] {
            assert_eq!(fits(word), expected, "{word}");
        }
        assert!(matches!(matching(&Query::new("@ada"), people.iter(), &[], "")[..], [Item::Person(_)]));
    }
}
