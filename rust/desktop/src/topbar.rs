//! The room's header and a workstream's goal. Mirrors `src/components/TopBar.tsx` and `WorkstreamBar.tsx`.

use crate::format::{folder_name, grouped};
use crate::glyphs as glyph;
use crate::icons::{Glyph, icon};
use crate::inspector::Panel;
use crate::menu::Menu;
use crate::theme::*;
use crate::window::{RoomWindow, icon_button, pressable, tip};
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
        TaskStatus::Done => PAPER,
        TaskStatus::Doing => LIVE,
        TaskStatus::Blocked => ASK,
        _ => IDLE,
    }
}

impl RoomWindow {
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
        // In a narrow room only what can't be found in the panel stays.
        let main = self.fits.main;
        let fact = |id: &'static str, label: String| pressable(id, label.clone()).flex().items_center().flex_none().h(px(32.)).text_size(px(13.5)).hover(|s| s.text_color(c(TEXT))).child(label);
        div()
            .flex()
            .items_center()
            .gap(px(14.))
            .flex_none()
            .h(px(52.))
            .pl(px(if self.fits.bar { 24. } else { 12. }))
            .pr(px(14.))
            .border_b_1()
            .border_color(c(LINE))
            .text_color(c(MUTED))
            .when(!self.fits.bar, |this| this.child(icon_button("show-sidebar", glyph::PANEL_LEFT, crate::here("Show the sidebar · Ctrl B")).on_click(cx.listener(|this, _, _, cx| this.show_bar(cx)))))
            .child(div().id("room-name").max_w(relative(0.34)).min_w_0().truncate().text_size(px(14.5)).font_weight(FontWeight::MEDIUM).text_color(c(TEXT)).tooltip(tip(room.name.clone())).child(room.name.clone()))
            .child(
                pressable("header-folder", "Project folder")
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .min_w_0()
                    .max_w(relative(0.28))
                    .text_size(px(13.5))
                    .hover(|s| s.text_color(c(TEXT)))
                    .tooltip(tip(folder.unwrap_or("Choose the folder the agents work in").to_owned()))
                    .on_click(cx.listener(|this, _, window, cx| this.open_folder(window, cx)))
                    .child(icon(glyph::FOLDER_OPEN, 15.0, MUTED).flex_none())
                    .when(main >= 560.0, |this| this.child(div().min_w_0().truncate().child(folder.map_or("No project open", folder_name).to_owned()))),
            )
            .children(self.connection_mark(cx))
            .child(div().flex_1())
            .when(health.active > 0 && main >= 740.0, |this| {
                this.child(
                    fact("context", format!("{percent}% context"))
                        .when(percent >= 80.0, |this| this.text_color(c(ASK)))
                        .tooltip(tip(format!("{} of {} context tokens used", grouped(health.used_tokens), grouped(health.budget_tokens))))
                        .on_click(cx.listener(|this, _, _, cx| this.set_panel(Some(Panel::Memory), cx))),
                )
            })
            .when(main >= 660.0, |this| this.child(fact("spend", format!("${:.2}", *self.costs.total_cost_usd)).tooltip(tip("Spent on paid APIs since the last reset. Work on plans isn’t in it. Click for tokens, cache and costs.")).on_click(cx.listener(|this, _, _, cx| this.set_panel(Some(Panel::Costs), cx)))))
            .child(
                pressable("lock", if locked { "Allow file changes" } else { "Lock project files" })
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .flex_none()
                    .text_size(px(13.5))
                    .when(locked, |this| this.text_color(c(ASK)))
                    .when(!locked, |this| this.hover(|s| s.text_color(c(TEXT))))
                    .tooltip(tip(if locked { "Agents can’t change files. Click to allow it again." } else { "Agents can change files here. Click to lock them, which also stops the work." }))
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_lock(window, cx)))
                    .child(icon(if locked { glyph::LOCK_KEYHOLE } else { glyph::LOCK_KEYHOLE_OPEN }, 14.0, if locked { ASK } else { MUTED }))
                    .when(main >= 560.0, |this| this.child(if locked { "Read only" } else { "Writable" })),
            )
            .child(div().flex_none().mr(px(-10.)).child(self.render_alerts(cx)))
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
            .child(div().flex_none().ml(px(-10.)).child(self.menu(Menu::Room, Anchor::TopRight, icon_button("room-actions", glyph::ELLIPSIS, "Room actions"), |this, _, cx| this.room_actions(cx), cx)))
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
                .flex()
                .items_center()
                .gap(px(8.))
                .flex_none()
                .h(px(29.))
                .px(px(9.))
                .rounded(px(7.))
                .text_color(c(MUTED))
                .hover(|s| s.bg(c(HOVER)).text_color(c(TEXT)))
                .on_click(cx.listener(move |this, _, _, cx| this.set_panel(Some(panel), cx)))
                .child(icon(glyph, 15.0, MUTED))
                .child(label)
        };
        let running = self.live.busy(&room.id);
        let dot = if tasks.len() > 8 { 5.0 } else { 13.0 };
        div()
            .flex()
            .map(|this| if full { this.items_start() } else { this.items_center() })
            .gap(px(4.))
            .flex_none()
            .min_h(px(40.))
            .py(px(4.))
            .pl(px(24.))
            .pr(px(14.))
            .border_b_1()
            .border_color(c(LINE))
            .text_size(px(13.5))
            .child(icon(kind, 15.0, MUTED).mr(px(5.)).when(full, |this| this.mt(px(8.))))
            .child(
                pressable("goal", if full { "Show less" } else { "Show the full goal" })
                    .aria_expanded(full)
                    .flex()
                    .gap(px(9.))
                    .flex_1()
                    .min_w_0()
                    .p(px(4.))
                    .text_color(c(SOFT))
                    .hover(|s| s.text_color(c(TEXT)))
                    .on_click(self.flip(key, cx))
                    .child(div().flex_none().text_color(c(MUTED)).child("Goal"))
                    .child(if full {
                        div().id("goal-text").flex_1().min_w_0().max_h(window.viewport_size().height * 0.32).overflow_y_scroll().line_height(px(20.)).child(goal).into_any_element()
                    } else {
                        // One line, whatever the goal has in it.
                        div().flex_1().min_w_0().truncate().child(goal.split_whitespace().collect::<Vec<_>>().join(" ")).into_any_element()
                    }),
            )
            .child(link("goal-tasks", glyph::LIST_TODO, progress(tasks), Panel::Tasks).when(!tasks.is_empty(), |this| {
                this.child(div().flex().gap(px(3.)).children(tasks.iter().map(|task| div().w(px(dot)).h(px(4.)).rounded(px(2.)).bg(c(state_color(&task_state(task, running)))))))
            }))
            .child(link("goal-side", glyph::MESSAGE_CIRCLE_QUESTION, "Side chat".into(), Panel::Side))
    }
}

/// How many changes wait for an answer.
pub fn badge(count: usize) -> Div {
    div().min_w(px(15.)).h(px(15.)).px(px(4.)).rounded(px(8.)).bg(c(ASK)).text_color(c(0x1f1503)).text_size(px(10.)).line_height(px(15.)).font_weight(FontWeight::SEMIBOLD).text_center().child(count.to_string())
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
