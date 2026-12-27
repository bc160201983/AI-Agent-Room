//! Runs an agent through its command-line program. Mirrors `electron/providers/cliAdapters.ts`.
//!
//! Differences: a room tool request that isn't valid JSON, or that has no end, goes back to the agent as an error.
//! It used to stay in the reply as text, so the agent never learned that nothing had run.
//! Every request asks for events, because only they say what it used. Claude Code gets the conversation in separate
//! parts. Agents carry on in the conversation their own program keeps, which `carry` is about.

use crate::carry::{Known, Next};
use crate::events::{CliEvents, ENDED_EARLY, TOOL_END, TOOL_START, patterns};
use crate::find::{agent_program, is_agy};
use crate::pictures::{GONE, all, folders, opened};
use crate::process::{self, Ended, Heard, Input, Limits, Start};
use crate::types::*;
use agent_room_core::catalog::{self, ProviderMeta};
use agent_room_core::context::js_len;
use agent_room_core::model::{ConnectionMode, PlanStep, ProviderConfig, ProviderId};
use agent_room_core::rooms::now_ms;
use agent_room_core::usage::Count;
use serde_json::{Value, json};
use std::path::Path;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Limits for one reply. An agent that keeps reporting work may take long, one that goes silent may not.
#[derive(Clone, Copy, Debug)]
pub struct Times {
    pub total: Duration,
    pub silent: Duration,
    pub linger: Duration,
}

impl Default for Times {
    fn default() -> Self {
        Times { total: Duration::from_secs(30 * 60), silent: Duration::from_secs(4 * 60), linger: Duration::from_secs(10) }
    }
}

patterns! {
    BLANK_LINES = r"\n{3,}";
    CALL_NAME = r#""name"\s*:\s*"([0-9A-Za-z_-]{1,64})""#;
    EFFORT_ENDING = r"(?i)-(low|medium|high|xhigh|max)$";
    TOPS_AT_XHIGH = r"(?i)gemini-4-(neon|hydrogen)-";
    TOPS_AT_HIGH = r"(?i)gemini-4-carbon-|claude-";
    NO_CREDIT = r"(?i)insufficient_quota|credit balance is too low";
    LIMIT = r"(?i)(?-u:\b)429(?-u:\b)|rate.?limit|too many requests|(?-u:\b)quota(?-u:\b)|(?:hit|reached|exceeded) your [^.\n]{0,60}(?-u:\b)limit(?-u:\b)|(?-u:\b)(?:usage|session|weekly|daily|plan) limit(?-u:\b)";
    OUTAGE = concat!(
        r"(?i)overloaded|internal server error|bad gateway|service unavailable|gateway timeout|",
        r"connection (?:error|reset|refused|closed|lost|timed out)|unable to connect|stream disconnected|network (?:error|is unreachable)|",
        r"fetch failed|(?-u:\b)(?:ENOTFOUND|ECONNRESET|ECONNREFUSED|ETIMEDOUT|EAI_AGAIN)(?-u:\b)|(?-u:\b)(?:API Error|HTTP|status)(?: code)?[ :]+5[0-9][0-9](?-u:\b)");
    MAY_PASS = r"(?i)timeout|timed out|temporar|returned no answer|without returning an answer";
    NOT_WITH_CODEX = r"(?i)not supported when using Codex";
    NO_CODE_ASSIST = r"(?i)no longer supported for Gemini Code Assist";
    NOTHING_PRODUCED = r"(?i)^jetski:\s*no output produced";
    NO_SESSIONS = r"(?i)unknown option|session";
    COLORS = r"\x1b\[[0-9;]*m";
}

pub fn new_id() -> String {
    Uuid::new_v4().to_string()
}

/// Takes the room tool requests out of a reply.
pub fn parse_tool_calls(output: &str) -> (String, Vec<ToolCall>) {
    let mut calls = Vec::new();
    let mut text = String::new();
    let mut rest = output;
    while let Some(start) = rest.find(TOOL_START) {
        let inside = &rest[start + TOOL_START.len()..];
        let (body, after) = match inside.find(TOOL_END) {
            Some(end) => (&inside[..end], Some(&inside[end + TOOL_END.len()..])),
            None => (inside, None),
        };
        text.push_str(&rest[..start]);
        match read_call(body.trim()) {
            Some(call) => calls.push(call),
            // An agent that only explains the format isn't asking for anything.
            None => {
                let end = after.map_or(rest.len(), |after| rest.len() - after.len());
                text.push_str(&rest[start..end]);
            }
        }
        rest = after.unwrap_or("");
    }
    text.push_str(rest);
    (BLANK_LINES.replace_all(&text, "\n\n").trim().to_owned(), calls)
}

fn read_call(body: &str) -> Option<ToolCall> {
    // Models like to wrap JSON in a code block.
    let body = body.strip_prefix("```").map_or(body, |inner| inner.strip_prefix("json").unwrap_or(inner).trim_end_matches('`')).trim();
    if !body.starts_with('{') {
        return None;
    }
    let read = agent_room_core::json::parse::<Value>(body).ok();
    let name = read.as_ref().and_then(|call| call["name"].as_str()).map(str::trim).filter(|name| !name.is_empty());
    let mut call = ToolCall { id: new_id(), ..Default::default() };
    if let Some(name) = name {
        call.name = name.to_owned();
        call.arguments = read.as_ref().and_then(|call| call["arguments"].as_object()).cloned().unwrap_or_default();
    } else {
        call.name = CALL_NAME.captures(body).map_or("tool", |found| found.get(1).map_or("tool", |name| name.as_str())).to_owned();
        call.error = Some(UNREADABLE_CALL.to_owned());
    }
    Some(call)
}

/// How every conversation from this app begins.
pub(crate) const INSTRUCTIONS: &str = "=== SYSTEM INSTRUCTIONS ===";

pub fn build_prompt(request: &Request, with_tools: bool) -> String {
    prompt(request, with_tools, None)
}

fn prompt(request: &Request, with_tools: bool, next: Option<&Next>) -> String {
    let said = next.map_or(request, |next| &next.request);
    let mut parts = match next {
        None => before_conversation(request, with_tools),
        Some(next) => changed(next),
    };
    if next.is_none() {
        parts.push("=== CONVERSATION ===".into());
    }
    parts.extend(conversation(said).into_iter().map(|(_, part)| part));
    parts.extend(closed_note(request, with_tools));
    parts.extend(attached(said));
    parts.push("Respond concisely and directly to the latest user or tool output above.".into());
    parts.join("\n\n")
}

/// The prompt for Claude Code. What never changes comes first, and each step adds a part at the end. In real runs on
/// 25 December 2026 (version 2.1.358) an identical prompt came from the cache as a whole, but one that had grown did not:
/// only Claude Code's own instructions did, also with a `cache_control` mark on a part. So a conversation that goes on
/// goes on in Claude Code's own copy.
pub fn build_parts(request: &Request) -> Vec<String> {
    parts(request, None)
}

fn parts(request: &Request, next: Option<&Next>) -> Vec<String> {
    let said = next.map_or(request, |next| &next.request);
    let mut parts = if let Some(next) = next {
        let mut first = changed(next);
        first.extend(attached(said));
        if first.is_empty() { vec![] } else { vec![first.join("\n\n")] }
    } else {
        let mut first = before_conversation(request, true);
        first.extend(attached(request));
        first.push("The conversation so far follows. Respond concisely and directly to its latest user or tool output.".into());
        first.push("=== CONVERSATION ===".into());
        vec![first.join("\n\n")]
    };
    let mut before = None;
    for (role, text) in conversation(said) {
        match parts.last_mut().filter(|_| role == Role::Tool && matches!(before, Some(Role::Assistant | Role::Tool))) {
            // An answer and the results of its calls arrive together.
            Some(open) => *open += &format!("\n\n{text}"),
            None => parts.push(text),
        }
        before = Some(role);
    }
    parts.extend(closed_note(request, true));
    parts
}

fn before_conversation(request: &Request, with_tools: bool) -> Vec<String> {
    let mut parts = vec![format!("{INSTRUCTIONS}\n{}", request.system_prompt)];
    let (tools, _) = request.offered();
    if with_tools && !tools.is_empty() {
        parts.push(explain_tools(tools));
    }
    parts
}

/// The instructions for a conversation that knows other ones.
fn changed(next: &Next) -> Vec<String> {
    if next.rules.is_empty() { vec![] } else { vec![next.rules.clone()] }
}

fn closed_note(request: &Request, with_tools: bool) -> Option<String> {
    let (tools, open) = request.offered();
    (with_tools && !open && !tools.is_empty()).then(|| "[The room tools can no longer be used in this reply. Answer with what is already here.]".into())
}

/// The pictures the user attached. Codex gets the pictures themselves.
fn attached(request: &Request) -> Vec<String> {
    if request.images.is_empty() || request.provider == ProviderId::ChatGpt {
        return vec![];
    }
    let mut parts = vec!["The user attached these images in order. Inspect them with your native file reader. If an image is unavailable, explain that limitation.".to_owned()];
    parts.extend(request.images.iter().map(|image| image.path.display().to_string()));
    parts
}

fn conversation(request: &Request) -> Vec<(Role, String)> {
    let mut parts = Vec::new();
    let (opened, order) = (opened(request), all(request));
    for (at, turn) in request.messages.iter().enumerate() {
        match turn.role {
            Role::User => parts.push((Role::User, format!("[USER]\n{}", turn.content))),
            Role::Assistant => {
                let calls = turn.tool_calls.iter().map(|call| format!("\n\n[ASSISTANT TOOL REQUEST {}]\n{}", call.name, to_json(&call.arguments)));
                parts.push((Role::Assistant, format!("[ASSISTANT]\n{}{}", turn.content, calls.collect::<String>())));
            }
            Role::Tool => {
                let image = opened.iter().find(|(place, _)| *place == at).map(|(_, image)| *image);
                // Codex gets the pictures themselves, in this order. The others open the app's copy.
                let place = match image {
                    Some(image) if request.provider == ProviderId::ChatGpt => format!("\n[It is attached image {}.]", order.iter().position(|other| std::ptr::eq(*other, image)).map_or(0, |at| at + 1)),
                    Some(image) => format!("\n[Open this copy with your own native file reader to see it: {}]", image.path.display()),
                    None if turn.image.is_some() => GONE.into(),
                    None => String::new(),
                };
                parts.push((Role::Tool, format!("[TOOL RESULT: {}]\n{}{place}", turn.tool_name.as_deref().filter(|n| !n.is_empty()).unwrap_or("tool"), turn.content)));
            }
        }
    }
    parts
}

fn claude_prompt(parts: &[String]) -> Vec<u8> {
    let content: Vec<Value> = parts.iter().map(|text| json!({ "type": "text", "text": text })).collect();
    format!("{}\n", json!({ "type": "user", "message": { "role": "user", "content": content }, "parent_tool_use_id": null })).into_bytes()
}

fn to_json(value: &impl serde::Serialize) -> String {
    serde_json::to_string(value).expect("JSON values can be written")
}

fn explain_tools(tools: &[Tool]) -> String {
    let mut lines = vec![
        "=== COLLABORATION & WORKSPACE TOOLS ===".to_owned(),
        "When you need to call one of the tools listed below, emit a block on its own lines using this exact format:".into(),
        TOOL_START.into(),
        r#"{"name": "tool_name", "arguments": {"arg1": "value"}}"#.into(),
        TOOL_END.into(),
        "Use these room tools for file searches, reads and proposed changes so the user can follow them in chat. Use only these tools for this project, never your own connectors, apps or plugins: changes made through them skip the room and its review, and they may be offline.".into(),
        "Group independent reads and searches in one response, one block per tool, then end your reply. The room runs them and gives you the results at your next turn. They never arrive while you keep working, so do not wait for them or look for another connection.".into(),
        "Everything you read stays in this conversation, so never ask for it again unless a note in it says earlier steps were shortened. Never write files directly.".into(),
        "Available tools:".into(),
    ];
    for tool in tools {
        let required = tool.parameters["required"].as_array();
        let inputs: Vec<_> = tool.parameters["properties"].as_object().into_iter().flatten()
            .map(|(name, input)| {
                let star = if required.is_some_and(|names| names.iter().any(|n| n == name)) { "*" } else { "" };
                format!("{name}: {}{star}", input["type"].as_str().unwrap_or("undefined"))
            })
            .collect();
        lines.push(format!("- {}({}): {}", tool.name, inputs.join(", "), tool.description));
    }
    lines.join("\n")
}

/// What gives Codex something to act with, by the names in `codex features list` of version 0.180.
const CODEX_TOOLS: [&str; 10] = ["shell_tool", "unified_exec", "apps", "plugins", "view_image", "multi_agent", "image_generation", "browser_use", "computer_use", "hooks"];

/// Whether an agent can be asked without giving it any tools. Antigravity always has its own.
pub fn can_be_sealed(config: &ProviderConfig) -> bool {
    config.mode == ConnectionMode::Api || matches!(config.id, ProviderId::Claude | ProviderId::ChatGpt | ProviderId::Ollama)
}

/// In a real run, Claude Code 2.1.356 offered the Task tools and left out TodoWrite, which older versions use instead.
/// With ToolSearch, Claude Code tells the agent only the names of the tools of connected apps. Without it, a new conversation
/// began with all of their descriptions, which were 190,000 tokens in one real room.
const CLAUDE_READS: &str = "Read,Grep,Glob,ToolSearch";
const CLAUDE_READS_AND_PLANS: &str = "Read,Grep,Glob,ToolSearch,TodoWrite,TaskCreate,TaskUpdate,TaskList,TaskGet";

/// The conversation of its own that an agent's program works in.
#[derive(Clone, Copy)]
enum Session<'a> {
    /// A new one that nobody goes on with. Codex and Antigravity keep every conversation, and name it themselves.
    New,
    /// A new one that Claude Code keeps under this name.
    Keep(&'a str),
    Again(&'a str),
}

pub fn build_args(request: &Request, program: &Path) -> Vec<String> {
    arguments(request, request, program, Session::New)
}

/// `said` has what is told now, and `request` everything.
fn arguments(request: &Request, said: &Request, program: &Path, session: Session) -> Vec<String> {
    let mut args: Vec<String> = Vec::new();
    let mut add = |parts: &[&str]| args.extend(parts.iter().map(|part| (*part).to_owned()));
    let image_folders = folders(request);
    let (model, effort) = (request.model(), request.effort());
    let watch = &request.watch;
    match request.provider {
        ProviderId::Claude => {
            add(&["-p", "--input-format", "stream-json", "--output-format", "stream-json"]);
            match session {
                Session::New => add(&["--no-session-persistence"]),
                Session::Keep(id) => add(&["--session-id", id]),
                Session::Again(id) => add(&["--resume", id]),
            }
            add(&["--verbose", "--include-partial-messages"]);
            for folder in &image_folders {
                add(&["--add-dir", folder]);
            }
            if request.sealed {
                // Without the last ones, the user's connected apps and skills would still be there.
                add(&["--tools", "", "--strict-mcp-config", "--disable-slash-commands"]);
            } else if request.read_only {
                // Its to-do tools keep its own list and change no files. They are allowed only when the room shows it.
                add(&["--tools", if watch.plan { CLAUDE_READS_AND_PLANS } else { CLAUDE_READS }]);
            } else {
                add(&["--permission-mode", "acceptEdits"]);
            }
            model.inspect(|model| add(&["--model", model]));
            effort.inspect(|effort| add(&["--effort", effort]));
        }
        ProviderId::ChatGpt => {
            add(&["exec", "--skip-git-repo-check", "--color", "never", "--json"]);
            add(&["-c", r#"approval_policy="never""#]);
            // Codex 0.177 sends its to-do list only when its own plan tool is on. The tool changes no files.
            if watch.plan {
                add(&["-c", "tools.update_plan.enabled=true"]);
            }
            add(&["-s", if request.read_only || request.sealed { "read-only" } else { "workspace-write" }]);
            if request.sealed {
                // The user's own settings can connect it to other programs.
                add(&["--ignore-user-config", "--ephemeral", "-c", r#"web_search="disabled""#]);
                CODEX_TOOLS.iter().for_each(|tool| add(&["--disable", tool]));
            }
            if let Some(cwd) = request.cwd.as_deref().filter(|c| !c.is_empty()) {
                add(&["-C", cwd]);
            }
            model.inspect(|model| add(&["-m", model]));
            effort.inspect(|effort| add(&["-c", &format!(r#"model_reasoning_effort="{effort}""#)]));
            if let Session::Again(id) = session {
                add(&["resume", id]);
            }
            for image in all(said) {
                add(&["--image", &image.path.display().to_string()]);
            }
            add(&["-"]);
        }
        ProviderId::Gemini if is_agy(program) => {
            for folder in &image_folders {
                add(&["--add-dir", folder]);
            }
            // The prompt goes through its input, because Windows cuts off long command lines.
            add(&["--input-format", "stream-json", "--output-format", "stream-json"]);
            if let Session::Again(id) = session {
                add(&["--conversation", id]);
            }
            if request.read_only {
                add(&["--mode", "plan"]);
            }
            // Without a window agy would stop at the first question about a command.
            let denied = if request.read_only { json!(["command(*)", "write_file(*)", "edit_file(*)"]) } else { json!(["command(*)"]) };
            add(&["--settings", &json!({ "permissions": { "deny": denied } }).to_string()]);
            let model = model.map(str::trim).unwrap_or("");
            if EFFORT_ENDING.is_match(model) {
                // Names such as gemini-4-neon-high contain the effort, and agy rejects another one beside it.
                let name = match effort {
                    None => model.to_owned(),
                    Some(effort) => {
                        let level = match effort {
                            "max" if TOPS_AT_XHIGH.is_match(model) => "xhigh",
                            "xhigh" if TOPS_AT_HIGH.is_match(model) => "high",
                            _ => effort,
                        };
                        EFFORT_ENDING.replace(model, format!("-{level}")).into_owned()
                    }
                };
                add(&["--model", &name]);
            } else {
                if !model.is_empty() {
                    add(&["--model", model]);
                }
                effort.inspect(|effort| add(&["--effort", effort]));
            }
            add(&["-p", ""]);
        }
        ProviderId::Gemini => {
            for folder in &image_folders {
                add(&["--include-directories", folder]);
            }
            add(&["-p", "", "-o", "stream-json"]);
            if request.read_only {
                add(&["--approval-mode", "plan"]);
            }
            model.inspect(|model| add(&["-m", model]));
        }
        _ => {}
    }
    args
}

fn agy_prompt(content: &str) -> Vec<u8> {
    format!("{}\n", json!({ "event": "user", "message": { "content": content } })).into_bytes()
}

/// The most bytes in one message to Antigravity. On 25 December 2026 messages of 160,000 characters arrived whole. One of
/// 315,000 counted far fewer tokens than it had, and the program (version 1.6) has a limit for the tokens of a prompt.
const AGY_MESSAGE: usize = 150_000;

/// A long message goes in parts, one after the other in the same conversation, so nothing is left out.
fn agy_prompts(content: &str) -> Vec<Vec<u8>> {
    let parts = split(content, AGY_MESSAGE);
    let count = parts.len();
    if count == 1 {
        return vec![agy_prompt(content)];
    }
    parts.iter().enumerate().map(|(at, part)| {
        let number = at + 1;
        agy_prompt(&if number < count {
            format!("[This message is long, so it comes in {count} parts. This is part {number}. Don't work on it yet and use no tools. Reply only with OK until you have the last part.]\n\n{part}\n\n[Part {number} of {count} ends here. Reply only with OK. The next part follows.]")
        } else {
            format!("[This is part {number} of {count}, the last one. The message is complete now, so work on all of it.]\n\n{part}")
        })
    }).collect()
}

/// Parts of about the same length, which end at the end of a line where there is one.
fn split(text: &str, most: usize) -> Vec<&str> {
    let count = text.len().div_ceil(most).max(1);
    let mut parts = Vec::with_capacity(count);
    let mut rest = 0;
    for number in 1..count {
        let end = text.floor_char_boundary(text.len() / count * number);
        let near = text.floor_char_boundary(end.saturating_sub(most / 50)).max(rest);
        let last = &text[near..end];
        let cut = last.rfind("\n\n").map(|at| at + 2).or(last.rfind('\n').map(|at| at + 1)).map_or(end, |at| near + at);
        parts.push(&text[rest..cut]);
        rest = cut;
    }
    parts.push(&text[rest..]);
    parts
}

const FINISH_NOW: &str = "Finish the original task now using only the evidence already available in this conversation. \
    Skip unavailable files. Do not retry any reads, ask for permissions, call tools or issue commands. \
    Give your final written answer directly. Explain any uncertainty and identify missing information without guessing.";

/// What kind of problem a program reported: a limit that resets, an outage, another error that may pass, or one that stays.
pub fn failure(message: String, reported: &str) -> AgentError {
    let no_credit = NO_CREDIT.is_match(reported);
    let rate_limit = LIMIT.is_match(reported) && !no_credit;
    let outage = !rate_limit && OUTAGE.is_match(reported);
    let retryable = rate_limit || outage || no_credit || reported.contains(ENDED_EARLY) || MAY_PASS.is_match(reported);
    AgentError { retryable, rate_limit, outage, ..AgentError::new(message) }
}

fn could_not_start(meta: &ProviderMeta, error: std::io::Error) -> AgentError {
    AgentError::new(format!("{} CLI could not start: {error}", meta.short_label))
}

pub fn run(request: &Request, times: &Times) -> Result<Reply, AgentError> {
    let meta = catalog::meta(&request.provider).ok_or_else(|| AgentError::new(format!("Unsupported provider: {}", request.provider)))?;
    let Some(command) = meta.cli_command else {
        return Err(AgentError::new(format!("{} does not support Local CLI mode.", meta.label)));
    };
    let Some(program) = agent_program(&request.provider, request.cli_path.as_deref()) else {
        return Err(AgentError::new(format!("{command} CLI was not found on PATH. Install with: {}", meta.cli_install_hint)));
    };
    let agy = request.provider == ProviderId::Gemini && is_agy(&program);
    let run = |next: Option<&Next>, session: Session, known: Option<&Known>| run_program(request, times, meta, &program, next, session, known).0;
    let able = matches!(request.provider, ProviderId::Claude | ProviderId::ChatGpt) || agy;
    let Some(carry) = request.carry.as_ref().filter(|_| able) else { return run(None, Session::New, None) };

    let instructions = before_conversation(request, true).join("\n\n");
    let known = carry.all.known(&carry.name);
    let at = now_ms();
    let keep = |reply: &Reply, (id, tasks): (String, Vec<(String, PlanStep)>), before: Option<(Known, &Next)>| {
        // Without a report it isn't known where the next one starts to count. A conversation that its program shortened
        // may have lost the instructions, so the next step begins a new one with everything in it.
        match &reply.spent.report {
            Some(report) if !id.is_empty() && reply.spent.shortened.is_empty() => {
                carry.all.put(&carry.name, Known { id, total: Some(report.total()), tasks, ..carry.after(request, reply, before, &instructions, at) });
            }
            _ => carry.all.forget(&carry.name),
        }
    };
    // Something other than a limit, an outage or a stop. Those pass, and the conversation stays as it is.
    let broken = |error: &AgentError| !(error.stopped || error.rate_limit || error.outage || error.retryable);
    let unused = |error: &AgentError| error.spent.as_ref().is_none_or(|spent| spent.usage.is_missing());
    // Antigravity tells what each step used, also in a run that is cut short. The next total has that too, so what came
    // before it has to be found anew then.
    let mut lost: Option<(Spent, Option<AgentError>)> = None;
    if let Some((known, next)) = known.and_then(|known| carry.next(request, &known, &instructions).map(|next| (known, next))) {
        let (result, session) = run_program(request, times, meta, &program, Some(&next), Session::Again(&known.id), Some(&known));
        // Claude Code used to go on under a new name. Another one that did so doesn't know what was said.
        let same = request.provider == ProviderId::Claude || session.0.is_empty() || session.0 == known.id;
        match result {
            Ok(reply) if same => {
                keep(&reply, session, Some((known, &next)));
                return Ok(reply);
            }
            Ok(reply) => lost = Some((reply.spent, None)),
            Err(error) if same && broken(&error) && unused(&error) => lost = Some((Spent::default(), Some(error))),
            Err(error) => {
                // An outage or a time limit may also come from this conversation, so it isn't tried forever.
                let trouble = known.trouble + if error.stopped || error.rate_limit { 0 } else if error.outage { 1 } else { 2 };
                if !same || broken(&error) || trouble >= 3 {
                    carry.all.forget(&carry.name);
                } else {
                    carry.all.put(&carry.name, Known { cut: carry.run.clone(), trouble, total: if agy { Some(Value::Null) } else { known.total.clone() }, ..known });
                }
                return Err(error);
            }
        }
    }

    let id = new_id();
    let session = if request.provider == ProviderId::Claude { Session::Keep(&id) } else { Session::New };
    let (mut result, made) = run_program(request, times, meta, &program, None, session, None);
    match (&result, &lost) {
        (Ok(reply), _) => keep(reply, made, None),
        // It fails either way, so the conversation wasn't the reason and is still good.
        (Err(error), Some((_, Some(_)))) if broken(error) && unused(error) => {}
        // What it read until then is in its conversation, so it goes on there. The app tells it everything again, because
        // the last words may be missing.
        (Err(error), _) if !broken(error) && !made.0.is_empty() => {
            carry.all.put(&carry.name, Known { id: made.0, total: Some(if agy { Value::Null } else { json!({}) }), size: before_size(request, &instructions), cut: carry.run.clone(), trouble: u32::from(!error.stopped && !error.rate_limit), at, ..Default::default() });
        }
        (Err(error), _) => {
            carry.all.forget(&carry.name);
            // An older version may not take a name for a new conversation.
            if matches!(session, Session::Keep(_)) && broken(error) && unused(error) && NO_SESSIONS.is_match(&error.message) {
                result = run(None, Session::New, None);
            }
        }
    }
    // What the first try used counts too.
    if let Some((first, _)) = lost.filter(|(first, _)| !first.usage.is_missing()) {
        let add = |spent: Spent| {
            let mut usage = first.usage;
            usage.add(&spent.usage);
            Spent { usage, report: None, charged: spent.charged || first.charged, ..spent }
        };
        result = match result {
            Ok(reply) => {
                let spent = add(reply.spent);
                let total = |count: Count| count.known().unwrap_or(0);
                Ok(Reply { input_tokens: total(spent.usage.input), output_tokens: total(spent.usage.output), spent, ..reply })
            }
            Err(error) => {
                let spent = add(error.spent.as_deref().cloned().unwrap_or_default());
                Err(error.after(spent))
            }
        };
    }
    result
}

/// How much a new conversation got of the app.
fn before_size(request: &Request, instructions: &str) -> usize {
    instructions.len() + crate::carry::size(&request.messages)
}

type Made = (String, Vec<(String, PlanStep)>);

/// What a program is told beside its arguments. Claude Code puts the state of the project's git into its instructions. That
/// changes with every edited file, and then nothing it read before comes from its cache. On a plan it also has everything
/// remembered for an hour, which counts as twice the text. Five minutes count as one and a quarter.
fn variables(request: &Request) -> &'static [(&'static str, &'static str)] {
    const ALL: [(&str, &str); 3] = [process::ONLY_INSTALLED, ("CLAUDE_CODE_DISABLE_GIT_INSTRUCTIONS", "1"), ("CLAUDE_CODE_PROMPT_CACHE_TTL", "5m")];
    match request.provider {
        ProviderId::Claude if request.quick => &ALL,
        ProviderId::Claude => &ALL[..2],
        _ => &ALL[..1],
    }
}

/// Runs the program once. Also returns its name for the conversation, and the agent's to-do list there.
fn run_program(request: &Request, times: &Times, meta: &ProviderMeta, program: &Path, next: Option<&Next>, session: Session, known: Option<&Known>) -> (Result<Reply, AgentError>, Made) {
    let mut made = Made::default();
    let result = run_once(request, times, meta, program, next, session, known, &mut made);
    (result, made)
}

#[allow(clippy::too_many_arguments, reason = "a run depends on this many things")]
fn run_once(request: &Request, times: &Times, meta: &ProviderMeta, program: &Path, next: Option<&Next>, session: Session, known: Option<&Known>, made: &mut Made) -> Result<Reply, AgentError> {
    let agy = request.provider == ProviderId::Gemini && is_agy(program);
    // Antigravity already inspects the project inside its own turn. Offering duplicate read tools made it request a
    // listing and restart with no memory of its own reads. Keep room tools for proposals and collaboration.
    let native_review = agy && request.read_only && request.cwd.as_deref().is_some_and(|c| !c.is_empty())
        && !request.tools.is_empty() && request.tools.iter().all(|tool| is_file_tool(&tool.name));
    let prompt = prompt(request, !native_review, next);
    let mut more = Vec::new().into_iter();
    let input = if agy {
        let guidance = if native_review {
            "Use your built-in read-only search and file readers within the open project. Inspect relevant sources once. Skip private files, generated output and external paths. Give your final written answer in this turn. Do not request a room tool or return tool-call markup."
        } else if !request.tools.is_empty() {
            "Use the supplied room tools with project-relative paths for the open workspace."
        } else {
            "Answer directly using the available evidence."
        };
        more = agy_prompts(&format!("{prompt}\n\n[{guidance} Attached text is already in the message. Do not run shell commands or request access to other folders. Skip unavailable files and finish with the evidence you have.]")).into_iter();
        more.next().unwrap_or_default()
    } else if request.provider == ProviderId::Claude {
        claude_prompt(&parts(request, next))
    } else {
        prompt.clone().into_bytes()
    };

    let mut events = CliEvents::new(request, native_review);
    if let Some(known) = known {
        events.carry_on(known.total.clone(), known.tasks.clone());
    }
    events.in_parts(more.len());
    // An older version may answer in plain text all the same.
    let mut plain = (!agy && !request.watch.work).then(Plain::default);
    // Only Antigravity takes more than one prompt on the same input. The others start when it closes.
    let mut open = agy;
    let limits = Limits { total: request.time_limit.map_or(times.total, |limit| limit.min(times.total)), silent: times.silent, linger: times.linger };
    let args = arguments(request, next.map_or(request, |next| &next.request), program, session);
    let start = Start { program, args: &args, cwd: request.cwd.as_deref(), input, more_input: agy, env: variables(request), errors: None };
    let Ended { errors, code, timed_out, lingered } =
        process::run(start, &limits, &request.cancel, |piece| {
            events.write(piece);
            if events.heard() {
                plain = None;
            } else if let Some(plain) = plain.as_mut() {
                plain.write(piece, &request.watch);
            }
            let mut then = Input::Keep;
            if open && events.next_part() {
                then = more.next().map_or(Input::Keep, Input::More);
            } else if open && events.turn_complete() {
                open = false;
                then = if events.begin_answer_follow_up() { Input::Last(agy_prompt(FINISH_NOW)) } else { Input::Close };
            }
            Heard { answered: events.turn_complete(), then }
        })
        .map_err(|error| could_not_start(meta, error))?;

    // The words of a program that wrote no events at all.
    let mut outcome = events.end();
    *made = (events.session().to_owned(), events.tasks().to_vec());
    let plain = plain.filter(|_| !events.heard()).map(|plain| plain.text().trim().to_owned());
    if plain.is_some() {
        outcome.error = None;
    }
    let spent = std::mem::take(&mut outcome.spent);
    let after = |error: AgentError| if spent == Spent::default() { error } else { error.after(spent.clone()) };
    if request.cancel.is_set() {
        return Err(after(AgentError::stopped()));
    }
    // A complete answer counts, even when its program had to be closed.
    let finished = lingered || (timed_out && events.turn_complete());
    if timed_out && !finished {
        return Err(after(AgentError::retryable(format!("{} CLI timed out.", meta.short_label))));
    }
    let reported = outcome.error.as_deref();
    if (code != Some(0) && !finished) || reported.is_some() {
        // The error the agent itself reported says more than warnings its program printed on the way.
        let exited = code.map_or("Exited without a code".to_owned(), |code| format!("Exited with code {code}"));
        let problem = [reported.filter(|r| *r != ENDED_EARLY).unwrap_or(""), errors.trim(), reported.unwrap_or("")].into_iter().find(|p| !p.is_empty()).unwrap_or(&exited).trim();
        let hint = if NOT_WITH_CODEX.is_match(problem) {
            " Tip: Set ChatGPT model to \"default\" in Settings to use your Codex account's latest model."
        } else if NO_CODE_ASSIST.is_match(problem) {
            " Tip: Install Antigravity CLI (`irm https://antigravity.google/cli/install.ps1 | iex` then `agy login`) for $0 Google account CLI access, or use Google AI Studio free-tier API key."
        } else {
            ""
        };
        let shown = tail(problem, 500);
        let message = if agy && shown.starts_with("Gemini ") { shown.to_owned() } else { format!("{} CLI failed: {shown}{hint}", meta.short_label) };
        return Err(after(failure(message, shown)));
    }

    let raw = plain.unwrap_or(outcome.text);
    if raw.is_empty() {
        return Err(after(AgentError::retryable(format!("{} returned no output.", meta.short_label))));
    }
    if NOTHING_PRODUCED.is_match(&raw) {
        return Err(after(AgentError::retryable(format!("Gemini CLI returned no output: {}", raw.chars().take(300).collect::<String>()))));
    }
    let (text, tool_calls) = parse_tool_calls(&raw);
    let answer_only = events.answer_only();
    if answer_only && text.is_empty() {
        return Err(after(AgentError::retryable(if events.blocked() {
            "Gemini returned no answer after a blocked file read. Attach the relevant files in a new message."
        } else {
            "Gemini requested more tools instead of returning an answer. Retry with a narrower question."
        })));
    }
    let model = Some(outcome.model.as_str()).filter(|m| !m.is_empty()).or(Some(request.model.as_str()).filter(|m| !m.is_empty())).unwrap_or("cli-default");
    // It read the conversation until now again too.
    let read = js_len(&prompt) + known.map_or(0, |known| known.size);
    let usage = spent.usage.or_about((read as u64).div_ceil(4), estimate_tokens(&raw));
    let total = |count: Count| count.known().unwrap_or(0);
    Ok(Reply {
        text,
        tool_calls: if answer_only || native_review { vec![] } else { tool_calls },
        input_tokens: total(usage.input),
        output_tokens: total(usage.output),
        raw_model: format!("{model} (CLI)"),
        spent: Spent { usage, ..spent },
        ..Default::default()
    })
}

/// The reply of a program that writes plain text instead of events.
#[derive(Default)]
struct Plain {
    bytes: Vec<u8>,
    shown: Option<Instant>,
}

impl Plain {
    fn write(&mut self, piece: &[u8], watch: &Watch) {
        self.bytes.extend_from_slice(piece);
        if watch.progress && self.shown.is_none_or(|at| at.elapsed() >= Duration::from_millis(100)) {
            let text = self.text();
            let visible = COLORS.replace_all(text.split(TOOL_START).next().unwrap_or(""), "").into_owned();
            if !visible.trim().is_empty() {
                self.shown = Some(Instant::now());
                watch.tell(Event::Progress(tail(&visible, 8000).to_owned()));
            }
        }
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes).into_owned()
    }
}

/// Runs a short command of the program, such as `--version`. None when it fails or takes too long.
pub(crate) fn short_answer(program: &Path, args: &[&str], limit: Duration) -> Option<(String, String)> {
    let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
    let limits = Limits { total: limit, silent: limit, linger: limit };
    let mut output = Vec::new();
    let ended = process::run(Start { program, args: &args, cwd: None, input: vec![], more_input: false, env: &[], errors: None }, &limits, &Default::default(), |piece| {
        output.extend_from_slice(piece);
        Heard { answered: false, then: Input::Keep }
    })
    .ok()?;
    (ended.code == Some(0) && !ended.timed_out).then(|| (String::from_utf8_lossy(&output).into_owned(), ended.errors))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_work_is_remembered_for_five_minutes_only() {
        let short = |provider: ProviderId, quick: bool| variables(&Request { provider, quick, ..Default::default() }).contains(&("CLAUDE_CODE_PROMPT_CACHE_TTL", "5m"));
        assert_eq!([short(ProviderId::Claude, true), short(ProviderId::Claude, false), short(ProviderId::ChatGpt, true)], [true, false, false]);
    }

    #[test]
    fn takes_tool_requests_out_of_a_reply() {
        let (text, calls) = parse_tool_calls("Hi\n\n\n<<<TOOL_CALL>>>{\"name\":\" a \",\"arguments\":{\"x\":1}}<<<END_TOOL_CALL>>>\n\n\nBye");
        assert_eq!((text.as_str(), calls[0].name.as_str(), &calls[0].arguments["x"], &calls[0].error), ("Hi\n\nBye", "a", &json!(1), &None));
        let (text, calls) = parse_tool_calls("<<<TOOL_CALL>>>\n```json\n{\"name\":\"b\"}\n```\n<<<END_TOOL_CALL>>>");
        assert!(text.is_empty() && calls[0].name == "b" && calls[0].arguments.is_empty() && calls[0].error.is_none());
    }

    #[test]
    fn tells_the_agent_about_a_request_that_cannot_be_read() {
        let (text, calls) = parse_tool_calls("Editing.\n<<<TOOL_CALL>>>\n{\"name\": \"propose_file_edit\", \"arguments\": {\"path\": \"a.ts\", \"new_content\": \"ha");
        assert_eq!((text.as_str(), calls.len(), calls[0].name.as_str(), calls[0].error.as_deref()), ("Editing.", 1, "propose_file_edit", Some(UNREADABLE_CALL)));
        let (_, calls) = parse_tool_calls("<<<TOOL_CALL>>>{oops}<<<END_TOOL_CALL>>> <<<TOOL_CALL>>>{\"name\":\"b\",\"arguments\":{}}");
        assert_eq!(calls.iter().map(|c| (c.name.as_str(), c.error.is_some())).collect::<Vec<_>>(), [("tool", true), ("b", false)]);
        // Talking about the format is not a request.
        let words = "Write <<<TOOL_CALL>>> your JSON <<<END_TOOL_CALL>>> to use one, and never leave <<<TOOL_CALL>>> open.";
        assert_eq!(parse_tool_calls(words), (words.to_owned(), vec![]));
    }

    #[test]
    fn sorts_problems_by_whether_they_pass() {
        let kind = |text: &str| {
            let e = failure(String::new(), text);
            (e.retryable, e.rate_limit, e.outage)
        };
        assert_eq!(kind("You've hit your weekly limit"), (true, true, false));
        assert_eq!(kind("429 insufficient_quota"), (true, false, false));
        assert_eq!(kind("API Error: 529 Overloaded"), (true, false, true));
        assert_eq!(kind("status code 500"), (true, false, true));
        assert_eq!(kind("The request timed out"), (true, false, false));
        assert_eq!(kind("Please log in"), (false, false, false));
    }
}
