//! What goes to an agent and what comes back. Mirrors `electron/providers/types.ts`.

use crate::cancel::Cancel;
use crate::carry::Carry;
use agent_room_core::ledger::PlanWindow;
use agent_room_core::model::*;
use agent_room_core::usage::{Count, Report, Usage};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

pub type Fields = Map<String, Value>;

pub const CUT_OFF_CALL: &str =
    "Not run. The reply reached its output limit before this tool call was complete. Try again with a shorter input, or explain the change in your answer.";
pub const UNREADABLE_CALL: &str = "Not run. The input for this tool call was not valid JSON. Send the call again.";

/// The room's tools that only read the project.
pub fn is_file_tool(name: &str) -> bool {
    matches!(name, "list_files" | "read_file" | "search_in_files" | "read_project")
}

/// A room tool an agent may use.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tool {
    pub name: String,
    pub description: String,
    /// A JSON schema for the input.
    pub parameters: Value,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    #[default]
    User,
    Assistant,
    Tool,
}

/// One message of the conversation an agent gets.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Turn {
    pub role: Role,
    pub content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ToolCall>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replay: Option<Replay>,
    /// The picture a tool result shows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<Image>,
    /// A message the user sent while the agent worked. Attached images stay on the request itself.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub note: bool,
}

impl Turn {
    pub fn user(content: impl Into<String>) -> Self {
        Turn { content: content.into(), ..Default::default() }
    }

    /// The agent's reply, as it goes back to it with the results of its tool calls.
    pub fn reply(reply: &Reply) -> Self {
        Turn { role: Role::Assistant, content: reply.text.clone(), tool_calls: reply.tool_calls.clone(), replay: reply.replay.clone(), ..Default::default() }
    }

    pub fn result(call: &ToolCall, content: impl Into<String>) -> Self {
        Turn { role: Role::Tool, content: content.into(), tool_call_id: Some(call.id.clone()), tool_name: Some(call.name.clone()), ..Default::default() }
    }
}

/// The provider's own content for an assistant turn, sent back unchanged so it keeps its reasoning.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Replay {
    /// Identifies the instructions, tools and messages that came before this turn.
    pub prefix: String,
    pub content: Vec<Value>,
}

/// A tool an agent wants to use.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: Fields,
    /// What Gemini needs back with its own calls.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gemini: Option<GeminiCall>,
    /// Set when the input arrived incomplete or unreadable. Return this to the agent instead of running the tool.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// The ID Gemini gave a call, and the signature that carries its reasoning.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GeminiCall {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Image {
    pub path: PathBuf,
    pub mime: String,
}

#[derive(Clone, Default)]
pub struct Request {
    pub provider: ProviderId,
    pub mode: ConnectionMode,
    pub model: String,
    pub effort: ReasoningEffort,
    pub api_key: Option<String>,
    pub base_url: Option<String>,
    pub cli_path: Option<String>,
    /// The project folder.
    pub cwd: Option<String>,
    pub read_only: bool,
    /// The agent gets no tools at all, not even its own for reading. For text that strangers wrote.
    pub sealed: bool,
    pub max_output_tokens: Option<u32>,
    pub system_prompt: String,
    pub messages: Vec<Turn>,
    pub images: Vec<Image>,
    pub tools: Vec<Tool>,
    /// Tools used earlier in this exchange that can no longer be called.
    pub closed_tools: Vec<Tool>,
    pub watch: Watch,
    pub cancel: Cancel,
    /// The longest this request may take, when that is shorter than usual.
    pub time_limit: Option<Duration>,
    /// The next step usually follows within a few minutes, so its provider doesn't have to remember this for longer.
    pub quick: bool,
    /// Lets a command-line agent carry on in its own conversation. The request still has all of it, for a new one.
    pub carry: Option<Carry>,
}

impl Request {
    /// A request to an agent as it is set up in Settings.
    pub fn to(config: &ProviderConfig, api_key: Option<String>) -> Self {
        Request {
            provider: config.id.clone(),
            mode: config.mode.clone(),
            model: config.model.clone(),
            effort: config.reasoning_effort.clone(),
            api_key,
            base_url: config.base_url.clone(),
            cli_path: config.cli_path.clone(),
            ..Default::default()
        }
    }

    /// The tools to describe, and whether they can still be called. Tools that were used stay in place when they close:
    /// without them the whole conversation would start differently, and nothing of it would come from a cache.
    pub fn offered(&self) -> (&[Tool], bool) {
        let closed = self.tools.is_empty() && self.messages.iter().any(|m| !m.tool_calls.is_empty());
        if closed { (&self.closed_tools, false) } else { (&self.tools, true) }
    }

    pub(crate) fn effort(&self) -> Option<&str> {
        Some(self.effort.as_str()).filter(|e| !matches!(*e, "" | "default"))
    }

    /// The chosen model, or None when the agent should pick.
    pub(crate) fn model(&self) -> Option<&str> {
        Some(self.model.as_str()).filter(|m| !matches!(*m, "" | "default"))
    }
}

// Written by hand so that a key or a conversation never ends up in a log.
impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Request")
            .field("provider", &self.provider)
            .field("mode", &self.mode)
            .field("model", &self.model)
            .field("has_key", &self.api_key.is_some())
            .field("messages", &self.messages.len())
            .finish_non_exhaustive()
    }
}

/// A time the agent's own program made its conversation shorter during a request.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shortened {
    pub automatic: bool,
    pub before: Count,
    pub after: Count,
}

/// What a request used, as far as that is known.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Spent {
    pub usage: Usage,
    pub report: Option<Report>,
    pub shortened: Vec<Shortened>,
    /// How full the limits of the agent's plan are, when its program says so.
    pub plan: Vec<PlanWindow>,
    /// The program is signed in with an API key, or goes on past the limits of its plan, so its work is charged.
    pub charged: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reply {
    pub text: String,
    pub tool_calls: Vec<ToolCall>,
    /// Everything the agent read, also from a cache, and everything it wrote. Estimated when `spent` doesn't say.
    pub input_tokens: u64,
    pub output_tokens: u64,
    #[serde(skip)]
    pub spent: Spent,
    /// The model that answered.
    pub raw_model: String,
    /// What the provider says it charged, in USD. Only OpenRouter reports this.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
    /// The reply stopped at an output limit, so it is incomplete.
    pub truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replay: Option<Replay>,
}

/// Why an agent could not answer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentError {
    pub message: String,
    pub retryable: bool,
    pub status: Option<u16>,
    /// A plan or rate limit, which resets on its own.
    pub rate_limit: bool,
    /// The service or the connection is down for now.
    pub outage: bool,
    /// The user stopped it.
    pub stopped: bool,
    /// What the request had used by then. None when the provider never took it on.
    pub spent: Option<Box<Spent>>,
}

impl AgentError {
    pub fn new(message: impl Into<String>) -> Self {
        AgentError { message: message.into(), ..Default::default() }
    }

    pub fn retryable(message: impl Into<String>) -> Self {
        AgentError { retryable: true, ..Self::new(message) }
    }

    pub(crate) fn after(self, spent: Spent) -> Self {
        AgentError { spent: Some(Box::new(spent)), ..self }
    }

    pub fn stopped() -> Self {
        AgentError { stopped: true, ..Self::new("Run aborted.") }
    }
}

impl std::fmt::Display for AgentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for AgentError {}

/// What an agent does while it answers.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The reply so far, or its end when it is long. Tool calls are left out.
    Progress(String),
    /// A piece of the reply arrived, including tool input that `Progress` doesn't show.
    Writing,
    /// The agent used one of its own tools.
    Step { id: u32, kind: WorkKind, target: String },
    StepDone { id: u32, detail: String, state: StepState },
    /// The agent's own plan or to-do list changed. Only command-line agents with a plan tool report this.
    Plan(PlanUpdate),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlanUpdate {
    pub source: PlanSource,
    pub steps: Vec<PlanStep>,
    /// The agent only says whether a step is done.
    pub done_only: bool,
}

/// Receives an agent's events, on the thread that runs it. The switches also decide what is asked of the agent.
#[derive(Clone, Default)]
pub struct Watch {
    /// Show the reply while it is written.
    pub progress: bool,
    /// Show the files the agent reads and the commands it runs.
    pub work: bool,
    pub plan: bool,
    send: Option<Arc<dyn Fn(Event) + Send + Sync>>,
}

impl Watch {
    pub fn all(send: impl Fn(Event) + Send + Sync + 'static) -> Self {
        Watch { progress: true, work: true, plan: true, send: Some(Arc::new(send)) }
    }

    /// Passes an event on, when it is wanted. Tests that play an agent use this too.
    pub fn tell(&self, event: Event) {
        let wanted = match event {
            Event::Progress(_) => self.progress,
            Event::Writing => true,
            Event::Step { .. } | Event::StepDone { .. } => self.work,
            Event::Plan(_) => self.plan,
        };
        if let Some(send) = self.send.as_ref().filter(|_| wanted) {
            send(event);
        }
    }
}

/// The end of a long text.
pub(crate) fn tail(text: &str, count: usize) -> &str {
    text.char_indices().rev().take(count).last().map_or("", |(at, _)| &text[at..])
}

/// Roughly how many tokens a text is, for providers that don't report it.
pub(crate) fn estimate_tokens(text: &str) -> u64 {
    (agent_room_core::context::js_len(text) as u64).div_ceil(4)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_never_shows_in_a_log() {
        let request = Request { api_key: Some("sk-secret".into()), messages: vec![Turn::user("private")], ..Default::default() };
        let shown = format!("{request:?}");
        assert!(shown.contains("has_key: true") && !shown.contains("secret") && !shown.contains("private"), "{shown}");
    }

    #[test]
    fn keeps_the_end_of_a_long_text() {
        assert_eq!((tail("abc", 2), tail("aé😀", 2), tail("a", 5), tail("", 3), tail("abc", 0)), ("bc", "é😀", "a", "", ""));
    }
}
