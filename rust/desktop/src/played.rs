//! Stand-ins for the agents. They play their part without asking a real one, so the window can be tried and
//! photographed. Only built with the `driver` feature, never into a release.

use agent_room_agents::accounts::{Account, AgentModel, Limit, ModelList, SignIn, Usage};
use agent_room_agents::sessions::Source;
use agent_room_agents::updates::{Updater, World};
use agent_room_agents::{AgentError, CliStatus, Event, PlanUpdate, Reply, Request, Role, Spent, TestResult, ToolCall};
use agent_room_core::ledger::PlanWindow;
use agent_room_core::model::*;
use agent_room_core::rooms::now_ms;
use agent_room_core::usage::{Report, Source as UsageSource};
use agent_room_engine::{Brain, TellUpdates};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

#[derive(Default)]
pub struct Played(Mutex<HashMap<String, usize>>);

fn call(name: &str, arguments: Value) -> ToolCall {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    ToolCall { id: format!("c{}", NEXT.fetch_add(1, Ordering::Relaxed)), name: name.into(), arguments: arguments.as_object().cloned().unwrap_or_default(), ..Default::default() }
}

/// Writes an answer a few words at a time, as a real agent does.
fn write(request: &Request, text: &str, calls: Vec<ToolCall>) -> Result<Reply, AgentError> {
    request.watch.tell(Event::Writing);
    let mut written = String::new();
    for (n, word) in text.split_inclusive(' ').enumerate() {
        written += word;
        if n % 3 == 0 {
            request.watch.tell(Event::Progress(written.clone()));
            request.cancel.sleep(Duration::from_millis(45));
        }
        if request.cancel.is_set() {
            return Err(AgentError::stopped());
        }
    }
    let spent = spend(request, text);
    let named = spent.report.as_ref().and_then(Report::model).unwrap_or(&request.model).to_owned();
    let (input, output) = (spent.usage.input.known().unwrap_or(0), spent.usage.output.known().unwrap_or(0));
    Ok(Reply { text: text.into(), tool_calls: calls, input_tokens: input, output_tokens: output, raw_model: named, spent, ..Default::default() })
}

/// What a request used, reported in the words of the real program. The cache serves what stayed the same since the
/// last request to the same agent.
fn spend(request: &Request, text: &str) -> Spent {
    static BEFORE: Mutex<Vec<(ProviderId, String)>> = Mutex::new(Vec::new());
    static PLAN: AtomicUsize = AtomicUsize::new(74);
    let tools = if request.tools.is_empty() { &request.closed_tools } else { &request.tools };
    let mut whole = tools.iter().map(|t| t.parameters.to_string()).collect::<String>() + &request.system_prompt;
    request.messages.iter().for_each(|m| whole += &m.content);
    let (input, output) = (whole.len() as u64 / 4 + 9000, text.len() as u64 / 4 + 180);
    let cached = {
        let mut before = BEFORE.lock().unwrap();
        let same = before.iter().rev().find(|(id, _)| *id == request.provider).map_or(0, |(_, old)| old.bytes().zip(whole.bytes()).take_while(|(a, b)| a == b).count() as u64 / 4 + 9000);
        before.push((request.provider.clone(), whole));
        same.min(input)
    };
    let new = input - cached;
    let (source, raw) = match request.provider {
        ProviderId::Claude => {
            let usd = (cached as f64 * 0.2 + new as f64 * 8.0 + output as f64 * 20.0) / 1e6;
            (UsageSource::ClaudeCli, json!({ "total_cost_usd": usd, "usage": { "cache_creation": { "ephemeral_1h_input_tokens": new, "ephemeral_5m_input_tokens": 0 } }, "modelUsage": { "claude-opus-5-5": { "inputTokens": 0, "cacheReadInputTokens": cached, "cacheCreationInputTokens": new, "outputTokens": output } } }))
        }
        ProviderId::ChatGpt => (UsageSource::Codex, json!({ "input_tokens": input, "cached_input_tokens": cached, "output_tokens": output, "reasoning_output_tokens": 128 })),
        _ => (UsageSource::GeminiCli, json!({ "input_tokens": input, "cached": cached, "output_tokens": output - 100, "total_tokens": input + output })),
    };
    let report = Report::new(source, raw);
    let used = PLAN.fetch_add(2, Ordering::Relaxed).min(99) as u32;
    let window = |name: &str, percent, hours: u64| PlanWindow { name: name.into(), percent, resets_at: Some(now_ms() as u64 / 1000 + hours * 3600) };
    let plan = if request.provider == ProviderId::Claude { vec![window("five_hour", used, 3), window("seven_day", 41, 90)] } else { vec![] };
    Spent { usage: report.as_ref().map(Report::usage).unwrap_or_default(), report, plan, ..Default::default() }
}

fn think(request: &Request, seconds: u64) -> Result<(), AgentError> {
    request.cancel.sleep(Duration::from_secs(seconds));
    if request.cancel.is_set() { Err(AgentError::stopped()) } else { Ok(()) }
}

fn plan(request: &Request, steps: &[(&str, PlanStatus)]) {
    let steps = steps.iter().map(|(text, status)| PlanStep { text: (*text).into(), status: status.clone(), ..Default::default() }).collect();
    request.watch.tell(Event::Plan(PlanUpdate { source: PlanSource::Claude, steps, done_only: false }));
}

const SIDE_BY_SIDE: [&str; 5] = ["Show the menu", "Count every item", "Round the total", "Test the empty cart", "Add prices to the menu"];

/// Three agents at once. Two of them change the same lines, two tasks wait for others, and one is shown in a picture.
fn side_by_side(request: &Request, part: &str, round: usize, asked: &str) -> Result<Reply, AgentError> {
    let since = request.messages.iter().rev().take_while(|m| m.role != Role::User || m.content != asked).filter(|m| m.role == Role::Assistant).count();
    let give = |n: u32, agent: &str, files: &str| call("run_task", json!({ "task": n, "agent": agent, "instructions": "Do it", "files": files }));
    let save = |path: &str, text: String| call("propose_file_edit", json!({ "path": path, "new_content": text, "explanation": "What the task asks for" }));
    if part == "orchestrator" {
        return match round {
            1 => write(request, "Three of these can be built at the same time. The other two start by themselves.", vec![
                call("add_tasks", json!({ "tasks": "Show the menu\nCount every item\nRound the total\nTest the empty cart | It costs nothing | after: 2\nAdd prices to the menu" })),
                give(1, "claude", "menu.html"), give(2, "chatgpt", "cart.js"), give(3, "gemini", ""), give(4, "chatgpt", "cart.test.js"), give(5, "claude", "menu.html"),
            ]),
            _ if (1..=5).all(|n| request.messages.iter().any(|m| m.content.contains(&format!("TASK-{n} is marked done")))) => write(request, "The menu shows its prices, and the cart adds up.\n<<<RUN_ENDS: goal met>>>\nGOAL MET\nAll tasks were checked.", vec![]),
            _ => write(request, "I’ll wait for the agents.", vec![]),
        };
    }
    if part == "reviewer" {
        think(request, 2)?;
        return write(request, "VERDICT: APPROVED\nThe change is small, complete and covered.", vec![]);
    }
    let now = |path: &str| request.cwd.as_ref().and_then(|cwd| std::fs::read_to_string(std::path::Path::new(cwd).join(path)).ok()).unwrap_or_default();
    let page = |more: &str| format!("<!doctype html><meta charset=utf-8><body style=\"margin:0;font:28px Segoe UI;background:#fdf6ec;color:#3b2a1a\"><h1 style=\"background:#b4532a;color:#fff;margin:0;padding:32px 48px\">Corner Café</h1><ul style=\"padding:24px 80px;line-height:2.2\"><li>Espresso{more}<li>Flat white{more}<li>Cinnamon roll{more}</ul>\n");
    let title = asked.split_once("): ").map_or("", |(_, rest)| rest.lines().next().unwrap_or_default());
    think(request, if since == 0 { 3 } else { 2 })?;
    if asked.contains("have both versions in them") {
        return match since {
            0 => write(request, "Another task changed the same lines, so I’ll put both together.", vec![save("cart.js", "export function total(items) {\n  const sum = items.reduce((sum, item) => sum + item.price * item.count, 0);\n  return Math.round(sum * 100) / 100;\n}\n".into())]),
            _ => write(request, "The total counts every item and is rounded once.", vec![]),
        };
    }
    match (title, since) {
        ("Show the menu", 0) => write(request, "I’ll build the page.", vec![save("menu.html", page(""))]),
        ("Add prices to the menu", 0) => write(request, "The page is there. Now the prices.", vec![save("menu.html", page(" · 3.20"))]),
        ("Show the menu" | "Add prices to the menu", 1) => write(request, "Let me look at it.", vec![call("take_picture", json!({ "page": "menu.html", "shows": "The menu of the café, easy to read", "width": 900, "height": 560 }))]),
        ("Count every item", 0) => write(request, "The count is missing.", vec![save("cart.js", now("cart.js").replace("item.price", "item.price * item.count") + "// Counts every item\n")]),
        ("Round the total", 0) => write(request, "I’ll round the sum.", vec![save("cart.js", now("cart.js") + "export const round = (sum) => Math.round(sum * 100) / 100;\n")]),
        ("Test the empty cart", 0) => write(request, "A short test.", vec![save("cart.test.js", "import { total } from './cart.js';\nif (total([]) !== 0) throw new Error('not empty');\n".into())]),
        _ => write(request, "That works now.", vec![]),
    }
}

/// The folder with the made-up programs and past conversations of the test, never the user's own.
fn made_up() -> PathBuf {
    std::env::var_os("ROOM_MADE_UP").map_or_else(|| r"C:\Made up".into(), PathBuf::from)
}

fn place(id: &ProviderId) -> Option<String> {
    let name = match id {
        ProviderId::Claude => "claude",
        ProviderId::ChatGpt => "codex",
        ProviderId::Gemini => "agy",
        _ => return None,
    };
    Some(made_up().join("npm").join(format!("{name}.cmd")).display().to_string())
}

/// Sorts issues, writes a reply or writes the notes of a release.
fn for_github(request: &Request) -> Result<Reply, AgentError> {
    think(request, 2)?;
    let (system, text) = (&request.system_prompt, request.messages.iter().map(|m| m.content.as_str()).collect::<String>());
    if system.contains("Sort the open issues") {
        let list = text.find("=== ISSUES").and_then(|at| text[at..].find('[').map(|from| at + from)).and_then(|from| Some(&text[from..=text.rfind(']')?]));
        let issues: Vec<Value> = list.and_then(|list| serde_json::from_str(list).ok()).unwrap_or_default();
        let first = issues.last().map(|issue| issue["number"].clone()).unwrap_or_default();
        let rows: Vec<Value> = issues.iter().enumerate().map(|(at, issue)| match at % 4 {
            0 => json!({ "number": issue["number"], "label": "bug", "of": null, "why": "Something stopped working, and the version is named.", "reply": null }),
            1 => json!({ "number": issue["number"], "label": "bug", "of": null, "why": "No version and no log, so it can’t be repeated yet.", "reply": "Thanks for telling me. Which version do you use, and can you add the log from the logs folder?" }),
            2 => json!({ "number": issue["number"], "label": "enhancement", "of": null, "why": "Asks for something new.", "reply": null }),
            _ => json!({ "number": issue["number"], "label": "duplicate", "of": first, "why": "Describes the same problem.", "reply": null }),
        }).collect();
        return write(request, &json!(rows).to_string(), vec![]);
    }
    if system.contains("Write the notes for the release") {
        return write(request, "**Fixed**\n- The sky no longer empties after midnight (#12).\n- Clouds move at the same speed on every screen.\n\n**Download**\nTake night-sky-win64.zip and unpack it into its own folder.", vec![]);
    }
    write(request, "Thanks for the clear steps. Does it still happen in v0.5.1? If it does, please add the logs folder and say how many stars you had set.", vec![])
}

struct MadeUp;

impl World for MadeUp {
    fn home(&self) -> PathBuf {
        made_up()
    }

    fn agent(&self, id: &ProviderId, _: Option<&str>) -> Option<PathBuf> {
        place(id).map(PathBuf::from)
    }

    fn program(&self, name: &str) -> Option<PathBuf> {
        Some(made_up().join("npm").join(format!("{name}.cmd")))
    }

    fn run(&self, program: &Path, args: &[&str], _: Duration, hear: &mut dyn FnMut(&str)) -> (Option<bool>, String) {
        if args.first() == Some(&"root") {
            return (Some(true), made_up().join("npm").join("node_modules").display().to_string());
        }
        if !args.contains(&"--version") {
            hear("changed 3 packages in 2s\n");
            std::thread::sleep(Duration::from_secs(2));
            return (Some(true), "changed 3 packages in 2s\n".into());
        }
        (Some(true), if program.ends_with("codex.cmd") { "codex-cli 0.141.0" } else { "2.1.300" }.into())
    }

    fn latest(&self, package: &str) -> Result<String, String> {
        std::thread::sleep(Duration::from_millis(400));
        Ok(if package.contains("codex") { "0.141.0" } else { "2.1.353" }.into())
    }
}

impl Brain for Played {
    fn detect(&self, _: &AppSettings) -> Vec<CliStatus> {
        let found = |id: &ProviderId, version: &str| CliStatus { provider_id: id.clone(), supported: true, available: true, path: place(id), version: Some(version.into()), install_hint: String::new() };
        vec![found(&ProviderId::Claude, "2.1.300"), found(&ProviderId::ChatGpt, "0.141.0"), found(&ProviderId::Gemini, "1.4.2")]
    }

    fn models(&self, _: &ProviderConfig, _: Option<&str>) -> Vec<String> {
        std::thread::sleep(Duration::from_millis(600));
        vec!["first-model".into(), "second-model".into()]
    }

    fn test(&self, config: &ProviderConfig, _: Option<String>) -> TestResult {
        std::thread::sleep(Duration::from_secs(1));
        let ok = config.id != ProviderId::OpenRouter;
        TestResult { ok, took: Duration::from_millis(1042), message: if ok { "Connected successfully" } else { "OpenRouter needs an API key." }.into(), model: None }
    }

    fn account(&self, config: &ProviderConfig, with_usage: bool) -> Account {
        std::thread::sleep(Duration::from_millis(500));
        if config.id == ProviderId::Gemini {
            return Account { state: SignIn::Out, detail: "Nobody is signed in.".into(), sign_in: Some("agy"), ..Default::default() };
        }
        let limit = |label: &str, used: f64, hours: f64| Limit { label: label.into(), used: Some(used), resets_at: Some(now_ms() + hours * 3_600_000.0), ..Default::default() };
        let usage = Usage { source: "Made-up answer".into(), checked_at: now_ms(), limits: vec![limit("5-hour limit", 34.0, 2.3), limit("Weekly limit", 83.0, 71.0), limit("Weekly limit for the largest model", 97.0, 71.0)], ..Default::default() };
        Account { state: SignIn::In, identity: Some("someone@example.com".into()), method: Some("Subscription".into()), plan: Some("Max".into()), usage: with_usage.then_some(usage), ..Default::default() }
    }

    fn own_models(&self, _: &ProviderConfig, _: Option<&str>) -> ModelList {
        std::thread::sleep(Duration::from_millis(400));
        let model = |id: &str, name: &str, hidden| AgentModel { id: id.into(), name: Some(name.into()), description: Some("For everyday work".into()), hidden, efforts: vec!["low".into(), "medium".into(), "high".into()], context: Some(200_000.0) };
        ModelList { checked_at: now_ms(), source: "Made-up answer".into(), from_agent: true, models: vec![model("opus", "Opus", false), model("sonnet", "Sonnet", false), model("old-one", "Old one", true)], ..Default::default() }
    }

    fn updater(&self, tell: TellUpdates) -> Option<Arc<Updater>> {
        Some(Updater::with(MadeUp, Default::default(), tell))
    }

    fn sessions(&self, source: Source) -> PathBuf {
        made_up().join(source.as_str())
    }

    fn complete(&self, request: &Request) -> Result<Reply, AgentError> {
        use PlanStatus::{Completed, InProgress, Pending};
        let system = &request.system_prompt;
        if system.starts_with("You help the owner of the GitHub project") {
            return for_github(request);
        }
        let part = if system.contains("=== SIDE CHAT ===") { "side" } else if system.contains("You are the ORCHESTRATOR") { "orchestrator" } else if system.starts_with("Distill") { "summary" } else if system.contains("in a side chat") { "side" } else if system.starts_with("You review the work") { "reviewer" } else if system.starts_with("You plan one task") { "planner" } else { request.provider.as_str() }.to_owned();
        let asked = request.messages.iter().rev().find(|m| m.role == Role::User && !m.note).map(|m| m.content.clone()).unwrap_or_default();
        let round = {
            let mut rounds = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let round = rounds.entry(part.clone()).or_default();
            *round = if request.messages.iter().any(|m| m.role == Role::Assistant) { *round + 1 } else { 1 };
            // Started again with its tasks already planned, the orchestrator goes on with them.
            if part == "orchestrator" && *round == 1 && system.contains("RULES THE APP KEEPS") && system.contains("TASK-1 [todo]") {
                *round = 2;
            }
            *round
        };
        think(request, 1)?;
        let shop = |name: &str| format!("export function {name}(items) {{\n  return items.reduce((sum, item) => sum + item.price * item.count, 0);\n}}\n");
        let ruled = system.contains("RULES THE APP KEEPS");
        let of_them = |text: &str| SIDE_BY_SIDE.iter().any(|title| text.contains(&format!("): {title}")));
        let task = request.messages.iter().rfind(|m| m.role == Role::User && of_them(&m.content)).map(|m| m.content.clone());
        if part != "side" && if part == "orchestrator" { ruled && system.contains("built side by side") } else { task.is_some() } {
            return side_by_side(request, &part, round, &task.unwrap_or_default());
        }
        match (part.as_str(), round) {
            ("reviewer", _) if asked.contains("function sum(") && !asked.contains("function total(") => {
                think(request, 2)?;
                write(request, "VERDICT: CHANGES_REQUESTED\nAn empty cart still fails. Return 0 when there are no items.", vec![])
            }
            ("reviewer", _) => write(request, "VERDICT: APPROVED\nThe change is small, complete and covered.", vec![]),
            ("planner", _) => write(request, "1. Change `total` in cart.js to count every item.\n2. Return 0 for an empty cart.\n3. Run the tests.", vec![]),
            ("orchestrator", 1) if ruled => write(request, "I’ll settle the rounding first, then fix the cart and test it.", vec![call("add_tasks", json!({ "tasks": "Decide how to round\nFix the cart total | count every item | after: 1\nTest an empty cart | add a test | after: 2" }))]),
            ("orchestrator", 2) if ruled => write(request, "This is a question, so I’ll ask everyone.", vec![call("run_task", json!({ "task": 1, "instructions": "Ask the Council: compare rounding each line with rounding once", "mode": "council" }))]),
            ("orchestrator", 3) if ruled => write(request, "Rounding once is clear. Now the change, planned and reviewed.", vec![call("run_task", json!({ "task": 2, "instructions": "Fix the total", "mode": "pipeline", "agent": "claude" }))]),
            ("orchestrator", 4) if ruled => write(request, "", vec![call("run_task", json!({ "task": 3, "instructions": "Add the test", "mode": "lead", "agent": "chatgpt" }))]),
            ("summary", _) => write(request, "The team fixed the cart total and agreed to round once, at the end.", vec![]),
            // The orchestrator, asked beside its work. It says what really goes on, and takes a wish along into the work.
            ("side", _) if system.contains("=== SIDE CHAT ===") => {
                think(request, 2)?;
                let asked = request.messages.iter().rfind(|m| m.role == Role::User).map(|m| m.content.clone()).unwrap_or_default();
                let (now, wish) = asked.split_once("=== THE USER WRITES TO YOU IN THE SIDE CHAT ===\n").unwrap_or(("", &asked));
                let taken = request.messages.last().is_some_and(|m| m.tool_name.as_deref() == Some("act_on_it"));
                let work = now.split_once("=== AGENTS AT WORK ===\n").and_then(|(_, rest)| rest.split_once("\n=== ")).map_or("", |(work, _)| work);
                match (wish.to_lowercase().contains("skip"), taken) {
                    (true, false) => write(request, "", vec![call("act_on_it", json!({}))]),
                    (true, true) => write(request, "All right. I take **TASK-3** off the list at my next step, and finish the rest.", vec![]),
                    _ if work.starts_with("- ") => write(request, &format!("I’m waiting for the agents:\n\n{work}\n\nThen I check their work and give out what is left."), vec![]),
                    _ => write(request, "Nothing runs at the moment. Tell me what you want next.", vec![]),
                }
            }
            ("side", _) => {
                think(request, 2)?;
                write(request, "Two of the three tasks are done. **TASK-3** is left: it adds a test for an empty cart.", vec![])
            }
            ("orchestrator", 1) => write(request, "I’ll split this into three tasks and check each result.", vec![call("add_tasks", json!({ "tasks": "Fix the cart total\nRound prices once\nTest an empty cart" }))]),
            ("orchestrator", 2) => write(request, "", vec![call("run_task", json!({ "task": 1, "instructions": "Fix the total", "agent": "claude" })), call("run_task", json!({ "task": 2, "instructions": "Round once", "agent": "chatgpt" }))]),
            ("orchestrator", 3) => write(request, "Both results look right.", vec![call("update_task", json!({ "task": 1, "status": "done" })), call("update_task", json!({ "task": 2, "status": "done" })), call("run_task", json!({ "task": 3, "instructions": "Add the test", "agent": "claude" }))]),
            ("orchestrator", 4) => write(request, "", vec![call("update_task", json!({ "task": 3, "status": "done" }))]),
            ("orchestrator", _) => write(request, "The cart adds up, prices are rounded once, and an empty cart is tested.\n<<<RUN_ENDS: goal met>>>", vec![]),
            _ if asked.contains("Council") || system.to_lowercase().contains("judge") => {
                think(request, 2)?;
                write(request, "Round once, when the total is shown. Rounding each line loses up to half a cent for every item, so a long cart ends up wrong.\n\n- Keep prices in cents\n- Round in one place\n- Test a cart with many small items", vec![])
            }
            (_, 1) => {
                plan(request, &[("Read the cart code", InProgress), ("Fix the total", Pending), ("Run the tests", Pending)]);
                write(request, "I’ll read the code first.", vec![call("read_file", json!({ "path": "cart.js" })), call("search_in_files", json!({ "query": "total" }))])
            }
            (_, 2) => {
                plan(request, &[("Read the cart code", Completed), ("Fix the total", InProgress), ("Run the tests", Pending)]);
                think(request, 2)?;
                write(request, "The total ignores how many of each item there are.", vec![call("propose_file_edit", json!({ "path": format!("{part}-cart.js"), "new_content": shop(if asked.contains("automatic retry") || part == "chatgpt" { "total" } else { "sum" }), "explanation": "Count every item" }))])
            }
            (_, 3) => {
                plan(request, &[("Read the cart code", Completed), ("Fix the total", Completed), ("Run the tests", InProgress)]);
                write(request, "Now I’ll run the check.", vec![call("run_command", json!({ "command": "node --version" }))])
            }
            _ => {
                plan(request, &[("Read the cart code", Completed), ("Fix the total", Completed), ("Run the tests", Completed)]);
                write(request, "The cart total now counts every item. `cart.js` multiplied nothing before, so two of the same item cost the same as one.\n\nThe check passed.", vec![])
            }
        }
    }
}
