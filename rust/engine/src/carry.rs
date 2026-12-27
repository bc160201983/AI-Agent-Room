//! Agents go on in the conversation that their own program keeps: with the next step, and also with the next message,
//! after a pause or a stop, and when the app was started again. They hear only what they don't know yet.

use crate::files;
use crate::history::{Talk, brief, context_limit};
use crate::run::Run;
use agent_room_agents::{Carry, Known, ONCE, Turn};
use agent_room_core::context::active_messages;
use agent_room_core::model::*;
use agent_room_core::rooms::now_ms;
use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use uuid::Uuid;

/// Providers keep what they read before in their cache for about this long. Claude keeps a task for less, but an agent that
/// still knows what it did there corrects it faster than one that starts over.
const RECENT_MS: f64 = 3_600_000.0;
const MOST_FILES: usize = 40;
const MOST_STEPS: usize = 8;
/// How the side chat's answers are named among the messages that a conversation knows.
pub(crate) const ASIDE: &str = "side/";

/// A piece of work that agents can go on with. Each agent has a conversation of its own about it.
pub(crate) struct Thread {
    name: String,
    /// This time that it is worked on.
    pub run: String,
    /// What a new conversation starts with: this many messages, and the length of the last one.
    head: usize,
    head_size: usize,
}

impl Thread {
    /// `part` names the work in the room. Another project folder is other work.
    pub fn new(room: &Room, part: &str, run: &str, talk: &Talk) -> Self {
        let mut folder = DefaultHasher::new();
        room.workspace_path.hash(&mut folder);
        Thread { name: format!("{}/{part}/{:x}/", room.id, folder.finish()), run: run.into(), head: talk.turns.len(), head_size: talk.turns.last().map_or(0, |turn| turn.content.len()) }
    }

    fn name(&self, agent: &ProviderId) -> String {
        format!("{}{agent}", self.name)
    }
}

/// A short exchange. Its conversations are forgotten with it.
pub(crate) struct Once<'a>(&'a Run, String);

impl Once<'_> {
    pub fn carry(&self, config: &ProviderConfig) -> Option<Carry> {
        let limit = context_limit(&config.id);
        (config.mode == ConnectionMode::Cli).then(|| Carry {
            all: self.0.engine.conversations.clone(),
            name: format!("{}{}", self.1, config.id),
            run: self.1.clone(),
            seen: vec![],
            instead: None,
            head: 0,
            head_size: 0,
            most: limit + limit / 4,
        })
    }
}

impl Drop for Once<'_> {
    fn drop(&mut self) {
        self.0.engine.conversations.forget(&self.1);
    }
}

/// The room's messages that a conversation doesn't know. None when it knows some that are gone.
fn missed<'r>(room: &'r Room, known: &Known) -> Option<Vec<&'r RoomMessage>> {
    let there: HashSet<&str> = room.messages.iter().map(|m| m.id.as_str()).collect();
    // The side chat keeps only its latest messages, so older ones that it knows may be gone.
    let all = known.seen.iter().all(|id| id.starts_with(ASIDE) || there.contains(id.as_str()));
    all.then(|| active_messages(room).0.into_iter().filter(|m| !known.seen.contains(&m.id)).collect())
}

/// What an agent hears about its own message that was cut short. It knows the steps before `since`.
fn left_off(message: &RoomMessage, since: f64) -> String {
    let steps: Vec<String> = message.steps().iter().filter(|s| *s.started_at >= since && !matches!(s.kind, WorkKind::Read | WorkKind::Search | WorkKind::List)).map(|s| {
        let how = match s.state {
            StepState::Stopped | StepState::Running => "it was stopped",
            _ => s.detail.as_deref().unwrap_or("done"),
        };
        format!("- {} {}: {how}", if s.kind == WorkKind::Command { "command" } else { s.kind.as_str() }, brief(s.command.as_ref().unwrap_or(&s.target), 300))
    }).collect();
    let mut text = "You were stopped while you worked on this. What you did and read until then is above in this conversation, but the results of your last requests may be missing.".to_owned();
    if !steps.is_empty() {
        text += &format!(" Your last steps ended like this:\n{}", steps[steps.len().saturating_sub(MOST_STEPS)..].join("\n"));
    }
    // It may not have read these.
    for note in message.notes.iter().flatten() {
        text += &format!("\nThe user sent this while you worked: {}", note.text.trim());
    }
    text
}

impl Run {
    pub(crate) fn once(&self) -> Once<'_> {
        Once(self, format!("{ONCE}{}/", Uuid::new_v4()))
    }

    /// How an agent goes on with a piece of work. `seen` are the room's messages that it will know after this request.
    /// `instead` says what a conversation from an earlier time has to hear, or None when it can't be used.
    pub(crate) fn carry(&self, thread: &Thread, config: &ProviderConfig, seen: Vec<String>, instead: impl Fn(&Known) -> Option<Vec<Turn>>) -> Option<Carry> {
        if config.mode != ConnectionMode::Cli {
            return None;
        }
        let (all, name, limit) = (self.engine.conversations.clone(), thread.name(&config.id), context_limit(&config.id));
        let mut carry = Carry { name, run: thread.run.clone(), seen, instead: None, head: thread.head, head_size: thread.head_size, most: limit + limit / 4, all };
        if let Some(known) = carry.all.known(&carry.name).filter(|known| known.run != thread.run) {
            // Work that was cut short always goes on. After an answer, a long conversation costs more than it helps.
            carry.most = if !known.ended || !known.cut.is_empty() { limit } else if now_ms() - known.at < RECENT_MS { limit / 2 } else { limit / 4 };
            carry.instead = instead(&known);
        }
        Some(carry)
    }

    /// The work came to its end. An agent that goes on later knows these messages of the room.
    pub(crate) fn finished(&self, thread: &Thread, agent: &ProviderId, seen: Vec<String>) {
        self.engine.conversations.ended(&thread.name(agent), &thread.run, seen);
    }

    /// What an agent hears that goes on in this room: how its last work ended, which files changed, and the messages it
    /// doesn't know, put in words by `words`.
    pub(crate) fn since_then(&self, room: &Room, agent: &ProviderId, known: &Known, words: impl Fn(&[&RoomMessage]) -> Vec<Turn>) -> Option<Vec<Turn>> {
        let missed = missed(room, known)?;
        // Another agent may have finished it.
        let own = |m: &RoomMessage| (m.id == known.run || m.id == known.cut) && m.provider_id.as_ref() == Some(agent);
        let about = [missed.iter().rfind(|m| own(m)).map(|m| left_off(m, known.at)).unwrap_or_default(), self.changed_since(room.workspace_path.as_deref(), known.at)];
        let about = about.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("\n\n");
        let rest: Vec<&RoomMessage> = missed.iter().copied().filter(|m| !own(m)).collect();
        Some((!about.is_empty()).then(|| Turn::user(format!("[{about}]"))).into_iter().chain(words(&rest)).collect())
    }

    /// Which files an agent has to read again.
    pub(crate) fn changed_since(&self, folder: Option<&str>, since: f64) -> String {
        let Some(folder) = folder else { return String::new() };
        match files::changed(folder, since, MOST_FILES, &self.cancel) {
            Some(files) if files.is_empty() => "No file in the project changed since your last reply, so you don’t need to read again what you read before.".into(),
            Some(files) => format!("These files in the project changed since your last reply, so read them again before you use them: {}. What you read of the other files is still right.", files.join(", ")),
            None => "Many files in the project may have changed since your last reply. Read a file again before you change it or rely on it.".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_how_a_stopped_message_ended() {
        let step = |kind: WorkKind, target: &str, at: f64, state: StepState, detail: &str| WorkStep { kind, target: target.into(), started_at: at.into(), state, detail: Some(detail.into()), ..Default::default() };
        let message = RoomMessage {
            steps: Some(vec![
                step(WorkKind::Edit, "old.rs", 1.0, StepState::Done, "Applied"),
                step(WorkKind::Read, "b.rs", 6.0, StepState::Done, "Completed"),
                step(WorkKind::Edit, "a.rs", 7.0, StepState::Done, "Applied"),
                WorkStep { command: Some("cargo test".into()), ..step(WorkKind::Command, "Tests", 8.0, StepState::Stopped, "Interrupted") },
            ]),
            notes: Some(vec![Note { text: "Use tabs".into(), ..Default::default() }]),
            ..Default::default()
        };
        let text = left_off(&message, 5.0);
        assert!(text.ends_with("ended like this:\n- edit a.rs: Applied\n- command cargo test: it was stopped\nThe user sent this while you worked: Use tabs"), "{text}");
        assert!(left_off(&RoomMessage::default(), 5.0).ends_with("may be missing."));
    }

    #[test]
    fn a_conversation_with_messages_that_are_gone_is_not_used() {
        let message = |id: &str| RoomMessage { id: id.into(), ..Default::default() };
        let mut room = Room { messages: ["a", "b", "c", "d"].map(message).into(), compacted_before_message_id: Some("c".into()), ..Default::default() };
        let mut known = Known::default();
        known.seen = vec!["a".into(), "c".into(), format!("{ASIDE}gone")];
        // Older messages that it missed are in the room's memory, which its instructions have.
        assert_eq!(missed(&room, &known).unwrap().iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["d"]);
        room.messages.remove(0);
        assert!(missed(&room, &known).is_none());
    }
}
