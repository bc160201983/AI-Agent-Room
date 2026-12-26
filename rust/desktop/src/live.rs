//! Rooms at work: what the engine reports, and what the window asks of it. Mirrors the event handling in `src/App.tsx`.
//!
//! The engine runs on its own threads and saves everything itself. The window only follows, so a slow disk or a busy
//! agent never holds up what is on the screen.

use crate::composer::Draft;
use crate::window::RoomWindow;
use agent_room_core::catalog::short_label;
use agent_room_core::model::*;
use agent_room_core::rooms::now_ms;
use agent_room_core::work::{AtWork, LiveRun, at_work, merge_plan, merge_step, working_replies};
use agent_room_core::workstream::stream_agents;
use agent_room_engine::attachments::{Attachment, Queued, Unsent, save_queues, save_unsent};
use agent_room_engine::{CommandRequest, Engine, Event, Outcome, SendOptions};
use gpui_kit::*;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

/// Sent when only files were attached.
pub const REVIEW_FILES: &str = "Review the attached files.";

/// How much of a room's terminal output is kept.
const LOG: usize = 30_000;

/// What the commands in a room wrote.
#[derive(Default)]
pub struct Log {
    pub text: String,
    /// A command of the user is running.
    pub running: bool,
}

impl Log {
    pub fn add(&mut self, text: &str) {
        self.text += text;
        if self.text.len() > LOG {
            let start = self.text.ceil_char_boundary(self.text.len() - LOG);
            self.text.drain(..start);
        }
    }
}

/// What is going on in every room.
#[derive(Default)]
pub struct Live {
    pub runs: HashMap<String, LiveRun>,
    /// Rooms that were asked to work and have not started yet. A second message would stop the first, so they are busy.
    pub asked: HashSet<String>,
    pub queues: BTreeMap<String, Vec<Queued>>,
    /// Waiting messages the working agent reads at its next step, by their IDs.
    pub passed: HashSet<String>,
    /// Rooms whose waiting messages stay until the user goes on.
    pub paused: HashSet<String>,
    pub asks: Vec<CommandRequest>,
    /// Rooms whose side chat is being answered.
    pub answering: HashSet<String>,
    pub logs: HashMap<String, Log>,
}

/// What an event changes on the screen, besides the room itself.
#[derive(Debug, Default, PartialEq)]
pub struct Told {
    /// Something to say for a moment.
    pub say: Option<String>,
    /// Messages whose height may be different now.
    pub messages: BTreeSet<String>,
    /// File changes that may read differently now. All of them when the whole room was replaced.
    pub changes: BTreeSet<String>,
    pub replaced: bool,
    pub queues: bool,
    /// A message from the user was added, so the end of the conversation should show.
    pub sent: bool,
}

/// Keeps what the screen already knows when it is a few steps ahead of the saved room.
fn catch_up(shown: &Room, mut saved: Arc<Room>) -> Option<Arc<Room>> {
    let revision = |room: &Room| room.revision.map_or(0.0, |n| *n);
    if revision(&saved) < revision(shown) {
        return None;
    }
    // Only the latest messages are ever being written.
    let recent = |room: &Room| room.messages.len().saturating_sub(60);
    let mut ahead = Vec::new();
    for (at, message) in saved.messages.iter().enumerate().skip(recent(&saved)) {
        let Some(known) = shown.messages[recent(shown)..].iter().find(|m| m.id == message.id) else { continue };
        let steps = (known.steps().len() > message.steps().len()).then(|| known.steps.clone());
        let newer: Vec<&AgentPlan> = known.plans().iter().filter(|plan| message.plans().iter().find(|p| p.provider_id == plan.provider_id).is_none_or(|p| p.updated_at < plan.updated_at)).collect();
        if steps.is_some() || !newer.is_empty() {
            ahead.push((at, steps, newer.into_iter().cloned().collect::<Vec<_>>()));
        }
    }
    if !ahead.is_empty() {
        let room = Arc::make_mut(&mut saved);
        for (at, steps, plans) in ahead {
            let message = &mut room.messages[at];
            if let Some(steps) = steps {
                message.steps = steps;
            }
            for plan in plans {
                merge_plan(message.plans.get_or_insert_default(), plan);
            }
        }
    }
    Some(saved)
}

fn written<'a>(room: &'a mut Room, id: &str) -> Option<&'a mut RoomMessage> {
    room.messages.iter_mut().rev().find(|m| m.id == id)
}

/// Puts an event into the room on the screen. The first change after a save copies the room once; later ones don't.
fn follow(room: &mut Arc<Room>, event: Event, told: &mut Told) {
    match event {
        Event::RoomUpdated(saved) => {
            if let Some(next) = catch_up(room, saved) {
                *room = next;
                told.replaced = true;
            }
        }
        Event::MessageAdded(message) => {
            if !room.messages.iter().rev().any(|m| m.id == message.id) {
                told.sent |= message.role == MessageRole::User;
                Arc::make_mut(room).messages.push(Arc::unwrap_or_clone(message));
            }
        }
        Event::MessageUpdated(message) => {
            told.messages.insert(message.id.clone());
            if let Some(known) = written(Arc::make_mut(room), &message.id) {
                *known = Arc::unwrap_or_clone(message);
            }
        }
        Event::Step { message_id, step } => {
            if let Some(message) = written(Arc::make_mut(room), &message_id) {
                merge_step(message.steps.get_or_insert_default(), step);
            }
            told.messages.insert(message_id);
        }
        Event::Plan { message_id, plan } => {
            if let Some(message) = written(Arc::make_mut(room), &message_id) {
                merge_plan(message.plans.get_or_insert_default(), plan);
            }
            told.messages.insert(message_id);
        }
        Event::ChangeProposed(change) | Event::ChangeUpdated(change) => {
            let changes = &mut Arc::make_mut(room).diff_proposals;
            told.changes.insert(change.id.clone());
            match changes.iter_mut().find(|p| p.id == change.id) {
                Some(known) => *known = Arc::unwrap_or_clone(change),
                None => changes.insert(0, Arc::unwrap_or_clone(change)),
            }
        }
        Event::StreamUpdated(stream) => Arc::make_mut(room).workstream = Some(Arc::unwrap_or_clone(stream)),
        Event::MemoryUpdated(memory) => Arc::make_mut(room).memory = Arc::unwrap_or_clone(memory),
        _ => {}
    }
}

impl Live {
    pub fn busy(&self, room: &str) -> bool {
        self.runs.contains_key(room) || self.asked.contains(room)
    }

    /// Whether the oldest waiting message can go to its room now.
    fn next(&self, room: &str) -> bool {
        !self.busy(room) && !self.paused.contains(room) && self.queues.get(room).is_some_and(|q| !q.is_empty())
    }

    fn take(&mut self, room: &str, id: &str) -> Option<Queued> {
        let queue = self.queues.get_mut(room)?;
        let at = queue.iter().position(|q| q.id == id)?;
        self.passed.remove(id);
        Some(queue.remove(at))
    }

    /// Forgets a room that is gone.
    pub fn forget(&mut self, room: &str) {
        self.runs.remove(room);
        self.asked.remove(room);
        for item in self.queues.remove(room).into_iter().flatten() {
            self.passed.remove(&item.id);
        }
        self.paused.remove(room);
        self.asks.retain(|ask| ask.room_id != room);
        self.answering.remove(room);
        self.logs.remove(room);
    }

    /// Follows a run. Returns the event when it is about the room itself.
    pub fn hear(&mut self, room: &str, event: Event, now: f64, told: &mut Told) -> Option<Event> {
        match event {
            Event::RunStarted { run_id, at, lead } => {
                self.asked.remove(room);
                self.runs.insert(room.to_owned(), LiveRun::new(run_id, at, lead));
            }
            Event::Status { text } => {
                if let Some(run) = self.runs.get_mut(room) {
                    run.status(text, now);
                }
            }
            Event::Progress { agent, text, at, message_id, phase } => {
                if let Some(run) = self.runs.get_mut(room) {
                    told.messages.extend(message_id.clone());
                    run.progress(agent, text, message_id, phase, Some(at));
                }
            }
            Event::CommandRequested(request) => {
                self.asks.retain(|ask| ask.id != request.id);
                self.asks.push(request);
            }
            Event::CommandResolved { request_id } => self.asks.retain(|ask| ask.id != request_id),
            Event::NotesRead { note_ids, .. } => {
                if let Some(queue) = self.queues.get_mut(room) {
                    queue.retain(|q| !note_ids.contains(&q.id));
                    told.queues = true;
                }
                self.passed.retain(|id| !note_ids.contains(id));
            }
            Event::Failed { error } => {
                self.paused.insert(room.to_owned());
                told.say = Some(error);
            }
            Event::RunEnded { stopped } => {
                if stopped {
                    self.paused.insert(room.to_owned());
                }
                // A message the agent didn't get to read is sent as the next message instead.
                for item in self.queues.get(room).into_iter().flatten() {
                    self.passed.remove(&item.id);
                }
                // The heights of what was being written change when the live parts go.
                if let Some(run) = self.runs.remove(room) {
                    told.messages.extend(run.texts.into_keys());
                    told.messages.extend(run.message_id);
                }
            }
            Event::StoodIn { to, .. } => told.say = Some(format!("Switched to {}", short_label(&to))),
            Event::Escalated { reason, .. } => told.say = Some(reason),
            Event::SideEnded { error } => {
                self.answering.remove(room);
                told.say = error;
            }
            Event::MessageUpdated(message) => {
                // What was being written is a part of the reply now.
                if let Some(run) = self.runs.get_mut(room) {
                    run.texts.remove(&message.id);
                }
                return Some(Event::MessageUpdated(message));
            }
            Event::Terminal { text, .. } => self.logs.entry(room.to_owned()).or_default().add(&text),
            Event::TerminalDone(ran) => {
                let end = if ran.killed { "Stopped".into() } else { format!("Exit {}", ran.exit()) };
                self.logs.entry(room.to_owned()).or_default().add(&format!("\n[{end} · {} ms]\n", ran.duration_ms));
            }
            Event::UsageAlert(alert) => told.say = Some(alert.title),
            Event::Compacted(_) | Event::Costs { .. } | Event::Used(_) | Event::Shortened(_) => {}
            other => return Some(other),
        }
        None
    }

    /// The replies being written now. While another agent reviews a change, the reply it belongs to is still at work.
    pub fn writing(&self, room: &Room) -> BTreeSet<String> {
        let run = self.runs.get(&room.id);
        let mut ids = working_replies(run, room);
        if let Some(run) = run.filter(|_| ids.is_empty()) {
            ids.extend(room.messages.iter().rev().find(|m| m.role == MessageRole::Assistant && *m.timestamp >= run.start).map(|m| m.id.clone()));
        }
        ids
    }

    /// The agents that wait for an answer in a room, with the time they asked.
    pub fn asking(&self, room: &str) -> Vec<(ProviderId, f64)> {
        self.asks.iter().filter(|ask| ask.room_id == room).map(|ask| (ask.provider_id.clone(), ask.requested_at)).collect()
    }

    /// Every agent at work in a room, and what it does now.
    pub fn work(&self, room: &Room) -> Vec<AtWork> {
        at_work(room, self.runs.get(&room.id), &self.asking(&room.id), now_ms())
    }
}

/// Where a message goes back to when it could not be sent.
pub enum Back {
    /// Into the message box, before what is written there by now.
    Box(Draft),
    /// To the front of the waiting messages.
    Queue(Queued),
}

impl RoomWindow {
    pub fn place(&self, room: &str) -> Option<usize> {
        self.rooms.iter().position(|r| r.id == room)
    }

    /// Takes in what happened since the last look.
    pub fn hear(&mut self, events: Vec<(String, Event)>, window: &mut Window, cx: &mut Context<Self>) {
        self.notes.take();
        let now = now_ms();
        let mut told: HashMap<String, Told> = HashMap::new();
        let mut files = false;
        for (room, event) in events {
            if let Event::RoomMade(made) = event {
                self.room_made(made, cx);
                continue;
            }
            if let Event::RoomGone { next } = event {
                self.room_gone(&room, next, window, cx);
                told.remove(&room);
                continue;
            }
            match &event {
                Event::GitHub { repo } => {
                    self.github_changed(repo.clone());
                    continue;
                }
                Event::GitHubNews(_) => {
                    self.notice_event(&room, &event, window, cx);
                    continue;
                }
                _ => {}
            }
            let told = told.entry(room.clone()).or_default();
            match &event {
                Event::Costs { costs, .. } => self.costs = Arc::unwrap_or_clone(costs.clone()).into(),
                Event::Used(entry) => self.used(entry),
                Event::Shortened(made) => self.made_shorter(made),
                _ => {}
            }
            // A question can also come from a phone.
            if matches!(event, Event::RoomUpdated(_)) && self.engine.as_ref().is_some_and(|engine| engine.is_answering_side(&room)) {
                self.live.answering.insert(room.clone());
            }
            // Someone may have asked again right after stopping. Only the last answer ends the waiting.
            if matches!(event, Event::SideEnded { .. }) && self.engine.as_ref().is_some_and(|engine| engine.is_answering_side(&room)) {
                continue;
            }
            self.notice_event(&room, &event, window, cx);
            let (written, done) = (matches!(event, Event::Terminal { .. }), matches!(event, Event::TerminalDone(_)));
            if let Some(event) = self.live.hear(&room, event, now, told)
                && let Some(at) = self.place(&room)
            {
                follow(&mut self.rooms[at], event, told);
            }
            if done && let (Some(engine), Some(log)) = (&self.engine, self.live.logs.get_mut(&room)) {
                log.running = engine.in_terminal(&room);
            }
            if (written || done) && self.rooms.get(self.open).is_some_and(|open| open.id == room) {
                self.follow_log();
            }
            // Agents may have made or changed files.
            files |= done;
        }
        let open = self.room().id.clone();
        let mut queues = false;
        for (room, told) in told {
            queues |= told.queues;
            files |= room == open && !told.changes.is_empty();
            if let Some(text) = told.say {
                self.tell(text, cx);
            }
            if room == open && self.room_shows() {
                self.refresh(told.messages, told.changes, told.replaced, told.sent, cx);
            }
        }
        if queues {
            self.keep_queues(cx);
        }
        if files {
            self.look_at_files(window, cx);
        }
        self.follow_github(window, cx);
        self.send_waiting(window, cx);
        self.start_clock(window, cx);
        self.follow_tray();
        cx.notify();
    }

    /// Shows a room the way it was just saved.
    pub fn take_room(&mut self, room: Arc<Room>, cx: &mut Context<Self>) {
        let Some(at) = self.place(&room.id) else { return };
        let mut told = Told::default();
        follow(&mut self.rooms[at], Event::RoomUpdated(room), &mut told);
        if at == self.open && self.room_shows() {
            self.refresh(told.messages, told.changes, told.replaced, false, cx);
        }
        cx.notify();
    }

    /// Brings the list of messages in line with the open room.
    pub fn refresh(&mut self, messages: BTreeSet<String>, changes: BTreeSet<String>, replaced: bool, sent: bool, cx: &mut Context<Self>) {
        let room = self.shown();
        if replaced {
            self.diffs.clear();
        }
        for id in changes {
            self.diffs.remove(&id);
        }
        let ids = || room.messages.iter().map(|m| &m.id);
        let same = self.listed.len() == room.messages.len() && self.listed.iter().eq(ids());
        if !same {
            let start = self.listed.iter().zip(ids()).take_while(|(a, b)| a == b).count();
            let left = (self.listed.len() - start).min(room.messages.len() - start);
            let end = self.listed.iter().rev().zip(ids().rev()).take(left).take_while(|(a, b)| a == b).count();
            let (old, new) = (start..self.listed.len() - end, room.messages.len() - end - start);
            self.scroller.update(cx, |list, cx| list.splice(old, new, cx));
            self.listed = ids().cloned().collect();
        }
        if replaced {
            self.scroller.update(cx, |list, cx| list.remeasure(cx));
        } else {
            for (at, _) in room.messages.iter().enumerate().rev().take(400).filter(|(_, m)| messages.contains(&m.id)) {
                self.scroller.update(cx, |list, cx| list.remeasure_items(at..at + 1, cx));
            }
        }
        if sent {
            self.scroller.update(cx, |list, cx| list.scroll_to_end(cx));
        }
    }

    /// Does something in the engine without holding up the window, then goes on here with what came of it.
    pub fn work<T: Send + 'static>(&self, window: &Window, cx: &mut Context<Self>, job: impl FnOnce(&Arc<Engine>) -> Outcome<T> + Send + 'static, then: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static) {
        self.work_or(window, cx, job, then, |_, _, _| {});
    }

    /// The same, with something to do when it doesn't work. The problem itself is always told.
    pub fn work_or<T: Send + 'static>(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
        job: impl FnOnce(&Arc<Engine>) -> Outcome<T> + Send + 'static,
        then: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
        failed: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let Some(engine) = self.engine.clone() else { return };
        let done = cx.background_executor().spawn(async move { job(&engine) });
        cx.spawn_in(window, async move |this, cx| {
            let done = done.await;
            this.update_in(cx, |this, window, cx| match done {
                Ok(value) => then(this, value, window, cx),
                Err(error) => {
                    this.tell(error.to_string(), cx);
                    failed(this, window, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Starts work in a room. The room is busy from now on.
    pub fn start(&mut self, room: &str, window: &mut Window, cx: &mut Context<Self>, job: impl FnOnce(&Arc<Engine>) -> Outcome<JoinHandle<()>> + Send + 'static, failed: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static) {
        self.live.asked.insert(room.to_owned());
        let room = room.to_owned();
        self.work_or(window, cx, job, |this, run, _, _| this.keep_thread(run), move |this, window, cx| {
            this.live.asked.remove(&room);
            this.live.paused.insert(room);
            failed(this, window, cx);
            cx.notify();
        });
        cx.notify();
    }

    pub fn keep_thread(&mut self, run: JoinHandle<()>) {
        self.threads.retain(|run| !run.is_finished());
        self.threads.push(run);
    }

    /// Sends a message to a room that is free.
    pub fn deliver(&mut self, room: &str, text: String, files: Vec<Attachment>, back: Back, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.place(room) else { return };
        let mode = self.rooms[at].mode.clone();
        let (id, to) = (room.to_owned(), room.to_owned());
        let job = move |engine: &Arc<Engine>| engine.send(&id, text.trim(), SendOptions { mode: Some(mode), attachments: files, ..Default::default() });
        self.start(room, window, cx, job, move |this, window, cx| match back {
            Back::Box(draft) => this.give_back(&to, draft, window, cx),
            Back::Queue(item) => {
                this.live.queues.entry(to).or_default().insert(0, item);
                this.keep_queues(cx);
            }
        });
    }

    /// Sends the next waiting message to every room that is free.
    pub fn send_waiting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.connected().is_empty() {
            return;
        }
        let ready: Vec<String> = self.live.queues.keys().filter(|room| self.live.next(room) && self.place(room).is_some()).cloned().collect();
        for room in ready {
            let Some(item) = self.live.queues.get_mut(&room).map(|queue| queue.remove(0)) else { continue };
            self.keep_queues(cx);
            let text = if item.text.trim().is_empty() { REVIEW_FILES.to_owned() } else { item.text.clone() };
            self.deliver(&room, text, item.files.clone(), Back::Queue(item), window, cx);
        }
    }

    /// Saves the waiting messages, so that they are still there after closing the app. Saves happen in order.
    pub fn keep_queues(&mut self, cx: &mut Context<Self>) {
        let Some(engine) = self.engine.clone() else { return };
        self.queue_saves += 1;
        let (this_save, queues) = (self.queue_saves, self.live.queues.clone());
        let latest = self.latest_save.clone();
        cx.background_executor()
            .spawn(async move {
                let mut saved = latest.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                // A later one already went ahead.
                if *saved < this_save {
                    *saved = this_save;
                    let _ = save_queues(&engine.store, &queues);
                }
            })
            .detach();
    }

    /// Saves what is typed but not sent, a moment after the typing stops.
    pub fn typed(&mut self, cx: &mut Context<Self>) {
        self.typed += 1;
        let this_one = self.typed;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(1200)).await;
            this.update(cx, |this, cx| if this.typed == this_one { this.keep_unsent(cx) }).ok();
        })
        .detach();
    }

    /// Saves what is typed but not sent, so that it is still there after closing the app.
    pub fn keep_unsent(&mut self, cx: &mut Context<Self>) {
        if let Some(save) = self.unsent_save(cx) {
            cx.background_executor().spawn(async move { save() }).detach();
        }
    }

    /// The same when the app closes, which has to wait for it.
    pub fn keep_unsent_now(&mut self, cx: &mut Context<Self>) {
        if let Some(save) = self.unsent_save(cx) {
            save();
        }
    }

    fn unsent_save(&mut self, cx: &mut Context<Self>) -> Option<impl FnOnce() + Send + 'static> {
        let engine = self.engine.clone()?;
        let unsent = self.unsent(cx);
        self.unsent_saves += 1;
        let (this_save, latest) = (self.unsent_saves, self.unsent_saved.clone());
        Some(move || {
            let mut saved = latest.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            // A later one already went ahead, or nothing is different.
            if saved.0 < this_save {
                saved.0 = this_save;
                // What could not be written is tried again with the next change.
                let _ = save_unsent(&engine.store, &unsent, &mut saved.1);
            }
        })
    }

    /// Everything that is typed but not sent.
    fn unsent(&mut self, cx: &mut Context<Self>) -> Unsent {
        self.put_away_draft(cx);
        self.put_away_remote(cx);
        self.put_away_written(cx);
        let kept = |drafts: &HashMap<String, String>| drafts.iter().filter(|(_, text)| !text.trim().is_empty()).map(|(place, text)| (place.clone(), text.clone())).collect();
        let messages = self.drafts.iter().filter(|(_, draft)| !draft.is_empty()).map(|(room, draft)| (room.clone(), Queued { text: draft.text.clone(), files: draft.files.clone(), ..Default::default() }));
        Unsent { messages: messages.collect(), side: kept(&self.writing.side_drafts), away: kept(&self.writing.away_drafts), github: self.github.written.clone(), streams: self.stream_drafts.clone().into_iter().chain(self.open_form(cx)).collect() }
    }

    /// Puts back what was typed before the app closed.
    pub fn take_unsent(&mut self, unsent: Unsent, window: &mut Window, cx: &mut Context<Self>) {
        *self.unsent_saved.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = (self.unsent_saves, unsent.clone());
        for (room, message) in unsent.messages {
            let draft = self.drafts.entry(room).or_default();
            if draft.is_empty() {
                *draft = Draft { text: message.text, files: message.files };
            }
        }
        for (all, kept) in [(&mut self.writing.side_drafts, unsent.side), (&mut self.writing.away_drafts, unsent.away)] {
            for (place, text) in kept {
                let now = all.entry(place).or_default();
                if now.trim().is_empty() {
                    *now = text;
                }
            }
        }
        for (id, draft) in unsent.streams {
            self.stream_drafts.entry(id).or_insert(draft);
        }
        for (place, written) in unsent.github {
            self.github.written.entry(place).or_insert(written);
        }
        self.take_out_draft(window, cx);
    }

    pub fn enqueue(&mut self, room: &str, text: String, files: Vec<Attachment>, cx: &mut Context<Self>) {
        let queue = self.live.queues.entry(room.to_owned()).or_default();
        // A new queue starts running even if an earlier one was paused.
        if queue.is_empty() {
            self.live.paused.remove(room);
        }
        queue.push(Queued { id: new_id(), text, files });
        self.keep_queues(cx);
        cx.notify();
    }

    /// Gives a message to a room that isn't on the screen, or only just is. While its agents work it waits.
    pub fn send_to(&mut self, room: &str, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.tell(if self.live.busy(room) { "The agents read this when they finish what they do now." } else { "Sent to the agents." }.into(), cx);
        self.enqueue(room, text, vec![], cx);
        self.send_waiting(window, cx);
    }

    pub fn drop_waiting(&mut self, room: &str, id: &str, cx: &mut Context<Self>) -> Option<Queued> {
        let item = self.live.take(room, id)?;
        self.keep_queues(cx);
        cx.notify();
        Some(item)
    }

    /// Passes a waiting message to the working agent. It reads it at its next step.
    pub fn send_now(&mut self, room: &str, id: &str, cx: &mut Context<Self>) {
        let Some(item) = self.live.queues.get(room).and_then(|q| q.iter().find(|q| q.id == id)) else { return };
        // This only leaves a note, so it doesn't have to wait for a place beside the window.
        if self.engine.as_ref().is_some_and(|engine| engine.add_note(room, id, &item.text)) {
            self.live.passed.insert(id.to_owned());
        } else {
            self.tell("The agents can’t read messages at this stage of their work. This one sends when they finish.".into(), cx);
        }
        cx.notify();
    }

    pub fn stop(&mut self, room: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.remote.as_ref().is_some_and(|remote| remote.key() == room) {
            return self.stop_there(window, cx);
        }
        let id = room.to_owned();
        self.work(window, cx, move |engine| Ok(engine.stop(&id)), |_, _, _, _| {});
    }

    /// Goes on where the last run ended.
    pub fn carry_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.remote.is_some() {
            return self.act_there(window, cx, |pcs, pc, room| pcs.carry_on(pc, room));
        }
        let room = self.room();
        if self.live.busy(&room.id) {
            return;
        }
        let text = if room.workstream.is_some() { "Continue with the remaining tasks." } else { "Continue from where you stopped." };
        self.live.paused.remove(&room.id);
        self.deliver(&room.id, text.into(), vec![], Back::Box(Draft::default()), window, cx);
    }

    /// Changes the open room and saves it.
    pub fn patch(&mut self, window: &mut Window, cx: &mut Context<Self>, change: impl FnOnce(&mut Room) + Send + 'static) {
        self.change_room(self.room().id.clone(), window, cx, change, |_, _, _| {});
    }

    /// Changes a room beside the window. Until that is saved, a new room doesn't go away as if nothing was done in it.
    pub fn change_room(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>, change: impl FnOnce(&mut Room) + Send + 'static, then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static) {
        self.saving.push(id.clone());
        let saved = |this: &mut Self, id: &str| if let Some(at) = this.saving.iter().position(|room| room == id) { this.saving.swap_remove(at); };
        let there = id.clone();
        let failed = id.clone();
        self.work_or(window, cx, move |engine| engine.change_room(&there, |room| Ok(change(room))).map(drop), move |this, (), window, cx| {
            saved(this, &id);
            then(this, window, cx);
        }, move |this, _, _| saved(this, &failed));
    }

    /// Does something with proposed changes, one after another, and says how it went.
    pub fn with_changes(&mut self, ids: Vec<String>, done: &'static str, act: fn(&Engine, &str, &str) -> Outcome<()>, window: &mut Window, cx: &mut Context<Self>) {
        let (room, total) = (self.room().id.clone(), ids.len());
        let job = move |engine: &Arc<Engine>| {
            for (at, id) in ids.iter().enumerate() {
                if let Err(error) = act(engine, &room, id) {
                    return Ok(if at > 0 { format!("{at} of {total} done, then stopped. {error}") } else { error.to_string() });
                }
            }
            Ok(if total > 1 { format!("Applied {total} changes") } else { done.to_owned() })
        };
        self.work(window, cx, job, |this, words, _, cx| this.tell(words, cx));
    }

    pub fn answer_command(&mut self, id: &str, approved: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.remote.is_some() {
            let id = id.to_owned();
            self.act_there(window, cx, move |pcs, pc, _| pcs.answer(pc, &id, approved));
        } else if let Some(engine) = &self.engine {
            engine.answer_command(id, approved);
        }
        self.live.asks.retain(|ask| ask.id != id);
        cx.notify();
    }

    /// Runs what waits in the open room, and everything after it, without asking.
    pub fn run_all_commands(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let room = self.room();
        let id = room.id.clone();
        // The choice is saved first, so that commands asked for from now on run straight away.
        let job = move |engine: &Arc<Engine>| {
            engine.change_room(&id, |room| {
                match &mut room.workstream {
                    Some(stream) => stream.autonomy = Autonomy::Full,
                    None => room.auto_commands = Some(true),
                }
                Ok(())
            })?;
            for ask in engine.command_requests().into_iter().filter(|ask| ask.room_id == id) {
                engine.answer_command(&ask.id, true);
            }
            Ok(())
        };
        self.work(window, cx, job, |_, (), _, _| {});
    }

    /// Asks a question beside the work.
    pub fn ask_side(&mut self, question: String, window: &mut Window, cx: &mut Context<Self>) {
        let room = self.room();
        if question.trim().is_empty() || self.live.answering.contains(&room.id) {
            return;
        }
        if self.connected().is_empty() {
            self.give_back_question(&room.id, question, window, cx);
            return self.tell(self.no_agents().into(), cx);
        }
        self.live.answering.insert(room.id.clone());
        let (id, to, asked) = (room.id.clone(), room.id.clone(), question.clone());
        self.work_or(window, cx, move |engine| engine.ask_side(&id, &question), |this, run, _, _| this.keep_thread(run), move |this, window, cx| {
            this.live.answering.remove(&to);
            this.give_back_question(&to, asked, window, cx);
            cx.notify();
        });
        cx.notify();
    }

    pub fn stop_side(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.room().id.clone();
        self.work(window, cx, move |engine| Ok(engine.stop_side(&id)), |_, _, _, _| {});
    }

    /// Turns the working rings and moves the times on while something runs. Slower when nobody is looking.
    pub fn start_clock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ticking || !self.anything_moves() {
            return;
        }
        self.ticking = true;
        cx.spawn_in(window, async move |this, cx| {
            loop {
                let Ok(wait) = this.update_in(cx, |this, window, cx| {
                    if !this.anything_moves() {
                        this.ticking = false;
                        return None;
                    }
                    this.beat = this.beat.wrapping_add(1);
                    cx.notify();
                    Some(Duration::from_millis(if window.is_window_active() { 125 } else { 1000 }))
                }) else {
                    return;
                };
                let Some(wait) = wait else { return };
                cx.background_executor().timer(wait).await;
            }
        })
        .detach();
    }

    fn anything_moves(&self) -> bool {
        !self.live.runs.is_empty() || !self.live.asked.is_empty() || !self.live.answering.is_empty() || self.managing() || self.moves_elsewhere() || self.github_moves()
    }

    /// The agents that can work now, in the order they stand in for each other.
    pub fn connected(&self) -> Vec<&ProviderConfig> {
        self.team.as_deref().map(agent_room_engine::ordered_team).unwrap_or_default()
    }

    /// Who does the tasks of a workstream, for the line under the message box.
    pub fn doers(stream: &Workstream) -> String {
        let doers = stream_agents(stream);
        let at_once = stream.parallel.map_or(1.0, |n| *n);
        if doers.len() > 1 {
            let names: Vec<_> = doers.iter().map(|a| short_label(&a.provider_id)).collect();
            format!("{} do the tasks{}", names.join(", "), if at_once > 1.0 { format!(", {at_once} at once") } else { String::new() })
        } else {
            format!("{} does the tasks", agent_room_core::workstream::model_name(&stream.agent))
        }
    }
}

/// An ID for a waiting message. Only this computer ever compares it.
pub fn new_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!("{}-{}", now_ms(), NEXT.fetch_add(1, Ordering::Relaxed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn message(id: &str, steps: usize) -> RoomMessage {
        let step = |n: usize| WorkStep { id: n.to_string(), ..Default::default() };
        RoomMessage { id: id.into(), steps: Some((0..steps).map(step).collect()), ..Default::default() }
    }

    fn room(revision: f64, messages: Vec<RoomMessage>) -> Arc<Room> {
        Arc::new(Room { id: "r".into(), revision: Some(revision.into()), messages, ..Default::default() })
    }

    #[test]
    fn keeps_steps_the_saved_room_has_not_seen() {
        let plan = |at: f64| AgentPlan { updated_at: at.into(), ..Default::default() };
        let mut ahead = message("b", 3);
        ahead.plans = Some(vec![plan(5.0)]);
        let shown = room(4.0, vec![message("a", 1), ahead]);
        let mut behind = message("b", 2);
        behind.plans = Some(vec![plan(2.0)]);
        let next = catch_up(&shown, room(5.0, vec![message("a", 2), message("mark", 0), behind])).unwrap();
        assert_eq!((next.messages[0].steps().len(), next.messages[2].steps().len(), *next.messages[2].plans()[0].updated_at), (2, 3, 5.0));
        // An older save that arrives late changes nothing.
        assert!(catch_up(&shown, room(3.0, vec![])).is_none());
    }

    #[test]
    fn follows_messages_and_changes() {
        let mut shown = room(1.0, vec![message("a", 0)]);
        let mut told = Told::default();
        let mine = Arc::new(RoomMessage { id: "b".into(), role: MessageRole::User, ..Default::default() });
        follow(&mut shown, Event::MessageAdded(mine.clone()), &mut told);
        follow(&mut shown, Event::MessageAdded(mine), &mut told);
        assert!(shown.messages.len() == 2 && told.sent);
        let step = |state| WorkStep { id: "s".into(), state, ..Default::default() };
        for state in [StepState::Running, StepState::Done] {
            follow(&mut shown, Event::Step { message_id: "a".into(), step: step(state) }, &mut told);
        }
        assert_eq!(shown.messages[0].steps().iter().map(|s| s.state.clone()).collect::<Vec<_>>(), [StepState::Done]);
        let change = |status| Arc::new(DiffProposal { id: "p".into(), status, ..Default::default() });
        follow(&mut shown, Event::ChangeProposed(change(ProposalStatus::Pending)), &mut told);
        follow(&mut shown, Event::ChangeUpdated(change(ProposalStatus::Applied)), &mut told);
        assert!(shown.diff_proposals.len() == 1 && shown.diff_proposals[0].status == ProposalStatus::Applied && told.changes.contains("p"));
    }

    #[test]
    fn waiting_messages_go_one_at_a_time() {
        let mut live = Live::default();
        let queued = |id: &str| Queued { id: id.into(), text: "Next".into(), files: vec![] };
        live.queues.insert("r".into(), vec![queued("1"), queued("2")]);
        assert!(live.next("r") && !live.next("other"));
        let start = |live: &mut Live| live.hear("r", Event::RunStarted { run_id: "x".into(), at: 1.0, lead: ProviderId::Claude }, 1.0, &mut Told::default());
        start(&mut live);
        assert!(live.busy("r") && !live.next("r"));
        // The agent read the first one. The second was passed on too late, so it waits for the end.
        live.passed.extend(["1".to_owned(), "2".to_owned()]);
        let mut told = Told::default();
        live.hear("r", Event::NotesRead { message_id: "m".into(), note_ids: vec!["1".into()] }, 2.0, &mut told);
        assert!(told.queues && live.queues["r"].len() == 1);
        live.hear("r", Event::RunEnded { stopped: false }, 3.0, &mut told);
        assert!(live.passed.is_empty() && live.next("r"));
        // After a stop or a problem they wait for the user.
        for event in [Event::RunEnded { stopped: true }, Event::Failed { error: "No".into() }] {
            live.paused.clear();
            start(&mut live);
            live.hear("r", event, 4.0, &mut told);
            live.hear("r", Event::RunEnded { stopped: false }, 5.0, &mut told);
            assert!(!live.next("r") && live.paused.contains("r"));
        }
        assert_eq!(told.say.as_deref(), Some("No"));
        assert_eq!(live.take("r", "2").unwrap().id, "2");
    }

    #[test]
    fn a_reply_stays_at_work_during_a_review() {
        let mut live = Live::default();
        let mut told = Told::default();
        let reply = |id: &str, at: f64| RoomMessage { id: id.into(), role: MessageRole::Assistant, timestamp: at.into(), ..Default::default() };
        let room = room(1.0, vec![reply("old", 1.0), reply("new", 12.0)]);
        assert!(live.writing(&room).is_empty());
        live.hear("r", Event::RunStarted { run_id: "x".into(), at: 10.0, lead: ProviderId::Claude }, 10.0, &mut told);
        let says = |text: &str, id: Option<&str>| Event::Progress { agent: ProviderId::Claude, text: text.into(), at: 13.0, message_id: id.map(str::to_owned), phase: None };
        live.hear("r", says("Now", Some("new")), 13.0, &mut told);
        assert_eq!(live.runs["r"].texts["new"], "Now");
        assert!(live.hear("r", Event::MessageUpdated(Arc::new(reply("new", 12.0))), 14.0, &mut told).is_some() && live.runs["r"].texts.is_empty());
        live.hear("r", says("Fine", None), 15.0, &mut told);
        assert_eq!(live.writing(&room), BTreeSet::from(["new".to_owned()]));
    }

    #[test]
    fn forgets_a_room_that_is_gone() {
        let mut live = Live::default();
        let mut told = Told::default();
        for room in ["r", "other"] {
            live.hear(room, Event::RunStarted { run_id: "x".into(), at: 1.0, lead: ProviderId::Claude }, 1.0, &mut told);
            let ask = CommandRequest { id: room.into(), room_id: room.into(), provider_id: ProviderId::Claude, command: "npm test".into(), folder: "C:/p".into(), requested_at: 7.0 };
            live.hear(room, Event::CommandRequested(ask), 1.0, &mut told);
            live.queues.insert(room.into(), vec![Queued { id: format!("q-{room}"), text: "Next".into(), ..Default::default() }]);
            live.passed.insert(format!("q-{room}"));
            live.answering.insert(room.into());
            live.paused.insert(room.into());
        }
        live.forget("r");
        assert!(!live.busy("r") && live.busy("other"));
        assert_eq!((live.queues.len(), live.passed.len(), live.asks.len(), live.answering.len(), live.paused.len()), (1, 1, 1, 1, 1));
        assert!(live.queues.contains_key("other") && live.passed.contains("q-other") && live.asks[0].room_id == "other");
    }

    #[test]
    fn shows_who_waits_for_an_answer() {
        let mut live = Live::default();
        let mut told = Told::default();
        let ask = |id: &str, room: &str| CommandRequest { id: id.into(), room_id: room.into(), provider_id: ProviderId::Gemini, command: "npm test".into(), folder: "C:/p".into(), requested_at: 7.0 };
        for (id, room) in [("1", "r"), ("2", "other"), ("1", "r")] {
            live.hear(room, Event::CommandRequested(ask(id, room)), 1.0, &mut told);
        }
        assert_eq!((live.asks.len(), live.asking("r")), (2, vec![(ProviderId::Gemini, 7.0)]));
        live.hear("r", Event::CommandResolved { request_id: "1".into() }, 1.0, &mut told);
        assert!(live.asking("r").is_empty());
    }
}
