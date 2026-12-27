//! Runs the tools that read the project. Mirrors `electron/orchestrator/workspaceTools.ts`.

use crate::files::{self, Lines, PageOptions, SearchOptions};
use crate::run::{Evidence, Run, Step, WorkLog};
use crate::trouble::{Outcome, Trouble, fail};
use crate::attachments::keep_opened;
use crate::named::find_file;
use agent_room_agents::{Image, ToolCall, sees_pictures};
use agent_room_core::catalog::short_label;
use agent_room_core::changes::current_path;
use agent_room_core::model::*;
use std::collections::{BTreeSet, HashMap};
use std::time::Duration;

const MOST: usize = 12_000;

/// The line ranges an agent has read in each file. A read inside them only repeats what it already has, even when the
/// numbers differ: agents asked for 8460–8520, then 8470–8520, then 8480–8520 of one file.
#[derive(Default)]
pub struct ReadRanges(HashMap<String, Vec<(usize, usize)>>);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Range {
    pub path: String,
    pub first: usize,
    pub last: usize,
}

fn whole(call: &ToolCall, name: &str) -> Option<usize> {
    call.arguments.get(name).and_then(|v| v.as_f64()).map(|n| n.trunc().max(1.0) as usize)
}

fn text(call: &ToolCall, name: &str) -> String {
    match call.arguments.get(name) {
        Some(serde_json::Value::String(text)) => text.clone(),
        Some(serde_json::Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

impl ReadRanges {
    /// The lines a read_file call returns. Reads without line numbers aren't tracked.
    pub fn of(call: &ToolCall) -> Option<Range> {
        let (first, last) = Lines { first: whole(call, "start_line"), last: whole(call, "end_line") }.range().filter(|_| call.name == "read_file")?;
        let path = text(call, "path").replace('\\', "/");
        Some(Range { path: path.trim_start_matches("./").into(), first, last })
    }

    pub fn has(&self, read: &Range) -> bool {
        self.0.get(&read.path).is_some_and(|known| known.iter().any(|(first, last)| *first <= read.first && read.last <= *last))
    }

    pub fn add(&mut self, read: Range) {
        let known = self.0.entry(read.path).or_default();
        known.push((read.first, read.last));
        known.sort_unstable();
        let mut merged: Vec<(usize, usize)> = Vec::new();
        for (first, last) in known.drain(..) {
            match merged.last_mut() {
                Some(end) if first <= end.1 + 1 => end.1 = end.1.max(last),
                _ => merged.push((first, last)),
            }
        }
        *known = merged;
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

fn counted(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// 12345 as 12,345.
fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let first = digits.len() % 3;
    let mut parts: Vec<&str> = Vec::new();
    if first > 0 {
        parts.push(&digits[..first]);
    }
    parts.extend((first..digits.len()).step_by(3).map(|at| &digits[at..at + 3]));
    parts.join(",")
}

fn finish(step: Option<Step>, detail: &str, state: StepState, locations: Option<Vec<FileLine>>) {
    if let Some(step) = step {
        step.end_with(detail, state, Evidence { locations, ..Default::default() });
    }
}

/// Answers a file tool. `repeated` says that the agent already has this, with a better explanation when there is one.
/// `waiting` are changes of this answer that aren't on disk yet. `shown` gets the picture when the file is one. It goes
/// with the tool result, so the agent really sees it.
#[allow(clippy::too_many_arguments)]
pub fn inspect(run: &Run, folder: Option<&str>, agent: &ProviderId, call: &ToolCall, log: Option<&WorkLog>, repeated: Option<Option<String>>, waiting: &[DiffProposal], shown: &mut Option<Image>) -> Outcome<String> {
    let (dir, path, query) = (text(call, "directory"), text(call, "path"), text(call, "query"));
    let filter = text(call, "filter").trim().to_owned();
    let offset = call.arguments.get("offset").and_then(|v| v.as_f64()).filter(|n| n.fract() == 0.0 && (1.0..=9e15).contains(n)).map_or(0, |n| n as usize);
    let together = call.name == "read_project";
    let kind = match call.name.as_str() {
        "list_files" | "read_project" => WorkKind::List,
        "read_file" => WorkKind::Read,
        _ => WorkKind::Search,
    };
    let mut target = match kind {
        WorkKind::List => if dir.is_empty() { "Project folder".into() } else { dir.clone() },
        WorkKind::Read => path.clone(),
        _ => format!("“{query}”{}", if dir.is_empty() { String::new() } else { format!(" in {dir}") }),
    };
    if !filter.is_empty() {
        target += &format!(" · {filter}");
    }
    let step = log.map(|log| log.start(agent, kind.clone(), &target));
    if let Some(why) = repeated {
        finish(step, "Already checked", StepState::Skipped, None);
        return Ok(why.unwrap_or_else(|| "You already asked for exactly this. The result is above in this conversation, so use it instead of asking again.".into()));
    }
    let Some(root) = folder else {
        finish(step, "No project folder", StepState::Skipped, None);
        return Ok("No workspace attached.".into());
    };
    let cancel = &run.cancel;
    let mut found_at = None;
    let mut work = || -> Outcome<(String, StepState, String)> {
        let done = |detail: String, answer: String| Ok((detail, StepState::Done, answer));
        if kind == WorkKind::Search {
            if query.trim().is_empty() {
                return fail("Provide a search term.");
            }
            let cursor = Some(text(call, "cursor")).filter(|c| !c.is_empty());
            let options = SearchOptions { folder: dir.clone(), limit: 30, offset, cursor, time_limit: Some(Duration::from_secs(5)) };
            let found = files::search(root, &query, &options, cancel, |files, matches| {
                if let Some(step) = &step {
                    step.progress(&format!("{} files · {matches} matches", grouped(files)));
                }
            })?;
            let count = found.matches.len();
            let in_files = found.matches.iter().map(|m| &m.path).collect::<BTreeSet<_>>().len();
            let place = if in_files > 1 { format!(" in {in_files} files") } else { String::new() };
            found_at = Some(found.matches.iter().take(5).map(|m| FileLine { file_path: m.path.clone(), line: (m.line as f64).into(), ..Default::default() }).collect());
            let mut answer = if count > 0 {
                found.matches.iter().map(|m| format!("{}:{}: {}", m.path, m.line, m.preview)).collect::<Vec<_>>().join("\n")
            } else if found.truncated {
                "No matches in the searched portion.".into()
            } else {
                format!("No matches for \"{query}\".")
            };
            if let Some(cursor) = &found.next_cursor {
                answer += &format!("\nPartial search. Continue only if needed with the same query and directory, cursor=\"{cursor}\" and no offset. You may also narrow the directory.");
            } else if let Some(next) = found.next_offset {
                answer += &format!("\nMore matches. Repeat this search with offset={next}.");
            } else if found.truncated {
                answer += "\nSome paths were unreadable.";
            }
            return done(format!("{}{place}{}", counted(count, "match", "matches"), if found.truncated { " · partial" } else { "" }), answer);
        }
        if kind == WorkKind::List {
            let recursive = together || !filter.is_empty() || call.arguments.get("recursive").is_some_and(|v| v.as_bool() == Some(true));
            let page = files::page(root, &PageOptions { folder: dir.clone(), recursive, offset, filter: filter.clone() }, together, cancel)?;
            let mut answer = if together {
                page.files.iter().map(|file| {
                    if let Some(log) = log {
                        log.did(agent, WorkKind::Read, &file.path, if file.truncated { "Opening excerpt" } else { "Full file" });
                    }
                    format!("--- {} ---\n{}{}", file.path, file.text, if file.truncated { "\n[Use read_file for further lines.]" } else { "" })
                }).collect::<Vec<_>>().join("\n\n")
            } else {
                page.paths.join("\n")
            };
            if answer.is_empty() {
                answer = "(no matching files)".into();
            }
            if let Some(next) = page.next_offset {
                answer += &format!("\nMore files. Repeat {} with offset={next}.", call.name);
            }
            if page.partial {
                answer += "\nSome paths were unreadable.";
            }
            return done(format!("{}{}", counted(page.paths.len(), "entry", "entries"), if page.next_offset.is_some() { " · more" } else { "" }), answer);
        }
        // The file on disk doesn't include changes this answer still has waiting.
        let draft = if waiting.is_empty() { None } else {
            let name = files::relative_path(root, &path)?;
            waiting.iter().find(|p| current_path(p) == name)
        };
        let lines = Lines { first: whole(call, "start_line"), last: whole(call, "end_line") };
        let read = match draft.map(|d| &d.new_content) {
            Some(None) => return Ok(("Deleted in this answer".into(), StepState::Skipped, "You deleted this file in this answer. The change is waiting for the user.".into())),
            Some(Some(content)) => files::read_draft(&path, content, lines, MOST)?,
            None => {
                let (folder, name) = find_file(&*run.room()?, root, &path)?;
                if let Some((bytes, mime)) = files::picture(&folder, &name)? {
                    if !sees_pictures(agent) {
                        let who = short_label(agent);
                        return Ok(("This agent can’t see pictures".into(), StepState::Skipped, format!("{path} is a picture. {who} can’t be shown pictures here. Ask Claude, ChatGPT or Gemini to look at it.")));
                    }
                    let size = (bytes.len() as f64 / 1024.0).round().max(1.0);
                    *shown = Some(keep_opened(&run.engine.store, &run.room_id, &bytes, mime)?);
                    return done(format!("Picture · {size} KB"), format!("The picture {path} is attached to this result. Look at the picture itself before you say what it shows."));
                }
                files::read_file(&folder, &name, lines, MOST)?
            }
        };
        let total = read.total_lines;
        let mut detail = match lines.range() {
            Some((first, last)) if first == last.min(total) => format!("Line {first}"),
            Some((first, last)) => format!("Lines {first}–{}", last.min(total)),
            None if read.truncated => "Opening excerpt".into(),
            None => counted(total, "line", "lines"),
        };
        if read.content.ends_with("...[truncated]") {
            detail += " · partial";
        }
        let note = if draft.is_none() { "" } else if run.room()?.workstream.as_ref().is_some_and(|s| s.rules.is_some()) {
            // Such a workstream often writes changes without asking, and an agent must not wait for an answer then.
            "[Your changed version. It is not on the disk yet, so the file there is still the old one.]\n"
        } else {
            "[Your changed version. It is waiting for the user, so the file on disk is still the old one.]\n"
        };
        done(detail, format!("{note}{}", read.content))
    };
    let result = work();
    match result {
        Ok((detail, state, answer)) => {
            finish(step, &detail, state, found_at);
            Ok(answer)
        }
        Err(Trouble::Stopped) => Err(Trouble::Stopped),
        Err(error) => {
            let reason = error.to_string();
            finish(step, &reason.replace(root, "."), StepState::Failed, None);
            Ok(format!("Workspace error. {reason}"))
        }
    }
}
