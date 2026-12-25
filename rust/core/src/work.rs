//! Work steps, plans and what a running room is doing right now.
//! Mirrors `shared/workSteps.ts`, `shared/plans.ts`, `shared/liveWork.ts` and `src/activity.ts`.

use crate::catalog::pattern;
use crate::json::{maybe_number, number};
use crate::model::*;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

pub const AWAITING_APPROVAL: &str = "Waiting for your approval";
pub const MAX_PLAN_STEPS: usize = 50;
const MAX_STEP_TEXT: usize = 300;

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
    }

    pub fn status(&mut self, text: String, now: f64) {
        self.status = text;
        self.status_at = Some(now);
        self.text.clear();
    }

    pub fn progress(&mut self, agent: ProviderId, text: String, message_id: Option<String>, phase: Option<Phase>, at: Option<f64>) {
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
        return if step.kind == WorkKind::Handoff { "Started" } else { "Updated" };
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
            ("Combining the answers".to_owned(), phase_start)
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

/// The replies being written now. In a workstream, every agent with a task in progress is working, not only the latest.
pub fn working_replies(run: Option<&LiveRun>, room: &Room) -> BTreeSet<String> {
    let Some(run) = run else { return BTreeSet::new() };
    let mut ids: BTreeSet<String> = run.message_id.iter().cloned().collect();
    for task in room.tasks().iter().filter(|t| t.status == TaskStatus::Doing) {
        // Only the newest reply for a task is the one being written.
        let on_task = |m: &&RoomMessage| m.workstream.as_ref().is_some_and(|w| w.by == StreamPart::Agent && w.task_id.as_ref() == Some(&task.id));
        ids.extend(room.messages.iter().rev().find(on_task).map(|m| m.id.clone()));
    }
    ids
}
