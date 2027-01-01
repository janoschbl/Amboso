//! Colours and fonts. The palette is the default scheme of Rusty Teams
//! (<https://github.com/danieldaeschle/rusty-teams>, MIT), mapped onto GPUI Kit's theme.

use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui_kit::component::{Theme, ThemeMode, highlighter::HighlightTheme};
use gpui_kit::*;

pub struct Palette {
    pub background: u32,
    pub surface: u32,
    pub raised: u32,
    pub row_hover: u32,
    pub popup: u32,
    pub popup_hover: u32,
    pub border: u32,
    pub border_strong: u32,
    pub text: u32,
    pub text_soft: u32,
    pub text_muted: u32,
    pub text_faint: u32,
    pub accent: u32,
    pub accent_text: u32,
    pub accent_strong: u32,
    pub on_accent: u32,
    /// Ring around what the keyboard is on. It has to stand out from the accent as well.
    pub focus: u32,
    /// Fill of your own comments.
    pub own_comment: u32,
    pub green: u32,
    pub red: u32,
    pub amber: u32,
    /// Merged. Rusty Teams has no such role, this is its meeting avatar violet, lifted for contrast.
    pub merged: u32,
    /// RGBA.
    pub selection: u32,
    pub code: u32,
    pub added: u32,
    pub removed: u32,
}

const DARK: Palette = Palette {
    background: 0x0f0f10,
    surface: 0x161617,
    raised: 0x232325,
    row_hover: 0x1c1c1e,
    popup: 0x2c2c2f,
    popup_hover: 0x38383c,
    border: 0x262628,
    border_strong: 0x3f3f42,
    text: 0xf4f4f5,
    text_soft: 0xd4d4d8,
    text_muted: 0xa1a1a6,
    text_faint: 0x8e8e93,
    accent: 0xce6a3b,
    accent_text: 0xe08a5c,
    accent_strong: 0xa84f27,
    on_accent: 0x0f0f10,
    focus: 0xf2ab84,
    own_comment: 0x2e1d15,
    green: 0x22c55e,
    red: 0xf87171,
    amber: 0xfbbf24,
    merged: 0xa9a2f0,
    selection: 0xce6a3b66,
    code: 0x0000003d,
    added: 0x22c55e1f,
    removed: 0xef44441f,
};

const LIGHT: Palette = Palette {
    background: 0xe9e9eb,
    surface: 0xf9f9fa,
    raised: 0xe9e9eb,
    row_hover: 0xf1f1f2,
    popup: 0xffffff,
    popup_hover: 0xf1f1f2,
    border: 0xe2e2e5,
    border_strong: 0xd0d0d4,
    text: 0x18181b,
    text_soft: 0x3f3f46,
    text_muted: 0x5f5f66,
    text_faint: 0x6e6e76,
    accent: 0xb4501f,
    accent_text: 0xa84a1d,
    accent_strong: 0x93421d,
    on_accent: 0xffffff,
    focus: 0x6b2c0e,
    own_comment: 0xfbebe1,
    green: 0x15803d,
    red: 0xc81e1e,
    amber: 0x9a5b00,
    merged: 0x4f52b2,
    selection: 0xb4501f40,
    code: 0x0000000a,
    added: 0x16a34a1f,
    removed: 0xc81e1e1a,
};

const AVATARS: [u32; 6] = [0x9a4a22, 0x44606e, 0x8a3434, 0x4f6a3c, 0x6a4f7a, 0x2f6b63];

static DARK_MODE: AtomicBool = AtomicBool::new(true);

pub const UI_FONT: &str = "Google Sans Flex";
pub const MONO_FONT: &str = "JetBrains Mono";

pub fn is_dark() -> bool {
    DARK_MODE.load(Ordering::Relaxed)
}

pub fn p() -> &'static Palette {
    if is_dark() { &DARK } else { &LIGHT }
}

pub fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

pub fn ca(hex: u32) -> Hsla {
    rgba(hex).into()
}

/// Stable colour per name, for avatars without a picture.
pub fn avatar_color(key: &str) -> Hsla {
    let hash =
        key.bytes().fold(0x811c_9dc5_u32, |hash, byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193));
    c(AVATARS[hash as usize % AVATARS.len()])
}

pub fn highlight_theme() -> std::sync::Arc<HighlightTheme> {
    if is_dark() { HighlightTheme::default_dark() } else { HighlightTheme::default_light() }
}

pub fn load_fonts(cx: &mut App) {
    const FILES: [&[u8]; 6] = [
        include_bytes!("../assets/fonts/GoogleSansFlex-Regular.ttf"),
        include_bytes!("../assets/fonts/GoogleSansFlex-SemiBold.ttf"),
        include_bytes!("../assets/fonts/GoogleSansFlex-Bold.ttf"),
        include_bytes!("../assets/fonts/GoogleSansFlex-Italic.ttf"),
        include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf"),
        include_bytes!("../assets/fonts/JetBrainsMono-Bold.ttf"),
    ];
    let _ = cx.text_system().add_fonts(FILES.iter().map(|bytes| Cow::Borrowed(*bytes)).collect());
}

pub fn apply(dark: bool, cx: &mut App) {
    DARK_MODE.store(dark, Ordering::Relaxed);
    let mode = if dark { ThemeMode::Dark } else { ThemeMode::Light };
    Theme::change(mode, None, cx);
    let p = p();
    Theme::update(cx, |theme| {
        theme.font_family = UI_FONT.into();
        theme.mono_font_family = MONO_FONT.into();
        theme.font_size = px(14.);
        theme.mono_font_size = px(12.5);
        theme.radius = px(6.);
        theme.radius_lg = px(10.);
        let colors = &mut theme.colors;
        colors.background = c(p.surface);
        colors.foreground = c(p.text);
        colors.border = c(p.border);
        colors.muted = c(p.border);
        colors.muted_foreground = c(p.text_muted);
        colors.popover = c(p.popup);
        colors.popover_foreground = c(p.text);
        colors.accent = c(p.raised);
        colors.accent_foreground = c(p.text);
        colors.secondary = c(p.raised);
        colors.secondary_hover = c(p.border_strong);
        colors.secondary_active = c(p.border_strong);
        colors.secondary_foreground = c(p.text);
        colors.primary = c(p.accent);
        colors.primary_hover = c(p.accent_text);
        colors.primary_active = c(p.accent_strong);
        colors.primary_foreground = c(p.on_accent);
        colors.button = c(p.raised);
        colors.button_hover = c(p.border_strong);
        colors.button_active = c(p.border_strong);
        colors.button_foreground = c(p.text);
        colors.button_secondary = c(p.raised);
        colors.button_secondary_hover = c(p.border_strong);
        colors.button_secondary_active = c(p.border_strong);
        colors.button_secondary_foreground = c(p.text);
        colors.button_primary = c(p.accent);
        colors.button_primary_hover = c(p.accent_text);
        colors.button_primary_active = c(p.accent_strong);
        colors.button_primary_foreground = c(p.on_accent);
        colors.table_head = c(p.raised);
        colors.table_head_foreground = c(p.text_muted);
        colors.link = c(p.accent_text);
        colors.link_hover = c(p.accent);
        colors.link_active = c(p.accent_strong);
        colors.ring = c(p.focus);
        colors.caret = c(p.accent);
        colors.input = c(p.border_strong);
        colors.selection = ca(p.selection);
        colors.title_bar = c(p.background);
        colors.title_bar_border = c(p.background);
        colors.success = c(p.green);
        colors.warning = c(p.amber);
        colors.danger = c(p.red);
        colors.window_border = c(p.border);
        colors.scrollbar_thumb = c(p.border_strong);
        colors.scrollbar_thumb_hover = c(p.text_faint);
        colors.list = c(p.surface);
        colors.list_hover = c(p.row_hover);
        colors.list_active = c(p.raised);
    });
}
