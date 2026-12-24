//! Asks a stand-in for Codex about its account, over the connection the real one offers. No real account is used.

mod common;

use agent_room_agents::accounts::{Account, SignIn, account};
use agent_room_core::model::{ProviderConfig, ProviderId};
use common::Stage;
use serde_json::{Value, json};

fn ask(script: Value, with_usage: bool) -> (Account, Stage) {
    let stage = Stage::new("codex.exe", &script);
    let config = ProviderConfig { id: ProviderId::ChatGpt, cli_path: Some(stage.program.clone()), ..Default::default() };
    (account(&config, with_usage), stage)
}

fn says(message: Value) -> Value {
    json!({ "out": format!("{message}\n") })
}

/// What the program was sent, one message a line.
fn sent(stage: &Stage) -> Vec<Value> {
    stage.seen()["input"].as_str().unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect()
}

fn signed_in() -> Value {
    says(json!({ "id": 2, "result": { "account": { "type": "chatgpt", "email": "someone@example.test", "planType": "pro" }, "requiresOpenaiAuth": true } }))
}

#[test]
fn reads_the_account_and_its_limits() {
    let script = json!([
        { "line": 1 },
        // It can say things of its own at any time, also with a number that looks like an answer's.
        says(json!({ "method": "remoteControl/status/changed", "params": {} })),
        says(json!({ "id": 2, "method": "item/requestApproval", "params": {} })),
        { "out": "not a message\n{\"id\":1,\"resu" }, { "wait": 30 }, { "out": "lt\":{}}\n" },
        { "line": 1 }, { "line": 1 }, signed_in(),
        { "line": 1 },
        says(json!({ "id": 3, "result": { "rateLimits": { "primary": { "usedPercent": 23, "windowDurationMins": 300, "resetsAt": 1_798_000_000 }, "secondary": { "usedPercent": 61, "windowDurationMins": 10080 } } } })),
        { "all": 1 }
    ]);
    let (account, stage) = ask(script, true);
    assert_eq!((account.state, account.identity.as_deref(), account.method.as_deref()), (SignIn::In, Some("someone@example.test"), Some("ChatGPT account")));
    let limits = account.usage.unwrap().limits;
    assert_eq!(limits.iter().map(|limit| (limit.label.as_str(), limit.used)).collect::<Vec<_>>(), [("5-hour window", Some(23.0)), ("Weekly", Some(61.0))]);
    let sent = sent(&stage);
    assert_eq!(sent.iter().map(|message| message["method"].as_str().unwrap()).collect::<Vec<_>>(), ["initialize", "initialized", "account/read", "account/rateLimits/read"]);
    // It is never told to renew the sign-in.
    assert_eq!(sent[2]["params"], json!({ "refreshToken": false }));
    assert_eq!(stage.seen()["args"], json!(["app-server"]));
}

#[test]
fn says_why_there_are_no_limits() {
    let hello = [json!({ "line": 1 }), says(json!({ "id": 1, "result": {} })), json!({ "line": 1 }), json!({ "line": 1 })];
    let after = |rest: Vec<Value>| Value::Array(hello.iter().cloned().chain(rest).collect());
    let (refused, _) = ask(after(vec![signed_in(), json!({ "line": 1 }), says(json!({ "id": 3, "error": { "code": -1, "message": "Try again later" } })), json!({ "all": 1 })]), true);
    assert_eq!((refused.state, refused.usage_note.as_deref()), (SignIn::In, Some("Codex could not read its limits: Try again later")));
    let (out, _) = ask(after(vec![says(json!({ "id": 2, "result": { "account": null, "requiresOpenaiAuth": true } })), json!({ "line": 1 }), says(json!({ "id": 3, "result": {} })), json!({ "all": 1 })]), true);
    assert_eq!((out.state, out.sign_in, out.usage_note.as_deref()), (SignIn::Out, Some("codex login"), Some("Sign in to Codex to see its limits.")));
    let (only_account, stage) = ask(after(vec![signed_in(), json!({ "all": 1 })]), false);
    assert_eq!((only_account.state, only_account.usage, only_account.usage_note, sent(&stage).len()), (SignIn::In, None, None, 3));
}

#[test]
fn asks_an_older_codex_another_way() {
    let (account, stage) = ask(json!([{ "out": "Logged in using ChatGPT\n" }, { "exit": 0 }]), true);
    assert_eq!((account.state, account.method.as_deref()), (SignIn::In, Some("ChatGPT")));
    assert!(account.usage_note.unwrap().contains("could not report limits"));
    assert_eq!(stage.seen()["args"], json!(["login", "status"]));
    let (refused, _) = ask(json!([{ "line": 1 }, says(json!({ "id": 1, "error": { "message": "Unknown client" } })), { "exit": 1 }]), true);
    assert!(refused.usage_note.unwrap().contains("Unknown client"));
}
