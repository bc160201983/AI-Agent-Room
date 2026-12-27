//! What an agent gets to read of a room, and how a long conversation is kept short.
//! Mirrors the second half of `electron/orchestrator/contextManager.ts`.

use crate::trouble::{Trouble, pattern};
use agent_room_agents::{Fields, Role, ToolCall, Turn};
use agent_room_core::catalog::short_label;
use agent_room_core::changes::{change_label, current_path};
use agent_room_core::context::{active_messages, js_end, js_len, js_start};
use agent_room_core::ledger::{Compaction, Way};
use agent_room_core::model::*;
use agent_room_core::usage::Count;
use std::collections::{HashMap, HashSet};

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

#[derive(Clone)]
struct Shortened {
    /// The instructions before the summary was added.
    before: String,
    steps: usize,
    lines: Vec<Line>,
    content: String,
}

/// A run's conversation with one agent. It starts with the instructions, and grows with every step.
#[derive(Clone, Default)]
pub struct Talk {
    pub turns: Vec<Turn>,
    /// Where the instructions end.
    head: usize,
    past: Option<Shortened>,
}

/// Adds words at the end of a conversation.
pub fn add_words(turns: &mut Vec<Turn>, text: &str, note: bool) {
    match turns.last_mut() {
        Some(last) if last.role == Role::User => last.content = format!("{}\n\n{text}", last.content),
        _ => turns.push(Turn { note, ..Turn::user(text) }),
    }
}

/// What changed in the room since an agent was last told, without what it did itself. `mine` are its own changes, and
/// `waiting` the ones of them that waited for the user then. Empty when there is nothing new.
pub fn news(told: &MemoryState, room: &Room, mine: &HashSet<String>, waiting: &HashSet<String>) -> String {
    let now = &room.memory;
    let new = |now: &[String], told: &[String]| now.iter().filter(|item| !told.contains(item)).cloned().collect::<Vec<_>>();
    let mut parts = Vec::new();
    if now.goal != told.goal && !now.goal.is_empty() {
        parts.push(format!("The goal is now: {}", now.goal));
    }
    let mut list = |title: &str, items: Vec<String>| if !items.is_empty() { parts.push(format!("{title}\n{}", bullets(&items))) };
    list("New pinned invariants (never violate them):", new(&now.invariants, &told.invariants));
    list("No longer an invariant:", new(&told.invariants, &now.invariants));
    list("New dead-ends (do not repeat them):", new(&now.dead_ends, &told.dead_ends));
    list("New decisions:", new(&now.decisions, &told.decisions));
    list("New blockers:", new(&now.blockers, &told.blockers));
    list("No longer blocking:", new(&told.blockers, &now.blockers));
    let own: HashSet<String> = room.diff_proposals.iter().filter(|p| mine.contains(&p.id)).map(|p| current_path(p).to_owned()).collect();
    list("Files that others changed:", new(&now.files_changed, &told.files_changed).into_iter().filter(|f| !own.contains(f)).collect());
    let answered = room.diff_proposals.iter().filter(|p| waiting.contains(&p.id));
    list("The user answered your changes:", answered.filter_map(|p| match p.status {
        ProposalStatus::Applied => Some(format!("{}: applied, so it is on disk now", change_label(p))),
        ProposalStatus::Rejected => Some(format!("{}: rejected, so it is not on disk", change_label(p))),
        _ => None,
    }).collect());
    if now.notes != told.notes && !now.notes.is_empty() {
        parts.push(format!("The notes now say: {}", js_start(&now.notes, 1200)));
    }
    if parts.is_empty() { String::new() } else { format!("[Since your last step, this changed in the room:]\n{}", parts.join("\n")) }
}

/// What made room in a conversation: older steps that became one line each, and long results that were cut.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Made {
    pub steps: usize,
    pub cut: usize,
}

impl Made {
    pub fn any(self) -> bool {
        self.steps + self.cut > 0
    }
}

/// What the room shows when a run's conversation was shortened.
pub fn shortened_note(made: Made) -> String {
    let count = |n: usize, one: &str, more: &str| format!("{n} {}", if n > 1 { more } else { one });
    let steps = count(made.steps, "earlier step", "earlier steps");
    let cut = count(made.cut, "long result", "long results");
    match (made.steps, made.cut) {
        (_, 0) => format!("Shortened {steps} to make room"),
        (0, _) => format!("Cut {cut} to make room"),
        _ => format!("Shortened {steps} and cut {cut} to make room"),
    }
}

/// Up to this many characters, half of a conversation stays when it is shortened.
const SMALL_LIMIT: usize = 200_000;

/// Stands where the middle of a long result was.
const CUT: &str = "...[The middle was cut to make room. Ask for that part again if you need it, in smaller pieces.]...";

/// How often in a row a conversation is halved for an agent that finds it too long.
pub const HALVES: usize = 3;

/// Whether an agent refused a request because the conversation was too long for it.
pub fn too_long(error: &Trouble) -> bool {
    pattern!(TOO_LONG, r"(?i)\b(prompt|input|conversation|request|messages?|context)\b[^.\n]{0,60}\b((is|are|was) too (long|large|big)|exceeds?)\b|\b(prompt|input|request) too (long|large|big)|context[ _](length|window)|maximum context|too many (input )?tokens");
    matches!(error, Trouble::Agent(problem) if !problem.rate_limit && !problem.outage && TOO_LONG.is_match(&problem.message))
}

/// The record of a run's conversation that was just shortened. `before` is its size until then.
pub fn talk_shortened(agent: &ProviderId, task: Option<String>, before: usize, talk: &Talk, limit: usize, made: Made) -> Compaction {
    let tokens = |size: usize| Count::About(size.div_ceil(4) as u64);
    let notes = talk.past.as_ref().map_or(0, |p| p.lines.iter().filter(|l| l.note).count());
    let mut kept = vec!["the instructions".to_owned(), if made.cut > 0 { "the latest steps, without the middle of long results".into() } else { "the latest steps".into() }, "one line for each older step".into()];
    if notes > 0 {
        kept.push(format!("{notes} of your messages word for word"));
    }
    Compaction { task, agent: Some(agent.clone()), way: Way::Steps, automatic: true, before: tokens(before), after: tokens(talk.size()), limit: Some(limit as f64 / 4.0), parts: made.steps + made.cut, kept, ..Default::default() }
}

impl Talk {
    pub fn new(turns: Vec<Turn>) -> Self {
        Talk { head: turns.len(), turns, past: None }
    }

    pub fn size(&self) -> usize {
        size_of(&self.turns)
    }

    /// The same steps after another beginning, for an agent that is asked something beside its work.
    pub fn after(&self, beginning: Vec<Turn>) -> Self {
        let mut talk = Talk::new(beginning);
        if let Some(past) = &self.past {
            talk.say(past.content.strip_prefix(&past.before).unwrap_or(&past.content).trim());
            talk.head = talk.turns.len();
        }
        // An agent's own thoughts only go back to it with exactly what came before them.
        talk.turns.extend(self.turns.iter().skip(self.head).map(|turn| Turn { replay: None, ..turn.clone() }));
        talk
    }

    /// Gives the last reply's tool calls that have no result yet these words, so that something else can be asked.
    pub fn settle(&mut self, words: &str) {
        let Some(at) = self.turns.iter().rposition(|turn| turn.role == Role::Assistant) else { return };
        let (reply, results) = (&self.turns[at], &self.turns[at + 1..]);
        let open: Vec<Turn> = reply.tool_calls.iter().filter(|call| !results.iter().any(|turn| turn.tool_call_id.as_ref() == Some(&call.id))).map(|call| Turn::result(call, words)).collect();
        self.turns.extend(open);
    }

    /// Adds words from the user or the app between the agent's steps. They always stay whole.
    pub fn say(&mut self, text: &str) {
        add_words(&mut self.turns, text, true);
    }

    /// Adds something the app reports between the steps, such as the work of an agent. It can be shortened later.
    pub fn tell(&mut self, text: &str) {
        add_words(&mut self.turns, text, false);
    }

    /// Brings a conversation that has grown too long back under the limit, so the work always carries on. When shorter
    /// older steps aren't enough, because the latest ones read a lot at once, the longest results lose their middle.
    pub fn make_room(&mut self, limit: usize, extra: &str) -> Made {
        if self.size() <= limit {
            return Made::default();
        }
        let steps = self.shorten(limit, extra);
        Made { steps, cut: self.cut_results(limit) }
    }

    /// Cuts the longest results until the conversation fits. The instructions and what the user wrote stay whole.
    fn cut_results(&mut self, limit: usize) -> usize {
        // Some room stays free, or the next step would need this again.
        let goal = if self.size() > limit { limit / 4 * 3 } else { return 0 };
        let head = self.head.min(self.turns.len());
        let mut cut = HashSet::new();
        let mut most = limit / 4;
        while size_of(&self.turns) > goal && most >= 1000 {
            for (at, turn) in self.turns.iter_mut().enumerate().skip(head).filter(|(_, turn)| turn.role != Role::Assistant && !turn.note) {
                if js_len(&turn.content) > most {
                    turn.content = format!("{}\n{CUT}\n{}", js_start(&turn.content, most / 2), js_end(&turn.content, most / 4));
                    cut.insert(at);
                }
            }
            most /= 2;
        }
        cut.len()
    }

    /// When a conversation outgrows what a model takes, its older steps become one line each and the work carries on.
    /// The instructions and the latest steps stay whole, and so does everything the user wrote. Returns how many steps
    /// were shortened.
    pub fn shorten(&mut self, limit: usize, extra: &str) -> usize {
        let head = self.head.min(self.turns.len());
        // A step is an assistant turn and the results that follow it.
        let starts: Vec<usize> = (head..self.turns.len()).filter(|i| self.turns[*i].role == Role::Assistant).collect();
        let (Some(last), true) = (starts.last(), starts.len() >= 2) else { return 0 };
        // What stays has to be read anew as a whole, which costs many times as much as going on with it. So most of a large
        // limit stays free, and this happens rarely. A small one would leave too little to go on with, so half of it is
        // kept. The latest step always stays whole.
        let first = size_of(&self.turns[..head]) as i64;
        let room = if limit > SMALL_LIMIT { ((limit / 4) as i64 - first).max((limit / 8) as i64) } else { (limit / 2) as i64 - first };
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
        if help.evidence.is_empty() { String::new() } else { format!("Exact Error / Code Evidence:\n{}", js_end(help.evidence, 3000)) },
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_conversation_always_fits_again() {
        let call = |id: &str| ToolCall { id: id.into(), name: "read_file".into(), ..Default::default() };
        let step = |at: usize, calls: usize, size: usize| {
            let calls: Vec<ToolCall> = (0..calls).map(|n| call(&format!("{at}/{n}"))).collect();
            let results: Vec<Turn> = calls.iter().map(|call| Turn::result(call, format!("first{}last", "x".repeat(size)))).collect();
            std::iter::once(Turn { role: Role::Assistant, content: format!("Step {at}"), tool_calls: calls, ..Default::default() }).chain(results).collect::<Vec<_>>()
        };
        // The latest step alone is larger than the limit: eight files read at once.
        let mut talk = Talk::new(vec![Turn::user("Instructions")]);
        talk.turns.extend(step(1, 1, 5000).into_iter().chain(step(2, 8, 9000)));
        talk.say("Keep the save files");
        let made = talk.make_room(40_000, "");
        assert_eq!((made, talk.size() <= 40_000), (Made { steps: 1, cut: 8 }, true));
        let result = talk.turns.iter().find(|t| t.role == Role::Tool).unwrap();
        assert!(result.content.starts_with("firstx") && result.content.contains(CUT) && result.content.ends_with("xlast"));
        assert!(talk.turns.last().unwrap().content == "Keep the save files" && talk.turns[0].content.starts_with("Instructions"));
        assert_eq!(talk.make_room(40_000, ""), Made::default(), "it fits now");
        // Only one step so far, so nothing older can be shortened.
        let mut talk = Talk::new(vec![Turn::user("Instructions")]);
        talk.turns.extend(step(1, 1, 90_000));
        assert_eq!((talk.make_room(40_000, ""), talk.size() <= 30_000), (Made { steps: 0, cut: 1 }, true));
        // Shorter older steps are enough.
        let mut talk = Talk::new(vec![Turn::user("Instructions")]);
        for at in 0..6 {
            talk.turns.extend(step(at, 1, 9000));
        }
        assert_eq!(talk.make_room(40_000, ""), Made { steps: 4, cut: 0 });
        // With a large limit most of it stays free, but some steps are kept beside long instructions too.
        for (instructions, kept) in [(10, 11), (90_000, 5)] {
            let mut talk = Talk::new(vec![Turn::user("x".repeat(instructions))]);
            for at in 0..45 {
                talk.turns.extend(step(at, 1, 9000));
            }
            assert_eq!(talk.make_room(400_000, ""), Made { steps: 45 - kept, cut: 0 });
            assert!(talk.size() < 200_000, "{}", talk.size());
        }
    }

    #[test]
    fn says_what_made_room() {
        let note = |steps, cut| shortened_note(Made { steps, cut });
        assert_eq!([note(3, 0), note(1, 0), note(0, 1), note(2, 4)], ["Shortened 3 earlier steps to make room", "Shortened 1 earlier step to make room", "Cut 1 long result to make room", "Shortened 2 earlier steps and cut 4 long results to make room"]);
    }

    #[test]
    fn knows_when_a_request_was_too_long() {
        use agent_room_agents::AgentError;
        let problem = |text: &str| too_long(&Trouble::Agent(AgentError::new(text)));
        for text in ["Prompt is too long", "prompt is too long: 213462 tokens > 200000 maximum", "Your input exceeds the context window of this model", "context_length_exceeded", "This model's maximum context length is 128000 tokens", "The input token count (1100000) exceeds the maximum number of tokens allowed", "request too large"] {
            assert!(problem(text), "{text}");
        }
        for text in ["The request took too long", "You have reached your limit", "Invalid request", "Try again later. The service is too busy."] {
            assert!(!problem(text), "{text}");
        }
        assert!(!too_long(&Trouble::Agent(AgentError { rate_limit: true, ..AgentError::new("too many tokens per minute") })) && !too_long(&Trouble::Stopped));
    }

    #[test]
    fn the_same_steps_go_on_after_another_beginning() {
        let call = |id: &str| ToolCall { id: id.into(), name: "read_file".into(), ..Default::default() };
        let mut talk = Talk::new(vec![Turn::user(format!("A long beginning{}", "y".repeat(984)))]);
        for at in 0..4 {
            let calls = vec![call(&format!("a{at}")), call(&format!("b{at}"))];
            talk.turns.push(Turn { role: Role::Assistant, content: format!("Step {at}"), tool_calls: calls.clone(), ..Default::default() });
            talk.turns.extend(calls.iter().take(if at == 3 { 1 } else { 2 }).map(|call| Turn::result(call, "x".repeat(20))));
        }
        assert_eq!(talk.shorten(2200, ""), 2);
        let mut other = talk.after(vec![Turn::user("Short")]);
        // What was shortened comes along once, and the call without a result gets one.
        assert!(other.turns[0].content.starts_with("Short\n\n[This conversation grew too long") && other.turns[0].content.contains("You wrote: Step 1"));
        assert!(!other.turns[0].content.contains("A long beginning"));
        other.settle("Wait");
        assert_eq!(other.turns.iter().skip(1).map(|turn| (turn.tool_call_id.as_deref(), &turn.content[..4])).collect::<Vec<_>>(), [(None, "Step"), (Some("a2"), "xxxx"), (Some("b2"), "xxxx"), (None, "Step"), (Some("a3"), "xxxx"), (Some("b3"), "Wait")]);
        let size = other.turns.len();
        other.settle("Wait");
        assert_eq!(other.turns.len(), size);
        // The work's own conversation stays as it was.
        assert!(talk.turns[0].content.starts_with("A long beginning") && talk.turns.len() == 6);
    }
}
