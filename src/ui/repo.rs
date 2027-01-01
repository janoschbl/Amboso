//! A repository tab: its pull requests and issues.

use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::component::h_flex;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::press::{Area, Press, Scroller};
use super::{aim, empty, error_line, issue_row, text_tab};
use crate::api::{Client, Issue, Kind};
use crate::i18n::t;
use crate::theme::{c, p};

pub struct RepoView {
    client: Arc<Client>,
    repo: String,
    kind: Kind,
    open: bool,
    /// By kind and whether they are open. The ones that are not on screen may be from before.
    lists: HashMap<(Kind, bool), Result<Vec<Issue>, SharedString>>,
    loads: HashMap<(Kind, bool), Task<()>>,
    head: Area,
    body: Area,
}

impl RepoView {
    pub fn new(client: Arc<Client>, repo: String, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            client,
            repo,
            kind: Kind::Pull,
            open: true,
            lists: HashMap::new(),
            loads: HashMap::new(),
            head: Area::new(cx),
            body: Area::new(cx),
        };
        this.refresh(cx);
        this
    }

    pub fn areas(&self) -> Vec<Area> {
        vec![self.head.clone(), self.body.clone()]
    }

    pub fn loading(&self) -> bool {
        self.loads.contains_key(&(self.kind, self.open))
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.fetch(self.kind, self.open, cx);
    }

    fn fetch(&mut self, kind: Kind, open: bool, cx: &mut Context<Self>) {
        let (client, repo) = (self.client.clone(), self.repo.clone());
        let job = cx.background_executor().spawn(async move { client.repo_items(&repo, kind, open) });
        let load = cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.loads.remove(&(kind, open));
                this.lists.insert((kind, open), result.map_err(|error| format!("{error:#}").into()));
                cx.notify();
            });
        });
        self.loads.insert((kind, open), load);
    }

    /// The mouse is on its way to one of the lists.
    fn prepare(&mut self, kind: Kind, open: bool, cx: &mut Context<Self>) {
        let list = (kind, open);
        if !self.loads.contains_key(&list) && !matches!(self.lists.get(&list), Some(Ok(_))) {
            self.fetch(kind, open, cx);
        }
    }

    fn show(&mut self, kind: Kind, open: bool, cx: &mut Context<Self>) {
        if (self.kind, self.open) != (kind, open) {
            (self.kind, self.open) = (kind, open);
            if !self.loading() {
                self.refresh(cx);
            }
            cx.notify();
        }
    }
}

impl Render for RepoView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (kind, open) = (self.kind, self.open);
        let url = format!("{}/{}", self.client.base, self.repo);
        let view = cx.weak_entity();
        let aimed = |id: &'static str, kind: Kind, open: bool| {
            let view = view.clone();
            aim::target(id, move |_, cx| {
                let _ = view.update(cx, |view, cx| view.prepare(kind, open, cx));
            })
        };
        let toggle = |id: &'static str, label, value: bool| {
            Press::quiet(id, label)
                .role(Role::Tab)
                .aria_selected(open == value)
                .relative()
                .py(px(4.))
                .when(open == value, |this| this.text_color(c(p().text)).font_weight(FontWeight::SEMIBOLD))
        };
        let head = v_flex()
            .child(
                h_flex()
                    .px(px(16.))
                    .pt(px(16.))
                    .justify_between()
                    .child(
                        div().text_size(px(18.)).font_weight(FontWeight::SEMIBOLD).child(self.repo.clone()),
                    )
                    .child(
                        Press::icon("web", "link-external", t("Im Browser öffnen", "Open in browser"))
                            // The icon ends where the tabs below end, the button goes past that.
                            .mr(px(-6.))
                            .on_click(move |_, _, cx| cx.open_url(&url)),
                    ),
            )
            .child(
                h_flex()
                    .px(px(16.))
                    .gap(px(20.))
                    .border_b_1()
                    .border_color(c(p().border))
                    .child(
                        text_tab("pulls", "Pull Requests", None, kind == Kind::Pull)
                            .child(aimed("repo-pulls", Kind::Pull, open))
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.show(Kind::Pull, this.open, cx)),
                            ),
                    )
                    .child(
                        text_tab("issues", "Issues", None, kind == Kind::Issue)
                            .child(aimed("repo-issues", Kind::Issue, open))
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.show(Kind::Issue, this.open, cx)),
                            ),
                    )
                    .child(div().flex_1())
                    .child(
                        toggle("open", t("Offen", "Open"), true)
                            .child(aimed("repo-open", kind, true))
                            .on_click(cx.listener(move |this, _, _, cx| this.show(this.kind, true, cx))),
                    )
                    .child(
                        toggle("closed", t("Geschlossen", "Closed"), false)
                            .child(aimed("repo-closed", kind, false))
                            .on_click(cx.listener(move |this, _, _, cx| this.show(this.kind, false, cx))),
                    ),
            );
        let items = Scroller::new("items").size_full().px(px(6.)).py(px(10.)).map(|this| {
            match self.lists.get(&(kind, open)) {
                None => this.child(empty(t("Lädt…", "Loading…"))),
                Some(Err(error)) => this.child(error_line(error.clone()).p(px(10.))),
                Some(Ok(items)) if items.is_empty() => {
                    this.child(empty(t("Hier ist nichts.", "Nothing here.")))
                }
                Some(Ok(items)) => this.children(
                    items
                        .iter()
                        .map(|issue| issue_row(issue.number as usize, issue, &self.repo, false, "", false)),
                ),
            }
        });
        v_flex()
            .size_full()
            .child(self.head.wrap(head))
            .child(self.body.rows(div().flex_1().min_h_0().w_full().child(items)))
    }
}
