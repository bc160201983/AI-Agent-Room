//! A new project on GitHub, for a room whose folder has no place there yet.
//!
//! The user first sees what would go there and what stays on this PC. Files with passwords never go along.

use super::act::private_place;
use super::gh::send;
use super::{Hub, busy, read, repo_in, same_folder};
use crate::engine::Engine;
use crate::terminal::{changed_inside, commit_first, commits, ever_there, first_files, git_info, has_history, is_ignored, is_readable, is_recorded, is_unfinished, last_files, leave_out, main_branch, origin, push_first, record_first, settle, start_git, top, uncommitted, unknown_files};
use crate::trouble::{Outcome, Trouble, fail};
use agent_room_agents::find::on_path;
use agent_room_core::model::Room;
use serde::Serialize;
use serde_json::json;
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::Path;

/// GitHub takes no file above this size.
const LARGEST: u64 = 100 * 1024 * 1024;
/// Nor more than this at once.
const MOST: u64 = 2 * 1024 * 1024 * 1024;
/// Folders that programs fill by themselves.
const PACKAGES: [&str; 6] = ["node_modules", ".venv", "venv", "__pycache__", ".gradle", ".dart_tool"];

/// The project to make.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NewRepo {
    pub name: String,
    pub about: String,
    pub public: bool,
}

/// Why something stays on this PC.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Why {
    Private,
    Large,
    OwnProject,
    Packages,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LeftOut {
    pub name: String,
    pub why: Why,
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
    /// Changed files that aren't committed. They don't go along.
    pub waiting: usize,
    pub left_out: Vec<LeftOut>,
    /// What .gitignore gets, so that they stay here.
    #[serde(skip)]
    pub rules: Vec<String>,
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

/// Whether a file stays here: the name to show, the line for .gitignore, and why.
fn stays(path: &str, all: &HashSet<&str>, size: impl Fn() -> u64) -> Option<(String, String, Why)> {
    let mut start = 0;
    for part in path.split('/') {
        let end = start + part.len();
        let (before, here) = (&path[..start], &path[..end]);
        if end < path.len() {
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
        return fail("Git isn’t installed on this PC. Get it from git-scm.com, then open the app again.");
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

/// Sorts files into those that can go into a commit and those that stay out: how many go, their size, what stays out, and
/// the lines for .gitignore.
fn sorted(folder: &str, found: &[String], all: &HashSet<&str>) -> (usize, u64, Vec<LeftOut>, Vec<String>) {
    let (mut files, mut bytes) = (0, 0);
    let mut out: BTreeMap<(Why, String), String> = BTreeMap::new();
    for path in found {
        let size = || Path::new(folder).join(path).symlink_metadata().map_or(0, |about| about.len());
        if let Some((name, rule, why)) = stays(path, all, size) {
            out.insert((why, name), rule);
        } else {
            files += 1;
            bytes += size();
        }
    }
    let (mut left_out, mut rules) = (vec![], vec![]);
    for ((why, name), rule) in out {
        left_out.push(LeftOut { name, why });
        if !rules.contains(&rule) {
            rules.push(rule);
        }
    }
    (files, bytes, left_out, rules)
}

/// Commits everything in a folder, so that each agent can get its own copy of the project. A folder that isn't in Git yet
/// is put there. Nothing leaves this PC. Files with passwords, very large ones and what programs fill by themselves stay
/// out, and .gitignore says so. Returns those.
pub fn save_all(engine: &Engine, own: &str) -> Outcome<Vec<LeftOut>> {
    free(engine, own)?;
    let git = git_info(own);
    if git.repo && git.branch.is_none() {
        return fail("The folder isn’t on a branch right now. Switch to the branch with the work first.");
    }
    let folder = top(own).unwrap_or_else(|| own.to_owned());
    if is_unfinished(&folder) {
        return fail("A merge or something like it was begun in this folder and isn’t finished. Finish it or call it off first.");
    }
    let lock = engine.git_turn("", &folder);
    let _turn = super::locked(&lock);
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
    let (_, bytes, mut left_out, rules) = sorted(&folder, &found, &all);
    let inner: Vec<&str> = left_out.iter().filter(|one| !git.commits && one.why == Why::OwnProject).map(|one| one.name.as_str()).collect();
    if !inner.is_empty() {
        let more = if inner.len() > 5 { format!(" and {} more", inner.len() - 5) } else { String::new() };
        return fail(format!("This folder has projects with a Git history of their own in it: {}{more}. The agents’ copies would be without them. Open one of them as the project folder, or put what doesn’t belong to this project into a file named .gitignore, then try again.", inner.iter().take(5).copied().collect::<Vec<_>>().join(", ")));
    }
    if bytes > MOST {
        return fail("This folder has more than 2 GB of files that aren’t in Git. Put what doesn’t belong there, such as downloads and build results, into a file named .gitignore, then try again.");
    }
    start_git(&folder)?;
    ignore(&folder, &rules)?;
    // Later, .gitignore is enough. Files beside them that are in the commits already must not go.
    let without: Vec<&str> = left_out.iter().filter(|_| !git.commits).map(|one| one.name.as_str()).collect();
    record(&folder, &without, &known)?;
    let new = !git.commits || is_recorded(&folder);
    if new {
        commit_first(&folder, if git.commits { "Work so far" } else { "First version" })?;
    }
    // A commit here can't have what isn't committed inside a submodule.
    let inside = if git.commits { changed_inside(Path::new(&folder), false) } else { vec![] };
    if !new && !inside.is_empty() {
        return fail(format!("What changed is inside {}, a Git submodule of this project. Commit it in that folder first, then try again.", inside.join(", ")));
    }
    left_out.extend(inside.into_iter().map(|name| LeftOut { name, why: Why::OwnProject }));
    Ok(left_out)
}

/// Records everything in a folder for a commit, except what stays out. `known` is in the commits already. A file with
/// passwords that .gitignore doesn't keep out stops it.
fn record(folder: &str, without: &[&str], known: &HashSet<String>) -> Outcome<()> {
    let recorded = record_first(folder, without)?;
    let all: HashSet<&str> = recorded.iter().map(String::as_str).collect();
    let size = |name: &str| Path::new(folder).join(name).symlink_metadata().map_or(0, |about| about.len());
    // Someone may have recorded them before, and a .gitignore deeper in the project can ask for them again.
    let out: Vec<&str> = recorded.iter().filter(|name| !known.contains(*name) && stays(name, &all, || size(name)).is_some()).map(String::as_str).collect();
    leave_out(folder, &out)?;
    match out.iter().find(|name| private_place(name) && !is_ignored(folder, name)) {
        Some(name) => fail(format!("{name} looks like a file with passwords or keys, and .gitignore doesn’t keep it out. Nothing was committed. Put it there, then try again.")),
        None => Ok(()),
    }
}

fn address(repo: &str) -> String {
    format!("https://github.com/{repo}.git")
}

impl Hub {
    /// What would go to GitHub from a room, or why it can't. Nothing changes, here or there.
    pub fn first(&self, room: Option<&str>) -> Outcome<First> {
        let room = room.map(|id| self.store.room(id)?.ok_or_else(|| Trouble::Message("This room is gone.".into()))).transpose()?;
        let mut first = self.look(room.as_deref())?;
        first.me = read::me(&*self.gh)?;
        Ok(first)
    }

    fn look(&self, room: Option<&Room>) -> Outcome<First> {
        let Some(own) = room.and_then(|room| room.workspace_path.as_deref()).filter(|folder| !folder.is_empty()) else {
            return Ok(First { name: room.map(|room| repo_name(&room.name)).unwrap_or_default(), ..Default::default() });
        };
        free(&*self.engine()?, own)?;
        let git = git_info(own);
        let folder = top(own).unwrap_or_else(|| own.to_owned());
        let name = repo_name(&Path::new(&folder).file_name().unwrap_or_default().to_string_lossy());
        let mut first = First { name, part: !same_folder(&folder, own), folder: Some(folder.clone()), branch: "main".into(), ..Default::default() };
        if git.repo {
            let Some(branch) = main_branch(&folder) else { return fail("The folder isn’t on a branch right now. Switch to the branch with the work first.") };
            first.commits = commits(&folder, &branch);
            first.branch = branch;
        }
        if first.commits > 0 {
            if let Some(name) = ever_there(&folder, &first.branch)?.into_iter().find(|name| private_place(name)) {
                return fail(format!("{name} looks like a file with passwords or keys, and it is in the commits on {}. They would put it on GitHub, even when the file is gone now. Take it out of the commits first.", first.branch));
            }
            first.waiting = uncommitted(&folder);
            return Ok(first);
        }
        let found = first_files(&folder)?;
        let all: HashSet<&str> = found.iter().map(String::as_str).collect();
        (first.files, first.bytes, first.left_out, first.rules) = sorted(&folder, &found, &all);
        if first.bytes > MOST {
            return fail("This folder has more than 2 GB, which is more than GitHub takes at once. Put what doesn’t belong on GitHub into a file named .gitignore, then try again.");
        }
        Ok(first)
    }

    /// Makes a project on GitHub, sends the room's folder there and connects the room to it.
    pub fn create(&self, room: Option<&str>, new: &NewRepo) -> Outcome<Created> {
        let name = repo_name(&new.name);
        if name.is_empty() {
            return fail("Give the repository a name first.");
        }
        let found = room.map(|id| self.store.room(id)?.ok_or_else(|| Trouble::Message("This room is gone.".into()))).transpose()?;
        // The folder is looked at again, because it may have changed while the user read what would go.
        let first = self.look(found.as_deref())?;
        if let Some(other) = first.folder.as_deref().and_then(origin) {
            return match repo_in(&other) {
                Some(repo) if other.to_lowercase().contains("github.com") => fail(format!("This folder already belongs to {repo} on GitHub.")),
                _ => fail("This folder’s project already has a place outside GitHub, named origin in Git. The app doesn’t change that."),
            };
        }
        let about = new.about.split_whitespace().collect::<Vec<_>>().join(" ");
        let made = send(&*self.gh, "POST", "user/repos", &json!({ "name": name, "description": about, "private": !new.public, "auto_init": first.folder.is_none() })).map_err(|problem| match problem.to_string() {
            text if text.contains("already exists") => Trouble::Message(format!("You already have a repository named {name}. Choose another name, or connect the room to that one.")),
            _ => problem,
        })?;
        let Some(repo) = made["full_name"].as_str().and_then(repo_in) else { return fail("GitHub sent an answer this app can’t read. Look on github.com whether the repository is there.") };
        // From here on the project exists, so whatever goes wrong is told beside it.
        let sent = first.folder.as_deref().map_or(Ok(()), |folder| {
            settle(folder, &address(&repo))?;
            super::locked(&self.state).folders.retain(|_, known| known.is_some());
            self.bring(folder, &first, &repo, &about)
        });
        let known = self.follow(&repo, first.folder.clone()).and_then(|repo| room.map_or(Ok(()), |room| self.connect(room, Some(&repo))));
        Ok(Created { repo, problem: sent.and(known).err().map(|problem| problem.to_string()) })
    }

    /// Sends a room's folder to the project it belongs to, which is still empty.
    pub fn send_first(&self, room: &str) -> Outcome<()> {
        let Some(found) = self.store.room(room)? else { return fail("This room is gone.") };
        let Some(repo) = self.repo_of_room(&found).filter(|repo| self.is_copy(found.workspace_path.as_deref(), repo)) else { return fail("This room’s folder isn’t connected to a project on GitHub.") };
        let first = self.look(Some(&found))?;
        let overview = self.refresh(&repo)?;
        if !overview.branch.is_empty() {
            return fail(format!("{repo} isn’t empty any more. Nothing was sent."));
        }
        self.bring(first.folder.as_deref().unwrap_or_default(), &first, &repo, &overview.about)?;
        self.refresh(&repo).map(|_| ())
    }

    fn bring(&self, folder: &str, first: &First, repo: &str, about: &str) -> Outcome<()> {
        let engine = self.engine()?;
        let lock = engine.git_turn("", folder);
        let _turn = super::locked(&lock);
        if first.commits == 0 {
            ignore(folder, &first.rules)?;
            if first.files == 0 {
                let text = format!("# {}\n{}", super::short(repo), if about.is_empty() { String::new() } else { format!("\n{about}\n") });
                fs::write(Path::new(folder).join("README.md"), text).map_err(|error| Trouble::Message(format!("Could not write README.md: {error}")))?;
            }
            let without: Vec<&str> = first.left_out.iter().map(|one| one.name.as_str()).collect();
            record(folder, &without, &HashSet::new())?;
            commit_first(folder, "First version")?;
        }
        push_first(folder, &first.branch, &self.gh.for_git())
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
