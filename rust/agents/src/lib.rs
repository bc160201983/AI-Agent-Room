//! Connects a room to its agents: Claude, ChatGPT and Gemini through their command-line programs or their APIs, and
//! Ollama and OpenRouter through theirs. Mirrors `electron/providers`.
//!
//! Every call here blocks until the agent has answered, so run it on its own thread. What the agent does meanwhile
//! arrives through [`Watch`], and [`Cancel`] stops it.

pub mod accounts;
mod api;
mod cancel;
mod carry;
pub mod cli;
pub mod events;
pub mod find;
pub mod gate;
mod http;
mod pictures;
pub mod beside;
pub mod process;
mod registry;
pub mod release;
pub mod serve;
pub mod sessions;
mod stream;
mod types;
pub mod updates;
pub mod web;

pub use cancel::{Cancel, Listening};
pub use carry::{Carry, Conversations, Known, ONCE};
pub use pictures::sees_pictures;
pub use registry::{Agents, CliStatus, TestResult};
pub use types::*;
