//! A repository tab: its pull requests and issues.

use std::sync::Arc;

use gpui_kit::component::h_flex;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{empty, error_line, icon_button, issue_row, meta, text_tab};
use crate::api::{Client, Issue, Kind};
use crate::i18n::t;
use crate::theme::{c, p};

pub struct RepoView {
    client: Arc<Client>,
    repo: String,
    kind: Kind,
    open: bool,
    items: Option<Result<Vec<Issue>, SharedString>>,
    load: Option<Task<()>>,
}

impl RepoView {
    pub fn new(client: Arc<Client>, repo: String, cx: &mut Context<Self>) -> Self {
        let mut this = Self { client, repo, kind: Kind::Pull, open: true, items: None, load: None };
        this.refresh(cx);
        this
    }

    pub fn loading(&self) -> bool {
        self.load.is_some()
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let (client, repo, kind, open) = (self.client.clone(), self.repo.clone(), self.kind, self.open);
        let job = cx.background_executor().spawn(async move { client.repo_items(&repo, kind, open) });
        self.load = Some(cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.load = None;
                this.items = Some(result.map_err(|error| format!("{error:#}").into()));
                cx.notify();
            });
        }));
    }

    fn show(&mut self, kind: Kind, open: bool, cx: &mut Context<Self>) {
        if (self.kind, self.open) != (kind, open) {
            (self.kind, self.open) = (kind, open);
            self.items = None;
            self.refresh(cx);
            cx.notify();
        }
    }
}

impl Render for RepoView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (kind, open) = (self.kind, self.open);
        let url = format!("{}/{}", self.client.base, self.repo);
        let toggle = |id: &'static str, label, value: bool| {
            meta(label)
                .id(id)
                .cursor_pointer()
                .when(open == value, |this| this.text_color(c(p().text)).font_weight(FontWeight::SEMIBOLD))
                .hover(|style| style.text_color(c(p().text)))
        };
        v_flex()
            .size_full()
            .child(
                h_flex()
                    .px(px(20.))
                    .pt(px(16.))
                    .justify_between()
                    .child(
                        div().text_size(px(18.)).font_weight(FontWeight::SEMIBOLD).child(self.repo.clone()),
                    )
                    .child(
                        icon_button("web", "link-external", t("Im Browser öffnen", "Open in browser"))
                            .on_click(move |_, _, cx| cx.open_url(&url)),
                    ),
            )
            .child(
                h_flex()
                    .px(px(20.))
                    .gap(px(20.))
                    .border_b_1()
                    .border_color(c(p().border))
                    .child(
                        text_tab("pulls", "Pull Requests", None, kind == Kind::Pull).on_click(
                            cx.listener(move |this, _, _, cx| this.show(Kind::Pull, this.open, cx)),
                        ),
                    )
                    .child(
                        text_tab("issues", "Issues", None, kind == Kind::Issue).on_click(
                            cx.listener(move |this, _, _, cx| this.show(Kind::Issue, this.open, cx)),
                        ),
                    )
                    .child(div().flex_1())
                    .child(
                        toggle("open", t("Offen", "Open"), true)
                            .on_click(cx.listener(move |this, _, _, cx| this.show(this.kind, true, cx))),
                    )
                    .child(
                        toggle("closed", t("Geschlossen", "Closed"), false)
                            .on_click(cx.listener(move |this, _, _, cx| this.show(this.kind, false, cx))),
                    ),
            )
            .child(div().id("items").flex_1().min_h_0().overflow_y_scroll().p(px(10.)).map(|this| {
                match &self.items {
                    None => this.child(empty(t("Lädt…", "Loading…"))),
                    Some(Err(error)) => this.child(error_line(error.clone()).p(px(10.))),
                    Some(Ok(items)) if items.is_empty() => {
                        this.child(empty(t("Hier ist nichts.", "Nothing here.")))
                    }
                    Some(Ok(items)) => this.children(
                        items
                            .iter()
                            .enumerate()
                            .map(|(index, issue)| issue_row(index, issue, &self.repo, false, "", false)),
                    ),
                }
            }))
    }
}
