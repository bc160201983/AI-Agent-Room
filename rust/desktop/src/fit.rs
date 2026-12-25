//! Where everything goes in a window, by its width.

use crate::inspector::Panel;
use crate::tasks::View;
use crate::window::RoomWindow;
use gpui_kit::*;

/// The width of the side bar.
pub const BAR: f32 = 268.0;
/// What a conversation needs, so that it can be read and answered.
const ROOM: f32 = 470.0;
/// What a project's page needs for a list with an issue beside it.
const PAGE: f32 = 580.0;
/// The narrowest panel.
const PANEL: f32 = 344.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Fits {
    /// The whole window.
    pub window: f32,
    /// The side bar stands beside the room. Where it doesn't fit, it opens over the room instead.
    pub bar: bool,
    /// The panel is in the room's place until it is closed.
    pub alone: bool,
    /// What is left for the room, or for the page that is open instead.
    pub main: f32,
}

/// The room comes first. When it would get too narrow the side bar goes, and then the panel takes the room's place.
fn fits(width: f32, bar: bool, panel: Option<f32>, page: bool) -> Fits {
    let needs = if page { PAGE } else { ROOM };
    let left = width - panel.unwrap_or_default();
    if panel.is_some() && left < needs {
        return Fits { window: width, bar: bar && width - BAR >= PANEL, alone: true, main: 0.0 };
    }
    let bar = bar && left - BAR >= needs;
    Fits { window: width, bar, alone: false, main: if bar { left - BAR } else { left } }
}

/// What fits above and under the message box in a window this high.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Height {
    /// How many lines a message shows before it scrolls.
    pub lines: usize,
    /// How many commands or files are offered over the box.
    pub offers: usize,
    /// A room without messages greets with the marks of the agents.
    pub marks: bool,
    /// It also offers a few ways to start.
    pub starters: bool,
}

pub fn height(window: f32, empty: bool) -> Height {
    let (marks, starters) = (window >= 680.0, window >= 520.0);
    // What everything but the message takes, and one line of a message.
    let (rest, line) = (if !empty { 300.0 } else if marks { 600.0 } else if starters { 505.0 } else { 245.0 }, 23.0);
    let offers = ((if empty { window / 2.0 - 179.0 } else { window - 210.0 }) / 33.0).max(0.0) as usize;
    Height { lines: (((window - rest) / line).max(0.0) as usize).clamp(3, 15), offers: offers.clamp(3, 9), marks, starters }
}

impl RoomWindow {
    /// How wide the open panel is beside the room.
    fn panel_width(&self, width: f32) -> Option<f32> {
        let panel = self.panel.filter(|_| self.room_shows())?;
        let stream = self.room().board().is_some();
        Some(if panel == Panel::Tasks && self.view == View::Board {
            // The board gives way before the side bar does.
            let spare = if self.sidebar { width - BAR - ROOM } else { width - ROOM };
            (width * 0.44).min(660.0).min(spare.max(400.0))
        } else if stream {
            382.0
        } else {
            PANEL
        })
    }

    /// Finds out what fits in the window as it is now. Returns the width of the panel.
    pub fn fit(&mut self, window: &Window) -> f32 {
        let width = f32::from(window.viewport_size().width);
        let panel = self.panel_width(width);
        self.fits = fits(width, self.sidebar, panel, self.github.open.is_some());
        // Something else opened over it, or it fits beside the room again.
        if self.fits.bar || self.setup.is_some() || self.prefs.is_some() || self.dialog.is_some() {
            self.drawer = false;
        }
        panel.unwrap_or_default()
    }

    /// Shows the side bar beside the room, or over it in a narrow window.
    pub fn show_bar(&mut self, cx: &mut Context<Self>) {
        self.sidebar = true;
        // It is put away again when it turns out to fit beside the room.
        self.drawer = true;
        cx.notify();
    }

    pub fn hide_bar(&mut self, cx: &mut Context<Self>) {
        if self.fits.bar {
            self.sidebar = false;
        }
        self.drawer = false;
        cx.notify();
    }

    pub fn toggle_bar(&mut self, cx: &mut Context<Self>) {
        if self.fits.bar || self.drawer { self.hide_bar(cx) } else { self.show_bar(cx) }
    }

    /// Something happens in the room, so whatever is in its place goes.
    pub fn back_to_room(&mut self) {
        self.drawer = false;
        if self.fits.alone {
            self.panel = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn a_low_window_keeps_the_message_box_in_view() {
        assert_eq!(height(900.0, false), Height { lines: 15, offers: 9, marks: true, starters: true });
        assert_eq!(height(440.0, false), Height { lines: 6, offers: 6, marks: false, starters: false });
        assert_eq!(height(560.0, true), Height { lines: 3, offers: 3, marks: false, starters: true });
        assert_eq!(height(440.0, true), Height { lines: 8, offers: 3, marks: false, starters: false });
    }

    #[test]
    fn the_room_always_has_enough_space() {
        // Everything fits in a wide window.
        assert_eq!(fits(1430.0, true, Some(344.0), false), Fits { window: 1430.0, bar: true, alone: false, main: 818.0 });
        // Half of a wide screen: the side bar makes place for the panel, and comes back when it closes.
        assert_eq!(fits(1024.0, true, Some(344.0), false), Fits { window: 1024.0, bar: false, alone: false, main: 680.0 });
        assert_eq!(fits(1024.0, true, None, false), Fits { window: 1024.0, bar: true, alone: false, main: 756.0 });
        // In a small one the panel takes the room's place.
        assert_eq!(fits(800.0, true, Some(344.0), false), Fits { window: 800.0, bar: true, alone: true, main: 0.0 });
        assert_eq!(fits(600.0, true, Some(344.0), false), Fits { window: 600.0, bar: false, alone: true, main: 0.0 });
        // A hidden side bar stays hidden.
        assert!(!fits(2048.0, false, None, false).bar);
        // A project's page has two columns, so it needs more.
        assert_eq!((fits(800.0, true, None, false).bar, fits(800.0, true, None, true).bar), (true, false));
        for width in 600..2600 {
            for panel in [None, Some(344.0), Some(382.0), Some(660.0)] {
                for page in [false, true] {
                    let it = fits(width as f32, true, panel, page);
                    assert!(it.alone || it.main >= if page { PAGE } else { ROOM }, "{width} {panel:?} {it:?}");
                }
            }
        }
    }
}
