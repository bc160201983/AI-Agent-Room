//! A new project on GitHub, for a room whose folder has no place there yet.
//!
//! The user first sees what would go there and what stays on this PC. Files with passwords never go along.

use super::act::private_place;
use super::gh::send;
use super::{Begun, Hub, busy, read, repo_in, same_folder};
use crate::engine::Engine;
use crate::terminal::{MB, PART, Unsent, all_there, around, changed_inside, commit_first, commit_of, commits, divide_first, ever_there, first_files, forget_recorded, git_info, has_branch, has_history, has_recorded, is_ignored, is_readable, is_recorded, is_unfinished, is_untouched, last_files, leave_out, main_branch, only_commit, origin, parts, push_first, record_first, remove_old_lock, settle, start_git, steps, take_back, top, uncommitted, unknown_files, weight};
use crate::trouble::{Outcome, Trouble, fail};
use agent_room_agents::find::on_path;
use agent_room_core::model::Room;
use serde::Serialize;
use serde_json::json;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::time::SystemTime;

/// GitHub takes no file above this size.
const LARGEST: u64 = 100 * MB;
/// GitHub asks for less than this in a repository.
pub const MOST: u64 = 10 * 1024 * MB;
/// And it works best below this. Above it, the user sees what is large and can leave it out.
pub const ADVISED: u64 = 1024 * MB;
/// Each agent gets a copy of the project, so more than this doesn't go into Git without the user having thought about it.
/// A device doesn't wait for more either.
pub(super) const COPIED: u64 = 2048 * MB;
/// A folder is only named as a large one from this size.
const HEAVY: u64 = 10 * MB;
/// The message of a first commit that the app makes.
const FIRST: &str = "First version";
/// Folders that programs fill by themselves.
const PACKAGES: [&str; 6] = ["node_modules", ".venv", "venv", "__pycache__", ".gradle", ".dart_tool"];

/// The project to make.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NewRepo {
    pub name: String,
    pub about: String,
    pub public: bool,
    /// Folders and files that the user leaves on this PC.
    pub without: Vec<String>,
}

/// Why something stays on this PC.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Why {
    Private,
    Large,
    OwnProject,
    Packages,
    /// The user wants it to stay.
    Chosen,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LeftOut {
    pub name: String,
    pub why: Why,
}

/// A folder or a file that takes much of a project's space.
#[derive(Clone, Debug, PartialEq)]
pub struct Heavy {
    pub name: String,
    pub bytes: u64,
    pub files: usize,
    pub folder: bool,
}

/// What would go to GitHub from a room.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct First {
    /// The account that is signed in.
    pub me: String,
    /// The name that suits the folder.
    pub name: String,
    /// The project's own folder. A room without one gets a project that starts on GitHub.
    pub folder: Option<String>,
    /// The room's folder is only a part of the project.
    pub part: bool,
    pub branch: String,
    /// What is in Git already. With nothing there, the files go as a first commit.
    pub commits: usize,
    pub files: usize,
    pub bytes: u64,
    /// In how many parts it is sent, one after the other.
    pub parts: usize,
    /// Some of these parts are on GitHub already.
    pub begun: bool,
    /// What is large in a large project, the largest first. A folder is there, and so is what is large inside it.
    #[serde(skip)]
    pub heavy: Vec<Heavy>,
    /// Changed files that aren't committed. They don't go along.
    pub waiting: usize,
    pub left_out: Vec<LeftOut>,
    /// What .gitignore gets, so that they stay here.
    #[serde(skip)]
    pub rules: Vec<String>,
    /// The commit that was looked through. Only this one and those before it go.
    #[serde(skip)]
    pub tip: String,
}

/// A project that was made.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Created {
    pub repo: String,
    /// The project is on GitHub, but something after that didn't work.
    pub problem: Option<String>,
}

/// A name the way GitHub writes it: other characters become a line.
pub fn repo_name(text: &str) -> String {
    let mut name = String::new();
    for c in text.trim().chars() {
        let c = if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') { c } else { '-' };
        if c != '-' || !name.ends_with('-') {
            name.push(c);
        }
    }
    let name = name.trim_matches('-');
    let name = name.strip_suffix(".git").unwrap_or(name);
    if name.chars().all(|c| c == '.') { String::new() } else { name.chars().take(100).collect() }
}

/// A line of .gitignore for exactly this file or folder.
fn rule(path: &str) -> String {
    let mut line = String::from("/");
    for c in path.chars() {
        if matches!(c, '*' | '?' | '[' | ']' | '\\') || c == ' ' {
            line.push('\\');
        }
        line.push(c);
    }
    line
}

/// Whether a file stays here: the name to show, the line for .gitignore, and why. `without` is what the user leaves out.
fn stays(path: &str, all: &HashSet<&str>, without: &[String], size: impl Fn() -> u64) -> Option<(String, String, Why)> {
    let chosen = |name: &str| without.iter().any(|one| one == name);
    let mut start = 0;
    for part in path.split('/') {
        let end = start + part.len();
        let (before, here) = (&path[..start], &path[..end]);
        if end < path.len() {
            if chosen(here) {
                return Some((here.into(), format!("{}/", rule(here)), Why::Chosen));
            }
            if PACKAGES.contains(&part) {
                return Some((here.into(), format!("{part}/"), Why::Packages));
            }
            if part == "target" && all.contains(format!("{before}Cargo.toml").as_str()) {
                return Some((here.into(), format!("{}/", rule(here)), Why::Packages));
            }
            if part.starts_with('.') && private_place(here) {
                return Some((here.into(), format!("{}/", rule(here)), Why::Private));
            }
        }
        start = end + 1;
    }
    if let Some(inner) = path.strip_suffix('/') {
        return Some((inner.into(), format!("{}/", rule(inner)), Why::OwnProject));
    }
    if private_place(path) {
        return Some((path.into(), rule(path), Why::Private));
    }
    if chosen(path) {
        return Some((path.into(), rule(path), Why::Chosen));
    }
    (size() > LARGEST).then(|| (path.into(), rule(path), Why::Large))
}

/// Adds lines to a folder's .gitignore, and leaves what is there as it is.
fn ignore(folder: &str, rules: &[String]) -> Outcome<()> {
    if rules.is_empty() {
        return Ok(());
    }
    let path = Path::new(folder).join(".gitignore");
    let old = fs::read(&path).unwrap_or_default();
    let end = if old.windows(2).any(|two| two == b"\r\n") { "\r\n" } else { "\n" };
    let mut text = if old.is_empty() || old.ends_with(b"\n") { String::new() } else { end.into() };
    for rule in rules {
        text += rule;
        text += end;
    }
    let written = fs::OpenOptions::new().create(true).append(true).open(&path).and_then(|mut file| file.write_all(text.as_bytes()));
    written.map_err(|error| Trouble::Message(format!("Could not write .gitignore: {error}")))
}

/// Whether the app may work with Git in a folder now.
fn free(engine: &Engine, own: &str) -> Outcome<()> {
    if on_path("git").is_none() {
        return fail("Git isn’t installed on this PC. Get it from git-scm.com, then try again.");
    }
    if !Path::new(own).is_dir() {
        return fail("This room’s folder is no longer on the PC.");
    }
    if busy(engine, own) {
        return fail("Agents are still working in this folder. Try again when they are done.");
    }
    if !is_readable(own) && Path::new(own).ancestors().any(has_history) {
        return fail("Git can’t read this folder, although it has a Git history. Run git status in it to see why.");
    }
    Ok(())
}

fn size(folder: &str, name: &str) -> u64 {
    Path::new(folder).join(name).symlink_metadata().map_or(0, |about| about.len())
}

/// The folders and files that take much of the space, the largest first.
fn heavy(files: &[(String, u64)]) -> Vec<Heavy> {
    let least = HEAVY.max(files.iter().map(|(_, size)| size).sum::<u64>() / 200);
    let mut folders: HashMap<&str, (u64, usize)> = HashMap::new();
    for (path, size) in files {
        for (at, _) in path.match_indices('/') {
            let folder = folders.entry(&path[..at]).or_default();
            *folder = (folder.0 + size, folder.1 + 1);
        }
    }
    let folders = folders.into_iter().map(|(name, (bytes, files))| Heavy { name: name.into(), bytes, files, folder: true });
    let files = files.iter().map(|(name, bytes)| Heavy { name: name.clone(), bytes: *bytes, files: 1, folder: false });
    let mut all: Vec<Heavy> = folders.chain(files).filter(|one| one.bytes >= least).collect();
    // A folder comes before what is in it, also when that is all it has.
    all.sort_by(|a, b| b.bytes.cmp(&a.bytes).then(a.name.len().cmp(&b.name.len())).then(a.name.cmp(&b.name)));
    all.truncate(200);
    all
}

/// A large size in words.
pub(super) fn large(bytes: u64) -> String {
    if bytes < 1024 * MB { format!("{} MB", bytes / MB) } else { format!("{:.1} GB", bytes as f64 / (1024 * MB) as f64) }
}

/// Where most of a project's space goes, as a sentence.
fn mostly(heavy: &[Heavy]) -> String {
    let names: Vec<String> = heavy.iter().filter(|one| !one.name.contains('/')).take(3).map(|one| format!("{} ({})", one.name, large(one.bytes))).collect();
    match &names[..] {
        [] => String::new(),
        [one] => format!(" Most of it is in {one}."),
        [some @ .., last] => format!(" Most of it is in {} and {last}.", some.join(", ")),
    }
}

/// Files that can go into a commit and what stays out, with the lines for .gitignore.
fn sorted(folder: &str, found: &[String], all: &HashSet<&str>, without: &[String]) -> (Vec<(String, u64)>, Vec<LeftOut>, Vec<String>) {
    let mut files = vec![];
    let mut out: BTreeMap<(Why, String), String> = BTreeMap::new();
    for path in found {
        if let Some((name, rule, why)) = stays(path, all, without, || size(folder, path)) {
            out.insert((why, name), rule);
        } else {
            files.push((path.clone(), size(folder, path)));
        }
    }
    let (mut left_out, mut rules) = (vec![], vec![]);
    for ((why, name), rule) in out {
        left_out.push(LeftOut { name, why });
        if !rules.contains(&rule) {
            rules.push(rule);
        }
    }
    (files, left_out, rules)
}

/// What became of a folder that agents need copies of.
#[derive(Clone, Debug, PartialEq)]
pub enum Readied {
    /// All of it is committed, except these.
    Done(Vec<LeftOut>),
    /// It is so large that the user first says what stays out. Nothing has changed yet. Up to `most` bytes can go.
    Large { first: First, most: u64 },
}

/// Commits everything in a folder, so that each agent can get its own copy of the project. A folder that isn't in Git yet
/// is put there. Nothing leaves this PC. Files with passwords, very large ones and what programs fill by themselves stay
/// out, and .gitignore says so. So does what the user has `chosen`, which is None until the user was asked.
pub fn save_all(engine: &Engine, own: &str, chosen: Option<&[String]>) -> Outcome<Readied> {
    free(engine, own)?;
    let folder = top(own).unwrap_or_else(|| own.to_owned());
    let lock = engine.git_turn("", &folder);
    let _turn = super::locked(&lock);
    // Whoever had the turn before may have committed all of it.
    let git = git_info(own);
    if git.repo && git.branch.is_none() {
        return fail("The folder isn’t on a branch right now. Switch to the branch with the work first.");
    }
    if is_unfinished(&folder) {
        return fail("A merge or something like it was begun in this folder and isn’t finished. Finish it or call it off first.");
    }
    let everything = first_files(&folder)?;
    let all: HashSet<&str> = everything.iter().map(String::as_str).collect();
    // What is in the last commit already stays there. What is only recorded for the next one doesn't have to, and what the
    // user has just taken out of Git counts as new.
    let mut known = if git.commits { last_files(&folder)? } else { HashSet::new() };
    if git.commits {
        for name in unknown_files(&folder)? {
            known.remove(&name);
        }
    }
    let found: Vec<String> = everything.iter().filter(|name| !known.contains(*name)).cloned().collect();
    let without = chosen.unwrap_or_default();
    let (files, mut left_out, rules) = sorted(&folder, &found, &all, without);
    let bytes: u64 = files.iter().map(|(_, size)| size).sum();
    let inner: Vec<&str> = left_out.iter().filter(|one| !git.commits && one.why == Why::OwnProject).map(|one| one.name.as_str()).collect();
    if !inner.is_empty() {
        let more = if inner.len() > 5 { format!(" and {} more", inner.len() - 5) } else { String::new() };
        return fail(format!("This folder has projects with a Git history of their own in it: {}{more}. The agents’ copies would be without them. Open one of them as the project folder, or put what doesn’t belong to this project into a file named .gitignore, then try again.", inner.iter().take(5).copied().collect::<Vec<_>>().join(", ")));
    }
    // A first commit is divided, so GitHub could take it later. A later one isn't.
    let most = if git.commits { COPIED } else { MOST };
    if bytes > if chosen.is_some() { most } else { COPIED } {
        let heavy = heavy(&files);
        return Ok(Readied::Large { first: First { files: files.len(), bytes, heavy, folder: Some(folder), ..Default::default() }, most });
    }
    start_git(&folder)?;
    ignore(&folder, &rules)?;
    let new = if git.commits {
        // Here .gitignore is enough. Files beside them that are in the commits already must not go.
        record(&folder, &[], &known, without)?;
        let new = is_recorded(&folder);
        if new {
            commit_first(&folder, "Work so far")?;
        }
        new
    } else {
        first_version(&folder, &left_out, without)?;
        true
    };
    // A commit here can't have what isn't committed inside a submodule.
    let inside = if git.commits { changed_inside(Path::new(&folder), false) } else { vec![] };
    if !new && !inside.is_empty() {
        return fail(format!("What changed is inside {}, a Git submodule of this project. Commit it in that folder first, then try again.", inside.join(", ")));
    }
    left_out.extend(inside.into_iter().map(|name| LeftOut { name, why: Why::OwnProject }));
    Ok(Readied::Done(left_out))
}

/// Commits everything in a folder for the first time, except what stays out. A large project becomes several commits.
fn first_version(folder: &str, left_out: &[LeftOut], chosen: &[String]) -> Outcome<()> {
    let without: Vec<&str> = left_out.iter().map(|one| one.name.as_str()).collect();
    let (since, by_user) = (SystemTime::now(), has_recorded(folder));
    let commit = || record(folder, &without, &HashSet::new(), chosen).and_then(|()| commit_first(folder, FIRST));
    // The app may have been closed while Git was at this.
    let done = commit().or_else(|problem| if remove_old_lock(folder, since) { commit() } else { Err(problem) });
    if done.is_err() && !by_user {
        // The user may name something in .gitignore before the next time.
        forget_recorded(folder);
    }
    done?;
    divide_first(folder, FIRST)
}

/// Records everything in a folder for a commit, except what stays out. `known` is in the commits already. A file with
/// passwords that .gitignore doesn't keep out stops it, and so does something the user leaves out.
fn record(folder: &str, without: &[&str], known: &HashSet<String>, chosen: &[String]) -> Outcome<()> {
    let recorded = record_first(folder, without)?;
    let all: HashSet<&str> = recorded.iter().map(String::as_str).collect();
    // Someone may have recorded them before, and a .gitignore deeper in the project can ask for them again.
    let out: Vec<&str> = recorded.iter().filter(|name| !known.contains(*name) && stays(name, &all, chosen, || size(folder, name)).is_some()).map(String::as_str).collect();
    leave_out(folder, &out)?;
    if let Some(name) = out.iter().find(|name| private_place(name) && !is_ignored(folder, name)) {
        return fail(format!("{name} looks like a file with passwords or keys, and .gitignore doesn’t keep it out. Nothing was committed. Put it there, then try again."));
    }
    // What is in the commits of a project already stays there, also inside a folder that the user leaves out.
    let asked = |one: &&String| without.contains(&one.as_str()) || out.iter().any(|name| name.strip_prefix(one.as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with('/')));
    match chosen.iter().filter(asked).find(|name| !is_ignored(folder, name)) {
        Some(name) => fail(format!("A .gitignore deeper in the project asks for {name}, so it wouldn’t stay on this PC. Nothing was committed. Change that file, then try again.")),
        None => Ok(()),
    }
}

/// Why a project is too large for GitHub, when it is.
pub(super) fn too_much(first: &First) -> Option<String> {
    (first.commits == 0 && first.bytes > MOST).then(|| format!("This folder has {}, and GitHub asks for less than 10 GB in a repository.{}", large(first.bytes), mostly(&first.heavy)))
}

/// The same name for a folder, however it is written. Windows has a short form too, and Git gives the long one.
fn one_name(folder: &str) -> String {
    around(&fs::canonicalize(folder).map_or_else(|_| folder.to_owned(), |real| real.display().to_string()))
}

fn address(repo: &str) -> String {
    format!("https://github.com/{repo}.git")
}

impl Hub {
    /// What would go to GitHub from a room, or why it can't. Nothing changes, here or there.
    pub fn first(&self, room: Option<&str>) -> Outcome<First> {
        let room = room.map(|id| self.store.room(id)?.ok_or_else(|| Trouble::Message("This room is gone.".into()))).transpose()?;
        if let Some(room) = room.as_deref() {
            self.start_over(room);
        }
        let mut first = self.look(room.as_deref(), &[])?;
        // When not even the first part arrived, the project there is still empty.
        first.begun = first.begun && room.as_deref().and_then(|room| self.repo_of_room(room)).and_then(|repo| self.overview_now(&repo).ok()).is_some_and(|overview| !overview.branch.is_empty());
        first.me = read::me(&*self.gh)?;
        Ok(first)
    }

    /// `without` is what the user leaves on this PC.
    fn look(&self, room: Option<&Room>, without: &[String]) -> Outcome<First> {
        let Some(own) = room.and_then(|room| room.workspace_path.as_deref()).filter(|folder| !folder.is_empty()) else {
            return Ok(First { name: room.map(|room| repo_name(&room.name)).unwrap_or_default(), ..Default::default() });
        };
        free(&*self.engine()?, own)?;
        let git = git_info(own);
        let folder = top(own).unwrap_or_else(|| own.to_owned());
        let name = repo_name(&Path::new(&folder).file_name().unwrap_or_default().to_string_lossy());
        let mut first = First { name, part: !same_folder(&folder, own), folder: Some(folder.clone()), branch: "main".into(), ..Default::default() };
        if git.repo {
            // What was begun goes on with the same branch, whatever the folder is on by now.
            let begun = self.begun(&folder);
            let Some(branch) = begun.clone().filter(|branch| has_branch(&folder, branch)).or_else(|| main_branch(&folder)) else { return fail("The folder isn’t on a branch right now. Switch to the branch with the work first.") };
            first.commits = commits(&folder, &branch);
            first.begun = begun.is_some();
            first.branch = branch;
        }
        if first.commits > 0 {
            // Agents can go on in the folder while it is sent. What they commit then wasn't looked through, so it doesn't go.
            first.tip = commit_of(&folder, &first.branch).ok_or_else(|| Trouble::Message("Git can’t read the commits in this folder.".into()))?;
            let there = ever_there(&folder, &first.tip)?;
            // The user chose what stays here while nothing was committed yet.
            if let Some(name) = without.iter().find(|out| there.iter().any(|name| name.strip_prefix(out.as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with('/')))) {
                return fail(format!("This folder was committed meanwhile, with {name} in it. Nothing was sent. Open this form again."));
            }
            if let Some(name) = there.into_iter().find(|name| private_place(name)) {
                return fail(format!("{name} looks like a file with passwords or keys, and it is in the commits on {}. They would put it on GitHub, even when the file is gone now. Take it out of the commits first.", first.branch));
            }
            first.bytes = weight(&folder, &first.tip, None).unwrap_or(0);
            if first.bytes > MOST {
                return fail(format!("The commits on {} take {}, and GitHub asks for less than 10 GB in a repository. A copy of this folder without its hidden .git folder can go there, without the history. The app then lets you choose what stays here.", first.branch, large(first.bytes)));
            }
            first.parts = first.bytes.div_ceil(PART).max(1) as usize;
            first.waiting = uncommitted(&folder);
            return Ok(first);
        }
        let found = first_files(&folder)?;
        let all: HashSet<&str> = found.iter().map(String::as_str).collect();
        let files;
        (files, first.left_out, first.rules) = sorted(&folder, &found, &all, without);
        (first.files, first.bytes, first.parts) = (files.len(), files.iter().map(|(_, size)| size).sum(), parts(files.iter().map(|(_, size)| *size)).len());
        if first.bytes > ADVISED {
            first.heavy = heavy(&files);
        }
        Ok(first)
    }

    /// Takes back what the app has committed for a sending of which nothing arrived, such as when the app was closed. The
    /// user can then still leave something out.
    fn start_over(&self, room: &Room) -> Option<()> {
        let folder = top(room.workspace_path.as_deref()?)?;
        let begun = super::locked(&self.state).saved.begun.get(&one_name(&folder)).filter(|begun| begun.own).cloned()?;
        let repo = self.repo_of_room(room).filter(|repo| self.is_copy(room.workspace_path.as_deref(), repo))?;
        let engine = self.engine().ok()?;
        // Nothing is on its way while this has the turn, so what GitHub says stays true.
        let (sends, commits) = (engine.git_turn("push ", &folder), engine.git_turn("", &folder));
        let _sends = sends.try_lock().ok()?;
        self.refresh(&repo).ok().filter(|overview| overview.branch.is_empty())?;
        let _commits = commits.try_lock().ok()?;
        if busy(&engine, &folder) {
            return None;
        }
        // The app may have been closed before it could note what it had committed.
        let done = match Some(begun.tip).filter(|tip| !tip.is_empty()).or_else(|| only_commit(&folder, &begun.branch, FIRST)) {
            // Someone may have gone on from there. Then the old state of a file is only in the commit.
            Some(tip) => is_untouched(&folder, &tip) && take_back(&folder, &begun.branch, &tip),
            None => {
                // Only the app had recorded something, so the user can still name a file in .gitignore.
                if commit_of(&folder, &begun.branch).is_none() {
                    forget_recorded(&folder);
                }
                true
            }
        };
        if done {
            self.note_begun(&folder, None);
        }
        Some(())
    }

    /// The branch of a folder whose first sending was begun and isn't finished.
    pub(super) fn begun(&self, folder: &str) -> Option<String> {
        let key = one_name(folder);
        let begun = super::locked(&self.state).saved.begun.get(&key).cloned()?;
        if all_there(folder, &begun.branch, &begun.tip) {
            // The user sent the rest without this app.
            self.note_begun(folder, None);
            return None;
        }
        Some(begun.branch)
    }

    pub(super) fn note_begun(&self, folder: &str, begun: Option<Begun>) {
        let mut state = super::locked(&self.state);
        let key = one_name(folder);
        if state.saved.begun.get(&key) != begun.as_ref() {
            match begun {
                Some(begun) => state.saved.begun.insert(key, begun),
                None => state.saved.begun.remove(&key),
            };
            // Without it, only the button to go on is missing after a restart.
            let _ = self.save(&state);
        }
    }

    /// Which part of a folder is on its way to GitHub right now, and how many there are. None while it goes at once.
    pub fn part(&self, folder: &str) -> Option<(usize, usize)> {
        super::locked(&self.state).parts.get(&one_name(folder)).copied()
    }

    /// Makes a project on GitHub, sends the room's folder there and connects the room to it.
    pub fn create(&self, room: Option<&str>, new: &NewRepo) -> Outcome<Created> {
        let name = repo_name(&new.name);
        if name.is_empty() {
            return fail("Give the repository a name first.");
        }
        let found = room.map(|id| self.store.room(id)?.ok_or_else(|| Trouble::Message("This room is gone.".into()))).transpose()?;
        // The folder is looked at again, because it may have changed while the user read what would go.
        let first = self.look(found.as_deref(), &new.without)?;
        if let Some(why) = too_much(&first) {
            return fail(format!("{why} Leave out what doesn’t belong there, then try again."));
        }
        if let Some(other) = first.folder.as_deref().and_then(origin) {
            return match repo_in(&other) {
                Some(repo) if other.to_lowercase().contains("github.com") => fail(format!("This folder already belongs to {repo} on GitHub.")),
                _ => fail("This folder’s project already has a place outside GitHub, named origin in Git. The app doesn’t change that."),
            };
        }
        // Nothing is made for commits that can't go.
        let plan = first.folder.as_deref().filter(|_| first.commits > 0).map(|folder| steps(folder, &first.tip, None)).transpose()?;
        let about = new.about.split_whitespace().collect::<Vec<_>>().join(" ");
        let made = send(&*self.gh, "POST", "user/repos", &json!({ "name": name, "description": about, "private": !new.public, "auto_init": first.folder.is_none() })).map_err(|problem| match problem.to_string() {
            text if text.contains("already exists") => Trouble::Message(format!("You already have a repository named {name}. Choose another name, or connect the room to that one.")),
            _ => problem,
        })?;
        let Some(repo) = made["full_name"].as_str().and_then(repo_in) else { return fail("GitHub sent an answer this app can’t read. Look on github.com whether the repository is there.") };
        // From here on the project exists, so whatever goes wrong is told beside it.
        let know = || self.follow(&repo, first.folder.clone()).and_then(|repo| room.map_or(Ok(()), |room| self.connect(room, Some(&repo))));
        let sent = first.folder.as_deref().map_or(Ok(()), |folder| {
            settle(folder, &address(&repo))?;
            super::locked(&self.state).folders.retain(|_, (known, _)| known.is_some());
            // The room knows its project before anything is sent, which can take hours. Then it can say how far it is, and
            // go on later. GitHub may not have the new project in its lists yet, so this is done again afterwards.
            let _ = know();
            self.bring(folder, &first, plan, &repo, &about, &new.without)
        });
        let known = know();
        if first.folder.is_some() && known.is_ok() {
            let _ = self.refresh(&repo);
        }
        Ok(Created { repo, problem: sent.and(known).err().map(|problem| problem.to_string()) })
    }

    /// Sends a room's folder to the project it belongs to, which is still empty or has only some of its parts.
    pub fn send_first(&self, room: &str, without: &[String]) -> Outcome<()> {
        let Some(found) = self.store.room(room)? else { return fail("This room is gone.") };
        let Some(repo) = self.repo_of_room(&found).filter(|repo| self.is_copy(found.workspace_path.as_deref(), repo)) else { return fail("This room’s folder isn’t connected to a project on GitHub.") };
        let first = self.look(Some(&found), without)?;
        if let Some(why) = too_much(&first) {
            return fail(format!("{why} Leave out what doesn’t belong there, then try again."));
        }
        let overview = self.refresh(&repo)?;
        if !overview.branch.is_empty() && !first.begun {
            return fail(format!("{repo} isn’t empty any more. Nothing was sent."));
        }
        self.bring(first.folder.as_deref().unwrap_or_default(), &first, None, &repo, &overview.about, without)?;
        self.refresh(&repo).map(|_| ())
    }

    fn bring(&self, folder: &str, first: &First, plan: Option<Vec<String>>, repo: &str, about: &str, chosen: &[String]) -> Outcome<()> {
        let engine = self.engine()?;
        // The user could leave something out, and can again when nothing arrives. What they recorded themselves is theirs.
        let own = first.commits == 0 && !has_recorded(folder);
        let begun = |tip: &str| Begun { branch: first.branch.clone(), tip: tip.into(), own };
        let tip = if first.commits > 0 {
            first.tip.clone()
        } else {
            if own {
                self.note_begun(folder, Some(begun("")));
            }
            let tip = self.commit_all(&engine, folder, first, repo, about, chosen);
            if own {
                self.note_begun(folder, tip.as_ref().ok().map(|tip| begun(tip)));
            }
            tip?
        };
        // Agents can work in the folder while it is sent, which can take hours. Only what was committed by now goes.
        let sends = engine.git_turn("push ", folder);
        let _sends = super::locked(&sends);
        // Whoever had the turn before may have taken the commits back.
        if commit_of(folder, &first.branch).is_none() {
            return fail("This folder changed meanwhile. Send it again.");
        }
        let key = one_name(folder);
        let told = |part: usize, of: usize| {
            if of > 1 {
                // From the first part on, the project on GitHub isn't empty any more. This says that the rest is missing.
                if super::locked(&self.state).saved.begun.get(&key).is_none_or(|begun| begun.tip != tip) {
                    self.note_begun(folder, Some(begun(&tip)));
                }
                super::locked(&self.state).parts.insert(key.clone(), (part, of));
            }
        };
        let sent = push_first(folder, &first.branch, &tip, &self.gh.for_git(), plan, &told);
        super::locked(&self.state).parts.remove(&key);
        let Err(Unsent { why, nothing }) = sent else {
            self.note_begun(folder, None);
            return Ok(());
        };
        // Who has the other turn may be waiting for this one, so this doesn't wait. The form tries again later.
        let commits = engine.git_turn("", folder);
        if nothing
            && own
            && let Ok(_commits) = commits.try_lock()
            && !busy(&engine, folder)
            // Someone may have changed files meanwhile. Then the old state of them is only in the commit.
            && is_untouched(folder, &tip)
            && take_back(folder, &first.branch, &tip)
        {
            self.note_begun(folder, None);
        }
        Err(why)
    }

    /// Commits a folder for the first time, and returns the last commit.
    fn commit_all(&self, engine: &Engine, folder: &str, first: &First, repo: &str, about: &str, chosen: &[String]) -> Outcome<String> {
        let lock = engine.git_turn("", folder);
        let _turn = super::locked(&lock);
        if commits(folder, &first.branch) > 0 {
            return fail("This folder was committed meanwhile. Send it again.");
        }
        ignore(folder, &first.rules)?;
        if first.files == 0 {
            let text = format!("# {}\n{}", super::short(repo), if about.is_empty() { String::new() } else { format!("\n{about}\n") });
            fs::write(Path::new(folder).join("README.md"), text).map_err(|error| Trouble::Message(format!("Could not write README.md: {error}")))?;
        }
        first_version(folder, &first.left_out, chosen)?;
        commit_of(folder, &first.branch).ok_or_else(|| Trouble::Message("Git can’t read the commits in this folder.".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_a_name_the_way_github_does() {
        for (typed, name) in [("Night Sky", "Night-Sky"), ("  shop & more!  ", "shop-more"), ("a.b_c", "a.b_c"), ("tool.git", "tool"), ("..", ""), ("", ""), ("Café", "Caf"), ("خانه", "")] {
            assert_eq!(repo_name(typed), name, "{typed}");
        }
        assert_eq!(repo_name(&"a".repeat(140)).len(), 100);
    }

    #[test]
    fn keeps_the_lines_of_gitignore() {
        let dir = tempfile::tempdir().unwrap();
        let (folder, file) = (dir.path().display().to_string(), dir.path().join(".gitignore"));
        ignore(&folder, &[]).unwrap();
        assert!(!file.exists());
        ignore(&folder, &["/.env".into()]).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "/.env\n");
        fs::write(&file, "a\r\nb").unwrap();
        ignore(&folder, &["/.env".into(), "node_modules/".into()]).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "a\r\nb\r\n/.env\r\nnode_modules/\r\n");
    }
}
