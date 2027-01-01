use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Context as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{avatar, error_line, icon, list_row, meta};
use crate::api::{Client, Tokens, User};
use crate::i18n::t;
use crate::store::Account;
use crate::theme::{c, p};
use crate::{auth, store};

pub enum LoginEvent {
    SignedIn(Arc<Client>, User),
    /// Go on with an account that is signed in already, by its key.
    Pick(String),
    /// Sign the one out whose login has ended, instead of signing in again.
    Remove,
}

impl EventEmitter<LoginEvent> for LoginView {}

pub struct LoginView {
    server: Entity<InputState>,
    token: Entity<InputState>,
    with_token: bool,
    /// Set while a sign-in runs. Turning it on ends the sign-in.
    cancel: Option<Arc<AtomicBool>>,
    in_browser: bool,
    error: Option<SharedString>,
    /// Who is known already, and whether they are offered: not the one whose login has just ended.
    accounts: Vec<(Account, bool)>,
    _subscriptions: Vec<Subscription>,
}

/// Something else took its place. Nobody waits for the browser any more.
impl Drop for LoginView {
    fn drop(&mut self) {
        if let Some(cancel) = &self.cancel {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}

impl LoginView {
    pub fn new(
        server: Option<String>,
        error: Option<SharedString>,
        accounts: Vec<(Account, bool)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let server = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("git.example.org")
                .default_value(server.unwrap_or_default())
        });
        let token = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t("Zugriffstoken", "Access token")).masked(true)
        });
        server.update(cx, |server, cx| server.focus(window, cx));
        let _subscriptions = [&server, &token]
            .map(|input| {
                cx.subscribe(input, |this: &mut Self, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.start(cx);
                    }
                })
            })
            .into();
        Self {
            server,
            token,
            with_token: false,
            cancel: None,
            in_browser: false,
            error,
            accounts,
            _subscriptions,
        }
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        if self.cancel.is_some() {
            return;
        }
        let address = self.server.read(cx).value().to_string();
        let token = self.with_token.then(|| self.token.read(cx).value().trim().to_owned());
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Some(cancel.clone());
        self.in_browser = false;
        self.error = None;
        cx.notify();
        let mine = cancel.clone();
        let known: Vec<Account> = self.accounts.iter().map(|(account, _)| account.clone()).collect();
        // A thread of its own: waiting for the browser would block a shared worker for minutes.
        let (sender, receiver) = futures::channel::oneshot::channel();
        let (found, server_found) = futures::channel::oneshot::channel();
        std::thread::spawn(move || {
            let _ = sender.send(connect(&address, token, &known, found, &cancel));
        });
        cx.spawn(async move |this, cx| {
            if server_found.await.is_ok() {
                let _ = this.update(cx, |this, cx| {
                    this.in_browser = true;
                    cx.notify();
                });
            }
            let result = receiver.await;
            let _ = this.update(cx, |this, cx| {
                if !this.cancel.as_ref().is_some_and(|current| Arc::ptr_eq(current, &mine)) {
                    return;
                }
                this.cancel = None;
                match result {
                    Ok(Ok((client, user))) => cx.emit(LoginEvent::SignedIn(client, user)),
                    Ok(Err(error)) => this.error = Some(describe(&error)),
                    Err(_) => {
                        this.error = Some(t("Die Anmeldung ist abgestürzt.", "Sign-in crashed.").into())
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        if let Some(cancel) = self.cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        cx.notify();
    }
}

fn describe(error: &anyhow::Error) -> SharedString {
    let text: Vec<String> = error.chain().map(ToString::to_string).collect();
    text.join(" ").into()
}

/// `found` fires once the server has answered and the browser takes over.
fn connect(
    address: &str,
    token: Option<String>,
    known: &[Account],
    found: futures::channel::oneshot::Sender<()>,
    cancel: &Arc<AtomicBool>,
) -> anyhow::Result<(Arc<Client>, User)> {
    let server = auth::discover(address)?;
    if cancel.load(Ordering::Relaxed) {
        anyhow::bail!(t("Anmeldung abgebrochen.", "Sign-in cancelled."));
    }
    let tokens = match token {
        Some(token) if token.is_empty() => anyhow::bail!(t("Gib ein Token ein.", "Enter a token.")),
        Some(access) => Tokens { access, refresh: String::new(), expires: None },
        None => {
            let _ = found.send(());
            let attempt = auth::begin(&server)?;
            open::that_detached(&attempt.url)
                .context(t("Der Browser ließ sich nicht öffnen.", "Could not open the browser."))?;
            attempt.wait(cancel, None)?
        }
    };
    let client = Client::new(server.base.clone(), server.issuer, tokens.clone());
    let user = client.me()?;
    if cancel.load(Ordering::Relaxed) {
        anyhow::bail!(t("Anmeldung abgebrochen.", "Sign-in cancelled."));
    }
    // Somebody who is known already keeps their place.
    let key = known
        .iter()
        .find(|account| account.is(&server.base, &user.login))
        .map_or_else(|| store::account_key(&server.base, &user.login), |account| account.key.clone());
    let round = store::save_tokens(&key, &tokens)?;
    Ok((Arc::new(client.with_key(key, round)), user))
}

impl LoginView {
    /// The way back, or on to somebody else.
    fn signed_in(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let offered = self.accounts.iter().filter(|(_, offered)| *offered);
        let rows = offered.enumerate().map(|(index, (account, _))| {
            let key = account.key.clone();
            list_row(("account", index), false)
                .items_center()
                .child(account_label(account))
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(LoginEvent::Pick(key.clone()))))
        });
        v_flex()
            .gap(px(6.))
            .child(meta(t("Schon angemeldet", "Already signed in")))
            // Out by the padding of a row, so the pictures are below the text and only the hover goes past it.
            .child(v_flex().id("accounts").mx(px(-10.)).max_h(px(180.)).overflow_y_scroll().children(rows))
    }
}

/// Who and where. Without the picture: only the server it is from may be asked for it.
pub fn account_label(account: &Account) -> Div {
    let user = User { login: account.me.login.clone(), ..User::default() };
    h_flex().min_w_0().gap(px(10.)).child(avatar(&user, 24.)).child(
        v_flex()
            .min_w_0()
            .child(div().truncate().child(account.me.login.clone()))
            .child(meta(account.host().to_owned()).truncate()),
    )
}

impl Render for LoginView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let waiting = self.cancel.is_some();
        let with_token = self.with_token;
        div().size_full().flex().items_center().justify_center().child(
            v_flex()
                .w(px(360.))
                .gap(px(20.))
                .child(
                    h_flex()
                        .gap(px(12.))
                        .child(icon("amboso").size(px(32.)).text_color(c(p().accent)))
                        .child(div().text_size(px(24.)).font_weight(FontWeight::SEMIBOLD).child("Amboso")),
                )
                .child(
                    v_flex()
                        .gap(px(6.))
                        .child(meta(t("Adresse deines Forgejo-Servers", "Address of your Forgejo server")))
                        .child(Input::new(&self.server).large().disabled(waiting))
                        .when(with_token, |this| {
                            this.child(
                                meta(t(
                                    "Token aus den Einstellungen unter Anwendungen",
                                    "Token from the settings, under Applications",
                                ))
                                .mt(px(8.)),
                            )
                            .child(Input::new(&self.token).large().disabled(waiting))
                        }),
                )
                .child(if waiting {
                    h_flex()
                        .justify_between()
                        .h(px(64.))
                        .items_start()
                        .child(div().pt(px(4.)).text_color(c(p().text_soft)).child(if self.in_browser {
                            t("Weiter geht es im Browser…", "Continue in your browser…")
                        } else {
                            t("Verbinde…", "Connecting…")
                        }))
                        .child(
                            Button::new("cancel")
                                .label(t("Abbrechen", "Cancel"))
                                .on_click(cx.listener(|this, _, _, cx| this.stop(cx))),
                        )
                        .into_any_element()
                } else {
                    v_flex()
                        .h(px(64.))
                        .gap(px(12.))
                        .child(
                            Button::new("sign-in")
                                .primary()
                                .h(px(36.))
                                .w_full()
                                .label(if with_token {
                                    t("Mit Token anmelden", "Sign in with token")
                                } else {
                                    t("Im Browser anmelden", "Sign in with browser")
                                })
                                .on_click(cx.listener(|this, _, _, cx| this.start(cx))),
                        )
                        .child(
                            meta(if with_token {
                                t("Lieber im Browser anmelden", "Sign in with the browser instead")
                            } else {
                                t("Lieber ein Token verwenden", "Use a token instead")
                            })
                            .id("switch")
                            .cursor_pointer()
                            .hover(|style| style.text_color(c(p().text)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.with_token = !this.with_token;
                                this.error = None;
                                cx.notify();
                            })),
                        )
                        .into_any_element()
                })
                .when_some(self.error.clone(), |this, error| this.child(error_line(error)))
                .children(self.accounts.iter().find(|(_, offered)| !offered).map(|(account, _)| {
                    meta(format!("{} {}", t("Konto entfernen:", "Remove account:"), account.me.login))
                        .id("remove")
                        .cursor_pointer()
                        .hover(|style| style.text_color(c(p().text)))
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(LoginEvent::Remove)))
                }))
                .when(self.accounts.iter().any(|(_, offered)| *offered), |this| {
                    this.child(self.signed_in(cx))
                }),
        )
    }
}
