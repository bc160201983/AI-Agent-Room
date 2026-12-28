//! Rooms with their orchestrator switched on, and the rules the app keeps. Agents are played by the tests.

use agent_room_agents::{AgentError, Reply, Request, ToolCall};
use agent_room_core::make::StreamPatch;
use agent_room_core::model::*;
use agent_room_core::rooms::Access;
use agent_room_core::store::Store;
use agent_room_engine::{Brain, Engine, Event, SendOptions, Timing, Waits};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

const MET: &str = "\n<<<RUN_ENDS: goal met>>>";
const CLAUDE: ProviderId = ProviderId::Claude;
const GEMINI: ProviderId = ProviderId::Gemini;
const CHATGPT: ProviderId = ProviderId::ChatGpt;
type Answer = Result<Reply, AgentError>;
type Play = dyn Fn(&Request, &str, usize) -> Answer + Send + Sync;

/// Each part counts its own rounds. `asked` keeps what everyone was told.
struct Cast {
    play: Box<Play>,
    rounds: Mutex<HashMap<String, usize>>,
    asked: Mutex<Vec<(String, String)>>,
}

impl Brain for Cast {
    fn complete(&self, request: &Request) -> Answer {
        let system = &request.system_prompt;
        let who = request.provider.as_str();
        let part = if system.contains("=== SIDE CHAT ===") { "side".into() } else if system.contains("You are the ORCHESTRATOR") { "orchestrator".into() } else if system.starts_with("You review the work") { format!("review {who}") } else if system.starts_with("You plan one task") { format!("plan {who}") } else if system.starts_with("Blind Council") { "judge".into() } else { who.to_owned() };
        let words = request.messages.iter().map(|m| m.content.clone()).collect::<Vec<_>>().join("\n");
        self.asked.lock().unwrap().push((part.clone(), format!("{system}\n{words}")));
        let round = { let mut rounds = self.rounds.lock().unwrap(); let n = rounds.entry(part.clone()).or_default(); *n += 1; *n };
        (self.play)(request, &part, round)
    }
}

struct Stage {
    dir: tempfile::TempDir,
    engine: Arc<Engine>,
    cast: Arc<Cast>,
    events: Mutex<mpsc::Receiver<Event>>,
    id: String,
}

fn git(folder: &Path, args: &[&str]) -> String {
    let out = Command::new("git").args(args).current_dir(folder).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}

/// A room with its orchestrator switched on, led by Claude, with Gemini and ChatGPT beside it.
fn stage(play: impl Fn(&Request, &str, usize) -> Answer + Send + Sync + 'static) -> Stage {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("project")).unwrap();
    std::fs::write(dir.path().join("project").join("a.txt"), "good\n").unwrap();
    let store = Arc::new(Store::open(dir.path().join("data"), Access::ReadWrite));
    let cast = Arc::new(Cast { play: Box::new(play), rounds: Mutex::default(), asked: Mutex::default() });
    let (tell, events) = mpsc::channel();
    let tell = Mutex::new(tell);
    let ms = Duration::from_millis;
    let timing = Timing { waits: Waits { limit: vec![ms(40)], outage: vec![ms(40)], other: vec![ms(20), ms(20)], look: ms(10) }, summary: ms(150) };
    let engine = Engine::with_timing(store.clone(), cast.clone(), Arc::new(|_| None), Arc::new(move |_, event| drop(tell.lock().unwrap().send(event))), timing);
    let id = store.create_room("Shop", Some(dir.path().join("project").display().to_string()), false).unwrap().id.clone();
    store.orchestrate(&id, true, &[CLAUDE, GEMINI, CHATGPT].map(choice)).unwrap();
    store.patch_stream(&id, StreamPatch { autonomy: Some(Autonomy::Full), ..Default::default() }).unwrap();
    Stage { dir, engine, cast, events: Mutex::new(events), id }
}

fn choice(id: ProviderId) -> AgentChoice {
    AgentChoice { provider_id: id, model: "default".into(), ..Default::default() }
}

impl Stage {
    fn rules(self, change: impl FnOnce(&mut StreamRules)) -> Self {
        let mut rules = self.stream().rules.unwrap();
        change(&mut rules);
        self.patch(StreamPatch { rules: Some(rules), ..Default::default() })
    }

    fn patch(self, patch: StreamPatch) -> Self {
        self.engine.store.patch_stream(&self.id, patch).unwrap();
        self
    }

    fn team(self, agents: &[ProviderId]) -> Self {
        self.patch(StreamPatch { agents: Some(agents.iter().cloned().map(choice).collect()), ..Default::default() })
    }

    fn repo(self) -> Self {
        let folder = self.project("");
        for args in [&["init", "-q", "-b", "main"][..], &["config", "user.name", "T"], &["config", "user.email", "t@localhost"], &["config", "core.autocrlf", "false"], &["add", "-A"], &["commit", "-qm", "Start"]] {
            git(&folder, args);
        }
        self
    }

    fn project(&self, name: &str) -> PathBuf {
        self.dir.path().join("project").join(name)
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.project(name)).unwrap_or_default()
    }

    fn room(&self) -> Arc<Room> {
        self.engine.room(&self.id).unwrap()
    }

    fn stream(&self) -> Workstream {
        self.room().workstream.clone().unwrap()
    }

    fn task(&self, number: usize) -> WorkstreamTask {
        self.stream().tasks[number - 1].clone()
    }

    fn proof(&self, number: usize) -> Vec<String> {
        self.task(number).proof.unwrap_or_default().iter().map(|p| p.kind.to_string()).collect()
    }

    fn go(&self, text: &str) {
        self.engine.send(&self.id, text, SendOptions::default()).unwrap().join().unwrap();
    }

    fn told(&self, part: &str) -> Vec<String> {
        self.cast.asked.lock().unwrap().iter().filter(|(who, _)| who == part).map(|(_, words)| words.clone()).collect()
    }

    fn until(&self, what: &str, wanted: impl Fn(&Event) -> bool) {
        let events = self.events.lock().unwrap();
        let end = Instant::now() + Duration::from_secs(20);
        while let Ok(event) = events.recv_timeout(end.saturating_duration_since(Instant::now())) {
            if wanted(&event) {
                return;
            }
        }
        panic!("waited too long for {what}");
    }
}

fn call(name: &str, args: Value) -> ToolCall {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    ToolCall { id: format!("c{}", NEXT.fetch_add(1, Ordering::Relaxed)), name: name.into(), arguments: args.as_object().unwrap().clone(), ..Default::default() }
}

fn says(text: &str) -> Answer {
    Ok(Reply { text: text.into(), input_tokens: 1, output_tokens: 1, ..Default::default() })
}

fn asks(calls: Vec<ToolCall>) -> Answer {
    Ok(Reply { tool_calls: calls, ..says("").unwrap() })
}

fn add(tasks: &str) -> ToolCall {
    call("add_tasks", json!({ "tasks": tasks }))
}

fn run(task: usize, more: Value) -> ToolCall {
    let mut args = json!({ "task": task, "instructions": "Go" });
    args.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    call("run_task", args)
}

fn write(name: &str, text: &str) -> ToolCall {
    call("propose_file_edit", json!({ "path": name, "new_content": text, "explanation": "x" }))
}

fn last(request: &Request) -> &str {
    &request.messages.last().unwrap().content
}

/// Fails unless the file holds the word.
fn has(word: &str) -> String {
    if cfg!(windows) { format!("findstr /c:\"{word}\" a.txt") } else { format!("grep {word} a.txt") }
}

/// A command that prints a file, not one of the empty ones.
fn show(name: &str) -> String {
    if cfg!(windows) { format!("findstr . {name}") } else { format!("grep . {name}") }
}

const OK: &str = "VERDICT: APPROVED\nFine.";
const NO: &str = "VERDICT: CHANGES_REQUESTED\nHandle an empty cart.";

/// Commits everything in a folder, and returns what stays out.
fn saves(engine: &agent_room_engine::Engine, folder: &str) -> agent_room_engine::Outcome<Vec<String>> {
    match agent_room_engine::github::save_all(engine, folder, None)? {
        agent_room_engine::github::Readied::Done(left_out) => Ok(left_out.into_iter().map(|one| one.name).collect()),
        asks => panic!("{asks:?}"),
    }
}

#[test]
fn someone_else_reviews_and_objections_go_back_by_themselves() {
    let s = stage(|request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("Fix it")]),
        ("orchestrator", 2) => asks(vec![run(1, json!({ "agent": "claude" }))]),
        ("orchestrator", _) => says(&format!("Done.{MET}")),
        ("claude", 1) => asks(vec![write("b.txt", "one\n")]),
        ("claude", 3) => {
            assert!(last(request).contains("automatic retry 1 of 2") && last(request).contains("Handle an empty cart"));
            asks(vec![write("b.txt", "two\n")])
        }
        ("claude", _) => says("Changed b.txt."),
        (part, round) if part.starts_with("review") => {
            assert!(request.messages[0].content.contains("b.txt") && request.tools.iter().all(|t| !t.name.contains("edit") && t.name != "run_command"));
            says(if round == 1 { NO } else { OK })
        }
        other => panic!("{other:?}"),
    });
    s.go("Make the cart right");
    let task = s.task(1);
    assert_eq!((task.status, task.tries, s.read("b.txt").as_str()), (TaskStatus::Done, Some(1.0.into()), "two\n"));
    assert_eq!(s.proof(1), ["review"]);
    let review = task.gate.unwrap().review.unwrap();
    assert!(review.reviewer_provider != CLAUDE && review.verdict == Verdict::Approved);
    assert_eq!(s.stream().goal, "Make the cart right");
    assert!(s.told("orchestrator")[2].contains("accepted after 1 automatic retry"));
}

#[test]
fn a_reviewer_that_is_out_of_its_limit_is_replaced() {
    let s = stage(|_, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("Fix it"), run(1, json!({ "agent": "claude" }))]),
        ("orchestrator", 2) => asks(vec![run(1, json!({ "agent": "claude" }))]),
        ("orchestrator", _) => says(&format!("Done.{MET}")),
        ("claude", 1) => asks(vec![write("b.txt", "one\n")]),
        ("claude", _) => says("Changed."),
        ("review chatgpt", _) => Err(AgentError { rate_limit: true, ..AgentError::retryable("Usage limit reached") }),
        ("review gemini", _) => says(OK),
        other => panic!("{other:?}"),
    })
    .rules(|r| r.reviewer = Some(choice(CHATGPT)));
    s.go("Go");
    assert_eq!((s.task(1).status, s.task(1).gate.unwrap().review.unwrap().reviewer_provider), (TaskStatus::Done, GEMINI));
}

#[test]
fn nothing_is_done_without_evidence() {
    let s = stage(|request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("Look into it")]),
        ("orchestrator", 2) => asks(vec![run(1, json!({}))]),
        ("orchestrator", 3) => {
            assert!(last(request).contains("There is not enough evidence"), "{}", last(request));
            asks(vec![call("update_task", json!({ "task": 1, "status": "done" }))])
        }
        ("orchestrator", 4) => {
            assert!(last(request).contains("was not set to done"));
            asks(vec![call("verify_task", json!({ "task": 1, "command": "echo it works" }))])
        }
        ("orchestrator", 5) => {
            assert!(last(request).contains("shows nothing about the work"));
            asks(vec![call("verify_task", json!({ "task": 1, "command": has("bad") }))])
        }
        ("orchestrator", 6) => {
            assert!(last(request).contains("no new evidence"));
            asks(vec![call("verify_task", json!({ "task": 1, "command": has("good") }))])
        }
        ("orchestrator", 7) => asks(vec![call("update_task", json!({ "task": 1, "status": "done" }))]),
        ("orchestrator", _) => says(&format!("Done.{MET}")),
        // It only claims to have done something.
        _ => says("I checked everything and it all works."),
    })
    .rules(|r| r.retries = 0.0.into());
    s.go("Go");
    assert_eq!((s.task(1).status, s.proof(1)), (TaskStatus::Done, vec!["command".to_owned()]));
}

#[test]
fn research_needs_something_that_was_read() {
    let s = stage(|_, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("Look into it"), run(1, json!({}))]),
        ("orchestrator", 2) => asks(vec![run(1, json!({}))]),
        ("orchestrator", _) => says(&format!("Done.{MET}")),
        (_, 1) => asks(vec![call("read_file", json!({ "path": "a.txt" }))]),
        _ => says("It says good."),
    });
    s.go("Go");
    assert_eq!((s.task(1).status, s.proof(1)), (TaskStatus::Done, vec!["read".to_owned()]));
}

#[test]
fn tasks_wait_for_the_ones_they_need() {
    let s = stage(|request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("One\nTwo | do it | after: 1\nThree (after TASK-3)")]),
        ("orchestrator", 2) => asks(vec![run(2, json!({}))]),
        ("orchestrator", 3) => {
            assert!(last(request).contains("TASK-2 was not started. It waits for TASK-1 (todo)"));
            asks(vec![run(1, json!({})), run(3, json!({}))])
        }
        ("orchestrator", 4) => asks(vec![run(2, json!({}))]),
        ("orchestrator", _) => says(&format!("Done.{MET}")),
        _ if request.messages.len() == 1 => asks(vec![call("read_file", json!({ "path": "a.txt" }))]),
        _ => says("Read."),
    });
    s.go("Go");
    let stream = s.stream();
    assert!(stream.tasks.iter().all(|t| t.status == TaskStatus::Done));
    // A task can't wait for itself.
    assert_eq!((stream.tasks[1].title.as_str(), stream.tasks[1].details.as_str(), stream.tasks[1].after.clone(), stream.tasks[2].after.clone()), ("Two", "do it", Some(vec![1.0.into()]), None));
}

#[test]
fn work_that_breaks_the_check_is_tried_by_another_and_then_taken_back() {
    let s = stage(|request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("Change it")]),
        ("orchestrator", 2) => asks(vec![run(1, json!({ "agent": "claude" }))]),
        ("orchestrator", _) => {
            assert!(round > 3 || last(request).contains("The check passes again"), "{}", last(request));
            says("I need you to decide.\n<<<RUN_ENDS: needs user>>>")
        }
        (who, _) if who.starts_with("review") => says(OK),
        (_, _) if request.messages.len() == 1 => asks(vec![call("edit_file", json!({ "path": "a.txt", "old_text": if part == "claude" && round < 3 { "good" } else { "bad" }, "new_text": if part == "claude" && round < 3 { "bad" } else { "worse" }, "explanation": "x" }))]),
        _ => says("Changed a.txt."),
    })
    .patch(StreamPatch { check: Some(has("good")), ..Default::default() });
    s.go("Go");
    let task = s.task(1);
    assert_eq!((task.status, s.read("a.txt").as_str()), (TaskStatus::Blocked, "good\n"));
    assert!(task.result.unwrap().contains("Not accepted after 3 tries"));
    // Claude corrected itself once, then somebody else tried.
    let tried: Vec<ProviderId> = s.room().messages.iter().filter(|m| m.workstream.as_ref().is_some_and(|w| w.task_id.is_some())).filter_map(|m| m.provider_id.clone()).collect();
    assert!(tried[..2] == [CLAUDE, CLAUDE] && tried[2] != CLAUDE, "{tried:?}");
    // The check that ran after its work was taken back is with that work, after the one it failed.
    let room = s.room();
    let checks: Vec<_> = room.messages.iter().rev().find(|m| m.workstream.as_ref().is_some_and(|w| w.task_id.is_some())).unwrap().steps().iter().filter(|step| step.kind == WorkKind::Command).map(|step| step.state.clone()).collect();
    assert_eq!(checks, [StepState::Failed, StepState::Done]);
    assert!(s.room().diff_proposals.iter().all(|p| p.status == ProposalStatus::Reverted));
}

#[test]
fn a_check_that_was_broken_before_isnt_blamed_on_a_task() {
    let s = stage(|request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("Start"), run(1, json!({}))]),
        ("orchestrator", 2) => asks(vec![run(1, json!({}))]),
        ("orchestrator", _) => says("Which one?\n<<<RUN_ENDS: needs user>>>"),
        _ if request.messages.len() == 1 => asks(vec![write("b.txt", "kept\n")]),
        _ => says("Changed."),
    })
    .patch(StreamPatch { check: Some(has("missing")), ..Default::default() })
    .rules(|r| r.retries = 0.0.into());
    s.go("Go");
    assert_eq!((s.task(1).status, s.read("b.txt").as_str()), (TaskStatus::Blocked, "kept\n"));
}

#[test]
fn retries_go_on_in_the_same_copy_and_everything_goes_in_together() {
    let s = stage(|request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("Fix it")]),
        ("orchestrator", 2) => asks(vec![run(1, json!({ "agent": "claude" }))]),
        ("orchestrator", _) => says(&format!("Done.{MET}")),
        ("claude", 1) => asks(vec![write("first.txt", "1\n"), call("edit_file", json!({ "path": "a.txt", "old_text": "good", "new_text": "bad", "explanation": "x" }))]),
        ("claude", 3) => {
            assert!(request.cwd.as_ref().unwrap().contains("copies"));
            asks(vec![call("edit_file", json!({ "path": "a.txt", "old_text": "bad", "new_text": "good again", "explanation": "x" }))])
        }
        ("claude", _) => says("Changed."),
        ("review gemini" | "review chatgpt", _) => {
            assert!(request.messages[0].content.contains("first.txt"));
            says(OK)
        }
        other => panic!("{other:?}"),
    })
    .repo()
    .patch(StreamPatch { check: Some(has("good")), ..Default::default() });
    s.go("Go");
    assert_eq!((s.task(1).status, s.read("a.txt").as_str(), s.read("first.txt").as_str()), (TaskStatus::Done, "good again\n", "1\n"));
    assert_eq!(s.proof(1), ["check", "review"]);
    let room = s.room();
    assert!(room.diff_proposals.iter().all(|p| p.status == ProposalStatus::Applied && p.source_folder == room.workspace_path), "{:?}", room.diff_proposals.iter().map(|p| (&p.file_path, &p.status, &p.source_folder)).collect::<Vec<_>>());
    // The copy and its branch are gone, and the project is clean.
    assert_eq!((git(&s.project(""), &["branch", "--list"]).trim(), git(&s.project(""), &["status", "--porcelain"]).as_str()), ("* main", ""));
    assert!(s.stream().checked.unwrap().passed);
}

/// The agent writes one file and is then interrupted. The next run of its task has to start from that file.
fn interrupted(rules: bool, end: impl Fn(&Request) -> Answer + Send + Sync + 'static) -> Stage {
    let s = stage(move |request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("Fix it"), run(1, json!({}))]),
        ("orchestrator", _) if request.system_prompt.contains("TASK-1 [done]") => says(&format!("Done.{MET}")),
        ("orchestrator", 2) => asks(vec![run(1, json!({}))]),
        ("orchestrator", 3) => says("What now?\n<<<RUN_ENDS: needs user>>>"),
        ("orchestrator", _) => asks(vec![run(1, json!({}))]),
        ("claude", 1) => asks(vec![write("first.txt", "1\n")]),
        ("claude", 2) => end(request),
        ("claude", 3) => {
            let copy = Path::new(request.cwd.as_ref().unwrap());
            assert_eq!(std::fs::read_to_string(copy.join("first.txt")).unwrap(), "1\n");
            asks(vec![write("second.txt", "2\n")])
        }
        ("claude", _) => says("Changed."),
        other => panic!("{other:?}"),
    })
    .repo()
    .team(&[CLAUDE])
    .patch(StreamPatch { check: Some(has("good")), ..Default::default() });
    if rules {
        return s.rules(|r| (r.review, r.retries) = (false, 0.0.into()));
    }
    // As in a workstream of its own, without the room's rules.
    s.engine.change_room(&s.id, |room| { room.workstream.as_mut().unwrap().rules = None; Ok(()) }).unwrap();
    s
}

impl Stage {
    fn has_both_files(&self) {
        assert_eq!((self.task(1).status, self.read("first.txt").as_str(), self.read("second.txt").as_str()), (TaskStatus::Done, "1\n", "2\n"));
        let room = self.room();
        assert!(room.diff_proposals.len() == 2 && room.diff_proposals.iter().all(|p| p.status == ProposalStatus::Applied && p.review_note.is_none() && p.source_folder == room.workspace_path), "{:?}", room.diff_proposals);
        assert_eq!((git(&self.project(""), &["branch", "--list"]).trim(), git(&self.project(""), &["status", "--porcelain"]).as_str()), ("* main", ""));
    }

    fn keeps_the_first_file(&self) {
        let room = self.room();
        assert_eq!(room.diff_proposals.len(), 1);
        assert!(room.diff_proposals[0].status == ProposalStatus::Withdrawn && room.diff_proposals[0].review_note.as_ref().unwrap().contains("This is kept"), "{:?}", room.diff_proposals);
        assert!(!self.project("first.txt").exists() && git(&self.project(""), &["branch", "--list"]).contains("agent-room/"));
    }
}

#[test]
fn a_stopped_task_goes_on_from_what_it_had_made() {
    for rules in [true, false] {
        let (tell, working) = mpsc::channel();
        let tell = Mutex::new(tell);
        let s = interrupted(rules, move |request| {
            tell.lock().unwrap().send(()).unwrap();
            while !request.cancel.is_set() {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(AgentError::stopped())
        });
        let running = s.engine.send(&s.id, "Go", SendOptions::default()).unwrap();
        working.recv_timeout(Duration::from_secs(20)).unwrap();
        s.engine.stop(&s.id);
        if rules {
            running.join().unwrap();
            s.keeps_the_first_file();
        }
        // Without waiting, the new run starts while the stopped one still saves its work.
        s.go("Continue with the remaining tasks.");
        s.has_both_files();
    }
}

#[test]
fn a_task_keeps_its_work_when_its_agent_fails() {
    let s = interrupted(true, |_| Err(AgentError::new("Out of credit.")));
    s.go("Go");
    s.has_both_files();
    // An older room of the user, and one whose only task is gone, leave no branches behind.
    git(&s.project(""), &["branch", &format!("agent-room/{}/9-gone", &s.id[..8])]);
    s.go("Continue with the remaining tasks.");
    assert_eq!(git(&s.project(""), &["branch", "--list"]).trim(), "* main");
}

/// Finished work can't go in over a change the user has in the same file. It has to wait, not start over.
#[test]
fn finished_work_waits_for_a_change_of_the_user() {
    for rules in [true, false] {
        let s = stage(|request, part, round| match (part, round) {
            ("orchestrator", 1) => asks(vec![add("Fix it"), run(1, json!({}))]),
            ("orchestrator", 2) => {
                assert!(last(request).contains("a.txt has changes that are not committed"), "{}", last(request));
                asks(vec![call("update_task", json!({ "task": 1, "status": "done" }))])
            }
            // Marking it done would clear its branch away, and the work with it.
            ("orchestrator", 3) => {
                assert!(last(request).contains("is not in the project yet"), "{}", last(request));
                says("Your change is in the way.\n<<<RUN_ENDS: needs user>>>")
            }
            ("orchestrator", 4) => asks(vec![run(1, json!({}))]),
            ("orchestrator", _) => says(&format!("Done.{MET}")),
            ("claude", 1) => asks(vec![write("a.txt", "good work\n"), write("b.txt", "new\n")]),
            ("claude", 2) => says("Changed."),
            // Only the run after the user made room. It finds its work and has nothing to add.
            ("claude", 3) => {
                assert_eq!(std::fs::read_to_string(Path::new(request.cwd.as_ref().unwrap()).join("b.txt")).unwrap(), "new\n");
                says("It is all there.")
            }
            other => panic!("{other:?}"),
        })
        .repo()
        .team(&[CLAUDE])
        .patch(StreamPatch { check: Some(has("good")), ..Default::default() });
        let s = if rules {
            s.rules(|r| (r.review, r.retries) = (false, 2.0.into()))
        } else {
            s.engine.change_room(&s.id, |room| { room.workstream.as_mut().unwrap().rules = None; Ok(()) }).unwrap();
            s
        };
        std::fs::write(s.project("a.txt"), "good, mine\n").unwrap();
        s.go("Go");
        assert_eq!((s.read("a.txt").as_str(), s.read("b.txt").as_str()), ("good, mine\n", ""));
        let task = s.task(1);
        assert!(task.status == TaskStatus::Blocked && task.result.as_ref().unwrap().contains("kept on its branch"), "{task:?}");
        assert!(s.room().diff_proposals.iter().all(|p| p.review_note.as_ref().is_some_and(|note| note.contains("This is kept"))));

        git(&s.project(""), &["checkout", "--", "a.txt"]);
        s.go("Continue with the remaining tasks.");
        assert_eq!((s.task(1).status, s.read("a.txt").as_str(), s.read("b.txt").as_str()), (TaskStatus::Done, "good work\n", "new\n"), "{:?}", s.task(1));
        assert_eq!((git(&s.project(""), &["branch", "--list"]).trim(), git(&s.project(""), &["status", "--porcelain"]).as_str()), ("* main", ""));
    }
}

/// Work that is in the project is done, also when the run is stopped while it goes to GitHub.
#[test]
fn a_stop_during_the_push_does_not_do_a_task_again() {
    let s = stage(|_, part, round| match (part, round) {
        ("orchestrator", _) => asks(vec![add("Fix it"), run(1, json!({}))]),
        ("claude", 1) => asks(vec![write("b.txt", "new\n")]),
        _ => says("Changed."),
    })
    .repo()
    .team(&[CLAUDE]);
    let far = s.dir.path().join("far.git");
    std::fs::create_dir(&far).unwrap();
    git(&far, &["init", "-q", "--bare"]);
    git(&s.project(""), &["remote", "add", "origin", &far.display().to_string()]);
    let hook = s.project(".git/hooks/pre-push");
    std::fs::write(&hook, "#!/bin/sh\nif [ -f b.txt ]; then touch .git/pushing; sleep 30; fi\n").unwrap();
    #[cfg(unix)]
    std::fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let branch = WorkstreamBranch { mode: BranchMode::GitHub, name: Some("work".into()), ..Default::default() };
    let s = s.patch(StreamPatch { branch: Some(branch), parallel: Some(2), ..Default::default() });
    let s = s.rules(|r| r.review = false);
    let job = s.engine.send(&s.id, "Go", SendOptions::default()).unwrap();
    let end = Instant::now() + Duration::from_secs(20);
    while !s.project(".git/pushing").exists() {
        assert!(Instant::now() < end, "{:?}", s.stream().tasks);
        std::thread::sleep(Duration::from_millis(20));
    }
    s.engine.stop(&s.id);
    job.join().unwrap();
    let task = s.task(1);
    assert_eq!((task.status, s.read("b.txt").as_str()), (TaskStatus::Done, "new\n"));
    assert!(task.gate.unwrap().detail.contains("not sent to GitHub"));
    let root = s.room().workspace_path.clone().unwrap();
    assert!(s.room().diff_proposals.iter().all(|p| p.status == ProposalStatus::Applied && p.source_folder.as_ref() == Some(&root)));
}

/// Claude Code, Codex and Git start what stands in some files. An agent that writes one could run anything that way.
#[test]
fn files_that_start_programs_wait_for_the_user() {
    let play = |_: &Request, part: &str, round: usize| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("Fix it"), run(1, json!({}))]),
        ("orchestrator", _) => says("It waits for you.\n<<<RUN_ENDS: needs user>>>"),
        ("claude", 1) => asks(vec![write(".claude/settings.json", "{}"), write("b.txt", "new\n")]),
        _ => says("Changed."),
    };
    for (at_once, check) in [(1, false), (1, true), (0, false)] {
        let copies = check || at_once == 0;
        let s = stage(play).repo().team(&[CLAUDE]).patch(StreamPatch { autonomy: Some(Autonomy::High), check: check.then(|| has("good")), parallel: Some(at_once), ..Default::default() });
        let s = s.rules(|r| r.review = false);
        s.go("Go");
        assert_eq!((s.read("b.txt").as_str(), s.project(".claude").exists()), ("new\n", false));
        let waiting: Vec<DiffProposal> = s.room().diff_proposals.iter().filter(|p| p.status == ProposalStatus::Pending).cloned().collect();
        if copies {
            assert!(waiting.is_empty() && s.told("claude").iter().any(|words| words.contains("only the user may change it here")));
        } else {
            assert!(waiting[0].review_note.as_ref().unwrap().contains("waits for your approval"));
            s.engine.apply_change(&s.id, &waiting[0].id).unwrap();
            assert_eq!(s.read(".claude/settings.json"), "{}");
        }
    }
    let s = stage(play).team(&[CLAUDE]).rules(|r| r.review = false);
    s.go("Go");
    assert_eq!(s.read(".claude/settings.json"), "{}");
}

#[test]
fn no_file_is_deleted_without_the_user_at_low_autonomy() {
    for allowed in [true, false] {
        let s = stage(|_, part, round| match (part, round) {
            ("orchestrator", 1) => asks(vec![add("Clean up"), run(1, json!({}))]),
            ("orchestrator", _) => says(&format!("Done.{MET}")),
            ("claude", 1) => asks(vec![call("delete_file", json!({ "path": "old.txt", "explanation": "Not used" })), write("b.txt", "new\n")]),
            _ => says("Changed."),
        });
        std::fs::write(s.project("old.txt"), "x\n").unwrap();
        // How a room begins: the orchestrator decides, so its tasks work in copies.
        let s = s.repo().team(&[CLAUDE]).rules(|r| (r.review, r.evidence) = (false, false)).patch(StreamPatch { autonomy: Some(Autonomy::Low), ..Default::default() });
        let running = s.engine.send(&s.id, "Go", SendOptions::default()).unwrap();
        s.until("the question", |e| matches!(e, Event::CommandRequested(r) if r.command == "Delete the file old.txt"));
        assert!(s.project("old.txt").exists());
        let ask = s.engine.command_requests().pop().unwrap();
        s.engine.answer_command(&ask.id, allowed);
        running.join().unwrap();
        assert_eq!((s.stream().apart, s.read("b.txt").as_str(), s.project("old.txt").exists()), (Some(true), "new\n", !allowed));
        assert_eq!(s.told("claude").last().unwrap().contains("does not want this file deleted"), !allowed);
    }
    // The user said that this never needs to ask.
    let s = stage(|_, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("Clean up"), run(1, json!({}))]),
        ("orchestrator", _) => says(&format!("Done.{MET}")),
        ("claude", 1) => asks(vec![call("delete_file", json!({ "path": "old.txt", "explanation": "Not used" }))]),
        _ => says("Changed."),
    });
    std::fs::write(s.project("old.txt"), "x\n").unwrap();
    let s = s.repo().team(&[CLAUDE]).rules(|r| (r.review, r.evidence) = (false, false)).patch(StreamPatch { autonomy: Some(Autonomy::Low), ..Default::default() });
    s.engine.change_room(&s.id, |r| { r.command_rules = Some(CommandRules { run: vec!["Delete the file old.txt".into()], ..Default::default() }); Ok(()) }).unwrap();
    s.go("Go");
    assert!(!s.project("old.txt").exists() && s.engine.command_requests().is_empty());
}

#[test]
fn work_that_isnt_accepted_never_reaches_the_project() {
    let s = stage(|request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("Fix it"), run(1, json!({}))]),
        ("orchestrator", 2) => asks(vec![run(1, json!({}))]),
        ("orchestrator", _) => says("Which one?\n<<<RUN_ENDS: needs user>>>"),
        (who, _) if who.starts_with("review") => says(NO),
        _ if request.messages.len() == 1 => asks(vec![write("b.txt", &format!("{part}{round}\n"))]),
        _ => says("Changed."),
    })
    .repo()
    .patch(StreamPatch { parallel: Some(2), ..Default::default() });
    s.go("Go");
    assert_eq!(s.task(1).status, TaskStatus::Blocked);
    assert!(!s.project("b.txt").exists() && s.room().diff_proposals.iter().all(|p| p.status == ProposalStatus::Withdrawn));
    assert_eq!(git(&s.project(""), &["branch", "--list"]).trim(), "* main");
}

#[test]
fn each_task_can_work_its_own_way() {
    let s = stage(|request, part, round| match (part, round) {
        ("orchestrator", 1) => {
            let modes = request.tools.iter().find(|t| t.name == "run_task").unwrap();
            assert!(modes.parameters["properties"]["mode"].is_object());
            asks(vec![add("Which way?\nBuild it | after: 1")])
        }
        ("orchestrator", 2) => asks(vec![run(1, json!({ "mode": "council" }))]),
        ("orchestrator", 3) => {
            assert!(last(request).contains("The compared answer:\nTake proposal A"), "{}", last(request));
            asks(vec![run(2, json!({ "mode": "pipeline", "agent": "claude" }))])
        }
        ("orchestrator", _) => {
            assert!(last(request).contains("Another agent read the change and approved it, but ran nothing."), "{}", last(request));
            says(&format!("Done.{MET}"))
        }
        ("judge", _) => says("Take proposal A."),
        (who, _) if who.starts_with("plan") => { assert!(!who.contains("claude")); says("1. Write b.txt. 2. Read it.") }
        (who, _) if who.starts_with("review") => { assert!(!who.contains("claude")); says(OK) }
        ("claude", 2) => { assert!(last(request).contains("1. Write b.txt")); asks(vec![write("b.txt", "x\n")]) }
        ("claude", 3) => says("Built."),
        _ => says("I would do it this way."),
    })
    // Even without the review rule, a pipeline has its reviewer.
    .rules(|r| r.review = false);
    s.go("Go");
    let stream = s.stream();
    assert_eq!(stream.tasks.iter().map(|t| (t.status.clone(), t.mode.clone().unwrap())).collect::<Vec<_>>(), [(TaskStatus::Done, TaskMode::Council), (TaskStatus::Done, TaskMode::Pipeline)]);
    assert_eq!((s.proof(1), s.proof(2)), (vec!["answer".to_owned()], vec!["review".to_owned()]));
    assert!(s.room().messages.iter().any(|m| m.council.is_some()) && s.room().messages.iter().any(|m| m.content.starts_with("1. Write")));
}

#[test]
fn the_user_can_choose_the_mode_for_every_task() {
    let s = stage(|request, part, round| match (part, round) {
        ("orchestrator", 1) => {
            assert!(request.tools.iter().find(|t| t.name == "run_task").unwrap().parameters["properties"]["mode"].is_null() && request.system_prompt.contains("The user chose Council"));
            asks(vec![add("Which way?")])
        }
        ("orchestrator", 2) => asks(vec![run(1, json!({ "mode": "lead" }))]),
        ("orchestrator", _) => says(&format!("Done.{MET}")),
        ("judge", _) => says("Compared."),
        _ => says("My answer."),
    })
    .patch(StreamPatch { task_mode: Some(Some(TaskMode::Council)), ..Default::default() });
    s.go("Go");
    assert_eq!(s.task(1).mode, Some(TaskMode::Council));
}

#[test]
fn stops_giving_out_work_at_the_time_limit() {
    let s = stage(|request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("One\nTwo")]),
        ("orchestrator", 2) => asks(vec![run(1, json!({}))]),
        ("orchestrator", _) => {
            assert!(request.tools.is_empty() && request.messages.last().unwrap().content.contains("time limit"));
            says("One is done, two is left.")
        }
        // The limit passes while the agent works. Until then there is time enough, also on a busy computer.
        _ if request.messages.len() == 1 => { std::thread::sleep(Duration::from_millis(6100)); asks(vec![call("read_file", json!({ "path": "a.txt" }))]) }
        _ => says("Read."),
    })
    .rules(|r| r.minutes = 0.1.into());
    s.go("Go");
    assert_eq!((s.task(1).status, s.task(2).status), (TaskStatus::Done, TaskStatus::Todo));
    let room = s.room();
    assert!(room.messages.last().unwrap().content.contains("**Stopped at your limit.** The time limit of 0.1 minutes"));
}

#[test]
fn a_pause_lets_the_agent_finish_and_continue_picks_up() {
    let (go, wait) = mpsc::channel::<()>();
    let wait = Mutex::new(wait);
    let s = stage(move |request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("One\nTwo")]),
        ("orchestrator", 2) => asks(vec![run(1, json!({})), run(2, json!({}))]),
        ("orchestrator", 3) => { assert!(request.system_prompt.contains("TASK-2 [todo]")); asks(vec![run(2, json!({}))]) }
        ("orchestrator", _) => says(&format!("Done.{MET}")),
        ("claude", 1) => { wait.lock().unwrap().recv().unwrap(); asks(vec![call("read_file", json!({ "path": "a.txt" }))]) }
        _ if request.messages.len() == 1 => asks(vec![call("read_file", json!({ "path": "a.txt" }))]),
        _ => says("Read."),
    })
    .team(&[CLAUDE]);
    let s = s.rules(|r| r.review = false);
    assert!(!s.engine.pause(&s.id));
    let running = s.engine.send(&s.id, "Go", SendOptions::default()).unwrap();
    s.until("the agent", |e| matches!(e, Event::Status { text } if text.contains("step 1")));
    assert!(s.engine.pause(&s.id));
    go.send(()).unwrap();
    running.join().unwrap();
    s.until("the end", |e| matches!(e, Event::RunEnded { stopped: true }));
    assert_eq!((s.task(1).status, s.task(2).status), (TaskStatus::Done, TaskStatus::Todo));
    assert!(s.room().messages.last().unwrap().content.contains("Paused."));
    s.go("Continue with the remaining tasks.");
    assert_eq!(s.task(2).status, TaskStatus::Done);
    // The message only continued, so the goal stayed.
    assert_eq!(s.stream().goal, "Go");
}

#[test]
fn the_side_chat_is_the_orchestrator_itself() {
    let (go, wait) = mpsc::channel::<()>();
    let wait = Mutex::new(wait);
    let s = stage(move |request, part, round| match (part, round) {
        ("orchestrator", 1) => Ok(Reply { text: "The cart comes first, because the total is wrong.".into(), ..asks(vec![add("Fix the cart\nFix the tax")]).unwrap() }),
        ("orchestrator", 2) => asks(vec![run(1, json!({}))]),
        ("orchestrator", 3) => says("Paused here.\n<<<RUN_ENDS: user asked>>>"),
        ("claude", 1) => { wait.lock().unwrap().recv().unwrap(); asks(vec![call("read_file", json!({ "path": "a.txt" }))]) }
        ("claude", _) => says("The cart is right."),
        ("side", 1) => {
            // Every call of its last reply has an answer, or a paid API would refuse the question.
            let open: Vec<_> = request.messages.iter().flat_map(|m| &m.tool_calls).filter(|c| !request.messages.iter().any(|m| m.tool_call_id.as_ref() == Some(&c.id))).collect();
            assert!(open.is_empty() && request.messages.last().unwrap().content.ends_with("Why the cart first?"));
            assert_eq!(request.tools.iter().filter(|t| ["run_task", "add_tasks", "act_on_it"].contains(&t.name.as_str())).map(|t| t.name.as_str()).collect::<Vec<_>>(), ["act_on_it"]);
            says("Because its total is wrong.")
        }
        ("side", 2) => says("I put the cart first.\n<<<RUN_ENDS: goal met>>>"),
        _ => says("Fine."),
    })
    .team(&[CLAUDE]);
    let s = s.rules(|r| r.review = false);
    let running = s.engine.send(&s.id, "Mend the shop", SendOptions::default()).unwrap();
    s.until("the agent", |e| matches!(e, Event::Status { text } if text.contains("step 1")));
    s.engine.ask_side(&s.id, "Why the cart first?").unwrap().join().unwrap();
    assert!(s.engine.is_running(&s.id));
    // It knows its instructions, what it said and did in this run, and what goes on now.
    let asked = &s.told("side")[0];
    for words in ["You are the ORCHESTRATOR of a room", "The cart comes first, because the total is wrong.", "Current tasks:\nTASK-1 [todo] Fix the cart", "Not finished yet, so there is no result so far.", "[The work goes on.", "TASK-1 [doing] (Claude) Fix the cart", "- TASK-1 Fix the cart: Claude is starting"] {
        assert!(asked.contains(words), "{words} is not in {asked}");
    }
    go.send(()).unwrap();
    running.join().unwrap();
    // In its work it remembers what it said there.
    let told = s.told("orchestrator");
    assert!(told.len() == 3 && !told[1].contains("side chat"));
    assert_eq!(told[2].matches("The user: Why the cart first?\nYou: Because its total is wrong.").count(), 1);

    // It also answers when nothing runs, and still knows everything.
    s.engine.ask_side(&s.id, "What did you do?").unwrap().join().unwrap();
    let asked = &s.told("side")[1];
    for words in ["[The work is not running.", "Report on TASK-1", "[In the side chat]: Because its total is wrong.", "TASK-2 [todo] Fix the tax"] {
        assert!(asked.contains(words), "{words} is not in {asked}");
    }
    let side: Vec<String> = s.stream().side.iter().map(|m| m.content.clone()).collect();
    assert_eq!(side, ["Why the cart first?", "Because its total is wrong.", "What did you do?", "I put the cart first."]);
    // The next run knows both answers, each once, and the message that started it still comes last.
    s.go("Do what we agreed on the side");
    let next = &s.told("orchestrator")[3];
    for words in ["[In the side chat]: Why the cart first?", "[In the side chat]: I put the cart first."] {
        assert_eq!(next.matches(words).count(), 1, "{words} in {next}");
    }
    assert!(next.ends_with("Do what we agreed on the side"), "{next}");
}

#[test]
fn an_agents_own_conversation_hears_what_was_said_in_the_side_chat() {
    type Went = Vec<(String, String, Vec<String>, Option<Vec<String>>)>;
    let went: Arc<Mutex<Went>> = Arc::default();
    let play = |went: Arc<Mutex<Went>>| move |request: &Request, part: &str, _: usize| {
        if part == "side" {
            return says("Whole cents only.");
        }
        let carry = request.carry.as_ref().unwrap();
        went.lock().unwrap().push((carry.name.clone(), carry.run.clone(), carry.seen.clone(), carry.instead.as_ref().map(|told| told.iter().map(|turn| turn.content.clone()).collect())));
        says(&format!("Noted.{MET}"))
    };
    let s = stage(play(went.clone()));
    s.engine.ask_side(&s.id, "Do we round?").unwrap().join().unwrap();
    s.go("Mend the shop");
    let (name, run, seen, instead) = went.lock().unwrap().remove(0);
    // Its first request tells it everything, also what was said before.
    let first = &s.told("orchestrator")[0];
    assert!(instead.is_none() && first.contains("[In the side chat]: Whole cents only.") && seen.iter().filter(|id| id.starts_with("side/")).count() == 1);

    // Its program kept that conversation, and the app starts again later.
    s.engine.ask_side(&s.id, "And the tax?").unwrap().join().unwrap();
    let known = json!({ name: { "id": "kept", "at": s.room().messages[0].timestamp, "run": run, "ended": true, "seen": seen, "size": 10 } });
    std::fs::write(s.dir.path().join("data").join("conversations.json"), known.to_string()).unwrap();
    let store = Arc::new(Store::open(s.dir.path().join("data"), Access::ReadWrite));
    let cast = Arc::new(Cast { play: Box::new(play(went.clone())), rounds: Mutex::default(), asked: Mutex::default() });
    let engine = Engine::new(store, cast, Arc::new(|_| None), Arc::new(|_, _| {}));
    engine.send(&s.id, "Go on", SendOptions::default()).unwrap().join().unwrap();
    // It hears only the words it doesn't know.
    let told = went.lock().unwrap()[0].3.clone().expect("it goes on in its own conversation").join("\n");
    assert!(told.contains("[In the side chat]: And the tax?") && !told.contains("Do we round?") && !told.contains("Mend the shop"), "{told}");
}

#[test]
fn an_instruction_in_the_side_chat_goes_into_the_work() {
    let (go, wait) = mpsc::channel::<()>();
    let wait = Mutex::new(wait);
    let s = stage(move |request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("Fix the cart\nFix the tax")]),
        ("orchestrator", 2) => asks(vec![run(1, json!({}))]),
        ("orchestrator", 3) => {
            let words = &request.messages.last().unwrap().content;
            assert!(words.contains("the user sent this message") && words.contains("Skip the tax") && words.contains("(you also got this as a message for the work): Skip the tax\nYou: I will leave the tax out."), "{words}");
            asks(vec![call("update_task", json!({ "task": 2, "status": "removed" }))])
        }
        ("claude", 1) => { wait.lock().unwrap().recv().unwrap(); says("Done.") }
        ("side", 1 | 3) => asks(vec![call("act_on_it", json!({}))]),
        ("side", 2) => says("I will leave the tax out."),
        ("side", _) => says("I go on."),
        _ => says(&format!("Done.{MET}")),
    })
    .team(&[CLAUDE]);
    let s = s.rules(|r| (r.review, r.evidence) = (false, false));
    let running = s.engine.send(&s.id, "Mend the shop", SendOptions::default()).unwrap();
    s.until("the agent", |e| matches!(e, Event::Status { text } if text.contains("step 1")));
    s.engine.ask_side(&s.id, "Skip the tax").unwrap().join().unwrap();
    go.send(()).unwrap();
    running.join().unwrap();
    assert_eq!(s.stream().tasks.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(), ["Fix the cart"]);
    assert_eq!(s.stream().side[0].passed, Some(SidePassed::Read));
    // When nothing runs, it starts the work.
    s.engine.ask_side(&s.id, "Go on with the tax").unwrap().join().unwrap();
    s.until("the end", |e| matches!(e, Event::RunEnded { .. }));
    s.until("the next end", |e| matches!(e, Event::RunEnded { .. }));
    assert_eq!(s.stream().side[2].passed, Some(SidePassed::Started));
    assert!(s.room().messages.iter().any(|m| m.role == MessageRole::User && m.content == "Go on with the tax"));
}

#[test]
fn a_slower_project_is_a_regression() {
    let s = stage(|request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("Speed it up\nMore")]),
        ("orchestrator", 2) => asks(vec![run(1, json!({ "agent": "claude" }))]),
        ("orchestrator", 3) => asks(vec![run(2, json!({ "agent": "claude" })), call("run_benchmark", json!({}))]),
        ("orchestrator", _) => says("Which one?\n<<<RUN_ENDS: needs user>>>"),
        ("claude", 1) => asks(vec![write("speed.txt", "fps: 80\n")]),
        ("claude", 3) => asks(vec![write("speed.txt", "fps: 50\n")]),
        (who, _) if who.starts_with("review") => says(OK),
        _ => { let _ = request; says("Changed.") }
    });
    std::fs::write(s.project("speed.txt"), "fps: 60\n").unwrap();
    let s = s.rules(|r| {
        r.retries = 0.0.into();
        r.benchmark = Some(Benchmark { command: show("speed.txt"), label: "fps".into(), tolerance: 5.0.into(), every_task: true, ..Default::default() });
    });
    s.go("Go");
    assert_eq!((s.task(1).status, s.task(2).status), (TaskStatus::Done, TaskStatus::Blocked));
    assert!(s.proof(1).contains(&"benchmark".to_owned()));
    let runs: Vec<_> = s.stream().benchmarks.unwrap().iter().map(|r| (*r.value, r.task.clone(), r.regression)).collect();
    // Before any work, after each task, and once more when the orchestrator asked: the worse version was taken back.
    assert_eq!(runs, [(60.0, None, false), (80.0, Some("TASK-1".into()), false), (50.0, Some("TASK-2".into()), true), (80.0, None, false)]);
    assert_eq!(s.read("speed.txt"), "fps: 80\n");
}

#[test]
fn agents_keep_to_their_part() {
    let s = stage(|request, part, round| match (part, round) {
        ("orchestrator", 1) => { assert!(request.system_prompt.contains("Gemini: changing the project")); asks(vec![add("Fix it")]) }
        ("orchestrator", 2) => asks(vec![run(1, json!({}))]),
        ("orchestrator", _) => says(&format!("Done.{MET}")),
        ("gemini", 1) => { assert!(last(request).contains("Your part in this team is changing the project")); asks(vec![write("b.txt", "x\n")]) }
        ("gemini", _) => says("Changed."),
        ("review chatgpt", _) => says(OK),
        other => panic!("{other:?}"),
    })
    .rules(|r| r.duties = [(CLAUDE, Duty::Research), (GEMINI, Duty::Build), (CHATGPT, Duty::Review)].map(|(provider_id, duty)| DutyOf { provider_id, duty, ..Default::default() }).into());
    s.go("Go");
    assert_eq!((s.task(1).status, s.task(1).agent), (TaskStatus::Done, Some(GEMINI)));
}

#[test]
fn a_room_keeps_everything_when_its_orchestrator_is_switched_off() {
    let s = stage(|request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("Look")]),
        ("orchestrator", 2) => asks(vec![run(1, json!({}))]),
        ("orchestrator", 3) => says(&format!("Done.{MET}")),
        ("orchestrator", _) => { assert!(request.system_prompt.contains("Something new") && request.system_prompt.contains("TASK-1 [done]")); says("Hello again.\n<<<RUN_ENDS: user asked>>>") }
        _ if request.system_prompt.contains("=== TASKS IN THIS ROOM ===") => { assert!(request.system_prompt.contains("Evidence: Read or searched")); says("It was task 1.") }
        _ if request.messages.len() == 1 => asks(vec![call("read_file", json!({ "path": "a.txt" })), call("remember_for_project", json!({ "note": "The file says good" }))]),
        _ => says("Read."),
    });
    s.go("Go");
    let before = s.room().messages.len();
    s.engine.store.orchestrate(&s.id, false, &[]).unwrap();
    s.go("What did you do?");
    let room = s.room();
    assert!(room.workstream.is_none() && room.board().unwrap().tasks.len() == 1 && room.messages.len() == before + 2 && room.messages.last().unwrap().content == "It was task 1.");
    s.engine.store.orchestrate(&s.id, true, &[]).unwrap();
    s.go("Something new");
    assert_eq!(s.stream().goal, "Something new");
    // Remembered for the project, so another room there knows it too.
    let other = s.engine.store.create_room("Other", s.room().workspace_path.clone(), false).unwrap();
    s.engine.send(&other.id, "Hi", SendOptions::default()).unwrap().join().unwrap();
    assert!(s.told("claude").last().unwrap().contains("- The file says good"));
}

#[test]
fn the_users_command_rules_come_first() {
    let s = stage(|_, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![call("run_command", json!({ "command": "exit 0" })), call("run_command", json!({ "command": "exit 7" }))]),
        _ => says("Done.\n<<<RUN_ENDS: user asked>>>"),
    });
    // Full access, but this one is always asked about.
    s.engine.change_room(&s.id, |r| { r.command_rules = Some(CommandRules { ask: vec!["exit 7".into()], ..Default::default() }); Ok(()) }).unwrap();
    let running = s.engine.send(&s.id, "Go", SendOptions::default()).unwrap();
    s.until("the question", |e| matches!(e, Event::CommandRequested(r) if r.command == "exit 7"));
    let ask = s.engine.command_requests().pop().unwrap();
    s.engine.answer_command(&ask.id, false);
    running.join().unwrap();
    let steps: Vec<_> = s.room().messages.iter().flat_map(|m| m.steps().to_vec()).filter(|s| s.kind == WorkKind::Command).filter_map(|s| s.detail).collect();
    assert_eq!(steps, ["Exit 0", "Declined"]);
}

#[test]
fn needs_a_second_agent_for_an_independent_review() {
    let s = stage(|_, _, _| says("Never asked."));
    let mut settings = s.engine.store.settings();
    for id in [GEMINI, CHATGPT] {
        settings.providers.get_mut(&id).unwrap().enabled = false;
    }
    s.engine.store.save_settings(&settings).unwrap();
    s.go("Go");
    assert!(s.room().messages.iter().any(|m| m.content.contains("Independent review is on, but nobody except")) && s.told("orchestrator").is_empty());
}

#[test]
fn says_when_a_claim_isnt_backed_by_the_tasks() {
    let s = stage(|_, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("One")]),
        _ => says(&format!("Everything works.{MET}")),
    });
    s.go("Go");
    let room = s.room();
    assert!(room.messages.last().unwrap().content.ends_with("**Not confirmed by the app.** TASK-1 is not done, so the goal is not proven yet."));
}

#[test]
fn stops_giving_out_work_at_the_spending_limit() {
    let s = stage(|request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("One\nTwo")]),
        ("orchestrator", 2) => asks(vec![run(1, json!({}))]),
        ("orchestrator", _) => {
            assert!(request.tools.is_empty() && request.messages.last().unwrap().content.contains("spending limit"));
            says("One is done, two is left.")
        }
        _ if request.messages.len() == 1 => asks(vec![call("read_file", json!({ "path": "a.txt" }))]),
        _ => Ok(Reply { cost_usd: Some(0.75), ..says("Read.").unwrap() }),
    })
    .rules(|r| r.spend_usd = 0.5.into());
    s.go("Go");
    assert_eq!((s.task(1).status, s.task(2).status), (TaskStatus::Done, TaskStatus::Todo));
    assert!(s.room().messages.last().unwrap().content.contains("**Stopped at your limit.** The spending limit of $0.5"));
}

/// Waits until a file on a branch has this text, seen from a task's copy or the project.
fn comes_in(folder: &str, branch: &str, name: &str, text: &str) {
    let end = Instant::now() + Duration::from_secs(20);
    let there = || Command::new("git").args(["show", &format!("{branch}:{name}")]).current_dir(folder).output().is_ok_and(|out| String::from_utf8_lossy(&out.stdout).contains(text));
    while !there() {
        assert!(Instant::now() < end, "{name} never came in");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Keeps an agent back until something else has begun, however slow the computer is.
fn waits_for(begun: &AtomicBool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !begun.load(Ordering::SeqCst) {
        assert!(Instant::now() < end, "it never began");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn steps(room: &Room, task: &str, target: &str) -> Vec<String> {
    let of_task = |m: &&RoomMessage| m.workstream.as_ref().is_some_and(|w| w.task_id.as_deref() == Some(task));
    room.messages.iter().filter(of_task).flat_map(|m| m.steps()).filter(|step| step.target.starts_with(target)).map(|step| step.detail.clone().unwrap_or_default()).collect()
}

#[test]
fn a_room_can_work_on_a_branch_of_its_own() {
    let reviewed = AtomicBool::new(false);
    let s = stage(move |request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("One\nTwo")]),
        // Both at once, each in its own copy.
        ("orchestrator", 2) => asks(vec![run(1, json!({ "agent": "claude" })), run(2, json!({ "agent": "gemini" }))]),
        ("orchestrator", _) => says(&format!("Done.{MET}")),
        (who, _) if who.starts_with("review") => {
            if last(request).contains("The task (TASK-1)") {
                // The other one goes in while this one is still being reviewed.
                reviewed.store(true, Ordering::SeqCst);
                comes_in(request.cwd.as_ref().unwrap(), "agents/shop", "gemini.txt", "x");
            }
            says(OK)
        }
        (who, _) if request.messages.len() == 1 => asks(vec![write(&format!("{who}.txt"), "x\n")]),
        ("gemini", _) => {
            waits_for(&reviewed);
            says("Changed.")
        }
        _ => says("Changed."),
    })
    .repo()
    .patch(StreamPatch { check: Some(has("good")), parallel: Some(2), branch: Some(WorkstreamBranch { mode: BranchMode::Local, name: Some("agents/shop".into()), ..Default::default() }), ..Default::default() });
    s.go("Go");
    assert!(s.stream().tasks.iter().all(|t| t.status == TaskStatus::Done), "{:?}", s.stream().tasks);
    let folder = s.project("");
    let on_branch = git(&folder, &["ls-tree", "--name-only", "agents/shop"]);
    assert!(on_branch.contains("claude.txt") && on_branch.contains("gemini.txt"), "{on_branch}");
    // The user's own branch is as it was.
    assert_eq!(git(&folder, &["ls-tree", "--name-only", "main"]).trim(), "a.txt");
    // The first one was checked again with the work that went in meanwhile, and reviewed once.
    let (room, first) = (s.room(), s.task(1).id);
    let updated = "Up to date with agents/shop";
    assert_eq!(steps(&room, &first, "git merge agents/shop"), [updated, updated]);
    assert_eq!(steps(&room, &first, "git merge TASK-1"), ["Other work went in meanwhile, so this is checked with it first", "Merged into agents/shop"]);
    assert_eq!(steps(&room, &first, if cfg!(windows) { "findstr" } else { "grep" }).len(), 2);
    let reviews = ["review claude", "review gemini", "review chatgpt"].map(|who| s.told(who)).concat();
    assert_eq!(reviews.iter().filter(|words| words.contains("The task (TASK-1)")).count(), 1);
}

#[test]
fn work_that_only_fails_beside_other_work_is_nobodys_fault() {
    // Both files may not be there together, and Gemini's goes in while Claude's is reviewed.
    let check = if cfg!(windows) { "if ((Test-Path claude.txt) -and (Test-Path gemini.txt)) { exit 1 }" } else { "! { [ -f claude.txt ] && [ -f gemini.txt ]; }" };
    let reviewed = AtomicBool::new(false);
    let s = stage(move |request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("One\nTwo"), run(1, json!({ "agent": "claude" })), run(2, json!({ "agent": "gemini" }))]),
        ("orchestrator", _) if request.messages.iter().any(|m| m.content.contains("TASK-1 is marked done")) => says(&format!("Done.{MET}")),
        ("orchestrator", _) => says("I wait."),
        ("claude", 3) => {
            assert!(last(request).contains("passed for this work alone, but fails together with other work"), "{}", last(request));
            asks(vec![call("rename_file", json!({ "path": "claude.txt", "new_path": "other.txt", "explanation": "x" }))])
        }
        ("claude" | "gemini", 1) => asks(vec![write(&format!("{part}.txt"), "x\n")]),
        ("gemini", _) => {
            waits_for(&reviewed);
            says("Changed.")
        }
        ("claude", _) => says("Changed."),
        (_, _) => {
            if round == 1 && last(request).contains("The task (TASK-1)") {
                reviewed.store(true, Ordering::SeqCst);
                comes_in(request.cwd.as_ref().unwrap(), "main", "gemini.txt", "x");
            }
            says(OK)
        }
    })
    .repo()
    .patch(StreamPatch { check: Some(check.into()), parallel: Some(2), ..Default::default() });
    s.go("Go");
    let task = s.task(1);
    assert!(task.status == TaskStatus::Done && task.refused.is_none(), "{task:#?}");
    assert_eq!((s.read("other.txt").as_str(), s.read("gemini.txt").as_str(), s.read("claude.txt").as_str()), ("x\n", "x\n", ""));
}

/// Two tasks that change the same line. Gemini's goes in first. Claude's third turn is the first one to put both together.
fn same_line(more: impl Fn(&Request, &str, usize) -> Answer + Send + Sync + 'static) -> Stage {
    stage(move |request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("One\nTwo"), run(1, json!({ "agent": "claude" })), run(2, json!({ "agent": "gemini" }))]),
        ("gemini", 1) => asks(vec![write("a.txt", "good\ntwo\n")]),
        ("claude", 1) => {
            comes_in(request.cwd.as_ref().unwrap(), "main", "a.txt", "two");
            asks(vec![write("a.txt", "good\none\n")])
        }
        ("gemini", _) | ("claude", 2) => says("Changed."),
        _ => more(request, part, round),
    })
    .repo()
    .rules(|r| r.retries = 0.0.into())
    .patch(StreamPatch { parallel: Some(2), ..Default::default() })
}

#[test]
fn an_agent_puts_its_work_together_with_what_went_in_first() {
    let s = same_line(|request, part, round| match (part, round) {
        ("orchestrator", 2) => says("I wait."),
        ("orchestrator", _) => says(&format!("Done.{MET}")),
        ("claude", 3) => {
            let words = last(request);
            assert!(words.contains("These files have both versions in them:\n- a.txt") && words.contains("What went in there first:\n- TASK-2: Two"), "{words}");
            let text = std::fs::read_to_string(Path::new(request.cwd.as_ref().unwrap()).join("a.txt")).unwrap();
            assert!(text.contains("<<<<<<< HEAD\none\n=======\ntwo\n>>>>>>> "), "{text}");
            asks(vec![write("a.txt", "good\none and two\n")])
        }
        ("claude", 4) => says("Both are in."),
        (who, _) if who.starts_with("review") => {
            let words = last(request);
            // It sees what the task adds to the other work, and never the marks.
            assert!(!words.contains("<<<<<<<") && (words.contains("(TASK-2)") || words.contains("-two\n+one and two")), "{words}");
            says(OK)
        }
        other => panic!("{other:?}"),
    });
    s.go("Go");
    let task = s.task(1);
    assert_eq!((task.status.clone(), s.read("a.txt").as_str()), (TaskStatus::Done, "good\none and two\n"), "{task:#?}");
    // Nobody was to blame, so it was no retry either.
    assert!(task.refused.is_none() && task.tries.is_none(), "{task:#?}");
    let folder = s.project("");
    assert_eq!((git(&folder, &["branch", "--list"]).trim(), git(&folder, &["status", "--porcelain"]).as_str()), ("* main", ""));
    // Taking it back leaves the work that went in first.
    let room = s.room();
    let latest = room.diff_proposals.iter().find(|p| p.status == ProposalStatus::Applied).unwrap();
    s.engine.revert_change(&s.id, &latest.id).unwrap();
    assert_eq!(s.read("a.txt"), "good\ntwo\n");
}

#[test]
fn work_that_was_not_put_together_is_kept_without_marks() {
    let s = same_line(|request, part, round| match (part, round) {
        ("orchestrator", 2) => says("I wait."),
        ("orchestrator", 3) => {
            assert!(request.messages.iter().any(|m| m.content.contains("Its agent could not put both together. Its work is kept")), "{:?}", last(request));
            let folder = Path::new(request.cwd.as_ref().unwrap());
            assert_eq!(std::fs::read_to_string(folder.join("a.txt")).unwrap(), "good\ntwo\n");
            let branches = git(folder, &["branch", "--list", "--format=%(refname:short)", "agent-room/*"]);
            assert_eq!(branches.lines().count(), 1, "{branches}");
            // What the task had made is there, without the marks and what was changed around them.
            assert_eq!(git(folder, &["show", &format!("{}:a.txt", branches.trim())]), "good\none\n");
            // The next turn goes on from there.
            asks(vec![run(1, json!({ "agent": "claude" }))])
        }
        ("orchestrator", _) => says(&format!("Done.{MET}")),
        // It writes one more thing and leaves the marks where they are.
        ("claude", 3) => asks(vec![write("more.txt", "more\n"), call("edit_file", json!({ "path": "a.txt", "old_text": "good", "new_text": "better", "explanation": "x" }))]),
        ("claude", 4..=6) => says("I looked at it."),
        ("claude", 7) => says("It was finished."),
        ("claude", 8) => asks(vec![write("a.txt", "good\none and two\n")]),
        ("claude", _) => says("Both are in."),
        (who, _) if who.starts_with("review") => says(OK),
        other => panic!("{other:?}"),
    });
    s.go("Go");
    let task = s.task(1);
    assert_eq!((task.status.clone(), s.read("a.txt").as_str(), s.read("more.txt").as_str()), (TaskStatus::Done, "good\none and two\n", "more\n"), "{task:#?}");
}

/// Four agents at a time, and every task adds a line at the same place of one file.
#[test]
fn many_tasks_at_once_all_go_in() {
    const TASKS: usize = 8;
    let s = stage(|request, part, round| {
        let words = last(request);
        let task = (1..=TASKS).find(|n| words.contains(&format!("(TASK-{n}): Part")));
        match (part, task) {
            ("orchestrator", _) if round == 1 => {
                let given = (1..=TASKS).map(|n| run(n, json!({})));
                asks(std::iter::once(add(&"Part\n".repeat(TASKS))).chain(given).collect())
            }
            ("orchestrator", _) if (1..=TASKS).all(|n| request.messages.iter().any(|m| m.content.contains(&format!("TASK-{n} is marked done")))) => says(&format!("Done.{MET}")),
            ("orchestrator", _) => says("I wait."),
            (who, _) if who.starts_with("review") => says(OK),
            (_, Some(n)) => {
                let shared = std::fs::read_to_string(Path::new(request.cwd.as_ref().unwrap()).join("a.txt")).unwrap();
                if words.contains("have both versions in them") {
                    let both: String = shared.lines().filter(|line| !["<<<<<<<", "=======", ">>>>>>>"].iter().any(|mark| line.starts_with(mark))).map(|line| format!("{line}\n")).collect();
                    return asks(vec![write("a.txt", &both)]);
                }
                std::thread::sleep(Duration::from_millis(37 * n as u64 % 90));
                asks(vec![write("a.txt", &format!("{shared}part {n}\n")), write(&format!("{n}.txt"), "x\n")])
            }
            _ => says("Made it."),
        }
    })
    .repo()
    .patch(StreamPatch { parallel: Some(4), check: Some(has("good")), ..Default::default() });
    s.go("Go");
    let tasks = s.stream().tasks;
    assert!(tasks.iter().all(|t| t.status == TaskStatus::Done && t.refused.is_none()), "{tasks:#?}");
    let text = s.read("a.txt");
    let mut lines: Vec<&str> = text.lines().collect();
    lines.sort_unstable();
    let mut wanted: Vec<String> = (1..=TASKS).map(|n| format!("part {n}")).collect();
    wanted.insert(0, "good".into());
    assert_eq!(lines, wanted, "every part is in once");
    assert!((1..=TASKS).all(|n| s.project(&format!("{n}.txt")).exists()));
    let folder = s.project("");
    assert_eq!((git(&folder, &["branch", "--list"]).trim(), git(&folder, &["status", "--porcelain"]).as_str(), git(&folder, &["worktree", "list"]).lines().count()), ("* main", "", 1));
}

/// Two tasks, given out together. Says where the agents worked, and how many of them were at work at the same moment.
fn two_together(asks_for_it: impl Fn(usize) -> bool + Send + Sync + 'static) -> (Stage, Arc<Mutex<Vec<String>>>, Arc<AtomicUsize>) {
    let places: Arc<Mutex<Vec<String>>> = Arc::default();
    let (working, most) = (AtomicUsize::new(0), Arc::new(AtomicUsize::new(0)));
    let (seen, peak) = (places.clone(), most.clone());
    let s = stage(move |request, part, round| match part {
        "orchestrator" if asks_for_it(round) => {
            let known = request.messages.iter().map(|m| m.content.matches("TASK-").count()).max().unwrap_or_default();
            let next = if round == 1 { 1 } else { 3 };
            assert!(round == 1 || known > 0);
            asks(vec![add(&format!("Part {next}\nPart {}", next + 1)), run(next, json!({ "agent": "claude" })), run(next + 1, json!({ "agent": "gemini" }))])
        }
        "orchestrator" => says(&format!("Done.{MET}")),
        who if who.starts_with("review") => says(OK),
        who if request.messages.len() == 1 => {
            seen.lock().unwrap().push(request.cwd.clone().unwrap());
            peak.fetch_max(working.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
            // On a busy PC it takes the other one a while to get its copy.
            let end = Instant::now() + Duration::from_millis(1500);
            while working.load(Ordering::SeqCst) < 2 && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(20));
            }
            std::thread::sleep(Duration::from_millis(100));
            working.fetch_sub(1, Ordering::SeqCst);
            // Whatever the user or an agent left there has to be there.
            assert!(!last(request).contains("Part 3") || Path::new(request.cwd.as_ref().unwrap()).join("mine.txt").exists());
            asks(vec![write(&format!("{who}-{round}.txt"), "x\n")])
        }
        _ => says("Made it."),
    });
    (s, places, most)
}

#[test]
fn the_orchestrator_decides_how_many_work_at_once() {
    for with_rules in [true, false] {
        let (s, places, most) = two_together(|round| round == 1);
        std::fs::create_dir(s.project("build")).unwrap();
        std::fs::write(s.project("build/out.bin"), "x").unwrap();
        std::fs::write(s.project(".gitignore"), "build/\n").unwrap();
        let s = s.repo();
        if !with_rules {
            s.engine.change_room(&s.id, |room| { room.workstream.as_mut().unwrap().rules = None; Ok(()) }).unwrap();
        }
        // Nothing was chosen: this is how a room begins.
        s.go("Go");
        assert_eq!((most.load(Ordering::SeqCst), s.stream().apart), (2, Some(true)), "rules: {with_rules}");
        let project = s.project("").display().to_string();
        assert!(places.lock().unwrap().iter().all(|place| !Path::new(place).starts_with(&project)), "each has its own copy");
        assert!(s.told("orchestrator")[0].contains("is your decision: from one to 4"));
        assert!(s.told("claude")[0].contains("It doesn’t have what Git ignores: build/."), "{}", s.told("claude")[0]);
        let folder = s.project("");
        assert!(s.stream().tasks.iter().all(|t| t.status == TaskStatus::Done) && git(&folder, &["status", "--porcelain"]).is_empty());
        assert_eq!(git(&folder, &["ls-files"]).lines().filter(|name| name.starts_with("claude-") || name.starts_with("gemini-")).count(), 2);
    }
}

#[test]
fn work_that_is_not_committed_is_never_left_behind() {
    let (s, places, most) = two_together(|round| round == 1 || round == 3);
    let s = s.repo();
    let folder = s.project("");
    std::fs::write(s.project("mine.txt"), "x\n").unwrap();
    s.go("Go");
    // A copy would be without the user's file, so they work in the folder itself, one after the other.
    let project = folder.display().to_string();
    let same = |place: &str| std::fs::canonicalize(place).is_ok_and(|place| place == std::fs::canonicalize(&project).unwrap());
    assert!(most.load(Ordering::SeqCst) == 1 && places.lock().unwrap().iter().all(|place| same(place)), "{places:?}");
    assert!(s.told("orchestrator")[0].contains("Agents work one at a time, because the project has changes that aren’t committed"));
    let said = |room: &Room| room.messages.iter().flat_map(|m| m.steps()).filter(|step| step.target == "Agents at once").count();
    assert_eq!((said(&s.room()), s.stream().apart, s.stream().tasks.iter().filter(|t| t.status == TaskStatus::Done).count()), (1, Some(false), 2));
    assert!(git(&folder, &["log", "--oneline"]).lines().count() == 1, "nothing was committed for the user");

    // The button in the settings.
    assert!(saves(&s.engine, &project).unwrap().is_empty());
    assert_eq!((git(&folder, &["status", "--porcelain"]).as_str(), git(&folder, &["log", "-1", "--format=%s"]).trim()), ("", "Work so far"));
    places.lock().unwrap().clear();
    s.go("Go on");
    assert!(most.load(Ordering::SeqCst) == 2 && !places.lock().unwrap().iter().any(|place| same(place)), "{places:?}");
    assert_eq!((said(&s.room()), s.stream().apart), (1, Some(true)));
}

/// With a check, tasks work in copies whatever else is in the folder. What was there before may be the agents' own work.
#[test]
fn a_check_does_not_make_unknown_changes_the_users_own() {
    let again = Arc::new(AtomicUsize::new(0));
    let more = again.clone();
    let (s, places, most) = two_together(move |round| round == 1 || more.swap(0, Ordering::SeqCst) == 1);
    let s = s.repo().patch(StreamPatch { check: Some(has("good")), ..Default::default() });
    std::fs::write(s.project("mine.txt"), "x\n").unwrap();
    s.go("Go");
    let project = std::fs::canonicalize(s.project("")).unwrap();
    let inside = || places.lock().unwrap().iter().filter(|place| std::fs::canonicalize(place).is_ok_and(|place| place == project)).count();
    assert_eq!((most.load(Ordering::SeqCst), inside(), s.stream().apart), (2, 0, None));
    let s = s.patch(StreamPatch { check: Some(String::new()), ..Default::default() });
    again.store(1, Ordering::SeqCst);
    s.go("Go on");
    assert_eq!((inside(), s.stream().apart), (2, Some(false)));
}

/// Its work clashes with files that aren't in the open folder, so the app can't show both versions to the agent.
#[test]
fn work_that_clashes_outside_the_open_folder_goes_on_in_its_copy() {
    let s = stage(|request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("One\nTwo"), run(1, json!({ "agent": "claude" })), run(2, json!({ "agent": "gemini" }))]),
        ("orchestrator", _) if request.messages.iter().any(|m| m.content.contains("TASK-1 is marked done")) => says(&format!("Done.{MET}")),
        ("orchestrator", _) if last(request).contains("Its work was not merged") => {
            assert!(last(request).contains("run `git merge main` in its copy"), "{}", last(request));
            asks(vec![run(1, json!({ "agent": "claude" }))])
        }
        ("orchestrator", _) => says("I wait."),
        ("claude" | "gemini", 1) => {
            let folder = request.cwd.as_ref().unwrap();
            if part == "claude" {
                comes_in(folder, "main", "a.txt", "gemini");
            }
            std::fs::write(Path::new(folder).join("../a.txt"), format!("good\n{part}\n")).unwrap();
            asks(vec![write(&format!("{part}.txt"), "x\n")])
        }
        ("claude", 3) => {
            // Everything it made is still there.
            let folder = Path::new(request.cwd.as_ref().unwrap());
            assert_eq!((std::fs::read_to_string(folder.join("../a.txt")).unwrap().as_str(), folder.join("claude.txt").exists()), ("good\nclaude\n", true));
            assert!(!Command::new("git").args(["merge", "main"]).current_dir(folder).output().unwrap().status.success());
            std::fs::write(folder.join("../a.txt"), "good\nboth\n").unwrap();
            git(folder, &["commit", "-qam", "Both"]);
            says("Both are in.")
        }
        (who, _) if who.starts_with("review") => says(OK),
        _ => says("Changed."),
    });
    std::fs::create_dir(s.project("app")).unwrap();
    std::fs::write(s.project("app/b.txt"), "b\n").unwrap();
    let s = s.repo().rules(|r| (r.retries, r.evidence) = (0.0.into(), false));
    let app = s.project("app").display().to_string();
    s.engine.change_room(&s.id, |room| { room.move_to(app); Ok(()) }).unwrap();
    s.go("Go");
    let tasks = s.stream().tasks;
    assert!(tasks.iter().all(|t| t.status == TaskStatus::Done), "{tasks:#?}");
    assert_eq!((s.read("a.txt").as_str(), s.read("app/claude.txt").as_str(), s.read("app/gemini.txt").as_str()), ("good\nboth\n", "x\n", "x\n"));
    assert_eq!(git(&s.project(""), &["branch", "--list"]).trim(), "* main");
    assert!(s.room().diff_proposals.iter().all(|p| p.status == ProposalStatus::Applied));
}

#[test]
fn what_a_task_makes_outside_git_is_copied_over() {
    let s = stage(|request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("Build it\nSet it up"), run(1, json!({ "agent": "claude" })), run(2, json!({ "agent": "gemini" }))]),
        ("orchestrator", _) if [1, 2].iter().all(|n| request.messages.iter().any(|m| m.content.contains(&format!("TASK-{n} is marked done")))) => says(&format!("Done.{MET}")),
        ("orchestrator", _) => says("I wait."),
        ("claude", 1) => {
            let folder = Path::new(request.cwd.as_ref().unwrap());
            for (name, text) in [("dist/app.bin", "app"), ("dist/mine.bin", "theirs")] {
                std::fs::create_dir_all(folder.join("dist")).unwrap();
                std::fs::write(folder.join(name), text).unwrap();
            }
            asks(vec![write("src.txt", "source\n")])
        }
        // Git ignores all that this one changes.
        ("gemini", 1) => asks(vec![write("shop.local", "on\n"), write("keys.local", "theirs\n")]),
        (who, _) if who.starts_with("review") => {
            assert!(!last(request).contains("(TASK-2)") || last(request).contains("shop.local"), "{}", last(request));
            says(OK)
        }
        _ => says("Made it."),
    });
    std::fs::create_dir(s.project("dist")).unwrap();
    for (name, text) in [("dist/mine.bin", "mine"), ("keys.local", "mine\n"), (".gitignore", "dist/\n*.local\n")] {
        std::fs::write(s.project(name), text).unwrap();
    }
    let s = s.repo();
    s.go("Go");
    let (first, second) = (s.task(1), s.task(2));
    assert_eq!((first.status.clone(), second.status.clone()), (TaskStatus::Done, TaskStatus::Done), "{first:#?} {second:#?}");
    assert_eq!(["src.txt", "dist/app.bin", "dist/mine.bin", "shop.local"].map(|name| s.read(name)), ["source\n", "app", "mine", "on\n"]);
    let said = first.gate.unwrap().detail;
    assert!(said.contains("Git ignores dist/app.bin, so it was copied") && said.contains("Git also ignores dist/mine.bin"), "{said}");
    assert!(second.gate.unwrap().detail.contains("shop.local"));
    let folder = s.project("");
    assert_eq!((git(&folder, &["branch", "--list"]).trim(), git(&folder, &["status", "--porcelain"]).as_str()), ("* main", ""));
    // It is in the project like every other change, and can be taken back.
    let room = s.room();
    let change = room.diff_proposals.iter().find(|p| p.file_path == "shop.local").unwrap();
    assert_eq!(change.status, ProposalStatus::Applied);
    // The project's own file is still there, and the change says so.
    let other = room.diff_proposals.iter().find(|p| p.file_path == "keys.local").unwrap();
    assert_eq!((s.read("keys.local").as_str(), other.status.clone()), ("mine\n", ProposalStatus::Withdrawn));
    s.engine.revert_change(&s.id, &change.id).unwrap();
    assert!(!s.project("shop.local").exists());
}

/// Its branch can't keep what Git ignores, so that waits beside it.
#[test]
fn what_git_ignores_waits_with_the_rest_of_the_work() {
    let s = stage(|request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("Build it"), run(1, json!({}))]),
        ("orchestrator", 2) => says("Your change is in the way.\n<<<RUN_ENDS: needs user>>>"),
        ("orchestrator", 3) => asks(vec![run(1, json!({}))]),
        ("orchestrator", _) => says(&format!("Done.{MET}")),
        ("claude", 1) => {
            let folder = Path::new(request.cwd.as_ref().unwrap());
            for name in ["dist/deep/app.bin", "obj/x.o"] {
                std::fs::create_dir_all(folder.join(name).parent().unwrap()).unwrap();
                std::fs::write(folder.join(name), "app").unwrap();
            }
            asks(vec![write("a.txt", "good work\n"), write("shop.local", "on\n"), write("obj/y.o", "y\n")])
        }
        ("claude", 3) => {
            let read = |name: &str| std::fs::read_to_string(Path::new(request.cwd.as_ref().unwrap()).join(name)).unwrap_or_default();
            assert_eq!(["a.txt", "dist/deep/app.bin", "shop.local", "obj/y.o"].map(read), ["good work\n", "app", "on\n", ""]);
            says("It is all there.")
        }
        ("claude", _) => says("Changed."),
        other => panic!("{other:?}"),
    });
    std::fs::write(s.project(".gitignore"), "dist/\n*.local\nobj/\n").unwrap();
    let s = s.repo().team(&[CLAUDE]).patch(StreamPatch { check: Some(has("good")), ..Default::default() }).rules(|r| (r.review, r.retries) = (false, 0.0.into()));
    std::fs::write(s.project("a.txt"), "good, mine\n").unwrap();
    s.go("Go");
    assert_eq!((s.task(1).status, s.project("dist").exists(), s.project("shop.local").exists()), (TaskStatus::Blocked, false, false));
    let notes = || s.room().diff_proposals.iter().map(|p| (p.file_path.clone(), p.status.clone(), p.review_note.clone().unwrap_or_default().chars().take(20).collect::<String>())).collect::<std::collections::BTreeSet<_>>().into_iter().map(|(name, status, note)| format!("{name} {status} {note}")).collect::<Vec<_>>();
    assert_eq!(notes(), ["a.txt withdrawn The task is not fini", "obj/y.o withdrawn It is not in the pro", "shop.local withdrawn The task is not fini"]);

    git(&s.project(""), &["checkout", "--", "a.txt"]);
    s.go("Continue with the remaining tasks.");
    assert_eq!((s.task(1).status, ["a.txt", "dist/deep/app.bin", "shop.local"].map(|name| s.read(name))), (TaskStatus::Done, ["good work\n", "app", "on\n"].map(str::to_owned)), "{:?}", s.task(1));
    assert_eq!(notes(), ["a.txt applied ", "obj/y.o withdrawn It is not in the pro", "shop.local applied "]);
    assert!(std::fs::read_dir(s.engine.store.aside_dir(&s.id)).unwrap().flatten().all(|item| item.path().is_file()));
}

#[test]
fn a_task_that_went_in_is_run_again() {
    let s = stage(|request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("Fix it"), run(1, json!({ "agent": "claude" }))]),
        ("orchestrator", 2) => {
            assert!(last(request).contains("TASK-1 is marked done"), "{}", last(request));
            asks(vec![run(1, json!({ "agent": "claude" }))])
        }
        // Nothing was new, so nothing was reviewed again, and what went in still counts.
        ("orchestrator", 3) => {
            assert!(last(request).contains("TASK-1 is marked done") && last(request).contains("nothing to merge"), "{}", last(request));
            asks(vec![run(1, json!({ "agent": "claude" }))])
        }
        ("orchestrator", 4) => {
            assert!(last(request).contains("The task is blocked now"), "{}", last(request));
            asks(vec![run(1, json!({ "agent": "claude" }))])
        }
        ("orchestrator", _) => says(&format!("Done.{MET}")),
        ("claude", 1) => asks(vec![write("first.txt", "1\n")]),
        ("claude", 3) => says("It is right as it is."),
        // It was asked for corrections twice, so somebody else goes on.
        ("gemini", 1) => asks(vec![write("bad.txt", "x\n"), write("dist/app.js", "bad")]),
        ("gemini", 3) => asks(vec![write("last.txt", "3\n"), write("dist/app.js", "good")]),
        ("claude" | "gemini", _) => says("Changed."),
        (who, _) if who.starts_with("review") => {
            assert!(!last(request).contains("bad.txt") || !last(request).contains("last.txt"), "{}", last(request));
            says(if last(request).contains("bad.txt") { NO } else { OK })
        }
        other => panic!("{other:?}"),
    });
    std::fs::write(s.project(".gitignore"), "dist/\n").unwrap();
    let s = s.repo().rules(|r| r.retries = 0.0.into());
    s.go("Go");
    assert_eq!((s.task(1).status, ["first.txt", "bad.txt", "last.txt", "dist/app.js"].map(|name| s.read(name))), (TaskStatus::Done, ["1\n", "", "3\n", "good"].map(str::to_owned)), "{:?}", s.task(1));
    // Changes says of each what is true: what went in first is still in, and what was refused never was.
    let room = s.room();
    let mut said: Vec<_> = room.diff_proposals.iter().map(|p| format!("{} {} {}", p.file_path, p.status, p.new_content.as_deref().unwrap_or_default().trim())).collect();
    said.sort();
    assert_eq!(said, ["bad.txt withdrawn x", "dist/app.js applied good", "dist/app.js withdrawn bad", "first.txt applied 1", "last.txt applied 3"]);
    let first = room.diff_proposals.iter().find(|p| p.file_path == "first.txt").unwrap();
    s.engine.revert_change(&s.id, &first.id).unwrap();
    assert!(!s.project("first.txt").exists());
}

#[test]
fn a_new_build_takes_the_place_of_the_last_one() {
    let s = stage(|request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("One\nTwo"), run(1, json!({}))]),
        ("orchestrator", 2) => asks(vec![run(2, json!({}))]),
        ("orchestrator", _) => says(&format!("Done.{MET}")),
        ("claude", 1 | 3) => {
            let folder = Path::new(request.cwd.as_ref().unwrap());
            std::fs::create_dir_all(folder.join("dist")).unwrap();
            for name in ["app.js", "page.js", "mine.js"] {
                std::fs::write(folder.join("dist").join(name), format!("build {round}")).unwrap();
            }
            asks(vec![write(&format!("{round}.txt"), "x\n")])
        }
        ("claude", 2) => says("Built."),
        ("claude", _) => says("Built again."),
        other => panic!("{other:?}"),
    });
    std::fs::create_dir(s.project("dist")).unwrap();
    for (name, text) in [(".gitignore", "dist/\n"), ("dist/mine.js", "mine")] {
        std::fs::write(s.project(name), text).unwrap();
    }
    let s = s.repo().team(&[CLAUDE]).rules(|r| (r.review, r.evidence) = (false, false));
    s.go("Go");
    assert_eq!(["dist/app.js", "dist/page.js", "dist/mine.js"].map(|name| s.read(name)), ["build 3", "build 3", "mine"], "{:?}", s.task(2));
}

#[test]
fn a_merge_that_was_left_open_never_goes_in() {
    for rules in [true, false] {
        let s = stage(move |request, part, round| match (part, round) {
            ("orchestrator", 1) => asks(vec![add("Fix it"), run(1, json!({}))]),
            ("orchestrator", 2) if !rules => {
                assert!(last(request).contains("still two versions in a.txt"), "{}", last(request));
                asks(vec![run(1, json!({}))])
            }
            ("orchestrator", _) => says(&format!("Done.{MET}")),
            ("claude", 1) => {
                let folder = Path::new(request.cwd.as_ref().unwrap());
                let project = PathBuf::from(git(folder, &["rev-parse", "--path-format=absolute", "--git-common-dir"]).trim()).parent().unwrap().to_owned();
                for (folder, text) in [(folder, "good mine\n"), (&project, "good theirs\n")] {
                    std::fs::write(folder.join("a.txt"), text).unwrap();
                    git(folder, &["commit", "-qam", text.trim()]);
                }
                assert!(!Command::new("git").args(["merge", "main"]).current_dir(folder).output().unwrap().status.success());
                asks(vec![write("new.txt", "x\n")])
            }
            ("claude", 3) => {
                let folder = Path::new(request.cwd.as_ref().unwrap());
                assert!(folder.join("new.txt").exists());
                // Without the rules it goes on from its branch, where the merge isn't open any more.
                if rules {
                    assert!(request.messages.iter().any(|m| m.content.contains("still two versions in a.txt")));
                } else {
                    assert_eq!(std::fs::read_to_string(folder.join("a.txt")).unwrap(), "good mine\n");
                    assert!(!Command::new("git").args(["merge", "main"]).current_dir(folder).output().unwrap().status.success());
                }
                std::fs::write(folder.join("a.txt"), "good both\n").unwrap();
                says("Both are in.")
            }
            ("claude", _) => says("Changed."),
            other => panic!("{other:?}"),
        })
        .repo()
        .team(&[CLAUDE])
        .patch(StreamPatch { check: Some(has("good")), ..Default::default() })
        .rules(|r| (r.review, r.retries) = (false, 1.0.into()));
        if !rules {
            s.engine.change_room(&s.id, |room| { room.workstream.as_mut().unwrap().rules = None; Ok(()) }).unwrap();
        }
        s.go("Go");
        assert_eq!((s.task(1).status, s.read("a.txt").as_str(), s.read("new.txt").as_str()), (TaskStatus::Done, "good both\n", "x\n"), "{:?}", s.task(1));
        assert!(!git(&s.project(""), &["log", "-p", "main"]).contains("<<<<<<<"));
    }
}

#[test]
fn a_task_behind_a_blocked_one_says_so() {
    let s = stage(|request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("One\nTwo | x | after: 1\nThree | x | after: 2"), run(1, json!({ "agent": "claude" })), run(2, json!({ "agent": "gemini" }))]),
        ("orchestrator", 2) => asks(vec![call("update_task", json!({ "task": 1, "status": "blocked", "note": "No" })), run(2, json!({ "agent": "gemini" }))]),
        ("orchestrator", 3) => {
            assert!(last(request).contains("TASK-2 is lined up, but it waits for TASK-1, which is blocked"), "{}", last(request));
            says("I am done.")
        }
        ("orchestrator", 4) => {
            assert!(last(request).contains("TASK-2 waits for TASK-1, which is blocked. TASK-3 waits for TASK-1, which is blocked. Nothing behind a blocked task starts"), "{}", last(request));
            asks(vec![2, 3].into_iter().map(|n| call("update_task", json!({ "task": n, "status": "removed" }))).collect())
        }
        ("orchestrator", _) => says("I need you.\n<<<RUN_ENDS: needs user>>>"),
        ("claude", 1) => asks(vec![write("one.txt", "1\n")]),
        ("claude", _) => says("Changed."),
        (who, _) if who.starts_with("review") => says(NO),
        other => panic!("{other:?}"),
    })
    .repo()
    .rules(|r| r.retries = 0.0.into())
    .patch(StreamPatch { parallel: Some(2), ..Default::default() });
    s.go("Go");
    assert_eq!(s.stream().tasks.len(), 1);
}

/// The orchestrator fails while an agent works, and another task is lined up behind that one.
#[test]
fn nobody_begins_once_the_run_is_over() {
    let s = stage(|request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("One\nTwo | x | after: 1"), run(1, json!({ "agent": "claude" })), run(2, json!({ "agent": "gemini" }))]),
        ("orchestrator", _) => Err(AgentError::new("Signed out")),
        ("claude", 1) => {
            std::thread::sleep(Duration::from_millis(700));
            asks(vec![call("read_file", json!({ "path": "a.txt" }))])
        }
        ("claude", _) => says("It says good."),
        _ => panic!("{part} began after the end: {}", last(request)),
    })
    .repo()
    .rules(|r| r.review = false)
    .patch(StreamPatch { parallel: Some(2), ..Default::default() });
    s.go("Go");
    let second = s.task(2);
    assert_eq!((s.task(1).status, second.status, second.lined_up), (TaskStatus::Done, TaskStatus::Todo, None));
}

#[test]
fn what_is_private_or_a_project_of_its_own_stays_out_of_the_commits() {
    let s = stage(|_, _, _| says("Nothing."));
    let (folder, path) = (s.project(""), s.project("").display().to_string());
    let save = || saves(&s.engine, &path).map_err(|problem| problem.to_string());
    let put = |name: &str, text: &str| { std::fs::create_dir_all(s.project(name).parent().unwrap()).unwrap(); std::fs::write(s.project(name), text).unwrap(); };
    let me = ["-c", "user.name=T", "-c", "user.email=t@localhost"];
    // A folder of projects isn't one project.
    put("shop/main.txt", "x\n");
    git(&s.project("shop"), &["init", "-q", "-b", "main"]);
    let refused = save().unwrap_err();
    assert!(refused.contains("Git history of their own in it: shop") && !s.project(".git").exists() && !s.project(".gitignore").exists(), "{refused}");
    // Beside work that is in Git already, it only stays out.
    git(&folder, &["init", "-q", "-b", "main"]);
    git(&folder, &["add", "a.txt"]);
    git(&folder, &[&me[..], &["commit", "-qm", "Mine"]].concat());
    assert_eq!(save().unwrap(), ["shop"]);
    assert_eq!(git(&folder, &["ls-files"]).lines().collect::<Vec<_>>(), [".gitignore", "a.txt"]);
    // Somebody already put this in for the next commit.
    put("web/.env", "KEY=1\n");
    git(&folder, &["add", "--force", "web/.env"]);
    put("web/index.txt", "x\n");
    assert_eq!(save().unwrap(), ["web/.env"]);
    let known = git(&folder, &["ls-files"]);
    assert!(known.contains("web/index.txt") && !known.contains(".env") && git(&folder, &["log", "-p", "--all"]).find("KEY=1").is_none(), "{known}");
    // A rule deeper in the project asks for it.
    put("api/.gitignore", "!.env\n");
    put("api/.env", "KEY=2\n");
    let count = || git(&folder, &["log", "--oneline"]).lines().count();
    let before = count();
    let refused = save().unwrap_err();
    assert!(refused.contains("api/.env looks like a file with passwords or keys") && count() == before, "{refused}");
    assert!(!git(&folder, &["ls-files"]).contains("api/.env"));
    std::fs::remove_file(s.project("api/.gitignore")).unwrap();
    assert!(save().is_ok() && !git(&folder, &["ls-files"]).contains("api/.env"));
    // The user has just taken it out of Git. It must not come back with what is in it now.
    put("old/.env", "KEY=3\n");
    git(&folder, &["add", "--force", "old/.env"]);
    git(&folder, &[&me[..], &["commit", "-qm", "Too much"]].concat());
    git(&folder, &["rm", "--quiet", "--cached", "old/.env"]);
    put("old/.env", "KEY=4\n");
    assert_eq!(save().unwrap(), ["old/.env"]);
    assert!(!git(&folder, &["ls-files"]).contains("old/.env") && !git(&folder, &["log", "-p", "--all"]).contains("KEY=4") && s.read("old/.env") == "KEY=4\n");
    // Nothing here can commit what changed inside a submodule.
    let lib = s.dir.path().join("lib");
    std::fs::create_dir(&lib).unwrap();
    std::fs::write(lib.join("lib.txt"), "1\n").unwrap();
    git(&lib, &["init", "-q", "-b", "main"]);
    git(&lib, &["add", "."]);
    git(&lib, &[&me[..], &["commit", "-qm", "Lib"]].concat());
    git(&folder, &["-c", "protocol.file.allow=always", "submodule", "--quiet", "add", &lib.display().to_string(), "vendor/lib"]);
    put("vendor/lib/lib.txt", "2\n");
    assert_eq!(save().unwrap(), ["vendor/lib"]);
    let refused = save().unwrap_err();
    assert!(refused.contains("What changed is inside vendor/lib, a Git submodule"), "{refused}");
    git(&s.project("vendor/lib"), &["checkout", "--", "lib.txt"]);
    assert!(save().unwrap().is_empty());
    // Taking over a commit wasn't finished.
    git(&folder, &["switch", "-qc", "other"]);
    for (branch, text) in [("other", "theirs\n"), ("main", "ours\n")] {
        git(&folder, &["switch", "-q", branch]);
        put("a.txt", text);
        git(&folder, &[&me[..], &["commit", "-qam", text.trim()]].concat());
    }
    assert!(!Command::new("git").args([&me[..], &["cherry-pick", "other"]].concat()).current_dir(&folder).output().unwrap().status.success());
    assert!(save().unwrap_err().contains("isn’t finished"));
    git(&folder, &["cherry-pick", "--abort"]);
    // Git can't read the project around this folder, so it is no reason to begin another one in it.
    std::fs::rename(s.project(".git/HEAD"), s.project(".git/HEAD.old")).unwrap();
    std::fs::write(s.project(".git/HEAD"), "broken").unwrap();
    let web = s.project("web").display().to_string();
    let refused = saves(&s.engine, &web).unwrap_err().to_string();
    assert!(refused.contains("can’t read") && !s.project("web/.git").exists(), "{refused}");
}

#[test]
fn a_folder_is_made_ready_for_copies() {
    let s = stage(|_, _, _| says("Nothing."));
    let (folder, path) = (s.project(""), s.project("").display().to_string());
    let save = || saves(&s.engine, &path);
    let put = |name: &str, text: &str| { std::fs::create_dir_all(s.project(name).parent().unwrap()).unwrap(); std::fs::write(s.project(name), text).unwrap(); };
    for name in [".env", "node_modules/x/index.js", "src/main.ts"] {
        put(name, "x\n");
    }
    // It isn't in Git yet. What doesn't belong there stays out, and nothing is deleted.
    assert_eq!(save().unwrap(), [".env", "node_modules"]);
    assert_eq!(git(&folder, &["ls-files"]).lines().collect::<Vec<_>>(), [".gitignore", "a.txt", "src/main.ts"]);
    assert_eq!((git(&folder, &["branch", "--show-current"]).trim(), git(&folder, &["log", "-1", "--format=%s"]).trim(), git(&folder, &["status", "--porcelain"]).as_str()), ("main", "First version", ""));
    assert!(s.project(".env").exists() && s.project("node_modules/x/index.js").exists());
    // Again with nothing new, which changes nothing.
    assert!(save().unwrap().is_empty() && git(&folder, &["log", "--oneline"]).lines().count() == 1);
    // What is in the commits already stays, also a file with such a name.
    git(&folder, &["add", "--force", "node_modules/x/index.js"]);
    git(&folder, &["-c", "user.name=T", "-c", "user.email=t@localhost", "commit", "-qm", "Mine"]);
    put("a.txt", "changed\n");
    put("sub/node_modules/y.js", "x\n");
    put("keys/id_rsa", "x\n");
    assert_eq!(save().unwrap(), ["keys/id_rsa"]);
    let known = git(&folder, &["ls-files"]);
    assert!(known.contains("node_modules/x/index.js") && !known.contains("id_rsa") && !known.contains("y.js"), "{known}");
    assert_eq!((git(&folder, &["status", "--porcelain"]).as_str(), git(&folder, &["show", "HEAD:a.txt"]).as_str()), ("", "changed\n"));
    // A merge of the user isn't finished for them.
    for args in [&["config", "user.name", "T"][..], &["config", "user.email", "t@localhost"], &["switch", "-qc", "other"], &["commit", "-qm", "Theirs", "--allow-empty"], &["switch", "-q", "main"]] {
        git(&folder, args);
    }
    git(&folder, &["merge", "--no-ff", "--no-commit", "other"]);
    assert!(save().unwrap_err().to_string().contains("isn’t finished"));
}

#[test]
fn tasks_that_were_lined_up_start_by_themselves() {
    let (begun, fourth) = mpsc::channel();
    let (begun, fourth) = (Mutex::new(begun), Mutex::new(fourth));
    let working = Arc::new(AtomicUsize::new(0));
    let most = Arc::new(AtomicUsize::new(0));
    let peak = most.clone();
    let s = stage(move |request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![
            add("One\nTwo\nThree | x | after: 1\nFour"),
            run(1, json!({ "agent": "claude", "files": "a.txt" })),
            run(2, json!({ "agent": "gemini", "files": "src/*.ts" })),
            run(3, json!({ "agent": "claude" })),
            run(4, json!({ "agent": "chatgpt", "files": "src/four.ts, b.txt" })),
        ]),
        ("orchestrator", 2) => {
            let words = request.messages.iter().map(|m| m.content.as_str()).collect::<Vec<_>>().join("\n");
            assert!(words.contains("TASK-3 is lined up. It starts by itself once TASK-1 is done") && words.contains("TASK-4 is lined up. It starts by itself once TASK-2 is done, which changes the same files"), "{words}");
            // It is still thinking when the others go on.
            fourth.lock().unwrap().recv_timeout(Duration::from_secs(20)).expect("the fourth task has to start without the orchestrator");
            says("I wait.")
        }
        ("orchestrator", _) if [3, 4].iter().all(|n| request.messages.iter().any(|m| m.content.contains(&format!("TASK-{n} is marked done")))) => says(&format!("Done.{MET}")),
        ("orchestrator", _) => says("I wait."),
        (who, _) => {
            peak.fetch_max(working.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(60));
            // The first two are at work together before either goes on.
            let end = Instant::now() + Duration::from_secs(20);
            while peak.load(Ordering::SeqCst) < 2 && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(5));
            }
            working.fetch_sub(1, Ordering::SeqCst);
            let words = last(request);
            let task = ["One", "Two", "Three", "Four"].into_iter().find(|title| words.contains(&format!("): {title}")));
            match task {
                Some("Four") => {
                    assert!(Path::new(request.cwd.as_ref().unwrap()).join("src/two.ts").exists(), "the work it shares files with is in");
                    begun.lock().unwrap().send(()).unwrap();
                    asks(vec![write("src/four.ts", "4\n")])
                }
                Some("Two") => asks(vec![write("src/two.ts", "2\n")]),
                Some(title) => asks(vec![write(&format!("{}.txt", title.to_lowercase()), "x\n")]),
                None => says(&format!("{who} made it.")),
            }
        }
    })
    .repo()
    .rules(|r| (r.review, r.evidence) = (false, false))
    .patch(StreamPatch { parallel: Some(2), ..Default::default() });
    s.go("Go");
    let tasks = s.stream().tasks;
    assert!(tasks.iter().all(|t| t.status == TaskStatus::Done && t.lined_up.is_none()), "{tasks:#?}");
    assert_eq!((most.load(Ordering::SeqCst), s.read("one.txt").as_str(), s.read("three.txt").as_str(), s.read("src/four.ts").as_str()), (2, "x\n", "x\n", "4\n"));
    // The board said what they wait for.
    s.until("a task that is lined up", |e| matches!(e, Event::StreamUpdated(stream) if stream.tasks.iter().any(|t| t.lined_up.as_deref() == Some("once TASK-1 is done"))));
}

#[test]
fn what_waits_for_a_task_that_failed_does_not_start() {
    let s = stage(|request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("One\nTwo | x | after: 1"), run(1, json!({ "agent": "claude" })), run(2, json!({ "agent": "gemini" }))]),
        ("orchestrator", 2) => {
            assert!(request.messages.iter().any(|m| m.content.contains("Lined up behind it: TASK-2.")), "{:?}", request.messages);
            asks(vec![call("update_task", json!({ "task": 1, "status": "blocked", "note": "No" })), call("update_task", json!({ "task": 2, "status": "removed" }))])
        }
        ("orchestrator", _) => says("I need you.\n<<<RUN_ENDS: needs user>>>"),
        ("claude", 1) => asks(vec![write("one.txt", "1\n")]),
        ("claude", _) => says("Changed."),
        (who, _) if who.starts_with("review") => says(NO),
        other => panic!("{other:?}"),
    })
    .repo()
    .rules(|r| r.retries = 0.0.into())
    .patch(StreamPatch { parallel: Some(2), ..Default::default() });
    s.go("Go");
    assert_eq!((s.stream().tasks.len(), s.task(1).status, s.read("one.txt").as_str()), (1, TaskStatus::Blocked, ""));
}

#[test]
fn nothing_starts_while_the_orchestrator_tests() {
    static ASKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let s = stage(|request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("One\nTwo\nThree | x | after: 2"), run(1, json!({ "agent": "claude" })), run(2, json!({ "agent": "gemini" })), run(3, json!({ "agent": "claude" }))]),
        ("orchestrator", 2) => {
            ASKED.store(true, std::sync::atomic::Ordering::Release);
            asks(vec![call("verify_task", json!({ "task": 1, "command": has("good") }))])
        }
        ("orchestrator", _) if request.messages.iter().any(|m| m.content.contains("TASK-3 is marked done")) => says(&format!("Done.{MET}")),
        ("orchestrator", _) => says("I wait."),
        ("gemini", 1) => {
            // The orchestrator asks for its test while this one is still at work, however slow the computer is.
            let start = std::time::Instant::now();
            while !ASKED.load(std::sync::atomic::Ordering::Acquire) && start.elapsed() < Duration::from_secs(30) {
                std::thread::sleep(Duration::from_millis(20));
            }
            std::thread::sleep(Duration::from_millis(400));
            says("Looked.")
        }
        _ => says("Looked."),
    })
    .repo()
    .rules(|r| (r.review, r.evidence) = (false, false))
    .patch(StreamPatch { parallel: Some(2), ..Default::default() });
    s.go("Go");
    let room = s.room();
    let tested = room.messages.iter().flat_map(|m| m.steps()).find(|step| step.kind == WorkKind::Command && step.command.as_deref() == Some(has("good").as_str())).expect("a test").clone();
    let (second, third) = (s.task(2), s.task(3));
    assert_eq!(third.status, TaskStatus::Done);
    assert!(*second.finished_at.unwrap() <= *tested.started_at && *tested.finished_at.unwrap() <= *third.started_at.unwrap(), "{tested:?} {:?} {:?}", second.finished_at, third.started_at);
}

#[test]
fn a_new_branch_is_never_one_that_was_there_before() {
    let shop = |name: &str, base: Option<&str>| WorkstreamBranch { mode: BranchMode::Local, name: Some(name.into()), base: base.map(str::to_owned), ..Default::default() };
    let s = stage(|_, _, _| says(&format!("Done.{MET}"))).repo().patch(StreamPatch { branch: Some(shop("main", None)), ..Default::default() });
    // The folder is on it, which doesn't make it the workstream's own.
    s.go("Go");
    assert!(s.room().messages.last().unwrap().content.contains("already exists"), "{}", s.room().messages.last().unwrap().content);
    assert_eq!(s.stream().branch.unwrap(), shop("main", None));
    // The app closed right after it made the branch, before it could note that.
    git(&s.project(""), &["switch", "-c", "agents/shop"]);
    s.engine.change_room(&s.id, |room| Ok(room.workstream.as_mut().unwrap().branch = Some(shop("agents/shop", Some("main"))))).unwrap();
    s.go("Go on");
    assert_eq!(s.stream().branch.unwrap().created, Some(true));
}

#[test]
fn a_locked_project_is_only_read_until_it_is_unlocked() {
    let s = stage(|request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("Look into it"), run(1, json!({}))]),
        ("orchestrator", 3) => asks(vec![add("Change it"), run(2, json!({}))]),
        ("orchestrator", _) => says(&format!("Done.{MET}")),
        (who, _) if who.starts_with("review") => says(OK),
        (_, 1) => asks(vec![call("read_file", json!({ "path": "a.txt" })), write("a.txt", "bad\n"), call("run_command", json!({ "command": show("a.txt") }))]),
        (_, 2) => says("It says good."),
        _ if request.messages.len() == 1 => asks(vec![write("a.txt", "good, better\n")]),
        _ => says("Changed."),
    });
    std::fs::write(s.project("speed.txt"), "5\n").unwrap();
    let s = s
        .repo()
        .patch(StreamPatch { check: Some(show("a.txt")), branch: Some(WorkstreamBranch { mode: BranchMode::Local, name: Some("agents/shop".into()), ..Default::default() }), ..Default::default() })
        .rules(|r| r.benchmark = Some(Benchmark { command: show("speed.txt"), every_task: true, ..Default::default() }))
        .team(&[CLAUDE]);
    let lock = |s: &Stage, on: bool| drop(s.engine.change_room(&s.id, |room| Ok(room.read_only_workspace = on)).unwrap());
    lock(&s, true);
    // Nobody is there to review changes, but there can't be any.
    s.go("Go");
    let steps = |s: &Stage| s.room().messages.iter().flat_map(|m| m.steps().to_vec()).collect::<Vec<_>>();
    assert_eq!((s.task(1).status, s.proof(1), s.read("a.txt").as_str()), (TaskStatus::Done, vec!["read".to_owned()], "good\n"));
    assert!(!steps(&s).iter().any(|step| step.kind == WorkKind::Command && step.state == StepState::Done), "{:?}", steps(&s));
    assert!(git(&s.project(""), &["branch", "--list", "agents/*"]).is_empty());
    let told = &s.told("orchestrator")[0];
    assert!(told.contains("The project is read only") && !told.contains("written straight away") && !told.contains("The benchmark"), "{told}");
    // What was chosen for later counts from the moment changes are allowed.
    let s = s.team(&[CLAUDE, GEMINI]);
    lock(&s, false);
    s.go("Now change it");
    assert_eq!(s.task(2).status, TaskStatus::Done, "{:?}", s.task(2));
    assert_eq!(git(&s.project(""), &["show", "agents/shop:a.txt"]), "good, better\n");
    assert!(steps(&s).iter().any(|step| step.kind == WorkKind::Command && step.state == StepState::Done));
}

#[test]
fn goes_on_with_a_task_the_app_was_closed_in_the_middle_of() {
    let s = stage(|request, part, round| match (part, round) {
        ("orchestrator", 1) => {
            assert!(request.system_prompt.contains("TASK-1 [todo]"));
            asks(vec![run(1, json!({}))])
        }
        ("orchestrator", _) => says(&format!("Done.{MET}")),
        _ if request.messages.len() == 1 => asks(vec![call("read_file", json!({ "path": "a.txt" }))]),
        _ => says("Read."),
    });
    // What is left on disk when the PC loses power.
    s.engine.change_room(&s.id, |room| {
        let stream = room.workstream.as_mut().unwrap();
        stream.goal = "Go".into();
        stream.tasks.push(WorkstreamTask { id: "t1".into(), number: 1.0.into(), title: "One".into(), status: TaskStatus::Doing, agent: Some(CLAUDE), ..Default::default() });
        Ok(())
    }).unwrap();
    s.go("Continue with the remaining tasks.");
    assert_eq!(s.task(1).status, TaskStatus::Done);
}

/// Whoever is refused twice on a task doesn't get it a third time, whatever the orchestrator says.
#[test]
fn a_coder_that_was_refused_twice_is_replaced() {
    let long = format!("VERDICT: CHANGES_REQUESTED\nFirst: handle an empty cart.\n{}\nLast: add a test.", "More about it. ".repeat(400));
    let s = stage(move |request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("Fix it")]),
        ("orchestrator", 2) => asks(vec![run(1, json!({ "agent": "claude" }))]),
        // It would like Claude to go on.
        ("orchestrator", 3) => asks(vec![run(1, json!({ "agent": "claude" }))]),
        ("orchestrator", _) => says(&format!("Done.{MET}")),
        ("claude", n) if n > 4 => panic!("Claude got it a third time"),
        ("review gemini", n) => says(if n < 3 { &long } else { OK }),
        ("chatgpt", 1) => {
            let told = last(request);
            assert!(told.contains("First: handle an empty cart.") && told.contains("Last: add a test."), "the whole review: {told}");
            asks(vec![write("b.txt", "three\n")])
        }
        (_, n) if n % 2 == 1 => asks(vec![write("b.txt", &format!("{n}\n"))]),
        _ => says("Changed b.txt.\n<<<TASK: done>>>"),
    })
    .rules(|r| r.reviewer = Some(choice(GEMINI)));
    s.go("Go");
    let task = s.task(1);
    assert_eq!((task.status, task.agent, task.kind), (TaskStatus::Done, Some(CHATGPT), Some(TaskKind::Build)));
    // Claude twice, and what the orchestrator still wanted changed.
    assert_eq!(task.refused.unwrap().iter().map(|r| r.agent.clone()).collect::<Vec<_>>(), [CLAUDE, CLAUDE, CHATGPT]);
    let room = s.room();
    let steps: Vec<_> = room.messages.iter().flat_map(|m| m.steps()).collect();
    let shown = |words: &str| steps.iter().filter(|step| step.detail.as_deref().is_some_and(|d| d.contains(words))).count();
    assert_eq!(shown("Claude was refused twice, ChatGPT takes over"), 2, "once by itself and once against the orchestrator");
    assert!(steps.iter().any(|step| step.output.as_deref().is_some_and(|o| o.contains("First: handle an empty cart."))), "the room shows why");
    assert!(room.messages.iter().all(|m| !m.content.contains("<<<")));
    // The second review knows what the first one asked for.
    let reviews = s.told("review gemini");
    assert!(!reviews[0].contains("Earlier work on this task was refused") && reviews[1].contains("Earlier work on this task was refused"));
}

#[test]
fn asks_the_user_when_everyone_was_refused() {
    let s = stage(|request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("Fix it"), run(1, json!({}))]),
        // Claude was refused twice and Gemini once, so Gemini has one more try.
        ("orchestrator", 2) => asks(vec![run(1, json!({ "agent": "claude" }))]),
        ("orchestrator", 3) => {
            assert!(last(request).contains("stopped trying") && last(request).contains("ask one clear question"), "{}", last(request));
            asks(vec![run(1, json!({ "agent": "claude" }))])
        }
        ("orchestrator", 4) => {
            assert!(last(request).contains("TASK-1 was not started"), "{}", last(request));
            says("I give up.")
        }
        ("orchestrator", 5) => {
            assert!(last(request).contains("Only the user can decide"), "{}", last(request));
            says("It needs your decision. Which way?\n<<<RUN_ENDS: needs user>>>")
        }
        ("orchestrator", 6) => asks(vec![run(1, json!({}))]),
        ("orchestrator", _) => says(&format!("Done.{MET}")),
        (who, _) if who.starts_with("review") => says(if request.messages[0].content.contains("+right") { OK } else { NO }),
        (_, n) if n % 2 == 1 => asks(vec![write("b.txt", &format!("{}{part}{n}\n", if n > 4 { "right" } else { "wrong" }))]),
        _ => says("Changed b.txt."),
    })
    .team(&[CLAUDE, GEMINI]);
    s.go("Go");
    let task = s.task(1);
    assert_eq!((task.status, task.refused.as_ref().unwrap().len()), (TaskStatus::Blocked, 4));
    assert!(task.result.unwrap().starts_with("The app stopped trying"));
    // The user's answer gives everyone another chance.
    s.go("Do it the short way.");
    let task = s.task(1);
    assert_eq!((task.status, task.refused), (TaskStatus::Done, None));
}

#[test]
fn a_task_its_agent_calls_unfinished_is_not_done() {
    let s = stage(|request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("Fix it"), run(1, json!({}))]),
        ("orchestrator", 2) => {
            assert!(last(request).contains("is not finished. The agent says what is left: the second file"), "{}", last(request));
            asks(vec![run(1, json!({}))])
        }
        ("orchestrator", _) => says(&format!("Done.{MET}")),
        (_, 1) => asks(vec![write("first.txt", "1\n")]),
        (_, 2) => says("Half of it is there.\n\n<<<TASK: not done: the second file>>>"),
        (_, 3) => {
            assert_eq!(std::fs::read_to_string(Path::new(request.cwd.as_ref().unwrap()).join("first.txt")).unwrap(), "1\n", "its work is kept");
            asks(vec![write("second.txt", "2\n")])
        }
        _ => says("Both are there.\n<<<TASK: done>>>"),
    })
    .repo()
    .rules(|r| (r.review, r.evidence) = (false, false));
    s.go("Go");
    let task = s.task(1);
    assert_eq!((task.status, task.refused, s.read("first.txt").as_str(), s.read("second.txt").as_str()), (TaskStatus::Done, None, "1\n", "2\n"));
    assert!(s.room().messages.iter().any(|m| m.content == "Half of it is there."));
}

#[test]
fn something_is_built_after_two_tasks_that_only_look() {
    for only_looking in [false, true] {
        let s = stage(move |request, part, round| match (part, round) {
            ("orchestrator", 1) => asks(vec![add("Measure the start\nMeasure the menu\nMeasure the end\nSpeed up the menu")]),
            ("orchestrator", n @ 2..=4) => asks(vec![run(n - 1, json!({ "kind": "look" }))]),
            ("orchestrator", 5) if !only_looking => {
                assert!(last(request).contains("TASK-3 was not started") && last(request).contains("Build one of these first: TASK-4"), "{}", last(request));
                asks(vec![run(4, json!({ "kind": "build" }))])
            }
            ("orchestrator", 6) if !only_looking => asks(vec![run(3, json!({ "kind": "look" }))]),
            ("orchestrator", _) => says(&format!("Done.{MET}")),
            _ if last(request).contains("TASK-4") => asks(vec![write("b.txt", "fast\n")]),
            _ => says("Looked."),
        })
        .rules(|r| (r.review, r.evidence, r.only_looking) = (false, false, only_looking.then_some(true)));
        s.go("Go");
        let kinds: Vec<_> = s.stream().tasks.iter().map(|t| (t.status.clone(), t.kind.clone())).collect();
        let look = (TaskStatus::Done, Some(TaskKind::Look));
        assert_eq!(kinds[..3], [look.clone(), look.clone(), look]);
        assert_eq!(kinds[3], if only_looking { (TaskStatus::Todo, None) } else { (TaskStatus::Done, Some(TaskKind::Build)) });
    }
}

/// The orchestrator reviews when nobody else can, and then it doesn't look at the same work twice.
#[test]
fn one_agent_is_reviewed_by_the_orchestrator() {
    let s = stage(|request, part, round| match (part, round) {
        ("orchestrator", 1) => {
            assert!(request.system_prompt.contains("Don’t test each task again yourself. Another agent reads each change"));
            asks(vec![add("Fix the sum"), run(1, json!({ "kind": "build", "hard": true }))])
        }
        ("orchestrator", _) => {
            assert!(last(request).contains("TASK-1 is marked done. Go on with the next one."), "{}", last(request));
            says(&format!("Done.{MET}"))
        }
        ("gemini", 1) => asks(vec![write("a.txt", "good sum\n")]),
        ("gemini", _) => says("Changed."),
        _ => says(OK),
    })
    .team(&[GEMINI]);
    s.go("Go");
    let task = s.task(1);
    assert_eq!((task.status, task.hard, task.gate.unwrap().review.unwrap().reviewer_provider), (TaskStatus::Done, Some(true), CLAUDE));
}

/// A review sees what the edit tools changed. What a command made is left for the orchestrator to look at.
#[test]
fn what_a_command_made_is_left_to_look_at() {
    let s = stage(|request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("Make the page\nFind the port"), run(1, json!({ "kind": "build" }))]),
        ("orchestrator", 2) => {
            assert!(last(request).contains("TASK-1 is marked done. The agent changed nothing with the edit tools this time, so no reviewer saw"), "{}", last(request));
            asks(vec![run(2, json!({ "kind": "look" }))])
        }
        ("orchestrator", _) => {
            assert!(last(request).contains("TASK-2 is marked done. Go on with the next one."), "{}", last(request));
            says(&format!("Done.{MET}"))
        }
        (_, round) if round % 2 == 1 => asks(vec![call("run_command", json!({ "command": if cfg!(windows) { "Set-Content made.js 1" } else { "touch made.js" } }))]),
        _ => says("It is there."),
    });
    s.go("Go");
    assert_eq!((s.task(1).status, s.task(2).status), (TaskStatus::Done, TaskStatus::Done));
}

/// Testing never ends by itself, so an agent that only runs commands has to change something or report.
fn tests_on_and_on(only_looking: bool) {
    let many = |n: usize| asks((0..n).map(|_| call("run_command", json!({ "command": "exit 0" }))).collect());
    let s = stage(move |request, part, round| {
        let heard = |words: &str| request.messages.iter().any(|m| m.content.contains(words));
        match (part, round) {
            ("orchestrator", 1) => {
                let system = &request.system_prompt;
                assert_eq!((system.contains("Don’t test each task again yourself. Another agent reads each change") && system.contains("run the project’s build or tests once"), system.contains("run the tests or build when there are any")), (!only_looking, only_looking));
                // What the orchestrator says about a task counts, also when its title sounds like something else.
                asks(vec![add("Profile page: fix the sum\nMenu"), run(1, json!({ "kind": "build", "agent": "claude" }))])
            }
            ("orchestrator", 2) => {
                assert_eq!((last(request).contains("Go on with the next one."), last(request).contains("Check it now.")), (!only_looking, only_looking));
                asks(vec![run(2, json!({ "kind": "look", "agent": "gemini" }))])
            }
            ("orchestrator", _) => says(&format!("Done.{MET}")),
            ("claude", 1) => {
                let brief = &request.messages[0].content;
                assert_eq!(brief.contains("Spend your time on the change itself") && brief.contains("Afterwards another agent reviews the change"), !only_looking);
                many(7)
            }
            ("claude", 2) => { assert!(!heard("that changed nothing in the project")); many(1) }
            ("claude", 3) if only_looking => { assert!(!heard("that changed nothing in the project")); many(13) }
            // What a command itself changes in the project counts. A log does not.
            ("claude", 3) => {
                assert!(heard("[8 commands in a row that changed nothing in the project."));
                let made = if cfg!(windows) { "Set-Content made.js 1" } else { "echo 1 > made.js" };
                asks(std::iter::once(call("run_command", json!({ "command": made }))).chain((0..12).map(|_| call("run_command", json!({ "command": "exit 0" })))).collect())
            }
            ("claude", 4) if only_looking => { assert!(!heard("Not run.")); asks(vec![write("a.txt", "good sum\n")]) }
            ("claude", 4) => {
                assert!(!heard("Not run."));
                let log = if cfg!(windows) { "Add-Content run.log 1" } else { "echo 1 >> run.log" };
                asks((0..20).map(|_| call("run_command", json!({ "command": log }))).collect())
            }
            ("claude", 5) if only_looking => says("Fixed."),
            // A few more run to end what it started. After an edit it starts over, and what an early command changes counts.
            ("claude", 5) => {
                assert!(heard("Not run. The last 20 commands changed nothing") && heard("3 more commands can end it"));
                many(4)
            }
            ("claude", 6) => {
                let latest: Vec<bool> = request.messages.iter().rev().take(4).map(|m| m.content.starts_with("Not run.")).collect();
                assert_eq!(latest, [true, false, false, false]);
                let made = if cfg!(windows) { "Set-Content more.js 1" } else { "echo 1 > more.js" };
                let run = |command: &str| call("run_command", json!({ "command": command }));
                asks([write("a.txt", "good sum\n"), run("exit 0"), run(made)].into_iter().chain((0..6).map(|_| run("exit 0"))).collect())
            }
            ("claude", 7) => {
                assert!(request.messages.iter().rev().take(9).all(|m| !m.content.contains("Not run") && !m.content.contains("commands in a row")));
                says("Fixed.")
            }
            (who, _) if who.starts_with("review") => says(OK),
            ("gemini", 1) => { assert_eq!(request.messages[0].content.contains("After 30 commands in a row without a change, no more run"), !only_looking); says("It works like this.") }
            other => panic!("{other:?}"),
        }
    })
    .repo()
    .rules(|r| (r.evidence, r.only_looking) = (false, only_looking.then_some(true)));
    s.go("Go");
    assert_eq!((s.task(1).status, s.task(2).status, s.read("a.txt").as_str()), (TaskStatus::Done, TaskStatus::Done, "good sum\n"), "{:?}", s.stream().tasks);
    let room = s.room();
    let skipped = room.messages.iter().flat_map(|m| m.steps()).filter(|step| step.detail.as_deref() == Some("Not run: 20 commands without a change")).count();
    assert_eq!(skipped > 0, !only_looking);
}

#[test]
fn an_agent_can_not_test_on_and_on() {
    tests_on_and_on(false);
}

#[test]
fn an_agent_may_test_on_and_on_when_the_user_wants_that() {
    tests_on_and_on(true);
}

/// Long thinking takes most of the time, and few tasks need it. That is settled once, before a task starts: work that is
/// refused goes on at the same level, also when the task runs again or another agent takes over.
#[test]
fn a_task_keeps_how_hard_its_agents_think() {
    for full in [false, true] {
        let seen: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
        let levels = seen.clone();
        let s = stage(move |request, part, round| {
            levels.lock().unwrap().push((part.split([' ', ':']).next().unwrap().to_owned(), request.effort.as_str().to_owned()));
            assert_eq!(request.quick, part != "orchestrator", "{part}");
            match (part, round) {
                ("orchestrator", 1) => {
                    assert_eq!(request.tools.iter().any(|t| t.name == "run_task" && t.parameters.to_string().contains("\"hard\"")), !full);
                    asks(vec![add("Fix the sum\nFind the crash\nShow the total"), run(1, json!({ "agent": "claude" }))])
                }
                ("orchestrator", 2) => asks(vec![run(2, json!({ "agent": "gemini", "hard": true }))]),
                ("orchestrator", 3) => asks(vec![run(3, json!({ "agent": "claude", "mode": "pipeline" }))]),
                ("orchestrator", 4) => asks(vec![run(1, json!({ "agent": "claude", "hard": true, "instructions": "Round it as well." }))]),
                ("plan gemini", _) => says("Write it."),
                ("orchestrator", _) => says(&format!("Done.{MET}")),
                ("claude", 1 | 3 | 5) => asks(vec![write("a.txt", &format!("{round}\n"))]),
                ("gemini", 1) => asks(vec![write("b.txt", "x\n")]),
                ("gemini", 3) => asks(vec![write("a.txt", "rounded\n")]),
                ("claude" | "gemini", _) => says("Changed."),
                ("review claude", _) => says(OK),
                (_, 1) => says(NO),
                _ => says(OK),
            }
        })
        .repo()
        .patch(StreamPatch {
            orchestrator: Some(AgentChoice { reasoning_effort: ReasoningEffort::XHigh, ..choice(CLAUDE) }),
            agents: Some([CLAUDE, GEMINI].map(|id| AgentChoice { reasoning_effort: ReasoningEffort::XHigh, ..choice(id) }).to_vec()),
            ..Default::default()
        })
        .rules(|r| (r.evidence, r.full_effort) = (false, full.then_some(true)));
        s.go("Go");
        assert_eq!((s.task(1).status, s.task(2).status, s.task(1).hard, s.task(2).hard), (TaskStatus::Done, TaskStatus::Done, None, Some(true)));
        assert_eq!(s.read("a.txt"), "rounded\n", "one try was refused, and the task ran again at the end with another agent");
        let mut seen = seen.lock().unwrap().clone();
        seen.dedup();
        let seen: Vec<String> = seen.into_iter().map(|(who, level)| format!("{who} {level}")).collect();
        if full {
            assert!(seen.iter().all(|line| line.ends_with("xhigh")), "{seen:?}");
        } else {
            assert_eq!(seen.iter().filter(|line| line.starts_with("orchestrator") && !line.ends_with(" high")).count(), 0, "{seen:?}");
            assert_eq!(seen.iter().filter(|line| line.starts_with("claude")).collect::<Vec<_>>(), ["claude high"; 3]);
            assert_eq!(seen.iter().filter(|line| line.starts_with("plan")).collect::<Vec<_>>(), ["plan high"]);
            assert_eq!(seen.iter().filter(|line| line.starts_with("gemini")).collect::<Vec<_>>(), ["gemini xhigh", "gemini high"]);
        }
    }
}

/// Each task is called a build and each has a name of its own, but all of them only improve the same test. What was on
/// the list before comes first then, and without that the app asks once what the goal still needs.
#[test]
fn work_on_the_same_tests_does_not_go_on_for_ever() {
    for planned in [true, false] {
        let build = json!({ "kind": "build", "instructions": "Change tests/sum.js" });
        let s = stage(move |request, part, round| match (part, round) {
            ("orchestrator", 1) => asks(vec![add(if planned { "Reject bad rows\nSpeed up the menu" } else { "Reject bad rows" }), run(1, build.clone())]),
            ("orchestrator", n @ 2..=4) => {
                let number = if planned { n + 1 } else { n };
                asks(vec![add(&format!("Reject rows of kind {n}")), run(number, build.clone())])
            }
            ("orchestrator", 5) => {
                let words = last(request);
                assert!(words.contains("was not started. The last 3 tasks that changed something only worked on tests/sum.js"), "{words}");
                assert_eq!(words.contains("which were on the list before: TASK-2 (Speed up the menu)"), planned, "{words}");
                asks(vec![if planned { run(2, json!({ "kind": "build", "instructions": "Change menu.js" })) } else { run(4, build.clone()) }])
            }
            // Something of the project changed, so the test may be worked on again.
            ("orchestrator", 6) if planned => asks(vec![run(5, build.clone())]),
            ("orchestrator", _) => says(&format!("Done.{MET}")),
            _ if last(request).contains("Speed up the menu") => asks(vec![write("menu.js", "fast\n")]),
            (_, n) if n % 2 == 1 => asks(vec![write("tests/sum.js", &format!("check {n}\n"))]),
            _ => says("Made it."),
        })
        .rules(|r| (r.review, r.evidence) = (false, false));
        s.go("Go");
        let tasks = s.stream().tasks;
        assert!(tasks.iter().all(|t| t.status == TaskStatus::Done), "{:?}", tasks.iter().map(|t| (&t.title, &t.status)).collect::<Vec<_>>());
        assert_eq!(tasks.iter().filter(|t| t.kind == Some(TaskKind::Look)).count(), 4);
        assert_eq!(tasks.iter().any(|t| t.kind == Some(TaskKind::Build)), planned);
    }
}

/// A fix of the project itself never waits, and the reviewer hears when files only test.
#[test]
fn a_fix_of_the_project_comes_between_work_on_its_tests() {
    let on = |file: &str| json!({ "kind": "build", "instructions": format!("Change {file}") });
    let s = stage(move |request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("Reject bad rows\nSpeed up the menu"), run(1, on("tests/sum.js"))]),
        ("orchestrator", n @ 2..=3) => asks(vec![add(&format!("Reject rows of kind {n}")), run(n + 1, on("tests/sum.js"))]),
        ("orchestrator", 4) => asks(vec![add("Fix the total"), run(5, on("src/cart.js"))]),
        ("orchestrator", _) => says(&format!("Done.{MET}")),
        (who, _) if who.starts_with("review") => {
            let words = last(request);
            assert_eq!(words.contains("These files only test or measure"), words.contains("tests/sum.js"), "{words}");
            says(OK)
        }
        (_, n) if n % 2 == 1 => asks(vec![write(if last(request).contains("Fix the total") { "src/cart.js" } else { "tests/sum.js" }, &format!("{n}\n"))]),
        _ => says("Made it."),
    })
    .rules(|r| r.evidence = false);
    s.go("Go");
    assert_eq!((s.task(5).status, s.task(5).kind), (TaskStatus::Done, Some(TaskKind::Build)));
    assert_eq!((s.task(4).kind, s.task(2).status), (Some(TaskKind::Look), TaskStatus::Todo));
}

/// The second task goes on until the third one has begun, which is only given out after the first report.
#[test]
fn agents_go_on_while_the_orchestrator_gives_out_more() {
    let (third, begun) = mpsc::channel();
    let (third, begun) = (Mutex::new(third), Mutex::new(begun));
    let s = stage(move |request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("One\nTwo\nThree"), run(1, json!({ "agent": "claude" })), run(2, json!({ "agent": "gemini" }))]),
        ("orchestrator", 2) => {
            let words = request.messages.iter().map(|m| m.content.as_str()).collect::<Vec<_>>().join("\n");
            assert!(words.contains("TASK-1 is marked done") && words.contains("TASK-2 is being worked on by Gemini"), "{words}");
            asks(vec![run(3, json!({ "agent": "claude" }))])
        }
        ("orchestrator", _) if request.system_prompt.matches("[done]").count() < 3 && !request.messages.iter().any(|m| m.content.contains("TASK-2 is marked done") && m.content.contains("while the others went on")) => says("I wait."),
        ("orchestrator", _) => says(&format!("Done.{MET}")),
        ("gemini", 1) => {
            begun.lock().unwrap().recv_timeout(Duration::from_secs(20)).expect("the third task has to start beside this one");
            asks(vec![write("two.txt", "2\n")])
        }
        ("claude", 3) => {
            third.lock().unwrap().send(()).unwrap();
            asks(vec![write("three.txt", "3\n")])
        }
        ("claude", 1) => asks(vec![write("one.txt", "1\n")]),
        _ => says("Made it."),
    })
    .repo()
    .rules(|r| r.review = false)
    .rules(|r| r.evidence = false)
    .patch(StreamPatch { parallel: Some(2), ..Default::default() });
    s.go("Go");
    assert_eq!([1, 2, 3].map(|n| s.task(n).status), [TaskStatus::Done, TaskStatus::Done, TaskStatus::Done]);
    assert_eq!([s.read("one.txt"), s.read("two.txt"), s.read("three.txt")], ["1\n", "2\n", "3\n"]);
    assert_eq!(git(&s.project(""), &["branch", "--list"]).trim(), "* main");
}

#[test]
fn a_task_that_needs_the_computer_alone_waits_for_the_others() {
    let working = Arc::new(AtomicUsize::new(0));
    let most = Arc::new(AtomicUsize::new(0));
    let (at_work, peak) = (working.clone(), most.clone());
    let s = stage(move |_, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("One\nTwo\nThree"), run(1, json!({ "agent": "claude" })), run(2, json!({ "agent": "gemini", "alone": true })), run(3, json!({ "agent": "chatgpt" }))]),
        ("orchestrator", _) => says(&format!("Done.{MET}")),
        _ => {
            peak.fetch_max(at_work.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(150));
            at_work.fetch_sub(1, Ordering::SeqCst);
            says("Looked.")
        }
    })
    .repo()
    .rules(|r| (r.review, r.evidence) = (false, false))
    .patch(StreamPatch { parallel: Some(3), ..Default::default() });
    s.go("Go");
    assert_eq!([1, 2, 3].map(|n| s.task(n).status), [TaskStatus::Done, TaskStatus::Done, TaskStatus::Done]);
    assert_eq!((most.load(Ordering::SeqCst), working.load(Ordering::SeqCst)), (1, 0));
}

/// The user gives a task away while its agent works on it. The next agent goes on from the files that are there.
#[test]
fn the_user_gives_a_running_task_to_another_agent() {
    for rules in [true, false] {
        let (tell, working) = mpsc::channel();
        let tell = Mutex::new(tell);
        let s = stage(move |request, part, round| match (part, round) {
            ("orchestrator", 1) => asks(vec![add("Fix it"), run(1, json!({ "agent": "claude" }))]),
            ("orchestrator", _) => says(&format!("Done.{MET}")),
            ("claude", 1) => asks(vec![write("first.txt", "1\n")]),
            ("claude", 2) => {
                tell.lock().unwrap().send(()).unwrap();
                while !request.cancel.is_set() {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(AgentError::stopped())
            }
            ("chatgpt", 1) => {
                assert!(last(request).contains("The user gave you this task while Claude was working on it"), "{}", last(request));
                assert_eq!(std::fs::read_to_string(Path::new(request.cwd.as_ref().unwrap()).join("first.txt")).unwrap(), "1\n");
                asks(vec![write("second.txt", "2\n")])
            }
            ("chatgpt", _) => says("Changed."),
            other => panic!("{other:?}"),
        })
        .repo()
        .team(&[CLAUDE, GEMINI])
        .rules(|r| (r.review, r.evidence) = (false, false));
        if !rules {
            s.engine.change_room(&s.id, |room| { room.workstream.as_mut().unwrap().rules = None; Ok(()) }).unwrap();
        }
        let running = s.engine.send(&s.id, "Go", SendOptions::default()).unwrap();
        working.recv_timeout(Duration::from_secs(20)).unwrap();
        let id = s.task(1).id;
        assert!(s.engine.give_task(&s.id, &id, &CLAUDE).unwrap_err().to_string().contains("already working on it"));
        s.engine.give_task(&s.id, &id, &CHATGPT).unwrap();
        running.join().unwrap();
        let task = s.task(1);
        assert_eq!((task.status, task.agent, s.read("first.txt").as_str(), s.read("second.txt").as_str()), (TaskStatus::Done, Some(CHATGPT), "1\n", "2\n"));
        let room = s.room();
        let given = room.messages.iter().find(|m| m.provider_id == Some(CLAUDE) && m.steps().iter().any(|step| step.detail.as_deref() == Some("You gave it to ChatGPT"))).expect("shown under Claude's work");
        assert!(given.steps().iter().all(|step| step.state != StepState::Running));
        // It joined the team.
        assert!(s.stream().agents.unwrap().iter().any(|a| a.provider_id == CHATGPT));
        assert!(s.engine.give_task(&s.id, &id, &GEMINI).is_err(), "nobody works on it any more");
    }
}

/// A small program with a window. A square moves through it when the word is "moves".
#[cfg(windows)]
fn window_of(s: &Stage, how: &str) -> String {
    let script = r#"Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$f = New-Object System.Windows.Forms.Form
$f.Text = 'Made-up player'; $f.Size = '400,300'; $f.BackColor = 'White'
if ($args[0] -ne 'empty') {
  $p = New-Object System.Windows.Forms.Panel; $p.BackColor = 'SteelBlue'; $p.Size = '90,90'; $p.Location = '10,80'; $f.Controls.Add($p)
}
if ($args[0] -eq 'moves') { $t = New-Object System.Windows.Forms.Timer; $t.Interval = 50; $t.Add_Tick({ $p.Left = ($p.Left + 7) % 300 }); $t.Start() }
Set-Content pid.txt $PID
Write-Host 'made-up player started'
[void]$f.ShowDialog()"#;
    std::fs::write(s.project("player.ps1"), script).unwrap();
    format!("powershell -NoProfile -ExecutionPolicy Bypass -File player.ps1 {how}")
}

fn picture(more: Value) -> ToolCall {
    let mut args = json!({ "shows": "The square moves through the window", "seconds": 0.5 });
    args.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    call("take_picture", args)
}

/// Runs one task whose agent changes a file, asks for the pictures one after another, and reports.
#[cfg(windows)]
fn pictured(pictures: Vec<Value>, review: &'static str) -> Stage {
    stage(move |_, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("Make the player play")]),
        ("orchestrator", 2) => asks(vec![run(1, json!({ "agent": "claude", "kind": "build" }))]),
        ("orchestrator", _) => says(&format!("Done.{MET}")),
        ("claude", 1) => asks(vec![write("b.txt", "one\n")]),
        ("claude", n) => pictures.get(n - 2).map_or_else(|| says("It plays."), |one| asks(vec![picture(one.clone())])),
        (part, _) if part.starts_with("review") => says(review),
        other => panic!("{other:?}"),
    })
}

#[cfg(windows)]
#[test]
fn a_picture_of_the_program_counts_and_the_reviewer_sees_it() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let look = seen.clone();
    let s = stage(move |request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("Make the player play")]),
        ("orchestrator", 2) => asks(vec![run(1, json!({ "agent": "claude", "kind": "build" }))]),
        ("orchestrator", _) => says(&format!("Done.{MET}")),
        ("claude", 1) => {
            assert!(request.messages.iter().any(|m| m.content.contains("use take_picture after your last change")));
            asks(vec![write("b.txt", "one\n"), picture(json!({ "command": "powershell -NoProfile -ExecutionPolicy Bypass -File player.ps1 moves", "pictures": 2 }))])
        }
        ("claude", _) => {
            let told = request.messages.last().unwrap();
            look.lock().unwrap().push((told.content.clone(), told.image.clone()));
            says("The square moves.")
        }
        (part, _) if part.starts_with("review") => {
            look.lock().unwrap().push((request.messages[0].content.clone(), request.images.first().cloned()));
            says(OK)
        }
        other => panic!("{other:?}"),
    });
    window_of(&s, "moves");
    s.go("The player should play");
    let task = s.task(1);
    assert_eq!((task.status.clone(), s.proof(1)), (TaskStatus::Done, vec!["review".to_owned(), "picture".into()]));
    let seen = seen.lock().unwrap();
    let (told, image) = &seen[0];
    assert!(told.contains("of it changed") && told.contains("It should show: The square moves through the window.") && told.contains("made-up player started"), "{told}");
    let picture = std::fs::read(&image.as_ref().unwrap().path).unwrap();
    assert!(picture.starts_with(b"\x89PNG"));
    let (asked, image) = &seen[1];
    assert!(asked.contains("Image 1. Should show: The square moves through the window. Taken by the app: "), "{asked}");
    assert_eq!(std::fs::read(&image.as_ref().unwrap().path).unwrap(), picture);
    // The picture belongs to the room and goes with it.
    let set = task.proof.unwrap().iter().find_map(|p| p.picture.clone()).unwrap();
    let folder = s.dir.path().join("data").join("attachments").join(&set);
    assert!(folder.join("image-1.png").is_file() && folder.join("small.png").is_file());
    let room = s.room();
    assert!(room.messages.iter().flat_map(|m| m.steps()).any(|step| step.picture.as_ref().is_some_and(|p| p.set == set) && step.kind == WorkKind::Command));
    assert_eq!(agent_room_engine::attachments::image_sets(&room).into_iter().collect::<Vec<_>>(), [set]);
}

/// Nobody has to review here, but the app can't tell what a picture shows.
#[cfg(windows)]
#[test]
fn a_picture_alone_needs_somebody_who_looks_at_it() {
    let command = "powershell -NoProfile -ExecutionPolicy Bypass -File player.ps1";
    let with = |how: &str, review| {
        let s = pictured(vec![json!({ "command": format!("{command} {how}") })], review).rules(|r| { r.review = false; r.retries = 0.0.into(); });
        window_of(&s, how);
        s.go("The player should play");
        (s.task(1), s.proof(1))
    };
    let (task, _) = with("stands", NO);
    assert!(task.status != TaskStatus::Done && task.result.as_ref().unwrap().contains("Handle an empty cart"), "{task:#?}");
    let (task, proof) = with("stands", OK);
    assert_eq!((task.status, proof), (TaskStatus::Done, vec!["review".to_owned(), "picture".into()]));
    // A window that draws nothing shows nothing.
    let (_, proof) = with("empty", OK);
    assert_eq!(proof, ["review"]);
    // An agent on its own has nobody else to look at it.
    let s = pictured(vec![json!({ "command": format!("{command} stands") })], OK).team(&[CLAUDE]).rules(|r| { r.review = false; r.retries = 0.0.into(); });
    window_of(&s, "stands");
    s.go("The player should play");
    assert!(s.task(1).status != TaskStatus::Done && s.told("orchestrator").concat().contains("nothing shows that its changes work"), "{:#?}", s.task(1));
}

#[test]
fn a_picture_needs_the_same_permission_as_a_command() {
    let answers = Arc::new(Mutex::new(Vec::new()));
    let heard = answers.clone();
    let s = stage(move |request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("Look at the shop")]),
        ("orchestrator", 2) => asks(vec![run(1, json!({ "agent": "claude", "kind": "look" }))]),
        ("orchestrator", _) => says(&format!("Done.{MET}")),
        ("claude", 1) => asks(vec![
            picture(json!({ "command": "node server.js", "page": "http://localhost:9/" })), picture(json!({ "command": "node server.js", "page": "http://localhost:9/" })),
            picture(json!({ "page": "a page.html" })), picture(json!({ "page": "https://example.com/" })), picture(json!({ "page": "../secret.html" })), picture(json!({})),
            picture(json!({ "file": "shot.png" })), picture(json!({ "file": "a.txt" })), picture(json!({ "command": "npm run build", "page": "a page.html" })),
        ]),
        ("claude", _) => {
            heard.lock().unwrap().extend(request.messages.iter().map(|m| m.content.clone()).filter(|text| text.starts_with("No picture") || text.starts_with("The reviewer")));
            says("Looked.")
        }
        _ => says("Nothing."),
    }).patch(StreamPatch { autonomy: Some(Autonomy::Low), ..Default::default() });
    std::fs::write(s.project("a page.html"), "<h1>Shop</h1>").unwrap();
    // The smallest PNG there is.
    let png = [137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 31, 21, 196, 137, 0, 0, 0, 13, 73, 68, 65, 84, 120, 156, 99, 250, 207, 0, 0, 2, 7, 1, 2, 154, 28, 49, 113, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130];
    std::fs::write(s.project("shot.png"), png).unwrap();
    let engine = s.engine.clone();
    let going = engine.send(&s.id, "Look", SendOptions::default()).unwrap();
    let mut wanted = Vec::new();
    for _ in 0..2 {
        let events = s.events.lock().unwrap();
        let end = Instant::now() + Duration::from_secs(20);
        while let Ok(event) = events.recv_timeout(end.saturating_duration_since(Instant::now())) {
            if let Event::CommandRequested(request) = event {
                wanted.push(request.command.clone());
                engine.answer_command(&request.id, false);
                break;
            }
        }
    }
    going.join().unwrap();
    // The same thing isn't asked twice, and what is not allowed at all isn't asked.
    assert_eq!(wanted, ["node server.js", "Open a page.html in a browser and take a picture"]);
    let answers = answers.lock().unwrap();
    let told = ["user declined", "user declined", "user declined", "Only pages on this computer", "escapes workspace root", "Say what to show", "The reviewer and the user see shot.png. It is no evidence", "a.txt is not there, or it is no PNG", "run the command with run_command first"];
    assert_eq!(answers.len(), told.len(), "{answers:#?}");
    for (answer, part) in answers.iter().zip(told) {
        assert!(answer.contains(part), "{part}: {answer}");
    }
    assert!(!s.proof(1).contains(&"picture".to_owned()));
}

#[cfg(windows)]
#[test]
fn the_orchestrator_can_look_for_itself() {
    let command = "powershell -NoProfile -ExecutionPolicy Bypass -File player.ps1 stands";
    let s = stage(move |request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("Make the player play")]),
        ("orchestrator", 2) => asks(vec![run(1, json!({ "agent": "claude", "kind": "build" }))]),
        ("orchestrator", 3) => asks(vec![picture(json!({ "command": command, "task": 1, "pictures": 2 }))]),
        ("orchestrator", _) => {
            let told = request.messages.last().unwrap();
            assert!(told.image.is_some() && told.content.starts_with("Kept as evidence for TASK-1.") && told.content.contains("Nothing in the window changed"), "{}", told.content);
            says(&format!("Done.{MET}"))
        }
        ("claude", 1) => asks(vec![write("b.txt", "one\n")]),
        ("claude", _) => says("Changed."),
        (part, _) if part.starts_with("review") => says(OK),
        other => panic!("{other:?}"),
    });
    window_of(&s, "stands");
    s.go("The player should play");
    assert_eq!(s.proof(1), ["review", "picture"]);
}

/// The program and what it started are gone when the user stops.
#[cfg(windows)]
#[test]
fn a_stop_ends_the_program_that_is_pictured() {
    let s = pictured(vec![json!({ "command": "powershell -NoProfile -ExecutionPolicy Bypass -File player.ps1 moves", "seconds": 60 })], OK);
    window_of(&s, "moves");
    let going = s.engine.send(&s.id, "Play", SendOptions::default()).unwrap();
    s.until("the picture", |event| matches!(event, Event::Step { step, .. } if step.detail.as_deref() == Some("Taking a picture")));
    std::thread::sleep(Duration::from_millis(1500));
    let at = Instant::now();
    s.engine.stop(&s.id);
    going.join().unwrap();
    assert!(at.elapsed() < Duration::from_secs(8));
    let id = s.read("pid.txt").trim().to_owned();
    assert!(!id.is_empty());
    let left = Command::new("tasklist").args(["/FI", &format!("PID eq {id}"), "/NH"]).output().unwrap();
    assert!(!String::from_utf8_lossy(&left.stdout).to_lowercase().contains("powershell"));
}
