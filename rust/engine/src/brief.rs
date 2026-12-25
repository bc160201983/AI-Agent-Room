//! What a summary of older messages has to hold on to.
//!
//! An agent writes the summary, and it can leave things out. So the app adds what it finds in its own records, and the
//! user's rules word for word. It reads them from the room's saved messages each time, also from ones that were
//! summarized long ago, so nothing wears away from one summary to the next.

use crate::history::{brief, bullets};
use crate::trouble::pattern;
use agent_room_core::context::{js_len, js_start};
use agent_room_core::model::*;
use std::collections::HashSet;

pub const DISTILL: &str = "Distill this engineering conversation into a technical brief from which the work can go on without the messages. Write under 450 words, with exactly these headings, each on a line of its own:\n\
## Objective\nWhat the user wants in the end, and what they asked for last.\n\
## Constraints\nEvery rule, limit and preference the user gave. Keep their words.\n\
## Done\nWhat is finished, with the files and how it was checked.\n\
## Failed experiments\nWhat was tried and did not work, and why, so nobody repeats it.\n\
## Pending\nWhat is not finished, not checked, or waits for the user, and the next step.\n\
## Key facts\nCode paths, names, numbers and decisions that the work depends on.\n\
Write \"None.\" under a heading that has nothing. If there is an existing brief, keep everything in it that still holds. Omit chatter.";

const HEADINGS: [&str; 5] = ["Objective", "Constraints", "Done", "Failed experiments", "Pending"];
const MARK: &str = "=== KEPT BY THE APP FROM THE ROOM’S OWN RECORDS ===";
/// The user's rules get the most room, the newest first.
const RULES: usize = 3600;
const REQUESTS: usize = 2200;
const REST: usize = 1200;

/// A brief without the part that the app adds, which is made anew each time.
pub fn written(brief: &str) -> &str {
    brief.split(MARK).next().unwrap_or_default().trim_end()
}

fn sentences(text: &str) -> Vec<String> {
    pattern!(CODE, r"(?s)```.*?(```|$)");
    pattern!(ENDS, r"[.!?;]+(\s+|$)|\n+");
    let text = CODE.replace_all(text, "\n");
    let mut list = Vec::new();
    let mut from = 0;
    for end in ENDS.find_iter(&text) {
        list.push(text[from..end.end()].trim());
        from = end.end();
    }
    list.push(text[from..].trim());
    list.into_iter().map(|s| s.trim_start_matches(['-', '*', '•', ' ']).split_whitespace().collect::<Vec<_>>().join(" ")).filter(|s| js_len(s) > 5).collect()
}

/// A sentence that limits what may be done, or how.
fn is_rule(sentence: &str) -> bool {
    pattern!(RULE, r"(?i)\b(do not|don['’]?t|dont|never|must|mustn['’]?t|should(n['’]?t| not| only| always)|cannot|can['’]?t|only|always|without|no longer|no more|avoid|keep|preserve|not allowed|make sure|leave .{1,60} alone|instead of|at (most|least)|unless|before (you|we|any)|required?|forbidden|stop (using|doing|making))\b");
    RULE.is_match(sentence)
}

/// The items that fit, taken from the end, in their own order.
fn newest(items: Vec<String>, most: usize) -> (Vec<String>, usize) {
    let mut left = most as i64;
    let count = items.len();
    let mut kept: Vec<String> = items.into_iter().rev().take_while(|item| { left -= js_len(item) as i64 + 3; left >= 0 }).collect();
    kept.reverse();
    let gone = count - kept.len();
    (kept, gone)
}

/// What the app keeps itself.
#[derive(Debug, Default, PartialEq)]
pub struct Kept {
    pub text: String,
    /// In a few words, for the user.
    pub labels: Vec<String>,
}

fn counted(count: usize, one: &str, more: &str) -> Option<String> {
    (count > 0).then(|| format!("{count} {}", if count == 1 { one } else { more }))
}

/// Reads the room's records. `old` are all the messages that agents won't read any more, the oldest first.
pub fn kept(room: &Room, old: &[&RoomMessage]) -> Kept {
    let memory = &room.memory;
    let mut parts = Vec::new();
    let mut section = |title: &str, items: &[String], gone: usize| if !items.is_empty() {
        parts.push(format!("{title}{}\n{}", if gone > 0 { format!(" ({gone} older ones left out)") } else { String::new() }, bullets(items)));
    };

    // Messages sent while an agent worked count as well.
    let said: Vec<&str> = old.iter().flat_map(|m| {
        let own = (m.role == MessageRole::User).then_some(m.content.as_str());
        own.into_iter().chain(m.notes.iter().flatten().map(|n| n.text.as_str()))
    }).filter(|t| !t.trim().is_empty()).collect();
    let mut seen: HashSet<String> = memory.invariants.iter().map(|i| i.to_lowercase()).collect();
    // The newest copy of a rule that was said again stays.
    let mut rules: Vec<String> = said.iter().rev().flat_map(|text| sentences(text).into_iter().rev()).filter(|s| is_rule(s) && seen.insert(s.to_lowercase())).map(|s| brief(&s, 400)).collect();
    rules.reverse();
    let (rules, gone) = newest(rules, RULES);
    let requests: Vec<String> = said.iter().map(|t| brief(t, 260)).collect();
    // The first request says what it is all about.
    let first = requests.first().cloned();
    let (mut requests, mut left_out) = newest(requests, REQUESTS);
    if left_out > 0 && let Some(first) = first {
        requests.insert(0, first);
        left_out -= 1;
    }
    section("What the user asked for, in order:", &requests, left_out);
    section("Rules the user gave, word for word. They still hold unless the user took them back:", &rules, gone);

    // A command that failed and never passed after that.
    let steps: Vec<_> = old.iter().flat_map(|m| m.steps()).filter(|s| s.kind == WorkKind::Command).collect();
    let name = |s: &WorkStep| s.command.clone().unwrap_or_else(|| s.target.clone());
    let mut failed: Vec<String> = Vec::new();
    for (at, step) in steps.iter().enumerate().filter(|(_, s)| s.state == StepState::Failed) {
        let command = name(step);
        if !steps[at + 1..].iter().any(|s| name(s) == command) && !memory.dead_ends.iter().any(|d| d.contains(&command)) {
            failed.push(brief(&format!("{command}: {}", step.detail.as_deref().unwrap_or("failed")), 200));
        }
    }
    let (failed, gone) = newest(failed, REST);
    section("Commands that failed and did not pass since:", &failed, gone);

    let open: Vec<String> = old.iter().rev().find_map(|m| m.plans().last()).into_iter().flat_map(|plan| &plan.steps)
        .filter(|s| !matches!(s.status, PlanStatus::Completed | PlanStatus::Cancelled)).map(|s| brief(&s.text, 200)).collect();
    // A newer plan that agents still read takes its place.
    let newer = room.messages.iter().rev().find(|m| !m.plans().is_empty()).is_some_and(|m| !old.iter().any(|o| o.id == m.id));
    let (open, _) = newest(if newer { vec![] } else { open }, REST);
    section("Steps of the last plan that were not finished:", &open, 0);
    let unfinished: Vec<String> = old.iter().rev().find(|m| m.role == MessageRole::Assistant).filter(|m| m.step_limit.is_some() || m.steps().iter().any(|s| s.state == StepState::Stopped))
        .map(|m| format!("The last answer before this ended early: {}", brief(&m.content, 300))).into_iter().collect();
    section("Not finished:", &unfinished, 0);

    let tasks = room.board().map(|s| s.tasks.as_slice()).unwrap_or_default();
    let done = tasks.iter().filter(|t| t.status == TaskStatus::Done).count();
    let waiting = room.diff_proposals.iter().filter(|p| p.status == ProposalStatus::Pending).count();
    let labels = [
        counted(requests.len(), "request", "requests"),
        counted(rules.len(), "rule word for word", "rules word for word"),
        counted(memory.invariants.len(), "pinned rule", "pinned rules"),
        counted(done, "finished task", "finished tasks"),
        counted(memory.dead_ends.len() + failed.len(), "failed attempt", "failed attempts"),
        counted(tasks.len() - done + open.len() + unfinished.len(), "open step", "open steps"),
        counted(waiting, "change waiting for you", "changes waiting for you"),
    ];
    Kept { text: parts.join("\n"), labels: labels.into_iter().flatten().collect() }
}

/// The headings a summary left out, or left empty.
fn missing(text: &str) -> Vec<&'static str> {
    HEADINGS.into_iter().filter(|heading| {
        let mut lines = text.lines().skip_while(|line| {
            let line = line.trim().trim_start_matches(['#', '*', ' ']).trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || c == ')' || c == ' ');
            !line.to_lowercase().starts_with(&heading.to_lowercase())
        });
        // "Objective: ship it" has its words on the same line.
        let Some(first) = lines.next() else { return true };
        let rest = first.split_once(':').map(|(_, rest)| rest.trim_matches(['*', ' '])).unwrap_or_default();
        rest.is_empty() && lines.find(|line| !line.trim().is_empty()).is_none_or(|line| line.trim_start().starts_with('#'))
    }).collect()
}

/// A summary with everything in it that must not be lost. `by_agent` says that it should have the headings.
pub fn complete(text: &str, by_agent: bool, room: &Room, kept: &Kept) -> String {
    let mut text = js_start(text.trim(), 9000).to_owned();
    let gaps = if by_agent { missing(&text) } else { vec![] };
    let mut unknown = Vec::new();
    for gap in gaps {
        let known = match gap {
            "Objective" if room.memory.goal.is_empty() => room.board().map(|s| s.goal.clone()).unwrap_or_default(),
            "Objective" => room.memory.goal.clone(),
            "Failed experiments" => room.memory.dead_ends.join("; "),
            "Done" if !room.memory.files_changed.is_empty() => format!("Files changed: {}", room.memory.files_changed.join(", ")),
            "Constraints" => room.memory.invariants.join("; "),
            _ => String::new(),
        };
        if known.trim().is_empty() {
            unknown.push(gap);
        } else {
            text += &format!("\n## {gap}\n{}", known.trim());
        }
    }
    if !unknown.is_empty() {
        text += &format!("\nThe summary says nothing about: {}.", unknown.join(", ").to_lowercase());
    }
    if kept.text.is_empty() { text } else { format!("{text}\n\n{MARK}\n{}", kept.text) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(id: &str, role: MessageRole, text: &str) -> RoomMessage {
        RoomMessage { id: id.into(), role, content: text.into(), ..Default::default() }
    }

    #[test]
    fn finds_the_users_rules_in_their_own_words() {
        let text = "Fix the login.\nDo not touch the payment code! It should only use port 8080; thanks\n- never push without asking\n```\nmust not count, it is code\n```\nWhat is this? i told you dont install anything. Good";
        let rules: Vec<_> = sentences(text).into_iter().filter(|s| is_rule(s)).collect();
        assert_eq!(rules, ["Do not touch the payment code!", "It should only use port 8080;", "never push without asking", "i told you dont install anything."]);
    }

    #[test]
    fn keeps_what_an_agent_may_leave_out() {
        let failed = |command: &str, state| WorkStep { kind: WorkKind::Command, target: "npm test".into(), command: Some(command.into()), state, detail: Some("Exit 1".into()), ..Default::default() };
        let plan = AgentPlan { steps: vec![PlanStep { text: "Write it".into(), status: PlanStatus::Completed, ..Default::default() }, PlanStep { text: "Test it".into(), ..Default::default() }], ..Default::default() };
        let mut work = message("2", MessageRole::Assistant, "Half done");
        work.steps = Some(vec![failed("npm test", StepState::Failed), failed("npm run lint", StepState::Failed), failed("npm run lint", StepState::Done)]);
        work.plans = Some(vec![plan]);
        work.notes = Some(vec![Note { text: "Keep the old name.".into(), ..Default::default() }]);
        work.step_limit = Some(9.0.into());
        let mut room = Room { messages: vec![message("1", MessageRole::User, "Build the shop. Never use jQuery."), work, message("3", MessageRole::User, "Go on")], ..Default::default() };
        room.memory.dead_ends = vec!["Tried X".into()];
        let old: Vec<&RoomMessage> = room.messages[..2].iter().collect();
        let kept = kept(&room, &old);
        assert_eq!(kept.text, "What the user asked for, in order:\n- Build the shop. Never use jQuery.\n- Keep the old name.\n\
            Rules the user gave, word for word. They still hold unless the user took them back:\n- Never use jQuery.\n- Keep the old name.\n\
            Commands that failed and did not pass since:\n- npm test: Exit 1\nSteps of the last plan that were not finished:\n- Test it\nNot finished:\n- The last answer before this ended early: Half done");
        assert_eq!(kept.labels, ["2 requests", "2 rules word for word", "2 failed attempts", "2 open steps"]);

        // The next summary starts from the words of the last one, without the app's part.
        let whole = complete("## Objective\nA shop\n## Constraints\nNone.\n## Done\n\n## Failed experiments\nX\nPending: test it", true, &room, &kept);
        assert!(whole.contains("\nThe summary says nothing about: done.\n") && whole.ends_with("ended early: Half done"), "{whole}");
        assert!(written(&whole).ends_with("nothing about: done.") && !written(&whole).contains("jQuery"));
        room.memory.files_changed = vec!["shop.js".into()];
        assert_eq!(written(&complete("It went well.", true, &room, &kept)), "It went well.\n## Done\nFiles changed: shop.js\n## Failed experiments\nTried X\nThe summary says nothing about: objective, constraints, pending.");
    }

    #[test]
    fn a_very_long_conversation_keeps_its_start_and_its_latest_rules() {
        let messages: Vec<_> = (0..900).map(|n| message(&n.to_string(), MessageRole::User, &format!("Request number {n} about the shop. Never break rule {n}."))).collect();
        let room = Room { messages, ..Default::default() };
        let kept = kept(&room, &room.messages.iter().collect::<Vec<_>>());
        assert!(kept.text.contains("- Request number 0 about") && kept.text.contains("- Request number 899") && kept.text.contains("- Never break rule 899."));
        assert!(kept.text.contains("older ones left out") && js_len(&kept.text) < 6800, "{}", js_len(&kept.text));
    }

    #[test]
    fn sees_which_headings_a_summary_left_out() {
        assert_eq!(missing("Some text"), HEADINGS);
        assert_eq!(missing("**1. Objective**\nShip\n**2. Constraints:** none\n### Done\nA\n## failed experiments\nB\n## Pending\nC"), Vec::<&str>::new());
        assert_eq!(missing("## Objective\nShip\n## Constraints\nnone\n## Done\nA\n## Failed experiments\n## Pending"), ["Failed experiments", "Pending"]);
    }
}
