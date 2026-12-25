//! What the app itself makes sure of while an orchestrator works: evidence, order, limits and measurements.

use crate::catalog::pattern;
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
    if changed && ![ProofKind::Check, ProofKind::Command, ProofKind::Review, ProofKind::Benchmark].into_iter().any(has) {
        return Some("nothing shows that its changes work: no check, test or review passed after them");
    }
    proof.is_empty().then_some("nothing shows what was done: no file was read, no command worked and no team answered")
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
    fn asks_for_the_right_evidence() {
        let has = |kinds: &[ProofKind]| kinds.iter().map(|k| proof(k.clone(), "x")).collect::<Vec<_>>();
        let strict = usual_rules();
        let loose = StreamRules { review: false, ..usual_rules() };
        assert!(missing_proof(&strict, "", true, &has(&[ProofKind::Command])).unwrap().contains("no other agent"));
        assert!(missing_proof(&strict, "npm test", true, &has(&[ProofKind::Review])).unwrap().contains("check has not passed"));
        assert_eq!(missing_proof(&strict, "npm test", true, &has(&[ProofKind::Review, ProofKind::Check])), None);
        assert!(missing_proof(&loose, "", true, &has(&[ProofKind::Read])).unwrap().contains("no check, test or review"));
        assert_eq!(missing_proof(&loose, "", true, &has(&[ProofKind::Command])), None);
        assert_eq!(missing_proof(&strict, "npm test", false, &has(&[ProofKind::Read])), None);
        assert!(missing_proof(&strict, "", false, &[]).is_some());
        assert_eq!(missing_proof(&StreamRules::default(), "", true, &[]), None);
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
