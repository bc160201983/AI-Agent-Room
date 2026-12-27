//! Runs commands and Git. Mirrors `electron/services/terminalService.ts` and `gitService.ts`.

use crate::links::{is_linked, is_there, link_packages, unlink_packages};
use crate::trouble::{Outcome, Trouble, fail, pattern};
use agent_room_agents::Cancel;
use agent_room_agents::find::on_path;
use agent_room_agents::process::{self, Heard, Input, Limits, Start};
use agent_room_core::model::BranchMode;
use agent_room_core::rooms::now_ms;
use std::cell::RefCell;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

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
    /// It isn't in Git yet.
    Git,
    /// It is, but without a commit.
    Commit,
    /// It is on no branch that work could go onto.
    Branch,
    /// Copies start from the last commit, so they would be without what has changed since.
    Saving,
}

impl Needs {
    /// Why agents work one at a time.
    pub fn why(self) -> &'static str {
        match self {
            Needs::Git => "the folder isn’t a Git repository, and side by side each agent needs its own copy of the project",
            Needs::Commit => "the project has no commit yet, and side by side each agent needs its own copy of the project",
            Needs::Branch => "the folder isn’t on a Git branch, so work from several copies has no place to go",
            Needs::Saving => "the project has changes that aren’t committed, and each agent’s own copy would be without them",
        }
    }

    /// The button in the workstream's settings that takes care of it.
    pub fn button(self) -> Option<&'static str> {
        match self {
            Needs::Git => Some("Set up Git here"),
            Needs::Commit => Some("Make the first commit"),
            Needs::Saving => Some("Commit the changes"),
            Needs::Branch => None,
        }
    }
}

/// What Git says about a folder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitInfo {
    pub repo: bool,
    pub branch: Option<String>,
    pub origin: Option<String>,
    pub dirty: bool,
    pub commits: bool,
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

    /// What is missing before the orchestrator can let agents work side by side. `apart` says that agents worked in copies
    /// before. Then what they made is in the commits, and other changes in the folder are the user's own.
    pub fn needs(&self, branch: &BranchMode, apart: bool) -> Option<Needs> {
        Some(match () {
            () if !self.repo => Needs::Git,
            () if !self.commits => Needs::Commit,
            () if !self.together(branch) => Needs::Branch,
            () if self.dirty && !apart => Needs::Saving,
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
/// Used only when the repository has no name and email of its own.
/// For what the app does by itself with a task's copy. The project's hooks are for what people do, and an agent can write
/// one: where the project keeps its hooks in a folder of its own, Git would start it here without anyone being asked.
const NO_HOOKS: [&str; 2] = ["-c", "core.hooksPath=/dev/null"];
const FALLBACK_IDENTITY: [&str; 4] = ["-c", "user.name=AI Agent Room", "-c", "user.email=agent-room@localhost"];

/// Runs git directly, never through a shell, so names and paths are never read as commands.
fn git_for(folder: &str, args: &[&str], limit: Duration, cancel: &Cancel) -> Said {
    let Some(program) = on_path("git") else { return Said { code: 1, output: String::new(), errors: "Git is not installed on this computer.".into() } };
    let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
    let mut output = Vec::new();
    // Git can't ask for a password here. Without this it would wait for an answer that never comes.
    let start = Start { program: &program, args: &args, cwd: Some(folder), input: vec![], more_input: false, env: &[("GIT_TERMINAL_PROMPT", "0"), ("LC_ALL", "C"), process::ONLY_INSTALLED], errors: None };
    match process::run(start, &Limits { total: limit, silent: limit, linger: limit }, cancel, |piece| {
        output.extend_from_slice(piece);
        Heard { answered: false, then: Input::Keep }
    }) {
        Ok(ended) => {
            let errors = if ended.timed_out { "Git took too long.".into() } else { ended.errors };
            Said { code: ended.code.filter(|_| !ended.timed_out).unwrap_or(1), output: String::from_utf8_lossy(&output).into_owned(), errors }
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

pub fn git_info(folder: &str) -> GitInfo {
    if folder.is_empty() || !Path::new(folder).exists() || git(folder, &["rev-parse", "--show-toplevel"]).code != 0 {
        return GitInfo::default();
    }
    let answer = |args: &[&str]| Some(git(folder, args)).filter(|said| said.code == 0).map(|said| said.output.trim().to_owned());
    GitInfo {
        repo: true,
        branch: answer(&["symbolic-ref", "--quiet", "--short", "HEAD"]),
        origin: answer(&["remote", "get-url", "origin"]),
        dirty: answer(&["status", "--porcelain", "--untracked-files=normal"]).is_some_and(|text| !text.is_empty()),
        commits: answer(&["rev-parse", "--verify", "--quiet", "HEAD"]).is_some(),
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

/// Publishes the branch to GitHub, or wherever origin points.
pub fn push(folder: &str, name: &str, cancel: &Cancel) -> Outcome<()> {
    let said = git_for(folder, &["push", "--set-upstream", "origin", name], Duration::from_secs(180), cancel);
    if cancel.is_set() { Err(Trouble::Stopped) } else { must("Could not push to GitHub", said) }
}

fn with_identity(folder: &str, args: &[&str]) -> Said {
    let email = git(folder, &["config", "user.email"]);
    let own = email.code == 0 && !email.output.trim().is_empty();
    let args: Vec<&str> = if own { args.to_vec() } else { [&FALLBACK_IDENTITY, args].concat() };
    git(folder, &args)
}

/// Where a folder is inside its repository. Empty for the repository's own folder.
fn inside(folder: &str) -> PathBuf {
    let said = git(folder, &["rev-parse", "--show-prefix"]);
    Path::new(if said.code == 0 { said.output.trim_end_matches(['\r', '\n']) } else { "" }).components().collect()
}

struct Dependency {
    /// Where it is in the repository, as Git writes it.
    name: String,
    /// The repository's own folder.
    top: PathBuf,
    real: PathBuf,
    link: PathBuf,
}

/// The places in a copy where the project's installed packages belong: at its top, and in the folder that is open.
fn dependencies(folder: &str, dir: &Path) -> Vec<Dependency> {
    let inside = inside(folder);
    let depth = inside.components().filter(|part| matches!(part, Component::Normal(_))).count();
    let top = Path::new(folder).ancestors().nth(depth).unwrap_or(Path::new(folder));
    let mut all = Vec::new();
    for place in [Some(PathBuf::new()), Some(inside).filter(|place| !place.as_os_str().is_empty())].into_iter().flatten() {
        for name in DEPENDENCIES {
            let path = place.join(name);
            all.push(Dependency { name: path.to_string_lossy().replace('\\', "/"), top: top.into(), real: top.join(&path), link: dir.join(&path) });
        }
    }
    all
}

fn has_branch(folder: &str, name: &str) -> bool {
    git(folder, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{name}")]).code == 0
}

/// A separate copy of the project on its own branch, made from the folder's latest commit. A branch that is still there
/// holds the task's unfinished work, so the copy goes on from it. Returns the folder to work in, and whether it did that.
pub fn add_copy(folder: &str, dir: &Path, branch: &str) -> Outcome<(PathBuf, bool)> {
    fs::create_dir_all(dir.parent().unwrap_or(dir))?;
    let place = dir.display().to_string();
    let resumed = has_branch(folder, branch);
    let from: &[&str] = if resumed { &["worktree", "add", &place, branch] } else { &["worktree", "add", "-b", branch, &place, "HEAD"] };
    must("Could not make a copy for the task", git(folder, &[&NO_HOOKS, from].concat()))?;
    // Joining the parts one by one adds no separator at the end when there are none.
    let work = inside(folder).components().fold(dir.to_path_buf(), |at, part| at.join(part));
    fs::create_dir_all(&work)?;
    for Dependency { top, real, link, .. } in dependencies(folder, dir) {
        // Only folders Git ignores, so a link is never committed. Without a link, the check runs without it.
        if real.exists() && !is_there(&link) && git(folder, &["check-ignore", "-q", &real.display().to_string()]).code == 0 {
            let _ = link_packages(&real, &link, &top, dir);
        }
    }
    Ok((work, resumed))
}

/// What Git ignores in a folder and isn't in a task's copy: folders end with a slash.
pub fn left_behind(folder: &str) -> Vec<String> {
    let said = git(folder, &["ls-files", "--others", "--ignored", "--exclude-standard", "--directory", "-z"]);
    let linked = |name: &str| name.strip_suffix('/').and_then(|name| name.rsplit('/').next()).is_some_and(|name| DEPENDENCIES.contains(&name));
    said.output.split('\0').filter(|name| !name.is_empty() && !linked(name)).map(str::to_owned).collect()
}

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
    let marked = |file: &&String| fs::read(Path::new(folder).join(file)).is_ok_and(|bytes| {
        let text = String::from_utf8_lossy(&bytes);
        ["<<<<<<< ", ">>>>>>> "].iter().all(|mark| text.lines().any(|line| line.starts_with(mark)))
    });
    files.iter().filter(marked).cloned().collect()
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

/// Commits everything the agent changed in its copy. False when the task has changed nothing. The agent may have committed
/// some of it by itself, so commits that `target`, a branch or a commit, doesn't have count too.
pub fn commit_all(folder: &str, dir: &Path, message: &str, target: Option<&str>) -> Outcome<bool> {
    let place = dir.display().to_string();
    must("Could not record the changes", git(&place, &["add", "--all"]))?;
    // Git takes a link for a file, so a rule for a folder such as node_modules/ doesn't leave it out.
    let links: Vec<String> = dependencies(folder, dir).iter().filter(|d| is_linked(&d.link)).map(|d| format!(":(top,literal){}", d.name)).collect();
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

/// Recording and sending a whole project for the first time can take this long.
const WHOLE: Duration = Duration::from_secs(30 * 60);

/// The project's own folder, for a folder inside it.
pub fn top(folder: &str) -> Option<String> {
    Some(git(folder, &["rev-parse", "--show-toplevel"])).filter(|said| said.code == 0).map(|said| Path::new(said.output.trim()).components().collect::<PathBuf>().display().to_string())
}

/// The branch that a project goes to GitHub with: its main one, or else the one it is on.
pub fn main_branch(folder: &str) -> Option<String> {
    ["main", "master"].into_iter().find(|name| has_branch(folder, name)).map(str::to_owned).or_else(|| git_info(folder).branch)
}

pub fn commits(folder: &str, branch: &str) -> usize {
    git(folder, &["rev-list", "--count", &format!("refs/heads/{branch}")]).output.trim().parse().unwrap_or(0)
}

/// Every file that a branch ever got, also when a later commit takes it away again.
pub fn ever_there(folder: &str, branch: &str) -> Outcome<Vec<String>> {
    let said = git_for(folder, &["log", "--format=", "--name-only", "--diff-filter=ACR", "-z", &format!("refs/heads/{branch}"), "--"], WHOLE, &Cancel::new());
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

/// Records everything in a folder for its first commit, except these. Returns what is recorded.
pub fn record_first(folder: &str, without: &[&str]) -> Outcome<Vec<String>> {
    must("Could not record the files", git_for(folder, &["add", "--all"], WHOLE, &Cancel::new()))?;
    // A file that was recorded before stays recorded, whatever .gitignore says.
    let names: Vec<String> = without.iter().map(|name| format!(":(top,literal){name}")).collect();
    for some in names.chunks(50) {
        let options = ["rm", "-r", "--cached", "--force", "--quiet", "--ignore-unmatch", "--"];
        must("Could not leave out files", git(folder, &options.into_iter().chain(some.iter().map(String::as_str)).collect::<Vec<_>>()))?;
    }
    let said = git_for(folder, &["ls-files", "--cached", "-z"], WHOLE, &Cancel::new());
    let there = said.output.split('\0').filter(|name| !name.is_empty()).map(str::to_owned).collect();
    must("Could not look through the files", said)?;
    Ok(there)
}

pub fn commit_first(folder: &str, message: &str) -> Outcome<()> {
    must("Could not commit the files", with_identity(folder, &["commit", "--quiet", "-m", message]))
}

/// Sends a project to its new place on GitHub. GitHub's program tells Git how to sign in with the account that made the
/// place. When that isn't enough, Git's own sign-in is tried, without opening a window for it.
pub fn push_first(folder: &str, branch: &str, settings: &[String]) -> Outcome<()> {
    let push = |settings: &[String]| {
        let args: Vec<&str> = settings.iter().flat_map(|one| ["-c", one]).chain(["push", "--set-upstream", "origin", branch]).collect();
        git_for(folder, &args, WHOLE, &Cancel::new())
    };
    let said = push(settings);
    let why = |words: &[&str]| said.code != 0 && words.iter().any(|word| said.errors.contains(word));
    if why(&["`workflow` scope", "Authentication failed", "could not read Username", "Repository not found", "error: 403"]) && push(&["credential.interactive=false".into()]).code == 0 {
        return Ok(());
    }
    if why(&["GH007", "email privacy"]) {
        return fail("GitHub refused the commits because they show your email address, which you keep private there. Allow it on GitHub under Settings, Emails, or use GitHub’s noreply address for Git. Then try again.");
    }
    if why(&["GH013", "cannot contain secrets"]) {
        return fail("GitHub found a password or a key inside the files and refused them. Take it out of the commits, then try again.");
    }
    if why(&["file size limit", "GH001"]) {
        return fail("The commits have a file that is larger than the 100 MB GitHub takes. Take it out of them, then try again.");
    }
    must("Could not send the project to GitHub", said)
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

/// Brings a branch into the folder's branch. On a clash the folder is left as it was, and the reason comes back.
pub fn merge(folder: &str, branch: &str, expected: Option<&str>, message: &str) -> Result<(), String> {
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

/// Removes a task's copy, and its branch unless its work is kept. Links are removed first, so the real folders they point
/// to stay.
pub fn remove_copy(folder: &str, dir: &Path, branch: &str, keep_work: bool) {
    // Something still holds a link open. Removing the copy now could reach the real folder, so it waits for the next run.
    if !dependencies(folder, dir).iter().fold(true, |gone, d| unlink_packages(&d.link) && gone) {
        return;
    }
    git(folder, &["worktree", "remove", "--force", &dir.display().to_string()]);
    for _ in 0..3 {
        // A file another program still has open can stop Git.
        if !dir.exists() || fs::remove_dir_all(dir).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    git(folder, &["worktree", "prune"]);
    if !keep_work {
        delete_branch(folder, branch);
    }
}

/// Saves what an agent made so far on its task's branch and removes the copy. False when there was nothing to save.
pub fn keep_copy(folder: &str, dir: &Path, branch: &str, message: &str) -> bool {
    if !dir.join(".git").exists() {
        // A folder that another program held open when its copy was put away. The work is on the branch already.
        remove_copy(folder, dir, branch, true);
        return false;
    }
    // Files with both versions in them are nobody's work. What the task had made was committed before the merge began.
    let place = dir.display().to_string();
    if is_merging(&place) {
        back_to_commit(&place);
    }
    // The folder may be on a commit without a branch, such as during a rebase, so its latest commit is what counts.
    let base = head(folder);
    let save = || commit_all(folder, dir, message, base.as_deref());
    let saved = save().or_else(|error| {
        // A Git that was ended halfway leaves its lock behind. No agent works in this copy any more, so nobody needs it.
        let lock = git(&place, &["rev-parse", "--git-path", "index.lock"]).output;
        if !lock.trim().is_empty() && fs::remove_file(dir.join(lock.trim())).is_ok() { save() } else { Err(error) }
    });
    match saved {
        Ok(kept) => {
            // Without a commit to compare with, the work may be on the branch.
            let kept = kept || base.is_none();
            remove_copy(folder, dir, branch, kept);
            kept
        }
        // Git couldn't save it, such as when it may not sign or the disk is full. This is the only place the work is, so
        // the copy stays and the next run tries again.
        Err(_) => true,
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
        assert_eq!(git_info(&root), GitInfo { repo: true, branch: Some("main".into()), origin: None, dirty: false, commits: true });
        assert_eq!(git_info(&dir.path().display().to_string()), GitInfo::default());
        let modules = Path::new(&root).join("node_modules");
        fs::create_dir(&modules).unwrap();
        fs::write(modules.join("kept.js"), "keep").unwrap();

        let copies = ["one", "two"].map(|name| (dir.path().join("copies").join(name), format!("agent-room/x/{name}")));
        for (path, branch) in &copies {
            add_copy(&root, path, branch).unwrap();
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
        let (work, resumed) = add_copy(&open, &copy, branch).unwrap();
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

        let (work, resumed) = add_copy(&open, &copy, branch).unwrap();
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
            let (work, _) = add_copy(&open, &copy, branch).unwrap();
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
        add_copy(&open, &copy, branch).unwrap();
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
        add_copy(&open, &copy, branch).unwrap();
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
        add_copy(&root, &copy, branch).unwrap();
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
        let (work, resumed) = add_copy(&root, &copy, branch).unwrap();
        assert!(resumed && work.join("new.txt").exists());

        // The user looks at an older commit while the task ends. Its work is still work.
        assert_eq!(git(&root, &["checkout", "-q", "--detach"]).code, 0);
        assert!(keep_copy(&root, &copy, branch, "TASK-1: unfinished") && !copy.exists());
        assert_eq!(branches_under(&root, "agent-room/x/"), ["1"]);
        // A copy that nothing was made in leaves nothing behind.
        let (empty, other) = (dir.path().join("copies/2"), "agent-room/x/2");
        add_copy(&root, &empty, other).unwrap();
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
        add_copy(&root, &copy, branch).unwrap();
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
        assert!(push(&root, "main", &Cancel::new()).unwrap_err().to_string().starts_with("Could not push to GitHub"));
        let origin = dir.path().join("origin").display().to_string();
        fs::create_dir(&origin).unwrap();
        assert_eq!(git(&origin, &["init", "-q", "--bare"]).code, 0);
        assert_eq!(git(&root, &["remote", "add", "origin", &origin]).code, 0);
        push(&root, "main", &Cancel::new()).unwrap();
        assert!(git(&origin, &["log", "--oneline", "main"]).output.contains("Start"));
    }
}
