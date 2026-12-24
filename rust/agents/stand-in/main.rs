//! Plays the part of an agent's command-line program: `script.json` beside it says what to write and when, and
//! `seen.json` tells the test what it was given. It never contacts anyone.

use serde_json::{Value, json};
use std::io::{BufRead, Read, Write};
use std::process::Command;
use std::time::Duration;
use std::{env, fs, thread};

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
            "exit" => std::process::exit(value.as_i64().unwrap() as i32),
            other => panic!("unknown step {other}"),
        }
    }
}
