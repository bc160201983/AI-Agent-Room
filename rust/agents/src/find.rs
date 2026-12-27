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
    search(name, std::env::split_paths(&path()?))
}

/// The PATH for the programs this app starts. On macOS and Linux an app that was opened from the Dock or a launcher has a
/// short one, without what Homebrew, npm and other installers add, so the user's own shell is asked for the one a
/// terminal has. Windows gives a program the PATH of the moment it starts, and this app can run for days, also over its
/// own updates. So the folders of what was installed meanwhile are added each time.
pub fn path() -> Option<OsString> {
    #[cfg(windows)]
    return windows::up_to_date();
    #[cfg(not(windows))]
    return from_start();
}

#[cfg_attr(windows, allow(dead_code))]
fn from_start() -> Option<OsString> {
    static PATH: OnceLock<Option<OsString>> = OnceLock::new();
    PATH.get_or_init(|| {
        let own = std::env::var_os("PATH");
        let shell = std::env::var_os("SHELL").filter(|shell| !shell.is_empty()).unwrap_or_else(|| "/bin/sh".into());
        match from_shell(Path::new(&shell), Duration::from_secs(5)) {
            Some(theirs) => Some(merged(&theirs, own.as_deref())),
            None => own,
        }
    })
    .clone()
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::sync::{Mutex, PoisonError};
    use windows_sys::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};

    /// Where Windows keeps the variables of the whole PC, and those of the user.
    const SAVED: [(HKEY, &str); 2] = [(HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment"), (HKEY_CURRENT_USER, "Environment")];

    /// This program's own PATH, with what a program started now would get besides. Everything this app starts inherits it.
    pub fn up_to_date() -> Option<OsString> {
        static TURN: Mutex<()> = Mutex::new(());
        let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        let own = std::env::var_os("PATH");
        let saved = SAVED.into_iter().filter_map(|(root, key)| saved_value(root, key, "Path")).map(|path| match path.to_str() {
            // Installers such as nvm's name their folder by a variable that this program doesn't have yet.
            Some(text) if text.contains('%') => filled(text, |name| SAVED.into_iter().rev().find_map(|(root, key)| saved_value(root, key, name)?.into_string().ok())).into(),
            _ => path,
        });
        let all = with_more(own.as_deref().unwrap_or_default(), saved.flat_map(|path| std::env::split_paths(&path).collect::<Vec<_>>()).chain(usual()));
        if Some(&all) != own.as_ref() && !all.is_empty() {
            // SAFETY: on Windows this is safe, also while other threads read or change the environment.
            unsafe { std::env::set_var("PATH", &all) };
            return Some(all);
        }
        own
    }

    /// Where the installers of Git and of GitHub's program put them, for when their folder is not on PATH at all.
    fn usual() -> impl Iterator<Item = PathBuf> {
        let places = [("ProgramFiles", r"GitHub CLI\gh.exe"), ("ProgramFiles", r"Git\cmd\git.exe"), ("LOCALAPPDATA", r"Programs\Git\cmd\git.exe")];
        places.into_iter().filter_map(|(root, name)| Some(PathBuf::from(std::env::var_os(root)?).join(name))).filter(|program| program.is_file()).filter_map(|program| Some(program.parent()?.to_owned()))
    }

    /// The folders of `own` as they are, and after them the full ones among `more` that it doesn't have.
    pub fn with_more(own: &OsStr, more: impl Iterator<Item = PathBuf>) -> OsString {
        let plain = |folder: &Path| folder.to_string_lossy().replace('/', r"\").trim_end_matches('\\').to_lowercase();
        let mut known: Vec<String> = std::env::split_paths(own).map(|folder| plain(&folder)).collect();
        let mut all = own.to_owned();
        for folder in more.filter(|folder| folder.is_absolute() && !folder.to_string_lossy().contains([';', '"'])) {
            let name = plain(&folder);
            if known.contains(&name) {
                continue;
            }
            // Behind a quote that was never closed, Windows takes everything for one folder.
            if all == own && own.to_string_lossy().matches('"').count() % 2 == 1 {
                all.push("\"");
            }
            if !all.is_empty() && !all.to_string_lossy().ends_with(';') {
                all.push(";");
            }
            all.push(&folder);
            known.push(name);
        }
        all
    }

    /// The text with the values of names such as %NVM_HOME%. One without a value stays.
    pub fn filled(text: &str, value: impl Fn(&str) -> Option<String>) -> String {
        let (mut all, mut rest) = (String::new(), text);
        while let Some((before, after)) = rest.split_once('%') {
            all += before;
            match after.split_once('%').and_then(|(name, end)| Some((value(name)?, end))) {
                Some((value, end)) => (all, rest) = (all + &value, end),
                None => (all, rest) = (all + "%", after),
            }
        }
        all + rest
    }

    /// A variable as programs that start from now on get it. Names in it that this program knows, such as %SystemRoot%,
    /// are filled in.
    fn saved_value(root: HKEY, key: &str, name: &str) -> Option<OsString> {
        let wide = |text: &str| OsStr::new(text).encode_wide().chain([0]).collect::<Vec<u16>>();
        let (key, name) = (wide(key), wide(name));
        let mut text = vec![0u16; 4096];
        // It says how much room it needs, and that can change between two questions.
        for _ in 0..4 {
            let mut bytes = (text.len() * 2) as u32;
            // SAFETY: both names end with a zero, and `bytes` is the size of `text`. All of them outlive the call.
            match unsafe { RegGetValueW(root, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), text.as_mut_ptr().cast(), &mut bytes) } {
                ERROR_SUCCESS => return Some(OsString::from_wide(text.split(|letter| *letter == 0).next()?)),
                ERROR_MORE_DATA => text = vec![0; (bytes as usize / 2 + 1).max(text.len() * 2)],
                _ => return None,
            }
        }
        None
    }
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
        assert_eq!(path(), std::env::var_os("PATH"));
        assert_eq!(from_shell(Path::new(r"C:\nothing\sh"), Duration::from_secs(1)), None);
        // Git brings a shell that works like the ones on macOS and Linux.
        let Some(shell) = on_path("git").and_then(|git| Some(git.parent()?.parent()?.join("bin/sh.exe"))).filter(|shell| shell.is_file()) else { return };
        assert!(from_shell(&shell, Duration::from_secs(20)).unwrap().contains("/usr/bin"));
        assert_eq!(from_shell(&shell, Duration::ZERO), None);
    }

    #[test]
    fn adds_folders_that_came_later() {
        let with = |own: &str, more: &[&str]| windows::with_more(OsStr::new(own), more.iter().map(PathBuf::from));
        assert_eq!(with(r"C:\b;C:\Git\cmd\", &[r"c:\git\CMD", r"C:\GitHub CLI\", r"C:\github cli", "C:/b", "tools", ".", r"C:\x;y"]), r"C:\b;C:\Git\cmd\;C:\GitHub CLI\");
        // What is there stays as it is, with its order, quotes and empty places.
        assert_eq!(with(r#"C:\a;;"C:\b;c";"#, &[r"C:\a", r"C:\d"]), r#"C:\a;;"C:\b;c";C:\d"#);
        assert_eq!((with("", &[r"C:\a", r"C:\b"]), with("", &[])), (r"C:\a;C:\b".into(), "".into()));
        // A quote that was never closed is closed, or nothing behind it would be found, and it would be added each time.
        let mended = with(r#"C:\a;C:\b";C:\c"#, &[r"C:\c", r"C:\d"]).into_string().unwrap();
        assert_eq!(mended, r#"C:\a;C:\b";C:\c";C:\c;C:\d"#);
        assert_eq!(with(&mended, &[r"C:\c", r"C:\d"]), mended.as_str());
    }

    #[test]
    fn fills_in_variables_that_came_later() {
        let value = |name: &str| (name == "NVM_HOME").then(|| r"C:\nvm".to_owned());
        assert_eq!(windows::filled(r"C:\a;%NVM_HOME%;%NVM_HOME%\x;%GONE%\b;100%", value), r"C:\a;C:\nvm;C:\nvm\x;%GONE%\b;100%");
    }

    /// The app was started before Git was installed, so its own PATH doesn't have it.
    #[test]
    fn finds_what_was_installed_after_the_start() {
        const LATE: &str = "AGENT_ROOM_TEST_STARTED_EARLY";
        if std::env::var_os(LATE).is_some() {
            assert!(on_path("git").is_some(), "{:?}", path());
            // What this app starts finds it too.
            assert!(Command::new("cmd.exe").args(["/d", "/c", "git --version"]).output().unwrap().status.success());
            return;
        }
        let system = std::env::var("SystemRoot").unwrap();
        let test = Command::new(std::env::current_exe().unwrap()).args(["--exact", "find::tests::finds_what_was_installed_after_the_start"]).env(LATE, "1").env("PATH", format!(r"{system}\System32;{system}")).output().unwrap();
        let said = String::from_utf8_lossy(&test.stdout);
        assert!(test.status.success() && said.contains("1 passed"), "{said}");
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
