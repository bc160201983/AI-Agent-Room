//! What the app itself makes sure of while an orchestrator works: evidence, order, limits and measurements.

use crate::catalog::{effort_ending, effort_levels, pattern, uses_agy};
use crate::context::js_start;
use crate::json::Num;
use crate::model::*;
use crate::rooms::now_ms;

/// Measurements that are kept.
pub const MOST_BENCHMARKS: usize = 300;

/// The rules a room starts with when its orchestrator is switched on.
pub fn usual_rules() -> StreamRules {
    StreamRules { evidence: true, review: true, retries: 2.0.into(), recover: true, ..Default::default() }
}

pub fn proof(kind: ProofKind, text: impl Into<String>) -> Proof {
    Proof { kind, text: js_start(&text.into(), 300).into(), at: now_ms().into(), ..Default::default() }
}

pub fn picture_proof(picture: &Picture) -> Proof {
    Proof { picture: Some(picture.set.clone()), ..proof(ProofKind::Picture, picture.shows.clone()) }
}

/// Whether a command that worked says anything about the work. Printing a word doesn't.
pub fn shows_something(command: &str) -> bool {
    pattern!(EMPTY, r#"(?ix)^\s*(powershell(\.exe)?\s+(-\w+\s+)*(-c(ommand)?\s+)?["']?)?(echo|cd|chdir|pwd|dir|ls|cls|clear|true|exit|rem|type|cat|get-content|get-childitem|get-location|write-output|write-host|sleep|start-sleep|whoami|hostname|date|git\s+(status|log|show|branch|add|commit|config|remote|rev-parse)|(node|npm|python3?|cargo|git|go|dotnet)\s+(--version|-v))\b"#);
    !command.trim().is_empty() && !EMPTY.is_match(command)
}

/// Why the evidence isn't enough, or nothing when it is.
pub fn missing_proof(rules: &StreamRules, check: &str, changed: bool, proof: &[Proof]) -> Option<&'static str> {
    let has = |kind: ProofKind| proof.iter().any(|p| p.kind == kind);
    if changed && rules.review && !has(ProofKind::Review) {
        return Some("no other agent has approved its changes");
    }
    if changed && !check.is_empty() && !has(ProofKind::Check) {
        return Some("its check has not passed");
    }
    if !rules.evidence {
        return None;
    }
    // The app can't tell what a picture shows, so somebody has to look at it.
    if changed && ![ProofKind::Check, ProofKind::Command, ProofKind::Review, ProofKind::Benchmark].into_iter().any(has) {
        return Some("nothing shows that its changes work: no check, test or review passed after them");
    }
    proof.is_empty().then_some("nothing shows what was done: no file was read, no command worked and no team answered")
}

/// After this many refusals of an agent's work on a task, somebody else does it.
pub const MOST_REFUSALS: usize = 2;
/// This many tasks in a row may only look, test or measure. Then something has to be built.
pub const MOST_LOOKS: usize = 2;
/// After this many tasks in a row on the same tests or tools, what was on the list before them comes first.
pub const MOST_TOOLING: usize = 3;
/// Refusals that are kept for one task.
const KEPT_REFUSALS: usize = 20;

fn refusals<'a>(task: &'a WorkstreamTask, agent: &'a AgentChoice) -> impl Iterator<Item = &'a Refusal> {
    task.refused.iter().flatten().filter(|r| r.agent == agent.provider_id && r.model == agent.model)
}

/// Whether an agent's work on a task was refused so often that somebody else has to do it. Another model of it counts
/// as somebody else. An agent that works alone gets twice as many tries, because nobody can take over.
pub fn is_out(task: &WorkstreamTask, agent: &AgentChoice, team: &[AgentChoice]) -> bool {
    refusals(task, agent).count() >= if team.len() > 1 { MOST_REFUSALS } else { MOST_REFUSALS * 2 }
}

/// Whether nobody on the team is left for a task.
pub fn all_out(task: &WorkstreamTask, team: &[AgentChoice]) -> bool {
    !team.is_empty() && team.iter().all(|agent| is_out(task, agent, team))
}

pub fn refuse(task: &mut WorkstreamTask, agent: &AgentChoice, why: &str) {
    let list = task.refused.get_or_insert_default();
    list.push(Refusal { agent: agent.provider_id.clone(), model: agent.model.clone(), why: js_start(why, 6000).into(), at: now_ms().into(), ..Default::default() });
    let extra = list.len().saturating_sub(KEPT_REFUSALS);
    list.drain(..extra);
}

/// What a task is for. Without a word about it, its title says so.
pub fn task_kind(task: &WorkstreamTask) -> TaskKind {
    pattern!(LOOKS, r"(?i)^\W*(obtain\s+)?(independent(ly)?\s+(\w+\s+){0,2})?(re-?)?(analy[sz]e|assess|audit|benchmark|break down|capture|check|compare|confirm|determine|diagnose|discover|evaluate|examine|explain|explore|find|identify|inspect|investigate|locate|look|map|measure|observe|profile|prove|read|reproduce|research|review|run|study|survey|test|time|trace|understand|validate|verify)\b");
    pattern!(BUILDS, r"(?i)\b(and|then|,|&|\+)\s+(then\s+)?(add|apply|build|change|correct|create|fix|implement|improve|make|reduce|remove|repair|replace|rewrite|shorten|speed up|update|write)\b");
    match &task.kind {
        Some(kind) if kind.known() => kind.clone(),
        _ if LOOKS.is_match(&task.title) && !BUILDS.is_match(&task.title) => TaskKind::Look,
        _ => TaskKind::Build,
    }
}

/// How many finished tasks built something, how many only looked, and how many of those came last in a row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub built: usize,
    pub looked: usize,
    pub in_a_row: usize,
}

pub fn progress(tasks: &[WorkstreamTask]) -> Progress {
    let mut done: Vec<&WorkstreamTask> = tasks.iter().filter(|t| t.status == TaskStatus::Done).collect();
    done.sort_by(|a, b| a.finished_at.map_or(0.0, |t| *t).total_cmp(&b.finished_at.map_or(0.0, |t| *t)));
    let looked = |t: &&&WorkstreamTask| task_kind(t) == TaskKind::Look;
    let looks = done.iter().filter(looked).count();
    // Looking that was given up took its time as well. Otherwise a task that is never accepted would not count at all.
    let at = |t: &WorkstreamTask| t.finished_at.or(t.started_at).map_or(0.0, |t| *t);
    let mut worked: Vec<&WorkstreamTask> = tasks.iter().filter(|t| t.status == TaskStatus::Done || (t.status == TaskStatus::Blocked && t.started_at.is_some() && looked(&t))).collect();
    worked.sort_by(|a, b| at(a).total_cmp(&at(b)));
    Progress { built: done.len() - looks, looked: looks, in_a_row: worked.iter().rev().take_while(|t| looked(t)).count() }
}

/// How many commands in a row an agent may run without changing anything: when it hears that it is time to build or to
/// report, and when no more of them run. Measuring takes a few more when that is what the task is for.
pub fn command_limits(kind: &TaskKind) -> (usize, usize) {
    if *kind == TaskKind::Look { (15, 30) } else { (8, 20) }
}

/// An agent with the reasoning for its work. More than High is for hard tasks, unless the user wants it at all times.
pub fn with_pace(settings: &AppSettings, rules: Option<&StreamRules>, choice: &AgentChoice, hard: bool) -> AgentChoice {
    if !hard && rules.is_some_and(|r| r.full_effort != Some(true)) { everyday_effort(settings, choice) } else { choice.clone() }
}

/// The settings for a workstream's work that isn't a task, whoever does it.
pub fn paced_settings(settings: &AppSettings, rules: Option<&StreamRules>) -> AppSettings {
    let mut all = settings.clone();
    for (id, cfg) in &mut all.providers {
        let own = AgentChoice { provider_id: id.clone(), model: cfg.model.clone(), reasoning_effort: cfg.reasoning_effort.clone(), ..Default::default() };
        cfg.reasoning_effort = with_pace(settings, rules, &own, false).reasoning_effort;
    }
    all
}

/// An agent with the reasoning for everyday work: what the user chose, but High at the most.
fn everyday_effort(settings: &AppSettings, choice: &AgentChoice) -> AgentChoice {
    let Some(cfg) = settings.providers.get(&choice.provider_id) else { return choice.clone() };
    let agy = uses_agy(cfg.cli_path.as_deref());
    // Antigravity's models can have their level in the name. Otherwise an agent left on Auto decides that itself.
    let named = effort_ending(&choice.model).filter(|_| cfg.id == ProviderId::Gemini && cfg.mode == ConnectionMode::Cli && agy);
    let chosen = if choice.reasoning_effort == ReasoningEffort::Default { named.unwrap_or_default() } else { choice.reasoning_effort.clone() };
    let too_much = |level: &ReasoningEffort| matches!(level, ReasoningEffort::XHigh | ReasoningEffort::Max);
    if !too_much(&chosen) {
        return choice.clone();
    }
    let levels = effort_levels(&choice.provider_id, &cfg.mode, &choice.model, agy);
    match levels.into_iter().rfind(|level| *level != ReasoningEffort::Default && !too_much(level)) {
        Some(level) => AgentChoice { reasoning_effort: level, ..choice.clone() },
        None => choice.clone(),
    }
}

/// Whether a file only tests, measures or helps along the way, going by its folder and its name.
pub fn helps_only(path: &str) -> bool {
    pattern!(FOLDER, r"(?i)(^|[/\\])(\.?te?mp|__tests__|bench(es|marks?)?|build|diagnostics?|dist|e2e|out|probes?|specs?|target|testing|tests?|tools)[/\\]");
    pattern!(NAME, r"(?i)(^|[/\\])((bench|benchmark|probe|tests?)([_-][^/\\]*)?|[^/\\]*[._-](bench|benchmark|probe|spec|tests?))\.\w+$");
    FOLDER.is_match(path) || NAME.is_match(path)
}

/// Notes, logs and results say nothing about what a task was for.
fn is_note(path: &str) -> bool {
    pattern!(NOTE, r"(?i)\.(csv|log|md|rst|txt)$");
    NOTE.is_match(path)
}

/// The files a task changed, without notes and logs, and when it last did.
fn changed_files(room: &Room, task_id: &str) -> (Vec<String>, f64) {
    let (mut files, mut last) = (vec![], 0.0f64);
    for message in room.messages.iter().filter(|m| m.workstream.as_ref().is_some_and(|w| w.task_id.as_deref() == Some(task_id))) {
        for step in message.steps().iter().filter(|s| s.kind == WorkKind::Edit && s.state == StepState::Done && !is_note(&s.target)) {
            last = last.max(*step.started_at);
            let file = step.target.replace('\\', "/");
            if !files.contains(&file) {
                files.push(file);
            }
        }
    }
    (files, last)
}

/// Whether a task changed nothing but tests and tools, whatever it was called. Then it built nothing for the goal.
pub fn only_helped(room: &Room, task_id: &str) -> bool {
    let files = changed_files(room, task_id).0;
    !files.is_empty() && files.iter().all(|f| helps_only(f))
}

/// The latest tasks in a row that worked on the same tests or tools and on nothing of the project itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tooling {
    /// The ids of the tasks, the latest first.
    pub tasks: Vec<String>,
    /// The files, the ones most of the tasks changed first.
    pub files: Vec<String>,
}

pub fn tooling(room: &Room) -> Tooling {
    // The user may well want those tools. What was done before their last message doesn't count.
    let asked = room.messages.iter().rev().find(|m| m.role == MessageRole::User && m.compaction_marker.is_none()).map_or(0.0, |m| *m.timestamp);
    let mut worked: Vec<(&WorkstreamTask, Vec<String>, f64)> = room.tasks().iter().map(|t| {
        let (files, at) = changed_files(room, &t.id);
        (t, files, at)
    }).filter(|(_, files, at)| !files.is_empty() && *at > asked).collect();
    worked.sort_by(|a, b| b.2.total_cmp(&a.2));
    let (mut found, mut times) = (Tooling::default(), Vec::<(String, usize)>::new());
    for (task, files, _) in worked {
        let same = times.is_empty() || files.iter().any(|f| times.iter().any(|(known, _)| known == f));
        if !same || !files.iter().all(|f| helps_only(f)) {
            break;
        }
        found.tasks.push(task.id.clone());
        for file in files {
            match times.iter_mut().find(|(known, _)| *known == file) {
                Some((_, count)) => *count += 1,
                None => times.push((file, 1)),
            }
        }
    }
    times.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    found.files = times.into_iter().map(|(file, _)| file).collect();
    found
}

/// Whether words about a task name a file of the project itself, and none of the tools it went round in.
pub fn is_about_the_project(words: &str, tools: &[String]) -> bool {
    pattern!(FILE, r"[\w.@-]*(?:[/\\][\w.@-]+)+\.[A-Za-z]\w{0,7}\b|\b[\w-]+\.(?:blood|c|cc|cpp|cs|css|dart|go|h|hlsl|hpp|html|inc|java|js|json|jsx|kt|lua|m|mjs|php|ps1|py|rb|rs|sh|sql|swift|toml|ts|tsx|vue|xaml|yaml|yml|zig)\b");
    let name = |path: &str| path.rsplit(['/', '\\']).next().unwrap_or_default().to_lowercase();
    let known: Vec<String> = tools.iter().map(|f| name(f)).collect();
    let named: Vec<&str> = FILE.find_iter(words).map(|m| m.as_str()).filter(|f| !is_note(f)).collect();
    named.iter().any(|f| !helps_only(f)) && !named.iter().any(|f| known.contains(&name(f)))
}

/// What was on the list before the app went round in the same tools, and could start now.
pub fn older_tasks<'a>(tasks: &'a [WorkstreamTask], tools: &Tooling, team: &[AgentChoice]) -> Vec<&'a WorkstreamTask> {
    let began = tasks.iter().filter(|t| tools.tasks.contains(&t.id)).filter_map(|t| t.started_at).fold(f64::MAX, |a, b| a.min(*b));
    tasks.iter().filter(|t| t.status == TaskStatus::Todo && !tools.tasks.contains(&t.id) && *t.created_at <= began && waits_for(tasks, t).is_empty() && !all_out(t, team)).collect()
}

/// The tasks that build something and could start now, when a task that only looks has to wait for one of them. Empty
/// when it may go ahead: nothing was only looked at too often, or somebody is building already.
pub fn builds_first<'a>(tasks: &'a [WorkstreamTask], task: &WorkstreamTask, team: &[AgentChoice]) -> Vec<&'a WorkstreamTask> {
    let builds = |t: &&WorkstreamTask| t.id != task.id && task_kind(t) == TaskKind::Build;
    if progress(tasks).in_a_row < MOST_LOOKS || tasks.iter().any(|t| builds(&t) && t.status == TaskStatus::Doing) {
        return vec![];
    }
    // What the building tasks wait for has to be done first, also when it only looks.
    let open: Vec<&WorkstreamTask> = tasks.iter().filter(builds).filter(|t| t.status == TaskStatus::Todo && !all_out(t, team)).collect();
    if open.iter().any(|t| waits_for(tasks, t).iter().any(|w| w.id == task.id)) {
        return vec![];
    }
    open.into_iter().filter(|t| waits_for(tasks, t).is_empty()).collect()
}

/// Takes "after 1, 2" from the end of a task's line. Returns the rest and the numbers.
pub fn split_after(text: &str) -> (String, Vec<Num>) {
    pattern!(AFTER, r"(?i)[\s|(\[,;.]*\b(?:after|depends on|needs)\s*:?\s*((?:task-)?[0-9]+(?:\s*(?:,|and|&)\s*(?:task-)?[0-9]+)*)\s*[)\].]*\s*$");
    pattern!(NUMBER, r"[0-9]+");
    let Some(found) = AFTER.captures(text) else { return (text.into(), vec![]) };
    let numbers = NUMBER.find_iter(&found[1]).filter_map(|n| n.as_str().parse::<f64>().ok()).map(Num::from).collect();
    (text[..found.get(0).map_or(text.len(), |m| m.start())].trim_end().into(), numbers)
}

/// The tasks this one still waits for. One that was removed no longer counts.
pub fn waits_for<'a>(tasks: &'a [WorkstreamTask], task: &WorkstreamTask) -> Vec<&'a WorkstreamTask> {
    let after = task.after.as_deref().unwrap_or_default();
    tasks.iter().filter(|t| t.id != task.id && t.status != TaskStatus::Done && after.contains(&t.number)).collect()
}

/// Whether a task would wait for itself through others.
pub fn goes_in_circles(tasks: &[WorkstreamTask], task: &WorkstreamTask) -> bool {
    let mut open: Vec<Num> = task.after.clone().unwrap_or_default();
    let mut seen: Vec<Num> = vec![];
    while let Some(number) = open.pop() {
        if number == task.number {
            return true;
        }
        if !seen.contains(&number) {
            seen.push(number);
            open.extend(tasks.iter().find(|t| t.number == number).and_then(|t| t.after.clone()).unwrap_or_default());
        }
    }
    false
}

/// The number a benchmark printed: the one beside its label, or the last one.
pub fn measured(output: &str, label: &str) -> Option<f64> {
    const NUMBER: &str = r"([-+]?[0-9]+(?:\.[0-9]+)?(?:e[-+]?[0-9]+)?)";
    let label = regex::escape(label.trim());
    let last = |pattern: String| regex::Regex::new(&pattern).ok()?.captures_iter(output).last()?.get(1)?.as_str().parse::<f64>().ok().filter(|n| n.is_finite());
    if label.is_empty() {
        return last(format!("(?i){NUMBER}"));
    }
    last(format!(r"(?i){label}[^0-9\r\n]{{0,24}}?{NUMBER}")).or_else(|| last(format!(r"(?i){NUMBER}\s*{label}")))
}

/// The measurement new ones are compared with: the latest that was not itself a step back.
pub fn reference(runs: &[BenchmarkRun]) -> Option<f64> {
    runs.iter().rev().find(|run| !run.regression).map(|run| *run.value)
}

/// How many percent better a value is. Negative is worse.
pub fn better_by(benchmark: &Benchmark, before: f64, now: f64) -> f64 {
    if before == 0.0 {
        return 0.0;
    }
    let change = (now - before) / before.abs() * 100.0;
    if benchmark.lower_is_better { -change } else { change }
}

pub fn is_worse(benchmark: &Benchmark, before: f64, now: f64) -> bool {
    better_by(benchmark, before, now) < -benchmark.tolerance.max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::autonomy::decided;

    #[test]
    fn everyday_work_is_done_at_high_at_the_most() {
        use ReasoningEffort::*;
        let mut settings = crate::catalog::default_settings();
        settings.providers.values_mut().for_each(|cfg| cfg.mode = ConnectionMode::Cli);
        let level = |id: ProviderId, model: &str, chosen: ReasoningEffort| {
            let choice = AgentChoice { provider_id: id, model: model.into(), reasoning_effort: chosen, ..<AgentChoice as std::default::Default>::default() };
            everyday_effort(&settings, &choice).reasoning_effort
        };
        // What the user chose is never made higher, and up to High it stays.
        assert_eq!([Max, XHigh, High, Medium, Low, Default].map(|chosen| level(ProviderId::Claude, "default", chosen)), [High, High, High, Medium, Low, Default]);
        // On Auto an agent decides itself. Only Antigravity's models have the level in their name.
        assert_eq!((level(ProviderId::ChatGpt, "gpt-5.1-codex-max", Default), level(ProviderId::OpenRouter, "qwen/qwen3-max", Default)), (Default, Default));
        assert_eq!((level(ProviderId::Gemini, "gemini-4-neon-xhigh", Default), level(ProviderId::Gemini, "gemini-4-neon-medium", Default)), (High, Default));
        assert_eq!(level(ProviderId::Gemini, "gemini-4-carbon-high", Max), High);
        assert_eq!([TaskKind::Build, TaskKind::Look].map(|kind| command_limits(&kind)), [(8, 20), (15, 30)]);
    }

    #[test]
    fn asks_for_the_right_evidence() {
        let has = |kinds: &[ProofKind]| kinds.iter().map(|k| proof(k.clone(), "x")).collect::<Vec<_>>();
        let strict = usual_rules();
        let loose = StreamRules { review: false, ..usual_rules() };
        assert!(missing_proof(&strict, "", true, &has(&[ProofKind::Command])).unwrap().contains("no other agent"));
        assert!(missing_proof(&strict, "npm test", true, &has(&[ProofKind::Review])).unwrap().contains("check has not passed"));
        assert_eq!(missing_proof(&strict, "npm test", true, &has(&[ProofKind::Review, ProofKind::Check])), None);
        assert!(missing_proof(&loose, "", true, &has(&[ProofKind::Read])).unwrap().contains("no check, test or review"));
        assert_eq!(missing_proof(&loose, "", true, &has(&[ProofKind::Command])), None);
        assert!(missing_proof(&loose, "", true, &has(&[ProofKind::Picture])).unwrap().contains("no check, test or review"));
        assert_eq!(missing_proof(&strict, "npm test", false, &has(&[ProofKind::Read])), None);
        assert!(missing_proof(&strict, "", false, &[]).is_some());
        assert_eq!(missing_proof(&StreamRules::default(), "", true, &[]), None);
    }

    #[test]
    fn knows_what_only_helps() {
        for path in ["build/task12/summarize.ps1", "tests/audit_imports.py", "tools\\dev\\eng4-test.sh", "src/cart.test.ts", "test_cart.py", "bench.c", "native/out/x.cpp", "src/__tests__/a.js"] {
            assert!(helps_only(path), "{path}");
        }
        for path in ["src/player.c", "native/src/guest_memory.h", "shaders.hlsl", "build.rs", "src/latest.rs", "contest/entry.py", "scripts/player.gd", "protest.js", "lib/builder/main.dart"] {
            assert!(!helps_only(path), "{path}");
        }
        let tools = ["build/task12/summarize.ps1".to_owned()];
        assert!(is_about_the_project("Move the reader to Blood in src/decode/reader.blood", &tools));
        assert!(is_about_the_project("Fix the total in cart.js, and see tests/cart.js", &tools));
        for words in ["Reject incomplete trace summaries", "Correct summarize.ps1:169", "Correct build/task12/summarize.ps1 against trace.c:401 in src/trace.c", "See HANDOFF.md, about 1.5 times, e.g. now"] {
            assert_eq!(is_about_the_project(words, &tools), false, "{words}");
        }
    }

    #[test]
    fn sees_that_it_goes_round_in_the_same_tools() {
        let mut room = Room { workstream: Some(Workstream::default()), ..Default::default() };
        let mut time = 10.0;
        let mut work = |room: &mut Room, number: f64, files: &[&str]| {
            time += 10.0;
            let id = format!("t{number}");
            let steps = files.iter().map(|f| WorkStep { kind: WorkKind::Edit, state: StepState::Done, target: (*f).into(), started_at: (time + 1.0).into(), ..Default::default() }).collect();
            room.messages.push(RoomMessage { role: MessageRole::Assistant, timestamp: time.into(), steps: Some(steps), workstream: Some(WrittenBy { task_id: Some(id.clone()), ..Default::default() }), ..Default::default() });
            let tasks = &mut room.workstream.as_mut().unwrap().tasks;
            if !tasks.iter().any(|t| t.id == id) {
                tasks.push(WorkstreamTask { id: id.clone(), number: number.into(), created_at: time.into(), started_at: Some(time.into()), ..Default::default() });
            }
            tasks.iter_mut().find(|t| t.id == id).unwrap().status = TaskStatus::Done;
        };
        room.workstream.as_mut().unwrap().tasks.push(WorkstreamTask { id: "old".into(), number: 1.0.into(), created_at: 5.0.into(), ..Default::default() });
        work(&mut room, 2.0, &["src/player.c", "tests/a.py"]);
        assert!(!only_helped(&room, "t2") && tooling(&room).tasks.is_empty());
        work(&mut room, 3.0, &["build/sum.ps1", "tests/a.py", "README.md"]);
        work(&mut room, 4.0, &["build/sum.ps1"]);
        // A review and a report change nothing that counts.
        work(&mut room, 5.0, &["HANDOFF.md"]);
        work(&mut room, 3.0, &["build/sum.ps1"]);
        work(&mut room, 6.0, &["build/other.ps1", "build/sum.ps1"]);
        assert!(only_helped(&room, "t3") && !only_helped(&room, "t5"));
        let round = tooling(&room);
        assert_eq!((round.tasks.len(), round.files[0].as_str()), (3, "build/sum.ps1"));
        assert_eq!(older_tasks(room.tasks(), &round, &[]).iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["old"]);
        // The user wrote since, so they want it.
        room.messages.push(RoomMessage { role: MessageRole::User, timestamp: 1000.0.into(), ..Default::default() });
        assert!(tooling(&room).tasks.is_empty());
        // Other tools are other work, and the project itself ends it.
        room.messages.pop();
        work(&mut room, 7.0, &["tests/b.py"]);
        assert_eq!(tooling(&room).tasks, ["t7"]);
        work(&mut room, 8.0, &["src/player.c"]);
        assert!(tooling(&room).tasks.is_empty());
    }

    #[test]
    fn counts_refusals_for_each_coder() {
        let agent = |id: ProviderId, model: &str| AgentChoice { provider_id: id, model: model.into(), ..Default::default() };
        let (claude, gemini) = (agent(ProviderId::Claude, "opus"), agent(ProviderId::Gemini, "pro"));
        let mut task = WorkstreamTask::default();
        refuse(&mut task, &claude, "No tests");
        refuse(&mut task, &gemini, "No tests");
        let team = [claude.clone(), gemini.clone()];
        assert!(!is_out(&task, &claude, &team) && !all_out(&task, &team));
        refuse(&mut task, &claude, "Still no tests");
        assert!(is_out(&task, &claude, &team) && !is_out(&task, &gemini, &team) && !is_out(&task, &agent(ProviderId::Claude, "sonnet"), &team));
        assert!(!all_out(&task, &team[..1]), "alone it gets more tries");
        refuse(&mut task, &gemini, "Still no tests");
        assert!(all_out(&task, &team) && !all_out(&task, &[]));
        for _ in 0..40 {
            refuse(&mut task, &claude, &"x".repeat(9000));
        }
        assert!(task.refused.as_ref().is_some_and(|list| list.len() == KEPT_REFUSALS && list[0].why.len() == 6000));
    }

    #[test]
    fn building_comes_before_more_testing() {
        let task = |number: f64, title: &str, status: TaskStatus| WorkstreamTask { id: number.to_string(), number: number.into(), title: title.into(), finished_at: (status == TaskStatus::Done).then(|| number.into()), status, ..Default::default() };
        for title in ["Measure the GPU dependency limit", "Break down the draw thread's CPU time", "Test a clean pipeline cache", "Check whether the threads set the pace", "**Time** each stage", "Re-run the test"] {
            assert_eq!(task_kind(&task(1.0, title, TaskStatus::Todo)), TaskKind::Look, "{title}");
        }
        for title in ["Implement the best GPU-side fix", "Shorten the draw worker", "Find and fix the crash", "Keep the cache from outgrowing its limit", "Add tests for the cart", "Timeline view", "Checkout page"] {
            assert_eq!(task_kind(&task(1.0, title, TaskStatus::Todo)), TaskKind::Build, "{title}");
        }
        assert_eq!(task_kind(&WorkstreamTask { kind: Some(TaskKind::Look), ..task(1.0, "Build a diagnostic", TaskStatus::Todo) }), TaskKind::Look);
        let mut tasks = vec![task(1.0, "Build it", TaskStatus::Done), task(3.0, "Measure it", TaskStatus::Done), task(2.0, "Test it", TaskStatus::Done), task(4.0, "Shorten it", TaskStatus::Todo), task(5.0, "Time it", TaskStatus::Todo), task(6.0, "Reduce it", TaskStatus::Todo)];
        assert_eq!(progress(&tasks), Progress { built: 1, looked: 2, in_a_row: 2 });
        let first = |tasks: &[WorkstreamTask]| builds_first(tasks, &tasks[4], &[]).iter().map(|t| *t.number).collect::<Vec<_>>();
        assert_eq!(first(&tasks), [4.0, 6.0]);
        // One that waits for something else can't start, and what a task that builds waits for may go ahead.
        tasks[5].after = Some(vec![4.0.into()]);
        assert_eq!(first(&tasks), [4.0]);
        tasks[3].after = Some(vec![5.0.into()]);
        assert!(first(&tasks).is_empty());
        // Somebody is building, so others can test beside it.
        tasks[3].after = None;
        tasks[5].status = TaskStatus::Doing;
        assert!(first(&tasks).is_empty());
        tasks[5].status = TaskStatus::Todo;
        tasks.push(task(7.0, "Remove it", TaskStatus::Done));
        assert!(first(&tasks).is_empty());
    }

    #[test]
    fn knows_an_empty_command() {
        for command in ["echo done", "  cd src", "git status -s", "node --version", "powershell -NoProfile -Command \"Write-Output ok\"", "cat a.txt", ""] {
            assert!(!shows_something(command), "{command}");
        }
        for command in ["npm test", "python check.py", "cargo test -q", "node test.js", "powershell -File test.ps1", "dirt --run", "git diff --exit-code"] {
            assert!(shows_something(command), "{command}");
        }
    }

    #[test]
    fn reads_what_a_task_waits_for() {
        let read = |text: &str| { let (rest, after) = split_after(text); (rest, after.iter().map(|n| **n).collect::<Vec<_>>()) };
        assert_eq!(read("Do it | after: 1, TASK-2"), ("Do it".into(), vec![1.0, 2.0]));
        assert_eq!(read("Do it (after TASK-3 and 4)."), ("Do it".into(), vec![3.0, 4.0]));
        assert_eq!(read("Test the hereafter"), ("Test the hereafter".into(), vec![]));
        assert_eq!(read("Run after 10 minutes of play"), ("Run after 10 minutes of play".into(), vec![]));
        let task = |n: f64, after: &[f64], status| WorkstreamTask { id: n.to_string(), number: n.into(), after: Some(after.iter().map(|n| Num::from(*n)).collect()), status, ..Default::default() };
        let tasks = [task(1.0, &[], TaskStatus::Done), task(2.0, &[1.0, 9.0], TaskStatus::Todo), task(3.0, &[1.0, 2.0], TaskStatus::Todo)];
        assert_eq!(waits_for(&tasks, &tasks[2]).iter().map(|t| *t.number).collect::<Vec<_>>(), [2.0]);
        assert!(waits_for(&tasks, &tasks[1]).is_empty());
        assert!(!goes_in_circles(&tasks, &tasks[2]) && goes_in_circles(&tasks, &task(1.0, &[3.0], TaskStatus::Todo)));
    }

    #[test]
    fn measures_and_compares() {
        assert_eq!([measured("FPS: 58.5\nfps = 61.25 (avg)", "fps"), measured("took 12 ms", "ms"), measured("a 1 b 2.5", ""), measured("none", "fps")], [Some(61.25), Some(12.0), Some(2.5), None]);
        let fps = Benchmark { tolerance: 3.0.into(), ..Default::default() };
        let time = Benchmark { lower_is_better: true, ..fps.clone() };
        assert!(!is_worse(&fps, 60.0, 59.0) && is_worse(&fps, 60.0, 57.0) && !is_worse(&fps, 60.0, 80.0));
        assert!(is_worse(&time, 10.0, 11.0) && !is_worse(&time, 10.0, 9.0));
        let run = |value: f64, regression| BenchmarkRun { value: value.into(), regression, ..Default::default() };
        assert_eq!(reference(&[run(60.0, false), run(40.0, true)]), Some(60.0));
    }

    #[test]
    fn follows_the_users_command_rules() {
        let rules = CommandRules { run: vec!["npm run bench".into(), "git push origin dev".into()], ask: vec!["git push".into(), " ".into()], ..Default::default() };
        let decide = |command: &str| decided(Some(&rules), command);
        assert_eq!(decide("npm run bench -- --quick"), Some(true));
        for command in ["npm run benchmark", "npm run bench && del x", "npm run bench > a.txt", "npm run bench; rm x", "npm run bench $(x)", "npm run bench %x%", "npm run bench\nrm x", "npm run bench (rm x)", "npm run bench { rm x }"] {
            assert_eq!(decide(command), None, "{command}");
        }
        // The same command written another way is still one the user wants to see.
        for command in ["git  push", "git \"push\" origin", "GIT.exe push", "git -C . push", "git --no-pager -c a=b push x", "x && gi`t pu^sh", "/usr/bin/git push"] {
            assert_eq!(decide(command), Some(false), "{command}");
        }
        for command in ["git commit -m push", "git log --grep push", "git pull"] {
            assert_eq!(decide(command), None, "{command}");
        }
        // Asking wins, wherever the command stands.
        assert_eq!((decide("git push origin dev"), decide("cd a && Git Push"), decided(None, "x")), (Some(false), Some(false), None));
    }
}
