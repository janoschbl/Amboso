pub mod aim;
pub mod issue;
pub mod login;
pub mod press;
pub mod repo;
pub mod settings;
pub mod shell;
pub mod suggest;
mod viewer;

use gpui_kit::component::Icon;
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::component::text::{TextView, TextViewState, TextViewStyle};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use self::press::Press;
use crate::api::{Issue, Kind, Spot, State, Subject, User};
use crate::i18n::{ago, t};
use crate::theme::{self, c, p};

/// Width of the open tab in pixels. The shell sets it, because only it knows how wide the list is.
pub static ROOM: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Sent by views deep in the tree, handled by the shell whatever has the focus.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = amboso, no_json)]
pub struct OpenLink(pub SharedString);

#[derive(Clone, PartialEq, Action)]
#[action(namespace = amboso, no_json)]
pub struct OpenSubject(pub Subject);

/// It will probably be opened next.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = amboso, no_json)]
pub struct Prepare(pub Subject);

/// A draft in T3 Code.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = amboso, no_json)]
pub struct AskT3(pub Spot);

/// A thread in T3 Code that starts right away.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = amboso, no_json)]
pub struct RunT3(pub Spot);

/// Choose the local clone that T3 Code works in.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = amboso, no_json)]
pub struct PickFolder(pub Subject);

#[derive(Clone, PartialEq, Action)]
#[action(namespace = amboso, no_json)]
pub struct CopyLink(pub Spot);

#[derive(Clone, PartialEq, Action)]
#[action(namespace = amboso, no_json)]
pub struct OpenWeb(pub Spot);

/// Take a pull request out of the inbox until somebody says something new.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = amboso, no_json)]
pub struct PutAside(pub Subject);

#[derive(Clone, PartialEq, Action)]
#[action(namespace = amboso, no_json)]
pub struct CopyText(pub SharedString);

/// What can be done with a pull request, issue or repository, wherever it is shown.
pub fn subject_menu(menu: PopupMenu, subject: &Subject) -> PopupMenu {
    spot_menu(menu, &subject.into())
}

/// The addresses in a message. Inside the text only the mouse gets to them.
pub fn link_menu(menu: PopupMenu, links: &[(String, String)]) -> PopupMenu {
    links.iter().fold(menu, |menu, (label, url)| {
        let mut short: String = label.chars().take(48).collect();
        if short.len() < label.len() {
            short.push('…');
        }
        let label = format!("{} {short}", t("Öffnen:", "Open:"));
        menu.menu(label, Box::new(OpenLink(url.clone().into())))
    })
}

/// The same for one message. `selected` is the part of it that is marked with the mouse.
pub fn message_menu(menu: PopupMenu, spot: &Spot, selected: &str) -> PopupMenu {
    let text = spot.message.as_ref().map_or("", |message| message.text.trim());
    let (label, text) = match selected.trim() {
        "" => (t("Text kopieren", "Copy text"), text),
        selected => (t("Auswahl kopieren", "Copy selection"), selected),
    };
    spot_menu(menu, spot)
        .when(!text.is_empty(), |menu| menu.menu(label, Box::new(CopyText(text.to_owned().into()))))
}

fn spot_menu(menu: PopupMenu, spot: &Spot) -> PopupMenu {
    menu.when(spot.subject.number > 0, |menu| {
        menu.menu(t("In T3 Code fragen", "Ask in T3 Code"), Box::new(AskT3(spot.clone())))
            .menu(t("In T3 Code erledigen", "Do in T3 Code"), Box::new(RunT3(spot.clone())))
            .menu(
                t("Ordner für T3 Code wählen…", "Choose folder for T3 Code…"),
                Box::new(PickFolder(spot.subject.clone())),
            )
            .separator()
    })
    .menu(t("Link kopieren", "Copy link"), Box::new(CopyLink(spot.clone())))
    .menu(t("Im Browser öffnen", "Open in browser"), Box::new(OpenWeb(spot.clone())))
}

pub fn menu_icon(name: &str) -> Icon {
    Icon::empty().path(format!("app/{name}.svg"))
}

/// "You were mentioned", as a word next to a name or time.
pub fn mention_mark() -> Div {
    h_flex()
        .flex_none()
        .gap(px(3.))
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(c(p().accent_text))
        .child(icon("mention").size(px(12.)).text_color(c(p().accent_text)))
        .child(t("erwähnt dich", "mentions you"))
}

pub fn icon(name: &str) -> Svg {
    svg().path(format!("app/{name}.svg")).size(px(16.)).flex_none().text_color(c(p().text_muted))
}

pub fn state_look(kind: Kind, state: State) -> (&'static str, u32, &'static str) {
    match (kind, state) {
        (Kind::Pull, State::Open) => ("git-pull-request", p().green, t("Offen", "Open")),
        (Kind::Pull, State::Draft) => ("git-pull-request-draft", p().text_faint, t("Entwurf", "Draft")),
        (Kind::Pull, State::Closed) => ("git-pull-request-closed", p().red, t("Geschlossen", "Closed")),
        (_, State::Merged) => ("git-merge", p().merged, t("Gemergt", "Merged")),
        (Kind::Issue, State::Closed) => ("issue-closed", p().merged, t("Geschlossen", "Closed")),
        (Kind::Issue, _) => ("issue-opened", p().green, t("Offen", "Open")),
    }
}

pub fn subject_icon(subject: &Subject) -> Svg {
    if subject.number == 0 {
        return icon("repo");
    }
    let (name, color, _) = state_look(subject.kind, subject.state);
    icon(name).text_color(c(color))
}

pub fn avatar(user: &User, size: f32) -> AnyElement {
    let login = if user.login.is_empty() { "?" } else { &user.login };
    let color = theme::avatar_color(login);
    let initials: String = login.chars().take(if size < 24. { 1 } else { 2 }).collect();
    let fallback = move || {
        div()
            .size(px(size))
            .flex_none()
            .rounded_full()
            .bg(color)
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(size * 0.4))
            .text_color(white())
            .font_weight(FontWeight::SEMIBOLD)
            .child(SharedString::from(initials.clone()))
            .into_any_element()
    };
    if user.avatar_url.is_empty() {
        return fallback();
    }
    let loading = fallback.clone();
    img(user.avatar_url.clone())
        .size(px(size))
        .flex_none()
        .rounded_full()
        .with_fallback(fallback)
        .with_loading(loading)
        .into_any_element()
}

/// Text in the muted colour at 12 px, for everything that explains something else.
pub fn meta(text: impl Into<SharedString>) -> Div {
    meta_box().child(text.into())
}

pub fn meta_box() -> Div {
    div().text_size(px(12.)).line_height(px(16.)).text_color(c(p().text_muted))
}

/// Text tabs with an underline, as in the Rusty Teams conversation header.
pub fn text_tab(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    count: Option<usize>,
    active: bool,
) -> Press {
    let label = label.into();
    Press::new(id, label.clone())
        .role(Role::Tab)
        .aria_selected(active)
        .relative()
        .h(px(36.))
        // Room for the ring, without moving the words.
        .px(px(5.))
        .mx(px(-5.))
        .gap(px(6.))
        .pb(px(2.))
        .when(active, |this| {
            this.child(div().absolute().bottom_0().left(px(5.)).right(px(5.)).h(px(2.)).bg(c(p().accent)))
        })
        .text_color(c(if active { p().text } else { p().text_muted }))
        .when(active, |this| this.font_weight(FontWeight::SEMIBOLD))
        .when(!active, |this| this.hover(|style| style.text_color(c(p().text))))
        .child(label)
        .when_some(count, |this, count| this.child(meta(count.to_string()).font_weight(FontWeight::NORMAL)))
}

/// Starts where the rows of a list start. Directly below a header it needs `.px(px(16.))`.
pub fn empty(text: impl Into<SharedString>) -> Div {
    div().px(px(10.)).py(px(12.)).text_color(c(p().text_muted)).child(text.into())
}

pub fn error_line(text: impl Into<SharedString>) -> Div {
    h_flex()
        .items_start()
        .gap(px(8.))
        .text_color(c(p().text))
        .child(icon("x-circle-fill").text_color(c(p().red)).mt(px(3.)))
        .child(div().flex_1().min_w_0().child(text.into()))
}

/// One pull request or issue in a list. `me` is left out as the author, that goes without saying.
pub fn issue_row(
    id: impl Into<ElementId>,
    issue: &Issue,
    repo: &str,
    show_repo: bool,
    me: &str,
    active: bool,
) -> AnyElement {
    let subject = issue.subject(repo);
    let menu = subject.clone();
    let label = format!("#{} {}, {}", subject.number, subject.title, subject.repo);
    list_row(id, label, active)
        .child(aim::subject(&subject))
        .child(div().pt(px(2.)).child(subject_icon(&subject)))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(2.))
                .child(
                    numbered(subject.number, &subject.title)
                        .line_height(px(20.))
                        .line_clamp(2)
                        .text_ellipsis(),
                )
                .child(
                    meta_box()
                        .flex()
                        .gap(px(8.))
                        .overflow_hidden()
                        .when(show_repo, |this| {
                            this.child(
                                div().min_w_0().truncate().child(SharedString::from(subject.repo.clone())),
                            )
                        })
                        // The name gives way long before the repository does.
                        .when(issue.user.login != me, |this| {
                            this.child(
                                div()
                                    .min_w_0()
                                    .flex_shrink(20.)
                                    .truncate()
                                    .child(SharedString::from(issue.user.login.clone())),
                            )
                        })
                        .child(div().flex_none().child(SharedString::from(ago(issue.updated_at)))),
                ),
        )
        .when(issue.comments > 0, |this| {
            this.child(
                h_flex()
                    .flex_none()
                    .gap(px(4.))
                    .pt(px(2.))
                    .child(icon("comment").size(px(14.)))
                    .child(meta(issue.comments.to_string())),
            )
        })
        .on_click(move |_, window, cx| window.dispatch_action(Box::new(OpenSubject(subject.clone())), cx))
        .menu(move |this, _, _| subject_menu(this, &menu))
        .into_any_element()
}

/// "#12 Title" in one run of text, so it wraps and shortens as one.
pub fn numbered(number: u64, title: &str) -> Div {
    let mark = format!("#{number}");
    let style = HighlightStyle { color: Some(c(p().text_muted)), ..HighlightStyle::default() };
    let range = 0..mark.len();
    div().child(StyledText::new(format!("{mark} {title}")).with_highlights([(range, style)]))
}

pub fn list_row(id: impl Into<ElementId>, label: impl Into<SharedString>, active: bool) -> Press {
    Press::new(id, label)
        .aria_selected(active)
        .relative()
        .items_start()
        .w_full()
        .flex_none()
        .gap(px(10.))
        .px(px(10.))
        .py(px(8.))
        .rounded(px(8.))
        .when(active, |this| this.bg(c(p().raised)))
        .when(!active, |this| this.hover(|style| style.bg(c(p().row_hover))))
}

pub fn markdown(state: &Entity<TextViewState>) -> TextView {
    TextView::new(state)
        .style(
            TextViewStyle {
                highlight_theme: theme::highlight_theme(),
                is_dark: theme::is_dark(),
                ..TextViewStyle::default()
            }
            .paragraph_gap(rems(0.6))
            .heading_font_size(|level, base| match level {
                1 => base * 1.35,
                2 => base * 1.2,
                3 => base * 1.07,
                _ => base,
            })
            .code_block(StyleRefinement::default().bg(theme::ca(p().code)).rounded(px(6.))),
        )
        .selectable(true)
        .on_link_click(|url, event, window, cx| {
            // The right button is for the menu of the message around the link.
            if event.is_right_click() {
                return;
            }
            window.dispatch_action(Box::new(OpenLink(url.clone())), cx);
        })
}
