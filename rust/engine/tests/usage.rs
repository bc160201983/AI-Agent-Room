//! Whether the app's records agree with what the providers count, also with agents side by side, failures, stops,
//! summaries and restarts. The providers are played here: each keeps a bill of its own and a cache that serves what is
//! the same from the start, and reports in the words of the real one.

use agent_room_agents::{AgentError, Reply, Request, Role, Spent, ToolCall};
use agent_room_core::ledger::{Audit, Ended, Money, Purpose, Totals, Way, group};
use agent_room_core::make::WorkstreamSetup;
use agent_room_core::model::*;
use agent_room_core::rooms::Access;
use agent_room_core::store::Store;
use agent_room_core::usage::{Count, Report, Source};
use agent_room_engine::{Brain, Engine, Event, Outcome, SendOptions, Timing, Waits};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const MS: fn(u64) -> Duration = Duration::from_millis;
const MET: &str = "\n<<<RUN_ENDS: goal met>>>";
type Play = dyn Fn(&Request, &str, usize) -> Result<Reply, AgentError> + Send + Sync;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Bill {
    requests: u64,
    input: u64,
    cached: u64,
    output: u64,
    hidden: u64,
    /// In millionths of a dollar.
    usd: f64,
}

struct Providers {
    play: Box<Play>,
    rounds: Mutex<HashMap<String, usize>>,
    /// What each of them was sent before, in parts.
    sent: Mutex<HashMap<ProviderId, Vec<Vec<String>>>>,
    bills: Mutex<BTreeMap<ProviderId, Bill>>,
}

fn parts(request: &Request) -> Vec<String> {
    let tools = if request.tools.is_empty() { &request.closed_tools } else { &request.tools };
    let mut parts = vec![tools.iter().map(|t| format!("{}{}{}", t.name, t.description, t.parameters)).collect::<String>(), request.system_prompt.clone()];
    parts.extend(request.messages.iter().map(|m| {
        let who = match m.role { Role::User => "u", Role::Assistant => "a", Role::Tool => "t" };
        format!("{who}{}{}", m.content, m.tool_calls.iter().map(|c| format!("{}{:?}", c.name, c.arguments)).collect::<String>())
    }));
    parts
}

fn size(parts: &[String]) -> u64 {
    parts.iter().map(|p| p.len() as u64).sum::<u64>() / 4
}

impl Providers {
    /// Counts a request the way its provider does, and writes the report that it would send.
    fn count(&self, request: &Request, written: &str) -> Report {
        let now = parts(request);
        let (input, output, hidden) = (size(&now), written.len() as u64 / 4 + 31, 30);
        let cached = {
            let mut sent = self.sent.lock().unwrap();
            let before = sent.entry(request.provider.clone()).or_default();
            let same = before.iter().map(|old| old.iter().zip(&now).take_while(|(a, b)| a == b).count()).max().unwrap_or(0);
            before.push(now.clone());
            size(&now[..same])
        };
        let new = input - cached;
        let (source, usd, raw) = match request.provider {
            // Claude leaves the cache out of its input, and writes everything new to the cache.
            ProviderId::Claude => {
                let usd = 3.0 + cached as f64 * 0.2 + (new - 3.min(new)) as f64 * 5.0 + (output as f64) * 20.0 + 3.min(new) as f64 * 4.0 - 3.0;
                (Source::ClaudeCli, usd, json!({ "total_cost_usd": usd / 1e6, "modelUsage": { "claude-opus-5-5": { "inputTokens": 3.min(new), "cacheReadInputTokens": cached, "cacheCreationInputTokens": new - 3.min(new), "outputTokens": output } } }))
            }
            // OpenAI's input has the cache in it, and its output the hidden reasoning.
            ProviderId::ChatGpt => (Source::Codex, 0.0, json!({ "input_tokens": input, "cached_input_tokens": cached, "output_tokens": output, "reasoning_output_tokens": hidden })),
            // Gemini CLI leaves the thinking out of the output, and has it in the total.
            ProviderId::Gemini => (Source::GeminiCli, 0.0, json!({ "input_tokens": input, "cached": cached, "output_tokens": output - hidden, "total_tokens": input + output })),
            _ => {
                let usd = new as f64 * 2.0 + cached as f64 * 0.5 + output as f64 * 8.0;
                (Source::OpenAi, usd, json!({ "prompt_tokens": input, "prompt_tokens_details": { "cached_tokens": cached }, "completion_tokens": output, "completion_tokens_details": { "reasoning_tokens": hidden }, "total_tokens": input + output, "cost": usd / 1e6 }))
            }
        };
        let mut bills = self.bills.lock().unwrap();
        let bill = bills.entry(request.provider.clone()).or_default();
        let hidden = if source == Source::ClaudeCli { 0 } else { hidden };
        *bill = Bill { requests: bill.requests + 1, input: bill.input + input, cached: bill.cached + cached, output: bill.output + output, hidden: bill.hidden + hidden, usd: bill.usd + usd };
        Report::new(source, raw).unwrap()
    }
}

impl Brain for Providers {
    fn complete(&self, request: &Request) -> Result<Reply, AgentError> {
        let system = &request.system_prompt;
        let part = if system.contains("=== SIDE CHAT ===") { "side" } else if system.contains("You are the ORCHESTRATOR") { "orchestrator" } else if system.starts_with("Distill") { "summary" } else if system.contains("You review the work") || system.starts_with("Review this diff") { "review" } else { request.provider.as_str() }.to_owned();
        let round = {
            let mut rounds = self.rounds.lock().unwrap();
            let round = rounds.entry(part.clone()).or_default();
            *round += 1;
            *round
        };
        match (self.play)(request, &part, round) {
            Ok(reply) => {
                let report = self.count(request, &reply.text);
                let usage = report.usage();
                let model = if request.provider == ProviderId::Claude { "claude-opus-5-5 (CLI)" } else { "" };
                Ok(Reply { input_tokens: usage.input.known().unwrap(), output_tokens: usage.output.known().unwrap(), raw_model: model.into(), cost_usd: report.stated_usd().filter(|_| report.source == Source::OpenAi), spent: Spent { usage, report: Some(report), ..Default::default() }, ..reply })
            }
            // It broke off after the provider had read the request.
            Err(error) if error.message.contains("Broke off") => {
                let report = self.count(request, "");
                Err(AgentError { spent: Some(Box::new(Spent { usage: report.usage(), report: Some(report), ..Default::default() })), ..error })
            }
            Err(error) => Err(error),
        }
    }
}

struct Stage {
    dir: tempfile::TempDir,
    store: Arc<Store>,
    engine: Arc<Engine>,
    providers: Arc<Providers>,
    events: Arc<Mutex<Vec<Event>>>,
    id: String,
}

fn engine(dir: &tempfile::TempDir, brain: Arc<Providers>, events: Arc<Mutex<Vec<Event>>>) -> (Arc<Store>, Arc<Engine>) {
    let store = Arc::new(Store::open(dir.path().join("data"), Access::ReadWrite));
    let timing = Timing { waits: Waits { limit: vec![MS(40)], outage: vec![MS(40)], other: vec![MS(20), MS(20)], look: MS(10) }, summary: MS(2000) };
    let engine = Engine::with_timing(store.clone(), brain, Arc::new(|_| Some("key".into())), Arc::new(move |_, event| events.lock().unwrap().push(event)), timing);
    (store, engine)
}

fn stage(play: impl Fn(&Request, &str, usize) -> Result<Reply, AgentError> + Send + Sync + 'static) -> Stage {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("project")).unwrap();
    std::fs::write(dir.path().join("project").join("a.txt"), "one\n").unwrap();
    let providers = Arc::new(Providers { play: Box::new(play), rounds: Mutex::default(), sent: Mutex::default(), bills: Mutex::default() });
    let events = Arc::new(Mutex::new(vec![]));
    let (store, engine) = engine(&dir, providers.clone(), events.clone());
    let id = store.create_room("Shop", Some(dir.path().join("project").display().to_string()), false).unwrap().id.clone();
    Stage { dir, store, engine, providers, events, id }
}

impl Stage {
    fn settings(self, change: impl FnOnce(&mut AppSettings)) -> Self {
        let mut settings = self.store.settings();
        change(&mut settings);
        self.store.save_settings(&settings).unwrap();
        self
    }

    fn stream(self, agents: &[ProviderId]) -> Self {
        let choice = |id: &ProviderId| AgentChoice { provider_id: id.clone(), model: "default".into(), ..Default::default() };
        let setup = WorkstreamSetup { name: "Shop".into(), workspace_path: self.room().workspace_path.clone(), goal: "Fix the cart".into(), orchestrator: choice(&ProviderId::Gemini),
            agents: agents.iter().map(choice).collect(), parallel: agents.len() as u32, autonomy: Autonomy::High, ..Default::default() };
        let id = self.store.create_workstream(&setup).unwrap().id.clone();
        Stage { id, ..self }
    }

    fn room(&self) -> Arc<Room> {
        self.store.room(&self.id).unwrap().unwrap()
    }

    fn go(&self, text: &str) {
        self.engine.send(&self.id, text, SendOptions::default()).unwrap().join().unwrap();
    }

    /// Closes the app and opens it again.
    fn restart(self) -> Self {
        let (store, engine) = engine(&self.dir, self.providers.clone(), self.events.clone());
        Stage { store, engine, ..self }
    }

    fn totals(&self) -> Totals {
        Totals::of(&self.engine.meter.ledger.read().entries)
    }

    /// Every provider's bill has to say the same as the app's records.
    fn agrees(&self) -> Audit {
        let book = self.engine.meter.ledger.read();
        assert_eq!((book.damaged, book.problem.as_deref()), (0, None));
        let ours: BTreeMap<ProviderId, Bill> = group(&book.entries.iter().filter(|e| !e.usage.is_missing()).cloned().collect::<Vec<_>>(), |e| Some(e.agent.clone())).into_iter().map(|(agent, t)| {
            let usd = if matches!(agent, ProviderId::ChatGpt | ProviderId::Gemini) { 0.0 } else { t.usd.values().sum::<f64>() * 1e6 };
            (agent, Bill { requests: t.requests, input: t.input.tokens, cached: t.cached.tokens, output: t.output.tokens, hidden: t.reasoning.tokens, usd: usd.round() })
        }).collect();
        let theirs: BTreeMap<_, _> = self.providers.bills.lock().unwrap().iter().map(|(id, bill)| (id.clone(), Bill { usd: bill.usd.round(), ..*bill })).collect();
        // Each entry is kept to a millionth of a dollar, so a sum can be off by half of one for each request.
        assert_eq!(ours.len(), theirs.len());
        for (agent, bill) in &theirs {
            let mine = &ours[agent];
            assert!((mine.usd - bill.usd).abs() <= bill.requests as f64, "{agent}: {} and {}", mine.usd, bill.usd);
            assert_eq!(Bill { usd: 0.0, ..*mine }, Bill { usd: 0.0, ..*bill }, "{agent}");
        }
        let audit = Audit::of(&book.entries);
        assert_eq!(audit.differs, vec![]);
        audit
    }
}

fn call(name: &str, args: Value) -> ToolCall {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    ToolCall { id: format!("c{}", NEXT.fetch_add(1, Ordering::Relaxed)), name: name.into(), arguments: args.as_object().unwrap().clone(), ..Default::default() }
}

fn says(text: &str) -> Result<Reply, AgentError> {
    Ok(Reply { text: text.into(), ..Default::default() })
}

fn asks(calls: Vec<ToolCall>) -> Result<Reply, AgentError> {
    Ok(Reply { tool_calls: calls, ..Default::default() })
}

fn write(path: &str, text: &str) -> ToolCall {
    call("propose_file_edit", json!({ "path": path, "new_content": text }))
}

#[test]
fn agents_side_by_side_with_failures_add_up_to_the_providers_bills() {
    let s = stage(|request, part, round| match (part, round) {
        ("orchestrator", 1) => asks(vec![call("add_tasks", json!({ "tasks": "One\nTwo" }))]),
        ("orchestrator", 2) => asks((1..=2).map(|n| call("run_task", json!({ "task": n, "instructions": "Go", "agent": if n == 1 { "claude" } else { "chatgpt" } }))).collect()),
        ("orchestrator", 3) => Err(AgentError { rate_limit: true, ..AgentError::retryable("Limit reached") }),
        ("orchestrator", _) => says(&format!("Done.{MET}")),
        // One breaks off in the middle, which still costs, and one never gets through.
        ("claude", 3) => Err(AgentError::retryable("Broke off")),
        ("chatgpt", 2) => Err(AgentError { outage: true, ..AgentError::retryable("Overloaded") }),
        (_, n) if n < 7 => {
            thread::sleep(MS(10));
            asks(vec![write(&format!("{}{n}.txt", request.provider), &"text ".repeat(200))])
        }
        _ => says("Finished."),
    }).stream(&[ProviderId::Claude, ProviderId::ChatGpt]);
    s.go("Go");
    assert!(s.room().tasks().iter().all(|t| t.status == TaskStatus::Done), "{:?}", s.room().tasks());
    let audit = s.agrees();
    assert_eq!((audit.no_report, audit.matches + audit.no_total), (2, s.totals().requests - 2));

    let book = s.engine.meter.ledger.read();
    let totals = s.totals();
    assert_eq!((totals.failed, totals.retries, totals.stopped), (3, 3, 0));
    let by = |purpose| Totals::of(book.entries.iter().filter(|e| e.purpose == purpose)).requests;
    assert_eq!((by(Purpose::Orchestrator), by(Purpose::Task), by(Purpose::Answer)), (4, 14, 0));
    let tasks = group(&book.entries, |e| e.task.clone());
    assert_eq!(tasks.iter().map(|(_, t)| t.requests).sum::<u64>(), 14);
    assert!(book.entries.iter().all(|e| e.workstream && e.room == s.id && e.ms >= 0.0 && e.message.is_some()));
    // A plan's worth is never a charge.
    assert_eq!((totals.charged(), totals.billed()), (None, None));
    assert!(totals.worth().unwrap() > 0.0 && *s.store.costs().total_cost_usd == 0.0);

    // The same after the app was closed.
    let s = s.restart();
    assert_eq!(s.totals(), totals);
    s.agrees();
}

#[test]
fn a_run_with_many_changes_is_served_from_the_cache() {
    let s = stage(|_, _, round| match round {
        1..=14 => asks(vec![write(&format!("{round}.txt"), &"words ".repeat(300)), call("record_dead_end", json!({ "dead_end": format!("Way {round} does not work") })), call("update_memory", json!({ "add_decision": format!("Use way {round}") }))]),
        _ => says("Done."),
    }).settings(|s| {
        s.auto_apply_edits = true;
        s.auto_review_edits = false;
        s.max_tool_steps = 15.0.into();
    });
    s.go("Do it");
    s.agrees();
    let totals = s.totals();
    assert_eq!((totals.requests, totals.cached.missing), (15, 0));
    // Every request after the first is served all that it repeats, although the shared memory changed at every step.
    let entries = s.engine.meter.ledger.read().entries;
    for pair in entries.windows(2) {
        let (before, now) = (pair[0].usage.input.known().unwrap(), pair[1].usage.cached.known().unwrap());
        assert!(now + 20 >= before, "{now} of {before}");
    }
    assert!(totals.cache_hit().unwrap() > 0.8 && totals.saved.unwrap() > 0.0, "{:?}", totals.cache_hit());
}

#[test]
fn paid_apis_are_charges_and_count_towards_the_budget() {
    let s = stage(|request, _, round| match (request.provider.clone(), round) {
        (ProviderId::OpenRouter, 1) => asks(vec![call("read_file", json!({ "path": "a.txt" }))]),
        (ProviderId::OpenRouter, 2) => Err(AgentError::new("Broke off")),
        _ => says("Done."),
    }).settings(|s| {
        for config in s.providers.values_mut() {
            config.enabled = config.id == ProviderId::OpenRouter;
            config.mode = ConnectionMode::Api;
        }
        s.providers.get_mut(&ProviderId::OpenRouter).unwrap().model = "some/model".into();
    });
    s.store.change(&s.id, |room| -> Outcome<()> { room.lead_provider = ProviderId::OpenRouter; Ok(()) }).unwrap();
    s.go("Go");
    s.agrees();
    let totals = s.totals();
    assert_eq!((totals.requests, totals.failed, totals.worth(), totals.billed(), totals.unpriced()), (2, 1, None, None, 0));
    // The failed request was charged, so it counts towards the budget as well.
    assert_eq!(totals.charged(), Some(*s.store.costs().total_cost_usd));
    let entries = s.engine.meter.ledger.read().entries;
    assert!(entries[1].money == Money::Charged && entries[1].ended == Ended::Failed && entries[1].usd.unwrap() > 0.0);
    s.go("Again");
    assert_eq!(s.totals().charged(), Some(*s.store.costs().total_cost_usd));
}

#[test]
fn work_and_figures_survive_automatic_summaries() {
    let s = stage(|request, part, round| match part {
        "summary" if round == 2 => Err(AgentError::retryable("Broke off")),
        // It forgets the rules, and says nothing about what is left.
        "summary" => says("## Objective\nA shop\n## Done\nSome of it"),
        _ => {
            assert!(!request.system_prompt.contains("KEPT BY") || request.system_prompt.contains("- Never touch the payment code."), "the rule was lost");
            says(&"A long answer about the work. ".repeat(60))
        }
    }).settings(|s| s.context_budget_tokens = 4000.0.into());
    s.go("Build the shop. Never touch the payment code.");
    for n in 0..40 {
        s.go(&format!("Step {n}"));
    }
    s.agrees();
    let (book, room) = (s.engine.meter.ledger.read(), s.room());
    let markers = room.messages.iter().filter(|m| m.compaction_marker.is_some()).count();
    assert!(markers > 4 && book.compactions.len() == markers, "{markers} and {}", book.compactions.len());
    assert_eq!(room.messages.iter().filter(|m| m.role == MessageRole::User).count(), 41, "nothing is gone from the room");
    for made in &book.compactions {
        let (before, after) = (made.before.known().unwrap(), made.after.known().unwrap());
        assert!(before > after && made.automatic && made.limit == Some(4000.0) && made.parts > 0, "{made:?}");
        assert!(made.kept.iter().any(|k| k == "1 rule word for word") && !made.requests.is_empty());
        // What the summary cost is in the records of its requests.
        assert!(made.requests.iter().all(|id| book.entries.iter().any(|e| e.id == *id && e.purpose == Purpose::Summary)));
    }
    let quick = book.compactions.iter().filter(|c| c.way == Way::Quick).count();
    // The second summary broke off. Another agent wrote it, as a retry.
    let retried: Vec<_> = book.entries.iter().filter(|e| e.purpose == Purpose::Summary && e.retry()).collect();
    assert!(quick == 0 && retried.len() == 1 && retried[0].stands_in_for.is_some());
    let brief = &room.memory.rolling_brief;
    assert!(brief.contains("- Build the shop. Never touch the payment code.") && brief.contains("The summary says nothing about: constraints") && brief.matches("KEPT BY THE APP").count() == 1, "{brief}");
}

#[test]
fn stopping_and_going_on_loses_nothing() {
    let s = stage(|request, _, round| match round {
        2 => {
            while !request.cancel.is_set() {
                thread::sleep(MS(5));
            }
            Err(AgentError { message: "Broke off".into(), ..AgentError::stopped() })
        }
        1 | 3 => asks(vec![write(&format!("{round}.txt"), "text")]),
        _ => says("Done."),
    }).settings(|s| s.auto_review_edits = false);
    let run = s.engine.send(&s.id, "Go", SendOptions::default()).unwrap();
    while s.providers.rounds.lock().unwrap().get("claude") != Some(&2) {
        thread::sleep(MS(5));
    }
    s.engine.stop(&s.id);
    run.join().unwrap();
    let s = s.restart();
    s.go("Go on");
    s.agrees();
    let entries = s.engine.meter.ledger.read().entries;
    assert_eq!(entries.iter().map(|e| (e.ended, e.attempt)).collect::<Vec<_>>(), [(Ended::Answered, 1), (Ended::Stopped, 1), (Ended::Answered, 1), (Ended::Answered, 1)]);
    assert_eq!(group(&entries, |e| Some(e.session.clone())).len(), 2);
    assert!(s.events.lock().unwrap().iter().filter(|e| matches!(e, Event::Used(_))).count() == 4);
}

#[test]
fn a_council_and_a_review_have_their_own_figures() {
    let s = stage(|_, part, _| match part {
        "review" => says("VERDICT: APPROVED\nGood."),
        _ => says("I would use a map."),
    });
    s.engine.send(&s.id, "How?", SendOptions { mode: Some(CollaborationMode::Council), ..Default::default() }).unwrap().join().unwrap();
    s.agrees();
    let entries = s.engine.meter.ledger.read().entries;
    let by = |purpose| entries.iter().filter(|e| e.purpose == purpose).map(|e| e.agent.clone()).collect::<Vec<_>>();
    assert_eq!((by(Purpose::Council).len(), by(Purpose::Judge).len(), entries.len()), (3, 1, 4));
}

#[test]
fn a_limit_of_the_users_own_holds_an_agent_back() {
    let limit = |stop| move |s: &mut AppSettings| {
        let limit = UsageLimit { tokens: 2500.0.into(), hours: 5.0.into(), stop, ..Default::default() };
        s.usage_limits = Some(UsageLimits { agents: [(ProviderId::Claude, limit)].into(), ..Default::default() });
    };
    let alerts = |s: &Stage| s.events.lock().unwrap().iter().filter_map(|e| match e { Event::UsageAlert(alert) => Some(alert.title.clone()), _ => None }).collect::<Vec<_>>();
    let s = stage(|_, _, _| says(&"word ".repeat(300))).settings(limit(true));
    for n in 0..6 {
        s.go(&format!("Question {n} {}", "about it ".repeat(150)));
    }
    s.agrees();
    // Another agent answers from then on, after a restart as well.
    let who: Vec<_> = s.room().messages.iter().filter(|m| m.role == MessageRole::Assistant).map(|m| m.provider_id.clone().unwrap()).collect();
    let own = who.iter().take_while(|id| **id == ProviderId::Claude).count();
    assert!(own > 0 && own < 6 && who[own..].iter().all(|id| *id == ProviderId::ChatGpt), "{who:?}");
    assert_eq!(alerts(&s).last().unwrap(), "Claude reached your limit");
    let s = s.restart();
    s.go("One more");
    assert_eq!(s.room().messages.last().unwrap().provider_id, Some(ProviderId::ChatGpt));
    let count = alerts(&s).len();
    // Raising the limit counts right away.
    let s = s.settings(|s| s.usage_limits.as_mut().unwrap().agents.get_mut(&ProviderId::Claude).unwrap().tokens = 1e9.into());
    s.go("And now?");
    assert_eq!((s.room().messages.last().unwrap().provider_id.clone(), alerts(&s).len()), (Some(ProviderId::Claude), count));

    // Only being told about it changes nothing else.
    let s = stage(|_, _, _| says(&"word ".repeat(300))).settings(limit(false));
    for n in 0..6 {
        s.go(&format!("Question {n} {}", "about it ".repeat(150)));
    }
    assert!(s.room().messages.iter().filter(|m| m.role == MessageRole::Assistant).all(|m| m.provider_id == Some(ProviderId::Claude)));
    assert_eq!(alerts(&s).last().unwrap(), "Claude went over your limit");
}

#[test]
fn long_work_that_is_shortened_is_written_down() {
    let s = stage(|request, _, round| match round {
        1..=70 => asks(vec![call("read_file", json!({ "path": format!("{round}.txt") }))]),
        _ => {
            assert!(request.messages[0].content.contains("Do it, but never delete a file."));
            says("Done.")
        }
    }).settings(|s| {
        s.max_tool_steps = 80.0.into();
        s.providers.values_mut().for_each(|p| p.enabled = p.id == ProviderId::Claude);
    });
    for n in 1..=70 {
        std::fs::write(s.dir.path().join("project").join(format!("{n}.txt")), format!("{n} ").repeat(6000)).unwrap();
    }
    s.go("Do it, but never delete a file.");
    s.agrees();
    let book = s.engine.meter.ledger.read();
    assert!(!book.compactions.is_empty() && book.compactions.iter().all(|c| c.way == Way::Steps && c.agent == Some(ProviderId::Claude) && c.limit == Some(100_000.0)));
    assert!(book.compactions.iter().all(|c| c.before.known() > c.after.known() && matches!(c.before, Count::About(n) if n > 100_000)));
    // Only the requests right after a shortening lose the cache.
    let lost = book.entries.iter().skip(1).filter(|e| e.usage.cached.known() < Some(e.usage.input.known().unwrap() / 2)).count();
    assert!(lost <= book.compactions.len() + 1, "{lost} and {}", book.compactions.len());
}

