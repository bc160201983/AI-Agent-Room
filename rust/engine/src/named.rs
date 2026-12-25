//! Files outside the project. Agents open only those whose full path the user wrote. Mirrors `electron/services/namedFiles.ts`.

use crate::files::{absolute, inside, project_path};
use crate::trouble::{Outcome, fail};
use agent_room_core::model::*;
use std::path::{Component, Path, Prefix};

const OUTSIDE: &str = "This file is outside the project folder. There you can only open files whose full path the user wrote in this room. If you need it, ask the user to send its full path or to attach it.";

fn plain(text: &str) -> String {
    let mut slashes = text.replace('\\', "/");
    while slashes.contains("//") {
        slashes = slashes.replace("//", "/");
    }
    if cfg!(windows) { slashes.to_lowercase() } else { slashes }
}

/// Only what the user wrote. An agent that writes a path doesn't get to open it.
fn user_words(room: &Room) -> impl Iterator<Item = &str> {
    let stream = room.workstream.as_ref();
    let side = stream.map_or_else(|| room.side.as_deref().unwrap_or_default(), |s| &s.side);
    let written = room.messages.iter().flat_map(|m| Some(m.content.as_str()).filter(|_| m.role == MessageRole::User).into_iter().chain(m.notes.iter().flatten().map(|n| n.text.as_str())));
    stream.map(|s| s.goal.as_str()).into_iter().chain(side.iter().filter(|m| m.role == MessageRole::User).map(|m| m.content.as_str())).chain(written)
}

/// On a Mac, /tmp, /var and /etc are links of the system itself to folders in /private. Pictures dragged from a screenshot are there.
fn real_place(name: String) -> String {
    let own = |first: &str| cfg!(target_os = "macos") && ["tmp", "var", "etc"].contains(&first);
    if name.split('/').next().is_some_and(own) { format!("private/{name}") } else { name }
}

/// The path has to be there in full, not as the start or the end of another one.
fn names(text: &str, file: &str) -> bool {
    text.match_indices(file).any(|(at, _)| {
        let mut after = text[at + file.len()..].chars();
        let ends = |c: Option<char>| c.is_none_or(char::is_whitespace);
        let end = match after.next() {
            Some('.') => ends(after.next()),
            next => ends(next) || next.is_some_and(|c| "\"'`),];:>|*!?".contains(c)),
        };
        end && !text[..at].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_')
    })
}

/// The folder and the name to read a file by, wherever an agent may read it.
pub fn find_file(room: &Room, root: &str, asked: &str) -> Outcome<(String, String)> {
    if inside(root, asked) {
        return Ok((root.into(), asked.into()));
    }
    let given = Path::new(asked);
    let file = absolute(&if given.is_absolute() { given.to_owned() } else { absolute(root).join(given) }.display().to_string());
    // Never another computer or a device, and never a hidden stream of another file.
    let mut parts = file.components();
    let drive = match parts.next() {
        Some(Component::Prefix(prefix)) => matches!(prefix.kind(), Prefix::Disk(_)).then(|| format!("{}\\", prefix.as_os_str().to_string_lossy())),
        Some(Component::RootDir) => Some("/".to_owned()),
        _ => None,
    };
    let full = file.display().to_string();
    let Some(drive) = drive.filter(|_| !cfg!(windows) || !full.get(2..).unwrap_or_default().contains(':')) else { return fail(OUTSIDE) };
    let wanted = plain(&full);
    if !user_words(room).any(|words| names(&plain(words), &wanted)) {
        return fail(OUTSIDE);
    }
    // Private files and links stay closed, also when the user named them.
    let name = real_place(file.components().filter(|c| matches!(c, Component::Normal(_))).map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/"));
    project_path(&drive, &name)?;
    if !file.exists() {
        return fail(format!("File not found: {asked}"));
    }
    Ok((drive, name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_only_what_the_user_named() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("a b");
        std::fs::create_dir_all(base.join("project")).unwrap();
        for name in ["HAND OFF.md", ".env"] {
            std::fs::write(base.join(name), "words").unwrap();
        }
        let root = base.join("project").display().to_string();
        let file = base.join("HAND OFF.md").display().to_string();
        let said = |text: &str| Room { messages: vec![RoomMessage { role: MessageRole::User, content: text.into(), ..Default::default() }], ..Default::default() };
        for words in [file.clone(), format!("Read `{file}` first"), format!("See {}.", file.replace('\\', "/"))] {
            let (folder, name) = find_file(&said(&words), &root, &file).unwrap();
            assert_eq!(crate::files::read_text(&folder, &name).unwrap().as_deref(), Some("words"));
            assert!(find_file(&said(&words), &root, "../HAND OFF.md").is_ok());
        }
        for words in ["Look".to_owned(), "HAND OFF.md".into(), format!("{file}.bak"), format!("x{file}"), base.display().to_string()] {
            assert_eq!(find_file(&said(&words), &root, &file).unwrap_err().to_string(), OUTSIDE);
        }
        // An agent's own words don't open anything. A goal and a side question do.
        let mut room = said("Look");
        room.messages.push(RoomMessage { content: file.clone(), role: MessageRole::Assistant, ..Default::default() });
        assert!(find_file(&room, &root, &file).is_err());
        room.side = Some(vec![SideMessage { role: MessageRole::User, content: file.clone(), ..Default::default() }]);
        assert!(find_file(&room, &root, &file).is_ok());
        room.workstream = Some(Workstream { goal: file.clone(), ..Default::default() });
        assert!(find_file(&room, &root, &file).is_ok());
        let secret = base.join(".env").display().to_string();
        assert!(find_file(&said(&secret), &root, &secret).unwrap_err().to_string().contains("Private"));
        let gone = base.join("gone.md").display().to_string();
        assert!(find_file(&said(&gone), &root, &gone).unwrap_err().to_string().contains("not found"));
        if cfg!(windows) {
            for odd in [r"\\host\share\a.txt".to_owned(), format!("{file}:hidden"), r"\\.\C:\a.txt".into()] {
                assert_eq!(find_file(&said(&odd), &root, &odd).unwrap_err().to_string(), OUTSIDE, "{odd}");
            }
        }
    }
}
