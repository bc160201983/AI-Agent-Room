//! Plays the part of an agent's command-line program: `script.json` beside it says what to write and when, and
//! `seen.json` tells the test what it was given. It never contacts anyone.

use serde_json::{Value, json};
use std::io::{BufRead, Read, Write};
use std::path::Path;
use std::process::Command;
use std::time::Duration;
use std::{env, fs, thread};

/// Talks like Claude Code 2.1.358, Codex 0.180 or Antigravity 1.6. Each keeps its conversations and goes on with the one
/// it is given, and reports what the whole conversation used. `runs.jsonl` has what they were told, and
/// `replies.json` what to answer: the first one whose `if` is in the words, or else "Done."
fn talk(program: &str, args: &[String], folder: &Path) {
    let after = |flag: &str| args.iter().position(|a| a == flag).and_then(|at| args.get(at + 1)).cloned();
    let say = |event: Value| {
        let mut out = std::io::stdout().lock();
        writeln!(out, "{event}").and_then(|_| out.flush()).unwrap();
    };
    let refuse = |why: &str| {
        eprintln!("{why}");
        std::process::exit(1);
    };
    // The app asks for the version too.
    if !args.iter().any(|a| a == "-p" || a == "exec") {
        println!("9.9.9");
        return;
    }
    let mut input = String::new();
    if program == "agy" {
        // A longer message would not arrive whole. The parts of one are confirmed until the last is there.
        for line in std::io::stdin().lock().lines() {
            let line: Value = serde_json::from_str(&line.unwrap()).unwrap();
            let part = line["message"]["content"].as_str().unwrap();
            assert!(part.len() < 160_000, "{}", part.len());
            input += part;
            if !part.contains("Reply only with OK until") {
                break;
            }
            say(json!({ "event": "result", "result": { "status": "SUCCESS", "response": "OK", "usage": { "input_tokens": 1, "cache_read_tokens": 0, "output_tokens": 1, "total_tokens": 2 } } }));
        }
    } else {
        std::io::stdin().lock().read_to_string(&mut input).unwrap();
    }
    if program == "claude" {
        let message: Value = serde_json::from_str(&input).unwrap();
        input = message["message"]["content"].as_array().unwrap().iter().map(|part| part["text"].as_str().unwrap()).collect::<Vec<_>>().join("\n\n");
    }
    let read = |name: &str| fs::read(folder.join(name)).ok().and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    let mut replies = read("replies.json").unwrap_or(json!([]));
    let fits = |reply: &Value| reply["if"].as_str().is_none_or(|part| input.contains(part));
    let reply = replies.as_array_mut().unwrap();
    let reply = reply.iter().position(fits).map(|at| reply.remove(at)).unwrap_or_default();
    fs::write(folder.join("replies.json"), replies.to_string()).unwrap();

    let again = after(match program { "claude" => "--resume", "codex" => "resume", _ => "--conversation" });
    let runs = fs::read_to_string(folder.join("runs.jsonl")).unwrap_or_default();
    let name = |id: &str| format!("talk-{id}.json");
    let mut talk = again.as_deref().and_then(|id| read(&name(id)));
    let id = match (&again, &talk) {
        (Some(id), Some(_)) => id.clone(),
        (Some(_), None) if program == "agy" => format!("agy-{}-new", runs.lines().count()),
        _ => after("--session-id").unwrap_or_else(|| format!("{program}-{}", runs.lines().count())),
    };
    let run = json!({ "args": args, "text": input, "id": id, "again": talk.is_some() });
    let note = || fs::write(folder.join("runs.jsonl"), format!("{runs}{run}\n")).unwrap();
    // A test stops a run that waits as soon as it is noted. By then the conversation has to have its name and its file.
    let early = reply["wait"].is_null() || again.is_some() && talk.is_none();
    if early {
        note();
    }
    let old = reply["old"] == true;
    match (program, &again, &talk) {
        ("claude", ..) if old && again.is_none() && after("--session-id").is_some() => refuse("error: unknown option '--session-id'"),
        ("claude", None, _) if read(&name(&id)).is_some() => refuse(&format!("Error: Session ID {id} is already in use.")),
        ("claude", Some(id), None) => {
            let why = format!("No conversation found with session ID: {id}");
            say(json!({ "type": "result", "subtype": "error_during_execution", "is_error": true, "errors": [why], "session_id": "other", "modelUsage": {}, "total_cost_usd": 0, "usage": { "input_tokens": 0, "output_tokens": 0 } }));
            refuse(&why);
        }
        ("codex", Some(id), None) => refuse(&format!("Error: thread/resume: thread/resume failed: no rollout found for thread id {id}")),
        _ => {}
    }
    match program {
        "claude" => say(json!({ "type": "system", "subtype": "init", "session_id": id, "apiKeySource": "none", "model": "claude-opus-5-6" })),
        "codex" => say(json!({ "type": "thread.started", "thread_id": id })),
        _ => say(json!({ "event": "init", "conversation_id": id, "init": { "model": "gemini" } })),
    }
    let before = talk.as_ref().map_or(0, |talk| talk["size"].as_u64().unwrap());
    let new = input.len() as u64 / 4 + if talk.is_none() { 3000 } else { 0 };
    if let Some(ms) = reply["wait"].as_u64() {
        // It writes down what it is told right away, also when it is stopped now.
        let mut used: Vec<u64> = (0..3).map(|at| talk.as_ref().map_or(0, |talk| talk["used"][at].as_u64().unwrap())).collect();
        if program == "agy" && reply["steps"] == true {
            let usage = json!({ "input_tokens": new, "cache_read_tokens": before, "output_tokens": 5, "total_tokens": new + 5 });
            say(json!({ "event": "step_update", "conversation_id": id, "step_update": { "step_index": 0, "state": "DONE", "step_type": "agent_response", "text_delta": "Looking.", "usage": usage } }));
            used = used.iter().zip([before, new, 5]).map(|(a, b)| a + b).collect();
        }
        fs::write(folder.join(name(&id)), json!({ "size": before + new, "used": used }).to_string()).unwrap();
        if !early {
            note();
        }
        thread::sleep(Duration::from_millis(ms));
    }
    if let Some(problem) = reply["fail"].as_str() {
        refuse(problem);
    }

    // What it used: everything from before out of the cache, and the rest anew, with 3000 of its own at the start.
    let words = reply["say"].as_str().unwrap_or("Done.");
    let used = [before, new, words.len() as u64 / 4 + 5];
    let earlier: Vec<u64> = (0..3).map(|at| talk.as_ref().filter(|_| !old).map_or(0, |talk| talk["used"][at].as_u64().unwrap())).collect();
    let all: Vec<u64> = earlier.iter().zip(used).map(|(a, b)| a + b).collect();
    let usd = |n: &[u64]| (n[0] as f64 * 0.2 + n[1] as f64 * 5.0 + n[2] as f64 * 20.0) / 1e6;
    talk = Some(json!({ "size": before + new + used[2], "used": all }));
    if reply["shortens"] == true {
        say(json!({ "type": "system", "subtype": "compact_boundary", "session_id": id, "compact_metadata": { "trigger": "auto", "pre_tokens": before } }));
    }
    match program {
        "claude" => {
            let usage = json!({ "input_tokens": 0, "cache_read_input_tokens": used[0], "cache_creation_input_tokens": used[1], "output_tokens": used[2] });
            say(json!({ "type": "assistant", "session_id": id, "message": { "id": format!("m{}", runs.lines().count()), "content": [{ "type": "text", "text": words }], "usage": usage } }));
            say(json!({ "type": "result", "subtype": "success", "result": words, "session_id": id, "num_turns": 1, "usage": usage, "total_cost_usd": usd(&all),
                "modelUsage": { "claude-opus-5-6": { "inputTokens": 0, "cacheReadInputTokens": all[0], "cacheCreationInputTokens": all[1], "outputTokens": all[2], "costUSD": usd(&all) } } }));
        }
        "codex" => {
            say(json!({ "type": "item.completed", "item": { "id": "item_0", "type": "agent_message", "text": words } }));
            say(json!({ "type": "turn.completed", "usage": { "input_tokens": all[0] + all[1], "cached_input_tokens": all[0], "output_tokens": all[2], "reasoning_output_tokens": 0 } }));
        }
        _ => {
            let usage = |n: &[u64]| json!({ "input_tokens": n[1], "cache_read_tokens": n[0], "output_tokens": n[2], "total_tokens": n[1] + n[2] });
            say(json!({ "event": "step_update", "conversation_id": id, "step_update": { "step_index": 1, "step_type": "agent_response", "text_delta": words, "usage": usage(&used) } }));
            say(json!({ "event": "result", "conversation_id": id, "result": { "status": "SUCCESS", "response": words, "usage": usage(&all) } }));
        }
    }
    if !args.iter().any(|a| a == "--no-session-persistence") {
        fs::write(folder.join(name(&id)), talk.unwrap().to_string()).unwrap();
    }
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if let [flag, ms] = &args[..]
        && flag == "--only-wait"
    {
        thread::sleep(Duration::from_millis(ms.parse().unwrap()));
        return;
    }
    let exe = env::current_exe().unwrap();
    let folder = exe.parent().unwrap();
    let script: Vec<Value> = serde_json::from_slice(&fs::read(folder.join("script.json")).unwrap()).unwrap();
    let mut input = String::new();
    let seen = |input: &str| {
        let seen = json!({ "args": args, "input": input, "cwd": env::current_dir().unwrap() });
        fs::write(folder.join("seen.json"), seen.to_string()).unwrap();
    };
    seen("");
    for step in &script {
        let (kind, value) = step.as_object().unwrap().iter().next().unwrap();
        let text = value.as_str().unwrap_or("");
        let wait = Duration::from_millis(value.as_u64().unwrap_or(0));
        match kind.as_str() {
            "line" => {
                std::io::stdin().lock().read_line(&mut input).unwrap();
                seen(&input);
            }
            "all" => {
                std::io::stdin().lock().read_to_string(&mut input).unwrap();
                seen(&input);
            }
            "out" => {
                let mut out = std::io::stdout().lock();
                out.write_all(text.as_bytes()).and_then(|_| out.flush()).unwrap();
            }
            "err" => std::io::stderr().write_all(text.as_bytes()).unwrap(),
            "wait" => thread::sleep(wait),
            // Something the agent starts, such as a server, that would outlive it. It holds on to the output too.
            "child" => {
                let child = Command::new(&exe).args(["--only-wait", &wait.as_millis().to_string()]).spawn().unwrap();
                fs::write(folder.join("child.pid"), child.id().to_string()).unwrap();
            }
            "talk" => talk(text, &args, folder),
            "exit" => std::process::exit(value.as_i64().unwrap() as i32),
            other => panic!("unknown step {other}"),
        }
    }
}
