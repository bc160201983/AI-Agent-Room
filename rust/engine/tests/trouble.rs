//! Stopping at awkward moments, agents that can't answer, agents at work together, and runs that go on for long.
//! Agents are played by the tests. No real one is asked.

use agent_room_agents::{AgentError, Event as Did, Reply, Request, ToolCall};
use agent_room_core::make::{StreamPatch, WorkstreamSetup};
use agent_room_core::model::*;
use agent_room_core::rooms::Access;
use agent_room_core::store::Store;
use agent_room_engine::{Brain, Engine, Event, New, Outcome, SendOptions, Timing, Waits, attachments};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

const MS: fn(u64) -> Duration = Duration::from_millis;
const MET: &str = "\n<<<RUN_ENDS: goal met>>>";
type Play = dyn Fn(&Request, &str, usize) -> Result<Reply, AgentError> + Send + Sync;

/// Each part (orchestrator, summary, side, or the agent's name) counts its own rounds.
struct Cast {
    play: Box<Play>,
    rounds: Mutex<std::collections::HashMap<String, usize>>,
}

impl Brain for Cast {
    fn complete(&self, request: &Request) -> Result<Reply, AgentError> {
        let system = &request.system_prompt;
        let part = if system.contains("=== SIDE CHAT ===") { "side" } else if system.contains("You are the ORCHESTRATOR") { "orchestrator" } else if system.starts_with("Distill") { "summary" } else if system.contains("in a side chat") { "side" } else { request.provider.as_str() }.to_owned();
        let round = {
            let mut rounds = self.rounds.lock().unwrap();
            let round = rounds.entry(part.clone()).or_default();
            *round += 1;
            *round
        };
        (self.play)(request, &part, round)
    }
}

struct Stage {
    dir: tempfile::TempDir,
    store: Arc<Store>,
    engine: Arc<Engine>,
    events: Mutex<mpsc::Receiver<Event>>,
    id: String,
}

fn quick() -> Timing {
    Timing { waits: Waits { limit: vec![MS(60)], outage: vec![MS(60)], other: vec![MS(40), MS(40)], look: MS(15) }, summary: MS(150) }
}

impl Stage {
    fn new(play: impl Fn(&Request, &str, usize) -> Result<Reply, AgentError> + Send + Sync + 'static) -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("project")).unwrap();
        std::fs::write(dir.path().join("project").join("a.txt"), "one\n").unwrap();
        let store = Arc::new(Store::open(dir.path().join("data"), Access::ReadWrite));
        let (tell, events) = mpsc::channel();
        let tell = Mutex::new(tell);
        let brain = Arc::new(Cast { play: Box::new(play), rounds: Mutex::default() });
        let engine = Engine::with_timing(store.clone(), brain, Arc::new(|_| None), Arc::new(move |_, event| drop(tell.lock().unwrap().send(event))), quick());
        let root = dir.path().join("project").display().to_string();
        let id = store.create_room("Shop", Some(root), false).unwrap().id.clone();
        Stage { dir, store, engine, events: Mutex::new(events), id }
    }

    fn stream(self, agents: &[ProviderId], parallel: u32) -> Self {
        let choice = |id: &ProviderId| AgentChoice { provider_id: id.clone(), model: "default".into(), ..Default::default() };
        let setup = WorkstreamSetup { name: "Shop".into(), workspace_path: self.room().workspace_path.clone(), goal: "Fix the cart".into(), orchestrator: choice(&ProviderId::Gemini),
            agents: agents.iter().map(choice).collect(), parallel, autonomy: Autonomy::High, ..Default::default() };
        let id = self.store.create_workstream(&setup).unwrap().id.clone();
        Stage { id, ..self }
    }

    fn room(&self) -> Arc<Room> {
        self.store.room(&self.id).unwrap().unwrap()
    }

    fn change(&self, change: impl FnOnce(&mut Room)) {
        self.store.change(&self.id, |room| -> Outcome<()> { change(room); Ok(()) }).unwrap();
    }

    fn settings(&self, change: impl FnOnce(&mut AppSettings)) {
        let mut settings = self.store.settings();
        change(&mut settings);
        self.store.save_settings(&settings).unwrap();
    }

    fn send(&self, text: &str) -> thread::JoinHandle<()> {
        self.engine.send(&self.id, text, SendOptions::default()).unwrap()
    }

    fn until<T>(&self, what: &str, mut wanted: impl FnMut(&Event) -> Option<T>) -> T {
        let events = self.events.lock().unwrap();
        let end = Instant::now() + Duration::from_secs(20);
        while let Ok(event) = events.recv_timeout(end.saturating_duration_since(Instant::now())) {
            if let Some(found) = wanted(&event) {
                return found;
            }
        }
        panic!("waited too long for {what}");
    }

    /// Nothing more is shown. What a stopped request used is still counted.
    fn quiet(&self) -> bool {
        self.events.lock().unwrap().try_iter().all(|e| matches!(e, Event::Used(_) | Event::Costs { .. }))
    }
}

fn call(name: &str, args: Value) -> ToolCall {
    ToolCall { id: uuid(), name: name.into(), arguments: args.as_object().unwrap().clone(), ..Default::default() }
}

fn uuid() -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    format!("c{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

fn says(text: &str) -> Result<Reply, AgentError> {
    Ok(Reply { text: text.into(), input_tokens: 1, output_tokens: 1, ..Default::default() })
}

fn asks(text: &str, calls: Vec<ToolCall>) -> Result<Reply, AgentError> {
    Ok(Reply { tool_calls: calls, ..says(text).unwrap() })
}

fn limit() -> Result<Reply, AgentError> {
    Err(AgentError { rate_limit: true, ..AgentError::retryable("Limit reached") })
}

fn wait_for(what: &str, mut ready: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !ready() {
        assert!(Instant::now() < end, "waited too long for {what}");
        thread::sleep(MS(5));
    }
}

#[test]
fn nothing_is_saved_after_stop() {
    let stage = Stage::new(|request, _, round| {
        request.watch_step(1);
        if round == 1 {
            return asks("Reading.", vec![call("read_file", json!({ "path": "a.txt" }))]);
        }
        // An agent that doesn't notice it was stopped, and answers much later.
        thread::sleep(MS(150));
        asks("Too late.", vec![call("propose_file_edit", json!({ "path": "late.txt", "new_content": "x" })), call("run_command", json!({ "command": "exit 0" }))])
    });
    stage.change(|r| r.auto_commands = Some(true));
    let run = stage.send("Go");
    stage.until("the first step", |e| matches!(e, Event::Step { step, .. } if step.state == StepState::Done && step.kind == WorkKind::Read).then_some(()));
    thread::sleep(MS(40));
    assert!(stage.engine.is_running(&stage.id) && stage.engine.stop(&stage.id));
    assert!(!stage.engine.is_running(&stage.id) && !stage.engine.stop(&stage.id));
    let stopped = stage.room();
    stage.until("the end", |e| matches!(e, Event::RunEnded { stopped: true }).then_some(()));
    run.join().unwrap();
    assert!(stage.quiet(), "nothing is shown after the end");
    assert_eq!(*stage.room(), *stopped);
    assert!(!stage.dir.path().join("project").join("late.txt").exists());
    let message = stopped.messages.last().unwrap();
    assert_eq!((message.content.as_str(), message.steps().iter().any(|s| s.state == StepState::Running)), ("Reading.", false));
}

/// Shows a step the agent takes by itself, as a command-line agent does.
trait WatchStep {
    fn watch_step(&self, id: u32);
}

impl WatchStep for Request {
    fn watch_step(&self, id: u32) {
        self.watch.tell(Did::Step { id, kind: WorkKind::Command, target: "ls".into() });
    }
}

#[test]
fn stop_marks_what_was_running_and_a_new_run_starts_clean() {
    let stage = Stage::new(|request, _, round| {
        if round == 1 {
            request.watch_step(1);
            while !request.cancel.is_set() {
                thread::sleep(MS(2));
            }
            return Err(AgentError::stopped());
        }
        says("Second.")
    });
    // Started again without waiting, several times over.
    let first = stage.send("One");
    stage.until("a step", |e| matches!(e, Event::Step { .. }).then_some(()));
    let second = stage.send("Two");
    first.join().unwrap();
    second.join().unwrap();
    let room = stage.room();
    let words: Vec<_> = room.messages.iter().map(|m| (m.content.as_str(), m.steps().iter().map(|s| s.state.as_str()).collect::<Vec<_>>())).collect();
    assert_eq!(words, [("One", vec![]), ("", vec!["stopped"]), ("Two", vec![]), ("Second.", vec![])]);
    assert!(!stage.engine.is_running(&stage.id));
}

#[test]
fn stopping_at_any_moment_leaves_a_room_in_order() {
    for delay in 0..24 {
        let stage = Stage::new(|_, part, round| match (part, round) {
            ("orchestrator", 1) => asks("", vec![call("add_tasks", json!({ "tasks": "One\nTwo" }))]),
            ("orchestrator", _) => asks("", vec![call("run_task", json!({ "task": 1 + round % 2, "instructions": "Go" }))]),
            (_, n) if n % 3 == 0 => says("Report."),
            (_, n) => asks("Working.", vec![call("propose_file_edit", json!({ "path": format!("f{n}.txt"), "new_content": n.to_string() })), call("read_file", json!({ "path": "a.txt" }))]),
        }).stream(&[ProviderId::Claude], 1);
        let run = stage.send("Go");
        thread::sleep(MS(delay * 4));
        stage.engine.stop(&stage.id);
        let at_stop = stage.room();
        run.join().unwrap();
        assert_eq!(*stage.room(), *at_stop, "after {delay}");
        assert!(at_stop.tasks().iter().all(|t| t.status != TaskStatus::Doing));
        assert!(at_stop.messages.iter().flat_map(|m| m.steps()).all(|s| s.state != StepState::Running), "after {delay}");
        // Every change on disk is known to the room, so it can be reverted.
        let known: BTreeSet<&str> = at_stop.diff_proposals.iter().filter(|p| p.status == ProposalStatus::Applied).map(|p| p.file_path.as_str()).collect();
        for item in std::fs::read_dir(stage.dir.path().join("project")).unwrap() {
            let name = item.unwrap().file_name().to_string_lossy().into_owned();
            assert!(name == "a.txt" || known.contains(name.as_str()), "{name} after {delay}");
        }
    }
}

#[test]
fn stopping_takes_back_a_question_and_ends_a_command() {
    let sleep = if cfg!(windows) { "Start-Sleep 60" } else { "sleep 60" };
    let stage = Stage::new(move |_, _, _| asks("", vec![call("run_command", json!({ "command": sleep }))]));
    let run = stage.send("Go");
    let request = stage.until("the question", |e| if let Event::CommandRequested(r) = e { Some(r.clone()) } else { None });
    assert_eq!((request.command.as_str(), stage.engine.command_requests().len()), (sleep, 1));
    stage.engine.stop(&stage.id);
    run.join().unwrap();
    assert!(stage.engine.command_requests().is_empty() && !stage.engine.answer_command(&request.id, true));

    let run = stage.send("Again");
    let request = stage.until("the question", |e| if let Event::CommandRequested(r) = e { Some(r.clone()) } else { None });
    assert!(stage.engine.answer_command(&request.id, true) && !stage.engine.answer_command(&request.id, true));
    stage.until("the command", |e| matches!(e, Event::Status { text } if text.starts_with("Running")).then_some(()));
    thread::sleep(MS(300));
    let start = Instant::now();
    stage.engine.stop(&stage.id);
    run.join().unwrap();
    assert!(start.elapsed() < Duration::from_secs(15));
    let room = stage.room();
    let states: Vec<_> = room.messages.iter().flat_map(|m| m.steps()).map(|s| s.state.as_str()).collect();
    assert_eq!(states, ["stopped", "stopped"]);
}

#[test]
fn the_lead_gets_help_when_its_time_is_up() {
    let stage = Stage::new(|request, part, _| {
        if part == "claude" {
            // Writing counts as progress, thinking doesn't.
            for _ in 0..10 {
                request.watch.tell(Did::Writing);
                thread::sleep(MS(20));
            }
            request.watch.tell(Did::Step { id: 1, kind: WorkKind::Search, target: "x".into() });
            while !request.cancel.is_set() {
                thread::sleep(MS(5));
            }
            return Err(AgentError::stopped());
        }
        says("Try the cart.")
    });
    stage.settings(|s| (s.max_lead_seconds_before_collaborate, s.escalation_strategy) = (1.0.into(), EscalationStrategy::Teammate));
    let start = Instant::now();
    stage.send("Go").join().unwrap();
    assert!((MS(1100)..MS(8000)).contains(&start.elapsed()), "{:?}", start.elapsed());
    let room = stage.room();
    let message = room.messages.last().unwrap();
    assert!(message.content.contains("Escalated to ChatGPT (Time-box reached (1s without solution))") && message.content.ends_with("Try the cart."), "{}", message.content);
}

#[test]
fn a_workstream_waits_out_a_plan_limit() {
    let stage = Stage::new(|_, part, round| match (part, round) {
        ("orchestrator", 1..=3) => limit(),
        ("orchestrator", 4) => asks("", vec![call("add_tasks", json!({ "tasks": "One" })), call("run_task", json!({ "task": 1, "instructions": "Go" }))]),
        ("claude", 1) => asks("Half.", vec![call("read_file", json!({ "path": "a.txt" }))]),
        ("claude", 2) => limit(),
        ("claude", _) => says("Whole."),
        _ => says(&format!("Done.{MET}")),
    }).stream(&[ProviderId::Claude], 1);
    stage.send("Go").join().unwrap();
    let room = stage.room();
    assert_eq!((room.messages.last().unwrap().content.as_str(), &room.tasks()[0].status), ("Done.", &TaskStatus::Done));
    let waits: Vec<_> = room.messages.iter().flat_map(|m| m.steps()).filter(|s| s.kind == WorkKind::Consult).map(|s| (s.target.as_str(), s.detail.as_deref().unwrap())).collect();
    assert_eq!(waits, [("Gemini again when its limit resets", "Answering again"), ("Claude again when its limit resets", "Answering again")]);
    assert_eq!((room.messages[2].content.as_str(), room.messages[2].steps().len()), ("Whole.", 2), "the same message goes on");

    // An error that stays ends the run, after the tries it gets.
    let stage = Stage::new(|_, _, _| Err(AgentError::retryable("Odd problem"))).stream(&[ProviderId::Gemini], 1);
    stage.send("Go").join().unwrap();
    let room = stage.room();
    assert_eq!(room.messages.last().unwrap().content, "Error: Odd problem");
    assert_eq!(room.messages[1].steps()[0].detail.as_deref(), Some("Still not answering"));
}

#[test]
fn the_wait_ends_when_the_user_stops_or_picks_another_agent() {
    let stage = Stage::new(|_, _, _| limit()).stream(&[ProviderId::Gemini], 1);
    let run = stage.send("Go");
    stage.until("the wait", |e| matches!(e, Event::Step { step, .. } if step.detail.is_some()).then_some(()));
    stage.engine.stop(&stage.id);
    run.join().unwrap();

    let stage = Stage::new(|request, _, _| if request.provider == ProviderId::Gemini { limit() } else { says(&format!("Taking over.{MET}")) }).stream(&[ProviderId::Gemini], 1);
    let run = stage.send("Go");
    stage.until("the wait", |e| matches!(e, Event::Step { step, .. } if step.detail.is_some()).then_some(()));
    let claude = AgentChoice { provider_id: ProviderId::Claude, model: "opus".into(), ..Default::default() };
    stage.store.patch_stream(&stage.id, StreamPatch { orchestrator: Some(claude), ..Default::default() }).unwrap();
    run.join().unwrap();
    let room = stage.room();
    let last = room.messages.last().unwrap();
    assert_eq!((last.content.as_str(), &last.provider_id, last.model.as_deref()), ("Taking over.", &Some(ProviderId::Claude), Some("opus")));
}

fn repository(stage: &Stage) {
    let root = stage.dir.path().join("project");
    for args in [&["init", "-q", "-b", "main"][..], &["config", "user.email", "t@example.com"], &["config", "user.name", "T"], &["config", "core.autocrlf", "false"], &["add", "-A"], &["commit", "-q", "-m", "Start"]] {
        assert!(std::process::Command::new("git").args(args).current_dir(&root).status().unwrap().success());
    }
}

#[test]
fn agents_work_together_and_both_read_a_message() {
    // Each waits for the other and for the message, so this only ends when they really work at the same time.
    let meet = Arc::new(std::sync::Barrier::new(3));
    let told = Arc::new(Mutex::new(Vec::new()));
    let (meeting, telling) = (meet.clone(), told.clone());
    let stage = Stage::new(move |request, part, round| {
        let heard = request.messages.iter().filter(|m| m.content.contains("Use euros")).count() == 1;
        match (part, round) {
            ("orchestrator", 1) => asks("", vec![call("add_tasks", json!({ "tasks": "One\nTwo\nThree" }))]),
            ("orchestrator", 2) => asks("", (1..=3).map(|n| call("run_task", json!({ "task": n, "instructions": "Go" }))).collect()),
            ("orchestrator", _) => {
                telling.lock().unwrap().push(format!("orchestrator: {}", heard));
                says("Finished.\n<<<RUN_ENDS: user asked>>>")
            }
            (_, 1) => {
                meeting.wait();
                asks("", vec![call("read_file", json!({ "path": "a.txt" })), call("propose_file_edit", json!({ "path": format!("{part}.txt"), "new_content": part }))])
            }
            (_, 2) => {
                telling.lock().unwrap().push(format!("{part}: {}", heard));
                says("Done.")
            }
            _ => says("Third."),
        }
    }).stream(&[ProviderId::Claude, ProviderId::ChatGpt], 2);
    repository(&stage);
    let run = stage.send("Go");
    wait_for("both agents", || stage.room().tasks().iter().filter(|t| t.status == TaskStatus::Doing).count() == 2);
    // The orchestrator and both agents get it, once each.
    assert!(stage.engine.add_note(&stage.id, "n1", "Use euros") && stage.engine.add_note(&stage.id, "n1", "Use euros"));
    meet.wait();
    run.join().unwrap();
    let room = stage.room();
    assert!(room.tasks().iter().all(|t| t.status == TaskStatus::Done), "{:?}", room.tasks());
    let root = stage.dir.path().join("project");
    assert!(root.join("claude.txt").exists() && root.join("chatgpt.txt").exists());
    let mut told = told.lock().unwrap().clone();
    told.sort();
    assert_eq!(told, ["chatgpt: true", "claude: true", "orchestrator: true"]);
    let shown: Vec<_> = room.messages.iter().flat_map(|m| m.notes.iter().flatten()).map(|n| n.text.as_str()).collect();
    assert_eq!(shown, ["Use euros"; 3], "each of the three tasks shows it, the orchestrator doesn't repeat it");
    assert!(room.diff_proposals.iter().all(|p| p.source_folder == room.workspace_path && p.status == ProposalStatus::Applied));
    // What went in can be taken back in the project.
    stage.engine.revert_change(&stage.id, &room.diff_proposals[0].id).unwrap();
    assert_eq!(std::fs::read_dir(stage.store.copies_dir(&stage.id)).unwrap().count(), 0);
}

#[test]
fn a_long_run_is_summarized_beside_the_work() {
    let writing = Arc::new(AtomicUsize::new(0));
    let count = writing.clone();
    let stage = Stage::new(move |request, part, round| match part {
        "summary" => {
            count.fetch_add(1, Ordering::SeqCst);
            // Slower than a summary may be when a message waits for it.
            thread::sleep(MS(200));
            assert!(request.messages[0].content.contains("Conversation to compact:"));
            says("A brief of it.")
        }
        "orchestrator" if round == 1 => asks("", vec![call("add_tasks", json!({ "tasks": "One" }))]),
        "orchestrator" if round < 40 => {
            thread::sleep(MS(15));
            asks("", vec![call("run_task", json!({ "task": 1, "instructions": "Go" }))])
        }
        "orchestrator" => says(&format!("Done.{MET}")),
        _ => says(&"A long report. ".repeat(200)),
    }).stream(&[ProviderId::Claude], 1);
    stage.settings(|s| s.context_budget_tokens = 6000.0.into());
    stage.send("Go").join().unwrap();
    let room = stage.room();
    let markers: Vec<usize> = room.messages.iter().enumerate().filter(|(_, m)| m.compaction_marker.is_some()).map(|(n, _)| n).collect();
    assert!(!markers.is_empty() && writing.load(Ordering::SeqCst) >= markers.len(), "{markers:?}");
    assert!(room.memory.rolling_brief.starts_with("A brief of it.\n## Objective\nFix the cart\nThe summary says nothing about: ") && room.memory.rolling_brief.ends_with("\nWhat the user asked for, in order:\n- Go"), "{}", room.memory.rolling_brief);
    assert_eq!(room.messages.last().unwrap().content, "Done.");
    assert!(markers.iter().all(|n| room.messages[n + 1].role != MessageRole::User), "a summary never cuts into the newest messages");
    assert_eq!(room.messages.iter().filter(|m| m.content.starts_with("A long report")).count(), 38);
}

#[test]
fn a_slow_summary_does_not_hold_up_a_message() {
    let stage = Stage::new(|request, part, _| {
        if part == "summary" {
            while !request.cancel.is_set() {
                thread::sleep(MS(5));
            }
            return Err(AgentError::stopped());
        }
        says("Here.")
    });
    stage.settings(|s| s.context_budget_tokens = 4000.0.into());
    stage.change(|r| r.messages = (0..12).map(|n| RoomMessage { id: n.to_string(), content: "word ".repeat(300), ..Default::default() }).collect());
    let start = Instant::now();
    stage.send("Next").join().unwrap();
    let room = stage.room();
    assert!(start.elapsed() < Duration::from_secs(5) && room.memory.rolling_brief.starts_with("Compacted turns:"));
    assert_eq!(room.messages.last().unwrap().content, "Here.");
}

#[test]
fn a_room_is_archived_or_deleted_with_agents_at_work() {
    for for_good in [false, true] {
        let stage = Stage::new(|request, _, _| {
            while !request.cancel.is_set() {
                thread::sleep(MS(2));
            }
            Err(AgentError::stopped())
        });
        let other = stage.store.create_room("Other", None, false).unwrap().id.clone();
        let runs = [stage.send("Go"), stage.engine.ask_side(&stage.id, "How is it going?").unwrap()];
        stage.engine.take_away(&stage.id, for_good).unwrap();
        assert!(!stage.engine.is_running(&stage.id) && !stage.engine.is_answering_side(&stage.id));
        assert!(stage.until("the room to go", |e| if let Event::RoomGone { next } = e { Some(next.clone()) } else { None }).is_none());
        runs.into_iter().for_each(|run| run.join().unwrap());
        // Nothing the agents did afterwards brings it back.
        assert!(stage.store.room(&stage.id).unwrap().is_none() && stage.engine.take_away(&stage.id, for_good).is_err());
        let archived: Vec<_> = stage.store.rooms.list(true).unwrap().rooms.into_iter().map(|room| room.id).collect();
        assert_eq!(archived, if for_good { vec![] } else { vec![stage.id.clone()] });
        // The project stays, and so does a room to work in.
        assert_eq!(std::fs::read_to_string(stage.dir.path().join("project").join("a.txt")).unwrap(), "one\n");
        stage.engine.take_away(&other, true).unwrap();
        let next = stage.until("a new room", |e| if let Event::RoomGone { next } = e { next.clone() } else { None });
        assert_eq!(stage.store.each_room().unwrap().iter().map(|room| (&room.id, &room.name)).collect::<Vec<_>>(), [(&next.id, &next.name)]);
    }
}

#[test]
fn only_a_room_nobody_wrote_in_is_dropped() {
    let stage = Stage::new(|_, _, _| says("Done."));
    let made = stage.store.create_room("Room 2", None, false).unwrap().id.clone();
    // Someone wrote here, and somebody else may be about to.
    stage.send("Go").join().unwrap();
    assert!(!stage.engine.drop_unused(&stage.id, None).unwrap() && stage.store.room(&stage.id).unwrap().is_some());
    // A question beside the chat counts too.
    let asked = stage.store.create_room("Room 3", None, false).unwrap().id.clone();
    stage.engine.change_room(&asked, |room| Ok(room.side = Some(vec![SideMessage { content: "Why?".into(), ..Default::default() }]))).unwrap();
    assert!(!stage.engine.drop_unused(&asked, None).unwrap() && stage.store.room(&asked).unwrap().is_some());
    // What was only changed in it counts when the user wasn't asked, also when the window hasn't heard of it yet.
    let new = stage.store.create_room("Room 4", None, false).unwrap();
    stage.engine.change_room(&new.id, |_| Ok(())).unwrap();
    stage.engine.change_room(&new.id, |room| Ok(room.memory.goal = "Sell more".into())).unwrap();
    assert!(!stage.engine.drop_unused(&new.id, Some(&new)).unwrap());
    stage.engine.change_room(&new.id, |room| Ok(room.memory.goal.clear())).unwrap();
    assert!(stage.engine.drop_unused(&new.id, Some(&new)).unwrap());
    stage.until("that room to go", |e| matches!(e, Event::RoomGone { next: None }).then_some(()));
    assert!(stage.engine.drop_unused(&made, None).unwrap() && stage.store.room(&made).unwrap().is_none());
    assert!(stage.until("the room to go", |e| if let Event::RoomGone { next } = e { Some(next.clone()) } else { None }).is_none());
    assert!(stage.store.rooms.list(true).unwrap().rooms.is_empty() && stage.engine.drop_unused(&made, None).is_err());
    // The last one makes place for a new one.
    let last = stage.store.create_room("Room 5", None, false).unwrap().id.clone();
    for id in [&stage.id, &asked] {
        stage.engine.take_away(id, false).unwrap();
        assert!(stage.until("a room to go", |e| if let Event::RoomGone { next } = e { Some(next.clone()) } else { None }).is_none());
    }
    assert!(stage.engine.drop_unused(&last, None).unwrap());
    let next = stage.until("a new room", |e| if let Event::RoomGone { next } = e { next.clone() } else { None });
    assert_eq!(stage.store.each_room().unwrap().iter().map(|room| &room.id).collect::<Vec<_>>(), [&next.id]);
}

#[test]
fn a_phone_has_a_room_or_a_workstream_made() {
    let stage = Stage::new(|_, _, _| says("Done."));
    let folder = stage.dir.path().join("project").to_string_lossy().into_owned();
    let made = stage.engine.make(New::Room { folder: Some(folder.clone()), read_only: true, mode: CollaborationMode::Council, lead: ProviderId::Gemini, run_commands: true }).unwrap();
    let heard = stage.until("the room", |e| if let Event::RoomMade(room) = e { Some(room.clone()) } else { None });
    assert_eq!((&heard.id, &heard.name, &heard.mode, &heard.judge_provider), (&made.id, &"Room 2".to_owned(), &CollaborationMode::Council, &ProviderId::Gemini));
    let saved = stage.store.room(&made.id).unwrap().unwrap();
    assert!(saved.workspace_path.as_ref() == Some(&folder) && saved.read_only_workspace && saved.auto_commands == Some(true) && saved.lead_provider != ProviderId::Gemini);

    let claude = AgentChoice { provider_id: ProviderId::Claude, model: "default".into(), ..Default::default() };
    let setup = WorkstreamSetup { workspace_path: Some(folder), goal: "Fix the cart\nand test it".into(), orchestrator: claude.clone(), agents: vec![claude], parallel: 1, ..Default::default() };
    let made = stage.engine.make(New::Stream(Box::new(setup.clone()))).unwrap();
    assert!(made.name == "Fix the cart" && made.is_workstream() && made.messages.is_empty());
    assert_eq!(stage.until("the workstream", |e| if let Event::RoomMade(room) = e { Some(room.id.clone()) } else { None }), made.id);
    assert!(stage.engine.make(New::Stream(Box::new(WorkstreamSetup { goal: String::new(), ..setup }))).is_err());
    assert_eq!(stage.store.each_room().unwrap().len(), 3);
}

#[test]
fn the_side_chat_answers_beside_the_work_and_can_be_stopped() {
    let stage = Stage::new(|request, part, round| match (part, round) {
        ("side", 1) => says("It is going well."),
        ("side", _) => {
            while !request.cancel.is_set() {
                thread::sleep(MS(2));
            }
            Err(AgentError::stopped())
        }
        _ => {
            thread::sleep(MS(400));
            says("Main answer.")
        }
    });
    let run = stage.send("Go");
    stage.engine.ask_side(&stage.id, "How is it going?").unwrap().join().unwrap();
    assert!(stage.engine.is_running(&stage.id));
    let slow = stage.engine.ask_side(&stage.id, "And now?").unwrap();
    assert!(stage.engine.is_answering_side(&stage.id) && stage.engine.ask_side(&stage.id, "Third?").is_err());
    assert!(stage.engine.stop_side(&stage.id) && !stage.engine.stop_side(&stage.id));
    slow.join().unwrap();
    run.join().unwrap();
    let room = stage.room();
    let side: Vec<_> = room.side.iter().flatten().map(|m| m.content.as_str()).collect();
    assert_eq!(side, ["How is it going?", "It is going well.", "And now?", "Stopped before an answer arrived."]);
    assert_eq!(room.messages.last().unwrap().content, "Main answer.");
    assert!(stage.engine.ask_side(&stage.id, "  ").is_err());
}

#[test]
fn the_user_can_answer_a_change_while_its_agent_goes_on() {
    let (go, wait) = mpsc::channel::<()>();
    let wait = Mutex::new(wait);
    let stage = Stage::new(move |_, part, round| match (part, round) {
        ("claude", 1) => asks("", vec![call("edit_file", json!({ "path": "a.txt", "old_text": "one", "new_text": "two", "explanation": "A" }))]),
        ("claude", 2) => {
            wait.lock().unwrap().recv().unwrap();
            asks("", vec![call("propose_file_edit", json!({ "path": "a.txt", "new_content": "two and more\n", "explanation": "B" }))])
        }
        _ => says("Done."),
    });
    stage.settings(|s| s.auto_review_edits = false);
    let run = stage.send("Go");
    let change = stage.until("a change", |e| if let Event::ChangeProposed(p) = e { Some(p.id.clone()) } else { None });
    stage.engine.apply_change(&stage.id, &change).unwrap();
    go.send(()).unwrap();
    run.join().unwrap();
    let room = stage.room();
    let changes: Vec<_> = room.diff_proposals.iter().map(|p| (p.status.as_str(), p.original_content.as_deref().unwrap(), p.new_content.as_deref().unwrap())).collect();
    assert_eq!(changes, [("pending", "two\n", "two and more\n"), ("applied", "one\n", "two\n")]);
    stage.engine.apply_change(&stage.id, &room.diff_proposals[0].id.clone()).unwrap();
    assert_eq!(std::fs::read_to_string(stage.dir.path().join("project").join("a.txt")).unwrap(), "two and more\n");
}

#[test]
fn a_problem_inside_the_app_ends_only_that_run() {
    let stage = Stage::new(|_, _, round| if round == 1 { panic!("on purpose") } else { says("Fine.") });
    stage.send("Go").join().unwrap();
    let error = stage.until("the problem", |e| if let Event::Failed { error } = e { Some(error.clone()) } else { None });
    assert!(error.contains("Something went wrong inside the app"));
    wait_for("the end", || !stage.engine.is_running(&stage.id));
    stage.send("Again").join().unwrap();
    assert_eq!(stage.room().messages.last().unwrap().content, "Fine.");
}

#[test]
fn says_when_no_agent_is_connected_and_sends_pictures() {
    let png = [137, 80, 78, 71, 13, 10, 26, 10];
    let stage = Stage::new(|request, _, _| says(&format!("{} picture", request.images.len())));
    let file = stage.dir.path().join("project").join("p.png");
    std::fs::write(&file, png).unwrap();
    let picture = attachments::load(&file, stage.room().workspace_path.as_deref()).unwrap();
    stage.engine.send(&stage.id, "Look", SendOptions { attachments: vec![picture], ..Default::default() }).unwrap().join().unwrap();
    let room = stage.room();
    assert_eq!((room.messages[1].content.as_str(), room.messages[0].attached_files.as_deref()), ("1 picture", Some(&["p.png".to_owned()][..])));
    stage.settings(|s| s.providers.values_mut().for_each(|p| p.enabled = false));
    stage.send("Hello").join().unwrap();
    assert_eq!(stage.room().messages.last().unwrap().content, "Error: Connect an agent in Settings to start.");
}

#[test]
fn agents_see_pictures_and_files_the_user_named() {
    let png = [&[137, 80, 78, 71, 13, 10, 26, 10][..], &[1; 30]].concat();
    let place = tempfile::tempdir().unwrap();
    let path = |name: &str| place.path().join(name).display().to_string();
    std::fs::write(path("notes.md"), "Earlier findings").unwrap();
    std::fs::write(path("shot.png"), &png).unwrap();
    std::fs::write(path("other.md"), "Never named").unwrap();
    let names = ["notes.md", "shot.png", "other.md"].map(path);
    let got: Arc<Mutex<Vec<(String, Vec<agent_room_agents::Turn>)>>> = Arc::default();
    let (heard, asked) = (got.clone(), names.clone());
    let stage = Stage::new(move |request, part, round| {
        let results: Vec<_> = request.messages.iter().filter(|m| m.tool_name.as_deref() == Some("read_file")).cloned().collect();
        if results.is_empty() {
            let mut calls: Vec<_> = asked.iter().map(|name| call("read_file", json!({ "path": name }))).collect();
            if part == "orchestrator" {
                calls.push(call("add_tasks", json!({ "tasks": "One" })));
            }
            return asks("", calls);
        }
        heard.lock().unwrap().push((part.into(), results));
        match (part, round) {
            ("orchestrator", 2) => asks("", vec![call("run_task", json!({ "task": 1, "instructions": "Go" }))]),
            ("orchestrator", _) => says(&format!("Done.{MET}")),
            _ => says("Looked."),
        }
    })
    .stream(&[ProviderId::Claude], 1);
    stage.change(|room| room.workstream.as_mut().unwrap().goal = format!("Read {} and look at `{}`.", names[0], names[1]));
    stage.send("Go").join().unwrap();
    let got = got.lock().unwrap();
    for wanted in ["orchestrator", "claude"] {
        let results = &got.iter().find(|(part, _)| part == wanted).unwrap().1;
        assert_eq!(results[0].content, "Earlier findings");
        assert!(results[1].content.contains("is attached to this result") && results[2].content.contains("outside the project folder"));
        let picture = results[1].image.as_ref().unwrap();
        assert!(std::fs::read(&picture.path).unwrap() == png && !picture.path.starts_with(place.path()) && results[2].image.is_none());
    }
    // Inside the project it works the same, and other files that aren't text say so.
    std::fs::write(stage.dir.path().join("project").join("tool.dat"), [1, 0, 2]).unwrap();
    let project = stage.room().workspace_path.clone().unwrap();
    assert!(agent_room_engine::files::picture(&project, "a.txt").unwrap().is_none());
    assert!(agent_room_engine::files::picture(&project, "tool.dat").unwrap_err().to_string().contains("isn’t text"));
}

/// Agents were told never to repeat it, also after the user had installed the program or signed in.
#[test]
fn a_missing_program_is_no_dead_end() {
    let stage = Stage::new(|_, _, round| match round {
        1 => asks("", vec![call("run_command", json!({ "command": "gh-that-is-not-there auth status" }))]),
        2 => asks("", vec![call("run_command", json!({ "command": "echo 'redirects when not logged in'; echo two; echo broken; exit 3" }))]),
        _ => says("Done."),
    });
    let failed = |command: &str, end: &str| format!("Command \"{command}\" failed (exit 1): {end}");
    let foreign = failed("cargo test | tail -5", "+ CategoryInfo : ObjectNotFound: (tail:String) [], CommandNotFoundException");
    let kept = [failed("npm test", "2 tests failed"), "gh auth login did not help".to_owned(), foreign];
    // Only Windows has no such program.
    let kept = &kept[..if cfg!(windows) { 3 } else { 2 }];
    stage.change(|room| {
        room.auto_commands = Some(true);
        room.memory.dead_ends = vec![failed("gh auth status", "+ FullyQualifiedErrorId : CommandNotFoundException"), kept[0].clone(), failed("gh pr list", "please run:  gh auth login")];
        room.memory.dead_ends.extend_from_slice(&kept[1..]);
    });
    stage.send("Go").join().unwrap();
    let ends = stage.room().memory.dead_ends.clone();
    assert!(ends.len() == kept.len() + 1 && ends[..kept.len()] == *kept && ends[kept.len()].contains("broken"), "{ends:?}");
}

#[test]
fn a_command_of_the_user_runs_and_calls_for_help() {
    let stage = Stage::new(|_, part, _| says(&format!("{part} looked at it")));
    let done = |stage: &Stage| stage.until("the command", |event| if let Event::TerminalDone(ran) = event { Some(ran.clone()) } else { None });
    stage.engine.run_terminal(&stage.id, "echo hello").unwrap().join().unwrap();
    let ran = done(&stage);
    assert!(ran.passed() && ran.output.contains("hello") && ran.command == "echo hello", "{ran:?}");
    // The same command failing again and again brings in the team.
    stage.settings(|settings| settings.stuck_failure_threshold = 2.0.into());
    for _ in 0..2 {
        assert!(stage.room().messages.is_empty());
        stage.engine.run_terminal(&stage.id, "echo broken; exit 3").unwrap().join().unwrap();
        assert_eq!(done(&stage).exit_code, Some(3));
    }
    stage.until("the help", |event| matches!(event, Event::RunEnded { .. }).then_some(()));
    let room = stage.room();
    assert!(room.messages.len() == 1 && room.messages[0].is_auto_escalation.is_some() && room.memory.dead_ends[0].contains("failed 2x: broken"), "{:?}", room.memory.dead_ends);
    // One at a time, and stopping ends it at once.
    let slow = if cfg!(windows) { "Start-Sleep 30" } else { "sleep 30" };
    let started = Instant::now();
    let job = stage.engine.run_terminal(&stage.id, slow).unwrap();
    assert!(stage.engine.run_terminal(&stage.id, "echo x").unwrap_err().to_string().contains("already a job"));
    thread::sleep(MS(300));
    assert!(stage.engine.stop_terminal(&stage.id));
    job.join().unwrap();
    assert!(done(&stage).killed && started.elapsed() < Duration::from_secs(10) && !stage.engine.in_terminal(&stage.id));
    stage.change(|room| room.read_only_workspace = true);
    assert!(stage.engine.run_terminal(&stage.id, "echo x").unwrap_err().to_string().contains("writable"));
}
