//! What the engine reports while it works. Mirrors `StreamEvent` in `shared/types.ts`.

use crate::meter::UsageAlert;
use crate::terminal::{Pipe, Ran};
use agent_room_core::context::ContextHealth;
use agent_room_core::json::number;
use agent_room_core::ledger::{Compaction, Entry};
use agent_room_core::model::*;
use agent_room_core::work::Phase;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// A command an agent wants to run. It waits for the user's answer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandRequest {
    pub id: String,
    pub room_id: String,
    pub provider_id: ProviderId,
    pub command: String,
    #[serde(rename = "cwd")]
    pub folder: String,
    #[serde(with = "number")]
    pub requested_at: f64,
}

/// Something that happened in a room.
#[derive(Clone, Debug)]
pub enum Event {
    RunStarted { run_id: String, at: f64, lead: ProviderId },
    Status { text: String },
    MessageAdded(Arc<RoomMessage>),
    MessageUpdated(Arc<RoomMessage>),
    /// One step of a message being written.
    Step { message_id: String, step: WorkStep },
    Plan { message_id: String, plan: AgentPlan },
    Progress { agent: ProviderId, text: String, at: f64, message_id: Option<String>, phase: Option<Phase> },
    ChangeProposed(Arc<DiffProposal>),
    ChangeUpdated(Arc<DiffProposal>),
    StreamUpdated(Arc<Workstream>),
    MemoryUpdated(Arc<MemoryState>),
    Compacted(ContextHealth),
    RoomUpdated(Arc<Room>),
    /// Another agent stands in for one that can't answer.
    StoodIn { from: ProviderId, to: ProviderId, reason: String },
    /// The lead asks for help: from one agent, or from the whole team.
    Escalated { from: ProviderId, to: Option<ProviderId>, reason: String },
    Costs { costs: Arc<CostSummary>, task_usd: f64 },
    /// A request was written down, also one that failed or was stopped.
    Used(Arc<Entry>),
    /// A conversation was made shorter.
    Shortened(Arc<Compaction>),
    UsageAlert(UsageAlert),
    Terminal { run_id: String, pipe: Pipe, text: String },
    TerminalDone(Arc<Ran>),
    CommandRequested(CommandRequest),
    CommandResolved { request_id: String },
    NotesRead { message_id: String, note_ids: Vec<String> },
    RunEnded { stopped: bool },
    /// A phone had the room made.
    RoomMade(Arc<Room>),
    /// The room was archived or deleted. `next` is a new room, when that was the last one.
    RoomGone { next: Option<Arc<Room>> },
    /// The side chat answered, was stopped, or could not answer.
    SideEnded { error: Option<String> },
    Failed { error: String },
    /// Something about a project on GitHub is different now. It belongs to no room.
    GitHub { repo: String },
    /// Somebody wrote something on GitHub.
    GitHubNews(News),
}

/// What happened in a project on GitHub. Without a number it is about more than one thing.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct News {
    pub repo: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub number: Option<u64>,
    /// About a pull request rather than an issue.
    pub pull: bool,
    pub title: String,
    pub body: String,
}

pub type Listener = Arc<dyn Fn(&str, Event) + Send + Sync>;
