//! The room's header and a workstream's goal. Mirrors `src/components/TopBar.tsx` and `WorkstreamBar.tsx`.

use crate::format::{folder_name, grouped};
use crate::glyphs as glyph;
use crate::icons::{Glyph, icon, tile};
use crate::inspector::Panel;
use crate::menu::Menu;
use crate::sidebar::room_tile;
use crate::theme::*;
use crate::window::{RoomWindow, icon_button, pressable, small_button, tip};
use agent_room_core::context::context_health;
use agent_room_core::model::*;
use agent_room_core::workstream::task_state;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// How many small letters say how many tasks are done, and how many need help.
pub fn progress(tasks: &[WorkstreamTask]) -> String {
    let count = |status| tasks.iter().filter(|t| t.status == status).count();
    let (done, blocked) = (count(TaskStatus::Done), count(TaskStatus::Blocked));
    let text = if tasks.is_empty() { "No tasks yet".to_owned() } else { format!("{done} of {} done", tasks.len()) };
    if blocked > 0 { format!("{text} · {blocked} blocked") } else { text }
}

pub fn state_color(state: &TaskStatus) -> u32 {
    match state {
        TaskStatus::Done => LIVE,
        TaskStatus::Doing => FOCUS,
        TaskStatus::Blocked => ASK,
        _ => IDLE,
    }
}

/// Something in the top line that says one thing and opens more about it.
pub fn fact<T: Styled + InteractiveElement>(this: T) -> T {
    this.flex().flex_none().items_center().gap(px(6.)).h(px(28.)).px(px(6.)).rounded(R_PART).hover(|s| s.bg(c(TINT)).text_color(c(TEXT)))
}

/// Stands between a place and what is open in it.
pub fn slash() -> Div {
    div().flex_none().text_color(c(OFF)).child("/")
}

/// The name of what is open, with its sign.
pub fn named_page(id: &'static str, sign: impl IntoElement, name: SharedString, whole: String) -> Div {
    div().flex().items_center().gap(px(8.)).min_w_0().px(px(6.)).child(sign).child(div().id(id).min_w_0().truncate().font_weight(FontWeight::MEDIUM).text_color(c(TEXT)).tooltip(tip(whole)).child(name))
}

impl RoomWindow {
    /// The line over the cards of the window, with the button that brings the side bar back.
    pub fn top_line(&self, cx: &Context<Self>) -> Div {
        div()
            .flex()
            .items_center()
            .gap(px(2.))
            .flex_none()
            .h(px(TOP))
            .pl(px(if self.fits.bar { 0. } else { GAP }))
            .pr(px(GAP + crate::frame::BUTTONS))
            .text_color(c(MUTED))
            .when(!self.fits.bar, |this| this.child(icon_button("show-sidebar", glyph::PANEL_LEFT, crate::here("Show the sidebar · Ctrl B")).on_click(cx.listener(|this, _, _, cx| this.show_bar(cx)))))
    }

    pub fn render_header(&self, room: &Room, cx: &Context<Self>) -> impl IntoElement + use<> {
        let health = context_health(room, *self.settings.context_budget_tokens);
        let percent = (health.ratio * 100.0).round().min(100.0);
        let pending = room.diff_proposals.iter().filter(|p| p.status == ProposalStatus::Pending).count();
        let first = if pending > 0 {
            Panel::Changes
        } else if room.workstream.is_some() {
            Panel::Tasks
        } else {
            Panel::Memory
        };
        let locked = room.read_only_workspace;
        let folder = room.workspace_path.as_deref();
        // In a narrow window only what can't be found in the panel stays.
        let wide = self.fits.top();
        let value = |id: &'static str, label: String| fact(pressable(id, label.clone())).child(label);
        self.top_line(cx)
            .child(
                fact(pressable("header-folder", "Project folder"))
                    .flex_shrink(1.)
                    .min_w_0()
                    .max_w(relative(0.28))
                    .tooltip(tip(folder.unwrap_or("Choose the folder the agents work in").to_owned()))
                    .on_click(cx.listener(|this, _, window, cx| this.open_folder(window, cx)))
                    .child(icon(glyph::FOLDER_OPEN, 14.0, MUTED))
                    .when(wide >= 620.0, |this| this.child(div().min_w_0().truncate().child(folder.map_or("No project open", folder_name).to_owned()))),
            )
            .child(slash())
            .child(named_page("room-name", room_tile(room.is_workstream()), room.name.clone().into(), room.name.clone()))
            .when(self.can_close_unused(room), |this| this.child(small_button("close-room", glyph::X, 14.0, "Close this new room").on_click(cx.listener(|this, _, window, cx| this.close_unused(window, cx)))))
            .children(self.connection_mark(cx))
            .child(crate::frame::handle(div().flex_1().min_w(px(crate::frame::GRIP)).h_full()))
            .when(health.active > 0 && wide >= 860.0, |this| {
                this.child(
                    value("context", format!("{percent}% context"))
                        .when(percent >= 80.0, |this| this.text_color(c(ASK)))
                        .tooltip(tip(format!("{} of {} context tokens used", grouped(health.used_tokens), grouped(health.budget_tokens))))
                        .on_click(cx.listener(|this, _, _, cx| this.set_panel(Some(Panel::Memory), cx))),
                )
            })
            .when(wide >= 780.0, |this| this.child(value("spend", format!("${:.2}", *self.costs.total_cost_usd)).tooltip(tip("Spent on paid APIs since the last reset. Work on plans isn’t in it. Click for tokens, cache and costs.")).on_click(cx.listener(|this, _, _, cx| this.set_panel(Some(Panel::Costs), cx)))))
            .child(
                fact(pressable("lock", if locked { "Allow file changes" } else { "Lock project files" }))
                    .when(locked, |this| this.bg(c(AMBER_TINT)).text_color(c(AMBER_INK)).hover(|s| s.bg(c(AMBER_TINT)).text_color(c(AMBER_INK))))
                    .tooltip(tip(if locked { "Agents can’t change files. Click to allow it again." } else { "Agents can change files here. Click to lock them, which also stops the work." }))
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_lock(window, cx)))
                    .child(icon(if locked { glyph::LOCK_KEYHOLE } else { glyph::LOCK_KEYHOLE_OPEN }, 14.0, if locked { AMBER_INK } else { MUTED }))
                    .when(wide >= 620.0, |this| this.child(if locked { "Read only" } else { "Writable" })),
            )
            .child(div().flex_none().child(self.render_alerts(cx)))
            .child(
                div()
                    .relative()
                    .flex_none()
                    .child(icon_button("inspector", glyph::PANEL_RIGHT, "Tasks, memory, changes, terminal, costs and GitHub").on_click(cx.listener(move |this, _, _, cx| {
                        let next = if this.panel.is_some() { None } else { Some(first) };
                        this.set_panel(next, cx);
                    })))
                    .when(pending > 0, |this| this.child(badge(pending).absolute().top(px(1.)).right_0())),
            )
            .child(div().flex_none().child(self.menu(Menu::Room, Anchor::TopRight, icon_button("room-actions", glyph::ELLIPSIS, "Room actions"), |this, _, cx| this.room_actions(cx), cx)))
    }

    pub fn render_goal(&self, room: &Room, window: &Window, cx: &Context<Self>) -> impl IntoElement + use<> {
        let key = format!("goal:{}", room.id);
        let full = self.flipped(&key);
        let stream = room.workstream.as_ref();
        let goal = stream.map(|s| s.goal.clone()).unwrap_or_default();
        let tasks = stream.map(|s| s.tasks.as_slice()).unwrap_or_default();
        let kind = match stream.map(|s| &s.template) {
            Some(WorkstreamTemplate::Quality) => glyph::SHIELD_CHECK,
            Some(WorkstreamTemplate::Project) => glyph::BLOCKS,
            Some(WorkstreamTemplate::Research) => glyph::TELESCOPE,
            Some(WorkstreamTemplate::Custom) => glyph::SLIDERS_HORIZONTAL,
            _ => glyph::LAYERS,
        };
        let link = |id: &'static str, glyph: Glyph, label: String, panel: Panel| {
            pressable(id, label.clone())
                .map(fact)
                .text_color(c(MUTED))
                .on_click(cx.listener(move |this, _, _, cx| this.set_panel(Some(panel), cx)))
                .child(icon(glyph, 14.0, MUTED))
                .child(label)
        };
        let running = self.live.busy(&room.id);
        let dot = if tasks.len() > 8 { 5.0 } else { 12.0 };
        div()
            .flex()
            .map(|this| if full { this.items_start() } else { this.items_center() })
            .gap(px(4.))
            .flex_none()
            .min_h(px(40.))
            .py(px(4.))
            .pl(px(12.))
            .pr(px(8.))
            .border_b_1()
            .border_color(c(LINE))
            .child(tile(kind, VIOLET, 20.0).mr(px(2.)).when(full, |this| this.mt(px(4.))))
            .child(
                pressable("goal", if full { "Show less" } else { "Show the full goal" })
                    .aria_expanded(full)
                    .flex()
                    .gap(px(8.))
                    .flex_1()
                    .min_w_0()
                    .p(px(4.))
                    .text_color(c(SOFT))
                    .hover(|s| s.text_color(c(TEXT)))
                    .on_click(self.flip(key, cx))
                    .child(div().flex_none().text_color(c(MUTED)).child("Goal"))
                    .child(if full {
                        div().id("goal-text").flex_1().min_w_0().max_h(window.viewport_size().height * 0.32).overflow_y_scroll().line_height(px(19.)).child(goal).into_any_element()
                    } else {
                        // One line, whatever the goal has in it.
                        div().flex_1().min_w_0().truncate().child(goal.split_whitespace().collect::<Vec<_>>().join(" ")).into_any_element()
                    }),
            )
            .child(link("goal-tasks", glyph::LIST_TODO, progress(tasks), Panel::Tasks).when(!tasks.is_empty(), |this| {
                this.child(div().flex().gap(px(2.)).children(tasks.iter().map(|task| div().w(px(dot)).h(px(4.)).rounded(R_MARK).bg(c(state_color(&task_state(task, running)))))))
            }))
            .child(link("goal-side", glyph::WORKFLOW, "Orchestrator".into(), Panel::Side))
    }
}

/// How many changes wait for an answer.
pub fn badge(count: usize) -> Div {
    div().min_w(px(15.)).h(px(15.)).px(px(4.)).rounded_full().bg(c(ASK_FILL)).text_color(c(ON_ASK)).text_size(TINY).line_height(px(15.)).font_weight(FontWeight::SEMIBOLD).text_center().child(count.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn says_how_far_the_tasks_are() {
        let task = |status| WorkstreamTask { status, ..Default::default() };
        assert_eq!(progress(&[]), "No tasks yet");
        assert_eq!(progress(&[task(TaskStatus::Done), task(TaskStatus::Todo)]), "1 of 2 done");
        assert_eq!(progress(&[task(TaskStatus::Done), task(TaskStatus::Blocked)]), "1 of 2 done · 1 blocked");
    }
}
