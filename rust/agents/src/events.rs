//! Reads the event stream of an agent's command-line program: its reply, the files it opens, its plan and what it used.
//! Mirrors `electron/providers/cliEvents.ts`.
//!
//! One difference: a room tool that an agent asked for before its last message is kept for every agent, not only for
//! ChatGPT. Without that the request was lost, and the agent waited for a result that never came.

use crate::cancel::Cancel;
use crate::types::*;
use agent_room_core::json::{self, Num};
use agent_room_core::ledger::PlanWindow;
use agent_room_core::model::*;
use agent_room_core::usage::{Count, Report, Source, Usage};
use regex::Regex;
use serde_json::Value;
use std::collections::HashMap;

pub(crate) const TOOL_START: &str = "<<<TOOL_CALL>>>";
pub(crate) const TOOL_END: &str = "<<<END_TOOL_CALL>>>";

pub const ENDED_EARLY: &str = "The CLI response ended early.";
pub const EMPTY_GEMINI_REPLY: &str = "Gemini finished without returning an answer. Retry this response.";

/// How much of a long reply is shown while it is written.
const SHOWN: usize = 8000;

macro_rules! patterns {
    ($($name:ident = $text:expr;)*) => {
        $(static $name: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new($text).expect("valid pattern"));)*
    };
}
pub(crate) use patterns;

patterns! {
    ROOM_REQUEST = r"(?s)<<<TOOL_CALL>>>.*?<<<END_TOOL_CALL>>>";
    LISTS = r#"(?i)(?:^|[\s'"])(ls|Get-ChildItem|rg\s+--files)(?:\s|$|["'])"#;
    READS = r#"(?i)(?:^|[\s'"])(?:cat|Get-Content)\s+(?:-(?:Raw|LiteralPath|Path)\s+)*(?:'([0-9a-z_ ./\\:-]+)'|"([0-9a-z_ ./\\:-]+)"|([0-9a-z_./\\:][0-9a-z_./\\:-]*))"#;
    SEARCHES = r#"(?i)(?:^|[\s'"])(?:rg|grep|Select-String)\s+(?:-[0-9a-z_-]+\s+)*(?:'([^'\r\n]+)'|"([^"\r\n]+)"|([0-9a-z_./:][0-9a-z_./:-]*))"#;
    DENIED_READ = r"(?i)^(read_file|view_file)(?-u:\b)";
}

/// Text at this place in an event, or nothing.
fn field(value: &Value) -> &str {
    value.as_str().unwrap_or("")
}

fn first<'a>(fields: &[&'a Value]) -> &'a str {
    fields.iter().map(|f| field(f)).find(|f| !f.is_empty()).unwrap_or("")
}

fn or(text: &str, otherwise: &str) -> String {
    if text.is_empty() { otherwise } else { text }.to_owned()
}

/// Whether JavaScript would count this as true.
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(set) => *set,
        Value::Number(number) => number.as_f64() != Some(0.0),
        Value::String(text) => !text.is_empty(),
        _ => true,
    }
}

/// A number, also when the agent wrote it as text.
fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
    .filter(|n: &f64| n.is_finite())
}

fn shown(number: f64) -> String {
    serde_json::to_string(&Num(number)).unwrap_or_default()
}

/// Only recognizable file operations are named. Raw shell arguments, tool output and reasoning never reach the room.
fn command_action(command: &str) -> (WorkKind, String) {
    let found = |pattern: &Regex| {
        pattern.captures(command).and_then(|c| c.iter().skip(1).flatten().next().map(|m| m.as_str().to_owned()))
    };
    if LISTS.is_match(command) {
        (WorkKind::List, "Project files".into())
    } else if let Some(file) = found(&READS) {
        (WorkKind::Read, file)
    } else if let Some(text) = found(&SEARCHES) {
        (WorkKind::Search, format!("“{text}”"))
    } else {
        (WorkKind::Command, "CLI command".into())
    }
}

fn same_request(a: &str, b: &str) -> bool {
    a.split_whitespace().flat_map(str::chars).eq(b.split_whitespace().flat_map(str::chars))
}

fn requests(text: &str) -> impl Iterator<Item = &str> {
    ROOM_REQUEST.find_iter(text).map(|found| found.as_str())
}

/// The path to show for a file: from the project folder, or only its name when it is somewhere else.
fn shown_path(cwd: Option<&str>, target: &str) -> String {
    fn drive(path: &str) -> Option<char> {
        let bytes = path.as_bytes();
        (bytes.len() > 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && matches!(bytes[2], b'/' | b'\\'))
            .then(|| bytes[0].to_ascii_lowercase() as char)
    }
    let Some(cwd) = cwd.filter(|c| !c.is_empty()) else { return target.to_owned() };
    let windows = cfg!(windows) || drive(cwd).is_some();
    let separator = |c: char| c == '/' || (windows && c == '\\');
    if !target.starts_with(separator) && !(windows && drive(target).is_some()) {
        return target.to_owned();
    }
    fn parts(path: &str, separator: impl Fn(char) -> bool, windows: bool) -> Vec<&str> {
        let mut parts = Vec::new();
        for (i, part) in path.split(separator).enumerate() {
            match part {
                "" | "." => {}
                ".." => drop(parts.pop()),
                // The drive is compared on its own.
                _ if windows && i == 0 && part.ends_with(':') => {}
                _ => parts.push(part),
            }
        }
        parts
    }
    let network = |path: &str| windows && path.starts_with(separator) && path[1..].starts_with(separator);
    let (root, file) = (parts(cwd, separator, windows), parts(target, separator, windows));
    let same_drive = network(cwd) == network(target) && drive(target).is_none_or(|d| Some(d) == drive(cwd));
    let same = |(a, b): (&&str, &&str)| if windows { a.to_lowercase() == b.to_lowercase() } else { a == b };
    if same_drive && file.len() >= root.len() && root.iter().zip(&file).all(same) {
        file[root.len()..].join("/")
    } else {
        file.last().copied().unwrap_or_default().to_owned()
    }
}

/// A call to an agent's plan tool. It waits for its result, so a call the agent's program rejected never shows.
enum PlanCall {
    Steps(PlanSource, Vec<PlanStep>),
    Create(Value),
    Update(Value),
    List,
}

pub struct Outcome {
    pub text: String,
    pub model: String,
    /// Nothing in it when the program didn't get to its report.
    pub spent: Spent,
    pub error: Option<String>,
}

/// What one of the requests that Claude Code makes during its turn reported.
struct Inner {
    id: String,
    usage: Value,
    /// Its output is final. Until then the count is only a start.
    ended: bool,
    helper: bool,
}

pub struct CliEvents {
    provider: ProviderId,
    cwd: Option<String>,
    /// Gemini inspects the project with its own tools, so it needs none from the room.
    native_review: bool,
    watch: Watch,
    cancel: Cancel,

    buffer: Vec<u8>,
    text: String,
    model: String,
    error: String,
    completed: bool,
    /// Whether the program wrote any events at all.
    heard: bool,
    report: Option<Report>,
    /// What parts of the turn reported, for one that never ends: requests of Claude Code, or steps of Antigravity.
    inner: Vec<Inner>,
    shortened: Vec<Shortened>,
    plan_windows: Vec<PlanWindow>,
    charged: bool,
    pending: Vec<(String, u32)>,
    steps: u32,

    plan_calls: HashMap<String, PlanCall>,
    /// Claude Code changes one task at a time. The list stays in creation order.
    claude_tasks: Vec<(String, PlanStep)>,
    last_plan: Option<PlanUpdate>,
    /// Room tool requests from the agent's earlier messages in this run.
    asked: Vec<String>,

    /// The program's own name for the conversation.
    session: String,
    /// What the conversation had used before this run, when it isn't new.
    earlier: Option<Value>,
    agy_step: Option<i64>,
    agy_finished: Vec<String>,
    blocked_read: bool,
    following_up: bool,
    /// How many parts of a long message Antigravity doesn't have yet. It only confirms the ones before the last.
    parts_left: usize,
}

impl CliEvents {
    pub fn new(request: &Request, native_review: bool) -> Self {
        CliEvents {
            provider: request.provider.clone(),
            cwd: request.cwd.clone(),
            native_review,
            watch: request.watch.clone(),
            cancel: request.cancel.clone(),
            buffer: Vec::new(),
            text: String::new(),
            model: String::new(),
            error: String::new(),
            completed: false,
            heard: false,
            report: None,
            inner: Vec::new(),
            shortened: Vec::new(),
            plan_windows: Vec::new(),
            charged: false,
            pending: Vec::new(),
            steps: 0,
            plan_calls: HashMap::new(),
            claude_tasks: Vec::new(),
            last_plan: None,
            asked: Vec::new(),
            session: String::new(),
            earlier: None,
            agy_step: None,
            agy_finished: Vec::new(),
            blocked_read: false,
            following_up: false,
            parts_left: 0,
        }
    }

    /// The program carries on in a conversation that used this much, and where the agent had this to-do list.
    pub(crate) fn carry_on(&mut self, earlier: Option<Value>, tasks: Vec<(String, PlanStep)>) {
        (self.earlier, self.claude_tasks) = (earlier, tasks);
    }

    pub(crate) fn session(&self) -> &str {
        &self.session
    }

    pub(crate) fn tasks(&self) -> &[(String, PlanStep)] {
        &self.claude_tasks
    }

    pub fn heard(&self) -> bool {
        self.heard
    }

    pub fn turn_complete(&self) -> bool {
        self.completed
    }

    /// The agent was asked for its final answer, so any further tool requests are ignored.
    pub fn answer_only(&self) -> bool {
        self.following_up
    }

    pub fn blocked(&self) -> bool {
        self.blocked_read
    }

    /// This many more parts of the message follow.
    pub(crate) fn in_parts(&mut self, more: usize) {
        self.parts_left = more;
    }

    /// True when Antigravity has confirmed a part and waits for the next one. The confirmation is no answer.
    pub(crate) fn next_part(&mut self) -> bool {
        if !self.completed || self.parts_left == 0 || !self.error.is_empty() || self.cancel.is_set() {
            return false;
        }
        self.interrupt_pending();
        self.parts_left -= 1;
        self.next_turn();
        true
    }

    fn next_turn(&mut self) {
        self.completed = false;
        self.error.clear();
        self.text.clear();
        self.asked.clear();
        self.agy_step = None;
    }

    /// Antigravity gives one result per prompt, with cumulative usage. Keep the original conversation, finished actions
    /// and counters for one final turn. True when that turn is needed.
    pub fn begin_answer_follow_up(&mut self) -> bool {
        // Stay in this conversation if a native review nevertheless asks for another room tool. A new process would
        // lose everything it has read.
        let asks = |text: &str| text.contains(TOOL_START) && text.contains(TOOL_END);
        let requested = self.native_review && self.error.is_empty() && (asks(&self.text) || (self.text.trim().is_empty() && !self.asked.is_empty()));
        if !self.completed || !(self.blocked_read || requested) || self.following_up || self.cancel.is_set() {
            return false;
        }
        self.interrupt_pending();
        self.following_up = true;
        self.next_turn();
        let target = if self.blocked_read { "available evidence after a blocked read" } else { "available project evidence" };
        self.start("agy-summary", WorkKind::Review, target);
        true
    }

    /// Takes output as it arrives. A piece may end anywhere, also in the middle of a character.
    pub fn write(&mut self, chunk: &[u8]) {
        if self.cancel.is_set() {
            return;
        }
        self.buffer.extend_from_slice(chunk);
        let Some(end) = self.buffer.iter().rposition(|b| *b == b'\n') else { return };
        let rest = self.buffer.split_off(end + 1);
        let lines = std::mem::replace(&mut self.buffer, rest);
        for line in String::from_utf8_lossy(&lines).lines() {
            if line.trim_start().starts_with('{')
                && let Ok(event) = json::parse::<Value>(line)
            {
                self.heard |= event["type"].is_string() || event["event"].is_string();
                self.event(&event);
            }
        }
    }

    fn event(&mut self, event: &Value) {
        match self.provider {
            ProviderId::Claude => self.claude(event),
            ProviderId::ChatGpt => self.codex(event),
            _ if event["event"].is_string() => self.antigravity(event),
            _ => self.gemini(event),
        }
    }

    /// Starts the next part of the reply. Requests in the part before it still count.
    fn replace(&mut self, text: impl Into<String>) {
        let before = std::mem::replace(&mut self.text, text.into());
        for request in requests(&before) {
            if !self.asked.iter().any(|earlier| same_request(earlier, request)) {
                self.asked.push(request.to_owned());
            }
        }
    }

    fn preview(&mut self) {
        if self.parts_left > 0 {
            return;
        }
        self.watch.tell(Event::Writing);
        let visible = self.text.split(TOOL_START).next().unwrap_or("").trim_end();
        if !visible.is_empty() && self.watch.progress {
            self.watch.tell(Event::Progress(tail(visible, SHOWN).to_owned()));
        }
    }

    fn start(&mut self, id: &str, kind: WorkKind, target: &str) {
        if id.is_empty() || !self.watch.work || self.pending.iter().any(|(open, _)| open == id) {
            return;
        }
        let mut target = shown_path(self.cwd.as_deref(), target);
        if target.is_empty() {
            target = "Workspace".into();
        }
        self.steps += 1;
        self.pending.push((id.to_owned(), self.steps));
        self.watch.tell(Event::Step { id: self.steps, kind, target });
    }

    fn close(&mut self, id: &str, detail: &str, state: StepState) {
        if let Some(at) = self.pending.iter().position(|(open, _)| open == id) {
            let (_, step) = self.pending.remove(at);
            self.watch.tell(Event::StepDone { id: step, detail: detail.to_owned(), state });
        }
    }

    fn finish(&mut self, id: &str, failed: bool) {
        let (detail, state) = if failed { ("Failed", StepState::Failed) } else { ("Completed", StepState::Done) };
        self.close(id, detail, state);
    }

    fn interrupt_pending(&mut self) {
        for (_, id) in std::mem::take(&mut self.pending) {
            self.watch.tell(Event::StepDone { id, detail: "Interrupted".into(), state: StepState::Stopped });
        }
    }

    fn tool(&mut self, id: &str, name: &str, args: &Value) {
        let file = first(&[&args["file_path"], &args["path"], &args["dir_path"]]);
        match name.to_lowercase().as_str() {
            "read" | "read_file" | "read_many_files" => {
                let from = number(&args["offset"]).filter(|n| *n > 0.0).unwrap_or(1.0);
                let lines = number(&args["limit"]).filter(|n| *n > 0.0).map(|limit| format!(" · lines {}–{}", shown(from), shown(from + limit - 1.0)));
                self.start(id, WorkKind::Read, &(or(file, "Project files") + &lines.unwrap_or_default()));
            }
            "grep" | "glob" | "search_file_content" => {
                self.start(id, WorkKind::Search, &or(first(&[&args["pattern"], &args["query"]]), "Project files"));
            }
            "list_directory" => self.start(id, WorkKind::List, &or(file, "Project folder")),
            "bash" | "run_shell_command" => {
                let (kind, target) = command_action(field(&args["command"]));
                self.start(id, kind, &target);
            }
            _ => {}
        }
    }

    fn usage(&mut self, source: Source, raw: Value) {
        let report = match &self.earlier {
            Some(earlier) => Report::continued(source, raw, earlier, &self.steps_used()),
            None => Report::new(source, raw),
        };
        self.report = report.filter(|report| !report.usage().is_missing()).or(self.report.take());
    }

    fn inner(&mut self, id: &str, usage: &Value, ended: bool, helper: bool) {
        if !usage.is_object() {
            return;
        }
        match self.inner.iter_mut().find(|known| known.id == id) {
            // Claude Code repeats a message for each of its parts, with the same usage.
            Some(known) if !known.ended || ended => {
                if let (Some(known), Some(usage)) = (known.usage.as_object_mut(), usage.as_object()) {
                    known.extend(usage.clone());
                }
                known.ended |= ended;
            }
            Some(_) => {}
            None => self.inner.push(Inner { id: id.to_owned(), usage: usage.clone(), ended, helper }),
        }
    }

    /// Claude Code's own requests, one at a time, and what it says about its plan.
    fn claude_usage(&mut self, e: &Value) {
        let helper = truthy(&e["parent_tool_use_id"]);
        match (field(&e["type"]), field(&e["subtype"])) {
            ("stream_event", _) => {
                let event = &e["event"];
                match field(&event["type"]) {
                    "message_start" => {
                        self.context_after(&event["message"]["usage"], helper);
                        self.inner(field(&event["message"]["id"]), &event["message"]["usage"], false, helper);
                    }
                    "message_delta" => {
                        if let Some(id) = self.inner.iter().rev().find(|i| i.helper == helper).map(|i| i.id.clone()) {
                            self.inner(&id, &event["usage"], true, helper);
                        }
                    }
                    _ => {}
                }
            }
            ("assistant", _) => {
                self.context_after(&e["message"]["usage"], helper);
                self.inner(field(&e["message"]["id"]), &e["message"]["usage"], false, helper);
            }
            ("system", "init") => {
                self.session = field(&e["session_id"]).to_owned();
                self.charged |= !matches!(field(&e["apiKeySource"]), "" | "none" | "oauth");
            }
            ("system", "compact_boundary") => {
                let about = &e["compact_metadata"];
                let size = |name: &str| about[name].as_u64().map_or(Count::Missing, Count::Exact);
                self.shortened.push(Shortened { automatic: about["trigger"] != "manual", before: size("pre_tokens"), after: size("post_tokens") });
            }
            ("rate_limit_event", _) => {
                let info = &e["rate_limit_info"];
                self.charged |= info["isUsingOverage"] == true;
                let window = |(name, w): (&String, &Value)| {
                    let used = w["utilization"].as_f64().filter(|n| n.is_finite() && *n >= 0.0)?;
                    Some(PlanWindow { name: name.clone(), percent: (used * 100.0).round() as u32, resets_at: w["resetsAt"].as_u64() })
                };
                let windows: Vec<_> = info["unifiedWindows"].as_object().into_iter().flatten().filter_map(window).collect();
                if !windows.is_empty() {
                    self.plan_windows = windows;
                }
            }
            _ => {}
        }
    }

    /// The first request after a compaction shows how large the conversation is now.
    fn context_after(&mut self, usage: &Value, helper: bool) {
        if let Some(last) = self.shortened.last_mut().filter(|s| s.after.is_missing() && !helper)
            && let Some(report) = Report::new(Source::ClaudeApi, usage.clone())
        {
            last.after = report.usage().input;
        }
    }

    /// Everything the program said it used, also when it was stopped on the way.
    fn spent(&self) -> Spent {
        let known = Spent { shortened: self.shortened.clone(), plan: self.plan_windows.clone(), charged: self.charged, ..Default::default() };
        if let Some(report) = &self.report {
            return Spent { usage: report.usage(), report: Some(report.clone()), ..known };
        }
        let usage = self.steps_used();
        // A sum of parts isn't a report of the provider's own, so it isn't kept as one.
        Spent { usage, ..known }
    }

    /// What the requests of this run used so far, as far as the program told.
    fn steps_used(&self) -> Usage {
        let source = if self.provider == ProviderId::Claude { Source::ClaudeApi } else { Source::Antigravity };
        let mut usage = Usage::default();
        for inner in &self.inner {
            let Some(report) = Report::new(source, inner.usage.clone()) else { continue };
            let mut part = report.usage();
            if part.is_missing() {
                continue;
            }
            if !inner.ended {
                part.output = Count::About(part.output.known().unwrap_or(0));
            }
            usage.add(&part);
        }
        if let (Count::About(n), Some(false)) = (usage.output, self.inner.last().map(|i| i.ended)) {
            usage.output = Count::About(n + estimate_tokens(&self.text));
        }
        usage
    }

    fn fail(&mut self, message: &str, otherwise: &str) {
        self.error = or(message, otherwise);
    }

    fn claude(&mut self, e: &Value) {
        self.claude_usage(e);
        // A subagent's messages aren't the reply.
        if truthy(&e["parent_tool_use_id"]) {
            return;
        }
        match field(&e["type"]) {
            "stream_event" => {
                let event = &e["event"];
                if event["type"] == "message_start" {
                    self.replace("");
                }
                if event["delta"]["type"] == "text_delta" {
                    self.text.push_str(field(&event["delta"]["text"]));
                    self.preview();
                }
            }
            kind @ ("assistant" | "user") => {
                let message = &e["message"];
                if kind == "assistant" && !field(&message["model"]).is_empty() {
                    self.model = field(&message["model"]).to_owned();
                }
                let Some(parts) = message["content"].as_array() else { return };
                let only_result = parts.iter().filter(|p| p["type"] == "tool_result").count() == 1;
                for part in parts {
                    if part["type"] == "tool_use" {
                        let (id, name) = (field(&part["id"]), field(&part["name"]));
                        self.tool(id, name, &part["input"]);
                        self.claude_plan_call(id, name, &part["input"]);
                    }
                    if part["type"] == "tool_result" {
                        let (id, failed) = (field(&part["tool_use_id"]), truthy(&part["is_error"]));
                        self.finish(id, failed);
                        // tool_use_result is the structured result of the message's only tool result.
                        self.claude_plan_result(id, !failed, if only_result { &e["tool_use_result"] } else { &Value::Null });
                    }
                }
            }
            "result" => {
                self.completed = true;
                if truthy(&e["is_error"]) || e["subtype"] != "success" {
                    self.fail(first(&[&e["result"], &e["errors"][0]]), "Claude stopped before completing the response.");
                } else {
                    self.replace(field(&e["result"]));
                }
                let keep = ["usage", "modelUsage", "total_cost_usd", "num_turns"];
                self.usage(Source::ClaudeCli, keep.into_iter().filter(|name| !e[*name].is_null()).map(|name| (name.to_owned(), e[name].clone())).collect());
            }
            _ => {}
        }
    }

    fn codex(&mut self, e: &Value) {
        let item = &e["item"];
        match field(&e["type"]) {
            "thread.started" => self.session = field(&e["thread_id"]).to_owned(),
            "turn.completed" => {
                self.completed = true;
                self.usage(Source::Codex, e["usage"].clone());
            }
            "turn.failed" => self.fail(field(&e["error"]["message"]), "Codex failed to complete the turn."),
            stage @ ("item.started" | "item.updated" | "item.completed") => {
                let (id, ended) = (field(&item["id"]), stage == "item.completed");
                match field(&item["type"]) {
                    // Codex's running to-do list. It reports only whether each step is done.
                    "todo_list" => {
                        if let Some(items) = item["items"].as_array() {
                            let step = |entry: &Value| PlanStep {
                                text: field(&entry["text"]).to_owned(),
                                status: if entry["completed"] == true { PlanStatus::Completed } else { PlanStatus::Pending },
                                ..Default::default()
                            };
                            self.plan(PlanUpdate { source: PlanSource::Codex, steps: items.iter().map(step).collect(), done_only: true });
                        }
                    }
                    "command_execution" if stage != "item.updated" => {
                        let (kind, target) = command_action(field(&item["command"]));
                        self.start(id, kind, &target);
                        if ended {
                            self.finish(id, item["status"] == "failed" || truthy(&item["exit_code"]));
                        }
                    }
                    // Its own connectors and apps, such as one that edits files on the PC. Only their names are shown.
                    "mcp_tool_call" if stage != "item.updated" => {
                        let names: Vec<_> = [field(&item["server"]), field(&item["tool"])].into_iter().filter(|n| !n.is_empty()).collect();
                        let name = if names.is_empty() { "Tool".into() } else { names.join(" · ") };
                        self.start(id, WorkKind::Command, &(name + " (connector)"));
                        if ended {
                            self.finish(id, item["status"] == "failed" || truthy(&item["error"]));
                        }
                    }
                    "agent_message" if ended => {
                        self.replace(field(&item["text"]));
                        self.preview();
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    /// Antigravity (agy) wraps its events unlike the Gemini CLI. Only public answer text and the final response can
    /// become part of the reply.
    fn antigravity(&mut self, e: &Value) {
        let kind = field(&e["event"]);
        if kind == "init" {
            if self.session.is_empty() {
                self.session = field(&e["conversation_id"]).to_owned();
                self.model = field(&e["init"]["model"]).to_owned();
            }
            return;
        }
        let data = if kind == "result" { &e["result"] } else { &e["step_update"] };
        let conversation = first(&[&data["conversation_id"], &e["conversation_id"]]);
        let other = !conversation.is_empty() && !self.session.is_empty() && conversation != self.session;
        if other || self.completed {
            return;
        }
        if kind == "result" {
            return self.antigravity_result(data);
        }
        if kind != "step_update" {
            return;
        }
        let index = data["step_index"].as_i64();
        if data["usage"].is_object() {
            self.inner(&index.unwrap_or_default().to_string(), &data["usage"], true, false);
        }
        let step_type = field(&data["step_type"]);
        if step_type == "agent_response" || (!truthy(&data["step_type"]) && truthy(&data["text_delta"])) {
            if index.is_some() && self.agy_step != index {
                self.replace("");
            }
            self.agy_step = index;
            let delta = field(&data["text_delta"]);
            if !delta.is_empty() {
                self.text.push_str(delta);
                self.preview();
            }
            return;
        }
        let Some(index) = index.filter(|_| step_type == "tool") else { return };
        let id = format!("agy-{index}");
        if self.agy_finished.contains(&id) {
            return;
        }
        let info = &data["tool_info"];
        let args = &info["parameters"];
        let name = first(&[&data["tool_name"], &info["name"]]);
        let file = first(&[&args["Path"], &args["AbsolutePath"], &args["DirectoryPath"], &args["path"]]);
        if !self.pending.iter().any(|(open, _)| *open == id) {
            self.replace("");
                match name {
                "view_file" | "read_file" => self.start(&id, WorkKind::Read, &or(file, "Project files")),
                "list_dir" => self.start(&id, WorkKind::List, &or(file, "Project folder")),
                "grep_search" | "find_by_name" => {
                    self.start(&id, WorkKind::Search, &or(first(&[&args["Query"], &args["Pattern"], &args["query"]]), "Project files"));
                }
                "run_command" => {
                    let (kind, target) = command_action(field(&args["CommandLine"]));
                    self.start(&id, kind, &target);
                }
                _ => self.tool(&id, name, args),
            }
        }
        let state = field(&data["state"]);
        if !matches!(state, "DONE" | "ERROR" | "FAILED" | "CANCELLED" | "CANCELED" | "STOPPED") {
            return;
        }
        if matches!(state, "ERROR" | "FAILED") || truthy(&info["error"]) {
            self.close(&id, "Failed", StepState::Failed);
        } else if state != "DONE" {
            self.close(&id, "Stopped", StepState::Stopped);
        } else {
            let from = number(&args["StartLine"]).filter(|n| *n != 0.0).unwrap_or(1.0);
            let lines = number(&args["EndLine"]).filter(|to| to.fract() == 0.0 && *to >= from).map(|to| format!("Lines {}–{}", shown(from), shown(to)));
            self.close(&id, lines.as_deref().unwrap_or("Completed"), StepState::Done);
        }
        self.agy_finished.push(id);
    }

    fn antigravity_result(&mut self, data: &Value) {
        self.completed = true;
        self.usage(Source::Antigravity, data["usage"].clone());
        let response = field(&data["response"]);
        if !response.trim().is_empty() {
            self.replace(response);
        }
        let status = field(&data["status"]).to_uppercase();
        if truthy(&data["error"]) || (truthy(&data["status"]) && status != "SUCCESS") {
            self.fail(first(&[&data["error"], &data["error"]["message"]]), "Gemini could not complete the response.");
        } else if self.parts_left == 0 && self.text.trim().is_empty() && (self.asked.is_empty() || self.following_up) {
            let denied = data["denied_actions"].as_array().is_some_and(|items| items.iter().any(|item| DENIED_READ.is_match(field(&item["action"]))));
            self.blocked_read |= status == "SUCCESS" && denied;
            self.error = match (self.blocked_read, self.following_up) {
                (true, true) => "Gemini returned no answer after a blocked read and one follow-up. Attach the relevant files or paste the missing section in a new message.",
                (true, false) => "Gemini returned no answer. A file read was blocked.",
                _ => EMPTY_GEMINI_REPLY,
            }
            .into();
        }
        if self.following_up {
            self.finish("agy-summary", !self.error.is_empty());
        }
    }

    fn gemini(&mut self, e: &Value) {
        match field(&e["type"]) {
            "init" => self.model = field(&e["model"]).to_owned(),
            "message" if e["role"] == "assistant" => {
                if !truthy(&e["delta"]) {
                    self.replace("");
                }
                self.text.push_str(field(&e["content"]));
                self.preview();
            }
            "tool_use" => {
                let id = field(&e["tool_id"]);
                self.tool(id, field(&e["tool_name"]), &e["parameters"]);
                if let Some(todos) = e["parameters"]["todos"].as_array().filter(|_| e["tool_name"] == "write_todos") {
                    let step = |todo: &Value| PlanStep { text: field(&todo["description"]).to_owned(), status: field(&todo["status"]).into(), ..Default::default() };
                    self.plan_calls.insert(id.to_owned(), PlanCall::Steps(PlanSource::Gemini, todos.iter().map(step).collect()));
                }
                self.replace("");
            }
            "tool_result" => {
                let id = field(&e["tool_id"]);
                self.finish(id, e["status"] == "error");
                if let Some(PlanCall::Steps(source, steps)) = self.plan_calls.remove(id)
                    && e["status"] == "success"
                {
                    self.plan(PlanUpdate { source, steps, done_only: false });
                }
            }
            "result" => {
                self.completed = true;
                if e["status"] == "error" {
                    self.fail(field(&e["error"]["message"]), "Gemini failed to complete the turn.");
                }
                self.usage(Source::GeminiCli, e["stats"].clone());
            }
            _ => {}
        }
    }

    fn plan(&mut self, update: PlanUpdate) {
        if self.watch.plan && !self.cancel.is_set() && self.last_plan.as_ref() != Some(&update) {
            self.last_plan = Some(update.clone());
            self.watch.tell(Event::Plan(update));
        }
    }

    /// Older Claude Code versions send the whole list with TodoWrite. Newer ones offer TaskCreate, TaskUpdate and
    /// TaskList instead, which name tasks by the IDs in their results.
    fn claude_plan_call(&mut self, id: &str, name: &str, input: &Value) {
        if id.is_empty() {
            return;
        }
        let call = match name {
            "TodoWrite" => {
                let Some(todos) = input["todos"].as_array() else { return };
                let step = |todo: &Value| PlanStep {
                    text: field(&todo["content"]).to_owned(),
                    status: field(&todo["status"]).into(),
                    active_text: Some(field(&todo["activeForm"]).to_owned()),
                    ..Default::default()
                };
                PlanCall::Steps(PlanSource::Claude, todos.iter().map(step).collect())
            }
            "TaskCreate" => PlanCall::Create(input.clone()),
            "TaskUpdate" => PlanCall::Update(input.clone()),
            "TaskList" => PlanCall::List,
            _ => return,
        };
        self.plan_calls.insert(id.to_owned(), call);
    }

    fn claude_plan_result(&mut self, id: &str, succeeded: bool, result: &Value) {
        let Some(call) = self.plan_calls.remove(id).filter(|_| succeeded) else { return };
        let set = |text: &str| Some(text.to_owned()).filter(|t| !t.is_empty());
        match call {
            PlanCall::Steps(source, steps) => return self.plan(PlanUpdate { source, steps, done_only: false }),
            PlanCall::Create(input) => {
                let id = field(&result["task"]["id"]);
                // Without the ID a later update could not find the task, so the step would never change.
                if id.is_empty() {
                    return;
                }
                let step = PlanStep {
                    id: Some(id.to_owned()),
                    text: first(&[&result["task"]["subject"], &input["subject"]]).to_owned(),
                    active_text: set(field(&input["activeForm"])),
                    ..Default::default()
                };
                match self.claude_tasks.iter_mut().find(|(known, _)| known == id) {
                    Some((_, task)) => *task = step,
                    None => self.claude_tasks.push((id.to_owned(), step)),
                }
            }
            PlanCall::Update(input) => {
                let id = field(&input["taskId"]);
                let Some(at) = self.claude_tasks.iter().position(|(known, _)| known == id).filter(|_| result["success"] != false) else { return };
                if input["status"] == "deleted" {
                    self.claude_tasks.remove(at);
                } else {
                    let task = &mut self.claude_tasks[at].1;
                    task.text = set(field(&input["subject"])).unwrap_or(std::mem::take(&mut task.text));
                    task.active_text = set(field(&input["activeForm"])).or(task.active_text.take());
                    let status = PlanStatus::from(field(&input["status"]));
                    if status.known() {
                        task.status = status;
                    }
                }
            }
            PlanCall::List => {
                let Some(tasks) = result["tasks"].as_array() else { return };
                let before = std::mem::take(&mut self.claude_tasks);
                for task in tasks {
                    let (id, status) = (field(&task["id"]), PlanStatus::from(field(&task["status"])));
                    if id.is_empty() || !status.known() {
                        continue;
                    }
                    let active_text = before.iter().find(|(known, _)| known == id).and_then(|(_, step)| step.active_text.clone());
                    let step = PlanStep { id: Some(id.to_owned()), text: field(&task["subject"]).to_owned(), status, active_text, ..Default::default() };
                    self.claude_tasks.retain(|(known, _)| known != id);
                    self.claude_tasks.push((id.to_owned(), step));
                }
            }
        }
        let steps = self.claude_tasks.iter().map(|(_, step)| step.clone()).collect();
        self.plan(PlanUpdate { source: PlanSource::Claude, steps, done_only: false });
    }

    /// Call this once the program has ended.
    pub fn end(&mut self) -> Outcome {
        self.write(b"\n");
        self.interrupt_pending();
        let mut text = self.text.trim().to_owned();
        for earlier in &self.asked {
            if !requests(&self.text).any(|again| same_request(again, earlier)) {
                if !text.is_empty() {
                    text.push_str("\n\n");
                }
                text.push_str(earlier);
            }
        }
        let error = if self.error.is_empty() && !self.completed { ENDED_EARLY } else { &self.error };
        Outcome {
            text,
            model: self.model.clone(),
            spent: self.spent(),
            error: Some(error.to_owned()).filter(|e| !e.is_empty()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(provider: ProviderId, events: &[Value]) -> Outcome {
        let mut stream = CliEvents::new(&Request { provider, ..Default::default() }, false);
        for event in events {
            stream.write(format!("{event}\r\n").as_bytes());
        }
        stream.end()
    }

    const ASK: &str = "<<<TOOL_CALL>>>\n{\"name\": \"read_file\", \"arguments\": {\"path\": \"a.ts\"}}\n<<<END_TOOL_CALL>>>";

    #[test]
    fn keeps_a_room_request_from_an_earlier_claude_message() {
        let start = json!({ "type": "stream_event", "event": { "type": "message_start" } });
        let says = |text: &str| json!({ "type": "stream_event", "event": { "delta": { "type": "text_delta", "text": text } } });
        let ended = |text: &str| json!({ "type": "result", "subtype": "success", "result": text });
        let out = run(ProviderId::Claude, &[start.clone(), says(&format!("Looking. {ASK}")), start.clone(), says("Waiting for it."), ended("Waiting for it.")]);
        assert_eq!((out.text, out.error), (format!("Waiting for it.\n\n{ASK}"), None));
        // The final result repeats the last message, so its request counts once.
        let same = format!("Looking. {ASK}");
        assert_eq!(run(ProviderId::Claude, &[start, says(&same), ended(&same)]).text, same);
    }

    #[test]
    fn keeps_a_room_request_that_gemini_made_before_using_its_own_tools() {
        let says = |step: u32, text: &str| json!({ "event": "step_update", "step_update": { "step_index": step, "step_type": "agent_response", "text_delta": text } });
        let reads = json!({ "event": "step_update", "step_update": { "step_index": 2, "step_type": "tool", "tool_name": "view_file", "state": "DONE" } });
        let done = |response: &str| json!({ "event": "result", "result": { "status": "SUCCESS", "response": response } });
        let out = run(ProviderId::Gemini, &[says(1, ASK), reads.clone(), says(3, "Done"), done("Done")]);
        assert_eq!(out.text, format!("Done\n\n{ASK}"));
        // An empty last message is no failure when the agent is waiting for the room.
        let out = run(ProviderId::Gemini, &[says(1, ASK), reads, done("")]);
        assert_eq!((out.text, out.error), (ASK.to_owned(), None));
    }

    #[test]
    fn names_files_from_the_project_folder() {
        let from = |target| shown_path(Some("C:\\Work\\App"), target);
        assert_eq!(from("c:/work/app/src/a.ts · lines 1–5"), "src/a.ts · lines 1–5");
        assert_eq!(from("C:\\Work\\App\\..\\Other\\key.txt"), "key.txt");
        assert_eq!(from("C:\\Work\\Apple\\a.ts"), "a.ts");
        assert_eq!(from("D:\\Work\\App\\a.ts"), "a.ts");
        assert_eq!(from("\\\\pc\\Work\\App\\a.ts"), "a.ts");
        assert_eq!((from("src/a.ts"), from("C:\\Work\\App")), ("src/a.ts".into(), String::new()));
    }
}
