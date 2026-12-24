//! Why something in the engine didn't work.

use agent_room_agents::AgentError;
use agent_room_core::rooms::StoreError;
use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// The user stopped it. Nothing more is saved or shown.
    Stopped,
    /// An agent couldn't answer.
    Agent(AgentError),
    /// Something to tell the user or the agent.
    Message(String),
}

pub type Outcome<T> = Result<T, Trouble>;

pub fn fail<T>(text: impl Into<String>) -> Outcome<T> {
    Err(Trouble::Message(text.into()))
}

impl Trouble {
    pub fn stopped(&self) -> bool {
        *self == Trouble::Stopped
    }
}

impl fmt::Display for Trouble {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Trouble::Stopped => f.write_str("Stopped"),
            Trouble::Agent(error) => error.fmt(f),
            Trouble::Message(text) => f.write_str(text),
        }
    }
}

impl std::error::Error for Trouble {}

impl From<AgentError> for Trouble {
    fn from(error: AgentError) -> Self {
        if error.stopped { Trouble::Stopped } else { Trouble::Agent(error) }
    }
}

impl From<StoreError> for Trouble {
    fn from(error: StoreError) -> Self {
        Trouble::Message(error.to_string())
    }
}

impl From<std::io::Error> for Trouble {
    fn from(error: std::io::Error) -> Self {
        Trouble::Message(error.to_string())
    }
}

/// A saved pattern, compiled on first use.
macro_rules! pattern {
    ($name:ident, $text:literal) => {
        static $name: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new($text).expect("valid pattern"));
    };
}
pub(crate) use pattern;
