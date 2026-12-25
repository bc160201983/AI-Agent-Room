//! Menus that open from a button, and the buttons, switches and rows the window's forms are made of.
//! Mirrors `src/components/Menu.tsx` and the shared rules in `index.css`.

use crate::glyphs as glyph;
use crate::icons::{Glyph, icon};
use crate::theme::*;
use crate::window::{RoomWindow, pressable, tip};
use gpui_kit::component::Selectable;
use gpui_kit::component::popover::Popover;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// The one menu that is open, by what it belongs to.
#[derive(Clone, Debug, PartialEq)]
pub enum Menu {
    Add,
    Mode,
    Agent,
    Context,
    Autonomy,
    /// Ask another agent about the message with this ID, or hand the room to one.
    Opinion(String),
    HandOff(String),
    /// A choice in the workstream setup, by its name.
    Setup(&'static str),
    /// A choice in the settings, by its name.
    Setting(String),
    Alerts,
    /// What can be done with the open room.
    Room,
    /// A choice about a project on GitHub, by its name.
    GitHub(&'static str),
}

/// What opens a menu. It stays marked while the menu is open.
#[derive(IntoElement)]
pub struct Trigger {
    body: Stateful<Div>,
    open: bool,
}

impl Selectable for Trigger {
    fn selected(mut self, selected: bool) -> Self {
        self.open = selected;
        self
    }

    fn is_selected(&self) -> bool {
        self.open
    }
}

impl RenderOnce for Trigger {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        // While its menu is open, nothing about the button itself should cover the menu.
        self.body.when(self.open, |this| this.relative().bg(c(EDGE)).child(div().absolute().inset_0().occlude()))
    }
}

/// A row in a menu.
pub struct Item {
    id: ElementId,
    label: SharedString,
    icon: Option<AnyElement>,
    detail: Option<SharedString>,
    aside: Option<SharedString>,
    chosen: bool,
    blocked: bool,
    hint: Option<SharedString>,
}

impl Item {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Item { id: id.into(), label: label.into(), icon: None, detail: None, aside: None, chosen: false, blocked: false, hint: None }
    }

    pub fn icon(mut self, icon: impl IntoElement) -> Self {
        self.icon = Some(icon.into_any_element());
        self
    }

    pub fn glyph(self, glyph: Glyph) -> Self {
        self.icon(icon(glyph, 16.0, MUTED))
    }

    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn aside(mut self, aside: impl Into<SharedString>) -> Self {
        self.aside = Some(aside.into());
        self
    }

    pub fn chosen(mut self, chosen: bool) -> Self {
        self.chosen = chosen;
        self
    }

    pub fn hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// Shown, but it can't be chosen now.
    pub fn blocked(mut self, blocked: bool) -> Self {
        self.blocked = blocked;
        self
    }

    /// The finished row. Choosing it closes the menu first.
    pub fn on(self, cx: &Context<RoomWindow>, choose: impl Fn(&mut RoomWindow, &mut Window, &mut Context<RoomWindow>) + 'static) -> Stateful<Div> {
        let row = crate::window::named(div().id(self.id), &self.label)
            .role(Role::MenuItem)
            .aria_label(self.label.clone())
            .flex()
            .items_center()
            .gap(px(11.))
            .w_full()
            .min_h(px(33.))
            .px(px(9.))
            .py(px(5.))
            .rounded(px(8.))
            .text_size(px(13.5))
            .children(self.icon)
            .child(div().flex_1().min_w_0().child(self.label).children(self.detail.map(|text| div().mt(px(1.)).text_size(px(12.5)).line_height(px(17.5)).text_color(c(MUTED)).child(text))))
            .children(self.aside.map(|text| div().flex_none().text_size(px(12.5)).text_color(c(MUTED)).child(text)))
            .when(self.chosen, |this| this.child(icon(glyph::CHECK, 15.0, TEXT)))
            .when_some(self.hint, |this, hint| this.tooltip(tip(hint)));
        if self.blocked {
            return row.opacity(0.45);
        }
        row.tab_index(0).focus_visible(|s| s.bg(c(EDGE))).cursor_pointer().hover(|s| s.bg(c(EDGE))).on_click(cx.listener(move |this, _, window, cx| {
            this.menu = None;
            choose(this, window, cx);
            cx.notify();
        }))
    }
}

/// The words over a part of a menu.
pub fn title(text: impl Into<SharedString>) -> Div {
    div().px(px(9.)).pt(px(7.)).pb(px(4.)).text_size(px(12.5)).text_color(c(MUTED)).child(text.into())
}

pub fn words(text: impl Into<SharedString>) -> Div {
    div().px(px(9.)).pb(px(8.)).text_size(px(13.)).line_height(px(19.5)).text_color(c(SOFT)).child(text.into())
}

pub fn rule() -> Div {
    div().mx(px(4.)).my(px(5.)).h(px(1.)).bg(c(EDGE))
}

/// The surface a menu's rows sit on.
pub fn sheet(width: f32) -> Stateful<Div> {
    div().id("menu").role(Role::Menu).w(px(width)).max_h(px(470.)).overflow_y_scroll().p(px(5.)).border_1().border_color(c(EDGE_STRONG)).rounded(px(12.)).bg(c(RAISED)).shadow_lg().text_color(c(TEXT)).font_weight(FontWeight::NORMAL)
}

/// A rounded button in the message box: an icon, a word and sometimes more.
pub fn chip(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    pressable(id, label).flex().items_center().gap(px(8.)).min_w_0().h(px(32.)).px(px(9.)).rounded(px(8.)).text_size(px(14.)).cursor_pointer().hover(|s| s.bg(c(0x27272c)))
}

/// The shape of a button, before it has its colours.
pub fn plain(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    let label = label.into();
    pressable(id, label)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(7.))
        .min_h(px(32.))
        .px(px(13.))
        .border_1()
        .rounded(px(8.))
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
}

/// An ordinary button with an edge, or the one white button in view.
pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, primary: bool) -> Stateful<Div> {
    plain(id, label).map(|this| if primary { this.border_color(c(PAPER)).bg(c(PAPER)).text_color(c(INK)).focus_visible(outer_ring).hover(|s| s.bg(c(0xffffff))) } else { this.border_color(c(EDGE_STRONG)).text_color(c(TEXT)).hover(|s| s.bg(c(HOVER)).border_color(c(0x46464e))) })
}

/// The same button, smaller, for cards and lists.
pub fn small(id: impl Into<ElementId>, label: impl Into<SharedString>, primary: bool) -> Stateful<Div> {
    button(id, label, primary).min_h(px(27.)).px(px(10.)).rounded(px(7.)).text_size(px(12.5))
}

/// A switch, or its look when it can't be changed.
pub fn switch(on: bool, off_limits: bool) -> Div {
    div().relative().flex_none().w(px(30.)).h(px(18.)).rounded(px(9.)).bg(c(if on { PAPER } else { IDLE })).when(off_limits, |this| this.opacity(0.45)).child(
        div().absolute().top(px(3.)).left(px(if on { 15. } else { 3. })).size(px(12.)).rounded_full().bg(c(if on { INK } else { 0xa4a4ad })),
    )
}

/// A small round or square mark that shows which one is chosen.
pub fn tick(on: bool, round: bool) -> Div {
    div()
        .size(px(15.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .border_1()
        .rounded(px(if round { 8. } else { 4. }))
        .border_color(c(if on { PAPER } else { 0x6b6b74 }))
        .when(on && !round, |this| this.bg(c(PAPER)).child(icon(glyph::CHECK, 11.0, INK)))
        .when(on && round, |this| this.child(div().size(px(7.)).rounded_full().bg(c(PAPER))))
}

/// The arrow keys go through the rows of a menu.
fn arrows(menu: &FocusHandle, event: &KeyDownEvent, window: &mut Window, cx: &mut App) {
    let on = match event.keystroke.key.as_str() {
        "down" => true,
        "up" => false,
        _ => return,
    };
    if event.keystroke.modifiers.modified() {
        return;
    }
    let step = |on: bool, window: &mut Window, cx: &mut App| if on { window.focus_next(cx) } else { window.focus_prev(cx) };
    step(on, window, cx);
    // After the last row comes what is behind the menu, where the keys must not go.
    if !menu.contains_focused(window, cx) {
        step(!on, window, cx);
    }
    cx.stop_propagation();
}

impl RoomWindow {
    /// Opens a menu, or closes the open one.
    pub fn show_menu(&mut self, menu: Option<Menu>, cx: &mut Context<Self>) {
        // The dot on each new alert stays until the list closes.
        if self.menu == Some(Menu::Alerts) {
            self.alerts_seen(cx);
        }
        self.menu = menu;
        cx.notify();
    }

    /// A menu and the button that opens it. Its rows are made only while it is open.
    pub fn menu(&self, which: Menu, anchor: Anchor, trigger: Stateful<Div>, rows: impl Fn(&mut Self, &mut Window, &mut Context<Self>) -> AnyElement + 'static, cx: &Context<Self>) -> Popover {
        let (view, owner) = (cx.weak_entity(), cx.weak_entity());
        let open = self.menu.as_ref() == Some(&which);
        let name = format!("menu-{which:?}");
        Popover::new(SharedString::from(name))
            .anchor(anchor)
            .offset(px(8.))
            .appearance(false)
            .open(open)
            .trigger(Trigger { body: trigger.tab_index(0).focus_visible(ring).aria_expanded(open), open: false })
            .on_open_change(move |open, window, cx| {
                crate::window::settle(window);
                owner.update(cx, |this, cx| this.show_menu(open.then(|| which.clone()), cx)).ok();
            })
            .content(move |state, window, cx| {
                let menu = state.focus_handle(cx);
                let rows = view.update(cx, |this, cx| rows(this, window, cx)).unwrap_or_else(|_| div().into_any_element());
                // The menu has the focus when it opens, so the keys have to arrive here.
                div().track_focus(&menu.clone()).on_key_down(move |event, window, cx| arrows(&menu, event, window, cx)).child(rows)
            })
    }
}
