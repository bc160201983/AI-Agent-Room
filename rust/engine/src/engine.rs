//! Everything a window can ask for: send a message, stop, answer a command, apply a change.
//! Mirrors the public half of `electron/orchestrator/orchestratorEngine.ts` and its handlers in `registerIpc.ts`.
//!
//! Work runs on its own threads and reports through the listener. The listener must only pass events on, because it is
//! called in the middle of the work.

use crate::approvals::Approvals;
use crate::attachments::{self, Attachment};
use crate::brain::Brain;
use crate::brief::{self, Kept};
use crate::costs::Costs;
use crate::edits;
use crate::events::{CommandRequest, Event, Listener};
use crate::files::{Lines, read_file};
use crate::github::{Gh, Hub};
use crate::history::quick_brief;
use crate::lead::{Effort, Job, Place, Rules};
use crate::meter::Meter;
use crate::phone_new::New;
use crate::reviews::shared;
use crate::router::{Prompt, Route, Seen, enabled, ordered_team, pipeline_team};
use crate::run::{Live, Run, Waits, WorkLog, locked};
use crate::side::NO_ANSWER;
use crate::stream::Mind;
use crate::trouble::{Outcome, Trouble, fail, pattern};
use agent_room_agents::{Cancel, Conversations, Turn};
use agent_room_core::catalog::short_label;
use agent_room_core::changes::{change_label, current_path, files_after};
use agent_room_core::context::{ContextHealth, Fullness, active_messages, context_health, js_start};
use agent_room_core::ledger::{Compaction, Ledger, Purpose, Way};
use agent_room_core::usage::Count;
use agent_room_core::model::*;
use agent_room_core::rooms::now_ms;
use agent_room_core::rules::paced_settings;
use agent_room_core::store::Store;
use agent_room_core::work::Phase;
use agent_room_core::workstream::stream_agents;
use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::Duration;
use uuid::Uuid;

pub const MAX_NOTE: usize = 20_000;
const CONVERSATIONS: &str = "conversations.json";
/// Messages that stay as they are when older ones are summarized.
const KEEP_RECENT: usize = 4;

/// Times the engine keeps. Tests use shorter ones.
#[derive(Clone, Debug)]
pub struct Timing {
    pub waits: Waits,
    /// A summary of older messages that takes longer than this holds up the work, so the quick summary is used instead.
    pub summary: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Timing { waits: Waits::default(), summary: Duration::from_secs(60) }
    }
}

pub type Keys = Arc<dyn Fn(&ProviderId) -> Option<String> + Send + Sync>;
type OnStop = Box<dyn FnOnce(&mut RoomMessage) + Send>;

struct Tracked {
    message: Live,
    on_stop: Option<OnStop>,
}

#[derive(Default)]
struct State {
    owners: HashMap<String, Run>,
    /// Messages for the agents working in a room, and how many agent loops are running there.
    notes: HashMap<String, Vec<Note>>,
    listening: HashMap<String, usize>,
    /// In a workstream the orchestrator reads the user's messages too, before its next turn.
    for_orchestrator: HashMap<String, Vec<Note>>,
    orchestrating: HashSet<String>,
    /// What each orchestrator at work knows right now. In the side chat it answers from that.
    minds: HashMap<String, Arc<Mind>>,
    /// Rooms whose run ends once the agents finish what they are doing.
    pausing: HashSet<String>,
    /// The message each agent is writing. Agents working on tasks at the same time each have their own.
    tracked: HashMap<(String, String), Tracked>,
    failures: HashMap<String, usize>,
    sides: HashMap<String, Run>,
    /// The turns of agents on tasks, by room and task. Each can be ended alone.
    held: HashMap<(String, String), Held>,
}

struct Held {
    cancel: Cancel,
    /// Who goes on with the task.
    next: Option<AgentChoice>,
    turn: String,
}

/// An agent's turn on a task, for as long as it lasts.
pub(crate) struct TaskHold<'a>(&'a Engine, (String, String), String);

impl TaskHold<'_> {
    /// Who the user gave the task to meanwhile.
    pub fn next(&self) -> Option<AgentChoice> {
        locked(&self.0.state).held.get(&self.1).filter(|held| held.turn == self.2).and_then(|held| held.next.clone())
    }
}

impl Drop for TaskHold<'_> {
    fn drop(&mut self) {
        let mut state = locked(&self.0.state);
        // A new run may have the task by now.
        if state.held.get(&self.1).is_some_and(|held| held.turn == self.2) {
            state.held.remove(&self.1);
        }
    }
}

pub struct Engine {
    pub store: Arc<Store>,
    pub(crate) brain: Arc<dyn Brain>,
    pub(crate) keys: Keys,
    pub(crate) costs: Costs,
    /// Every request, and the limits of the agents.
    pub meter: Meter,
    pub(crate) approvals: Approvals,
    /// The conversations that the agents' own programs keep.
    pub(crate) conversations: Arc<Conversations>,
    pub(crate) timing: Timing,
    /// Git work on one repository happens one step at a time, so two tasks never merge at once.
    pub(crate) git: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    /// Tasks' copies of projects that are in use, also those a stopped run is still putting away.
    pub(crate) copies: Mutex<HashSet<PathBuf>>,
    /// Commands the user runs in a room.
    pub(crate) jobs: Mutex<HashMap<String, Cancel>>,
    listener: Listener,
    /// The user's projects on GitHub, once the window opened them.
    hub: OnceLock<Arc<Hub>>,
    state: Mutex<State>,
    /// Runs start and end in turn, so the end of one never touches the next.
    turns: Mutex<()>,
}

/// What goes with a message.
#[derive(Clone, Debug, Default)]
pub struct SendOptions {
    pub mode: Option<CollaborationMode>,
    /// Project files, by name.
    pub project_files: Vec<String>,
    pub attachments: Vec<Attachment>,
}

/// Where an instruction from the side chat went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Passed {
    Read,
    Started,
    Busy,
}

/// What older messages came down to. They end before the message with this ID.
pub(crate) struct Summary {
    brief: String,
    before: String,
    count: usize,
    kept: Kept,
    /// How it was made, for the records.
    by: Option<ProviderId>,
    way: Way,
    automatic: bool,
    ms: f64,
    requests: Vec<String>,
}

/// Counts an agent loop while it runs.
pub(crate) struct Listening<'a>(&'a Engine, String);

impl Drop for Listening<'_> {
    fn drop(&mut self) {
        let mut state = locked(&self.0.state);
        if let Some(count) = state.listening.get_mut(&self.1) {
            *count -= 1;
            if *count == 0 {
                state.listening.remove(&self.1);
            }
        }
    }
}

pub fn command_label(command: &str) -> String {
    pattern!(PLAIN, r"[^0-9A-Za-z_.-]");
    pattern!(RUNNERS, r"(?i)^(npm|yarn|pnpm|bun|cargo|go|dotnet|npx)$");
    pattern!(JOBS, r"^(test|run|lint|build|check|typecheck|vitest|jest|tsc)$");
    pattern!(SCRIPT, r"^[0-9A-Za-z_:-]+$");
    let mut words = command.split_whitespace();
    let program = words.next().unwrap_or_default().rsplit(['/', '\\']).next().unwrap_or_default();
    let name = PLAIN.replace_all(program, "").into_owned();
    let name = if name.is_empty() { "Command".into() } else { name };
    // Arguments stay out of the saved history. Common build and test tasks are shown by name.
    if let Some(job) = words.next().filter(|job| RUNNERS.is_match(&name) && JOBS.is_match(job)) {
        let script = words.next().filter(|s| job == "run" && SCRIPT.is_match(s));
        return [Some(name.as_str()), Some(job), script].into_iter().flatten().collect::<Vec<_>>().join(" ");
    }
    js_start(&name, 64).into()
}

/// Whether the room still shows somebody at work on a task, or a task that is about to start.
fn seems_busy(room: &Room) -> bool {
    room.tasks().iter().any(|t| t.status == TaskStatus::Doing || t.lined_up.is_some())
}

/// Tasks nobody is working on any more go back on the list.
fn put_back(room: &mut Room) {
    let now = now_ms();
    for task in room.workstream.iter_mut().flat_map(|s| &mut s.tasks) {
        // Only a run starts them by itself.
        task.lined_up = None;
        if task.status == TaskStatus::Doing {
            task.status = TaskStatus::Todo;
            task.stopped_at = Some(now.into());
        }
    }
}

impl Engine {
    pub fn new(store: Arc<Store>, brain: Arc<dyn Brain>, keys: Keys, listener: Listener) -> Arc<Self> {
        Self::with_timing(store, brain, keys, listener, Timing::default())
    }

    pub fn with_timing(store: Arc<Store>, brain: Arc<dyn Brain>, keys: Keys, listener: Listener, timing: Timing) -> Arc<Self> {
        let costs = Costs::new(store.clone());
        let meter = Meter::new(Ledger::open(store.folder(), store.writes()));
        // In a file, so that agents also go on after the app was closed.
        let saved = store.read_object(CONVERSATIONS).into_iter().filter_map(|(name, known)| Some((name, serde_json::from_value(known).ok()?))).collect();
        let file = store.clone();
        let conversations = Arc::new(Conversations::new(saved, move |all| drop(file.write_json(CONVERSATIONS, all))));
        Arc::new(Engine { conversations, store, brain, keys, costs, meter, approvals: Approvals::default(), timing, git: Mutex::default(), copies: Mutex::default(), jobs: Mutex::default(), listener, hub: OnceLock::new(), state: Mutex::default(), turns: Mutex::default() })
    }

    /// Opens the user's projects on GitHub, with the program that talks to it.
    pub fn open_hub(self: &Arc<Self>, gh: Arc<dyn Gh>) -> &Arc<Hub> {
        self.hub.get_or_init(|| Hub::open(self, gh))
    }

    pub fn hub(&self) -> Outcome<&Arc<Hub>> {
        self.hub.get().ok_or_else(|| Trouble::Message("GitHub isn’t available here.".into()))
    }

    pub(crate) fn emit(&self, room_id: &str, event: Event) {
        (self.listener)(room_id, event);
    }

    pub fn room(&self, id: &str) -> Outcome<Arc<Room>> {
        self.store.room(id)?.ok_or_else(|| Trouble::Message("Room no longer exists".into()))
    }

    /// The settings as they are now, without agents that aren't installed or have no key.
    pub fn settings(&self) -> AppSettings {
        let mut settings = self.store.settings();
        let all = settings.clone();
        for config in settings.providers.values_mut().filter(|p| p.enabled) {
            let has_key = config.mode == ConnectionMode::Api && (self.keys)(&config.id).is_some();
            config.enabled = self.brain.available(config, has_key, &all);
        }
        settings
    }

    pub fn brain(&self) -> &Arc<dyn Brain> {
        &self.brain
    }

    /// Starts counting what the agents cost from nothing again.
    pub fn reset_costs(&self) -> Outcome<CostSummary> {
        self.costs.reset()
    }

    pub fn is_running(&self, room_id: &str) -> bool {
        locked(&self.state).owners.contains_key(room_id)
    }

    pub fn running(&self) -> Vec<String> {
        locked(&self.state).owners.keys().cloned().collect()
    }

    pub fn command_requests(&self) -> Vec<CommandRequest> {
        self.approvals.list()
    }

    /// Answers a command an agent wants to run. False when it was answered or taken back already.
    pub fn answer_command(&self, request_id: &str, approved: bool) -> bool {
        let Some((request, answer)) = self.approvals.take(request_id) else { return false };
        self.emit(&request.room_id, Event::CommandResolved { request_id: request.id });
        answer.send(approved).is_ok()
    }

    pub fn context_health(&self, room_id: &str) -> Outcome<ContextHealth> {
        Ok(context_health(&*self.room(room_id)?, *self.store.settings().context_budget_tokens))
    }

    pub fn task_usd(&self, room_id: &str) -> f64 {
        self.costs.task_usd(room_id)
    }

    /// Whoever works with Git in a project waits for this first, so that it happens one step at a time. `what` names other
    /// turns in the same project, such as for its checks.
    pub(crate) fn git_turn(&self, what: &str, folder: &str) -> Arc<Mutex<()>> {
        locked(&self.git).entry(format!("{what}{}", crate::terminal::around(folder))).or_default().clone()
    }

    // --- Runs

    /// Starts work in a room, on its own thread. Work already running there is stopped first.
    pub(crate) fn start(self: &Arc<Self>, room_id: &str, lead: ProviderId, work: impl FnOnce(&Run) -> Outcome<()> + Send + 'static) -> JoinHandle<()> {
        let turn = locked(&self.turns);
        self.stop_in_turn(room_id);
        // When the app itself was ended in the middle of a task, nobody put that task back on the list.
        if self.store.room(room_id).ok().flatten().is_some_and(|room| seems_busy(&room)) {
            let _ = self.store.change(room_id, |room| -> Outcome<()> {
                put_back(room);
                Ok(())
            });
        }
        let run = Run::new(self.clone(), room_id);
        locked(&self.state).owners.insert(room_id.into(), run.clone());
        run.emit(Event::RunStarted { run_id: Uuid::new_v4().to_string(), at: now_ms(), lead });
        drop(turn);
        std::thread::Builder::new().name("room".into()).spawn(move || {
            let result = catch_unwind(AssertUnwindSafe(|| work(&run))).unwrap_or_else(|_| fail("Something went wrong inside the app. The room was saved."));
            if let Err(error) = result && !error.stopped() {
                run.emit(Event::Failed { error: error.to_string() });
            }
            run.engine.end(&run);
        }).expect("a thread for the room")
    }

    /// The run is over by itself.
    fn end(&self, run: &Run) {
        let _turn = locked(&self.turns);
        let mine = locked(&self.state).owners.get(&run.room_id).is_some_and(|owner| Arc::ptr_eq(&owner.closed, &run.closed));
        if !mine {
            return;
        }
        run.close();
        self.finish(&run.room_id, false);
        let paused = {
            let mut state = locked(&self.state);
            state.owners.remove(&run.room_id);
            state.pausing.remove(&run.room_id)
        };
        self.emit(&run.room_id, Event::RunEnded { stopped: paused });
    }

    fn stop_in_turn(&self, room_id: &str) -> bool {
        let Some(owner) = locked(&self.state).owners.remove(room_id) else { return false };
        locked(&self.state).pausing.remove(room_id);
        owner.close();
        self.finish(room_id, true);
        self.emit(room_id, Event::Status { text: "Stopped".into() });
        self.emit(room_id, Event::RunEnded { stopped: true });
        true
    }

    /// Lets the agents in a room with an orchestrator finish what they are doing, and then ends the run. False when
    /// there is nothing to pause.
    pub fn pause(&self, room_id: &str) -> bool {
        let mut state = locked(&self.state);
        let may = state.owners.contains_key(room_id) && state.orchestrating.contains(room_id);
        if may {
            state.pausing.insert(room_id.into());
        }
        drop(state);
        if may {
            self.emit(room_id, Event::Status { text: "Pausing after the current tasks".into() });
        }
        may
    }

    pub fn is_pausing(&self, room_id: &str) -> bool {
        locked(&self.state).pausing.contains(room_id)
    }

    /// Stops the work in a room at once. What the agents did so far is kept.
    pub fn stop(&self, room_id: &str) -> bool {
        let _turn = locked(&self.turns);
        self.stop_in_turn(room_id)
    }

    pub fn stop_all(&self) {
        for id in self.running() {
            self.stop(&id);
        }
        let sides: Vec<String> = locked(&self.state).sides.keys().cloned().collect();
        for id in sides {
            self.stop_side(&id);
        }
        locked(&self.jobs).values().for_each(Cancel::cancel);
    }

    /// Puts a room in order after a run: open questions are taken back, steps still running are marked as stopped, and
    /// tasks being worked on go back on the list.
    fn finish(&self, room_id: &str, stopped: bool) {
        for request_id in self.approvals.drop_room(room_id) {
            self.emit(room_id, Event::CommandResolved { request_id });
        }
        let tracked: Vec<Tracked> = {
            let mut state = locked(&self.state);
            // Messages nobody read stay in the room's queue and send as the next message.
            state.notes.remove(room_id);
            state.for_orchestrator.remove(room_id);
            state.orchestrating.remove(room_id);
            state.minds.remove(room_id);
            let keys: Vec<_> = state.tracked.keys().filter(|(room, _)| room == room_id).cloned().collect();
            keys.into_iter().filter_map(|key| state.tracked.remove(&key)).collect()
        };
        let mut finished: Vec<(RoomMessage, Option<OnStop>)> = tracked.into_iter()
            .map(|t| (locked(&t.message).clone(), t.on_stop.filter(|_| stopped)))
            .filter(|(m, on_stop)| on_stop.is_some() || !m.steps().is_empty() || !m.plans().is_empty()).collect();
        let doing = self.store.room(room_id).ok().flatten().is_some_and(|room| seems_busy(&room));
        if finished.is_empty() && !doing {
            return;
        }
        let now = now_ms();
        let saved = self.store.change(room_id, |room| -> Outcome<()> {
            for (message, on_stop) in &mut finished {
                let Some(saved) = room.messages.iter_mut().find(|m| m.id == message.id) else { continue };
                if let Some(steps) = &mut message.steps {
                    for step in steps.iter_mut().filter(|s| s.state == StepState::Running) {
                        step.state = StepState::Stopped;
                        step.finished_at = Some(now.into());
                    }
                    saved.steps = Some(std::mem::take(steps));
                }
                if message.plans.is_some() {
                    saved.plans = message.plans.take();
                }
                if let Some(on_stop) = on_stop.take() {
                    on_stop(saved);
                }
            }
            // Nothing is being worked on once a run ends, whether it finished, failed or was stopped.
            put_back(room);
            Ok(())
        });
        match saved {
            Ok((room, ())) => self.emit(room_id, Event::RoomUpdated(room)),
            Err(error) => self.emit(room_id, Event::Failed { error: format!("Could not save the activity history. {error}") }),
        }
    }

    // --- Messages for agents at work

    pub(crate) fn listen(&self, room_id: &str) -> Listening<'_> {
        *locked(&self.state).listening.entry(room_id.into()).or_default() += 1;
        Listening(self, room_id.into())
    }

    /// Passes a message to the agents working in a room. They read it before their next step, so the current one isn't
    /// interrupted. In a workstream the orchestrator reads it too. False when nobody there can read it right now.
    pub fn add_note(&self, room_id: &str, id: &str, text: &str) -> bool {
        let text = js_start(text.trim(), MAX_NOTE);
        let mut state = locked(&self.state);
        let (agents, orchestrator) = (state.listening.contains_key(room_id), state.orchestrating.contains(room_id));
        if text.is_empty() || !state.owners.contains_key(room_id) || !(agents || orchestrator) {
            return false;
        }
        let note = Note { id: id.into(), text: text.into(), at: now_ms().into(), ..Default::default() };
        let add = |queues: &mut HashMap<String, Vec<Note>>| {
            let notes = queues.entry(room_id.into()).or_default();
            if !notes.iter().any(|n| n.id == note.id) {
                notes.push(note.clone());
            }
        };
        if agents {
            add(&mut state.notes);
        }
        if orchestrator {
            add(&mut state.for_orchestrator);
        }
        true
    }

    /// The notes an agent hasn't read. An agent on a task leaves them for the others.
    pub(crate) fn notes_for_agent(&self, room_id: &str, on_task: bool, heard: &mut HashSet<String>) -> Vec<Note> {
        let mut state = locked(&self.state);
        if !on_task {
            return state.notes.remove(room_id).unwrap_or_default();
        }
        state.notes.get(room_id).into_iter().flatten().filter(|n| heard.insert(n.id.clone())).cloned().collect()
    }

    /// Whether the user wrote something the orchestrator hasn't read.
    pub(crate) fn has_notes(&self, room_id: &str) -> bool {
        locked(&self.state).for_orchestrator.get(room_id).is_some_and(|notes| !notes.is_empty())
    }

    // --- Tasks at work

    pub(crate) fn hold_task(&self, room_id: &str, task_id: &str, cancel: Cancel) -> TaskHold<'_> {
        let (key, turn) = ((room_id.to_owned(), task_id.to_owned()), Uuid::new_v4().to_string());
        locked(&self.state).held.insert(key.clone(), Held { cancel, next: None, turn: turn.clone() });
        TaskHold(self, key, turn)
    }

    /// Ends an agent's turn on a task and gives the task to another one, which goes on from there. An agent that isn't on
    /// the team yet joins it.
    pub fn give_task(&self, room_id: &str, task_id: &str, agent: &ProviderId) -> Outcome<()> {
        let settings = self.settings();
        let name = short_label(agent);
        let Some(config) = settings.providers.get(agent).filter(|_| enabled(&settings, agent)) else { return fail(format!("{name} is not connected.")) };
        let room = self.room(room_id)?;
        let stream = crate::stream::stream_of(&room)?;
        let Some(task) = stream.tasks.iter().find(|t| t.id == task_id).filter(|t| t.status == TaskStatus::Doing && self.is_running(room_id)) else {
            return fail("No agent is working on this task any more.");
        };
        if task.agent.as_ref() == Some(agent) {
            return fail(format!("{name} is already working on it."));
        }
        let team = stream_agents(stream);
        let member = team.iter().find(|a| a.provider_id == *agent).map(|a| (*a).clone());
        let choice = member.clone().or_else(|| Some(&stream.orchestrator).filter(|a| a.provider_id == *agent).cloned())
            .unwrap_or_else(|| AgentChoice { provider_id: agent.clone(), model: config.model.clone(), reasoning_effort: config.reasoning_effort.clone(), ..Default::default() });
        let cancel = {
            let mut state = locked(&self.state);
            let Some(held) = state.held.get_mut(&(room_id.to_owned(), task_id.to_owned())) else { return fail("This task can’t change hands at this moment. Try again shortly.") };
            held.next = Some(choice.clone());
            held.cancel.clone()
        };
        let joins: Option<Vec<AgentChoice>> = member.is_none().then(|| team.into_iter().cloned().chain([choice.clone()]).collect());
        let (room, ()) = self.store.change(room_id, |room| -> Outcome<()> {
            let Some(stream) = &mut room.workstream else { return Ok(()) };
            if joins.is_some() {
                stream.agents = joins;
            }
            // The user's word counts more than how often it was refused before.
            if let Some(task) = stream.tasks.iter_mut().find(|t| t.id == task_id) && let Some(refused) = &mut task.refused {
                refused.retain(|r| r.agent != choice.provider_id);
            }
            Ok(())
        })?;
        if let Some(stream) = &room.workstream {
            self.emit(room_id, Event::StreamUpdated(Arc::new(stream.clone())));
        }
        cancel.cancel();
        Ok(())
    }

    /// Puts an agent's message in order after its turn on a task was ended alone.
    pub(crate) fn end_turn(&self, run: &Run, task_id: &str, next: &ProviderId) -> Outcome<()> {
        let Some(Tracked { message, .. }) = locked(&self.state).tracked.remove(&(run.room_id.clone(), task_id.to_owned())) else { return Ok(()) };
        let by = {
            let mut m = locked(&message);
            for step in m.steps.iter_mut().flatten().filter(|s| s.state == StepState::Running) {
                (step.state, step.finished_at) = (StepState::Stopped, Some(now_ms().into()));
            }
            m.provider_id.clone().unwrap_or_default()
        };
        WorkLog { run: run.clone(), message: message.clone() }.did(&by, WorkKind::Handoff, short_label(next), &format!("You gave it to {}", short_label(next)));
        run.update(&message).map(drop)
    }

    pub(crate) fn orchestrating(&self, room_id: &str, on: bool) {
        let mut state = locked(&self.state);
        if on {
            state.orchestrating.insert(room_id.into());
        } else {
            state.orchestrating.remove(room_id);
            state.for_orchestrator.remove(room_id);
            state.minds.remove(room_id);
        }
    }

    /// Keeps what the orchestrator at work knows, for the side chat.
    pub(crate) fn keep_mind(&self, room_id: &str, mind: Mind) {
        let mut state = locked(&self.state);
        if state.orchestrating.contains(room_id) {
            state.minds.insert(room_id.into(), Arc::new(mind));
        }
    }

    pub(crate) fn mind(&self, room_id: &str) -> Option<Arc<Mind>> {
        locked(&self.state).minds.get(room_id).cloned()
    }

    /// No agent works while the orchestrator takes its turn, so messages no agent read yet are done with too.
    pub(crate) fn notes_for_orchestrator(&self, room_id: &str) -> Vec<Note> {
        let mut state = locked(&self.state);
        state.notes.remove(room_id);
        state.for_orchestrator.remove(room_id).unwrap_or_default()
    }

    pub(crate) fn count_failures(&self, key: &str, passed: bool) -> usize {
        let mut state = locked(&self.state);
        if passed {
            state.failures.remove(key);
            return 0;
        }
        let count = state.failures.entry(key.into()).or_default();
        *count += 1;
        *count
    }

    // --- What a window asks for

    /// Sends a message to the room's agents.
    pub fn send(self: &Arc<Self>, room_id: &str, text: &str, options: SendOptions) -> Outcome<JoinHandle<()>> {
        let room = self.room(room_id)?;
        attachments::validate(&options.attachments)?;
        let settings = self.settings();
        let mode = options.mode.clone().unwrap_or_else(|| room.mode.clone());
        let (named, text) = (text.trim().to_owned(), text.trim().to_owned());
        let (mention, prompt) = if mode == CollaborationMode::Lead && room.workstream.is_none() { mentioned(&named, &settings) } else { (None, named) };
        let lead = match &room.workstream {
            Some(stream) => stream.orchestrator.provider_id.clone(),
            None => mention.unwrap_or_else(|| resolve_lead(&settings, &room.lead_provider)),
        };
        self.costs.reset_task(room_id);
        Ok(self.start(room_id, lead.clone(), move |run| {
            let result = run.answer_message(&text, &prompt, mode, lead, options, &settings);
            if let Err(error) = &result && !error.stopped() {
                let content = format!("Error: {error}");
                run.append(RoomMessage { id: Uuid::new_v4().to_string(), role: MessageRole::System, content, timestamp: now_ms().into(), ..Default::default() })?;
            }
            result
        }))
    }

    /// Makes a room or workstream that no window asked for. Nothing starts in it yet.
    pub fn make(&self, new: New) -> Outcome<Arc<Room>> {
        let room = match new {
            New::Stream(setup) => self.store.create_workstream(&setup)?,
            New::Room { folder, read_only, mode, lead, run_commands } => {
                let room = self.store.create_room("", folder, read_only)?;
                self.store.change(&room.id, |room| -> Outcome<()> {
                    if mode == CollaborationMode::Council { room.judge_provider = lead } else { room.lead_provider = lead }
                    room.mode = mode;
                    room.auto_commands = run_commands.then_some(true);
                    Ok(())
                })?.0
            }
        };
        self.emit(&room.id, Event::RoomMade(room.clone()));
        Ok(room)
    }

    /// Takes a room out of the list: to the archive, or deleted for good. Agents at work in it are stopped first.
    pub fn take_away(&self, room_id: &str, for_good: bool) -> Outcome<()> {
        self.room(room_id)?;
        self.stop(room_id);
        self.stop_side(room_id);
        self.stop_terminal(room_id);
        self.store.remove(room_id)?;
        let next = self.room_to_work_in();
        let deleted = if for_good { self.purge(room_id) } else { Ok(()) };
        self.emit(room_id, Event::RoomGone { next });
        deleted
    }

    /// There is always a room to work in: a new one when the last was taken away.
    fn room_to_work_in(&self) -> Option<Arc<Room>> {
        let none = self.store.each_room().is_ok_and(|rooms| rooms.is_empty());
        if none { self.store.create_room("Room 1", None, false).ok() } else { None }
    }

    /// Deletes a new room that nobody wrote in, and says whether it did. Someone may have sent a message from a phone
    /// since the user looked. Without the user's own word for it, the room has to be as it was `made`: what they only
    /// chose or changed in it counts too.
    pub fn drop_unused(&self, room_id: &str, made: Option<&Room>) -> Outcome<bool> {
        let room = self.room(room_id)?;
        {
            // No work starts in it meanwhile.
            let _turn = locked(&self.turns);
            let busy = self.is_running(room_id) || self.is_answering_side(room_id) || self.in_terminal(room_id);
            let unused = |now: &Room| now.nobody_wrote() && made.is_none_or(|made| !now.changed_since(made));
            if busy || made.is_some() && self.hub.get().is_some_and(|hub| hub.chosen(&room)) || !self.store.remove_if(room_id, unused)? {
                return Ok(false);
            }
        }
        self.emit(room_id, Event::RoomGone { next: self.room_to_work_in() });
        // Nobody wrote in it, so there are no pictures and no agents who could go on. It is gone from the rooms either
        // way: when Windows doesn't let go of the file, an empty room stays in the archive.
        let _ = self.store.rooms.purge(room_id);
        Ok(true)
    }

    /// Deletes an archived room, and with it its pictures and how its agents could go on. The agents' programs keep their
    /// own copies.
    pub fn purge(&self, room_id: &str) -> Outcome<()> {
        let sets = self.store.rooms.list(true).ok().and_then(|list| list.rooms.iter().find(|room| room.id == room_id).map(attachments::image_sets)).unwrap_or_default();
        self.store.rooms.purge(room_id)?;
        attachments::forget_images(&self.store, room_id, sets);
        self.conversations.forget(&format!("{room_id}/"));
        let _ = std::fs::remove_dir_all(self.store.aside_dir(room_id));
        Ok(())
    }

    /// Summarizes everything but the latest messages now.
    pub fn compact(self: &Arc<Self>, room_id: &str) -> Outcome<JoinHandle<()>> {
        let room = self.room(room_id)?;
        let settings = self.settings();
        Ok(self.start(room_id, room.lead_provider.clone(), move |run| match run.summarize(&settings, true, false, false)? {
            Some(summary) => {
                // The user asked for a fresh start, so the agents get one too.
                run.engine.conversations.forget(&format!("{}/", run.room_id));
                run.save_summary(summary).map(drop)
            }
            None => Ok(()),
        }))
    }

    /// Asks every other agent about the current problem at once.
    pub fn war_room(self: &Arc<Self>, room_id: &str, message_id: Option<&str>, note: &str) -> Outcome<JoinHandle<()>> {
        let room = self.room(room_id)?;
        let settings = AppSettings { escalation_strategy: EscalationStrategy::WarRoom, ..self.settings() };
        if ordered_team(&settings).len() < 2 {
            return fail("Enable a second agent to collaborate.");
        }
        let about = match message_id {
            Some(id) => room.messages.iter().find(|m| m.id == id),
            None => room.messages.iter().rev().find(|m| m.role == MessageRole::Assistant),
        };
        let asked = room.messages.iter().rev().find(|m| m.role == MessageRole::User).map(|m| m.content.clone());
        let problem = [note.trim().to_owned(), asked.unwrap_or_default(), room.memory.goal.clone(), "Resolve current blocker".into()].into_iter().find(|t| !t.is_empty()).unwrap_or_default();
        let lead = about.and_then(|m| m.provider_id.clone()).unwrap_or_else(|| room.lead_provider.clone());
        let evidence = about.map(|m| js_start(&m.content, 2000).to_owned()).unwrap_or_default();
        let tried: Vec<String> = about.map(|m| format!("Prior attempt by {}: {}", short_label(&lead), js_start(&m.content, 350))).into_iter().collect();
        Ok(self.start(room_id, room.lead_provider.clone(), move |run| {
            let message = run.begin_message(&settings, &lead)?;
            run.call_the_team(&message, &lead, &problem, "User triggered War Room Rescue", &tried, &evidence, &settings, false)
        }))
    }

    /// Has another agent review an answer.
    pub fn second_opinion(self: &Arc<Self>, room_id: &str, message_id: &str, agent: ProviderId) -> Outcome<JoinHandle<()>> {
        let room = self.room(room_id)?;
        let Some(target) = room.messages.iter().find(|m| m.id == message_id).cloned() else { return fail("Message not found") };
        let settings = self.settings();
        let from = target.provider_id.clone().unwrap_or_else(|| room.lead_provider.clone());
        Ok(self.start(room_id, agent.clone(), move |run| {
            let room = run.room()?;
            let question = format!("Review, critique, or improve this previous response:\n\n{}", target.content);
            let message: Live = Arc::new(target.into());
            let log = run.track(&message, None, None);
            let consult = run.consult(&room, &from, &agent, &question, "", "User requested 2nd opinion", &settings, &log)?;
            {
                let mut m = locked(&message);
                let cost = m.cost_usd.map_or(0.0, |n| *n) + *consult.cost_usd;
                m.cost_usd = Some(crate::costs::round6(cost).into());
                m.consultations.get_or_insert_default().push(consult);
            }
            run.update(&message).map(drop)
        }))
    }

    /// Makes another agent the room's lead and has it carry on.
    pub fn hand_off(self: &Arc<Self>, room_id: &str, agent: ProviderId, note: &str) -> Outcome<JoinHandle<()>> {
        let before = self.room(room_id)?.lead_provider.clone();
        self.change_room(room_id, |room| Ok(room.lead_provider = agent.clone()))?;
        let words = match note.trim() {
            "" => format!("Handing off from {} to {}. Review the shared memory, invariants, and dead-ends above, and solve the current problem cleanly.", short_label(&before), short_label(&agent)),
            note => note.into(),
        };
        self.send(room_id, &format!("@{agent} {words}"), SendOptions { mode: Some(CollaborationMode::Lead), ..Default::default() })
    }

    fn team_message(&self, room_id: &str, message_id: &str) -> Outcome<(Arc<Room>, Live)> {
        let room = self.room(room_id)?;
        let Some(message) = room.messages.iter().find(|m| m.id == message_id).cloned() else { return fail("Message not found") };
        if self.is_running(room_id) {
            return fail("Wait for the active run to finish.");
        }
        Ok((room, Arc::new(message.into())))
    }

    /// Asks one agent of a Council or War Room again.
    pub fn retry_answer(self: &Arc<Self>, room_id: &str, message_id: &str, agent: ProviderId) -> Outcome<JoinHandle<()>> {
        let (_, message) = self.team_message(room_id, message_id)?;
        let settings = self.settings();
        Ok(self.start(room_id, agent.clone(), move |run| run.collect(&message, &settings, Some(&agent))))
    }

    /// Has the answers of a Council or War Room combined, by the room's judge or another agent.
    pub fn combine(self: &Arc<Self>, room_id: &str, message_id: &str, judge: Option<ProviderId>) -> Outcome<JoinHandle<()>> {
        let (room, message) = self.team_message(room_id, message_id)?;
        let settings = self.settings();
        let lead = judge.clone().unwrap_or_else(|| room.judge_provider.clone());
        Ok(self.start(room_id, lead, move |run| run.synthesize(&message, &settings, judge)))
    }

    /// Runs the room's test command for an applied change.
    pub fn verify(self: &Arc<Self>, room_id: &str, proposal_id: &str) -> Outcome<JoinHandle<()>> {
        let room = self.room(room_id)?;
        if self.is_running(room_id) {
            return fail("Wait for the active run to finish.");
        }
        let Some(proposal) = room.diff_proposals.iter().find(|p| p.id == proposal_id).cloned() else { return fail("Change not found.") };
        Ok(self.start(room_id, room.lead_provider.clone(), move |run| run.verify(&[proposal], true).map(drop)))
    }

    /// Changes a room for the user, and shows it.
    pub fn change_room<T>(&self, room_id: &str, change: impl FnOnce(&mut Room) -> Outcome<T>) -> Outcome<(Arc<Room>, T)> {
        let (room, value) = self.store.change(room_id, change)?;
        self.emit(room_id, Event::RoomUpdated(room.clone()));
        Ok((room, value))
    }

    fn change_proposal(&self, room_id: &str, proposal_id: &str, change: impl FnOnce(&mut Room, &DiffProposal) -> Outcome<DiffProposal>) -> Outcome<()> {
        // One lock for the file and the room, so that an agent's save can't come between them.
        let (room, proposal) = self.store.change(room_id, |room| -> Outcome<DiffProposal> {
            let Some(at) = room.diff_proposals.iter().position(|p| p.id == proposal_id) else { return fail("Diff proposal not found.") };
            let before = room.diff_proposals[at].clone();
            let after = change(room, &before)?;
            room.memory.updated_at = now_ms().into();
            room.diff_proposals[at] = after.clone();
            Ok(after)
        })?;
        self.emit(room_id, Event::ChangeUpdated(shared(&proposal)));
        self.emit(room_id, Event::MemoryUpdated(Arc::new(room.memory.clone())));
        Ok(())
    }

    /// Writes a waiting change to the project.
    pub fn apply_change(&self, room_id: &str, proposal_id: &str) -> Outcome<()> {
        self.change_proposal(room_id, proposal_id, |room, proposal| {
            let Some(root) = &room.workspace_path else { return fail("Room or workspace not found.") };
            let applied = edits::apply(root, proposal, room.read_only_workspace)?;
            room.memory.files_changed = files_after(&room.memory.files_changed, &applied);
            Ok(applied)
        })
    }

    pub fn reject_change(&self, room_id: &str, proposal_id: &str) -> Outcome<()> {
        self.change_proposal(room_id, proposal_id, |room, proposal| {
            if proposal.status != ProposalStatus::Pending {
                return fail("Only pending changes can be rejected.");
            }
            let ends = &mut room.memory.dead_ends;
            let note = format!("Rejected diff on {}: {}", change_label(proposal), proposal.explanation);
            if !ends.contains(&note) {
                ends.push(note);
                let extra = ends.len().saturating_sub(12);
                ends.drain(..extra);
            }
            Ok(DiffProposal { status: ProposalStatus::Rejected, ..proposal.clone() })
        })
    }

    /// Puts a file back to how it was before a change.
    pub fn revert_change(&self, room_id: &str, proposal_id: &str) -> Outcome<()> {
        self.change_proposal(room_id, proposal_id, |room, proposal| {
            let Some(root) = &room.workspace_path else { return fail("Room or workspace not found.") };
            let reverted = edits::revert(root, proposal, room.read_only_workspace)?;
            let path = current_path(proposal);
            let still = room.diff_proposals.iter().any(|p| p.id != proposal.id && current_path(p) == path && p.status == ProposalStatus::Applied);
            room.memory.files_changed.retain(|f| still || f != path);
            Ok(reverted)
        })
    }

    /// Makes a waiting change fit the file as it is now.
    pub fn refresh_change(&self, room_id: &str, proposal_id: &str) -> Outcome<()> {
        self.change_proposal(room_id, proposal_id, |room, proposal| match &room.workspace_path {
            Some(root) => edits::refresh(root, proposal),
            None => fail("Select the original workspace."),
        })
    }

    // --- Side chat

    /// Asks a question beside the work. With an orchestrator, it is the one that answers, and it takes instructions along.
    pub fn ask_side(self: &Arc<Self>, room_id: &str, question: &str) -> Outcome<JoinHandle<()>> {
        let text = question.trim().to_owned();
        if text.is_empty() {
            return fail("Write a question first.");
        }
        let room = self.room(room_id)?;
        let run = Run::new(self.clone(), room_id);
        {
            let mut state = locked(&self.state);
            if state.sides.contains_key(room_id) {
                return fail("Wait for the current answer first.");
            }
            state.sides.insert(room_id.into(), run.clone());
        }
        // Saved before anything else, so that the question stays when it is stopped right away.
        let asked = self.add_side(room_id, MessageRole::User, &text).inspect_err(|_| drop(locked(&self.state).sides.remove(room_id)))?;
        let engine = self.clone();
        std::thread::Builder::new().name("side chat".into()).spawn(move || {
            let result = catch_unwind(AssertUnwindSafe(|| {
                let settings = engine.settings();
                if room.workstream.is_some() { run.ask_orchestrator(&text, &asked, &settings) } else { run.ask_beside(&asked, &settings) }
            }))
                .unwrap_or_else(|_| fail("Something went wrong inside the app."));
            // The place is free before the answer shows, so that the next question can follow at once.
            {
                let mut state = locked(&engine.state);
                if state.sides.get(&run.room_id).is_some_and(|owner| Arc::ptr_eq(&owner.closed, &run.closed)) {
                    state.sides.remove(&run.room_id);
                }
            }
            let (words, error) = match result {
                Ok(words) => (words, None),
                Err(Trouble::Stopped) => (NO_ANSWER[0].into(), None),
                Err(error) => (format!("{} {error}", NO_ANSWER[1]), Some(error.to_string())),
            };
            let _ = engine.add_side(&run.room_id, MessageRole::Assistant, &words);
            engine.emit(&run.room_id, Event::SideEnded { error });
        }).map_err(Trouble::from)
    }

    pub fn is_answering_side(&self, room_id: &str) -> bool {
        locked(&self.state).sides.contains_key(room_id)
    }

    pub fn stop_side(&self, room_id: &str) -> bool {
        let side = locked(&self.state).sides.remove(room_id);
        side.inspect(Run::close).is_some()
    }

    /// Adds a line to the side chat, whichever kind of room it is. Returns its ID.
    pub(crate) fn add_side(&self, room_id: &str, role: MessageRole, content: &str) -> Outcome<String> {
        const KEPT: usize = 40;
        let id = Uuid::new_v4().to_string();
        let message = SideMessage { id: id.clone(), role, content: content.trim().into(), timestamp: now_ms().into(), ..Default::default() };
        self.change_room(room_id, |room| {
            let side = match &mut room.workstream {
                Some(stream) => &mut stream.side,
                None => room.side.get_or_insert_default(),
            };
            side.push(message);
            let extra = side.len().saturating_sub(KEPT);
            side.drain(..extra);
            Ok(())
        })?;
        Ok(id)
    }

    /// Takes an instruction from the side chat into the work: as a note while the orchestrator works, otherwise as a
    /// message that starts it.
    pub(crate) fn pass_on(self: &Arc<Self>, room_id: &str, text: &str) -> Passed {
        if self.is_running(room_id) {
            return if self.add_note(room_id, &Uuid::new_v4().to_string(), text) { Passed::Read } else { Passed::Busy };
        }
        // The run takes as long as the work does, so it isn't waited for. Its problems show in the room.
        match self.send(room_id, text, SendOptions::default()) {
            Ok(_) => Passed::Started,
            Err(error) => {
                self.emit(room_id, Event::Failed { error: error.to_string() });
                Passed::Busy
            }
        }
    }
}

fn resolve_lead(settings: &AppSettings, preferred: &ProviderId) -> ProviderId {
    if enabled(settings, preferred) {
        return preferred.clone();
    }
    ordered_team(settings).first().map_or_else(|| preferred.clone(), |p| p.id.clone())
}

/// An agent named at the start of a message answers it: "@gemini why?".
fn mentioned(text: &str, settings: &AppSettings) -> (Option<ProviderId>, String) {
    pattern!(MENTION, r"(?i)^@(claude|chatgpt|gemini|ollama|openrouter)\b[:,\s]*");
    let Some(found) = MENTION.captures(text) else { return (None, text.into()) };
    let agent: ProviderId = found[1].to_lowercase().into();
    if !enabled(settings, &agent) {
        return (None, text.into());
    }
    let rest = text[found[0].len()..].trim();
    (Some(agent), if rest.is_empty() { text } else { rest }.into())
}

impl Run {
    /// Watches a message, so that stopping can put it in order.
    pub(crate) fn track(&self, message: &Live, task: Option<&str>, on_stop: Option<OnStop>) -> WorkLog {
        // A Council on a task runs beside the orchestrator's own message.
        let own = task.map(str::to_owned).or_else(|| locked(message).workstream.as_ref().and_then(|w| w.task_id.clone()));
        let key = (self.room_id.clone(), own.unwrap_or_default());
        locked(&self.engine.state).tracked.insert(key, Tracked { message: message.clone(), on_stop });
        WorkLog { run: self.clone(), message: message.clone() }
    }

    pub(crate) fn begin_message(&self, settings: &AppSettings, agent: &ProviderId) -> Outcome<Live> {
        let config = settings.providers.get(agent);
        let message = RoomMessage {
            id: Uuid::new_v4().to_string(),
            role: MessageRole::Assistant,
            provider_id: Some(agent.clone()),
            model: config.map(|c| c.model.clone()),
            mode: config.map(|c| c.mode.clone()),
            timestamp: now_ms().into(),
            cost_usd: Some(0.0.into()),
            ..Default::default()
        };
        self.append(message.clone())?;
        Ok(Arc::new(message.into()))
    }

    fn answer_message(&self, text: &str, prompt: &str, mode: CollaborationMode, lead: ProviderId, options: SendOptions, settings: &AppSettings) -> Outcome<()> {
        // The current request stays outside the summary.
        let health = context_health(&*self.room()?, *settings.context_budget_tokens);
        if settings.auto_compact_context && health.status == Fullness::Crowded && health.active > 5 && let Some(summary) = self.summarize(settings, true, true, false)? {
            self.save_summary(summary)?;
        }
        let files = &options.attachments;
        let names: Vec<String> = options.project_files.iter().cloned().chain(files.iter().map(|f| f.name.clone())).collect();
        let message = RoomMessage {
            id: Uuid::new_v4().to_string(),
            role: MessageRole::User,
            content: text.into(),
            timestamp: now_ms().into(),
            attached_files: (!names.is_empty()).then_some(names),
            image_set: attachments::save_images(&self.engine.store, files)?,
            ..Default::default()
        };
        let shown = Arc::new(message.clone());
        let (mut room, first) = self.change(|room| {
            room.mode = mode.clone();
            room.messages.push(message);
            let first = room.memory.goal.is_empty() && !prompt.is_empty();
            if first {
                room.memory.goal = js_start(prompt, 240).into();
                room.memory.updated_at = now_ms().into();
            }
            first
        })?;
        if first {
            self.emit(Event::MemoryUpdated(Arc::new(room.memory.clone())));
        }
        self.emit(Event::MessageAdded(shown));
        // In a room, the message is the goal once nothing of the last one is open.
        let next_goal = |s: &Workstream| s.in_room == Some(true) && (s.goal.trim().is_empty() || s.tasks.iter().all(|t| t.status == TaskStatus::Done)) && !prompt.trim().is_empty();
        if room.workstream.as_ref().is_some_and(next_goal) {
            let (changed, ()) = self.change_stream(|s| s.goal = prompt.trim().into())?;
            room = changed;
        }
        if ordered_team(settings).is_empty() {
            return fail("Connect an agent in Settings to start.");
        }
        let project = project_files(&room, &options.project_files);
        let attached = std::iter::once(project).chain(attachments::in_words(files)).filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n\n");
        self.forget_setup()?;
        if room.workstream.is_some() {
            self.workstream(&attached, settings)
        } else {
            match mode {
                CollaborationMode::Council => self.council(prompt, &attached, settings),
                CollaborationMode::Pipeline => self.pipeline(prompt, &attached, settings),
                _ => self.lead(Job { agent: lead, problem: prompt, attached: &attached, settings, because: None }, &mut Effort::new(None, None)),
            }
        }
    }

    /// Summarizes everything but the latest messages. Nothing is saved yet. `beside` says that work goes on meanwhile:
    /// then it leaves the live view alone, takes its time, and fails if no agent can write it.
    pub(crate) fn summarize(&self, settings: &AppSettings, with_agent: bool, automatic: bool, beside: bool) -> Outcome<Option<Summary>> {
        let started = now_ms();
        let room = self.room()?;
        let (active, earlier) = active_messages(&room);
        if active.len() <= KEEP_RECENT {
            return Ok(None);
        }
        let cut = active.len() - KEEP_RECENT;
        let old = &active[..cut];
        // The app's own part is made anew from all the messages, so it doesn't wear away.
        let known = brief::written(&room.memory.rolling_brief);
        let kept = brief::kept(&room, &earlier.into_iter().chain(old.iter().copied()).collect::<Vec<_>>());
        let mut brief = quick_brief(known, old, &room.memory);
        let (mut by, records) = (None, Arc::new(Mutex::new(Vec::new())));
        // A workstream names its team, so nobody else writes its summary.
        let paced = room.workstream.as_ref().map(|s| paced_settings(settings, s.rules.as_ref()));
        let settings = paced.as_ref().unwrap_or(settings);
        let team: Option<Vec<ProviderId>> = room.workstream.as_ref().map(|s| std::iter::once(&s.orchestrator).chain(stream_agents(s)).map(|a| a.provider_id.clone()).collect());
        let writers: Vec<_> = ordered_team(settings).into_iter().filter(|p| team.as_ref().is_none_or(|t| t.contains(&p.id))).collect();
        let writer = writers.iter().find(|p| p.role == AgentRole::Researcher).or(writers.first()).filter(|_| with_agent);
        if let Some(writer) = writer {
            if !beside {
                self.status(format!("Summarizing {} older messages with {}", old.len(), short_label(&writer.id)));
            }
            let spoken: Vec<String> = old.iter().map(|m| {
                let speaker = if m.role == MessageRole::User { "USER".into() } else { m.provider_id.as_ref().map_or("SYSTEM".into(), |id| short_label(id).to_uppercase()) };
                format!("[{speaker}]: {}", js_start(&m.content, 1400))
            }).collect();
            let question = format!("{}Conversation to compact:\n{}", if known.is_empty() { String::new() } else { format!("Existing Brief:\n{known}\n\n") }, spoken.join("\n\n"));
            let route = Route { only: team, quiet: beside, purpose: Purpose::Summary, records: Some(records.clone()), ..Default::default() };
            let time = self.engine.timing.summary * if beside { 5 } else { 1 };
            // A slow summary would hold up the work, so after a while the quick summary is used instead.
            let answer = crate::run::with_time_limit(&self.cancel, Some(time), &Default::default(), |cancel| {
                self.call(&writer.id, settings, &route, &Seen { cancel: Some(cancel), ..Default::default() }, &|_| Prompt {
                    system: brief::DISTILL.into(),
                    messages: vec![Turn::user(question.clone())],
                    ..Default::default()
                })
            });
            match answer {
                Ok(Some(answer)) if !answer.reply.truncated && !answer.reply.text.trim().is_empty() => {
                    brief = answer.reply.text;
                    by = Some(answer.provider);
                }
                Err(Trouble::Stopped) => return Err(Trouble::Stopped),
                Err(error) if beside => return Err(error),
                _ if beside => return fail("The summary was not finished."),
                // The quick summary will do when a message is waiting for it.
                _ => {}
            }
        } else if beside {
            return fail("No agent can write a summary.");
        }
        let requests = locked(&records).clone();
        Ok(Some(Summary {
            brief: brief::complete(&brief, by.is_some(), &room, &kept),
            before: active[cut].id.clone(),
            count: old.len(),
            kept,
            way: if by.is_some() { Way::Summary } else { Way::Quick },
            by,
            automatic,
            ms: now_ms() - started,
            requests,
        }))
    }

    pub(crate) fn save_summary(&self, summary: Summary) -> Outcome<Arc<Room>> {
        let Summary { brief, before, count, kept, by, way, automatic, ms, requests } = summary;
        let budget = *self.engine.store.settings().context_budget_tokens;
        let size = |room: &Room| Count::About(context_health(room, budget).used_tokens as u64);
        let was = size(&*self.room()?);
        let marker = RoomMessage {
            id: Uuid::new_v4().to_string(),
            role: MessageRole::System,
            content: format!("Context compacted ({count} older turns distilled into Rolling Brief). Models now see a fresh, focused context window."),
            timestamp: now_ms().into(),
            compaction_marker: Some(CompactionMarker { compacted_count: (count as f64).into(), brief_preview: js_start(&brief, 260).into(), ..Default::default() }),
            ..Default::default()
        };
        let message = Some(marker.id.clone());
        let (room, ()) = self.change(|room| {
            let at = room.messages.iter().position(|m| m.id == before).unwrap_or(room.messages.len());
            room.messages.insert(at, marker);
            room.compacted_before_message_id = Some(before);
            room.memory.rolling_brief = brief;
            room.memory.updated_at = now_ms().into();
        })?;
        self.emit(Event::MemoryUpdated(Arc::new(room.memory.clone())));
        self.emit(Event::Compacted(context_health(&room, budget)));
        self.shortened(Compaction { ms, message, agent: by, way, automatic, before: was, after: size(&room), limit: Some(budget), parts: count, requests, kept: kept.labels, ..Default::default() });
        self.emit(Event::RoomUpdated(room.clone()));
        Ok(room)
    }

    fn pipeline(&self, prompt: &str, attached: &str, settings: &AppSettings) -> Outcome<()> {
        let [planner, builder, reviewer] = pipeline_team(settings)?;
        self.status(format!("Stage 1 of 3 · {} plans the work", short_label(&planner.id)));
        let question = format!("Stage 1 (Architecture & Research Plan) for:\n{prompt}\n\n{attached}");
        let plan = self.stage(&planner, settings, Purpose::Plan, question, &format!("**Pipeline Stage 1 — Plan ({})**", planner.role))?;
        let known: HashSet<String> = self.room()?.diff_proposals.iter().map(|p| p.id.clone()).collect();
        self.status(format!("Stage 2 of 3 · {} makes the changes", short_label(&builder.id)));
        let work = format!("Implement the Stage 1 plan for this task.\n{prompt}\n{attached}");
        self.lead(Job { agent: builder.id, problem: prompt, attached: &work, settings, because: None }, &mut Effort::new(None, None))?;
        let made = |room: &Room| room.diff_proposals.iter().filter(|p| !known.contains(&p.id)).cloned().collect::<Vec<_>>();
        let mut report = "Untested. Automatic verification is off.".to_owned();
        if settings.auto_run_test_after_build && self.engine.store.settings().auto_run_test_after_build {
            report = self.verify(&made(&*self.room()?), false)?;
        }
        let room = self.room()?;
        let built = room.messages.last().map(|m| m.content.clone()).unwrap_or_default();
        let changes = made(&room).into_iter().map(|p| format!("{} ({})\n{}", change_label(&p), p.status, p.unified_diff));
        let evidence = [prompt.to_owned(), attached.to_owned(), plan, built].into_iter().chain(changes).chain([report]).collect::<Vec<_>>().join("\n\n");
        self.status(format!("Stage 3 of 3 · {} reviews the changes", short_label(&reviewer.id)));
        let question = format!("Stage 3. Review the implementation against the original requirements. Distinguish pending, applied and tested changes.\n\n{evidence}");
        self.stage(&reviewer, settings, Purpose::Review, question, &format!("**Pipeline Stage 3 — Review ({})**", reviewer.role)).map(drop)
    }

    /// One agent's part of a pipeline, in a message of its own. Returns what the message says.
    fn stage(&self, config: &ProviderConfig, settings: &AppSettings, purpose: Purpose, question: String, title: &str) -> Outcome<String> {
        let message = self.begin_message(settings, &config.id)?;
        let message_id = {
            let mut m = locked(&message);
            m.agent_role = Some(config.role.clone());
            m.id.clone()
        };
        let log = self.track(&message, None, None);
        let room = self.room()?;
        let place = Place::of(&room);
        let images = attachments::images_for(&self.engine.store, room.messages.iter())?;
        let route = Route { message_id: Some(message_id), phase: Some(Phase::Answer), purpose, ..Default::default() };
        let answer = self.inspect(place.folder.as_deref(), &config.id, settings, &route, &Seen { log: Some(&log), plans: true, ..Default::default() }, &|config| Prompt {
            system: self.system_prompt(&room, &place, config, settings, Rules::None),
            messages: vec![Turn::user(question.clone())],
            images: images.clone(),
            ..Default::default()
        }, None)?;
        let content = format!("{title}\n\n{}", answer.reply.text);
        {
            let mut m = locked(&message);
            m.provider_id = Some(answer.provider);
            m.model = Some(answer.model);
            m.mode = Some(answer.mode);
            m.content.clone_from(&content);
            m.timestamp = now_ms().into();
            m.tokens = Some(Tokens { input: (answer.reply.input_tokens as f64).into(), output: (answer.reply.output_tokens as f64).into(), ..Default::default() });
            m.cost_usd = Some(answer.cost_usd.into());
        }
        self.update(&message)?;
        Ok(content)
    }
}

fn project_files(room: &Room, names: &[String]) -> String {
    let Some(root) = &room.workspace_path else { return String::new() };
    names.iter().map(|name| match read_file(root, name, Lines::default(), 12_000) {
        Ok(read) => format!("--- Attached File: {name} ---\n```\n{}\n```", read.content),
        Err(error) => format!("--- Attached File: {name} (unreadable: {error}) ---"),
    }).collect::<Vec<_>>().join("\n\n")
}
