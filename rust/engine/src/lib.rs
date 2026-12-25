//! Runs rooms and workstreams: gives work to the agents, keeps their file changes and commands under the user's control,
//! and saves what they did. Mirrors `electron/orchestrator`. Nothing here draws anything.

mod approvals;
pub mod attachments;
mod board;
mod brain;
mod brief;
mod carry;
mod costs;
pub mod editors;
pub mod edits;
mod engine;
mod events;
pub mod files;
pub mod github;
mod guard;
mod history;
mod inspect;
mod lead;
mod links;
mod meter;
mod named;
pub mod notify;
pub mod pcs;
mod phone_new;
mod phone_view;
pub mod phones;
mod reviews;
mod router;
mod run;
mod shell;
mod side;
mod stream;
mod team;
pub mod terminal;
mod tools;
mod trouble;

pub use brain::{Brain, Connected, TellUpdates};
pub use engine::{Engine, Keys, Passed, SendOptions, Timing, command_label};
pub use events::{CommandRequest, Event, Listener, News};
pub use meter::{Meter, UsageAlert, grouped, window_label};
pub use phone_new::New;
pub use router::ordered_team;
pub use run::Waits;
pub use stream::stopped_partway;
pub use trouble::{Outcome, Trouble};
