//! Rooms, workstreams, the project folder and the agents. Mirrors `src/components/Sidebar.tsx`.

use crate::glyphs as glyph;
use crate::composer::without_playbook;
use crate::dock::one_line;
use crate::icons::{icon, logo, mark, spinner};
use crate::settings::Page;
use crate::theme::*;
use crate::window::{Dialog, RoomWindow, icon_button, named, pressable, small_button, tip};
use agent_room_core::work::AWAITING_APPROVAL;
use agent_room_core::catalog::{PLAYBOOKS, PROVIDERS, short_label};
use agent_room_core::model::*;
use agent_room_engine::pcs::Pc;
use agent_room_engine::phones::{Doing, RoomSummary};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

pub fn section(title: &'static str) -> Div {
    div().flex().items_center().min_h(px(30.)).mt(px(10.)).pl(px(10.)).text_size(px(13.)).text_color(c(MUTED)).child(title)
}

pub fn row() -> Div {
    div().flex().items_center().gap(px(10.)).w_full().h(px(31.)).px(px(10.)).rounded(px(7.)).text_color(c(SOFT))
}

/// What each agent in a room is doing.
fn agent_lines<'a>(place: &str, work: impl Iterator<Item = (&'a ProviderId, &'a str)>) -> Div {
    div().flex().flex_col().ml(px(36.)).mb(px(3.)).children(work.enumerate().map(|(n, (agent, text))| {
        div()
            .id(SharedString::from(format!("work-{place}-{n}")))
            .flex()
            .items_center()
            .gap(px(7.))
            .min_h(px(22.))
            .text_size(px(13.))
            .text_color(c(if text == AWAITING_APPROVAL { ASK } else { MUTED }))
            .tooltip(tip(format!("{} · {text}", short_label(agent))))
            .child(mark(agent, 12.0))
            .child(div().min_w_0().truncate().child(one_line(text)))
    }))
}

impl RoomWindow {
    /// A room on another PC.
    pub fn remote_row(&self, at: usize, n: usize, pc: &Pc, room: &RoomSummary, cx: &Context<Self>) -> Div {
        let current = self.remote.as_ref().is_some_and(|remote| remote.is(&pc.id, &room.id));
        let asks = room.asking > 0;
        let glyph = if room.workstream { glyph::WORKFLOW } else { glyph::MESSAGE_SQUARE };
        let mark = if asks { icon(glyph::CIRCLE_ALERT, 15.0, ASK).into_any_element() } else if room.busy { spinner(14.0, self.beat).into_any_element() } else { icon(glyph, 15.0, FAINT).into_any_element() };
        let label = format!("{} on {}", room.name, pc.name);
        let (pc_id, room_id) = (pc.id.clone(), room.id.clone());
        let line = named(row().id(SharedString::from(format!("remote-{at}-{n}"))), &label.clone().into())
            .role(Role::Button)
            .aria_label(label.clone())
            .tab_index(0).focus_visible(ring)
            .cursor_pointer()
            .hover(|s| s.bg(rgba(0xffffff08)).text_color(c(TEXT)))
            .when(current, |this| this.bg(c(HOVER)).text_color(c(TEXT)))
            .tooltip(tip(if asks { format!("{label} · Waiting for your approval") } else { label }))
            .on_click(cx.listener(move |this, _, window, cx| this.open_remote(&pc_id, &room_id, window, cx)))
            .child(mark)
            .child(div().flex_1().min_w_0().truncate().child(room.name.clone()))
            .children(room.tasks.map(|tasks| div().flex_none().text_size(px(12.5)).text_color(c(MUTED)).child(format!("{}/{}", tasks.done, tasks.total))));
        let work: &[Doing] = if room.busy { &room.work } else { &[] };
        div().child(line).child(agent_lines(&format!("{at}-{n}"), work.iter().map(|doing| (&doing.agent, doing.text.as_str()))))
    }

    fn room_row(&self, at: usize, cx: &Context<Self>) -> impl IntoElement + use<> {
        let room = &self.rooms[at];
        let tasks = room.tasks();
        let done = tasks.iter().filter(|t| t.status == TaskStatus::Done).count();
        let current = at == self.open && self.room_shows();
        let glyph = if room.is_workstream() { glyph::WORKFLOW } else { glyph::MESSAGE_SQUARE };
        let asks = self.live.asks.iter().any(|ask| ask.room_id == room.id);
        // What each agent there is doing now, so that work in other rooms can be followed too.
        let list = agent_lines(&format!("{at}"), self.live.work(room).iter().map(|line| (&line.agent, line.text.as_str())));
        let mark = if asks { icon(glyph::CIRCLE_ALERT, 15.0, ASK).into_any_element() } else if self.live.busy(&room.id) { spinner(14.0, self.beat).into_any_element() } else { icon(glyph, 15.0, FAINT).into_any_element() };
        if let Some(state) = self.browse.renaming.as_ref().filter(|_| current) {
            return div().child(self.render_renaming(state, cx)).child(list);
        }
        let line = named(row().id(("room", at)), &room.name.clone().into())
            .group("room")
            .relative()
            .role(Role::Button)
            .aria_label(room.name.clone())
            .tab_index(0).focus_visible(ring)
            .cursor_pointer()
            .hover(|s| s.bg(rgba(0xffffff08)).text_color(c(TEXT)))
            .when(current, |this| this.bg(c(HOVER)).text_color(c(TEXT)))
            .when(asks, |this| this.tooltip(tip("Waiting for your approval")))
            .on_click(cx.listener(move |this, _, window, cx| this.show(at, window, cx)))
            .child(mark)
            .child(div().flex_1().min_w_0().truncate().child(room.name.clone()))
            .when(!tasks.is_empty(), |this| this.child(div().flex_none().text_size(px(12.5)).text_color(c(MUTED)).child(format!("{done}/{}", tasks.len()))))
            .when(current, |this| {
                let label = if room.is_workstream() { "Rename workstream" } else { "Rename room" };
                this.child(small_button("rename", glyph::PENCIL, 13.0, label).absolute().right(px(4.)).bg(c(HOVER)).opacity(0.0).group_hover("room", |s| s.opacity(1.0)).focus_visible(|s| ring(s).opacity(1.0)).on_click(cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.rename(window, cx);
                })))
            });
        div().child(line).child(list)
    }

    pub fn render_sidebar(&self, room: &Room, cx: &Context<Self>) -> impl IntoElement + use<> {
        let (streams, chats): (Vec<usize>, Vec<usize>) = (0..self.rooms.len()).partition(|at| self.rooms[*at].is_workstream());
        let books = self.flipped("playbooks");
        let folder = room.workspace_path.as_deref();
        let list = div()
            .px(px(10.))
            .pb(px(14.))
            .child(section("Rooms").child(div().flex_1()).child(small_button("archived", glyph::ARCHIVE, 15.0, "Archive and checkpoints").on_click(cx.listener(|this, _, window, cx| this.open_archive(window, cx)))))
            .child(div().flex().flex_col().gap(px(1.)).children(chats.into_iter().map(|at| self.room_row(at, cx))))
            .child(section("Workstreams").child(div().flex_1()).child(small_button("new-stream", glyph::PLUS, 17.0, "New workstream").on_click(cx.listener(|this, _, window, cx| this.new_stream(window, cx)))))
            .when(streams.is_empty(), |this| this.child(
                named(row().id("start-stream"), &"Start a workstream".into()).role(Role::Button).aria_label("Start a workstream").tab_index(0).focus_visible(ring).cursor_pointer().hover(|s| s.bg(rgba(0xffffff08)).text_color(c(TEXT))).tooltip(tip("Give agents a goal and let an orchestrator plan and check the work")).on_click(cx.listener(|this, _, window, cx| this.new_stream(window, cx))).child(icon(glyph::WORKFLOW, 15.0, FAINT)).child("Start a workstream"),
            ))
            .child(div().flex().flex_col().gap(px(1.)).children(streams.into_iter().map(|at| self.room_row(at, cx))))
            .child(self.projects_heading(cx))
            .child(self.project_rows(cx))
            .children(self.render_pcs(cx))
            .child(section("Workspace").when(folder.is_some(), |this| this.child(div().flex_1()).child(small_button("refresh-files", glyph::REFRESH_CW, 14.0, "Refresh project").on_click(cx.listener(|this, _, window, cx| this.look_at_files(window, cx))))))
            .child(self.render_project(folder, cx))
            .children(self.connection_row(cx))
            .when(self.browse.open && folder.is_some(), |this| this.child(self.render_files(cx)))
            .child(
                named(row().id("playbooks"), &"Playbooks".into())
                    .role(Role::Button)
                    .aria_label("Playbooks")
                    .aria_expanded(books)
                    .tab_index(0).focus_visible(ring)
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff08)).text_color(c(TEXT)))
                    .on_click(self.flip("playbooks".into(), cx))
                    .child(icon(glyph::SPARKLES, 15.0, FAINT))
                    .child(div().flex_1().child("Playbooks"))
                    .child(icon(if books { glyph::CHEVRON_DOWN } else { glyph::CHEVRON_RIGHT }, 15.0, FAINT)),
            )
            .when(books, |this| {
                this.children(PLAYBOOKS.iter().enumerate().map(|(at, book)| {
                    let usable = room.workstream.is_none() && !self.live.busy(&room.id);
                    named(row().id(("playbook", at)), &book.name.into())
                        .pl(px(35.))
                        .text_size(px(13.))
                        .text_color(c(MUTED))
                        .tooltip(tip(book.description))
                        .when(!usable, |this| this.opacity(0.45))
                        .when(usable, |this| this.role(Role::Button).aria_label(book.name).tab_index(0).focus_visible(ring).cursor_pointer().hover(|s| s.bg(rgba(0xffffff08)).text_color(c(TEXT))).on_click(cx.listener(move |this, _, window, cx| {
                            let typed = this.prompt_text(cx);
                            this.start_playbook(at, without_playbook(&typed), window, cx);
                        })))
                        .child(book.name)
                }))
            });
        let agents = PROVIDERS.iter().filter_map(|id| self.settings.providers.get(id)).filter(|cfg| cfg.enabled).map(|cfg| {
            let label = format!("{}, {} · {} · {}", short_label(&cfg.id), cfg.mode.as_str().to_uppercase(), cfg.model, cfg.role);
            crate::window::named(div().id(SharedString::from(format!("agent-{}", cfg.id))), &short_label(&cfg.id).to_owned().into())
                .size(px(30.))
                .flex()
                .items_center()
                .justify_center()
                .border_1()
                .border_color(c(EDGE))
                .rounded(px(8.))
                .bg(c(CARD))
                .relative()
                .role(Role::Button)
                .aria_label(label.clone())
                .tab_index(0).focus_visible(ring)
                .cursor_pointer()
                .hover(|s| s.border_color(c(EDGE_STRONG)))
                .tooltip(tip(label))
                .child(mark(&cfg.id, 17.0))
                .when(self.updates.iter().any(|cli| cli.id == cfg.id && cli.ready()), |this| this.child(div().absolute().top(px(-2.)).right(px(-2.)).size(px(7.)).rounded_full().bg(c(LIVE))))
                .on_click(cx.listener({
                    let id = cfg.id.clone();
                    move |this, _, window, cx| this.manage(id.clone(), window, cx)
                }))
        });
        div()
            .w(px(self.fits.side))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(c(RAIL))
            .border_r_1()
            .border_color(c(LINE))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(11.))
                    .h(px(56.))
                    .flex_none()
                    .pl(px(21.))
                    .pr(px(14.))
                    .text_size(px(15.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(logo(25.0))
                    .child(div().flex_1().child("AI Agent Room"))
                    .child(icon_button("hide-sidebar", glyph::PANEL_LEFT, crate::here("Hide the sidebar · Ctrl B")).on_click(cx.listener(|this, _, _, cx| this.hide_bar(cx)))),
            )
            .child(
                pressable("new-room", "New room")
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .flex_none()
                    .h(px(34.))
                    .mx(px(10.))
                    .px(px(11.))
                    .border_1()
                    .border_color(c(EDGE_STRONG))
                    .rounded(px(8.))
                    .bg(c(CARD))
                    .font_weight(FontWeight::MEDIUM)
                    .hover(|s| s.bg(c(HOVER)))
                    .tooltip(tip(crate::keys("N")))
                    .on_click(cx.listener(|this, _, window, cx| this.new_room(window, cx)))
                    .child(icon(glyph::PLUS, 16.0, TEXT))
                    .child("New room"),
            )
            .child(div().flex_1().min_h_0().child(div().id("rooms").size_full().overflow_y_scrollbar().child(list)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_none()
                    .min_h(px(53.))
                    .py(px(8.))
                    .px(px(14.))
                    .border_t_1()
                    .border_color(c(LINE))
                    .child(div().flex().flex_wrap().gap(px(7.)).children(agents).when(!self.settings.providers.values().any(|cfg| cfg.enabled), |this| this.child(crate::menu::small("connect-agent", "Connect an agent", false).child("Connect an agent").on_click(cx.listener(|this, _, window, cx| this.open_settings(Page::Agents, window, cx))))))
                    .child(
                        div()
                            .flex()
                            .gap(px(4.))
                            .child(icon_button("settings-button", glyph::SETTINGS_2, format!("Settings · {}", crate::keys(","))).on_click(cx.listener(|this, _, window, cx| this.open_settings(Page::Agents, window, cx))))
                            .child(icon_button("guide", glyph::CIRCLE_HELP, "Quick guide").on_click(cx.listener(|this, _, window, cx| this.open_dialog(Dialog::Guide, window, cx)))),
                    ),
            )
    }
}
