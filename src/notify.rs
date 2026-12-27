//! Desktop notifications whose click comes back into the app.

use futures::channel::mpsc::UnboundedSender;

use crate::api::Subject;
use crate::i18n::t;

/// What a click on a notification opens. The server may have dropped the notification by then,
/// because it was read elsewhere, so the place in the conversation travels along.
#[derive(Clone)]
pub struct Click {
    pub id: i64,
    pub place: Option<(Subject, Option<i64>)>,
}

pub struct Announcement {
    pub click: Click,
    pub title: String,
    pub body: String,
}

/// Shows one notification. Clicking it sends `click`. Waits on a thread of its own, because it stays
/// until the user reacts.
pub fn show(announcement: Announcement, clicked: UnboundedSender<Click>) {
    std::thread::spawn(move || {
        let mut notification = notify_rust::Notification::new();
        notification
            .appname("Amboso")
            .summary(&announcement.title)
            .body(&escape(&announcement.body))
            .timeout(notify_rust::Timeout::Never);
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            notification
                .icon("amboso")
                .hint(notify_rust::Hint::DesktopEntry("amboso".into()))
                .action("default", t("Öffnen", "Open"));
            match notification.show() {
                Ok(handle) => handle.wait_for_action(|action| {
                    if action == "default" {
                        let _ = clicked.unbounded_send(announcement.click.clone());
                    }
                }),
                Err(error) => eprintln!("amboso: could not show a notification: {error}"),
            }
        }
        #[cfg(not(all(unix, not(target_os = "macos"))))]
        {
            let _ = (&clicked, &announcement.click);
            if let Err(error) = notification.show() {
                eprintln!("amboso: could not show a notification: {error}");
            }
        }
    });
}

/// Notification servers read a small HTML subset, and comments contain any text.
fn escape(text: &str) -> String {
    if cfg!(target_os = "linux") {
        text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
    } else {
        text.to_owned()
    }
}
