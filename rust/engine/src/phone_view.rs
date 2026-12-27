//! What a phone shows of a room beside its chat: the side chat, each task in full, what every agent did and changed, and
//! how much of the agents' plans is used. A phone gets short forms, and a changed file only when it is opened.

use crate::Engine;
use crate::phones::object;
use crate::router::{enabled, ordered_team};
use crate::stopped_partway;
use agent_room_agents::accounts::Limit;
use agent_room_core::autonomy::AUTONOMY_LEVELS;
use agent_room_core::catalog::{PROVIDERS, effective_effort, short_label, uses_agy};
use agent_room_core::changes::{change_size, current_path, readable_diff};
use agent_room_core::context::js_start;
use agent_room_core::json::Num;
use agent_room_core::ledger::{Entry, PlanWindow, Totals};
use agent_room_core::model::*;
use agent_room_core::rooms::now_ms;
use agent_room_core::rules::with_pace;
use agent_room_core::workstream::{DECIDES, stream_agents, stream_at_once, task_state};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

/// The longest text of a task, and of an answer in the side chat.
const LONG: usize = 3000;
const ANSWER: usize = 12_000;
const CHANGES: usize = 100;
/// The most lines of a changed file, and letters in them.
const LINES: usize = 1500;
const LETTERS: usize = 120_000;

fn cut(text: &str, most: usize) -> String {
    let text = text.trim();
    let start = js_start(text, most);
    if start.len() < text.len() { format!("{start}…") } else { start.to_owned() }
}

/// Nothing at all for an empty text.
fn words(text: Option<&str>, most: usize) -> Value {
    text.map(str::trim).filter(|text| !text.is_empty()).map_or(Value::Null, |text| json!(cut(text, most)))
}

fn tokens(totals: &Totals) -> u64 {
    totals.input.tokens + totals.output.tokens
}

fn paid(totals: &Totals) -> f64 {
    totals.charged().unwrap_or(0.0) + totals.billed().unwrap_or(0.0)
}

// --- Tasks

/// What became of a task's work, and whether that is a problem.
fn gate_words(gate: &TaskGate) -> (String, bool) {
    // Without a check, what the reviewer said is what decided.
    if let Some(review) = gate.review.as_ref().filter(|_| gate.check == GateCheck::None && gate.outcome != GateOutcome::Empty) {
        let who = short_label(&review.reviewer_provider);
        match review.verdict {
            Verdict::Approved if gate.outcome == GateOutcome::In => return (format!("Approved by {who}"), false),
            Verdict::ChangesRequested => return (format!("{who} asked for changes"), true),
            _ => {}
        }
    }
    let (text, problem) = match (&gate.outcome, &gate.check) {
        (GateOutcome::Empty, check) => ("No files changed", *check == GateCheck::Failed),
        (GateOutcome::Out, GateCheck::Failed) => ("Check failed, not merged", true),
        (GateOutcome::Out, _) => ("Not merged", true),
        (_, GateCheck::Failed) => ("Check failed", true),
        (_, GateCheck::Passed) => ("Check passed", false),
        _ => ("Merged", false),
    };
    (text.into(), problem)
}

pub(crate) fn task(task: &WorkstreamTask, running: bool, used: &[Arc<Entry>]) -> Value {
    let totals = Totals::of(used.iter().filter(|entry| entry.task.as_ref() == Some(&task.id)));
    let gate = task.gate.as_ref().map(gate_words);
    let review = task.gate.as_ref().and_then(|gate| gate.review.as_ref()).filter(|review| review.verdict != Verdict::Approved);
    let took = task.finished_at.zip(task.started_at).map(|(end, start)| *end - *start).filter(|ms| *ms > 0.0);
    let proof = |proof: &Proof| json!({ "kind": proof.kind, "text": cut(&proof.text, 300) });
    object([
        ("number", json!(task.number)),
        ("title", json!(task.title)),
        ("status", json!(task_state(task, running))),
        ("agent", json!(task.agent)),
        ("result", words(task.result.as_deref(), LONG)),
        ("stoppedPartway", json!(stopped_partway(task))),
        ("details", words(Some(&task.details), LONG)),
        ("after", json!(task.after.as_ref().filter(|after| !after.is_empty()))),
        ("tries", json!(task.tries.filter(|tries| **tries > 0.0))),
        ("gate", json!(gate.as_ref().map(|gate| &gate.0))),
        ("gateFailed", json!(gate.as_ref().map(|gate| gate.1).filter(|failed| *failed))),
        ("review", words(review.map(|review| review.comments.as_str()), LONG)),
        ("proof", json!(task.proof.as_ref().map(|all| all.iter().map(proof).collect::<Vec<_>>()))),
        ("tookMs", json!(took.map(Num))),
        ("tokens", json!(Some(tokens(&totals)).filter(|n| *n > 0))),
        ("usd", json!(Some(paid(&totals)).filter(|usd| *usd > 0.0))),
    ])
}

// --- The side chat

pub(crate) fn side(room: &Room, answering: bool, settings: &AppSettings) -> Value {
    let (agent, said) = match &room.workstream {
        Some(stream) => (Some(stream.orchestrator.provider_id.clone()), stream.side.as_slice()),
        // The same agent that answers there: the lead, or else the first one that is connected.
        None => {
            let lead = Some(room.lead_provider.clone()).filter(|id| enabled(settings, id));
            (lead.or_else(|| ordered_team(settings).first().map(|p| p.id.clone())), room.side.as_deref().unwrap_or_default())
        }
    };
    let message = |m: &SideMessage| object([("id", json!(m.id)), ("role", json!(m.role)), ("content", json!(cut(&m.content, ANSWER))), ("timestamp", json!(m.timestamp)), ("passed", json!(m.passed))]);
    object([("agent", json!(agent)), ("answering", json!(answering)), ("messages", said.iter().map(message).collect())])
}

// --- The overview

fn effort_words(effort: &ReasoningEffort) -> &'static str {
    match effort {
        ReasoningEffort::Low => ", low effort",
        ReasoningEffort::Medium => ", medium effort",
        ReasoningEffort::High => ", high effort",
        ReasoningEffort::XHigh => ", extra high effort",
        ReasoningEffort::Max => ", max effort",
        _ => "",
    }
}

/// A model with the effort it runs at.
fn model_words(choice: &AgentChoice, settings: &AppSettings) -> String {
    let model = choice.model.trim();
    let effort = match settings.providers.get(&choice.provider_id) {
        Some(cfg) => effective_effort(&choice.provider_id, &cfg.mode, model, &choice.reasoning_effort, uses_agy(cfg.cli_path.as_deref())),
        None => choice.reasoning_effort.clone(),
    };
    let effort = effort_words(&effort);
    // Antigravity's models have the effort in their name, such as "gemini-4-neon-high".
    let named = match effort {
        ", low effort" => "-low",
        ", medium effort" => "-medium",
        ", high effort" => "-high",
        ", extra high effort" => "-xhigh",
        _ => "",
    };
    let model = model.strip_suffix(named).unwrap_or(model);
    format!("{}{effort}", if model.is_empty() || model == "default" { "Default model" } else { model })
}

/// How long each agent worked in a room, as far as its messages say.
fn worked(room: &Room) -> HashMap<&ProviderId, f64> {
    let mut worked = HashMap::new();
    for message in &room.messages {
        if message.is_group() {
            for entry in message.entries() {
                *worked.entry(&entry.provider_id).or_default() += *entry.duration_ms;
            }
        } else if let (Some(agent), Some(ms)) = (&message.provider_id, message.duration_ms) {
            *worked.entry(agent).or_default() += *ms;
        }
    }
    worked
}

/// The agents of a room with what each did there: those that have a part in it, and any other that worked.
fn members(room: &Room, used: &[Arc<Entry>], worked: &HashMap<&ProviderId, f64>, settings: &AppSettings) -> Vec<Value> {
    let set = |id: &ProviderId| settings.providers.get(id).map(|cfg| AgentChoice { provider_id: id.clone(), model: cfg.model.clone(), reasoning_effort: cfg.reasoning_effort.clone(), ..Default::default() });
    let rules = room.workstream.as_ref().and_then(|s| s.rules.as_ref());
    let model_words = |agent: &AgentChoice| model_words(&with_pace(settings, rules, agent, false), settings);
    let mut parts: Vec<(ProviderId, &str, String)> = match &room.workstream {
        Some(stream) => {
            let mut parts = vec![(stream.orchestrator.provider_id.clone(), "Orchestrator", model_words(&stream.orchestrator))];
            for agent in stream_agents(stream) {
                let model = model_words(agent);
                match parts.iter_mut().find(|part| part.0 == agent.provider_id) {
                    // One agent can have both parts, each with a model of its own.
                    Some(part) if part.2 != model => part.2 += &format!("\nTasks with {model}"),
                    Some(_) => {}
                    None => parts.push((agent.provider_id.clone(), "", model)),
                }
            }
            parts
        }
        None => {
            let (id, part) = if room.mode == CollaborationMode::Council { (&room.judge_provider, "Judge") } else { (&room.lead_provider, if room.mode == CollaborationMode::Lead { "Lead" } else { "" }) };
            vec![(id.clone(), part, set(id).as_ref().map_or_else(String::new, model_words))]
        }
    };
    let mut totals: HashMap<&ProviderId, Totals> = HashMap::new();
    for entry in used {
        totals.entry(&entry.agent).or_default().add(entry);
    }
    for id in PROVIDERS.iter().filter(|id| worked.contains_key(id) || totals.contains_key(id)) {
        if !parts.iter().any(|part| part.0 == *id) {
            let reviewer = rules.and_then(|r| r.reviewer.clone()).filter(|r| r.provider_id == *id);
            parts.push((id.clone(), "", reviewer.or_else(|| set(id)).as_ref().map_or_else(String::new, model_words)));
        }
    }
    parts.into_iter().map(|(id, role, model)| {
        let tasks = room.tasks().iter().filter(|t| t.status == TaskStatus::Done && t.agent.as_ref() == Some(&id)).count();
        json!({ "agent": id, "role": role, "model": model, "tasks": tasks, "workedMs": Num(worked.get(&id).copied().unwrap_or(0.0)), "tokens": totals.get(&id).map_or(0, tokens) })
    }).collect()
}

/// What the agents of a room and of its project remember, under the names the window uses.
fn memory(room: &Room, project: &[String]) -> Vec<Value> {
    let memory = &room.memory;
    let one = |text: &str| Some(text.trim().to_owned()).filter(|text| !text.is_empty()).into_iter().collect::<Vec<_>>();
    let lists = [
        ("Pinned rules", memory.invariants.clone()),
        ("Key decisions", memory.decisions.clone()),
        ("Failed attempts", memory.dead_ends.clone()),
        ("Blockers", memory.blockers.clone()),
        ("Project memory", project.to_vec()),
        ("Conversation summary", one(&memory.rolling_brief)),
    ];
    lists.into_iter().filter(|(_, items)| !items.is_empty()).map(|(title, items)| json!({ "title": title, "items": items.iter().map(|item| cut(item, LONG)).collect::<Vec<_>>() })).collect()
}

fn setup(room: &Room) -> Vec<Value> {
    let mut rows = vec![("Folder", room.workspace_path.clone().unwrap_or_else(|| "None".into()))];
    if room.read_only_workspace {
        rows.push(("Files", "Read only".into()));
    }
    if let Some(stream) = &room.workstream {
        if let Some(name) = stream.branch.as_ref().filter(|b| b.mode != BranchMode::Current).and_then(|b| b.name.clone()) {
            rows.push(("Branch", name));
        }
        rows.push(("At the same time", match stream_at_once(stream) {
            DECIDES => "The orchestrator decides".into(),
            1 => "1 agent".into(),
            n => format!("{n} agents"),
        }));
        rows.push(("Check for each task", stream.check.clone().filter(|check| !check.trim().is_empty()).unwrap_or_else(|| "None".into())));
        rows.push(("Commands", AUTONOMY_LEVELS.iter().find(|level| level.id == stream.autonomy).unwrap_or(&AUTONOMY_LEVELS[0]).title.into()));
    } else {
        rows.push(("Mode", match room.mode {
            CollaborationMode::Council => "Council",
            CollaborationMode::Pipeline => "Pipeline",
            _ => "Lead",
        }.into()));
        rows.push(("Commands", if room.auto_commands == Some(true) { "Run without asking" } else { "Ask first" }.into()));
    }
    rows.into_iter().map(|(name, value)| json!({ "name": name, "value": value })).collect()
}

/// A change without its lines, or with them when it is opened.
pub(crate) fn change(change: &DiffProposal, whole: bool) -> Value {
    let (added, removed) = change_size(change);
    let (diff, more) = if whole { lines(&readable_diff(change)) } else { (Value::Null, false) };
    object([
        ("id", json!(change.id)),
        ("path", json!(current_path(change))),
        ("state", json!(change.status)),
        ("agent", json!(change.proposed_by)),
        ("about", words(Some(&change.explanation), if whole { LONG } else { 600 })),
        ("added", json!(added)),
        ("removed", json!(removed)),
        ("diff", diff),
        ("more", json!(Some(more).filter(|more| *more))),
    ])
}

/// The first lines of a change, and whether there are more.
fn lines(diff: &str) -> (Value, bool) {
    let mut letters = 0;
    let shown: Vec<&str> = diff.split('\n').take(LINES).take_while(|line| {
        letters += line.len() + 1;
        letters <= LETTERS
    }).collect();
    let text = shown.join("\n");
    let more = text.len() < diff.len();
    (json!(text), more)
}

pub(crate) fn overview(room: &Room, project: &[String], used: &[Arc<Entry>], settings: &AppSettings) -> Value {
    let worked = worked(room);
    let totals = Totals::of(used);
    let files: BTreeSet<&str> = room.diff_proposals.iter().filter(|p| p.status == ProposalStatus::Applied).map(current_path).collect();
    // What waits for the user comes first, then the newest.
    let (waiting, others): (Vec<_>, Vec<_>) = room.diff_proposals.iter().filter(|p| p.status != ProposalStatus::Withdrawn).partition(|p| p.status == ProposalStatus::Pending);
    let cached = totals.cached.tokens.min(totals.input.tokens);
    json!({
        "workedMs": Num(worked.values().sum()),
        "files": files.len(),
        "members": members(room, used, &worked, settings),
        "changes": waiting.into_iter().chain(others).take(CHANGES).map(|p| change(p, false)).collect::<Vec<_>>(),
        "usage": { "fresh": totals.input.tokens - cached, "cached": cached, "output": totals.output.tokens, "usd": Num(paid(&totals)), "worth": Num(totals.worth().unwrap_or(0.0)) },
        "memory": memory(room, project),
        "setup": setup(room),
    })
}

// --- Plan limits

/// How much of a plan's limit an agent has used.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanLimit {
    pub agent: ProviderId,
    pub name: String,
    pub percent: u32,
    /// When it starts again, by this PC's clock, or as the agent's program wrote it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resets: Option<Num>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reset_text: Option<String>,
}

/// "Current session (5 hours)", "5-hour window" and "5-hour" are all "5 hours". A limit of some models only names them.
fn limit_name(label: &str, scope: Option<&str>) -> String {
    let name = match label {
        "Current session (5 hours)" => "5 hours".to_owned(),
        "Weekly" => "Week".into(),
        label => match label.strip_suffix(" window").unwrap_or(label).split_once('-').filter(|(n, _)| n.parse::<u32>().is_ok()) {
            Some((n, unit)) => format!("{n} {unit}{}", if n == "1" { "" } else { "s" }),
            None => label.into(),
        },
    };
    match scope.filter(|scope| !scope.eq_ignore_ascii_case("all models")) {
        Some(scope) => format!("{name}, {scope}"),
        None => name,
    }
}

/// The name of a limit that came with an agent's answer, such as "five_hour".
fn window_name(name: &str) -> String {
    match name {
        "five_hour" => "5 hours".into(),
        "seven_day" => "Week".into(),
        name => name.strip_prefix("seven_day_").map_or_else(|| name.replace('_', " "), |model| format!("Week, {}", model.replace('_', " "))),
    }
}

/// What an agent's program says about its plan now. The record of its answers knows the exact time a limit starts again,
/// and is all there is when the program says nothing.
fn plan_limits(agent: &ProviderId, said: &[Limit], recorded: &[PlanWindow], now: f64) -> Vec<PlanLimit> {
    let ahead = |window: &PlanWindow| window.resets_at.map(|at| at as f64 * 1000.0).filter(|at| *at > now);
    let from_record = |window: &PlanWindow| Some(PlanLimit { agent: agent.clone(), name: window_name(&window.name), percent: window.percent, resets: Some(Num(ahead(window)?)), reset_text: None });
    let recorded: Vec<PlanLimit> = recorded.iter().filter_map(from_record).collect();
    let now_said: Vec<PlanLimit> = said.iter().filter_map(|limit| {
        let name = limit_name(&limit.label, limit.scope.as_deref());
        let resets = limit.resets_at.map(Num).or_else(|| recorded.iter().find(|known| known.name.eq_ignore_ascii_case(&name))?.resets);
        Some(PlanLimit { agent: agent.clone(), percent: limit.share()?.round().max(0.0) as u32, reset_text: limit.reset_text.clone().filter(|_| resets.is_none()), resets, name })
    }).collect();
    if now_said.is_empty() { recorded } else { now_said }
}

/// Asks each connected agent's own program, the way the Agents page in Settings does. No agent gets a message.
pub(crate) fn limits(engine: &Engine) -> Vec<PlanLimit> {
    let settings = engine.settings();
    let agents: Vec<&ProviderConfig> = ordered_team(&settings).into_iter().filter(|cfg| cfg.mode == ConnectionMode::Cli).collect();
    // Each program takes seconds to start, so they answer at the same time.
    std::thread::scope(|scope| {
        let asked: Vec<_> = agents.iter().map(|cfg| scope.spawn(|| {
            let said = engine.brain().account(cfg, true).usage.map(|usage| usage.limits).unwrap_or_default();
            let recorded = engine.meter.ledger.plan_windows(&cfg.id).map(|(_, windows)| windows).unwrap_or_default();
            plan_limits(&cfg.id, &said, &recorded, now_ms())
        })).collect();
        asked.into_iter().flat_map(|one| one.join().unwrap_or_default()).collect()
    })
}

#[cfg(test)]
#[path = "phone_view_tests.rs"]
mod tests;
