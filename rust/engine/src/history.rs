//! What an agent gets to read of a room, and how a long conversation is kept short.
//! Mirrors the second half of `electron/orchestrator/contextManager.ts`.

use agent_room_agents::{Fields, Role, ToolCall, Turn};
use agent_room_core::catalog::short_label;
use agent_room_core::context::{active_messages, js_len, js_start};
use agent_room_core::model::*;
use std::collections::HashMap;

/// One line of text, at most this long.
pub fn brief(text: &str, most: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if js_len(&flat) > most { format!("{}…", js_start(&flat, most)) } else { flat }
}

/// The room's messages for an agent, the newest first to be kept when not all of them fit.
pub fn clean_history(messages: &[&RoomMessage], budget_tokens: f64, attached: &str) -> Vec<Turn> {
    // The rest of the budget is for the instructions, the tools and new work.
    let most = (budget_tokens * 4.0 * 0.55).floor().max(6000.0) as usize;
    let mut chosen: Vec<Turn> = Vec::new();
    let mut used = 0;
    for (i, message) in messages.iter().enumerate().rev() {
        let verdict = |s: &Option<Synthesis>| s.as_ref().map(|s| s.content.as_str()).filter(|c| !c.is_empty()).map(str::to_owned);
        let mut content = if let Some(text) = message.war_room.as_ref().and_then(|w| verdict(&w.synthesis)) {
            format!("[War Room Synthesis]: {text}")
        } else if let Some(text) = message.council.as_ref().and_then(|c| verdict(&c.synthesis)) {
            format!("[Council Synthesis]: {text}")
        } else {
            message.content.clone()
        };
        let limit = if i + 1 == messages.len() { 8000 } else { 2200 };
        if js_len(&content) > limit {
            content = format!("{}\n...[condensed older turn to prevent context confusion]", js_start(&content, limit));
        }
        let size = js_len(&content);
        if used + size > most && chosen.len() >= 2 {
            break;
        }
        // Collected backwards.
        match message.role {
            MessageRole::User => chosen.push(Turn::user(content)),
            MessageRole::Assistant => {
                let speaker = message.provider_id.as_ref().map_or("Assistant", short_label);
                chosen.push(Turn { role: Role::Assistant, content: format!("[{speaker}]: {content}"), ..Default::default() });
                // Messages the user sent while this reply was written came before the rest of it.
                let notes = message.notes.iter().flatten().map(|n| n.text.as_str()).collect::<Vec<_>>().join("\n\n");
                if message.notes.as_ref().is_some_and(|n| !n.is_empty()) {
                    used += js_len(&notes);
                    chosen.push(Turn::user(format!("[Sent while {speaker} worked]: {notes}")));
                }
            }
            MessageRole::System => chosen.push(Turn::user(format!("[SYSTEM NOTE]: {content}"))),
            MessageRole::Other(_) => {}
        }
        used += size;
    }
    chosen.reverse();
    if !attached.is_empty() {
        match chosen.last_mut() {
            Some(last) if last.role == Role::User => last.content = format!("{}\n\n{attached}", last.content),
            _ => chosen.push(Turn::user(attached)),
        }
    }
    chosen
}

pub fn room_history(room: &Room, budget_tokens: f64, attached: &str) -> Vec<Turn> {
    clean_history(&active_messages(room).0, budget_tokens, attached)
}

/// A summary made without an agent.
pub fn quick_brief(existing: &str, messages: &[&RoomMessage], memory: &MemoryState) -> String {
    let mut lines = Vec::new();
    if !existing.trim().is_empty() {
        lines.push("Prior brief:".to_owned());
        lines.push(js_start(existing.trim(), 1200).to_owned());
    }
    lines.push("Compacted turns:".into());
    for message in &messages[messages.len().saturating_sub(16)..] {
        let who = if message.role == MessageRole::User { "User" } else { message.provider_id.as_ref().map_or("System", short_label) };
        let flat = message.content.split_whitespace().collect::<Vec<_>>().join(" ");
        if !flat.is_empty() {
            lines.push(format!("- {who}: {}", js_start(&flat, 240)));
        }
    }
    let ends = &memory.dead_ends;
    if !ends.is_empty() {
        lines.push(format!("Dead-ends recorded: {}", ends[ends.len().saturating_sub(6)..].join("; ")));
    }
    js_start(&lines.join("\n"), 3200).to_owned()
}

/// Everything read during a run is sent again with each step, so a run's conversation is kept under this size.
pub fn context_limit(agent: &ProviderId) -> usize {
    if *agent == ProviderId::Ollama { 60_000 } else { 400_000 }
}

fn size_of(turns: &[Turn]) -> usize {
    let args = |calls: &[ToolCall]| if calls.is_empty() { 0 } else { calls.iter().map(|c| serde_json::to_string(&c.arguments).map_or(0, |t| js_len(&t)) + 1).sum::<usize>() + 1 };
    turns.iter().map(|t| js_len(&t.content) + args(&t.tool_calls)).sum()
}

/// One line of a shortened conversation. What the user wrote always stays.
#[derive(Clone)]
struct Line {
    text: String,
    note: bool,
}

struct Shortened {
    /// The instructions before the summary was added.
    before: String,
    steps: usize,
    lines: Vec<Line>,
    content: String,
}

/// A run's conversation with one agent. It starts with the instructions, and grows with every step.
#[derive(Default)]
pub struct Talk {
    pub turns: Vec<Turn>,
    /// Where the instructions end.
    head: usize,
    past: Option<Shortened>,
}

/// What the room shows when a run's conversation was shortened.
pub fn shortened_note(steps: usize) -> String {
    format!("Shortened {steps} earlier {} to make room", if steps > 1 { "steps" } else { "step" })
}

impl Talk {
    pub fn new(turns: Vec<Turn>) -> Self {
        Talk { head: turns.len(), turns, past: None }
    }

    pub fn size(&self) -> usize {
        size_of(&self.turns)
    }

    /// Adds words from the user or the app between the agent's steps.
    pub fn say(&mut self, text: &str) {
        match self.turns.last_mut() {
            Some(last) if last.role == Role::User => last.content = format!("{}\n\n{text}", last.content),
            _ => self.turns.push(Turn { note: true, ..Turn::user(text) }),
        }
    }

    /// When a conversation outgrows what a model takes, its older steps become one line each and the work carries on.
    /// The instructions and the latest steps stay whole, and so does everything the user wrote. Returns how many steps
    /// were shortened.
    pub fn shorten(&mut self, limit: usize, extra: &str) -> usize {
        let head = self.head.min(self.turns.len());
        // A step is an assistant turn and the results that follow it.
        let starts: Vec<usize> = (head..self.turns.len()).filter(|i| self.turns[*i].role == Role::Assistant).collect();
        let (Some(last), true) = (starts.last(), starts.len() >= 2) else { return 0 };
        // Half the limit stays free, so this happens rarely. The latest step always stays whole.
        let room = (limit / 2) as i64 - size_of(&self.turns[..head]) as i64;
        let mut cut = *last;
        for start in starts[1..starts.len() - 1].iter().rev() {
            if size_of(&self.turns[*start..]) as i64 > room {
                break;
            }
            cut = *start;
        }
        let dropped = &self.turns[head..cut];
        let calls: HashMap<&str, &ToolCall> = dropped.iter().flat_map(|t| &t.tool_calls).map(|c| (c.id.as_str(), c)).collect();
        // The summary joins the instructions. A later shortening adds its lines to the earlier ones, in one summary.
        let joined = head > 0 && self.turns[head - 1].role == Role::User;
        let instructions = if joined { self.turns[head - 1].content.clone() } else { String::new() };
        let past = self.past.take().filter(|past| joined && past.content == instructions);
        let mut lines = past.as_ref().map(|p| p.lines.clone()).unwrap_or_default();
        for turn in dropped {
            let (text, note) = match turn.role {
                Role::Tool => {
                    let call = turn.tool_call_id.as_deref().and_then(|id| calls.get(id));
                    let name = turn.tool_name.as_deref().or(call.map(|c| c.name.as_str())).unwrap_or("tool");
                    (step_line(name, call.map(|c| &c.arguments), &turn.content), false)
                }
                Role::User => (if turn.note { turn.content.trim().to_owned() } else { brief(&turn.content, 800) }, turn.note),
                Role::Assistant if !turn.content.trim().is_empty() => (format!("You wrote: {}", brief(&turn.content, 800)), false),
                Role::Assistant => continue,
            };
            lines.push(Line { text, note });
        }
        // A run can go on for days, so the oldest lines make way.
        let mut spare = (limit / 8) as i64;
        let mut keep: Vec<bool> = lines.iter().rev().map(|line| {
            if !line.note {
                spare -= js_len(&line.text) as i64 + 1;
            }
            line.note || spare >= 0
        }).collect();
        keep.reverse();
        let mut keep = keep.into_iter();
        lines.retain(|_| keep.next().unwrap_or(true));

        let steps = starts.iter().filter(|i| **i < cut).count();
        let total = steps + past.as_ref().map_or(0, |p| p.steps);
        let summary = format!(
            "[This conversation grew too long for one request, so {total} earlier {} shortened to one line each. Keep working on the task: changes stay as they are, and the tools work as before. What those steps did{}:]\n{}{}\n[What those steps read or printed is no longer in this conversation. Read it again if you still need it.]",
            if total > 1 { "steps were" } else { "step was" },
            if !lines.is_empty() && spare < 0 { ", without the oldest ones" } else { "" },
            lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n"),
            if extra.is_empty() { String::new() } else { format!("\n\n{extra}") },
        );
        let before = past.map_or(instructions, |p| p.before);
        let content = if before.is_empty() { summary } else { format!("{before}\n\n{summary}") };
        if joined {
            self.turns[head - 1].content.clone_from(&content);
            self.turns.drain(head..cut);
        } else {
            self.turns.splice(head..cut, [Turn::user(content.clone())]);
            self.head = head + 1;
        }
        self.past = Some(Shortened { before, steps: total, lines, content });
        steps
    }
}

/// One line for a step whose result is no longer kept in full: what it asked for and how it went.
fn step_line(name: &str, args: Option<&Fields>, result: &str) -> String {
    let text = |key: &str| match args.and_then(|a| a.get(key)) {
        Some(serde_json::Value::String(text)) => text.trim().to_owned(),
        Some(serde_json::Value::Number(number)) => number.to_string(),
        _ => String::new(),
    };
    let (first, last) = (text("start_line"), text("end_line"));
    let lines = match (first.is_empty(), last.is_empty()) {
        (true, true) => String::new(),
        _ => format!(" lines {}–{}", if first.is_empty() { "1" } else { &first }, if last.is_empty() { "end" } else { &last }),
    };
    let with = |before: &str, text: String, after: &str| if text.is_empty() { text } else { format!("{before}{text}{after}") };
    let parts = [text("task"), with("", text("path"), &lines), with("→ ", text("new_path"), ""), text("directory"), with("\"", text("query"), "\""), text("command")];
    let target = parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" ");
    // A task's report says what the orchestrator gave out and how it went, so more of it stays.
    let result = brief(result, if name == "run_task" { 1200 } else { 300 });
    if target.is_empty() { format!("- {name}: {result}") } else { format!("- {name} {}: {result}", brief(&target, 240)) }
}

/// What a teammate gets when the lead didn't get further.
pub struct HelpNeeded<'a> {
    pub problem: &'a str,
    pub reason: &'a str,
    pub lead: &'a str,
    pub memory: &'a MemoryState,
    pub tried: &'a [String],
    pub evidence: &'a str,
    pub read_only: bool,
}

pub fn bullets(items: &[String]) -> String {
    items.iter().map(|item| format!("- {item}")).collect::<Vec<_>>().join("\n")
}

pub fn escalation_packet(help: &HelpNeeded) -> String {
    let list = |title: &str, items: &[String]| if items.is_empty() { String::new() } else { format!("{title}\n{}", bullets(items)) };
    let parts = [
        "=== FAST ESCALATION PACKET (CLEAN CONTEXT) ===".to_owned(),
        format!("Trigger: {} did not resolve this quickly ({}).", help.lead, help.reason),
        format!("Goal / Problem:\n{}", js_start(help.problem, 1500)),
        list("Pinned Invariants (MUST HOLD):", &help.memory.invariants),
        list("Dead-Ends Already Tried (DO NOT REPEAT):", &help.memory.dead_ends),
        list(&format!("What {} Already Checked This Turn:", help.lead), help.tried),
        if help.evidence.is_empty() { String::new() } else { format!("Exact Error / Code Evidence:\n{}", agent_room_core::context::js_end(help.evidence, 3000)) },
        if help.read_only {
            "NOTE: Workspace is READ-ONLY. Output exact file/line diagnosis and recommended patch snippet without modifying files.".into()
        } else {
            "INSTRUCTIONS: Do NOT repeat failed paths above. Identify a distinct root cause and give the exact minimal code fix and verification step.".into()
        },
    ];
    parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join("\n\n")
}

/// What is remembered about the project, for any agent that works on it. Empty when nothing is.
pub fn project_words(notes: Vec<agent_room_core::project::ProjectNote>) -> String {
    if notes.is_empty() {
        return String::new();
    }
    format!("What is remembered about this project, from every room:\n{}", notes.iter().map(|n| format!("- {}", n.text)).collect::<Vec<_>>().join("\n"))
}
