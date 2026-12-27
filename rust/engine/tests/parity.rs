//! The Rust engine must ask the agents the same questions and save the same rooms as the current app's engine, for the
//! same scripted replies. `parity.json` comes from `npm run parity:rust`. No real agent is involved.

use agent_room_agents::{AgentError, Reply, Request, Role, ToolCall};
use agent_room_core::json::Num;
use agent_room_core::make::{StreamPatch, WorkstreamSetup};
use agent_room_core::model::*;
use agent_room_core::rooms::Access;
use agent_room_core::store::Store;
use agent_room_engine::{Brain, Engine, Event, Outcome, SendOptions};
use regex::Regex;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, LazyLock, Mutex, OnceLock, mpsc};
use std::{fs, thread};

fn clean(text: &str, root: &str) -> String {
    static COPY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"[^\s"'`]*[\\/]copies[\\/][0-9A-Za-z_-]+[\\/]([0-9]+)-[0-9a-f]{8}"#).unwrap());
    // Diffs may write one line as "1" or "1,1".
    static HUNK: LazyLock<Regex> = LazyLock::new(|| Regex::new("(?m)^@@ .* @@$").unwrap());
    let text = text.replace(root, "<root>").replace(&root.replace('\\', "/"), "<root>");
    HUNK.replace_all(&COPY.replace_all(&text, "<copy $1>"), |hunk: &regex::Captures| hunk[0].replace(",1 ", " ")).into_owned()
}

fn clean_all(value: Value, root: &str) -> Value {
    match value {
        Value::String(text) => clean(&text, root).into(),
        Value::Array(items) => items.into_iter().map(|v| clean_all(v, root)).collect(),
        Value::Object(fields) => fields.into_iter().map(|(k, v)| (k, clean_all(v, root))).collect::<Map<_, _>>().into(),
        other => other,
    }
}

/// Answers from the script, and does what the user does meanwhile.
struct Script {
    replies: Value,
    root: String,
    room: OnceLock<(Arc<Engine>, String)>,
    asked: Mutex<BTreeMap<String, Vec<Value>>>,
}

impl Brain for Script {
    fn complete(&self, request: &Request) -> Result<Reply, AgentError> {
        let side = ["in a side chat", "=== SIDE CHAT ==="].iter().any(|words| request.system_prompt.contains(words)) && self.replies.get("side").is_some();
        let who = if side { "side" } else { request.provider.as_str() }.to_owned();
        let names = |tools: &[agent_room_agents::Tool]| tools.iter().filter(|t| t.name != "remember_for_project").map(|t| t.name.clone()).collect::<Vec<_>>();
        let place = {
            let mut asked = self.asked.lock().unwrap();
            let list = asked.entry(who.clone()).or_default();
            list.push(json!({
                "model": request.model, "effort": request.effort, "system": clean(&request.system_prompt, &self.root), "readOnly": request.read_only, "folder": request.cwd.as_ref().map(|c| clean(c, &self.root)),
                "messages": request.messages.iter().map(|m| json!({ "role": m.role, "content": clean(&m.content, &self.root), "calls": m.tool_calls.iter().map(|c| &c.name).collect::<Vec<_>>(), "tool": m.tool_name.as_ref().filter(|_| m.role == Role::Tool) })).collect::<Vec<_>>(),
                "tools": names(&request.tools), "closed": names(&request.closed_tools),
            }));
            list.len()
        };
        let reply = &self.replies[&who][place - 1];
        if reply.is_null() {
            return Err(AgentError::new(format!("No reply {place} for {who}")));
        }
        let (engine, room) = self.room.get().unwrap();
        if let Some(note) = reply["note"].as_str() {
            engine.add_note(room, &format!("note{who}{place}"), note);
        }
        if let Some(patch) = reply.get("patch") {
            let text = |key: &str| patch[key].as_str().map(str::to_owned);
            engine.store.patch_stream(room, StreamPatch { goal: text("goal"), check: text("check"), ..Default::default() }).unwrap();
        }
        if reply["stop"] == true {
            engine.stop(room);
            return Err(AgentError::stopped());
        }
        if let Some(error) = reply["error"].as_str() {
            return Err(AgentError { retryable: reply["retryable"] == true, rate_limit: reply["rateLimit"] == true, ..AgentError::new(error) });
        }
        let calls = reply["tools"].as_array().into_iter().flatten().enumerate().map(|(n, call)| ToolCall {
            id: format!("{who}{place}.{n}"), name: call[0].as_str().unwrap().into(), arguments: call[1].as_object().unwrap().clone(), error: call[2].as_str().map(str::to_owned), ..Default::default()
        }).collect();
        Ok(Reply { text: reply["text"].as_str().unwrap_or_default().into(), tool_calls: calls, input_tokens: 10, output_tokens: 5, truncated: reply["truncated"] == true, ..Default::default() })
    }
}

fn pick(value: impl serde::Serialize, keys: &[&str]) -> Map<String, Value> {
    let value = serde_json::to_value(value).unwrap();
    keys.iter().filter_map(|k| value.get(*k).filter(|v| !v.is_null() || matches!(*k, "originalContent" | "newContent")).map(|v| ((*k).to_owned(), v.clone()))).collect()
}

fn with(mut map: Map<String, Value>, more: Value) -> Value {
    map.extend(more.as_object().unwrap().iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| (k.clone(), v.clone())));
    map.into()
}

fn team(entries: &[CouncilEntry], synthesis: &Option<Synthesis>, about: Map<String, Value>) -> Value {
    let entries: Vec<_> = entries.iter().map(|e| with(pick(e, &["providerId", "model", "content", "status", "error", "tokens"]), json!({ "changes": e.diff_proposal_ids.as_ref().map_or(0, Vec::len) }))).collect();
    with(about, json!({ "entries": entries, "synthesis": synthesis.as_ref().map(|s| pick(s, &["providerId", "model", "content"])) }))
}

fn saved(room: &Room) -> Value {
    let place = |id: &String| room.diff_proposals.iter().position(|p| p.id == *id).map_or(-1, |n| n as i64);
    let messages: Vec<Value> = room.messages.iter().map(|m| with(
        pick(m, &["role", "providerId", "model", "mode", "agentRole", "content", "attachedFiles", "tokens", "costUsd", "stepLimit", "rereading", "circling", "isFallback", "isAutoEscalation", "plans"]),
        json!({
            "steps": m.steps().iter().map(|s| pick(s, &["providerId", "kind", "target", "state", "detail", "command", "output", "locations"])).collect::<Vec<_>>(),
            "notes": m.notes.iter().flatten().map(|n| &n.text).collect::<Vec<_>>(),
            "consultations": m.consultations.iter().flatten().map(|c| pick(c, &["fromProvider", "toProvider", "question", "answer", "reason", "costUsd", "tokens"])).collect::<Vec<_>>(),
            "changes": m.diff_proposal_ids.iter().flatten().map(place).collect::<Vec<_>>(),
            "council": m.council.as_ref().map(|c| team(&c.entries, &c.synthesis, pick(c, &["request"]))),
            "warRoom": m.war_room.as_ref().map(|w| team(&w.entries, &w.synthesis, pick(w, &["request", "triggerReason", "leadProvider", "deadEndsIncluded"]))),
            "compacted": m.compaction_marker.as_ref().map(|c| c.compacted_count),
            "by": m.workstream.as_ref().map(|w| pick(w, &["by", "label"])),
        }))).collect();
    let changes: Vec<Value> = room.diff_proposals.iter().map(|p| with(
        pick(p, &["filePath", "newPath", "proposedBy", "explanation", "originalContent", "newContent", "unifiedDiff", "status", "reviewNote"]),
        json!({ "review": p.review.as_ref().map(|r| pick(r, &["reviewerProvider", "verdict", "comments"])), "checked": p.verification.as_ref().map(|v| &v.status) }))).collect();
    let side = room.workstream.as_ref().map(|s| &s.side).or(room.side.as_ref());
    let stream = room.workstream.as_ref().map(|s| with(pick(s, &["goal", "orchestrator", "agents", "parallel", "check", "branch", "autonomy"]), json!({
        "tasks": s.tasks.iter().map(|t| with(pick(t, &["number", "title", "details", "status", "agent", "result", "costUsd"]), json!({ "gate": t.gate.as_ref().map(|g| pick(g, &["check", "outcome", "detail"])), "partway": t.stopped_at.is_some() }))).collect::<Vec<_>>() })));
    with(pick(room, &["name", "mode", "leadProvider", "judgeProvider"]), json!({
        "messages": messages, "changes": changes, "memory": pick(&room.memory, &["goal", "invariants", "decisions", "deadEnds", "filesChanged", "blockers", "rollingBrief", "notes"]),
        "compactedBefore": room.messages.iter().position(|m| Some(&m.id) == room.compacted_before_message_id.as_ref()).map_or(-1, |n| n as i64),
        "side": side.into_iter().flatten().map(|m| pick(m, &["role", "content", "passed"])).collect::<Vec<_>>(), "stream": stream }))
}

fn git(folder: &str, args: &[&str]) -> String {
    let out = Command::new("git").args(args).current_dir(folder).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}

fn tree(folder: &Path, at: &str) -> Vec<String> {
    let mut items: Vec<_> = fs::read_dir(folder).unwrap().map(|e| e.unwrap()).filter(|e| e.file_name() != ".git").collect();
    items.sort_by_key(|e| e.file_name());
    items.into_iter().flat_map(|e| {
        let name = format!("{at}{}", e.file_name().to_string_lossy());
        if e.path().is_dir() { tree(&e.path(), &format!("{name}/")) } else { vec![format!("{name}\n{}", fs::read_to_string(e.path()).unwrap())] }
    }).collect()
}

fn overlay(base: impl serde::Serialize, more: &Value) -> Value {
    let mut value = serde_json::to_value(base).unwrap();
    value.as_object_mut().unwrap().extend(more.as_object().cloned().unwrap_or_default());
    value
}

fn play(scenario: &Value) -> Value {
    let dir = tempfile::Builder::new().prefix("parity-").tempdir().unwrap();
    let folder = dir.path().join("project");
    for (name, text) in scenario["files"].as_object().unwrap() {
        let path = folder.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text.as_str().unwrap()).unwrap();
    }
    let root = folder.display().to_string();
    if scenario["git"] == true {
        for args in [&["init", "-q", "-b", "main"][..], &["config", "user.email", "test@example.com"], &["config", "user.name", "Test"], &["config", "core.autocrlf", "false"], &["add", "-A"], &["commit", "-q", "-m", "Start"]] {
            git(&root, args);
        }
    }
    let store = Arc::new(Store::open(dir.path().join("data"), Access::ReadWrite));
    let mut settings = store.settings();
    let on = scenario.get("enabled").cloned().unwrap_or_else(|| json!(["claude", "chatgpt", "gemini"]));
    for config in settings.providers.values_mut() {
        config.enabled = on.as_array().unwrap().contains(&json!(config.id));
    }
    settings.max_lead_seconds_before_collaborate = Num(0.0);
    store.save_settings(&serde_json::from_value(overlay(settings, &scenario["settings"])).unwrap()).unwrap();
    let read_only = scenario["readOnly"] == true;
    let stream = scenario.get("stream");
    let room = match stream {
        Some(stream) => {
            let read = |key: &str| stream.get(key).cloned().unwrap_or(Value::Null);
            store.create_workstream(&WorkstreamSetup {
                name: "Shop".into(), read_only,
                workspace_path: Some(root.clone()), template: serde_json::from_value(read("template")).unwrap(), goal: read("goal").as_str().unwrap().into(),
                orchestrator: serde_json::from_value(read("orchestrator")).unwrap(), agents: serde_json::from_value(read("agents")).unwrap(), parallel: read("parallel").as_u64().unwrap() as u32,
                check: read("check").as_str().unwrap_or_default().into(), branch: serde_json::from_value(read("branch")).unwrap(), autonomy: serde_json::from_value(read("autonomy")).unwrap(), rules: None, task_mode: None }).unwrap()
        }
        None => store.create_room("Shop", (scenario["folder"] != false).then(|| root.clone()), read_only).unwrap(),
    };
    let id = room.id.clone();
    store.change(&id, |room| -> Outcome<()> {
        let mut extra = scenario["room"].clone();
        let memory = extra.as_object_mut().and_then(|e| e.remove("memory")).unwrap_or(Value::Null);
        *room = serde_json::from_value(overlay(&*room, &extra)).unwrap();
        room.memory = serde_json::from_value(overlay(&room.memory, &memory)).unwrap();
        room.read_only_workspace = read_only;
        if let (Some(stream), Some(since)) = (&mut room.workstream, stream.and_then(|s| s["since"].as_f64())) {
            stream.since = Some(since.into());
        }
        Ok(())
    }).unwrap();

    let brain = Arc::new(Script { replies: scenario["replies"].clone(), root: root.clone(), room: OnceLock::new(), asked: Mutex::default() });
    let (tell, told) = mpsc::channel();
    let tell = Mutex::new(tell);
    let engine = Engine::new(store.clone(), brain.clone(), Arc::new(|_| None), Arc::new(move |_, event| drop(tell.lock().unwrap().send(event))));
    brain.room.set((engine.clone(), id.clone())).ok().unwrap();
    // Answers commands from another thread, as a user would.
    let answers: Vec<bool> = scenario["approve"].as_array().into_iter().flatten().map(|a| a == true).collect();
    let user = engine.clone();
    let answering = thread::spawn(move || {
        let mut answers = answers.into_iter();
        let mut errors = vec![];
        for event in told {
            match event {
                Event::CommandRequested(request) => assert!(user.answer_command(&request.id, answers.next().unwrap_or(true))),
                Event::Failed { error } => errors.push(error),
                Event::Status { text } if text == "test is over" => break,
                _ => {}
            }
        }
        errors
    });
    let mut problems: Vec<String> = Vec::new();
    for step in scenario["do"].as_array().unwrap() {
        let now = store.room(&id).unwrap().unwrap();
        let latest = now.messages.iter().rev().find(|m| m.role == MessageRole::Assistant).map(|m| m.id.clone()).unwrap_or_default();
        let agent = |key: &str| step[key].as_str().map(ProviderId::from);
        let change = |key: &str| step[key].as_u64().map(|n| now.diff_proposals[n as usize].id.clone());
        let started = if let Some(text) = step["send"].as_str() {
            let files = step["files"].as_array().into_iter().flatten().map(|f| f.as_str().unwrap().to_owned()).collect();
            engine.send(&id, text, SendOptions { mode: step["mode"].as_str().map(Into::into), project_files: files, ..Default::default() })
        } else if let Some(text) = step["side"].as_str() {
            engine.ask_side(&id, text)
        } else if let Some(note) = step["warRoom"].as_str() {
            engine.war_room(&id, None, note)
        } else if let Some(agent) = agent("opinion") {
            engine.second_opinion(&id, &latest, agent)
        } else if let Some(agent) = agent("handOff") {
            engine.hand_off(&id, agent, "")
        } else if let Some(agent) = agent("combine") {
            engine.combine(&id, &latest, Some(agent))
        } else if let Some(agent) = agent("retry") {
            engine.retry_answer(&id, &latest, agent)
        } else if step["compact"] == true {
            engine.compact(&id)
        } else {
            let done = if let Some(change) = change("apply") { engine.apply_change(&id, &change) } else if let Some(change) = change("reject") { engine.reject_change(&id, &change) } else { engine.revert_change(&id, &change("revert").unwrap()) };
            done.map(|()| thread::spawn(|| ()))
        };
        match started {
            Ok(thread) => thread.join().unwrap(),
            Err(error) => problems.push(error.to_string()),
        }
        while engine.is_running(&id) {
            thread::sleep(std::time::Duration::from_millis(5));
        }
    }
    // The listener belongs to the engine, so end the user's thread with a word.
    engine.store.room(&id).unwrap();
    let room = store.room(&id).unwrap().unwrap();
    assert!(engine.running().is_empty() && engine.command_requests().is_empty());
    drop(answering);
    let git_too = scenario["git"] == true;
    let mut history: Vec<String> = if git_too { git(&root, &["log", "--format=%s", "--all"]).trim().lines().map(str::to_owned).collect() } else { vec![] };
    history.sort();
    json!({
        "asked": *brain.asked.lock().unwrap(), "problems": problems, "room": clean_all(saved(&room), &root), "files": tree(&folder, ""), "history": history,
        "branch": if git_too { git(&root, &["symbolic-ref", "--short", "HEAD"]).trim().to_owned() } else { String::new() },
    })
}

/// The Electron app adds the last step's words to the instructions, and rewrites them whenever the shared memory
/// changes. Each time the provider's cache is lost, and the whole conversation counts as new. This app leaves the
/// instructions alone: the last words and the news go at the end of the conversation. This puts the last words of its
/// requests where they are here, and gives every step of a run the instructions of its first one.
fn steady(mut value: Value) -> Value {
    const FINISH: &str = "Finish with your written answer using the evidence already available.";
    const LOCATE: &str = "Use list_files to locate paths, search_in_files to search all folders, read_project for multiple files and read_file for line ranges. Use returned offsets to continue.";
    static LAST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n(This is the last step for this message|You kept asking for what you had already read|Finish now using the available evidence|Answer now using the evidence available|The run stops here)[^\n]*").unwrap());
    for asked in value["asked"].as_object_mut().unwrap().values_mut().map(|v| v.as_array_mut().unwrap()) {
        let mut run: Option<(Vec<Value>, String)> = None;
        for request in asked {
            let mut system = request["system"].as_str().unwrap().to_owned();
            if request["tools"].as_array().unwrap().is_empty() && !request["closed"].as_array().unwrap().is_empty() {
                system = system.replace(FINISH, LOCATE);
                if let Some(words) = LAST.find(&system).map(|found| found.as_str().trim_start().to_owned()) {
                    system = LAST.replace(&system, "").into_owned();
                    let messages = request["messages"].as_array_mut().unwrap();
                    match messages.last_mut().filter(|m| m["role"] == "user") {
                        Some(last) => last["content"] = format!("{}\n\n{words}", last["content"].as_str().unwrap()).into(),
                        None => messages.push(json!({ "role": "user", "content": words, "calls": [], "tool": null })),
                    }
                }
            }
            // An agent's own work in steps. Other instructions are the same in every step already.
            if system.contains("=== SHARED ROOM MEMORY") {
                // A step of the same run goes on from everything that was sent before.
                let messages = request["messages"].as_array().unwrap().clone();
                if let Some((_, words)) = run.as_ref().filter(|(before, _)| messages.len() > before.len() && messages.starts_with(before)) {
                    system.clone_from(words);
                }
                run = Some((messages, system.clone()));
            }
            request["system"] = system.into();
        }
    }
    value
}

/// This app asks for more in a summary, fills in the headings it left out and adds what it keeps itself. Without those
/// parts the summary must be the one the Electron app has.
fn plain_summary(value: Value) -> Value {
    static ADDED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\n## (Objective|Constraints|Done|Failed experiments|Pending)\n[^\n]*)*(\nThe summary says nothing about: [^\n]*)?\n\n=== KEPT BY THE APP [^\n]*(\n(What the user asked for|Rules the user gave|Commands that failed|Steps of the last plan|Not finished)[^\n]*|\n- [^\n]*)*").unwrap());
    match value {
        Value::String(text) if text.starts_with("Distill this engineering conversation") => "Distill".into(),
        Value::String(text) => ADDED.replace_all(&text, "").into_owned().into(),
        Value::Array(items) => items.into_iter().map(plain_summary).collect(),
        Value::Object(fields) => fields.into_iter().map(|(k, v)| (k, plain_summary(v))).collect::<Map<_, _>>().into(),
        other => other,
    }
}

/// The judge gets the answers in a random order. And this app tells the orchestrator of a locked project what can be done
/// there, where the Electron app says that changes are written straight away, so that one line isn't compared. Nor is what only this
/// app says about Git and GitHub's program.
fn comparable(mut value: Value) -> Value {
    static LETTER: LazyLock<Regex> = LazyLock::new(|| Regex::new("Proposal [A-Z]").unwrap());
    static LOCKED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\[READ-ONLY: nothing can be changed\]\n)[^\n]*").unwrap());
    static PROGRAMS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[ \n](Git and GitHub’s program `gh` work through|You can’t check here which programs this PC has|The same goes for one that says Git or `gh`)[^\n]*").unwrap());
    for request in value["asked"].as_object_mut().unwrap().values_mut().flat_map(|v| v.as_array_mut().unwrap()) {
        let system = LOCKED.replace(request["system"].as_str().unwrap(), "$1").into_owned();
        request["system"] = PROGRAMS.replace_all(&system, "").into();
        if request["system"].as_str().unwrap().starts_with("Blind Council Judge") {
            for message in request["messages"].as_array_mut().unwrap() {
                let text = LETTER.replace_all(message["content"].as_str().unwrap(), "Proposal").into_owned();
                let mut parts: Vec<&str> = text.split("\n\n").map(str::trim).filter(|p| !p.is_empty()).collect();
                parts.sort_unstable();
                message["content"] = parts.join("\n\n").into();
            }
        }
    }
    value
}

fn differences(at: &str, ours: &Value, theirs: &Value, found: &mut Vec<String>) {
    match (ours, theirs) {
        (Value::Object(a), Value::Object(b)) => {
            let keys: std::collections::BTreeSet<_> = a.keys().chain(b.keys()).collect();
            for key in keys {
                differences(&format!("{at}.{key}"), a.get(key).unwrap_or(&Value::Null), b.get(key).unwrap_or(&Value::Null), found);
            }
        }
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => a.iter().zip(b).enumerate().for_each(|(n, (a, b))| differences(&format!("{at}[{n}]"), a, b, found)),
        (Value::Number(a), Value::Number(b)) if a.as_f64() == b.as_f64() => {}
        (a, b) if a == b => {}
        (Value::String(a), Value::String(b)) => {
            let same = a.chars().zip(b.chars()).take_while(|(a, b)| a == b).count();
            let from = same.saturating_sub(60);
            let show = |text: &str| text.chars().skip(from).take(260).collect::<String>();
            found.push(format!("{at} differs at {same}:\n    ours   {:?}\n    theirs {:?}", show(a), show(b)));
        }
        (a, b) => {
            let show = |v: &Value| v.to_string().chars().take(500).collect::<String>();
            found.push(format!("{at}:\n    ours   {}\n    theirs {}", show(a), show(b)));
        }
    }
}

/// How much of what a room sent its agents again was the same from the start, and how much it sent again in all. A
/// provider's cache can only serve the first. The request before it from the same agent is what there is to repeat.
fn repeated(asked: &Value, tools_stay: bool) -> (usize, usize) {
    let (mut same, mut all) = (0, 0);
    for requests in asked.as_object().unwrap().values() {
        let mut before: Vec<String> = vec![];
        for request in requests.as_array().unwrap() {
            let tools = if tools_stay && request["tools"].as_array().unwrap().is_empty() { &request["closed"] } else { &request["tools"] };
            let mut now = vec![tools.to_string().repeat(20), request["system"].to_string()];
            now.extend(request["messages"].as_array().unwrap().iter().map(Value::to_string));
            // Only when it goes on from the last request. A new question has little to repeat.
            if before.len() > 2 && now.len() > before.len() && now[2] == before[2] {
                all += before.iter().map(String::len).sum::<usize>();
                same += before.iter().zip(&now).take_while(|(a, b)| a == b).map(|(a, _)| a.len()).sum::<usize>();
            }
            before = now;
        }
    }
    (same, all)
}

/// Where a room turned out differently than in the example.
fn unlike(ours: &Value, p: &Value) -> Vec<String> {
    let mut found = Vec::new();
    differences("", &comparable(plain_summary(ours.clone())), &comparable(steady(plain_summary(p["result"].clone()))), &mut found);
    found
}

/// Agents that work at the same time finish in an order that is up to chance. The example has one of them, so such a room
/// is played until it comes, a few times at most.
fn play_like(p: &Value) -> Value {
    let team = p["scenario"]["stream"]["parallel"].as_u64().is_some_and(|n| n > 1);
    let council = p["scenario"]["do"].as_array().unwrap().iter().any(|step| step["mode"] == "council");
    let tries = if team || council { 8 } else { 1 };
    let mut ours = play(&p["scenario"]);
    for _ in 1..tries {
        if unlike(&ours, p).is_empty() {
            break;
        }
        ours = play(&p["scenario"]);
    }
    ours
}

#[test]
fn asks_and_saves_the_same_as_the_current_engine() {
    let mut played = include_str!("parity.json").to_owned();
    if !cfg!(windows) {
        // The examples were made on Windows. This check says the same in the shell of the other systems.
        played = played.replace("if (Test-Path bad.txt) { exit 1 }", "if [ -e bad.txt ]; then exit 1; fi");
    }
    let all: Vec<Value> = serde_json::from_str(&played).unwrap();
    let only = std::env::var("ONLY").ok();
    // There the side chat is a conversation of its own. Here the orchestrator itself answers, which `rules.rs` tests.
    let own = |p: &&Value| p["scenario"]["name"] != "questions beside a workstream";
    let chosen: Vec<_> = all.iter().filter(own).filter(|p| only.as_ref().is_none_or(|o| p["scenario"]["name"].as_str().unwrap().contains(o.as_str()))).collect();
    assert!(!chosen.is_empty());
    let mut wrong = Vec::new();
    let (mut mine, mut theirs) = ((0, 0), (0, 0));
    // A few at a time.
    for some in chosen.chunks(6) {
        thread::scope(|scope| {
            let games: Vec<_> = some.iter().map(|p| (p, scope.spawn(|| play_like(p)))).collect();
            for (p, game) in games {
                let name = p["scenario"]["name"].as_str().unwrap();
                match game.join() {
                    Err(_) => wrong.push(format!("## {name}: ended unexpectedly")),
                    Ok(ours) => {
                        for (sum, (same, all)) in [(&mut mine, repeated(&ours["asked"], true)), (&mut theirs, repeated(&p["result"]["asked"], false))] {
                            *sum = (sum.0 + same, sum.1 + all);
                        }
                        let mut found = unlike(&ours, p);
                        if !found.is_empty() {
                            let more = found.len().saturating_sub(6);
                            found.truncate(6);
                            wrong.push(format!("## {name} ({more} more)\n  {}", found.join("\n  ")));
                        }
                    }
                }
            }
        });
    }
    let share = |(same, all): (usize, usize)| if all == 0 { 100 } else { same * 100 / all };
    println!("A cache could serve {}% of what was sent again. In the Electron app it was {}%.", share(mine), share(theirs));
    assert!(only.is_some() || (share(mine) >= 95 && share(mine) > share(theirs)), "{mine:?} and {theirs:?}");
    assert!(wrong.is_empty(), "{} of {} rooms differ\n{}", wrong.len(), chosen.len(), wrong.join("\n"));
}
