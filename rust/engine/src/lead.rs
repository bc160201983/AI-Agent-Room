//! One agent working in steps: it reads, changes files, runs commands and asks teammates, until it has an answer.
//! Mirrors the lead loop of `electron/orchestrator/orchestratorEngine.ts`.

use crate::attachments::images_for;
use crate::carry::Thread;
use crate::costs::round6;
use crate::edits::{self, About, Versions, create_change, is_change_tool, prepare};
use crate::engine::command_label;
use crate::events::Event;
use crate::files::{names_private, starts_programs};
use crate::history::{HALVES, HelpNeeded, Talk, add_words, bullets, clean_history, context_limit, escalation_packet, news, room_history, shortened_note, talk_shortened, too_long};
use crate::inspect::{ReadRanges, inspect};
use crate::picture_tool::{TAKE_PICTURE, picture_tool};
use crate::reviews::{put_change, shared};
use crate::router::{Prompt, Route, Seen, enabled, ordered_team};
use crate::run::{Again, Evidence, Live, Patience, Run, Step, WorkLog, Writing, locked, with_time_limit};
use crate::team::pending;
use crate::terminal::{Ran, run_command};
use crate::tools::TOOLS;
use crate::trouble::{Outcome, Trouble, fail, pattern};
use agent_room_agents::{Fields, Known, Tool, Turn, is_file_tool};
use agent_room_core::autonomy::{decided, runs_without_asking};
use agent_room_core::catalog::{meta, short_label};
use agent_room_core::changes::{ChangeKind, change_kind, change_label, current_path, files_after};
use agent_room_core::context::{active_messages, js_end, js_start, memory_for_prompt};
use agent_room_core::ledger::Purpose;
use agent_room_core::model::*;
use agent_room_core::rooms::now_ms;
use agent_room_core::rules::command_limits;
use agent_room_core::work::{AWAITING_APPROVAL, Phase};
use agent_room_core::workstream::{DECIDES, stream_at_once};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

/// Said on a change to a file that the agents' programs or Git start by themselves.
const STARTS: &str = "This file can start programs by itself, so it waits for your approval.";

/// An agent that keeps asking for what it already read is warned once. After this many more such requests it answers
/// with what it has, so a workstream's orchestrator can move on. One agent spent 23 steps this way.
const REREAD_WARNING: usize = 4;
const REREADS_AFTER_WARNING: usize = 4;
const LAST_STEP: &str = "This is the last step for this message, so tools are closed. Give your answer now: what is done, how it was checked, and exactly what is left to do.";
const REREAD_STOP: &str = "You kept asking for what you had already read, so tools are closed. Give your answer now: what is done, how it was checked, and exactly what is left to do.";

/// Where an agent works: the room's folder, or a task's own copy of it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Place {
    pub folder: Option<String>,
    pub read_only: bool,
    /// A task's own copy, which is always writable.
    pub copy: bool,
}

impl Place {
    pub fn of(room: &Room) -> Self {
        Place { folder: room.workspace_path.clone(), read_only: room.read_only_workspace, copy: false }
    }

    pub(crate) fn writable(&self) -> Option<&str> {
        self.folder.as_deref().filter(|_| !self.read_only)
    }
}

/// Which rules an agent gets with its instructions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rules {
    None,
    Lead,
    Task,
}

/// One task for an agent, with the agents that may answer for it.
#[derive(Clone)]
pub struct AgentTask {
    pub id: String,
    pub label: String,
    pub brief: String,
    pub team: Vec<ProviderId>,
    /// What the task is for, when that limits how many commands may run in a row without a change.
    pub kind: Option<TaskKind>,
    /// Whether the user picked other agents since.
    pub reassigned: Arc<dyn Fn() -> bool + Send + Sync>,
}

/// Commands the user declined in this turn, and how long the agent waited for the user or a reviewer.
#[derive(Default)]
pub struct Asked {
    declined: HashSet<String>,
    paused_ms: f64,
    /// Pictures it had taken.
    pub(crate) pictures: usize,
}

/// What one message has used and done so far. Handing over to another agent continues the same turn.
#[derive(Default)]
pub struct Effort {
    handoffs: usize,
    steps: usize,
    started: f64,
    /// Set again by each change or passing command, along with the time that didn't count since then.
    progress_at: f64,
    asked: Asked,
    attempts: HashMap<String, usize>,
    /// What the agent has read since its last change or command, how often it asked again for something it already had,
    /// the count when it was warned about that, and whether it is stopped for it.
    read: ReadRanges,
    repeats: usize,
    warned_at: Option<usize>,
    rereading: bool,
    changes: HashSet<String>,
    /// How often it was told that it has worked on its task for long.
    told_long: usize,
    /// Commands since its last change, the step in which no more ran, and how the project was before the first of them.
    ran: usize,
    over_at: usize,
    then: Option<Vec<(String, Option<(u64, std::time::SystemTime)>)>>,
    /// Set when a workstream gave this agent one task.
    pub task: Option<AgentTask>,
    /// What the agent says is left of its task, when it is not finished.
    pub left: Option<String>,
    /// The user's messages this agent has read. In a workstream each agent at work reads every one.
    heard: HashSet<String>,
    /// A task's own copy of the project. The agent reads, edits and runs commands there.
    pub copy: Option<String>,
    pub message: Option<Live>,
}

impl Effort {
    pub fn new(task: Option<AgentTask>, copy: Option<String>) -> Self {
        let now = now_ms();
        Effort { started: now, progress_at: now, task, copy, ..Default::default() }
    }

    /// A change or a command can change what is on disk, so reading again after one is new work.
    fn changed_disk(&mut self) {
        self.attempts.clear();
        self.read.clear();
        self.repeats = 0;
        self.warned_at = None;
    }

    /// What an agent hears instead of a result when it only runs one command after the other. Testing never ends by itself.
    fn only_runs(&mut self, folder: Option<&str>) -> Option<(String, String)> {
        let kind = self.task.as_ref()?.kind.as_ref()?;
        let (_, most) = command_limits(kind);
        let state = || folder.and_then(crate::terminal::state_of);
        if self.ran == 0 {
            self.then = state();
        }
        // The last few come in a reply after the one in which it heard that it is over.
        let last_ones = self.ran > most && self.ran <= most + LAST_COMMANDS && self.steps > self.over_at;
        if self.ran < most || last_ones {
            return None;
        }
        // Commands can change the project as well. Without Git nobody knows, so then it only hears about it.
        let now = state();
        if self.then.is_none() || now != self.then {
            (self.ran, self.then) = (0, now);
            return None;
        }
        let what = if *kind == TaskKind::Look {
            "Write your report now: what you found, what is still open, and what has to change in which file."
        } else {
            "If you know what to change, change it now with the edit tools. After that, commands run again. Otherwise write your report now: what works, what is still open, and what has to change in which file."
        };
        let mut words = format!("Not run. The last {most} commands changed nothing in the project that Git knows about, so that has to be enough testing. {what}");
        if self.ran == most {
            (self.ran, self.over_at) = (most + 1, self.steps);
            words += &format!(" If something you started still runs, {LAST_COMMANDS} more commands can end it or read its result.");
        }
        Some((format!("Not run: {most} commands without a change"), words))
    }

    /// Counts a command that ran, and says when it is time to stop.
    fn count_command(&mut self, folder: Option<&str>) -> Option<String> {
        let kind = self.task.as_ref()?.kind.as_ref()?;
        let (many, most) = command_limits(kind);
        self.ran += 1;
        if self.ran != many {
            return None;
        }
        if self.then.is_some() && folder.and_then(crate::terminal::state_of) != self.then {
            self.ran = 0;
            return None;
        }
        let what = if *kind == TaskKind::Look { "As soon as the question is answered, write your report." } else { "If you know what to change, change it now. If it works, write your report." };
        let (since, then) = if self.then.is_some() { ("in a row that changed nothing in the project", format!(" After {most} no more commands run until something has changed.")) } else { ("in a row without an edit", String::new()) };
        Some(format!("\n\n[{many} commands {since}. {what}{then}]"))
    }

    fn place(&self, room: &Room) -> Place {
        match &self.copy {
            Some(copy) => Place { folder: Some(copy.clone()), read_only: false, copy: true },
            None => Place::of(room),
        }
    }
}

/// Commands an agent has left after the limit, to end what it started or to read a result.
const LAST_COMMANDS: usize = 3;

/// What an agent hears after every half hour on one task. Someone who tests everything there is doesn't notice the time.
fn long_words(minutes: f64, told: &mut usize) -> Option<String> {
    let due = (minutes / 30.0) as usize;
    (due > *told).then(|| {
        *told = due;
        format!("\n\n[You have worked on this task for {} minutes. If the change is made or the question is answered, stop testing and write your report now. If not, say in it what is left. Start no more long runs the task can do without.]", minutes as usize)
    })
}

/// What starts an agent's work on a message.
pub struct Job<'a> {
    pub agent: ProviderId,
    pub problem: &'a str,
    pub attached: &'a str,
    pub settings: &'a AppSettings,
    pub because: Option<Escalation>,
}

pub enum CommandOutcome {
    Skipped,
    Declined,
    Ran(Ran),
}

/// Whether a change goes to the project's files right away.
enum Write {
    Never,
    /// A reviewer approved it. When it can't be written, it waits for the user.
    May,
    /// A workstream's changes. When one can't be written, the agent hears about it.
    Must,
}

/// What became of a change.
enum Settled {
    Put { proposal: Box<DiffProposal>, known: bool },
    /// The user had answered an earlier version already.
    Answered { report: String, detail: String, kept: Option<String> },
}

/// A change from the current reply, with the answers it still owes.
struct Held {
    proposal: DiffProposal,
    /// The place of each answer in the conversation, and the step it belongs to.
    answers: Vec<(usize, Step)>,
}

fn arg<'a>(args: &'a Fields, name: &str) -> &'a str {
    args.get(name).and_then(|v| v.as_str()).unwrap_or_default()
}

/// What the app itself knows about a run, for when its older steps are shortened: the files the agent changed, and what
/// its plan still has open.
fn where_it_stands(room: &Room, effort: &Effort, message: &RoomMessage) -> String {
    let changed: Vec<String> = room.diff_proposals.iter().filter(|p| effort.changes.contains(&p.id)).map(|p| format!("{} ({})", change_label(p), p.status)).collect();
    let open: Vec<String> = message.plans().last().into_iter().flat_map(|p| &p.steps).filter(|s| !matches!(s.status, PlanStatus::Completed | PlanStatus::Cancelled)).map(|s| s.text.clone()).collect();
    let part = |title: &str, items: Vec<String>| (!items.is_empty()).then(|| format!("{title}\n{}", bullets(&items)));
    [part("Files you changed so far:", changed), part("Still open in your plan:", open)].into_iter().flatten().collect::<Vec<_>>().join("\n\n")
}

const TASK_DONE: &str = "<<<TASK: done>>>";
const TASK_OPEN: &str = "<<<TASK: not done: what is left and why>>>";

/// Takes the line that says whether a task is finished out of a report. The second part is what is left, when it isn't.
pub(crate) fn split_finished(text: &str) -> (String, Option<String>) {
    pattern!(LINE, r"(?is)[ \t]*`*<<<\s*TASK\s*:(.{0,3000}?)>>>`*");
    pattern!(OPEN, r"(?is)^\s*(?:not (?:yet )?(?:done|finished)|unfinished|incomplete|partly done)\b[\s:.,-]*(.*)$");
    let left = LINE.captures_iter(text).last().and_then(|found| OPEN.captures(&found[1]).map(|open| open[1].trim().to_owned()));
    let words = LINE.replace_all(text, "").trim().to_owned();
    (words, left.map(|why| if why.is_empty() { "it did not say what is left".into() } else { why }))
}

/// The words agents use when they don't get further.
fn says_stuck(text: &str) -> bool {
    pattern!(STUCK, r"(?i)\b(i am stuck|i'm stuck|unable to resolve|cannot figure out|need a second opinion|need help from another model)\b");
    STUCK.is_match(text)
}

pub(crate) fn backup(settings: &AppSettings, exclude: &ProviderId, roles: &[AgentRole]) -> Option<ProviderId> {
    let team: Vec<_> = ordered_team(settings).into_iter().filter(|p| p.id != *exclude).collect();
    roles.iter().find_map(|role| team.iter().find(|p| p.role == *role)).or(team.first()).map(|p| p.id.clone())
}

fn add_cost(message: &mut RoomMessage, cost: f64) {
    message.cost_usd = Some(round6(message.cost_usd.map_or(0.0, |n| *n) + cost).into());
}

/// What the user wrote while the agent worked, as the agent reads it.
fn notes_text(notes: &[Note]) -> String {
    format!(
        "{} Take it into account from here on:\n\n{}",
        if notes.len() > 1 { "While you were working, the user sent these messages." } else { "While you were working, the user sent this message." },
        notes.iter().map(|n| n.text.trim()).collect::<Vec<_>>().join("\n\n")
    )
}

fn remember_tool() -> Tool {
    Tool {
        name: "remember_for_project".into(),
        description: "Remember one lasting fact about this project for every room and agent, such as how it is built, a rule, or something that never works. Not for what you are doing right now.".into(),
        parameters: serde_json::json!({ "type": "object", "properties": { "note": { "type": "string", "description": "One short sentence" } }, "required": ["note"] }),
    }
}

impl Run {
    pub fn system_prompt(&self, room: &Room, place: &Place, config: &ProviderConfig, settings: &AppSettings, rules: Rules) -> String {
        let label = meta(&config.id).map_or(config.id.as_str(), |m| m.label);
        let mut parts = vec![format!(
            "You are {label} acting as **{}** inside AI Agent Room.{}",
            config.role.as_str().to_uppercase(),
            if rules == Rules::Task { " The role says what you are best at. It does not limit what you may do for your task." } else { "" }
        )];
        if let Some(own) = config.custom_prompt.as_deref().filter(|p| !p.is_empty()) {
            parts.push(format!("Custom instructions: {own}"));
        }
        parts.push("=== SHARED ROOM MEMORY (CLEAN STATE) ===".into());
        parts.push(memory_for_prompt(&room.memory));
        if rules != Rules::Task {
            let known = crate::history::project_words(self.engine.store.project_notes(room.workspace_path.as_deref().unwrap_or_default()));
            if !known.is_empty() {
                parts.push(known);
            }
            // The orchestrator is switched off, but its tasks and evidence stay known.
            if let Some(stream) = room.put_away.as_ref().filter(|s| !s.tasks.is_empty()) {
                parts.push(format!("=== TASKS IN THIS ROOM ===\n{}", crate::stream::list_tasks(&stream.tasks)));
            }
            let teammates: Vec<String> = ordered_team(settings).into_iter().filter(|p| p.id != config.id)
                .map(|p| format!("- {} ({}, role: {}, model: {})", p.id, short_label(&p.id), p.role, p.model)).collect();
            parts.push("=== TEAMMATES IN THIS ROOM ===".into());
            parts.push(if teammates.is_empty() { "No other models currently enabled.".into() } else { teammates.join("\n") });
        }
        parts.push("=== WORKSPACE ===".into());
        parts.push(match &place.folder {
            Some(folder) => format!("Attached workspace: {folder}{}", if place.read_only {
                " [READ-ONLY LOCKED: NEVER attempt to write/modify files; provide exact code patches in your reply instead]"
            } else { "" }),
            None => "No local workspace folder attached.".into(),
        });
        let undecided: Vec<_> = if room.workstream.is_some() { vec![] } else { room.diff_proposals.iter().filter(|p| p.status == ProposalStatus::Pending).take(12).collect() };
        if !undecided.is_empty() {
            parts.push("=== CHANGES WAITING FOR THE USER ===".into());
            parts.push("These are proposed but not on disk. Do not propose the same change again.".into());
            for change in undecided {
                let kind = match change_kind(change) {
                    ChangeKind::Create => "create",
                    ChangeKind::Edit => "edit",
                    ChangeKind::Delete => "delete",
                    ChangeKind::Rename => "rename",
                };
                parts.push(format!("- {} ({kind}, by {}): {}", change_label(change), change.proposed_by, js_start(change.explanation.split('\n').next().unwrap_or_default(), 160)));
            }
        }
        if rules == Rules::None {
            return parts.join("\n");
        }
        let on_pc = config.mode == ConnectionMode::Cli && place.folder.is_some();
        let editing = if place.read_only {
            let unseen = if on_pc { format!(" {ONLY_THE_USER_KNOWS}") } else { String::new() };
            "4. Workspace is READ-ONLY: do NOT edit files or run mutating commands; inspect relevant files only and present exact targeted diagnosis & patch recommendations.".to_owned() + &unseen
        } else {
            // The command-line programs' own tools are off so every change goes through the room. Agents took that for a read-only project.
            let cli = if on_pc {
                " Your CLI’s own edit and shell tools are off on purpose, so it may say it is in plan or read-only mode. That does not apply here: the project is writable through these room tools, and `run_command` runs commands. Never stop or block a task because of plan mode, read-only mode or your role. Git and GitHub’s program `gh` work through `run_command`, with the user’s sign-in. A shell of your own may have no network and no sign-in, so never conclude from it that one is missing or signed out."
            } else { "" };
            format!("4. Change files with `edit_file` for part of a file, `propose_file_edit` for a new file or a full rewrite, `rename_file` and `delete_file`. Read a file before you change it. Keep each change small, and do not use commands to edit files.{cli}")
        };
        if rules == Rules::Task {
            parts.extend([
                "=== RULES ===".into(),
                "1. Do only the task you were given. Say so if you notice something else that needs work, but leave it.".into(),
                "2. Read the related code first and follow how the project already does things. Each step takes time, so ask for everything you need at once: several reads and searches in one step, and whole functions rather than small slices. What you read stays in this conversation, so never read it again unless a note here says earlier steps were shortened.".into(),
                "3. Respect every PINNED INVARIANT and NEVER repeat any DEAD-END already tried.".into(),
                editing,
                "5. Check your work, for example by running the tests, when you can. Never say something works if you did not check it.".to_owned() + if room.workstream.as_ref().is_some_and(|s| s.rules.is_some()) {
                    " Tests and scripts that only measure have to give a right answer, not to be perfect. Try a small sample before a long run: a command is stopped after 15 minutes."
                } else { "" },
                "6. Finish with a short report: what you changed, how you checked it, and anything that is not done or still uncertain.".to_owned() + &if room.workstream.as_ref().is_some_and(|s| s.rules.is_some()) {
                    format!(" End it with a line of its own that says whether the task is finished, so {TASK_DONE} or {TASK_OPEN}. The user does not see that line.")
                } else { String::new() },
            ]);
        } else {
            parts.extend([
                "=== COLLABORATION RULES ===".into(),
                format!("1. Focus limit: after {} steps or {}s without a change or a passing command, the team is called in. If you are stuck, call `consult_model` or `record_dead_end` instead of spinning.",
                    *settings.max_lead_steps_before_collaborate, *settings.max_lead_seconds_before_collaborate),
                "2. Follow the evidence across the entire project. Read related code, tests and documentation together with read_project when useful.".into(),
                "3. Respect every PINNED INVARIANT and NEVER repeat any DEAD-END already tried.".into(),
                editing,
                format!("5. You have {} steps for this message. Use them to finish the job: make the changes, check them, then give a short summary of what is done and what is not.", *settings.max_tool_steps),
            ]);
        }
        parts.join("\n")
    }

    /// While an agent works in steps, messages from the user can reach it between steps.
    pub(crate) fn lead(&self, job: Job, effort: &mut Effort) -> Outcome<()> {
        let _listening = self.engine.listen(&self.room_id);
        self.lead_loop(job, effort)
    }

    fn lead_loop(&self, job: Job, effort: &mut Effort) -> Outcome<()> {
        let Job { agent: mut active, problem, attached, settings, because } = job;
        let task = effort.task.clone();
        let mut room = self.room()?;
        let mut unproductive = 0;
        let mut collaborated = effort.handoffs > 0;
        let mut tried: Vec<String> = Vec::new();
        let mut evidence = String::new();
        // A task waits out a plan limit or an outage, so its work so far isn't lost.
        let mut patience = task.as_ref().map(|_| Patience::default());
        // An agent working on one task gets its instructions, not the whole conversation.
        let mut talk = Talk::new(match &task {
            Some(task) => vec![Turn::user(&task.brief)],
            None => room_history(&room, *settings.context_budget_tokens, attached),
        });
        // An agent's instructions stay word for word the same through the run, because a provider's cache only serves what
        // is the same from the start. What changes meanwhile is told once, where the conversation has got to.
        let words: RefCell<HashMap<ProviderId, (Place, String)>> = RefCell::default();
        // The room as it was when the work began, for an agent that knows a part of it.
        let start = room.clone();
        let mut told = room.memory.clone();
        let mut undecided: HashSet<String> = HashSet::new();
        let config = &settings.providers[&active];
        let message = RoomMessage {
            id: Uuid::new_v4().to_string(),
            role: MessageRole::Assistant,
            provider_id: Some(active.clone()),
            model: Some(config.model.clone()),
            mode: Some(config.mode.clone()),
            agent_role: Some(config.role.clone()),
            timestamp: now_ms().into(),
            consultations: Some(vec![]),
            diff_proposal_ids: Some(vec![]),
            is_auto_escalation: because,
            workstream: task.as_ref().map(|t| WrittenBy { by: StreamPart::Agent, task_id: Some(t.id.clone()), label: Some(t.label.clone()), ..Default::default() }),
            tokens: Some(Tokens::default()),
            cost_usd: Some(0.0.into()),
            ..Default::default()
        };
        let message_id = message.id.clone();
        self.append(message.clone())?;
        let message: Live = Arc::new(message.into());
        let thread = Thread::new(&start, &task.as_ref().map_or("room".into(), |task| format!("task/{}", task.id)), &message_id, &talk);
        let knows: Vec<String> = if task.is_some() { vec![] } else { active_messages(&start).0.iter().map(|m| m.id.clone()).collect() };
        // What an agent hears that worked on this before.
        let instead = |agent: &ProviderId, known: &Known| match &task {
            Some(task) => {
                let changed = self.changed_since(start.workspace_path.as_deref(), known.at);
                Some(vec![Turn::user(format!("[You worked on this task before. What you did and read is above in this conversation. {changed} This is where it stands now.]\n\n{}", task.brief))])
            }
            None => self.since_then(&start, agent, known, |missed| clean_history(missed, *settings.context_budget_tokens, attached)),
        };
        effort.message = Some(message.clone());
        let log = self.track(&message, task.as_ref().map(|t| t.id.as_str()), None);

        // The last step is for the answer, so tools need at least one step before it.
        let most = (*settings.max_tool_steps as usize).max(2);
        let lead_steps = (*settings.max_lead_steps_before_collaborate as usize).max(1);
        let lead_ms = (*settings.max_lead_seconds_before_collaborate * 1000.0).max(0.0);
        let handoffs = *settings.max_handoffs_per_turn as usize;
        // The orchestrator decides what happens when a workstream's agent is stuck.
        let has_teammates = task.is_none() && effort.handoffs < handoffs && ordered_team(settings).iter().any(|p| p.id != active);
        let help = |lead: &ProviderId, reason: &str, tried: &[String], evidence: &str| self.call_the_team(&message, lead, problem, reason, tried, evidence, settings, true);

        // An agent can take less than the app thinks. Then the conversation is halved instead of giving up.
        let (mut halved, mut refused) = (0, false);
        while effort.steps < most {
            effort.steps += 1;
            let step = effort.steps;
            self.check()?;
            self.read_notes(effort, &mut talk, &message)?;
            // Time spent writing, or waiting for the user or a reviewer, doesn't count against the lead. Real progress
            // starts the count again, so long work isn't mistaken for being stuck.
            let elapsed = now_ms() - effort.progress_at - effort.asked.paused_ms;
            self.status(match &task {
                Some(task) => format!("{} · {} · step {step}/{most}", task.label.split(" · ").next().unwrap_or_default(), short_label(&active)),
                None => format!("{} ({}) · step {step}/{most}", short_label(&active), settings.providers[&active].role),
            });
            room = self.room()?;
            let news = news(&told, &room, &effort.changes, &undecided);
            if !news.is_empty() {
                add_words(&mut talk.turns, &news, false);
            }
            told = room.memory.clone();
            undecided = room.diff_proposals.iter().filter(|p| p.status == ProposalStatus::Pending && effort.changes.contains(&p.id)).map(|p| p.id.clone()).collect();
            let place = effort.place(&room);
            // Tasks of an orchestrator that keeps the app's rules.
            let guarded = task.is_some() && room.workstream.as_ref().is_some_and(|s| s.rules.is_some());
            let tools: Vec<Tool> = TOOLS.iter()
                .filter(|t| place.writable().is_some() || (t.name != "run_command" && !is_change_tool(&t.name)))
                .filter(|t| task.is_none() || !["consult_model", "request_handoff", "update_memory"].contains(&t.name.as_str()))
                .cloned().chain(place.folder.is_some().then(remember_tool)).chain((guarded && place.writable().is_some()).then(|| picture_tool(false))).collect();
            // A conversation that has grown too long is shortened, so the work carries on instead of stopping.
            let limit = if std::mem::take(&mut refused) { talk.size() / 2 } else { context_limit(&active) };
            if talk.size() > limit {
                let before = talk.size();
                let made = talk.make_room(limit, &where_it_stands(&room, effort, &locked(&message)));
                if made.any() {
                    self.shortened(talk_shortened(&active, task.as_ref().map(|t| t.id.clone()), before, &talk, limit, made));
                    // What it read is no longer in the conversation, so reading it again is not a repeat.
                    effort.changed_disk();
                    log.did(&active, WorkKind::Memory, "Conversation history", &shortened_note(made));
                }
            }
            // Finish with an answer while there is still room for one, instead of stopping without a word.
            let last = step >= most || effort.rereading;
            let time = (has_teammates && !collaborated && lead_ms > 0.0).then(|| Duration::from_millis((lead_ms - elapsed).max(1000.0) as u64));
            let images = images_for(&self.engine.store, room.messages.iter())?;
            let rules = if task.is_some() { Rules::Task } else { Rules::Lead };
            let ending = if !last { "" } else if effort.rereading { REREAD_STOP } else { LAST_STEP };
            let writing = Writing::default();
            let route = Route { message_id: Some(message_id.clone()), phase: Some(Phase::Answer), only: task.as_ref().map(|t| t.team.clone()), purpose: if task.is_some() { Purpose::Task } else { Purpose::Answer }, ..Default::default() };
            let ask = || with_time_limit(&self.cancel, time, &writing, |cancel| {
                let seen = Seen { log: Some(&log), plans: true, writing: Some(&writing), cancel: Some(cancel) };
                self.call(&active, settings, &route, &seen, &|config| Prompt {
                    sealed: None,
                    system: {
                        let mut words = words.borrow_mut();
                        match words.get(&config.id) {
                            Some((at, words)) if *at == place => words.clone(),
                            _ => {
                                let new = self.system_prompt(&room, &place, config, settings, rules);
                                words.insert(config.id.clone(), (place.clone(), new.clone()));
                                new
                            }
                        }
                    },
                    carry: self.carry(&thread, config, knows.clone(), |known| instead(&config.id, known)),
                    closing: ending.into(),
                    messages: talk.turns.clone(),
                    images: images.clone(),
                    tools: if last { vec![] } else { tools.clone() },
                    closed_tools: tools.clone(),
                    folder: place.folder.clone(),
                    read_only: place.read_only,
                })
            });
            let answered = loop {
                match (ask(), &mut patience, &task) {
                    (Err(error), ..) if too_long(&error) && halved < HALVES => break Err(error),
                    (Err(error), Some(patience), Some(task)) if !error.stopped() => {
                        if patience.after(self, &error, &active, || Ok(log.clone()), || (task.reassigned)())? != Again::Yes {
                            return Err(error);
                        }
                    }
                    (result, ..) => break Ok(result?),
                }
            };
            let Ok(answered) = answered else {
                // Nothing was answered, so it isn't a step.
                halved += 1;
                refused = true;
                effort.steps -= 1;
                continue;
            };
            halved = 0;
            if let Some(patience) = &mut patience {
                patience.answered();
            }
            effort.asked.paused_ms += writing.total().as_millis() as f64;
            self.check()?;
            let Some(answer) = answered else {
                let reason = format!("Time-box reached ({}s without solution)", *settings.max_lead_seconds_before_collaborate);
                return help(&active, &reason, &tried, &evidence);
            };
            active = answer.provider;
            let reply = answer.reply;
            {
                let mut m = locked(&message);
                m.provider_id = Some(active.clone());
                m.model = Some(answer.model);
                m.mode = Some(answer.mode);
                m.agent_role = Some(settings.providers[&active].role.clone());
                if m.is_fallback.is_none() {
                    m.is_fallback = answer.fallback_from;
                }
                let tokens = m.tokens.get_or_insert_default();
                tokens.input += (reply.input_tokens as f64).into();
                tokens.output += (reply.output_tokens as f64).into();
                add_cost(&mut m, answer.cost_usd);
                m.duration_ms = Some((now_ms() - effort.started).into());
            }
            let calls = if last { vec![] } else { reply.tool_calls.clone() };
            if calls.is_empty() && says_stuck(&reply.text) && has_teammates && !collaborated && effort.handoffs < handoffs {
                effort.handoffs += 1;
                locked(&message).content.clone_from(&reply.text);
                self.update(&message)?;
                tried.push(js_start(&reply.text, 400).into());
                return help(&active, "Lead model signaled it is stuck", &tried, &evidence);
            }
            if calls.is_empty() {
                let mut reply = reply;
                if task.is_some() {
                    (reply.text, effort.left) = split_finished(&reply.text);
                }
                {
                    let mut m = locked(&message);
                    m.content = if reply.text.is_empty() && last { "I used all the steps for this message. Check the changes above, then ask me to continue.".into() } else { reply.text };
                    if last {
                        m.step_limit = Some((step as f64).into());
                        m.rereading = effort.rereading.then_some(true);
                    }
                    m.duration_ms = Some((now_ms() - effort.started).into());
                }
                self.finished(&thread, &active, knows.iter().chain([&message_id]).cloned().collect());
                self.update(&message)?;
                return Ok(());
            }

            talk.turns.push(Turn { tool_calls: calls.clone(), ..Turn::reply(&reply) });
            if !reply.text.is_empty() {
                {
                    let mut m = locked(&message);
                    m.content = if m.content.is_empty() { reply.text } else { format!("{}\n\n{}", m.content, reply.text) };
                }
                self.update(&message)?;
            }
            let mut handoff: Option<(ProviderId, String, String)> = None;
            let (mut made_progress, mut consulted, mut declined) = (false, false, false);
            // Several edits to one file are reviewed and shown together.
            let mut held: Vec<Held> = Vec::new();
            for call in &calls {
                self.check()?;
                room = self.room()?;
                let args = &call.arguments;
                if let Some(error) = &call.error {
                    if is_change_tool(&call.name) || call.name == "run_command" {
                        let kind = if call.name == "run_command" { WorkKind::Command } else { WorkKind::Edit };
                        let target = Some(arg(args, "path")).filter(|p| !p.is_empty()).unwrap_or("Incomplete request");
                        log.start(&active, kind, target).failed("Cut off before it was complete");
                    }
                    talk.turns.push(Turn::result(call, error));
                } else if is_file_tool(&call.name) {
                    let key = call.name.clone() + &serde_json::to_string(args).unwrap_or_default();
                    let visits = effort.attempts.entry(key).or_default();
                    *visits += 1;
                    let visits = *visits;
                    let lines = ReadRanges::of(call);
                    let repeated = if visits > 1 { Some(None) } else {
                        lines.as_ref().filter(|r| effort.read.has(r)).map(|r| Some(format!(
                            "You already read lines {}–{} of {} for this. That text is above in this conversation, so use it instead of reading it again.", r.first, r.last, r.path)))
                    };
                    effort.repeats += usize::from(repeated.is_some());
                    let fresh = repeated.is_none();
                    let waiting = waiting(&held, &room, effort);
                    let mut shown = None;
                    let content = inspect(self, effort.place(&room).folder.as_deref(), &active, call, Some(&log), repeated, &waiting, &mut shown)?;
                    // Only lines it really got count as read: not an error, and not an excerpt cut short.
                    let got = !content.ends_with("...[truncated]") && !["Workspace error", "No workspace", "You deleted"].iter().any(|e| content.starts_with(e));
                    if let Some(lines) = lines.filter(|_| fresh && got) {
                        effort.read.add(lines);
                    }
                    let about = ["path", "query", "directory"].into_iter().map(|name| arg(args, name)).find(|v| !v.is_empty()).unwrap_or(".");
                    tried.push(format!("{} {about}", call.name));
                    if visits == 1 {
                        evidence = js_start(&content, 2400).into();
                    }
                    talk.turns.push(Turn { image: shown, ..Turn::result(call, content) });
                } else if task.is_some() && !tools.iter().any(|t| t.name == call.name) {
                    talk.turns.push(Turn::result(call, "This tool is not available for a task. Finish with your report and say what you need."));
                } else if call.name == "consult_model" {
                    consulted = true;
                    if effort.handoffs >= handoffs {
                        talk.turns.push(Turn::result(call, format!("Handoff/consultation limit ({handoffs}) reached for this turn. Conclude with your best answer.")));
                        continue;
                    }
                    let asked: ProviderId = arg(args, "target_provider").to_lowercase().into();
                    let target = if asked.known() && asked != active && enabled(settings, &asked) { Some(asked) } else { backup(settings, &active, &[]) };
                    let Some(target) = target else {
                        talk.turns.push(Turn::result(call, "No other enabled teammate models are available to consult."));
                        continue;
                    };
                    effort.handoffs += 1;
                    collaborated = true;
                    let reason = Some(arg(args, "reason")).filter(|r| !r.is_empty()).unwrap_or("Requested second opinion");
                    let asking = log.start(&active, WorkKind::Consult, short_label(&target));
                    let consult = self.consult(&room, &active, &target, arg(args, "question"), arg(args, "code_or_context"), reason, settings, &log)?;
                    asking.done("Reply received");
                    let content = format!("Response from {}:\n{}", short_label(&target), consult.answer);
                    self.add_consultation(&message, consult)?;
                    talk.turns.push(Turn::result(call, content));
                } else if call.name == "request_handoff" {
                    let asked: ProviderId = arg(args, "target_provider").to_lowercase().into();
                    let target = if asked.known() && enabled(settings, &asked) { Some(asked) } else { backup(settings, &active, &[]) };
                    let target = target.filter(|t| *t != active && effort.handoffs < handoffs && effort.steps < most);
                    let Some(target) = target else {
                        talk.turns.push(Turn::result(call, "Cannot hand off further; complete the response directly."));
                        continue;
                    };
                    effort.handoffs += 1;
                    log.did(&active, WorkKind::Handoff, short_label(&target), "Transferred");
                    talk.turns.push(Turn::result(call, format!("Handoff accepted to {}.", short_label(&target))));
                    let reason = Some(arg(args, "reason")).filter(|r| !r.is_empty()).unwrap_or("Handoff requested");
                    handoff = Some((target, reason.into(), arg(args, "summary").into()));
                    break;
                } else if is_change_tool(&call.name) {
                    let path = Some(arg(args, "path")).filter(|p| !p.is_empty()).unwrap_or("File");
                    let target = if call.name == "rename_file" { format!("{path} → {}", arg(args, "new_path")) } else { path.to_owned() };
                    let step = log.start(&active, WorkKind::Edit, &target);
                    let place = effort.place(&room);
                    let Some(root) = place.writable() else {
                        let (why, answer) = if place.folder.is_some() {
                            ("Read only", "BLOCKED: Workspace is locked in Read-Only mode. Present the exact recommended diff in your response instead.")
                        } else {
                            ("No project folder", "Cannot edit files because no workspace folder is attached.")
                        };
                        step.end(why, StepState::Skipped);
                        talk.turns.push(Turn::result(call, answer));
                        continue;
                    };
                    match prepare(root, call, &active, &self.room_id, "Proposed edit", &waiting(&held, &room, effort)) {
                        Ok((proposal, _)) => {
                            effort.changes.insert(proposal.id.clone());
                            effort.changed_disk();
                            effort.ran = 0;
                            made_progress = true;
                            tried.push(format!("{} {}: {}", call.name, change_label(&proposal), proposal.explanation));
                            // The answer follows once the change was reviewed.
                            talk.turns.push(Turn::result(call, ""));
                            let answer = (talk.turns.len() - 1, step);
                            match held.iter_mut().find(|h| h.proposal.id == proposal.id) {
                                Some(known) => {
                                    known.proposal = proposal;
                                    known.answers.push(answer);
                                }
                                None => held.push(Held { proposal, answers: vec![answer] }),
                            }
                        }
                        Err(error) => {
                            step.failed("Could not prepare change");
                            talk.turns.push(Turn::result(call, format!("Failed to propose edit: {error}")));
                        }
                    }
                } else if call.name == "run_command" {
                    // Changes from this reply come first, so an applied one is on disk before the command runs.
                    self.settle(&mut held, &mut talk, &message, &active, settings, &log, effort)?;
                    let command = arg(args, "command").to_owned();
                    let place = effort.place(&*self.room()?);
                    if let Some((why, words)) = effort.only_runs(place.writable()) {
                        log.start(&active, WorkKind::Command, &command_label(&command)).end(&why, StepState::Skipped);
                        talk.turns.push(Turn::result(call, words));
                        continue;
                    }
                    let (outcome, mut report) = self.perform_command(&place, &active, &command, &mut effort.asked, &log)?;
                    if let CommandOutcome::Ran(_) = outcome && let Some(words) = effort.count_command(place.writable()) {
                        report += &words;
                    }
                    if guarded && let Some(words) = long_words((now_ms() - effort.started - effort.asked.paused_ms) / 60_000.0, &mut effort.told_long) {
                        report += &words;
                    }
                    talk.turns.push(Turn::result(call, report));
                    let ran = match outcome {
                        CommandOutcome::Skipped => continue,
                        CommandOutcome::Declined => {
                            declined = true;
                            tried.push(format!("Command declined by the user: \"{command}\""));
                            continue;
                        }
                        CommandOutcome::Ran(ran) => ran,
                    };
                    let output = ran.all();
                    effort.changed_disk();
                    evidence = js_end(&output, 2600).into();
                    tried.push(format!("Ran \"{command}\" -> exit {}", ran.exit()));
                    if ran.passed() {
                        made_progress = true;
                        self.drop_dead_ends(&command)?;
                    } else {
                        let end: Vec<&str> = output.lines().collect();
                        let end = end[end.len().saturating_sub(2)..].join(" ");
                        let failed = format!("Command \"{command}\" failed (exit {}): {}", ran.exit(), js_start(&end, 140));
                        // Written down, so that teammates don't repeat it.
                        if !about_setup(&failed, &output) {
                            self.add_dead_end(&failed)?;
                            push_dead_end(&mut told, &failed);
                        }
                    }
                    let failures = self.engine.count_failures(&format!("{}:{command}", self.room_id), ran.passed());
                    let stuck = !ran.passed() && failures as f64 >= settings.stuck_failure_threshold.max(1.0);
                    if stuck && settings.auto_escalate_terminal && has_teammates && !collaborated {
                        return help(&active, &format!("Command \"{command}\" failed {failures} times in a row"), &tried, js_end(&output, 3000));
                    }
                } else if call.name == TAKE_PICTURE && guarded {
                    // As before a command, the changes of this reply have to be on disk.
                    self.settle(&mut held, &mut talk, &message, &active, settings, &log, effort)?;
                    let place = effort.place(&*self.room()?);
                    let taken = self.take_picture(&place, &active, args, &mut effort.asked, &log)?;
                    if taken.ran {
                        effort.changed_disk();
                    }
                    declined |= taken.declined;
                    made_progress |= taken.proof.is_some();
                    tried.push(format!("Picture of \"{}\" -> {}", arg(args, "shows"), if taken.proof.is_some() { "taken" } else { "not taken" }));
                    talk.turns.push(Turn { image: taken.image, ..Turn::result(call, taken.report) });
                } else if call.name == "record_dead_end" {
                    let end = arg(args, "dead_end").trim();
                    if !end.is_empty() {
                        self.add_dead_end(end)?;
                        push_dead_end(&mut told, end);
                        tried.push(format!("Dead-end: {end}"));
                    }
                    talk.turns.push(Turn::result(call, "Dead-end recorded in shared memory."));
                } else if call.name == "remember_for_project" {
                    let folder = room.workspace_path.clone().unwrap_or_default();
                    let new = !folder.is_empty() && self.engine.store.remember(&folder, arg(args, "note"), Some(active.clone()))?;
                    log.did(&active, WorkKind::Memory, "Project memory", if new { "Remembered" } else { "Already known" });
                    talk.turns.push(Turn::result(call, if new { "Remembered for every room in this project." } else { "This is already remembered, or there was nothing to remember." }));
                } else if call.name == "update_memory" {
                    self.change_memory(|memory| update_memory(memory, args))?;
                    update_memory(&mut told, args);
                    log.did(&active, WorkKind::Memory, "Room memory", "Updated");
                    talk.turns.push(Turn::result(call, "Shared memory updated."));
                } else {
                    talk.turns.push(Turn::result(call, format!("Unknown tool: {}", call.name)));
                }
            }
            self.check()?;
            self.settle(&mut held, &mut talk, &message, &active, settings, &log, effort)?;
            self.check()?;
            self.update(&message)?;

            if let Some((target, reason, summary)) = handoff {
                self.emit(Event::Escalated { from: active.clone(), to: Some(target.clone()), reason: reason.clone() });
                let attached = [format!("Continue the task: {problem}"), format!("Handoff summary: {summary}"), attached.to_owned()].join("\n\n");
                let because = Some(Escalation { reason, from: Some(active), ..Default::default() });
                return self.lead_loop(Job { agent: target, problem, attached: &attached, settings, because }, effort);
            }
            // A command the user declined isn't a sign that the lead is stuck.
            if made_progress || consulted {
                unproductive = 0;
                effort.progress_at = now_ms();
                effort.asked.paused_ms = 0.0;
            } else if !declined {
                unproductive += 1;
            }
            let add = |talk: &mut Talk, text: String| {
                if let Some(newest) = talk.turns.last_mut().filter(|t| t.role == agent_room_agents::Role::Tool) {
                    newest.content += &format!("\n\n[{text}]");
                }
            };
            match effort.warned_at {
                Some(at) if effort.repeats - at >= REREADS_AFTER_WARNING => effort.rereading = true,
                None if effort.repeats >= REREAD_WARNING => {
                    effort.warned_at = Some(effort.repeats);
                    add(&mut talk, format!("You have asked {} times for something you already read. Everything you read is above in this conversation. Stop reading: make the change now, or finish with your answer and say what is blocking you. If you keep asking again for what you have, this message is stopped.", effort.repeats));
                }
                _ => {}
            }
            match most - effort.steps {
                0 | 4.. => {}
                1 => add(&mut talk, "No steps with tools are left. The next reply must be your answer.".into()),
                left => add(&mut talk, format!("{}{} with tools left for this message, then your answer. Finish the most important part.", left - 1, if left == 2 { " step" } else { " steps" })),
            }
            if has_teammates && !collaborated && unproductive >= lead_steps {
                return help(&active, &format!("Lead spent {unproductive} steps without resolving — fast-escalating to team"), &tried, &evidence);
            }
        }
        Ok(())
    }

    /// Messages the user sent during the last step reach the agent before this one.
    fn read_notes(&self, effort: &mut Effort, talk: &mut Talk, message: &Live) -> Outcome<()> {
        let notes = self.engine.notes_for_agent(&self.room_id, effort.task.is_some(), &mut effort.heard);
        if notes.is_empty() {
            return Ok(());
        }
        talk.say(&notes_text(&notes));
        // What the user asks for now may need commands.
        effort.ran = 0;
        let message_id = {
            let mut m = locked(message);
            m.notes.get_or_insert_default().extend(notes.iter().map(|n| Note { at: now_ms().into(), ..n.clone() }));
            m.id.clone()
        };
        self.update(message)?;
        self.emit(Event::NotesRead { message_id, note_ids: notes.into_iter().map(|n| n.id).collect() });
        Ok(())
    }

    /// Reviews or applies the changes of this reply, and answers the tool calls that asked for them.
    fn settle(&self, held: &mut Vec<Held>, talk: &mut Talk, message: &Live, author: &ProviderId, settings: &AppSettings, log: &WorkLog, effort: &mut Effort) -> Outcome<()> {
        for Held { proposal, answers } in held.drain(..) {
            let started = now_ms();
            let place = effort.place(&*self.room()?);
            let (report, detail, saved) = match self.settle_change(&place, proposal, message, author, settings, log) {
                Err(Trouble::Stopped) => return Err(Trouble::Stopped),
                Err(error) => (format!("Failed to propose edit: {error}"), "Could not prepare change".to_owned(), None),
                Ok(settled) => settled,
            };
            effort.changes.extend(saved.clone());
            effort.asked.paused_ms += now_ms() - started;
            for (at, step) in answers {
                talk.turns[at].content.clone_from(&report);
                let state = if saved.is_some() { StepState::Done } else { StepState::Failed };
                step.end_with(&detail, state, Evidence { proposal_id: saved.clone(), ..Default::default() });
            }
        }
        Ok(())
    }

    /// Reviews or applies one prepared change, then saves it with the answer it belongs to. Returns the report for the
    /// agent, a few words for the step, and the change's id when it was kept.
    fn settle_change(&self, place: &Place, change: DiffProposal, message: &Live, author: &ProviderId, settings: &AppSettings, log: &WorkLog) -> Outcome<(String, String, Option<String>)> {
        let before = self.room()?;
        let mut proposal = change;
        let mut write = Write::Never;
        // Another program would start what stands in such a file without asking anyone.
        let starts = proposal.new_content.is_some() && [&proposal.file_path, current_path(&proposal)].into_iter().any(|path| starts_programs(path));
        let waits = starts && before.workstream.as_ref().is_none_or(|stream| stream.autonomy != Autonomy::Full);
        if waits && place.copy {
            return fail("This file can start programs by itself, so only the user may change it here. Leave it as it is, and say in your answer what should go in it.");
        }
        if proposal.status == ProposalStatus::Pending && let Some(stream) = &before.workstream {
            if if place.copy { before.read_only_workspace } else { before.workspace_path != place.folder } {
                return fail("The project folder changed.");
            }
            let deletes = proposal.new_content.is_none() && matches!(stream.autonomy, Autonomy::Low | Autonomy::Other(_));
            // The copy is gone when the user looks later, so they are asked now. Older workstreams keep their way.
            if deletes && place.copy && (stream.rules.is_some() || stream_at_once(stream) == DECIDES) {
                let question = format!("Delete the file {}", proposal.file_path);
                // The user may have said that this never needs to ask.
                let allowed = decided(before.command_rules.as_ref(), &question) == Some(true) || {
                    self.status(AWAITING_APPROVAL);
                    self.ask_user(author, &question, place.folder.as_deref().unwrap_or_default())?
                };
                if !allowed {
                    return fail("The user does not want this file deleted. Leave it where it is, and go on without that.");
                }
            }
            if deletes && !place.copy {
                proposal.review_note = Some("Deleting a file waits for your approval at Low autonomy.".into());
            } else if waits {
                proposal.review_note = Some(STARTS.into());
            } else {
                write = Write::Must;
            }
        } else if proposal.status == ProposalStatus::Pending {
            let reviewer = backup(settings, author, &[AgentRole::Reviewer, AgentRole::Debugger, AgentRole::Architect]);
            let approved;
            (proposal, approved) = self.review(place, proposal, reviewer, settings, log)?;
            write = if approved && !waits { Write::May } else { Write::Never };
            if approved && waits {
                proposal.review_note = Some(STARTS.into());
            }
        }
        // The file and the room change together, so a stop never leaves a file changed that the room doesn't know about.
        let (room, settled) = self.try_change(|room| self.put_settled(room, place, proposal, write))?;
        let (proposal, known) = match settled {
            Settled::Answered { report, detail, kept } => return Ok((report, detail, kept)),
            Settled::Put { proposal, known } => (*proposal, known),
        };
        if !room.messages.iter().any(|m| m.diff_proposal_ids.as_ref().is_some_and(|ids| ids.contains(&proposal.id))) {
            locked(message).diff_proposal_ids.get_or_insert_default().push(proposal.id.clone());
        }
        if proposal.status == ProposalStatus::Applied {
            self.emit(Event::MemoryUpdated(Arc::new(room.memory.clone())));
        }
        self.emit(if known { Event::ChangeUpdated(shared(&proposal)) } else { Event::ChangeProposed(shared(&proposal)) });
        self.update(message)?;

        let label = change_label(&proposal);
        let review = proposal.review.as_ref().map(|r| format!(" Auto-review by {}: {} — {}", short_label(&r.reviewer_provider), r.verdict, r.comments)).unwrap_or_default();
        let (detail, report) = match proposal.status {
            ProposalStatus::Withdrawn => ("Withdrawn", format!("Your change to {label} was withdrawn, because it no longer changes the file.")),
            ProposalStatus::Applied => ("Applied", format!("Applied to {label}. The file on disk is updated.{review}")),
            _ => ("Pending review", format!("Change to {label} is ready for the user (status: pending). The file on disk is unchanged until they apply it, so commands and searches will not see it. read_file shows your version, and further edits build on it.{review}")),
        };
        Ok((report, detail.into(), Some(proposal.id)))
    }

    /// Writes a change to the project when it may, and puts it into the room.
    fn put_settled(&self, room: &mut Room, place: &Place, mut proposal: DiffProposal, write: Write) -> Outcome<Settled> {
        let earlier = room.diff_proposals.iter().find(|p| p.id == proposal.id);
        let known = earlier.is_some();
        if let Some(earlier) = earlier.filter(|p| p.status != ProposalStatus::Pending) {
            // The user answered the earlier version while this one was being prepared.
            let root = place.folder.as_deref().filter(|_| earlier.status == ProposalStatus::Applied);
            let Some(root) = root else {
                let report = format!("Not saved. The user {} your earlier change to {}. Do not propose it again. Explain it in your answer if it is still needed.", earlier.status, change_label(earlier));
                return Ok(Settled::Answered { report, detail: format!("Already {}", earlier.status), kept: None });
            };
            let (on_disk, target) = (current_path(earlier).to_owned(), current_path(&proposal).to_owned());
            if on_disk == target && earlier.new_content == proposal.new_content {
                return Ok(Settled::Answered { report: "The user has applied this change.".into(), detail: "Applied".into(), kept: Some(earlier.id.clone()) });
            }
            let moved = on_disk != target && earlier.new_content.is_some();
            let versions = Versions { file: if moved { on_disk } else { target.clone() }, new_path: moved.then_some(target), original: earlier.new_content.clone(), new: proposal.new_content.clone() };
            let rest = create_change(root, versions, About { by: &proposal.proposed_by, room: &self.room_id, explanation: &proposal.explanation })?;
            proposal = DiffProposal { review: proposal.review, review_note: Some("The user applied the first part. This is the rest of the change.".into()), ..rest };
            put_change(room, proposal.clone());
            return Ok(Settled::Put { proposal: proposal.into(), known: false });
        }
        let root = place.folder.as_deref().filter(|_| place.copy || room.workspace_path == place.folder);
        if let (Write::Must | Write::May, Some(root)) = (&write, root) {
            match edits::apply(root, &proposal, room.read_only_workspace) {
                Ok(applied) => proposal = applied,
                Err(error) if matches!(write, Write::Must) => return Err(error),
                Err(error) => proposal.review_note = Some(error.to_string()),
            }
        }
        if proposal.status == ProposalStatus::Applied {
            room.memory.updated_at = now_ms().into();
            room.memory.files_changed = files_after(&room.memory.files_changed, &proposal);
        }
        put_change(room, proposal.clone());
        Ok(Settled::Put { proposal: proposal.into(), known })
    }

    /// Whether the room's settings let a command run without asking the user.
    pub(crate) fn runs_by_itself(&self, room: &Room, command: &str) -> bool {
        decided(room.command_rules.as_ref(), command).unwrap_or_else(|| match &room.workstream {
            Some(stream) => runs_without_asking(Some(&stream.autonomy), command) && (stream.autonomy == Autonomy::Full || !names_private(command)),
            None => room.auto_commands == Some(true),
        })
    }

    /// Asks the user, but not again for something they already declined in this turn.
    pub(crate) fn allowed(&self, step: &Step, agent: &ProviderId, command: &str, folder: &str, asked: &mut Asked) -> Outcome<bool> {
        if asked.declined.contains(command) {
            return Ok(false);
        }
        let at = now_ms();
        step.progress(AWAITING_APPROVAL);
        self.status(AWAITING_APPROVAL);
        let approved = self.ask_user(agent, command, folder)?;
        asked.paused_ms += now_ms() - at;
        if !approved {
            asked.declined.insert(command.into());
        }
        Ok(approved)
    }

    /// Runs a command for an agent, asking the user first unless the room's settings cover it.
    pub(crate) fn perform_command(&self, place: &Place, agent: &ProviderId, command: &str, asked: &mut Asked, log: &WorkLog) -> Outcome<(CommandOutcome, String)> {
        let step = log.start(agent, WorkKind::Command, &command_label(command));
        let Some(folder) = place.writable() else {
            step.end("Needs a writable folder", StepState::Skipped);
            return Ok((CommandOutcome::Skipped, "Command unavailable. Attach a writable workspace first.".into()));
        };
        if command.trim().is_empty() {
            step.failed("Missing command");
            return Ok((CommandOutcome::Skipped, "Not run. The command was empty.".into()));
        }
        // The setting as it is now, so turning it down takes effect during a run.
        let latest = self.room()?;
        let automatic = self.runs_by_itself(&latest, command);
        let shown = latest.workstream.is_some().then(|| js_start(command, 2000).to_owned());
        if !automatic && !self.allowed(&step, agent, command, folder, asked)? {
            step.end_with("Declined", StepState::Skipped, Evidence { command: shown, ..Default::default() });
            let report = "Not run. The user declined this command. Do not retry it or work around it. Continue without it, or explain why it is needed.";
            return Ok((CommandOutcome::Declined, report.into()));
        }
        step.progress(if automatic { "Running without asking" } else { "Running" });
        let ran = self.run_command(place, command, Duration::from_secs(15 * 60), None)?;
        let output = ran.all();
        let evidence = Evidence { output: shown.is_some().then(|| js_end(&output, 1500).to_owned()), command: shown, ..Default::default() };
        let (detail, state) = if ran.killed { ("Stopped after 15 min".to_owned(), StepState::Stopped) } else { (format!("Exit {}", ran.exit()), if ran.passed() { StepState::Done } else { StepState::Failed }) };
        step.end_with(&detail, state, evidence);
        let report = format!("Exit code: {}{}\nOutput:\n{}", ran.exit(), if ran.killed { " (stopped after 15 minutes, the limit for one command. Don’t run it again as it is. Use a smaller sample or a part of it. Only what can’t be made smaller, such as a build, belongs in the background.)" } else { "" }, js_end(&output, 3500));
        Ok((CommandOutcome::Ran(ran), report))
    }

    /// `quiet_status` keeps the live line as it is.
    pub(crate) fn run_command(&self, place: &Place, command: &str, limit: Duration, status: Option<&str>) -> Outcome<Ran> {
        let latest = self.room()?;
        let same = place.copy || latest.workspace_path == place.folder;
        let Some(folder) = place.writable().filter(|_| same && !latest.read_only_workspace) else { return fail("A writable workspace is required.") };
        self.status(status.map_or_else(|| format!("Running {command}"), str::to_owned));
        let run_id = Uuid::new_v4().to_string();
        let ran = run_command(command, folder, limit, &self.cancel, &|pipe, text| self.emit(Event::Terminal { run_id: run_id.clone(), pipe, text }))?;
        self.check()?;
        let ran = Ran { run_id: run_id.clone(), ..ran };
        self.emit(Event::TerminalDone(Arc::new(ran.clone())));
        Ok(ran)
    }

    /// Earlier versions wrote such failures down, and the agents never tried again.
    pub(crate) fn forget_setup(&self) -> Outcome<()> {
        let old = |end: &String| about_setup(end, "");
        if self.room()?.memory.dead_ends.iter().any(old) {
            self.change_memory(|memory| memory.dead_ends.retain(|end| !old(end)))?;
        }
        Ok(())
    }

    /// A command that works again is no longer a dead end.
    fn drop_dead_ends(&self, command: &str) -> Outcome<()> {
        let about = format!("Command \"{command}\" failed (exit ");
        if self.room()?.memory.dead_ends.iter().any(|d| d.starts_with(&about)) {
            self.change_memory(|memory| memory.dead_ends.retain(|d| !d.starts_with(&about)))?;
        }
        Ok(())
    }

    pub(crate) fn add_dead_end(&self, text: &str) -> Outcome<()> {
        let text = text.trim();
        if text.is_empty() || self.room()?.memory.dead_ends.iter().any(|d| d == text) {
            return Ok(());
        }
        self.change_memory(|memory| push_dead_end(memory, text)).map(drop)
    }

    fn add_consultation(&self, message: &Live, consult: ConsultationEvent) -> Outcome<()> {
        {
            let mut m = locked(message);
            add_cost(&mut m, *consult.cost_usd);
            m.consultations.get_or_insert_default().push(consult);
        }
        self.update(message).map(drop)
    }

    #[allow(clippy::too_many_arguments, reason = "one question has this many parts")]
    pub(crate) fn consult(&self, room: &Room, from: &ProviderId, to: &ProviderId, question: &str, context: &str, reason: &str, settings: &AppSettings, log: &WorkLog) -> Outcome<ConsultationEvent> {
        self.status(format!("{} asks {} for help · {reason}", short_label(from), short_label(to)));
        let list = |title: &str, items: &[String]| if items.is_empty() { String::new() } else { format!("{title}\n{}", bullets(items)) };
        let parts = [
            format!("Teammate {} asked for your help.", short_label(from)),
            format!("Reason: {reason}"),
            list("Pinned Invariants:", &room.memory.invariants),
            list("Dead-Ends Already Tried (do not repeat):", &room.memory.dead_ends),
            format!("Question:\n{question}"),
            if context.is_empty() { String::new() } else { format!("Context / Code / Error:\n{context}") },
            "Give a concise, concrete, actionable solution.".into(),
        ];
        let prompt = parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join("\n\n");
        let place = Place::of(room);
        let answer = self.inspect(place.folder.as_deref(), to, settings, &Route { purpose: Purpose::Help, ..Default::default() }, &Seen { log: Some(log), ..Default::default() }, &|config| Prompt {
            system: self.system_prompt(room, &place, config, settings, Rules::None),
            messages: vec![Turn::user(prompt.clone())],
            ..Default::default()
        }, None)?;
        Ok(ConsultationEvent {
            id: Uuid::new_v4().to_string(),
            from_provider: from.clone(),
            to_provider: answer.provider,
            question: question.into(),
            answer: answer.reply.text,
            reason: reason.into(),
            timestamp: now_ms().into(),
            cost_usd: answer.cost_usd.into(),
            tokens: Tokens { input: (answer.reply.input_tokens as f64).into(), output: (answer.reply.output_tokens as f64).into(), ..Default::default() },
            ..Default::default()
        })
    }

    /// Calls in a teammate, or everyone, when the lead doesn't get further.
    #[allow(clippy::too_many_arguments, reason = "a call for help has this many parts")]
    pub(crate) fn call_the_team(&self, message: &Live, lead: &ProviderId, problem: &str, reason: &str, tried: &[String], evidence: &str, settings: &AppSettings, one_may_do: bool) -> Outcome<()> {
        let room = self.room()?;
        let teammates: Vec<_> = ordered_team(settings).into_iter().filter(|p| p.id != *lead).collect();
        let Some(first) = teammates.first() else { return fail("Enable a second agent to collaborate.") };
        let packet = escalation_packet(&HelpNeeded { problem, reason, lead: short_label(lead), memory: &room.memory, tried, evidence, read_only: room.read_only_workspace });
        let because = Escalation { reason: reason.into(), from: Some(lead.clone()), ..Default::default() };
        if (one_may_do && settings.escalation_strategy == EscalationStrategy::Teammate) || teammates.len() == 1 {
            let helper = backup(settings, lead, &[AgentRole::Debugger, AgentRole::Architect, AgentRole::Researcher]).unwrap_or_else(|| first.id.clone());
            self.emit(Event::Escalated { from: lead.clone(), to: Some(helper.clone()), reason: reason.into() });
            let log = self.track(message, None, None);
            let consult = self.consult(&room, lead, &helper, &packet, "", reason, settings, &log)?;
            {
                let mut m = locked(message);
                m.is_auto_escalation = Some(because);
                m.content = if m.content.is_empty() {
                    format!("**Escalated to {} ({reason}):**\n\n{}", short_label(&helper), consult.answer)
                } else {
                    format!("{}\n\n---\n**Collaborated with {} ({reason}):**\n\n{}", m.content, short_label(&helper), consult.answer)
                };
            }
            return self.add_consultation(message, consult);
        }
        self.emit(Event::Escalated { from: lead.clone(), to: None, reason: reason.into() });
        self.status(format!("War Room · asking {} at the same time", teammates.iter().map(|t| short_label(&t.id)).collect::<Vec<_>>().join(" + ")));
        {
            let mut m = locked(message);
            m.is_auto_escalation = Some(because);
            m.war_room = Some(WarRoom {
                trigger_reason: reason.into(),
                lead_provider: lead.clone(),
                workspace_path: Some(room.workspace_path.clone()),
                dead_ends_included: room.memory.dead_ends.clone(),
                request: Some(packet),
                entries: teammates.into_iter().map(pending).collect(),
                ..Default::default()
            });
        }
        self.collect(message, settings, None)
    }
}

/// Changes of this answer that aren't on disk yet.
fn waiting(held: &[Held], room: &Room, effort: &Effort) -> Vec<DiffProposal> {
    let saved = room.diff_proposals.iter().filter(|p| p.status == ProposalStatus::Pending && effort.changes.contains(&p.id) && !held.iter().any(|h| h.proposal.id == p.id));
    held.iter().map(|h| &h.proposal).chain(saved).cloned().collect()
}

/// Said to agents that can't run commands on the PC itself.
pub(crate) const ONLY_THE_USER_KNOWS: &str = "You can’t check here which programs this PC has or whether they are signed in, so don’t say that one, such as `gh`, is missing or signed out, unless the user or a command that ran in the work said so.";

/// Whether a command failed because its program isn't there or isn't signed in. The user can put that right at any time, so
/// it is no dead end. `output` can be a long test run that has such words in it, so all of it counts only for Git and gh.
fn about_setup(failed: &str, output: &str) -> bool {
    pattern!(GITHUB, r"\b(?:gh|git)\b");
    // Programs of other systems. Nobody adds them to Windows, so agents had better remember that they aren't there.
    pattern!(ELSEWHERE, r"\b(?:awk|chmod|cut|export|grep|head|sed|tail|touch|tr|uniq|wc|which|xargs)\b");
    let Some((command, end)) = failed.strip_prefix("Command \"").and_then(|rest| rest.split_once("\" failed (exit ")) else { return false };
    let says = |text: &str| ["is not recognized", "CommandNotFoundException", "command not found", "gh auth login", "not logged in"].iter().any(|words| text.contains(words));
    if cfg!(windows) && ELSEWHERE.is_match(command) {
        return false;
    }
    // The shells of macOS and Linux say 127 for a program they don't find.
    end.starts_with("127)") || says(end) || GITHUB.is_match(command) && says(output)
}

fn push_dead_end(memory: &mut MemoryState, text: &str) {
    memory.dead_ends.push(text.trim().into());
    let extra = memory.dead_ends.len().saturating_sub(12);
    memory.dead_ends.drain(..extra);
}

fn update_memory(memory: &mut MemoryState, args: &Fields) {
    let given = |name: &str| Some(arg(args, name).trim()).filter(|t| !t.is_empty());
    if let Some(goal) = given("goal") {
        memory.goal = goal.into();
    }
    if let Some(rule) = given("add_invariant").filter(|rule| !memory.invariants.iter().any(|i| i == rule)) {
        memory.invariants.push(rule.into());
    }
    memory.decisions.extend(given("add_decision").map(str::to_owned));
    memory.blockers.extend(given("add_blocker").map(str::to_owned));
    if let Some(gone) = given("resolve_blocker").map(str::to_lowercase) {
        memory.blockers.retain(|b| !b.to_lowercase().contains(&gone));
    }
    if let Some(notes) = args.get("notes").and_then(|v| v.as_str()) {
        memory.notes = notes.into();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_every_half_hour_how_long_it_takes() {
        let mut told = 0;
        assert_eq!(long_words(29.9, &mut told), None);
        assert!(long_words(31.0, &mut told).unwrap().contains("for 31 minutes"));
        assert_eq!(long_words(59.0, &mut told), None);
        assert!(long_words(95.0, &mut told).is_some());
        assert_eq!(long_words(100.0, &mut told), None);
    }
}
