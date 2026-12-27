//! What the user changes on GitHub. Nothing in here runs before the user presses the button for it.

use super::gh::{Call, Gh, send};
use super::read::Pull;
use crate::files::is_private;
use crate::terminal::{ahead, commit_here, git_info, new_commits, new_there, push};
use crate::trouble::{Outcome, Trouble, fail, pattern};
use agent_room_agents::Cancel;
use agent_room_core::context::js_len;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

/// GitHub takes at most this much.
const LONGEST: usize = 65_000;
const SUMS: &str = "SHA256SUMS.txt";

fn written(text: &str) -> Outcome<&str> {
    let text = text.trim();
    if text.is_empty() {
        return fail("Write something first.");
    }
    if js_len(text) > LONGEST { fail("This text is too long for GitHub.") } else { Ok(text) }
}

fn titled(title: &str) -> Outcome<&str> {
    let title = title.trim();
    if title.is_empty() {
        return fail("Write a title first.");
    }
    if js_len(title) > 250 { fail("This title is too long for GitHub.") } else { Ok(title) }
}

/// Answers an issue or a pull request.
pub fn comment(gh: &dyn Gh, repo: &str, number: u64, text: &str) -> Outcome<()> {
    send(gh, "POST", &format!("repos/{repo}/issues/{number}/comments"), &json!({ "body": written(text)? })).map(|_| ())
}

/// Gives an issue exactly these labels.
pub fn label(gh: &dyn Gh, repo: &str, number: u64, labels: &[String]) -> Outcome<()> {
    send(gh, "PUT", &format!("repos/{repo}/issues/{number}/labels"), &json!({ "labels": labels })).map(|_| ())
}

pub fn add_label(gh: &dyn Gh, repo: &str, number: u64, label: &str) -> Outcome<()> {
    send(gh, "POST", &format!("repos/{repo}/issues/{number}/labels"), &json!({ "labels": [label] })).map(|_| ())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    #[default]
    Completed,
    NotPlanned,
    Duplicate,
}

pub fn close(gh: &dyn Gh, repo: &str, number: u64, reason: Reason) -> Outcome<()> {
    send(gh, "PATCH", &format!("repos/{repo}/issues/{number}"), &json!({ "state": "closed", "state_reason": reason })).map(|_| ())
}

pub fn reopen(gh: &dyn Gh, repo: &str, number: u64) -> Outcome<()> {
    send(gh, "PATCH", &format!("repos/{repo}/issues/{number}"), &json!({ "state": "open" })).map(|_| ())
}

pub fn new_issue(gh: &dyn Gh, repo: &str, title: &str, text: &str, labels: &[String]) -> Outcome<u64> {
    let made = send(gh, "POST", &format!("repos/{repo}/issues"), &json!({ "title": titled(title)?, "body": text.trim(), "labels": labels }))?;
    made["number"].as_u64().ok_or_else(|| Trouble::Message("GitHub didn’t say which number the issue got. Look at the list.".into()))
}

/// A pull request to make.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewPull {
    pub title: String,
    pub text: String,
    pub branch: String,
    pub base: String,
    /// The room whose work it is. Its branch goes to GitHub first.
    pub room: Option<String>,
    pub draft: bool,
}

/// A name for passwords and keys, or a file in a folder that programs keep them in, such as .ssh.
pub(super) fn private_place(path: &str) -> bool {
    let mut parts = path.rsplit('/');
    parts.next().is_some_and(is_private) || parts.any(|folder| folder.starts_with('.') && is_private(folder))
}

fn private_words(name: &str) -> String {
    format!("{name} looks like a file with passwords or keys, and this would put it on GitHub. Add it to .gitignore, or take it out of the commits on this branch. Then try again.")
}

/// Why the commits in a folder should not go to GitHub by themselves.
pub(crate) fn keeps_private(folder: &str) -> Outcome<()> {
    match new_commits(folder)?.iter().find(|name| private_place(name)) {
        Some(name) => fail(private_words(name)),
        None => Ok(()),
    }
}

/// Brings the work in a folder to GitHub, on its branch. Changes that are not committed yet are committed first.
pub fn share(folder: &str, new: &NewPull, settings: &[String]) -> Outcome<()> {
    let git = git_info(folder);
    if !git.committed() {
        return fail("This room’s folder has no Git history to make a pull request from.");
    }
    let Some(branch) = git.branch.as_deref() else { return fail("The folder isn’t on a branch right now. Switch to the branch with the work first.") };
    if branch != new.branch {
        return fail(format!("The folder is on {branch} now, not on {}. Switch to that branch first.", new.branch));
    }
    if git.origin.is_none() {
        return fail("This folder isn’t connected to GitHub yet. Add your GitHub repository as origin first.");
    }
    if let Some(name) = new_there(folder)?.iter().find(|name| private_place(name)) {
        return fail(private_words(name));
    }
    if git.dirty {
        commit_here(folder, new.title.trim())?;
    } else if !ahead(folder, &new.base) {
        return fail(format!("Nothing on {branch} is different from {} yet.", new.base));
    }
    push(folder, branch, settings, &Cancel::new())
}

pub fn new_pull(gh: &dyn Gh, repo: &str, new: &NewPull) -> Outcome<u64> {
    let title = titled(&new.title)?;
    if new.branch.is_empty() || new.base.is_empty() {
        return fail("Choose a branch first.");
    }
    if new.branch == new.base {
        return fail(format!("The work is on {} itself, so there is nothing to compare. A pull request needs a branch of its own.", new.base));
    }
    let made = send(gh, "POST", &format!("repos/{repo}/pulls"), &json!({ "title": title, "body": new.text.trim(), "head": new.branch, "base": new.base, "draft": new.draft }))?;
    made["number"].as_u64().ok_or_else(|| Trouble::Message("GitHub didn’t say which number the pull request got. Look at the list.".into()))
}

/// Merges exactly the commit that the user looked at. When something was added since, GitHub says no.
pub fn merge(gh: &dyn Gh, repo: &str, number: u64, head: &str, way: &str) -> Outcome<()> {
    pattern!(COMMIT, r"^[0-9a-f]{40,64}$");
    if !COMMIT.is_match(head) || !matches!(way, "merge" | "squash" | "rebase") {
        return fail("Open the pull request again, then merge it.");
    }
    send(gh, "PUT", &format!("repos/{repo}/pulls/{number}/merge"), &json!({ "sha": head, "merge_method": way })).map(|_| ())
}

pub fn set_pull(gh: &dyn Gh, repo: &str, number: u64, open: bool) -> Outcome<()> {
    send(gh, "PATCH", &format!("repos/{repo}/pulls/{number}"), &json!({ "state": if open { "open" } else { "closed" } })).map(|_| ())
}

/// What the agents in a workstream are asked when the user wants something changed.
pub fn wanted(pull: &Pull, text: &str) -> Outcome<String> {
    Ok(format!("Pull request #{} ({}) needs changes before it can be merged:\n\n{}", pull.line.number, pull.line.title, written(text)?))
}

// --- Releases

/// A release that is being written. It stays on this PC until the user publishes it or saves it as a draft on GitHub.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewRelease {
    pub tag: String,
    pub title: String,
    /// The branch it is made from.
    pub from: String,
    pub notes: String,
    /// The agent that wrote the notes, as long as nobody changed them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<agent_room_core::model::ProviderId>,
    /// What the agent wrote them from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
    /// Files on this PC.
    pub files: Vec<String>,
    pub pre: bool,
}

pub fn good_tag(tag: &str) -> bool {
    pattern!(TAG, r"^[0-9A-Za-z][0-9A-Za-z._+-]{0,79}$");
    TAG.is_match(tag) && !tag.contains("..") && !tag.ends_with(".lock") && !tag.ends_with('.')
}

fn sum(path: &Path) -> Outcome<String> {
    let mut file = File::open(path)?;
    let (mut hash, mut piece) = (Sha256::new(), vec![0; 1 << 20]);
    loop {
        match file.read(&mut piece)? {
            0 => return Ok(hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect()),
            read => hash.update(&piece[..read]),
        }
    }
}

/// The files of a release: there, small enough, and each with a name of its own.
pub fn checked(files: &[String]) -> Outcome<Vec<(PathBuf, String, u64)>> {
    let mut found: Vec<(PathBuf, String, u64)> = Vec::new();
    for file in files {
        let path = PathBuf::from(file);
        let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        let Some(about) = path.metadata().ok().filter(|about| about.is_file() && path.is_absolute()) else { return fail(format!("{name} is no longer in its folder.")) };
        if file.contains('#') {
            return fail(format!("GitHub’s program can’t send a file with # in its path: {name}"));
        }
        if about.len() == 0 || about.len() >= 2 << 30 {
            return fail(format!("GitHub takes files up to 2 GB that aren’t empty. {name} is not one."));
        }
        if name.eq_ignore_ascii_case(SUMS) || found.iter().any(|(_, other, _)| other.eq_ignore_ascii_case(&name)) {
            return fail(format!("There would be two files with the name {name}."));
        }
        found.push((path, name, about.len()));
    }
    Ok(found)
}

/// Makes the release on GitHub, for everyone or as a draft. GitHub's program sends the files first and shows the release
/// only when all of them arrived. `room` is an empty folder for the list of checksums.
pub fn release(gh: &dyn Gh, repo: &str, new: &NewRelease, draft: bool, room: &Path, cancel: &Cancel) -> Outcome<()> {
    if !good_tag(&new.tag) {
        return fail("Write a version first, such as v1.2.0.");
    }
    let title = titled(if new.title.trim().is_empty() { &new.tag } else { &new.title })?;
    let files = checked(&new.files)?;
    let mut args: Vec<String> = ["release", "create", &new.tag, "--repo", repo, "--target", &new.from, "--title", title, "--notes-file", "-"].map(str::to_owned).to_vec();
    if new.pre {
        args.push("--prerelease".into());
    }
    if draft {
        args.push("--draft".into());
    }
    if !files.is_empty() {
        let mut sums = String::new();
        for (path, name, _) in &files {
            if cancel.is_set() {
                return Err(Trouble::Stopped);
            }
            sums += &format!("{}  {name}\n", sum(path)?);
            args.push(path.display().to_string());
        }
        std::fs::create_dir_all(room)?;
        let list = room.join(SUMS);
        std::fs::write(&list, sums)?;
        args.push(list.display().to_string());
    }
    gh.run(&Call { args, input: new.notes.trim().as_bytes().to_vec(), upload: true }, cancel).map(|_| ())
}

/// Lets everyone see a release that is a draft on GitHub.
pub fn publish(gh: &dyn Gh, repo: &str, tag: &str) -> Outcome<()> {
    if !good_tag(tag) {
        return fail("This draft has no version yet. Give it one on GitHub first.");
    }
    let args = ["release", "edit", tag, "--repo", repo, "--draft=false"].map(str::to_owned).to_vec();
    gh.run(&Call { args, ..Default::default() }, &Cancel::new()).map(|_| ())
}

/// The next version after a release, as a start for the user.
pub fn next_tag(last: &str) -> String {
    pattern!(LAST, r"^(.*?)(\d+)$");
    match LAST.captures(last).and_then(|found| Some((found[1].to_owned(), found[2].parse::<u64>().ok()? + 1))) {
        Some((start, number)) => format!("{start}{number}"),
        None => "v0.1.0".into(),
    }
}

pub(crate) fn numbered(made: u64) -> Value {
    json!({ "number": made })
}
