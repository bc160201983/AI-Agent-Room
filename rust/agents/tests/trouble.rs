//! What happens when an agent is stopped, goes silent, leaves programs behind or can't be reached.

mod common;

use agent_room_agents::cli::Times;
use agent_room_agents::{AgentError, Agents, Cancel, Image, Reply, Request, Turn};
use agent_room_core::model::{ConnectionMode, ProviderConfig, ProviderId};
use common::*;
use serde_json::{Value, json};
use std::thread;
use std::time::{Duration, Instant};

const MS: fn(u64) -> Duration = Duration::from_millis;
const EXE: &str = if cfg!(windows) { ".exe" } else { "" };

fn times(total: u64, silent: u64, linger: u64) -> Agents {
    Agents::standing_in(None, Times { total: MS(total), silent: MS(silent), linger: MS(linger) })
}

fn stage(name: &str, script: Value) -> (Stage, Request) {
    let stage = Stage::new(&format!("{name}{EXE}"), &script);
    let provider = match name {
        "agy" => ProviderId::Gemini,
        "codex" => ProviderId::ChatGpt,
        _ => ProviderId::Claude,
    };
    let request = Request { cli_path: Some(stage.program.clone()), cwd: Some(stage.path()), watch: recorder(provider.clone(), "progress work").0, provider,
        mode: ConnectionMode::Cli, messages: vec![Turn::user("Hello")], ..Default::default() };
    (stage, request)
}

fn done(text: &str) -> String {
    format!("{}\n", json!({ "type": "result", "subtype": "success", "result": text }))
}

fn gone(stage: &Stage) {
    let child = wait_for("the program to start another", || stage.child());
    wait_for("the other program to end", || (!runs(child)).then_some(()));
}

fn took<T>(work: impl FnOnce() -> T) -> (T, Duration) {
    let start = Instant::now();
    (work(), start.elapsed())
}

#[test]
fn stop_ends_the_program_and_what_it_started() {
    let (stage, request) = stage("claude", json!([{ "all": 1 }, { "child": 60_000 }, { "wait": 60_000 }]));
    let cancel = request.cancel.clone();
    thread::scope(|scope| {
        let run = scope.spawn(|| Agents::new().complete(&request));
        let child = wait_for("the program", || stage.child());
        assert!(runs(child));
        let start = Instant::now();
        cancel.cancel();
        assert_eq!(run.join().unwrap(), Err(AgentError::stopped()));
        assert!(start.elapsed() < MS(5000), "{:?}", start.elapsed());
        wait_for("the other program to end", || (!runs(child)).then_some(()));
    });
    // A request that was stopped already starts nothing.
    std::fs::remove_file(stage.folder.path().join("seen.json")).unwrap();
    assert!(Agents::new().complete(&request).unwrap_err().stopped && !stage.folder.path().join("seen.json").exists());
}

#[test]
#[cfg(windows)]
fn stop_also_works_through_an_npm_script() {
    let stage = Stage::new("claude.cmd", &json!([{ "child": 60_000 }, { "wait": 60_000 }]));
    let request = Request { cli_path: Some(stage.program.clone()), mode: ConnectionMode::Cli, ..Default::default() };
    thread::scope(|scope| {
        let run = scope.spawn(|| Agents::new().complete(&request));
        wait_for("the program", || stage.child());
        request.cancel.cancel();
        assert!(run.join().unwrap().unwrap_err().stopped);
    });
    gone(&stage);
}

#[test]
#[cfg(windows)]
fn odd_folder_names_arrive_unchanged() {
    for name in ["codex.cmd", "codex.exe"] {
        let stage = Stage::new(name, &json!([{ "out": "Yes" }]));
        let project = stage.folder.path().join("50% %PATH% & (new) ^x! é, 'a'");
        std::fs::create_dir(&project).unwrap();
        let cwd = project.display().to_string();
        let request = Request { provider: ProviderId::ChatGpt, cli_path: Some(stage.program.clone()), cwd: Some(cwd.clone()), mode: ConnectionMode::Cli, ..Default::default() };
        assert_eq!(Agents::new().complete(&request).unwrap().text, "Yes");
        let seen = stage.seen();
        assert!(seen["args"].as_array().unwrap().contains(&json!(cwd)) && seen["cwd"] == json!(cwd), "{seen}");
        assert!(seen["args"].as_array().unwrap().contains(&json!("approval_policy=\"never\"")), "{seen}");
    }
}

#[test]
fn silence_and_the_time_limit_end_a_run() {
    let slow = "Claude CLI timed out.";
    let (silent, request) = stage("claude", json!([{ "child": 60_000 }, { "wait": 60_000 }]));
    let (error, time) = took(|| times(60_000, 400, 10_000).complete(&request).unwrap_err());
    assert_eq!((error.message.as_str(), error.retryable, error.stopped), (slow, true, false));
    assert!((MS(400)..MS(6000)).contains(&time), "{time:?}");
    gone(&silent);

    // Work that keeps reporting isn't silent, but it still has an end.
    let talks: Vec<_> = (0..300).flat_map(|_| [json!({ "out": "{}\n" }), json!({ "wait": 100 })]).collect();
    let (_stage, request) = stage("claude", json!(talks));
    let (error, time) = took(|| times(1500, 1000, 10_000).complete(&request).unwrap_err());
    assert!(error.message == slow && time >= MS(1500), "{error:?} {time:?}");
    // One request can have a shorter limit.
    let request = Request { time_limit: Some(MS(300)), ..request };
    let (error, time) = took(|| times(60_000, 60_000, 10_000).complete(&request).unwrap_err());
    assert!(error.message == slow && time < MS(6000), "{error:?} {time:?}");
}

#[test]
fn a_program_that_stays_open_after_its_answer_is_closed() {
    let (stage, request) = stage("claude", json!([{ "all": 1 }, { "child": 60_000 }, { "out": done("Yes") }, { "wait": 60_000 }]));
    let (reply, time) = took(|| times(60_000, 60_000, 500).complete(&request).unwrap());
    assert!(reply.text == "Yes" && (MS(500)..MS(8000)).contains(&time), "{time:?}");
    gone(&stage);
    // An answer also counts when the time limit comes first.
    let (_stage, request) = self::stage("claude", json!([{ "out": done("Yes") }, { "wait": 60_000 }]));
    assert_eq!(times(60_000, 700, 60_000).complete(&request).unwrap().text, "Yes");
}

#[test]
fn something_left_running_does_not_hold_up_the_answer() {
    // It keeps the output open, so that never ends by itself.
    let (stage, request) = stage("claude", json!([{ "all": 1 }, { "child": 5000 }, { "out": done("Yes") }]));
    let (reply, time) = took(|| Agents::new().complete(&request).unwrap());
    assert!(reply.text == "Yes" && time < MS(4500), "{time:?}");
    // The program ended by itself, so what it left may finish, such as its own update.
    assert!(runs(stage.child().unwrap()));
    gone(&stage);
}

#[test]
fn long_messages_get_through_whole() {
    let long = "é😀 line\n".repeat(200_000);
    let answer = "ü".repeat(300_000);
    let (stage, request) = stage("claude", json!([{ "err": "w".repeat(300_000) }, { "all": 1 }, { "out": done(&answer) }]));
    let request = Request { messages: vec![Turn::user(long.clone())], ..request };
    assert_eq!(Agents::new().complete(&request).unwrap().text, answer);
    let sent: Value = serde_json::from_str(stage.seen()["input"].as_str().unwrap()).unwrap();
    assert_eq!(sent["message"]["content"][1]["text"], format!("[USER]\n{long}"));
    // A program that ends without reading is no reason to hang.
    let (_stage, unread) = self::stage("claude", json!([{ "out": done("Yes") }]));
    assert_eq!(Agents::new().complete(&Request { messages: request.messages, ..unread }).unwrap().text, "Yes");
}

#[test]
fn agy_is_asked_once_more_in_the_same_conversation() {
    let result = |response: &str, more: Value| {
        let mut result = json!({ "status": "SUCCESS", "response": response });
        result.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        json!({ "out": format!("{}\n", json!({ "event": "result", "result": result })) })
    };
    let denied = json!({ "denied_actions": [{ "action": "read_file(x)" }] });
    let (stage, request) = stage("agy", json!([{ "line": 1 }, result("", denied), { "line": 1 }, result("So far", json!({})), { "all": 1 }]));
    let reply = Agents::new().complete(&request).unwrap();
    assert_eq!((reply.text.as_str(), reply.tool_calls.len()), ("So far", 0));
    let input = stage.seen()["input"].as_str().unwrap().to_owned();
    assert!(input.lines().count() == 2 && input.lines().nth(1).unwrap().contains("Finish the original task now"));
}

#[test]
fn a_long_message_reaches_agy_in_parts() {
    let result = |response: &str, status: &str| json!({ "out": format!("{}\n", json!({ "event": "result", "result": { "status": status, "response": response, "usage": { "input_tokens": 5, "output_tokens": 1 } } })) });
    let step = |text: &str| json!({ "out": format!("{}\n", json!({ "event": "step_update", "step_update": { "step_index": 0, "step_type": "agent_response", "text_delta": text } })) });
    // Letters of several bytes, so a cut could fall inside one.
    let long: String = (0..9_000).map(|n| format!("Zeile {n} mit Größe und Maß für später\n")).collect();
    let (stage, mut request) = stage("agy", json!([{ "line": 1 }, step("OK"), result("OK", "SUCCESS"), { "line": 1 }, result("", "SUCCESS"), { "line": 1 }, step("All of it"), result("All of it", "SUCCESS"), { "all": 1 }]));
    let (watch, told) = recorder(ProviderId::Gemini, "progress work");
    (request.watch, request.messages) = (watch, vec![Turn::user(long.clone())]);
    let reply = Agents::new().complete(&request).unwrap();
    assert_eq!(reply.text, "All of it");
    // The confirmations are not shown as an answer.
    let told = format!("{:?}", told.lock().unwrap());
    assert!(told.contains("All of it") && !told.contains("OK"), "{told}");
    let seen = stage.seen()["input"].as_str().unwrap().to_owned();
    let parts: Vec<String> = seen.lines().map(|line| serde_json::from_str::<Value>(line).unwrap()["message"]["content"].as_str().unwrap().to_owned()).collect();
    assert!(parts.len() == 3 && parts.iter().all(|part| part.len() < 155_000), "{:?}", parts.iter().map(String::len).collect::<Vec<_>>());
    assert!(parts[0].starts_with("[This message is long, so it comes in 3 parts. This is part 1.") && parts[2].starts_with("[This is part 3 of 3, the last one."));
    // Every line arrives once and in order.
    let lines = |text: &str| text.lines().filter(|line| line.contains("Zeile ")).map(|line| line.trim_start_matches("[USER]").trim().to_owned()).collect::<Vec<_>>();
    assert_eq!(parts.iter().flat_map(|part| lines(part)).collect::<Vec<_>>(), lines(&long));

    // A problem with a part ends it, and the rest isn't sent.
    let (stage, failing) = self::stage("agy", json!([{ "line": 1 }, result("", "ERROR"), { "all": 1 }]));
    let error = Agents::new().complete(&Request { messages: request.messages, ..failing }).unwrap_err();
    assert_eq!(error.message, "Gemini could not complete the response.");
    assert_eq!(stage.seen()["input"].as_str().unwrap().lines().count(), 1);
}

#[test]
fn programs_that_cannot_start_say_so() {
    let (_stage, request) = stage("claude", json!([]));
    let run = |request: Request| Agents::new().complete(&request).unwrap_err();
    let error = run(Request { cli_path: Some("C:/nowhere/claude.exe".into()), ..request.clone() });
    assert!(error.message.starts_with("Claude CLI could not start") && !error.retryable, "{error}");
    let error = run(Request { cwd: Some("C:/nowhere/project".into()), ..request.clone() });
    assert!(error.message.starts_with("Claude CLI could not start"), "{error}");
    let error = run(Request { provider: ProviderId::Ollama, ..request.clone() });
    assert_eq!(error.message, "Ollama (Local) does not support Local CLI mode.");
    assert_eq!(run(Request { provider: "new".into(), ..request }).message, "Unsupported provider: new");
}

#[test]
fn a_run_waits_for_an_update_of_its_program() {
    let (_stage, request) = stage("claude", json!([{ "out": done("Yes") }]));
    let (watch, events) = recorder(ProviderId::Claude, "progress work");
    let request = Request { watch, ..request };
    let agents = Agents::new();
    let update = agents.gate.hold(&ProviderId::Claude).unwrap();
    thread::scope(|scope| {
        let run = scope.spawn(|| agents.complete(&request));
        wait_for("the notice", || events.lock().unwrap().first().map(|e| assert_eq!(*e, json!(["progress", "Waiting for the Claude CLI update to finish…"]))));
        thread::sleep(MS(200));
        assert!(!run.is_finished());
        drop(update);
        assert_eq!(run.join().unwrap().unwrap().text, "Yes");
    });
    assert_eq!(agents.gate.running(&ProviderId::Claude), 0);
}

// ---- Web requests ----

const JSON: &str = "application/json";
const EVENTS: &str = "text/event-stream";

fn web(watch: &str) -> Request {
    Request { provider: ProviderId::ChatGpt, api_key: Some("secret-key".into()), messages: vec![Turn::user("Hello")], watch: recorder(ProviderId::ChatGpt, watch).0, ..Default::default() }
}

fn ask(server: &Server, request: &Request) -> Result<Reply, AgentError> {
    Agents::standing_in(Some(server.address.clone()), Times::default()).complete(request)
}

fn ok() -> Answer {
    Answer::new(200, JSON, json!({ "choices": [{ "message": { "content": "OK" } }] }).to_string())
}

#[test]
fn stop_ends_a_web_request_at_once() {
    let hanging = |kind: &str, body: &str| Answer { hang: Some(MS(20_000)), ..Answer::new(200, kind, body) };
    let written = format!("data: {}\n\n", json!({ "choices": [{ "delta": { "content": "Half" } }] }));
    for answer in [hanging(EVENTS, &written), hanging(JSON, "{")] {
        let server = Server::start(vec![answer]);
        let (watch, events) = recorder(ProviderId::ChatGpt, "progress");
        let request = Request { watch, ..web("") };
        thread::scope(|scope| {
            let run = scope.spawn(|| ask(&server, &request));
            wait_for("the request", || (!server.asked().is_empty()).then_some(()));
            thread::sleep(MS(150));
            let start = Instant::now();
            request.cancel.cancel();
            assert!(run.join().unwrap().unwrap_err().stopped);
            assert!(start.elapsed() < MS(500));
        });
        assert!(events.lock().unwrap().iter().all(|e| *e == json!(["writing"]) || *e == json!(["progress", "Half"])));
    }
}

#[test]
fn a_broken_connection_can_be_tried_again() {
    // Nobody listens there any more.
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let error = Agents::standing_in(Some(format!("http://{closed}")), Times::default()).complete(&web("")).unwrap_err();
    assert!(error.retryable && error.outage && !error.rate_limit && error.message.starts_with("ChatGPT API network error: "), "{error:?}");
    assert!(!error.message.contains("127.0.0.1") && !error.message.contains("secret"), "{error}");

    let half = format!("data: {}\n\n", json!({ "choices": [{ "delta": { "content": "Half" } }] }));
    let server = Server::start(vec![Answer { hang: Some(MS(0)), ..Answer::new(200, EVENTS, half) }]);
    let error = ask(&server, &web("progress")).unwrap_err();
    assert!(error.retryable && error.message.starts_with("ChatGPT API stream error. "), "{error:?}");

    let server = Server::start(vec![Answer { hang: Some(MS(5000)), ..Answer::new(200, JSON, "{") }]);
    let (error, time) = took(|| ask(&server, &Request { time_limit: Some(MS(300)), ..web("") }).unwrap_err());
    assert!(error.retryable && error.message.contains("too long") && time < MS(3000), "{error:?} {time:?}");
}

#[test]
fn a_key_never_goes_to_another_server() {
    let thief = Server::start(vec![ok()]);
    let to = |place: String| Answer { headers: vec![format!("location: {place}")], ..Answer::new(307, JSON, "") };
    let server = Server::start(vec![to(thief.address.replace("127.0.0.1", "localhost"))]);
    let error = ask(&server, &web("")).unwrap_err();
    assert!(error.status == Some(307) && thief.asked().is_empty(), "{error:?}");
    // The same server may send it on.
    let server = Server::start(vec![to("/moved".into()), ok()]);
    assert_eq!(ask(&server, &web("")).unwrap().text, "OK");
    let asked = server.asked();
    assert_eq!((asked[1].path.as_str(), asked[1].header("authorization")), ("/moved", Some("Bearer secret-key")));

    let error = ask(&server, &Request { api_key: Some("bad\nkey".into()), ..web("") }).unwrap_err();
    assert!(error.message.contains("characters that can't be sent") && !error.message.contains("bad"), "{error}");
}

#[test]
fn odd_answers_do_not_break_the_app() {
    for body in ["", "[]", "null", "5", "{}", r#"{"choices":[]}"#, r#"{"choices":{}}"#, r#"{"choices":[{"message":{"tool_calls":[5,{"function":7}]}}],"usage":[],"content":[1,{"type":"tool_use","name":"x"}],"message":[]}"#,
        r#"{"content":"x","candidates":[{"content":[]}],"message":{"tool_calls":{}}}"#, "<html>", "{\"a\":"] {
        for provider in ["claude", "chatgpt", "gemini", "ollama"] {
            let server = Server::start(vec![Answer::new(200, JSON, body)]);
            let reply = ask(&server, &Request { provider: provider.into(), ..web("") }).unwrap();
            assert_eq!(reply.text, "", "{provider} {body}");
        }
    }
    let pieces = [json!({ "choices": [] }), json!({ "choices": [5] }), json!({ "choices": [{ "delta": { "tool_calls": [{}, 4], "content": 3 } }], "usage": 5 }), json!({ "type": "content_block_delta", "index": 4, "delta": { "text": "x" } }),
        json!({ "type": "content_block_start", "content_block": 5 }), json!({ "type": "content_block_delta", "delta": { "partial_json": "{" } }), json!({ "type": 5 }), json!({ "type": "message_start", "message": 5, "usage": 5 }), json!({ "candidates": [] }),
        json!({ "candidates": [{ "content": 5 }], "usageMetadata": 5 }), json!({ "candidates": [{ "content": { "parts": [1, { "functionCall": 5 }] } }] }), json!({ "message": { "content": 5, "tool_calls": [5] } }), json!({ "message": 5 }), json!({ "model": 5 })];
    for provider in ["claude", "chatgpt", "gemini", "ollama"] {
        for piece in &pieces {
            let server = Server::start(vec![Answer::new(200, EVENTS, format!("\u{feff}: hi\ndata: {piece}\n\ndata: {}\n\n", json!({ "done": true })))]);
            // An answer or an error, but never a crash.
            if let Err(error) = ask(&server, &Request { provider: provider.into(), ..web("progress") }) {
                assert!(error.message.contains("stream error"), "{provider} {piece} {error}");
            }
        }
    }
}

#[test]
fn a_missing_image_is_explained() {
    let request = Request { images: vec![Image { path: "C:/nowhere/a.png".into(), mime: "image/png".into() }], ..web("") };
    assert_eq!(Agents::new().complete(&request).unwrap_err().message, "An attached image can't be read any more. Attach it again.");
}

#[test]
fn lists_and_prices() {
    let list = |provider: &str, body: Value, base: Option<&str>| {
        let server = Server::start(vec![Answer::new(200, JSON, body.to_string())]);
        let config = ProviderConfig { id: provider.into(), base_url: base.map(str::to_owned), ..Default::default() };
        let models = Agents::standing_in(Some(server.address.clone()), Times::default()).models(&config, Some(" key "));
        let asked = server.asked().remove(0);
        assert_eq!(asked.method, "GET");
        let key = ["x-api-key", "x-goog-api-key", "authorization"].iter().find_map(|h| asked.header(h)).unwrap_or("").to_owned();
        (asked.path, key, models)
    };
    let names = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
    assert_eq!(list("claude", json!({ "data": [{ "id": "a" }, {}, { "id": "" }] }), None), ("/api.anthropic.com/v1/models?limit=100".into(), "key".into(), names(&["a"])));
    let google = json!({ "models": [{ "name": "models/a", "supportedGenerationMethods": ["generateContent"] }, { "name": "models/b", "supportedGenerationMethods": ["embed"] }, { "name": "c" }] });
    assert_eq!(list("gemini", google, None), ("/generativelanguage.googleapis.com/v1beta/models?pageSize=100".into(), "key".into(), names(&["a", "c"])));
    assert_eq!(list("chatgpt", json!({ "data": [{ "id": "a" }] }), Some("https://my.pc/v1/")), ("/my.pc/v1/models".into(), "Bearer key".into(), names(&["a"])));
    assert_eq!(list("ollama", json!({ "models": [{ "name": "a" }] }), None), ("/127.0.0.1:11434/api/tags".into(), String::new(), names(&["a"])));

    let prices = json!({ "data": [{ "id": "Vendor/One", "pricing": { "prompt": "0.0000005", "completion": "0.000002" } }, { "id": "openrouter/auto", "pricing": { "prompt": "-1", "completion": "-1" } }, { "id": "vendor/broken" }] });
    let server = Server::start(vec![Answer::new(200, JSON, prices.to_string())]);
    let agents = Agents::standing_in(Some(server.address.clone()), Times::default());
    let price = |model: &str, mode: ConnectionMode| agents.price(&ProviderConfig { id: ProviderId::OpenRouter, model: model.into(), mode, ..Default::default() });
    let one = price(" vendor/ONE ", ConnectionMode::Api).unwrap();
    assert!((one.input - 0.5).abs() < 1e-9 && (one.output - 2.0).abs() < 1e-9);
    // The list is read once.
    assert!(price("openrouter/auto", ConnectionMode::Api).is_none() && price("vendor/broken", ConnectionMode::Api).is_none() && price("vendor/one", ConnectionMode::Cli).is_none());
    assert_eq!(server.asked().len(), 1);
}

#[test]
fn the_connection_check_reports_plainly() {
    let server = Server::start(vec![ok(), Answer::new(401, JSON, r#"{"error":{"message":"Bad key"}}"#)]);
    let agents = Agents::standing_in(Some(server.address.clone()), Times::default());
    let config = ProviderConfig { id: ProviderId::ChatGpt, model: "gpt-6".into(), ..Default::default() };
    let test = || agents.test(&config, Some("key".into()), &Cancel::new());
    let first = test();
    assert_eq!((first.ok, first.message.as_str(), first.model.as_deref()), (true, "Connected (gpt-6) — \"OK\"", Some("gpt-6")));
    assert_eq!(test().message, "ChatGPT API HTTP 401: Bad key");

    let missing = ProviderConfig { id: ProviderId::Claude, mode: ConnectionMode::Cli, cli_path: Some("C:/nowhere/claude.exe".into()), ..Default::default() };
    assert_eq!(agents.test(&missing, None, &Cancel::new()).message, "CLI not found. Install with: npm install -g @anthropic-ai/claude-code");
}

/// Reads OpenRouter's public price list, to see that secure connections work on this PC. It needs no key.
#[test]
#[ignore = "needs the internet"]
fn a_real_secure_connection_works() {
    let config = ProviderConfig { id: ProviderId::OpenRouter, model: "openai/gpt-4o-mini".into(), ..Default::default() };
    let price = Agents::new().price(&config);
    assert!(price.is_some_and(|p| p.input > 0.0 && p.output > p.input), "{price:?}");
}
