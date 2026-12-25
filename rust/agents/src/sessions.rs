//! Finds and reads past Claude Code and Codex conversations, to go on with them in a room.
//! Mirrors `electron/services/sessionImport.ts`. It runs only when the user asks, and only reads those programs' own
//! folders of conversations.

use agent_room_core::json::Num;
use agent_room_core::model::{MessageRole, ProviderId, RoomMessage};
use agent_room_core::rooms::now_ms;
use crate::cli::INSTRUCTIONS;
use crate::events::patterns;
use serde_json::Value;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;
use uuid::Uuid;

const HEAD: u64 = 256 * 1024;
const LARGEST: u64 = 64 * 1024 * 1024;
const MOST_MESSAGES: usize = 600;
const LONGEST: usize = 40_000;
pub const LISTED: usize = 40;
/// Most of the newest ones can be the rooms' own.
const LOOKED_AT: usize = 400;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    Claude,
    Codex,
}

impl Source {
    pub fn of(id: &ProviderId) -> Option<Self> {
        match id {
            ProviderId::Claude => Some(Source::Claude),
            ProviderId::ChatGpt => Some(Source::Codex),
            _ => None,
        }
    }

    /// Its name in a room's file.
    pub fn as_str(self) -> &'static str {
        if self == Source::Claude { "claude" } else { "codex" }
    }

    fn agent(self) -> ProviderId {
        if self == Source::Claude { ProviderId::Claude } else { ProviderId::ChatGpt }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    /// The file, inside the program's folder.
    pub file: PathBuf,
    pub title: String,
    pub folder: Option<String>,
    pub updated_at: f64,
    pub size: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Imported {
    pub title: String,
    pub folder: Option<String>,
    pub messages: Vec<RoomMessage>,
    /// Tool use and instructions the program added, which stay out.
    pub skipped: usize,
}

struct Turn {
    user: bool,
    text: String,
    at: Option<f64>,
}

#[derive(Default)]
struct Found {
    turns: Vec<Turn>,
    skipped: usize,
    folder: Option<String>,
    title: Option<String>,
}

fn text(content: &Value, kinds: &[&str]) -> String {
    if let Some(text) = content.as_str() {
        return text.to_owned();
    }
    let parts = content.as_array().into_iter().flatten().filter(|part| part["type"].as_str().is_some_and(|kind| kinds.contains(&kind)));
    parts.filter_map(|part| part["text"].as_str()).collect::<Vec<_>>().join("\n\n")
}

fn clean(text: &str) -> String {
    patterns! { NOTES = r"(?s)<system-reminder>.*?</system-reminder>"; }
    NOTES.replace_all(text, "").trim().to_owned()
}

fn at(entry: &Value) -> Option<f64> {
    match &entry["timestamp"] {
        Value::String(text) => chrono::DateTime::parse_from_rfc3339(text).ok().map(|at| at.timestamp_millis() as f64),
        other => other.as_f64(),
    }
}

fn entries(data: &[u8]) -> impl Iterator<Item = Value> + '_ {
    // The last line may be cut off.
    data.split(|b| *b == b'\n').filter_map(|line| serde_json::from_slice(line).ok())
}

fn claude(entries: impl Iterator<Item = Value>) -> Found {
    // What the program adds to a conversation itself.
    patterns! { NOISE = r"^\s*(<command-(name|message|args)>|<local-command-std(out|err)>|Caveat: The messages below|\[Request interrupted)"; }
    let mut found = Found::default();
    for entry in entries {
        let kind = entry["type"].as_str().unwrap_or_default();
        if kind == "summary" && found.title.is_none() {
            found.title = entry["summary"].as_str().map(str::to_owned);
        }
        if kind == "custom-title" {
            found.title = entry["customTitle"].as_str().map(str::to_owned).or(found.title);
        }
        if found.folder.is_none() {
            found.folder = entry["cwd"].as_str().map(str::to_owned);
        }
        if kind != "user" && kind != "assistant" {
            continue;
        }
        let user = entry["message"]["role"] != "assistant";
        let words = clean(&text(&entry["message"]["content"], &["text"]));
        if ["isSidechain", "isMeta", "isCompactSummary"].iter().any(|mark| entry[*mark] == true) || words.is_empty() || (user && NOISE.is_match(&words)) {
            found.skipped += 1;
            continue;
        }
        match found.turns.last_mut() {
            // Each part of a reply is on a line of its own.
            Some(last) if !last.user && !user => {
                last.text.push_str("\n\n");
                last.text.push_str(&words);
            }
            _ => found.turns.push(Turn { user, text: words, at: at(&entry) }),
        }
    }
    found
}

fn codex(entries: impl Iterator<Item = Value>) -> Found {
    patterns! { NOISE = r"^\s*(<environment_context>|<user_instructions>|<permissions instructions>|<INSTRUCTIONS>|# AGENTS\.md instructions|<user_shell_command>|<turn_aborted>)"; }
    let mut found = Found::default();
    for entry in entries {
        let kind = entry["type"].as_str().unwrap_or_default();
        let item = if entry["payload"].is_object() && !kind.is_empty() { &entry["payload"] } else { &entry };
        if found.folder.is_none() && (kind == "session_meta" || kind == "turn_context") {
            found.folder = item["cwd"].as_str().map(str::to_owned);
        }
        if item["type"] != "message" {
            found.skipped += usize::from(kind == "response_item");
            continue;
        }
        let user = item["role"] == "user";
        let words = clean(&text(&item["content"], &["input_text", "output_text", "text"]));
        if (!user && item["role"] != "assistant") || words.is_empty() || (user && NOISE.is_match(&words)) {
            found.skipped += 1;
            continue;
        }
        found.turns.push(Turn { user, text: words, at: at(&entry) });
    }
    found
}

fn read(source: Source, data: &[u8]) -> Found {
    let mut found = if source == Source::Claude { claude(entries(data)) } else { codex(entries(data)) };
    if found.title.is_none() {
        let first = found.turns.iter().find(|turn| turn.user).map(|turn| turn.text.split_whitespace().collect::<Vec<_>>().join(" "));
        found.title = first.map(|title| title.chars().take(90).collect());
    }
    found
}

/// The folder a program keeps its conversations in, by its own setting or in the usual place.
pub fn root(source: Source) -> PathBuf {
    let home = || std::env::home_dir().unwrap_or_default();
    let own = |name: &str, usual: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map_or_else(|| home().join(usual), PathBuf::from);
    match source {
        Source::Claude => own("CLAUDE_CONFIG_DIR", ".claude").join("projects"),
        Source::Codex => own("CODEX_HOME", ".codex").join("sessions"),
    }
}

fn files(source: Source, folder: &Path, depth: usize, found: &mut Vec<PathBuf>) {
    for item in fs::read_dir(folder).into_iter().flatten().flatten() {
        let (path, name) = (item.path(), item.file_name());
        let name = name.to_string_lossy();
        let Ok(kind) = item.file_type() else { continue };
        // Claude Code has a folder for each project. Codex sorts by year, month and day.
        if kind.is_dir() && depth < (if source == Source::Claude { 1 } else { 3 }) {
            files(source, &path, depth + 1, found);
        } else if kind.is_file() && name.ends_with(".jsonl") && (if source == Source::Claude { depth == 1 } else { name.starts_with("rollout-") }) {
            found.push(path);
        }
    }
}

/// The newest conversations of a program.
pub fn list(source: Source, root: &Path) -> Vec<Session> {
    let mut all = Vec::new();
    files(source, root, 0, &mut all);
    let mut all: Vec<_> = all.into_iter().filter_map(|file| {
        let about = file.metadata().ok()?;
        let changed = about.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_millis() as f64;
        Some((file, changed, about.len()))
    }).collect();
    all.sort_by(|a, b| b.1.total_cmp(&a.1));
    all.into_iter().take(LOOKED_AT).filter_map(|(file, updated_at, size)| {
        let mut head = Vec::new();
        File::open(&file).ok()?.take(HEAD).read_to_end(&mut head).ok()?;
        let found = read(source, &head);
        // The rooms' own conversations with the agent are in there too.
        if found.turns.iter().find(|turn| turn.user).is_none_or(|first| first.text.starts_with(INSTRUCTIONS)) {
            return None;
        }
        Some(Session { file: file.strip_prefix(root).ok()?.to_owned(), title: found.title.unwrap_or_else(|| "Untitled session".into()), folder: found.folder, updated_at, size })
    }).take(LISTED).collect()
}

/// Reads one of the listed conversations.
pub fn import(source: Source, root: &Path, file: &Path) -> Result<Imported, String> {
    let inside = file.components().count() > 0 && file.components().all(|part| matches!(part, Component::Normal(_)));
    if !inside || file.extension().is_none_or(|ending| ending != "jsonl") {
        return Err("That session is not in the agent’s session folder.".into());
    }
    let path = root.join(file);
    let Ok(about) = path.metadata() else { return Err("That session no longer exists.".into()) };
    if about.len() > LARGEST {
        return Err("That session is too large to import.".into());
    }
    let found = read(source, &fs::read(&path).map_err(|error| error.to_string())?);
    if found.turns.is_empty() {
        return Err("That session has no messages the app can import.".into());
    }
    let left_out = found.turns.len().saturating_sub(MOST_MESSAGES);
    let kept = found.turns.len() - left_out;
    let now = now_ms();
    let message = |(place, turn): (usize, Turn)| RoomMessage {
        id: Uuid::new_v4().to_string(),
        role: if turn.user { MessageRole::User } else { MessageRole::Assistant },
        provider_id: (!turn.user).then(|| source.agent()),
        timestamp: Num(turn.at.unwrap_or(now - (kept - place) as f64)),
        content: match turn.text.char_indices().nth(LONGEST) {
            Some((end, _)) => format!("{}\n\n[Shortened on import]", &turn.text[..end]),
            None => turn.text,
        },
        ..Default::default()
    };
    Ok(Imported { title: found.title.unwrap_or_else(|| "Untitled session".into()), folder: found.folder, skipped: found.skipped + left_out, messages: found.turns.into_iter().skip(left_out).enumerate().map(message).collect() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // Made-up conversations in temporary folders. The real ones are never read.
    fn write(root: &Path, file: &str, entries: &[Value]) {
        let path = root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, entries.iter().map(|e| format!("{e}\n")).collect::<String>()).unwrap();
    }

    fn said(imported: &Imported) -> Vec<(bool, &str)> {
        imported.messages.iter().map(|m| (m.role == MessageRole::User, m.content.as_str())).collect()
    }

    #[test]
    fn imports_claude_code() {
        let root = tempfile::tempdir().unwrap();
        let says = |role: &str, content: Value| json!({ "type": role, "cwd": "C:/work/shop", "message": { "role": role, "content": content }, "timestamp": "2026-12-20T10:01:00Z" });
        let mut aside = says("assistant", json!([{ "type": "text", "text": "Subagent notes" }]));
        aside["isSidechain"] = json!(true);
        write(root.path(), "C--work-shop/a1.jsonl", &[
            json!({ "type": "summary", "summary": "Fix the cart total" }),
            says("user", json!("<command-name>/clear</command-name>")),
            says("user", json!("Why is the total wrong?<system-reminder>internal</system-reminder>")),
            says("assistant", json!([{ "type": "thinking", "thinking": "hmm" }, { "type": "text", "text": "Let me look." }])),
            says("user", json!([{ "type": "tool_result", "content": "code" }])),
            aside,
            says("assistant", json!([{ "type": "text", "text": "It counts items." }])),
            says("user", json!([{ "type": "text", "text": "Fix it" }])),
        ]);
        write(root.path(), "C--work-shop/tools.jsonl", &[says("user", json!([{ "type": "tool_result", "content": "x" }]))]);
        write(root.path(), "notes.jsonl", &[json!({})]);
        let list = list(Source::Claude, root.path());
        assert_eq!(list.iter().map(|s| (s.title.as_str(), s.folder.as_deref())).collect::<Vec<_>>(), [("Fix the cart total", Some("C:/work/shop"))]);
        let imported = import(Source::Claude, root.path(), &list[0].file).unwrap();
        assert_eq!(said(&imported), [(true, "Why is the total wrong?"), (false, "Let me look.\n\nIt counts items."), (true, "Fix it")]);
        assert_eq!((imported.skipped, *imported.messages[0].timestamp, imported.messages[1].provider_id.clone()), (3, 1_797_760_860_000.0, Some(ProviderId::Claude)));
        for outside in ["../secret.jsonl", "", "C--work-shop/a1.json", "/etc/x.jsonl"] {
            assert!(import(Source::Claude, root.path(), Path::new(outside)).unwrap_err().contains("not in the agent’s session folder"));
        }
        assert!(import(Source::Claude, root.path(), Path::new("C--work-shop/gone.jsonl")).unwrap_err().contains("no longer exists"));
        assert!(import(Source::Claude, root.path(), Path::new("C--work-shop/tools.jsonl")).unwrap_err().contains("no messages"));
    }

    #[test]
    fn imports_codex() {
        let root = tempfile::tempdir().unwrap();
        let says = |role: &str, text: &str| json!({ "timestamp": "2026-12-21T09:00:03Z", "type": "response_item", "payload": { "type": "message", "role": role, "content": [{ "type": "input_text", "text": text }] } });
        write(root.path(), "2026/12/21/rollout-1.jsonl", &[
            json!({ "type": "session_meta", "payload": { "cwd": "/work/shop" } }),
            says("user", "# AGENTS.md instructions for x"),
            says("developer", "Sandbox rules"),
            says("user", "Add a test"),
            json!({ "type": "response_item", "payload": { "type": "function_call", "name": "shell" } }),
            json!({ "type": "event_msg", "payload": { "type": "agent_message", "message": "Adding." } }),
            says("assistant", "Added."),
        ]);
        write(root.path(), "2026/12/21/history.jsonl", &[says("user", "No")]);
        // A room's own conversation with the agent.
        write(root.path(), "2026/12/21/rollout-2.jsonl", &[says("user", "# AGENTS.md instructions for x"), says("user", &format!("{INSTRUCTIONS}\nYou are ChatGPT")), says("assistant", "Hi")]);
        let list = list(Source::Codex, root.path());
        assert_eq!((list.len(), list[0].title.as_str()), (1, "Add a test"));
        let imported = import(Source::Codex, root.path(), &list[0].file).unwrap();
        assert_eq!((said(&imported), imported.skipped, imported.folder.as_deref()), (vec![(true, "Add a test"), (false, "Added.")], 3, Some("/work/shop")));
    }
}
