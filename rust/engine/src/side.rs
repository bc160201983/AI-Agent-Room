//! Questions beside the chat, answered without touching the work. Mirrors `electron/orchestrator/sideChat.ts` and the
//! side chat of `workstream.ts`.

use crate::engine::Passed;
use crate::router::{Extra, Prompt, Route, Seen, enabled, ordered_team};
use crate::run::{Run, locked};
use crate::stream::{available, list_tasks};
use crate::trouble::{Outcome, fail};
use agent_room_agents::{Role, Tool, Turn};
use agent_room_core::catalog::short_label;
use agent_room_core::changes::change_label;
use agent_room_core::context::{js_start, memory_for_prompt};
use agent_room_core::ledger::Purpose;
use agent_room_core::model::*;
use serde_json::json;
use std::sync::Mutex;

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
            "Be brief and plain.",
            "=== SHARED MEMORY ===", &memory_for_prompt(&room.memory),
            "=== FILE CHANGES ===", &changes(&room),
            "=== LATEST FROM THE MAIN CHAT ===", &said,
        ].join("\n");
        let answer = self.inspect(room.workspace_path.as_deref(), &agent, settings, &Route { quiet: true, purpose: Purpose::SideChat, ..Default::default() }, &Seen::default(),
            &|_| Prompt { system: system.clone(), messages: messages.clone(), ..Default::default() }, None)?;
        Ok(answer.reply.text)
    }

    /// Asks a workstream's orchestrator. When the user wants the work to change, their message goes on to the one
    /// running it, word for word.
    pub(crate) fn ask_orchestrator(&self, text: &str, asked: &str, settings: &AppSettings) -> Outcome<String> {
        let room = self.room()?;
        let Some(stream) = &room.workstream else { return fail("This workstream no longer exists.") };
        let chosen = available(settings, &stream.orchestrator, "orchestrator")?;
        let agent = stream.orchestrator.provider_id.clone();
        let messages = earlier(&stream.side, asked);
        let tasks = list_tasks(room.tasks());
        let said = latest(&room, |m| match (&m.role, &m.workstream) {
            (MessageRole::User, _) => "User".into(),
            (_, Some(by)) if by.by == StreamPart::Agent => by.label.clone().unwrap_or_else(|| "Agent".into()),
            _ => "Orchestrator".into(),
        });
        let system = [
            "You are the orchestrator of a workstream in AI Agent Room. The user writes to you in a side chat, beside the work in the main chat.",
            "Answer questions here, from the notes below and the project files. When the user asks for a change to the work itself, such as an instruction, a change to the plan, tasks or agents, or to stop, call pass_to_orchestrator. Their message then reaches the orchestrator running the work, which acts on it. Then say in one short line what happens next. You cannot change files or tasks here yourself.",
            "Be brief and plain.",
            "=== GOAL ===", &stream.goal, "=== TASKS ===", &tasks, "=== FILE CHANGES ===", &changes(&room),
            "=== LATEST FROM THE MAIN CHAT ===", &said,
        ].join("\n");
        let passed: Mutex<bool> = Mutex::default();
        let pass = |_: &_| {
            let mut passed = locked(&passed);
            if *passed {
                return "It is already passed on.".to_owned();
            }
            let result = self.engine.pass_on(&self.room_id, text);
            if result == Passed::Busy {
                return "The orchestrator can’t take messages at this moment. Tell the user to send it again in a moment.".into();
            }
            *passed = true;
            let (mark, answer) = if result == Passed::Read {
                (SidePassed::Read, "Passed on. The orchestrator reads it before its next step and acts on it.")
            } else {
                (SidePassed::Started, "The work was not running, so the message started it. The orchestrator is acting on it now.")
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
            name: "pass_to_orchestrator".into(),
            description: "Pass the user’s latest message, word for word, to the orchestrator running the work. Use it when the user asks for a change to the work: an instruction, a change to the plan, tasks or agents, or to stop. Not for questions.".into(),
            parameters: json!({ "type": "object", "properties": {} }),
        };
        let answer = self.inspect(room.workspace_path.as_deref(), &agent, &chosen, &Route { quiet: true, purpose: Purpose::SideChat, ..Default::default() }, &Seen::default(),
            &|_| Prompt { system: system.clone(), messages: messages.clone(), ..Default::default() }, Some(&Extra { tools: vec![tool], run: &pass }))?;
        Ok(answer.reply.text)
    }
}
