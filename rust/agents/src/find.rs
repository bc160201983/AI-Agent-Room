//! Finds an agent's command-line program.

use agent_room_core::catalog;
use agent_room_core::model::ProviderId;
use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::sync::mpsc::channel;
use std::time::Duration;

/// The program for this agent: the one chosen in Settings, or the one on PATH.
pub fn agent_program(id: &ProviderId, custom: Option<&str>) -> Option<PathBuf> {
    if let Some(path) = custom.map(str::trim).filter(|p| !p.is_empty()) {
        return Some(path.into());
    }
    if *id != ProviderId::Gemini {
        return on_path(catalog::meta(id)?.cli_command?);
    }
    // Antigravity serves personal Google accounts, so it comes first. Its folder may not be on PATH until the next sign-in.
    let usual = std::env::home_dir().map(|home| if cfg!(windows) { home.join("AppData/Local/agy/bin/agy.exe") } else { home.join(".local/bin/agy") });
    on_path("agy").or_else(|| usual.filter(|p| p.is_file())).or_else(|| on_path("gemini"))
}

pub fn is_agy(program: &Path) -> bool {
    let name = program.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    name == "agy" || name.starts_with("agy.")
}

/// A program on PATH. One that was put into the project folder is never found.
pub fn on_path(name: &str) -> Option<PathBuf> {
    search(name, std::env::split_paths(path()?))
}

/// The PATH for the programs this app starts. On macOS and Linux an app that was opened from the Dock or a launcher has a
/// short one, without what Homebrew, npm and other installers add, so the user's own shell is asked for the one a
/// terminal has.
pub fn path() -> Option<&'static OsStr> {
    static PATH: OnceLock<Option<OsString>> = OnceLock::new();
    PATH.get_or_init(|| {
        let own = std::env::var_os("PATH");
        if cfg!(windows) {
            return own;
        }
        let shell = std::env::var_os("SHELL").filter(|shell| !shell.is_empty()).unwrap_or_else(|| "/bin/sh".into());
        match from_shell(Path::new(&shell), Duration::from_secs(5)) {
            Some(theirs) => Some(merged(&theirs, own.as_deref())),
            None => own,
        }
    })
    .as_deref()
}

/// The PATH a login shell sets up. Such a shell can print other things too, and one that hangs is not waited for.
fn from_shell(shell: &Path, limit: Duration) -> Option<String> {
    const MARK: &str = "__AGENT_ROOM_PATH__";
    let mut shell = Command::new(shell)
        .args(["-ilc", &format!("printf '%s' \"{MARK}$PATH{MARK}\"")])
        .env("DISABLE_AUTO_UPDATE", "true")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut output = shell.stdout.take()?;
    let (found, wait) = channel();
    std::thread::spawn(move || {
        let (mut text, mut piece) = (Vec::new(), [0; 4096]);
        while let Ok(count @ 1..) = output.read(&mut piece) {
            text.extend_from_slice(&piece[..count]);
            if let [_, path, _, ..] = String::from_utf8_lossy(&text).split(MARK).collect::<Vec<_>>()[..] {
                let _ = found.send(path.trim().to_owned());
                return;
            }
        }
    });
    let path = wait.recv_timeout(limit).ok().filter(|path| !path.is_empty());
    let _ = shell.kill();
    let _ = shell.wait();
    path
}

/// The shell's folders first, then this program's own, each once.
fn merged(shell: &str, own: Option<&OsStr>) -> OsString {
    let mut folders: Vec<PathBuf> = vec![];
    for folder in std::env::split_paths(shell).chain(own.iter().flat_map(std::env::split_paths)) {
        if !folder.as_os_str().is_empty() && !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    std::env::join_paths(folders).unwrap_or_else(|_| shell.into())
}

/// Only full folders count. A relative one would run a program that someone put into the project.
fn search(name: &str, folders: impl Iterator<Item = PathBuf>) -> Option<PathBuf> {
    let folders: Vec<_> = folders.filter(|f| f.is_absolute()).collect();
    // npm installs a script beside each .cmd that Windows can't start, so names without an ending don't count there.
    let endings: &[&str] = if cfg!(windows) { &[".exe", ".cmd", ".bat"] } else { &[""] };
    endings.iter().find_map(|ending| folders.iter().map(|f| f.join(format!("{name}{ending}"))).find(|p| runs(p)))
}

#[cfg(windows)]
fn runs(path: &Path) -> bool {
    path.is_file()
}

#[cfg(unix)]
fn runs(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn asks_the_shell_for_its_path() {
        assert_eq!(merged(r"C:\b;C:\a;;C:\b", Some(OsStr::new(r"C:\a;C:\c"))), r"C:\b;C:\a;C:\c");
        assert_eq!(merged(r"C:\b", None), r"C:\b");
        assert_eq!(path(), std::env::var_os("PATH").as_deref());
        assert_eq!(from_shell(Path::new(r"C:\nothing\sh"), Duration::from_secs(1)), None);
        // Git brings a shell that works like the ones on macOS and Linux.
        let Some(shell) = on_path("git").and_then(|git| Some(git.parent()?.parent()?.join("bin/sh.exe"))).filter(|shell| shell.is_file()) else { return };
        assert!(from_shell(&shell, Duration::from_secs(20)).unwrap().contains("/usr/bin"));
        assert_eq!(from_shell(&shell, Duration::ZERO), None);
    }

    #[test]
    fn prefers_a_program_over_a_script_and_skips_relative_folders() {
        let (one, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let find = |name| search(name, [PathBuf::from("."), PathBuf::new(), one.path().into(), two.path().into()].into_iter());
        for name in ["claude", "claude.cmd", "codex.CMD"] {
            fs::write(one.path().join(name), "").unwrap();
        }
        assert_eq!(find("claude"), Some(one.path().join("claude.cmd")));
        assert!(find("codex").is_some());
        fs::write(two.path().join("claude.exe"), "").unwrap();
        assert_eq!(find("claude"), Some(two.path().join("claude.exe")));
        // Cargo.toml is in the folder this test runs in.
        assert_eq!(search("Cargo", [PathBuf::from(".")].into_iter()), None);
        assert_eq!(agent_program(&ProviderId::Gemini, Some(" C:\\x\\AGY.exe ")), Some("C:\\x\\AGY.exe".into()));
        assert_eq!(agent_program(&ProviderId::Ollama, None), None);
        assert!(is_agy(Path::new("C:\\x\\AGY.exe")) && is_agy(Path::new("agy")) && !is_agy(Path::new("C:\\agy\\gemini.cmd")));
    }
}
