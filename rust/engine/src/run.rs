//! One run of a room: who owns it, what it may still save, and what its agents are seen doing.
//! Mirrors `runManager.ts`, `workLog.ts` and `patience.ts` in `electron/orchestrator`.
//!
//! Agents work on threads of their own, so Stop can come at any moment. Once a run is closed, nothing it does is saved
//! or shown any more. Everything a run writes goes through here to keep that promise.

use crate::engine::Engine;
use crate::events::{CommandRequest, Event};
use crate::files::Page;
use crate::trouble::{Outcome, Trouble};
use agent_room_agents::{AgentError, Cancel, PlanUpdate};
use agent_room_core::catalog::short_label;
use agent_room_core::context::js_start;
use agent_room_core::model::*;
use agent_room_core::rooms::now_ms;
use agent_room_core::work::{make_plan, merge_plan, merge_step};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// A message while it is written, shared by everyone who adds to it.
pub type Live = Arc<Mutex<RoomMessage>>;

pub fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Clone)]
pub struct Run {
    pub engine: Arc<Engine>,
    pub room_id: String,
    pub cancel: Cancel,
    pub(crate) closed: Arc<Mutex<bool>>,
    /// The paths of each project folder, read once for a run.
    pub(crate) map: Arc<Mutex<HashMap<String, Arc<Page>>>>,
}

impl Run {
    pub fn new(engine: Arc<Engine>, room_id: &str) -> Self {
        Run { engine, room_id: room_id.into(), cancel: Cancel::new(), closed: Arc::default(), map: Arc::default() }
    }

    /// Ends the run for good. What it is doing right now is finished first, and nothing comes after.
    pub(crate) fn close(&self) {
        *locked(&self.closed) = true;
        self.cancel.cancel();
    }

    /// Does something only while the run goes on.
    fn open<T>(&self, work: impl FnOnce() -> T) -> Option<T> {
        let closed = locked(&self.closed);
        (!*closed).then(work)
    }

    pub fn check(&self) -> Outcome<()> {
        if self.cancel.is_set() || *locked(&self.closed) { Err(Trouble::Stopped) } else { Ok(()) }
    }

    pub fn emit(&self, event: Event) {
        self.open(|| self.engine.emit(&self.room_id, event));
    }

    pub fn status(&self, text: impl Into<String>) {
        self.emit(Event::Status { text: text.into() });
    }

    pub fn room(&self) -> Outcome<Arc<Room>> {
        self.check()?;
        self.engine.room(&self.room_id)
    }

    /// Changes the latest version of the room. Fails when the run was stopped, also at the last moment.
    pub fn change<T>(&self, change: impl FnOnce(&mut Room) -> T) -> Outcome<(Arc<Room>, T)> {
        self.try_change(|room| Ok(change(room)))
    }

    pub fn try_change<T>(&self, change: impl FnOnce(&mut Room) -> Outcome<T>) -> Outcome<(Arc<Room>, T)> {
        self.engine.store.change(&self.room_id, |room| {
            self.check()?;
            change(room)
        })
    }

    pub fn append(&self, message: RoomMessage) -> Outcome<Arc<Room>> {
        let shown = Arc::new(message.clone());
        let (room, ()) = self.change(|room| room.messages.push(message))?;
        self.emit(Event::MessageAdded(shown));
        Ok(room)
    }

    /// Saves a message as it is now, and shows it.
    pub fn update(&self, message: &Live) -> Outcome<Arc<Room>> {
        let now = locked(message).clone();
        let shown = Arc::new(now.clone());
        let (room, ()) = self.change(|room| {
            if let Some(saved) = room.messages.iter_mut().find(|m| m.id == now.id) {
                *saved = now;
            }
        })?;
        self.emit(Event::MessageUpdated(shown));
        Ok(room)
    }

    pub fn change_memory(&self, change: impl FnOnce(&mut MemoryState)) -> Outcome<Arc<Room>> {
        let (room, ()) = self.change(|room| {
            change(&mut room.memory);
            room.memory.updated_at = now_ms().into();
        })?;
        self.emit(Event::MemoryUpdated(Arc::new(room.memory.clone())));
        Ok(room)
    }

    /// Asks the user about a command and waits, however long it takes.
    pub fn ask_user(&self, agent: &ProviderId, command: &str, folder: &str) -> Outcome<bool> {
        self.check()?;
        let request = CommandRequest {
            id: Uuid::new_v4().to_string(),
            room_id: self.room_id.clone(),
            provider_id: agent.clone(),
            command: command.into(),
            folder: folder.into(),
            requested_at: now_ms(),
        };
        let request_id = request.id.clone();
        let answered = self.open(|| {
            let answered = self.engine.approvals.hold(request.clone());
            self.engine.emit(&self.room_id, Event::CommandRequested(request));
            answered
        });
        // Stopping the room takes the question back, which closes the channel. So does ending only this task.
        let (engine, room_id, id) = (self.engine.clone(), self.room_id.clone(), request_id);
        let _taking_back = self.cancel.on_cancel(move || if engine.approvals.take(&id).is_some() {
            engine.emit(&room_id, Event::CommandResolved { request_id: id });
        });
        answered.and_then(|answered| answered.recv().ok()).ok_or(Trouble::Stopped)
    }
}

/// The steps and plans of one message.
#[derive(Clone)]
pub struct WorkLog {
    pub run: Run,
    pub message: Live,
}

/// What a finished step has to show.
#[derive(Default)]
pub struct Evidence {
    pub proposal_id: Option<String>,
    pub locations: Option<Vec<FileLine>>,
    pub command: Option<String>,
    pub output: Option<String>,
    pub picture: Option<Picture>,
}

/// Something an agent is doing. When the run is stopped, the engine marks it as stopped.
pub struct Step {
    log: WorkLog,
    step: WorkStep,
}

impl WorkLog {
    fn publish(&self, step: WorkStep) {
        self.run.open(|| {
            let mut message = locked(&self.message);
            merge_step(message.steps.get_or_insert_default(), step.clone());
            let message_id = message.id.clone();
            drop(message);
            self.run.engine.emit(&self.run.room_id, Event::Step { message_id, step });
        });
    }

    pub fn start(&self, agent: &ProviderId, kind: WorkKind, target: &str) -> Step {
        let flat = target.split_whitespace().collect::<Vec<_>>().join(" ");
        let step = WorkStep {
            id: Uuid::new_v4().to_string(),
            provider_id: agent.clone(),
            kind,
            target: js_start(&flat, 240).into(),
            state: StepState::Running,
            started_at: now_ms().into(),
            ..Default::default()
        };
        self.publish(step.clone());
        Step { log: self.clone(), step }
    }

    /// A step that is over as soon as it is told.
    pub fn did(&self, agent: &ProviderId, kind: WorkKind, target: &str, detail: &str) {
        self.start(agent, kind, target).done(detail);
    }

    /// The agent's own plan, as its command-line program last reported it.
    pub fn plan(&self, agent: &ProviderId, update: PlanUpdate) {
        let plan = make_plan(agent.clone(), update.source, update.steps, update.done_only, now_ms().into());
        self.run.open(|| {
            let mut message = locked(&self.message);
            merge_plan(message.plans.get_or_insert_default(), plan.clone());
            let message_id = message.id.clone();
            drop(message);
            self.run.engine.emit(&self.run.room_id, Event::Plan { message_id, plan });
        });
    }
}

impl Step {
    pub fn progress(&self, detail: &str) {
        self.log.publish(WorkStep { detail: Some(js_start(detail, 200).into()), ..self.step.clone() });
    }

    /// It only waited until now, so its time counts from here.
    pub fn begin(&mut self) {
        self.step.started_at = now_ms().into();
        self.log.publish(self.step.clone());
    }

    /// It takes a picture, which will be there when it ends.
    pub fn pictures(&mut self, shows: &str) {
        self.step.picture = Some(Picture { shows: js_start(shows, 300).into(), ..Default::default() });
        self.log.publish(self.step.clone());
    }

    pub fn done(self, detail: &str) {
        self.end(detail, StepState::Done);
    }

    pub fn failed(self, detail: &str) {
        self.end(detail, StepState::Failed);
    }

    pub fn end(self, detail: &str, state: StepState) {
        self.end_with(detail, state, Evidence::default());
    }

    pub fn end_with(self, detail: &str, state: StepState, evidence: Evidence) {
        let Evidence { proposal_id, locations, command, output, picture } = evidence;
        self.log.publish(WorkStep { detail: Some(js_start(detail, 200).into()), state, finished_at: Some(now_ms().into()), proposal_id, locations, command, output, picture: picture.or(self.step.picture), ..self.step });
    }
}

/// How long the model has been writing, which doesn't count against its time.
#[derive(Clone, Default)]
pub struct Writing(Arc<Mutex<(Option<Instant>, Duration)>>);

/// A longer silence means that the model is no longer writing.
const WRITING_PAUSE: Duration = Duration::from_secs(15);
/// How often a time limit is looked at.
const LOOK_AGAIN: Duration = Duration::from_millis(250);

impl Writing {
    pub fn on(&self) {
        let mut state = locked(&self.0);
        if let Some(gap) = state.0.map(|last| last.elapsed()).filter(|gap| *gap < WRITING_PAUSE) {
            state.1 += gap;
        }
        state.0 = Some(Instant::now());
    }

    /// The model turned to something else.
    pub fn off(&self) {
        locked(&self.0).0 = None;
    }

    pub fn total(&self) -> Duration {
        locked(&self.0).1
    }

    /// What is left of a time limit, never ending in the middle of writing.
    fn left(&self, started: Instant, limit: Duration) -> Duration {
        let (last, total) = *locked(&self.0);
        let now = Instant::now();
        let normal = (started + limit + total).saturating_duration_since(now);
        normal.max(last.map_or(Duration::ZERO, |last| (last + WRITING_PAUSE).saturating_duration_since(now)))
    }
}

/// Runs an attempt for at most `limit`, not counting time spent writing. None says that the time ran out.
pub fn with_time_limit<T>(cancel: &Cancel, limit: Option<Duration>, writing: &Writing, attempt: impl FnOnce(&Cancel) -> Outcome<T>) -> Outcome<Option<T>> {
    let Some(limit) = limit else { return attempt(cancel).map(Some) };
    let (inner, _following) = cancel.child();
    let started = Instant::now();
    let (done, finished) = std::sync::mpsc::channel::<()>();
    std::thread::scope(|scope| {
        let stop = &inner;
        let watch = scope.spawn(move || {
            loop {
                let left = writing.left(started, limit);
                if left.is_zero() {
                    stop.cancel();
                    return true;
                }
                // The writing can end at any moment, and the time may be up then. Dropping `done` ends the wait.
                if finished.recv_timeout(left.min(LOOK_AGAIN)) != Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
                    return false;
                }
            }
        });
        let result = attempt(&inner);
        drop(done);
        let late = watch.join().unwrap_or(false);
        if cancel.is_set() {
            return Err(Trouble::Stopped);
        }
        if late { Ok(None) } else { result.map(Some) }
    })
}

/// How long to wait before asking an agent again. Plan limits and outages end on their own, so the last wait repeats
/// until the agent answers. Any other error that may pass gets one try for each wait.
#[derive(Clone, Debug)]
pub struct Waits {
    pub limit: Vec<Duration>,
    pub outage: Vec<Duration>,
    pub other: Vec<Duration>,
    /// How often to look whether the user changed the agents meanwhile.
    pub look: Duration,
}

impl Default for Waits {
    fn default() -> Self {
        let seconds = |list: &[u64]| list.iter().map(|s| Duration::from_secs(*s)).collect();
        Waits { limit: seconds(&[300, 600, 900]), outage: seconds(&[15, 30, 60, 120, 300, 600]), other: seconds(&[15, 60, 300]), look: Duration::from_secs(2) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Again {
    Yes,
    /// The user picked other agents, so there is no point in waiting for this one.
    Changed,
    /// Waiting won't help.
    No,
}

/// Keeps a workstream alive when an agent can't answer for a while, instead of ending the run.
#[derive(Default)]
pub struct Patience {
    waits: usize,
    others: usize,
    step: Option<Step>,
}

impl Patience {
    fn next(&mut self, waits: &Waits, error: &AgentError) -> Option<Duration> {
        if !error.retryable {
            return None;
        }
        let list = if error.rate_limit {
            &waits.limit
        } else if error.outage {
            &waits.outage
        } else {
            self.others += 1;
            return waits.other.get(self.others - 1).copied();
        };
        self.waits += 1;
        list.get((self.waits - 1).min(list.len() - 1)).copied()
    }

    fn close(&mut self, detail: &str, state: StepState) {
        if let Some(step) = self.step.take() {
            step.end(detail, state);
        }
    }

    /// Waits, then says whether to ask again.
    pub fn after(&mut self, run: &Run, error: &Trouble, agent: &ProviderId, log: impl FnOnce() -> Outcome<WorkLog>, changed: impl Fn() -> bool) -> Outcome<Again> {
        run.check()?;
        let problem = if let Trouble::Agent(problem) = error { Some(problem) } else { None };
        let Some((problem, wait)) = problem.and_then(|p| Some((p, self.next(&run.engine.timing.waits, p)?))) else {
            self.close("Still not answering", StepState::Failed);
            return Ok(Again::No);
        };
        if self.step.is_none() {
            let target = format!("{}{}", short_label(agent), if problem.rate_limit { " again when its limit resets" } else { " again" });
            self.step = Some(log()?.start(agent, WorkKind::Consult, &target));
        }
        let at = chrono::Local::now() + wait;
        if let Some(step) = &self.step {
            step.progress(&format!("Next try at {} · {}", at.format("%H:%M"), js_start(&problem.message.split_whitespace().collect::<Vec<_>>().join(" "), 150)));
        }
        let until = Instant::now() + wait;
        while let Some(left) = until.checked_duration_since(Instant::now()).filter(|left| !left.is_zero()) {
            if !run.cancel.sleep(left.min(run.engine.timing.waits.look)) {
                return Err(Trouble::Stopped);
            }
            if changed() {
                self.close("The agents changed", StepState::Stopped);
                return Ok(Again::Changed);
            }
        }
        Ok(Again::Yes)
    }

    /// The agent answered, so the next problem starts from the shortest wait.
    pub fn answered(&mut self) {
        (self.waits, self.others) = (0, 0);
        self.close("Answering again", StepState::Done);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: fn(u64) -> Duration = Duration::from_millis;

    #[test]
    fn an_attempt_has_a_time_limit_that_writing_extends() {
        let go = Cancel::new();
        let quick = with_time_limit(&go, Some(MS(500)), &Writing::default(), |_| Ok(1)).unwrap();
        let slow = with_time_limit(&go, Some(MS(40)), &Writing::default(), |cancel| Ok(cancel.sleep(MS(20_000)))).unwrap();
        assert_eq!((quick, slow, go.is_set()), (Some(1), None, false));
        // It keeps writing past its limit, then ends by itself.
        let writing = Writing::default();
        let wrote = with_time_limit(&go, Some(MS(60)), &writing, |cancel| {
            for _ in 0..8 {
                writing.on();
                cancel.sleep(MS(20));
            }
            Ok(!cancel.is_set())
        });
        assert!(wrote.unwrap() == Some(true) && writing.total() >= MS(100));
        // It writes past its limit, then turns to something else.
        let writing = Writing::default();
        let start = Instant::now();
        let turned = with_time_limit(&go, Some(MS(60)), &writing, |cancel| {
            writing.on();
            cancel.sleep(MS(150));
            writing.off();
            Ok(cancel.sleep(MS(20_000)))
        });
        assert!(turned.unwrap().is_none() && start.elapsed() < MS(5000), "{:?}", start.elapsed());
        std::thread::scope(|scope| {
            let run = scope.spawn(|| with_time_limit(&go, Some(MS(60_000)), &Writing::default(), |cancel| Ok(cancel.sleep(MS(60_000)))));
            std::thread::sleep(MS(30));
            go.cancel();
            assert!(run.join().unwrap().unwrap_err().stopped());
        });
        assert!(with_time_limit(&Cancel::new(), None, &Writing::default(), |_| crate::trouble::fail::<()>("no")).is_err());
    }
}
