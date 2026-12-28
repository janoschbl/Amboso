//! Desktop notifications whose click comes back into the app.

use futures::channel::mpsc::UnboundedSender;

use crate::i18n::t;
use crate::instance::Errand;

pub struct Announcement {
    /// What a click opens. The server may have dropped the notification by then, because it was
    /// read elsewhere, so the link travels along.
    pub click: Errand,
    pub title: String,
    pub body: String,
}

/// Shows one notification. Clicking it sends `click`. Waits on a thread of its own, because it stays
/// until the user reacts.
pub fn show(announcement: Announcement, clicked: UnboundedSender<Errand>) {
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
            // Omarchy runs this instead, also from a popup that is long gone or after the app quit.
            if let Some(command) = announcement.click.command()
                && let Ok(command) = serde_json::to_string(&command)
            {
                notification.hint(notify_rust::Hint::Custom("omarchy-exec-argv".into(), command));
            }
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
