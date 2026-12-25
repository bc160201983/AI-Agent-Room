//! What a request used, compared with what the providers reported themselves. `recorded.json` holds the numbers of two real
//! runs of Claude Code and Codex, recorded on 22 December 2026 with the owner's permission. Short runs of all three
//! programs followed on 25 December.

mod common;

use agent_room_agents::cli::{Times, build_parts};
use agent_room_agents::events::CliEvents;
use agent_room_agents::{AgentError, Agents, Image, Reply, Request, Role, Spent, Tool, ToolCall, Turn};
use agent_room_core::catalog::model_rate;
use agent_room_core::ledger::PlanWindow;
use agent_room_core::model::{ConnectionMode, ProviderId};
use agent_room_core::usage::{Check, Count, Usage};
use common::*;
use serde_json::{Value, json};
use std::thread;
use std::time::Duration;

fn recorded(name: &str) -> Vec<Value> {
    serde_json::from_str::<Value>(include_str!("recorded.json")).unwrap()[name].as_array().unwrap().clone()
}

fn heard(provider: ProviderId, events: &[Value]) -> Spent {
    let mut stream = CliEvents::new(&Request { provider, ..Default::default() }, false);
    for event in events {
        stream.write(format!("{event}\n").as_bytes());
    }
    stream.end().spent
}

fn sum(input: u64, cached: u64, output: u64, reasoning: u64) -> Usage {
    Usage { input: Count::Exact(input), cached: Count::Exact(cached), output: Count::Exact(output), reasoning: Count::Exact(reasoning), ..Default::default() }
}

#[test]
fn real_runs_are_counted_as_their_programs_counted_them() {
    let events = recorded("claude");
    let spent = heard(ProviderId::Claude, &events);
    let expected = Usage { written: Count::Exact(204_290), written_hour: Count::Exact(204_290), ..sum(1_093_461, 889_159, 960, 26) };
    assert_eq!(spent.usage, expected);
    let (rate, listed) = model_rate(&ProviderId::Claude, "claude-opus-5-6");
    let report = spent.report.unwrap();
    assert!(listed && report.check(&spent.usage, Some(&rate)) == Check::Matches);
    let windows = [("five_hour", 25, 1_800_000_000), ("seven_day", 50, 1_800_500_000)];
    assert_eq!(spent.plan, windows.map(|(name, percent, at)| PlanWindow { name: name.into(), percent, resets_at: Some(at) }));
    assert!(!spent.charged && spent.shortened.is_empty());

    // Stopped just before the end, the six requests on the way add up to the very same numbers.
    let stopped = heard(ProviderId::Claude, &events[..events.len() - 1]);
    assert_eq!((stopped.usage.input, stopped.usage.cached, stopped.usage.written, stopped.usage.output), (expected.input, expected.cached, expected.written, expected.output));
    assert_eq!(stopped.report, None);
    // Stopped in the middle of the second, its output isn't final yet.
    let second = events.iter().position(|e| e["event"]["message"]["id"] == "m2").unwrap();
    let early = heard(ProviderId::Claude, &events[..=second]);
    assert_eq!((early.usage.input, early.usage.output), (Count::Exact(2 + 2156 + 12_023 + 2 + 201_142 + 14_179), Count::About(254 + 24)));

    let codex = heard(ProviderId::ChatGpt, &recorded("codex"));
    assert_eq!(codex.usage, Usage { written: Count::Exact(0), ..sum(115_285, 100_601, 327, 0) });
}

#[test]
fn short_real_runs_of_all_three_are_counted_too() {
    // The second message of a room in each, word for word but for the ids.
    let claude = json!({ "type": "result", "subtype": "success", "is_error": false, "num_turns": 1, "result": "ready", "total_cost_usd": 0.0209848,
        "usage": { "input_tokens": 2, "cache_creation_input_tokens": 2272, "cache_read_input_tokens": 13604, "output_tokens": 4, "output_tokens_details": { "thinking_tokens": 0 }, "service_tier": "standard", "cache_creation": { "ephemeral_1h_input_tokens": 2272, "ephemeral_5m_input_tokens": 0 }, "iterations": [{ "input_tokens": 2, "output_tokens": 4, "cache_read_input_tokens": 13604, "cache_creation_input_tokens": 2272, "type": "message" }], "speed": "standard" },
        "modelUsage": { "claude-opus-5-6": { "inputTokens": 2, "outputTokens": 4, "cacheReadInputTokens": 13604, "cacheCreationInputTokens": 2272, "webSearchRequests": 0, "costUSD": 0.0209848, "contextWindow": 1_000_000, "maxOutputTokens": 128_000, "thinkingTokens": 0, "costBasis": "list" } } });
    let codex = json!({ "type": "turn.completed", "usage": { "input_tokens": 15061, "cached_input_tokens": 0, "cache_write_input_tokens": 0, "output_tokens": 5, "reasoning_output_tokens": 0 } });
    // Antigravity says the same twice, for its only step and for the whole.
    let used = json!({ "input_tokens": 14527, "output_tokens": 228, "thinking_tokens": 226, "cache_read_tokens": 0, "total_tokens": 14755 });
    let step = json!({ "event": "step_update", "step_update": { "step_index": 1, "state": "DONE", "step_type": "agent_response", "text_delta": "ready\n", "usage": used } });
    let gemini = json!({ "event": "result", "result": { "status": "SUCCESS", "response": "ready\n", "num_turns": 1, "usage": used } });
    // Codex gives no total to check the parts against.
    for (provider, model, events, usage, cost, check) in [
        (ProviderId::Claude, "claude-opus-5-6", vec![claude], Usage { written_hour: Count::Exact(2272), written: Count::Exact(2272), ..sum(15_878, 13_604, 4, 0) }, 0.020985, Check::Matches),
        (ProviderId::ChatGpt, "gpt-6.3-astra", vec![codex], Usage { written: Count::Exact(0), ..sum(15_061, 0, 5, 0) }, 0.120688, Check::NoTotal),
        (ProviderId::Gemini, "gemini-4-neon-high", vec![step, gemini], sum(14_527, 0, 228, 226), 0.047001, Check::Matches),
    ] {
        let spent = heard(provider.clone(), &events);
        let (rate, listed) = model_rate(&provider, model);
        assert_eq!((spent.usage, listed, spent.report.unwrap().check(&spent.usage, Some(&rate))), (usage, true, check), "{model}");
        assert!((usage.cost(&rate, false).unwrap() - cost).abs() < 1e-6, "{model}");
    }
}

#[test]
fn what_the_agents_programs_say_on_the_way() {
    let start = |id: &str, input: u64| json!({ "type": "stream_event", "event": { "type": "message_start", "message": { "id": id, "usage": { "input_tokens": input, "output_tokens": 1 } } } });
    let compacted = json!({ "type": "system", "subtype": "compact_boundary", "compact_metadata": { "trigger": "auto", "pre_tokens": 160_000 } });
    let limit = json!({ "type": "rate_limit_event", "rate_limit_info": { "isUsingOverage": true } });
    let spent = heard(ProviderId::Claude, &[start("a", 159_000), compacted, start("b", 21_000), limit]);
    let own = &spent.shortened[0];
    assert_eq!((own.automatic, own.before, own.after, spent.charged), (true, Count::Exact(160_000), Count::Exact(21_000), true));
    assert!(heard(ProviderId::Claude, &[json!({ "type": "system", "subtype": "init", "apiKeySource": "ANTHROPIC_API_KEY" })]).charged);

    // A helper of Claude Code counts too, though its words aren't part of the reply.
    let helper = json!({ "type": "assistant", "parent_tool_use_id": "t", "message": { "id": "h", "content": [], "usage": { "input_tokens": 500, "output_tokens": 5 } } });
    assert_eq!(heard(ProviderId::Claude, &[start("a", 100), helper]).usage.input, Count::Exact(600));

    // Antigravity counts its steps, and all of them in the end.
    let step = |index: u32, input: u32| json!({ "event": "step_update", "step_update": { "step_index": index, "step_type": "agent_response", "usage": { "input_tokens": input, "output_tokens": 10, "cache_read_tokens": 100, "thinking_tokens": 4, "total_tokens": input + 10 } } });
    let steps = [step(1, 50), step(2, 5), step(2, 7)];
    assert_eq!(heard(ProviderId::Gemini, &steps).usage, sum(257, 200, 20, 8));
    // Codex says nothing before the end, and nothing isn't zero.
    assert_eq!(heard(ProviderId::ChatGpt, &[json!({ "type": "turn.started" })]).usage, Usage::default());
}

#[test]
fn a_stopped_program_leaves_what_it_used() {
    let start = json!({ "type": "stream_event", "event": { "type": "message_start", "message": { "id": "a", "usage": { "input_tokens": 3, "cache_read_input_tokens": 900, "cache_creation_input_tokens": 97, "output_tokens": 1 } } } });
    let words = json!({ "type": "stream_event", "event": { "type": "content_block_delta", "delta": { "type": "text_delta", "text": "Forty letters are about ten of the tokens" } } });
    let stage = Stage::new(if cfg!(windows) { "claude.exe" } else { "claude" }, &json!([{ "all": 1 }, { "out": format!("{start}\n{words}\n") }, { "wait": 60_000 }]));
    // Also when nobody watches it work, as for a summary.
    let (watch, seen) = recorder(ProviderId::Claude, "progress");
    let request = Request { cli_path: Some(stage.program.clone()), mode: ConnectionMode::Cli, messages: vec![Turn::user("Hello")], watch, ..Default::default() };
    let error = thread::scope(|scope| {
        let run = scope.spawn(|| Agents::new().complete(&request));
        wait_for("its first words", || seen.lock().unwrap().iter().any(|e| e[0] == "progress").then_some(()));
        request.cancel.cancel();
        run.join().unwrap().unwrap_err()
    });
    let spent = error.spent.unwrap();
    assert_eq!((error.stopped, spent.usage.input, spent.usage.cached, spent.usage.output), (true, Count::Exact(1000), Count::Exact(900), Count::About(12)));
}

fn api(provider: ProviderId, model: &str) -> Request {
    let tool = Tool { name: "read_file".into(), description: "Reads".into(), parameters: json!({ "type": "object", "properties": {} }) };
    Request { provider, mode: "api".into(), model: model.into(), api_key: Some("test-key".into()), system_prompt: "Be brief.".into(), messages: vec![Turn::user("Hello")], tools: vec![tool], ..Default::default() }
}

fn ask(request: &Request, answer: Answer) -> (Result<Reply, AgentError>, Value) {
    let server = Server::start(vec![answer]);
    let reply = Agents::standing_in(Some(server.address.clone()), Times::default()).complete(request);
    (reply, serde_json::from_slice(&server.asked()[0].body).unwrap())
}

#[test]
fn every_api_is_counted_by_its_own_report() {
    let cases = [
        (api(ProviderId::Claude, "claude-opus-5-6"), json!({ "content": [{ "type": "text", "text": "Hi" }], "stop_reason": "end_turn",
            "usage": { "input_tokens": 5, "cache_read_input_tokens": 80, "cache_creation_input_tokens": 15, "output_tokens": 9, "output_tokens_details": { "thinking_tokens": 4 } } })),
        (api(ProviderId::ChatGpt, "gpt-6.3-astra"), json!({ "choices": [{ "message": { "content": "Hi" } }], "usage": { "prompt_tokens": 100, "completion_tokens": 9, "total_tokens": 109,
            "prompt_tokens_details": { "cached_tokens": 80, "cache_write_tokens": 15 }, "completion_tokens_details": { "reasoning_tokens": 4 } } })),
        (api(ProviderId::Gemini, "gemini-4-neon"), json!({ "candidates": [{ "content": { "parts": [{ "text": "Hi" }] }, "finishReason": "STOP" }],
            "usageMetadata": { "promptTokenCount": 100, "cachedContentTokenCount": 80, "candidatesTokenCount": 5, "thoughtsTokenCount": 4, "totalTokenCount": 109 } })),
    ];
    for (request, answer) in cases {
        let reply = ask(&request, Answer::new(200, "application/json", answer.to_string())).0.unwrap();
        let usage = Usage { written: Count::Missing, ..reply.spent.usage };
        assert_eq!((usage, reply.input_tokens, reply.output_tokens), (sum(100, 80, 9, 4), 100, 9), "{}", request.provider);
    }
    // Without a report the numbers are estimates, and it isn't known what came from a cache.
    let answer = json!({ "choices": [{ "message": { "content": "Hi" } }] });
    let usage = ask(&api(ProviderId::ChatGpt, "x"), Answer::new(200, "application/json", answer.to_string())).0.unwrap().spent.usage;
    assert!(matches!((usage.input, usage.output, usage.cached), (Count::About(_), Count::About(1), Count::Missing)));
}

#[test]
fn an_unfinished_request_still_counts() {
    let start = json!({ "type": "message_start", "message": { "usage": { "input_tokens": 5, "cache_read_input_tokens": 95, "output_tokens": 1 } } });
    let words = json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": "Forty letters are about ten of the tokens" } });
    let block = json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "text", "text": "" } });
    let body = format!("data: {start}\n\ndata: {block}\n\ndata: {words}\n\n");
    let mut request = api(ProviderId::Claude, "claude-opus-5-6");
    request.watch = recorder(ProviderId::Claude, "progress").0;
    let error = ask(&request, Answer::new(200, "text/event-stream", body.clone())).0.unwrap_err();
    let spent = error.spent.unwrap();
    assert_eq!((error.stopped, spent.usage.input, spent.usage.cached, spent.usage.output), (false, Count::Exact(100), Count::Exact(95), Count::About(11)));

    let (watch, seen) = recorder(ProviderId::Claude, "progress");
    request.watch = watch;
    let server = Server::start(vec![Answer { hang: Some(Duration::from_secs(3)), ..Answer::new(200, "text/event-stream", body) }]);
    let agents = Agents::standing_in(Some(server.address.clone()), Times::default());
    let error = thread::scope(|scope| {
        let run = scope.spawn(|| agents.complete(&request));
        wait_for("its first words", || seen.lock().unwrap().iter().any(|e| e[0] == "progress").then_some(()));
        request.cancel.cancel();
        run.join().unwrap().unwrap_err()
    });
    assert_eq!((error.stopped, error.spent.unwrap().usage.output), (true, Count::About(11)));

    // Claude declines, but reads first. A request that was turned away costs nothing and says nothing.
    request.watch = Default::default();
    request.cancel = Default::default();
    let refusal = json!({ "content": [], "stop_reason": "refusal", "usage": { "input_tokens": 7, "output_tokens": 0 } });
    assert_eq!(ask(&request, Answer::new(200, "application/json", refusal.to_string())).0.unwrap_err().spent.unwrap().usage.input, Count::Exact(7));
    for status in [400, 429, 529] {
        assert_eq!(ask(&request, Answer::new(status, "application/json", "{}")).0.unwrap_err().spent, None);
    }
}

fn step(messages: &mut Vec<Turn>, number: u32, results: u32) {
    let call = |n: u32| ToolCall { id: format!("c{number}-{n}"), name: "read_file".into(), ..Default::default() };
    messages.push(Turn { role: Role::Assistant, tool_calls: (0..results).map(call).collect(), ..Turn::user(format!("Step {number}")) });
    messages.extend((0..results).map(|n| Turn::result(&call(n), format!("Result {n} of step {number}"))));
}

/// Everything before a mark, or before the end, as a cache would see it.
fn without_marks(value: &Value) -> Value {
    match value {
        Value::Object(fields) => fields.iter().filter(|(name, _)| *name != "cache_control").map(|(name, value)| (name.clone(), without_marks(value))).collect(),
        Value::Array(items) => items.iter().map(without_marks).collect(),
        other => other.clone(),
    }
}

#[test]
fn claude_finds_the_step_before_in_its_cache() {
    let answer = || Answer::new(200, "application/json", json!({ "content": [{ "type": "text", "text": "Hi" }], "usage": {} }).to_string());
    let mut request = api(ProviderId::Claude, "claude-opus-5-6");
    let first = ask(&request, answer()).1;
    assert_eq!((&first["system"][0]["cache_control"]["type"], &first["cache_control"]["type"]), (&json!("ephemeral"), &json!("ephemeral")));
    // More results than the 20 blocks that Claude looks back.
    step(&mut request.messages, 1, 30);
    let second = ask(&request, answer()).1;
    step(&mut request.messages, 2, 1);
    let third = ask(&request, answer()).1;
    // The last step has no tools of its own, but still names them.
    request.closed_tools = std::mem::take(&mut request.tools);
    request.messages.push(Turn { note: true, ..Turn::user("Last step") });
    let last = ask(&request, answer()).1;
    assert_eq!((&last["tools"], &last["tool_choice"]["type"]), (&first["tools"], &json!("none")));

    let mut before = &first;
    for next in [&second, &third, &last] {
        let (old, new) = (before["messages"].as_array().unwrap(), next["messages"].as_array().unwrap());
        let blocks = |m: &Value| if m["content"].is_string() { vec![json!({ "type": "text", "text": m["content"] })] } else { without_marks(&m["content"]).as_array().unwrap().clone() };
        let old_end = old.len() - 1;
        assert!(old[..old_end].iter().zip(new).all(|(a, b)| blocks(a) == blocks(b)) && blocks(&new[old_end]).starts_with(&blocks(&old[old_end])));
        assert_eq!((&before["system"], &before["tools"]), (&next["system"], &next["tools"]));
        before = next;
    }
    // A mark stands where the request before ended.
    let marked = |body: &Value, at: usize| body["messages"][at]["content"].as_array().is_some_and(|c| c.last().unwrap()["cache_control"].is_object());
    assert!(marked(&second, 0) && marked(&third, 2) && !marked(&third, 0) && !marked(&third, 4));
    // One answer without tools is never read again, so nothing is kept.
    let single = Request { tools: vec![], ..api(ProviderId::Claude, "claude-opus-5-6") };
    let body = ask(&single, answer()).1;
    assert!(body["cache_control"].is_null() && body["system"] == "Be brief.");
}

#[test]
fn other_models_keep_their_tools_in_place_on_the_last_step() {
    for (provider, model) in [(ProviderId::ChatGpt, "gpt-6.3-astra"), (ProviderId::OpenRouter, "anthropic/claude-opus-5.6"), (ProviderId::Gemini, "gemini-4-neon")] {
        let mut request = api(provider.clone(), model);
        step(&mut request.messages, 1, 1);
        let answer = || Answer::new(200, "application/json", json!({ "choices": [{ "message": { "content": "Hi" } }], "candidates": [{ "content": { "parts": [{ "text": "Hi" }] } }] }).to_string());
        let open = ask(&request, answer()).1;
        request.closed_tools = std::mem::take(&mut request.tools);
        let closed = ask(&request, answer()).1;
        assert_eq!(open["tools"], closed["tools"]);
        assert!(open["tool_choice"].is_null() && open["toolConfig"].is_null());
        assert!(closed["tool_choice"] == "none" || closed["toolConfig"]["functionCallingConfig"]["mode"] == "NONE", "{closed}");
        assert_eq!(open["cache_control"].is_object(), provider == ProviderId::OpenRouter);
    }
}

#[test]
fn claude_code_gets_the_same_parts_again_and_one_more() {
    let picture = Image { path: "C:/pictures/a.png".into(), mime: "image/png".into() };
    let mut request = Request { mode: ConnectionMode::Cli, images: vec![picture], ..api(ProviderId::Claude, "") };
    let mut before = build_parts(&request);
    assert!(before.len() == 2 && before[0].contains("Be brief.") && before[0].contains("read_file") && before[0].contains("a.png") && before[1].starts_with("[USER]"));
    for number in 1..30 {
        step(&mut request.messages, number, 12);
        let parts = build_parts(&request);
        assert!(parts.starts_with(&before) && parts.len() == before.len() + 1);
        before = parts;
    }
    request.messages.push(Turn { note: true, ..Turn::user("Last step") });
    request.closed_tools = std::mem::take(&mut request.tools);
    let last = build_parts(&request);
    assert!(last.starts_with(&before) && last.len() == before.len() + 2 && last.last().unwrap().contains("no longer be used"));
}
