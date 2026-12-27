use super::*;
use crate::phones::tests::{room, stream};
use agent_room_core::catalog::default_settings;
use agent_room_core::ledger::Money;
use agent_room_core::usage::{Count, Usage};

fn entry(agent: ProviderId, task: Option<&str>, input: u64, cached: u64, output: u64, money: Money, usd: f64) -> Arc<Entry> {
    let usage = Usage { input: Count::Exact(input), cached: Count::Exact(cached), output: Count::Exact(output), ..Default::default() };
    Arc::new(Entry { room: "w".into(), agent, task: task.map(str::to_owned), usage, money, usd: Some(usd), ..Default::default() })
}

fn proposal(id: &str, path: &str, status: &str) -> Value {
    json!({ "id": id, "roomId": "w", "filePath": path, "proposedBy": "chatgpt", "explanation": "Adds up the prices.", "originalContent": "a\n", "newContent": "b\nc\n",
        "unifiedDiff": format!("Index: {path}\n===================================================================\n--- {path}\n+++ {path}\n@@ -1,1 +1,2 @@\n-a\n+b\n+c\n"), "status": status, "createdAt": 1 })
}

fn full_room() -> Room {
    let review = |verdict: &str| json!({ "reviewerProvider": "chatgpt", "reviewerModel": "m", "verdict": verdict, "comments": "Round only once.", "timestamp": 1 });
    let mut work = stream(json!([
        { "id": "t1", "number": 1, "title": "Add up prices", "details": "Find out why.", "status": "done", "agent": "claude", "result": "The total is right.", "costUsd": 2, "createdAt": 1, "startedAt": 1000, "finishedAt": 61_000,
            "gate": { "check": "none", "outcome": "in", "review": review("approved"), "detail": "", "at": 1 }, "proof": [{ "kind": "command", "text": "npm test passed", "at": 1 }] },
        { "id": "t2", "number": 2, "title": "Show currencies", "details": "", "status": "doing", "agent": "chatgpt", "after": [1], "tries": 2, "costUsd": 0, "createdAt": 1, "startedAt": 5,
            "gate": { "check": "none", "outcome": "out", "review": review("changes_requested"), "detail": "", "at": 1 } },
        { "id": "t3", "number": 3, "title": "Check it", "details": "", "status": "todo", "after": [], "tries": 0, "costUsd": 0, "createdAt": 1 }
    ]));
    let more = json!({
        "agent": { "providerId": "chatgpt", "mode": "cli", "model": "gpt-5.7", "reasoningEffort": "high" }, "parallel": 3, "check": "npm test", "branch": { "mode": "local", "name": "cart" }, "autonomy": "medium",
        "agents": [{ "providerId": "claude", "model": "claude-sonnet-5-6" }, { "providerId": "chatgpt", "model": "gpt-5.7", "reasoningEffort": "high" }],
        "side": [{ "id": "s1", "role": "user", "content": "Skip task 3", "timestamp": 1, "passed": "read" }, { "id": "s2", "role": "assistant", "content": "Passed on.", "timestamp": 2 }]
    });
    work.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    room("w", json!({
        "workstream": work, "workspacePath": "C:\\Projects\\shop",
        "messages": [
            { "id": "m1", "role": "assistant", "providerId": "claude", "content": "Done", "timestamp": 1, "durationMs": 60_000 },
            { "id": "m2", "role": "assistant", "providerId": "gemini", "content": "Helped", "timestamp": 2, "durationMs": 5000 },
            { "id": "m3", "role": "assistant", "content": "", "timestamp": 3, "durationMs": 9000, "council": { "status": "done", "entries": [
                { "providerId": "claude", "model": "", "mode": "cli", "content": "Yes", "status": "done", "costUsd": 0, "tokens": { "input": 0, "output": 0 }, "durationMs": 1000 }] } }
        ],
        "memory": { "goal": "", "invariants": [], "decisions": ["Round once"], "deadEnds": [], "filesChanged": [], "blockers": ["No key"], "rollingBrief": " ", "notes": "", "updatedAt": 0 },
        "diffProposals": [proposal("d1", "src/a.ts", "applied"), proposal("d2", "src/a.ts", "applied"), proposal("d3", "src/b.ts", "withdrawn"), proposal("d4", "src/c.ts", "pending"), proposal("d5", "src/d.ts", "rejected")]
    }))
}

#[test]
fn sends_everything_about_a_task() {
    let room = full_room();
    let used = [entry(ProviderId::Claude, Some("t1"), 1000, 400, 50, Money::Worth, 1.5), entry(ProviderId::ChatGpt, Some("t2"), 10, 0, 1, Money::Billed, 0.25), entry(ProviderId::ChatGpt, None, 7, 0, 7, Money::Billed, 9.0)];
    let tasks: Vec<Value> = room.tasks().iter().map(|t| task(t, true, &used)).collect();
    assert_eq!(tasks[0], json!({
        "number": 1, "title": "Add up prices", "status": "done", "agent": "claude", "result": "The total is right.", "stoppedPartway": false, "details": "Find out why.",
        "gate": "Approved by ChatGPT", "proof": [{ "kind": "command", "text": "npm test passed" }], "tookMs": 60_000, "tokens": 1050
    }));
    assert_eq!(tasks[1], json!({
        "number": 2, "title": "Show currencies", "status": "doing", "agent": "chatgpt", "stoppedPartway": false, "after": [1], "tries": 2,
        "gate": "ChatGPT asked for changes", "gateFailed": true, "review": "Round only once.", "tokens": 11, "usd": 0.25
    }));
    // What isn't there is left out, and nobody works on a task while nothing runs.
    assert_eq!(tasks[2], json!({ "number": 3, "title": "Check it", "status": "todo", "stoppedPartway": false }));
    assert_eq!(task(&room.tasks()[1], false, &used)["status"], "todo");

    let words = |outcome, check| gate_words(&TaskGate { outcome, check, ..Default::default() });
    assert_eq!(words(GateOutcome::In, GateCheck::Passed), ("Check passed".into(), false));
    assert_eq!(words(GateOutcome::In, GateCheck::None), ("Merged".into(), false));
    assert_eq!(words(GateOutcome::Out, GateCheck::Failed), ("Check failed, not merged".into(), true));
    assert_eq!(words(GateOutcome::Empty, GateCheck::None), ("No files changed".into(), false));

    let mut long = room.tasks()[0].clone();
    long.result = Some("é".repeat(LONG + 5));
    let result = task(&long, true, &[])["result"].as_str().unwrap().to_owned();
    assert!(result.chars().count() == LONG + 1 && result.ends_with('…'));
}

#[test]
fn tells_who_did_what_and_with_which_model() {
    let settings = default_settings();
    let used = [entry(ProviderId::Claude, None, 1000, 400, 50, Money::Worth, 1.5), entry(ProviderId::ChatGpt, Some("t2"), 10, 0, 1, Money::Billed, 0.25)];
    let about = overview(&full_room(), &["Uses npm".to_owned()], &used, &settings);
    let row = |at: usize| (about["members"][at]["agent"].as_str().unwrap().to_owned(), about["members"][at]["role"].clone(), about["members"][at]["tasks"].clone(), about["members"][at]["workedMs"].clone(), about["members"][at]["tokens"].clone());
    assert_eq!(row(0), ("claude".into(), json!("Orchestrator"), json!(1), json!(61_000), json!(1050)));
    assert_eq!(row(1), ("chatgpt".into(), json!(""), json!(0), json!(0), json!(11)));
    // Nobody gave this one a part, but it helped.
    assert_eq!(row(2), ("gemini".into(), json!(""), json!(0), json!(5000), json!(0)));
    assert_eq!(about["members"].as_array().unwrap().len(), 3);
    assert_eq!(about["members"][0]["model"], "Default model\nTasks with claude-sonnet-5-6");
    assert_eq!(about["members"][1]["model"], "gpt-5.7, high effort");

    assert_eq!((&about["workedMs"], &about["files"]), (&json!(66_000), &json!(1)));
    assert_eq!(about["usage"], json!({ "fresh": 610, "cached": 400, "output": 51, "usd": 0.25, "worth": 1.5 }));
    assert_eq!(about["memory"], json!([{ "title": "Key decisions", "items": ["Round once"] }, { "title": "Blockers", "items": ["No key"] }, { "title": "Project memory", "items": ["Uses npm"] }]));
    assert_eq!(about["setup"], json!([
        { "name": "Folder", "value": "C:\\Projects\\shop" }, { "name": "Branch", "value": "cart" }, { "name": "At the same time", "value": "3 agents" },
        { "name": "Check for each task", "value": "npm test" }, { "name": "Commands", "value": "Medium autonomy" }
    ]));

    // The level that is really used, also for somebody from outside the team.
    let mut hard = settings.clone();
    hard.providers.values_mut().for_each(|cfg| cfg.reasoning_effort = ReasoningEffort::XHigh);
    let mut paced = full_room();
    let stream = paced.workstream.as_mut().unwrap();
    stream.orchestrator.reasoning_effort = ReasoningEffort::Max;
    for (full, words) in [(None, "high effort"), (Some(true), "max effort")] {
        paced.workstream.as_mut().unwrap().rules = Some(StreamRules { full_effort: full, ..Default::default() });
        let model = overview(&paced, &[], &[], &hard)["members"][0]["model"].as_str().unwrap().to_owned();
        assert!(model.starts_with(&format!("Default model, {words}")), "{model}");
    }

    let plain = room("a", json!({ "readOnlyWorkspace": true, "mode": "council", "judgeProvider": "gemini", "autoCommands": true }));
    let about = overview(&plain, &[], &[], &settings);
    assert_eq!((&about["members"][0]["agent"], &about["members"][0]["role"], about["changes"].as_array().unwrap().len()), (&json!("gemini"), &json!("Judge"), 0));
    assert_eq!(about["setup"], json!([{ "name": "Folder", "value": "None" }, { "name": "Files", "value": "Read only" }, { "name": "Mode", "value": "Council" }, { "name": "Commands", "value": "Run without asking" }]));
}

#[test]
fn lists_changes_and_sends_their_lines_only_when_asked() {
    let room = full_room();
    let about = overview(&room, &[], &[], &default_settings());
    let ids: Vec<_> = about["changes"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["d4", "d1", "d2", "d5"]);
    assert_eq!(about["changes"][0], json!({ "id": "d4", "path": "src/c.ts", "state": "pending", "agent": "chatgpt", "about": "Adds up the prices.", "added": 2, "removed": 1 }));
    let whole = change(&room.diff_proposals[0], true);
    assert_eq!((whole["diff"].as_str().unwrap(), &whole["more"]), ("--- src/a.ts\n+++ src/a.ts\n@@ -1,1 +1,2 @@\n-a\n+b\n+c\n", &Value::Null));

    let mut long = room.diff_proposals[0].clone();
    long.unified_diff = format!("@@ -1,0 +1,9000 @@\n{}", "+line\n".repeat(9000));
    let cut = change(&long, true);
    assert_eq!((cut["diff"].as_str().unwrap().lines().count(), &cut["more"], &cut["added"]), (LINES, &json!(true), &json!(9000)));
    long.unified_diff = format!("@@ -1,0 +1,2 @@\n+short\n+{}", "x".repeat(LETTERS));
    assert_eq!((change(&long, true)["diff"].as_str().unwrap(), &change(&long, true)["more"]), ("@@ -1,0 +1,2 @@\n+short", &json!(true)));
}

#[test]
fn shows_the_side_chat_with_who_answers() {
    let mut settings = default_settings();
    settings.providers.values_mut().for_each(|cfg| cfg.enabled = false);
    let shown = side(&full_room(), true, &settings);
    assert_eq!(shown, json!({ "agent": "claude", "answering": true, "messages": [
        { "id": "s1", "role": "user", "content": "Skip task 3", "timestamp": 1, "passed": "read" }, { "id": "s2", "role": "assistant", "content": "Passed on.", "timestamp": 2 }] }));
    // In an ordinary room the lead answers, or else the first agent that is connected.
    let plain = room("a", json!({}));
    assert_eq!(side(&plain, false, &settings), json!({ "answering": false, "messages": [] }));
    settings.providers.get_mut(&ProviderId::Gemini).unwrap().enabled = true;
    assert_eq!(side(&plain, false, &settings)["agent"], "gemini");
    settings.providers.get_mut(&ProviderId::Claude).unwrap().enabled = true;
    assert_eq!(side(&plain, false, &settings)["agent"], "claude");
}

#[test]
fn says_an_effort_once() {
    let mut settings = agent_room_core::catalog::default_settings();
    settings.providers.get_mut(&ProviderId::Gemini).unwrap().mode = ConnectionMode::Cli;
    let gemini = |model: &str, reasoning_effort| model_words(&AgentChoice { provider_id: ProviderId::Gemini, model: model.into(), reasoning_effort, ..Default::default() }, &settings);
    assert_eq!(gemini("gemini-4-neon-high", ReasoningEffort::High), "gemini-4-neon, high effort");
    assert_eq!(gemini("gemini-4-neon-high", ReasoningEffort::Default), "gemini-4-neon-high");
    assert_eq!(gemini("", ReasoningEffort::Default), "Default model");
}

#[test]
fn tells_how_much_of_a_plan_is_used() {
    let now = 1_000_000.0;
    let window = |name: &str, percent, resets_at| PlanWindow { name: name.into(), percent, resets_at };
    let recorded = [window("five_hour", 40, Some(2000)), window("seven_day", 12, Some(900)), window("seven_day_opus", 3, None)];
    let limit = |label: &str, scope: Option<&str>, used: f64| Limit { label: label.into(), scope: scope.map(str::to_owned), used: Some(used), reset_text: Some("Dec 26, 3pm".into()), ..Default::default() };
    let said = [limit("Current session (5 hours)", None, 61.6), limit("Weekly", Some("all models"), 20.0), limit("Weekly", Some("Opus"), 5.0), Limit { label: "Weekly".into(), ..Default::default() }];
    let one = |name: &str, percent, resets: Option<f64>, text: Option<&str>| PlanLimit { agent: ProviderId::Claude, name: name.into(), percent, resets: resets.map(Num), reset_text: text.map(str::to_owned) };
    // The record knows when the session starts again. The week in it is over, so it says nothing about this one.
    assert_eq!(plan_limits(&ProviderId::Claude, &said, &recorded, now), [one("5 hours", 62, Some(2_000_000.0), None), one("Week", 20, None, Some("Dec 26, 3pm")), one("Week, Opus", 5, None, Some("Dec 26, 3pm"))]);
    // Without an answer from the program, the record is all there is.
    assert_eq!(plan_limits(&ProviderId::Claude, &[], &recorded, now), [one("5 hours", 40, Some(2_000_000.0), None)]);
    let left = Limit { label: "5-hour window".into(), left: Some(83.0), resets_at: Some(5.0), ..Default::default() };
    assert_eq!(plan_limits(&ProviderId::Claude, &[left], &[], now), [one("5 hours", 17, Some(5.0), None)]);
    assert_eq!((limit_name("5-hour", Some("Gemini Models")), limit_name("gemini-4-carbon", None)), ("5 hours, Gemini Models".into(), "gemini-4-carbon".into()));
    assert_eq!((limit_name("1-day window", Some("Spark")), limit_name("Limit", None), window_name("seven_day_opus"), window_name("one_month")), ("1 day, Spark".into(), "Limit".into(), "Week, opus".into(), "one month".into()));
}
