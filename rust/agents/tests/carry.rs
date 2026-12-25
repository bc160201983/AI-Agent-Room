//! Agents go on in the conversations that their own programs keep. Those are played by a stand-in here, which counts what
//! it is told the way each of the real ones does.

mod common;

use agent_room_agents::cli::Times;
use agent_room_agents::{AgentError, Agents, Carry, Conversations, Image, Reply, Request, ToolCall, Turn};
use agent_room_core::ledger::{Ended, Entry};
use agent_room_core::make::WorkstreamSetup;
use agent_room_core::model::*;
use agent_room_core::rooms::Access;
use agent_room_core::store::Store;
use agent_room_core::usage::Count;
use agent_room_engine::{Connected, Engine, SendOptions, Timing, Waits};
use common::*;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use std::{fs, thread};

const MS: fn(u64) -> Duration = Duration::from_millis;
const EXE: &str = if cfg!(windows) { ".exe" } else { "" };
const ALL: [(ProviderId, &str); 3] = [(ProviderId::Claude, "claude"), (ProviderId::ChatGpt, "codex"), (ProviderId::Gemini, "agy")];

#[derive(Debug)]
struct Told {
    args: Vec<String>,
    text: String,
    id: String,
    again: bool,
}

/// An agent's program that keeps conversations.
struct Program(Stage);

impl Program {
    fn new(name: &str) -> Self {
        Program(Stage::new(&format!("{name}{EXE}"), &json!([{ "talk": name }])))
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.folder.path().join(name)
    }

    fn answers(&self, replies: Value) {
        fs::write(self.file("replies.json"), replies.to_string()).unwrap();
    }

    fn runs(&self) -> Vec<Told> {
        fs::read_to_string(self.file("runs.jsonl")).unwrap_or_default().lines().map(|line| {
            let run: Value = serde_json::from_str(line).unwrap();
            Told { args: serde_json::from_value(run["args"].clone()).unwrap(), text: run["text"].as_str().unwrap().into(), id: run["id"].as_str().unwrap().into(), again: run["again"] == true }
        }).collect()
    }

    fn last(&self) -> Told {
        self.runs().pop().unwrap()
    }
}

/// One agent and one piece of work that grows.
struct Work {
    program: Program,
    request: Request,
}

impl Work {
    fn new(provider: ProviderId, name: &str) -> Self {
        let program = Program::new(name);
        let carry = Carry { all: Arc::new(Conversations::default()), name: "room/a".into(), run: "1".into(), seen: vec![], instead: None, head: 1, head_size: 10, most: 100_000 };
        let request = Request { cli_path: Some(program.0.program.clone()), cwd: Some(program.0.path()), watch: recorder(provider.clone(), "progress work plan").0, provider, mode: ConnectionMode::Cli,
            system_prompt: "The rules. ".repeat(40), messages: vec![Turn::user("First word")], carry: Some(carry), ..Default::default() };
        Work { program, request }
    }

    fn carry(&mut self) -> &mut Carry {
        self.request.carry.as_mut().unwrap()
    }

    fn ask(&self) -> Result<Reply, AgentError> {
        Agents::new().complete(&self.request)
    }

    /// Asks, and goes on with these words.
    fn step(&mut self, next: &str) -> Reply {
        let reply = self.ask().unwrap();
        self.request.messages.extend([Turn::reply(&reply), Turn::user(next)]);
        reply
    }
}

fn counts(reply: &Reply) -> [u64; 3] {
    let usage = reply.spent.usage;
    [usage.input, usage.cached, usage.output].map(|count| match count {
        Count::Exact(n) => n,
        other => panic!("{other:?}"),
    })
}

#[test]
fn each_step_tells_only_what_is_new() {
    for (provider, name) in ALL {
        let mut work = Work::new(provider.clone(), name);
        let replies: Vec<Reply> = ["Second word", "Third word", ""].into_iter().map(|next| work.step(next)).collect();
        let runs = work.program.runs();
        assert_eq!(runs.iter().map(|r| r.again).collect::<Vec<_>>(), [false, true, true], "{name}");
        assert!(runs.iter().all(|r| r.id == runs[0].id));
        assert!(runs[0].text.contains("The rules.") && runs[0].text.contains("First word"));
        for (run, word) in [(&runs[1], "Second word"), (&runs[2], "Third word")] {
            assert!(run.text.contains(word) && !run.text.contains("The rules.") && !run.text.contains("First word"), "{name}: {}", run.text);
        }
        // Every run counts for itself, although the programs report the whole conversation.
        let new = |at: usize| runs[at].text.len() as u64 / 4;
        let mut before = 0;
        for (at, reply) in replies.iter().enumerate() {
            let fresh = new(at) + if at == 0 { 3000 } else { 0 };
            assert_eq!(counts(reply), [before + fresh, before, 6], "{name} {at}");
            before += fresh + 6;
        }
        if provider == ProviderId::Claude {
            let paid: f64 = replies.iter().map(|r| r.spent.report.as_ref().unwrap().stated_usd().unwrap()).sum();
            let all = replies[2].spent.report.as_ref().unwrap().raw["total_cost_usd"].as_f64().unwrap();
            assert!((paid - all).abs() < 1e-9, "{paid} {all}");
        }
    }
}

#[test]
fn a_program_that_forgot_it_gets_everything_again() {
    for (provider, name) in ALL {
        let mut work = Work::new(provider.clone(), name);
        work.step("Second word");
        let first = work.program.last().id;
        fs::remove_file(work.program.file(&format!("talk-{first}.json"))).unwrap();
        let reply = work.step("Third word");
        let runs = work.program.runs();
        assert_eq!((reply.text.as_str(), runs.len()), ("Done.", 3), "{name}");
        assert!(runs[2].text.contains("The rules.") && runs[2].text.contains("First word") && runs[2].text.contains("Second word"));
        // Antigravity began a new one by itself, and that was used too.
        let own = 3000 + runs[2].text.len() as u64 / 4;
        assert_eq!(reply.spent.usage.input, Count::Exact(own + if provider == ProviderId::Gemini { 3000 + runs[1].text.len() as u64 / 4 } else { 0 }), "{name}");
        work.step("");
        assert!(work.program.last().again && work.program.last().id == runs[2].id, "{name}");
    }
}

#[test]
fn a_limit_or_a_stop_leaves_the_conversation_as_it_was() {
    for (provider, name) in ALL {
        let mut work = Work::new(provider, name);
        work.step("Second word");
        work.program.answers(json!([{ "fail": "You've hit your usage limit" }, { "wait": 60_000 }]));
        assert!(work.ask().unwrap_err().rate_limit, "{name}");
        let cancel = work.request.cancel.clone();
        thread::scope(|scope| {
            let run = scope.spawn(|| work.ask());
            wait_for("the program", || (work.program.runs().len() == 3).then_some(()));
            cancel.cancel();
            assert!(run.join().unwrap().unwrap_err().stopped);
        });
        work.request.cancel = Default::default();
        let reply = work.step("");
        let runs = work.program.runs();
        assert_eq!((runs.len(), runs[3].again, runs[3].id == runs[0].id, runs[3].text == runs[1].text), (4, true, true, true), "{name}");
        assert_eq!(counts(&reply)[1], 3000 + (runs[0].text.len() as u64 / 4) + 6 + (runs[2].text.len() as u64 / 4), "{name}");
        // Any other problem ends it, because it may be the conversation's own.
        work.request.messages.push(Turn::user("Third word"));
        work.program.answers(json!([{ "fail": "Something in this conversation is broken" }]));
        assert_eq!(work.ask().unwrap().text, "Done.");
        assert!(!work.program.last().again && work.program.last().text.contains("First word"), "{name}");
    }
}

#[test]
fn agy_goes_on_after_a_message_in_parts() {
    let mut work = Work::new(ProviderId::Gemini, "agy");
    work.carry().most = 1_000_000;
    work.request.messages = vec![Turn::user(format!("First word\n{}", "What a file says.\n".repeat(20_000)))];
    work.step("Second word");
    let first = work.program.last();
    assert!(first.text.contains("This is part 2.") && first.text.contains("This is part 3 of 3"), "{}", first.text.len());
    assert_eq!(first.text.matches("What a file says.").count(), 20_000);
    let size = 3000 + first.text.len() as u64 / 4 + 6;
    let reply = work.step("");
    let second = work.program.last();
    assert!(second.again && second.id == first.id && !second.text.contains("What a file says.") && !second.text.contains("part 1"));
    assert_eq!(counts(&reply), [size + second.text.len() as u64 / 4, size, 6]);
}

#[test]
fn steps_before_a_stop_are_counted_once() {
    // Once in a new conversation, and once in one that went on.
    for earlier in [0, 1] {
        let mut work = Work::new(ProviderId::Gemini, "agy");
        for _ in 0..earlier {
            work.step("Second word");
        }
        work.program.answers(json!([{ "wait": 60_000, "steps": true }]));
        let (watch, seen) = recorder(ProviderId::Gemini, "progress");
        work.request.watch = watch;
        let cancel = work.request.cancel.clone();
        let stopped = thread::scope(|scope| {
            let run = scope.spawn(|| work.ask());
            wait_for("its first step", || (!seen.lock().unwrap().is_empty()).then_some(()));
            cancel.cancel();
            run.join().unwrap().unwrap_err()
        });
        let run = work.program.last();
        let new = |text: &str| text.len() as u64 / 4;
        let before = if earlier == 0 { 0 } else { 3000 + new(&work.program.runs()[0].text) + 6 };
        let first = before + new(&run.text) + if earlier == 0 { 3000 } else { 0 };
        assert_eq!(stopped.spent.as_ref().unwrap().usage.input, Count::Exact(first));

        work.request.cancel = Default::default();
        work.carry().run = "2".into();
        work.carry().instead = Some(vec![Turn::user("Go on")]);
        for _ in 0..2 {
            let size: u64 = serde_json::from_slice::<Value>(&fs::read(work.program.file(&format!("talk-{}.json", run.id))).unwrap()).unwrap()["size"].as_u64().unwrap();
            let reply = work.step("More");
            let last = work.program.last();
            assert!(last.again && last.id == run.id);
            assert_eq!(counts(&reply), [size + new(&last.text), size, 6]);
        }
    }
}

#[test]
fn a_conversation_that_keeps_failing_is_given_up() {
    let mut work = Work::new(ProviderId::ChatGpt, "codex");
    work.step("Second word");
    let outage = json!({ "fail": "503 Service Unavailable" });
    work.program.answers(json!([outage, outage, outage]));
    for again in [true, true, true] {
        assert!(work.ask().unwrap_err().outage);
        assert_eq!(work.program.last().again, again);
    }
    work.step("Third word");
    assert!(!work.program.last().again && work.program.last().text.contains("First word"));
    work.program.answers(json!([outage]));
    work.ask().unwrap_err();
    work.step("");
    assert!(work.program.last().again);
}

#[test]
fn an_older_claude_code_starts_over_each_time() {
    let mut work = Work::new(ProviderId::Claude, "claude");
    work.program.answers(json!([{ "old": true }]));
    assert_eq!(work.step("Second word").text, "Done.");
    let runs = work.program.runs();
    assert!(runs.len() == 2 && runs[1].args.contains(&"--no-session-persistence".to_owned()));
    assert!(work.carry().all.known("room/a").is_none());
    // One from before June 2026 goes on, but reports only the run. That isn't taken for the whole.
    work.step("Third word");
    work.program.answers(json!([{ "old": true }]));
    let before = 3000 + work.program.last().text.len() as u64 / 4 + 6;
    let reply = work.step("");
    assert_eq!(counts(&reply), [before + work.program.last().text.len() as u64 / 4, before, 6]);
}

#[test]
fn starts_over_when_the_app_or_the_program_shortened_it() {
    let mut work = Work::new(ProviderId::Claude, "claude");
    work.step("Second word");
    work.request.messages[0] = Turn::user("A summary");
    work.step("Third word");
    assert!(!work.program.last().again && work.program.last().text.contains("A summary"));
    work.program.answers(json!([{ "shortens": true }]));
    work.step("Fourth word");
    assert!(work.program.last().again);
    work.step("");
    assert!(!work.program.last().again && work.program.last().text.contains("A summary"));
    // Too long, and a new one is much shorter.
    work.step(&"Fifth word ".repeat(100));
    work.step("Sixth word");
    work.carry().most = 10;
    work.request.messages.truncate(1);
    (work.carry().run, work.carry().instead) = ("2".into(), Some(vec![Turn::user("What is new")]));
    work.step("");
    assert!(!work.program.last().again);
}

#[test]
fn a_picture_is_shown_once() {
    let folder = tempfile::tempdir().unwrap();
    let image = |name: &str| {
        let path = folder.path().join(name);
        fs::write(&path, b"x").unwrap();
        Image { path, mime: "image/png".into() }
    };
    for (provider, name) in ALL {
        let mut work = Work::new(provider.clone(), name);
        work.request.images = vec![image("1.png")];
        work.step("Second word");
        let call = ToolCall { id: "c".into(), name: "read_file".into(), ..Default::default() };
        work.request.messages.push(Turn { image: Some(image("2.png")), ..Turn::result(&call, "A picture") });
        work.step("Third word");
        work.step("");
        let runs = work.program.runs();
        let shown = |at: usize, file: &str| runs[at].text.contains(file) || runs[at].args.windows(2).any(|a| a[0] == "--image" && a[1].ends_with(file));
        assert_eq!([0, 1, 2].map(|at| [shown(at, "1.png"), shown(at, "2.png")]), [[true, false], [false, true], [false, false]], "{name}");
        if provider == ProviderId::ChatGpt {
            assert!(runs[1].text.contains("[It is attached image 1.]"));
        } else {
            // It may still open the ones from before.
            assert!(runs[2].args.windows(2).any(|a| a[0] == "--add-dir" && Path::new(&a[1]) == folder.path()), "{name}");
        }
    }
}

/// A room with agents that keep conversations.
struct Room3 {
    dir: tempfile::TempDir,
    store: Arc<Store>,
    engine: Arc<Engine>,
    programs: [Program; 3],
    id: String,
}

fn open(dir: &Path) -> (Arc<Store>, Arc<Engine>) {
    let store = Arc::new(Store::open(dir.join("data"), Access::ReadWrite));
    let mut brain = Connected::default();
    brain.agents = Agents::standing_in(None, Times { total: MS(60_000), silent: MS(60_000), linger: MS(500) });
    let timing = Timing { waits: Waits { limit: vec![MS(40)], outage: vec![MS(40)], other: vec![MS(20)], look: MS(10) }, summary: MS(5000) };
    (store.clone(), Engine::with_timing(store, Arc::new(brain), Arc::new(|_| None), Arc::new(|_, _| {}), timing))
}

impl Room3 {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        fs::create_dir(&project).unwrap();
        fs::write(project.join("a.txt"), "one\n").unwrap();
        let programs = ALL.map(|(_, name)| Program::new(name));
        let (store, engine) = open(dir.path());
        let mut settings = store.settings();
        for (id, config) in &mut settings.providers {
            let at = ALL.iter().position(|(known, _)| known == id);
            config.enabled = at.is_some();
            config.mode = ConnectionMode::Cli;
            config.cli_path = at.map(|at| programs[at].0.program.clone());
        }
        store.save_settings(&settings).unwrap();
        let id = store.create_room("Shop", Some(project.display().to_string()), false).unwrap().id.clone();
        Room3 { dir, store, engine, programs, id }
    }

    /// As when the app is closed and opened.
    fn restart(self) -> Self {
        let Room3 { dir, store, engine, programs, id } = self;
        drop((engine, store));
        let (store, engine) = open(dir.path());
        Room3 { dir, store, engine, programs, id }
    }

    fn stream(self) -> Self {
        let choice = |id: &ProviderId| AgentChoice { provider_id: id.clone(), model: "default".into(), ..Default::default() };
        let setup = WorkstreamSetup { name: "Shop".into(), workspace_path: self.room().workspace_path.clone(), goal: "Fix the cart".into(), orchestrator: choice(&ProviderId::ChatGpt),
            agents: vec![choice(&ProviderId::Claude)], parallel: 1, autonomy: Autonomy::High, ..Default::default() };
        let id = self.store.create_workstream(&setup).unwrap().id.clone();
        Room3 { id, ..self }
    }

    fn room(&self) -> Arc<Room> {
        self.store.room(&self.id).unwrap().unwrap()
    }

    fn lead(&self, id: ProviderId) {
        self.store.change(&self.id, |room| -> agent_room_engine::Outcome<()> { room.lead_provider = id; Ok(()) }).unwrap();
    }

    fn send(&self, text: &str) -> thread::JoinHandle<()> {
        self.engine.send(&self.id, text, SendOptions { mode: Some(CollaborationMode::Lead), ..Default::default() }).unwrap()
    }

    fn say(&self, text: &str) -> String {
        self.send(text).join().unwrap();
        self.room().messages.last().unwrap().content.clone()
    }

    fn entries(&self) -> Vec<Arc<Entry>> {
        self.engine.meter.ledger.read().entries
    }
}

fn tool(name: &str, args: Value) -> String {
    format!("<<<TOOL_CALL>>>\n{}\n<<<END_TOOL_CALL>>>", json!({ "name": name, "arguments": args }))
}

#[test]
fn the_next_message_goes_on_and_so_does_the_app_after_a_restart() {
    for (at, (provider, name)) in ALL.into_iter().enumerate() {
        let stage = Room3::new();
        stage.lead(provider.clone());
        stage.programs[at].answers(json!([{ "say": tool("list_files", json!({ "directory": "." })) }, { "say": "It has one file." }, { "say": "Second answer." }, { "say": "Third answer." }]));
        assert_eq!(stage.say("What is in here?"), "It has one file.", "{name}");
        assert_eq!(stage.say("And now?"), "Second answer.");
        let stage = stage.restart();
        fs::write(stage.dir.path().join("project").join("new.txt"), "two\n").unwrap();
        assert_eq!(stage.say("What about tomorrow?"), "Third answer.");
        let runs = stage.programs[at].runs();
        assert_eq!(runs.iter().map(|r| r.again).collect::<Vec<_>>(), [false, true, true, true], "{name}");
        assert!(runs.iter().all(|r| r.id == runs[0].id));
        assert!(runs[2].text.contains("And now?") && !runs[2].text.contains("What is in here?") && !runs[2].text.contains("It has one file."), "{}", runs[2].text);
        assert!(runs[2].text.contains("No file in the project changed since"));
        assert!(runs[3].text.contains("What about tomorrow?") && !runs[3].text.contains("And now?") && !runs[3].text.contains("Second answer."), "{}", runs[3].text);
        assert!(runs[3].text.contains("read them again before you use them: new.txt."), "{}", runs[3].text);
    }
}

#[test]
fn another_agent_hears_only_what_it_missed() {
    let stage = Room3::new();
    let [claude, codex, _] = &stage.programs;
    stage.lead(ProviderId::Claude);
    claude.answers(json!([{ "say": "Claude one." }, { "say": "Claude two." }]));
    codex.answers(json!([{ "say": "Codex one." }]));
    stage.say("First question");
    stage.lead(ProviderId::ChatGpt);
    stage.say("Second question");
    let told = codex.last();
    assert!(!told.again && told.text.contains("First question") && told.text.contains("Claude one."));
    stage.lead(ProviderId::Claude);
    stage.say("Third question");
    let told = claude.last();
    assert!(told.again && told.text.contains("Second question") && told.text.contains("Codex one.") && told.text.contains("Third question"));
    assert!(!told.text.contains("First question") && !told.text.contains("Claude one."), "{}", told.text);
}

#[test]
fn work_that_was_stopped_goes_on_where_it_was() {
    for (at, (provider, name)) in ALL.into_iter().enumerate() {
        let stage = Room3::new();
        stage.lead(provider);
        stage.programs[at].answers(json!([
            { "say": format!("I will look first.\n{}", tool("read_file", json!({ "path": "a.txt" }))) },
            { "wait": 60_000 },
            { "say": "Finished." }]));
        let work = stage.send("Fix the cart");
        wait_for("the second step", || (stage.programs[at].runs().len() == 2).then_some(()));
        stage.engine.stop(&stage.id);
        work.join().unwrap();
        let stage = stage.restart();
        assert_eq!(stage.say("Go on, please"), "Finished.");
        let runs = stage.programs[at].runs();
        assert!(runs[2].again && runs[2].id == runs[0].id, "{name}");
        assert!(runs[2].text.contains("You were stopped while you worked on this") && runs[2].text.contains("Go on, please"), "{}", runs[2].text);
        assert!(!runs[2].text.contains("Fix the cart"), "{}", runs[2].text);
        let entries = stage.entries();
        let ended: Vec<Ended> = entries.iter().map(|e| e.ended).collect();
        assert_eq!(ended.iter().filter(|e| **e == Ended::Answered).count(), 2, "{name}: {ended:?}");
        assert!(ended.contains(&Ended::Stopped));
    }
}

#[test]
fn work_that_was_stopped_in_its_first_step_goes_on_too() {
    for (at, (provider, name)) in ALL.into_iter().enumerate() {
        let stage = Room3::new();
        stage.lead(provider);
        let program = &stage.programs[at];
        let stop_at = |runs: usize, text: &str| {
            let work = stage.send(text);
            wait_for("the step", || (program.runs().len() == runs).then_some(()));
            stage.engine.stop(&stage.id);
            work.join().unwrap();
        };
        program.answers(json!([{ "wait": 60_000 }, { "say": "Finished." }, { "wait": 60_000 }]));
        stop_at(1, "Fix the cart");
        assert_eq!(stage.say("Go on, please"), "Finished.");
        stop_at(3, "And the total");
        stage.say("Go on again");
        let runs = program.runs();
        assert_eq!(runs.iter().map(|r| r.again).collect::<Vec<_>>(), [false, true, true, true], "{name}");
        // The last words before a stop may be missing there, so they are told again.
        assert!(runs[1].text.contains("The rules") || runs[1].text.contains("COLLABORATION RULES"));
        for (run, words, not) in [(&runs[1], ["Fix the cart", "Go on, please"], "And the total"), (&runs[3], ["And the total", "Go on again"], "Fix the cart")] {
            assert!(run.text.contains("You were stopped while you worked on this") && words.iter().all(|w| run.text.contains(w)) && !run.text.contains(not), "{name}: {}", run.text);
        }
        assert!(!runs[3].text.contains("COLLABORATION RULES"), "{}", runs[3].text);
    }
}

#[test]
fn a_room_that_is_deleted_takes_its_conversations_along() {
    let stage = Room3::new();
    stage.lead(ProviderId::Claude);
    stage.say("First");
    let kept = || fs::read_to_string(stage.dir.path().join("data/conversations.json")).unwrap().contains(&stage.id);
    stage.engine.store.remove(&stage.id).unwrap();
    // It can still come back from the archive.
    assert!(kept());
    stage.engine.purge(&stage.id).unwrap();
    assert!(!kept());
}

#[test]
fn a_fresh_start_that_the_user_asks_for_is_one() {
    let stage = Room3::new();
    stage.lead(ProviderId::Claude);
    for n in 0..5 {
        stage.say(&format!("Question {n}"));
    }
    assert!(stage.programs[0].last().again);
    stage.engine.compact(&stage.id).unwrap().join().unwrap();
    stage.say("Question 5");
    let told = stage.programs[0].last();
    assert!(!told.again && told.text.contains("Question 4"), "{}", told.text);
    // Another project is other work.
    let other = stage.dir.path().join("other");
    fs::create_dir(&other).unwrap();
    stage.say("Question 6");
    assert!(stage.programs[0].last().again);
    stage.store.change(&stage.id, |room| -> agent_room_engine::Outcome<()> { room.workspace_path = Some(other.display().to_string()); Ok(()) }).unwrap();
    stage.say("Question 7");
    assert!(!stage.programs[0].last().again);
}

#[test]
fn a_workstream_goes_on_with_its_orchestrator_and_its_task() {
    let stage = Room3::new().stream();
    let [claude, codex, _] = &stage.programs;
    let met = "All done.\n<<<RUN_ENDS: goal met>>>";
    codex.answers(json!([
        { "say": tool("add_tasks", json!({ "tasks": "- Repair the total" })) },
        { "say": tool("run_task", json!({ "task": 1, "instructions": "Look at a.txt" })) },
        { "say": tool("run_task", json!({ "task": 1, "instructions": "Go on with a.txt" })) },
        { "say": met }]));
    claude.answers(json!([{ "say": tool("read_file", json!({ "path": "a.txt" })) }, { "wait": 60_000 }, { "say": "The total is right now." }]));
    let work = stage.send("Start");
    wait_for("the task's second step", || (claude.runs().len() == 2).then_some(()));
    stage.engine.stop(&stage.id);
    work.join().unwrap();
    let stage = stage.restart();
    stage.say("Continue");
    let [claude, codex, _] = &stage.programs;
    assert_eq!(stage.room().tasks()[0].status, TaskStatus::Done);

    let runs = claude.runs();
    assert_eq!(runs.iter().map(|r| r.again).collect::<Vec<_>>(), [false, true, true]);
    assert!(runs[2].text.contains("You worked on this task before") && runs[2].text.contains("Go on with a.txt"), "{}", runs[2].text);
    let runs = codex.runs();
    assert_eq!(runs.iter().map(|r| r.again).collect::<Vec<_>>(), [false, true, true, true]);
    assert!(runs[2].text.contains("You were stopped while you worked on this") && runs[2].text.contains("Continue"), "{}", runs[2].text);
    assert!(runs[2].text.contains("Report on TASK-1"), "{}", runs[2].text);
    // Everything the two providers counted is in the app's records, and nothing twice.
    for (provider, program) in [(ProviderId::Claude, claude), (ProviderId::ChatGpt, codex)] {
        let talk: Value = serde_json::from_slice(&fs::read(program.file(&format!("talk-{}.json", program.last().id))).unwrap()).unwrap();
        let used = |at: usize| talk["used"][at].as_u64().unwrap();
        let mine: Vec<Arc<Entry>> = stage.entries().into_iter().filter(|e| e.agent == provider && e.ended == Ended::Answered).collect();
        let sum = |count: fn(&Entry) -> Count| mine.iter().map(|e| count(e).known().unwrap()).sum::<u64>();
        assert_eq!([sum(|e| e.usage.input), sum(|e| e.usage.cached), sum(|e| e.usage.output)], [used(0) + used(1), used(0), used(2)], "{provider}");
    }
}
