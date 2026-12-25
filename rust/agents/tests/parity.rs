//! The Rust app must send its agents exactly what the TypeScript app sends, and make the same of their answers.
//! `parity.json` comes from `npm run parity:rust`.
//!
//! Three things differ on purpose, because this app also accounts for what an agent used: every command-line agent is
//! asked for events, Claude Code gets the conversation in parts, and Claude's API is asked to keep it in its cache.
#![cfg(windows)]

mod common;

use agent_room_agents::cli::{Times, build_args, build_prompt, failure, parse_tool_calls};
use agent_room_agents::events::CliEvents;
use agent_room_agents::{Agents, Image, Request, Tool, Turn};
use agent_room_core::catalog;
use agent_room_core::model::ProviderId;
use common::*;
use regex::Regex;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::LazyLock;

static DATA: LazyLock<Value> = LazyLock::new(|| {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("agent images");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("a b.png"), [137, 80, 78, 71, 0, 255]).unwrap();
    fill(&serde_json::from_str(include_str!("parity.json")).unwrap(), "<images>", &folder.display().to_string())
});

/// Puts a real folder in place of its name.
fn fill(value: &Value, name: &str, folder: &str) -> Value {
    let escaped = json!(folder).to_string();
    serde_json::from_str(&value.to_string().replace(name, &escaped[1..escaped.len() - 1])).unwrap()
}

/// IDs made on the way are different every time.
fn same_ids(value: Value) -> Value {
    static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new("[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[0-9a-f]{4}-[0-9a-f]{12}").unwrap());
    serde_json::from_str(&ID.replace_all(&value.to_string(), "00000000-0000-4000-8000-000000000000")).unwrap()
}

fn read<T: DeserializeOwned>(value: &Value) -> T {
    serde_json::from_value(value.clone()).unwrap_or_else(|e| panic!("{e}: {value}"))
}

fn rows(name: &str) -> &'static Vec<Value> {
    let rows = DATA[name].as_array().unwrap();
    assert!(!rows.is_empty());
    rows
}

fn request(ask: &Value) -> Request {
    let text = |name: &str| ask[name].as_str().map(str::to_owned);
    let tools = |name: &str| read::<Option<Vec<Tool>>>(&ask[name]).unwrap_or_default();
    let provider: ProviderId = read(&ask["providerId"]);
    Request {
        watch: recorder(provider.clone(), ask["watch"].as_str().unwrap_or("")).0,
        provider,
        mode: ask["mode"].as_str().unwrap_or("cli").into(),
        model: text("model").unwrap_or_default(),
        effort: ask["reasoningEffort"].as_str().unwrap_or("default").into(),
        api_key: text("apiKey"),
        base_url: text("baseUrl"),
        cwd: text("cwd"),
        read_only: ask["readOnly"] == true,
        max_output_tokens: ask["maxOutputTokens"].as_u64().map(|n| n as u32),
        system_prompt: text("systemPrompt").unwrap_or_default(),
        messages: read::<Option<Vec<Turn>>>(&ask["messages"]).unwrap_or_default(),
        images: read::<Option<Vec<Image>>>(&ask["images"]).unwrap_or_default(),
        tools: tools("tools"),
        closed_tools: tools("closedTools"),
        ..Default::default()
    }
}

/// The reply or the error, as it was recorded.
fn outcome(agents: &Agents, request: &Request) -> Value {
    match agents.complete(request) {
        Ok(reply) => same_ids(json!({ "reply": reply })),
        Err(error) => json!({ "error": error_json(&error) }),
    }
}

fn expected(row: &Value) -> Value {
    if row["error"].is_object() {
        let mut error = row["error"].clone();
        // The TypeScript app says "API" twice here.
        error["message"] = json!(error["message"].as_str().unwrap().replace("API API key", "API key"));
        return json!({ "error": error });
    }
    let mut reply = row["reply"].clone();
    if reply["truncated"].is_null() {
        reply["truncated"] = false.into();
    }
    json!({ "reply": reply })
}

/// The recorded command line, with events asked for where the TypeScript app asks for plain text, and with ToolSearch.
fn with_events(args: &Value, ask: &Value) -> Value {
    let mut args: Vec<String> = read(args);
    let quiet = !ask["watch"].as_str().unwrap_or("").contains("work");
    match ask["providerId"].as_str().unwrap() {
        "claude" => {
            args.splice(1..1, ["--input-format".to_owned(), "stream-json".into()]);
            if let Some(at) = args.iter().position(|a| a == "--tools") {
                args[at + 1] = args[at + 1].replace("Read,Grep,Glob", "Read,Grep,Glob,ToolSearch");
            }
            if quiet {
                assert_eq!(args[3..6], ["--output-format", "text", "--no-session-persistence"]);
                args[4] = "stream-json".into();
                args.splice(6..6, ["--verbose".to_owned(), "--include-partial-messages".into()]);
            }
        }
        "chatgpt" if quiet => args.insert(4, "--json".into()),
        _ => {
            if let Some(at) = args.iter().position(|a| a == "-o") {
                assert_eq!(args[at + 1], if quiet { "text" } else { "stream-json" });
                args[at + 1] = "stream-json".into();
            }
        }
    }
    json!(args)
}

/// The recorded input of Claude Code, and the parts it gets now. The same words are in both, apart from the last line.
fn assert_same_words(recorded: &str, sent: &str) {
    let sent: Value = serde_json::from_str(sent).unwrap();
    let parts: Vec<&str> = sent["message"]["content"].as_array().unwrap().iter().map(|part| part["text"].as_str().unwrap()).collect();
    let (old, new) = ("\n\nRespond concisely and directly to the latest user or tool output above.", "The conversation so far follows. Respond concisely and directly to its latest user or tool output.\n\n");
    let (sent, recorded) = (parts.join("\n\n"), recorded.strip_suffix(old).unwrap().to_owned());
    // Attached pictures are named before the conversation now.
    let (talk, pictures) = recorded.split_once("\n\nThe user attached these images").map_or((recorded.as_str(), String::new()), |(talk, rest)| (talk, format!("The user attached these images{rest}\n\n")));
    assert_eq!(sent, talk.replacen("=== CONVERSATION ===", &format!("{pictures}{new}=== CONVERSATION ==="), 1));
}

/// Takes out what asks Claude to keep a request in its cache. Everything else must be the same.
fn without_cache(mut body: Value, claude: bool) -> Value {
    if !claude || !body["tools"].is_array() {
        return body;
    }
    assert_eq!(body.as_object_mut().unwrap().shift_remove("cache_control"), Some(json!({ "type": "ephemeral" })));
    body["system"] = body["system"][0]["text"].clone();
    for message in body["messages"].as_array_mut().unwrap() {
        let Some(blocks) = message["content"].as_array_mut() else { continue };
        let marked = blocks.last_mut().is_some_and(|block| block.as_object_mut().unwrap().shift_remove("cache_control").is_some());
        // A single text is written as a string without one.
        if marked && blocks.len() == 1 && blocks[0]["type"] == "text" {
            message["content"] = blocks[0]["text"].clone();
        }
    }
    body
}

#[test]
fn command_lines_and_prompts() {
    for row in rows("args") {
        let program = row["program"].as_str().unwrap();
        assert_eq!(json!(build_args(&request(&row["ask"]), Path::new(program))), with_events(&row["args"], &row["ask"]), "{program} {}", row["ask"]);
    }
    for row in rows("prompts") {
        assert_eq!(build_prompt(&request(&row["ask"]), true), row["prompt"].as_str().unwrap());
    }
}

#[test]
fn tool_requests_and_problems() {
    for row in rows("toolTexts") {
        let (text, calls) = parse_tool_calls(row["text"].as_str().unwrap());
        assert_eq!(same_ids(json!({ "text": row["text"], "cleanText": text, "toolCalls": calls })), *row);
    }
    for row in rows("failures") {
        let text = row["text"].as_str().unwrap();
        let ours = failure(String::new(), text);
        assert_eq!(json!({ "text": text, "isRateLimit": ours.rate_limit, "isOutage": ours.outage, "retryable": ours.retryable }), *row);
    }
}

#[test]
fn what_the_programs_report() {
    for row in rows("streamed") {
        let name = &row["name"];
        let mut request = request(&row["ask"]);
        let (watch, events) = recorder(request.provider.clone(), row["ask"]["watch"].as_str().unwrap_or(""));
        request.watch = watch;
        let mut stream = CliEvents::new(&request, row["nativeReview"] == true);
        for (step, state) in row["steps"].as_array().unwrap().iter().zip(row["states"].as_array().unwrap()) {
            let follow_up = match step.as_str() {
                Some(text) => {
                    stream.write(text.as_bytes());
                    None
                }
                None => Some(stream.begin_answer_follow_up()),
            };
            assert_eq!(json!({ "followUp": follow_up, "complete": stream.turn_complete(), "answerOnly": stream.answer_only(), "blocked": stream.blocked() }), *state, "{name}");
        }
        let end = stream.end();
        let mut ours = json!({ "text": end.text, "model": end.model, "error": end.error.unwrap_or_default() });
        end.spent.usage.input.known().inspect(|n| ours["inputTokens"] = (*n).into());
        end.spent.usage.output.known().inspect(|n| ours["outputTokens"] = (*n).into());
        assert_eq!(ours, row["end"], "{name}");
        assert_eq!(json!(*events.lock().unwrap()), row["events"], "{name}");
    }
}

#[test]
fn whole_runs_of_the_programs() {
    std::thread::scope(|scope| {
        for row in rows("whole") {
            scope.spawn(move || {
                let name = &row["name"];
                let stage = Stage::new(&format!("{}.cmd", row["program"].as_str().unwrap()), &row["script"]);
                let row = fill(row, "<folder>", &stage.path());
                let mut request = request(&row["ask"]);
                let (watch, events) = recorder(request.provider.clone(), row["ask"]["watch"].as_str().unwrap_or(""));
                (request.watch, request.cli_path) = (watch, Some(stage.program.clone()));
                assert_eq!(outcome(&Agents::new(), &request), expected(&row), "{name}");
                let seen = stage.seen();
                assert_eq!(seen["args"], with_events(&row["seen"]["args"], &row["ask"]), "{name}");
                match (seen["input"].as_str(), row["seen"]["input"].as_str()) {
                    (Some(ours), Some(theirs)) if row["ask"]["providerId"] == "claude" && !theirs.is_empty() => assert_same_words(theirs, ours),
                    _ => assert_eq!(seen["input"], row["seen"]["input"], "{name}"),
                }
                if row["events"].is_array() {
                    assert_eq!(json!(*events.lock().unwrap()), row["events"], "{name}");
                }
            });
        }
    });
}

#[test]
fn which_programs_are_installed() {
    let claude = Stage::new("claude.cmd", &json!([{ "err": "9.9 (Claude Code)\n" }]));
    let codex = Stage::new("codex.cmd", &json!([{ "out": "x" }, { "exit": 1 }]));
    let agy = Stage::new("agy.cmd", &json!([{ "out": "1.2.3 \nmore\n" }]));
    let mut settings = catalog::default_settings();
    let stages = [(ProviderId::Claude, &claude), (ProviderId::ChatGpt, &codex), (ProviderId::Gemini, &agy)];
    for (id, stage) in &stages {
        settings.providers.get_mut(id).unwrap().cli_path = Some(stage.program.clone());
    }
    let agents = Agents::new();
    let config = |id: ProviderId| agent_room_core::model::ProviderConfig { mode: "cli".into(), ..settings.providers[&id].clone() };
    assert!(!agents.available(&config(ProviderId::Claude), true));
    let found = agents.detect(&settings);
    for (ours, theirs) in found.iter().zip(rows("found")) {
        let stage = stages.iter().find(|(id, _)| *id == ours.provider_id).map(|(_, stage)| stage.path());
        let mut theirs = fill(theirs, "<folder>", &stage.unwrap_or_default());
        if let Some(version) = theirs["version"].as_str().map(|v| v.trim_end().to_owned()) {
            theirs["version"] = version.into();
        }
        assert_eq!(json!(ours), theirs);
    }
    assert_eq!(found.len(), rows("found").len());
    assert!(agents.available(&config(ProviderId::Claude), false) && !agents.available(&config(ProviderId::ChatGpt), true));

    let list = Stage::new("agy.cmd", &json!([{ "out": "Fetching models\ngemini-4-neon-high   Gemini 4\n  gemini-x\tX\r\n\nA line of words\nplain\n" }]));
    let models = |program: &str| agents.models(&agent_room_core::model::ProviderConfig { cli_path: Some(program.to_owned()), ..config(ProviderId::Gemini) }, None);
    assert_eq!(json!([models(&list.program), models(&claude.program)]), DATA["agyModels"]);
    assert_eq!(list.seen()["args"], json!(["models"]));
}

#[test]
fn web_requests_and_their_answers() {
    for row in rows("api") {
        let name = &row["name"];
        let answers = row["answers"].as_array().unwrap().iter()
            .map(|a| Answer::new(a["status"].as_u64().unwrap() as u16, a["type"].as_str().unwrap(), a["body"].as_str().unwrap())).collect();
        let server = Server::start(answers);
        let agents = Agents::standing_in(Some(server.address.clone()), Times::default());
        let mut request = request(&row["ask"]);
        let (watch, events) = recorder(request.provider.clone(), row["ask"]["watch"].as_str().unwrap_or(""));
        request.watch = watch;
        assert_eq!(outcome(&agents, &request), expected(row), "{name} {}", row["ask"]);
        assert_eq!(json!(*events.lock().unwrap()), row["events"], "{name}");

        let (asked, sent) = (server.asked(), row["sent"].as_array().unwrap());
        assert_eq!(asked.len(), sent.len(), "{name}");
        for (ours, theirs) in asked.iter().zip(sent) {
            assert_eq!((ours.method.as_str(), &ours.path[1..]), ("POST", theirs["url"].as_str().unwrap().split_once("://").unwrap().1), "{name}");
            let claude = row["ask"]["providerId"] == "claude";
            assert_eq!(without_cache(serde_json::from_slice(&ours.body).unwrap(), claude), theirs["body"], "{name}");
            let headers = theirs["headers"].as_object().unwrap();
            for (header, value) in headers {
                assert_eq!(ours.header(header), value.as_str(), "{name} {header}");
            }
            let extra: Vec<_> = ours.headers.iter().filter(|(n, v)| !headers.keys().any(|k| k.eq_ignore_ascii_case(n)) && v.contains("test-key")).collect();
            assert!(extra.is_empty() && !ours.path.contains("test-key"), "{name} {extra:?}");
        }
    }
}
