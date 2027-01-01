use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Context as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::press::{Area, Press, Scroller};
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
    /// Set while a sign-in runs. Whoever turns it on first decides: the person who cancels, or the
    /// sign-in itself when it stores the login and can no longer be taken back.
    cancel: Option<Arc<AtomicBool>>,
    in_browser: bool,
    error: Option<SharedString>,
    /// Who is known already, and whether they are offered: not the one whose login has just ended.
    accounts: Vec<(Account, bool)>,
    /// Around the button that starts the sign-in, or else the one that stops it.
    action: Area,
    /// The field in which the sign-in was started, to go back there if it does not work out.
    from: Option<FocusHandle>,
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
                cx.subscribe_in(input, window, |this: &mut Self, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.start(window, cx);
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
            action: Area::new(cx),
            from: None,
            _subscriptions,
        }
    }

    /// The fields and the button go back to how they were.
    fn stopped(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Whoever went somewhere else meanwhile stays there.
        let from = self.from.take();
        if self.action.has_focus(window, cx) {
            match from {
                Some(field) => field.focus(window, cx),
                None => self.action.enter(window, cx),
            }
        }
        cx.notify();
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cancel.is_some() {
            return;
        }
        // The button that was pressed gives way to the one that stops it, and that is all that can
        // be done now.
        let fields = [self.server.focus_handle(cx), self.token.focus_handle(cx)];
        self.from = fields.into_iter().find(|field| field.is_focused(window));
        self.action.enter(window, cx);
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
        cx.spawn_in(window, async move |this, cx| {
            if server_found.await.is_ok() {
                let _ = this.update(cx, |this, cx| {
                    // Cancelled by now, and maybe started again.
                    if this.cancel.as_ref().is_some_and(|current| Arc::ptr_eq(current, &mine)) {
                        this.in_browser = true;
                        cx.notify();
                    }
                });
            }
            let result = receiver.await;
            let _ = this.update_in(cx, |this, window, cx| {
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
                this.stopped(window, cx);
            });
        })
        .detach();
    }

    /// `false` if it is too late: the new login is being stored and arrives in a moment.
    fn stop(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.cancel.as_ref().is_some_and(|cancel| cancel.swap(true, Ordering::Relaxed)) {
            return false;
        }
        self.cancel = None;
        self.stopped(window, cx);
        true
    }

    /// The new login is on its way to the keyring. Without this page nobody would take it.
    pub fn is_storing(&self) -> bool {
        self.cancel.as_ref().is_some_and(|cancel| cancel.load(Ordering::Relaxed))
    }

    #[cfg(test)]
    pub fn set_storing(&mut self, storing: bool) {
        self.cancel = storing.then(|| Arc::new(AtomicBool::new(true)));
    }

    /// Go on without the sign-in that may be running.
    fn leave(&mut self, event: LoginEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.stop(window, cx) {
            cx.emit(event);
        }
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
    // From here on nobody can cancel any more, see `LoginView::cancel`.
    if cancel.swap(true, Ordering::Relaxed) {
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
            let label = format!("{}, {}", account.me.login, account.host());
            list_row(("account", index), label, false).items_center().child(account_label(account)).on_click(
                cx.listener(move |this, _, window, cx| this.leave(LoginEvent::Pick(key.clone()), window, cx)),
            )
        });
        v_flex()
            .gap(px(6.))
            .child(meta(t("Schon angemeldet", "Already signed in")))
            // Out by the padding of a row, so the pictures are below the text and only the hover goes past it.
            .child(Scroller::new("accounts").mx(px(-10.)).max_h(px(180.)).children(rows))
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
                        .child(Input::new(&self.server).large().disabled(waiting).aria_label(t(
                            "Adresse deines Forgejo-Servers",
                            "Address of your Forgejo server",
                        )))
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
                .child(self.action.wrap(div().child(if waiting {
                    h_flex()
                        .justify_between()
                        .h(px(64.))
                        .items_start()
                        .child(div().pt(px(4.)).text_color(c(p().text_soft)).child(if self.in_browser {
                            t("Weiter geht es im Browser…", "Continue in your browser…")
                        } else {
                            t("Verbinde…", "Connecting…")
                        }))
                        .child(Button::new("cancel").label(t("Abbrechen", "Cancel")).on_click(cx.listener(
                            |this, _, window, cx| {
                                this.stop(window, cx);
                            },
                        )))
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
                                .on_click(cx.listener(|this, _, window, cx| this.start(window, cx))),
                        )
                        .child(
                            h_flex().child(
                                Press::quiet(
                                    "switch",
                                    if with_token {
                                        t("Lieber im Browser anmelden", "Sign in with the browser instead")
                                    } else {
                                        t("Lieber ein Token verwenden", "Use a token instead")
                                    },
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.with_token = !this.with_token;
                                    this.error = None;
                                    cx.notify();
                                })),
                            ),
                        )
                        .into_any_element()
                })))
                .when_some(self.error.clone(), |this, error| this.child(error_line(error)))
                .children(self.accounts.iter().find(|(_, offered)| !offered).map(|(account, _)| {
                    let label = format!("{} {}", t("Konto entfernen:", "Remove account:"), account.me.login);
                    h_flex().child(Press::quiet("remove", label).on_click(
                        cx.listener(|this, _, window, cx| this.leave(LoginEvent::Remove, window, cx)),
                    ))
                }))
                .when(self.accounts.iter().any(|(_, offered)| *offered), |this| {
                    this.child(self.signed_in(cx))
                }),
        )
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use gpui_kit::TestAppContext;

    use super::*;

    /// Signs in with a token. `late` happens while the server says who that is.
    fn sign_in(name: &'static str, late: impl Fn(&AtomicBool) + Send + Sync + 'static) -> (bool, bool) {
        let cancel = Arc::new(AtomicBool::new(false));
        let seen = cancel.clone();
        let base = crate::fake::serve(move |request, _| {
            if request.contains("openid-configuration") {
                return r#"{"authorization_endpoint":"https://x/login/oauth/authorize"}"#.into();
            }
            late(&seen);
            format!(r#"{{"login":"{name}"}}"#)
        });
        let (found, _found) = futures::channel::oneshot::channel();
        let result = connect(&base, Some("x".into()), &[], found, &cancel);
        let stored = store::load_tokens(&store::account_key(&base, name)).unwrap().is_some();
        // A cancel that comes now has to find out that it is too late.
        assert!(cancel.load(Ordering::Relaxed));
        (result.is_ok(), stored)
    }

    #[test]
    fn a_cancelled_sign_in_stores_nothing() {
        assert_eq!(sign_in("calm", |_| {}), (true, true));
        assert_eq!(sign_in("torn", |cancel| cancel.store(true, Ordering::Relaxed)), (false, false));
    }

    #[gpui_kit::test]
    fn a_login_that_is_being_stored_is_not_cancelled(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (view, cx) = cx.add_window_view(|window, cx| LoginView::new(None, None, Vec::new(), window, cx));
        for (stored, stopped) in [(true, false), (false, true)] {
            view.update_in(cx, |view, window, cx| {
                let cancel = Arc::new(AtomicBool::new(stored));
                view.cancel = Some(cancel.clone());
                assert_eq!(view.is_storing(), stored);
                assert_eq!(view.stop(window, cx), stopped);
                assert_eq!(view.cancel.is_none(), stopped);
                assert!(cancel.load(Ordering::Relaxed));
            });
        }
    }
}
