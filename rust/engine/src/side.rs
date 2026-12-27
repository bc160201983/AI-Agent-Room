//! Questions beside the chat, answered without touching the work. Where a room has an orchestrator, it is the one that
//! answers: it knows there what it knows in its work, and remembers in its work what was said there. In the Electron app
//! the side chat is a conversation of its own.

use crate::attachments::images_for;
use crate::engine::Passed;
use crate::history::{brief, context_limit};
use crate::router::{Extra, Prompt, Route, Seen, enabled, ordered_team};
use crate::run::{Run, locked};
use crate::stream::{Mind, list_tasks, orchestrator_settings, split_ending};
use crate::trouble::{Outcome, fail};
use agent_room_agents::{Role, Tool, Turn};
use agent_room_core::catalog::short_label;
use agent_room_core::changes::change_label;
use agent_room_core::context::{js_start, memory_for_prompt};
use agent_room_core::ledger::Purpose;
use agent_room_core::model::*;
use agent_room_core::workstream::task_name;
use serde_json::json;
use std::sync::{Arc, Mutex};

/// How an answer starts that is none, because it was stopped or failed.
pub(crate) const NO_ANSWER: [&str; 2] = ["Stopped before an answer arrived.", "Could not answer."];
/// What the orchestrator takes along from the room for one question, in tokens. Its own work has more.
const BUDGET: f64 = 10_000.0;

/// A question in the side chat and its answer.
pub(crate) type Exchange<'a> = (&'a SideMessage, &'a SideMessage);

/// The questions that were answered. After a stop, the next question may come before the words about the last one.
pub(crate) fn exchanges(side: &[SideMessage]) -> Vec<Exchange<'_>> {
    let (mut open, mut found) = (Vec::new(), Vec::new());
    for message in side {
        if message.role == MessageRole::User {
            open.push(message);
        } else if NO_ANSWER.iter().any(|words| message.content.starts_with(words)) {
            open.drain(..open.len().min(1));
        } else if let Some(asked) = open.pop() {
            found.push((asked, message));
        }
    }
    found
}

/// What was said in the side chat, for the orchestrator's own conversation.
pub(crate) fn said_aside(said: &[Exchange]) -> String {
    const LONGEST: usize = 2200;
    said.iter().map(|(asked, answer)| {
        let too = if asked.passed.is_some() { " (you also got this as a message for the work)" } else { "" };
        format!("The user{too}: {}\nYou: {}", js_start(&asked.content, LONGEST), js_start(&answer.content, LONGEST))
    }).collect::<Vec<_>>().join("\n\n")
}

/// What the agents are doing at this moment.
fn at_work(room: &Room) -> String {
    let lines: Vec<String> = room.tasks().iter().filter(|task| task.status == TaskStatus::Doing).map(|task| {
        let message = room.messages.iter().rfind(|m| m.workstream.as_ref().is_some_and(|w| w.by == StreamPart::Agent && w.task_id.as_ref() == Some(&task.id)));
        let steps = message.map(RoomMessage::steps).unwrap_or_default();
        let latest: Vec<String> = steps[steps.len().saturating_sub(4)..].iter().map(|s| {
            let what = brief(s.command.as_ref().unwrap_or(&s.target), 160);
            format!("{} {what}{}", s.kind, if s.state == StepState::Running { " (going on now)" } else { "" })
        }).collect();
        let words = message.map(|m| brief(&m.content, 800)).filter(|words| !words.is_empty()).map(|words| format!(" It wrote: {words}")).unwrap_or_default();
        let agent = task.agent.as_ref().map_or("An agent", short_label);
        let done = if steps.is_empty() { "is starting".into() } else { format!("has done {} steps. The latest: {}.", steps.len(), latest.join("; ")) };
        format!("- {} {}: {agent} {done}{words}", task_name(task), task.title)
    }).collect();
    if lines.is_empty() { "(nobody)".into() } else { lines.join("\n") }
}

/// The latest questions and answers, as the agent reads them, up to the one it should answer.
fn earlier(side: &[SideMessage], asked: &str) -> Vec<Turn> {
    let end = side.iter().position(|m| m.id == asked).map_or(side.len(), |at| at + 1);
    side[end.saturating_sub(13)..end].iter().map(|m| Turn {
        role: if m.role == MessageRole::User { Role::User } else { Role::Assistant },
        content: if m.id == asked { m.content.clone() } else { js_start(&m.content, 4000).into() },
        ..Default::default()
    }).collect()
}

fn latest(room: &Room, speaker: impl Fn(&RoomMessage) -> String) -> String {
    let said: Vec<_> = room.messages.iter().filter(|m| !m.content.is_empty() && m.role != MessageRole::System).collect();
    let words = said[said.len().saturating_sub(8)..].iter().map(|m| format!("{}: {}", speaker(m), js_start(&m.content, 1200))).collect::<Vec<_>>().join("\n\n");
    if words.is_empty() { "(nothing yet)".into() } else { words }
}

fn changes(room: &Room) -> String {
    let list = room.diff_proposals.iter().take(30).map(|p| format!("- {} ({})", change_label(p), p.status)).collect::<Vec<_>>().join("\n");
    if list.is_empty() { "(none yet)".into() } else { list }
}

impl Run {
    /// Asks the room's lead, or the first connected agent, in an ordinary room.
    pub(crate) fn ask_beside(&self, asked: &str, settings: &AppSettings) -> Outcome<String> {
        let room = self.room()?;
        let lead = Some(room.lead_provider.clone()).filter(|id| enabled(settings, id)).or_else(|| ordered_team(settings).first().map(|p| p.id.clone()));
        let Some(agent) = lead else { return fail("Connect an agent in Settings first.") };
        let messages = earlier(room.side.as_deref().unwrap_or_default(), asked);
        let said = latest(&room, |m| if m.role == MessageRole::User { "User".into() } else { m.provider_id.as_ref().map_or("Assistant", short_label).to_owned() });
        let system = [
            &format!("You are {} in AI Agent Room. The user is asking you something in a side chat while the main chat continues.", short_label(&agent)),
            "Answer from the notes below and the project files. You cannot change files or instructions here. If the user wants the work itself to change, tell them to write it in the main chat.",
            crate::lead::ONLY_THE_USER_KNOWS,
            "Be brief and plain.",
            "=== SHARED MEMORY ===", &memory_for_prompt(&room.memory),
            "=== FILE CHANGES ===", &changes(&room),
            "=== LATEST FROM THE MAIN CHAT ===", &said,
        ].join("\n");
        let answer = self.inspect(room.workspace_path.as_deref(), &agent, settings, &Route { quiet: true, purpose: Purpose::SideChat, ..Default::default() }, &Seen::default(),
            &|_| Prompt { system: system.clone(), messages: messages.clone(), ..Default::default() }, None)?;
        Ok(answer.reply.text)
    }

    /// The orchestrator itself answers, from its own conversation. When the user wants the work to change, their message
    /// goes along into it, word for word.
    pub(crate) fn ask_orchestrator(&self, text: &str, asked: &str, settings: &AppSettings) -> Outcome<String> {
        let room = self.room()?;
        let Some(stream) = &room.workstream else { return fail("This workstream no longer exists.") };
        let chosen = orchestrator_settings(settings, stream)?;
        let agent = stream.orchestrator.provider_id.clone();
        let mind = self.engine.mind(&self.room_id).unwrap_or_else(|| Arc::new(Mind::at_rest(&room, stream, settings)));
        let mut talk = mind.conversation(settings.context_budget_tokens.min(BUDGET))?;
        // This is sent anew for every question, so it is kept shorter than in the work.
        let limit = context_limit(&agent) / 4;
        if talk.size() > limit {
            talk.make_room(limit, "");
        }
        let fresh: Vec<Exchange> = exchanges(&stream.side).into_iter().filter(|(_, answer)| !mind.aside.contains(&answer.id)).collect();
        if !fresh.is_empty() {
            talk.say(&format!("In the side chat you and the user said since then:\n\n{}", said_aside(&fresh)));
        }
        let working = self.engine.is_running(&self.room_id);
        talk.say(&[
            if working { "[The work goes on. This is how it stands right now.]" } else { "[The work is not running. This is how it stands.]" },
            "=== TASKS NOW ===", &list_tasks(room.tasks()), "=== AGENTS AT WORK ===", &at_work(&room), "=== FILE CHANGES ===", &changes(&room),
            "=== THE USER WRITES TO YOU IN THE SIDE CHAT ===", text,
        ].join("\n"));
        let system = [
            &mind.system,
            "=== SIDE CHAT ===",
            "The user is talking to you directly now, beside the main chat. You are the same orchestrator here: everything you know and said in the work counts, and in the work you will remember what is said here. The work does not wait for this answer.",
            "Answer from what you know, and read project files when you need to. Only the file tools and act_on_it work here. Your rules about planning, giving out tasks and ending the run do not apply to this answer.",
            "When the user asks for a change to the work, such as an instruction, a change to the plan, tasks or agents, or to stop, call act_on_it. It takes their message into the work, where you act on it at your next step. Then say in a sentence what you will do. Do not say it is done yet. If they only ask something, just answer.",
            crate::lead::ONLY_THE_USER_KNOWS,
            "Be brief and plain.",
        ].join("\n");
        let passed: Mutex<bool> = Mutex::default();
        let pass = |_: &_| {
            let mut passed = locked(&passed);
            if *passed {
                return "You already have it in the work.".to_owned();
            }
            let result = self.engine.pass_on(&self.room_id, text);
            if result == Passed::Busy {
                return "The work can’t take a message at this moment. Tell the user to send it again in a moment.".into();
            }
            *passed = true;
            let (mark, answer) = if result == Passed::Read {
                (SidePassed::Read, "You have it in the work now, and act on it before your next step there.")
            } else {
                (SidePassed::Started, "The work was not running, so this message started it. You are acting on it there now.")
            };
            let _ = self.engine.change_room(&self.room_id, |room| {
                if let Some(message) = room.workstream.iter_mut().flat_map(|s| &mut s.side).find(|m| m.id == asked) {
                    message.passed = Some(mark);
                }
                Ok(())
            });
            answer.into()
        };
        let tool = Tool {
            name: "act_on_it".into(),
            description: "Take the user’s latest message into the work, word for word, and act on it there. Use it when the user asks for a change to the work: an instruction, a change to the plan, tasks or agents, or to stop. Not for questions.".into(),
            parameters: json!({ "type": "object", "properties": {} }),
        };
        let images = images_for(&self.engine.store, mind.start.messages.iter()).unwrap_or_default();
        let answer = self.inspect(room.workspace_path.as_deref(), &agent, &chosen, &Route { quiet: true, purpose: Purpose::SideChat, ..Default::default() }, &Seen::default(),
            &|_| Prompt { system: system.clone(), messages: talk.turns.clone(), images: images.clone(), ..Default::default() }, Some(&Extra { tools: vec![tool], run: &pass }))?;
        // How a run ends is said in a line that the user doesn't see.
        let words = split_ending(&answer.reply.text).0;
        if words.is_empty() { fail("The orchestrator gave no answer. Ask it again.") } else { Ok(words) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairs_each_answer_with_its_question() {
        let said = |role: MessageRole, content: &str| SideMessage { role, content: content.into(), ..Default::default() };
        let (user, agent) = (MessageRole::User, MessageRole::Assistant);
        let side = [said(user.clone(), "a"), said(agent.clone(), "A"), said(user.clone(), "b"), said(agent.clone(), "Could not answer. No network"), said(user.clone(), "c"), said(user.clone(), "d"),
            said(agent.clone(), NO_ANSWER[0]), said(agent, "D"), said(user, "e")];
        assert_eq!(exchanges(&side).iter().map(|(q, a)| (q.content.as_str(), a.content.as_str())).collect::<Vec<_>>(), [("a", "A"), ("d", "D")]);
    }
}
