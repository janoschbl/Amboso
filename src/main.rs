#![cfg_attr(windows, windows_subsystem = "windows")]

extern crate gpui_kit as gpui;

mod assets;
mod diff;
#[cfg(test)]
mod fake;
mod history;
mod images;
mod instance;
mod links;
mod notify;
mod similar;
mod store;
mod t3;
mod theme;
mod ui;
mod video;

use std::sync::{Arc, Mutex};

use amboso_core::{api, auth, i18n, markdown};

use gpui_kit::component::TitleBar;
use gpui_kit::*;
use ui::shell;

/// Actions reach the shell from wherever the focus is. Deferred, because the window that
/// dispatches an action is still borrowed while its handlers run.
macro_rules! route {
    ($cx:ident, $window:ident, $shell:ident, [$($action:ty),* $(,)?]) => {$(
        let (window, shell) = ($window, $shell.downgrade());
        $cx.on_action(move |action: &$action, cx: &mut App| {
            let (action, shell) = (action.clone(), shell.clone());
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| {
                    shell.update(cx, |shell, cx| shell.act(&action, window, cx))
                });
            });
        });
    )*};
}

fn main() {
    api::keep_tokens_with(store::renew_tokens);
    let errand = instance::Errand::from_args(std::env::args().skip(1));
    let (errands, inbox) = futures::channel::mpsc::unbounded();
    let own = errands.clone();
    if !instance::claim(&errand, move |errand| {
        let _ = own.unbounded_send(errand);
    }) {
        return;
    }
    let _ = errands.unbounded_send(errand);
    gpui_kit::application().with_assets(assets::Assets).run(move |cx| {
        gpui_kit::init(cx);
        theme::load_fonts(cx);
        theme::apply(true, cx);
        ui::press::bind_keys(cx);
        shell::bind_keys(cx);
        ui::suggest::bind_keys(cx);
        ui::issue::bind_keys(cx);
        let images = Arc::new(images::ImageHttp(Mutex::new(None)));
        cx.set_http_client(images.clone());
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(size(px(1360.), px(860.)), cx)),
            window_min_size: Some(size(px(860.), px(520.))),
            app_id: Some("amboso".into()),
            window_decorations: Some(WindowDecorations::Client),
            ..TitleBar::window_options()
        };
        let opened = gpui_kit::open_window(options, cx, |window, cx| {
            window.set_window_title("Amboso");
            cx.new(|cx| Shell::new(images, (errands, inbox), window, cx))
        });
        let (window, shell) = match opened {
            Ok(opened) => opened,
            Err(error) => {
                eprintln!("amboso: could not open a window: {error:#}");
                return cx.quit();
            }
        };
        use shell::*;
        route!(
            cx,
            window,
            shell,
            [
                ui::OpenLink,
                ui::OpenSubject,
                ui::Prepare,
                ui::AskT3,
                ui::RunT3,
                ui::PickFolder,
                ui::CopyLink,
                ui::CopyText,
                ui::OpenWeb,
                ui::PutAside,
                ui::press::NextArea,
                ui::press::PreviousArea,
                GoToTab,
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
                SwitchAccount,
                AddAccount,
                SignOut,
                Quit,
            ]
        );
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.on_app_quit(|_| {
            store::finish_removals(std::time::Duration::from_secs(3));
            async {}
        })
        .detach();
        cx.activate(true);
    });
}
