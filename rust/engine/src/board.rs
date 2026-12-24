//! A room's memory as a file in its project. Mirrors `exportMemoryToWorkspace` in `workspaceService.ts`.

use crate::engine::Engine;
use crate::files::project_path;
use crate::trouble::{Outcome, fail};
use agent_room_core::model::MemoryState;
use std::fs;
use std::path::Path;

const FILE: &str = ".ai-agent-room/TASK_STATE.md";

fn written(memory: &MemoryState) -> String {
    let when = chrono::DateTime::from_timestamp_millis(*memory.updated_at as i64).unwrap_or_default().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let list = |items: &[String], none: &str, mark: &str| if items.is_empty() { format!("- {none}") } else { items.iter().map(|item| format!("- {mark}{item}{mark}")).collect::<Vec<_>>().join("\n") };
    let or = |text: &str, none: &str| if text.is_empty() { none.to_owned() } else { text.to_owned() };
    let parts = [
        ("Goal", or(&memory.goal, "_No goal recorded yet._")),
        ("Pinned Architectural Invariants", list(&memory.invariants, "None", "")),
        ("Decisions", list(&memory.decisions, "None yet", "")),
        ("Dead-Ends Already Tried (Do Not Repeat)", list(&memory.dead_ends, "None", "")),
        ("Files Changed", list(&memory.files_changed, "None yet", "`")),
        ("Known Blockers", list(&memory.blockers, "None", "")),
        ("Rolling Context Brief", or(&memory.rolling_brief, "_Not compacted yet._")),
        ("Notes", or(&memory.notes, "_No notes._")),
    ];
    let parts: String = parts.iter().map(|(title, text)| format!("\n## {title}\n{text}\n")).collect();
    format!("# AI Agent Room — Shared Task State\n\nUpdated: {when}\n{parts}")
}

impl Engine {
    /// Writes the room's memory into its project, and says where.
    pub fn export_memory(&self, room_id: &str) -> Outcome<&'static str> {
        let room = self.room(room_id)?;
        let Some(folder) = &room.workspace_path else { return fail("Select a workspace first.") };
        if room.read_only_workspace {
            return fail("Workspace is locked in Read-Only mode. Cannot write TASK_STATE.md.");
        }
        let path = project_path(folder, FILE)?;
        fs::create_dir_all(path.parent().unwrap_or(Path::new(".")))?;
        fs::write(path, written(&room.memory))?;
        Ok(FILE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_the_memory_like_the_other_version() {
        let memory = MemoryState { goal: "Ship".into(), files_changed: vec!["a.ts".into()], updated_at: 1000.0.into(), ..Default::default() };
        let text = written(&memory);
        assert!(text.starts_with("# AI Agent Room — Shared Task State\n\nUpdated: 1970-01-01T00:00:01.000Z\n\n## Goal\nShip\n\n## Pinned Architectural Invariants\n- None\n\n## Decisions\n- None yet\n"), "{text}");
        assert!(text.contains("## Files Changed\n- `a.ts`\n") && text.ends_with("## Notes\n_No notes._\n"));
    }
}
