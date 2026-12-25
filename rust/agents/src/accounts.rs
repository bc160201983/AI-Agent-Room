//! What each agent reports about itself: who is signed in, how much of its limits is used and which models it has.
//! Mirrors `shared/agents.ts` and `electron/services/agentAccounts.ts`.
//!
//! The app never opens the agents' sign-in files. Their own programs answer for themselves, and nothing is assumed.

use crate::events::patterns;
use crate::find::{agent_program, is_agy};
use crate::process::{self, Heard, Input, Limits, Start};
use agent_room_core::catalog::{self, short_label};
use agent_room_core::model::*;
use agent_room_core::rooms::now_ms;
use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;

/// A limit of an agent's plan, such as the one for a week.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Limit {
    pub label: String,
    /// The models it applies to, when the agent says.
    pub scope: Option<String>,
    pub used: Option<f64>,
    pub left: Option<f64>,
    pub resets_at: Option<f64>,
    /// The reset time exactly as the agent printed it.
    pub reset_text: Option<String>,
}

impl Limit {
    /// How much is used, in percent.
    pub fn share(&self) -> Option<f64> {
        self.used.or(self.left.map(|left| 100.0 - left))
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Usage {
    /// Where the numbers came from.
    pub source: &'static str,
    pub checked_at: f64,
    pub limits: Vec<Limit>,
    /// The agent's own words, when they could not be read as limits.
    pub raw: Option<String>,
    pub note: Option<&'static str>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SignIn {
    In,
    Out,
    #[default]
    Unknown,
    Missing,
    Error,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Account {
    pub state: SignIn,
    pub identity: Option<String>,
    pub method: Option<String>,
    pub plan: Option<String>,
    pub detail: String,
    /// What to run in a terminal to sign in. The app never signs in for the user.
    pub sign_in: Option<&'static str>,
    pub usage: Option<Usage>,
    /// Why no limits are shown.
    pub usage_note: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AgentModel {
    pub id: String,
    pub name: Option<String>,
    pub description: Option<String>,
    /// The agent lists it but hides it from its own picker.
    pub hidden: bool,
    pub efforts: Vec<String>,
    pub context: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelList {
    pub checked_at: f64,
    pub source: String,
    /// The agent listed them itself. Otherwise they are the names the app knows.
    pub from_agent: bool,
    pub models: Vec<AgentModel>,
    pub note: Option<String>,
    pub error: Option<String>,
}

fn sentence(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn start_of(text: &str, letters: usize) -> String {
    text.chars().take(letters).collect()
}

fn said(text: &str) -> String {
    let text = sentence(text);
    if text.is_empty() { String::new() } else { format!(" It said: {}", start_of(&text, 200)) }
}

fn percent(value: f64) -> Option<f64> {
    value.is_finite().then(|| value.clamp(0.0, 100.0))
}

fn words(value: &Value) -> Option<String> {
    value.as_str().filter(|text| !text.is_empty()).map(str::to_owned)
}

/// Agents give times in seconds, in milliseconds or as text.
fn time(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64().filter(|n| *n > 0.0).map(|n| if n < 1e12 { n * 1000.0 } else { n }),
        Value::String(text) => match text.trim().parse::<f64>() {
            Ok(number) => time(&json!(number)),
            Err(_) => chrono::DateTime::parse_from_rfc3339(text.trim()).ok().map(|at| at.timestamp_millis() as f64),
        },
        _ => None,
    }
}

fn plan(value: &Value) -> Option<String> {
    let text = words(value).filter(|text| text != "unknown")?.replace('_', " ");
    Some(text.split(' ').map(|word| word.chars().take(1).flat_map(char::to_uppercase).chain(word.chars().skip(1)).collect::<String>()).collect::<Vec<_>>().join(" "))
}

fn span(minutes: Option<f64>) -> String {
    match minutes.unwrap_or(0.0) {
        0.0 => "Limit".into(),
        10080.0 => "Weekly".into(),
        m if m % 1440.0 == 0.0 => format!("{}-day", m / 1440.0),
        m if m % 60.0 == 0.0 => format!("{}-hour", m / 60.0),
        m => format!("{m}-minute"),
    }
}

/// The JSON in an output that may have other words before it.
fn json_in(output: &str) -> Option<Value> {
    let start = output.find(['{', '['])?;
    serde_json::Deserializer::from_str(&output[start..]).into_iter::<Value>().next()?.ok()
}

// --- Claude Code

/// `claude auth status --json`
pub fn claude_account(output: &str, code: Option<i32>) -> Account {
    let Some(data) = json_in(output).filter(Value::is_object) else {
        let state = if code == Some(0) { SignIn::Unknown } else { SignIn::Error };
        return Account { state, detail: format!("Claude Code did not report its sign-in status.{}", said(output)), ..Default::default() };
    };
    if data["loggedIn"] != true {
        return Account { state: SignIn::Out, detail: "Claude Code is not signed in.".into(), sign_in: Some("claude auth login"), ..Default::default() };
    }
    let method = data["authMethod"].as_str().map(|method| if method == "claude.ai" { CLAUDE_ACCOUNT.to_owned() } else { method.replace('_', " ") });
    let detail = format!("Signed in{}.", method.as_ref().map(|m| format!(" with a {m}")).unwrap_or_default());
    Account { state: SignIn::In, identity: words(&data["email"]).or_else(|| words(&data["orgName"])), plan: plan(&data["subscriptionType"]), method, detail, ..Default::default() }
}

const CLAUDE_ACCOUNT: &str = "Claude account";

/// Claude Code's own words, such as "Current week (all models): 41% used · day 2 of 7 · resets Dec 24, 3pm".
pub fn claude_limits(output: &str) -> Vec<Limit> {
    patterns! { LINE = r"(?i)^\s*(Current session|Current week(?:\s*\(([^)]*)\))?)\s*:\s*(\d+(?:\.\d+)?)%\s*used\b(?:.*?\bresets\s+(.+)|.*)$"; }
    output
        .lines()
        .filter_map(|line| LINE.captures(line))
        .map(|found| {
            let session = found[1].to_lowercase().contains("session");
            Limit {
                label: if session { "Current session (5 hours)" } else { "Weekly" }.into(),
                scope: found.get(2).filter(|_| !session).map(|scope| scope.as_str().to_owned()),
                used: found[3].parse().ok().and_then(percent),
                reset_text: found.get(4).map(|text| text.as_str().trim().to_owned()),
                ..Default::default()
            }
        })
        .collect()
}

// --- Codex

const CHATGPT_ACCOUNT: &str = "ChatGPT account";

/// `codex login status`
pub fn codex_login(output: &str, code: Option<i32>) -> Account {
    patterns! { USING = r"(?i)logged in using (?:an? )?(.+?)\.?$"; }
    let text = sentence(output);
    let low = text.to_lowercase();
    if code == Some(0) && low.contains("logged in") && !low.contains("not logged in") {
        let method = USING.captures(&text).map(|found| found[1].to_owned());
        return Account { state: SignIn::In, detail: format!("Signed in{}.", method.as_ref().map(|m| format!(" using {m}")).unwrap_or_default()), method, ..Default::default() };
    }
    if low.contains("not logged in") || code == Some(1) {
        return Account { state: SignIn::Out, detail: "Codex is not signed in.".into(), sign_in: Some("codex login"), ..Default::default() };
    }
    Account { detail: format!("Codex did not report its sign-in status.{}", said(&text)), ..Default::default() }
}

/// What its app server says to `account/read`.
pub fn codex_account(data: &Value) -> Account {
    let account = &data["account"];
    if !account.is_object() {
        return if data["requiresOpenaiAuth"] == false {
            Account { detail: "Codex is set up without an OpenAI account.".into(), ..Default::default() }
        } else {
            Account { state: SignIn::Out, detail: "Codex is not signed in.".into(), sign_in: Some("codex login"), ..Default::default() }
        };
    }
    let kind = account["type"].as_str().unwrap_or("other");
    let signed_in = |method: &str, detail: String| Account { state: SignIn::In, method: Some(method.into()), detail, ..Default::default() };
    match kind {
        "chatgpt" => {
            let place = words(&account["workspaceName"]);
            let detail = format!("Signed in with a ChatGPT account{}.", place.as_ref().map(|name| format!(" in {name}")).unwrap_or_default());
            Account { identity: words(&account["email"]).or(place), plan: plan(&account["planType"]), ..signed_in(CHATGPT_ACCOUNT, detail) }
        }
        "apiKey" => signed_in("OpenAI API key", "Codex uses an OpenAI API key, which is billed per request.".into()),
        other => signed_in(other, format!("Codex uses {other} credentials.")),
    }
}

/// What its app server says to `account/rateLimits/read`.
pub fn codex_limits(data: &Value) -> Vec<Limit> {
    let several: Vec<(&String, &Value)> = data["rateLimitsByLimitId"].as_object().into_iter().flatten().filter(|(_, bucket)| bucket.is_object()).collect();
    let buckets: Vec<(Option<String>, &Value)> = if several.is_empty() {
        data["rateLimits"].is_object().then(|| (None, &data["rateLimits"])).into_iter().collect()
    } else {
        let many = several.len() > 1;
        several.into_iter().map(|(key, bucket)| (words(&bucket["limitName"]).or_else(|| many.then(|| words(&bucket["normalModelSlug"]).unwrap_or_else(|| key.clone()))), bucket)).collect()
    };
    let mut limits = Vec::new();
    for (scope, bucket) in buckets {
        for window in [&bucket["primary"], &bucket["secondary"]] {
            let Some(used) = window["usedPercent"].as_f64() else { continue };
            let name = span(window["windowDurationMins"].as_f64());
            let label = if name == "Weekly" || name == "Limit" { name } else { format!("{name} window") };
            limits.push(Limit { label, scope: scope.clone(), used: percent(used), resets_at: time(&window["resetsAt"]), ..Default::default() });
        }
    }
    limits
}

/// `codex debug models`
pub fn codex_models(output: &str) -> Option<Vec<AgentModel>> {
    let data = json_in(output)?;
    let model = |m: &Value| {
        Some(AgentModel {
            id: words(&m["slug"])?,
            name: words(&m["display_name"]),
            description: words(&m["description"]),
            hidden: m["visibility"] == "hide",
            efforts: m["supported_reasoning_levels"].as_array().into_iter().flatten().filter_map(|level| words(&level["effort"])).collect(),
            context: m["context_window"].as_f64(),
        })
    };
    Some(data["models"].as_array().into_iter().flatten().filter_map(model).collect())
}

// --- Antigravity

/// `agy login --status`, which ends with 0 when signed in.
pub fn agy_account(output: &str, code: Option<i32>) -> Account {
    patterns! { WHO = r"(?i)signed in as\s+(\S+?)(?:\s+\(([^)]+)\))?\.?$"; }
    let text = sentence(output);
    match code {
        Some(0) => {
            let who = WHO.captures(&text);
            let part = |n| who.as_ref().and_then(|w| w.get(n)).map(|m| m.as_str().to_owned());
            Account { state: SignIn::In, identity: part(1), detail: format!("Signed in{}.", part(2).map(|m| format!(" with {m}")).unwrap_or_default()), method: part(2), ..Default::default() }
        }
        Some(1) => Account { state: SignIn::Out, detail: "Antigravity CLI is not signed in.".into(), sign_in: Some("agy login"), ..Default::default() },
        _ => Account { detail: format!("Antigravity CLI did not report its sign-in status.{}", said(&text)), ..Default::default() },
    }
}

/// `agy models` prints one model on each line: its ID, a tab, and its name.
pub fn agy_models(output: &str) -> Vec<AgentModel> {
    patterns! { GAP = r"\t|\s{2,}"; }
    patterns! { ID = r"^[\w.:/-]+$"; }
    output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.to_lowercase().starts_with("fetching"))
        .filter_map(|line| {
            let mut parts = GAP.splitn(line, 2);
            let id = parts.next()?.trim();
            ID.is_match(id).then(|| AgentModel { id: id.into(), name: parts.next().map(sentence).filter(|n| !n.is_empty()), ..Default::default() })
        })
        .collect()
}

/// How long a limit runs, in minutes, from "weekly" or "5h".
fn window_minutes(window: &str) -> Option<f64> {
    let each = |unit: &str| Some(match unit {
        "m" => 1.0,
        "h" => 60.0,
        "d" => 1440.0,
        "w" => 10080.0,
        _ => return None,
    });
    match window {
        "daily" => each("d"),
        "weekly" => each("w"),
        window => window.find(|c: char| !c.is_ascii_digit()).and_then(|at| Some(window[..at].parse::<f64>().ok()? * each(&window[at..])?)),
    }
}

/// `agy usage --json`. How it looks is not documented, so this reads any part that states a percentage.
pub fn agy_limits(output: &str) -> Vec<Limit> {
    const USED: [&str; 5] = ["used_percentage", "usedPercentage", "used_percent", "usedPercent", "percent_used"];
    const LEFT_PART: [&str; 2] = ["remaining_fraction", "remainingFraction"];
    const LEFT: [&str; 3] = ["remaining_percentage", "remainingPercentage", "remaining_percent"];
    const RESET: [&str; 6] = ["reset_time", "resetTime", "quota_reset_time", "quotaResetTime", "resets_at", "resetsAt"];
    const NAME: [&str; 9] = ["display_name", "displayName", "model_display_name", "label", "name", "model", "model_family", "bucket", "title"];
    patterns! { GROUPS = r"(?i)^(quota|usage|limits?|info|data|items|buckets|models|quota_?(info|buckets|summary)|model_?usage)$"; }
    fn pick<'a>(node: &'a Value, keys: &[&str]) -> &'a Value {
        keys.iter().map(|key| &node[*key]).find(|value| !value.is_null()).unwrap_or(&Value::Null)
    }
    // A name that only groups numbers says nothing about what the limit covers.
    let plain = |key: Option<&str>| key.filter(|key| !key.is_empty() && !GROUPS.is_match(key)).map(|key| key.split('_').filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" "));
    fn visit(node: &Value, key: Option<&str>, depth: usize, owner: Option<String>, plain: &dyn Fn(Option<&str>) -> Option<String>, limits: &mut Vec<Limit>) {
        if depth > 8 {
            return;
        }
        if let Some(list) = node.as_array() {
            return list.iter().for_each(|item| visit(item, key, depth + 1, owner.clone(), plain, limits));
        }
        let Some(fields) = node.as_object() else { return };
        let name = pick(node, &NAME).as_str().map(str::to_owned).or_else(|| owner.clone());
        let (used, part, left) = (pick(node, &USED).as_f64(), pick(node, &LEFT_PART).as_f64(), pick(node, &LEFT).as_f64());
        if used.or(part).or(left).is_some() {
            let seconds = node["window_seconds"].as_f64();
            // With its own words for the window, the name only repeats them. The group around it says which models it covers.
            let window = node["window"].as_str().and_then(window_minutes);
            let reset = pick(node, &RESET);
            return limits.push(Limit {
                label: window.or(seconds.map(|s| s / 60.0)).map(|minutes| span(Some(minutes))).or_else(|| name.clone()).or_else(|| plain(key)).unwrap_or_else(|| "Quota".into()),
                scope: if window.is_some() { owner } else { name.filter(|_| seconds.is_some()) },
                used: used.and_then(percent),
                left: part.map(|p| p * 100.0).or(left).and_then(percent),
                resets_at: time(reset),
                reset_text: words(reset),
            });
        }
        for (child, value) in fields {
            let number = child.bytes().all(|b| b.is_ascii_digit());
            visit(value, if number { key } else { Some(child) }, depth + 1, name.clone().or_else(|| plain(key)), plain, limits);
        }
    }
    let mut limits = Vec::new();
    if let Some(data) = json_in(output) {
        visit(&data, None, 0, None, &plain, &mut limits);
    }
    limits
}

// --- Asking the programs

pub(crate) struct Answer {
    /// None when it could not be started or was ended.
    pub code: Option<i32>,
    pub output: String,
    pub timed_out: bool,
}

/// Runs a command of an agent's program and gives back everything it wrote, without colours.
pub(crate) fn ask(program: &Path, args: &[&str], limit: Duration) -> Answer {
    ask_with(program, args, limit, &[("NO_COLOR", "1"), ("CI", "1")], &mut |_| {})
}

pub(crate) fn ask_with(program: &Path, args: &[&str], limit: Duration, env: &[(&str, &str)], hear: &mut dyn FnMut(&str)) -> Answer {
    patterns! { COLORS = "\u{1b}\\[[0-9;?]*[ -/]*[@-~]|\u{1b}\\][^\u{7}]*\u{7}"; }
    let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
    let all = std::cell::RefCell::new((String::new(), hear));
    let take = |piece: &[u8]| {
        let mut all = all.borrow_mut();
        let text = COLORS.replace_all(&String::from_utf8_lossy(piece), "").into_owned();
        all.0.push_str(&text);
        (all.1)(&text);
    };
    let mut errors = |piece: &[u8]| take(piece);
    let start = Start { program, args: &args, cwd: None, input: vec![], more_input: false, env, errors: Some(&mut errors) };
    let ended = process::run(start, &Limits { total: limit, silent: limit, linger: limit }, &Default::default(), |piece| {
        take(piece);
        Heard { answered: false, then: Input::Keep }
    });
    let output = all.into_inner().0;
    match ended {
        Ok(ended) => Answer { code: ended.code.filter(|_| !ended.timed_out), output, timed_out: ended.timed_out },
        Err(error) => Answer { code: None, output: format!("{output}\n{error}").trim().into(), timed_out: false },
    }
}

/// Starts `codex app-server`, asks in order and gives back each answer.
fn app_server(program: &Path, calls: &[(&str, Option<Value>)], limit: Duration) -> Result<Vec<Result<Value, String>>, String> {
    let line = |message: Value| format!("{message}\n").into_bytes();
    let hello = line(json!({ "id": 1, "method": "initialize", "params": { "clientInfo": { "name": "ai_agent_room", "title": "AI Agent Room", "version": env!("CARGO_PKG_VERSION") }, "capabilities": null } }));
    let asking = |at: usize| {
        let (method, params) = &calls[at];
        let mut message = json!({ "id": at + 2, "method": method });
        if let Some(params) = params {
            message["params"] = params.clone();
        }
        line(message)
    };
    let mut answers = Vec::new();
    let mut refused = None;
    let mut buffer = Vec::new();
    let mut greeted = false;
    let args = ["app-server".to_owned()];
    let start = Start { program, args: &args, cwd: None, input: hello, more_input: true, env: &[("NO_COLOR", "1"), ("CI", "1")], errors: None };
    let ended = process::run(start, &Limits { total: limit, silent: limit, linger: Duration::ZERO }, &Default::default(), |piece| {
        buffer.extend_from_slice(piece);
        let mut more = Vec::new();
        while let Some(end) = buffer.iter().position(|b| *b == b'\n') {
            let text: Vec<u8> = buffer.drain(..=end).collect();
            // Codex sends requests and notices of its own. Only answers to the calls above matter.
            let Some(message) = serde_json::from_slice::<Value>(&text).ok().filter(|m| m["method"].is_null()) else { continue };
            let failed = message["error"].is_object().then(|| words(&message["error"]["message"]).unwrap_or_else(|| "It failed.".into()));
            if message["id"] == 1 && !greeted {
                greeted = true;
                if failed.is_some() {
                    refused = failed;
                    return Heard { answered: true, then: Input::Close };
                }
                more.extend(line(json!({ "method": "initialized" })));
            } else if greeted && message["id"] == answers.len() + 2 {
                answers.push(failed.map_or_else(|| Ok(message["result"].clone()), Err));
            } else {
                continue;
            }
            if answers.len() == calls.len() {
                return Heard { answered: true, then: Input::Close };
            }
            more.extend(asking(answers.len()));
        }
        Heard { answered: false, then: if more.is_empty() { Input::Keep } else { Input::More(more) } }
    });
    let ended = ended.map_err(|error| error.to_string())?;
    if let Some(reason) = refused {
        return Err(reason);
    }
    if answers.len() < calls.len() {
        return Err(if ended.timed_out { "Codex did not answer in time." } else { "The Codex app server stopped early." }.into());
    }
    Ok(answers)
}

const SHORT: Duration = Duration::from_secs(20);
const LONG: Duration = Duration::from_secs(30);

pub fn program_name(id: &ProviderId, agy: bool) -> &'static str {
    match id {
        ProviderId::Claude => "Claude Code",
        ProviderId::ChatGpt => "Codex",
        _ if agy => "Antigravity CLI",
        _ => "Gemini CLI",
    }
}

/// Asks an agent's program who is signed in, and how much of its limits is used.
pub fn account(config: &ProviderConfig, with_usage: bool) -> Account {
    let id = &config.id;
    let Some(command) = catalog::meta(id).and_then(|meta| meta.cli_command) else {
        let (detail, note) = if *id == ProviderId::Ollama { ("Ollama runs on this computer without an account.", "Ollama has no usage limits.") } else { ("OpenRouter is used through its API key.", "OpenRouter bills each request. The app tracks spend under Costs.") };
        return Account { detail: detail.into(), usage_note: Some(note.into()), ..Default::default() };
    };
    let Some(program) = agent_program(id, config.cli_path.as_deref()) else {
        return Account { state: SignIn::Missing, detail: format!("{command} was not found on this computer."), usage_note: Some("Install the CLI to see its account.".into()), ..Default::default() };
    };
    match id {
        ProviderId::Claude => claude(&program, with_usage),
        ProviderId::ChatGpt => codex(&program, with_usage),
        _ if is_agy(&program) => agy(&program, with_usage),
        _ => Account { detail: "Gemini CLI has no command that reports its sign-in.".into(), usage_note: Some("Gemini CLI does not report usage limits.".into()), ..Default::default() },
    }
}

fn raw(output: &str) -> Option<String> {
    Some(start_of(output.trim(), 4000)).filter(|text| !text.is_empty())
}

fn claude(program: &Path, with_usage: bool) -> Account {
    let status = ask(program, &["auth", "status", "--json"], SHORT);
    let account = claude_account(&status.output, status.code);
    if account.state != SignIn::In {
        return Account { usage_note: Some("Sign in to Claude Code to see its limits.".into()), ..account };
    }
    // For a Claude account, /usage stays on this computer. Other sign-ins could send it to the model, so they aren't asked.
    if account.method.as_deref() != Some(CLAUDE_ACCOUNT) {
        return Account { usage_note: Some("Claude Code reports plan limits only for Claude account sign-ins.".into()), ..account };
    }
    if !with_usage {
        return account;
    }
    let report = ask(program, &["-p", "/usage", "--output-format", "text", "--no-session-persistence"], LONG);
    let limits = claude_limits(&report.output);
    let nothing = limits.is_empty();
    let note = if report.timed_out { "Claude Code took too long to answer." } else { "Claude Code reported no plan limits." };
    Account { usage: Some(Usage { source: "Claude Code /usage", checked_at: now_ms(), limits, raw: raw(&report.output).filter(|_| nothing), note: nothing.then_some(note) }), ..account }
}

fn codex(program: &Path, with_usage: bool) -> Account {
    let mut calls = vec![("account/read", Some(json!({ "refreshToken": false })))];
    if with_usage {
        calls.push(("account/rateLimits/read", None));
    }
    let answers = app_server(program, &calls, Duration::from_secs(25)).and_then(|mut answers| {
        let limits = answers.split_off(1).pop();
        Ok((answers.remove(0)?, limits))
    });
    let (read, limits) = match answers {
        Ok(answers) => answers,
        Err(problem) => {
            // Older versions have no app server. They can still say whether they are signed in.
            let status = ask(program, &["login", "status"], SHORT);
            return Account { usage_note: Some(format!("This Codex version could not report limits ({problem}).")), ..codex_login(&status.output, status.code) };
        }
    };
    let account = codex_account(&read);
    let note = |text: String| Account { usage_note: Some(text), ..account.clone() };
    if account.state != SignIn::In {
        return note("Sign in to Codex to see its limits.".into());
    }
    if account.method.as_deref() != Some(CHATGPT_ACCOUNT) {
        return note("Codex reports plan limits only for ChatGPT sign-ins.".into());
    }
    match limits {
        None => account,
        Some(Err(problem)) => note(format!("Codex could not read its limits: {problem}")),
        Some(Ok(limits)) => Account { usage: Some(Usage { source: "Codex app server", checked_at: now_ms(), limits: codex_limits(&limits), ..Default::default() }), ..account },
    }
}

fn agy(program: &Path, with_usage: bool) -> Account {
    let status = ask(program, &["login", "--status"], SHORT);
    let account = agy_account(&status.output, status.code);
    if account.state != SignIn::In {
        return Account { usage_note: Some("Sign in to Antigravity CLI to see its quota.".into()), ..account };
    }
    if !with_usage {
        return account;
    }
    let report = ask(program, &["usage", "--json"], LONG);
    let limits = if report.code == Some(0) { agy_limits(&report.output) } else { vec![] };
    let usage = Usage { source: "agy usage", checked_at: now_ms(), ..Default::default() };
    if !limits.is_empty() {
        return Account { usage: Some(Usage { limits, ..usage }), ..account };
    }
    let text = ask(program, &["usage"], LONG);
    Account { usage: Some(Usage { raw: raw(&text.output), note: Some("Shown as Antigravity CLI printed it."), ..usage }), ..account }
}

/// The models an agent offers, with where the names come from. `listed` asks the provider's API or the local server.
pub fn models(config: &ProviderConfig, has_key: bool, listed: impl FnOnce() -> Vec<String>) -> ModelList {
    let id = &config.id;
    let Some(meta) = catalog::meta(id) else { return ModelList::default() };
    let base = ModelList { checked_at: now_ms(), ..Default::default() };
    let named = |ids: Vec<String>| ids.into_iter().map(|id| AgentModel { id, ..Default::default() }).collect::<Vec<_>>();
    let known = |note: String| ModelList { source: "Names the app knows".into(), models: named(meta.models.iter().filter(|m| **m != "default").map(|m| (*m).to_owned()).collect()), note: Some(note), ..base.clone() };
    let listed_by = |source: &str, models: Vec<AgentModel>, problem: &str| ModelList { source: source.into(), from_agent: true, error: models.is_empty().then(|| problem.to_owned()), models, ..base.clone() };
    if config.mode == ConnectionMode::Cli && meta.supports_cli() {
        let Some(program) = agent_program(id, config.cli_path.as_deref()) else {
            return listed_by("Not available", vec![], &format!("{} was not found on this computer.", meta.cli_command.unwrap_or_default()));
        };
        if *id == ProviderId::ChatGpt {
            return listed_by("codex debug models", codex_models(&ask(&program, &["debug", "models"], LONG).output).unwrap_or_default(), "Codex did not list its models.");
        }
        if is_agy(&program) {
            return listed_by("agy models", agy_models(&ask(&program, &["models"], LONG).output), "Antigravity CLI did not list any models.");
        }
        return known(format!("{} has no command that lists its models, so these are not checked. It also accepts its own aliases.", program_name(id, false)));
    }
    let ollama = *id == ProviderId::Ollama;
    if !ollama && !has_key {
        return known("Save an API key to list the models your account can use.".into());
    }
    let source = if ollama { "Ollama server".into() } else { format!("{} API", short_label(id)) };
    listed_by(&source, named(listed()), if ollama { "The Ollama server did not answer, or has no models pulled." } else { "The provider returned no models. Check the API key." })
}

// --- What the app can do with each agent

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Support {
    Yes,
    Partly,
    No,
}

/// Something the app can do with an agent, through its API and through its program.
#[derive(Clone, Debug, PartialEq)]
pub struct Ability {
    pub label: &'static str,
    pub api: Option<(Support, String)>,
    pub cli: Option<(Support, String)>,
}

pub fn abilities(id: &ProviderId, agy: bool) -> Vec<Ability> {
    use Support::{No, Partly, Yes};
    let (claude, chatgpt, gemini, ollama) = (*id == ProviderId::Claude, *id == ProviderId::ChatGpt, *id == ProviderId::Gemini, *id == ProviderId::Ollama);
    let agy = gemini && agy;
    let supports_cli = catalog::meta(id).is_some_and(|meta| meta.supports_cli());
    let name = program_name(id, agy);
    let row = |label, api: Option<(Support, &str)>, cli: Option<(Support, String)>| Ability { label, api: api.map(|(s, how)| (s, how.to_owned())), cli: cli.filter(|_| supports_cli) };
    vec![
        row("Choose the model", Some((Yes, "Sent with every request.")), Some((Yes, format!("Passed to {name} with its model option.")))),
        row(
            "Reasoning effort",
            Some(if ollama { (No, "Ollama gets no effort setting.") } else { (Yes, "Sent as the provider’s reasoning setting.") }),
            Some(if gemini && !agy { (No, "Gemini CLI has no effort option the app uses.".into()) } else if agy { (Yes, "Passed with --effort, or chosen through the model name.".into()) } else { (Yes, format!("Passed to {name}.")) }),
        ),
        row("Image attachments", Some((Partly, "Sent with your message. The model must accept images.")), Some((Yes, if chatgpt { "Attached with --image.".into() } else { format!("Shared as files {name} can open.") }))),
        row("Room tools: read files, propose changes, run commands", Some((Yes, "Offered as tool calls. Commands follow the room’s approvals.")), Some((Yes, format!("Described in the prompt, alongside {name}’s own tools.")))),
        row("Edits files directly", Some((No, "Changes arrive as proposals you apply or reject.")), Some((No, format!("{name} always runs read-only. Its changes arrive as proposals you apply or reject.")))),
        row(
            "Respects read-only rooms",
            Some((Yes, "No changes are applied without you.")),
            Some((Yes, if claude { "Limited to Read, Grep and Glob, plus its to-do list when the room shows plans." } else if chatgpt { "Runs in the read-only sandbox." } else if agy { "Runs in plan mode with writes denied." } else { "Runs in plan approval mode." }.into())),
        ),
        row(
            "Live plan in the chat",
            Some((No, "API agents have no plan tool.")),
            Some(if claude {
                (Yes, "From Claude Code’s task list, with each step’s status.".into())
            } else if chatgpt {
                (Partly, "From Codex’s to-do list. Codex reports only which steps are done.".into())
            } else if agy {
                (No, "Antigravity CLI does not report a to-do list in its output.".into())
            } else {
                (Partly, "From write_todos when Gemini CLI allows it. Its plan approval mode, which the app uses, denies it.".into())
            }),
        ),
        row(
            "Lists its models",
            Some((Yes, if ollama { "Read from the local Ollama server." } else { "Read from the provider with your API key." })),
            Some(if chatgpt { (Yes, "From codex debug models.".into()) } else if agy { (Yes, "From agy models.".into()) } else { (No, format!("{name} has no command that lists models.")) }),
        ),
        row(
            "Account and usage limits",
            Some((No, if ollama { "Ollama runs locally without an account." } else { "API use is billed per request. See Costs." })),
            Some(if claude {
                (Yes, "From claude auth status and Claude Code’s /usage.".into())
            } else if chatgpt {
                (Yes, "From the Codex app server’s account and rate-limit reads.".into())
            } else if agy {
                (Partly, "From agy login --status and agy usage, read as best the app can.".into())
            } else {
                (No, "Gemini CLI has no status command the app can use.".into())
            }),
        ),
        row("Updates from the app", None, Some((Yes, if agy { "Runs agy update after you confirm." } else { "Runs the matching npm, Bun, Homebrew or self-update command after you confirm." }.into()))),
        row("Import past sessions", None, Some(if claude { (Yes, "Reads Claude Code transcripts when you choose one.".into()) } else if chatgpt { (Yes, "Reads Codex session files when you choose one.".into()) } else { (No, format!("{name} sessions are not in a format the app reads.")) })),
    ]
    .into_iter()
    .filter(|row| row.api.is_some() || row.cli.is_some())
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Every account here is made up.
    const EMAIL: &str = "dev@example.test";

    fn brief(limits: &[Limit]) -> Vec<(&str, Option<&str>, Option<f64>)> {
        limits.iter().map(|l| (l.label.as_str(), l.scope.as_deref(), l.used)).collect()
    }

    #[test]
    fn reads_claude() {
        let account = claude_account(&json!({ "loggedIn": true, "authMethod": "claude.ai", "email": EMAIL, "subscriptionType": "max" }).to_string(), Some(0));
        assert_eq!((account.state, account.identity.as_deref(), account.method.as_deref(), account.plan.as_deref()), (SignIn::In, Some(EMAIL), Some("Claude account"), Some("Max")));
        assert_eq!(claude_account("{\"loggedIn\":false}", Some(1)).sign_in, Some("claude auth login"));
        assert_eq!(claude_account("error: unknown option", Some(1)).state, SignIn::Error);
        assert_eq!(claude_account("{\"loggedIn\":true,\"authMethod\":\"api_key\"}", Some(0)).method.as_deref(), Some("api key"));
        let limits = claude_limits("You are currently using your subscription\n\nCurrent session: 12% used · resets 3:40pm (Asia/Karachi)\nCurrent week (all models): 41% used · resets Dec 28, 9am (Asia/Karachi)\nCurrent week (Sonnet only): 7.5% used · resets Dec 28, 9am (Asia/Karachi)\nCurrent week (Opus): 63% used");
        assert_eq!(brief(&limits), [("Current session (5 hours)", None, Some(12.0)), ("Weekly", Some("all models"), Some(41.0)), ("Weekly", Some("Sonnet only"), Some(7.5)), ("Weekly", Some("Opus"), Some(63.0))]);
        assert_eq!((limits[0].reset_text.as_deref(), limits[3].reset_text.as_deref()), (Some("3:40pm (Asia/Karachi)"), None));
        assert!(claude_limits("You are currently using your overages").is_empty());
        let newer = claude_limits("Current session: 6% used · 4h 52m of 5h · resets Dec 25, 3:30pm (Asia/Karachi)\nCurrent week (all models): 2% used · day 2 of 7 · resets Dec 30, 7pm (Asia/Karachi)\nCurrent week (Fable): 0% used · day 2 of 7");
        assert_eq!(brief(&newer), [("Current session (5 hours)", None, Some(6.0)), ("Weekly", Some("all models"), Some(2.0)), ("Weekly", Some("Fable"), Some(0.0))]);
        assert_eq!((newer[0].reset_text.as_deref(), newer[1].reset_text.as_deref(), newer[2].reset_text.as_deref()), (Some("Dec 25, 3:30pm (Asia/Karachi)"), Some("Dec 30, 7pm (Asia/Karachi)"), None));
    }

    #[test]
    fn reads_codex() {
        let account = codex_account(&json!({ "account": { "type": "chatgpt", "email": EMAIL, "planType": "pro", "workspaceName": null } }));
        assert_eq!((account.identity.as_deref(), account.method.as_deref(), account.plan.as_deref()), (Some(EMAIL), Some("ChatGPT account"), Some("Pro")));
        assert_eq!(codex_account(&json!({ "account": null, "requiresOpenaiAuth": true })).sign_in, Some("codex login"));
        assert_eq!(codex_account(&json!({ "account": { "type": "apiKey" } })).method.as_deref(), Some("OpenAI API key"));
        let window = |used: f64, minutes: u32, reset: Value| json!({ "usedPercent": used, "windowDurationMins": minutes, "resetsAt": reset });
        let mut data = json!({
            "rateLimits": { "primary": window(23.0, 300, json!(1_798_000_000)), "secondary": window(61.0, 10080, Value::Null) },
            "rateLimitsByLimitId": {
                "codex": { "limitName": "Codex", "primary": window(23.0, 300, json!(1_798_000_000)), "secondary": window(61.0, 10080, Value::Null) },
                "codex_spark": { "limitName": null, "normalModelSlug": "gpt-5.3-codex-spark", "primary": window(4.0, 300, Value::Null), "secondary": null },
            },
        });
        let limits = codex_limits(&data);
        assert_eq!(brief(&limits), [("5-hour window", Some("Codex"), Some(23.0)), ("Weekly", Some("Codex"), Some(61.0)), ("5-hour window", Some("gpt-5.3-codex-spark"), Some(4.0))]);
        assert_eq!((limits[0].resets_at, limits[2].resets_at), (Some(1_798_000_000_000.0), None));
        data["rateLimitsByLimitId"] = Value::Null;
        assert_eq!(brief(&codex_limits(&data)), [("5-hour window", None, Some(23.0)), ("Weekly", None, Some(61.0))]);
        assert!(codex_limits(&json!({})).is_empty());
        assert_eq!(codex_login("Logged in using ChatGPT\n", Some(0)).method.as_deref(), Some("ChatGPT"));
        assert_eq!(codex_login("Not logged in", Some(1)).state, SignIn::Out);
        let models = codex_models(&json!({ "models": [{ "slug": "gpt-5.5", "display_name": "GPT-5.5", "supported_reasoning_levels": [{ "effort": "low" }, { "effort": "high" }], "visibility": "list", "context_window": 400000 }, { "slug": "auto", "visibility": "hide" }] }).to_string()).unwrap();
        assert_eq!((models[0].name.as_deref(), models[0].efforts.join(" "), models[0].context, models[0].hidden, models[1].hidden), (Some("GPT-5.5"), "low high".into(), Some(400_000.0), false, true));
    }

    #[test]
    fn reads_antigravity() {
        let account = agy_account(&format!("Signed in as {EMAIL} (Google OAuth)."), Some(0));
        assert_eq!((account.identity.as_deref(), account.method.as_deref()), (Some(EMAIL), Some("Google OAuth")));
        assert_eq!(agy_account("Not signed in.", Some(1)).sign_in, Some("agy login"));
        let models = agy_models("Fetching available models...\ngemini-4-neon-high\tGemini 4 Neon (High)\nclaude-opus-5-5\tClaude Opus 5.5\n\n");
        assert_eq!(models.iter().map(|m| (m.id.as_str(), m.name.as_deref())).collect::<Vec<_>>(), [("gemini-4-neon-high", Some("Gemini 4 Neon (High)")), ("claude-opus-5-5", Some("Claude Opus 5.5"))]);
        let nested = json!({ "models": [{ "model": "gemini-4-neon", "display_name": "Gemini 4 Neon", "quota_info": { "remaining_fraction": 0.25, "reset_time": "2026-12-24T03:00:00Z" } }] });
        let limit = &agy_limits(&nested.to_string())[0];
        assert_eq!((limit.label.as_str(), limit.left, limit.share(), limit.resets_at), ("Gemini 4 Neon", Some(25.0), Some(75.0), Some(1_798_081_200_000.0)));
        assert_eq!(brief(&agy_limits("Loading…\n{\"limits\":[{\"window_seconds\":18000,\"used_percentage\":30}]}")), [("5-hour", None, Some(30.0))]);
        assert_eq!(agy_limits("{\"quota_buckets\":{\"gemini-4-carbon\":{\"remaining_fraction\":0.5}}}")[0].label, "gemini-4-carbon");
        let bucket = |name: &str, window: &str, left: f64| json!({ "id": "b", "name": name, "description": "You have used some of it.", "window": window, "remaining_fraction": left, "reset_time": "2026-12-24T03:00:00Z" });
        let grouped = json!({ "status": "SUCCESS", "response": "Gemini Models\tWeekly Limit Remaining\t75%", "usage": { "input_tokens": 0 }, "command": { "name": "usage", "data": { "description": "Models share a limit.", "groups": [
            { "name": "Gemini Models", "buckets": [bucket("Weekly Limit Remaining", "weekly", 0.75), bucket("Five Hour Limit Remaining", "5h", 0.5)] },
            { "name": "Claude and GPT models", "buckets": [bucket("Limit Remaining", "month", 1.0)] }] } } });
        let grouped = agy_limits(&grouped.to_string());
        assert_eq!(grouped.iter().map(|l| (l.label.as_str(), l.scope.as_deref(), l.share())).collect::<Vec<_>>(), [("Weekly", Some("Gemini Models"), Some(25.0)), ("5-hour", Some("Gemini Models"), Some(50.0)), ("Limit Remaining", None, Some(0.0))]);
        assert!(agy_limits("{\"plan\":\"free\"}").is_empty() && agy_limits("not json").is_empty());
    }

    #[test]
    fn says_only_what_an_agent_can_do() {
        assert!(abilities(&ProviderId::Ollama, false).iter().all(|a| a.cli.is_none() && a.api.is_some()));
        let row = |id: &ProviderId, agy: bool, label: &str| abilities(id, agy).into_iter().find(|a| a.label == label).unwrap();
        assert_eq!(row(&ProviderId::Gemini, true, "Lists its models").cli.unwrap().0, Support::Yes);
        assert_eq!(row(&ProviderId::Gemini, false, "Lists its models").cli.unwrap().0, Support::No);
        assert_eq!(row(&ProviderId::Claude, false, "Import past sessions").cli.unwrap().0, Support::Yes);
        assert_eq!(abilities(&ProviderId::ChatGpt, false).len(), 11);
    }
}
