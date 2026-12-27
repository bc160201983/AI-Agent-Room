//! Work steps, plans and what a running room is doing right now.
//! Mirrors `shared/workSteps.ts`, `shared/plans.ts`, `shared/liveWork.ts` and `src/activity.ts`.

use crate::catalog::pattern;
use crate::json::{maybe_number, number};
use crate::model::*;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

pub const AWAITING_APPROVAL: &str = "Waiting for your approval";
/// The work is finished, and another task's work is being checked and merged first.
pub const WAITS_FOR_MERGE: &str = "Waiting for another task to go in";
/// The work is finished, and the check of another task's work runs first.
pub const WAITS_FOR_CHECK: &str = "Waiting for another task’s check";
/// An agent that wrote something this short ago still counts as writing.
const STILL_WRITES: f64 = 15_000.0;
/// How many agents and replies of a run are remembered with their last sign of life.
const MAX_WRITERS: usize = 60;
pub const MAX_PLAN_STEPS: usize = 50;
const MAX_STEP_TEXT: usize = 300;
const COMBINING: &str = "Combining the answers";

fn ended(step: &WorkStep) -> f64 {
    *step.finished_at.unwrap_or(step.started_at)
}

/// Adds or updates a step. Keeps start order, and lets active work survive a burst of other agents' actions.
pub fn merge_step(steps: &mut Vec<WorkStep>, step: WorkStep) {
    if let Some(known) = steps.iter_mut().find(|row| row.id == step.id) {
        *known = step;
        return;
    }
    steps.push(step);
    if steps.len() > 100 {
        let oldest = steps.iter().enumerate().filter(|(_, row)| row.state != StepState::Running).min_by(|a, b| ended(a.1).total_cmp(&ended(b.1)));
        let at = oldest.map_or(0, |(i, _)| i);
        steps.remove(at);
    }
}

/// The steps to show while the list is short: what is running now, then what finished last.
pub fn visible_steps(steps: &[WorkStep], live: bool, count: usize) -> Vec<&WorkStep> {
    let running = |step: &&WorkStep| live && step.state == StepState::Running;
    let mut shown: Vec<_> = steps.iter().filter(running).collect();
    let mut recent: Vec<_> = steps.iter().filter(|step| !running(step)).collect();
    recent.sort_by(|a, b| ended(a).total_cmp(&ended(b)));
    let room = count.saturating_sub(shown.len());
    shown.extend_from_slice(&recent[recent.len().saturating_sub(room)..]);
    shown
}

fn clean(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(MAX_STEP_TEXT).collect()
}

/// A bounded copy of what an agent reported. A step without text says nothing, so it is dropped.
pub fn make_plan(provider_id: ProviderId, source: PlanSource, reported: Vec<PlanStep>, done_only: bool, now: Time) -> AgentPlan {
    let mut steps: Vec<PlanStep> = Vec::new();
    for step in reported {
        let text = clean(&step.text);
        if text.is_empty() || !step.status.known() {
            continue;
        }
        steps.push(PlanStep {
            id: step.id.filter(|id| !id.is_empty()).map(|id| id.chars().take(80).collect()),
            active_text: step.active_text.map(|t| clean(&t)).filter(|t| !t.is_empty() && *t != text),
            text,
            status: step.status,
            extra: Extra::new(),
        });
    }
    let more = steps.len().saturating_sub(MAX_PLAN_STEPS);
    steps.truncate(MAX_PLAN_STEPS);
    AgentPlan {
        provider_id,
        source,
        steps,
        updated_at: now,
        done_only: done_only.then_some(true),
        more: (more > 0).then(|| (more as f64).into()),
        extra: Extra::new(),
    }
}

/// One plan per agent: each update replaces that agent's previous plan in place.
pub fn merge_plan(plans: &mut Vec<AgentPlan>, plan: AgentPlan) {
    match plans.iter_mut().find(|row| row.provider_id == plan.provider_id) {
        Some(known) => *known = plan,
        None => plans.push(plan),
    }
}

/// Steps done, steps that count, and the one being worked on.
pub fn plan_progress(plan: &AgentPlan) -> (usize, usize, Option<&PlanStep>) {
    let count = |status: PlanStatus| plan.steps.iter().filter(|s| s.status == status).count();
    let current = plan.steps.iter().find(|s| s.status == PlanStatus::InProgress);
    (count(PlanStatus::Completed), plan.steps.len() - count(PlanStatus::Cancelled), current)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Answer,
    Judge,
}

/// When an agent last gave a sign of life in a reply.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Writer {
    /// The reply, by its ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    pub agent: ProviderId,
    /// When it was asked for its next step.
    #[serde(with = "number")]
    pub asked: f64,
    /// When it last wrote something.
    #[serde(default, with = "maybe_number", skip_serializing_if = "Option::is_none")]
    pub wrote: Option<f64>,
}

impl Writer {
    fn last(&self) -> f64 {
        self.wrote.map_or(self.asked, |at| at.max(self.asked))
    }
}

/// What a running room is doing right now. Another PC gets it as it is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveRun {
    pub id: String,
    #[serde(with = "number")]
    pub start: f64,
    pub status: String,
    /// When the status last changed.
    #[serde(default, with = "maybe_number", skip_serializing_if = "Option::is_none")]
    pub status_at: Option<f64>,
    pub agent: ProviderId,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<Phase>,
    #[serde(default, with = "maybe_number", skip_serializing_if = "Option::is_none")]
    pub phase_started_at: Option<f64>,
    #[serde(default)]
    pub streams: BTreeMap<ProviderId, String>,
    /// The latest text of each reply, for workstream agents writing at the same time.
    #[serde(default)]
    pub texts: BTreeMap<String, String>,
    /// Who writes which reply, and when they last did. Versions before 2.2 don't send it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub writers: Vec<Writer>,
}

impl LiveRun {
    pub fn new(id: String, start: f64, lead: ProviderId) -> Self {
        LiveRun {
            id,
            start,
            status: "Starting…".into(),
            status_at: None,
            agent: lead,
            text: String::new(),
            message_id: None,
            phase: None,
            phase_started_at: None,
            streams: BTreeMap::new(),
            texts: BTreeMap::new(),
            writers: Vec::new(),
        }
    }

    /// Forgets text that is a part of its reply by now.
    pub fn forget_written(&mut self, room: &Room) {
        self.texts.retain(|id, text| room.messages.iter().rev().find(|m| m.id == *id).is_none_or(|m| !m.content.contains(text.trim())));
    }

    /// Tells its times by another clock, for a run on another PC.
    pub fn shift(&mut self, by: f64) {
        self.start += by;
        for time in [&mut self.status_at, &mut self.phase_started_at].into_iter().flatten() {
            *time += by;
        }
        for writer in &mut self.writers {
            writer.asked += by;
            writer.wrote.iter_mut().for_each(|at| *at += by);
        }
    }

    pub fn status(&mut self, text: String, now: f64) {
        self.status = text;
        self.status_at = Some(now);
        self.text.clear();
    }

    pub fn progress(&mut self, agent: ProviderId, text: String, message_id: Option<String>, phase: Option<Phase>, at: Option<f64>) {
        self.heard(&agent, message_id.as_ref(), !text.is_empty(), at.unwrap_or(self.start));
        let same_phase = message_id == self.message_id && phase == self.phase;
        if !same_phase {
            self.streams.clear();
        }
        if !(same_phase && self.phase_started_at.is_some()) {
            self.phase_started_at = Some(at.unwrap_or(self.start));
        }
        self.streams.insert(agent.clone(), text.clone());
        if let Some(id) = &message_id {
            self.texts.insert(id.clone(), text.clone());
        }
        (self.agent, self.text, self.message_id, self.phase) = (agent, text, message_id, phase);
    }

    /// Notes that an agent was asked, or wrote something.
    fn heard(&mut self, agent: &ProviderId, message: Option<&String>, wrote: bool, at: f64) {
        match self.writers.iter_mut().find(|w| w.agent == *agent && w.message.as_ref() == message) {
            Some(writer) if wrote => writer.wrote = Some(at),
            Some(writer) => writer.asked = at,
            None => {
                if self.writers.len() >= MAX_WRITERS
                    && let Some(oldest) = (0..self.writers.len()).min_by(|a, b| self.writers[*a].last().total_cmp(&self.writers[*b].last()))
                {
                    self.writers.remove(oldest);
                }
                self.writers.push(Writer { message: message.cloned(), agent: agent.clone(), asked: at, wrote: wrote.then_some(at) });
            }
        }
    }

    /// Who last gave a sign of life in a reply: this agent, or anyone.
    fn writer(&self, message: Option<&str>, agent: Option<&ProviderId>) -> Option<&Writer> {
        self.writers.iter().filter(|w| w.message.as_deref() == message && agent.is_none_or(|agent| w.agent == *agent)).max_by(|a, b| a.last().total_cmp(&b.last()))
    }
}

/// What a step is called while it runs, and after. A kind from a newer version gets a plain word.
pub fn verbs(kind: &WorkKind) -> (&'static str, &'static str) {
    match kind {
        WorkKind::Search => ("Searching for", "Searched for"),
        WorkKind::Read => ("Reading", "Read"),
        WorkKind::List => ("Listing", "Listed"),
        WorkKind::Edit => ("Preparing edit", "Proposed edit"),
        WorkKind::Review => ("Reviewing", "Reviewed"),
        WorkKind::Command => ("Running", "Ran"),
        WorkKind::Consult => ("Asking", "Asked"),
        WorkKind::Handoff => ("Handing off to", "Handed off to"),
        WorkKind::Memory => ("Updating", "Updated"),
        WorkKind::Plan => ("Planning", "Planned"),
        WorkKind::Other(_) => ("Working on", "Worked on"),
    }
}

/// A command that is waiting for an answer, or was declined, has not run.
pub fn step_verb(step: &WorkStep, state: &StepState) -> &'static str {
    pattern!(TASK_NAME, r"^TASK-[0-9]");
    if let Some(picture) = &step.picture {
        return match state {
            StepState::Running if step.detail.as_deref() == Some(AWAITING_APPROVAL) => "Wants to take a picture",
            StepState::Running => "Taking a picture",
            _ if picture.set.is_empty() => "Took no picture",
            _ => "Took a picture",
        };
    }
    if step.kind == WorkKind::Command {
        if *state == StepState::Skipped {
            return "Did not run";
        }
        if *state == StepState::Running && step.detail.as_deref() == Some(AWAITING_APPROVAL) {
            return "Wants to run";
        }
    }
    // The orchestrator starts and updates tasks by name.
    if step.kind != WorkKind::Review && TASK_NAME.is_match(&step.target) {
        // It starts later, when what it waits for is done.
        let later = step.detail.as_deref().is_some_and(|detail| detail.starts_with("Starts "));
        return match step.kind {
            WorkKind::Handoff if later => "Lined up",
            WorkKind::Handoff => "Started",
            _ => "Updated",
        };
    }
    let (now, after) = verbs(&step.kind);
    // A command that failed or was stopped isn't running any more.
    let ended = *state == StepState::Done || (step.kind == WorkKind::Command && *state != StepState::Running);
    if ended { after } else { now }
}

/// Shows characters that could hide or reorder part of a command, such as text-direction marks.
pub fn visible_command(command: &str) -> String {
    pattern!(HIDDEN, r"[\p{Cc}\p{Cf}\p{Zl}\p{Zp}\p{Zs}]");
    let text = command.replace("\r\n", "\n");
    let shown = HIDDEN.replace_all(&text, |found: &regex::Captures| match found[0].chars().next() {
        Some(c @ ('\n' | '\t' | ' ')) => c.to_string(),
        Some(c) => format!("\\u{{{:X}}}", c as u32),
        None => String::new(),
    });
    shown.into_owned()
}

pub fn duration(ms: f64) -> String {
    let seconds = (ms / 1000.0).floor();
    if ms < 1000.0 {
        "<1s".into()
    } else if ms < 60_000.0 {
        format!("{seconds}s")
    } else {
        format!("{}m {}s", (seconds / 60.0).floor(), seconds % 60.0)
    }
}

/// One agent's line: what it is doing and since when, by the clock of the computer running the agents.
#[derive(Clone, Debug, PartialEq)]
pub struct LiveWork {
    pub agent: ProviderId,
    pub text: String,
    pub since: f64,
}

/// The replies this run is writing. Workstream agents each write their own.
pub fn current_replies<'a>(room: &'a Room, run: &LiveRun) -> Vec<&'a RoomMessage> {
    let written_now = |m: &&RoomMessage| Some(&m.id) == run.message_id.as_ref() || (m.role == MessageRole::Assistant && *m.timestamp >= run.start);
    room.messages.iter().filter(written_now).collect()
}

/// The plans of the replies being written, newest per agent. Council and War Room keep their plans in each agent's column.
pub fn current_plans<'a>(replies: &[&'a RoomMessage]) -> Vec<&'a AgentPlan> {
    let mut plans: Vec<&AgentPlan> = Vec::new();
    for plan in replies.iter().filter(|m| !m.is_group()).flat_map(|m| m.plans()).filter(|p| !p.steps.is_empty()) {
        match plans.iter_mut().find(|kept| kept.provider_id == plan.provider_id) {
            Some(kept) if kept.updated_at < plan.updated_at => *kept = plan,
            Some(_) => {}
            None => plans.push(plan),
        }
    }
    plans
}

/// What each agent in a running room is doing, the most urgent first: approvals, then the newest step.
/// `asking` lists the agents waiting for a command to be approved, with the time they asked.
pub fn live_work(room: &Room, run: Option<&LiveRun>, asking: &[(ProviderId, f64)]) -> Vec<LiveWork> {
    let Some(run) = run else { return vec![] };
    let mut lines: Vec<LiveWork> = Vec::new();
    let mut add = |agent: &ProviderId, text: String, since: f64| {
        if !lines.iter().any(|line| line.agent == *agent) {
            lines.push(LiveWork { agent: agent.clone(), text, since });
        }
    };
    for (agent, since) in asking {
        add(agent, AWAITING_APPROVAL.into(), *since);
    }
    let current = current_replies(room, run);
    let mut running: Vec<_> = current.iter().flat_map(|m| m.steps()).filter(|s| s.state == StepState::Running).collect();
    running.sort_by(|a, b| b.started_at.partial_cmp(&a.started_at).unwrap_or(Ordering::Equal));
    for step in running {
        let asks = step.kind == WorkKind::Command && step.detail.as_deref() == Some(AWAITING_APPROVAL);
        add(&step.provider_id, if asks { AWAITING_APPROVAL.into() } else { format!("{} {}", verbs(&step.kind).0, step.target) }, *step.started_at);
    }
    // In Council and War Room every agent answers at once.
    for entry in current.iter().flat_map(|m| m.entries()).filter(|e| e.status == EntryStatus::Pending) {
        let writing = run.streams.get(&entry.provider_id).is_some_and(|text| !text.is_empty());
        add(&entry.provider_id, if writing { "Writing an answer" } else { "Thinking" }.into(), run.phase_started_at.unwrap_or(run.start));
    }
    for task in room.tasks().iter().filter(|t| t.status == TaskStatus::Doing) {
        if let Some(agent) = &task.agent {
            add(agent, format!("Working on TASK-{}", *task.number), task.started_at.map_or(run.start, |t| *t));
        }
    }
    if lines.is_empty() {
        // Thinking starts when its last step ended.
        let last_step = current.iter().flat_map(|m| m.steps()).map(ended).fold(run.start.max(run.status_at.unwrap_or(0.0)), f64::max);
        let phase_start = run.phase_started_at.unwrap_or(run.start);
        let (text, since) = if run.phase == Some(Phase::Judge) {
            (COMBINING.to_owned(), phase_start)
        } else if run.status.starts_with("Compacting") {
            ("Compacting history".to_owned(), run.status_at.unwrap_or(run.start))
        } else if !run.text.is_empty() {
            ("Writing an answer".to_owned(), phase_start.max(last_step))
        } else {
            // Between steps, the step of its plan it is on, as the agent names it.
            let plans = current_plans(&current);
            let step = plans.iter().find(|p| p.provider_id == run.agent).and_then(|p| plan_progress(p).2);
            let named = step.map(|s| s.active_text.clone().filter(|t| !t.is_empty()).unwrap_or_else(|| s.text.clone()));
            (named.unwrap_or_else(|| "Thinking".into()), last_step)
        };
        lines.push(LiveWork { agent: run.agent.clone(), text, since });
    }
    lines
}

/// The newest reply of the orchestrator in this run.
fn led_by<'a>(room: &'a Room, run: &LiveRun) -> Option<&'a RoomMessage> {
    room.messages.iter().rev().find(|m| *m.timestamp >= run.start && m.workstream.as_ref().is_some_and(|w| w.by == StreamPart::Orchestrator))
}

/// When the orchestrator last gave a task out in this run. A reply from before that is an earlier try.
fn given_out(own: Option<&RoomMessage>, task: &WorkstreamTask) -> Option<f64> {
    let name = format!("TASK-{} · ", *task.number);
    own?.steps().iter().rev().find(|s| s.kind == WorkKind::Handoff && s.target.starts_with(&name)).map(|s| *s.started_at)
}

/// The replies being written now. In a workstream, every agent with a task in progress is working, not only the latest.
pub fn working_replies(run: Option<&LiveRun>, room: &Room) -> BTreeSet<String> {
    let Some(run) = run else { return BTreeSet::new() };
    let mut ids: BTreeSet<String> = run.message_id.iter().cloned().collect();
    let own = led_by(room, run);
    for task in room.tasks().iter().filter(|t| t.status == TaskStatus::Doing) {
        // Only the newest reply for a task is the one being written.
        let on_task = |m: &&RoomMessage| m.workstream.as_ref().is_some_and(|w| w.by == StreamPart::Agent && w.task_id.as_ref() == Some(&task.id));
        let given = given_out(own, task);
        ids.extend(room.messages.iter().rev().find(on_task).filter(|m| given.is_none_or(|at| *m.timestamp >= at)).map(|m| m.id.clone()));
    }
    ids
}

/// An agent at work, with what someone who looks wants to know: on what, what it does this moment, and what came before.
#[derive(Clone, Debug, PartialEq)]
pub struct AtWork {
    pub agent: ProviderId,
    /// It leads a workstream.
    pub orchestrator: bool,
    /// The task it works on, by its ID. The orchestrator and the agents of an ordinary room have none.
    pub task: Option<String>,
    /// The reply it writes, by its ID.
    pub message: Option<String>,
    pub now: String,
    /// Since when it does that.
    pub since: f64,
    /// Since when it works on the task or the answer.
    pub started: f64,
    /// The last thing it finished.
    pub last: Option<String>,
    /// The last thing it wrote.
    pub words: Option<String>,
    /// A command of it waits for the user.
    pub asks: bool,
    /// It was asked and neither does nor writes anything, so nothing on the screen moves.
    pub thinking: bool,
}

/// The end of what an agent wrote, as one line without the signs of formatting.
fn last_words(text: &str) -> Option<String> {
    let mut code = false;
    let mut last = None;
    for line in text.lines().map(str::trim) {
        if line.starts_with("```") {
            code = !code;
        } else if !code {
            let plain: String = line.trim_start_matches(|c: char| "#>-*+| ".contains(c)).chars().filter(|c| !"*`".contains(*c)).collect();
            last = Some(plain).filter(|plain| plain.chars().any(char::is_alphanumeric)).or(last);
        }
    }
    last.map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// A step in words, such as "Running npm test".
fn said_step(step: &WorkStep) -> String {
    pattern!(OF_TASK, r"^TASK-[0-9]+ · ");
    let what = step.command.as_deref().map_or_else(|| step.target.clone(), visible_command);
    let verb = step_verb(step, &step.state);
    // The task is named beside it.
    if step.kind == WorkKind::Review && OF_TASK.is_match(&what) { format!("{verb} the work") } else { format!("{verb} {what}") }
}

/// What the run says about itself, when it says more than who works.
fn said_status<'a>(run: &'a LiveRun, task: Option<&str>) -> Option<&'a str> {
    let of_task = run.status.strip_prefix("TASK-").and_then(|_| run.status.split_once(" · "));
    let said = match (task, of_task) {
        (Some(task), Some((name, said))) if name == task => said,
        (None, None) if !run.status.starts_with("Orchestrator · ") && !run.status.starts_with("Starting") => run.status.as_str(),
        _ => return None,
    };
    (!said.contains("· step ") && said != AWAITING_APPROVAL).then_some(said)
}

/// Between steps, the step of its plan that an agent is on, as it names it.
fn planned(message: Option<&RoomMessage>, agent: &ProviderId) -> Option<String> {
    let plan = message?.plans().iter().find(|p| p.provider_id == *agent)?;
    plan_progress(plan).2.map(|step| step.active_text.clone().filter(|t| !t.is_empty()).unwrap_or_else(|| step.text.clone()))
}

/// One agent's part in one reply.
#[derive(Default)]
struct Part<'a> {
    /// Who writes the reply when nothing in it says so.
    usual: ProviderId,
    /// Only what this agent does counts, because several answer in the same reply.
    only: Option<&'a ProviderId>,
    message: Option<&'a RoomMessage>,
    task: Option<&'a WorkstreamTask>,
    orchestrator: bool,
    started: f64,
    /// When its turn came, if that was later than `started`: a task can be given out again, and an orchestrator waits
    /// for its agents. Nothing was to be heard from it before.
    turn: Option<f64>,
    /// What it does when neither a step nor its plan says so.
    does: Option<&'static str>,
}

fn look(run: &LiveRun, asking: &[(ProviderId, f64)], clock: f64, part: Part) -> AtWork {
    let Part { usual, only, message, task, orchestrator, started, turn, does } = part;
    let id = message.map(|m| m.id.as_str());
    let newest = |running: bool| {
        let steps = message.map(RoomMessage::steps).unwrap_or_default().iter();
        steps.filter(|s| (s.state == StepState::Running) == running && only.is_none_or(|agent| s.provider_id == *agent)).max_by(|a, b| ended(a).total_cmp(&ended(b)))
    };
    let (running, last) = (newest(true), newest(false));
    let writer = id.and_then(|id| run.writer(Some(id), only));
    // Another agent may review the work, or stand in for the one that was chosen.
    let agent = running.map(|step| &step.provider_id).or(only).or(writer.map(|w| &w.agent)).or(message.and_then(|m| m.provider_id.as_ref())).unwrap_or(&usual).clone();
    let text = if only.is_some() { run.streams.get(&agent).filter(|_| run.message_id.as_deref() == id) } else { id.and_then(|id| run.texts.get(id)) }.filter(|text| !text.trim().is_empty());
    let wrote = writer.and_then(|w| w.wrote);
    // What the app itself knows: when the reply began, and when its last step ended.
    let turn = turn.unwrap_or(started);
    let step_end = last.map_or(0.0, ended).max(message.map_or(turn, |m| *m.timestamp)).max(if orchestrator { turn } else { 0.0 });
    // Words from before a step, or from a while ago, are no longer being written. Where several answer in one reply, the
    // words themselves are only there for the one that spoke last in the whole run.
    let writes = match (wrote, writer) {
        (Some(at), Some(writer)) => (text.is_some() || only.is_some() && at >= writer.asked) && at >= step_end && clock - at < STILL_WRITES,
        _ => text.is_some(),
    };
    let heard = step_end.max(writer.map_or(0.0, Writer::last));
    let waits = running.filter(|step| step.kind == WorkKind::Command && step.detail.as_deref() == Some(AWAITING_APPROVAL)).map(|step| *step.started_at);
    // Only in a reply without a step that says so can a question belong to another reply of the same agent.
    let waits = waits.or_else(|| asking.iter().find(|(id, _)| *id == agent).map(|(_, since)| *since).filter(|_| running.is_none() && task.is_none()));
    let name = task.map(|task| format!("TASK-{}", *task.number));
    let status = said_status(run, name.as_deref()).filter(|_| does.is_none() && only.is_none() && run.status_at.is_some_and(|at| at >= step_end.max(wrote.unwrap_or(0.0))));
    // Its copy of the project is being made, so no agent was asked yet.
    let prepares = message.is_none() && task.is_some();
    let (now, since) = match (waits, running) {
        (Some(at), _) => (AWAITING_APPROVAL.to_owned(), at),
        (None, Some(step)) if let Some(waits) = [WAITS_FOR_MERGE, WAITS_FOR_CHECK].into_iter().find(|waits| step.detail.as_deref() == Some(*waits)) => (waits.to_owned(), *step.started_at),
        (None, Some(step)) => (said_step(step), *step.started_at),
        _ if writes => (does.unwrap_or("Writing").into(), step_end.max(writer.map_or(0.0, |w| w.asked))),
        _ => match status {
            Some(said) => (said.to_owned(), run.status_at.unwrap_or(heard)),
            None if prepares => ("Getting ready".into(), turn),
            None => (planned(message, &agent).unwrap_or_else(|| does.unwrap_or("Thinking").into()), heard),
        },
    };
    let written = message.filter(|_| only.is_none()).map(|m| m.content.as_str()).or(message.and_then(|m| m.entries().iter().find(|e| Some(&e.provider_id) == only)).map(|e| e.content.as_str()));
    AtWork {
        asks: waits.is_some(),
        thinking: waits.is_none() && running.is_none() && !writes && !prepares,
        orchestrator,
        task: task.map(|t| t.id.clone()),
        message: message.map(|m| m.id.clone()),
        now,
        since,
        started,
        last: last.map(said_step),
        words: text.map(String::as_str).or(written).and_then(last_words),
        agent,
    }
}

/// Every agent at work in a room. One that works on two tasks at once is there twice. `live_work` tells the same in
/// fewer words, one line for each agent. `clock` is the time now.
pub fn at_work(room: &Room, run: Option<&LiveRun>, asking: &[(ProviderId, f64)], clock: f64) -> Vec<AtWork> {
    let Some(run) = run else { return vec![] };
    room.workstream.as_ref().and_then(|stream| in_stream(room, stream, run, asking, clock)).unwrap_or_else(|| in_room(room, run, asking, clock))
}

/// Who works in a workstream. Nothing when the orchestrator doesn't lead this run.
fn in_stream(room: &Room, stream: &Workstream, run: &LiveRun, asking: &[(ProviderId, f64)], clock: f64) -> Option<Vec<AtWork>> {
    let replies = || room.messages.iter().filter(|m| *m.timestamp >= run.start).filter_map(|m| Some((m, m.workstream.as_ref()?)));
    let own = led_by(room, run);
    let task_name = |task: &WorkstreamTask| format!("TASK-{} · ", *task.number);
    let mut all: Vec<AtWork> = Vec::new();
    // The app can still check a task whose agent is done with it, for example after its work was taken back.
    let checked = |task: &WorkstreamTask| replies().any(|(m, w)| w.by == StreamPart::Agent && w.task_id.as_ref() == Some(&task.id) && m.steps().iter().any(|s| s.state == StepState::Running));
    for task in stream.tasks.iter().filter(|t| t.status == TaskStatus::Doing || checked(t)) {
        let about = || replies().filter(|(_, w)| w.by == StreamPart::Agent && w.task_id.as_ref() == Some(&task.id)).map(|(m, _)| m);
        // A task from an earlier run counts from when it was given out again.
        let given = given_out(own, task);
        let started = task.started_at.map(|at| *at).filter(|at| *at >= run.start).or(given).or_else(|| about().next().map(|m| *m.timestamp)).unwrap_or(run.start);
        // Until its new reply begins, the one from an earlier try isn't what it does now.
        let message = about().last().filter(|m| given.is_none_or(|at| *m.timestamp >= at));
        // Its agent only comes after the plan, which is written between giving the task out and starting it.
        let plans = replies().filter(|(_, w)| w.by == StreamPart::Agent && w.task_id.is_none() && w.label.as_ref().is_some_and(|label| label.starts_with(&task_name(task))));
        let turn = plans.filter_map(|(m, _)| Some(*m.timestamp + *m.duration_ms?)).chain(given).fold(started, f64::max);
        let part = |only, does| look(run, asking, clock, Part { usual: task.agent.clone().unwrap_or_else(|| stream.agent.provider_id.clone()), only, message, task: Some(task), started, turn: Some(turn), does, ..Default::default() });
        match message {
            // Every agent of the team answers, and then one compares the answers.
            Some(council) if council.is_group() => {
                let answering: Vec<_> = council.entries().iter().filter(|e| e.status == EntryStatus::Pending).map(|e| part(Some(&e.provider_id), None)).collect();
                let compared = council.council.as_ref().is_some_and(|c| c.synthesis.is_some());
                if answering.is_empty() && !compared && council.entries().iter().any(|e| e.status == EntryStatus::Done) {
                    // The run itself only knows who spoke last, which can be the agent of another task.
                    let judges = run.phase == Some(Phase::Judge) && run.message_id.as_ref() == Some(&council.id);
                    let runs = council.steps().iter().rev().find(|s| s.state == StepState::Running).map(|s| &s.provider_id);
                    let asked = || run.writers.iter().filter(|w| w.message.as_ref() == Some(&council.id)).max_by(|a, b| a.asked.total_cmp(&b.asked)).map(|w| &w.agent);
                    let judge = runs.or(Some(&run.agent).filter(|_| judges)).or_else(asked).unwrap_or(&room.judge_provider);
                    all.push(part(Some(judge), Some(COMBINING)));
                }
                all.extend(answering);
            }
            None if task.agent.is_none() => {}
            _ => all.push(part(None, None)),
        }
    }
    // A plan is written before its task is given out.
    for (message, by) in replies().filter(|(m, w)| w.by == StreamPart::Agent && w.task_id.is_none() && m.duration_ms.is_none()) {
        if let Some(task) = stream.tasks.iter().find(|t| by.label.as_ref().is_some_and(|label| label.starts_with(&task_name(t)))) {
            let usual = message.provider_id.clone().unwrap_or_else(|| stream.agent.provider_id.clone());
            all.push(look(run, asking, clock, Part { usual, message: Some(message), task: Some(task), started: *message.timestamp, does: Some("Planning"), ..Default::default() }));
        }
    }
    // Asking an agent again, comparing answers or a shorter history can also be all that runs here.
    let led_by_another = || run.status.starts_with("Compacting") || run.message_id.is_some() || run.agent != stream.orchestrator.provider_id;
    if all.is_empty() && own.is_none() && led_by_another() {
        return None;
    }
    // While agents work the orchestrator waits for them, unless it does something itself.
    let started = own.map_or(run.start, |m| *m.timestamp).max(run.start);
    // Its turn comes after the last sign of life of its agents.
    let others: BTreeSet<&str> = replies().filter(|(_, w)| w.by == StreamPart::Agent).map(|(m, _)| m.id.as_str()).collect();
    let worked = replies().filter(|(m, _)| others.contains(m.id.as_str())).flat_map(|(m, _)| m.steps()).filter(|s| s.state != StepState::Running).map(ended);
    let said = run.writers.iter().filter(|w| w.message.as_deref().is_some_and(|id| others.contains(id))).map(Writer::last);
    let turn = worked.chain(said).fold(started, f64::max);
    let mut orchestrator = look(run, asking, clock, Part { usual: stream.orchestrator.provider_id.clone(), message: own, orchestrator: true, started, turn: Some(turn), ..Default::default() });
    let acts = own.is_some_and(|m| m.steps().iter().any(|s| s.state == StepState::Running && s.kind != WorkKind::Handoff));
    if all.is_empty() || acts || orchestrator.now == "Writing" {
        if all.iter().any(|one| one.asks) {
            orchestrator.asks = false;
        }
        all.insert(0, orchestrator);
    }
    // Whoever waits for the user comes first.
    all.sort_by_key(|one| !one.asks);
    Some(all)
}

/// Who works in a room without an orchestrator.
fn in_room(room: &Room, run: &LiveRun, asking: &[(ProviderId, f64)], clock: f64) -> Vec<AtWork> {
    let current = current_replies(room, run);
    live_work(room, Some(run), asking).into_iter().map(|line| {
        let message = current.iter().rev().find(|m| m.provider_id.as_ref() == Some(&line.agent) || m.steps().iter().any(|s| s.provider_id == line.agent) || m.entries().iter().any(|e| e.provider_id == line.agent)).or(current.last()).copied();
        let steps = || message.into_iter().flat_map(|m| m.steps()).filter(|s| s.provider_id == line.agent);
        let last = steps().filter(|s| s.state != StepState::Running).max_by(|a, b| ended(a).total_cmp(&ended(b)));
        let runs = steps().any(|s| s.state == StepState::Running);
        let group = message.is_some_and(RoomMessage::is_group);
        let text = if group { run.streams.get(&line.agent) } else { message.and_then(|m| run.texts.get(&m.id)).filter(|_| run.agent == line.agent) }.filter(|text| !text.trim().is_empty());
        let writer = run.writer(message.map(|m| m.id.as_str()), Some(&line.agent));
        let step_end = last.map_or(run.start, ended).max(message.map_or(0.0, |m| *m.timestamp)).max(run.start);
        let writes = text.is_some() && writer.and_then(|w| w.wrote).is_none_or(|at| at >= step_end && clock - at < STILL_WRITES);
        let heard = step_end.max(writer.map_or(0.0, Writer::last)).max(run.status_at.filter(|_| !group).unwrap_or(0.0));
        let asks = line.text == AWAITING_APPROVAL;
        let compacts = line.text.starts_with("Compacting");
        // The line of an agent that neither acts nor compares nor waits tells whether it writes.
        let (now, since) = if asks || runs || compacts {
            (line.text, line.since)
        } else if line.text == COMBINING {
            // The judge reads files too, and each of its steps is a sign of life.
            (line.text, if writes { line.since } else { heard.max(line.since) })
        } else if writes {
            ("Writing an answer".to_owned(), line.since)
        } else {
            (planned(message.filter(|_| !group), &line.agent).unwrap_or_else(|| "Thinking".into()), heard)
        };
        let written = message.filter(|m| !m.is_group() && m.provider_id.as_ref() == Some(&line.agent)).map(|m| m.content.as_str());
        AtWork {
            asks,
            thinking: !asks && !runs && !compacts && !writes,
            orchestrator: false,
            task: None,
            message: message.map(|m| m.id.clone()),
            now,
            since,
            started: run.start,
            last: last.map(said_step),
            words: text.map(String::as_str).or(written).and_then(last_words),
            agent: line.agent,
        }
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(id: &str, agent: ProviderId, kind: WorkKind, target: &str, from: f64, to: Option<f64>) -> WorkStep {
        WorkStep { id: id.into(), provider_id: agent, kind, target: target.into(), state: if to.is_some() { StepState::Done } else { StepState::Running }, started_at: from.into(), finished_at: to.map(Into::into), ..Default::default() }
    }

    fn reply(id: &str, part: StreamPart, task: Option<&str>, at: f64, steps: Vec<WorkStep>) -> RoomMessage {
        let agent = if part == StreamPart::Orchestrator { ProviderId::Claude } else { ProviderId::ChatGpt };
        RoomMessage { id: id.into(), role: MessageRole::Assistant, provider_id: Some(agent), timestamp: at.into(), steps: Some(steps), workstream: Some(WrittenBy { by: part, task_id: task.map(Into::into), ..Default::default() }), ..Default::default() }
    }

    fn stream(tasks: Vec<WorkstreamTask>, messages: Vec<RoomMessage>) -> Room {
        let choice = |id| AgentChoice { provider_id: id, ..Default::default() };
        Room { workstream: Some(Workstream { orchestrator: choice(ProviderId::Claude), agent: choice(ProviderId::ChatGpt), tasks, ..Default::default() }), messages, ..Default::default() }
    }

    fn task(id: &str, number: f64, status: TaskStatus) -> WorkstreamTask {
        WorkstreamTask { id: id.into(), number: number.into(), status, agent: Some(ProviderId::ChatGpt), started_at: Some(1000.0.into()), ..Default::default() }
    }

    #[test]
    fn tells_what_every_agent_does() {
        let test = WorkStep { command: Some("npm test".into()), ..step("s2", ProviderId::ChatGpt, WorkKind::Command, "npm test", 4000.0, None) };
        let mut room = stream(vec![task("a", 1.0, TaskStatus::Doing), task("b", 2.0, TaskStatus::Doing), task("c", 3.0, TaskStatus::Todo)], vec![
            reply("o", StreamPart::Orchestrator, None, 900.0, vec![step("h", ProviderId::Claude, WorkKind::Handoff, "TASK-1 · Fix", 950.0, None)]),
            reply("m1", StreamPart::Agent, Some("a"), 1000.0, vec![step("s1", ProviderId::ChatGpt, WorkKind::Read, "cart.js", 2000.0, Some(3000.0)), test]),
            reply("m2", StreamPart::Agent, Some("b"), 1000.0, vec![step("s3", ProviderId::ChatGpt, WorkKind::Search, "total", 2000.0, Some(2500.0))]),
        ]);
        room.messages[1].content = "## Plan\n\nThe total **ignores** `amount`.\n\n```\nlet x\n```\n".into();
        let mut run = LiveRun::new("r".into(), 500.0, ProviderId::Claude);
        let said = |all: &[AtWork]| all.iter().map(|one| (one.task.clone().unwrap_or_default(), one.now.clone(), one.since, one.last.clone().unwrap_or_default())).collect::<Vec<_>>();
        let is = |task: &str, now: &str, since: f64, last: &str| (task.to_owned(), now.to_owned(), since, last.to_owned());
        // One agent with two tasks is there twice, and the orchestrator only waits.
        let all = at_work(&room, Some(&run), &[], 7000.0);
        assert_eq!(said(&all), [is("a", "Running npm test", 4000.0, "Read cart.js"), is("b", "Thinking", 2500.0, "Searched for total")]);
        assert_eq!((all[0].words.as_deref(), all[1].words.as_deref(), all[1].started), (Some("The total ignores amount."), None, 1000.0));
        assert_eq!((all[0].thinking, all[1].thinking), (false, true));

        // What it writes, a review by another agent, and a question to the user.
        run.texts.insert("m2".into(), "I found it.\nNow I".into());
        room.messages[1].steps.as_mut().unwrap()[1] = step("s2", ProviderId::Gemini, WorkKind::Review, "TASK-1 · Fix", 5000.0, None);
        let all = at_work(&room, Some(&run), &[], 7000.0);
        assert_eq!(said(&all), [is("a", "Reviewing the work", 5000.0, "Read cart.js"), is("b", "Writing", 2500.0, "Searched for total")]);
        assert_eq!((&all[0].agent, all[1].words.as_deref()), (&ProviderId::Gemini, Some("Now I")));
        room.messages[2].steps.as_mut().unwrap().push(WorkStep { detail: Some(AWAITING_APPROVAL.into()), ..step("s4", ProviderId::ChatGpt, WorkKind::Command, "rm x", 6000.0, None) });
        let all = at_work(&room, Some(&run), &[(ProviderId::ChatGpt, 6000.0)], 7000.0);
        assert_eq!((all[0].task.as_deref(), all[0].asks, all[1].asks, all.len()), (Some("b"), true, false, 2));
    }

    #[test]
    fn tells_what_the_orchestrator_does_between_tasks() {
        let mut room = stream(vec![task("a", 1.0, TaskStatus::Done)], vec![reply("o", StreamPart::Orchestrator, None, 900.0, vec![step("h", ProviderId::Claude, WorkKind::Handoff, "TASK-1 · Fix", 950.0, Some(1500.0))])]);
        let mut run = LiveRun::new("r".into(), 500.0, ProviderId::Claude);
        run.status("Orchestrator · 1 of 1 tasks done".into(), 1600.0);
        let one = |room: &Room, run: &LiveRun| { let all = at_work(room, Some(run), &[], 7000.0); assert_eq!(all.len(), 1); all[0].clone() };
        let now = one(&room, &run);
        assert_eq!((&now.agent, now.now.as_str(), now.since, now.last.as_deref()), (&ProviderId::Claude, "Thinking", 1500.0, Some("Started TASK-1 · Fix")));
        // The app itself does something between two steps.
        run.status("Measuring".into(), 1700.0);
        assert_eq!((one(&room, &run).now.as_str(), one(&room, &run).since), ("Measuring", 1700.0));
        // It does something itself while an agent works.
        room.workstream.as_mut().unwrap().tasks.push(task("b", 2.0, TaskStatus::Doing));
        assert_eq!(one(&room, &run).task.as_deref(), Some("b"));
        run.texts.insert("o".into(), "Meanwhile".into());
        assert_eq!(at_work(&room, Some(&run), &[], 7000.0).iter().map(|one| one.now.clone()).collect::<Vec<_>>(), ["Writing", "Getting ready"]);
        assert!(at_work(&room, None, &[], 7000.0).is_empty());
    }

    #[test]
    fn tells_what_happens_in_an_ordinary_room() {
        let mut message = RoomMessage { workstream: None, ..reply("m", StreamPart::Agent, None, 1000.0, vec![step("s", ProviderId::ChatGpt, WorkKind::Read, "a.rs", 1100.0, Some(1200.0))]) };
        message.content = "First look.".into();
        let room = Room { messages: vec![message], ..Default::default() };
        let mut run = LiveRun::new("r".into(), 900.0, ProviderId::ChatGpt);
        let now = at_work(&room, Some(&run), &[], 7000.0).remove(0);
        assert_eq!((now.now.as_str(), now.last.as_deref(), now.words.as_deref(), now.message.as_deref()), ("Thinking", Some("Read a.rs"), Some("First look."), Some("m")));
        run.progress(ProviderId::ChatGpt, "It is **here**".into(), Some("m".into()), None, Some(1300.0));
        let writes = at_work(&room, Some(&run), &[], 7000.0).remove(0);
        assert_eq!((writes.words.as_deref(), now.thinking, writes.thinking), (Some("It is here"), true, false));
        // Its sentence from before is no longer being written, and it says so when it stays silent.
        let later = at_work(&room, Some(&run), &[], 60_000.0).remove(0);
        assert_eq!((later.now.as_str(), later.thinking, later.words.as_deref(), later.since), ("Thinking", true, Some("It is here"), 1300.0));
        // Nothing is written yet.
        let empty = Room::default();
        assert_eq!(at_work(&empty, Some(&LiveRun::new("r".into(), 900.0, ProviderId::Claude)), &[], 7000.0).remove(0).now, "Thinking");
    }

    fn at(run: &mut LiveRun, agent: ProviderId, message: &str, text: &str, phase: Phase, at: f64) {
        run.progress(agent, text.into(), Some(message.into()), Some(phase), Some(at));
    }

    #[test]
    fn notices_when_an_agent_falls_silent() {
        let read = step("s", ProviderId::ChatGpt, WorkKind::Read, "a.rs", 2000.0, Some(3000.0));
        let mut room = stream(vec![task("a", 1.0, TaskStatus::Doing)], vec![reply("m", StreamPart::Agent, Some("a"), 1000.0, vec![])]);
        let mut run = LiveRun::new("r".into(), 500.0, ProviderId::Claude);
        let now = |room: &Room, run: &LiveRun, clock: f64| { let one = at_work(room, Some(run), &[], clock).remove(0); (one.now, one.thinking, one.since) };
        at(&mut run, ProviderId::ChatGpt, "m", "", Phase::Answer, 1100.0);
        assert_eq!(now(&room, &run, 1500.0), ("Thinking".into(), true, 1100.0));
        at(&mut run, ProviderId::ChatGpt, "m", "I look at the tests.", Phase::Answer, 1900.0);
        assert_eq!(now(&room, &run, 2000.0), ("Writing".into(), false, 1100.0));
        // It wrote that before it read a file, and then it says nothing for a long time.
        room.messages[0].steps = Some(vec![read]);
        assert_eq!(now(&room, &run, 3100.0), ("Thinking".into(), true, 3000.0));
        at(&mut run, ProviderId::ChatGpt, "m", "I look at the tests. Now", Phase::Answer, 4000.0);
        assert!(!now(&room, &run, 4100.0).1 && now(&room, &run, 4000.0 + STILL_WRITES).1);
        // A second try begins now, also when the task began long ago.
        room.messages.push(reply("n", StreamPart::Agent, Some("a"), 900_000.0, vec![]));
        assert_eq!(now(&room, &run, 900_100.0), ("Thinking".into(), true, 900_000.0));
        // Its finished work waits for the work of another task.
        room.messages[1].steps = Some(vec![WorkStep { detail: Some(WAITS_FOR_MERGE.into()), ..step("g", ProviderId::ChatGpt, WorkKind::Command, "git merge main", 950_000.0, None) }]);
        assert_eq!(now(&room, &run, 2_000_000.0), (WAITS_FOR_MERGE.into(), false, 950_000.0));
        // Another PC's clock.
        let before = run.writers.clone();
        run.shift(10.0);
        assert_eq!((run.writers[0].asked, run.writers[0].wrote), (before[0].asked + 10.0, before[0].wrote.map(|at| at + 10.0)));
    }

    #[test]
    fn names_the_one_that_really_works() {
        // Claude stands in for ChatGPT, whose limit is used up.
        let mut room = stream(vec![task("a", 1.0, TaskStatus::Doing)], vec![reply("o", StreamPart::Orchestrator, None, 900.0, vec![step("h", ProviderId::Claude, WorkKind::Handoff, "TASK-1 · Fix", 4000.0, Some(4000.0))]), reply("m", StreamPart::Agent, Some("a"), 5000.0, vec![])]);
        let mut run = LiveRun::new("r".into(), 2000.0, ProviderId::Claude);
        at(&mut run, ProviderId::ChatGpt, "m", "", Phase::Answer, 5100.0);
        at(&mut run, ProviderId::Claude, "m", "", Phase::Answer, 5200.0);
        let now = |room: &Room, run: &LiveRun| at_work(room, Some(run), &[], 7000.0).into_iter().map(|one| (one.agent, one.now, one.task.unwrap_or_default(), one.orchestrator)).collect::<Vec<_>>();
        assert_eq!(now(&room, &run), [(ProviderId::Claude, "Thinking".into(), "a".into(), false)]);
        // The task is from an earlier run, so it counts from when it was given out again.
        room.messages[0].timestamp = 3000.0.into();
        assert_eq!(at_work(&room, Some(&run), &[], 7000.0)[0].started, 4000.0);

        // Gemini writes the plan before the task is given out.
        room.workstream.as_mut().unwrap().tasks[0].status = TaskStatus::Todo;
        room.messages[1] = RoomMessage { provider_id: Some(ProviderId::Gemini), workstream: Some(WrittenBy { by: StreamPart::Agent, label: Some("TASK-1 · Plan".into()), ..Default::default() }), ..reply("p", StreamPart::Agent, None, 5000.0, vec![]) };
        run.status("TASK-1 · Gemini plans".into(), 5000.0);
        assert_eq!(now(&room, &run), [(ProviderId::Gemini, "Planning".into(), "a".into(), false)]);
        room.messages[1].duration_ms = Some(50.0.into());
        assert_eq!(now(&room, &run), [(ProviderId::Claude, "Thinking".into(), String::new(), true)]);
    }

    #[test]
    fn a_task_that_is_given_out_again_gets_ready_first() {
        let read = step("s", ProviderId::ChatGpt, WorkKind::Read, "a.rs", 2000.0, Some(3000.0));
        let given = |at: f64| step("h", ProviderId::Claude, WorkKind::Handoff, "TASK-1 · Fix", at, Some(at));
        let mut room = stream(vec![task("a", 1.0, TaskStatus::Doing)], vec![reply("o", StreamPart::Orchestrator, None, 900.0, vec![given(950.0), given(600_000.0)]), reply("m", StreamPart::Agent, Some("a"), 1000.0, vec![read])]);
        let run = LiveRun::new("r".into(), 500.0, ProviderId::Claude);
        // Its copy is being made, and its first reply says nothing about this try.
        let one = at_work(&room, Some(&run), &[], 700_000.0).remove(0);
        assert_eq!((one.now.as_str(), one.thinking, one.since, one.started, one.message), ("Getting ready", false, 600_000.0, 1000.0, None));
        assert!(working_replies(Some(&run), &room).is_empty());
        room.messages.push(reply("n", StreamPart::Agent, Some("a"), 710_000.0, vec![]));
        let one = at_work(&room, Some(&run), &[], 711_000.0).remove(0);
        assert_eq!((one.now.as_str(), one.since, one.message.as_deref()), ("Thinking", 710_000.0, Some("n")));
        assert_eq!(working_replies(Some(&run), &room).into_iter().collect::<Vec<_>>(), ["n"]);
        // Afterwards the orchestrator hasn't been silent all that time: its turn came when the agent was done.
        room.messages[2].steps = Some(vec![step("t", ProviderId::ChatGpt, WorkKind::Command, "npm test", 712_000.0, Some(900_000.0))]);
        room.workstream.as_mut().unwrap().tasks[0].status = TaskStatus::Todo;
        let one = at_work(&room, Some(&run), &[], 901_000.0).remove(0);
        assert_eq!((one.orchestrator, one.now.as_str(), one.since), (true, "Thinking", 900_000.0));
        // The app runs the check again after it took the work back. The task itself waits by then.
        room.messages[2].steps.as_mut().unwrap().push(step("u", ProviderId::ChatGpt, WorkKind::Command, "npm test", 902_000.0, None));
        let all = at_work(&room, Some(&run), &[], 990_000.0);
        assert_eq!((all.len(), all[0].task.as_deref(), all[0].now.as_str(), all[0].thinking), (1, Some("a"), "Running npm test", false));
    }

    #[test]
    fn a_planned_task_gets_ready_after_its_plan() {
        let plan = RoomMessage { duration_ms: Some(240_000.0.into()), workstream: Some(WrittenBy { by: StreamPart::Agent, label: Some("TASK-1 · Plan".into()), ..Default::default() }), ..reply("p", StreamPart::Agent, None, 1000.0, vec![]) };
        let given = |at: f64| step("h", ProviderId::Claude, WorkKind::Handoff, "TASK-1 · Fix", at, Some(at));
        let mut room = stream(vec![WorkstreamTask { started_at: Some(241_010.0.into()), ..task("a", 1.0, TaskStatus::Doing) }], vec![reply("o", StreamPart::Orchestrator, None, 900.0, vec![given(950.0)]), plan.clone()]);
        let mut run = LiveRun::new("r".into(), 500.0, ProviderId::Claude);
        run.status("TASK-1 · Gemini plans".into(), 1100.0);
        let now = |room: &Room| { let one = at_work(room, Some(&run), &[], 242_000.0).remove(0); (one.now, one.since) };
        assert_eq!(now(&room), ("Getting ready".into(), 241_010.0));
        // It is planned once more later, and the time it was first started stays.
        room.messages[0].steps.as_mut().unwrap().push(given(500_000.0));
        room.messages.push(RoomMessage { timestamp: 500_100.0.into(), ..plan });
        assert_eq!(now(&room), ("Getting ready".into(), 740_100.0));
    }

    #[test]
    fn a_judge_shows_beside_another_task_and_is_not_silent_between_its_steps() {
        let entry = |agent| CouncilEntry { provider_id: agent, status: EntryStatus::Done, ..Default::default() };
        let mut council = reply("c", StreamPart::Agent, Some("a"), 1000.0, vec![]);
        council.provider_id = None;
        council.council = Some(Council { entries: vec![entry(ProviderId::ChatGpt), entry(ProviderId::Gemini)], ..Default::default() });
        let read = |to| step("s", ProviderId::Gemini, WorkKind::Read, "a.rs", 200_000.0, to);
        let mut room = stream(vec![WorkstreamTask { agent: None, ..task("a", 1.0, TaskStatus::Doing) }, task("b", 2.0, TaskStatus::Doing)], vec![council, reply("m", StreamPart::Agent, Some("b"), 1000.0, vec![])]);
        let mut run = LiveRun::new("r".into(), 500.0, ProviderId::Claude);
        at(&mut run, ProviderId::ChatGpt, "c", "Mine", Phase::Answer, 5000.0);
        at(&mut run, ProviderId::Gemini, "c", "", Phase::Judge, 6000.0);
        // The agent of the other task spoke last, so the run itself says nothing about the judge.
        at(&mut run, ProviderId::ChatGpt, "m", "I look", Phase::Answer, 7000.0);
        let first = |room: &Room, run: &LiveRun, clock: f64| { let one = at_work(room, Some(run), &[], clock).remove(0); (one.agent, one.now, one.since, one.thinking) };
        assert_eq!(first(&room, &run, 7100.0), (ProviderId::Gemini, COMBINING.into(), 6000.0, true));
        room.messages[0].steps = Some(vec![read(None)]);
        assert_eq!(first(&room, &run, 201_000.0), (ProviderId::Gemini, "Reading a.rs".into(), 200_000.0, false));
        // What it writes shows too, and so does an answer beside the other task.
        room.messages[0].steps = None;
        at(&mut run, ProviderId::Gemini, "c", "Both", Phase::Judge, 8000.0);
        at(&mut run, ProviderId::ChatGpt, "m", "I look at", Phase::Answer, 8100.0);
        assert!(!first(&room, &run, 8200.0).3 && first(&room, &run, 8000.0 + STILL_WRITES).3);
        room.messages[0].council.as_mut().unwrap().entries[1].status = EntryStatus::Pending;
        assert_eq!(first(&room, &run, 8200.0).1, "Writing");
        // Once the answers are compared, only the other task is left.
        let council = room.messages[0].council.as_mut().unwrap();
        council.entries[1].status = EntryStatus::Done;
        council.synthesis = Some(Synthesis::default());
        assert_eq!(at_work(&room, Some(&run), &[], 8200.0).len(), 1);

        // In an ordinary room the judge has read a file a second ago, long after it was asked first.
        room.workstream = None;
        room.messages.truncate(1);
        room.messages[0].workstream = None;
        room.messages[0].council.as_mut().unwrap().synthesis = None;
        room.messages[0].steps = Some(vec![read(Some(300_000.0))]);
        let mut run = LiveRun::new("r".into(), 500.0, ProviderId::Claude);
        at(&mut run, ProviderId::Gemini, "c", "", Phase::Judge, 6000.0);
        assert_eq!(first(&room, &run, 301_000.0), (ProviderId::Gemini, COMBINING.into(), 300_000.0, true));
    }

    #[test]
    fn tells_who_answers_in_a_council() {
        let entry = |agent, status| CouncilEntry { provider_id: agent, status, ..Default::default() };
        let mut council = reply("c", StreamPart::Agent, Some("a"), 1000.0, vec![step("s", ProviderId::Gemini, WorkKind::Read, "a.rs", 2000.0, None)]);
        council.provider_id = None;
        council.council = Some(Council { entries: vec![entry(ProviderId::ChatGpt, EntryStatus::Pending), entry(ProviderId::Gemini, EntryStatus::Pending), entry(ProviderId::Claude, EntryStatus::Done)], ..Default::default() });
        let mut room = stream(vec![WorkstreamTask { agent: None, ..task("a", 1.0, TaskStatus::Doing) }], vec![council]);
        let mut run = LiveRun::new("r".into(), 500.0, ProviderId::Claude);
        run.status("TASK-1 · asking 3 agents".into(), 1000.0);
        at(&mut run, ProviderId::ChatGpt, "c", "It is the index", Phase::Answer, 6900.0);
        let now = |room: &Room, run: &LiveRun| at_work(room, Some(run), &[], 7000.0).into_iter().map(|one| (one.agent, one.now, one.words.unwrap_or_default(), one.orchestrator)).collect::<Vec<_>>();
        assert_eq!(now(&room, &run), [(ProviderId::ChatGpt, "Writing".into(), "It is the index".into(), false), (ProviderId::Gemini, "Reading a.rs".into(), String::new(), false)]);
        // One of them compares the answers.
        room.messages[0].council.as_mut().unwrap().entries.iter_mut().for_each(|e| e.status = EntryStatus::Done);
        room.messages[0].steps = None;
        run.status("Combining team responses".into(), 6950.0);
        at(&mut run, ProviderId::Claude, "c", "", Phase::Judge, 6960.0);
        assert_eq!(now(&room, &run), [(ProviderId::Claude, COMBINING.into(), String::new(), false)]);

        // Later the user asks only Gemini again. The orchestrator isn't in that run.
        room.workstream.as_mut().unwrap().tasks[0].status = TaskStatus::Done;
        room.messages[0].council.as_mut().unwrap().entries[1].status = EntryStatus::Pending;
        let mut again = LiveRun::new("x".into(), 6000.0, ProviderId::Gemini);
        assert!(now(&room, &again).iter().all(|one| one.0 == ProviderId::Gemini && !one.3));
        at(&mut again, ProviderId::Gemini, "c", "", Phase::Answer, 6100.0);
        assert_eq!(now(&room, &again), [(ProviderId::Gemini, "Thinking".into(), String::new(), false)]);
    }
}
