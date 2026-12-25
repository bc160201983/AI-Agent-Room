//! Rooms on the user's other PCs. Mirrors `src/components/RemoteRoom.tsx`, and their part of `Sidebar.tsx`.
//!
//! The other PC does the work. This one shows the room the way it shows its own, and passes on messages, approvals,
//! Stop and Continue.

use crate::format::{folder_name, plural};
use crate::glyphs as glyph;
use crate::icons::{icon, spinner};
use crate::live::Told;
use crate::theme::*;
use crate::window::{RoomWindow, icon_button, notice_bar, pressable, tip};
use agent_room_core::model::*;
use agent_room_core::rooms::now_ms;
use agent_room_engine::Outcome;
use agent_room_engine::pcs::{Pc, PcEvent, PcState, Pcs};
use agent_room_engine::phones::FullRoom;
use gpui_kit::component::input::{Escape, Textarea};
use gpui_kit::component::message_scroller::MessageScrollerState;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

/// Many changes come together while agents work, so the room is fetched once they settle.
const SETTLE: Duration = Duration::from_millis(150);

/// The room on another PC that is open here.
pub struct Remote {
    pub pc: String,
    /// Its ID there. The same ID may exist here, when a folder was copied, so this window knows it as [`Remote::key`].
    pub room: String,
    /// Missing until the other PC has answered.
    shown: Option<Arc<Room>>,
    earlier: usize,
    problem: Option<String>,
    sending: bool,
    /// Counts the times it was asked for. An answer older than the one on the screen is left out.
    asked: u64,
    /// Which of those times is on the screen.
    seen: u64,
    /// It will be asked for in a moment.
    planned: bool,
}

fn key(pc: &str, room: &str) -> String {
    format!("{pc}/{room}")
}

impl Remote {
    pub fn is(&self, pc: &str, room: &str) -> bool {
        self.pc == pc && self.room == room
    }

    /// The other PC hasn't sent the room yet.
    pub fn opening(&self) -> bool {
        self.shown.is_none()
    }

    pub fn key(&self) -> String {
        key(&self.pc, &self.room)
    }
}

fn state_words(state: PcState) -> (&'static str, u32) {
    match state {
        PcState::Online => ("Connected", TEXT),
        PcState::Connecting => ("Connecting…", MUTED),
        _ => ("Not connected", ASK),
    }
}

/// The user wrote something new there, so the end of the conversation should show.
fn asked_since(before: &Room, room: &Room) -> bool {
    let last = before.messages.last().map(|m| &m.id);
    room.messages.iter().rev().take_while(|m| Some(&m.id) != last).any(|m| m.role == MessageRole::User)
}

/// Why another PC's rooms don't show, or that it has none.
fn pc_note(pc: &Pc) -> Option<(&'static str, bool)> {
    match pc.state {
        PcState::Connecting => Some(("Connecting…", false)),
        PcState::Offline => Some(("Can’t reach it. It may be off or asleep. Trying again.", true)),
        PcState::Unpaired => Some(("No longer paired. Remove it in Settings and pair again.", true)),
        PcState::Online if pc.rooms.is_empty() => Some(("No rooms yet.", false)),
        PcState::Online => None,
    }
}

impl RoomWindow {
    /// The room on the screen, which may be on another PC. What changes a room uses [`RoomWindow::room`] instead.
    pub fn shown(&self) -> Arc<Room> {
        self.remote.as_ref().and_then(|remote| remote.shown.clone()).unwrap_or_else(|| self.room())
    }

    /// A room of another PC was chosen, but isn't here yet.
    pub fn opens_elsewhere(&self) -> bool {
        self.remote.as_ref().is_some_and(Remote::opening)
    }

    /// The name of the other PC whose room is open.
    pub fn away(&self) -> Option<String> {
        self.remote.as_ref().map(|remote| self.other(&remote.pc).map_or_else(|| "the other PC".into(), |pc| pc.name.clone()))
    }

    fn other(&self, id: &str) -> Option<&Pc> {
        self.others.iter().find(|pc| pc.id == id)
    }

    /// Does something on another PC without holding up the window.
    pub fn with_pcs<T: Send + 'static>(&self, window: &Window, cx: &mut Context<Self>, job: impl FnOnce(&Pcs) -> Outcome<T> + Send + 'static, then: impl FnOnce(&mut Self, Outcome<T>, &mut Window, &mut Context<Self>) + 'static) {
        let Some(pcs) = self.pcs.clone() else { return };
        let done = cx.background_executor().spawn(async move { job(&pcs) });
        cx.spawn_in(window, async move |this, cx| {
            let done = done.await;
            this.update_in(cx, |this, window, cx| then(this, done, window, cx)).ok();
        })
        .detach();
    }

    /// Something on another PC is at work, or is being waited for.
    pub fn moves_elsewhere(&self) -> bool {
        self.remote.as_ref().is_some_and(|remote| remote.sending || remote.opening()) || self.others.iter().any(|pc| pc.state == PcState::Online && pc.rooms.iter().any(|room| room.busy))
    }

    // --- Opening and following

    pub fn open_remote(&mut self, pc: &str, room: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.remote.as_ref().is_some_and(|remote| remote.is(pc, room)) {
            return self.focus_prompt(window, cx);
        }
        self.renamed(true, window, cx);
        self.keep_fields(window, cx);
        self.put_away_remote(cx);
        self.close_remote();
        (self.find, self.selection, self.picture, self.menu) = (None, None, None, None);
        self.forget_drawn();
        self.remote = Some(Remote { pc: pc.into(), room: room.into(), shown: None, earlier: 0, problem: None, sending: false, asked: 0, seen: 0, planned: false });
        let hint = self.other(pc).and_then(|other| Some(format!("Message {} on {}", other.rooms.iter().find(|r| r.id == room)?.name, other.name))).unwrap_or_default();
        let draft = self.writing.away_drafts.get(&key(pc, room)).cloned().unwrap_or_default();
        self.writing.remote.update(cx, |state, cx| {
            state.set_value(draft, window, cx);
            state.set_placeholder(hint, window, cx);
        });
        // The message box is drawn when the room is here, and gets the keys then.
        self.focus.focus(window, cx);
        self.ask_remote(window, cx);
        self.start_clock(window, cx);
        cx.notify();
    }

    /// Keeps what was typed for the other PC's room until it is opened again.
    pub fn put_away_remote(&mut self, cx: &App) {
        let Some(remote) = &self.remote else { return };
        self.writing.away_drafts.insert(remote.key(), self.writing.remote.read(cx).value().to_string());
    }

    /// Forgets the other PC's room. What shows instead is up to the caller.
    pub fn close_remote(&mut self) {
        let Some(remote) = self.remote.take() else { return };
        let key = remote.key();
        self.live.runs.remove(&key);
        self.live.asked.remove(&key);
        self.live.asks.retain(|ask| ask.room_id != key);
    }

    /// Gets the room as it is there now.
    fn ask_remote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(remote) = &mut self.remote else { return };
        remote.asked += 1;
        remote.planned = false;
        let (turn, pc, room) = (remote.asked, remote.pc.clone(), remote.room.clone());
        let of = remote.key();
        self.with_pcs(window, cx, move |pcs| pcs.room(&pc, &room), move |this, answer, window, cx| {
            // While agents work, it is asked for again before a slow answer is here.
            let Some(remote) = this.remote.as_mut().filter(|remote| remote.seen < turn && remote.key() == of) else { return };
            remote.seen = turn;
            match answer {
                Ok(full) => this.take_remote(full, window, cx),
                Err(problem) => remote.problem = Some(problem.to_string()),
            }
            cx.notify();
        });
    }

    fn take_remote(&mut self, full: FullRoom, window: &mut Window, cx: &mut Context<Self>) {
        let Some(remote) = &mut self.remote else { return };
        let key = remote.key();
        let mut room = full.room;
        room.id.clone_from(&key);
        let first = remote.shown.is_none();
        let sent = remote.shown.as_ref().is_some_and(|before| asked_since(before, &room));
        let count = room.messages.len();
        (remote.shown, remote.earlier, remote.problem) = (Some(Arc::new(room)), full.earlier, None);
        // A room can be busy before its run says so.
        if full.busy && full.run.is_none() { self.live.asked.insert(key.clone()) } else { self.live.asked.remove(&key) };
        match full.run.filter(|_| full.busy) {
            Some(run) => self.live.runs.insert(key.clone(), run),
            None => self.live.runs.remove(&key),
        };
        self.live.asks.retain(|ask| ask.room_id != key);
        self.live.asks.extend(full.commands.into_iter().map(|mut ask| {
            ask.room_id.clone_from(&key);
            ask
        }));
        if first {
            self.scroller = cx.new(|cx| MessageScrollerState::new(count, cx));
            self.listed = self.shown().messages.iter().map(|m| m.id.clone()).collect();
            cx.observe(&self.scroller, |_, _, cx| cx.notify()).detach();
            if self.focus.is_focused(window) {
                self.focus_prompt(window, cx);
            }
        } else {
            self.refresh(BTreeSet::new(), BTreeSet::new(), true, sent, cx);
        }
        self.start_clock(window, cx);
    }

    /// Takes in what happened on the user's other PCs.
    pub fn hear_pcs(&mut self, event: PcEvent, window: &mut Window, cx: &mut Context<Self>) {
        let open = |this: &Self, pc: &str, room: &str| this.remote.as_ref().is_some_and(|remote| remote.is(pc, room));
        match event {
            PcEvent::List(list) => {
                let there = |list: &[Pc], id: &str| list.iter().find(|pc| pc.id == id).map(|pc| pc.state);
                let before = self.remote.as_ref().and_then(|remote| there(&self.others, &remote.pc));
                self.others = list;
                match self.remote.as_ref().map(|remote| there(&self.others, &remote.pc)) {
                    // The PC was removed, so its room closes.
                    Some(None) => self.show(self.open, window, cx),
                    // Catch up when it comes back.
                    Some(Some(PcState::Online)) if before != Some(PcState::Online) => self.ask_remote(window, cx),
                    _ => {}
                }
                self.start_clock(window, cx);
            }
            PcEvent::Room { pc, room } if open(self, &pc, &room) => {
                if self.remote.as_mut().is_some_and(|remote| !std::mem::replace(&mut remote.planned, true)) {
                    cx.spawn_in(window, async move |this, cx| {
                        cx.background_executor().timer(SETTLE).await;
                        this.update_in(cx, |this, window, cx| if this.remote.as_ref().is_some_and(|remote| remote.planned) { this.ask_remote(window, cx) }).ok();
                    })
                    .detach();
                }
            }
            PcEvent::Stream { pc, room, event } if open(self, &pc, &room) => {
                let mut told = Told::default();
                let key = key(&pc, &room);
                self.live.hear(&key, event, now_ms(), &mut told);
                if let (Some(run), Some(room)) = (self.live.runs.get_mut(&key), self.remote.as_ref().and_then(|remote| remote.shown.as_ref())) {
                    run.forget_written(room);
                }
                self.refresh(told.messages, BTreeSet::new(), false, false, cx);
            }
            _ => return,
        }
        cx.notify();
    }

    // --- What the user does there

    /// Does something in the open room and shows what came of it.
    pub fn act_there(&mut self, window: &mut Window, cx: &mut Context<Self>, job: impl FnOnce(&Pcs, &str, &str) -> Outcome<()> + Send + 'static) {
        let Some(remote) = &self.remote else { return };
        let (pc, room, of) = (remote.pc.clone(), remote.room.clone(), remote.key());
        self.with_pcs(window, cx, move |pcs| job(pcs, &pc, &room), move |this, done, window, cx| {
            // The user may have gone to another room since, and has to know all the same.
            if let Err(problem) = done {
                this.tell(problem.to_string(), cx);
            }
            // After a failure too: a question that was not answered shows again.
            if this.remote.as_ref().is_some_and(|remote| remote.key() == of) {
                this.ask_remote(window, cx);
            }
        });
    }

    /// While agents work there, the message goes to them at their next step, as Send now does here.
    pub fn send_there(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.writing.remote.read(cx).value().trim().to_owned();
        let Some(remote) = self.remote.as_ref().filter(|remote| !text.is_empty() && !remote.sending && remote.shown.is_some()) else { return };
        if self.other(&remote.pc).is_none_or(|pc| pc.state != PcState::Online) {
            return;
        }
        let (pc, room, of) = (remote.pc.clone(), remote.room.clone(), remote.key());
        let now = self.live.busy(&of);
        if let Some(remote) = &mut self.remote {
            remote.sending = true;
        }
        self.start_clock(window, cx);
        self.with_pcs(window, cx, move |pcs| pcs.send(&pc, &room, &text, now).map(|()| text), move |this, sent, window, cx| {
            if let Ok(text) = &sent && this.writing.away_drafts.get(&of).is_some_and(|draft| draft.trim() == text) {
                this.writing.away_drafts.remove(&of);
            }
            let Some(remote) = this.remote.as_mut().filter(|remote| remote.key() == of) else {
                if let Err(problem) = sent {
                    this.tell(format!("Your message was not sent. It is still in that room’s message box. {problem}"), cx);
                }
                return;
            };
            remote.sending = false;
            match sent {
                Ok(text) => {
                    // Something else may be written there by now.
                    this.writing.remote.update(cx, |state, cx| if state.value().trim() == text { state.set_value("", window, cx) });
                    this.ask_remote(window, cx);
                }
                Err(problem) => remote.problem = Some(problem.to_string()),
            }
            cx.notify();
        });
        cx.notify();
    }

    pub fn stop_there(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.act_there(window, cx, |pcs, pc, room| pcs.stop(pc, room));
    }

    // --- Drawing

    pub fn render_remote(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let Some(remote) = &self.remote else { return div() };
        let name = self.away().unwrap_or_default();
        let (state, error) = self.other(&remote.pc).map_or((PcState::Offline, None), |pc| (pc.state, pc.error.clone()));
        let (problem, earlier, room, online) = (remote.problem.clone(), remote.earlier, remote.shown.clone(), state == PcState::Online);
        let trouble = if online {
            problem.clone()
        } else {
            Some(error.unwrap_or_else(|| format!("Can’t reach {name}.")) + if state == PcState::Offline { " Trying again. What you see here may be out of date." } else { "" })
        };
        let bar = |text: String| div().flex_1().min_w_0().child(text);
        let main = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(self.remote_header(&name, state, cx))
            .children(trouble.map(|text| notice_bar(glyph::CIRCLE_ALERT, ASK).child(bar(text))))
            .when(earlier > 0, |this| this.child(notice_bar(glyph::ARCHIVE, MUTED).child(bar(format!("{earlier} earlier messages are only on {name}.")))));
        let Some(room) = room else {
            return main.child(div().flex_1().flex().items_center().justify_center().text_color(c(MUTED)).when(online && problem.is_none(), |this| this.child(div().flex().items_center().gap(px(8.)).child(spinner(16.0, self.beat)).child(format!("Opening the room on {name}…")))));
        };
        self.working = self.live.writing(&room);
        let lines = self.live.work(&room);
        self.docked = Self::with_plan(&room, &self.working, &lines);
        let above = self.render_above(&room, &lines, cx);
        let docked = above.is_some();
        main.child(self.render_timeline(&room, window, cx)).children(above).child(self.remote_box(&room, &name, online, docked, window, cx))
    }

    fn remote_header(&self, name: &str, state: PcState, cx: &Context<Self>) -> Div {
        let Some(remote) = &self.remote else { return div() };
        let pc = self.other(&remote.pc);
        let title = remote.shown.as_ref().map(|room| room.name.clone()).or_else(|| Some(pc?.rooms.iter().find(|r| r.id == remote.room)?.name.clone())).unwrap_or_else(|| "Room".into());
        let tasks = remote.shown.as_deref().map(|room| room.tasks()).unwrap_or_default();
        let done = tasks.iter().filter(|t| t.status == TaskStatus::Done).count();
        let folder = remote.shown.as_ref().and_then(|room| room.workspace_path.clone());
        let about = [Some(name.to_owned()), pc.map(|pc| pc.address.clone()), folder.as_deref().map(|f| folder_name(f).to_owned())].into_iter().flatten().collect::<Vec<_>>().join(" · ");
        let (words, color) = state_words(state);
        div()
            .flex()
            .items_center()
            .gap(px(14.))
            .flex_none()
            .h(px(52.))
            .pl(px(if self.fits.bar { 24. } else { 12. }))
            .pr(px(22.))
            .border_b_1()
            .border_color(c(LINE))
            .text_color(c(MUTED))
            .when(!self.fits.bar, |this| this.child(icon_button("show-sidebar", glyph::PANEL_LEFT, crate::here("Show the sidebar · Ctrl B")).on_click(cx.listener(|this, _, _, cx| this.show_bar(cx)))))
            .child(div().id("room-name").max_w(relative(0.4)).min_w_0().truncate().text_size(px(14.5)).font_weight(FontWeight::MEDIUM).text_color(c(TEXT)).tooltip(tip(title.clone())).child(title))
            .child(div().id("remote-pc").flex().items_center().gap(px(7.)).min_w_0().max_w(relative(0.28)).text_size(px(13.5)).tooltip(tip(about)).child(icon(glyph::MONITOR, 15.0, MUTED)).child(div().min_w_0().truncate().child(name.to_owned())))
            .when(!tasks.is_empty(), |this| this.child(div().flex_none().text_size(px(13.5)).child(format!("{done} of {} done", plural(tasks.len(), "task", "tasks")))))
            .child(div().flex_1())
            .child(
                div()
                    .id("remote-state")
                    .role(Role::Status)
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(13.5))
                    .text_color(c(color))
                    .child(div().size(px(7.)).rounded_full().bg(c(match state {
                        PcState::Online => LIVE,
                        PcState::Connecting => 0x55555d,
                        _ => ASK,
                    })))
                    .child(words),
            )
    }

    fn remote_box(&mut self, room: &Room, name: &str, online: bool, docked: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let busy = self.live.busy(&room.id);
        let hint: SharedString = if busy { "Tell the agents at work. They read it at their next step.".into() } else { format!("Message {} on {name}", room.name).into() };
        if self.writing.remote_hint != hint {
            self.writing.remote_hint = hint.clone();
            self.writing.remote.update(cx, |state, cx| state.set_placeholder(hint, window, cx));
        }
        self.writing.keep_in_view(crate::fit::height(f32::from(window.viewport_size().height), false).lines, cx);
        let writing = self.writing.remote.read(cx).focus_handle(cx).is_focused(window);
        let sending = self.remote.as_ref().is_some_and(|remote| remote.sending);
        let can_send = online && !sending && !self.writing.remote.read(cx).value().trim().is_empty();
        let field = Textarea::new(&self.writing.remote).appearance(false).bordered(false).disabled(!online).aria_label("Message").text_size(px(15.)).line_height(px(23.)).p_0();
        let round = |id: &'static str, label: &'static str| pressable(id, label).flex().flex_none().items_center().justify_center().size(px(33.)).ml(px(5.)).rounded(px(9.));
        let send = round("send", if busy { "Send now" } else { "Send" }).map(|this| {
            if sending {
                this.bg(c(EDGE)).cursor_default().child(spinner(18.0, self.beat))
            } else if can_send {
                this.bg(c(PAPER)).hover(|s| s.bg(c(0xffffff))).tooltip(tip(if busy { "Send now · Enter" } else { "Send · Enter" })).child(icon(glyph::ARROW_UP, 20.0, INK)).on_click(cx.listener(|this, _, window, cx| this.send_there(window, cx)))
            } else {
                this.bg(c(EDGE)).cursor_default().child(icon(glyph::ARROW_UP, 20.0, 0x77777f))
            }
        });
        let stop = round("stop", "Stop run").map(|this| {
            let square = |color: u32| div().size(px(11.)).rounded(px(2.)).bg(c(color));
            if online { this.bg(c(PAPER)).hover(|s| s.bg(c(0xffffff))).tooltip(tip("Stop · Esc")).child(square(INK)).on_click(cx.listener(|this, _, window, cx| this.stop_there(window, cx))) } else { this.bg(c(EDGE)).cursor_default().child(square(0x77777f)) }
        });
        let card = div()
            .id("prompt-box")
            .pt(px(14.))
            .pb(px(10.))
            .px(px(12.))
            .border_1()
            .border_color(c(if writing { 0x4d4d55 } else { EDGE_STRONG }))
            .rounded(px(14.))
            .bg(c(RAISED))
            .shadow_lg()
            .cursor_text()
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                if this.free() && this.remote.as_ref().is_some_and(|remote| this.live.busy(&remote.key())) {
                    this.stop_there(window, cx);
                    cx.stop_propagation();
                }
            }))
            .on_click(cx.listener(|this, _, window, cx| this.focus_prompt(window, cx)))
            .child(div().min_h(px(25.)).mx(px(-6.)).child(field))
            .child(div().flex().items_center().justify_end().mt(px(12.)).cursor_default().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).when(busy, |this| this.child(stop)).child(send));
        let run = self.live.runs.get(&room.id);
        let says = if busy {
            let time = run.map(|run| format!(" · {}", agent_room_core::work::duration((now_ms() - run.start).max(0.0)))).unwrap_or_default();
            div().flex().items_center().gap(px(8.)).child(spinner(12.0, self.beat)).child(div().min_w_0().truncate().child(run.map_or("Working", |run| run.status.as_str()).to_owned() + &time))
        } else {
            div().child(format!("Runs on {name}"))
        };
        let keys = if busy { "Esc to stop" } else { "Enter to send · Shift + Enter for a new line" };
        div()
            .flex()
            .flex_none()
            .justify_center()
            .px(px(GUTTER))
            .pt(px(if docked { 0. } else { 8. }))
            .pb(px(14.))
            .child(div().w_full().max_w(px(COLUMN)).child(card).child(div().flex().items_center().gap(px(16.)).pt(px(10.)).px(px(8.)).text_size(px(13.)).text_color(c(MUTED)).child(says.flex_1().min_w_0()).child(div().flex_none().child(keys))))
    }

    // --- The side bar

    /// The rooms of each other PC, under its name.
    pub fn render_pcs(&self, cx: &Context<Self>) -> Vec<Div> {
        self.others
            .iter()
            .enumerate()
            .map(|(at, pc)| {
                let (words, color) = match pc.state {
                    PcState::Online => ("Online", LIVE),
                    PcState::Connecting => ("Connecting", FAINT),
                    _ => ("Offline", FAINT),
                };
                let head = div()
                    .id(("pc", at))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(9.))
                    .min_h(px(30.))
                    .mt(px(10.))
                    .px(px(10.))
                    .text_size(px(13.))
                    .text_color(c(MUTED))
                    .tooltip(tip(format!("{} · {}", pc.name, pc.address)))
                    .child(div().min_w_0().truncate().child(pc.name.clone()))
                    .child(div().flex_none().text_color(c(color)).child(words));
                let note = pc_note(pc).map(|(text, asks)| div().mx(px(10.)).mb(px(4.)).text_size(px(13.)).line_height(px(19.)).text_color(c(if asks { ASKS } else { MUTED })).child(text));
                let rooms = (pc.state == PcState::Online).then(|| div().flex().flex_col().gap(px(1.)).children(pc.rooms.iter().enumerate().map(|(n, room)| self.remote_row(at, n, pc, room, cx))));
                div().child(head).children(note).children(rooms)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn says_why_the_rooms_of_a_pc_are_missing() {
        let pc = |state| Pc { id: "a".into(), name: "Office".into(), address: "100.1.2.3:47821".into(), added_at: 1.0, state, error: None, rooms: vec![], skew: 0.0 };
        assert_eq!(pc_note(&pc(PcState::Online)), Some(("No rooms yet.", false)));
        assert!(pc_note(&pc(PcState::Offline)).unwrap().0.contains("Trying again"));
        assert!(pc_note(&pc(PcState::Unpaired)).unwrap().1);
        assert_eq!(key("a", "b"), "a/b");
    }

    #[test]
    fn knows_when_a_message_was_sent_there() {
        let room = |ids: &[(&str, MessageRole)]| Room { messages: ids.iter().map(|(id, role)| RoomMessage { id: (*id).into(), role: role.clone(), ..Default::default() }).collect(), ..Default::default() };
        let (me, agent) = (MessageRole::User, MessageRole::Assistant);
        let before = room(&[("1", me.clone()), ("2", agent.clone())]);
        assert!(!asked_since(&before, &before));
        assert!(!asked_since(&before, &room(&[("1", me.clone()), ("2", agent.clone()), ("3", agent.clone())])));
        assert!(asked_since(&before, &room(&[("1", me.clone()), ("2", agent.clone()), ("3", me), ("4", agent)])));
    }
}
