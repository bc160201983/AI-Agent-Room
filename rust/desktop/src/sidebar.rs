//! Rooms, workstreams, the project folder and the agents. Mirrors `src/components/Sidebar.tsx`.

use crate::glyphs as glyph;
use crate::composer::without_playbook;
use crate::dock::one_line;
use crate::icons::{icon, logo, mark, sign, spinner, tile};
use crate::settings::Page;
use crate::theme::*;
use crate::window::{Dialog, RoomWindow, icon_button, named, pressable, small_button, tip};
use agent_room_core::work::AWAITING_APPROVAL;
use agent_room_core::workstream::task_name;
use agent_room_core::catalog::{PLAYBOOKS, PROVIDERS, short_label};
use agent_room_core::model::*;
use agent_room_engine::pcs::Pc;
use agent_room_engine::phones::{Doing, RoomSummary};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

pub fn section(title: &'static str) -> Div {
    div().flex().items_center().h(px(24.)).mt(px(12.)).mb(px(2.)).pl(px(8.)).text_size(SMALL).font_weight(FontWeight::MEDIUM).text_color(c(FAINT)).child(title)
}

/// How a shortcut is drawn.
pub fn key_cap(keys: impl Into<SharedString>) -> Div {
    div().flex_none().px(px(4.)).border_1().border_color(c(EDGE)).rounded(R_SIGN).text_size(TINY).line_height(px(16.)).text_color(c(FAINT)).child(keys.into())
}

/// The sign of a room, or of a workstream.
pub fn room_tile(stream: bool) -> Div {
    if stream { tile(glyph::WORKFLOW, VIOLET, 20.0) } else { tile(glyph::MESSAGE_SQUARE, BLUE, 20.0) }
}

/// The same while agents work there or wait for the user.
fn room_sign(stream: bool, asks: bool, busy: bool, beat: usize) -> Div {
    if asks { tile(glyph::CIRCLE_ALERT, AMBER, 20.0) } else if busy { div().size(px(20.)).flex_none().flex().items_center().justify_center().child(spinner(14.0, beat)) } else { room_tile(stream) }
}

pub fn row() -> Div {
    div().flex().items_center().gap(px(8.)).w_full().h(px(28.)).pl(px(6.)).pr(px(8.)).rounded(R_PART).text_color(c(SOFT))
}

/// What each agent in a room is doing.
fn agent_lines<'a>(place: &str, work: impl Iterator<Item = (&'a ProviderId, &'a str)>) -> Div {
    div().flex().flex_col().ml(px(32.)).children(work.enumerate().map(|(n, (agent, text))| {
        div()
            .id(SharedString::from(format!("work-{place}-{n}")))
            .flex()
            .items_center()
            .gap(px(6.))
            .min_h(px(20.))
            .text_size(SMALL)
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
        let mark = room_sign(room.workstream, asks, room.busy, self.beat);
        let label = format!("{} on {}", room.name, pc.name);
        let (pc_id, room_id) = (pc.id.clone(), room.id.clone());
        let line = named(row().id(SharedString::from(format!("remote-{at}-{n}"))), &label.clone().into())
            .role(Role::Button)
            .aria_label(label.clone())
            .tab_index(0).focus_visible(ring)
            .cursor_pointer()
            .hover(|s| s.bg(c(TINT)).text_color(c(TEXT)))
            .when(current, |this| this.bg(c(HOVER)).text_color(c(TEXT)))
            .tooltip(tip(if asks { format!("{label} · Waiting for your approval") } else { label }))
            .on_click(cx.listener(move |this, _, window, cx| this.open_remote(&pc_id, &room_id, window, cx)))
            .child(mark)
            .child(div().flex_1().min_w_0().truncate().child(room.name.clone()))
            .children(room.tasks.map(|tasks| div().flex_none().text_size(SMALL).text_color(c(FAINT)).child(format!("{}/{}", tasks.done, tasks.total))));
        let work: &[Doing] = if room.busy { &room.work } else { &[] };
        div().child(line).child(agent_lines(&format!("{at}-{n}"), work.iter().map(|doing| (&doing.agent, doing.text.as_str()))))
    }

    fn room_row(&self, at: usize, cx: &Context<Self>) -> impl IntoElement + use<> {
        let room = &self.rooms[at];
        let tasks = room.tasks();
        let done = tasks.iter().filter(|t| t.status == TaskStatus::Done).count();
        let current = at == self.open && self.room_shows();
        let asks = self.live.asks.iter().any(|ask| ask.room_id == room.id);
        let closes = current && self.can_close_unused(room);
        // What each agent there is doing now, so that work in other rooms can be followed too.
        let work: Vec<_> = self.live.work(room).into_iter().map(|one| {
            let task = one.task.as_ref().and_then(|id| tasks.iter().find(|t| t.id == *id));
            (one.agent, if one.asks { AWAITING_APPROVAL.to_owned() } else { task.map(|t| format!("{} · ", task_name(t))).unwrap_or_default() + &one.now })
        }).collect();
        let list = agent_lines(&format!("{at}"), work.iter().map(|(agent, text)| (agent, text.as_str())));
        let mark = room_sign(room.is_workstream(), asks, self.live.busy(&room.id), self.beat);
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
            .hover(|s| s.bg(c(TINT)).text_color(c(TEXT)))
            .when(current, |this| this.bg(c(HOVER)).text_color(c(TEXT)))
            .when(asks, |this| this.tooltip(tip("Waiting for your approval")))
            // With the second click of a double click another room can be in this place.
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| if event.click_count() < 2 { this.visit(at, window, cx) }))
            .child(mark)
            .child(div().flex_1().min_w_0().truncate().child(room.name.clone()))
            .when(!tasks.is_empty(), |this| this.child(div().flex_none().text_size(SMALL).text_color(c(FAINT)).child(format!("{done}/{}", tasks.len()))))
            .when(!current && self.unused(room), |this| this.child(sign("Draft", GREY)))
            .when(closes, |this| {
                this.child(small_button("close-new", glyph::X, 13.0, "Close this new room").mr(px(-6.)).on_click(cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.close_unused(window, cx);
                })))
            })
            .when(current, |this| {
                let label = if room.is_workstream() { "Rename workstream" } else { "Rename room" };
                this.child(small_button("rename", glyph::PENCIL, 12.0, label).absolute().right(px(if closes { 28. } else { 2. })).bg(c(HOVER)).opacity(0.0).group_hover("room", |s| s.opacity(1.0)).focus_visible(|s| ring(s).opacity(1.0)).on_click(cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.rename(window, cx);
                })))
            });
        div().child(line).child(list)
    }

    pub fn render_sidebar(&self, room: &Room, cx: &Context<Self>) -> impl IntoElement + use<> {
        let (chats, streams) = self.listed_rooms();
        let books = self.flipped("playbooks");
        let folder = room.workspace_path.as_deref();
        let list = div()
            .px(px(8.))
            .pb(px(12.))
            .child(section("Rooms").child(div().flex_1()).child(small_button("archived", glyph::ARCHIVE, 14.0, "Archive and checkpoints").on_click(cx.listener(|this, _, window, cx| this.open_archive(window, cx)))))
            .child(div().flex().flex_col().gap(px(1.)).children(chats.into_iter().map(|at| self.room_row(at, cx))))
            .child(section("Workstreams").child(div().flex_1()).child(small_button("new-stream", glyph::PLUS, 14.0, "New workstream").on_click(cx.listener(|this, _, window, cx| this.new_stream(window, cx)))))
            .child(self.draft_rows(cx))
            .when(streams.is_empty() && self.stream_drafts.is_empty(), |this| this.child(
                named(row().id("start-stream"), &"Start a workstream".into()).role(Role::Button).aria_label("Start a workstream").tab_index(0).focus_visible(ring).cursor_pointer().hover(|s| s.bg(c(TINT)).text_color(c(TEXT))).tooltip(tip("Give agents a goal and let an orchestrator plan and check the work")).on_click(cx.listener(|this, _, window, cx| this.new_stream(window, cx))).child(room_tile(true)).child("Start a workstream"),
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
                    .hover(|s| s.bg(c(TINT)).text_color(c(TEXT)))
                    .on_click(self.flip("playbooks".into(), cx))
                    .child(tile(glyph::SPARKLES, PINK, 20.0))
                    .child(div().flex_1().child("Playbooks"))
                    .child(icon(if books { glyph::CHEVRON_DOWN } else { glyph::CHEVRON_RIGHT }, 14.0, FAINT)),
            )
            .when(books, |this| {
                this.children(PLAYBOOKS.iter().enumerate().map(|(at, book)| {
                    let usable = room.workstream.is_none() && !self.live.busy(&room.id);
                    named(row().id(("playbook", at)), &book.name.into())
                        .pl(px(32.))
                        .text_size(SMALL)
                        .text_color(c(MUTED))
                        .tooltip(tip(book.description))
                        .when(!usable, |this| this.opacity(0.45))
                        .when(usable, |this| this.role(Role::Button).aria_label(book.name).tab_index(0).focus_visible(ring).cursor_pointer().hover(|s| s.bg(c(TINT)).text_color(c(TEXT))).on_click(cx.listener(move |this, _, window, cx| {
                            let typed = this.prompt_text(cx);
                            this.start_playbook(at, without_playbook(&typed), window, cx);
                        })))
                        .child(book.name)
                }))
            });
        let agents = PROVIDERS.iter().filter_map(|id| self.settings.providers.get(id)).filter(|cfg| cfg.enabled).map(|cfg| {
            let label = format!("{}, {} · {} · {}", short_label(&cfg.id), cfg.mode.as_str().to_uppercase(), cfg.model, cfg.role);
            crate::window::named(div().id(SharedString::from(format!("agent-{}", cfg.id))), &short_label(&cfg.id).to_owned().into())
                .size(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .border_1()
                .border_color(c(EDGE))
                .rounded(R_PART)
                .bg(c(CANVAS))
                .relative()
                .role(Role::Button)
                .aria_label(label.clone())
                .tab_index(0).focus_visible(ring)
                .cursor_pointer()
                .hover(|s| s.border_color(c(EDGE_STRONG)))
                .tooltip(tip(label))
                .child(mark(&cfg.id, 15.0))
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
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(TOP))
                    .flex_none()
                    .pl(px(12.))
                    .pr(px(8.))
                    .child(crate::frame::handle(div().flex().flex_1().h_full().items_center().gap(px(8.)).font_weight(FontWeight::SEMIBOLD)).child(logo(20.0)).child("AI Agent Room"))
                    .child(icon_button("hide-sidebar", glyph::PANEL_LEFT, crate::here("Hide the sidebar · Ctrl B")).on_click(cx.listener(|this, _, _, cx| this.hide_bar(cx)))),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(px(6.))
                    .px(px(8.))
                    .pt(px(2.))
                    .child(
                        pressable("open-search", "Search and commands")
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(px(8.))
                            .h(px(28.))
                            .pl(px(8.))
                            .pr(px(4.))
                            .border_1()
                            .border_color(c(EDGE))
                            .rounded(R_PART)
                            .bg(c(CANVAS))
                            .text_color(c(FAINT))
                            .hover(|s| s.border_color(c(EDGE_STRONG)).text_color(c(SOFT)))
                            .on_click(cx.listener(|this, _, window, cx| this.open_palette(window, cx)))
                            .child(icon(glyph::SEARCH, 14.0, FAINT))
                            .child(div().flex_1().child("Search"))
                            .child(key_cap(crate::keys("K"))),
                    )
                    .child(
                        pressable("new-room", "New room")
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(px(28.))
                            .rounded(R_PART)
                            .bg(c(ACCENT))
                            .focus_visible(outer_ring)
                            .hover(|s| s.bg(c(ACCENT_HOVER)))
                            .tooltip(tip(format!("New room · {}", crate::keys("N"))))
                            .on_click(cx.listener(|this, _, window, cx| this.new_room(window, cx)))
                            .child(icon(glyph::PLUS, 16.0, ON_ACCENT)),
                    ),
            )
            .child(div().flex_1().min_h_0().child(div().id("rooms").size_full().overflow_y_scrollbar().child(list)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_none()
                    .min_h(px(44.))
                    .py(px(8.))
                    .px(px(8.))
                    .child(div().flex().flex_wrap().gap(px(4.)).children(agents).when(!self.settings.providers.values().any(|cfg| cfg.enabled), |this| this.child(crate::menu::small("connect-agent", "Connect an agent", false).child("Connect an agent").on_click(cx.listener(|this, _, window, cx| this.open_settings(Page::Agents, window, cx))))))
                    .child(
                        div()
                            .flex()
                            .gap(px(2.))
                            .child(icon_button("settings-button", glyph::SETTINGS_2, format!("Settings · {}", crate::keys(","))).on_click(cx.listener(|this, _, window, cx| this.open_settings(Page::Agents, window, cx))))
                            .child(icon_button("guide", glyph::CIRCLE_HELP, "Quick guide").on_click(cx.listener(|this, _, window, cx| this.open_dialog(Dialog::Guide, window, cx)))),
                    ),
            )
    }
}
