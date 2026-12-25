//! Icons, the logo and each agent's mark. Mirrors `src/components/Brand.tsx`.

use crate::glyphs as glyph;
use crate::theme::*;
use agent_room_core::model::{ProviderId, TaskStatus};
use gpui_kit::*;
use std::borrow::Cow;

#[derive(Clone, Copy, PartialEq)]
pub struct Glyph {
    pub path: &'static str,
    pub body: &'static str,
}

/// The pictures in this program. Everything else comes from the toolkit's own set.
pub struct Assets;

fn stroked(size: u32, width: &str, body: &str) -> String {
    format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {size} {size}" fill="none" stroke="black" stroke-width="{width}" stroke-linecap="round" stroke-linejoin="round">{body}</svg>"#)
}

/// One shape, turned around the middle of the mark.
fn around(count: u32, shape: impl Fn(u32) -> String) -> String {
    (0..count).map(|i| format!(r#"<g transform="rotate({} 18 18)">{}</g>"#, f64::from(i) * 360.0 / f64::from(count), shape(i))).collect()
}

fn picture(path: &str) -> Option<String> {
    let filled = |body: &str| format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 36 36" fill="black">{body}</svg>"#);
    Some(match path {
        "mark/claude.svg" => filled(&around(13, |i| {
            format!(r#"<path d="{}"/>"#, if i % 2 == 1 { "M16.1 18 16 2 19 1.5 19.8 18Z" } else { "M16.1 18 16.6 3 20 3.4 19.8 18Z" })
        })),
        "mark/chatgpt.svg" => stroked(36, "2.05", &around(6, |_| r#"<path stroke-linecap="butt" d="M13.2 20.77V10.6l8.4-4.85a7.2 7.2 0 0 1 10.25 8.85"/>"#.into())),
        "mark/gemini.svg" => filled(r#"<path d="M18 0Q20 15.6 36 18 20.5 20.2 18 36 15.8 20.5 0 18 15.5 15.6 18 0"/>"#),
        "logo.svg" => stroked(26, "2.2", r#"<path d="M7.5 18 13 7.5 18.5 18M9.7 14.3h6.6"/>"#),
        "state/todo.svg" => stroked(16, "1.5", r#"<circle cx="8" cy="8" r="6.6"/>"#),
        "state/doing.svg" => stroked(16, "1.5", r#"<circle cx="8" cy="8" r="6.6"/><path stroke="none" fill="black" d="M8 3.6a4.4 4.4 0 0 1 0 8.8Z"/>"#),
        "state/blocked.svg" => stroked(16, "1.5", r#"<circle cx="8" cy="8" r="6.6"/><path stroke="none" fill="black" d="M8 3.6A4.4 4.4 0 1 1 3.6 8H8Z"/>"#),
        "state/check.svg" => stroked(16, "1.5", r#"<path d="m5.2 8.2 2 2 3.6-4"/>"#),
        _ => stroked(24, "1.8", glyph::ALL.iter().find(|g| g.path == path)?.body),
    })
}

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match picture(path) {
            Some(svg) => Ok(Some(Cow::Owned(svg.into_bytes()))),
            None => gpui_kit::assets::Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        gpui_kit::assets::Assets.list(path)
    }
}

pub fn icon(glyph: Glyph, size: f32, color: u32) -> Svg {
    svg().path(glyph.path).size(px(size)).flex_none().text_color(c(color))
}

pub fn logo(size: f32) -> Div {
    div().size(px(size)).flex_none().rounded(px(size * 0.27)).bg(c(TEXT)).child(svg().path("logo.svg").size(px(size)).text_color(c(CANVAS)))
}

pub fn mark(id: &ProviderId, size: f32) -> Svg {
    let (path, color) = match id {
        ProviderId::Claude => ("mark/claude.svg", CLAUDE),
        ProviderId::ChatGpt => ("mark/chatgpt.svg", CHATGPT),
        ProviderId::Gemini => ("mark/gemini.svg", GEMINI),
        ProviderId::Ollama => (glyph::BOX.path, MUTED),
        ProviderId::OpenRouter => (glyph::WAYPOINTS.path, MUTED),
        // An agent that a newer version added.
        ProviderId::Other(_) => (glyph::BOT.path, MUTED),
    };
    svg().path(path).size(px(size)).flex_none().text_color(c(color))
}

/// An agent's mark on its own tile.
pub fn mark_tile(id: Option<&ProviderId>, size: f32) -> Div {
    div().size(px(size)).flex_none().flex().items_center().justify_center().border_1().border_color(c(EDGE)).rounded(R_PART).bg(c(CARD)).child(match id {
        Some(id) => mark(id, (size * 0.58).round()),
        None => icon(glyph::BOT, (size * 0.58).round(), SOFT),
    })
}

/// A small picture on its own colour, so that a list can be told apart at a glance.
pub fn tile(glyph: Glyph, hue: Hue, size: f32) -> Div {
    div().size(px(size)).flex_none().flex().items_center().justify_center().rounded(R_SIGN).bg(c(hue.1)).child(icon(glyph, (size * 0.64).round(), hue.0))
}

/// A word on its own colour, for the state that something is in.
pub fn sign(text: impl Into<SharedString>, hue: Hue) -> Div {
    plate(hue).child(text.into())
}

/// The same with a picture in front of the word.
pub fn picture_sign(glyph: Glyph, text: &'static str, hue: Hue) -> Div {
    plate(hue).child(icon(glyph, 14.0, hue.0)).child(text)
}

fn plate(hue: Hue) -> Div {
    div().flex().flex_none().items_center().gap(px(4.)).h(px(20.)).px(px(6.)).rounded(R_SIGN).bg(c(hue.1)).text_size(SMALL).font_weight(FontWeight::MEDIUM).text_color(c(hue.0)).whitespace_nowrap()
}

/// An empty circle to do, half full and blue in progress, three quarters and amber when blocked, a green check when done.
pub fn state_icon(state: &TaskStatus) -> AnyElement {
    let draw = |path: &'static str, color| svg().path(path).size(px(16.)).flex_none().text_color(c(color));
    match state {
        TaskStatus::Doing => draw("state/doing.svg", FOCUS).into_any_element(),
        TaskStatus::Blocked => draw("state/blocked.svg", ASK).into_any_element(),
        TaskStatus::Done => div().size(px(16.)).flex_none().rounded_full().bg(c(GREEN_TINT)).child(draw("state/check.svg", LIVE)).into_any_element(),
        _ => draw("state/todo.svg", EMPTY).into_any_element(),
    }
}

/// A ring with a part of it in another colour. `from` and `share` are parts of a full turn.
pub fn arc(size: f32, stroke: f32, from: f32, share: f32, track: Hsla, color: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let (middle, radius) = (bounds.center(), (size - stroke) / 2.0);
            let mut draw = |from: f32, share: f32, color: Hsla| {
                let points = (48.0 * share).ceil().max(1.0) as usize;
                let mut path = PathBuilder::stroke(px(stroke));
                for at in 0..=points {
                    let turn = std::f32::consts::TAU * (from + share * at as f32 / points as f32);
                    let place = point(middle.x + px(radius * turn.sin()), middle.y - px(radius * turn.cos()));
                    if at == 0 { path.move_to(place) } else { path.line_to(place) }
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            };
            draw(0.0, 1.0, track);
            if share > 0.0 {
                draw(from, share.min(1.0), color);
            }
        },
    )
    .size(px(size))
    .flex_none()
}

/// The thin ring that means an agent is working. The window's clock turns it, so it costs nothing in between.
pub fn spinner(size: f32, beat: usize) -> impl IntoElement {
    arc(size, 2.0, (beat % 8) as f32 / 8.0, 0.25, c(EDGE_STRONG), c(FOCUS))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn has_every_picture() {
        for glyph in glyph::ALL {
            assert!(picture(glyph.path).unwrap().contains(glyph.body), "{}", glyph.path);
        }
        assert!(picture("glyph/unknown.svg").is_none());
        assert_eq!(picture("mark/claude.svg").unwrap().matches("<path").count(), 13);
    }
}
