//! Icons: GitHub's Octicons (MIT), the set Forgejo itself uses, plus our own mark.

use std::borrow::Cow;

use gpui_kit::{AssetSource, SharedString};

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        const ICONS: &[(&str, &[u8])] = &[$(
            (concat!("app/", $name, ".svg"), include_bytes!(concat!("../assets/icons/", $name, ".svg"))),
        )*];
    };
}

icons![
    "amboso",
    "arrow-right",
    "check",
    "check-circle",
    "check-circle-fill",
    "chevron-down",
    "chevron-right",
    "code",
    "comment",
    "dot-fill",
    "eye",
    "file-added",
    "file-diff",
    "file-moved",
    "file-removed",
    "gear",
    "git-branch",
    "git-commit",
    "git-merge",
    "git-pull-request",
    "git-pull-request-closed",
    "git-pull-request-draft",
    "inbox",
    "issue-closed",
    "issue-opened",
    "kebab-horizontal",
    "link-external",
    "lock",
    "mention",
    "moon",
    "mute",
    "pause",
    "pencil",
    "person",
    "play",
    "plus",
    "repo",
    "repo-push",
    "search",
    "share-android",
    "smiley",
    "sign-out",
    "skip",
    "sun",
    "sync",
    "tag",
    "unmute",
    "x",
    "x-circle",
    "x-circle-fill",
];

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<Cow<'static, [u8]>>> {
        match ICONS.iter().find(|(name, _)| *name == path) {
            Some((_, bytes)) => Ok(Some(Cow::Borrowed(bytes))),
            None => gpui_kit::assets::Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        gpui_kit::assets::Assets.list(path)
    }
}
