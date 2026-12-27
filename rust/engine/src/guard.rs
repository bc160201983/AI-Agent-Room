//! What the app makes sure of itself while an orchestrator works: that a task has evidence, that somebody else approved
//! it, that nothing got worse, and that the user's limits hold. The rules are data, in `core::rules`.

use crate::costs::round6;
use crate::engine::command_label;
use crate::lead::Place;
use crate::picture_tool::{after_changes, shows};
use crate::router::{Prompt, Route, Seen, enabled};
use crate::run::{Evidence, Live, Run, WorkLog, locked};
use crate::stream::{Joining, NOT_ACCEPTED, Plan, TaskCopy, WAITS, end_of, some_of, stream_of};
use crate::team::pending;
use crate::trouble::{Outcome, Trouble, fail};
use agent_room_agents::Turn;
use agent_room_core::catalog::short_label;
use agent_room_core::changes::change_label;
use agent_room_core::context::{js_end, js_len, js_start};
use agent_room_core::ledger::Purpose;
use agent_room_core::model::*;
use agent_room_core::rooms::now_ms;
use agent_room_core::rules::*;
use agent_room_core::workstream::task_name;
use std::sync::{Arc, MutexGuard};
use std::time::Duration;
use uuid::Uuid;

/// What came of the review and the measurement after a task.
#[derive(Default)]
pub(crate) struct Accepted {
    pub review: Option<DiffReview>,
    pub proof: Vec<Proof>,
    /// Why the work doesn't count, although its check passed.
    pub held: Option<String>,
    pub regression: bool,
}

/// Said when the work is fine so far, but nobody was there to review it.
const NOBODY: &str = "No other agent could review it.";

/// How often an agent is asked to put its work together with the same other work, and how often in all.
const MOST_JOINS: (usize, usize) = (3, 12);

/// What an agent gets to do when other work went in first and changed the same places.
fn joining_words(joining: &Joining, target: &str) -> String {
    let list = |items: &[String]| items.iter().map(|item| format!("- {item}")).collect::<Vec<_>>().join("\n");
    let mut parts = vec![format!("Your work on this task is saved. Meanwhile other work went into {target} and changed the same places, so both have to be put together now. The app has brought {target} into your copy. These files have both versions in them:\n{}", list(&joining.files))];
    if joining.unmarked.len() < joining.files.len() {
        parts.push(format!("Your version is between <<<<<<< and =======, and the one from {target} is between ======= and >>>>>>>. Write each file so that it does what both versions are for, and take the marks out. Don’t drop the other work, and change nothing else."));
    }
    if !joining.unmarked.is_empty() {
        parts.push(format!("There are no marks in {}, because one side took the file away or it isn’t text. Your version is there now. Decide whether it stays.", some_of(&joining.unmarked)));
    }
    if !joining.others.is_empty() {
        parts.push(format!("What went in there first:\n{}", list(&joining.others)));
    }
    parts.push("Leave Git to the app: don’t commit, and don’t call the merge off. Then check that everything still works, and say how you put the two together.".into());
    parts.join("\n\n")
}

/// A long text without its middle. The start of a review names the first problems, so it stays.
pub(crate) fn both_ends(text: &str, most: usize) -> String {
    if js_len(text) <= most {
        return text.into();
    }
    format!("{}\n…[The middle was cut.]…\n{}", js_start(text, most / 3 * 2), js_end(text, most / 3))
}

/// Whether finished work was refused for want of a reviewer, which its agent can't do anything about.
pub(crate) fn unreviewed(gate: Option<&TaskGate>) -> bool {
    gate.is_some_and(|g| g.held == Some(true) && g.review.is_none() && g.detail.ends_with(NOBODY))
}

/// Who does a task: the agent that was chosen, or somebody else when its work was refused too often. None when nobody
/// is left. For this one task it goes past the parts the user gave the agents.
pub(crate) fn next_coder(plan: &Plan, task: &WorkstreamTask, wanted: &AgentChoice) -> Option<AgentChoice> {
    if !is_out(task, wanted, &plan.agents) {
        return Some(wanted.clone());
    }
    // Whoever reviews goes on reviewing when somebody else is there to build.
    let reviewer = plan.rules.as_ref().and_then(|r| r.reviewer.as_ref()).map(|r| &r.provider_id).or(task.gate.as_ref().and_then(|g| g.review.as_ref()).map(|r| &r.reviewer_provider));
    let mut others: Vec<&AgentChoice> = plan.agents.iter().filter(|a| a.provider_id != wanted.provider_id && !is_out(task, a, &plan.agents)).collect();
    others.sort_by_key(|a| Some(&a.provider_id) == reviewer);
    suited(plan.rules.as_ref(), others.into_iter(), &Duty::Build).first().map(|a| (*a).clone())
}

/// What the room shows when the app gives a task to somebody else.
pub(crate) fn handed_on(from: &ProviderId, to: &ProviderId) -> String {
    format!("{} was refused twice, {} takes over", short_label(from), short_label(to))
}

/// Why the app no longer gives out a task.
pub(crate) const STOPPED_TRYING: &str = "The app stopped trying, because every agent’s work on it was refused at least twice.";

/// Whether something in the project changed for a task.
pub(crate) fn changed_for(room: &Room, task: &str) -> bool {
    let mut ids = room.messages.iter().filter(|m| about_task(m, task)).flat_map(|m| m.diff_proposal_ids.iter().flatten());
    ids.any(|id| room.diff_proposals.iter().any(|p| p.id == *id && p.status == ProposalStatus::Applied))
}

/// A project measured once.
pub(crate) struct Measured {
    pub regression: bool,
    pub words: String,
}

/// The messages an agent wrote about a task. Its plan is not an attempt.
pub(crate) fn about_task(message: &RoomMessage, task_id: &str) -> bool {
    message.workstream.as_ref().is_some_and(|w| w.by == StreamPart::Agent && w.task_id.as_deref() == Some(task_id))
}

fn duty(rules: Option<&StreamRules>, agent: &ProviderId) -> Duty {
    rules.and_then(|r| r.duties.iter().find(|d| d.provider_id == *agent)).map(|d| d.duty.clone()).unwrap_or_default()
}

/// Agents that suit a kind of work, the best first. Someone with another duty still comes last, so work never stops.
pub(crate) fn suited<'a>(rules: Option<&StreamRules>, agents: impl IntoIterator<Item = &'a AgentChoice>, wanted: &Duty) -> Vec<&'a AgentChoice> {
    let mut list: Vec<&AgentChoice> = agents.into_iter().collect();
    list.sort_by_key(|a| match duty(rules, &a.provider_id) {
        d if d == *wanted => 0,
        Duty::Any => 1,
        _ => 2,
    });
    list
}

pub(crate) fn duty_words(rules: Option<&StreamRules>, agent: &ProviderId) -> &'static str {
    match duty(rules, agent) {
        Duty::Research => "research and planning",
        Duty::Build => "changing the project",
        Duty::Review => "reviewing the work of others",
        _ => "",
    }
}

/// Whether something has to be built after too many tasks that only looked. Not where nothing can be changed, or where
/// finding out is the goal.
pub(crate) fn builds_come_first(plan: &Plan) -> bool {
    plan.changes && plan.rules.as_ref().is_some_and(|r| r.only_looking != Some(true))
}

/// An agent with the reasoning for its part in a task. It stays the same for all tries: a change of level would cost another
/// one.
pub(crate) fn paced_for(task: &WorkstreamTask, settings: &AppSettings, rules: Option<&StreamRules>, choice: &AgentChoice) -> AgentChoice {
    with_pace(settings, rules, choice, task.hard == Some(true))
}

/// Who looks at each change before the orchestrator hears of it, and what is left to test for the orchestrator. Nothing when
/// nobody else looks.
pub(crate) fn who_checks(plan: &Plan) -> Option<&'static str> {
    let pipeline = plan.mode == Some(TaskMode::Pipeline) && plan.agents.len() > 1;
    let review = plan.review || pipeline || plan.rules.as_ref().is_some_and(|r| r.review);
    match (plan.check.is_empty(), review) {
        _ if !builds_come_first(plan) => None,
        _ if plan.mode == Some(TaskMode::Council) && plan.agents.len() > 1 => Some("Read the compared answers. These tasks change nothing, so there is nothing to build or test."),
        (false, true) => Some("Don’t test results again yourself. The app runs the check and another agent reviews each change, and run_task’s report says how that went."),
        (false, false) => Some("Don’t test results again yourself. The app runs the check after each change, and run_task’s report says how that went."),
        (true, true) => Some("Don’t test each task again yourself. Another agent reads each change, and run_task’s report says how that went. That one runs nothing, though. So run the project’s build or tests once when several tasks are in, and always before you finish."),
        (true, false) => None,
    }
}

/// How the orchestrator goes on after a task that is done. A review sees only what the edit tools changed, and `edited` says
/// whether they changed something this time.
pub(crate) fn after_done(plan: &Plan, task: &WorkstreamTask, gate: Option<&TaskGate>, edited: bool) -> &'static str {
    let approved = edited && gate.is_some_and(|g| g.review.as_ref().is_some_and(|r| r.verdict == Verdict::Approved));
    let done = gate.is_some_and(|g| g.check == GateCheck::Passed || g.outcome == GateOutcome::Empty) || task_kind(task) == TaskKind::Look;
    // A task that was planned first is reviewed as well, also when the orchestrator checks the others itself.
    let only_here = plan.check.is_empty() && plan.mode.is_none() && plan.rules.as_ref().is_some_and(|r| !r.review);
    match who_checks(plan) {
        None => "Check it now. If it is not right, run it again with corrections.",
        Some(_) if approved && only_here => "Another agent read the change and approved it, but ran nothing. So only run the project’s build or tests now, if there are any. If something is not right, run it again with corrections.",
        Some(_) if approved || done => "Go on with the next one. If this report shows that something is not right, run it again with corrections.",
        Some(_) => "The agent changed nothing with the edit tools this time, so no reviewer saw what its commands may have changed. If they changed files, look at those now. If they are not right, run it again with corrections.",
    }
}

/// Keeps an agent with its task, so that it doesn't test on and on what others look at anyway.
pub(crate) fn pace_words(plan: &Plan, task: &WorkstreamTask) -> String {
    let kind = task_kind(task);
    let (_, most) = command_limits(&kind);
    let end = if plan.folder.as_deref().is_some_and(crate::terminal::is_readable) { format!("After {most} commands in a row without a change, no more run until something has changed.") } else { format!("Don’t run more than {most} commands in a row without a change.") };
    if kind == TaskKind::Look {
        return format!("This task is there to find something out, or helps with that. Stop as soon as the question is answered, and say what has to change in which file. Leave no scripts or reports in the project, except what the task asks for. {end}");
    }
    let after = match (plan.check.is_empty(), plan.review) {
        (false, true) => " Afterwards the app runs the project’s check and another agent reviews the change, so don’t test the same thing again in other ways.",
        (false, false) => " Afterwards the app runs the project’s check, so don’t test the same thing again in other ways.",
        (true, true) => " Afterwards another agent reviews the change, so don’t test the same thing again in other ways.",
        (true, false) => "",
    };
    format!("Spend your time on the change itself. Make it early, run the quickest check that shows it works, correct what that shows, and report.{after} Write a new test, script or report only when the task or the goal asks for one, or add to a test the project already has for this part. {end}")
}

/// What the orchestrator is told about the rules.
pub(crate) fn rule_words(plan: &Plan) -> Vec<String> {
    let Some(rules) = &plan.rules else { return vec![] };
    let mut parts = vec!["=== RULES THE APP KEEPS ===".to_owned()];
    let mode = match &plan.mode {
        None => "Choose how the team works on each task with run_task’s mode. lead: one agent does it, for clear work. council: every agent answers and a judge compares them, for hard questions and choices where nothing is changed. pipeline: one agent plans, another builds and a third reviews, for risky or larger changes.",
        Some(TaskMode::Council) => "The user chose Council: every agent answers each task and a judge compares the answers. Use it to find out and compare. Nothing is changed.",
        Some(TaskMode::Pipeline) => "The user chose Pipeline: for each task one agent plans, another builds and a third reviews.",
        _ => "The user chose Lead: one agent does each task.",
    };
    parts.push(format!("- {mode}"));
    if rules.evidence {
        parts.push("- A task is done only with evidence the app collected itself: a check or test that passed after the changes, an approved review, or for research what was read or answered. Saying so is not evidence. When run_task or update_task says evidence is missing, get it: use verify_task with a command that shows it works, or run the task again.".into());
        if plan.changes {
            parts.push("- What people see, such as a window, a page, a video or a game, is shown with a picture. take_picture starts the program or opens the page, and the app takes the picture itself, so it counts as evidence. Agents have it too: ask for it in the instructions, and don’t have anyone write a script that measures what a picture shows at once.".into());
        }
    }
    if rules.review {
        parts.push("- Another agent than the one that did the work reviews every task with changes. Its objections go back to the agent by themselves. So don’t make tasks that only review or accept work, and don’t make tasks out of a review’s remarks.".into());
    }
    if *rules.retries > 0.0 {
        parts.push(format!("- A task that isn’t accepted is tried again by itself up to {} times. When you get it back after that, change the approach instead of repeating it.", *rules.retries));
    }
    if plan.agents.len() > 1 {
        parts.push("- An agent whose work on a task was refused twice doesn’t get that task again. The app gives it to another agent, also when you name the first one, and somebody else than the one that did the work reviews it. When everybody was refused twice, the app stops trying and you ask the user.".into());
    }
    if builds_come_first(plan) {
        parts.push(format!("- Building comes before testing. Say with run_task’s kind what a task is for. After {MOST_LOOKS} finished tasks in a row that only looked, tested or measured, run_task refuses another one while something that builds could start. Don’t make a task of its own for checking a change: the agent that makes it measures it too. Tests, benchmarks and tools only have to give a right answer, not to be perfect. After {MOST_TOOLING} tasks in a row on the same ones, run_task goes on with what was on the list before. The same goes inside a task: after {} commands in a row without a change, an agent has to change something or report.", command_limits(&TaskKind::Build).1));
    }
    if let Some(benchmark) = &rules.benchmark {
        parts.push(format!("- The benchmark `{}` measures the project{}. Results more than {}% worse than before are not accepted. Use run_benchmark to measure at other times.", benchmark.command, if benchmark.every_task { " after each task that changes files" } else { "" }, *benchmark.tolerance));
    }
    let duties: Vec<String> = plan.agents.iter().filter_map(|a| Some(duty_words(plan.rules.as_ref(), &a.provider_id)).filter(|w| !w.is_empty()).map(|w| format!("{}: {w}", short_label(&a.provider_id)))).collect();
    if !duties.is_empty() {
        parts.push(format!("- The user gave agents their own part: {}. Follow it.", duties.join("; ")));
    }
    parts.push("- Tasks can wait for others: end a task’s line in add_tasks with “after: ” and their numbers. ".to_owned() + if plan.parallel > 1 { "When you give it out before those are done, it is lined up and starts by itself after them." } else { "run_task refuses a task until those are done." });
    parts
}

/// The changes of a task that count now, the latest first.
pub(crate) fn changes_of(room: &Room, task_id: &str) -> Vec<DiffProposal> {
    let ids: Vec<&String> = room.messages.iter().filter(|m| about_task(m, task_id)).flat_map(|m| m.diff_proposal_ids.iter().flatten()).collect();
    room.diff_proposals.iter().filter(|p| p.status == ProposalStatus::Applied && ids.contains(&&p.id)).cloned().collect()
}

impl Run {
    /// Why no new task may start: the user paused the run, or one of its limits is used up.
    pub(crate) fn halted(&self, plan: &Plan) -> Option<String> {
        if self.engine.is_pausing(&self.room_id) {
            return Some("Paused by you.".into());
        }
        let rules = plan.rules.as_ref()?;
        let minutes = (now_ms() - plan.started) / 60_000.0;
        if *rules.minutes > 0.0 && minutes >= *rules.minutes {
            return Some(format!("The time limit of {} minutes for one run is used up.", *rules.minutes));
        }
        let spent = self.engine.task_usd(&self.room_id);
        (*rules.spend_usd > 0.0 && spent >= *rules.spend_usd).then(|| format!("The spending limit of ${} for one run is used up.", *rules.spend_usd))
    }

    /// The changes of a task that are in the project, or in the copy it works in.
    pub(crate) fn task_changes(&self, task_id: &str) -> Outcome<Vec<DiffProposal>> {
        Ok(changes_of(&*self.room()?, task_id))
    }

    /// Looks at finished work whose check passed: measures it and has another agent review it. `alone` keeps other tasks
    /// from being checked, which only matters until it is measured.
    #[allow(clippy::too_many_arguments, reason = "everything that decides whether work counts")]
    pub(crate) fn accept(&self, task: &WorkstreamTask, message: &Live, by: &ProviderId, plan: &Plan, settings: &AppSettings, folder: &str, checked: bool, alone: Option<MutexGuard<'_, ()>>, log: &WorkLog) -> Outcome<Accepted> {
        let mut accepted = Accepted::default();
        let Some(rules) = &plan.rules else { return Ok(accepted) };
        let changes = self.task_changes(&task.id)?;
        if changes.is_empty() {
            return Ok(accepted);
        }
        if let Some(benchmark) = rules.benchmark.as_ref().filter(|b| b.every_task) {
            let measured = self.measure(folder, Some(&task_name(task)), by, benchmark, log)?;
            if measured.regression {
                accepted.regression = true;
                accepted.held = Some(format!("It made the benchmark worse. {}", measured.words));
                return Ok(accepted);
            }
            accepted.proof.push(proof(ProofKind::Benchmark, measured.words));
        }
        drop(alone);
        // Without any other evidence, a review is the way to get some. The app can't tell what a picture shows, so one
        // alone doesn't do.
        let shown = checked || !accepted.proof.is_empty() || locked(message).steps().iter().any(works);
        let only_seen = !shown && after_changes(locked(message).steps()).iter().any(|s| shows(s).is_some());
        if plan.review || (rules.evidence && !shown) {
            match self.review_task(task, message, by, plan, settings, folder, &changes, log)? {
                Some(review) => {
                    if review.verdict == Verdict::Approved {
                        accepted.proof.push(proof(ProofKind::Review, format!("Approved by {}", short_label(&review.reviewer_provider))));
                    } else if plan.review || only_seen {
                        accepted.held = Some(format!("{} did not approve it:\n{}", short_label(&review.reviewer_provider), both_ends(review.comments.trim(), 12_000)));
                    }
                    accepted.review = Some(review);
                }
                None if plan.review => accepted.held = Some(NOBODY.into()),
                None => {}
            }
        }
        Ok(accepted)
    }

    /// The agents that may review someone's work: the one the user chose, then those with that duty, then anyone else.
    pub(crate) fn reviewers(&self, by: &ProviderId, plan: &Plan, settings: &AppSettings) -> Outcome<Vec<AgentChoice>> {
        let room = self.room()?;
        let stream = stream_of(&room)?;
        let chosen = plan.rules.as_ref().and_then(|r| r.reviewer.clone());
        let mut list: Vec<AgentChoice> = Vec::new();
        for agent in chosen.iter().chain(suited(plan.rules.as_ref(), &plan.agents, &Duty::Review)).chain([&stream.orchestrator]) {
            if agent.provider_id != *by && enabled(settings, &agent.provider_id) && !list.iter().any(|a| a.provider_id == agent.provider_id) {
                list.push(agent.clone());
            }
        }
        Ok(list)
    }

    #[allow(clippy::too_many_arguments, reason = "a review looks at this many things")]
    fn review_task(&self, task: &WorkstreamTask, message: &Live, by: &ProviderId, plan: &Plan, settings: &AppSettings, folder: &str, changes: &[DiffProposal], log: &WorkLog) -> Outcome<Option<DiffReview>> {
        let room = self.room()?;
        let goal = stream_of(&room)?.goal.clone();
        let (report, steps) = {
            let m = locked(message);
            (m.content.clone(), m.steps().to_vec())
        };
        let mut left = 60_000;
        let diffs: Vec<String> = changes.iter().rev().map(|p| {
            let text = js_start(&p.unified_diff, left);
            left -= js_len(text);
            format!("{}\n{text}{}", change_label(p), if text.len() < p.unified_diff.len() { "\n[The rest is cut off. Read the file.]" } else { "" })
        }).collect();
        let question = [
            format!("Overall goal:\n{}", js_start(&goal, 6000)),
            format!("The task ({}): {}\n{}", task_name(task), task.title, task.details),
            format!("What {} reported:\n{}", short_label(by), js_start(&report, 8000)),
            format!("The changes, oldest first:\n{}", diffs.join("\n\n")),
            // Otherwise every new review finds something else, and the work never ends.
            task.refused.as_ref().and_then(|list| list.last()).map(|r| format!("Earlier work on this task was refused:\n{}\n\nCheck whether that was put right. Something new is only a reason to refuse when it makes the work wrong.", r.why)).unwrap_or_default(),
            // Otherwise a script that only measures is made perfect all night, and the goal waits.
            if changes.iter().all(|p| helps_only(&p.file_path)) { "These files only test or measure. Unless the goal asks for them, they are no part of what the user gets. Approve them when what they show is right. That they could be stricter or more complete, or would take made-up or damaged input, is a remark.".into() } else { String::new() },
        ].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("\n\n");
        for reviewer in self.reviewers(by, plan, settings)? {
            let settings = agent_room_core::workstream::with_choice(settings, &paced_for(task, settings, plan.rules.as_ref(), &reviewer));
            self.status(format!("{} · {} reviews", task_name(task), short_label(&reviewer.provider_id)));
            let step = log.start(&reviewer.provider_id, WorkKind::Review, &format!("{} · {}", task_name(task), task.title));
            let route = Route { single: true, purpose: Purpose::Review, ..Default::default() };
            let (images, seen) = self.pictures_to_review(&steps, &reviewer.provider_id);
            let question = if seen.is_empty() { question.clone() } else { format!("{question}\n\n{seen}") };
            // Tests nobody asked for would take longer than the work itself.
            let (look_for, remarks) = if builds_come_first(plan) { (" and broken behavior", "missing tests that neither the task nor the goal asked for, ") } else { (", broken behavior and missing tests", "") };
            let answer = self.inspect(Some(folder), &reviewer.provider_id, &settings, &route, &Seen { log: Some(log), ..Default::default() }, &|_| Prompt {
                system: format!("You review the work of another agent. You did not do this work, so judge it on its own. The question has the changes, so begin with those, and open a file only for what they leave open, such as who else uses what changed. Look for mistakes, missing parts of the task{look_for}. Do not ask for more than the task needs. Refuse only for something that makes the work wrong, breaks something, or leaves out a part of the task. Anything smaller is a remark and no reason to refuse: {remarks}style, naming, wording, precautions for cases that can’t happen here, or polish on a script that only helped along the way. Name every reason to refuse in this one review. The first line of your answer must be exactly VERDICT: APPROVED or VERDICT: CHANGES_REQUESTED. Then give the reasons, and for each problem the file and what to change. Put remarks last, under “Remarks”."),
                messages: vec![Turn::user(question.clone())],
                images: images.clone(),
                ..Default::default()
            }, None);
            let answer = match answer {
                Ok(answer) => answer,
                Err(Trouble::Stopped) => return Err(Trouble::Stopped),
                Err(error) => {
                    // The next one takes over, for example when this one's plan limit is used up.
                    step.failed(js_start(&format!("Could not review. {error}"), 200));
                    continue;
                }
            };
            {
                let mut m = locked(message);
                m.cost_usd = Some(round6(m.cost_usd.map_or(0.0, |n| *n) + answer.cost_usd).into());
            }
            // An incomplete review may be missing the problems it was about to list.
            let first = answer.reply.text.trim().lines().next().unwrap_or_default().trim().trim_matches('*');
            let verdict = if first == "VERDICT: APPROVED" && !answer.reply.truncated { Verdict::Approved } else { Verdict::ChangesRequested };
            step.end_with(if verdict == Verdict::Approved { "Approved" } else { "Changes requested" }, StepState::Done, Evidence { output: Some(both_ends(answer.reply.text.trim(), 6000)), ..Default::default() });
            return Ok(Some(DiffReview { verdict, reviewer_provider: answer.provider, reviewer_model: answer.model, timestamp: now_ms().into(), comments: answer.reply.text, ..Default::default() }));
        }
        Ok(None)
    }

    /// Runs the benchmark and keeps the result. A step back is compared with the last good result.
    pub(crate) fn measure(&self, folder: &str, task: Option<&str>, by: &ProviderId, benchmark: &Benchmark, log: &WorkLog) -> Outcome<Measured> {
        let step = log.start(by, WorkKind::Command, &command_label(&benchmark.command));
        self.status(format!("Measuring{}", task.map(|t| format!(" · {t}")).unwrap_or_default()));
        let ran = crate::terminal::run_command(&benchmark.command, folder, Duration::from_secs(60 * 60), &self.cancel, &|_, _| {})?;
        self.check()?;
        let output = ran.all();
        let evidence = Evidence { command: Some(js_start(&benchmark.command, 2000).into()), output: Some(end_of(&output, 1500)), ..Default::default() };
        let value = Some(&output).filter(|_| ran.passed()).and_then(|output| measured(output, &benchmark.label));
        let Some(value) = value else {
            step.end_with(if ran.passed() { "No number found" } else { "Failed" }, StepState::Failed, evidence);
            // Work isn't refused because the benchmark itself is broken, but it isn't counted as measured either.
            return fail(if ran.passed() {
                format!("The benchmark `{}` printed no number{}. Correct it in the orchestrator settings.", benchmark.command, if benchmark.label.is_empty() { String::new() } else { format!(" beside “{}”", benchmark.label) })
            } else {
                format!("The benchmark `{}` failed.\n{}", benchmark.command, end_of(&output, 1500))
            });
        };
        let label = if benchmark.label.trim().is_empty() { String::new() } else { format!(" {}", benchmark.label.trim()) };
        let (room, (before, regression)) = self.change_stream(|stream| {
            let runs = stream.benchmarks.get_or_insert_default();
            let before = reference(runs);
            let regression = before.is_some_and(|before| is_worse(benchmark, before, value));
            runs.push(BenchmarkRun { at: now_ms().into(), value: value.into(), task: task.map(str::to_owned), regression, ..Default::default() });
            let extra = runs.len().saturating_sub(MOST_BENCHMARKS);
            runs.drain(..extra);
            (before, regression)
        })?;
        drop(room);
        let words = match before {
            None => format!("{value}{label}, the first measurement"),
            Some(before) => {
                let change = better_by(benchmark, before, value);
                format!("{value}{label}, {:.1}% {} than {before}{label}", change.abs(), if change < 0.0 { "worse" } else { "better" })
            }
        };
        step.end_with(&words, if regression { StepState::Failed } else { StepState::Done }, evidence);
        Ok(Measured { regression, words })
    }

    /// Everything that shows what an agent did for a task, from its steps and what the app checked.
    pub(crate) fn collect_proof(&self, message: Option<&RoomMessage>, gate: Option<&TaskGate>, changed: bool, more: Vec<Proof>, plan: &Plan) -> Vec<Proof> {
        let mut list = Vec::new();
        // On a project nobody changed, a check that passes doesn't show that anything was done.
        if changed && gate.is_some_and(|g| g.check == GateCheck::Passed) {
            list.push(proof(ProofKind::Check, format!("The check `{}` passed", plan.check)));
        }
        list.extend(more);
        let steps = message.map(RoomMessage::steps).unwrap_or_default();
        // What ran before the last change says nothing about it.
        let latest = if changed { after_changes(steps) } else { steps };
        // The app ran the check and the benchmark itself. They are counted above.
        let own = |s: &WorkStep| s.command.as_ref().is_some_and(|c| *c == plan.check || plan.rules.as_ref().and_then(|r| r.benchmark.as_ref()).is_some_and(|b| b.command == *c));
        for step in latest.iter().filter(|s| works(s) && !own(s)) {
            list.push(proof(ProofKind::Command, format!("`{}` worked", js_start(step.command.as_deref().unwrap_or(&step.target), 200))));
        }
        list.extend(latest.iter().filter_map(shows).map(picture_proof));
        let read = steps.iter().filter(|s| matches!(s.kind, WorkKind::Read | WorkKind::Search) && s.state == StepState::Done && s.picture.is_none()).count();
        if !changed && read > 0 {
            list.push(proof(ProofKind::Read, format!("Read or searched {read} {}", if read == 1 { "time" } else { "times" })));
        }
        list
    }

    /// Asks one agent for a plan before another builds. It shows as a message of its own.
    pub(crate) fn plan_task(&self, task: &WorkstreamTask, instructions: &str, builder: &ProviderId, plan: &Plan, settings: &AppSettings) -> Outcome<Option<(ProviderId, String)>> {
        let others = plan.agents.iter().filter(|a| a.provider_id != *builder);
        let Some(planner) = suited(plan.rules.as_ref(), others, &Duty::Research).first().map(|a| (*a).clone()) else { return Ok(None) };
        let settings = agent_room_core::workstream::with_choice(settings, &paced_for(task, settings, plan.rules.as_ref(), &planner));
        let room = self.room()?;
        let goal = stream_of(&room)?.goal.clone();
        let started = now_ms();
        let message = RoomMessage {
            id: Uuid::new_v4().to_string(),
            role: MessageRole::Assistant,
            provider_id: Some(planner.provider_id.clone()),
            model: Some(planner.model.clone()),
            timestamp: started.into(),
            workstream: Some(WrittenBy { by: StreamPart::Agent, task_id: None, label: Some(format!("{} · Plan", task_name(task))), ..Default::default() }),
            cost_usd: Some(0.0.into()),
            ..Default::default()
        };
        let id = message.id.clone();
        self.append(message.clone())?;
        let message: Live = Arc::new(message.into());
        let log = self.track(&message, Some(&task.id), None);
        self.status(format!("{} · {} plans", task_name(task), short_label(&planner.provider_id)));
        let route = Route { message_id: Some(id), single: true, purpose: Purpose::Plan, ..Default::default() };
        let question = format!("Overall goal:\n{goal}\n\nThe task ({}): {}\n{}\n\nInstructions:\n{instructions}", task_name(task), task.title, task.details);
        let answer = self.inspect(plan.folder.as_deref(), &planner.provider_id, &settings, &route, &Seen { log: Some(&log), plans: true, ..Default::default() }, &|_| Prompt {
            system: "You plan one task that another agent will carry out. Read the related code first. Then write a short plan: the files to change and how, what could break, and exactly how to check that it works. Do not change anything.".into(),
            messages: vec![Turn::user(question.clone())],
            ..Default::default()
        }, None);
        let words = {
            let mut m = locked(&message);
            m.duration_ms = Some((now_ms() - started).into());
            match answer {
                Ok(answer) => {
                    m.cost_usd = Some(round6(answer.cost_usd).into());
                    m.content.clone_from(&answer.reply.text);
                    Some(answer.reply.text)
                }
                Err(Trouble::Stopped) => return Err(Trouble::Stopped),
                Err(error) => {
                    // The builder can still do it without a plan.
                    m.content = format!("**No plan.** {error}");
                    None
                }
            }
        };
        self.update(&message)?;
        Ok(words.map(|words| (planner.provider_id, words)))
    }

    /// Has every agent of the team answer a question, and a judge compare the answers.
    pub(crate) fn council_task(&self, task: &WorkstreamTask, instructions: &str, plan: &Plan, settings: &AppSettings) -> Outcome<String> {
        let _listening = self.engine.listen(&self.room_id);
        self.change_task(&task.id, |t| {
            t.status = TaskStatus::Doing;
            t.mode = Some(TaskMode::Council);
            t.agent = None;
            t.started_at = Some(t.started_at.unwrap_or(now_ms().into()));
            (t.stopped_at, t.finished_at) = (None, None);
        })?;
        // Only the team answers, with the models chosen for it here.
        let mut team = settings.clone();
        for (id, config) in &mut team.providers {
            config.enabled &= plan.agents.iter().any(|a| a.provider_id == *id);
        }
        let team = plan.agents.iter().fold(team, |s, a| agent_room_core::workstream::with_choice(&s, &paced_for(task, settings, plan.rules.as_ref(), a)));
        let room = self.room()?;
        let stream = stream_of(&room)?;
        let request = format!("Overall goal:\n{}\n\nThe question ({}): {}\n{}\n\nInstructions:\n{instructions}\n\nFind out and compare. Do not change any files. Say what you checked and how sure you are.", stream.goal, task_name(task), task.title, task.details);
        let message = RoomMessage {
            id: Uuid::new_v4().to_string(),
            role: MessageRole::Assistant,
            content: format!("Council · {} agents", plan.agents.len()),
            timestamp: now_ms().into(),
            council: Some(Council { entries: plan.agents.iter().filter_map(|a| team.providers.get(&a.provider_id)).map(pending).collect(), workspace_path: Some(room.workspace_path.clone()), request: Some(request), ..Default::default() }),
            workstream: Some(WrittenBy { by: StreamPart::Agent, task_id: Some(task.id.clone()), label: Some(format!("{} · {}", task_name(task), task.title)), ..Default::default() }),
            cost_usd: Some(0.0.into()),
            ..Default::default()
        };
        self.append(message.clone())?;
        let message: Live = Arc::new(message.into());
        self.status(format!("{} · asking {} agents", task_name(task), plan.agents.len()));
        let asked = match self.collect(&message, &team, None) {
            Err(Trouble::Stopped) => return Err(Trouble::Stopped),
            other => other,
        };
        let written = locked(&message).clone();
        let council = written.council.unwrap_or_default();
        let answered: Vec<&CouncilEntry> = council.entries.iter().filter(|e| e.status == EntryStatus::Done).collect();
        let words = council.synthesis.as_ref().map(|s| s.content.clone()).or_else(|| answered.first().map(|e| e.content.clone()));
        let name = task_name(task);
        let Some(words) = words else {
            let why = asked.err().map(|e| e.to_string()).or_else(|| council.entries.iter().find_map(|e| e.error.clone())).unwrap_or_else(|| "Nobody answered.".into());
            self.change_task(&task.id, |t| (t.status, t.result) = (TaskStatus::Blocked, Some(why.clone())))?;
            return Ok(format!("{name} failed: {why}\nTry again, ask it another way, or give it to one agent."));
        };
        let who: Vec<&str> = answered.iter().map(|e| short_label(&e.provider_id)).collect();
        self.change_task(&task.id, |t| {
            t.status = TaskStatus::Done;
            // A Council advises. It changes nothing.
            t.kind = plan.changes.then_some(TaskKind::Look);
            t.result = Some(js_start(&words, 4000).into());
            t.proof = Some(vec![proof(ProofKind::Answer, format!("{} answered{}", who.join(", "), council.synthesis.as_ref().map(|s| format!(", {} compared the answers", short_label(&s.provider_id))).unwrap_or_default()))]);
            t.cost_usd = round6(*t.cost_usd + written.cost_usd.map_or(0.0, |n| *n)).into();
            t.finished_at = Some(now_ms().into());
        })?;
        Ok(format!("{name} is answered by {}. The compared answer:\n{}", who.join(", "), js_start(&words, 8000)))
    }

    /// Gives a task to an agent under the room's rules: planned first when wanted, tried again when it isn't accepted,
    /// and taken back when it stays broken.
    pub(crate) fn run_guarded(&self, task: &WorkstreamTask, instructions: &str, choice: &AgentChoice, mode: TaskMode, plan: &Plan, settings: &AppSettings) -> Outcome<String> {
        let Some(rules) = plan.rules.clone() else { return self.run_plain(task, instructions, choice, plan, settings) };
        if mode == TaskMode::Council && plan.agents.len() > 1 {
            return self.council_task(task, instructions, plan, settings);
        }
        let mut plan = plan.clone();
        let pipeline = mode == TaskMode::Pipeline;
        self.change_task(&task.id, |t| (t.mode, t.tries) = (Some(if pipeline { TaskMode::Pipeline } else { TaskMode::Lead }), None))?;
        plan.review = rules.review || (pipeline && !self.reviewers(&choice.provider_id, &plan, settings)?.is_empty());
        let mut words = instructions.to_owned();
        if pipeline && let Some((planner, steps)) = self.plan_task(task, instructions, &choice.provider_id, &plan, settings)? {
            words += &format!("\n\nThe plan {} wrote after reading the project. Follow it unless you find that it is wrong:\n{}", short_label(&planner), js_start(&steps, 8000));
        }
        let base = words.clone();
        let mut choice = choice.clone();
        // A copy of the project stays between the tries, so an agent corrects its work instead of starting over.
        let mut kept: Option<TaskCopy> = None;
        let result = (|| -> Outcome<String> {
            let (mut tries, mut joins, mut joined) = (0, 0, 0);
            let mut with: Option<String> = None;
            loop {
                let now = self.room()?.tasks().iter().find(|t| t.id == task.id).cloned().unwrap_or_else(|| task.clone());
                // What the orchestrator called it counts, and not only what its title sounds like.
                let now = WorkstreamTask { kind: task.kind.clone().or(now.kind), ..now };
                let report = match self.turn(&now, &words, &choice, &plan, settings, Some(&mut kept))? {
                    Turned::Report(report) => report,
                    Turned::Moved(to) => {
                        words = moved_words(&base, &choice.provider_id);
                        choice = to;
                        continue;
                    }
                };
                let room = self.room()?;
                let Some(after) = room.tasks().iter().find(|t| t.id == task.id) else { return Ok(report) };
                if after.status == TaskStatus::Done {
                    return Ok(if tries > 0 { format!("{report}\n\nIt was accepted after {tries} automatic {}.", if tries == 1 { "retry" } else { "retries" }) } else { report });
                }
                // Its agent said what is left, or used all its steps on a part of it. The orchestrator decides how it goes on.
                if after.status == TaskStatus::Todo && after.gate.is_none() && report.contains(SAYS_LEFT) {
                    return Ok(report);
                }
                // Nobody is to blame when other work went in first, so this is no retry. Whoever made it knows best how both
                // go together.
                let joining = kept.as_ref().and_then(|copy| locked(&copy.joining).clone());
                let how = joining.as_ref().map(|joining| joining_words(joining, plan.target.as_deref().unwrap_or_default()));
                if let Some(how) = how.as_ref().filter(|_| after.gate.is_some()) {
                    if let Some(why) = self.halted(&plan) {
                        return Ok(format!("{report}\n\n{why} The task stays on the list."));
                    }
                    // Something else went in meanwhile, so the last time was not for nothing.
                    let other = joining.and_then(|joining| joining.latest);
                    if other != with {
                        (with, joins) = (other, 0);
                    }
                    if joins >= MOST_JOINS.0 || joined >= MOST_JOINS.1 {
                        return Ok(format!("{report}\n\nIts agent could not put both together. Its work is kept: run the task again to go on with it, while no other task changes the same files."));
                    }
                    (joins, joined) = (joins + 1, joined + 1);
                    self.status(format!("{} · puts its work together with what went in first", task_name(task)));
                    words = format!("{base}\n\n{how}");
                    continue;
                }
                // An agent can't do anything about a change of the user's that is in the way, or a reviewer that is missing.
                let refused = after.gate.as_ref().is_some_and(|g| g.detail.ends_with(WAITS)) || unreviewed(after.gate.as_ref());
                let next = next_coder(&plan, after, &choice);
                // Handing it to somebody else is what helps against a loop, so it doesn't count as one more of the same.
                let takes_over = *rules.retries > 0.0 && next.as_ref().is_some_and(|next| next.provider_id != choice.provider_id);
                if tries >= *rules.retries as usize && !takes_over || next.is_none() || refused || self.halted(&plan).is_some() {
                    return self.give_up(after, report, tries, &plan, &rules, kept.as_ref());
                }
                tries += 1;
                self.change_task(&task.id, |t| t.tries = Some((tries as f64).into()))?;
                let why = after.result.clone().unwrap_or_default();
                // The same agent may correct itself once. After that, or when it couldn't work at all, another one tries.
                if let Some(next) = next.filter(|_| takes_over) {
                    self.show_change(task, &choice.provider_id, &next.provider_id, &handed_on(&choice.provider_id, &next.provider_id))?;
                    choice = next;
                } else if tries > 1 || after.status == TaskStatus::Blocked {
                    let others = plan.agents.iter().filter(|a| a.provider_id != choice.provider_id && !is_out(after, a, &plan.agents));
                    if let Some(other) = suited(Some(&rules), others, &Duty::Build).first().map(|a| (*a).clone()) {
                        choice = other;
                    }
                }
                words = format!("{base}\n\nThis is automatic retry {tries} of {}. The last try was not accepted:\n{}\nCorrect exactly that, then check it.", tries.max(*rules.retries as usize), both_ends(&why, 12_000));
                if let Some(how) = how {
                    words += &format!("\n\n{how}");
                }
            }
        })();
        if let Some(copy) = kept {
            // Stopped, paused, out of time or failed before it was finished: what it has made stays for the next run.
            let open = result.is_err() || self.engine.room(&self.room_id).is_ok_and(|room| room.tasks().iter().any(|t| t.id == task.id && (t.status == TaskStatus::Todo || t.gate.is_none() || unreviewed(t.gate.as_ref()))));
            if open || copy.clashes() { self.keep_work(task, &plan, &copy) } else { self.drop_copy(&plan, &copy) }
        }
        result
    }

    /// Without rules nothing is tried again by itself, but the user can still give the task to somebody else.
    fn run_plain(&self, task: &WorkstreamTask, instructions: &str, choice: &AgentChoice, plan: &Plan, settings: &AppSettings) -> Outcome<String> {
        let (mut choice, mut words) = (choice.clone(), instructions.to_owned());
        loop {
            match self.turn(task, &words, &choice, plan, settings, None)? {
                Turned::Report(report) => return Ok(report),
                Turned::Moved(to) => {
                    words = moved_words(instructions, &choice.provider_id);
                    choice = to;
                }
            }
        }
    }

    /// One turn of an agent on a task. The user can end it alone, to give the task to somebody else.
    fn turn(&self, task: &WorkstreamTask, words: &str, choice: &AgentChoice, plan: &Plan, settings: &AppSettings, kept: Option<&mut Option<TaskCopy>>) -> Outcome<Turned> {
        let (cancel, _following) = self.cancel.child();
        let held = self.engine.hold_task(&self.room_id, &task.id, cancel.clone());
        match (Run { cancel, ..self.clone() }).run_task(task, words, choice, plan, settings, kept) {
            Err(Trouble::Stopped) if self.check().is_ok() => {
                let Some(to) = held.next() else { return Err(Trouble::Stopped) };
                // Its work had gone in at the last moment, so there is nothing left to give away.
                if let Some(done) = self.room()?.tasks().iter().find(|t| t.id == task.id && t.status == TaskStatus::Done) {
                    return Ok(Turned::Report(format!("{} is marked done. {}", task_name(task), after_done(plan, task, done.gate.as_ref(), true))));
                }
                self.engine.end_turn(self, &task.id, &to.provider_id)?;
                Ok(Turned::Moved(to))
            }
            result => result.map(Turned::Report),
        }
    }

    /// Shows under an agent's last work on a task what the app did about it.
    fn show_change(&self, task: &WorkstreamTask, by: &ProviderId, to: &ProviderId, words: &str) -> Outcome<()> {
        let room = self.room()?;
        let Some(reply) = room.messages.iter().rev().find(|m| crate::stream::on_task(m, &task.id)).cloned() else { return Ok(()) };
        let reply: Live = Arc::new(reply.into());
        self.track(&reply, Some(&task.id), None).did(by, WorkKind::Handoff, short_label(to), words);
        self.status(format!("{} · {words}", task_name(task)));
        self.update(&reply).map(drop)
    }

    /// The tries are used up. Work that broke the check goes back out, and the task waits for another idea.
    fn give_up(&self, task: &WorkstreamTask, report: String, tries: usize, plan: &Plan, rules: &StreamRules, copy: Option<&TaskCopy>) -> Outcome<String> {
        let halted = self.halted(plan);
        let tried = if tries > 0 { format!(" It was tried again {tries} {} by itself.", if tries == 1 { "time" } else { "times" }) } else { String::new() };
        let mut taken_back = String::new();
        if let Some(copy) = copy {
            // Its changes were never in the project. Work that never got as far as its check is kept.
            if halted.is_none() && task.gate.is_some() && !unreviewed(task.gate.as_ref()) && !copy.clashes() {
                // What an earlier run brought in stays in.
                self.hold_changes(task, &copy.dir(), NOT_ACCEPTED)?;
            }
        } else if halted.is_none() && rules.recover && plan.baseline != Some(false) && task.gate.as_ref().is_some_and(|g| g.check == GateCheck::Failed || g.held == Some(true) && g.review.is_none()) {
            taken_back = self.take_back(task, plan)?;
        }
        if let Some(why) = halted {
            return Ok(format!("{report}{tried}\n\n{why} The task stays on the list."));
        }
        let why = task.result.clone().unwrap_or_default();
        let nobody = all_out(task, &plan.agents);
        let stopped = if nobody { format!("{STOPPED_TRYING} Say how to go on, or put another agent on the team.\n") } else { String::new() };
        self.change_task(&task.id, |t| {
            t.status = TaskStatus::Blocked;
            t.result = Some(both_ends(&format!("{stopped}Not accepted after {} tries.{taken_back}\n{why}", tries + 1), 12_000));
        })?;
        if nobody {
            return Ok(format!("{report}{tried}{taken_back}\n\n{STOPPED_TRYING} {ASK_THE_USER}"));
        }
        Ok(format!("{report}{tried}{taken_back}\n\nThe task is blocked now. Change the approach, split it, or tell the user what is needed."))
    }

    /// Reverts what a task changed, the latest first, and runs the check again to see that the project is whole.
    fn take_back(&self, task: &WorkstreamTask, plan: &Plan) -> Outcome<String> {
        let changes = self.task_changes(&task.id)?;
        let Some(folder) = plan.folder.as_deref().filter(|_| !changes.is_empty()) else { return Ok(String::new()) };
        let mut open = Vec::new();
        for change in &changes {
            if let Err(error) = self.engine.revert_change(&self.room_id, &change.id) {
                open.push(format!("{} ({error})", change_label(change)));
            }
        }
        self.check()?;
        let done = changes.len() - open.len();
        let mut words = format!(" {done} of its {} changes {} taken back.", changes.len(), if done == 1 { "was" } else { "were" });
        if !open.is_empty() {
            words += &format!(" These could not be: {}.", open.join(", "));
        }
        if !plan.check.is_empty() {
            // It shows with the task's work, so nobody thinks that all agents are silent meanwhile.
            let room = self.room()?;
            let reply = room.messages.iter().rev().find(|m| crate::stream::on_task(m, &task.id)).cloned();
            let by = reply.as_ref().and_then(|m| m.provider_id.clone()).or_else(|| task.agent.clone()).unwrap_or_default();
            let ran = match reply {
                Some(reply) => {
                    let reply: crate::run::Live = std::sync::Arc::new(reply.into());
                    let ran = self.run_check(folder, &by, plan, &self.track(&reply, Some(&task.id), None))?;
                    self.update(&reply)?;
                    ran
                }
                None => crate::terminal::run_command(&plan.check, folder, Duration::from_secs(15 * 60), &self.cancel, &|_, _| {})?,
            };
            self.check()?;
            words += if ran.passed() { " The check passes again." } else { " The check still fails without them." };
        }
        Ok(words)
    }

    /// Runs a command that shows whether a task works, and keeps it as evidence when it does.
    pub(crate) fn verify_task(&self, task: &WorkstreamTask, command: &str, by: &ProviderId, asked: &mut crate::lead::Asked, log: &WorkLog) -> Outcome<String> {
        if !shows_something(command) {
            return Ok("That command shows nothing about the work. Use one that tests it, for example the project’s tests or a script that fails when it is wrong.".into());
        }
        let (outcome, report) = self.perform_command(&Place::of(&*self.room()?), by, command, asked, log)?;
        if !matches!(&outcome, crate::lead::CommandOutcome::Ran(ran) if ran.passed()) {
            return Ok(format!("{} has no new evidence. {report}", task_name(task)));
        }
        self.change_task(&task.id, |t| t.proof.get_or_insert_default().push(proof(ProofKind::Command, format!("`{command}` worked"))))?;
        Ok(format!("Kept as evidence for {}. {report}", task_name(task)))
    }

    /// Runs the check before any work, so that a check that was broken already isn't blamed on a task.
    pub(crate) fn baseline(&self, folder: &str, commit: Option<String>, by: &ProviderId, plan: &Plan, log: impl FnOnce() -> Outcome<WorkLog>) -> Outcome<Option<bool>> {
        if plan.rules.is_none() || plan.check.is_empty() {
            return Ok(None);
        }
        let room = self.room()?;
        let known = stream_of(&room)?.checked.as_ref().filter(|c| c.command == plan.check && commit.as_ref().is_some_and(|now| *now == c.commit)).map(|c| c.passed);
        if known.is_some() {
            return Ok(known);
        }
        self.status("Running the check before any work");
        let passed = self.run_check(folder, by, plan, &log()?)?.passed();
        self.note_check(commit, passed, plan)?;
        Ok(Some(passed))
    }

    pub(crate) fn note_check(&self, commit: Option<String>, passed: bool, plan: &Plan) -> Outcome<()> {
        let Some(commit) = commit else { return Ok(()) };
        self.change_stream(|s| s.checked = Some(Checked { command: plan.check.clone(), commit, passed, at: now_ms().into(), ..Default::default() })).map(drop)
    }
}

/// What became of an agent's turn on a task.
enum Turned {
    Report(String),
    /// The user gave the task to this agent meanwhile.
    Moved(AgentChoice),
}

/// Part of a report on a task that its agent says is not finished.
pub(crate) const SAYS_LEFT: &str = "is not finished. The agent says what is left:";

/// What the orchestrator is told about a task that nobody on the team is left for.
pub(crate) const ASK_THE_USER: &str = "Don’t give it out again in the same form. Go on with the other tasks first. Then tell the user in plain words what keeps going wrong with it, and ask one clear question about how to go on.";

fn moved_words(instructions: &str, from: &ProviderId) -> String {
    format!("{instructions}\n\nThe user gave you this task while {} was working on it. Go on from what is there already.", short_label(from))
}

/// A command that worked and says something about the work. The app's own Git steps don't.
fn works(step: &WorkStep) -> bool {
    step.kind == WorkKind::Command && step.state == StepState::Done && step.picture.is_none() && step.command.as_deref().is_some_and(shows_something)
}
