//! The top of the window. On Windows the window has no title bar of its own, so the top line holds its buttons and
//! moves it. A Mac and Linux keep the title bar of the system.

use crate::glyphs as glyph;
use crate::icons::icon;
use crate::theme::*;
use crate::window::RoomWindow;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// Whether the window draws its own top.
pub const OWN: bool = cfg!(windows);
/// How wide the three buttons of the window are together.
pub const BUTTONS: f32 = if OWN { 126.0 } else { 0.0 };

/// The least room between the name in the top line and its buttons, so that there is always something to move the window by.
pub const GRIP: f32 = if OWN { 48.0 } else { 0.0 };

/// The part of the top line where nothing else is. The window can be moved with it.
pub fn handle(this: Div) -> Div {
    this.when(OWN, |this| this.window_control_area(WindowControlArea::Drag))
}

/// Moves the window while something else covers it. A click there doesn't reach what is below.
pub fn grip() -> Option<Div> {
    OWN.then(|| handle(div().absolute().top_0().left_0().right_0().h(px(TOP)).occlude()))
}

impl RoomWindow {
    /// The buttons that make the window small, large or close it. The system does what they say, so the usual
    /// snap layouts and the question before closing stay.
    pub fn window_buttons(&self, window: &Window) -> Option<Div> {
        let large = window.is_maximized();
        let one = |id: &'static str, area: WindowControlArea, glyph, size: f32, last: bool| {
            div()
                .id(id)
                .group(id)
                .flex()
                .items_center()
                .justify_center()
                .w(px(BUTTONS / 3.0))
                .h(px(TOP))
                .occlude()
                .hover(move |s| s.bg(c(if last { BAD_FILL } else { HOVER })))
                .window_control_area(area)
                .child(icon(glyph, size, MUTED).group_hover(id, move |s| s.text_color(c(if last { ON_ACCENT } else { TEXT }))))
        };
        OWN.then(|| {
            div()
                .absolute()
                .top_0()
                .right_0()
                .flex()
                .child(one("window-small", WindowControlArea::Min, glyph::MINUS, 14.0, false))
                .child(one("window-large", WindowControlArea::Max, if large { glyph::COPY } else { glyph::SQUARE }, if large { 13.0 } else { 12.0 }, false))
                .child(one("window-close", WindowControlArea::Close, glyph::X, 16.0, true))
        })
    }
}
