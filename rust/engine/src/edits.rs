//! File changes: prepared from an agent's request, shown as a diff, and written or taken back when that is allowed.
//! Mirrors `electron/orchestrator/fileChanges.ts` and the writing half of `workspaceService.ts`.

use crate::files::{absolute, exists, project_path, read_text, relative_path, safe_path};
use crate::trouble::{Outcome, fail};
use agent_room_agents::ToolCall;
use agent_room_core::changes::current_path;
use agent_room_core::model::*;
use agent_room_core::rooms::now_ms;
use similar::{ChangeTag, TextDiff};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;
use uuid::Uuid;

pub fn is_change_tool(name: &str) -> bool {
    matches!(name, "edit_file" | "propose_file_edit" | "delete_file" | "rename_file")
}

/// Lines around each change in a diff.
const CONTEXT: usize = 4;

fn diff<'a>(from: &'a str, to: &'a str) -> TextDiff<'a, 'a, 'a, str> {
    // Two large files that share little would take minutes to compare exactly.
    TextDiff::configure().timeout(Duration::from_secs(2)).diff_lines(from, to)
}

/// Who makes a change, and why.
#[derive(Clone, Copy)]
pub struct About<'a> {
    pub by: &'a ProviderId,
    pub room: &'a str,
    pub explanation: &'a str,
}

/// The two versions of a change. A missing one means that the file is created or deleted.
#[derive(Clone, Debug, Default)]
pub struct Versions {
    pub file: String,
    pub new_path: Option<String>,
    pub original: Option<String>,
    pub new: Option<String>,
}

pub fn real_folder(root: &str) -> Outcome<String> {
    let path = fs::canonicalize(root)?.display().to_string();
    // The current app saves paths without Windows' long form.
    Ok(match path.strip_prefix(r"\\?\UNC\") {
        Some(rest) => format!(r"\\{rest}"),
        None => path.strip_prefix(r"\\?\").unwrap_or(&path).to_owned(),
    })
}

pub fn create_change(root: &str, versions: Versions, about: About) -> Outcome<DiffProposal> {
    let file_path = relative_path(root, &versions.file)?;
    let new_path = versions.new_path.as_deref().filter(|p| !p.is_empty()).map(|p| relative_path(root, p)).transpose()?;
    let from = if versions.original.is_none() { "new file" } else { "original" };
    let to = if versions.new.is_none() { "deleted" } else { "proposed" };
    let (old, new) = (versions.original.as_deref().unwrap_or(""), versions.new.as_deref().unwrap_or(""));
    let compared = diff(old, new);
    let hunks = compared.unified_diff().context_radius(CONTEXT).to_string();
    // The names are there also when nothing but the name changes.
    let patch = format!("--- a/{file_path}\t{from}\n+++ b/{}\t{to}\n{hunks}", new_path.as_ref().unwrap_or(&file_path));
    let unified_diff = match &new_path {
        Some(to) => format!("rename from {file_path}\nrename to {to}\n{patch}"),
        None => patch,
    };
    Ok(DiffProposal {
        id: Uuid::new_v4().to_string(),
        room_id: about.room.into(),
        file_path,
        new_path,
        proposed_by: about.by.clone(),
        explanation: about.explanation.into(),
        original_content: versions.original,
        new_content: versions.new,
        workspace_root: Some(real_folder(root)?),
        source_folder: Some(root.into()),
        unified_diff,
        status: ProposalStatus::Pending,
        created_at: now_ms().into(),
        ..Default::default()
    })
}

fn has_content(file: &Path, content: Option<&str>) -> bool {
    match (fs::read(file), content) {
        (Ok(bytes), Some(content)) => bytes == content.as_bytes(),
        (Ok(_), None) | (Err(_), Some(_)) => false,
        (Err(_), None) => !file.exists(),
    }
}

/// Windows and macOS find one file under names that differ only in upper and lower case.
fn same_file(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase() && matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

fn proposal_path(root: &str, proposal: &DiffProposal, file: &str) -> Outcome<PathBuf> {
    let here = real_folder(root)?;
    if !proposal.workspace_root.as_deref().is_some_and(|there| same_name(there, &here)) {
        return fail("This proposal belongs to another workspace. Reopen the original folder or request a new diff.");
    }
    let path = safe_path(root, file)?;
    // A link anywhere on the way could lead somewhere else.
    let mut parent = path.as_path();
    while !parent.exists() {
        parent = parent.parent().unwrap_or(Path::new("/"));
    }
    if !fs::canonicalize(parent)?.starts_with(fs::canonicalize(absolute(root))?) {
        return fail(format!("Path \"{file}\" escapes workspace root."));
    }
    Ok(path)
}

struct Version<'a> {
    path: &'a str,
    content: Option<&'a str>,
}

/// Puts one version of a file in place of another, only when the file is still exactly what was expected.
fn replace_version(root: &str, proposal: &DiffProposal, from: Version, to: Version) -> Outcome<()> {
    let file = proposal_path(root, proposal, from.path)?;
    let target = proposal_path(root, proposal, to.path)?;
    write_version(&file, &target, from, to)
}

fn write_version(file: &Path, target: &Path, from: Version, to: Version) -> Outcome<()> {
    let check = || {
        if has_content(file, from.content) { Ok(()) } else { fail("File changed since the diff was prepared. Your file was kept. Refresh the diff or request a new edit.") }
    };
    check()?;
    let Some(content) = to.content else { return Ok(fs::remove_file(file)?) };
    let moving = file != target;
    let recase = moving && same_file(file, target);
    if moving && !recase && target.exists() {
        return fail(format!("There is already a file at {}. Both files were kept.", to.path));
    }
    let folder = target.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(folder)?;
    let tmp = folder.join(format!(".agent-{}.tmp", Uuid::new_v4()));
    let write = || -> Outcome<()> {
        let mut out = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        out.write_all(content.as_bytes())?;
        out.sync_all()?;
        drop(out);
        if from.content.is_some() {
            fs::set_permissions(&tmp, fs::metadata(file)?.permissions())?;
        }
        check()?;
        if recase {
            fs::rename(&tmp, file)?;
            fs::rename(file, target)?;
        } else if moving || from.content.is_none() {
            // Never over a file that appeared meanwhile.
            place_new(&tmp, target)?;
            if moving && let Err(error) = check().and_then(|()| Ok(fs::remove_file(file)?)) {
                let _ = fs::remove_file(target);
                return Err(error);
            }
        } else {
            fs::rename(&tmp, file)?;
        }
        Ok(())
    };
    let written = write();
    let _ = fs::remove_file(&tmp);
    written
}

/// Saves a file the user changed themselves, only when it is still what they opened.
pub fn save_file(root: &str, file: &str, before: &str, after: &str) -> Outcome<()> {
    let path = project_path(root, file)?;
    if !has_content(&path, Some(before)) {
        return fail(format!("{file} changed on disk since you opened it, so nothing was saved. Copy your text, then open the file again."));
    }
    write_version(&path, &path, Version { path: file, content: Some(before) }, Version { path: file, content: Some(after) })
}

fn place_new(tmp: &Path, target: &Path) -> std::io::Result<()> {
    // A second name for the same file can't replace one that exists. Some disks have no second names, so copy there.
    if fs::hard_link(tmp, target).is_ok() {
        return Ok(());
    }
    let mut out = OpenOptions::new().write(true).create_new(true).open(target)?;
    out.write_all(&fs::read(tmp)?)?;
    fs::set_permissions(target, fs::metadata(tmp)?.permissions())
}

pub fn apply(root: &str, proposal: &DiffProposal, read_only: bool) -> Outcome<DiffProposal> {
    if read_only {
        return fail("Workspace is locked in Read-Only mode. Unlock it to write files.");
    }
    if proposal.status != ProposalStatus::Pending {
        return fail("Only pending edits can be applied.");
    }
    replace_version(root, proposal, Version { path: &proposal.file_path, content: proposal.original_content.as_deref() },
        Version { path: current_path(proposal), content: proposal.new_content.as_deref() })?;
    let now = now_ms().into();
    Ok(DiffProposal { status: ProposalStatus::Applied, applied_at: Some(now), verification: Some(Verification { timestamp: now, ..Default::default() }), ..proposal.clone() })
}

pub fn revert(root: &str, proposal: &DiffProposal, read_only: bool) -> Outcome<DiffProposal> {
    if read_only {
        return fail("Workspace is locked in Read-Only mode.");
    }
    if proposal.status != ProposalStatus::Applied {
        return fail("Only applied edits can be reverted.");
    }
    replace_version(root, proposal, Version { path: current_path(proposal), content: proposal.new_content.as_deref() },
        Version { path: &proposal.file_path, content: proposal.original_content.as_deref() })?;
    Ok(DiffProposal { status: ProposalStatus::Reverted, verification: None, ..proposal.clone() })
}

/// Whether the project still holds exactly what an applied change wrote.
pub fn matches_applied(root: &str, proposal: &DiffProposal) -> bool {
    let check = || -> Outcome<bool> {
        let file = proposal_path(root, proposal, current_path(proposal))?;
        if proposal.new_path.is_some() {
            let old = proposal_path(root, proposal, &proposal.file_path)?;
            if old.exists() && !same_file(&old, &file) {
                return Ok(false);
            }
        }
        Ok(has_content(&file, proposal.new_content.as_deref()))
    };
    proposal.status == ProposalStatus::Applied && check().unwrap_or(false)
}

/// Makes a waiting change fit the file as it is now, keeping what the file gained since then.
pub fn refresh(root: &str, proposal: &DiffProposal) -> Outcome<DiffProposal> {
    proposal_path(root, proposal, &proposal.file_path)?;
    if proposal.status != ProposalStatus::Pending {
        return fail("Only pending proposals can be refreshed.");
    }
    let current = read_text(root, &proposal.file_path)?;
    if current.is_none() && (proposal.new_content.is_none() || proposal.new_path.is_some()) {
        return fail("This file no longer exists. Reject the change or ask for a new one.");
    }
    let combined = match (&current, &proposal.original_content, &proposal.new_content) {
        (Some(current), Some(original), Some(new)) if current != original => {
            if new == original { Some(current.clone()) } else { carry_over(original, new, current) }
        }
        _ => None,
    };
    let merged = combined.is_some() && combined != proposal.new_content;
    let versions = Versions { file: proposal.file_path.clone(), new_path: proposal.new_path.clone(), original: current, new: combined.or_else(|| proposal.new_content.clone()) };
    let fresh = create_change(root, versions, About { by: &proposal.proposed_by, room: &proposal.room_id, explanation: &proposal.explanation })?;
    let note = if merged { "The file changed, so this was combined with the newer version. Check the diff before applying." } else { "Base changed. Inspect the refreshed diff before applying." };
    Ok(DiffProposal { id: proposal.id.clone(), review_note: Some(note.into()), ..fresh })
}

/// Makes the change from `original` to `new` in another version of the text. None when its surroundings are different there.
fn carry_over(original: &str, new: &str, current: &str) -> Option<String> {
    let compared = diff(original, new);
    let mut lines: Vec<&str> = current.split_inclusive('\n').collect();
    let mut shift = 0_isize;
    for group in compared.grouped_ops(CONTEXT) {
        let (mut before, mut after) = (vec![], vec![]);
        for change in group.iter().flat_map(|op| compared.iter_changes(op)) {
            if change.tag() != ChangeTag::Insert {
                before.push(change.value());
            }
            if change.tag() != ChangeTag::Delete {
                after.push(change.value());
            }
        }
        let expected = (group[0].old_range().start as isize + shift).clamp(0, lines.len() as isize) as usize;
        let most = lines.len().checked_sub(before.len())?;
        let fits = |at: usize| lines[at..at + before.len()] == before[..];
        // The nearest place first.
        let at = (0..=lines.len()).flat_map(|d| [expected.checked_sub(d), expected.checked_add(d)]).flatten().find(|at| *at <= most && fits(*at))?;
        shift = at as isize - group[0].old_range().start as isize + after.len() as isize - before.len() as isize;
        lines.splice(at..at + before.len(), after);
    }
    Some(lines.concat())
}

fn same_name(a: &str, b: &str) -> bool {
    if cfg!(any(windows, target_os = "macos")) { a.to_lowercase() == b.to_lowercase() } else { a == b }
}

fn missing(file: &str, text: &str, wanted: &str) -> String {
    let first = wanted.lines().map(str::trim).find(|line| !line.is_empty());
    let near = first.and_then(|first| text.lines().position(|line| line.contains(first)));
    let advice = match near {
        Some(at) => format!("Line {} looks similar. Read that part again and copy it exactly, including the spaces, without line numbers.", at + 1),
        None => "Read the file again and copy the text exactly, without line numbers.".into(),
    };
    format!("old_text was not found in {file}, so nothing changed. {advice}")
}

/// Replaces a passage that must be found exactly. Line endings may differ, and the file keeps its own.
pub fn replace_text(file: &str, content: &str, old: &str, new: &str, everywhere: bool) -> Outcome<String> {
    let (flat, wanted, wanted_new) = (content.replace("\r\n", "\n"), old.replace("\r\n", "\n"), new.replace("\r\n", "\n"));
    if wanted.is_empty() {
        return fail("old_text is empty. Give the exact text to replace, or use propose_file_edit to write the whole file.");
    }
    if wanted == wanted_new {
        return fail("old_text and new_text are the same, so there is nothing to change.");
    }
    // Also counts places that overlap, because then it isn't clear which one is meant.
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = flat[from..].find(&wanted) {
        found.push(from + at);
        from += at + flat[from + at..].chars().next().map_or(1, char::len_utf8);
    }
    if found.is_empty() {
        return fail(missing(file, &flat, &wanted));
    }
    if found.len() > 1 && !everywhere {
        let lines: Vec<String> = found.iter().take(6).map(|at| (flat[..*at].matches('\n').count() + 1).to_string()).collect();
        let more = if found.len() > 6 { ", …" } else { "" };
        return fail(format!("old_text appears {} times in {file} (lines {}{more}), so nothing changed. Include more of the text around the one you mean, or set replace_all to true.", found.len(), lines.join(", ")));
    }
    // Where each flattened line break was two characters, later places sit one further along in the file.
    let wide: Vec<usize> = content.match_indices("\r\n").enumerate().map(|(n, (at, _))| at - n).collect();
    let replacement = if wide.len() * 2 > flat.matches('\n').count() { wanted_new.replace('\n', "\r\n") } else { wanted_new };
    let original = |at: usize| at + wide.partition_point(|w| *w < at);
    let (mut result, mut copied, mut end) = (String::new(), 0, 0);
    for at in found {
        if at < end {
            continue;
        }
        result.push_str(&content[copied..original(at)]);
        result.push_str(&replacement);
        end = at + wanted.len();
        copied = original(end);
    }
    Ok(result + &content[copied..])
}

/// A whole new text for a file that has one keeps its line endings and the mark some programs need at its start. Agents
/// write neither, and every line would count as changed.
fn like(before: &str, new: &str) -> String {
    const MARK: char = '\u{feff}';
    // Only the line endings differ, so changing them is the point.
    if before.trim_start_matches(MARK).replace("\r\n", "\n") == new {
        return new.to_owned();
    }
    let wide = before.matches("\r\n").count() * 2 > before.matches('\n').count();
    let text = if wide && !new.contains("\r\n") { new.replace('\n', "\r\n") } else { new.to_owned() };
    if before.starts_with(MARK) && !text.starts_with(MARK) { format!("{MARK}{text}") } else { text }
}

/// Turns a tool call into a change to review. Changes this answer already has waiting are the starting point, because
/// the file on disk doesn't include them yet. The second part says that it continues one of those.
pub fn prepare(root: &str, call: &ToolCall, by: &ProviderId, room: &str, fallback: &str, waiting: &[DiffProposal]) -> Outcome<(DiffProposal, bool)> {
    let given = |name: &str| call.arguments.get(name).and_then(|v| v.as_str());
    let Some(path) = given("path").filter(|p| !p.trim().is_empty()) else { return fail("Missing path.") };
    let file = relative_path(root, path)?;
    let draft = waiting.iter().find(|p| same_name(current_path(p), &file));
    if let Some(moved) = waiting.iter().find(|p| draft.is_none() && p.new_path.is_some() && same_name(&p.file_path, &file)) {
        return fail(format!("{file} is already being renamed to {} in this answer. Use the new path.", current_path(moved)));
    }
    let base = match draft {
        Some(draft) => draft.new_content.clone(),
        None => read_text(root, &file)?,
    };
    let explanation = given("explanation").filter(|e| !e.is_empty()).unwrap_or(fallback);
    let explanation = match draft {
        Some(draft) if draft.explanation != explanation => format!("{}\n{explanation}", draft.explanation),
        _ => explanation.to_owned(),
    };
    let start = draft.map_or(&file, |d| &d.file_path).clone();
    let save = |new: Option<String>, new_path: Option<String>, start: String| -> Outcome<(DiffProposal, bool)> {
        let original = if let Some(draft) = draft { draft.original_content.clone() } else { base.clone() };
        // An answer can undo its own earlier change. Nothing is left to apply then.
        let undone = new == original && new_path.is_none();
        if undone && draft.is_none() {
            return fail(if new.is_none() { format!("{file} does not exist.") } else { format!("{file} already has this content.") });
        }
        let mut proposal = create_change(root, Versions { file: start, new_path, original, new }, About { by, room, explanation: &explanation })?;
        if let Some(draft) = draft {
            proposal.id.clone_from(&draft.id);
            proposal.created_at = draft.created_at;
        }
        if undone {
            proposal.status = ProposalStatus::Withdrawn;
        }
        Ok((proposal, draft.is_some()))
    };
    let moved_to = draft.and_then(|d| d.new_path.clone());
    if call.name == "propose_file_edit" {
        let Some(content) = given("new_content") else { return fail("Missing the complete file content.") };
        return save(Some(base.as_deref().map_or_else(|| content.to_owned(), |before| like(before, content))), moved_to, start);
    }
    let Some(text) = &base else {
        return fail(if draft.is_some() {
            format!("{file} is deleted in this answer. Use propose_file_edit to create it again.")
        } else {
            format!("{file} does not exist. Check the path, or use propose_file_edit to create it.")
        });
    };
    match call.name.as_str() {
        "edit_file" => {
            let (Some(old), Some(new)) = (given("old_text"), given("new_text")) else { return fail("Missing old_text or new_text.") };
            let everywhere = call.arguments.get("replace_all").is_some_and(|v| v.as_bool() == Some(true) || v.as_str() == Some("true"));
            save(Some(replace_text(&file, text, old, new, everywhere)?), moved_to, start)
        }
        "delete_file" => save(None, None, start),
        _ => {
            let Some(target) = given("new_path").filter(|p| !p.trim().is_empty()) else { return fail("Missing new_path.") };
            let target = relative_path(root, target)?;
            if target == file {
                return fail("The new path is the same as the current one.");
            }
            let other = |p: &&DiffProposal| draft.is_none_or(|d| d.id != p.id) && same_name(current_path(p), &target);
            let on_disk = !same_name(&target, &file) && !draft.is_some_and(|d| same_name(&target, &d.file_path)) && exists(root, &target)?;
            if waiting.iter().find(other).is_some() || on_disk {
                return fail(format!("There is already a file at {target}. Choose another name."));
            }
            // A file that only exists in this answer has nothing to move yet.
            if draft.is_some_and(|d| d.original_content.is_none()) {
                return save(base.clone(), None, target);
            }
            let new_path = (target != start).then_some(target);
            save(base.clone(), new_path, start)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn project(files: &[(&str, &str)]) -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        for (name, text) in files {
            fs::write(dir.path().join(name), text).unwrap();
        }
        let root = dir.path().display().to_string();
        (dir, root)
    }

    #[test]
    fn a_new_text_keeps_the_line_endings_of_its_file() {
        let (_dir, root) = project(&[("a.ps1", "\u{feff}one\r\ntwo\r\n"), ("b.txt", "one\ntwo\n")]);
        let written = |path: &str, text: &str| prepare(&root, &call("propose_file_edit", json!({ "path": path, "new_content": text })), &ProviderId::Claude, "r", "x", &[]);
        assert_eq!(written("a.ps1", "one\n2\n").unwrap().0.new_content.unwrap(), "\u{feff}one\r\n2\r\n");
        // An agent can still change the endings themselves.
        assert_eq!(written("a.ps1", "one\ntwo\n").unwrap().0.new_content.unwrap(), "one\ntwo\n");
        assert_eq!(written("b.txt", "one\n2\n").unwrap().0.new_content.unwrap(), "one\n2\n");
        assert_eq!(written("new.txt", "one\n").unwrap().0.new_content.unwrap(), "one\n");
    }

    fn call(name: &str, args: serde_json::Value) -> ToolCall {
        ToolCall { id: "1".into(), name: name.into(), arguments: args.as_object().unwrap().clone(), ..Default::default() }
    }

    fn ask(root: &str, name: &str, args: serde_json::Value, waiting: &[DiffProposal]) -> Outcome<DiffProposal> {
        prepare(root, &call(name, args), &ProviderId::Claude, "r", "Proposed edit", waiting).map(|(p, _)| p)
    }

    fn read(dir: &tempfile::TempDir, name: &str) -> Option<String> {
        fs::read_to_string(dir.path().join(name)).ok()
    }

    #[test]
    fn saves_what_the_user_wrote_and_nothing_else() {
        let (dir, root) = project(&[("a.ts", "one\r\n"), (".env", "KEY=1")]);
        save_file(&root, "a.ts", "one\r\n", "two\r\n").unwrap();
        assert_eq!(read(&dir, "a.ts").as_deref(), Some("two\r\n"));
        assert!(save_file(&root, "a.ts", "one\r\n", "three").unwrap_err().to_string().contains("changed on disk"));
        assert!(save_file(&root, ".env", "KEY=1", "").is_err() && save_file(&root, "../a.ts", "", "x").is_err() && save_file(&root, "new.ts", "", "x").is_err());
        assert_eq!((read(&dir, "a.ts").as_deref(), read(&dir, ".env").as_deref()), (Some("two\r\n"), Some("KEY=1")));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2, "no temporary files are left");
    }

    #[test]
    fn edits_apply_and_revert_exactly() {
        let (dir, root) = project(&[("a.ts", "one\r\ntwo\r\nthree\r\n")]);
        let change = ask(&root, "edit_file", json!({ "path": "a.ts", "old_text": "two\nthree", "new_text": "2\n3", "explanation": "Why" }), &[]).unwrap();
        assert_eq!((change.new_content.as_deref(), change.explanation.as_str()), (Some("one\r\n2\r\n3\r\n"), "Why"));
        assert!(change.unified_diff.starts_with("--- a/a.ts\toriginal\n+++ b/a.ts\tproposed\n@@ -1,3 +1,3 @@\n one\r\n-two"), "{:?}", change.unified_diff);
        let applied = apply(&root, &change, false).unwrap();
        assert_eq!(read(&dir, "a.ts").as_deref(), Some("one\r\n2\r\n3\r\n"));
        assert!(matches_applied(&root, &applied) && apply(&root, &applied, false).is_err());
        assert_eq!(revert(&root, &applied, false).unwrap().status, ProposalStatus::Reverted);
        assert_eq!(read(&dir, "a.ts").as_deref(), Some("one\r\ntwo\r\nthree\r\n"));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1, "no temporary files are left");
        assert!(apply(&root, &change, true).is_err());
    }

    #[test]
    fn never_overwrites_what_changed_meanwhile() {
        let (dir, root) = project(&[("a.ts", "one"), ("b.ts", "mine")]);
        let edit = ask(&root, "propose_file_edit", json!({ "path": "a.ts", "new_content": "two" }), &[]).unwrap();
        let create = ask(&root, "propose_file_edit", json!({ "path": "new.ts", "new_content": "new" }), &[]).unwrap();
        let rename = ask(&root, "rename_file", json!({ "path": "b.ts", "new_path": "c.ts" }), &[]).unwrap();
        for (name, text) in [("a.ts", "the user's"), ("new.ts", "the user's too"), ("c.ts", "and this")] {
            fs::write(dir.path().join(name), text).unwrap();
        }
        for change in [edit, create, rename] {
            assert!(apply(&root, &change, false).is_err());
        }
        assert_eq!([read(&dir, "a.ts"), read(&dir, "new.ts"), read(&dir, "b.ts"), read(&dir, "c.ts")].map(Option::unwrap), ["the user's", "the user's too", "mine", "and this"]);
        let (_other, elsewhere) = project(&[("a.ts", "the user's")]);
        let change = ask(&root, "propose_file_edit", json!({ "path": "a.ts", "new_content": "x" }), &[]).unwrap();
        assert!(apply(&elsewhere, &change, false).unwrap_err().to_string().contains("another workspace"));
    }

    #[test]
    fn creates_deletes_and_renames() {
        let (dir, root) = project(&[("a.ts", "text"), ("Old.ts", "old")]);
        let steps = [
            ask(&root, "propose_file_edit", json!({ "path": "deep/new.ts", "new_content": "new" }), &[]).unwrap(),
            ask(&root, "delete_file", json!({ "path": "a.ts" }), &[]).unwrap(),
            ask(&root, "rename_file", json!({ "path": "Old.ts", "new_path": "old.ts" }), &[]).unwrap(),
        ];
        assert!(steps[2].unified_diff.starts_with("rename from Old.ts\nrename to old.ts\n"));
        let applied = steps.map(|change| apply(&root, &change, false).unwrap());
        assert_eq!((read(&dir, "deep/new.ts").as_deref(), read(&dir, "a.ts")), (Some("new"), None));
        assert!(fs::read_dir(dir.path()).unwrap().any(|e| e.unwrap().file_name() == "old.ts"));
        assert!(applied.iter().all(|p| matches_applied(&root, p)));
        for change in applied {
            revert(&root, &change, false).unwrap();
        }
        assert_eq!((read(&dir, "deep/new.ts"), read(&dir, "a.ts").as_deref()), (None, Some("text")));
        assert!(fs::read_dir(dir.path()).unwrap().any(|e| e.unwrap().file_name() == "Old.ts"));
        assert!(ask(&root, "rename_file", json!({ "path": "a.ts", "new_path": "Old.ts" }), &[]).unwrap_err().to_string().contains("already a file"));
        assert!(ask(&root, "delete_file", json!({ "path": "../x" }), &[]).is_err() && ask(&root, "delete_file", json!({}), &[]).is_err());
    }

    #[test]
    fn later_edits_build_on_waiting_ones() {
        let (_dir, root) = project(&[("a.ts", "one two")]);
        let first = ask(&root, "edit_file", json!({ "path": "a.ts", "old_text": "one", "new_text": "1", "explanation": "A" }), &[]).unwrap();
        let second = ask(&root, "edit_file", json!({ "path": "./a.ts", "old_text": "two", "new_text": "2", "explanation": "B" }), std::slice::from_ref(&first)).unwrap();
        assert_eq!((second.id == first.id, second.original_content.as_deref(), second.new_content.as_deref(), second.explanation.as_str()), (true, Some("one two"), Some("1 2"), "A\nB"));
        let undone = ask(&root, "propose_file_edit", json!({ "path": "a.ts", "new_content": "one two" }), &[second]).unwrap();
        assert_eq!(undone.status, ProposalStatus::Withdrawn);
        let created = ask(&root, "propose_file_edit", json!({ "path": "n.ts", "new_content": "n" }), &[]).unwrap();
        let moved = ask(&root, "rename_file", json!({ "path": "n.ts", "new_path": "m.ts" }), std::slice::from_ref(&created)).unwrap();
        assert_eq!((moved.file_path.as_str(), moved.new_path, moved.original_content), ("m.ts", None, None));
        let renamed = ask(&root, "rename_file", json!({ "path": "a.ts", "new_path": "b.ts" }), &[]).unwrap();
        assert!(ask(&root, "edit_file", json!({ "path": "a.ts", "old_text": "one", "new_text": "1" }), &[renamed]).unwrap_err().to_string().contains("Use the new path"));
        assert!(ask(&root, "propose_file_edit", json!({ "path": "a.ts", "new_content": "one two" }), &[]).unwrap_err().to_string().contains("already has this content"));
    }

    #[test]
    fn says_what_is_wrong_with_a_passage() {
        let text = "a b\n  c d\na b\r\ne";
        let wrong = |old: &str, new: &str| replace_text("f", text, old, new, false).unwrap_err().to_string();
        assert!(wrong("", "x").contains("is empty") && wrong("a", "a").contains("are the same"));
        assert!(wrong("a b", "x").contains("appears 2 times in f (lines 1, 3)"));
        assert!(wrong("c  d\n", "x").contains("Read the file again") && wrong("c d\n e", "x").contains("Line 2 looks similar"));
        assert_eq!(replace_text("f", text, "a b", "z", true).unwrap(), "z\n  c d\nz\r\ne");
        assert_eq!(replace_text("f", "é\r\né\r\nx", "é\nx", "ü\ny", false).unwrap(), "é\r\nü\r\ny");
        assert_eq!(replace_text("f", "aaaa", "aa", "b", true).unwrap(), "bb");
    }

    #[test]
    fn a_refresh_keeps_what_the_file_gained() {
        let lines = |n: usize| (1..=n).map(|i| format!("line {i}\n")).collect::<String>();
        let (dir, root) = project(&[("a.ts", &lines(40))]);
        let change = ask(&root, "edit_file", json!({ "path": "a.ts", "old_text": "line 30\n", "new_text": "line thirty\n" }), &[]).unwrap();
        fs::write(dir.path().join("a.ts"), format!("// new top\n// more\n{}", lines(40).replace("line 5\n", "line five\n"))).unwrap();
        let fresh = refresh(&root, &change).unwrap();
        let new = fresh.new_content.clone().unwrap();
        assert!(new.starts_with("// new top") && new.contains("line five") && new.contains("line thirty") && !new.contains("line 30\n"));
        assert!(fresh.id == change.id && fresh.review_note.as_deref().unwrap().contains("combined"));
        apply(&root, &fresh, false).unwrap();
        // Its own surroundings changed, so the change is shown against the new file as it is.
        let change = ask(&root, "edit_file", json!({ "path": "a.ts", "old_text": "line 10\n", "new_text": "ten\n" }), &[]).unwrap();
        fs::write(dir.path().join("a.ts"), "something else").unwrap();
        assert_eq!(refresh(&root, &change).unwrap().new_content, change.new_content);
    }
}
