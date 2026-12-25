//! Graphite: two greys carry the layout, text is near white, and colour only means something.
//! Green is live or ready, amber needs you, red is a problem. The values match `src/index.css`.

use gpui_kit::component::scroll::ScrollbarMode;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;

pub const RAIL: u32 = 0x0f0f11;
pub const CANVAS: u32 = 0x141416;
pub const CARD: u32 = 0x18181b;
pub const RAISED: u32 = 0x1b1b1e;
pub const HOVER: u32 = 0x222226;
pub const WELL: u32 = 0x111113;
pub const LINE: u32 = 0x232327;
pub const EDGE: u32 = 0x2a2a2f;
pub const EDGE_STRONG: u32 = 0x34343a;
pub const TEXT: u32 = 0xececef;
pub const BODY: u32 = 0xdcdce0;
pub const SOFT: u32 = 0xb9b9c0;
pub const MUTED: u32 = 0x8f8f98;
pub const FAINT: u32 = 0x7d7d86;
pub const LIVE: u32 = 0x4fd6a1;
pub const ASK: u32 = 0xf5b84f;
pub const ASKS: u32 = 0xf5cd85;
pub const BAD: u32 = 0xf08377;
pub const PAPER: u32 = 0xf2f2f4;
pub const INK: u32 = 0x111113;
/// The line around what the keyboard is on.
pub const FOCUS: u32 = 0xc9c9d2;
/// A part of a bar or a dot that means nothing yet.
pub const IDLE: u32 = 0x37373d;

/// Code looks heavier than the text around it, so it is a little lighter.
pub const CODE: FontWeight = FontWeight(350.0);

/// The conversation and the message box share one column. Several answers side by side need a wider one.
pub const COLUMN: f32 = 752.0;
pub const TEAM_COLUMN: f32 = 968.0;
pub const GUTTER: f32 = 30.0;

pub fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

/// The first of these fonts that this computer has.
fn installed(names: &[&'static str], have: &[String]) -> &'static str {
    names.iter().find(|name| have.iter().any(|font| font == *name)).unwrap_or(&names[names.len() - 1])
}

pub fn init(cx: &mut App) {
    Theme::change(ThemeMode::Dark, None, cx);
    let fonts = cx.text_system().all_font_names();
    let (text, mono) = if cfg!(target_os = "macos") {
        (".SystemUIFont", "Menlo")
    } else {
        (installed(&["Inter", "Segoe UI Variable", "Segoe UI Variable Text", "Segoe UI", ".SystemUIFont"], &fonts), installed(&["Cascadia Code", "Cascadia Mono", "Consolas", "DejaVu Sans Mono"], &fonts))
    };
    Theme::update(cx, |theme| {
        theme.font_family = text.into();
        theme.mono_font_family = mono.into();
        theme.font_size = px(16.);
        theme.mono_font_size = px(13.);
        theme.radius = px(7.);
        // The editor has the colours of the window around it.
        let mut code = (*theme.highlight_theme).clone();
        code.style.editor_background = Some(c(CANVAS));
        code.style.editor_gutter_background = Some(c(CANVAS));
        // See-through, so a line a link pointed to keeps its colour under the cursor.
        code.style.editor_active_line = Some(rgba(0xffffff05).into());
        theme.highlight_theme = std::sync::Arc::new(code);
        theme.scrollbar_mode = ScrollbarMode::Hover;
        let colors = &mut theme.colors;
        colors.background = c(CANVAS);
        colors.foreground = c(TEXT);
        colors.border = c(EDGE);
        colors.input = c(EDGE_STRONG);
        colors.muted = c(HOVER);
        colors.muted_foreground = c(MUTED);
        colors.accent = c(HOVER);
        colors.accent_foreground = c(TEXT);
        colors.popover = c(RAISED);
        colors.popover_foreground = c(TEXT);
        colors.primary = c(PAPER);
        colors.primary_foreground = c(INK);
        colors.link = c(TEXT);
        colors.link_hover = c(0xffffff);
        colors.link_active = c(0xffffff);
        colors.caret = c(TEXT);
        colors.ring = c(0xc9c9cf);
        colors.selection = rgba(0x5b8dff4d).into();
        colors.scrollbar = transparent_black();
        colors.scrollbar_thumb = c(IDLE);
        colors.scrollbar_thumb_hover = c(0x4a4a52);
        colors.table = c(CANVAS);
        colors.table_head = c(CARD);
        colors.table_head_foreground = c(TEXT);
        colors.table_row_border = c(EDGE);
    });
}

/// Shows where the keyboard is. It only shows while keys are used, never after a click.
pub fn ring(style: StyleRefinement) -> StyleRefinement {
    style.shadow(vec![BoxShadow::new(px(0.), px(0.), c(FOCUS).into()).spread_radius(px(1.5)).inset()])
}

/// The same around something that is white itself.
pub fn outer_ring(style: StyleRefinement) -> StyleRefinement {
    let line = |color: u32, wide: f32| BoxShadow::new(px(0.), px(0.), c(color).into()).spread_radius(px(wide));
    style.shadow(vec![line(FOCUS, 3.5), line(CARD, 2.)])
}
