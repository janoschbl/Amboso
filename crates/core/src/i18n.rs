//! German and English, picked from the system locale.

use std::sync::OnceLock;

use chrono::{DateTime, Local, Utc};

static GERMAN: OnceLock<bool> = OnceLock::new();

/// For systems that do not tell the language through the environment. Call it before anything else.
pub fn speak_german(german: bool) {
    let _ = GERMAN.set(german);
}

pub fn german() -> bool {
    *GERMAN.get_or_init(|| {
        ["AMBOSO_LANG", "LC_ALL", "LC_MESSAGES", "LANGUAGE", "LANG"]
            .iter()
            .filter_map(|key| std::env::var(key).ok())
            .find(|value| !value.is_empty())
            .is_some_and(|value| value.to_ascii_lowercase().starts_with("de"))
    })
}

pub fn t(de: &'static str, en: &'static str) -> &'static str {
    if german() { de } else { en }
}

/// "vor 5 Min." and so on; a date once it is older than a week.
pub fn ago(time: DateTime<Utc>) -> String {
    ago_at(time, Utc::now(), german())
}

fn ago_at(time: DateTime<Utc>, now: DateTime<Utc>, german: bool) -> String {
    let minutes = (now - time).num_minutes().max(0);
    let (value, de, en) = match minutes {
        0 => return if german { "gerade eben" } else { "just now" }.into(),
        1..60 => (minutes, "Min.", "min"),
        60..1440 => (minutes / 60, "Std.", "h"),
        1440..10080 => (minutes / 1440, "Tg.", "d"),
        _ => {
            let format = if german { "%d.%m.%Y" } else { "%Y-%m-%d" };
            return time.with_timezone(&Local).format(format).to_string();
        }
    };
    if german { format!("vor {value} {de}") } else { format!("{value} {en} ago") }
}

#[cfg(test)]
mod tests {
    use super::ago_at;
    use chrono::{Duration, Utc};

    #[test]
    fn steps_and_future_times() {
        let now = Utc::now();
        let at = |minutes| ago_at(now - Duration::minutes(minutes), now, true);
        assert_eq!(at(-5), "gerade eben");
        assert_eq!(at(59), "vor 59 Min.");
        assert_eq!(at(60), "vor 1 Std.");
        assert_eq!(at(1440 * 6), "vor 6 Tg.");
        assert!(at(1440 * 8).contains('.'));
    }
}
