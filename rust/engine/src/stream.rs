//! Workstreams: an orchestrator plans the goal, gives tasks to agents, checks what comes back, and goes on until the
//! goal is met. Mirrors `electron/orchestrator/workstream.ts`.

use crate::attachments::images_for;
use crate::carry::{ASIDE, Thread};
use crate::costs::round6;
use crate::engine::{Engine, command_label};
use crate::events::Event;
use crate::github::act::keeps_private;
use crate::guard::{ASK_THE_USER, SAYS_LEFT, STOPPED_TRYING, about_task, builds_come_first, changed_for, duty_words, handed_on, next_coder, rule_words, suited, unreviewed};
use crate::history::{HALVES, Talk, clean_history, context_limit, shortened_note, talk_shortened, too_long};
use crate::inspect::inspect;
use crate::lead::{AgentTask, Asked, Effort, Job, Place};
use crate::reviews::shared;
use crate::router::{Prompt, Route, Seen, enabled};
use crate::run::{Again, Evidence, Live, Patience, Run, Step, WorkLog, locked};
use crate::side::{Exchange, exchanges, said_aside};
use crate::terminal::{GitInfo, Ran, add_copy, branches_under, commit_all, delete_branch, git_info, head, keep_copy, merge, push, remove_copy, run_command, start_branch, switch_to};
use crate::tools::{READING, tool};
use crate::trouble::{Outcome, Trouble, fail, pattern};
use agent_room_agents::{Fields, Tool, Turn, is_file_tool};
use agent_room_core::catalog::{PROVIDERS, short_label};
use agent_room_core::changes::change_label;
use agent_room_core::context::{Fullness, active_messages, context_health, js_end, js_len, js_start, memory_for_prompt};
use agent_room_core::ledger::Purpose;
use agent_room_core::model::*;
use agent_room_core::rooms::now_ms;
use agent_room_core::rules::{MOST_LOOKS, MOST_TOOLING, all_out, builds_first, goes_in_circles, is_about_the_project, missing_proof, older_tasks, only_helped, progress, refuse, split_after, task_kind, tooling, waits_for};
use agent_room_core::work::{Phase, WAITS_FOR_MERGE};
use agent_room_core::workstream::{model_name, separate_copies, stream_agents, stream_parallel, task_name, template_info, with_choice};
use serde_json::json;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::thread::Scope;
use std::time::Duration;
use uuid::Uuid;

/// A run goes on until the goal is met. It only stops on its own after this many steps in a row without an agent
/// finishing its turn, which means that the orchestrator is going in circles. It is told halfway.
pub const STEPS_WITHOUT_WORK: usize = 80;
/// From this many turns on one task in a run, the orchestrator is told to try another way.
/// How the app starts its remark under an answer that says more than the board shows.
pub(crate) const NOT_CONFIRMED: &str = "**Not confirmed by the app.**";

const MANY_TURNS: usize = 4;
/// How often an orchestrator that stops without a reason is sent back to work before an agent gets a task again.
const PUSHES: usize = 3;
const MAX_TASKS: usize = 60;

/// Why the orchestrator ends a run. It says so in a line of its own that the user doesn't see.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    GoalMet,
    NeedsUser,
    UserAsked,
}

const GOAL_MET: &str = "<<<RUN_ENDS: goal met>>>";
const NEEDS_USER: &str = "<<<RUN_ENDS: needs user>>>";
const USER_ASKED: &str = "<<<RUN_ENDS: user asked>>>";

pub fn split_ending(text: &str) -> (String, Option<Ending>) {
    pattern!(LINE, r"(?i)[ \t]*`*<<<RUN_ENDS:[^>\n]*>>>`*");
    pattern!(REASON, r"(?i)<<<RUN_ENDS:\s*(goal met|needs user|user asked)\b[^>\n]*>>>");
    let why = REASON.captures_iter(text).last().map(|found| match found[1].to_lowercase().as_str() {
        "goal met" => Ending::GoalMet,
        "needs user" => Ending::NeedsUser,
        _ => Ending::UserAsked,
    });
    (LINE.replace_all(text, "").trim().to_owned(), why)
}

fn must_end() -> String {
    format!(" If the run has to end now, reply with only the line that says why. Your last reply stays as you wrote it. {NEEDS_USER} when only the user can decide what comes next or give access. {USER_ASKED} when the user asked you to stop, or only asked a question.")
}

/// How often the orchestrator was sent back to work, whether it was asked to check the goal, and whether the user wrote to it.
#[derive(Default)]
struct SentBack {
    pushes: usize,
    goal: bool,
    wrote: bool,
}

/// How one run of a workstream works, worked out when it starts.
#[derive(Clone)]
pub(crate) struct Plan {
    pub folder: Option<String>,
    pub agents: Vec<AgentChoice>,
    pub parallel: usize,
    /// The branch each task's own copy is merged into. Without copies, agents work in the folder itself.
    pub target: Option<String>,
    pub check: String,
    pub push: bool,
    pub rules: Option<StreamRules>,
    /// How agents work on every task, or none when the orchestrator chooses.
    pub mode: Option<TaskMode>,
    pub started: f64,
    /// Whether the check passed before any work.
    pub baseline: Option<bool>,
    /// Someone else approves the task at hand.
    pub review: bool,
    /// The project can be changed, and the goal is more than finding out.
    pub changes: bool,
}

/// What an orchestrator knows. In the side chat it answers from this, so it is the same one there.
pub(crate) struct Mind {
    pub system: String,
    /// The steps of its run so far.
    pub talk: Talk,
    /// The room as it was when the run began, and the files that came with the message.
    pub start: Arc<Room>,
    pub attached: String,
    /// The answers in the side chat that it remembers.
    pub aside: HashSet<String>,
}

impl Mind {
    /// What it would know if a run started now. Nothing is prepared for one.
    pub fn at_rest(room: &Arc<Room>, stream: &Workstream, settings: &AppSettings) -> Self {
        let agents = team_of(settings, stream).unwrap_or_else(|_| stream_agents(stream).into_iter().cloned().collect());
        let mut git = writable(room).map(git_info).unwrap_or_default();
        // The branch it would work on, which may not be there yet.
        if let Some(name) = stream.branch.as_ref().filter(|b| b.mode != BranchMode::Current).and_then(|b| b.name.clone()) {
            git.branch = Some(name);
        }
        Mind { system: instructions(room, stream, &plan_of(room, stream, agents, &git)), talk: Talk::default(), start: room.clone(), attached: String::new(), aside: remembered(stream) }
    }

    /// Everything it said, read and heard. `budget` is for the messages from before its run.
    pub fn conversation(&self, budget: f64) -> Outcome<Talk> {
        const FILES: usize = 12_000;
        let start = &self.start;
        let mut talk = self.talk.after(orchestrator_history(start, &active_messages(start).0, &exchanges(&stream_of(start)?.side), budget, js_start(&self.attached, FILES)));
        talk.settle("Not finished yet, so there is no result so far.");
        Ok(talk)
    }
}

/// The answers of a side chat, as they are remembered.
fn remembered(stream: &Workstream) -> HashSet<String> {
    exchanges(&stream.side).into_iter().map(|(_, answer)| answer.id.clone()).collect()
}

/// The folder of a room whose project may be changed.
fn writable(room: &Room) -> Option<&str> {
    room.workspace_path.as_deref().filter(|_| !room.read_only_workspace)
}

/// How a run would work with these agents and this state of the project.
fn plan_of(room: &Room, stream: &Workstream, agents: Vec<AgentChoice>, git: &GitInfo) -> Plan {
    let root = writable(room);
    let target = git.branch.clone().filter(|_| git.repo && git.commits);
    let copies = separate_copies(stream, target.is_some());
    Plan {
        folder: room.workspace_path.clone(),
        agents,
        parallel: if copies { stream_parallel(stream, true) as usize } else { 1 },
        target: target.filter(|_| copies),
        check: check_of(room, stream),
        push: copies && root.is_some() && stream.branch.as_ref().is_some_and(|b| b.mode == BranchMode::GitHub),
        // Nothing runs in a project that is read only, not even the user's benchmark.
        rules: stream.rules.clone().map(|r| StreamRules { benchmark: r.benchmark.filter(|_| root.is_some()), ..r }),
        mode: stream.task_mode.clone(),
        started: now_ms(),
        baseline: None,
        review: false,
        changes: root.is_some() && stream.template != WorkstreamTemplate::Research,
    }
}

pub(crate) fn available(settings: &AppSettings, choice: &AgentChoice, part: &str) -> Outcome<AppSettings> {
    if !enabled(settings, &choice.provider_id) {
        return fail(format!("The {part} uses {}, which is not connected. Connect it in Settings, or choose another model beside the message box.", short_label(&choice.provider_id)));
    }
    Ok(with_choice(settings, choice))
}

pub fn parse_tasks(text: &str) -> Vec<(String, String)> {
    pattern!(BULLET, r"(?i)^\s*([-*•]\s+|[0-9]+[.)]\s+|TASK-[0-9]+\s*[:.)-]\s*)?");
    text.lines().filter_map(|line| {
        let line = BULLET.replace(line, "");
        let (title, details) = line.trim().split_once('|').unwrap_or((line.trim(), ""));
        let title = title.trim();
        let title = title.strip_prefix("**").and_then(|t| t.strip_suffix("**")).unwrap_or(title);
        let title = js_start(title, 160);
        (!title.is_empty()).then(|| (title.to_owned(), js_start(details.trim(), 2000).to_owned()))
    }).collect()
}

/// A task an agent was working on when the run was stopped. Workstreams from before `stopped_at` existed show it as a
/// task that started and never reported.
pub fn stopped_partway(task: &WorkstreamTask) -> bool {
    let never_reported = task.started_at.is_some() && task.result.as_deref().is_none_or(str::is_empty) && task.finished_at.is_none();
    task.status == TaskStatus::Todo && (task.stopped_at.is_some() || never_reported)
}

/// A Council's answers aren't an attempt that can be continued.
pub(crate) fn on_task(message: &RoomMessage, task_id: &str) -> bool {
    about_task(message, task_id) && !message.is_group()
}

fn flat(text: &str, most: usize) -> String {
    js_start(&text.split_whitespace().collect::<Vec<_>>().join(" "), most).to_owned()
}

pub(crate) fn end_of(text: &str, most: usize) -> String {
    if js_len(text) > most { format!("…{}", js_end(text, most)) } else { text.into() }
}

fn names(tasks: &[&WorkstreamTask]) -> String {
    tasks.iter().map(|t| task_name(t)).collect::<Vec<_>>().join(", ")
}

pub fn list_tasks(tasks: &[WorkstreamTask]) -> String {
    if tasks.is_empty() {
        return "(no tasks yet)".into();
    }
    tasks.iter().map(|task| {
        let agent = task.agent.as_ref().map(short_label);
        let mut line = format!("{} [{}]", task_name(task), task.status);
        if let Some(agent) = agent.filter(|_| task.status == TaskStatus::Doing) {
            line += &format!(" ({agent})");
        }
        line += &format!(" {}", task.title);
        if !task.details.is_empty() {
            line += &format!(" | {}", js_start(&task.details, 300));
        }
        if let Some(after) = task.after.as_ref().filter(|a| !a.is_empty()) {
            line += &format!(" (after {})", after.iter().map(|n| format!("TASK-{}", **n)).collect::<Vec<_>>().join(", "));
        }
        if let Some(proof) = task.proof.as_ref().filter(|p| !p.is_empty()) {
            line += &format!("\n   Evidence: {}", proof.iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join("; "));
        }
        if let Some(result) = task.result.as_deref().filter(|r| !r.is_empty()) {
            line += &format!("\n   Result: {}", flat(result, 300));
        }
        if let Some(refused) = task.refused.as_ref().filter(|r| !r.is_empty() && task.status != TaskStatus::Done) {
            line += &format!("\n   Refused so far: {}", refused.iter().map(|r| short_label(&r.agent)).collect::<Vec<_>>().join(", "));
        }
        if stopped_partway(task) {
            line += &format!("\n   Stopped partway: the run was stopped while {} worked on it.", agent.unwrap_or("an agent"));
        }
        line
    }).collect::<Vec<_>>().join("\n")
}

/// What an orchestrator turn without a written reply did, so its history is not a row of empty turns.
fn tools_used(steps: &[WorkStep]) -> String {
    let named = steps.iter().filter(|s| matches!(s.kind, WorkKind::Handoff | WorkKind::Plan)).map(|s| {
        let detail = s.detail.as_deref().filter(|d| !d.is_empty()).map(|d| format!(" ({d})")).unwrap_or_default();
        format!("{}{}{detail}", if s.kind == WorkKind::Handoff { "run_task " } else { "" }, s.target)
    });
    let counted = [(WorkKind::Read, "read_file"), (WorkKind::Search, "search_in_files"), (WorkKind::List, "list_files"), (WorkKind::Command, "run_command")]
        .into_iter().map(|(kind, name)| (name, steps.iter().filter(|s| s.kind == kind).count())).filter(|(_, n)| *n > 0).map(|(name, n)| format!("{name} ×{n}"));
    named.chain(counted).collect::<Vec<_>>().join("; ")
}

/// The room's messages as the orchestrator reads them: which tools it used, and which task each report is for, so after
/// a stop it can see where the work was.
/// `messages` are the ones of the room to tell.
fn orchestrator_history(room: &Room, messages: &[&RoomMessage], aside: &[Exchange], budget: f64, attached: &str) -> Vec<Turn> {
    let tasks: HashMap<&str, &WorkstreamTask> = room.tasks().iter().map(|t| (t.id.as_str(), t)).collect();
    let mut latest: HashMap<&str, &str> = HashMap::new();
    for message in &room.messages {
        if let Some(id) = message.workstream.as_ref().filter(|w| w.by == StreamPart::Agent).and_then(|w| w.task_id.as_deref()) {
            latest.insert(id, &message.id);
        }
    }
    let mut shown: Vec<Cow<RoomMessage>> = messages.iter().map(|&message| {
        let Some(by) = &message.workstream else { return Cow::Borrowed(message) };
        if by.by == StreamPart::Orchestrator {
            if !message.content.trim().is_empty() || message.steps().is_empty() {
                return Cow::Borrowed(message);
            }
            return Cow::Owned(RoomMessage { content: format!("(No written reply. Room tools used: {}.)", tools_used(message.steps())), ..message.clone() });
        }
        let task = by.task_id.as_deref().and_then(|id| tasks.get(id));
        let stopped = message.steps().iter().any(|s| s.state == StepState::Stopped)
            || task.is_some_and(|t| stopped_partway(t) && latest.get(t.id.as_str()) == Some(&message.id.as_str()));
        let how = if stopped {
            " (stopped before the task finished)"
        } else if message.rereading == Some(true) {
            " (stopped early: it kept rereading what it had already read)"
        } else if message.step_limit.is_some_and(|n| *n > 0.0) {
            " (it used all its steps before finishing)"
        } else {
            ""
        };
        let name = by.label.clone().or_else(|| task.map(|t| task_name(t))).unwrap_or_else(|| "a task".into());
        let words = message.content.trim();
        Cow::Owned(RoomMessage { content: format!("Report on {name}{how}:\n{}", if words.is_empty() { "(no report yet)" } else { words }), ..message.clone() })
    }).collect();
    // What was said in the side chat comes where it was said. The message a run starts with stays the last one.
    let last = |shown: &[Cow<RoomMessage>]| shown.len() - usize::from(shown.last().is_some_and(|m| m.role == MessageRole::User));
    for (asked, answer) in aside {
        let end = last(&shown);
        let place = shown[..end].iter().position(|m| *m.timestamp > *answer.timestamp).unwrap_or(end);
        let words = |role: MessageRole, said: &SideMessage| Cow::Owned(RoomMessage {
            provider_id: room.workstream.as_ref().filter(|_| role == MessageRole::Assistant).map(|s| s.orchestrator.provider_id.clone()),
            content: format!("[In the side chat]: {}", said.content), timestamp: answer.timestamp, role, ..Default::default()
        });
        shown.splice(place..place, [words(MessageRole::User, asked), words(MessageRole::Assistant, answer)]);
    }
    clean_history(&shown.iter().map(AsRef::as_ref).collect::<Vec<_>>(), budget, attached)
}

fn plan_tools(plan: &Plan, connected: &[ProviderId], can_read: bool, can_run: bool) -> Vec<Tool> {
    let make = |name: &str, description: &str, properties: serde_json::Value, required: &[&str]| Tool {
        name: name.into(), description: description.into(), parameters: json!({ "type": "object", "properties": properties, "required": required }),
    };
    let mut run_task = json!({
        "task": { "type": "number", "description": "The task number, for example 2 for TASK-2" },
        "instructions": { "type": "string", "description": "Exactly what to do. When repeating a task, say what was wrong and what to correct." },
    });
    if plan.agents.len() > 1 {
        let ids: Vec<_> = plan.agents.iter().map(|a| &a.provider_id).collect();
        run_task["agent"] = json!({ "type": "string", "enum": ids, "description": "Which agent does it. Leave it out to let the first free agent take it." });
    }
    let guarded = plan.rules.is_some();
    if guarded && plan.mode.is_none() && plan.agents.len() > 1 {
        run_task["mode"] = json!({ "type": "string", "enum": ["lead", "council", "pipeline"], "description": "lead: one agent does it. council: every agent answers and a judge compares, for questions where nothing is changed. pipeline: one plans, another builds, a third reviews" });
    }
    if builds_come_first(plan) {
        run_task["kind"] = json!({ "type": "string", "enum": ["build", "look"], "description": "build: it changes the project towards the goal, such as a fix or a new part. look: it only finds out, tests or measures, or builds something that only helps with that, such as a diagnostic" });
    }
    let beside = guarded && plan.parallel > 1;
    if beside {
        run_task["alone"] = json!({ "type": "boolean", "description": "true when nothing else may run on this computer meanwhile, such as for a benchmark, a timed test or running a game. It then waits for the others, and the others wait for it" });
    }
    let line = if guarded { "One task per line, written as: short title | what to do and how to tell it is done | after: numbers of the tasks it needs, if any" } else { "One task per line, written as: short title | what to do and how to tell it is done" };
    let mut tools = vec![
        make("add_tasks", "Add tasks to the list the user sees. Give them in the order they should be done.",
            json!({ "tasks": { "type": "string", "description": line } }), &["tasks"]),
        make("run_task", &format!("Give one task to an agent{} The agent sees only the goal, the task and your instructions, so include the files, details and limits it needs.",
            if beside { ". Its report comes as soon as it is done, also while others still work." } else { " and wait for its report." }), run_task, if builds_come_first(plan) { &["task", "instructions", "kind"] } else { &["task", "instructions"] }),
        make("update_task", "Change the state of a task, for example when a check failed or it is no longer needed.", json!({
            "task": { "type": "number", "description": "The task number" },
            "status": { "type": "string", "description": "The new state", "enum": ["todo", "done", "blocked", "removed"] },
            "note": { "type": "string", "description": "Short reason, shown to the user" },
        }), &["task", "status"]),
        // Changes the team, but only for an agent the user named. The engine checks that, not the orchestrator.
        make("use_agent", "Only when the user asks for it by name: let another agent take tasks, or hand your job as orchestrator to another agent from the next step.", json!({
            "agent": { "type": "string", "enum": connected, "description": "The agent the user asked for" },
            "for": { "type": "string", "enum": ["tasks", "orchestrator"], "description": "tasks: it becomes the main agent and takes tasks, beside the others. orchestrator: it plans and checks instead of you" },
        }), &["agent", "for"]),
    ];
    if guarded && can_run {
        tools.push(make("verify_task", "Run a command that shows whether a task works, such as a test. When it passes, it is kept as evidence for the task.", json!({
            "task": { "type": "number", "description": "The task number" },
            "command": { "type": "string", "description": "A command that fails when the work is wrong" },
        }), &["task", "command"]));
        if plan.rules.as_ref().is_some_and(|r| r.benchmark.is_some()) {
            tools.push(make("run_benchmark", "Measure the project with the user’s benchmark and compare it with earlier results.", json!({}), &[]));
        }
    }
    if can_read {
        tools.extend(READING.iter().cloned());
    }
    if can_run {
        tools.push(tool("run_command"));
    }
    tools
}

/// Names the user might use for each agent.
fn named_in(agent: &ProviderId, text: &str) -> bool {
    pattern!(CLAUDE, r"(?i)\b(claude|opus|sonnet|haiku|fable)\b");
    pattern!(CHATGPT, r"(?i)\b(chatgpt|chat gpt|gpt|codex|openai)\b");
    pattern!(GEMINI, r"(?i)\b(gemini|agy|antigravity)\b");
    pattern!(OLLAMA, r"(?i)\bollama\b");
    pattern!(OPENROUTER, r"(?i)\bopen ?router\b");
    match agent {
        ProviderId::Claude => CLAUDE.is_match(text),
        ProviderId::ChatGpt => CHATGPT.is_match(text),
        ProviderId::Gemini => GEMINI.is_match(text),
        ProviderId::Ollama => OLLAMA.is_match(text),
        ProviderId::OpenRouter => OPENROUTER.is_match(text),
        ProviderId::Other(_) => false,
    }
}

fn instructions(room: &Room, stream: &Workstream, plan: &Plan) -> String {
    let stopped: Vec<&WorkstreamTask> = stream.tasks.iter().filter(|t| stopped_partway(t)).collect();
    let writable = room.workspace_path.is_some() && !room.read_only_workspace;
    let commands = match stream.autonomy {
        Autonomy::Low | Autonomy::Other(_) => "The user approves every command.",
        Autonomy::Medium => "Tests and builds run straight away. The user approves other commands.",
        Autonomy::Full => "Every command runs straight away, so take care with commands that delete or publish.",
        Autonomy::High => "Most commands run straight away. The user approves ones that delete, publish or reach outside the project.",
    };
    let names_of: Vec<String> = plan.agents.iter().map(|a| format!("{} ({})", short_label(&a.provider_id), model_name(a))).collect();
    let team = if names_of.len() > 1 {
        format!("The agents are {}. Choose the one that suits each task with run_task’s agent field. Without it, the first free agent takes the task.", names_of.join(", "))
    } else {
        format!("The agent is {}.", names_of.join(""))
    };
    let together = if plan.parallel > 1 && plan.rules.is_none() {
        format!("Up to {} agents can work at the same time, each in its own copy of the project. To start tasks together, call run_task for each of them in the same reply. Only run tasks together when they change different files. Otherwise their work clashes, and one of them has to be done again.", plan.parallel)
    } else if plan.parallel > 1 {
        format!("Up to {} agents can work at the same time, each in its own copy of the project. Keep them all busy. To start tasks together, call run_task for each of them in the same reply. When a report comes in, check it and give out the next task at once: the others go on meanwhile, and their reports arrive by themselves. Finding out and testing can always run beside building. Only run tasks together that change different files. Otherwise their work clashes, and one of them has to be done again. Set run_task’s alone for a task that needs the computer to itself.", plan.parallel)
    } else {
        "Agents work one at a time.".into()
    };
    let landing = if room.read_only_workspace {
        format!("The project is read only: agents can read and search it, but nobody can change files or run commands. Plan only tasks that can be done that way, such as finding out, comparing and checking by reading. Where something should change, have the agent write the exact change in its report. If the goal itself needs changes, prepare them like that, then end the run with {NEEDS_USER} and say that the user has to allow changes first.")
    } else if let Some(target) = &plan.target {
        let check = if plan.check.is_empty() { String::new() } else { format!(", then the check `{}` runs there", plan.check) };
        format!("Each task works in its own copy on a Git branch. When it finishes, the latest work is brought into the copy{check}. Only work that passes goes into {target}{}. The task report says whether it went in. If it did not, run the task again and say what to correct.", if plan.push { " and GitHub" } else { "" })
    } else if !plan.check.is_empty() {
        format!("After each task, the check `{}` runs in the folder. The task report shows the result. Work that fails is already in the folder, so have it fixed.", plan.check)
    } else {
        "File changes are written straight away and the user can revert each one.".into()
    };
    let place = if stream.in_room == Some(true) { "room" } else { "workstream" };
    let mut parts: Vec<String> = vec![
        format!("You are the ORCHESTRATOR of a {place} in AI Agent Room. You plan the work, give tasks to agents and check the results. {team} You cannot edit files yourself."),
        "Work through the room tools: add_tasks, run_task, update_task and the file tools. They work in every reply, also after the user stopped a run or restarted the app. Agents get work only through run_task.".into(),
        "=== GOAL ===".into(),
        stream.goal.clone(),
    ];
    if stream.since.is_some() {
        parts.push("This workstream started from a room. The conversation before the goal comes from that room: use it as background, and plan only for the goal.".into());
    }
    parts.extend(rule_words(plan));
    parts.extend(["=== HOW TO APPROACH IT ===".into(), template_info(&stream.template).approach.into(), "=== TASKS SO FAR ===".into(), list_tasks(&stream.tasks)]);
    if !stopped.is_empty() {
        let (were, them) = if stopped.len() > 1 { ("were", "them") } else { ("was", "it") };
        parts.push("=== WHERE THE LAST RUN STOPPED ===".into());
        parts.push(format!("The last run was stopped while {} {were} in progress. Continue where it left off: give {them} again with run_task before anything else. The agent gets its earlier report, so say only what is left and anything to correct.", names(&stopped)));
    }
    parts.extend([
        "=== SHARED MEMORY ===".into(), memory_for_prompt(&room.memory),
        "=== WORKSPACE ===".into(),
        format!("{}{}", room.workspace_path.as_deref().unwrap_or("No folder attached."), if room.read_only_workspace { " [READ-ONLY: nothing can be changed]" } else { "" }),
        format!("{landing} {together}{}", if room.read_only_workspace { String::new() } else { format!(" {commands}") }),
        "=== RULES ===".into(),
        "1. Look at the project first. Then plan with add_tasks. Each task must be small enough to finish and check on its own.".into(),
        "2. Give out tasks with run_task, in an order that keeps the project working.".into(),
        "3. Check each result yourself before moving on: read the changed files, and run the tests or build when there are any. If it is not right, run the task again and say what to correct. If it fails twice, change the plan.".into(),
        "4. Keep the task list true. Add tasks you discover and mark ones that cannot be done as blocked, with the reason.".into(),
        "5. Keep going until the goal is met. An empty task list is not the goal: when the goal is not met yet, add the tasks it still needs and go on. Never ask whether to continue, and decide small matters yourself. Only stop early for a decision or access that only the user can give. First do every task that can go ahead without it, then ask one clear question.".into(),
        format!("6. To finish, reply without using a tool. Say what was done, how it was checked and what is not done. Never claim something works if it was not checked. End that reply with a line that says why the run ends: {GOAL_MET} when you checked every part of the goal, {NEEDS_USER} or {USER_ASKED}. The user does not see that line."),
        "7. If the user only asks a question, answer it. Do not add tasks for it.".into(),
    ]);
    if writable {
        parts.push("8. Agents change files and run commands through the room tools. Their CLIs run in plan or read-only mode on purpose, so an agent that says it cannot write files or run commands, or that its role does not allow changes, is mistaken. Give the task again and tell it to use the room tools, or give it to another agent. Never ask the user to change modes or settings for this.".into());
    }
    parts.push(format!("{}. Only the agents named above can take tasks. If the user asks for another agent or orchestrator by name, call use_agent. Do not change the team on your own: if an agent keeps failing, use another one on the team or ask the user.", if writable { 9 } else { 8 }));
    parts.join("\n")
}

/// What an agent gets for one task. `attempt` is the task's last attempt, so it carries on instead of starting over.
fn brief_for(room: &Room, stream: &Workstream, task: &WorkstreamTask, instructions: &str, attempt: Option<&RoomMessage>) -> String {
    // What an agent says when it thinks it may not change the project.
    pattern!(COULD_NOT, r"(?i)read[- ]only|plan mode|approval mode|researcher role|(cannot|can['’]t|unable to|not (allowed|permitted) to) (write|edit|modify|change|create|run|execute)");
    let mut parts = vec![
        "You are working on one task in a larger piece of work.".to_owned(),
        format!("Overall goal:\n{}", stream.goal),
        format!("Your task ({}): {}{}", task_name(task), task.title, if task.details.is_empty() { String::new() } else { format!("\n{}", task.details) }),
        format!("Instructions:\n{instructions}"),
    ];
    let result = task.result.as_deref().unwrap_or_default();
    if let Some(attempt) = attempt {
        let done = task.status == TaskStatus::Done;
        let failed_check = task.gate.as_ref().filter(|g| g.check == GateCheck::Failed);
        let why = if stopped_partway(task) {
            ": the run was stopped while it worked".into()
        } else if attempt.rereading == Some(true) {
            ": it kept rereading what it had already read, so it was stopped. Read only what you still need, then make the change".into()
        } else if attempt.step_limit.is_some_and(|n| *n > 0.0) {
            ": it used all its steps".into()
        } else if task.status == TaskStatus::Blocked && !result.is_empty() {
            format!(": {}", flat(result, 300))
        } else if let Some(gate) = failed_check {
            format!(": its check failed{}", if gate.outcome == GateOutcome::Out { ", so its changes were not kept" } else { "" })
        } else {
            String::new()
        };
        let cut: Vec<String> = attempt.steps().iter().filter(|s| matches!(s.state, StepState::Stopped | StepState::Running))
            .map(|s| format!("- {} {}", if s.kind == WorkKind::Command { "running" } else { s.kind.as_str() }, js_start(s.command.as_ref().unwrap_or(&s.target), 300))).collect();
        let words = attempt.content.trim();
        // A long report keeps its start and its latest part, where the work stopped.
        let words = if js_len(words) > 8000 { format!("{}\n…\n{}", js_start(words, 2000), js_end(words, 6000)) } else { words.into() };
        parts.push(format!(
            "{}. Continue from where it left off: check what it already made, and do not redo steps it finished.{}{}{}",
            if done { "An earlier attempt at this task ended with the report below".into() } else { format!("An earlier attempt at this task did not finish{why}") },
            if cut.is_empty() { String::new() } else { format!("\nIt was in the middle of:\n{}", cut.join("\n")) },
            if done { "\nIts report:\n" } else { "\nIts report so far:\n" },
            if words.is_empty() { "(no report yet)" } else { &words },
        ));
        // Given that report, the next agent would say the same.
        if room.workspace_path.is_some() && !room.read_only_workspace && COULD_NOT.is_match(&format!("{}\n{result}", attempt.content)) {
            parts.push("That attempt said it could not change files or run commands. It was wrong: the project is writable through the room tools, and run_command runs commands. Do the task.".into());
        }
    }
    if let Some(refused) = task.refused.as_ref().filter(|r| !r.is_empty()) {
        let list: Vec<String> = refused[refused.len().saturating_sub(4)..].iter().map(|r| format!("- Work by {}: {}", short_label(&r.agent), flat(&r.why, 1500))).collect();
        parts.push(format!("Why work on this task was refused so far. Don’t make the same mistakes again:\n{}", list.join("\n")));
    }
    let earlier: Vec<_> = stream.tasks.iter().filter(|t| t.id != task.id && t.status == TaskStatus::Done && t.result.as_deref().is_some_and(|r| !r.is_empty())).collect();
    if !earlier.is_empty() {
        let list: Vec<String> = earlier[earlier.len().saturating_sub(6)..].iter().map(|t| format!("- {}: {}", t.title, flat(t.result.as_deref().unwrap_or_default(), 300))).collect();
        parts.push(format!("Finished before this:\n{}", list.join("\n")));
    }
    let files = &room.memory.files_changed;
    if !files.is_empty() {
        parts.push(format!("Files changed so far: {}", files[files.len().saturating_sub(30)..].join(", ")));
    }
    parts.join("\n\n")
}

/// Keeps the room's saved chat short during a run that can go on for hours. Older messages are summarized beside the
/// work, and a finished summary is saved between steps, never under an agent's hands.
struct Tidier {
    run: Run,
    ready: Arc<Mutex<Option<crate::engine::Summary>>>,
    writing: Arc<AtomicBool>,
    /// After a failure it waits for a few more messages before it asks again.
    wait_for: Arc<AtomicUsize>,
}

impl Tidier {
    fn save_ready(&self) {
        let ready = locked(&self.ready).take();
        if let Some(summary) = ready {
            // The work matters more. The next message summarizes the room before it starts.
            let _ = self.run.save_summary(summary);
        }
    }

    fn look(&self) {
        self.save_ready();
        let settings = self.run.engine.settings();
        if self.writing.load(Ordering::Acquire) || !settings.auto_compact_context {
            return;
        }
        let Ok(room) = self.run.room() else { return };
        let health = context_health(&room, *settings.context_budget_tokens);
        // It takes out at least as many messages as it keeps, so long reports don't mean a summary at every step.
        if health.status != Fullness::Crowded || health.active < self.wait_for.load(Ordering::Acquire).max(8) {
            return;
        }
        self.writing.store(true, Ordering::Release);
        let (run, ready, writing, wait_for) = (self.run.clone(), self.ready.clone(), self.writing.clone(), self.wait_for.clone());
        let started = std::thread::Builder::new().name("summary".into()).spawn(move || {
            match run.summarize(&settings, true, true, true) {
                Ok(summary) => {
                    if !run.cancel.is_set() {
                        *locked(&ready) = summary;
                    }
                    wait_for.store(0, Ordering::Release);
                }
                Err(_) => wait_for.store(health.active + 4, Ordering::Release),
            }
            writing.store(false, Ordering::Release);
        });
        if started.is_err() {
            self.writing.store(false, Ordering::Release);
        }
    }
}

/// The message the orchestrator is writing.
#[derive(Clone)]
struct Open {
    message: Live,
    log: WorkLog,
    since: f64,
}

/// One run of a workstream, from the orchestrator's side.
struct Conductor<'a> {
    run: &'a Run,
    settings: &'a AppSettings,
    /// The settings with the orchestrator's model.
    lead: AppSettings,
    orchestrator: AgentChoice,
    plan: Plan,
    system: String,
    tools: Vec<Tool>,
    talk: Talk,
    /// The conversation goes on in the next run. This is the room as it was when this one began.
    thread: Thread,
    start: Arc<Room>,
    attached: &'a str,
    open: Option<Open>,
    /// The choices this run works with. Ones saved meanwhile apply from the next step.
    known: String,
    /// The user's words in this run. Only agents named there can join the team through use_agent.
    said: String,
    /// The answers in the side chat that it knows of.
    aside: HashSet<String>,
}

/// What of a workstream can change while it runs.
fn choices(stream: &Workstream) -> String {
    json!([stream.orchestrator, stream_agents(stream), stream.goal, stream.check, stream.parallel, stream.rules, stream.task_mode]).to_string()
}

pub(crate) fn stream_of(room: &Room) -> Outcome<&Workstream> {
    room.workstream.as_ref().map_or_else(|| fail("This workstream no longer exists."), Ok)
}

/// A task whose agent is done with it, and the report for the orchestrator.
struct Ended {
    task: String,
    report: Outcome<String>,
}

struct AtWork {
    task: String,
    agent: ProviderId,
    /// Nothing else may run on this computer meanwhile.
    alone: bool,
}

/// The agents that work beside the orchestrator.
struct Floor {
    tell: mpsc::Sender<Ended>,
    ended: mpsc::Receiver<Ended>,
    at_work: Vec<AtWork>,
}

impl Floor {
    /// How often to look whether something else needs the orchestrator while agents work.
    const LOOK: Duration = Duration::from_millis(200);

    fn new() -> Self {
        let (tell, ended) = mpsc::channel();
        Floor { tell, ended, at_work: vec![] }
    }

    fn busy(&self) -> HashMap<ProviderId, usize> {
        self.at_work.iter().fold(HashMap::new(), |mut busy, work| {
            *busy.entry(work.agent.clone()).or_default() += 1;
            busy
        })
    }

    fn alone(&self) -> bool {
        self.at_work.iter().any(|work| work.alone)
    }

    fn takes(&self, alone: bool, most: usize) -> bool {
        if alone || self.alone() { self.at_work.is_empty() } else { self.at_work.len() < most }
    }

    fn left(&mut self, ended: Ended) -> Ended {
        self.at_work.retain(|work| work.task != ended.task);
        ended
    }

    fn by_now(&mut self) -> Option<Ended> {
        self.ended.try_recv().ok().map(|ended| self.left(ended))
    }

    /// Waits until an agent is done. None when nobody works, or when something else came up.
    fn wait(&mut self, came_up: impl Fn() -> bool) -> Option<Ended> {
        while !self.at_work.is_empty() {
            match self.ended.recv_timeout(Self::LOOK) {
                Ok(ended) => return Some(self.left(ended)),
                Err(_) if came_up() => return None,
                Err(_) => {}
            }
        }
        None
    }
}

/// What the orchestrator has done in this run, and who works beside it.
struct Shift {
    floor: Floor,
    seen: HashSet<String>,
    asked: Asked,
    /// Turns each task had, and the orchestrator's steps in a row without an agent finishing one.
    turns: HashMap<String, usize>,
    idle: usize,
    /// Whether it has given out a task yet. Until it has, tasks stopped partway are still waiting.
    gave_task: bool,
    /// What the app did about an orchestrator that stopped too early. It starts again once an agent gets a task.
    sent: SentBack,
    /// How many tasks were finished when it was told to plan something that builds.
    pressed: Option<usize>,
    /// How many turns the tasks had had when it was told that it goes round in the same tools.
    turned: Option<usize>,
}

/// What came of the orchestrator's tool calls in one reply.
#[derive(Default)]
struct Called {
    answers: Vec<Option<String>>,
    /// The tasks given out, with the place of their call.
    started: HashMap<String, usize>,
    /// Reports on tasks from earlier replies.
    late: Vec<String>,
    ended: Vec<String>,
}

impl Called {
    fn hear(&mut self, ended: Ended) -> Outcome<()> {
        let report = ended.report?;
        match self.started.get(&ended.task) {
            Some(place) => self.answers[*place] = Some(report),
            None => self.late.push(report),
        }
        self.ended.push(ended.task);
        Ok(())
    }
}

impl<'a> Conductor<'a> {
    /// The orchestrator's message, made only once there is something to show on it.
    fn current(&mut self) -> Outcome<Open> {
        if let Some(open) = &self.open {
            return Ok(open.clone());
        }
        let config = &self.lead.providers[&self.orchestrator.provider_id];
        let message = RoomMessage {
            id: Uuid::new_v4().to_string(),
            role: MessageRole::Assistant,
            provider_id: Some(config.id.clone()),
            model: Some(config.model.clone()),
            mode: Some(config.mode.clone()),
            timestamp: now_ms().into(),
            workstream: Some(WrittenBy { by: StreamPart::Orchestrator, ..Default::default() }),
            tokens: Some(Tokens::default()),
            cost_usd: Some(0.0.into()),
            ..Default::default()
        };
        self.run.append(message.clone())?;
        let message: Live = Arc::new(message.into());
        let open = Open { log: self.run.track(&message, None, None), message, since: now_ms() };
        self.open = Some(open.clone());
        Ok(open)
    }

    fn publish(&self) -> Outcome<()> {
        let Some(open) = &self.open else { return Ok(()) };
        locked(&open.message).duration_ms = Some((now_ms() - open.since).into());
        self.run.update(&open.message).map(drop)
    }

    /// The messages of the room that the orchestrator knows: the ones from before, and the reports of the agents.
    fn told(&self, room: &Room) -> Vec<String> {
        let before: HashSet<&str> = self.start.messages.iter().map(|m| m.id.as_str()).collect();
        let reports = |m: &RoomMessage| m.workstream.as_ref().is_some_and(|w| w.by == StreamPart::Agent);
        active_messages(room).0.into_iter().filter(|m| before.contains(m.id.as_str()) || reports(m)).map(|m| m.id.clone()).collect()
    }

    fn prepare_words(&mut self, room: &Room) -> Outcome<()> {
        self.system = instructions(room, stream_of(room)?, &self.plan);
        let connected: Vec<ProviderId> = PROVIDERS.iter().filter(|id| enabled(self.settings, id)).cloned().collect();
        self.tools = plan_tools(&self.plan, &connected, room.workspace_path.is_some(), room.workspace_path.is_some() && !room.read_only_workspace);
        Ok(())
    }

    /// Takes over what the user changed in the workstream's settings. A task already at work finishes with its agent.
    fn refresh(&mut self, told: bool) -> Outcome<()> {
        let room = self.run.room()?;
        let stream = stream_of(&room)?;
        let now = choices(stream);
        if now == self.known {
            return Ok(());
        }
        self.known = now;
        let before = self.orchestrator.provider_id.clone();
        if stream.orchestrator != self.orchestrator {
            self.lead = available(self.settings, &stream.orchestrator, "orchestrator")?;
            self.orchestrator = stream.orchestrator.clone();
            // The new orchestrator writes in a message of its own.
            let written = self.open.as_ref().is_some_and(|o| { let m = locked(&o.message); !m.content.is_empty() || !m.steps().is_empty() });
            if written {
                self.publish()?;
                self.open = None;
            }
        }
        self.plan.agents = team_of(self.settings, stream)?;
        self.plan.parallel = if self.plan.target.is_some() { stream_parallel(stream, true) as usize } else { 1 };
        self.plan.check = check_of(&room, stream);
        (self.plan.rules, self.plan.mode) = (stream.rules.clone(), stream.task_mode.clone());
        self.prepare_words(&room)?;
        if told {
            let over = if before == self.orchestrator.provider_id { String::new() } else { format!(" You are the orchestrator now, taking over from {}: carry on from where it left off.", short_label(&before)) };
            self.talk.say(&format!("The user changed the workstream’s settings while it ran. Your instructions now show the current goal, agents and check.{over} Orchestrator: {}. Agents that can take tasks: {}.",
                model_name(&self.orchestrator), self.plan.agents.iter().map(model_name).collect::<Vec<_>>().join(", ")));
        }
        Ok(())
    }

    /// Messages the user sent while the work ran reach the orchestrator before its next turn.
    fn read_notes(&mut self, sent: &mut SentBack) -> Outcome<()> {
        let heard = self.run.engine.notes_for_orchestrator(&self.run.room_id);
        if heard.is_empty() {
            return Ok(());
        }
        let open = self.current()?;
        // A message that an agent already shows isn't shown twice.
        let room = self.run.room()?;
        let shown: HashSet<&str> = room.messages.iter().flat_map(|m| m.notes.iter().flatten()).map(|n| n.id.as_str()).collect();
        let fresh: Vec<Note> = heard.iter().filter(|n| !shown.contains(n.id.as_str())).map(|n| Note { at: now_ms().into(), ..n.clone() }).collect();
        let message_id = {
            let mut message = locked(&open.message);
            if !fresh.is_empty() {
                message.notes.get_or_insert_default().extend(fresh);
            }
            message.id.clone()
        };
        let words = heard.iter().map(|n| n.text.trim()).collect::<Vec<_>>().join("\n\n");
        self.talk.say(&format!("{} Agents at work read it too. Take it into account from here on. If the user asks to stop or pause, give out no more tasks: set any task that is not really finished back to todo with update_task, then reply without a tool, saying what was done and what is left, and end with {USER_ASKED}.\n\n{words}",
            if heard.len() > 1 { "While the work ran, the user sent these messages." } else { "While the work ran, the user sent this message." }));
        for note in &heard {
            self.said += &format!("\n{}", note.text);
        }
        sent.wrote = true;
        self.run.new_chances(&self.plan.agents)?;
        self.publish()?;
        self.run.emit(Event::NotesRead { message_id, note_ids: heard.into_iter().map(|n| n.id).collect() });
        Ok(())
    }

    /// What the user and the orchestrator said in the side chat meanwhile belongs to this conversation too.
    fn remember_side(&mut self) -> Outcome<()> {
        let room = self.run.room()?;
        let fresh: Vec<Exchange> = exchanges(&stream_of(&room)?.side).into_iter().filter(|(_, answer)| !self.aside.contains(&answer.id)).collect();
        if fresh.is_empty() {
            return Ok(());
        }
        self.talk.say(&format!("While the work ran, you also talked with the user in the side chat. Keep to what you said there. It needs no other answer.\n\n{}", said_aside(&fresh)));
        for (asked, answer) in fresh {
            self.said += &format!("\n{}", asked.content);
            self.aside.insert(answer.id.clone());
        }
        Ok(())
    }

    /// Lets the side chat know everything the orchestrator knows now.
    fn share(&self) {
        if self.run.check().is_ok() {
            let mind = Mind { system: self.system.clone(), talk: self.talk.clone(), start: self.start.clone(), attached: self.attached.into(), aside: self.aside.clone() };
            self.run.engine.keep_mind(&self.run.room_id, mind);
        }
    }

    /// Agents go on beside the orchestrator, so everything it gives out ends before the run does.
    fn work(&mut self, tidier: &Tidier) -> Outcome<()> {
        std::thread::scope(|scope| self.work_beside(scope, tidier))
    }

    /// Notes that agents are done with these tasks.
    fn count(&mut self, tasks: &[String], shift: &mut Shift) -> Outcome<()> {
        if tasks.is_empty() {
            return Ok(());
        }
        shift.seen.clear();
        let room = self.run.room()?;
        let given: Vec<_> = room.tasks().iter().filter(|t| tasks.contains(&t.id)).collect();
        // An agent that could not run at all leaves its task blocked.
        if given.iter().any(|t| t.status != TaskStatus::Blocked) {
            shift.idle = 0;
        }
        let had = |t: &WorkstreamTask| shift.turns.get(&t.id).copied().unwrap_or(0);
        let slow: Vec<String> = given.iter().filter(|t| t.status != TaskStatus::Done && had(t) >= MANY_TURNS)
            .map(|t| format!("{} has had {} turns in this run", task_name(t), had(t))).collect();
        if !slow.is_empty() {
            self.talk.say(&format!("{} and is not done. If it moves forward, carry on. If the same thing keeps going wrong, don’t repeat it: change the approach, split the task, give it to another agent, or mark it blocked with the reason and go on with the other tasks.", slow.join(", ")));
        }
        Ok(())
    }

    /// Tells the orchestrator about a task that ended while it did something else.
    fn hear(&mut self, ended: Ended, shift: &mut Shift) -> Outcome<()> {
        self.talk.tell(&late_words(&[ended.report?]));
        self.count(&[ended.task], shift)
    }

    fn work_beside<'scope>(&mut self, scope: &'scope Scope<'scope, '_>, tidier: &Tidier) -> Outcome<()> where 'a: 'scope {
        let run = self.run;
        let mut patience = Patience::default();
        let mut shift = Shift { floor: Floor::new(), seen: HashSet::new(), asked: Asked::default(), turns: HashMap::new(), idle: 0, gave_task: false, sent: SentBack::default(), pressed: None, turned: None };
        let mut last_words = String::new();
        let mut warned = false;
        // Its model can take less than the app thinks. Then the conversation is halved instead of giving up.
        let (mut halved, mut refused) = (0, false);
        loop {
            run.check()?;
            self.refresh(true)?;
            tidier.look();
            while let Some(ended) = shift.floor.by_now() {
                self.hear(ended, &mut shift)?;
            }
            let over = run.halted(&self.plan);
            // Before the run ends, the agents finish what they are doing.
            if !shift.floor.at_work.is_empty() && (run.engine.is_pausing(&run.room_id) || over.is_some() || shift.idle + 1 >= STEPS_WITHOUT_WORK) {
                run.status("Orchestrator · waiting for the agents to finish");
                while let Some(ended) = shift.floor.wait(|| false) {
                    self.hear(ended, &mut shift)?;
                }
                continue;
            }
            if run.engine.is_pausing(&run.room_id) {
                // The agents have finished what they were doing. Nothing more is asked of anyone.
                let open = self.current()?;
                {
                    let mut m = locked(&open.message);
                    let words = "Paused. The agents finished what they were working on. Continue picks up from here.";
                    m.content = if m.content.is_empty() { words.into() } else { format!("{}\n\n{words}", m.content) };
                }
                return self.publish();
            }
            let limit = if std::mem::take(&mut refused) { self.talk.size() / 2 } else { context_limit(&self.orchestrator.provider_id) };
            // A conversation that has grown too long is shortened, so the work carries on instead of stopping.
            if self.talk.size() > limit {
                let before = self.talk.size();
                let made = self.talk.make_room(limit, &format!("The tasks now:\n{}", list_tasks(run.room()?.tasks())));
                if made.any() {
                    run.shortened(talk_shortened(&self.orchestrator.provider_id, None, before, &self.talk, limit, made));
                    // What it read is no longer in the conversation, so reading it again is not a repeat.
                    shift.seen.clear();
                    let agent = self.orchestrator.provider_id.clone();
                    self.current()?.log.did(&agent, WorkKind::Memory, "Conversation history", &shortened_note(made));
                }
            }
            let circling = shift.idle + 1 >= STEPS_WITHOUT_WORK;
            let last = circling || over.is_some();
            if shift.idle < STEPS_WITHOUT_WORK / 2 {
                warned = false;
            } else if !warned {
                warned = true;
                self.talk.say(&format!("No agent has finished a turn in the last {} steps. Give the next task to an agent with run_task now. If agents keep failing, use another agent on the team or change the task.", shift.idle));
            }
            let open = self.current()?;
            self.read_notes(&mut shift.sent)?;
            self.remember_side()?;
            self.share();
            let room = run.room()?;
            let tasks = room.tasks();
            run.status(format!("Orchestrator · {}", if tasks.is_empty() { "planning".into() } else { format!("{} of {} tasks done", tasks.iter().filter(|t| t.status == TaskStatus::Done).count(), tasks.len()) }));
            let ending = if !last { String::new() } else {
                format!("The run stops here{}, so tools are closed. Say what is done and what is left. The user can ask you to continue.",
                    if circling { format!(", because no agent has finished a turn in the last {STEPS_WITHOUT_WORK} steps") } else { over.as_ref().map(|why| format!(". {}", why.trim_end_matches('.'))).unwrap_or_default() })
            };
            let agent = self.orchestrator.provider_id.clone();
            let images = images_for(&run.engine.store, room.messages.iter())?;
            let message_id = locked(&open.message).id.clone();
            if self.thread.run.is_empty() {
                self.thread.run.clone_from(&message_id);
            }
            let knows: Vec<String> = self.told(&room).into_iter().chain(self.aside.iter().map(|id| format!("{ASIDE}{id}"))).collect();
            let team = std::iter::once(agent.clone()).chain(self.plan.agents.iter().map(|a| a.provider_id.clone())).collect();
            let route = Route { message_id: Some(message_id), phase: Some(Phase::Answer), only: Some(team), purpose: Purpose::Orchestrator, ..Default::default() };
            let answer = run.call(&agent, &self.lead, &route, &Seen { log: Some(&open.log), ..Default::default() }, &|config| Prompt {
                sealed: None,
                carry: run.carry(&self.thread, config, knows.clone(), |known| run.since_then(&self.start, &config.id, known, |missed| {
                    let side = self.start.workstream.as_ref().map_or(&[][..], |s| &s.side);
                    let aside: Vec<Exchange> = exchanges(side).into_iter().filter(|(_, answer)| !known.seen.contains(&format!("{ASIDE}{}", answer.id))).collect();
                    orchestrator_history(&self.start, missed, &aside, *self.settings.context_budget_tokens, self.attached)
                })),
                system: self.system.clone(),
                closing: ending.clone(),
                messages: self.talk.turns.clone(),
                images: images.clone(),
                tools: if last { vec![] } else { self.tools.clone() },
                closed_tools: self.tools.clone(),
                folder: room.workspace_path.clone(),
                read_only: true,
            });
            let answer = match answer {
                Ok(answer) => answer,
                Err(Trouble::Stopped) => return Err(Trouble::Stopped),
                Err(error) if too_long(&error) && halved < HALVES => {
                    halved += 1;
                    refused = true;
                    continue;
                }
                Err(error) => {
                    // A plan limit or an outage doesn't end the run. It waits and asks again, with the settings as they are then.
                    let changed = || run.room().is_ok_and(|r| r.workstream.as_ref().is_some_and(|s| choices(s) != self.known));
                    if patience.after(run, &error, &agent, || Ok(open.log.clone()), changed)? == Again::No {
                        return Err(error);
                    }
                    continue;
                }
            };
            patience.answered();
            halved = 0;
            run.check()?;
            shift.idle += 1;

            let (words, why) = split_ending(&answer.reply.text);
            let calls = if last { vec![] } else { answer.reply.tool_calls.clone() };
            let by = answer.provider.clone();
            {
                let mut m = locked(&open.message);
                m.provider_id = Some(answer.provider);
                m.model = Some(answer.model);
                m.mode = Some(answer.mode);
                if m.is_fallback.is_none() {
                    m.is_fallback = answer.fallback_from;
                }
                let tokens = m.tokens.get_or_insert_default();
                tokens.input += (answer.reply.input_tokens as f64).into();
                tokens.output += (answer.reply.output_tokens as f64).into();
                m.cost_usd = Some(round6(m.cost_usd.map_or(0.0, |n| *n) + answer.cost_usd).into());
                // Asked whether it is really done, a model often repeats itself.
                if !words.is_empty() && words != last_words {
                    m.content = if m.content.is_empty() { words.clone() } else { format!("{}\n\n{words}", m.content) };
                }
            }
            if !calls.is_empty() {
                last_words.clear();
            } else if !words.is_empty() {
                last_words.clone_from(&words);
            }

            if calls.is_empty() && !last && !shift.floor.at_work.is_empty() {
                // It has nothing to do until somebody is done. When the user asked to stop, everybody finishes first.
                self.publish()?;
                self.talk.turns.push(Turn { content: if words.is_empty() { "(waiting)".into() } else { words }, ..Turn::reply(&answer.reply) });
                self.share();
                run.status(waiting_words(&shift.floor));
                loop {
                    let ending = why == Some(Ending::UserAsked);
                    let Some(ended) = shift.floor.wait(|| !ending && run.engine.has_notes(&run.room_id)) else { break };
                    self.hear(ended, &mut shift)?;
                    if !ending {
                        break;
                    }
                }
                continue;
            }
            if calls.is_empty() {
                let back = if last || why == Some(Ending::UserAsked) { None } else { unfinished(run.room()?.tasks(), &self.plan.agents, &words, why, &mut shift.sent, shift.gave_task) };
                if let Some(back) = back {
                    self.publish()?;
                    let mut reply = Turn::reply(&answer.reply);
                    if reply.content.is_empty() {
                        reply.content = "(no reply)".into();
                    }
                    self.talk.turns.extend([reply, Turn::user(back)]);
                    continue;
                }
                {
                    let mut m = locked(&open.message);
                    if let Some(why) = &over {
                        m.content = format!("{}\n\n**Stopped at your limit.** {why} Continue starts a new run.", m.content).trim().into();
                    } else if last {
                        m.step_limit = Some((STEPS_WITHOUT_WORK as f64).into());
                    }
                    m.circling = circling.then_some(true);
                    if m.content.is_empty() {
                        m.content = "The orchestrator stopped without a reply. Ask it to continue.".into();
                    }
                    // What it says is one thing. The app knows which tasks have something to show.
                    if self.plan.rules.as_ref().is_some_and(|r| r.evidence) && why == Some(Ending::GoalMet) {
                        let open: Vec<_> = room.tasks().iter().filter(|t| t.status != TaskStatus::Done).map(|t| format!("{} is {}", task_name(t), if t.status == TaskStatus::Blocked { "blocked" } else { "not done" })).collect();
                        if !open.is_empty() {
                            m.content += &format!("\n\n{NOT_CONFIRMED} {}, so the goal is not proven yet.", open.join(", "));
                        }
                    }
                }
                let own = locked(&open.message).id.clone();
                run.finished(&self.thread, &by, knows.into_iter().chain([own]).collect());
                return self.publish();
            }
            self.talk.turns.push(Turn::reply(&answer.reply));
            self.share();
            self.publish()?;

            let mut pictures = vec![None; calls.len()];
            let called = self.do_calls(scope, &mut pictures, &calls, &by, &mut shift)?;
            for ((call, answer), image) in calls.iter().zip(called.answers).zip(pictures) {
                self.talk.turns.push(Turn { image, ..Turn::result(call, answer.unwrap_or_default()) });
            }
            if !called.late.is_empty() {
                self.talk.tell(&late_words(&called.late));
            }
            if !called.started.is_empty() {
                shift.sent = SentBack::default();
            }
            self.count(&called.ended, &mut shift)?;
            self.publish()?;
        }
    }

    /// Does what the orchestrator asked for in one reply. Agents work on tasks beside it, up to the limit. When it gave
    /// out tasks and hears nothing yet, it waits until the first of them is done.
    fn do_calls<'scope>(&mut self, scope: &'scope Scope<'scope, '_>, pictures: &mut [Option<agent_room_agents::Image>], calls: &[agent_room_agents::ToolCall], by: &ProviderId, shift: &mut Shift) -> Outcome<Called> where 'a: 'scope {
        let run = self.run;
        let settings = self.settings;
        let mut called = Called { answers: vec![None; calls.len()], ..Default::default() };
        for (place, call) in calls.iter().enumerate() {
            run.check()?;
            if let Some(error) = &call.error {
                called.answers[place] = Some(error.clone());
                continue;
            }
            let log = self.current()?.log;
            // What is measured or tested must not change under it, so agents at work finish first.
            if matches!(call.name.as_str(), "verify_task" | "run_benchmark") {
                while let Some(ended) = shift.floor.wait(|| false) {
                    called.hear(ended)?;
                }
                run.check()?;
            }
            let room = run.room()?;
            let stream = stream_of(&room)?;
            let args = &call.arguments;
            let answer = match call.name.as_str() {
                "run_task" => match self.give_out(scope, args, by, &log, place, shift, &mut called)? {
                    Some(answer) => answer,
                    None => continue,
                },
                name if is_file_tool(name) => {
                    let key = name.to_owned() + &serde_json::to_string(args).unwrap_or_default();
                    let repeated = shift.seen.contains(&key).then_some(None);
                    shift.seen.insert(key);
                    inspect(run, room.workspace_path.as_deref(), by, call, Some(&log), repeated, &[], &mut pictures[place])?
                }
                "run_command" => {
                    let command = args.get("command").and_then(|v| v.as_str()).unwrap_or_default();
                    let report = run.perform_command(&Place::of(&room), by, command, &mut shift.asked, &log)?.1;
                    // The command may have changed what a file or search shows.
                    shift.seen.clear();
                    report
                }
                "verify_task" => match find_task(stream, args) {
                    Some(task) if self.plan.rules.is_some() => run.verify_task(task, args.get("command").and_then(|v| v.as_str()).unwrap_or_default(), by, &mut shift.asked, &log)?,
                    _ => format!("There is no such task. Current tasks:\n{}", list_tasks(&stream.tasks)),
                },
                "run_benchmark" => match (self.plan.rules.as_ref().and_then(|r| r.benchmark.as_ref()), room.workspace_path.as_deref()) {
                    (Some(benchmark), Some(folder)) => match run.measure(folder, None, by, benchmark, &log) {
                        Ok(measured) => format!("{}{}", measured.words, if measured.regression { ". This is a regression: find the cause and add a task for it." } else { "." }),
                        Err(Trouble::Stopped) => return Err(Trouble::Stopped),
                        Err(error) => error.to_string(),
                    },
                    _ => "The user has not set a benchmark.".into(),
                },
                "add_tasks" => run.add_tasks(args.get("tasks").and_then(|v| v.as_str()).unwrap_or_default(), by, &log)?,
                "update_task" => run.update_task(args, &self.plan.agents, by, &log)?,
                "use_agent" => {
                    let answer = run.use_agent(args, &self.said, settings, by, &log)?;
                    // The tool's answer already tells the orchestrator.
                    self.refresh(false)?;
                    answer
                }
                name => format!("Unknown tool: {name}"),
            };
            called.answers[place] = Some(answer);
        }
        if !called.started.is_empty() {
            // The orchestrator's next words follow the agents' reports.
            self.publish()?;
            self.open = None;
            // A workstream from before the rules goes on as it always did.
            let one_by_one = self.plan.rules.is_none() || self.plan.parallel == 1 || shift.floor.alone();
            if !one_by_one {
                run.status(waiting_words(&shift.floor));
            }
            while one_by_one || called.ended.is_empty() {
                // With several agents, the user can reach the orchestrator while all of them work.
                let Some(ended) = shift.floor.wait(|| !one_by_one && run.engine.has_notes(&run.room_id)) else { break };
                called.hear(ended)?;
            }
        }
        while let Some(ended) = shift.floor.by_now() {
            called.hear(ended)?;
        }
        run.check()?;
        let room = run.room()?;
        for (id, place) in &called.started {
            if called.answers[*place].is_none() && let Some(task) = room.tasks().iter().find(|t| t.id == *id) {
                let agent = shift.floor.at_work.iter().find(|work| work.task == *id).map_or("an agent", |work| short_label(&work.agent));
                called.answers[*place] = Some(format!("{} is being worked on by {agent}. Its report comes as soon as it is done. Meanwhile, check what is finished and give out other tasks that can go beside it.", task_name(task)));
            }
        }
        Ok(called)
    }

    /// Has an agent work on a task beside the orchestrator. Returns why it can't start, or nothing when it did.
    #[allow(clippy::too_many_arguments, reason = "everything that decides whether a task starts")]
    fn give_out<'scope>(&mut self, scope: &'scope Scope<'scope, '_>, args: &Fields, by: &ProviderId, log: &WorkLog, place: usize, shift: &mut Shift, called: &mut Called) -> Outcome<Option<String>> where 'a: 'scope {
        let run = self.run;
        let settings = self.settings;
        let room = run.room()?;
        let stream = stream_of(&room)?;
        let Some(id) = find_task(stream, args).map(|t| t.id.clone()) else {
            return Ok(Some(format!("There is no such task. Current tasks:\n{}", list_tasks(&stream.tasks))));
        };
        let alone = args.get("alone").and_then(|v| v.as_bool()) == Some(true);
        let on_it = |floor: &Floor| floor.at_work.iter().any(|work| work.task == id);
        if called.started.contains_key(&id) || on_it(&shift.floor) {
            let name = find_task(stream, args).map(task_name).unwrap_or_default();
            return Ok(Some(format!("{name} is already being worked on. Its report comes as soon as it is done.")));
        }
        while let Some(ended) = shift.floor.by_now() {
            called.hear(ended)?;
        }
        while !shift.floor.takes(alone, self.plan.parallel) {
            let Some(ended) = shift.floor.wait(|| false) else { break };
            called.hear(ended)?;
        }
        run.check()?;
        let mut room = run.room()?;
        let Some(task) = room.tasks().iter().find(|t| t.id == id).cloned() else { return Ok(Some("There is no such task.".into())) };
        let name = task_name(&task);
        let guarded = self.plan.rules.is_some();
        if let Some(why) = run.halted(&self.plan).filter(|_| guarded || run.engine.is_pausing(&run.room_id)) {
            return Ok(Some(format!("{name} was not started. {why}")));
        }
        let waits = waits_for(room.tasks(), &task);
        if !waits.is_empty() {
            return Ok(Some(format!("{name} was not started. It waits for {}. Finish that first, or change the task with add_tasks and update_task.", waits.iter().map(|t| format!("{} ({})", task_name(t), t.status)).collect::<Vec<_>>().join(", "))));
        }
        let kind = args.get("kind").and_then(|v| v.as_str()).map(TaskKind::from).filter(TaskKind::known).or_else(|| task.kind.clone());
        let task = WorkstreamTask { kind: kind.clone(), ..task };
        if builds_come_first(&self.plan) && task_kind(&task) == TaskKind::Look && let Some(why) = self.build_first(room.tasks(), &task, shift) {
            log.did(by, WorkKind::Plan, &format!("{name} · {}", task.title), "Not started: something has to be built first");
            return Ok(Some(why));
        }
        let instructions = args.get("instructions").and_then(|v| v.as_str()).unwrap_or_default().to_owned();
        if builds_come_first(&self.plan) && let Some((detail, why)) = self.same_tools(&room, &task, &instructions, shift) {
            log.did(by, WorkKind::Plan, &format!("{name} · {}", task.title), &detail);
            return Ok(Some(why));
        }
        let mode = self.plan.mode.clone().or_else(|| args.get("mode").and_then(|v| v.as_str()).map(TaskMode::from).filter(TaskMode::known)).unwrap_or_default();
        let council = mode == TaskMode::Council && guarded && self.plan.agents.len() > 1;
        // Asking for a finished change again means that it wasn't right.
        if task.status == TaskStatus::Done && !council && task_kind(&task) == TaskKind::Build {
            room = run.not_right(&task, &instructions, &self.plan.agents)?;
        }
        let task = room.tasks().iter().find(|t| t.id == id).map_or(task, |now| WorkstreamTask { kind: kind.clone(), ..now.clone() });
        let wanted = pick_agent(&self.plan, &shift.floor.busy(), args.get("agent").and_then(|v| v.as_str())).clone();
        let next = if council { Some(wanted.clone()) } else { next_coder(&self.plan, &task, &wanted) };
        let Some(choice) = next else {
            if task.status != TaskStatus::Blocked {
                run.change_task(&id, |t| (t.status, t.result) = (TaskStatus::Blocked, Some(format!("{STOPPED_TRYING} Say how to go on, or put another agent on the team.\n{}", t.result.clone().unwrap_or_default()))))?;
            }
            log.did(by, WorkKind::Handoff, &format!("{name} · {}", task.title), "Not started: everyone was refused twice");
            return Ok(Some(format!("{name} was not started. {STOPPED_TRYING} {ASK_THE_USER}")));
        };
        called.started.insert(id.clone(), place);
        shift.gave_task = true;
        *shift.turns.entry(id.clone()).or_default() += 1;
        let changed = (choice.provider_id != wanted.provider_id).then(|| handed_on(&wanted.provider_id, &choice.provider_id));
        log.did(by, WorkKind::Handoff, &format!("{name} · {}", task.title), &if council { "Given to the Council".to_owned() } else {
            changed.clone().unwrap_or_else(|| format!("Given to {}{}", short_label(&choice.provider_id), if mode == TaskMode::Pipeline { ", as a pipeline" } else { "" }))
        });
        self.publish()?;
        shift.floor.at_work.push(AtWork { task: id.clone(), agent: choice.provider_id.clone(), alone });
        let (tell, plan) = (shift.floor.tell.clone(), self.plan.clone());
        scope.spawn(move || {
            let job = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run.run_guarded(&task, &instructions, &choice, mode, &plan, settings)));
            let report = job.unwrap_or_else(|_| fail("Something went wrong inside the app during a task."));
            let report = report.map(|report| changed.map_or(report.clone(), |changed| format!("{changed}.\n\n{report}")));
            let _ = tell.send(Ended { task: id, report });
        });
        Ok(None)
    }

    /// Why a task that only looks has to wait: too many did in a row, and nothing was built.
    fn build_first(&self, tasks: &[WorkstreamTask], task: &WorkstreamTask, shift: &mut Shift) -> Option<String> {
        let so_far = progress(tasks);
        let words = format!("{} was not started. The last {} finished tasks only looked, tested or measured, and nothing was built since.", task_name(task), so_far.in_a_row);
        let first = builds_first(tasks, task, &self.plan.agents);
        if !first.is_empty() {
            return Some(format!("{words} Build one of these first: {}. The agent that builds it also measures it. If none of them makes sense any more, set them to blocked or removed with the reason.", first.iter().map(|t| format!("{} ({})", task_name(t), t.title)).collect::<Vec<_>>().join(", ")));
        }
        let builds = |t: &WorkstreamTask| t.id != task.id && task_kind(t) == TaskKind::Build && matches!(t.status, TaskStatus::Todo | TaskStatus::Doing);
        let count = so_far.built + so_far.looked;
        if so_far.in_a_row < MOST_LOOKS || tasks.iter().any(builds) || shift.pressed.replace(count) == Some(count) {
            return None;
        }
        Some(format!("{words} There is no task that builds anything either. If the goal needs a change, add it with add_tasks and run it now, with what is known so far. If the goal really needs no change, give this task out again."))
    }

    /// Why a task that goes on with the same tests and tools has to wait. Each review finds something else in them, and
    /// new tasks for that never end, whatever they are called. What was on the list before them comes first. Gives what
    /// the room shows and what the orchestrator is told.
    fn same_tools(&self, room: &Room, task: &WorkstreamTask, instructions: &str, shift: &mut Shift) -> Option<(String, String)> {
        let round = tooling(room);
        let older = older_tasks(room.tasks(), &round, &self.plan.agents);
        let words = format!("{}\n{}\n{instructions}", task.title, task.details);
        // Saying that it is about the project helps for a while only, because the tasks of a loop say so too.
        let named = round.tasks.len() < 2 * MOST_TOOLING && task_kind(task) == TaskKind::Build && is_about_the_project(&words, &round.files);
        let wanted = named || older.iter().any(|t| t.id == task.id);
        if round.tasks.len() < MOST_TOOLING || wanted {
            return None;
        }
        let files = round.files.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
        let count = round.tasks.len();
        let why = format!("{} was not started. The last {count} tasks that changed something only worked on {files}. Those test or measure, and unless the goal asks for them they are no part of what the user gets. They are good enough now: what reviews still find in them is a remark, not a task.", task_name(task));
        let detail = format!("Not started: the last {count} tasks only worked on tests and tools");
        if !older.is_empty() {
            return Some((detail, format!("{why} Go on with one of these, which were on the list before: {}. If one of them makes no sense any more, set it to blocked or removed with the reason. If the project itself needs a fix first, say in its instructions which of the project’s files it changes.", older.iter().take(8).map(|t| format!("{} ({})", task_name(t), t.title)).collect::<Vec<_>>().join(", "))));
        }
        let turns = shift.turns.values().sum();
        (shift.turned.replace(turns) != Some(turns)).then(|| (detail, format!("{why} Look at the goal: what does the user still not have? Add that with add_tasks and run it, and name the files of the project it is about. Only when the goal itself asks for these files, give this task out again.")))
    }
}

/// Reports that came in while the orchestrator did something else.
fn late_words(reports: &[String]) -> String {
    format!("[{} while the others went on.]\n\n{}", if reports.len() == 1 { "This report came in" } else { "These reports came in" }, reports.join("\n\n---\n\n"))
}

fn waiting_words(floor: &Floor) -> String {
    let agents: Vec<&str> = floor.at_work.iter().map(|work| short_label(&work.agent)).collect();
    format!("Orchestrator · {} at work", if agents.len() == 1 { agents[0].to_owned() } else { format!("{} agents", agents.len()) })
}

fn find_task<'a>(stream: &'a Workstream, args: &Fields) -> Option<&'a WorkstreamTask> {
    pattern!(PREFIX, r"(?i)^\s*TASK-");
    let number = match args.get("task")? {
        serde_json::Value::String(text) => PREFIX.replace(text, "").trim().parse::<f64>().ok()?,
        value => value.as_f64()?,
    };
    stream.tasks.iter().find(|t| *t.number == number)
}

/// The agent the orchestrator asked for, or the first free one.
fn pick_agent<'a>(plan: &'a Plan, busy: &HashMap<ProviderId, usize>, wanted: Option<&str>) -> &'a AgentChoice {
    let wanted = wanted.map(str::to_lowercase);
    let work = |a: &&AgentChoice| busy.get(&a.provider_id).copied().unwrap_or(0);
    // Agents whose part is something else only take over when nobody else is there.
    let fit = suited(plan.rules.as_ref(), &plan.agents, &Duty::Build);
    let free = || {
        let builders = fit.iter().copied().filter(|a| matches!(duty_words(plan.rules.as_ref(), &a.provider_id), "" | "changing the project"));
        builders.min_by_key(work).or(fit.first().copied())
    };
    plan.agents.iter().find(|a| Some(a.provider_id.as_str()) == wanted.as_deref()).or_else(free).unwrap_or(&plan.agents[0])
}

fn team_of(settings: &AppSettings, stream: &Workstream) -> Outcome<Vec<AgentChoice>> {
    let allowed = stream_agents(stream);
    let agents: Vec<AgentChoice> = allowed.iter().filter(|a| enabled(settings, &a.provider_id)).map(|a| (*a).clone()).collect();
    if agents.is_empty() {
        available(settings, allowed[0], "agent")?;
    }
    Ok(agents)
}

fn check_of(room: &Room, stream: &Workstream) -> String {
    let writable = room.workspace_path.is_some() && !room.read_only_workspace;
    stream.check.as_deref().filter(|_| writable).unwrap_or_default().trim().to_owned()
}

/// What to tell an orchestrator that stops before the goal is met, or nothing when the run may end.
fn unfinished(tasks: &[WorkstreamTask], team: &[AgentChoice], words: &str, why: Option<Ending>, sent: &mut SentBack, gave_task: bool) -> Option<String> {
    if sent.wrote {
        // It may be stopping because the user told it to, so it isn't told to carry on.
        if why.is_some() || sent.pushes > 0 {
            return None;
        }
        sent.pushes += 1;
        return Some(format!("Did you stop because of the user’s message? If the user asked you to stop or pause, reply with only {USER_ASKED} and nothing else changes. If not, the run goes on until the goal is met, so continue with run_task."));
    }
    let left: Vec<_> = tasks.iter().filter(|t| t.status == TaskStatus::Todo).collect();
    // A question or a reason is taken seriously the second time. Models often just announce the next task instead of starting it.
    let asks = why == Some(Ending::NeedsUser) || (why.is_none() && words.trim_end().ends_with('?'));
    if !left.is_empty() {
        if sent.pushes >= if why.is_some() || asks { 1 } else { PUSHES } {
            return None;
        }
        sent.pushes += 1;
        let stopped: Vec<_> = left.iter().filter(|t| !gave_task && stopped_partway(t)).copied().collect();
        let first = if stopped.is_empty() { String::new() } else {
            format!("{} stopped partway when the last run was stopped. The room tools work in this reply, so give {} again with run_task: the agent continues from its earlier report. ", names(&stopped), if stopped.len() > 1 { "them" } else { "it" })
        };
        return Some(format!("{first}These tasks are still to do: {}. The run goes on until the goal is met, so continue with run_task now. You don’t need permission to continue. If they are not needed, set them to removed. If one has to wait for the user, do the others first.{}", names(&left), must_end()));
    }
    if sent.goal || !gave_task {
        return None;
    }
    let blocked: Vec<_> = tasks.iter().filter(|t| t.status == TaskStatus::Blocked).collect();
    if !blocked.is_empty() && !asks {
        sent.goal = true;
        if blocked.iter().all(|t| all_out(t, team)) {
            return Some(format!("The app stopped trying {}, because every agent’s work on it was refused at least twice. Only the user can decide how to go on. Say in plain words what keeps going wrong, ask one clear question about it, and end with {NEEDS_USER}.", names(&blocked)));
        }
        return Some(format!("These tasks are blocked: {}. The run goes on until the goal is met, so try another way: other instructions, another agent on the team, or smaller tasks. If they are not needed, set them to removed.{}", names(&blocked), must_end()));
    }
    if why.is_some() {
        return None;
    }
    sent.goal = true;
    Some(format!("Every task on the list is finished, but the run only ends when the goal is met. Compare each part of the goal with what was really checked. If something is missing or was not checked, add the tasks for it with add_tasks and go on with run_task. If the goal is met, reply with only {GOAL_MET}.{}", must_end()))
}

/// A task's own copy of the project.
pub(crate) struct TaskCopy {
    dir: PathBuf,
    /// The same folder in the copy as the one that is open. The project can be a part of a larger repository.
    work: OnceLock<PathBuf>,
    branch: String,
    /// The project refused work that had passed, such as over a change the user has there. It stays on its branch.
    refused: AtomicBool,
    _used: Used,
}

impl TaskCopy {
    fn dir(&self) -> String {
        self.work.get().unwrap_or(&self.dir).display().to_string()
    }
}

/// Lets a new run wait until a stopped one has put its copies away.
struct Used(Arc<Engine>, PathBuf);

impl Drop for Used {
    fn drop(&mut self) {
        locked(&self.0.copies).remove(&self.1);
    }
}

/// A task keeps the same name for its copy, so its next run finds the work of the last one.
fn copy_name(task: &WorkstreamTask) -> String {
    let id: String = task.id.chars().filter(char::is_ascii_alphanumeric).take(8).collect();
    format!("{}-{id}", *task.number)
}

/// Whether a copy or a branch belongs to one of these tasks. A second copy of a task has a few letters after the name.
fn belongs(name: &str, tasks: &[String]) -> bool {
    tasks.iter().any(|task| name.strip_prefix(task.as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with('-')))
}

/// Whether a folder has something in it. An empty one may be left where another program is still in it.
fn in_use(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|mut items| items.next().is_some())
}

/// Whether a change waits on its task's branch.
fn is_kept(change: &DiffProposal) -> bool {
    change.status == ProposalStatus::Withdrawn && change.review_note.as_deref() == Some(KEPT)
}

/// What an agent's turn on a task came to.
#[derive(Default)]
struct Worked {
    message: Option<Live>,
    error: Option<String>,
    gate: Option<TaskGate>,
    proof: Vec<Proof>,
    /// What its agent says is left of it.
    left: Option<String>,
}

/// Said when the project refused finished work.
pub(crate) const WAITS: &str = "The work is finished and kept on its branch. Run the task again once the folder is ready.";

const KEPT: &str = "The task is not finished. This is kept, and goes in when the task is done.";

struct Orchestrating<'a>(&'a Run);

impl Drop for Orchestrating<'_> {
    fn drop(&mut self) {
        // After a stop, a new run may already listen in this room.
        if self.0.check().is_ok() {
            self.0.engine.orchestrating(&self.0.room_id, false);
        }
    }
}

impl Run {
    pub(crate) fn change_stream<T>(&self, change: impl FnOnce(&mut Workstream) -> T) -> Outcome<(Arc<Room>, T)> {
        let (room, value) = self.try_change(|room| match &mut room.workstream {
            Some(stream) => Ok(change(stream)),
            None => fail("This workstream no longer exists."),
        })?;
        if let Some(stream) = &room.workstream {
            self.emit(Event::StreamUpdated(Arc::new(stream.clone())));
        }
        Ok((room, value))
    }

    pub(crate) fn change_task(&self, id: &str, change: impl FnOnce(&mut WorkstreamTask)) -> Outcome<Arc<Room>> {
        Ok(self.change_stream(|stream| if let Some(task) = stream.tasks.iter_mut().find(|t| t.id == id) { change(task) })?.0)
    }

    fn git_of(&self, folder: &str) -> Arc<Mutex<()>> {
        locked(&self.engine.git).entry(folder.to_lowercase()).or_default().clone()
    }

    /// Git work on one repository happens one step at a time.
    fn with_git<T>(&self, folder: &str, work: impl FnOnce() -> T) -> T {
        let lock = self.git_of(folder);
        let _turn = locked(&lock);
        work()
    }

    /// The same for work that can take long to get its turn. Its step says so meanwhile.
    fn with_git_in_turn<T>(&self, folder: &str, mut step: Step, work: impl FnOnce(Step) -> T) -> T {
        let lock = self.git_of(folder);
        let _turn = lock.try_lock().ok().unwrap_or_else(|| {
            step.progress(WAITS_FOR_MERGE);
            let turn = locked(&lock);
            step.begin();
            turn
        });
        work(step)
    }

    fn copy_branch(&self, name: &str) -> String {
        format!("agent-room/{}/{name}", js_start(&self.room_id, 8))
    }

    pub(crate) fn workstream(&self, attached: &str, settings: &AppSettings) -> Outcome<()> {
        self.engine.orchestrating(&self.room_id, true);
        let _orchestrating = Orchestrating(self);
        let (beside, _following) = self.cancel.child();
        let tidier = Tidier { run: Run { cancel: beside.clone(), ..self.clone() }, ready: Arc::default(), writing: Arc::default(), wait_for: Arc::default() };
        let result = self.conduct(attached, settings, &tidier);
        // A summary that is ready is kept, and one still being written is dropped.
        tidier.save_ready();
        beside.cancel();
        result
    }

    fn conduct(&self, attached: &str, settings: &AppSettings, tidier: &Tidier) -> Outcome<()> {
        let room = self.room()?;
        let stream = stream_of(&room)?;
        let orchestrator = stream.orchestrator.clone();
        let talk = Talk::new(orchestrator_history(&room, &active_messages(&room).0, &exchanges(&stream.side), *settings.context_budget_tokens, attached));
        let mut conductor = Conductor {
            thread: Thread::new(&room, "orchestrator", "", &talk),
            start: room.clone(),
            attached,
            run: self,
            settings,
            lead: available(settings, &orchestrator, "orchestrator")?,
            orchestrator,
            plan: Plan { folder: None, agents: vec![], parallel: 1, target: None, check: String::new(), push: false, rules: None, mode: None, started: now_ms(), baseline: None, review: false, changes: false },
            system: String::new(),
            tools: vec![],
            talk,
            open: None,
            known: choices(stream),
            said: room.messages.iter().rev().find(|m| m.role == MessageRole::User).map(|m| m.content.clone()).unwrap_or_default(),
            aside: remembered(stream),
        };
        match self.prepare(&room, stream, settings, &mut conductor) {
            Ok(plan) => conductor.plan = plan,
            Err(error) => {
                // The reason follows as an error message.
                if let Some(open) = conductor.open.as_ref().filter(|_| !error.stopped()) {
                    locked(&open.message).content = "The workstream could not start.".into();
                    conductor.publish()?;
                }
                return Err(error);
            }
        }
        // The user wrote, so what the app had stopped trying gets another chance.
        self.new_chances(&conductor.plan.agents)?;
        if builds_come_first(&conductor.plan) {
            self.settle_kinds()?;
        }
        // Instructions stay the same unless the user changes the workstream's settings. Changes to the tasks arrive as
        // tool results.
        conductor.prepare_words(&*self.room()?)?;
        conductor.work(tidier)
    }

    /// Works out which agents take part, how many at once, and where the work goes. Makes the branch if one was chosen.
    fn prepare(&self, room: &Room, stream: &Workstream, settings: &AppSettings, conductor: &mut Conductor) -> Outcome<Plan> {
        let agents = team_of(settings, stream)?;
        let by = conductor.orchestrator.provider_id.clone();
        let root = writable(room);
        let mut git = root.map(git_info).unwrap_or_default();
        self.check()?;
        if let (Some(branch), Some(root)) = (stream.branch.as_ref().filter(|b| b.mode != BranchMode::Current), root) {
            git = self.prepare_branch(root, branch, git, &by, conductor)?;
        }
        let target = git.branch.clone().filter(|_| git.repo && git.commits);
        let copies = separate_copies(stream, target.is_some());
        if target.is_none() && root.is_some() && stream_parallel(stream, true) > 1 {
            conductor.current()?.log.did(&by, WorkKind::Plan, "Agents at once", "One at a time. Working together needs a Git repository on a branch, with a commit");
        }
        if let Some(root) = root.filter(|_| copies) {
            self.clear_copies(root, stream)?;
            if git.dirty {
                conductor.current()?.log.did(&by, WorkKind::Command, "git status", "Changes not committed yet stay in the folder. Each task starts from the last commit");
            }
        }
        let mut plan = plan_of(room, stream, agents, &git);
        if root.is_some() && plan.rules.as_ref().is_some_and(|r| r.review) && plan.agents.iter().any(|a| self.reviewers(&a.provider_id, &plan, settings).is_ok_and(|r| r.is_empty())) {
            return fail("Independent review is on, but nobody except the agent that does the work is connected. Connect another agent, or switch the review off in the orchestrator settings.");
        }
        if let Some(root) = root {
            let commit = git.commits.then(|| crate::terminal::head(root)).flatten().filter(|_| !git.dirty);
            plan.baseline = self.baseline(root, commit, &by, &plan, || Ok(conductor.current()?.log))?;
            // The first measurement is what the work is compared with.
            if let Some(benchmark) = plan.rules.as_ref().and_then(|r| r.benchmark.as_ref()).filter(|b| b.every_task && stream.benchmarks.as_ref().is_none_or(Vec::is_empty)) {
                let log = conductor.current()?.log;
                self.measure(root, None, &by, benchmark, &log)?;
            }
        }
        Ok(plan)
    }

    fn prepare_branch(&self, root: &str, branch: &WorkstreamBranch, git: GitInfo, by: &ProviderId, conductor: &mut Conductor) -> Outcome<GitInfo> {
        if !git.repo {
            return fail("This folder is not a Git repository, so the workstream can’t make a branch. Choose Current branch in the workstream settings, or make it a repository first.");
        }
        if !git.commits {
            return fail("This repository has no commits yet. Commit once, then start the workstream again.");
        }
        let name = branch.name.as_deref().unwrap_or_default();
        let shares = branch.mode == BranchMode::GitHub;
        if shares && git.origin.is_none() {
            return fail("This repository has no origin to push to. Add your GitHub repository as origin, or choose a local branch.");
        }
        // The app may have closed right after it made the branch, before it could note that. Where it began is noted first,
        // so a branch that was there before isn't taken for the new one.
        if branch.created != Some(true) && branch.base.as_deref().is_some_and(|base| base != name) && git.branch.as_deref() == Some(name) {
            self.change_stream(|s| if let Some(b) = &mut s.branch { b.created = Some(true) })?;
        } else if branch.created != Some(true) {
            let step = conductor.current()?.log.start(by, WorkKind::Command, &format!("git switch -c {name}"));
            let base = git.branch.clone().or_else(|| head(root));
            self.change_stream(|s| if let Some(b) = &mut s.branch { b.base = base })?;
            if let Err(error) = start_branch(root, name) {
                self.change_stream(|s| if let Some(b) = &mut s.branch { b.base = None })?;
                step.failed("Could not make the branch");
                return Err(error);
            }
            step.done(&format!("Made the branch from {}", git.branch.as_deref().unwrap_or("the current commit")));
            self.change_stream(|s| if let Some(b) = &mut s.branch { b.created = Some(true) })?;
        } else if git.branch.as_deref() != Some(name) {
            let step = conductor.current()?.log.start(by, WorkKind::Command, &format!("git switch {name}"));
            if let Err(error) = switch_to(root, name) {
                step.failed("Could not go back to the branch");
                return Err(error);
            }
            step.done("Back on the workstream’s branch");
        }
        if shares && branch.pushed != Some(true) {
            let step = conductor.current()?.log.start(by, WorkKind::Command, &format!("git push -u origin {name}"));
            if let Err(error) = keeps_private(root).and_then(|()| push(root, name, &self.cancel)) {
                step.failed("Could not push to GitHub");
                return Err(error);
            }
            step.done("The branch is on GitHub");
            self.change_stream(|s| if let Some(b) = &mut s.branch { b.pushed = Some(true) })?;
        }
        Ok(git_info(root))
    }

    /// Puts away copies left behind when the app closed during a task. What the agents had made stays on their branches,
    /// until the task it belongs to is done or gone.
    fn clear_copies(&self, folder: &str, stream: &Workstream) -> Outcome<()> {
        let dir = self.engine.store.copies_dir(&self.room_id);
        // Tasks of a run that was just stopped may still be saving their work under the same names.
        while locked(&self.engine.copies).iter().any(|copy| copy.starts_with(&dir)) {
            self.check()?;
            std::thread::sleep(Duration::from_millis(50));
        }
        let open: Vec<String> = stream.tasks.iter().filter(|t| t.status != TaskStatus::Done).map(copy_name).collect();
        for item in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = item.file_name().to_string_lossy().into_owned();
            let branch = self.copy_branch(&name);
            self.with_git(folder, || {
                if belongs(&name, &open) {
                    keep_copy(folder, &item.path(), &branch, "Unfinished work");
                } else {
                    remove_copy(folder, &item.path(), &branch, false);
                }
            });
        }
        for name in branches_under(folder, &self.copy_branch("")).iter().filter(|name| !belongs(name, &open)) {
            self.with_git(folder, || delete_branch(folder, &self.copy_branch(name)));
        }
        Ok(())
    }

    fn new_copy(&self, task: &WorkstreamTask, folder: &str) -> TaskCopy {
        let copies = self.engine.store.copies_dir(&self.room_id);
        let own = [copy_name(task)];
        // The task goes on from the latest work that was kept. An earlier copy that a program still holds open is in the
        // way, so then it starts from the latest commit.
        let kept = branches_under(folder, &self.copy_branch("")).into_iter().filter(|name| belongs(name, &own));
        let name = kept.chain(own.iter().cloned()).find(|name| !in_use(&copies.join(name)))
            .unwrap_or_else(|| format!("{}-{}", own[0], &Uuid::new_v4().simple().to_string()[..6]));
        let dir = copies.join(&name);
        locked(&self.engine.copies).insert(dir.clone());
        TaskCopy { dir: dir.clone(), work: OnceLock::new(), branch: self.copy_branch(&name), refused: AtomicBool::new(false), _used: Used(self.engine.clone(), dir) }
    }

    /// Keeps the work of a task that was stopped, failed or ran out of steps. Its next run goes on from there.
    pub(crate) fn keep_work(&self, task: &WorkstreamTask, plan: &Plan, copy: &TaskCopy) {
        let folder = plan.folder.as_deref().unwrap_or_default();
        let root = crate::edits::real_folder(&copy.dir());
        let message = format!("{}: unfinished", task_name(task));
        if self.with_git(folder, || keep_copy(folder, &copy.dir, &copy.branch, &message)) && let Ok(root) = root {
            self.copy_changes(task, &root, |p| {
                let was_in = p.status == ProposalStatus::Applied;
                if was_in {
                    (p.status, p.review_note) = (ProposalStatus::Withdrawn, Some(KEPT.into()));
                }
                was_in
            }).ok();
        }
    }

    /// The changes in the messages of a task.
    fn made_by<'a>(&self, room: &'a Room, task: &str) -> impl Iterator<Item = &'a DiffProposal> {
        let ids: HashSet<&str> = room.messages.iter().filter(|m| about_task(m, task)).flat_map(|m| m.diff_proposal_ids.iter().flatten()).map(String::as_str).collect();
        room.diff_proposals.iter().filter(move |p| ids.contains(p.id.as_str()))
    }

    /// Adds an agent the user asked for to the team, or makes it the orchestrator from the next step.
    fn use_agent(&self, args: &Fields, said: &str, settings: &AppSettings, by: &ProviderId, log: &WorkLog) -> Outcome<String> {
        let id: ProviderId = args.get("agent").and_then(|v| v.as_str()).unwrap_or_default().to_lowercase().into();
        let leads = args.get("for").and_then(|v| v.as_str()) == Some("orchestrator");
        let name = short_label(&id).to_owned();
        if !id.known() || !enabled(settings, &id) {
            let connected: Vec<_> = PROVIDERS.iter().filter(|p| enabled(settings, p)).map(short_label).collect();
            return Ok(format!("That agent is not connected. Connected agents: {}.", connected.join(", ")));
        }
        if !named_in(&id, said) {
            return Ok(format!("The user has not asked for {name}, so the team stays as it is. Only the user changes it. If an agent keeps failing, give the task to another agent on the team, or ask the user."));
        }
        let room = self.room()?;
        let stream = stream_of(&room)?;
        let team = stream_agents(stream);
        let config = &settings.providers[&id];
        // Keep the model the user chose for this agent, if it already had one here.
        let known = team.iter().find(|a| a.provider_id == id).copied().or(Some(&stream.orchestrator).filter(|o| o.provider_id == id));
        let pick = known.cloned().unwrap_or_else(|| AgentChoice { provider_id: id.clone(), model: config.model.clone(), reasoning_effort: config.reasoning_effort.clone(), ..Default::default() });
        if if leads { stream.orchestrator.provider_id == id } else { team[0].provider_id == id } {
            return Ok(format!("{name} already {}", if leads { "is the orchestrator." } else { "is the main agent. Give it tasks with run_task." }));
        }
        let others: Vec<AgentChoice> = team.iter().filter(|a| a.provider_id != id).map(|a| (*a).clone()).collect();
        let beside = others.iter().map(|a| short_label(&a.provider_id)).collect::<Vec<_>>().join(", ");
        log.did(by, WorkKind::Plan, if leads { "Orchestrator" } else { "Agents" }, &if leads { format!("{name} is the orchestrator from the next step") } else { format!("{name} takes tasks") });
        let words = model_name(&pick);
        self.change_stream(|s| if leads { s.orchestrator = pick } else {
            s.agent = pick.clone();
            s.agents = Some(std::iter::once(pick).chain(others).collect());
        })?;
        Ok(if leads {
            format!("The user asked for {words} as the orchestrator. From the next step, it plans and checks this workstream and carries on from here.")
        } else {
            format!("{words} is now the main agent and can take tasks{}. Give it the next task with run_task, with the agent field set to {id}.", if beside.is_empty() { String::new() } else { format!(", beside {beside}") })
        })
    }

    fn add_tasks(&self, text: &str, by: &ProviderId, log: &WorkLog) -> Outcome<String> {
        let guarded = stream_of(&*self.room()?)?.rules.is_some();
        // A line can end with the tasks it waits for.
        let wanted: Vec<(String, String, Vec<agent_room_core::json::Num>)> = parse_tasks(text).into_iter().map(|(title, details)| {
            if !guarded {
                return (title, details, vec![]);
            }
            let (details, mut after) = split_after(&details);
            let (title, more) = split_after(&title);
            after.extend(more);
            (title, details, after)
        }).collect();
        let count = wanted.len();
        let step = log.start(by, WorkKind::Plan, &if count == 1 { wanted[0].0.clone() } else { format!("{count} tasks") });
        if count == 0 {
            step.failed("Nothing to add");
            return Ok("No tasks were found. Write one task per line as: short title | what to do and how to tell it is done.".into());
        }
        let (room, added) = self.change_stream(|stream| {
            let mut number = stream.tasks.iter().map(|t| *t.number).fold(0.0, f64::max);
            let space = MAX_TASKS.saturating_sub(stream.tasks.len());
            let before = stream.tasks.len();
            for (title, details, after) in wanted.into_iter().take(space) {
                number += 1.0;
                let mut task = WorkstreamTask { id: Uuid::new_v4().to_string(), number: number.into(), title, details, created_at: now_ms().into(), after: (!after.is_empty()).then_some(after), ..Default::default() };
                if goes_in_circles(&stream.tasks, &task) {
                    task.after = None;
                }
                stream.tasks.push(task);
            }
            stream.tasks.len() - before
        })?;
        if added > 0 { step.done("Added to the list") } else { step.failed("The list is full") }
        let short = if added < count { format!("Only {added} of {count} tasks fit. The limit is {MAX_TASKS}. To make room, set finished tasks that no longer matter to removed.\n") } else { String::new() };
        Ok(format!("{short}Current tasks:\n{}", list_tasks(room.tasks())))
    }

    /// The user wrote, so tasks the app had stopped trying may be given out again.
    fn new_chances(&self, team: &[AgentChoice]) -> Outcome<()> {
        if self.room()?.tasks().iter().any(|t| all_out(t, team)) {
            self.change_stream(|s| s.tasks.iter_mut().filter(|t| all_out(t, team)).for_each(|t| t.refused = None))?;
        }
        Ok(())
    }

    /// Notes what finished tasks were for where that is missing, because an earlier version of the app did them.
    fn settle_kinds(&self) -> Outcome<()> {
        let room = self.room()?;
        let helped: Vec<&String> = room.tasks().iter().filter(|t| t.status == TaskStatus::Done && t.kind.is_none() && only_helped(&room, &t.id)).map(|t| &t.id).collect();
        if !helped.is_empty() {
            self.change_stream(|s| s.tasks.iter_mut().filter(|t| helped.contains(&&t.id)).for_each(|t| t.kind = Some(TaskKind::Look)))?;
        }
        Ok(())
    }

    /// Notes that the orchestrator found something wrong with a finished change, which counts like a refused review.
    fn not_right(&self, task: &WorkstreamTask, why: &str, team: &[AgentChoice]) -> Outcome<Arc<Room>> {
        let guarded = stream_of(&*self.room()?)?.rules.is_some();
        let by = team.iter().find(|a| guarded && task.agent.as_ref() == Some(&a.provider_id));
        self.change_task(&task.id, |t| if let Some(by) = by { refuse(t, by, &format!("The orchestrator asked for corrections:\n{why}")) })
    }

    fn update_task(&self, args: &Fields, team: &[AgentChoice], by: &ProviderId, log: &WorkLog) -> Outcome<String> {
        let room = self.room()?;
        let task = find_task(stream_of(&room)?, args);
        let status = args.get("status").and_then(|v| v.as_str()).unwrap_or_default();
        let step = log.start(by, WorkKind::Plan, &task.map_or("Task".into(), |t| format!("{} · {}", task_name(t), t.title)));
        let words = match status {
            "todo" => "To do again",
            "done" => "Done",
            "blocked" => "Blocked",
            "removed" => "Removed",
            _ => "",
        };
        let Some(task) = task.filter(|_| !words.is_empty()) else {
            step.failed("Could not update");
            return Ok(format!("{} Current tasks:\n{}", if task.is_some() { "Use todo, done, blocked or removed as the status." } else { "There is no such task." }, list_tasks(room.tasks())));
        };
        if task.status == TaskStatus::Doing {
            step.failed("Still being worked on");
            return Ok(format!("{} is still being worked on. Wait for its report.", task_name(task)));
        }
        // Branches of finished tasks are cleared away, so this one can't be finished before its work is in.
        if status == "done" && self.made_by(&room, &task.id).any(|p| is_kept(p)) {
            step.failed("Its work is not in yet");
            return Ok(format!("{} was not set to done, because its work is kept on its own branch and is not in the project yet. Give it out again with run_task to bring it in. If the work is not wanted, set the task to removed.", task_name(task)));
        }
        if status == "done" && let Some(rules) = &stream_of(&room)?.rules {
            let changed = !self.task_changes(&task.id)?.is_empty();
            if let Some(missing) = missing_proof(rules, &check_of(&room, stream_of(&room)?), changed, task.proof.as_deref().unwrap_or_default()) {
                step.failed("No evidence");
                return Ok(format!("{} was not set to done, because {missing}. Run it with run_task, or use verify_task with a command that shows it works.", task_name(task)));
            }
        }
        let note = js_start(args.get("note").and_then(|v| v.as_str()).unwrap_or_default().trim(), 1000).to_owned();
        if status == "todo" && task.status == TaskStatus::Done && task_kind(task) == TaskKind::Build {
            self.not_right(task, &note, team)?;
        }
        let (room, ()) = self.change_stream(|stream| {
            if status == "removed" {
                stream.tasks.retain(|t| t.id != task.id);
            } else if let Some(t) = stream.tasks.iter_mut().find(|t| t.id == task.id) {
                t.status = status.into();
                t.finished_at = (status != "todo").then(|| now_ms().into());
                if !note.is_empty() {
                    t.result = Some(note);
                }
            }
        })?;
        step.done(words);
        Ok(format!("Updated. Current tasks:\n{}", list_tasks(room.tasks())))
    }

    /// Has an agent do one task, and brings its work in when it passes. Returns the report for the orchestrator.
    /// `kept` holds the task's copy between automatic retries. Without it, a copy lasts for one turn.
    pub(crate) fn run_task(&self, task: &WorkstreamTask, instructions: &str, choice: &AgentChoice, plan: &Plan, settings: &AppSettings, mut kept: Option<&mut Option<TaskCopy>>) -> Outcome<String> {
        // From here on, so that a message sent while its copy is made reaches the agent too.
        let _listening = self.engine.listen(&self.room_id);
        let before = self.room()?;
        let stream = stream_of(&before)?;
        let attempt = before.messages.iter().rev().find(|m| on_task(m, &task.id));
        let mut brief = brief_for(&before, stream, task, instructions, attempt);
        let part = duty_words(plan.rules.as_ref(), &choice.provider_id);
        // Somebody with another part steps in when the others were refused, and then builds as well.
        if !part.is_empty() && (task.refused.is_none() || part == "changing the project") {
            brief += &format!("\n\nYour part in this team is {part}.");
        }
        let known = crate::history::project_words(self.engine.store.project_notes(before.workspace_path.as_deref().unwrap_or_default()));
        if !known.is_empty() {
            brief += &format!("\n\n{known}");
        }
        self.change_task(&task.id, |t| {
            t.status = TaskStatus::Doing;
            t.agent = Some(choice.provider_id.clone());
            t.started_at = Some(t.started_at.unwrap_or(now_ms().into()));
            (t.gate, t.stopped_at, t.finished_at) = (None, None, None);
        })?;
        let reused = kept.as_mut().and_then(|slot| slot.take());
        // A copy that could not be made is made now.
        let again = reused.as_ref().is_some_and(|copy| copy.work.get().is_some());
        let copy = reused.or_else(|| plan.target.as_ref().map(|_| self.new_copy(task, plan.folder.as_deref().unwrap_or_default())));
        let result = self.do_task(task, brief, choice, plan, settings, copy.as_ref(), again);
        let refused = copy.as_ref().is_some_and(|copy| copy.refused.load(Ordering::Relaxed));
        if let Some(copy) = copy {
            match (&result, kept) {
                // The next try goes on in the same copy.
                _ if refused => self.keep_work(task, plan, &copy),
                (Ok(Worked { gate, .. }), Some(slot)) if gate.as_ref().is_none_or(|g| g.check == GateCheck::Failed || g.held == Some(true)) => *slot = Some(copy),
                (Ok(Worked { gate, .. }), _) if unreviewed(gate.as_ref()) => self.keep_work(task, plan, &copy),
                (Ok(Worked { gate: Some(_), .. }), _) => self.drop_copy(plan, &copy),
                _ => self.keep_work(task, plan, &copy),
            }
        }
        let Worked { message, error, gate, proof: more, left } = result?;
        let after = self.room()?;
        let snapshot = message.map(|m| locked(&m).clone());
        let message = snapshot.as_ref();
        let limited = message.is_some_and(|m| m.step_limit.is_some_and(|n| *n > 0.0));
        let finished = error.is_none() && !limited && left.is_none();
        let mut passed = finished && gate.as_ref().is_none_or(|g| g.check != GateCheck::Failed && g.outcome != GateOutcome::Out && g.held != Some(true));
        // The app decides whether there is enough to show, not the agent.
        let mut missing = None;
        let changed = changed_for(&after, &task.id);
        let evidence = plan.rules.as_ref().map(|rules| {
            let proof = self.collect_proof(message, gate.as_ref(), changed, more, plan);
            missing = missing_proof(&StreamRules { review: plan.review, ..rules.clone() }, &plan.check, changed, &proof).filter(|_| passed);
            proof
        });
        passed &= missing.is_none();
        let words = message.map(|m| m.content.as_str()).unwrap_or_default();
        let result = match (&error, &gate) {
            (Some(error), _) => Some(error.clone()),
            (None, _) if left.is_some() => Some(format!("Not finished. What is left: {}", left.as_deref().unwrap_or_default())),
            (None, _) if missing.is_some() => Some(format!("It is not accepted yet, because {}.", missing.unwrap_or_default())),
            (None, Some(gate)) if !passed => Some(gate.detail.clone()),
            _ => message.map(|m| js_start(&m.content, 4000).to_owned()),
        };
        // Whose work it was, when it was the work that was refused. A clash, a missing reviewer or a check that failed before
        // anybody began isn't the agent's fault.
        let blamed = plan.rules.is_some() && finished && !passed && !refused && (missing.is_some() || gate.as_ref().is_some_and(|g| match g.check {
            GateCheck::Failed => plan.baseline != Some(false),
            _ => g.held == Some(true) && !unreviewed(gate.as_ref()),
        }));
        let whose = message.and_then(|m| m.provider_id.as_ref()).and_then(|id| std::iter::once(choice).chain(&plan.agents).find(|a| a.provider_id == *id)).unwrap_or(choice);
        self.change_task(&task.id, |t| {
            if blamed {
                refuse(t, whose, result.as_deref().unwrap_or_default());
            }
            if passed && plan.changes {
                // What it was for is one thing. Work that changed nothing has built nothing.
                t.kind = Some(if changed && !only_helped(&after, &task.id) { task_kind(&WorkstreamTask { kind: task.kind.clone().or_else(|| t.kind.clone()), ..t.clone() }) } else { TaskKind::Look });
            }
            t.status = if passed { TaskStatus::Done } else if error.is_some() || refused { TaskStatus::Blocked } else { TaskStatus::Todo };
            t.cost_usd = round6(*t.cost_usd + message.and_then(|m| m.cost_usd).map_or(0.0, |n| *n)).into();
            t.gate.clone_from(&gate);
            if evidence.is_some() {
                t.proof = evidence;
            }
            t.result = result;
            t.finished_at = (passed || error.is_some()).then(|| now_ms().into());
        })?;
        let name = task_name(task);
        if let Some(error) = error {
            return Ok(format!("{name} failed: {error}\nTry again, change the task, or tell the user what is needed."));
        }
        let ids = message.and_then(|m| m.diff_proposal_ids.clone()).unwrap_or_default();
        let changes: Vec<String> = after.diff_proposals.iter().filter(|p| ids.contains(&p.id)).map(|p| format!("- {} ({})", change_label(p), p.status)).collect();
        let commands: Vec<String> = message.iter().flat_map(|m| m.steps()).filter(|s| s.kind == WorkKind::Command)
            .map(|s| format!("- {} ({})", s.command.as_ref().unwrap_or(&s.target), s.detail.as_deref().unwrap_or_default())).collect();
        let detail = gate.as_ref().map(|g| g.detail.as_str()).unwrap_or_default();
        let head = if !finished && message.is_some_and(|m| m.rereading == Some(true)) {
            format!("{name} is not finished. The agent kept asking for what it had already read, so it was stopped. Run it again with clearer instructions, give it to another agent on the team, or split it into smaller tasks.")
        } else if let Some(left) = &left {
            format!("{name} {SAYS_LEFT} {left}\nIf it can go on, run it again with what it needs. If it has to be done another way, change or split it. If only the user can help, do the other tasks first and then ask.")
        } else if !finished {
            format!("{name} is not finished. The agent used all its steps. Run it again to continue from here, or split it into smaller tasks.")
        } else if !passed {
            format!("{name} is not done. {}", missing.map_or_else(|| detail.to_owned(), |why| format!("There is not enough evidence: {why}.")))
        } else {
            format!("{name} is marked done. Check it now. If it is not right, run it again with corrections.")
        };
        let parts = [
            head,
            format!("Done by: {}", short_label(message.and_then(|m| m.provider_id.as_ref()).unwrap_or(&choice.provider_id))),
            if passed && !detail.is_empty() { format!("Check and merge: {detail}") } else { String::new() },
            format!("The agent’s report:\n{}", if words.is_empty() { "(empty)" } else { js_start(words, 6000) }),
            format!("Changes:\n{}", if changes.is_empty() { "(none)".into() } else { changes.join("\n") }),
            if commands.is_empty() { String::new() } else { format!("Commands:\n{}", commands.join("\n")) },
        ];
        Ok(parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join("\n\n"))
    }

    #[allow(clippy::too_many_arguments, reason = "everything an agent needs for a task")]
    fn do_task(&self, task: &WorkstreamTask, brief: String, choice: &AgentChoice, plan: &Plan, settings: &AppSettings, copy: Option<&TaskCopy>, again: bool) -> Outcome<Worked> {
        let folder = plan.folder.as_deref().unwrap_or_default();
        let mut effort = Effort::default();
        let worked = (|| -> Outcome<()> {
            if let Some(copy) = copy.filter(|_| !again) {
                let (work, resumed) = self.with_git(folder, || add_copy(folder, &copy.dir, &copy.branch))?;
                let root = crate::edits::real_folder(&copy.work.get_or_init(|| work).display().to_string())?;
                if resumed {
                    self.copy_changes(task, &root, |p| {
                        let kept = is_kept(p);
                        if kept {
                            (p.status, p.review_note) = (ProposalStatus::Applied, None);
                        }
                        kept
                    })?;
                }
            }
            self.check()?;
            // Another agent on the team may stand in, with the model chosen for it here.
            let others: Vec<&AgentChoice> = plan.agents.iter().filter(|a| a.provider_id != choice.provider_id).collect();
            let chosen = available(&others.iter().fold(settings.clone(), |s, a| with_choice(&s, a)), choice, "agent")?;
            let agents = |room: &Room| room.workstream.as_ref().map(|s| json!(stream_agents(s)));
            let (engine, room_id, team) = (self.engine.clone(), self.room_id.clone(), agents(&*self.room()?));
            let label = format!("{} · {}", task_name(task), task.title);
            effort = Effort::new(Some(AgentTask {
                id: task.id.clone(),
                label: label.clone(),
                brief,
                team: std::iter::once(choice).chain(others).map(|a| a.provider_id.clone()).collect(),
                reassigned: Arc::new(move || engine.room(&room_id).is_ok_and(|room| agents(&room) != team)),
            }), copy.map(TaskCopy::dir));
            self.lead(Job { agent: choice.provider_id.clone(), problem: &label, attached: "", settings: &chosen, because: None }, &mut effort)
        })();
        let (message, left) = (effort.message, effort.left);
        if let Err(error) = worked {
            if error.stopped() {
                return Err(error);
            }
            let error = error.to_string();
            // Show the reason where the agent was working.
            if let Some(message) = &message {
                {
                    let mut m = locked(message);
                    let words = format!("**The agent could not finish.** {error}");
                    m.content = if m.content.is_empty() { words } else { format!("{}\n\n{words}", m.content) };
                }
                self.update(message)?;
            }
            return Ok(Worked { message, error: Some(error), ..Default::default() });
        }
        self.check()?;
        let limited = message.as_ref().is_some_and(|m| locked(m).step_limit.is_some_and(|n| *n > 0.0));
        let mut proof = vec![];
        let gate = match &message {
            Some(message) if !limited && left.is_none() && (copy.is_some() || !plan.check.is_empty() || plan.rules.is_some()) => {
                // Another agent may have stood in, and it can't review itself either.
                let by = if plan.rules.is_some() { locked(message).provider_id.clone() } else { None }.unwrap_or_else(|| choice.provider_id.clone());
                Some(self.land(task, message, &by, plan, settings, copy, &mut proof)?)
            }
            _ => None,
        };
        Ok(Worked { message, error: None, gate, proof, left })
    }

    /// Runs the check the user chose for the workstream. It was written by the user, so it runs without asking.
    pub(crate) fn run_check(&self, folder: &str, by: &ProviderId, plan: &Plan, log: &WorkLog) -> Outcome<Ran> {
        let step = log.start(by, WorkKind::Command, &command_label(&plan.check));
        let run_id = Uuid::new_v4().to_string();
        let ran = run_command(&plan.check, folder, Duration::from_secs(15 * 60), &self.cancel, &|pipe, text| self.emit(Event::Terminal { run_id: run_id.clone(), pipe, text }))?;
        self.check()?;
        let ran = Ran { run_id: run_id.clone(), ..ran };
        self.emit(Event::TerminalDone(Arc::new(ran.clone())));
        let (words, state) = if ran.passed() { ("Passed", StepState::Done) } else { ("Failed", StepState::Failed) };
        step.end_with(&format!("{words} · exit {}", ran.exit()), state, Evidence { command: Some(js_start(&plan.check, 2000).into()), output: Some(end_of(&ran.all(), 1500)), ..Default::default() });
        Ok(ran)
    }

    /// Checks a finished task's work and, when it has its own copy, merges it if it passes.
    #[allow(clippy::too_many_arguments, reason = "everything that decides whether work goes in")]
    fn land(&self, task: &WorkstreamTask, message: &Live, by: &ProviderId, plan: &Plan, settings: &AppSettings, copy: Option<&TaskCopy>, proof: &mut Vec<Proof>) -> Outcome<TaskGate> {
        let log = self.track(message, Some(&task.id), None);
        let done = |check, outcome, detail: String| {
            self.update(message)?;
            Ok(TaskGate { check, outcome, detail, at: now_ms().into(), ..Default::default() })
        };
        let folder = plan.folder.as_deref().unwrap_or_default();
        let (Some(copy), Some(target)) = (copy, &plan.target) else {
            // Without separate copies, the work is already in the folder. The check says whether it holds up.
            if plan.check.is_empty() {
                let accepted = self.accept(task, message, by, plan, settings, folder, false, &log)?;
                proof.extend(accepted.proof);
                let work = if self.room()?.read_only_workspace { "Nothing was changed, because the project is read only." } else { "Its work is in the folder." };
                let detail = accepted.held.clone().unwrap_or_else(|| accepted.review.as_ref().map_or(work.into(), |r| format!("{} approved it.", short_label(&r.reviewer_provider))));
                return Ok(TaskGate { review: accepted.review, held: accepted.held.is_some().then_some(true), ..done(GateCheck::None, GateOutcome::In, detail)? });
            }
            let ran = self.run_check(folder, by, plan, &log)?;
            return if ran.passed() {
                let accepted = self.accept(task, message, by, plan, settings, folder, true, &log)?;
                proof.extend(accepted.proof);
                let passed = format!("The check `{}` passed in the folder.", plan.check);
                let detail = accepted.held.as_ref().map_or(passed.clone(), |why| format!("{passed} {why}"));
                Ok(TaskGate { review: accepted.review, held: accepted.held.is_some().then_some(true), ..done(GateCheck::Passed, GateOutcome::In, detail)? })
            } else {
                done(GateCheck::Failed, GateOutcome::In, format!("The check `{}` failed. The changes are already in the folder, so they need fixing.\nOutput:\n{}", plan.check, end_of(&ran.all(), 2500)))
            };
        };
        let title = format!("{}: {}", task_name(task), js_start(&task.title, 120));
        let saving = log.start(by, WorkKind::Command, "git commit");
        if !commit_all(folder, &copy.dir, &title, Some(&format!("refs/heads/{target}")))? {
            saving.done("No files changed");
            return done(GateCheck::None, GateOutcome::Empty, "The agent changed no files, so there was nothing to merge.".into());
        }
        saving.done("Saved the task’s work on its branch");
        self.check()?;
        // One task at a time brings in the latest work, runs the check and merges, so what goes in is what was checked.
        self.with_git_in_turn(folder, log.start(by, WorkKind::Command, &format!("git merge {target}")), |catching_up| {
            self.check()?;
            if let Err(reason) = merge(&copy.dir(), target, None, &format!("Bring in {target}")) {
                catching_up.failed("Clashes with work that went in first");
                self.hold_changes(task, &copy.dir(), "It clashed with work that went in first, so it was not merged.")?;
                return done(GateCheck::None, GateOutcome::Out, format!("Its work was not merged. {reason} Run it again from the latest work."));
            }
            catching_up.done(&format!("Up to date with {target}"));
            let mut check = GateCheck::None;
            if !plan.check.is_empty() {
                let ran = self.run_check(&copy.dir(), by, plan, &log)?;
                if !ran.passed() {
                    // Under the room's rules it is tried again in this copy first.
                    if plan.rules.is_none() {
                        self.hold_changes(task, &copy.dir(), "It failed its check, so it was not merged.")?;
                    }
                    return done(GateCheck::Failed, GateOutcome::Out, format!("The check `{}` failed, so its work was not merged.\nOutput:\n{}", plan.check, end_of(&ran.all(), 2500)));
                }
                check = GateCheck::Passed;
            }
            let accepted = self.accept(task, message, by, plan, settings, &copy.dir(), check == GateCheck::Passed, &log)?;
            proof.extend(accepted.proof);
            if let Some(why) = accepted.held {
                // Between automatic retries the work stays in its copy, so nothing is withdrawn yet.
                return Ok(TaskGate { review: accepted.review, held: Some(true), ..done(check, GateOutcome::Out, format!("Its work was not merged. {why}"))? });
            }
            let merging = log.start(by, WorkKind::Command, &format!("git merge {}", task_name(task)));
            if let Err(reason) = merge(folder, &copy.branch, Some(target), &format!("Merge {title}")) {
                merging.failed("Not merged");
                // It is finished work, and the reason is in the project's own folder. The next run brings it in from its branch.
                copy.refused.store(true, Ordering::Relaxed);
                return done(check, GateOutcome::Out, format!("Its work was not merged. {reason}\n{WAITS}"));
            }
            merging.done(&format!("Merged into {target}"));
            // From here on the work is in, also when the user stops the run now.
            self.bring_in(task, folder, &copy.dir(), plan.rules.is_some())?;
            if check == GateCheck::Passed {
                self.note_check(crate::terminal::head(folder), true, plan).ok();
            }
            let mut trouble = String::new();
            if plan.push {
                let sending = log.start(by, WorkKind::Command, "git push");
                match keeps_private(folder).and_then(|()| push(folder, target, &self.cancel)) {
                    Ok(()) => sending.done("On GitHub"),
                    Err(Trouble::Stopped) => trouble = " It was not sent to GitHub, because the run was stopped.".into(),
                    Err(error) => {
                        sending.failed("Could not push");
                        trouble = format!(" Pushing to GitHub failed: {error}");
                    }
                }
            }
            let passed = if check == GateCheck::Passed { format!("The check `{}` passed. ", plan.check) } else { String::new() };
            let approved = accepted.review.as_ref().filter(|r| r.verdict == Verdict::Approved).map(|r| format!("{} approved it. ", short_label(&r.reviewer_provider))).unwrap_or_default();
            let gate = TaskGate { check, outcome: GateOutcome::In, detail: format!("{passed}{approved}Merged into {target}.{trouble}"), at: now_ms().into(), review: accepted.review, ..Default::default() };
            if let Err(stopped) = self.update(message) {
                // Otherwise the task would be done a second time.
                self.finish_stopped(task, gate, proof)?;
                return Err(stopped);
            }
            Ok(gate)
        })
    }

    /// Notes that a task is done in a run that was stopped after its work went in.
    fn finish_stopped(&self, task: &WorkstreamTask, gate: TaskGate, proof: &[Proof]) -> Outcome<()> {
        let (room, ()) = self.engine.store.change(&self.room_id, |room| -> Outcome<()> {
            let task = room.workstream.as_mut().and_then(|s| s.tasks.iter_mut().find(|t| t.id == task.id));
            if let Some(t) = task {
                (t.status, t.finished_at, t.result) = (TaskStatus::Done, Some(gate.at), Some(gate.detail.clone()));
                (t.gate, t.proof) = (Some(gate), (!proof.is_empty()).then(|| proof.to_vec()));
            }
            Ok(())
        })?;
        if let Some(stream) = &room.workstream {
            self.engine.emit(&self.room_id, Event::StreamUpdated(Arc::new(stream.clone())));
        }
        Ok(())
    }

    pub(crate) fn drop_copy(&self, plan: &Plan, copy: &TaskCopy) {
        let folder = plan.folder.as_deref().unwrap_or_default();
        self.with_git(folder, || remove_copy(folder, &copy.dir, &copy.branch, false));
    }

    fn change_some(&self, wanted: impl Fn(&DiffProposal) -> bool, change: impl Fn(&mut DiffProposal)) -> Outcome<()> {
        let (_, changed) = self.change(|room| {
            room.diff_proposals.iter_mut().filter(|p| wanted(p)).map(|p| { change(p); p.clone() }).collect::<Vec<_>>()
        })?;
        for proposal in &changed {
            self.emit(Event::ChangeUpdated(shared(proposal)));
        }
        Ok(())
    }

    pub(crate) fn withdraw(&self, changes: &[DiffProposal], note: &str) -> Outcome<()> {
        self.change_some(|p| changes.iter().any(|c| c.id == p.id), |p| (p.status, p.review_note) = (ProposalStatus::Withdrawn, Some(note.into())))
    }

    /// Changes made in a copy are in the project once merged, so they can be reverted there. The copy is about to go. Under
    /// the room's rules one copy lasts for several tries, so what an earlier one took back is in as well.
    fn bring_in(&self, task: &WorkstreamTask, folder: &str, copy: &str, all_tries: bool) -> Outcome<()> {
        let (root, copy) = (crate::edits::real_folder(folder)?, crate::edits::real_folder(copy)?);
        self.copy_changes(task, &copy, |p| {
            if all_tries && p.status == ProposalStatus::Withdrawn {
                (p.status, p.review_note) = (ProposalStatus::Applied, None);
            }
            let moves = !all_tries || p.status == ProposalStatus::Applied;
            if moves {
                (p.workspace_root, p.source_folder) = (Some(root.clone()), Some(folder.into()));
            }
            moves
        })
    }

    /// Changes the task made in its copy, in this run or in one that was stopped. Also works for a run that has ended.
    fn copy_changes(&self, task: &WorkstreamTask, copy_root: &str, change: impl Fn(&mut DiffProposal) -> bool) -> Outcome<()> {
        let (_, changed) = self.engine.store.change(&self.room_id, |room| -> Outcome<Vec<DiffProposal>> {
            let ids: HashSet<&String> = room.messages.iter().filter(|m| about_task(m, &task.id)).flat_map(|m| m.diff_proposal_ids.iter().flatten()).collect();
            let of_copy = room.diff_proposals.iter_mut().filter(|p| ids.contains(&p.id) && p.workspace_root.as_deref() == Some(copy_root));
            Ok(of_copy.filter_map(|p| change(p).then(|| p.clone())).collect())
        })?;
        for proposal in &changed {
            self.engine.emit(&self.room_id, Event::ChangeUpdated(shared(proposal)));
        }
        Ok(())
    }

    /// Changes made in a copy that did not go in aren't in the project. Changes says so.
    fn hold_changes(&self, task: &WorkstreamTask, copy: &str, note: &str) -> Outcome<()> {
        self.copy_changes(task, &crate::edits::real_folder(copy)?, |p| {
            let was_in = p.status == ProposalStatus::Applied;
            if was_in {
                (p.status, p.review_note) = (ProposalStatus::Withdrawn, Some(note.into()));
            }
            was_in
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_tasks_however_a_model_lists_them() {
        let text = "1. First | do it | well\n- **Bold** | x\n\nTASK-3: Third\n• Fourth\n2) Fifth |\n * Sixth\nPlain | y";
        let tasks = parse_tasks(text);
        assert_eq!(tasks.iter().map(|t| t.0.as_str()).collect::<Vec<_>>(), ["First", "Bold", "Third", "Fourth", "Fifth", "Sixth", "Plain"]);
        assert_eq!((tasks[0].1.as_str(), tasks[4].1.as_str()), ("do it | well", ""));
        assert!(parse_tasks(" \n|x\n").is_empty());
    }

    #[test]
    fn reads_how_a_run_ends() {
        assert_eq!(split_ending("All done.\n`<<<RUN_ENDS: Goal met>>>`"), ("All done.".into(), Some(Ending::GoalMet)));
        assert_eq!(split_ending("<<<RUN_ENDS: needs user (which?)>>> then <<<RUN_ENDS:user asked>>>").1, Some(Ending::UserAsked));
        assert_eq!(split_ending("Text <<<RUN_ENDS: odd>>>"), ("Text".into(), None));
        assert_eq!(split_ending("Nothing"), ("Nothing".into(), None));
    }
}
