//! The settings, on top of everything else.

use gpui_kit::component::switch::Switch;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::meta;
use super::press::{Area, Press, Scroller, Seen};
use crate::i18n::t;
use crate::store::Review;
use crate::theme::{c, p};

/// Every switch takes effect at once.
pub struct Changed(pub Review);

pub struct Preferences {
    review: Review,
    area: Area,
    previous: Option<FocusHandle>,
}

impl EventEmitter<Changed> for Preferences {}
impl EventEmitter<DismissEvent> for Preferences {}

struct Choice {
    id: &'static str,
    label: &'static str,
    note: &'static str,
    of: fn(&mut Review) -> &mut bool,
}

fn choices() -> [Choice; 5] {
    [
        Choice {
            id: "hide-same",
            label: t("Gleiche Änderungen ausblenden", "Hide the same change"),
            note: t(
                "Was Wort für Wort schon weiter oben steht, wird zu einer Zeile.",
                "What was already shown word for word becomes a single line.",
            ),
            of: |review| &mut review.hide_same,
        },
        Choice {
            id: "hide-renames",
            label: t("Gleiche Umbenennungen ausblenden", "Hide the same rename"),
            note: t(
                "Derselbe Name wird überall ersetzt, etwa get_user durch load_user.",
                "One name is replaced everywhere, such as get_user by load_user.",
            ),
            of: |review| &mut review.hide_renames,
        },
        Choice {
            id: "hide-by-hand",
            label: t("Änderungen selbst ausblenden", "Hide changes by hand"),
            note: t(
                "Zeigt „Ausblenden“ an Änderungen und Dateien. Aus zeigt alles, was du ausgeblendet hast.",
                "Offers “Hide” on changes and files. Off shows everything you have hidden.",
            ),
            of: |review| &mut review.hide_by_hand,
        },
        Choice {
            id: "keep-comments",
            label: t("Offene Kommentare immer zeigen", "Always show open comments"),
            note: t(
                "Code mit einem offenen Kommentar wird nie ausgeblendet.",
                "Code with an open comment is never hidden.",
            ),
            of: |review| &mut review.keep_comments,
        },
        Choice {
            id: "fold-bulky",
            label: t("Lockfiles und riesige Dateien zuklappen", "Fold lock files and huge files"),
            note: t(
                "Ab 1500 geänderten Zeilen. Ein Klick auf den Namen klappt sie auf.",
                "From 1500 changed lines. A click on the name unfolds them.",
            ),
            of: |review| &mut review.fold_bulky,
        },
    ]
}

impl Preferences {
    pub fn new(review: Review, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let previous = window.focused(cx);
        let area = Area::new(cx);
        area.enter(window, cx);
        Self { review, area, previous }
    }

    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(focus) = &self.previous {
            focus.focus(window, cx);
        }
        cx.emit(DismissEvent);
    }

    fn set(&mut self, of: fn(&mut Review) -> &mut bool, on: bool, cx: &mut Context<Self>) {
        *of(&mut self.review) = on;
        cx.emit(Changed(self.review));
        cx.notify();
    }
}

impl Render for Preferences {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = choices().into_iter().enumerate().map(|(index, Choice { id, label, note, of })| {
            let on = *of(&mut self.review);
            let row = h_flex()
                .w_full()
                .flex_none()
                .py(px(12.))
                .gap(px(20.))
                .when(index > 0, |this| this.border_t_1().border_color(c(p().border)))
                .child(v_flex().flex_1().min_w_0().gap(px(2.)).child(label).child(meta(note)))
                .child(
                    Switch::new(id)
                        .checked(on)
                        .color(c(p().accent))
                        .accessibility_label(label)
                        .on_change(cx.listener(move |this, on: &bool, _, cx| this.set(of, *on, cx))),
                );
            Seen::new(id, row)
        });
        let panel = div()
            .id("settings")
            .role(Role::Dialog)
            .aria_label(t("Einstellungen", "Settings"))
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(black().opacity(0.45))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    this.close(window, cx);
                }
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.close(window, cx)))
            .child(
                Scroller::new("settings-panel")
                    .flex()
                    .flex_col()
                    .w(px(560.))
                    .max_w(relative(0.94))
                    .max_h(relative(0.9))
                    .px(px(22.))
                    .pt(px(16.))
                    .pb(px(10.))
                    .rounded(px(10.))
                    .bg(c(p().popup))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        h_flex()
                            .flex_none()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(17.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(t("Einstellungen", "Settings")),
                            )
                            .child(
                                // The cross ends where the switches end. The button is 6 px wider, and the cross 3 px
                                // smaller than its picture.
                                Press::icon("close-settings", "x", t("Schließen", "Close"))
                                    .mr(px(-9.))
                                    .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
                            ),
                    )
                    .child(
                        meta(t("Review in „Dateien“", "Review in “Files”"))
                            .pt(px(8.))
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .children(rows),
            );
        self.area.trap(panel)
    }
}
