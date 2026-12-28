//! Runs commands and Git. Mirrors `electron/services/terminalService.ts` and `gitService.ts`.

use crate::links::{is_link, is_linked, is_there, link_packages};
use crate::trouble::{Outcome, Trouble, fail, pattern};
use agent_room_agents::Cancel;
use agent_room_agents::find::on_path;
use agent_room_agents::process::{self, Heard, Input, Limits, Start};
use agent_room_core::model::BranchMode;
use agent_room_core::rooms::now_ms;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::ops::Range;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

/// How much of a command's output is kept.
const KEPT: usize = 100_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pipe {
    Output,
    Errors,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ran {
    pub run_id: String,
    pub command: String,
    /// None when it was ended before it was done.
    pub exit_code: Option<i32>,
    pub output: String,
    pub errors: String,
    pub duration_ms: f64,
    pub killed: bool,
}

impl Ran {
    pub fn passed(&self) -> bool {
        self.exit_code == Some(0) && !self.killed
    }

    /// Everything it wrote.
    pub fn all(&self) -> String {
        format!("{}\n{}", self.output, self.errors).trim().to_owned()
    }

    pub fn exit(&self) -> String {
        self.exit_code.map_or("null".into(), |code| code.to_string())
    }
}

/// Collects bytes and gives them out as text, never half a character.
#[derive(Default)]
struct Text {
    rest: Vec<u8>,
    all: String,
}

impl Text {
    fn add(&mut self, piece: &[u8]) -> String {
        self.rest.extend_from_slice(piece);
        let end = match std::str::from_utf8(&self.rest) {
            Err(error) if error.error_len().is_none() => error.valid_up_to(),
            _ => self.rest.len(),
        };
        let text = String::from_utf8_lossy(&self.rest[..end]).into_owned();
        self.rest.drain(..end);
        self.all.push_str(&text);
        if self.all.len() > KEPT * 2 {
            let mut cut = self.all.len() - KEPT;
            while !self.all.is_char_boundary(cut) {
                cut += 1;
            }
            self.all.drain(..cut);
        }
        text
    }
}

/// A program that comes with Windows, by its full path, so that one with the same name in the project is never started.
fn system_program(path: &str) -> PathBuf {
    std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from).join("System32").join(path)
}

/// PowerShell 7, where someone installed it.
fn powershell_7() -> Option<&'static Path> {
    static FOUND: OnceLock<Option<PathBuf>> = OnceLock::new();
    let usual = || Some(PathBuf::from(std::env::var_os("ProgramFiles")?).join(r"PowerShell\7\pwsh.exe")).filter(|p| p.is_file());
    FOUND.get_or_init(|| on_path("pwsh").or_else(usual)).as_deref()
}

/// Text in other languages arrives as it was written. Windows PowerShell blocks every script by default, npm's own
/// launcher included, so for this command it allows the ones on this PC. A policy someone chose stays as it is.
const SETUP: &str = concat!(
    "try { [Console]::OutputEncoding = $OutputEncoding = [Text.UTF8Encoding]::new($false); ",
    "if ((Get-ExecutionPolicy) -eq 'Restricted') { Set-ExecutionPolicy RemoteSigned -Scope Process -Force } } catch { }\n",
);

/// PowerShell says 1 for every command that failed. This passes on the number that the program itself gave.
const ENDING: &str = "\nif (!$?) { if ($LASTEXITCODE) { exit $LASTEXITCODE }; exit 1 }";

/// Windows PowerShell can't read && and ||. The Command Prompt can, so it runs lines that hold nothing only PowerShell knows.
fn for_command_prompt(command: &str) -> bool {
    pattern!(QUOTED, r#""[^"]*""#);
    pattern!(CMDLET, r"(?i)(^|[&|]\s*)(add|clear|convert\w*|copy|foreach|format|get|invoke|join|measure|move|new|out|remove|rename|resolve|select|set|sort|start|stop|tee|test|where|write)-[a-z]+\b");
    let bare = QUOTED.replace_all(command, "\"\"");
    (bare.contains("&&") || bare.contains("||")) && !command.contains(['$', '`', '\'', '{', '}', '@', ';', '\n']) && !CMDLET.is_match(&bare)
}

pub(crate) fn shell(command: &str) -> (PathBuf, Vec<String>) {
    let with = |options: &[&str], line: String| options.iter().map(|o| (*o).to_owned()).chain([line]).collect();
    if !cfg!(windows) {
        return ("/bin/sh".into(), with(&["-c"], command.into()));
    }
    let newer = powershell_7();
    if newer.is_none() && for_command_prompt(command) {
        return (system_program("cmd.exe"), with(&["/d", "/s", "/c"], format!("\"chcp 65001>nul & {command}\"")));
    }
    let program = newer.map_or_else(|| system_program(r"WindowsPowerShell\v1.0\powershell.exe"), Path::to_path_buf);
    (program, with(&["-NoProfile", "-NonInteractive", "-Command"], format!("{SETUP}{command}{ENDING}")))
}

/// Agents are told which shell runs their commands, because PowerShell and sh differ.
pub fn shell_name() -> &'static str {
    match (cfg!(windows), powershell_7().is_some()) {
        (false, _) => "sh",
        (true, true) => "PowerShell 7",
        (true, false) => "Windows PowerShell 5.1",
    }
}

/// Runs one command in a folder and waits for it. Stopping or the time limit ends it with everything it started.
pub fn run_command(command: &str, folder: &str, limit: Duration, cancel: &Cancel, hear: &dyn Fn(Pipe, String)) -> Outcome<Ran> {
    if cancel.is_set() {
        return Err(Trouble::Stopped);
    }
    let (program, args) = shell(command);
    let started = now_ms();
    let (output, errors) = (RefCell::new(Text::default()), RefCell::new(Text::default()));
    let mut on_error = |piece: &[u8]| {
        let text = errors.borrow_mut().add(piece);
        hear(Pipe::Errors, text);
    };
    let start = Start { program: &program, args: &args, cwd: Some(folder), input: vec![], more_input: false, env: &[], errors: Some(&mut on_error) };
    let ended = process::run(start, &Limits { total: limit, silent: limit, linger: limit }, cancel, |piece| {
        let text = output.borrow_mut().add(piece);
        hear(Pipe::Output, text);
        Heard { answered: false, then: Input::Keep }
    });
    let ran = Ran { command: command.into(), duration_ms: now_ms() - started, output: output.into_inner().all, errors: errors.into_inner().all, ..Default::default() };
    Ok(match ended {
        Ok(ended) => {
            let killed = ended.timed_out || cancel.is_set();
            Ran { exit_code: ended.code.filter(|_| !killed), killed, ..ran }
        }
        Err(error) => Ran { exit_code: Some(1), errors: format!("{}\n{error}", ran.errors), ..ran },
    })
}

/// What a folder needs before each agent can have its own copy of the project.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Needs {
    /// Git itself isn't on this PC.
    Program,
    /// It has a Git history that Git refuses to read, such as one that belongs to another user of the PC.
    Access,
    /// It isn't in Git yet.
    Git,
    /// It is, but without a commit.
    Commit,
    /// It is on no branch that work could go onto.
    Branch,
    /// It has other projects in it as submodules, and a copy would be without their files.
    Modules,
    /// Copies start from the last commit, so they would be without what has changed since.
    Saving,
}

impl Needs {
    /// Why agents work one at a time.
    pub fn why(self) -> &'static str {
        match self {
            Needs::Program => "Git isn’t installed on this PC, and side by side each agent needs its own copy of the project",
            Needs::Access => "Git can’t read this folder, although it has a Git history",
            Needs::Git => "the folder isn’t in Git yet, and side by side each agent needs its own copy of the project",
            Needs::Commit => "nothing in the folder is committed yet, and side by side each agent needs its own copy of the project",
            Needs::Branch => "the folder isn’t on a Git branch, so work from several copies has no place to go",
            Needs::Modules => "the project has other projects in it as Git submodules, and each agent’s own copy would be without their files",
            Needs::Saving => "the project has changes that aren’t committed, and each agent’s own copy would be without them",
        }
    }

    /// The same without what copies are for.
    pub fn short(self) -> &'static str {
        self.why().split_once(", and side by side").map_or(self.why(), |(why, _)| why)
    }

    /// The button in the workstream's settings that takes care of it.
    pub fn button(self) -> Option<&'static str> {
        match self {
            Needs::Git => Some("Set up Git here"),
            Needs::Commit => Some("Make the first commit"),
            Needs::Saving => Some("Commit the changes"),
            Needs::Program | Needs::Access | Needs::Branch | Needs::Modules => None,
        }
    }
}

/// What Git says about a folder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitInfo {
    pub repo: bool,
    /// Why Git says nothing about the folder, when it isn't that there is no repository.
    pub silent: Option<Needs>,
    pub branch: Option<String>,
    pub origin: Option<String>,
    pub dirty: bool,
    pub commits: bool,
    /// The folder is only a part of its repository.
    pub part: bool,
    /// The repository has submodules.
    pub modules: bool,
}

impl GitInfo {
    /// There is something to branch from.
    pub fn committed(&self) -> bool {
        self.repo && self.commits
    }

    /// Working at once needs a copy of the project for each agent, and a Git branch to merge them into.
    pub fn together(&self, branch: &BranchMode) -> bool {
        self.committed() && (*branch != BranchMode::Current || self.branch.is_some())
    }

    /// What is missing before the orchestrator can let agents work side by side. With a check, tasks work in copies anyway.
    /// `apart` says that agents worked in copies before. Then what they made is in the commits, and other changes in the
    /// folder are the user's own.
    pub fn needs(&self, branch: &BranchMode, checked: bool, apart: bool) -> Option<Needs> {
        Some(match () {
            () if !self.repo => self.silent.unwrap_or(Needs::Git),
            () if !self.commits => Needs::Commit,
            () if !self.together(branch) => Needs::Branch,
            () if self.modules && !checked => Needs::Modules,
            () if self.dirty && !checked && !apart => Needs::Saving,
            () => return None,
        })
    }
}

struct Said {
    code: i32,
    output: String,
    errors: String,
}

/// Folders a project installs into and Git ignores. A task's copy links to the real ones, so its check can run without
/// installing everything again.
const DEPENDENCIES: [&str; 3] = ["node_modules", ".venv", "venv"];
/// For what the app does by itself with a task's copy. The project's hooks are for what people do, and an agent can write
/// one: where the project keeps its hooks in a folder of its own, Git would start it here without anyone being asked.
const NO_HOOKS: [&str; 2] = ["-c", "core.hooksPath=/dev/null"];
/// Used only when the repository has no name and email of its own.
const FALLBACK_IDENTITY: [&str; 4] = ["-c", "user.name=AI Agent Room", "-c", "user.email=agent-room@localhost"];

/// Runs git directly, never through a shell, so names and paths are never read as commands.
fn git_for(folder: &str, args: &[&str], limit: Duration, cancel: &Cancel) -> Said {
    git_fed(folder, args, within(limit), cancel, vec![], &[])
}

fn within(limit: Duration) -> Limits {
    Limits { total: limit, silent: limit, linger: limit }
}

/// The same with something for it to read, and with more of its settings.
fn git_fed(folder: &str, args: &[&str], limits: Limits, cancel: &Cancel, input: Vec<u8>, more: &[(&str, &str)]) -> Said {
    let mut output = Vec::new();
    let said = git_heard(folder, args, limits, cancel, input, more, |piece| output.extend_from_slice(piece));
    Said { output: String::from_utf8_lossy(&output).into_owned(), ..said }
}

/// The same for an answer that is too large to keep. `hear` gets it piece by piece.
fn git_heard(folder: &str, args: &[&str], limits: Limits, cancel: &Cancel, input: Vec<u8>, more: &[(&str, &str)], mut hear: impl FnMut(&[u8])) -> Said {
    let Some(program) = on_path("git") else { return Said { code: 1, output: String::new(), errors: "Git is not installed on this computer.".into() } };
    // Copies are deep inside the app's own folder. Without this, Windows leaves out files whose whole path is too long.
    let long: &[&str] = if cfg!(windows) { &["-c", "core.longpaths=true"] } else { &[] };
    let args: Vec<String> = long.iter().chain(args).map(|a| (*a).to_owned()).collect();
    // Git can't ask for a password here. Without this it would wait for an answer that never comes.
    let env = [&[("GIT_TERMINAL_PROMPT", "0"), ("LC_ALL", "C"), process::ONLY_INSTALLED][..], more].concat();
    let start = Start { program: &program, args: &args, cwd: Some(folder), input, more_input: false, env: &env, errors: None };
    match process::run(start, &limits, cancel, |piece| {
        hear(piece);
        Heard { answered: false, then: Input::Keep }
    }) {
        Ok(ended) => {
            let errors = if ended.timed_out { "Git took too long.".into() } else { ended.errors };
            Said { code: ended.code.filter(|_| !ended.timed_out).unwrap_or(1), output: String::new(), errors }
        }
        Err(error) => Said { code: 1, output: String::new(), errors: error.to_string() },
    }
}

fn git(folder: &str, args: &[&str]) -> Said {
    git_for(folder, args, Duration::from_secs(60), &Cancel::new())
}

fn last_lines(said: &Said) -> String {
    let text = if said.errors.trim().is_empty() { &said.output } else { &said.errors };
    let lines: Vec<&str> = text.trim().lines().collect();
    lines[lines.len().saturating_sub(3)..].join(" ")
}

/// The names in an answer that Git gave with -z.
fn names(said: &Said) -> impl Iterator<Item = &str> {
    said.output.split('\0').filter(|name| !name.is_empty())
}

fn must(what: &str, said: Said) -> Outcome<()> {
    if said.code == 0 { Ok(()) } else { fail(format!("{what}: {}", last_lines(&said))) }
}

/// The commit a folder is on.
pub fn head(folder: &str) -> Option<String> {
    Some(git(folder, &["rev-parse", "HEAD"])).filter(|said| said.code == 0).map(|said| said.output.trim().to_owned())
}

/// Whether the folder has commits that the branch `base` doesn't have, as far as this PC knows.
pub fn ahead(folder: &str, base: &str) -> bool {
    let counts = [format!("refs/remotes/origin/{base}..HEAD"), format!("refs/heads/{base}..HEAD")].map(|range| git(folder, &["rev-list", "--count", &range]));
    counts.iter().find(|said| said.code == 0).is_none_or(|said| said.output.trim() != "0")
}

/// The files with something new for GitHub in the commits of a folder's branch. Commits count when no branch of GitHub that
/// this PC knows has them, also when a later one takes the file away again.
pub fn new_commits(folder: &str) -> Outcome<Vec<String>> {
    let said = git(folder, &["log", "--format=", "--name-only", "--diff-filter=ACMRT", "-z", "HEAD", "--not", "--remotes=origin"]);
    let names = said.output.split('\0').map(|name| name.trim_matches(['\r', '\n'])).filter(|name| !name.is_empty()).map(str::to_owned).collect();
    must("Could not look through the commits", said)?;
    Ok(names)
}

/// The same, with everything that changed in the folder and isn't committed yet.
pub fn new_there(folder: &str) -> Outcome<Vec<String>> {
    let now = git(folder, &["status", "--porcelain", "-z", "--untracked-files=all"]);
    let mut names = new_commits(folder)?;
    let mut lines = now.output.split('\0');
    while let Some(line) = lines.next() {
        let (Some(state), Some(name)) = (line.get(..2), line.get(3..)) else { continue };
        if state.contains(['?', 'A', 'M', 'R', 'C', 'T']) {
            names.push(name.to_owned());
        }
        // The name it had before comes as a line of its own.
        if state.contains(['R', 'C']) {
            lines.next();
        }
    }
    must("Could not look through the changes", now)?;
    Ok(names)
}

/// What isn't committed in a folder, to see whether commands changed the project. A log is no change. Nothing without Git.
pub(crate) fn state_of(folder: &str) -> Option<Vec<(String, Option<(u64, std::time::SystemTime)>)>> {
    let (top, _) = project(folder)?;
    let now = Some(git(folder, &["status", "--porcelain", "-z", "--untracked-files=all"])).filter(|said| said.code == 0)?;
    let at = |name: &str| fs::metadata(top.join(name)).ok().and_then(|file| Some((file.len(), file.modified().ok()?)));
    let changed = names(&now).filter(|line| line.get(3..).is_some_and(|name| !name.ends_with(".log"))).map(|line| (line.to_owned(), at(&line[3..])));
    Some(std::iter::once((head(folder).unwrap_or_default(), None)).chain(changed).collect())
}

/// Whether Git finds a repository for a folder and may read it.
pub fn is_readable(folder: &str) -> bool {
    git(folder, &["rev-parse", "--show-toplevel"]).code == 0
}

/// The project a folder belongs to: its own folder, and where the folder is inside it. A folder that the project around it
/// ignores belongs to none. Git says nothing about what changes there, and no copy of the project would have it.
fn project(folder: &str) -> Option<(PathBuf, PathBuf)> {
    let said = git(folder, &["rev-parse", "--show-toplevel", "--show-prefix"]);
    if said.code != 0 {
        return None;
    }
    let mut lines = said.output.lines().map(|line| Path::new(line).components().collect::<PathBuf>());
    let (top, inside) = (lines.next()?, lines.next().unwrap_or_default());
    let ignored = !inside.as_os_str().is_empty() && git(folder, &["check-ignore", "--quiet", "."]).code == 0;
    (!ignored).then_some((top, inside))
}

/// The submodules of a repository.
fn modules(top: &Path) -> Vec<String> {
    if !top.join(".gitmodules").exists() {
        return vec![];
    }
    links_to_projects(&top.display().to_string())
}

/// What a repository has only a commit of: its submodules, and projects that were recorded as if they were some.
fn links_to_projects(top: &str) -> Vec<String> {
    let said = git(top, &["ls-files", "--stage", "-z"]);
    names(&said).filter(|line| line.starts_with("160000 ")).filter_map(|line| Some(line.split_once('\t')?.1.to_owned())).collect()
}

pub fn git_info(folder: &str) -> GitInfo {
    if folder.is_empty() || !Path::new(folder).exists() {
        return GitInfo::default();
    }
    let Some((top, inside)) = project(folder) else {
        let silent = if on_path("git").is_none() {
            Some(Needs::Program)
        } else {
            (!is_readable(folder) && Path::new(folder).ancestors().any(has_history)).then_some(Needs::Access)
        };
        return GitInfo { silent, ..GitInfo::default() };
    };
    let answer = |args: &[&str]| Some(git(folder, args)).filter(|said| said.code == 0).map(|said| said.output.trim().to_owned());
    GitInfo {
        repo: true,
        silent: None,
        branch: answer(&["symbolic-ref", "--quiet", "--short", "HEAD"]),
        origin: answer(&["remote", "get-url", "origin"]),
        dirty: answer(&["status", "--porcelain", "--untracked-files=normal"]).is_some_and(|text| !text.is_empty()),
        commits: answer(&["rev-parse", "--verify", "--quiet", "HEAD"]).is_some(),
        part: !inside.as_os_str().is_empty(),
        modules: !modules(&top).is_empty(),
    }
}

/// Makes a new branch from where the folder is, and works on it. Changes not yet committed come along.
pub fn start_branch(folder: &str, name: &str) -> Outcome<()> {
    if has_branch(folder, name) {
        return fail(format!("A branch named {name} already exists. Choose another name."));
    }
    must("Could not make the branch", git(folder, &["switch", "-c", name]))
}

pub fn switch_to(folder: &str, name: &str) -> Outcome<()> {
    must(&format!("Could not switch to {name}"), git(folder, &["switch", name]))
}

/// Publishes the branch to GitHub, or wherever origin points. The user's own way to sign in comes first. Where Git has none
/// for GitHub, it signs in the way `settings` say, as GitHub's program does. Only then may a window ask for it.
pub fn push(folder: &str, name: &str, settings: &[String], cancel: &Cancel) -> Outcome<()> {
    let push = |settings: &[String]| {
        let args: Vec<&str> = settings.iter().flat_map(|one| ["-c", one]).chain(["push", "--set-upstream", "origin", name]).collect();
        git_for(folder, &args, Duration::from_secs(180), cancel)
    };
    let refused = |said: &Said| said.code != 0 && !cancel.is_set() && NOT_SIGNED_IN.iter().any(|words| said.errors.contains(words));
    let quiet = ["credential.interactive=false".to_owned()];
    let mut said = push(&quiet);
    if refused(&said) && !settings.is_empty() && origin(folder).is_some_and(|url| url.starts_with("https://") && crate::github::repo_in(&url).is_some()) {
        said = push(&[settings, &quiet].concat());
    }
    if refused(&said) {
        let last = push(&[]);
        // That a sign-in may not change workflow files says more than that there is no other one.
        if last.code == 0 || !said.errors.contains(NO_WORKFLOWS) {
            said = last;
        }
    }
    if cancel.is_set() { Err(Trouble::Stopped) } else { must("Could not push to GitHub", said) }
}

fn with_identity(folder: &str, args: &[&str]) -> Said {
    with_identity_for(folder, args, Duration::from_secs(60))
}

fn with_identity_for(folder: &str, args: &[&str], limit: Duration) -> Said {
    let email = git(folder, &["config", "user.email"]);
    let own = email.code == 0 && !email.output.trim().is_empty();
    let args: Vec<&str> = if own { args.to_vec() } else { [&FALLBACK_IDENTITY, args].concat() };
    git_for(folder, &args, limit, &Cancel::new())
}

/// Where a folder is inside its repository. Empty for the repository's own folder.
pub(crate) fn inside(folder: &str) -> PathBuf {
    project(folder).map(|(_, inside)| inside).unwrap_or_default()
}

/// What Git ignores in a folder. Folders end with a slash, and what is in them isn't named.
pub(crate) fn ignored(folder: &str) -> Vec<String> {
    let said = git_for(folder, &["ls-files", "--others", "--ignored", "--exclude-standard", "--directory", "-z"], WHOLE, &Cancel::new());
    let mut all: Vec<String> = Vec::new();
    let mut within: Option<&str> = None;
    for name in names(&said) {
        // A folder with a .gitignore of its own is named once more with everything in it.
        if within.is_none_or(|folder| !name.starts_with(folder)) {
            within = Some(name).filter(|name| name.ends_with('/'));
            all.push(name.to_owned());
        }
    }
    all
}

/// The folder of installed packages that this name is, or that it is in.
fn packages_in(name: &str) -> Option<&str> {
    let mut end = 0;
    for part in name.split('/') {
        end += part.len();
        if DEPENDENCIES.contains(&part) {
            return Some(&name[..end]);
        }
        end += 1;
    }
    None
}

/// Links a copy to the packages that are installed anywhere in the project. Only to folders Git ignores, so a link is never
/// committed. Without a link, the check runs without it.
fn link_dependencies(folder: &str, inside: &Path, dir: &Path) {
    let depth = inside.components().filter(|part| matches!(part, Component::Normal(_))).count();
    let top = Path::new(folder).ancestors().nth(depth).unwrap_or(Path::new(folder));
    for name in ignored(&top.display().to_string()).iter().map(|name| name.trim_end_matches('/')).filter(|name| packages_in(name) == Some(name)) {
        let (real, link) = (top.join(name), dir.join(name));
        if real.is_dir() && !is_there(&link) && link.parent().is_some_and(Path::is_dir) {
            let _ = link_packages(&real, &link, top, dir);
        }
    }
}

pub fn has_branch(folder: &str, name: &str) -> bool {
    git(folder, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{name}")]).code == 0
}

/// A separate copy of the project on its own branch, made from the latest commit of `target`, the branch that the work goes
/// into. The folder itself can be on another one meanwhile. A branch that is still there holds the task's unfinished work,
/// so the copy goes on from it. Returns the folder to work in, and whether it did that.
pub fn add_copy(folder: &str, dir: &Path, branch: &str, target: &str, cancel: &Cancel) -> Outcome<(PathBuf, bool)> {
    fs::create_dir_all(dir.parent().unwrap_or(dir))?;
    // Somebody may have deleted a copy. Git would still take its branch for one that is in use.
    forget_copies(folder, dir.parent().unwrap_or(dir));
    let place = dir.display().to_string();
    let resumed = has_branch(folder, branch);
    let target = format!("refs/heads/{target}");
    let from: &[&str] = if resumed { &["worktree", "add", &place, branch] } else { &["worktree", "add", "--no-track", "-b", branch, &place, &target] };
    // A large project takes its time.
    let said = git_for(folder, &[&NO_HOOKS, from].concat(), WHOLE, cancel);
    if said.code != 0 {
        // With only a part of the files in it, the copy would look as if somebody had deleted the others.
        remove_copy(folder, dir, branch, resumed);
        return Err(if cancel.is_set() { Trouble::Stopped } else { Trouble::Message(format!("Could not make a copy for the task: {}", last_lines(&said))) });
    }
    let inside = inside(folder);
    // Joining the parts one by one adds no separator at the end when there are none.
    let work = inside.components().fold(dir.to_path_buf(), |at, part| at.join(part));
    fs::create_dir_all(&work)?;
    link_dependencies(folder, &inside, dir);
    Ok((work, resumed))
}

/// What is in a folder and isn't in a task's copy: what Git ignores, with a slash after folders, and submodules.
pub fn left_behind(folder: &str) -> Vec<String> {
    let linked = |name: &str| packages_in(name.trim_end_matches('/')).is_some();
    let modules = project(folder).map(|(top, _)| modules(&top)).unwrap_or_default();
    ignored(folder).into_iter().filter(|name| !linked(name)).chain(modules.into_iter().map(|name| format!("{name}/{SUBMODULE}"))).collect()
}

/// Stands after a submodule among what a copy is without.
pub(crate) const SUBMODULE: &str = " (a submodule)";

/// Whether a merge was begun in a folder and is not finished.
pub fn is_merging(folder: &str) -> bool {
    git(folder, &["rev-parse", "--verify", "--quiet", "MERGE_HEAD"]).code == 0
}

/// The commit a branch is at.
pub fn commit_of(folder: &str, branch: &str) -> Option<String> {
    Some(git(folder, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")])).filter(|said| said.code == 0).map(|said| said.output.trim().to_owned())
}

/// Takes a task's copy back to its last commit, such as after a check wrote into its files. An open merge is called off.
/// Files that Git doesn't know stay, and so do the links to installed packages.
pub fn back_to_commit(copy: &str) {
    git(copy, &["reset", "--quiet", "--hard", "HEAD"]);
}

/// Those of these files that still have the marks of both versions in them.
pub fn with_marks(folder: &str, files: &[String]) -> Vec<String> {
    let marked = |file: &&String| fs::read(Path::new(folder).join(file)).is_ok_and(|bytes| has_marks(&String::from_utf8_lossy(&bytes)));
    files.iter().filter(marked).cloned().collect()
}

fn has_marks(text: &str) -> bool {
    ["<<<<<<< ", ">>>>>>> "].iter().all(|mark| text.lines().any(|line| line.starts_with(mark)))
}

/// Files with the marks of both versions in them, after an agent brought `target` into its copy by itself. It may have
/// recorded or committed them as they were.
pub fn unsettled(dir: &Path, target: &str) -> Vec<String> {
    let place = dir.display().to_string();
    let target = format!("refs/heads/{target}");
    let list = |args: &[&str]| names(&git(&place, args)).map(str::to_owned).collect::<Vec<_>>();
    let mut files = list(&["diff", "--name-only", "--diff-filter=U", "-z"]);
    if is_merging(&place) || !git(&place, &["rev-list", "--merges", "--max-count=1", &format!("{target}..HEAD")]).output.trim().is_empty() {
        files.extend(list(&["diff", "--name-only", "-z", &target, "--"]));
        files.sort();
        files.dedup();
    }
    // A file that shows such marks to its readers has them in the project too.
    with_marks(&place, &files).into_iter().filter(|file| !text_in(&place, &target, file).is_some_and(|text| has_marks(&text))).collect()
}

/// What the commits say that an open merge brings into these files, the latest first.
pub fn brought_in(folder: &str, files: &[String]) -> Vec<String> {
    let args = ["log", "--no-merges", "--max-count=8", "--format=%s", "HEAD..MERGE_HEAD", "--"];
    let names: Vec<String> = files.iter().map(|file| format!(":(literal){file}")).collect();
    git(folder, &args.into_iter().chain(names.iter().map(String::as_str)).collect::<Vec<_>>()).output.lines().map(str::to_owned).collect()
}

/// A file of a commit, as it would be in the folder. None when it isn’t there, or isn’t text.
pub fn text_in(folder: &str, commit: &str, file: &str) -> Option<String> {
    Some(git(folder, &["cat-file", "--filters", &format!("{commit}:./{file}")])).filter(|said| said.code == 0 && !said.output.contains(char::REPLACEMENT_CHARACTER)).map(|said| said.output)
}

/// Whether a link on the way takes a name in a copy to somewhere else. What is there belongs to somebody else.
pub(crate) fn leads_away(dir: &Path, name: &str) -> bool {
    Path::new(name).ancestors().any(|part| !part.as_os_str().is_empty() && is_link(&dir.join(part)))
}

/// Submodules with something in them that a commit of the project around them can't have: changes that aren't committed
/// there and, for `commits`, commits that are nowhere else.
pub fn changed_inside(dir: &Path, commits: bool) -> Vec<String> {
    let changed = |name: &String| {
        let own = dir.join(name);
        if !has_history(&own) || leads_away(dir, name) {
            return false;
        }
        let place = own.display().to_string();
        !git(&place, &["status", "--porcelain"]).output.trim().is_empty() || commits && !matches!(git(&place, &["rev-list", "--count", "HEAD", "--not", "--remotes"]).output.trim(), "" | "0")
    };
    links_to_projects(&dir.display().to_string()).into_iter().filter(changed).collect()
}

/// Projects that an agent made or fetched inside its copy, such as with git init. Git would record only the latest commit of
/// such a project and none of its files, or nothing would go in at all. So it gives up its own history here and becomes an
/// ordinary folder. Returns their names.
pub fn take_in_projects(dir: &Path) -> Vec<String> {
    let place = dir.display().to_string();
    let mut all: Vec<String> = Vec::new();
    // The files of a submodule that were copied from the project's folder say where their history is from there. From here
    // that leads nowhere, and Git would refuse to record anything.
    for name in links_to_projects(&place).iter().filter(|name| !leads_away(dir, name)) {
        let own = dir.join(name).join(".git");
        if fs::read_to_string(&own).is_ok_and(|text| text.strip_prefix("gitdir:").is_some_and(|at| !dir.join(name).join(at.trim()).exists())) {
            let _ = fs::remove_file(&own);
        }
    }
    // One can have others in it. They show once the one around them is no project any more.
    for _ in 0..10 {
        let said = git_for(&place, &["ls-files", "--others", "--exclude-standard", "-z"], WHOLE, &Cancel::new());
        let new = names(&said).filter_map(|name| name.strip_suffix('/')).map(str::to_owned);
        // The agent may have recorded it already. The files of a real submodule aren't in a copy.
        let recorded = links_to_projects(&place).into_iter().filter(|name| dir.join(name).join(".git").is_dir());
        let mut some = false;
        // Only what is in the copy itself. Through a link, this would take away the history of somebody's real project.
        for name in new.chain(recorded).filter(|name| !leads_away(dir, name)).collect::<Vec<_>>() {
            let own = dir.join(&name).join(".git");
            if if own.is_dir() && !is_link(&own) { fs::remove_dir_all(&own) } else { fs::remove_file(&own) }.is_ok() {
                git(&place, &["rm", "--cached", "--force", "--quiet", "--ignore-unmatch", "--", &format!(":(top,literal){name}")]);
                all.push(name);
                some = true;
            }
        }
        if !some {
            break;
        }
    }
    all
}

/// Brings a copy back to its task's branch, with everything in it, when the agent went on to another one or back to an
/// earlier commit. Only what is on the task's branch goes in. False when both have work that doesn't fit together: only the
/// agent can say how it does. With `anyhow`, what it had last wins, and the rest stays in the history.
pub fn stay_on_branch(folder: &str, dir: &Path, branch: &str, target: Option<&str>, message: &str, anyhow: bool) -> Outcome<bool> {
    let place = dir.display().to_string();
    if branch_of(&place).as_deref() == Some(branch) {
        return Ok(true);
    }
    let own = format!("refs/heads/{branch}");
    let works = |args: &[&str]| with_identity(&place, &[&NO_HOOKS[..], args].concat()).code == 0;
    let take = || works(&["checkout", "--quiet", "-B", branch]);
    if !has_branch(&place, branch) || works(&["merge-base", "--is-ancestor", &own, "HEAD"]) {
        return Ok(take());
    }
    // It may only have looked at something there. What it changed since then comes along, when that fits.
    let made = git(&place, &["rev-list", "--count", "HEAD", "--not", &own].into_iter().chain(target).chain(["--remotes"]).collect::<Vec<_>>());
    if made.output.trim() == "0" && works(&["switch", "--quiet", branch]) {
        return Ok(true);
    }
    commit_all(folder, dir, message, None)?;
    let ways: &[&[&str]] = if anyhow { &[&[], &["-X", "ours"], &["-s", "ours"]] } else { &[&[]] };
    for way in ways {
        if works(&[&["merge", "--quiet", "--no-edit", "--no-verify"], *way, &[&own]].concat()) {
            return Ok(take());
        }
        git(&place, &["merge", "--abort"]);
    }
    Ok(false)
}

/// Commits everything the agent changed in its copy. False when the task has changed nothing. The agent may have committed
/// some of it by itself, so commits that `target`, a branch or a commit, doesn't have count too.
pub fn commit_all(folder: &str, dir: &Path, message: &str, target: Option<&str>) -> Outcome<bool> {
    let place = dir.display().to_string();
    if dir != Path::new(folder) {
        take_in_projects(dir);
    }
    must("Could not record the changes", git_for(&place, &["add", "--all"], WHOLE, &Cancel::new()))?;
    if dir != Path::new(folder) {
        let away: Vec<String> = links_to_projects(&place).into_iter().filter(|name| leads_away(dir, name)).map(|name| format!(":(top,literal){name}")).collect();
        if !away.is_empty() {
            git(&place, &["reset", "--quiet", "HEAD", "--"].into_iter().chain(away.iter().map(String::as_str)).collect::<Vec<_>>());
        }
    }
    // Git takes a link for a file, so a rule for a folder such as node_modules/ doesn't leave it out.
    let places: Vec<String> = DEPENDENCIES.iter().flat_map(|name| [format!(":(top,glob)**/{name}"), format!(":(top,glob)**/{name}/**")]).collect();
    let recorded = git(&place, &["ls-files", "--cached", "-z", "--"].into_iter().chain(places.iter().map(String::as_str)).collect::<Vec<_>>());
    let mut links: Vec<&str> = names(&recorded).filter_map(packages_in).collect();
    links.dedup();
    let links: Vec<String> = links.into_iter().filter(|name| is_linked(&dir.join(name))).map(|name| format!(":(top,literal){name}")).collect();
    if !links.is_empty() {
        let options = ["rm", "-r", "--cached", "--quiet", "--ignore-unmatch", "--"];
        git(&place, &options.into_iter().chain(links.iter().map(String::as_str)).collect::<Vec<_>>());
    }
    // A merge ends with a commit, also when the copy stays as it was.
    if !is_merging(&place) && git(&place, &["diff", "--cached", "--quiet"]).code == 0 {
        let Some(target) = target else { return Ok(false) };
        // When Git can't tell, the work may be there. Nothing may be thrown away then.
        let said = git(&place, &["rev-list", "--count", &format!("{target}..HEAD")]);
        let there = said.output.trim() != "0";
        must("Could not look through the commits", said)?;
        return Ok(there);
    }
    must("Could not commit the changes", with_identity(&place, &[&NO_HOOKS[..], &["commit", "--no-verify", "-m", message]].concat()))?;
    Ok(true)
}

/// Commits everything that changed in the user's own folder. The project's hooks run as they do for the user.
pub fn commit_here(folder: &str, message: &str) -> Outcome<()> {
    must("Could not record the changes", git(folder, &["add", "--all"]))?;
    must("Could not commit the changes", with_identity(folder, &["commit", "-m", message]))
}

/// The files that changed since the last commit.
pub fn uncommitted(folder: &str) -> usize {
    git(folder, &["status", "--porcelain"]).output.lines().count()
}

/// Where a folder's project is on the internet, when it has a place there.
pub fn origin(folder: &str) -> Option<String> {
    Some(git(folder, &["config", "--get", "remote.origin.url"])).filter(|said| said.code == 0).map(|said| said.output.trim().to_owned()).filter(|url| !url.is_empty())
}

/// Recording a whole project for the first time, or sending a part of it, can take this long.
const WHOLE: Duration = Duration::from_secs(30 * 60);
/// In the tests here all of these sizes are a thousandth, so that no test needs gigabytes.
pub const MB: u64 = if cfg!(test) { 1024 } else { 1024 * 1024 };
/// What goes to GitHub at once. It takes more, but on a slow line more wouldn't arrive in time.
pub const PART: u64 = 500 * MB;
/// GitHub takes nothing above this at once.
const AT_ONCE: u64 = 2048 * MB;

/// The project's own folder, for a folder inside it.
pub fn top(folder: &str) -> Option<String> {
    project(folder).map(|(top, _)| top.display().to_string())
}

/// The nearest folder with a Git history, from this one upwards, or this one when there is none. It names a project without
/// asking Git, so that everybody who works in one waits for the same turn.
pub fn around(folder: &str) -> String {
    let folder: PathBuf = Path::new(folder).components().collect();
    folder.ancestors().find(|at| has_history(at)).unwrap_or(&folder).display().to_string().to_lowercase()
}

/// Whether a folder has a Git history of its own, or says where it is.
pub fn has_history(folder: &Path) -> bool {
    let own = folder.join(".git");
    own.is_file() || own.join("HEAD").exists()
}

/// The branch that a project goes to GitHub with: its main one, or else the one it is on.
pub fn main_branch(folder: &str) -> Option<String> {
    ["main", "master"].into_iter().find(|name| has_branch(folder, name)).map(str::to_owned).or_else(|| git_info(folder).branch)
}

pub fn commits(folder: &str, branch: &str) -> usize {
    git(folder, &["rev-list", "--count", &format!("refs/heads/{branch}")]).output.trim().parse().unwrap_or(0)
}

/// Every file that a commit or one before it ever had, also when a later one takes it away again.
pub fn ever_there(folder: &str, commit: &str) -> Outcome<Vec<String>> {
    let said = git_for(folder, &["log", "--format=", "--name-only", "--diff-filter=ACR", "-z", commit, "--"], WHOLE, &Cancel::new());
    let names = said.output.split('\0').map(|name| name.trim_matches(['\r', '\n'])).filter(|name| !name.is_empty()).map(str::to_owned).collect();
    must("Could not look through the commits", said)?;
    Ok(names)
}

/// The files that a first commit of a folder would have. Nothing in the folder changes, also when it isn't in Git yet. A
/// project of its own inside the folder is one name that ends with a slash.
pub fn first_files(folder: &str) -> Outcome<Vec<String>> {
    let list = ["ls-files", "--cached", "--others", "--exclude-standard", "-z"];
    let said = if git_info(folder).repo {
        git_for(folder, &list, WHOLE, &Cancel::new())
    } else {
        // Git only answers for a repository, so there is an empty one elsewhere for the time of the question.
        let away = std::env::temp_dir().join(format!("agent-room-{}", uuid::Uuid::new_v4()));
        let place = away.display().to_string();
        let made = git(folder, &["init", "--quiet", "--bare", &place]);
        let said = if made.code == 0 { git_for(folder, &[&["--git-dir", &place, "--work-tree", folder][..], &list].concat(), WHOLE, &Cancel::new()) } else { made };
        let _ = fs::remove_dir_all(&away);
        said
    };
    let names = said.output.split('\0').filter(|name| !name.is_empty()).map(str::to_owned).collect();
    must("Could not look through the folder", said)?;
    Ok(names)
}

/// The files of a project that no commit has yet, without what Git ignores.
pub fn unknown_files(folder: &str) -> Outcome<Vec<String>> {
    let said = git_for(folder, &["ls-files", "--others", "--exclude-standard", "-z"], WHOLE, &Cancel::new());
    let names = said.output.split('\0').filter(|name| !name.is_empty()).map(str::to_owned).collect();
    must("Could not look through the folder", said)?;
    Ok(names)
}

/// Puts a folder in Git, when it isn't yet.
pub fn start_git(folder: &str) -> Outcome<()> {
    if git_info(folder).repo { Ok(()) } else { must("Could not start Git in the folder", git(folder, &["init", "--quiet", "--initial-branch=main"])) }
}

/// Puts a folder in Git, when it isn't yet, and says where its project is on the internet.
pub fn settle(folder: &str, url: &str) -> Outcome<()> {
    start_git(folder)?;
    if origin(folder).as_deref() == Some(url) { Ok(()) } else { must("Could not connect the folder", git(folder, &["remote", "add", "origin", url])) }
}

/// Every file in the last commit of a project.
pub fn last_files(folder: &str) -> Outcome<HashSet<String>> {
    let said = git_for(folder, &["ls-tree", "-r", "--full-tree", "--name-only", "-z", "HEAD"], WHOLE, &Cancel::new());
    let all = names(&said).map(str::to_owned).collect();
    must("Could not look through the last commit", said)?;
    Ok(all)
}

/// Whether something was begun in a folder that only its owner can finish: a merge, or taking over or back a commit.
pub fn is_unfinished(folder: &str) -> bool {
    ["MERGE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD"].iter().any(|name| git(folder, &["rev-parse", "--verify", "--quiet", name]).code == 0)
        || !git(folder, &["ls-files", "--unmerged"]).output.is_empty()
}

/// Whether .gitignore keeps a file out.
pub fn is_ignored(folder: &str, name: &str) -> bool {
    git(folder, &["check-ignore", "--quiet", "--no-index", "--", name]).code == 0
}

/// Takes files out of what the next commit gets. They stay in the folder.
pub fn leave_out(folder: &str, files: &[&str]) -> Outcome<()> {
    let names: Vec<String> = files.iter().map(|name| format!(":(top,literal){name}")).collect();
    for some in names.chunks(50) {
        let options = ["rm", "-r", "--cached", "--force", "--quiet", "--ignore-unmatch", "--"];
        must("Could not leave out files", git(folder, &options.into_iter().chain(some.iter().map(String::as_str)).collect::<Vec<_>>()))?;
    }
    Ok(())
}

/// Whether the next commit would have something new in it.
pub fn is_recorded(folder: &str) -> bool {
    git(folder, &["diff", "--cached", "--quiet"]).code != 0
}

/// Records everything in a folder for a commit, except these. Returns what is recorded.
pub fn record_first(folder: &str, without: &[&str]) -> Outcome<Vec<String>> {
    must("Could not record the files", git_for(folder, &["add", "--all"], WHOLE, &Cancel::new()))?;
    // A file that was recorded before stays recorded, whatever .gitignore says.
    leave_out(folder, without)?;
    let said = git_for(folder, &["ls-files", "--cached", "-z"], WHOLE, &Cancel::new());
    let there = said.output.split('\0').filter(|name| !name.is_empty()).map(str::to_owned).collect();
    must("Could not look through the files", said)?;
    Ok(there)
}

/// Divides files of these sizes into parts that each go to GitHub at once.
pub fn parts(sizes: impl IntoIterator<Item = u64>) -> Vec<Range<usize>> {
    let (mut parts, mut start, mut end, mut full) = (vec![], 0, 0, 0);
    for size in sizes {
        if full > 0 && full + size > PART {
            parts.push(start..end);
            (start, full) = (end, 0);
        }
        full += size;
        end += 1;
    }
    parts.push(start..end);
    parts
}

pub fn commit_first(folder: &str, message: &str) -> Outcome<()> {
    // Also a folder that is still empty gets one, so that there is something to start from. Git would tidy up after so many
    // new files, and on Windows the commit waits for that.
    let options = ["-c", "gc.auto=0", "-c", "maintenance.auto=false", "commit", "--quiet", "--allow-empty", "-m", message];
    must("Could not commit the files", with_identity_for(folder, &options, WHOLE))
}

/// Divides the only commit of a folder into several, when it is too much for GitHub at once. The last one has the same files
/// as before. The project's hooks have seen all of them by then.
pub fn divide_first(folder: &str, message: &str) -> Outcome<()> {
    let Some(whole) = head(folder).filter(|_| git(folder, &["rev-list", "--count", "HEAD"]).output.trim() == "1") else { return Ok(()) };
    let said = git_for(folder, &["ls-tree", "-r", "-l", "-z", "--full-tree", &whole], WHOLE, &Cancel::new());
    // Each is its kind, its content, its size and its name. A submodule has no size.
    let files: Vec<(&str, &str, u64, &str)> = names(&said).filter_map(|line| {
        let (about, name) = line.split_once('\t')?;
        let mut about = about.split_whitespace();
        let (mode, _, id, size) = (about.next()?, about.next()?, about.next()?, about.next()?);
        Some((mode, id, size.parse().unwrap_or(0), name))
    }).collect();
    let parts = parts(files.iter().map(|file| file.2));
    if said.code != 0 || parts.len() < 2 {
        return must("Could not look through the first version", said);
    }
    let signs = git(folder, &["config", "--type=bool", "--get", "commit.gpgsign"]).output.trim() == "true";
    // What is recorded for the next commit has to stay as it is, so this has a list of its own.
    let own = std::env::temp_dir().join(format!("agent-room-{}", uuid::Uuid::new_v4()));
    let place = own.display().to_string();
    let run = |args: &[&str], input: String| git_fed(folder, args, within(WHOLE), &Cancel::new(), input.into_bytes(), &[("GIT_INDEX_FILE", &place)]);
    let answer = |said: Said| {
        let id = said.output.trim().to_owned();
        must("Could not divide the first version", said).map(|()| id)
    };
    let divide = || {
        let mut last: Option<String> = None;
        for (at, part) in parts.iter().enumerate() {
            let tree = if at + 1 == parts.len() {
                format!("{whole}^{{tree}}")
            } else {
                // A name that isn't plain text comes along with the last part, which has everything.
                let lines = files[part.clone()].iter().filter(|file| !file.3.contains('\u{fffd}')).map(|(mode, id, _, name)| format!("{mode} {id} 0\t{name}\0")).collect();
                answer(run(&["update-index", "-z", "--index-info"], lines))?;
                answer(run(&["write-tree"], String::new()))?
            };
            let said = format!("{message} (part {} of {})", at + 1, parts.len());
            let mut args = vec!["commit-tree", &tree, "-m", &said];
            args.extend(last.iter().flat_map(|last| ["-p", last]));
            args.extend(Some("-S").filter(|_| signs));
            last = Some(answer(with_identity(folder, &args))?);
        }
        // Only when nobody has committed on top of it meanwhile.
        answer(git(folder, &["update-ref", "HEAD", &last.unwrap_or_default(), &whole])).map(drop)
    };
    let done = divide();
    let _ = fs::remove_file(&own);
    if done.is_err() && git(folder, &["update-ref", "-d", "HEAD", &whole]).code == 0 {
        forget_recorded(folder);
    }
    done
}

/// Whether anything is recorded in a folder, for a commit or since one.
pub fn has_recorded(folder: &str) -> bool {
    !git(folder, &["ls-files", "--cached", "-z"]).output.is_empty()
}

/// Records nothing any more. The files stay. What the user names in .gitignore afterwards doesn't come along next time.
pub fn forget_recorded(folder: &str) {
    git(folder, &["read-tree", "--empty"]);
}

/// Removes the lock of a Git that was ended halfway, or nothing could be recorded ever again. One that came after `since`
/// belongs to a Git that is at work.
pub fn remove_old_lock(folder: &str, since: SystemTime) -> bool {
    let said = git(folder, &["rev-parse", "--git-path", "index.lock"]);
    let lock = Path::new(folder).join(said.output.trim());
    said.code == 0 && fs::metadata(&lock).and_then(|about| about.modified()).is_ok_and(|at| at < since) && fs::remove_file(&lock).is_ok()
}

/// Whether the files of a commit are still in the folder the way they are in it, and nothing else is recorded. What the user
/// has named in .gitignore doesn't count.
pub fn is_untouched(folder: &str, commit: &str) -> bool {
    let same = |more: &[&str]| git(folder, &[&["diff", "--quiet"], more, &[commit, "--", ":/", ":(top,exclude).gitignore"]].concat()).code == 0;
    same(&[]) && same(&["--cached"])
}

/// Takes back the first commits of a folder, of which `tip` is the last, when nobody has used them for anything yet. The
/// files stay.
pub fn take_back(folder: &str, branch: &str, tip: &str) -> bool {
    let own = format!("refs/heads/{branch}");
    let all = git(folder, &["for-each-ref", "--format=%(refname)"]);
    let copies = git(folder, &["worktree", "list", "--porcelain"]).output.lines().filter(|line| line.starts_with("worktree ")).count();
    let alone = all.code == 0 && all.output.lines().all(|name| name.trim() == own) && copies == 1;
    let back = alone && git(folder, &["symbolic-ref", "--quiet", "HEAD"]).output.trim() == own && git(folder, &["update-ref", "-d", &own, tip]).code == 0;
    if back {
        forget_recorded(folder);
    }
    back
}

/// The only commit of a branch, when it has this message.
pub fn only_commit(folder: &str, branch: &str, message: &str) -> Option<String> {
    let said = git(folder, &["log", "-2", "--format=%H %s", &format!("refs/heads/{branch}"), "--"]);
    let (id, about) = said.output.trim().split_once(' ').filter(|_| said.code == 0)?;
    (about == message).then(|| id.to_owned())
}

/// Whether Git keeps so much for a folder's project that it may not go to GitHub at once.
fn is_much(folder: &str) -> bool {
    let said = git(folder, &["count-objects", "-v"]).output;
    let size = |name: &str| said.lines().find_map(|line| line.strip_prefix(name)?.trim().parse::<u64>().ok()).unwrap_or(0);
    // What another project keeps for this one isn't counted.
    (size("size:") + size("size-pack:")) * 1024 > PART || said.lines().any(|line| line.starts_with("alternate:"))
}

/// How much space a commit takes with everything before it, when that is much. `from` is what doesn't count.
pub fn weight(folder: &str, commit: &str, from: Option<&str>) -> Option<u64> {
    if !is_much(folder) {
        return None;
    }
    let without = from.map(|from| format!("^{from}"));
    let args = ["rev-list", "--objects", "--disk-usage", commit].into_iter().chain(without.as_deref());
    // An older Git doesn't know this.
    let said = git_for(folder, &args.collect::<Vec<_>>(), WHOLE, &Cancel::new());
    said.output.trim().parse().ok().filter(|_| said.code == 0)
}

/// Whether a commit went to a branch on GitHub, as far as this PC knows, or that branch is the same here and there.
pub fn all_there(folder: &str, branch: &str, commit: &str) -> bool {
    let there = format!("refs/remotes/origin/{branch}");
    let same = || Some(git(folder, &["rev-parse", "--verify", "--quiet", &there])).filter(|said| said.code == 0).map(|said| said.output.trim().to_owned()) == commit_of(folder, branch);
    git(folder, &["merge-base", "--is-ancestor", commit, &there]).code == 0 || commit_of(folder, branch).is_some() && same()
}

/// What Git keeps about a thing: the space it takes, what it is kept as a change of, and the space it needs by itself.
type Kept<'a> = (u64, Option<&'a str>, u64);

/// About how much space these things take beside what is `there` already. It can be far less when Git sends them.
fn brought<'a>(takes: &HashMap<&'a str, Kept<'a>>, things: &[&'a str], there: &mut HashSet<&'a str>) -> u64 {
    let mut all = 0;
    for id in things {
        let Some(&(size, base, alone)) = takes.get(id) else { continue };
        // Git keeps the newest state of a file whole and older ones as changes of it. Whichever goes first goes whole.
        let (mut whole, mut way, mut next) = (*id, vec![], base);
        while let Some(base) = next {
            // Two packs can each have the one as a change of the other, and that would go round for ever.
            if whole == base || way.contains(&base) {
                break;
            }
            way.push(whole);
            whole = base;
            next = takes.get(base).and_then(|kept| kept.1);
        }
        if base.is_some() {
            all += size;
        }
        if there.insert(whole) {
            // Without it, the whole is on another branch or on GitHub already.
            all += takes.get(whole).filter(|kept| kept.1.is_none()).map_or(alone, |kept| kept.0);
        }
    }
    all
}

/// How much Git sends for a commit when GitHub has the one `before` it. It stops counting when that is too much.
fn sends(folder: &str, commit: &str, before: Option<&str>) -> u64 {
    let (mut bytes, enough) = (0, Cancel::new());
    let asked = before.map_or(format!("{commit}\n"), |before| format!("{commit}\n^{before}\n"));
    git_heard(folder, &["pack-objects", "--revs", "--thin", "--delta-base-offset", "--stdout", "-q"], within(WHOLE), &enough, asked.into_bytes(), &[], |piece| {
        bytes += piece.len() as u64;
        if bytes > AT_ONCE {
            enough.cancel();
        }
    });
    bytes
}

/// A commit, with what it brings that no commit before it has.
struct Brings<'a> {
    id: &'a str,
    before: Vec<&'a str>,
    things: Vec<&'a str>,
}

/// The commits to send one after the other, up to `tip`, so that GitHub never gets too much at once. `from` is the commit
/// it has already.
pub fn steps(folder: &str, tip: &str, from: Option<&str>) -> Outcome<Vec<String>> {
    let whole = Ok(vec![tip.to_owned()]);
    if !is_much(folder) {
        return whole;
    }
    let without = from.map(|from| format!("^{from}"));
    let options = ["rev-list", "--objects", "--parents", "--in-commit-order", "--topo-order", "--reverse", tip];
    let listed = git_for(folder, &options.into_iter().chain(without.as_deref()).collect::<Vec<_>>(), WHOLE, &Cancel::new());
    let ids: String = listed.output.lines().filter_map(|line| line.split(' ').next()).flat_map(|id| [id, "\n"]).collect();
    let sizes = git_fed(folder, &["cat-file", "--buffer", "--batch-check=%(objecttype) %(objectsize:disk) %(deltabase) %(objectsize)"], within(WHOLE), &Cancel::new(), ids.into_bytes(), &[]);
    if listed.code != 0 || sizes.code != 0 {
        must("Could not look through the commits", listed)?;
        must("Could not look through the commits", sizes)?;
        return whole;
    }
    let mut takes: HashMap<&str, Kept> = HashMap::new();
    let mut commits: Vec<Brings> = vec![];
    for (line, about) in listed.output.lines().zip(sizes.output.lines()) {
        let mut words = line.split(' ');
        let id = words.next().unwrap_or_default();
        let about: Vec<&str> = about.split(' ').collect();
        if let [_, size, base, alone] = about[..] {
            takes.insert(id, (size.parse().unwrap_or(0), Some(base).filter(|base| base.bytes().any(|b| b != b'0')), alone.parse().unwrap_or(0)));
        }
        if about[0] == "commit" {
            commits.push(Brings { id, before: words.collect(), things: vec![] });
        }
        if let Some(commit) = commits.last_mut() {
            commit.things.push(id);
        }
    }
    let place: HashMap<&str, usize> = commits.iter().enumerate().map(|(at, commit)| (commit.id, at)).collect();
    // Each step has to come after the one before it, so they lie on one way through the history. This is the way with the
    // most on it. Older commits come first in the list.
    let (mut ways, mut once): (Vec<Option<(u64, Option<usize>)>>, _) = (vec![], HashSet::new());
    for commit in &commits {
        let own = brought(&takes, &commit.things, &mut once);
        let best = commit.before.iter().filter_map(|id| place.get(id)).filter_map(|&at| ways[at].map(|way| (way.0, at))).max();
        let begins = from.is_none_or(|from| commit.before.contains(&from));
        ways.push(best.map(|(size, at)| (size + own, Some(at))).or(Some((own, None)).filter(|_| begins)));
    }
    let mut way = vec![];
    let mut at = place.get(tip).copied().filter(|&at| ways[at].is_some());
    while let Some(here) = at {
        way.push(here);
        at = ways[here].and_then(|way| way.1);
    }
    way.reverse();
    let (mut steps, mut full, mut seen) = (vec![], 0, vec![false; commits.len()]);
    // What the step has so far.
    let mut here = HashSet::new();
    for (nth, &commit) in way.iter().enumerate() {
        let (mut things, mut open) = (vec![], vec![commit]);
        while let Some(at) = open.pop() {
            if std::mem::replace(&mut seen[at], true) {
                continue;
            }
            open.extend(commits[at].before.iter().filter_map(|id| place.get(id)));
            things.extend_from_slice(&commits[at].things);
        }
        let mut brings = brought(&takes, &things, &mut here);
        if full > 0 && full + brings > PART {
            steps.push(commits[way[nth - 1]].id.to_owned());
            full = 0;
            // Git may send the whole of a file again, although it was in an earlier step.
            here.clear();
            brings = brought(&takes, &things, &mut here);
        }
        // Git often sends changes of what is there already, so only what it really sends is a reason not to begin.
        if brings > AT_ONCE && sends(folder, commits[commit].id, nth.checked_sub(1).map(|before| commits[way[before]].id).or(from)) > AT_ONCE {
            let about = git(folder, &["log", "-1", "--format=“%s” (%h)", commits[commit].id]).output;
            return fail(format!("GitHub takes at most 2 GB at once, and the commit {} alone brings more. The app can’t divide what is committed already. A copy of this folder without its hidden .git folder can go there, without the history.", about.trim()));
        }
        full += brings;
    }
    steps.push(tip.to_owned());
    Ok(steps)
}

/// GitHub's answer to a sign-in that may change everything but its workflow files. The one of GitHub's program often is so.
const NO_WORKFLOWS: &str = "`workflow` scope";

/// What Git says when GitHub doesn't take its sign-in, or it has none.
const NOT_SIGNED_IN: [&str; 7] = ["Authentication failed", "could not read Username", "could not read Password", "unable to get password from user", "Repository not found", "error: 403", NO_WORKFLOWS];

/// A large project takes hours on a slow connection. Git says how far it is, so only silence ends it early.
const SENDS: Limits = Limits { total: Duration::from_secs(6 * 60 * 60), silent: Duration::from_secs(15 * 60), linger: Duration::from_secs(6 * 60 * 60) };

/// Why a project didn't get to GitHub.
pub struct Unsent {
    pub why: Trouble,
    /// It is sure that nothing arrived.
    pub nothing: bool,
}

/// Sends a project up to the commit `tip` to its new place on GitHub. GitHub's program tells Git how to sign in with the
/// account that made the place. When that isn't enough, Git's own sign-in is tried, without opening a window for it. A large
/// project goes in parts, and `told` hears which one is next and how many there are. `plan` has them for an empty place.
pub fn push_first(folder: &str, branch: &str, tip: &str, settings: &[String], plan: Option<Vec<String>>, told: &dyn Fn(usize, usize)) -> Result<(), Unsent> {
    let own = ["credential.interactive=false".to_owned()];
    let mut settings = settings;
    let run = |settings: &[String], args: &[&str], limits: Limits| git_fed(folder, &settings.iter().flat_map(|one| ["-c", one]).chain(args.iter().copied()).collect::<Vec<_>>(), limits, &Cancel::new(), vec![], &[]);
    let unknown = |said: &Said| NOT_SIGNED_IN.iter().any(|word| said.errors.contains(word));
    let place = format!("refs/heads/{branch}");
    // What this PC remembers of GitHub can be old, so GitHub is asked.
    let ask = |settings: &[String]| run(settings, &["ls-remote", "origin", &place], within(Duration::from_secs(120)));
    let mut there = ask(settings);
    if there.code != 0 && unknown(&there) {
        let again = ask(&own);
        if again.code == 0 {
            (settings, there) = (&own, again);
        }
    }
    if there.code != 0 {
        return Err(Unsent { why: refused(there).0, nothing: true });
    }
    let from = there.output.split_whitespace().next().map(str::to_owned);
    if let Some(from) = &from
        && git(folder, &["merge-base", "--is-ancestor", from, tip]).code != 0
    {
        return Err(Unsent { why: Trouble::Message(format!("The project on GitHub has something on {branch} that this folder doesn’t have. Nothing was sent.")), nothing: true });
    }
    let plan = plan.filter(|_| from.is_none()).map_or_else(|| steps(folder, tip, from.as_deref()), Ok);
    let steps = plan.map_err(|why| Unsent { why, nothing: true })?;
    for (done, step) in steps.iter().enumerate() {
        told(done + 1, steps.len());
        let what = format!("{step}:{place}");
        let push = |settings: &[String]| run(settings, &["push", "--progress", "origin", &what], SENDS);
        let said = push(settings);
        if said.code == 0 {
            continue;
        }
        if unknown(&said) && push(&own).code == 0 {
            settings = &own;
            continue;
        }
        let (why, again) = refused(said);
        if done > 0 {
            let on = if again { " Send the rest, and it goes on from there." } else { "" };
            return Err(Unsent { why: Trouble::Message(format!("{done} of {} parts arrived this time.{on} The next part didn’t arrive: {why}", steps.len())), nothing: false });
        }
        // GitHub may have it although its answer got lost.
        let now = ask(settings);
        return Err(Unsent { why, nothing: from.is_none() && now.code == 0 && now.output.trim().is_empty() });
    }
    // From here on, Git knows where the branch belongs.
    git(folder, &["config", &format!("branch.{branch}.remote"), "origin"]);
    git(folder, &["config", &format!("branch.{branch}.merge"), &place]);
    Ok(())
}

/// Why GitHub didn't take a project, in words that help, and whether the same commits can go there later.
fn refused(said: Said) -> (Trouble, bool) {
    let why = |words: &[&str]| words.iter().any(|word| said.errors.contains(word));
    let text = |text: String| Trouble::Message(text);
    if why(&["GH007", "email privacy"]) {
        return (text("GitHub refused the commits because they show your email address, which you keep private there. Allow it on GitHub under Settings, Emails, or use GitHub’s noreply address for Git. Then try again.".into()), true);
    }
    let lines = || said.errors.lines().filter_map(|line| line.strip_prefix("remote:")).map(str::trim);
    if why(&["cannot contain secrets"]) {
        let places: Vec<&str> = lines().filter_map(|line| line.strip_prefix("path:")).map(str::trim).take(3).collect();
        let place = if places.is_empty() { "the files".into() } else { places.join(", ") };
        let allow = lines().find(|line| line.starts_with("https://") && line.contains("/unblock-secret/")).map(|link| format!(" If it isn’t a real one, you can allow it there: {link}")).unwrap_or_default();
        return (text(format!("GitHub found a password or a key in {place} and refused it. Take it out of the file, and out of the commits when there are any. Then try again.{allow}")), false);
    }
    if why(&["exceeds maximum allowed size"]) {
        return (text("GitHub takes at most 2 GB at once, and this part has more. The app can’t divide what is committed already.".into()), false);
    }
    // From 50 MB on GitHub only warns, with the same number.
    if why(&["file size limit", "error: GH001"]) {
        let name = lines().find_map(|line| line.strip_prefix("error: File ")?.split_once(" is ")).map(|(name, _)| format!(", {name}")).unwrap_or_default();
        return (text(format!("The commits have a file that is larger than the 100 MB GitHub takes{name}. Take it out of them, then try again.")), false);
    }
    // How far it got is known, and so is where it wanted to go. Of a line that was written over, only the end was seen.
    let known = ["To ", "error: failed to push some refs", "Enumerating objects", "Counting objects", "Delta compression", "Compressing objects", "Writing objects", "Total ", "remote: Resolving deltas"];
    let last = |line: &'_ str| line.trim_end().rsplit('\r').next().unwrap_or_default().trim().to_owned();
    let errors = said.errors.lines().map(last).filter(|line| !known.iter().any(|known| line.starts_with(known))).collect::<Vec<_>>().join("\n");
    let said = Said { errors: if errors.trim().is_empty() { "The connection ended.".into() } else { errors }, ..said };
    (text(format!("Could not send the project to GitHub: {}", last_lines(&said))), true)
}

/// Why a branch did not go into another one.
#[derive(Debug)]
pub struct Clash {
    pub reason: String,
    /// The files that both sides changed. While there are any, the merge is open, and they have both versions in them.
    pub files: Vec<String>,
    /// Both sides changed something outside the open folder, where no agent can put it together.
    pub elsewhere: bool,
}

impl From<String> for Clash {
    fn from(reason: String) -> Self {
        Clash { reason, files: vec![], elsewhere: false }
    }
}

/// Files that a branch adds although the folder has something else at their place, which isn't in Git. Git leaves such a
/// file alone, unless it is told to ignore it. Then it would write over the only one there is.
fn in_the_way(folder: &str, branch: &str) -> Vec<String> {
    let Some(top) = top(folder) else { return vec![] };
    let said = git(&top, &["diff", "--name-only", "--diff-filter=A", "--no-renames", "-z", "HEAD", branch, "--"]);
    // Where capitals don't count, a file can be in Git under another spelling. Git looks after those itself.
    let kept = |name: &str| !git(&top, &["ls-files", "--cached", "-z", "--", &format!(":(top,literal,icase){name}")]).output.is_empty();
    let mut all: Vec<String> = Vec::new();
    for name in names(&said) {
        let path = Path::new(&top).join(name);
        let own = match fs::symlink_metadata(&path) {
            Ok(about) if about.is_dir() => {
                // Git takes the whole folder away, with everything in it that it ignores.
                all.extend(names(&git(&top, &["ls-files", "--others", "-z", "--", &format!(":(top,literal,icase){name}")])).map(str::to_owned));
                continue;
            }
            Ok(_) => {
                let here = git(&top, &["hash-object", "--", name]);
                (here.code != 0 || here.output.trim() != git(&top, &["rev-parse", "--verify", "--quiet", &format!("{branch}:{name}")]).output.trim()) && !kept(name)
            }
            Err(_) => {
                // A file can be where the branch has a folder.
                let around = name.char_indices().filter(|(_, c)| *c == '/').map(|(at, _)| &name[..at]).find(|part| Path::new(&top).join(part).is_file());
                let Some(around) = around.filter(|part| !kept(part)) else { continue };
                if !all.iter().any(|one| one == around) {
                    all.push(around.to_owned());
                }
                continue;
            }
        };
        if own {
            all.push(name.to_owned());
        }
    }
    all
}

/// Brings a branch into the folder's branch. On a clash the folder is left as it was, and the reason comes back.
pub fn merge(folder: &str, branch: &str, expected: Option<&str>, message: &str) -> Result<(), String> {
    let own = in_the_way(folder, branch);
    if !own.is_empty() {
        let (are, them) = if own.len() == 1 { ("is", "it") } else { ("are", "them") };
        let more = if own.len() > 8 { format!(" and {} more", own.len() - 8) } else { String::new() };
        return Err(format!("{}{more} {are} in the folder already, but not in Git, and would be overwritten. Move {them} out of the way first.", own.iter().take(8).cloned().collect::<Vec<_>>().join(", ")));
    }
    begin_merge(folder, branch, expected, message).map_err(|clash| {
        call_off(folder, &clash);
        clash.reason
    })
}

/// Leaves a folder as it was before a merge that clashed.
pub fn call_off(folder: &str, clash: &Clash) {
    if !clash.files.is_empty() {
        git(folder, &["merge", "--abort"]);
    }
}

/// The same, but on a clash that can be worked out in the folder the merge stays open.
pub fn begin_merge(folder: &str, branch: &str, expected: Option<&str>, message: &str) -> Result<(), Clash> {
    let now = git(folder, &["symbolic-ref", "--quiet", "--short", "HEAD"]);
    let current = if now.code == 0 { now.output.trim() } else { "" };
    if let Some(expected) = expected.filter(|e| *e != current) {
        return Err(format!("The folder is on {} now, not {expected}.", if current.is_empty() { "a detached commit" } else { current }).into());
    }
    // Someone may be in the middle of a merge of their own here. Ours can't start then, and calling it off would call off
    // theirs, with every clash they already worked out.
    if is_merging(folder) {
        return Err("Another merge is not finished in the folder. Finish it or call it off first.".to_owned().into());
    }
    // The user's hooks check commits people write. One that refuses this message would stop every task's finished work.
    let said = with_identity(folder, &[&NO_HOOKS[..], &["merge", "--no-ff", "--no-edit", "--no-verify", "-m", message, branch]].concat());
    if said.code == 0 {
        return Ok(());
    }
    let clashes = git(folder, &["diff", "--name-only", "--diff-filter=U"]).output;
    let all: Vec<&str> = clashes.lines().map(str::trim).filter(|f| !f.is_empty()).collect();
    // Git names them from the top of the project, but work goes on in the folder that is open.
    let inside: Vec<String> = git(folder, &["diff", "--name-only", "--relative", "--diff-filter=U", "-z"]).output.split('\0').filter(|f| !f.is_empty()).map(str::to_owned).collect();
    let open = !all.is_empty() && inside.len() == all.len();
    if !open {
        git(folder, &["merge", "--abort"]);
    }
    let files: Vec<&str> = all.iter().take(8).copied().collect();
    // Git lists the files it would have to write over, each after a tab, or after two spaces when they are staged.
    let own: Vec<&str> = said.errors.lines().filter(|_| said.errors.contains("overwritten by merge")).filter_map(|line| line.strip_prefix('\t').or_else(|| line.strip_prefix("  "))).map(str::trim).take(8).collect();
    let reason = if !own.is_empty() {
        format!("In the folder, {} {} changes that are not committed. Commit them or take them out of the way first.", own.join(", "), if own.len() == 1 { "has" } else { "have" })
    } else if files.is_empty() {
        last_lines(&said)
    } else {
        format!("It clashes with work that went in first, in {}.", files.join(", "))
    };
    Err(Clash { reason, elsewhere: !open && !all.is_empty(), files: if open { inside } else { vec![] } })
}

/// Removes a task's copy, and its branch unless its work is kept. Of a link only the link goes, never what it points to. So
/// Git doesn't do this: it can follow one that an agent made.
pub fn remove_copy(folder: &str, dir: &Path, branch: &str, keep_work: bool) {
    // From here on it is no copy any more. Otherwise, one that is only half gone would look like work that deleted files.
    let _ = fs::remove_file(dir.join(".git"));
    for _ in 0..3 {
        // Another program may still have a file open.
        if !dir.exists() || fs::remove_dir_all(dir).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    forget_copies(folder, dir.parent().unwrap_or(dir));
    if !keep_work {
        delete_branch(folder, branch);
    }
}

/// Takes the copies in a folder that are gone out of Git's list, so that nothing holds their branches. `git worktree prune`
/// does that for every copy it can't find, also one of the user's own on a drive that isn't connected now.
pub fn forget_copies(folder: &str, within: &Path) {
    let said = git(folder, &["rev-parse", "--git-common-dir"]);
    if said.code != 0 {
        return;
    }
    let list = Path::new(folder).join(said.output.trim()).join("worktrees");
    let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_owned());
    for about in fs::read_dir(&list).into_iter().flatten().flatten().map(|item| item.path()) {
        let Ok(place) = fs::read_to_string(about.join("gitdir")) else { continue };
        let place = about.join(place.trim());
        // The name comes first, because a drive that is away takes long to answer.
        let ours = place.parent().and_then(Path::parent).is_some_and(|parent| parent.file_name() == within.file_name() && real(parent) == real(within));
        if ours && !is_there(&place) {
            let _ = fs::remove_dir_all(&about);
        }
    }
    // Only goes when it is empty.
    let _ = fs::remove_dir(&list);
}

/// Saves what an agent made so far on its task's branch and removes the copy. False when there was nothing to save.
pub fn keep_copy(folder: &str, dir: &Path, branch: &str, message: &str) -> bool {
    if !dir.join(".git").exists() {
        // A folder that another program held open when its copy was put away. The work is on the branch already.
        remove_copy(folder, dir, branch, true);
        return false;
    }
    let place = dir.display().to_string();
    // The folder may be on a commit without a branch, such as during a rebase, so its latest commit is what counts. Without
    // one to compare with, the work may be on the branch.
    let base = head(folder);
    let on_branch = || base.as_ref().is_none_or(|base| git(folder, &["rev-list", "--count", &format!("{base}..refs/heads/{branch}")]).output.trim() != "0");
    if half_made(&place) {
        // Nobody has worked in it. Its branch may still hold what an earlier run made.
        let kept = on_branch();
        remove_copy(folder, dir, branch, kept);
        return kept;
    }
    // Files with both versions in them are nobody's work. Before the app begins a merge, it commits what the task has made.
    // An agent that began one by itself may not have.
    if is_merging(&place) && git_file(&place, "MERGE_MSG").is_some_and(|words| words.starts_with(JOINING)) {
        back_to_commit(&place);
    } else if is_unfinished(&place) {
        end_merge(&place);
    }
    // What a rebase had put together so far stays as it is.
    git(&place, &["rebase", "--quit"]);
    let save = || {
        if !stay_on_branch(folder, dir, branch, base.as_deref(), message, true)? {
            return fail("The copy is not on its task’s branch.");
        }
        commit_all(folder, dir, message, base.as_deref())
    };
    let saved = save().or_else(|error| {
        // A Git that was ended halfway leaves its lock behind. No agent works in this copy any more, so nobody needs it.
        let lock = git(&place, &["rev-parse", "--git-path", "index.lock"]).output;
        if !lock.trim().is_empty() && fs::remove_file(dir.join(lock.trim())).is_ok() { save() } else { Err(error) }
    });
    match saved {
        Ok(kept) => {
            let kept = kept || on_branch();
            remove_copy(folder, dir, branch, kept);
            kept
        }
        // Git couldn't save it, such as when it may not sign or the disk is full. This is the only place the work is, so
        // the copy stays and the next run tries again.
        Err(_) => true,
    }
}

/// How the message of a merge begins that the app starts in a task's copy.
const JOINING: &str = "Bring in ";

/// The message of the merge that brings the latest work into a task's copy.
pub fn joining_message(target: &str) -> String {
    format!("{JOINING}{target}")
}

/// A file that Git keeps about a copy.
fn git_file(place: &str, name: &str) -> Option<String> {
    let said = git(place, &["rev-parse", "--git-path", name]);
    (said.code == 0).then(|| fs::read(Path::new(place).join(said.output.trim())).ok()).flatten().map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

/// Whether the app or the PC was ended while Git still put the project's files into a copy.
fn half_made(place: &str) -> bool {
    let index = git(place, &["rev-parse", "--git-path", "index"]);
    index.code == 0 && !Path::new(place).join(index.output.trim()).exists() || git_file(place, "locked").is_some_and(|why| why.trim() == "initializing")
}

/// Ends a merge that an agent began by itself, and keeps what is in its files. Only those that still have both versions in
/// them go back to what the branch has.
fn end_merge(place: &str) {
    let said = git(place, &["diff", "--name-only", "--diff-filter=U", "-z"]);
    let open: Vec<String> = names(&said).map(str::to_owned).collect();
    if open.is_empty() {
        // Everything is settled, so the next commit ends it.
        return;
    }
    git(place, &["merge", "--quit"]);
    for file in with_marks(place, &open) {
        let name = format!(":(top,literal){file}");
        if git(place, &["checkout", "--quiet", "HEAD", "--", &name]).code != 0 {
            git(place, &["rm", "--cached", "--force", "--quiet", "--ignore-unmatch", "--", &name]);
            let _ = fs::remove_file(Path::new(place).join(&file));
        }
    }
}

pub fn delete_branch(folder: &str, branch: &str) {
    git(folder, &["branch", "-D", branch]);
}

/// Branches whose names start with this, without it. The one with the latest work comes first.
pub fn branches_under(folder: &str, start: &str) -> Vec<String> {
    let start = format!("refs/heads/{start}");
    let said = git(folder, &["for-each-ref", "--sort=-committerdate", "--format=%(refname)", &start]);
    said.output.lines().filter_map(|line| line.trim().strip_prefix(&start)).filter(|name| !name.is_empty()).map(str::to_owned).collect()
}

/// The branch a folder is on.
pub fn branch_of(folder: &str) -> Option<String> {
    Some(git(folder, &["symbolic-ref", "--quiet", "--short", "HEAD"])).filter(|said| said.code == 0).map(|said| said.output.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::time::Instant;

    fn repo() -> (tempfile::TempDir, String) {
        let dir = tempfile::Builder::new().prefix("50% %PATH% é ").tempdir().unwrap();
        let root = dir.path().join("project").display().to_string();
        fs::create_dir(&root).unwrap();
        for args in [&["init", "-q", "-b", "main"][..], &["config", "core.autocrlf", "false"]] {
            assert_eq!(git(&root, args).code, 0);
        }
        fs::write(Path::new(&root).join("a.txt"), "one\n").unwrap();
        fs::write(Path::new(&root).join(".gitignore"), "node_modules\n").unwrap();
        assert!(commit_all(&root, Path::new(&root), "Start", None).unwrap());
        (dir, root)
    }

    /// A task's copy from the latest commit on main.
    fn copy_of(folder: &str, dir: &Path, branch: &str) -> Outcome<(PathBuf, bool)> {
        add_copy(folder, dir, branch, "main", &Cancel::new())
    }

    /// Files that can't be made smaller, each of so many kilobytes. The sizes here are a thousandth of the real ones.
    fn noise(folder: &str, names: &[&str], size: usize) {
        for name in names {
            let bytes: Vec<u8> = std::iter::repeat_with(uuid::Uuid::new_v4).take(size * 64).flat_map(uuid::Uuid::into_bytes).collect();
            fs::write(Path::new(folder).join(name), bytes).unwrap();
        }
    }

    fn commit(folder: &str, message: &str) -> String {
        assert!(commit_all(folder, Path::new(folder), message, None).unwrap());
        head(folder).unwrap()
    }

    /// What really goes when these commits are sent one after the other.
    fn sent(folder: &str, steps: &[String]) -> Vec<u64> {
        let mut before = None;
        steps.iter().map(|step| {
            let input = before.replace(step.clone()).map_or(step.clone(), |before| format!("{step}\n^{before}")) + "\n";
            let place = Path::new(folder).join(".git/input");
            fs::write(&place, input).unwrap();
            let args = ["pack-objects", "--revs", "--thin", "--delta-base-offset", "--stdout", "-q"];
            let out = std::process::Command::new("git").current_dir(folder).args(args).stdin(fs::File::open(&place).unwrap()).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            out.stdout.len() as u64
        }).collect()
    }

    #[test]
    fn divides_a_history_by_what_really_goes() {
        let (_dir, root) = repo();
        let start = head(&root).unwrap();
        assert_eq!(steps(&root, &start, None).unwrap(), [start.clone()]);
        // One large file that changes a little each time. Git keeps the newest state whole and the older ones as changes of it.
        noise(&root, &["film.bin"], 450);
        commit(&root, "Film");
        for n in 0..4 {
            let path = Path::new(&root).join("film.bin");
            let mut bytes = fs::read(&path).unwrap();
            bytes[n * 1000] ^= 1;
            fs::write(&path, bytes).unwrap();
            commit(&root, "Cut");
        }
        // Another one comes in by a merge, one file at a time.
        git(&root, &["checkout", "-q", "-b", "side", &start]);
        for n in 0..6 {
            noise(&root, &[&format!("side-{n}.bin")], 450);
            commit(&root, "Side");
        }
        git(&root, &["checkout", "-q", "main"]);
        assert_eq!(git(&root, &["-c", "user.name=a", "-c", "user.email=a@b.c", "merge", "-q", "--no-ff", "-m", "Both", "side"]).code, 0);
        assert_eq!(git(&root, &["-c", "pack.window=50", "gc", "-q"]).code, 0);
        let tip = head(&root).unwrap();
        let all = steps(&root, &tip, None).unwrap();
        assert!(all.len() > 3 && all.last() == Some(&tip), "{all:?}");
        for two in all.windows(2) {
            assert_eq!(git(&root, &["merge-base", "--is-ancestor", &two[0], &two[1]]).code, 0);
        }
        let sizes = sent(&root, &all);
        assert!(sizes.iter().all(|size| *size <= AT_ONCE) && sizes.iter().sum::<u64>() > AT_ONCE, "{sizes:?}");
        // When some of it is there already, it goes on from that.
        let rest = steps(&root, &tip, Some(&all[1])).unwrap();
        assert_eq!(rest, all[2..]);
        assert_eq!(steps(&root, &tip, Some(&tip)).unwrap(), [tip.clone()]);

        // A folder that was copied goes whole again, although Git keeps it as changes of the first one.
        for part in 0..3 {
            for n in part * 2..part * 2 + 2 {
                let mut bytes = fs::read(Path::new(&root).join(format!("side-{n}.bin"))).unwrap();
                bytes[7] ^= 1;
                fs::create_dir_all(Path::new(&root).join("copy")).unwrap();
                fs::write(Path::new(&root).join(format!("copy/{n}.bin")), bytes).unwrap();
            }
            commit(&root, "Copy");
        }
        assert_eq!(git(&root, &["-c", "pack.window=50", "gc", "-q"]).code, 0);
        let tip = head(&root).unwrap();
        let sizes = sent(&root, &steps(&root, &tip, None).unwrap());
        assert!(sizes.iter().all(|size| *size <= AT_ONCE), "{sizes:?}");

        // Too much in one commit can't be divided, and the user hears which one.
        noise(&root, &["a.bin", "b.bin", "c.bin"], 900);
        let tip = commit(&root, "Everything");
        let told = steps(&root, &tip, None).unwrap_err().to_string();
        assert!(told.contains("the commit “Everything” (") && told.contains("alone brings more"), "{told}");
    }

    #[test]
    fn what_git_sends_as_a_change_is_no_reason_to_stop() {
        let films: Vec<String> = (0..6).map(|n| format!("{n}.bin")).collect();
        let names: Vec<&str> = films.iter().map(String::as_str).collect();
        // Nothing is packed, so each state of a file is kept whole. Git sends only what changed.
        let (_dir, root) = repo();
        for two in names.chunks(2) {
            noise(&root, two, 450);
            commit(&root, "Films");
        }
        for name in &names {
            let path = Path::new(&root).join(name);
            let mut bytes = fs::read(&path).unwrap();
            bytes[9] ^= 1;
            fs::write(path, bytes).unwrap();
        }
        let tip = commit(&root, "Small change");
        let all = steps(&root, &tip, None).unwrap();
        assert!(all.last() == Some(&tip) && sent(&root, &all).iter().all(|size| *size <= AT_ONCE), "{all:?}");

        // They grew, and Git keeps the old small states as changes of the newest ones.
        let (_dir, root) = repo();
        let mut bytes = HashMap::new();
        for round in 0..6 {
            for name in &names {
                noise(&root, &["more"], 75);
                let film: &mut Vec<u8> = bytes.entry(*name).or_default();
                film.extend(fs::read(Path::new(&root).join("more")).unwrap());
                fs::write(Path::new(&root).join(name), film).unwrap();
            }
            fs::remove_file(Path::new(&root).join("more")).unwrap();
            commit(&root, &format!("Round {round}"));
        }
        assert_eq!(git(&root, &["-c", "pack.window=50", "gc", "-q"]).code, 0);
        let tip = head(&root).unwrap();
        let all = steps(&root, &tip, None).unwrap();
        assert!(all.last() == Some(&tip) && sent(&root, &all).iter().all(|size| *size <= AT_ONCE), "{all:?}");
    }

    #[test]
    fn a_large_text_that_shrank_is_no_reason_to_stop() {
        let (_dir, root) = repo();
        // 4 MB as they are and far less when packed. The first state is the larger one, so Git keeps that one whole.
        let line = |n: usize, at: usize| format!("{n};{at};{};{}\n", (at * 7919 + n) % 1000, "word ".repeat(12));
        let table = |n: usize, until: usize| fs::write(Path::new(&root).join(format!("{n}.csv")), (0..until).map(|at| line(n, at)).collect::<String>()).unwrap();
        (0..8).for_each(|n| table(n, 7000));
        let first = commit(&root, "Tables");
        noise(&root, &["film.bin"], 450);
        commit(&root, "Film");
        (0..8).for_each(|n| table(n, 6990));
        let tip = commit(&root, "Shorter");
        assert_eq!(git(&root, &["-c", "pack.window=50", "gc", "-q"]).code, 0);
        // It goes on from the first part, where the whole of the tables is already.
        assert_eq!(steps(&root, &tip, Some(&first)).unwrap().last(), Some(&tip));
    }

    #[test]
    fn two_packs_that_disagree_dont_stop_it() {
        let (dir, root) = repo();
        let far = dir.path().join("far.git").display().to_string();
        let other = dir.path().join("other").display().to_string();
        assert_eq!(git(&root, &["init", "-q", "--bare", "-b", "main", &far]).code, 0);
        git(&root, &["remote", "add", "origin", &far]);
        let films: Vec<String> = (0..12).map(|n| format!("{n}.bin")).collect();
        let change = |folder: &str| films.iter().for_each(|name| {
            let path = Path::new(folder).join(name);
            let bytes = [fs::read(&path).unwrap(), b"y".to_vec()].concat();
            fs::write(path, bytes).unwrap();
        });
        noise(&root, &films.iter().map(String::as_str).collect::<Vec<_>>(), 60);
        commit(&root, "Start");
        git(&root, &["push", "-q", "origin", "main"]);
        git(&root, &["checkout", "-q", "-b", "work"]);
        change(&root);
        commit(&root, "Work");
        git(&root, &["gc", "-q"]);
        // The same change comes back from the server in one commit, beside much else.
        assert_eq!(git(&root, &["clone", "-q", &far, &other]).code, 0);
        change(&other);
        (0..150).for_each(|n| fs::write(Path::new(&other).join(format!("{n}.txt")), format!("file {n}\n")).unwrap());
        commit(&other, "Squash");
        git(&other, &["push", "-q", "origin", "main"]);
        git(&far, &["gc", "-q"]);
        git(&root, &["checkout", "-q", "main"]);
        assert_eq!(git(&root, &["pull", "-q", "--ff-only", "origin", "main"]).code, 0);
        let tip = head(&root).unwrap();
        assert_eq!(steps(&root, &tip, None).unwrap().last(), Some(&tip));
    }

    #[test]
    fn sends_only_what_was_there_at_the_start() {
        let (dir, root) = repo();
        let far = dir.path().join("far.git").display().to_string();
        assert_eq!(git(&root, &["init", "-q", "--bare", "-b", "main", &far]).code, 0);
        assert_eq!(git(&root, &["remote", "add", "origin", &far]).code, 0);
        for n in 0..8 {
            noise(&root, &[&format!("{n}.bin")], 150);
            commit(&root, "More");
        }
        let tip = head(&root).unwrap();
        let heard = Mutex::new(vec![]);
        // An agent commits something while the parts are on their way.
        let told = |part: usize, of: usize| {
            heard.lock().unwrap().push((part, of));
            fs::write(Path::new(&root).join(".env"), format!("KEY={part}")).unwrap();
            commit(&root, "Settings");
        };
        assert!(push_first(&root, "main", &tip, &[], None, &told).is_ok());
        assert_eq!(*heard.lock().unwrap(), [(1, 3), (2, 3), (3, 3)]);
        assert_eq!((commit_of(&far, "main"), git(&root, &["config", "branch.main.merge"]).output.trim()), (Some(tip.clone()), "refs/heads/main"));
        assert!(all_there(&root, "main", &tip) && !all_there(&root, "main", &head(&root).unwrap()));
        assert!(!git(&far, &["log", "--all", "--name-only", "--format="]).output.contains(".env"));

        // Somebody else's work there is never replaced.
        git(&root, &["checkout", "-q", "--orphan", "other"]);
        let other = commit(&root, "Other");
        let unsent = push_first(&root, "main", &other, &[], None, &|_, _| ()).unwrap_err();
        assert!(unsent.nothing && unsent.why.to_string().contains("has something on main that this folder doesn’t have"), "{}", unsent.why);
        assert_eq!(commit_of(&far, "main"), Some(tip));
        // Without an answer from there, nothing is sent and nothing is claimed.
        git(&root, &["remote", "set-url", "origin", &format!("{far}-gone")]);
        let unsent = push_first(&root, "main", &other, &[], None, &|_, _| ()).unwrap_err();
        assert!(unsent.nothing && unsent.why.to_string().starts_with("Could not send the project to GitHub"), "{}", unsent.why);
    }

    #[test]
    fn takes_back_only_what_nobody_uses() {
        let (_dir, root) = repo();
        let tip = head(&root).unwrap();
        git(&root, &["branch", "task", &tip]);
        assert!(!take_back(&root, "main", &tip) && head(&root).as_ref() == Some(&tip));
        git(&root, &["branch", "-D", "task"]);
        assert!(!take_back(&root, "main", "0123456789012345678901234567890123456789"));
        assert!(take_back(&root, "main", &tip) && head(&root).is_none());
        // The files are still there, and one that .gitignore names from now on stays out.
        assert!(!has_recorded(&root) && Path::new(&root).join("a.txt").exists());
        fs::write(Path::new(&root).join(".gitignore"), "a.txt\n").unwrap();
        assert_eq!(first_files(&root).unwrap(), [".gitignore"]);
    }

    #[test]
    fn counts_what_is_kept_as_a_change() {
        let takes: HashMap<&str, Kept> = HashMap::from([("new", (100, None, 300)), ("old", (5, Some("new"), 290)), ("older", (4, Some("old"), 280)), ("a", (3, Some("b"), 50)), ("b", (2, Some("a"), 60)), ("far", (7, Some("gone"), 900)), ("near", (8, Some("gone"), 800))]);
        let count = |things: &[&'static str]| brought(&takes, things, &mut HashSet::new());
        // The whole of it goes once, whichever comes first.
        assert_eq!([count(&["new"]), count(&["older"]), count(&["older", "old", "new"])], [100, 104, 109]);
        // Each is a change of the other, so nobody knows which one goes whole.
        assert_eq!([count(&["a"]), count(&["a", "b"]), count(&["missing"])], [53, 115, 0]);
        // The whole of it isn't among them.
        assert_eq!(count(&["far", "near"]), 915);
    }

    #[test]
    fn says_what_github_refused() {
        let said = |errors: &str| refused(Said { code: 1, output: String::new(), errors: errors.into() });
        let (why, again) = said("Writing objects:  50% (1/2)\rWriting objects: 100% (2/2), done.\nremote: error: GH013: Repository rule violations found for refs/heads/main.\nremote: \nremote:     - Push cannot contain secrets\nremote:        locations:\nremote:          - commit: 8728dbe67\nremote:            path: src/keys.js:4\nremote:        (?) To push, remove secret from commit(s) or follow this URL to allow the secret.\nremote:        https://github.com/mira/films/security/secret-scanning/unblock-secret/2b\nTo https://github.com/mira/films.git\n");
        assert_eq!((why.to_string().as_str(), again), ("GitHub found a password or a key in src/keys.js:4 and refused it. Take it out of the file, and out of the commits when there are any. Then try again. If it isn’t a real one, you can allow it there: https://github.com/mira/films/security/secret-scanning/unblock-secret/2b", false));
        let (why, again) = said("remote: error: File art/big one.psd is 110.00 MB; this exceeds GitHub's file size limit of 100.00 MB\nremote: error: GH001: Large files detected.\n");
        assert_eq!((why.to_string().as_str(), again), ("The commits have a file that is larger than the 100 MB GitHub takes, art/big one.psd. Take it out of them, then try again.", false));
        let (why, again) = said("remote: warning: GH001: Large files detected.\nremote: error: GH013: Repository rule violations found for refs/heads/main.\n");
        assert!(why.to_string().contains("rule violations") && again, "{why}");
        let (why, again) = said("remote: fatal: pack exceeds maximum allowed size\nerror: remote unpack failed: index-pack failed\n");
        assert!(why.to_string().starts_with("GitHub takes at most 2 GB at once") && !again, "{why}");
        assert!(said("remote: error: GH007: Your push would publish a private email address.\n").1);
        let (why, again) = said("Enumerating objects: 9, done.\nCounting objects:  11% (1/9)\rCounting objects: 100% (9/9), done.\nWriting objects:  50% (4/9), 120.00 MiB | 2.00 MiB/s\rerror: RPC failed; curl 55 Send failure: Connection was reset\r\nfatal: the remote end hung up unexpectedly\nTo https://github.com/mira/films.git\nerror: failed to push some refs to 'https://github.com/mira/films.git'\n");
        assert_eq!((why.to_string().as_str(), again), ("Could not send the project to GitHub: error: RPC failed; curl 55 Send failure: Connection was reset fatal: the remote end hung up unexpectedly", true));
        assert_eq!(said("Writing objects:  50% (4/9)\r").0.to_string(), "Could not send the project to GitHub: The connection ended.");
    }

    #[test]
    fn runs_a_command_and_hears_it() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().display().to_string();
        let heard = Mutex::new(String::new());
        let hear = |pipe, text: String| heard.lock().unwrap().push_str(&format!("{pipe:?}:{} ", text.trim()));
        let long = Duration::from_secs(30);
        let (both, fails) = if cfg!(windows) { ("echo hi; [Console]::Error.WriteLine('oh')", "exit 3") } else { ("echo hi; echo oh >&2", "exit 3") };
        let ran = run_command(both, &folder, long, &Cancel::new(), &hear).unwrap();
        assert!(ran.passed() && ran.all() == "hi\n\noh" || ran.all() == "hi\r\n\noh", "{ran:?}");
        assert!(heard.lock().unwrap().contains("Output:hi") && heard.lock().unwrap().contains("Errors:oh"));
        assert_eq!(run_command(fails, &folder, long, &Cancel::new(), &|_, _| ()).unwrap().exit_code, Some(3));

        let sleep = if cfg!(windows) { "Start-Sleep 60" } else { "sleep 60" };
        let start = Instant::now();
        let ran = run_command(sleep, &folder, Duration::from_millis(700), &Cancel::new(), &|_, _| ()).unwrap();
        assert!(ran.killed && ran.exit_code.is_none() && start.elapsed() < Duration::from_secs(20));
        let stop = Cancel::new();
        std::thread::scope(|scope| {
            let run = scope.spawn(|| run_command(sleep, &folder, long, &stop, &|_, _| ()).unwrap());
            std::thread::sleep(Duration::from_millis(300));
            stop.cancel();
            assert!(run.join().unwrap().killed);
        });
        assert!(run_command("x", &folder, long, &stop, &|_, _| ()).unwrap_err().stopped());
    }

    #[test]
    fn runs_commands_after_each_other_and_keeps_other_languages() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().display().to_string();
        let run = |command: &str| run_command(command, &folder, Duration::from_secs(30), &Cancel::new(), &|_, _| ()).unwrap();
        let both = run("echo one && echo two");
        assert_eq!((both.output.split_whitespace().collect::<Vec<_>>(), both.exit_code), (vec!["one", "two"], Some(0)));
        // PowerShell 7 would take all of "exit 3 && echo two" for the number to end with.
        let failed = run(if cfg!(windows) { "cmd /c exit 3 && echo two" } else { "sh -c 'exit 3' && echo two" });
        assert_eq!((failed.output.trim(), failed.exit_code), ("", Some(3)));
        // The number is the program's own, also where PowerShell would only say 1.
        let ends = |command: &str| run(command).exit_code;
        assert_eq!((ends(if cfg!(windows) { "cmd /c exit 3" } else { "sh -c 'exit 3'" }), ends("echo ok"), ends("exit 4")), (Some(3), Some(0), Some(4)));
        if cfg!(windows) {
            assert_eq!((ends("Get-Item nothing-here"), ends("cmd /c exit 5; Write-Output ok"), ends("cmd /c exit 6 # why")), (Some(1), Some(0), Some(6)));
        }
        let text = "é ✓ اردو";
        assert_eq!(run(&if cfg!(windows) { format!("Write-Output '{text}'") } else { format!("echo '{text}'") }).output.trim(), text);

        for command in ["npm run lint && npm test", "a || b", "node -e \"a\" && dir"] {
            assert!(for_command_prompt(command), "{command}");
        }
        for command in ["npm test", "echo \"a && b\"", "Get-ChildItem && npm test", "echo 'a' && b", "npm test && Write-Host ok", "cd $x && npm test", "a && b; c"] {
            assert!(!for_command_prompt(command), "{command}");
        }
    }

    #[test]
    fn a_command_that_leaves_something_running_ends() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().display().to_string();
        let start = Instant::now();
        let command = if cfg!(windows) { "Start-Process -NoNewWindow powershell -ArgumentList '-NoProfile','-Command','Start-Sleep 12'; Write-Output started" } else { "sleep 12 & echo started" };
        let ran = run_command(command, &folder, Duration::from_secs(60), &Cancel::new(), &|_, _| ()).unwrap();
        assert!(ran.passed() && ran.output.trim() == "started" && start.elapsed() < Duration::from_secs(10), "{ran:?}");
        // The folder can go once the program it left behind has ended.
        std::thread::sleep(Duration::from_secs(12).saturating_sub(start.elapsed()));
    }

    #[test]
    fn keeps_the_end_of_long_output_and_whole_characters() {
        let mut text = Text::default();
        assert_eq!((text.add("a\u{e9}".as_bytes().split_at(2).0), text.add(&"\u{e9}".as_bytes()[1..])), ("a".into(), "\u{e9}".into()));
        for _ in 0..5 {
            text.add("é".repeat(40_000).as_bytes());
        }
        assert!(text.all.len() <= KEPT * 2 && text.all.len() >= KEPT - 1);
    }

    #[test]
    fn a_task_works_in_its_own_copy_and_goes_in_by_a_merge() {
        let (dir, root) = repo();
        assert_eq!(git_info(&root), GitInfo { repo: true, branch: Some("main".into()), origin: None, dirty: false, commits: true, ..GitInfo::default() });
        assert_eq!(git_info(&dir.path().display().to_string()), GitInfo::default());
        // A history that Git can't read is no reason to begin a new one.
        let broken = tempfile::tempdir().unwrap();
        fs::create_dir(broken.path().join(".git")).unwrap();
        fs::write(broken.path().join(".git/HEAD"), "?").unwrap();
        let info = git_info(&broken.path().display().to_string());
        assert_eq!((info.repo, info.silent), (false, Some(Needs::Access)));
        let missing = GitInfo { silent: Some(Needs::Program), ..GitInfo::default() };
        let needs = [info, missing].map(|info| info.needs(&BranchMode::Current, false, false).unwrap());
        assert_eq!(needs.map(Needs::button), [None, None]);
        assert_eq!(needs.map(Needs::short), ["Git can’t read this folder, although it has a Git history", "Git isn’t installed on this PC"]);
        let modules = Path::new(&root).join("node_modules");
        fs::create_dir(&modules).unwrap();
        fs::write(modules.join("kept.js"), "keep").unwrap();

        let copies = ["one", "two"].map(|name| (dir.path().join("copies").join(name), format!("agent-room/x/{name}")));
        for (path, branch) in &copies {
            copy_of(&root, path, branch).unwrap();
            assert!(path.join("node_modules").join("kept.js").exists(), "the check can use what the project installed");
        }
        assert!(!commit_all(&root, &copies[0].0, "Nothing", Some("main")).unwrap());
        for (path, _) in &copies {
            fs::write(path.join("a.txt"), format!("{}\n", path.display())).unwrap();
            assert!(commit_all(&root, path, "TASK", Some("main")).unwrap());
        }
        merge(&root, &copies[0].1, Some("main"), "Merge TASK-1").unwrap();
        assert!(merge(&root, &copies[1].1, Some("main"), "Merge TASK-2").unwrap_err().contains("in a.txt"));
        assert!(merge(&root, &copies[1].1, Some("other"), "x").unwrap_err().contains("is on main now"));
        assert!(!git_info(&root).dirty, "a clash leaves the folder as it was");
        for (path, branch) in &copies {
            remove_copy(&root, path, branch, false);
            assert!(!path.exists());
        }
        assert_eq!(fs::read_to_string(modules.join("kept.js")).unwrap(), "keep");
        assert_eq!(git(&root, &["branch", "--list", "agent-room/*"]).output, "");
        assert_eq!(git(&root, &["worktree", "list"]).output.lines().count(), 1);
    }

    #[test]
    fn a_copy_works_in_the_open_folder_and_keeps_what_was_not_finished() {
        let (dir, root) = repo();
        let app = Path::new(&root).join("packages").join("app");
        for (folder, name) in [(app.join("node_modules/inner"), "inner"), (Path::new(&root).join("node_modules/outer"), "outer")] {
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("index.js"), name).unwrap();
        }
        fs::write(app.join("index.ts"), "app\n").unwrap();
        commit_all(&root, Path::new(&root), "App", None).unwrap();
        // A rule of the project for commit messages doesn't stop finished work.
        let hook = Path::new(&root).join(".git/hooks/commit-msg");
        fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
        #[cfg(unix)]
        fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();

        let open = app.display().to_string();
        let (copy, branch) = (dir.path().join("copies/1"), "agent-room/x/1");
        let (work, resumed) = copy_of(&open, &copy, branch).unwrap();
        assert!(!resumed && work == copy.join("packages").join("app"));
        assert!(work.join("node_modules/inner/index.js").exists() && copy.join("node_modules/outer/index.js").exists());
        // Agents sometimes commit by themselves, and sometimes too much.
        fs::write(work.join("first.ts"), "1\n").unwrap();
        let place = copy.display().to_string();
        // Outside Windows, Git takes the link for a file and doesn't look behind it.
        let much = if cfg!(windows) { "packages/app/node_modules/inner/index.js" } else { "packages/app/node_modules" };
        assert_eq!(git(&place, &["add", "-f", "packages/app/first.ts", much]).code, 0);
        assert_eq!(with_identity(&place, &["commit", "-q", "--no-verify", "-m", "Mine"]).code, 0);
        assert!(keep_copy(&open, &copy, branch, "TASK-1: unfinished"));
        assert!(!copy.exists() && branches_under(&open, "agent-room/x/") == ["1"]);

        let (work, resumed) = copy_of(&open, &copy, branch).unwrap();
        assert!(resumed && work.join("first.ts").exists());
        fs::write(work.join("second.ts"), "2\n").unwrap();
        assert!(commit_all(&open, &copy, "TASK-1", Some("main")).unwrap());
        // Nothing is left to commit, and the task still has work to merge.
        assert!(commit_all(&open, &copy, "TASK-1", Some("main")).unwrap());
        merge(&open, branch, Some("main"), "Merge TASK-1").unwrap();
        remove_copy(&open, &copy, branch, false);
        let files = git(&root, &["ls-files"]).output;
        assert_eq!(files.lines().collect::<Vec<_>>(), [".gitignore", "a.txt", "packages/app/first.ts", "packages/app/index.ts", "packages/app/second.ts"]);
        assert!(app.join("node_modules/inner/index.js").exists() && Path::new(&root).join("node_modules/outer/index.js").exists());
        assert!(branches_under(&open, "agent-room/x/").is_empty() && !keep_copy(&open, &copy, branch, "x"));
    }

    #[test]
    fn a_clash_can_be_worked_out_in_the_copy() {
        let (dir, root) = repo();
        let open = Path::new(&root).join("app");
        fs::create_dir(&open).unwrap();
        fs::write(open.join("b.txt"), "one\n").unwrap();
        commit_all(&root, Path::new(&root), "App", None).unwrap();
        let open = open.display().to_string();
        let (copy, branch) = (dir.path().join("copies/1"), "agent-room/x/1");
        let place = copy.join("app").display().to_string();
        let begins = |name: &str, theirs: &str| {
            let (work, _) = copy_of(&open, &copy, branch).unwrap();
            fs::write(work.join("b.txt"), "mine\n").unwrap();
            assert!(commit_all(&open, &copy, "TASK-1", Some("main")).unwrap());
            fs::write(Path::new(&root).join(name), theirs).unwrap();
            commit_all(&root, Path::new(&root), "TASK-2: Theirs", None).unwrap();
            begin_merge(&place, "main", None, "Bring in main").map_err(|clash| clash.files).unwrap_err()
        };
        assert_eq!(begins("app/b.txt", "theirs\n"), ["b.txt"]);
        let files = vec!["b.txt".to_owned()];
        assert_eq!((with_marks(&place, &files), brought_in(&place, &files)), (files.clone(), vec!["TASK-2: Theirs".to_owned()]));
        assert_eq!(text_in(&open, &commit_of(&open, "main").unwrap(), "b.txt").as_deref(), Some("theirs\n"));
        // Stopped before it was worked out: the branch has what the task had made, and no marks.
        assert!(keep_copy(&open, &copy, branch, "TASK-1: unfinished") && !copy.exists());
        copy_of(&open, &copy, branch).unwrap();
        assert_eq!(fs::read_to_string(copy.join("app/b.txt")).unwrap(), "mine\n");
        assert_eq!(begin_merge(&place, "main", None, "Bring in main").unwrap_err().files, files);
        // The agent keeps its own version, so the merge changes nothing and still has to end.
        fs::write(copy.join("app/b.txt"), "mine\n").unwrap();
        assert!(with_marks(&place, &files).is_empty() && commit_all(&open, &copy, "TASK-1", Some("main")).unwrap() && !is_merging(&place));
        merge(&open, branch, Some("main"), "Merge TASK-1").unwrap();
        assert_eq!(fs::read_to_string(Path::new(&root).join("app/b.txt")).unwrap(), "mine\n");
        // What a check writes into the copy goes away before the next merge.
        fs::write(copy.join("app/b.txt"), "written\n").unwrap();
        back_to_commit(&place);
        assert_eq!(fs::read_to_string(copy.join("app/b.txt")).unwrap(), "mine\n");
        remove_copy(&open, &copy, branch, false);

        // Work outside the open folder can't be put together by its agent, so nothing stays open.
        copy_of(&open, &copy, branch).unwrap();
        fs::write(copy.join("a.txt"), "mine\n").unwrap();
        commit_all(&open, &copy, "TASK-1", Some("main")).unwrap();
        fs::write(Path::new(&root).join("a.txt"), "theirs\n").unwrap();
        commit_all(&root, Path::new(&root), "TASK-3: Theirs", None).unwrap();
        let clash = begin_merge(&place, "main", None, "Bring in main").unwrap_err();
        assert!(clash.files.is_empty() && clash.elsewhere && clash.reason.contains("in a.txt") && !is_merging(&place), "{clash:?}");
    }

    #[test]
    fn a_merge_of_the_user_is_left_alone() {
        let (_dir, root) = repo();
        let write = |text: &str| fs::write(Path::new(&root).join("a.txt"), text).unwrap();
        let commit = |text: &str| { write(text); commit_all(&root, Path::new(&root), text, None).unwrap(); };
        start_branch(&root, "other").unwrap();
        commit("theirs\n");
        switch_to(&root, "main").unwrap();
        start_branch(&root, "task").unwrap();
        switch_to(&root, "main").unwrap();
        commit("ours\n");
        assert_ne!(with_identity(&root, &["merge", "other"]).code, 0);
        assert_eq!(git(&root, &["rev-parse", "--verify", "--quiet", "MERGE_HEAD"]).code, 0);
        // The user works out the clash, and hasn't committed it yet when a task is ready.
        write("both\n");
        assert!(merge(&root, "task", Some("main"), "Merge TASK-1").unwrap_err().contains("not finished"));
        assert_eq!(fs::read_to_string(Path::new(&root).join("a.txt")).unwrap(), "both\n");
        assert_eq!(git(&root, &["rev-parse", "--verify", "--quiet", "MERGE_HEAD"]).code, 0);
    }

    #[test]
    fn work_stays_when_it_cannot_be_saved_or_its_copy_not_removed() {
        let (dir, root) = repo();
        let (copy, branch) = (dir.path().join("copies/1"), "agent-room/x/1");
        copy_of(&root, &copy, branch).unwrap();
        fs::write(copy.join("new.txt"), "made\n").unwrap();
        // Git can't write its index while its lock is there, so nothing can be committed.
        let lock = Path::new(&root).join(".git/worktrees/1/index.lock");
        fs::create_dir(&lock).unwrap();
        assert!(keep_copy(&root, &copy, branch, "TASK-1: unfinished"));
        assert_eq!(fs::read_to_string(copy.join("new.txt")).unwrap(), "made\n");
        // A lock that an ended Git left behind is no reason to give up.
        fs::remove_dir(&lock).unwrap();
        fs::write(&lock, "").unwrap();
        assert!(keep_copy(&root, &copy, branch, "TASK-1: unfinished") && !copy.exists());

        // An open terminal keeps the empty folder of a copy that was put away.
        fs::create_dir(&copy).unwrap();
        assert!(!keep_copy(&root, &copy, branch, "x"));
        assert_eq!(branches_under(&root, "agent-room/x/"), ["1"]);
        fs::create_dir_all(&copy).unwrap();
        let (work, resumed) = copy_of(&root, &copy, branch).unwrap();
        assert!(resumed && work.join("new.txt").exists());

        // The user looks at an older commit while the task ends. Its work is still work.
        assert_eq!(git(&root, &["checkout", "-q", "--detach"]).code, 0);
        assert!(keep_copy(&root, &copy, branch, "TASK-1: unfinished") && !copy.exists());
        assert_eq!(branches_under(&root, "agent-room/x/"), ["1"]);
        // A copy that nothing was made in leaves nothing behind.
        let (empty, other) = (dir.path().join("copies/2"), "agent-room/x/2");
        copy_of(&root, &empty, other).unwrap();
        assert!(!keep_copy(&root, &empty, other, "TASK-2: unfinished") && !empty.exists());
        assert_eq!(branches_under(&root, "agent-room/x/"), ["1"]);
    }

    /// Husky and others keep a project's hooks in the project itself, where an agent can write one.
    #[test]
    fn hooks_in_the_project_do_not_run_for_the_apps_own_merges() {
        let (dir, root) = repo();
        assert_eq!(git(&root, &["config", "core.hooksPath", "hooks"]).code, 0);
        let (copy, branch) = (dir.path().join("copies/1"), "agent-room/x/1");
        let hooks = Path::new(&root).join("hooks");
        fs::create_dir(&hooks).unwrap();
        for name in ["post-merge", "post-checkout", "post-commit", "prepare-commit-msg"] {
            fs::write(hooks.join(name), "#!/bin/sh\necho ran >> \"$(git rev-parse --git-common-dir)/ran\"\n").unwrap();
            #[cfg(unix)]
            fs::set_permissions(hooks.join(name), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        }
        let ran = Path::new(&root).join(".git/ran");
        assert!(commit_all(&root, Path::new(&root), "Hooks", None).unwrap());
        copy_of(&root, &copy, branch).unwrap();
        fs::write(copy.join("new.txt"), "made\n").unwrap();
        assert!(commit_all(&root, &copy, "TASK-1", Some("main")).unwrap());
        merge(&root, branch, Some("main"), "Merge TASK-1").unwrap();
        assert!(!ran.exists() && Path::new(&root).join("new.txt").exists());
        // What the user asks for goes by the project's rules.
        fs::write(Path::new(&root).join("a.txt"), "two\n").unwrap();
        commit_here(&root, "Mine").unwrap();
        assert!(ran.exists());
    }

    #[test]
    fn branches_and_pushes() {
        let (dir, root) = repo();
        start_branch(&root, "workstream/x").unwrap();
        assert!(start_branch(&root, "main").unwrap_err().to_string().contains("already exists"));
        switch_to(&root, "main").unwrap();
        assert!(switch_to(&root, "gone").is_err());
        assert!(push(&root, "main", &[], &Cancel::new()).unwrap_err().to_string().starts_with("Could not push to GitHub"));
        let origin = dir.path().join("origin").display().to_string();
        fs::create_dir(&origin).unwrap();
        assert_eq!(git(&origin, &["init", "-q", "--bare"]).code, 0);
        assert_eq!(git(&root, &["remote", "add", "origin", &origin]).code, 0);
        push(&root, "main", &[], &Cancel::new()).unwrap();
        assert!(git(&origin, &["log", "--oneline", "main"]).output.contains("Start"));
    }

    /// A server in place of GitHub, which takes nobody. What Git shows it as a sign-in comes back, one for each try.
    #[test]
    fn signs_in_as_githubs_program_does_when_git_has_no_way_itself() {
        use std::io::{Read, Write};
        // The sign-ins "mira:made-up" and "mira:window".
        const PROGRAM: &str = "Basic bWlyYTptYWRlLXVw";
        const WINDOW: &str = "Basic bWlyYTp3aW5kb3c=";
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = server.local_addr().unwrap();
        let (shown, seen) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for mut one in server.incoming().flatten() {
                let (mut asked, mut piece) = (String::new(), [0; 4096]);
                while !asked.contains("\r\n\r\n") && let Ok(count @ 1..) = one.read(&mut piece) {
                    asked += &String::from_utf8_lossy(&piece[..count]);
                }
                // A name without a password is no sign-in yet.
                let own = asked.lines().find_map(|line| line.strip_prefix("Authorization: ")).filter(|own| *own != "Basic bWlyYTo=").map(str::to_owned);
                let (answer, words) = match own.as_deref() {
                    None => ("401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"x\"", ""),
                    Some(PROGRAM) => ("422 Unprocessable", "refusing to allow an OAuth App to create or update workflow `a.yml` without `workflow` scope"),
                    Some(_) => ("403 Forbidden", ""),
                };
                let _ = shown.send(own);
                let _ = one.write_all(format!("HTTP/1.1 {answer}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{words}", words.len()).as_bytes());
            }
        });
        let (_dir, root) = repo();
        // No way to sign in of this PC's own user may be asked. In its place is one that has nothing yet and opens a window.
        for (name, value) in [("credential.helper", ""), (&*format!("url.http://{at}/.insteadOf"), "https://github.com/"), (&*format!("url.http://mira@{at}/.insteadOf"), "https://mira@github.com/"), ("http.proxy", "")] {
            assert_eq!(git(&root, &["config", name, value]).code, 0);
        }
        let window = "!f() { test \"$(git config credential.interactive)\" = false || { echo username=mira; echo password=window; }; }; f";
        assert_eq!(git(&root, &["config", "--add", "credential.helper", window]).code, 0);
        let program = |says: &str| vec!["credential.helper=".to_owned(), format!("credential.helper=!f() {{ {says}; }}; f")];
        let sent = |origin: &str, settings: Vec<String>| {
            git(&root, &["remote", "remove", "origin"]);
            assert_eq!(git(&root, &["remote", "add", "origin", origin]).code, 0);
            let why = push(&root, "main", &settings, &Cancel::new()).unwrap_err().to_string();
            (seen.try_iter().flatten().collect::<Vec<_>>(), why)
        };
        // GitHub's program comes before the window. When its sign-in isn't enough, the window still opens.
        let (shown, why) = sent("https://github.com/mira/shop.git", program("echo username=mira; echo password=made-up"));
        assert!(shown == [PROGRAM, WINDOW] && why.contains("without `workflow` scope"), "{shown:?} {why}");
        // It isn't signed in. Git asks in other words where it knows the name.
        for origin in ["https://github.com/mira/shop.git", "https://mira@github.com/mira/shop.git"] {
            assert_eq!(sent(origin, program("true")).0, [WINDOW], "{origin}");
        }
        // The program is only for GitHub.
        assert_eq!(sent(&format!("http://{at}/mira/shop.git"), program("echo username=mira; echo password=made-up")).0, [WINDOW]);
    }

    fn put(folder: &Path, name: &str, text: &str) {
        fs::create_dir_all(folder.join(name).parent().unwrap()).unwrap();
        fs::write(folder.join(name), text).unwrap();
    }

    fn read(folder: &Path, name: &str) -> String {
        fs::read_to_string(folder.join(name)).unwrap_or_default()
    }

    /// Everything in the last commit of a project.
    fn files(root: &str) -> Vec<String> {
        let mut all: Vec<String> = last_files(root).unwrap().into_iter().collect();
        all.sort();
        all
    }

    #[test]
    fn a_folder_that_the_project_around_it_ignores_is_not_a_part_of_it() {
        let (_dir, root) = repo();
        let top_of = Path::new(&root);
        put(top_of, ".gitignore", "built/\n");
        put(top_of, "built/app/main.txt", "x");
        put(top_of, "web/index.txt", "x");
        assert!(commit_all(&root, top_of, "More", None).unwrap());
        let [app, web] = ["built/app", "web"].map(|name| top_of.join(name).display().to_string());
        assert_eq!((git_info(&app), top(&app)), (GitInfo::default(), None));
        assert_eq!(git_info(&app).needs(&BranchMode::Current, false, false), Some(Needs::Git));
        let part = git_info(&web);
        assert!(part.part && part.committed() && !git_info(&root).part);
        // Git answers with a folder's long name, also when it was asked with a short one such as RUNNER~1.
        assert_eq!((around(&web), top(&web)), (around(&root), top(&root)));
        // Its own project is what the button makes for it.
        start_git(&app).unwrap();
        assert!(git_info(&app).repo && !git_info(&app).part);
        assert_eq!(around(&app), app.to_lowercase().replace('/', if cfg!(windows) { "\\" } else { "/" }));
    }

    #[test]
    fn a_project_with_submodules_is_worked_on_in_its_own_folder() {
        let (dir, root) = repo();
        let lib = dir.path().join("lib").display().to_string();
        put(Path::new(&lib), "lib.txt", "lib\n");
        assert_eq!(git(&lib, &["init", "-q", "-b", "main"]).code, 0);
        assert!(commit_all(&lib, Path::new(&lib), "Lib", None).unwrap());
        assert!(!git_info(&root).modules);
        assert_eq!(git(&root, &["-c", "protocol.file.allow=always", "submodule", "--quiet", "add", &lib, "vendor/lib"]).code, 0);
        assert!(commit_all(&root, Path::new(&root), "Add it", None).unwrap());
        let info = git_info(&root);
        assert!(info.modules && !info.dirty);
        assert_eq!([(false, true), (true, false)].map(|(checked, apart)| info.needs(&BranchMode::Current, checked, apart)), [Some(Needs::Modules), None]);
        assert_eq!(left_behind(&root), ["vendor/lib/ (a submodule)"]);
        // The task leaves it as it is.
        let (copy, branch) = (dir.path().join("copies/1"), "agent-room/x/1");
        copy_of(&root, &copy, branch).unwrap();
        assert!(take_in_projects(&copy).is_empty() && !commit_all(&root, &copy, "TASK-1", Some("main")).unwrap());
        // Copied from the project's folder, its files say where the history is from there. That must not stop other work.
        for name in [".git", "lib.txt"] {
            fs::copy(Path::new(&root).join("vendor/lib").join(name), copy.join("vendor/lib").join(name)).unwrap();
        }
        put(&copy, "new.txt", "new");
        assert!(commit_all(&root, &copy, "TASK-1", Some("main")).unwrap() && changed_inside(&copy, true).is_empty());
        assert!(git(&copy.display().to_string(), &["ls-files", "--stage", "vendor/lib"]).output.starts_with("160000"));
        // Fetched there, it is a real one, and what changes in it can't go in.
        remove_copy(&root, &copy, branch, false);
        copy_of(&root, &copy, branch).unwrap();
        let place = copy.display().to_string();
        assert_eq!(git(&place, &["-c", "protocol.file.allow=always", "submodule", "--quiet", "update", "--init"]).code, 0);
        assert!(take_in_projects(&copy).is_empty() && changed_inside(&copy, true).is_empty());
        put(&copy, "vendor/lib/lib.txt", "changed\n");
        assert_eq!(changed_inside(&copy, true), ["vendor/lib"]);
        let inner = copy.join("vendor/lib").display().to_string();
        assert_eq!(with_identity(&inner, &["commit", "-qam", "Mine"]).code, 0);
        assert_eq!((changed_inside(&copy, true), changed_inside(&copy, false)), (vec!["vendor/lib".to_owned()], vec![]));
        remove_copy(&root, &copy, branch, false);
        assert!(!copy.exists() && !has_branch(&root, branch) && Path::new(&root).join("vendor/lib/lib.txt").exists());
    }

    /// What a link in a copy leads to is somebody's real project.
    #[test]
    fn a_project_behind_a_link_keeps_its_history() {
        let (dir, root) = repo();
        let make = |name: &str| {
            let place = dir.path().join(name);
            put(&place, "x.txt", "x\n");
            let at = place.display().to_string();
            assert_eq!(git(&at, &["init", "-q", "-b", "main"]).code, 0);
            assert!(commit_all(&at, &place, "Mine", None).unwrap());
            place
        };
        let other = make("other");
        // One that the project itself has only the commit of.
        let inner = make("project/inner");
        assert_eq!((git(&root, &["add", "inner"]).code, with_identity(&root, &["commit", "-qm", "With it"]).code), (0, 0));
        let (copy, branch) = (dir.path().join("copies/1"), "agent-room/x/1");
        copy_of(&root, &copy, branch).unwrap();
        fs::remove_dir(copy.join("inner")).unwrap();
        for (real, name) in [(&other, "shared"), (&inner, "inner")] {
            crate::links::link(real, &copy.join(name)).unwrap();
        }
        put(&copy, "packages/new.txt", "new");
        crate::links::link(dir.path(), &copy.join("packages/all")).unwrap();
        assert_eq!(take_in_projects(&copy), Vec::<String>::new());
        assert!(commit_all(&root, &copy, "TASK-1", Some("main")).unwrap());
        for place in [&other, &inner] {
            assert_eq!(git(&place.display().to_string(), &["log", "--format=%s"]).output.trim(), "Mine");
        }
        let known = git(&copy.display().to_string(), &["ls-tree", "-r", "HEAD"]).output;
        assert!(known.contains("packages/new.txt"), "{known}");
        // Elsewhere, a link is a small file of its own for Git, so it goes in like one.
        if cfg!(windows) {
            assert!(!known.contains("shared") && known.contains(&head(&inner.display().to_string()).unwrap()), "{known}");
        }
        remove_copy(&root, &copy, branch, false);
        assert!(!copy.exists() && other.join(".git/HEAD").exists() && inner.join(".git/HEAD").exists() && other.join("x.txt").exists());
    }

    #[test]
    fn work_beside_the_tasks_branch_is_never_lost() {
        let (dir, root) = repo();
        let (copy, branch) = (dir.path().join("copies/1"), "agent-room/x/1");
        let place = copy.display().to_string();
        let commit = |name: &str, text: &str| {
            put(&copy, name, text);
            assert_eq!((git(&place, &["add", "--all"]).code, with_identity(&place, &["commit", "-qm", name]).code), (0, 0));
        };
        let stay = |anyhow: bool| stay_on_branch(&root, &copy, branch, Some("refs/heads/main"), "TASK-1", anyhow).unwrap();
        copy_of(&root, &copy, branch).unwrap();
        commit("one.txt", "1\n");
        // It only looked at how it was before, and changed something else there.
        for back in ["HEAD~1", "main"] {
            assert_eq!(git(&place, &["checkout", "-q", "--detach", back]).code, 0);
            put(&copy, "note.txt", back);
            assert!(stay(false) && branch_of(&place).as_deref() == Some(branch));
            assert_eq!((read(&copy, "one.txt").as_str(), read(&copy, "note.txt").as_str()), ("1\n", back));
        }
        fs::remove_file(copy.join("note.txt")).unwrap();
        // The same when it was stopped there.
        assert_eq!(git(&place, &["checkout", "-q", "HEAD~1"]).code, 0);
        assert!(keep_copy(&root, &copy, branch, "TASK-1: unfinished"));
        copy_of(&root, &copy, branch).unwrap();
        assert_eq!(read(&copy, "one.txt"), "1\n");
        // It worked on there, and both fit together.
        assert_eq!(git(&place, &["checkout", "-q", "HEAD~1"]).code, 0);
        commit("two.txt", "2\n");
        put(&copy, "three.txt", "3\n");
        assert!(stay(false) && commit_all(&root, &copy, "TASK-1", Some("main")).unwrap());
        assert_eq!(files(&place), [".gitignore", "a.txt", "one.txt", "three.txt", "two.txt"]);
        // They don't fit together, so its agent has to say how they do. After a stop nobody can.
        assert_eq!(git(&place, &["checkout", "-q", "main"]).code, 128, "the project is on it");
        assert_eq!(git(&place, &["checkout", "-q", "--detach", "main"]).code, 0);
        commit("one.txt", "other\n");
        assert!(!stay(false) && !is_merging(&place) && read(&copy, "one.txt") == "other\n");
        assert!(keep_copy(&root, &copy, branch, "TASK-1: unfinished"));
        copy_of(&root, &copy, branch).unwrap();
        assert_eq!((read(&copy, "one.txt").as_str(), read(&copy, "two.txt").as_str()), ("other\n", "2\n"));
        assert_eq!(git(&place, &["log", "--full-history", "--format=%s", "--", "one.txt"]).output.lines().filter(|line| *line == "one.txt").count(), 2);
        // It was in the middle of a rebase.
        put(Path::new(&root), "two.txt", "theirs\n");
        assert!(commit_all(&root, Path::new(&root), "Theirs", None).unwrap());
        assert_ne!(with_identity(&place, &["rebase", "main"]).code, 0);
        put(&copy, "four.txt", "4\n");
        assert!(keep_copy(&root, &copy, branch, "TASK-1: unfinished") && !copy.exists());
        copy_of(&root, &copy, branch).unwrap();
        assert_eq!(["one.txt", "three.txt", "four.txt"].map(|name| read(&copy, name)), ["other\n", "3\n", "4\n"]);
        assert!(!has_marks(&read(&copy, "two.txt")) && !read(&copy, "two.txt").is_empty());
    }

    #[test]
    fn a_merge_that_an_agent_left_open_is_noticed() {
        let (dir, root) = repo();
        let top_of = Path::new(&root);
        put(top_of, "about.txt", "<<<<<<< mine\n=======\n>>>>>>> theirs\n");
        assert!(commit_all(&root, top_of, "How it looks", None).unwrap());
        let (copy, branch) = (dir.path().join("copies/1"), "agent-room/x/1");
        let place = copy.display().to_string();
        copy_of(&root, &copy, branch).unwrap();
        for (folder, text) in [(copy.as_path(), "mine\n"), (top_of, "theirs\n")] {
            put(folder, "a.txt", text);
            assert!(commit_all(&root, folder, text.trim(), None).unwrap());
        }
        put(&copy, "about.txt", "More.\n<<<<<<< mine\n=======\n>>>>>>> theirs\n");
        assert!(commit_all(&root, &copy, "More", None).unwrap() && unsettled(&copy, "main").is_empty());
        assert_ne!(with_identity(&place, &["merge", "main"]).code, 0);
        assert_eq!(unsettled(&copy, "main"), ["a.txt"]);
        // Recorded as it was, and committed as it was.
        assert_eq!(git(&place, &["add", "--all"]).code, 0);
        assert_eq!(unsettled(&copy, "main"), ["a.txt"]);
        assert_eq!(with_identity(&place, &["commit", "-qm", "Both"]).code, 0);
        assert_eq!(unsettled(&copy, "main"), ["a.txt"]);
        put(&copy, "a.txt", "both\n");
        assert!(unsettled(&copy, "main").is_empty());
    }

    /// Git would forget it as soon as any task is done, and with it what is only recorded there.
    #[test]
    fn a_copy_of_the_users_own_that_is_away_is_not_forgotten() {
        let (dir, root) = repo();
        let (own, away) = (dir.path().join("drive/own"), dir.path().join("unplugged"));
        assert_eq!(git(&root, &["worktree", "add", "--quiet", "-b", "mine", &own.display().to_string()]).code, 0);
        put(&own, "staged.txt", "x\n");
        assert_eq!(git(&own.display().to_string(), &["add", "staged.txt"]).code, 0);
        fs::rename(dir.path().join("drive"), &away).unwrap();
        let (copy, branch) = (dir.path().join("copies/1"), "agent-room/x/1");
        copy_of(&root, &copy, branch).unwrap();
        remove_copy(&root, &copy, branch, false);
        assert!(!has_branch(&root, branch));
        // Somebody cleared the app's folder away. Its task still gets a copy.
        copy_of(&root, &copy, branch).unwrap();
        fs::remove_dir_all(dir.path().join("copies")).unwrap();
        copy_of(&root, &copy, branch).unwrap();
        remove_copy(&root, &copy, branch, false);
        fs::rename(&away, dir.path().join("drive")).unwrap();
        assert_eq!(git(&own.display().to_string(), &["status", "--porcelain"]).output, "A  staged.txt\n");
        assert_eq!(git(&root, &["worktree", "list"]).output.lines().count(), 2);
    }

    #[test]
    fn a_copy_starts_from_the_branch_its_work_goes_into() {
        let (dir, root) = repo();
        start_branch(&root, "elsewhere").unwrap();
        put(Path::new(&root), "elsewhere.txt", "x");
        assert!(commit_all(&root, Path::new(&root), "Elsewhere", None).unwrap());
        let (copy, branch) = (dir.path().join("copies/1"), "agent-room/x/1");
        copy_of(&root, &copy, branch).unwrap();
        assert!(copy.join("a.txt").exists() && !copy.join("elsewhere.txt").exists());
        remove_copy(&root, &copy, branch, false);
        // One that can't be made leaves nothing.
        assert!(add_copy(&root, &copy, branch, "gone", &Cancel::new()).unwrap_err().to_string().contains("Could not make a copy"));
        assert!(!copy.exists() && !has_branch(&root, branch) && git(&root, &["worktree", "list"]).output.lines().count() == 1);
    }

    #[test]
    fn a_project_that_an_agent_made_in_its_copy_goes_in_with_its_files() {
        let (dir, root) = repo();
        let (copy, branch) = (dir.path().join("copies/1"), "agent-room/x/1");
        copy_of(&root, &copy, branch).unwrap();
        for name in ["app", "app/inner", "empty", "taken"] {
            put(&copy, &format!("{name}/made.txt"), name);
            let place = copy.join(name).display().to_string();
            assert_eq!(git(&place, &["init", "-q"]).code, 0);
            if name != "empty" {
                assert_eq!((git(&place, &["add", "made.txt"]).code, with_identity(&place, &["commit", "-qm", "Mine"]).code), (0, 0));
            }
        }
        // It recorded one of them itself, which only keeps the number of its commit.
        assert_eq!(git(&copy.display().to_string(), &["add", "taken"]).code, 0);
        assert!(commit_all(&root, &copy, "TASK-1", Some("main")).unwrap());
        merge(&root, branch, Some("main"), "Merge TASK-1").unwrap();
        assert_eq!(files(&root), [".gitignore", "a.txt", "app/inner/made.txt", "app/made.txt", "empty/made.txt", "taken/made.txt"]);
        assert_eq!(read(Path::new(&root), "app/inner/made.txt"), "app/inner");
        // In the user's own folder it is theirs.
        let own = Path::new(&root).join("own");
        put(&own, "x.txt", "x");
        assert_eq!(git(&own.display().to_string(), &["init", "-q"]).code, 0);
        let _ = commit_all(&root, Path::new(&root), "Mine", None);
        assert!(own.join(".git").exists());
    }

    #[test]
    fn a_file_that_is_not_in_git_is_never_written_over() {
        let (dir, root) = repo();
        let top_of = Path::new(&root);
        put(top_of, ".gitignore", "*.local\ndata/\nplace\n");
        assert!(commit_all(&root, top_of, "Rules", None).unwrap());
        for (name, text) in [("keys.local", "mine\n"), ("same.local", "same\n"), ("data/mine.txt", "mine\n"), ("place", "mine\n")] {
            put(top_of, name, text);
        }
        let task = |name: &str, made: &[(&str, &str)]| {
            let (copy, branch) = (dir.path().join("copies").join(name), format!("agent-room/x/{name}"));
            copy_of(&root, &copy, &branch).unwrap();
            for (name, text) in made {
                put(&copy, name, text);
                assert_eq!(git(&copy.display().to_string(), &["add", "--force", name]).code, 0);
            }
            assert!(commit_all(&root, &copy, name, Some("main")).unwrap());
            let result = merge(&root, &branch, Some("main"), name);
            remove_copy(&root, &copy, &branch, false);
            result
        };
        let refused = task("1", &[("keys.local", "theirs\n"), ("new.txt", "x\n")]).unwrap_err();
        assert!(refused.contains("keys.local is in the folder already, but not in Git"), "{refused}");
        assert_eq!((read(top_of, "keys.local").as_str(), top_of.join("new.txt").exists()), ("mine\n", false));
        assert!(task("2", &[("data", "a file\n")]).unwrap_err().starts_with("data/mine.txt is in the folder"));
        assert!(task("3", &[("place/new.txt", "x\n"), ("place/more.txt", "x\n")]).unwrap_err().starts_with("place is in the folder"));
        assert_eq!((read(top_of, "data/mine.txt").as_str(), read(top_of, "place").as_str()), ("mine\n", "mine\n"));
        // Other capitals are the same file on some computers, and Git knows that one.
        put(top_of, "Notes.txt", "1\n");
        assert!(commit_all(&root, top_of, "Notes", None).unwrap());
        let (copy, branch) = (dir.path().join("copies/name"), "agent-room/x/name");
        copy_of(&root, &copy, branch).unwrap();
        assert_eq!(git(&copy.display().to_string(), &["mv", "Notes.txt", "notes.txt"]).code, 0);
        put(&copy, "notes.txt", "2\n");
        assert!(commit_all(&root, &copy, "name", Some("main")).unwrap());
        merge(&root, branch, Some("main"), "name").unwrap();
        assert_eq!(read(top_of, "notes.txt"), "2\n");
        fs::remove_file(top_of.join("notes.txt")).unwrap();
        assert!(commit_all(&root, top_of, "No notes", None).unwrap());
        // The same text can't be lost, and a file beside others is no trouble.
        task("4", &[("same.local", "same\n"), ("data/new.txt", "x\n")]).unwrap();
        assert_eq!((read(top_of, "data/new.txt").as_str(), read(top_of, "data/mine.txt").as_str()), ("x\n", "mine\n"));
        // A folder in Git can become a file.
        fs::remove_file(top_of.join("place")).unwrap();
        put(top_of, "notes/one.txt", "1\n");
        assert!(commit_all(&root, top_of, "Notes", None).unwrap());
        let (copy, branch) = (dir.path().join("copies/5"), "agent-room/x/5");
        copy_of(&root, &copy, branch).unwrap();
        fs::remove_dir_all(copy.join("notes")).unwrap();
        put(&copy, "notes", "all\n");
        assert!(commit_all(&root, &copy, "5", Some("main")).unwrap());
        // Not while there is something else in it, also when Git ignores that.
        put(top_of, "notes/deep/keys.local", "mine\n");
        let refused = merge(&root, branch, Some("main"), "5").unwrap_err();
        assert!(refused.starts_with("notes/deep/keys.local is in the folder already") && read(top_of, "notes/deep/keys.local") == "mine\n", "{refused}");
        fs::remove_dir_all(top_of.join("notes/deep")).unwrap();
        merge(&root, branch, Some("main"), "5").unwrap();
        assert_eq!(read(top_of, "notes"), "all\n");
    }

    #[test]
    fn what_an_agent_did_beside_a_merge_of_its_own_is_kept() {
        let (dir, root) = repo();
        let top_of = Path::new(&root);
        for name in ["a.txt", "b.txt"] {
            put(top_of, name, "one\n");
        }
        commit_all(&root, top_of, "Both", None).unwrap();
        let (copy, branch) = (dir.path().join("copies/1"), "agent-room/x/1");
        copy_of(&root, &copy, branch).unwrap();
        for (folder, text) in [(copy.as_path(), "mine\n"), (top_of, "theirs\n")] {
            for name in ["a.txt", "b.txt"] {
                put(folder, name, text);
            }
            assert!(commit_all(&root, folder, text.trim(), None).unwrap());
        }
        let place = copy.display().to_string();
        assert_ne!(with_identity(&place, &["merge", "main"]).code, 0);
        // It put one file together and wrote another one. Then the run was stopped.
        put(&copy, "a.txt", "both\n");
        put(&copy, "new.txt", "new\n");
        assert!(keep_copy(&root, &copy, branch, "TASK-1: unfinished") && !copy.exists());
        copy_of(&root, &copy, branch).unwrap();
        assert_eq!(["a.txt", "b.txt", "new.txt"].map(|name| read(&copy, name)), ["both\n", "mine\n", "new\n"]);
        // With everything put together, only the commit was missing.
        assert_ne!(with_identity(&place, &["merge", "main"]).code, 0);
        for name in ["a.txt", "b.txt"] {
            put(&copy, name, "both\n");
        }
        assert_eq!(git(&place, &["add", "."]).code, 0);
        assert!(keep_copy(&root, &copy, branch, "TASK-1: unfinished"));
        merge(&root, branch, Some("main"), "Merge TASK-1").unwrap();
        assert_eq!((read(top_of, "b.txt").as_str(), read(top_of, "new.txt").as_str()), ("both\n", "new\n"));
        delete_branch(&root, branch);

        // An agent that goes on to a branch of its own still works for the task.
        copy_of(&root, &copy, branch).unwrap();
        assert_eq!(git(&place, &["switch", "-qc", "feature"]).code, 0);
        put(&copy, "feature.txt", "x\n");
        assert!(keep_copy(&root, &copy, branch, "TASK-1: unfinished"));
        assert_eq!(git(&root, &["show", &format!("{branch}:feature.txt")]).output, "x\n");
    }

    #[test]
    fn packages_anywhere_in_the_project_are_linked_and_stay() {
        let (dir, root) = repo();
        let top_of = Path::new(&root);
        // These rules are for folders, and Git takes a link for a file.
        put(top_of, ".gitignore", "node_modules/\n.venv/\n");
        for name in ["web/index.txt", "services/api/main.txt"] {
            put(top_of, name, "x\n");
        }
        assert!(commit_all(&root, top_of, "Two parts", None).unwrap());
        let packages = ["web/node_modules/x/index.js", "services/api/.venv/lib/x.py"];
        for name in packages {
            put(top_of, name, "real");
        }
        // This one keeps itself out.
        put(top_of, "services/api/.venv/.gitignore", "*\n");
        put(top_of, "private/kept.txt", "kept");
        let (copy, branch) = (dir.path().join("copies/1"), "agent-room/x/1");
        copy_of(&root, &copy, branch).unwrap();
        assert!(packages.iter().all(|name| read(&copy, name) == "real"));
        assert!(left_behind(&root).is_empty(), "{:?}", left_behind(&root));
        assert!(!commit_all(&root, &copy, "TASK-1", Some("main")).unwrap(), "a link is no work");
        put(&copy, "web/new.txt", "new");
        assert!(commit_all(&root, &copy, "TASK-1", Some("main")).unwrap());
        assert_eq!(files(&copy.display().to_string()), [".gitignore", "a.txt", "services/api/main.txt", "web/index.txt", "web/new.txt"]);
        // Also a link that an agent made is only a link.
        crate::links::link(&top_of.join("private"), &copy.join("web/private")).unwrap();
        remove_copy(&root, &copy, branch, false);
        assert!(!copy.exists() && packages.iter().all(|name| read(top_of, name) == "real") && read(top_of, "private/kept.txt") == "kept");
        assert_eq!(git(&root, &["worktree", "list"]).output.lines().count(), 1);
    }

    #[test]
    fn a_copy_that_was_never_finished_is_no_work() {
        let (dir, root) = repo();
        let (copy, branch) = (dir.path().join("copies/1"), "agent-room/x/1");
        // The PC lost power while Git put the files there.
        let half = |without_index: bool| {
            copy_of(&root, &copy, branch).unwrap();
            let about = Path::new(&root).join(".git/worktrees/1");
            fs::write(about.join("locked"), "initializing").unwrap();
            if without_index {
                fs::remove_file(about.join("index")).unwrap();
            }
            fs::remove_file(copy.join("a.txt")).unwrap();
        };
        half(true);
        assert!(!keep_copy(&root, &copy, branch, "TASK-1: unfinished"));
        assert!(!copy.exists() && !has_branch(&root, branch) && git(&root, &["worktree", "list"]).output.lines().count() == 1);
        // What an earlier run made stays.
        copy_of(&root, &copy, branch).unwrap();
        put(&copy, "new.txt", "new");
        assert!(keep_copy(&root, &copy, branch, "TASK-1: unfinished"));
        half(false);
        assert!(keep_copy(&root, &copy, branch, "TASK-1: unfinished") && !copy.exists());
        let (_, resumed) = copy_of(&root, &copy, branch).unwrap();
        assert!(resumed && read(&copy, "new.txt") == "new" && copy.join("a.txt").exists());
    }

    #[test]
    fn a_long_name_is_in_the_copy_too() {
        let (dir, root) = repo();
        let name = format!("{0}/{0}/{0}.txt", "long".repeat(14));
        put(Path::new(&root), &name, "x");
        assert!(commit_all(&root, Path::new(&root), "Long", None).unwrap());
        let copy = dir.path().join("copies").join("a".repeat(60)).join("1");
        assert!(copy.join(&name).display().to_string().len() > 260);
        copy_of(&root, &copy, "agent-room/x/1").unwrap();
        assert_eq!(read(&copy, &name), "x");
        remove_copy(&root, &copy, "agent-room/x/1", false);
        assert!(!copy.exists());
    }
}
