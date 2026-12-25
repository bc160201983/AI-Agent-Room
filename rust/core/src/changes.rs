//! Proposed file changes. Mirrors `shared/changes.ts`.

use crate::catalog::pattern;
use crate::model::DiffProposal;

/// What the app writes on a change that a Council agent only suggested. Several agents may suggest a change to the same file.
pub const COUNCIL_NOTE: &str = "Council suggestion. Review the comparison before applying.";

/// Why a change can't be used with the folder that is open. The app also checks the real path on disk.
pub fn proposal_folder_issue(folder: Option<&str>, proposal: &DiffProposal) -> Option<String> {
    let Some(root) = proposal.workspace_root.as_deref().filter(|r| !r.is_empty()) else {
        return Some("This older change has no saved folder. Ask for a new proposal.".into());
    };
    let source = proposal.source_folder.as_deref().filter(|s| !s.is_empty()).unwrap_or(root);
    (folder != Some(source) && folder != Some(root)).then(|| format!("Reopen the original folder to use this change. {source}"))
}

/// Where the file is once the change has been applied.
pub fn current_path(proposal: &DiffProposal) -> &str {
    proposal.new_path.as_deref().unwrap_or(&proposal.file_path)
}

/// The files a room has changed, after applying one more change.
pub fn files_after(files: &[String], proposal: &DiffProposal) -> Vec<String> {
    let mut next: Vec<String> = Vec::new();
    let kept = files.iter().filter(|file| proposal.new_path.is_none() || **file != proposal.file_path).map(String::as_str);
    for file in kept.chain([current_path(proposal)]) {
        if !next.iter().any(|known| known == file) {
            next.push(file.to_owned());
        }
    }
    next
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Create,
    Edit,
    Delete,
    Rename,
}

pub fn change_kind(proposal: &DiffProposal) -> ChangeKind {
    if proposal.new_path.as_deref().is_some_and(|p| !p.is_empty()) {
        ChangeKind::Rename
    } else if proposal.new_content.is_none() {
        ChangeKind::Delete
    } else if proposal.original_content.is_none() {
        ChangeKind::Create
    } else {
        ChangeKind::Edit
    }
}

pub fn change_label(proposal: &DiffProposal) -> String {
    match proposal.new_path.as_deref().filter(|p| !p.is_empty()) {
        Some(to) => format!("{} → {to}", proposal.file_path),
        None => proposal.file_path.clone(),
    }
}

/// Lines added and removed, for a short summary beside the file name.
pub fn change_size(proposal: &DiffProposal) -> (usize, usize) {
    let (mut added, mut removed, mut inside) = (0, 0, false);
    for line in proposal.unified_diff.split('\n') {
        if line.starts_with("@@") {
            inside = true;
        } else if inside && line.starts_with('+') {
            added += 1;
        } else if inside && line.starts_with('-') {
            removed += 1;
        }
    }
    (added, removed)
}

/// Leaves out the ruler some patches start with.
pub fn readable_diff(proposal: &DiffProposal) -> String {
    pattern!(RULER, r"^(Index: [^\n]*\n)?\s*=+\r?\n");
    RULER.replace(&proposal.unified_diff, "").into_owned()
}
