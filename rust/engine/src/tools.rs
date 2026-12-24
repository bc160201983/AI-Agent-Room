//! The tools agents may ask the room for. `tools.json` is the same list the current app uses.

use agent_room_agents::{Tool, is_file_tool};
use std::sync::LazyLock;

pub static TOOLS: LazyLock<Vec<Tool>> = LazyLock::new(|| {
    let list = include_str!("tools.json").replace("{shell}", crate::terminal::shell_name());
    serde_json::from_str(&list).expect("a valid list of tools")
});

/// The ones that only read the project.
pub static READING: LazyLock<Vec<Tool>> = LazyLock::new(|| TOOLS.iter().filter(|t| is_file_tool(&t.name)).cloned().collect());

pub fn tool(name: &str) -> Tool {
    TOOLS.iter().find(|t| t.name == name).cloned().expect("a tool from the list")
}
