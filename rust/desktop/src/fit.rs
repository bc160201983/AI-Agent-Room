//! Where everything goes in a window, by its width and by what the user dragged.

use crate::inspector::Panel;
use crate::tasks::View;
use crate::theme::*;
use crate::window::{RoomWindow, named, tip};
use gpui_kit::*;
use std::collections::BTreeMap;
use std::time::Duration;

/// The width of the side bar until it is dragged.
const BAR: f32 = 240.0;
/// The narrowest and the widest side bar.
const BARS: (f32, f32) = (208.0, 480.0);
/// What a conversation needs, so that it can be read and answered.
const ROOM: f32 = 470.0;
/// What a project's page needs for a list with an issue beside it.
const PAGE: f32 = 580.0;
/// The narrowest panel.
const PANEL: f32 = 352.0;
/// The narrowest panel that has the place of the room. The line over it needs this much.
const ALONE: f32 = 400.0;
/// What stays free beside a side bar that is open over the room, to click it away.
const BESIDE: f32 = 60.0;
const FILE: &str = "layout.json";
/// What the file calls the choice between light and dark. An older version doesn't know it and leaves it out.
const LOOK: &str = "theme";

/// Light or dark, before the folder is open.
pub fn saved_look(folder: &std::path::Path) -> Look {
    let text = std::fs::read_to_string(folder.join(FILE)).unwrap_or_default();
    Look::read(serde_json::from_str::<serde_json::Value>(&text).unwrap_or_default().get(LOOK))
}

/// How wide the user dragged things. The rest has its own width.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Widths {
    bar: Option<f32>,
    panel: Option<f32>,
    board: Option<f32>,
}

impl Widths {
    fn read(saved: &serde_json::Map<String, serde_json::Value>) -> Self {
        let width = |name: &str| saved.get(name).and_then(serde_json::Value::as_f64).map(|width| width as f32).filter(|width| (PANEL.min(BARS.0)..=10_000.0).contains(width));
        Self { bar: width("sidebar"), panel: width("panel"), board: width("board") }
    }

    fn saved(self) -> BTreeMap<&'static str, serde_json::Value> {
        [("sidebar", self.bar), ("panel", self.panel), ("board", self.board)].into_iter().filter_map(|(name, width)| Some((name, width?.round().into()))).collect()
    }

    fn bar(self) -> f32 {
        self.bar.unwrap_or(BAR).clamp(BARS.0, BARS.1)
    }
}

/// An edge that can be dragged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Edge {
    Bar,
    Panel,
}

/// Nothing follows the pointer while an edge is dragged. The edge itself moves.
struct Unseen;

impl Render for Unseen {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// An open panel: how wide it wants to be, and what it can do with.
#[derive(Clone, Copy, Debug)]
struct Wish {
    width: f32,
    least: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Fits {
    /// The whole window.
    pub window: f32,
    /// The side bar stands beside the room. Where it doesn't fit, it opens over the room instead.
    pub bar: bool,
    /// How wide the side bar is, wherever it opens.
    pub side: f32,
    /// How wide the panel is, or 0.
    pub panel: f32,
    /// What the panel can do with, or 0.
    least: f32,
    /// The panel is in the room's place until it is closed.
    pub alone: bool,
    /// What is left for the room, or for the page that is open instead.
    pub main: f32,
}

impl Fits {
    /// How wide the line over the cards is.
    pub fn top(self) -> f32 {
        self.window - if self.bar { self.side } else { 0.0 } - crate::frame::BUTTONS
    }
}

/// The room comes first. A wide panel gives way, then a wide side bar. When that isn't enough the side bar goes, and
/// then the panel takes the room's place.
fn fits(window: f32, bar: bool, wide: f32, wish: Option<Wish>, page: bool) -> Fits {
    let needs = if page { PAGE } else { ROOM };
    let slim = wide.min(BAR);
    let least = wish.map_or(0.0, |wish| wish.least.min(wish.width));
    let panel = wish.map_or(0.0, |wish| {
        let beside = bar && window - least - slim >= needs;
        wish.width.min((window - needs - if beside { wide } else { 0.0 }).max(least))
    });
    let left = window - panel;
    if wish.is_some() && left < needs {
        let bar = bar && window - slim >= ALONE;
        return Fits { window, bar, side: wide.min(window - if bar { ALONE } else { BESIDE }), panel, least, alone: true, main: 0.0 };
    }
    let bar = bar && left - slim >= needs;
    let side = wide.min(if bar { left - needs } else { window - BESIDE });
    Fits { window, bar, side, panel, least, alone: false, main: if bar { left - side } else { left } }
}

/// How wide something becomes when its edge is dragged there. Nothing else has to go for it, but a wide panel gives way
/// to the side bar.
fn dragged(edge: Edge, x: f32, fits: Fits, page: bool) -> f32 {
    let needs = if page { PAGE } else { ROOM };
    match edge {
        Edge::Bar => {
            let most = fits.window - if !fits.bar { BESIDE } else if fits.alone { ALONE } else { fits.least + needs };
            x.clamp(BARS.0, most.clamp(BARS.0, BARS.1))
        }
        Edge::Panel => (fits.window - x).clamp(PANEL, (fits.window - needs - if fits.bar { fits.side } else { 0.0 }).max(PANEL)),
    }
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
    fn on_board(&self) -> bool {
        self.panel == Some(Panel::Tasks) && self.view == View::Board
    }

    /// How wide the open panel would be beside the room.
    fn wish(&self, window: f32) -> Option<Wish> {
        self.panel.filter(|_| self.room_shows())?;
        if self.on_board() {
            return Some(Wish { width: self.widths.board.unwrap_or((window * 0.44).min(660.0)), least: 400.0 });
        }
        let own = if self.room().board().is_some() { 384.0 } else { PANEL };
        Some(Wish { width: self.widths.panel.unwrap_or(own).max(PANEL), least: own })
    }

    /// Finds out what fits in the window as it is now.
    pub fn fit(&mut self, window: &Window) {
        let width = f32::from(window.viewport_size().width);
        self.fits = fits(width, self.sidebar, self.widths.bar(), self.wish(width), self.github.open.is_some());
        // Something else opened over it, or it fits beside the room again.
        if self.fits.bar || self.setup.is_some() || self.prefs.is_some() || self.dialog.is_some() {
            self.drawer = false;
        }
    }

    pub fn read_widths(&mut self) {
        if let Some(engine) = &self.engine {
            let saved = engine.store.read_object(FILE);
            (self.widths, self.look) = (Widths::read(&saved), Look::read(saved.get(LOOK)));
        }
    }

    fn set_width(&mut self, edge: Edge, width: Option<f32>, cx: &mut Context<Self>) {
        let board = self.on_board();
        let place = match edge {
            Edge::Bar => &mut self.widths.bar,
            Edge::Panel if board => &mut self.widths.board,
            Edge::Panel => &mut self.widths.panel,
        };
        if *place != width {
            *place = width;
            cx.notify();
        }
    }

    /// Moves an edge with the pointer, and saves where it is once it was let go.
    pub fn drag_edge(&mut self, edge: Edge, x: Pixels, cx: &mut Context<Self>) {
        let width = dragged(edge, f32::from(x) + GAP / 2.0, self.fits, self.github.open.is_some());
        self.set_width(edge, Some(width), cx);
        if self.moving.is_none() {
            self.moving = Some(edge);
            cx.notify();
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_millis(150)).await;
                    let more = this.update(cx, |this, cx| {
                        let more = cx.has_active_drag();
                        if !more {
                            this.moving = None;
                            this.keep_widths();
                            cx.notify();
                        }
                        more
                    });
                    if !more.unwrap_or(false) {
                        return;
                    }
                }
            })
            .detach();
        }
    }

    /// Paints the window light or dark at once, and saves the choice.
    pub fn choose_look(&mut self, look: Look, window: &Window, cx: &mut Context<Self>) {
        self.look = look;
        paint(look, window.appearance(), cx);
        self.keep_widths();
        cx.notify();
    }

    fn keep_widths(&self) {
        let Some(engine) = self.engine.clone() else { return };
        let mut widths = self.widths.saved();
        widths.extend(self.look.saved().map(|look| (LOOK, look.into())));
        std::thread::spawn(move || drop(engine.store.write_json(FILE, &widths)));
    }

    /// The line between two parts of the window, which can be dragged.
    pub fn edge(&self, edge: Edge, cx: &Context<Self>) -> Stateful<Div> {
        let (name, at) = match edge {
            Edge::Bar => ("Resize the sidebar", self.fits.side),
            Edge::Panel => ("Resize the panel", self.fits.window - self.fits.panel),
        };
        let line = div().absolute().top_0().bottom_0().left(px(3.)).w(px(2.)).rounded_full();
        named(div().id(name).role(Role::Splitter).aria_label(name), &name.into())
            .group("edge")
            .absolute()
            .top(px(TOP + R_CARD.as_f32()))
            .bottom(px(GAP + R_CARD.as_f32()))
            // It fills the space between two cards, with the line in the middle.
            .left(px(at - GAP))
            .w(px(GAP))
            .occlude()
            .cursor_col_resize()
            .tooltip(tip("Drag to resize. Double-click for the usual width."))
            .child(if self.moving == Some(edge) { line.bg(c(FOCUS)) } else { line.group_hover("edge", |s| s.bg(c(EDGE_STRONG))) })
            .on_drag(edge, |_, _, _, cx| cx.new(|_| Unseen))
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    this.set_width(edge, None, cx);
                    this.keep_widths();
                }
            }))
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

    fn wish(width: f32, least: f32) -> Option<Wish> {
        Some(Wish { width, least })
    }

    #[test]
    fn the_room_always_has_enough_space() {
        let shape = |it: Fits| (it.bar, it.side, it.panel, it.alone, it.main);
        let usual = |window: f32, panel: bool| shape(fits(window, true, BAR, wish(PANEL, PANEL).filter(|_| panel), false));
        // Everything fits in a wide window.
        assert_eq!(usual(1430.0, true), (true, 240.0, 352.0, false, 838.0));
        // Half of a wide screen: the side bar makes place for the panel, and comes back when it closes.
        assert_eq!(usual(1024.0, true), (false, 240.0, 352.0, false, 672.0));
        assert_eq!(usual(1024.0, false), (true, 240.0, 0.0, false, 784.0));
        // In a small one the panel takes the room's place.
        assert_eq!(usual(800.0, true), (true, 240.0, 352.0, true, 0.0));
        assert_eq!(usual(600.0, true), (false, 240.0, 352.0, true, 0.0));
        // A hidden side bar stays hidden.
        assert!(!fits(2048.0, false, BAR, None, false).bar);
        // A project's page has two columns, so it needs more.
        assert_eq!((fits(800.0, true, BAR, None, false).bar, fits(800.0, true, BAR, None, true).bar), (true, false));
        // What was dragged wide gives way in a smaller window before anything goes: the panel first, then the side bar.
        assert_eq!(shape(fits(1700.0, true, 400.0, wish(800.0, PANEL), false)), (true, 400.0, 800.0, false, 500.0));
        assert_eq!(shape(fits(1430.0, true, 400.0, wish(800.0, PANEL), false)), (true, 400.0, 560.0, false, 470.0));
        assert_eq!(shape(fits(1150.0, true, 400.0, wish(800.0, PANEL), false)), (true, 328.0, 352.0, false, 470.0));
        for window in 600..2600 {
            for asks in [None, wish(PANEL, PANEL), wish(384.0, 384.0), wish(660.0, 400.0), wish(1500.0, PANEL)] {
                for (wide, page) in [(BARS.0, false), (BAR, false), (BAR, true), (BARS.1, false), (BARS.1, true)] {
                    let it = fits(window as f32, true, wide, asks, page);
                    assert!(it.alone || it.main >= if page { PAGE } else { ROOM }, "{window} {asks:?} {it:?}");
                    assert!(it.side >= wide.min(BAR) && it.side + BESIDE <= it.window, "{window} {asks:?} {it:?}");
                    assert!(it.alone || it.main + it.panel + if it.bar { it.side } else { 0.0 } == it.window, "{window} {asks:?} {it:?}");
                }
            }
        }
    }

    #[test]
    fn an_edge_goes_where_it_is_dragged() {
        for window in [600.0, 850.0, 1024.0, 1300.0, 1430.0, 2048.0] {
            for open in [false, true] {
                let look = |widths: Widths| fits(window, true, widths.bar(), wish(widths.panel.unwrap_or(PANEL), PANEL).filter(|_| open), false);
                let mut widths = Widths::default();
                // All over the window and back. The edge is where the pointer is, and nothing goes.
                for x in (0..=window as i32).chain((0..=window as i32).rev()) {
                    let before = look(widths);
                    let width = dragged(Edge::Bar, x as f32, before, false);
                    widths.bar = Some(width);
                    let after = look(widths);
                    assert_eq!((after.side, after.alone), (width, before.alone), "{window} {x}");
                    // One that was open over the room may fit beside it once it is narrow.
                    assert!(after.bar || !before.bar, "{window} {x}");
                }
                if open && !look(widths).alone {
                    for x in (0..=window as i32).chain((0..=window as i32).rev()) {
                        let before = look(widths);
                        let width = dragged(Edge::Panel, x as f32, before, false);
                        widths.panel = Some(width);
                        let after = look(widths);
                        assert_eq!((after.bar, after.side, after.panel, after.alone), (before.bar, before.side, width, before.alone), "{window} {x}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_wide_panel_gives_way_to_the_side_bar() {
        let before = fits(1430.0, true, BAR, wish(800.0, PANEL), false);
        assert_eq!((before.side, before.panel, before.main), (240.0, 720.0, 470.0));
        let wide = dragged(Edge::Bar, 400.0, before, false);
        let after = fits(1430.0, true, wide, wish(800.0, PANEL), false);
        assert_eq!((after.side, after.panel, after.main), (400.0, 560.0, 470.0));
    }

    #[test]
    fn widths_are_kept_and_nonsense_is_not() {
        let widths = Widths { bar: Some(320.0), panel: None, board: Some(700.0) };
        let serde_json::Value::Object(saved) = serde_json::json!(widths.saved()) else { panic!() };
        assert_eq!(Widths::read(&saved), widths);
        let serde_json::Value::Object(odd) = serde_json::json!({ "sidebar": "wide", "panel": -5, "board": 1e30 }) else { panic!() };
        assert_eq!(Widths::read(&odd), Widths::default());
    }
}
