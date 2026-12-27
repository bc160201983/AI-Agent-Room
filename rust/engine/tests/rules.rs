//! Rooms with their orchestrator switched on, and the rules the app keeps. Agents are played by the tests.

use agent_room_agents::{AgentError, Reply, Request, ToolCall};
use agent_room_core::make::StreamPatch;
use agent_room_core::model::*;
use agent_room_core::rooms::Access;
use agent_room_core::store::Store;
use agent_room_core::work::WAITS_FOR_MERGE;
use agent_room_engine::{Brain, Engine, Event, SendOptions, Timing, Waits};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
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
    for copies in [false, true] {
        let s = stage(play).repo().team(&[CLAUDE]).patch(StreamPatch { autonomy: Some(Autonomy::High), check: copies.then(|| has("good")), ..Default::default() });
        let s = s.rules(|r| r.review = false);
        s.go("Go");
        assert_eq!((s.read("b.txt").as_str(), s.project(".claude").exists()), ("new\n", false));
        let waiting: Vec<DiffProposal> = s.room().diff_proposals.iter().filter(|p| p.status == ProposalStatus::Pending).cloned().collect();
        if copies {
            assert!(waiting.is_empty() && s.told("claude").last().unwrap().contains("only the user may change it here"));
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
        ("orchestrator", _) => says(&format!("Done.{MET}")),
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
    let steps: Vec<_> = s.room().messages.iter().flat_map(|m| m.steps().to_vec()).filter_map(|s| s.detail).collect();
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

#[test]
fn a_room_can_work_on_a_branch_of_its_own() {
    let s = stage(|request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![add("One\nTwo")]),
        // Both at once, each in its own copy.
        ("orchestrator", 2) => asks(vec![run(1, json!({ "agent": "claude" })), run(2, json!({ "agent": "gemini" }))]),
        ("orchestrator", _) => says(&format!("Done.{MET}")),
        (who, _) if who.starts_with("review") => {
            std::thread::sleep(Duration::from_millis(700));
            says(OK)
        }
        (who, _) if request.messages.len() == 1 => asks(vec![write(&format!("{who}.txt"), "x\n")]),
        _ => says("Changed."),
    })
    .repo()
    .patch(StreamPatch { parallel: Some(2), branch: Some(WorkstreamBranch { mode: BranchMode::Local, name: Some("agents/shop".into()), ..Default::default() }), ..Default::default() });
    s.go("Go");
    assert!(s.stream().tasks.iter().all(|t| t.status == TaskStatus::Done), "{:?}", s.stream().tasks);
    let folder = s.project("");
    let on_branch = git(&folder, &["ls-tree", "--name-only", "agents/shop"]);
    assert!(on_branch.contains("claude.txt") && on_branch.contains("gemini.txt"), "{on_branch}");
    // The user's own branch is as it was.
    assert_eq!(git(&folder, &["ls-tree", "--name-only", "main"]).trim(), "a.txt");
    // While the first one was being reviewed, the other said that it waits, and its merge counts from when it could begin.
    s.until("a task to wait for the other", |e| matches!(e, Event::Step { step, .. } if step.target == "git merge agents/shop" && step.detail.as_deref() == Some(WAITS_FOR_MERGE)));
    let room = s.room();
    let steps = |start: &str| room.messages.iter().flat_map(|m| m.steps()).filter(|step| step.target.starts_with(start)).cloned().collect::<Vec<_>>();
    let (begins, ends) = (steps("git merge agents/shop"), steps("git merge TASK-"));
    assert!(begins.len() == 2 && ends.len() == 2 && begins.iter().all(|step| step.detail.as_deref() == Some("Up to date with agents/shop")));
    assert!(begins.iter().map(|step| *step.started_at).fold(0.0, f64::max) >= ends.iter().map(|step| *step.finished_at.unwrap()).fold(f64::MAX, f64::min));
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
