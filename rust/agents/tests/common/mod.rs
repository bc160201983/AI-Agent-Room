//! Stand-ins for the agents: a program and a server on this PC. No test here reaches a real one.
#![allow(dead_code, reason = "each test file uses its own part")]

use agent_room_agents::{AgentError, Event, Watch};
use agent_room_core::model::ProviderId;
use agent_room_core::work::make_plan;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{fs, thread};

/// A folder with a program that plays the script.
pub struct Stage {
    pub folder: tempfile::TempDir,
    pub program: String,
}

impl Stage {
    /// `name` decides how the program is started: `claude.exe`, or `claude.cmd` as npm installs it.
    pub fn new(name: &str, script: &Value) -> Self {
        let folder = tempfile::Builder::new().prefix("agent é ").tempdir().unwrap();
        let program = folder.path().join(name);
        let exe = if name.ends_with(".cmd") { folder.path().join("the agent.exe") } else { program.clone() };
        if fs::hard_link(env!("CARGO_BIN_EXE_stand-in-agent"), &exe).is_err() {
            fs::copy(env!("CARGO_BIN_EXE_stand-in-agent"), &exe).unwrap();
        }
        if exe != program {
            fs::write(&program, "@\"%~dp0the agent.exe\" %*\r\n").unwrap();
        }
        fs::write(folder.path().join("script.json"), script.to_string()).unwrap();
        Stage { program: program.display().to_string(), folder }
    }

    pub fn path(&self) -> String {
        self.folder.path().display().to_string()
    }

    /// What the program was given.
    pub fn seen(&self) -> Value {
        serde_json::from_slice(&fs::read(self.folder.path().join("seen.json")).unwrap()).unwrap()
    }

    pub fn child(&self) -> Option<u32> {
        fs::read_to_string(self.folder.path().join("child.pid")).ok()?.parse().ok()
    }
}

/// Collects events in the form of the recorded ones.
pub fn recorder(provider: ProviderId, watch: &str) -> (Watch, Arc<Mutex<Vec<Value>>>) {
    let events = Arc::new(Mutex::new(Vec::new()));
    let seen = events.clone();
    let writing = watch.contains("progress");
    let mut watching = Watch::all(move |event| {
        let event = match event {
            Event::Progress(text) => json!(["progress", text]),
            Event::Writing if writing => json!(["writing"]),
            Event::Writing => return,
            Event::Step { id, kind, target } => json!(["step", id, kind, target]),
            Event::StepDone { id, detail, state } => json!(["done", id, detail, state]),
            Event::Plan(plan) => json!(["plan", make_plan(provider.clone(), plan.source, plan.steps, plan.done_only, 1.0.into())]),
        };
        seen.lock().unwrap().push(event);
    });
    (watching.progress, watching.work, watching.plan) = (writing, watch.contains("work"), watch.contains("plan"));
    (watching, events)
}

pub fn error_json(error: &AgentError) -> Value {
    json!({ "message": error.message, "retryable": error.retryable, "status": error.status, "rateLimit": error.rate_limit, "outage": error.outage })
}

#[derive(Clone, Debug)]
pub struct Answer {
    pub status: u16,
    pub kind: String,
    pub body: String,
    /// More headers, such as `location: /x`.
    pub headers: Vec<String>,
    /// Says that more is coming, then waits this long before closing.
    pub hang: Option<Duration>,
}

impl Answer {
    pub fn new(status: u16, kind: &str, body: impl Into<String>) -> Self {
        Answer { status, kind: kind.into(), body: body.into(), headers: vec![], hang: None }
    }
}

#[derive(Debug)]
pub struct Asked {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Asked {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// Gives the answers in turn, then refuses.
pub struct Server {
    pub address: String,
    asked: Arc<Mutex<Vec<Asked>>>,
}

impl Server {
    pub fn start(answers: Vec<Answer>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let seen = asked.clone();
        thread::spawn(move || {
            for (answer, stream) in answers.into_iter().zip(listener.incoming()) {
                let mut stream = stream.unwrap();
                let request = read_request(&stream);
                seen.lock().unwrap().push(request);
                let length = if answer.hang.is_some() { answer.body.len() + 10 } else { answer.body.len() };
                let more: String = answer.headers.iter().map(|h| format!("{h}\r\n")).collect();
                let head = format!("HTTP/1.1 {} X\r\ncontent-type: {}\r\ncontent-length: {length}\r\nconnection: close\r\n{more}\r\n", answer.status, answer.kind);
                let _ = stream.write_all(head.as_bytes());
                // In small pieces, so that characters and lines are cut anywhere.
                for piece in answer.body.as_bytes().chunks(23.max(answer.body.len() / 40)) {
                    let _ = stream.write_all(piece).and_then(|_| stream.flush());
                }
                if let Some(time) = answer.hang {
                    thread::sleep(time);
                }
            }
        });
        Server { address, asked }
    }

    pub fn asked(&self) -> Vec<Asked> {
        std::mem::take(&mut self.asked.lock().unwrap())
    }
}

fn read_request(stream: &TcpStream) -> Asked {
    let mut reader = BufReader::new(stream);
    let mut line = || {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        line.trim_end().to_owned()
    };
    let first = line();
    let mut words = first.split(' ').map(str::to_owned);
    let (method, path) = (words.next().unwrap(), words.next().unwrap());
    let headers: Vec<(String, String)> = std::iter::from_fn(|| line().split_once(": ").map(|(n, v)| (n.to_owned(), v.to_owned()))).collect();
    let length = headers.iter().find(|(n, _)| n.eq_ignore_ascii_case("content-length")).map_or(0, |(_, v)| v.parse().unwrap());
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    Asked { method, path, headers, body }
}

pub fn wait_for<T>(what: &str, mut ready: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(value) = ready() {
            return value;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "waited too long for {what}");
        thread::sleep(Duration::from_millis(20));
    }
}

/// Whether a program with this number still runs.
pub fn runs(pid: u32) -> bool {
    let list = std::process::Command::new(if cfg!(windows) { "tasklist" } else { "ps" })
        .args(if cfg!(windows) { vec!["/NH".into(), "/FI".into(), format!("PID eq {pid}")] } else { vec!["-p".into(), pid.to_string()] })
        .output()
        .unwrap();
    String::from_utf8_lossy(&list.stdout).split_whitespace().any(|word| word == pid.to_string())
}
