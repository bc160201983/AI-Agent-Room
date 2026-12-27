//! The data both apps share. Mirrors `shared/types.ts`.
//!
//! Rooms are saved by more than one version of the app, on more than one PC. So nothing here fails on a value it
//! doesn't know: unknown names are kept as they are, and unknown fields are kept in `extra` and written back.

use crate::json::{Num, missing_or_null};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// Fields this version doesn't know.
pub type Extra = Map<String, Value>;

/// Milliseconds since 1970.
pub type Time = Num;

/// A set of names stored as text. A name from a newer version is kept in `Other`.
macro_rules! names {
    ($(#[$meta:meta])* $name:ident { $first:ident = $first_text:literal $(, $variant:ident = $text:literal)* $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(from = "String", into = "String")]
        pub enum $name {
            #[default]
            $first,
            $($variant,)*
            Other(String),
        }

        impl $name {
            pub const ALL: &'static [$name] = &[$name::$first $(, $name::$variant)*];

            pub fn as_str(&self) -> &str {
                match self {
                    $name::$first => $first_text,
                    $($name::$variant => $text,)*
                    $name::Other(text) => text,
                }
            }

            /// False for a name this version doesn't know.
            pub fn known(&self) -> bool {
                !matches!(self, $name::Other(_))
            }
        }

        impl From<&str> for $name {
            fn from(text: &str) -> Self {
                match text {
                    $first_text => $name::$first,
                    $($text => $name::$variant,)*
                    other => $name::Other(other.to_owned()),
                }
            }
        }

        impl From<String> for $name {
            fn from(text: String) -> Self {
                $name::from(text.as_str())
            }
        }

        impl From<$name> for String {
            fn from(value: $name) -> String {
                value.as_str().to_owned()
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

names!(ProviderId { Claude = "claude", ChatGpt = "chatgpt", Gemini = "gemini", Ollama = "ollama", OpenRouter = "openrouter" });
names!(ConnectionMode { Api = "api", Cli = "cli" });
names!(CollaborationMode { Lead = "lead", Council = "council", Pipeline = "pipeline" });
names!(EscalationStrategy { WarRoom = "war_room", Teammate = "teammate" });
names!(
    /// How much a workstream's agents may do before they ask.
    Autonomy { Low = "low", Medium = "medium", High = "high", Full = "full" }
);
names!(WorkstreamTemplate { General = "general", Quality = "quality", Project = "project", Research = "research", Custom = "custom" });
names!(ReasoningEffort { Default = "default", Low = "low", Medium = "medium", High = "high", XHigh = "xhigh", Max = "max" });
names!(AgentRole {
    General = "general", Architect = "architect", Builder = "builder", Debugger = "debugger", Researcher = "researcher", Reviewer = "reviewer",
});
names!(WorkKind {
    Read = "read", Search = "search", List = "list", Edit = "edit", Review = "review", Command = "command",
    Memory = "memory", Handoff = "handoff", Consult = "consult", Plan = "plan",
});
names!(StepState { Running = "running", Done = "done", Failed = "failed", Stopped = "stopped", Skipped = "skipped" });
names!(PlanStatus { Pending = "pending", InProgress = "in_progress", Completed = "completed", Cancelled = "cancelled", Blocked = "blocked" });
names!(PlanSource { Claude = "claude", Codex = "codex", Gemini = "gemini" });
names!(EntryStatus { Pending = "pending", Done = "done", Error = "error", Stopped = "stopped" });
names!(Verdict { Comment = "comment", Approved = "approved", ChangesRequested = "changes_requested" });
names!(CheckStatus { Untested = "untested", Passed = "passed", Failed = "failed" });
names!(ProposalStatus { Pending = "pending", Applied = "applied", Rejected = "rejected", Reverted = "reverted", Withdrawn = "withdrawn" });
names!(MessageRole { Assistant = "assistant", User = "user", System = "system" });
names!(TaskStatus { Todo = "todo", Doing = "doing", Done = "done", Blocked = "blocked" });
names!(GateCheck { None = "none", Passed = "passed", Failed = "failed" });
names!(GateOutcome { Empty = "empty", In = "in", Out = "out" });
names!(BranchMode { Current = "current", Local = "local", GitHub = "github" });
names!(StreamPart { Orchestrator = "orchestrator", Agent = "agent" });
names!(
    /// How the agents work on one task.
    TaskMode { Lead = "lead", Council = "council", Pipeline = "pipeline" }
);
names!(
    /// What shows that a task is really done.
    ProofKind { Check = "check", Command = "command", Review = "review", Benchmark = "benchmark", Answer = "answer", Read = "read", Picture = "picture" }
);
names!(
    /// What a task is for: it changes the project, or it only finds out, tests or measures.
    TaskKind { Build = "build", Look = "look" }
);
names!(
    /// What an agent is there for.
    Duty { Any = "any", Research = "research", Build = "build", Review = "review" }
);
names!(SidePassed { Read = "read", Started = "started" });
names!(NotificationKind { Approval = "approval", Finished = "finished", Failed = "failed", Update = "update" });

/// A stored record. Missing fields get their default, and unknown ones are kept in `extra`.
macro_rules! record {
    ($(#[$meta:meta])* $name:ident { $($body:tt)* }) => {
        $(#[$meta])*
        #[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
        #[serde(rename_all = "camelCase", default)]
        pub struct $name {
            $($body)*
            #[serde(flatten)]
            pub extra: Extra,
        }
    };
}

record!(Tokens {
    pub input: Num,
    pub output: Num,
});

record!(ConsultationEvent {
    pub id: String,
    pub from_provider: ProviderId,
    pub to_provider: ProviderId,
    pub question: String,
    pub answer: String,
    pub reason: String,
    pub timestamp: Time,
    pub cost_usd: Num,
    pub tokens: Tokens,
});

record!(FileLine {
    pub file_path: String,
    pub line: Num,
});

record!(
    /// A picture that shows finished work.
    Picture {
        /// The folder it is in, among the room's attachments. Empty until it is taken.
        pub set: String,
        /// What it should show, in the words of the agent that asked for it.
        pub shows: String,
    }
);

record!(WorkStep {
    pub id: String,
    pub provider_id: ProviderId,
    pub kind: WorkKind,
    pub target: String,
    pub state: StepState,
    pub started_at: Time,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<Time>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proposal_id: Option<String>,
    /// What a workstream's command was and the end of its output, because it may have run without asking.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub locations: Option<Vec<FileLine>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub picture: Option<Picture>,
});

record!(PlanStep {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub text: String,
    pub status: PlanStatus,
    /// What the agent calls the step while working on it, such as "Running tests".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_text: Option<String>,
});

record!(
    /// The latest plan one agent reported while writing a message. Each update replaces the last.
    AgentPlan {
        pub provider_id: ProviderId,
        pub source: PlanSource,
        pub steps: Vec<PlanStep>,
        pub updated_at: Time,
        /// Codex only says whether a step is done.
        #[serde(skip_serializing_if = "Option::is_none")]
        pub done_only: Option<bool>,
        /// Steps left out because the plan was longer than the app keeps.
        #[serde(skip_serializing_if = "Option::is_none")]
        pub more: Option<Num>,
    }
);

record!(CouncilEntry {
    pub provider_id: ProviderId,
    pub model: String,
    pub mode: ConnectionMode,
    pub content: String,
    pub status: EntryStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress_note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diff_proposal_ids: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub cost_usd: Num,
    pub tokens: Tokens,
    pub duration_ms: Num,
});

record!(BlindKey {
    pub label: String,
    pub provider_id: ProviderId,
});

record!(Fallback {
    pub from: ProviderId,
    pub reason: String,
});

record!(Escalation {
    pub reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<ProviderId>,
});

record!(Synthesis {
    pub provider_id: ProviderId,
    pub model: String,
    pub content: String,
    pub cost_usd: Num,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blind_key: Option<Vec<BlindKey>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback_from: Option<Fallback>,
});

record!(Council {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request: Option<String>,
    #[serde(with = "missing_or_null", skip_serializing_if = "Option::is_none")]
    pub workspace_path: Option<Option<String>>,
    pub entries: Vec<CouncilEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub synthesis: Option<Synthesis>,
});

record!(WarRoom {
    #[serde(with = "missing_or_null", skip_serializing_if = "Option::is_none")]
    pub workspace_path: Option<Option<String>>,
    pub trigger_reason: String,
    pub lead_provider: ProviderId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request: Option<String>,
    pub dead_ends_included: Vec<String>,
    pub entries: Vec<CouncilEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub synthesis: Option<Synthesis>,
});

record!(DiffReview {
    pub reviewer_provider: ProviderId,
    pub reviewer_model: String,
    pub verdict: Verdict,
    pub comments: String,
    pub timestamp: Time,
});

record!(Verification {
    pub status: CheckStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    pub timestamp: Time,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
});

record!(DiffProposal {
    pub id: String,
    pub room_id: String,
    pub file_path: String,
    /// Where the file moves to when the change renames it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_path: Option<String>,
    pub proposed_by: ProviderId,
    pub explanation: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace_root: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_folder: Option<String>,
    /// None when the change creates the file.
    pub original_content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review_note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verification: Option<Verification>,
    /// None when the change deletes the file.
    pub new_content: Option<String>,
    pub unified_diff: String,
    pub status: ProposalStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review: Option<DiffReview>,
    pub created_at: Time,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub applied_at: Option<Time>,
});

record!(MemoryState {
    pub goal: String,
    pub invariants: Vec<String>,
    pub decisions: Vec<String>,
    pub dead_ends: Vec<String>,
    pub files_changed: Vec<String>,
    pub blockers: Vec<String>,
    pub rolling_brief: String,
    pub notes: String,
    pub updated_at: Time,
});

record!(CompactionMarker {
    pub compacted_count: Num,
    pub brief_preview: String,
});

record!(
    /// A message the user sent to an agent while it worked.
    Note {
        pub id: String,
        pub text: String,
        pub at: Time,
    }
);

record!(
    /// Which part of a workstream wrote a message. Agents work on one task, the orchestrator plans them.
    WrittenBy {
        pub by: StreamPart,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub task_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub label: Option<String>,
    }
);

record!(RoomMessage {
    pub id: String,
    pub role: MessageRole,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_id: Option<ProviderId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<ConnectionMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_role: Option<AgentRole>,
    pub content: String,
    pub timestamp: Time,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attached_files: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_set: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub consultations: Option<Vec<ConsultationEvent>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub council: Option<Council>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub war_room: Option<WarRoom>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compaction_marker: Option<CompactionMarker>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diff_proposal_ids: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub steps: Option<Vec<WorkStep>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plans: Option<Vec<AgentPlan>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<Vec<Note>>,
    /// The run used all its steps, so there may be work left.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step_limit: Option<Num>,
    /// It stopped early, at `step_limit`, because the agent kept asking for what it had already read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rereading: Option<bool>,
    /// A workstream's run stopped, at `step_limit`, because no agent finished a turn in that many steps.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub circling: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workstream: Option<WrittenBy>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_fallback: Option<Fallback>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_auto_escalation: Option<Escalation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tokens: Option<Tokens>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<Num>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<Num>,
});

record!(AgentChoice {
    pub provider_id: ProviderId,
    pub model: String,
    pub reasoning_effort: ReasoningEffort,
});

record!(
    /// One piece of evidence for a task, collected by the app and never taken from an agent's words.
    Proof {
        pub kind: ProofKind,
        pub text: String,
        pub at: Time,
        /// The folder of the picture it is about.
        #[serde(skip_serializing_if = "Option::is_none")]
        pub picture: Option<String>,
    }
);

record!(
    /// A command that measures something, such as frames per second.
    Benchmark {
        pub command: String,
        /// The word beside the number in the output, such as "fps". Empty takes the last number.
        pub label: String,
        pub lower_is_better: bool,
        /// How many percent worse still counts as the same.
        pub tolerance: Num,
        /// Measures after every task that changed files. Otherwise only when the orchestrator asks.
        pub every_task: bool,
    }
);

record!(BenchmarkRun {
    pub at: Time,
    pub value: Num,
    /// The task that was measured, or none for a measurement of the project as it was.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    pub regression: bool,
});

record!(DutyOf {
    pub provider_id: ProviderId,
    pub duty: Duty,
});

record!(
    /// The state of the project the check last ran on.
    Checked {
        pub command: String,
        pub commit: String,
        pub passed: bool,
        pub at: Time,
    }
);

record!(
    /// What the app makes sure of while an orchestrator works. Workstreams from before these rules have none.
    StreamRules {
        /// A task is done only with evidence.
        pub evidence: bool,
        /// Another agent than the one that did the work approves every change.
        pub review: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub reviewer: Option<AgentChoice>,
        /// How often a task that was not accepted is tried again by itself.
        pub retries: Num,
        /// Takes back work that breaks the check when the retries are used up.
        pub recover: bool,
        /// Lets any number of tasks in a row only test or measure. Usually something has to be built after two of them.
        #[serde(skip_serializing_if = "Option::is_none")]
        pub only_looking: Option<bool>,
        /// Agents always think as hard as the user chose. Usually more than High is only for hard tasks.
        #[serde(skip_serializing_if = "Option::is_none")]
        pub full_effort: Option<bool>,
        /// Limits for one run. Zero is no limit.
        pub minutes: Num,
        pub spend_usd: Num,
        pub duties: Vec<DutyOf>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub benchmark: Option<Benchmark>,
    }
);

record!(
    /// Commands the user decided about, by how they start.
    CommandRules {
        pub run: Vec<String>,
        pub ask: Vec<String>,
    }
);

record!(TaskGate {
    pub check: GateCheck,
    pub outcome: GateOutcome,
    /// The independent review of the whole task.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review: Option<DiffReview>,
    /// The work was not accepted, although its check passed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub held: Option<bool>,
    pub detail: String,
    pub at: Time,
});

record!(
    /// Work on a task that was not accepted, with whose it was and why.
    Refusal {
        pub agent: ProviderId,
        pub model: String,
        pub why: String,
        pub at: Time,
    }
);

record!(WorkstreamTask {
    pub id: String,
    pub number: Num,
    pub title: String,
    pub details: String,
    pub status: TaskStatus,
    /// The agent working on it, or the last one that did.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<ProviderId>,
    /// What the agent reported, or why the task is blocked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gate: Option<TaskGate>,
    /// The tasks that have to be done first, by their numbers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<Vec<Num>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<TaskMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proof: Option<Vec<Proof>>,
    /// Automatic retries used so far.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tries: Option<Num>,
    /// Every time somebody's work on it was not accepted, also in earlier runs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refused: Option<Vec<Refusal>>,
    /// What it was for. Once it is done, whether it changed the project.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<TaskKind>,
    /// Whether it needs long thinking, as the orchestrator said before it began. That stays until it is done.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hard: Option<bool>,
    /// What it waits for before it starts by itself, in the run that is on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lined_up: Option<String>,
    /// When a run was stopped while an agent worked on the task.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stopped_at: Option<Time>,
    pub cost_usd: Num,
    pub created_at: Time,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<Time>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<Time>,
});

record!(WorkstreamBranch {
    pub mode: BranchMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pushed: Option<bool>,
});

record!(SideMessage {
    pub id: String,
    pub role: MessageRole,
    pub content: String,
    pub timestamp: Time,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub passed: Option<SidePassed>,
});

record!(Workstream {
    pub template: WorkstreamTemplate,
    pub goal: String,
    /// Plans the work, hands out tasks and checks the results.
    pub orchestrator: AgentChoice,
    /// Does the tasks. With several agents, this is the first of them.
    pub agent: AgentChoice,
    /// The agents the orchestrator may give tasks to. Older workstreams have only `agent`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agents: Option<Vec<AgentChoice>>,
    /// How many agents may work at the same time.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parallel: Option<Num>,
    /// The user chose that number. Without this, a 1 is only what every workstream began with, and the orchestrator decides.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fixed: Option<bool>,
    /// Tasks worked in copies of their own in the last run, so what agents made so far is in the project's commits.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub apart: Option<bool>,
    /// A command that must pass in a task's own copy before its work goes in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub check: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<WorkstreamBranch>,
    pub autonomy: Autonomy,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rules: Option<StreamRules>,
    /// This is an ordinary room with its orchestrator switched on. It can be switched off again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub in_room: Option<bool>,
    /// How the agents work on every task. Without it the orchestrator chooses for each one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task_mode: Option<TaskMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub benchmarks: Option<Vec<BenchmarkRun>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checked: Option<Checked>,
    /// When a room was turned into this workstream.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub since: Option<Time>,
    pub tasks: Vec<WorkstreamTask>,
    pub side: Vec<SideMessage>,
});

record!(ImportSource {
    pub source: PlanSource,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    pub message_count: Num,
    pub skipped: Num,
});

record!(ForkSource {
    pub room_id: String,
    pub name: String,
    pub message_id: String,
    pub message_count: Num,
});

record!(Room {
    pub id: String,
    pub name: String,
    pub workspace_path: Option<String>,
    pub read_only_workspace: bool,
    pub mode: CollaborationMode,
    #[serde(default = "unset")]
    pub lead_provider: ProviderId,
    #[serde(default = "unset")]
    pub judge_provider: ProviderId,
    pub messages: Vec<RoomMessage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<Num>,
    pub compacted_before_message_id: Option<String>,
    pub memory: MemoryState,
    pub diff_proposals: Vec<DiffProposal>,
    #[serde(default = "usual_test_command")]
    pub test_command: String,
    /// Agents in this room run commands without asking. Workstreams use their autonomy instead.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_commands: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workstream: Option<Workstream>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command_rules: Option<CommandRules>,
    /// The tasks, evidence and setup of a room whose orchestrator is switched off.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub put_away: Option<Workstream>,
    /// Questions asked beside an ordinary room's chat.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub side: Option<Vec<SideMessage>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub forked_from: Option<ForkSource>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub imported_from: Option<ImportSource>,
    pub created_at: Time,
    pub updated_at: Time,
});

record!(ProviderConfig {
    pub id: ProviderId,
    pub name: String,
    pub enabled: bool,
    pub mode: ConnectionMode,
    pub model: String,
    pub reasoning_effort: ReasoningEffort,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    pub role: AgentRole,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom_prompt: Option<String>,
    pub fallback_priority: Num,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cli_path: Option<String>,
});

record!(ProviderUsage {
    pub input_tokens: Num,
    pub output_tokens: Num,
    pub cost_usd: Num,
    pub requests: Num,
});

record!(CostSummary {
    pub session_budget_usd: Num,
    pub task_budget_usd: Num,
    pub total_cost_usd: Num,
    pub by_provider: BTreeMap<ProviderId, ProviderUsage>,
});

record!(NotificationSettings {
    pub enabled: bool,
    /// Desktop alerts while the window is in the background.
    pub desktop: bool,
    /// A sound with alerts that need you.
    pub sound: bool,
    pub kinds: BTreeMap<NotificationKind, bool>,
});

record!(AppNotification {
    pub id: String,
    pub kind: NotificationKind,
    pub title: String,
    pub body: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub room_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_id: Option<ProviderId>,
    pub created_at: Num,
    pub read: bool,
});

record!(
/// The user's own limit for an agent on a plan.
UsageLimit {
    /// New input and output together. 0 means no limit.
    pub tokens: Num,
    /// The time they are counted over.
    pub hours: Num,
    /// Nothing more is sent to the agent once the limit is reached, until older use is out of the count.
    pub stop: bool,
});

record!(UsageLimits {
    /// The share of a limit at which an alert comes. Not set means 80, and 0 means never.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warn_percent: Option<Num>,
    pub agents: BTreeMap<ProviderId, UsageLimit>,
});

record!(AppSettings {
    pub providers: BTreeMap<ProviderId, ProviderConfig>,
    pub max_handoffs_per_turn: Num,
    pub max_tool_steps: Num,
    pub stuck_failure_threshold: Num,
    pub max_lead_seconds_before_collaborate: Num,
    pub max_lead_steps_before_collaborate: Num,
    pub escalation_strategy: EscalationStrategy,
    pub context_budget_tokens: Num,
    pub auto_compact_context: bool,
    pub auto_review_edits: bool,
    pub auto_apply_edits: bool,
    pub auto_escalate_terminal: bool,
    pub auto_run_test_after_build: bool,
    pub session_budget_usd: Num,
    pub task_budget_usd: Num,
    /// Which set of default limits these settings were saved with.
    pub limits_version: Num,
    pub default_lead: ProviderId,
    pub default_judge: ProviderId,
    pub cli_update_checks: bool,
    pub app_update_checks: bool,
    pub notifications: NotificationSettings,
    /// The editor that opens projects and files, or auto for the first one found.
    pub editor: String,
    /// Closing the window leaves the app running. Not set means yes. The Electron app doesn't know this.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_in_background: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub picker_models: Option<BTreeMap<ProviderId, Vec<String>>>,
    /// The Electron app doesn't know these.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage_limits: Option<UsageLimits>,
});

/// An old room without a lead or judge. The store gives it the one from the settings.
fn unset() -> ProviderId {
    ProviderId::Other(String::new())
}

fn usual_test_command() -> String {
    "npm test".into()
}

impl AppSettings {
    pub fn stays_running(&self) -> bool {
        self.run_in_background != Some(false)
    }

    /// The user's own limit for an agent on a plan.
    pub fn usage_limit(&self, id: &ProviderId) -> Option<&UsageLimit> {
        let on_plan = self.providers.get(id).is_some_and(|p| p.mode == ConnectionMode::Cli);
        self.usage_limits.as_ref()?.agents.get(id).filter(|limit| on_plan && *limit.tokens > 0.0 && *limit.hours > 0.0)
    }

    /// The share of a limit, in percent, at which an alert comes.
    pub fn usage_warning(&self) -> Option<f64> {
        let share = self.usage_limits.as_ref().and_then(|l| l.warn_percent).map_or(80.0, |n| *n);
        (share > 0.0).then_some(share.min(100.0))
    }
}

impl RoomMessage {
    pub fn steps(&self) -> &[WorkStep] {
        self.steps.as_deref().unwrap_or_default()
    }

    pub fn plans(&self) -> &[AgentPlan] {
        self.plans.as_deref().unwrap_or_default()
    }

    /// The answers of a Council or War Room.
    pub fn entries(&self) -> &[CouncilEntry] {
        match (&self.council, &self.war_room) {
            (Some(council), _) => &council.entries,
            (None, Some(war)) => &war.entries,
            _ => &[],
        }
    }

    pub fn is_group(&self) -> bool {
        self.council.is_some() || self.war_room.is_some()
    }
}

impl Room {
    /// Goes on in another project folder. What is known about how agents worked was about the old one.
    pub fn move_to(&mut self, folder: String) {
        if self.workspace_path.as_ref() != Some(&folder) {
            self.workstream.iter_mut().chain(&mut self.put_away).for_each(|stream| stream.apart = None);
        }
        self.workspace_path = Some(folder);
    }

    pub fn tasks(&self) -> &[WorkstreamTask] {
        self.workstream.as_ref().map(|s| s.tasks.as_slice()).unwrap_or_default()
    }

    /// The tasks and their evidence, also while the orchestrator is switched off.
    pub fn board(&self) -> Option<&Workstream> {
        self.workstream.as_ref().or(self.put_away.as_ref())
    }

    /// Nobody has said anything in this room yet, also not beside its chat. A workstream has its goal.
    pub fn nobody_wrote(&self) -> bool {
        let beside = self.workstream.iter().chain(&self.put_away).any(|stream| !stream.side.is_empty()) || self.side.as_ref().is_some_and(|side| !side.is_empty());
        self.messages.is_empty() && !beside && !self.is_workstream()
    }

    /// Whether anything in it is different from what it was. Saving it alone is no change.
    pub fn changed_since(&self, made: &Room) -> bool {
        Room { updated_at: made.updated_at, revision: made.revision, ..self.clone() } != *made
    }

    /// A room of its own kind: always a workstream, never switched off.
    pub fn is_workstream(&self) -> bool {
        self.workstream.as_ref().is_some_and(|s| s.in_room != Some(true))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;
    use serde_json::json;

    fn round_trip(value: Value) {
        let room: Room = parse(&value.to_string()).unwrap();
        assert_eq!(serde_json::to_value(&room).unwrap(), value);
    }

    fn sample() -> Value {
        json!({
            "id": "r", "name": "Room", "workspacePath": null, "readOnlyWorkspace": false, "mode": "lead", "leadProvider": "claude",
            "judgeProvider": "gemini", "messages": [], "revision": 3, "compactedBeforeMessageId": null,
            "memory": { "goal": "", "invariants": [], "decisions": [], "deadEnds": [], "filesChanged": [], "blockers": [],
                "rollingBrief": "", "notes": "", "updatedAt": 1_735_000_000_000_i64 },
            "diffProposals": [], "testCommand": "npm test", "createdAt": 1, "updatedAt": 2
        })
    }

    #[test]
    fn saves_a_room_exactly_as_it_was() {
        let mut room = sample();
        room["messages"] = json!([
            { "id": "a", "role": "user", "content": "Hi", "timestamp": 5, "attachedFiles": ["a.ts"] },
            { "id": "b", "role": "assistant", "providerId": "claude", "model": "opus", "mode": "cli", "agentRole": "builder", "content": "Hello",
              "timestamp": 6, "costUsd": 0.0123, "durationMs": 1500, "tokens": { "input": 10, "output": 2 },
              "council": { "workspacePath": null, "entries": [] }, "workstream": { "by": "agent", "taskId": "t", "label": "TASK-1" } }
        ]);
        room["diffProposals"] = json!([{ "id": "d", "roomId": "r", "filePath": "a", "proposedBy": "gemini", "explanation": "", "originalContent": null,
            "newContent": null, "unifiedDiff": "", "status": "pending", "createdAt": 1 }]);
        round_trip(room);
    }

    #[test]
    fn keeps_what_a_newer_version_saved() {
        let mut room = sample();
        room["mode"] = json!("swarm");
        room["pinned"] = json!({ "at": 1.5, "why": null });
        room["messages"] = json!([{ "id": "a", "role": "assistant", "content": "", "timestamp": 1, "mood": "calm", "steps": [
            { "id": "s", "providerId": "mistral", "kind": "browse", "target": "x", "state": "queued", "startedAt": 1, "tab": 2 }] }]);
        let read: Room = parse(&room.to_string()).unwrap();
        assert_eq!(read.messages[0].steps()[0].kind, WorkKind::Other("browse".into()));
        assert!(!read.mode.known());
        round_trip(room);
    }

    #[test]
    fn opens_a_room_with_missing_fields() {
        let room: Room = parse(r#"{"id":"old","messages":[{"id":"m","role":"user","content":"x"}]}"#).unwrap();
        assert_eq!(room.messages[0].timestamp, Num(0.0));
        assert_eq!(room.workspace_path, None);
    }
}
