//! The look of the window, in light and dark. Greys carry the layout, one blue marks the main action, what is chosen
//! and where the keyboard is, and every other colour means something. The phone app has the same colours.

use crate::icons::Glyph;
use gpui_kit::component::highlighter::HighlightTheme;
use gpui_kit::component::scroll::ScrollbarMode;
use gpui_kit::component::{ActiveTheme, Theme, ThemeMode};
use gpui_kit::*;
use std::sync::atomic::{AtomicBool, Ordering};

/// Marks a colour from the list below. Any other number is a colour itself, such as the one of a label on GitHub.
const LISTED: u32 = 0x0100_0000;

macro_rules! colors {
    ($($(#[$about:meta])* $name:ident $light:literal $dark:literal;)*) => {
        #[allow(non_camel_case_types, clippy::upper_case_acronyms)]
        enum Place { $($name),* }
        $($(#[$about])* pub const $name: u32 = LISTED | Place::$name as u32;)*
        /// Each colour with how much of it covers what is behind, for a light and for a dark window.
        const COLORS: &[[u32; 2]] = &[$([$light, $dark]),*];
    };
}

colors! {
    /// Behind everything. The side bar and the top line lie on it.
    RAIL 0xf3f3f4ff 0x111112ff;
    /// The room, the panel beside it and every other page.
    CANVAS 0xffffffff 0x19191bff;
    /// A box on a page.
    CARD 0xfbfbfcff 0x1e1e20ff;
    /// A menu, a dialog or the message box.
    RAISED 0xffffffff 0x222225ff;
    /// The open one of a list, or a small button under the pointer.
    HOVER 0xebebeeff 0x2b2b2fff;
    /// A row under the pointer, on any surface.
    TINT 0x0000000a 0xffffff0d;
    /// A field to write in, or the output of a program.
    WELL 0xf7f7f8ff 0x141416ff;
    LINE 0xededefff 0x262629ff;
    EDGE 0xe4e4e7ff 0x2f2f33ff;
    EDGE_STRONG 0xd4d4d9ff 0x3d3d43ff;
    TEXT 0x1d1d20ff 0xeeeef0ff;
    BODY 0x2c2c30ff 0xdcdce0ff;
    SOFT 0x494950ff 0xb8b8bfff;
    MUTED 0x62626aff 0x9c9ca5ff;
    FAINT 0x6c6c74ff 0x8e8e97ff;
    /// An icon that can't be used now.
    OFF 0xa9a9b1ff 0x6f6f78ff;
    /// The main button, what is chosen and what is done.
    ACCENT 0x3e63ddff 0x3e63ddff;
    ACCENT_HOVER 0x3354c9ff 0x5474e8ff;
    ON_ACCENT 0xffffffff 0xffffffff;
    /// The line around what the keyboard is on, or around a field that is written in.
    FOCUS 0x3e63ddff 0x6f8cf6ff;
    /// Works now, or is ready.
    LIVE 0x18794eff 0x4cc38aff;
    /// Needs the user.
    ASK 0x955500ff 0xf5b84fff;
    ASK_SOFT 0x95550052 0xf5b84f59;
    ASKS 0x7f4a00ff 0xf5cd85ff;
    ASK_FILL 0xffb224ff 0xf5b84fff;
    ASK_FILL_HOVER 0xffc04dff 0xffcb70ff;
    ON_ASK 0x2b1c00ff 0x2b1c00ff;
    /// Went wrong.
    BAD 0xc62a2fff 0xff8f87ff;
    BAD_SOFT 0xc62a2f4d 0xff8f874d;
    PROBLEM 0xb42329ff 0xffa9a2ff;
    BAD_FILL 0xd13438ff 0xd13438ff;
    /// A part of a bar or a dot that means nothing yet.
    IDLE 0xd9d9deff 0x3c3c42ff;
    /// The edge of an empty tick box, and a switch that is off.
    EMPTY 0x8a8a93ff 0x6e6e78ff;
    /// Covers the window behind a dialog.
    SHADE 0x18181c5c 0x0000009e;
    SELECTED 0x3e63dd38 0x5b8dff4d;
    FOUND 0xffb22459 0xf5b84f40;
    PLUS 0x18794e17 0x4fd6a117;
    ON_PLUS 0x14532dff 0xc4f3dfff;
    MINUS 0xc62a2f14 0xf0837714;
    ON_MINUS 0x7f1d1dff 0xf3bcb5ff;
    /// The second and the third part of a bar, after `ACCENT`.
    SECOND 0x9db0f3ff 0x7186d8ff;
    THIRD 0xcfcfd6ff 0x4b4b53ff;
    CLAUDE 0xd5633aff 0xf08a64ff;
    CHATGPT 0x0f9468ff 0x4fd6a1ff;
    GEMINI 0x3f70e8ff 0x7da7ffff;
    GREY_INK 0x55555dff 0xb0b0b8ff;
    GREY_TINT 0xeaeaedff 0x2d2d31ff;
    BLUE_INK 0x3454b8ff 0x9eb1ffff;
    BLUE_TINT 0xe8edfdff 0x202b50ff;
    VIOLET_INK 0x6147b8ff 0xbaa7ffff;
    VIOLET_TINT 0xf0ebfdff 0x2e2552ff;
    GREEN_INK 0x18704aff 0x4cc38aff;
    GREEN_TINT 0xe2f5eaff 0x15301fff;
    ORANGE_INK 0xa4470aff 0xffa057ff;
    ORANGE_TINT 0xffeddcff 0x3b2412ff;
    PINK_INK 0xa82c7fff 0xff8dccff;
    PINK_TINT 0xfce6f3ff 0x3d1b31ff;
    AMBER_INK 0x855000ff 0xffc53dff;
    AMBER_TINT 0xfff0c9ff 0x37270cff;
    RED_INK 0xb8272cff 0xff9d97ff;
    RED_TINT 0xfde8e8ff 0x431d1fff;
}

/// A colour for a small sign: its picture or word, and what lies behind it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hue(pub u32, pub u32);

pub const GREY: Hue = Hue(GREY_INK, GREY_TINT);
pub const BLUE: Hue = Hue(BLUE_INK, BLUE_TINT);
pub const VIOLET: Hue = Hue(VIOLET_INK, VIOLET_TINT);
pub const GREEN: Hue = Hue(GREEN_INK, GREEN_TINT);
pub const ORANGE: Hue = Hue(ORANGE_INK, ORANGE_TINT);
pub const PINK: Hue = Hue(PINK_INK, PINK_TINT);
pub const AMBER: Hue = Hue(AMBER_INK, AMBER_TINT);
pub const RED: Hue = Hue(RED_INK, RED_TINT);

/// Every size a word can have. A count on a button, things beside the matter, almost everything, what is read in a
/// conversation, the name of a page or a dialog, and two for a greeting.
pub const TINY: Pixels = px(10.);
pub const SMALL: Pixels = px(12.);
pub const BASE: Pixels = px(13.);
pub const READ: Pixels = px(14.);
pub const TITLE: Pixels = px(16.);
pub const HEAD: Pixels = px(20.);
pub const HERO: Pixels = px(26.);

/// Every corner: bars and dots in a chart, signs and tick boxes, buttons and rows, boxes and menus, and dialogs.
pub const R_MARK: Pixels = px(2.);
pub const R_SIGN: Pixels = px(4.);
pub const R_PART: Pixels = px(6.);
pub const R_CARD: Pixels = px(8.);
pub const R_SHEET: Pixels = px(12.);

/// Code looks heavier than the text around it, so it is a little lighter.
pub const CODE: FontWeight = FontWeight(350.0);

/// The line at the top of the window.
pub const TOP: f32 = 44.0;
/// What lies between the cards of the window, and between them and its edge.
pub const GAP: f32 = 8.0;

/// The conversation and the message box share one column. Only answers side by side are wider.
pub const COLUMN: f32 = 752.0;
pub const TEAM_COLUMN: f32 = 968.0;
pub const GUTTER: f32 = 24.0;

static DARK: AtomicBool = AtomicBool::new(true);

pub fn dark() -> bool {
    DARK.load(Ordering::Relaxed)
}

fn listed(color: u32, dark: bool) -> u32 {
    COLORS[(color ^ LISTED) as usize][usize::from(dark)]
}

/// A colour of the list above as it is now, or the one that this number is.
pub fn c(color: u32) -> Hsla {
    if color & LISTED == 0 { rgb(color).into() } else { rgba(listed(color, dark())).into() }
}

/// What the window looks like, whatever the computer does.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Look {
    /// Light or dark, as the computer is.
    #[default]
    Computer,
    Light,
    Dark,
}

impl Look {
    pub const ALL: [(Look, &'static str, Glyph); 3] = [(Look::Computer, "Like the computer", crate::glyphs::MONITOR), (Look::Light, "Light", crate::glyphs::SUN), (Look::Dark, "Dark", crate::glyphs::MOON)];

    pub fn read(saved: Option<&serde_json::Value>) -> Self {
        match saved.and_then(serde_json::Value::as_str) {
            Some("light") => Look::Light,
            Some("dark") => Look::Dark,
            _ => Look::Computer,
        }
    }

    /// What is saved about it. Nothing, when it follows the computer.
    pub fn saved(self) -> Option<&'static str> {
        match self {
            Look::Computer => None,
            Look::Light => Some("light"),
            Look::Dark => Some("dark"),
        }
    }

    fn is_dark(self, computer: WindowAppearance) -> bool {
        match self {
            Look::Computer => matches!(computer, WindowAppearance::Dark | WindowAppearance::VibrantDark),
            Look::Light => false,
            Look::Dark => true,
        }
    }
}

/// The first of these fonts that this computer has.
fn installed(names: &[&'static str], have: &[String]) -> &'static str {
    names.iter().find(|name| have.iter().any(|font| font == *name)).unwrap_or(&names[names.len() - 1])
}

/// The fonts of the window. Inter comes with the program, so it looks the same on every computer and on the phone.
pub fn init(look: Look, cx: &mut App) {
    let inter = cx.text_system().add_fonts(vec![include_bytes!("../../../mobile/fonts/InterVariable.ttf").as_slice().into()]);
    let fonts = cx.text_system().all_font_names();
    // Windows calls it "Inter Variable Text", after the sizes it is for.
    let text = match fonts.iter().find(|font| inter.is_ok() && font.starts_with("Inter Variable")) {
        Some(font) => font.clone(),
        None if cfg!(target_os = "macos") => ".SystemUIFont".into(),
        None => installed(&["Inter", "Segoe UI Variable", "Segoe UI Variable Text", "Segoe UI", ".SystemUIFont"], &fonts).into(),
    };
    let mono = if cfg!(target_os = "macos") { "Menlo" } else { installed(&["Cascadia Code", "Cascadia Mono", "Consolas", "DejaVu Sans Mono"], &fonts) };
    paint(look, cx.window_appearance(), cx);
    Theme::update(cx, |theme| {
        theme.font_family = text.into();
        theme.mono_font_family = mono.into();
        theme.font_size = px(16.);
        theme.mono_font_size = SMALL;
        theme.radius = R_PART;
        theme.scrollbar_mode = ScrollbarMode::Hover;
    });
}

/// Paints everything light or dark from now on.
pub fn paint(look: Look, computer: WindowAppearance, cx: &mut App) {
    let dark = look.is_dark(computer);
    DARK.store(dark, Ordering::Relaxed);
    let kept = cx.has_global::<Theme>().then(|| {
        let theme = cx.theme();
        (theme.font_family.clone(), theme.mono_font_family.clone(), theme.font_size, theme.mono_font_size, theme.radius, theme.scrollbar_mode)
    });
    Theme::change(if dark { ThemeMode::Dark } else { ThemeMode::Light }, None, cx);
    Theme::update(cx, |theme| {
        if let Some(kept) = kept {
            (theme.font_family, theme.mono_font_family, theme.font_size, theme.mono_font_size, theme.radius, theme.scrollbar_mode) = kept;
        }
        // The editor has the colours of the window around it.
        let mut code = (*if dark { HighlightTheme::default_dark() } else { HighlightTheme::default_light() }).clone();
        code.style.editor_background = Some(c(CANVAS));
        code.style.editor_gutter_background = Some(c(CANVAS));
        // See-through, so a line a link pointed to keeps its colour under the cursor.
        code.style.editor_active_line = Some(c(TINT));
        theme.highlight_theme = std::sync::Arc::new(code);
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
        colors.primary = c(ACCENT);
        colors.primary_foreground = c(ON_ACCENT);
        colors.link = c(BLUE_INK);
        colors.link_hover = c(FOCUS);
        colors.link_active = c(FOCUS);
        colors.caret = c(FOCUS);
        colors.ring = c(FOCUS);
        colors.selection = c(SELECTED);
        colors.scrollbar = transparent_black();
        colors.scrollbar_thumb = c(IDLE);
        colors.scrollbar_thumb_hover = c(EMPTY);
        colors.table = c(CANVAS);
        colors.table_head = c(CARD);
        colors.table_head_foreground = c(TEXT);
        colors.table_row_border = c(EDGE);
    });
    cx.refresh_windows();
}

/// Shows where the keyboard is. It only shows while keys are used, never after a click.
pub fn ring(style: StyleRefinement) -> StyleRefinement {
    style.shadow(vec![BoxShadow::new(px(0.), px(0.), c(FOCUS).into()).spread_radius(px(1.5)).inset()])
}

/// The same around something that has the colour of the ring itself.
pub fn outer_ring(style: StyleRefinement) -> StyleRefinement {
    let line = |color: u32, wide: f32| BoxShadow::new(px(0.), px(0.), c(color).into()).spread_radius(px(wide));
    style.shadow(vec![line(FOCUS, 3.5), line(CARD, 2.)])
}

fn shadow(down: f32, blur: f32, light: f32, dark_: f32) -> BoxShadow {
    BoxShadow::new(px(0.), px(down), black().opacity(if dark() { dark_ } else { light }).into()).blur_radius(px(blur))
}

/// The shadow under a card of the window. It is hardly there.
pub fn lift() -> Vec<BoxShadow> {
    vec![shadow(1., 2., 0.04, 0.2)]
}

/// Lets what goes on below a box fade out instead of being cut off.
pub fn fade(color: u32) -> Background {
    linear_gradient(180., linear_color_stop(c(color).opacity(0.), 0.), linear_color_stop(c(color), 0.9))
}

/// Around the message box: a soft light in the colour of the focus while it is written in.
pub fn glow(on: bool) -> Vec<BoxShadow> {
    let mut all = vec![shadow(4., 16., 0.05, 0.25), shadow(1., 2., 0.04, 0.2)];
    if on {
        all.push(BoxShadow::new(px(0.), px(0.), c(FOCUS).opacity(0.16).into()).spread_radius(px(3.)));
    }
    all
}

/// The shadow under what lies over the window: a menu, a dialog, a message.
pub fn float() -> Vec<BoxShadow> {
    vec![shadow(12., 32., 0.12, 0.45), shadow(2., 6., 0.06, 0.3)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    /// How bright a colour is, as WCAG counts it.
    fn light(color: u32) -> f64 {
        [(24, 0.2126), (16, 0.7152), (8, 0.0722)].iter().map(|(at, share)| {
            let part = f64::from(color >> at & 0xff) / 255.0;
            share * if part <= 0.04045 { part / 12.92 } else { ((part + 0.055) / 1.055).powf(2.4) }
        }).sum()
    }

    fn contrast(ink: u32, paper: u32, dark: bool) -> f64 {
        let (a, b) = (light(listed(ink, dark)), light(listed(paper, dark)));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn everything_can_be_read_in_light_and_dark() {
        let pages = [RAIL, CANVAS, CARD, RAISED, WELL];
        let words = [TEXT, BODY, SOFT, MUTED, FAINT, LIVE, ASK, ASKS, BAD, PROBLEM, BLUE_INK];
        let mut pairs: Vec<(u32, u32)> = pages.iter().flat_map(|page| words.iter().map(|word| (*word, *page))).collect();
        pairs.extend([TEXT, BODY, SOFT, MUTED].map(|word| (word, HOVER)));
        pairs.extend([GREY, BLUE, VIOLET, GREEN, ORANGE, PINK, AMBER, RED].map(|hue| (hue.0, hue.1)));
        pairs.extend([(ON_ACCENT, ACCENT), (ON_ASK, ASK_FILL), (ON_ACCENT, BAD_FILL)]);
        for dark in [false, true] {
            for (word, page) in &pairs {
                let seen = contrast(*word, *page, dark);
                assert!(seen >= 4.5, "{:08x} on {:08x} has {seen:.2}", listed(*word, dark), listed(*page, dark));
            }
            // Edges and signs that say something need less.
            for (sign, page) in [(FOCUS, RAIL), (FOCUS, CANVAS), (FOCUS, RAISED), (EMPTY, CANVAS), (EMPTY, RAISED), (ACCENT, CANVAS), (CLAUDE, CANVAS), (CHATGPT, CANVAS), (GEMINI, CANVAS)] {
                let seen = contrast(sign, page, dark);
                assert!(seen >= 3.0, "{:08x} on {:08x} has {seen:.2}", listed(sign, dark), listed(page, dark));
            }
        }
    }

    #[test]
    fn a_colour_of_someone_else_stays_what_it_is() {
        assert_eq!(c(0xd73a4a), Hsla::from(rgb(0xd73a4a)));
        assert_ne!(TEXT & LISTED, 0);
        assert_eq!(listed(CANVAS, false), 0xffffffff);
    }

    #[test]
    fn follows_the_computer_until_one_is_chosen() {
        let (light, dark) = (WindowAppearance::Light, WindowAppearance::Dark);
        assert_eq!([Look::Computer.is_dark(light), Look::Computer.is_dark(dark)], [false, true]);
        assert_eq!([Look::Light.is_dark(dark), Look::Dark.is_dark(light)], [false, true]);
        for (look, ..) in Look::ALL {
            assert_eq!(Look::read(look.saved().map(|name| name.into()).as_ref()), look);
        }
        assert_eq!(Look::read(Some(&serde_json::json!(7))), Look::Computer);
    }

    /// One scale keeps the window calm. A size that isn't in it doesn't come back by accident.
    #[test]
    fn sizes_and_corners_come_from_the_scales() {
        fn sources(folder: std::path::PathBuf, found: &mut Vec<(String, String)>) {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    sources(path, found);
                } else if path.extension().is_some_and(|kind| kind == "rs") && path.file_name().is_some_and(|name| name != "theme.rs") {
                    found.push((path.display().to_string(), std::fs::read_to_string(&path).unwrap()));
                }
            }
        }
        let mut found = Vec::new();
        sources(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut found);
        assert!(found.len() > 30);
        let spaces = ["gap", "gap_x", "gap_y", "p", "px", "py", "pt", "pb", "pl", "pr", "m", "mx", "my", "mt", "mb", "ml", "mr"];
        for (file, text) in found {
            for (at, line) in text.lines().enumerate() {
                let place = format!("{file}:{}", at + 1);
                for (part, _) in line.match_indices("rgba(").chain(line.match_indices("rgb(")) {
                    panic!("{place}:{part} a colour outside the list");
                }
                for call in ["text_size(px(", "rounded(px("] {
                    // A circle or a sign may work out its own.
                    for (from, _) in line.match_indices(call) {
                        assert!(!line[from + call.len()..].starts_with(|c: char| c.is_ascii_digit()), "{place}: {call} outside the scale");
                    }
                }
                for name in spaces {
                    let call = format!(".{name}(px(");
                    for (from, _) in line.match_indices(&call) {
                        let number: String = line[from + call.len()..].chars().take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-').collect();
                        if let Ok(value) = number.trim_start_matches('-').parse::<f32>() {
                            assert!([0., 1., 2., 4., 6., 8., 12., 16., 20., 24., 32., 40., 48.].contains(&value) || line.contains("// Lines up"), "{place}: {call}{number}");
                        }
                    }
                }
            }
        }
    }
}
