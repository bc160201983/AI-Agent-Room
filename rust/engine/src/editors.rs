//! Opens projects and files in the user's code editor. Mirrors `electron/services/editors.ts`.

use crate::trouble::{Outcome, fail};
use agent_room_agents::find::on_path;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Editor {
    pub id: &'static str,
    pub name: &'static str,
    pub path: PathBuf,
}

/// Their commands, which are also their IDs in the settings.
const EDITORS: [(&str, &str); 5] = [("code", "VS Code"), ("cursor", "Cursor"), ("windsurf", "Windsurf"), ("code-insiders", "VS Code Insiders"), ("zed", "Zed")];

/// The editors this computer has a command for.
pub fn find_editors() -> Vec<Editor> {
    EDITORS.iter().filter_map(|(id, name)| Some(Editor { id, name, path: on_path(id)? })).collect()
}

/// A path inside the project, or why it can't be used.
pub fn inside(root: &Path, relative: &str) -> Outcome<PathBuf> {
    let relative = Path::new(relative);
    if !relative.components().all(|part| matches!(part, Component::Normal(_) | Component::CurDir)) {
        return fail("That file is outside the open project.");
    }
    let target = root.join(relative);
    let (Ok(real), Ok(base)) = (target.canonicalize(), root.canonicalize()) else { return fail("That file no longer exists.") };
    if real.starts_with(base) { Ok(target) } else { fail("That file is outside the open project.") }
}

fn arguments(id: &str, target: &Path, line: Option<usize>) -> Vec<String> {
    let path = target.display().to_string();
    match line {
        Some(line) if id == "zed" => vec![format!("{path}:{line}")],
        Some(line) => vec!["-g".into(), format!("{path}:{line}")],
        None => vec![path],
    }
}

/// Opens a project or a file, and says in which editor. None when the computer has none.
pub fn open_in_editor(preferred: &str, target: &Path, line: Option<usize>) -> Outcome<Option<&'static str>> {
    let found = find_editors();
    let Some(editor) = found.iter().find(|e| e.id == preferred).or(found.first()) else { return Ok(None) };
    let mut command = Command::new(&editor.path);
    command.args(arguments(editor.id, target, line.filter(|_| target.is_file()))).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Their commands are scripts, which would show a console window.
        command.creation_flags(0x0800_0000);
    }
    #[cfg(not(windows))]
    if let Some(path) = agent_room_agents::find::path() {
        command.env("PATH", path);
    }
    match command.spawn() {
        Ok(_) => Ok(Some(editor.name)),
        Err(error) => fail(format!("{} could not be started: {error}", editor.name)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stays_inside_the_project() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::create_dir(folder.path().join("src")).unwrap();
        std::fs::write(folder.path().join("src/a.js"), "").unwrap();
        assert!(inside(folder.path(), "src/a.js").is_ok() && inside(folder.path(), "").is_ok());
        for (path, why) in [("../x", "outside"), ("/etc/hosts", "outside"), ("src/../../x", "outside"), ("src/b.js", "no longer exists")] {
            assert!(inside(folder.path(), path).unwrap_err().to_string().contains(why), "{path}");
        }
        assert_eq!(arguments("code", Path::new("a.js"), Some(3)), ["-g", "a.js:3"]);
        assert_eq!(arguments("zed", Path::new("a.js"), Some(3)), ["a.js:3"]);
        assert_eq!(arguments("code", Path::new("shop"), None), ["shop"]);
    }
}
