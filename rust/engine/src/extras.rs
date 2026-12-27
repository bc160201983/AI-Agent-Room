//! What a task makes in places that Git ignores, such as a finished installer. It can't go in with the task's branch, so
//! it is copied to the same place in the project before the task's own copy goes. When only the task's branch is kept, it
//! is set aside for the task's next copy.

use crate::files::starts_programs;
use crate::links::{is_link, is_linked, is_there};
use crate::stream::some_of;
use crate::terminal::{ignored, leads_away};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// For one task. More than this is better made in the project's own folder.
const MOST_FILES: usize = 2000;
const MOST_BYTES: u64 = 1024 * 1024 * 1024;
/// Files of one folder that are named one by one.
const FEW: usize = 3;
/// Folders that programs fill by themselves, and fill again when they are gone.
const CACHES: [&str; 14] = ["__pycache__", ".pytest_cache", ".mypy_cache", ".ruff_cache", ".gradle", ".dart_tool", ".next", ".nuxt", ".turbo", ".cache", ".parcel-cache", ".vite", ".svelte-kit", "obj"];
/// Installed packages. A copy uses the project's own, so they belong there.
const PACKAGES: [&str; 3] = ["node_modules", ".venv", "venv"];

#[derive(Debug, Default, PartialEq)]
pub(crate) struct Extras {
    pub brought: Vec<String>,
    /// What stays out, because the project has something else there, it is too much, or it would start programs.
    pub left: Vec<String>,
    /// Everything that was not copied, also what nobody has to hear about. In `left`, a folder can stand for some of it.
    pub out: Vec<String>,
    /// What is in the files that were copied, by their names.
    pub now: HashMap<String, String>,
}

/// Whether a name is one of these, or is in one of their folders, which end with a slash.
pub(crate) fn covers(names: &[String], name: &str) -> bool {
    names.iter().any(|one| one == name || one.ends_with('/') && name.starts_with(one.as_str()))
}

impl Extras {
    /// For the task's report, after another sentence.
    pub fn words(&self) -> String {
        let mut words = String::new();
        if !self.brought.is_empty() {
            words += &format!(" Git ignores {}, so it was copied into the project’s folder as it is.", some_of(&self.brought));
        }
        if !self.left.is_empty() {
            words += &format!(" Git also ignores {}. That stayed out of the project’s folder, because it has its own there, or because it is too large, fills itself or starts programs. If it is needed, have it made there with run_command.", some_of(&self.left));
        }
        words
    }
}

/// Every file in a folder, or the file itself, by its path from `top`. Links are left alone. None when there are too many.
fn files_in(top: &Path, name: &str) -> Option<Vec<PathBuf>> {
    let (mut files, mut open) = (vec![], vec![PathBuf::from(name)]);
    while let Some(at) = open.pop() {
        let Ok(about) = fs::symlink_metadata(top.join(&at)) else { continue };
        if about.is_dir() {
            open.extend(fs::read_dir(top.join(&at)).into_iter().flatten().flatten().map(|item| at.join(item.file_name())));
        } else if about.is_file() {
            files.push(at);
            if files.len() > MOST_FILES {
                return None;
            }
        }
    }
    files.sort();
    Some(files)
}

fn same(one: &Path, other: &Path) -> bool {
    let size = |path: &Path| fs::metadata(path).map(|about| about.len()).ok();
    size(one) == size(other) && size(one).is_some_and(|size| size <= MOST_BYTES) && fs::read(one).ok() == fs::read(other).ok()
}

pub(crate) fn slashes(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn hash_of(path: &Path) -> Option<String> {
    let mut hash = Sha256::new();
    std::io::copy(&mut fs::File::open(path).ok()?, &mut hash).ok()?;
    Some(hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Somebody else's, or filled again by itself: links, caches and installed packages.
fn is_no_work(copy: &Path, plain: &str) -> bool {
    leads_away(copy, plain) || is_linked(&copy.join(plain)) || plain.split('/').any(|part| CACHES.contains(&part))
}

/// Moves a file or a folder to where nothing is. Another program may look at it for a moment.
fn moved(from: &Path, to: &Path) -> bool {
    let there = to.parent().is_some_and(|parent| fs::create_dir_all(parent).is_ok());
    there && (0..3).any(|again| {
        if again > 0 {
            std::thread::sleep(Duration::from_millis(100));
        }
        fs::rename(from, to).is_ok()
    })
}

fn clear(place: &Path) -> bool {
    // On Windows, a link to a folder goes like an empty folder.
    !is_there(place) || if place.is_dir() && !is_link(place) { fs::remove_dir_all(place) } else { fs::remove_file(place).or_else(|_| fs::remove_dir(place)) }.is_ok()
}

/// Takes what Git ignores out of a task's copy, before the copy goes and only its branch stays. Returns what is safe now,
/// and what is lost with the copy.
pub(crate) fn set_aside(copy: &Path, aside: &Path) -> (Vec<String>, Vec<String>) {
    if !copy.join(".git").exists() {
        return Default::default();
    }
    ignored(&copy.display().to_string()).into_iter().partition(|name| {
        let plain = name.trim_end_matches('/');
        if is_no_work(copy, plain) || plain.split('/').any(|part| PACKAGES.contains(&part)) || copy.join(plain).join("CACHEDIR.TAG").exists() {
            return false;
        }
        let (from, to) = (copy.join(plain), aside.join(plain));
        // A folder can't be moved while a program has a file in it open, but its files can be read.
        clear(&to) && (moved(&from, &to) || files_in(copy, plain).is_some_and(|files| files.iter().all(|file| {
            let to = aside.join(file);
            to.parent().is_some_and(|parent| fs::create_dir_all(parent).is_ok()) && fs::copy(copy.join(file), to).is_ok()
        })))
    })
}

/// Puts what was set aside into the task's next copy. What is there already stays.
pub(crate) fn put_back(aside: &Path, copy: &Path) {
    fn back(from: &Path, to: &Path) -> bool {
        if !is_there(to) {
            return moved(from, to);
        }
        let folders = [from, to].iter().all(|path| path.is_dir() && !is_link(path));
        !folders || fs::read_dir(from).into_iter().flatten().flatten().fold(true, |all, item| back(&item.path(), &to.join(item.file_name())) && all)
    }
    if aside.is_dir() && back(aside, copy) {
        let _ = fs::remove_dir_all(aside);
    }
}

/// Copies what is new. A file of the project is only replaced when the task changed exactly that version of it, or when an
/// earlier task brought it and nobody changed it since: `known` has what was in the files before the task's own changes,
/// and `earlier` what the app copied before, both by their names in the project.
pub(crate) fn bring(copy: &Path, project: &Path, known: &HashMap<String, String>, earlier: &HashMap<String, String>) -> Extras {
    let mut extras = Extras::default();
    let (mut count, mut bytes) = (0, 0);
    for name in ignored(&copy.display().to_string()) {
        let plain = name.trim_end_matches('/');
        let from = copy.join(plain);
        if is_no_work(copy, plain) {
            extras.out.push(name);
            continue;
        }
        let mut leave = |name: String| {
            extras.out.push(name.clone());
            extras.left.push(name);
        };
        if plain.split('/').any(|part| PACKAGES.contains(&part)) || from.join("CACHEDIR.TAG").exists() || starts_programs(plain) {
            leave(name);
            continue;
        }
        let new = !is_there(&project.join(plain));
        let Some(files) = files_in(copy, plain) else {
            leave(name);
            continue;
        };
        // Also deeper in a folder: the history of a project, and what programs start by themselves.
        let (inner, files): (Vec<PathBuf>, Vec<PathBuf>) = files.into_iter().partition(|file| file.iter().any(|part| part == ".git"));
        let (starting, files): (Vec<PathBuf>, Vec<PathBuf>) = files.into_iter().partition(|file| starts_programs(&slashes(file)));
        let wanted: Vec<PathBuf> = files.iter().filter(|file| {
            let own = project.join(file);
            if !is_there(&own) {
                return true;
            }
            let name = slashes(file);
            let text = |path: &Path| fs::read_to_string(path).map(|text| text.replace("\r\n", "\n")).ok();
            !same(&copy.join(file), &own) && (known.get(&name).is_some_and(|before| text(&own) == Some(before.replace("\r\n", "\n"))) || earlier.get(&name).is_some_and(|before| hash_of(&own).as_ref() == Some(before)))
        }).cloned().collect();
        let size: u64 = wanted.iter().filter_map(|file| fs::metadata(copy.join(file)).ok()).map(|about| about.len()).sum();
        if count + wanted.len() > MOST_FILES || bytes + size > MOST_BYTES {
            leave(name);
            continue;
        }
        (count, bytes) = (count + wanted.len(), bytes + size);
        let (mut brought, mut left): (Vec<String>, Vec<String>) = (vec![], starting.iter().map(|file| slashes(file)).collect());
        for file in &files {
            let own = project.join(file);
            if wanted.contains(file) {
                let copied = own.parent().is_some_and(|parent| fs::create_dir_all(parent).is_ok()) && fs::copy(copy.join(file), &own).is_ok();
                if copied {
                    extras.now.extend(hash_of(&own).map(|hash| (slashes(file), hash)));
                }
                if copied { &mut brought } else { &mut left }.push(slashes(file));
            } else if !same(&copy.join(file), &own) {
                left.push(slashes(file));
            }
        }
        extras.out.extend(left.iter().cloned().chain(inner.iter().map(|file| slashes(file))));
        let short = |names: Vec<String>, whole: bool| if names.is_empty() || !whole && names.len() <= FEW { names } else { vec![name.clone()] };
        extras.brought.extend(short(brought, new && left.is_empty()));
        extras.left.extend(short(left, false));
    }
    extras
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::links::link;

    #[test]
    fn brings_what_is_new_and_leaves_what_is_there() {
        let dir = tempfile::Builder::new().prefix("50% é ").tempdir().unwrap();
        let [project, copy] = ["project", "copy"].map(|name| dir.path().join(name));
        let write = |top: &Path, name: &str, text: &str| {
            fs::create_dir_all(top.join(name).parent().unwrap()).unwrap();
            fs::write(top.join(name), text).unwrap();
        };
        for top in [&project, &copy] {
            fs::create_dir_all(top).unwrap();
            assert!(std::process::Command::new("git").args(["init", "-q"]).current_dir(top).status().unwrap().success());
            write(top, ".gitignore", "dist/\nout/\ntarget/\n*.local\nnode_modules\n__pycache__/\n.claude/\ntools/\n");
            write(top, "src/a.txt", "a");
        }
        write(&copy, "dist/app.exe", "app");
        write(&copy, "dist/deep/b.dll", "b");
        for (name, before, now) in [("out/old.txt", "mine", "theirs"), ("out/same.txt", "same", "same"), ("one.local", "one\r\n", "one\ntwo\n"), ("two.local", "mine", "new")] {
            write(&project, name, before);
            write(&copy, name, now);
        }
        write(&copy, "out/new.txt", "new");
        write(&copy, "three.local", "three");
        for name in ["target/CACHEDIR.TAG", "target/x.exe", "src/__pycache__/a.pyc", "node_modules/dep/index.js", ".claude/settings.json", "tools/run.txt", "tools/.claude/settings.json", "tools/lib/.git/config", "seen.txt"] {
            write(&copy, name, "x");
        }
        // What a link leads to belongs to somebody else.
        write(&project, "elsewhere/private.txt", "private");
        link(&project.join("elsewhere"), &copy.join("dist/elsewhere")).unwrap();

        let known = HashMap::from([("one.local".to_owned(), "one\n".to_owned()), ("two.local".to_owned(), "other".to_owned())]);
        let extras = bring(&copy, &project, &known, &HashMap::new());
        let sorted = |mut names: Vec<String>| { names.sort(); names };
        assert_eq!(sorted(extras.brought), ["dist/", "one.local", "out/new.txt", "three.local", "tools/run.txt"]);
        assert_eq!(sorted(extras.left), [".claude/", "node_modules/", "out/old.txt", "target/", "tools/.claude/settings.json", "two.local"]);
        assert_eq!(sorted(extras.out), [".claude/", "node_modules/", "out/old.txt", "src/__pycache__/", "target/", "tools/.claude/settings.json", "tools/lib/.git/config", "two.local"]);
        let read = |name: &str| fs::read_to_string(project.join(name)).unwrap_or_default();
        assert_eq!(["dist/app.exe", "dist/deep/b.dll", "out/old.txt", "out/new.txt", "one.local", "two.local", "three.local"].map(read), ["app", "b", "mine", "new", "one\ntwo\n", "mine", "three"]);
        assert!(["dist/elsewhere", "seen.txt", "target", "node_modules", "src/__pycache__", ".claude", "tools/.claude", "tools/lib"].iter().all(|name| !project.join(name).exists()));
        assert_eq!(bring(&copy, &project, &known, &HashMap::new()).brought, Vec::<String>::new());
        assert!(Extras::default().words().is_empty());

        // The next build takes the place of what an earlier one brought, but not of what the user changed since.
        let earlier = extras.now;
        write(&project, "dist/deep/b.dll", "my own");
        for name in ["dist/app.exe", "dist/deep/b.dll"] {
            write(&copy, name, "second");
        }
        let extras = bring(&copy, &project, &HashMap::new(), &earlier);
        assert_eq!((extras.brought, sorted(extras.left)), (vec!["dist/app.exe".to_owned()], [".claude/", "dist/deep/b.dll", "node_modules/", "out/old.txt", "target/", "tools/.claude/settings.json", "two.local"].map(str::to_owned).to_vec()));
        assert_eq!(["dist/app.exe", "dist/deep/b.dll"].map(read), ["second", "my own"]);
    }

    #[test]
    fn waits_for_the_next_copy() {
        let dir = tempfile::Builder::new().prefix("50% é ").tempdir().unwrap();
        let [copy, aside, next, elsewhere] = ["copy", "aside/1", "next", "elsewhere"].map(|name| dir.path().join(name));
        let write = |top: &Path, name: &str, text: &str| {
            fs::create_dir_all(top.join(name).parent().unwrap()).unwrap();
            fs::write(top.join(name), text).unwrap();
        };
        let read = |top: &Path, name: &str| fs::read_to_string(top.join(name)).unwrap_or_default();
        write(&copy, ".gitignore", "dist/\n*.local\nnode_modules/\nobj/\nlinked\n");
        // Without Git, nobody can say what it ignores.
        write(&copy, "dist/app.exe", "app");
        assert_eq!(set_aside(&copy, &aside), (vec![], vec![]));
        assert!(std::process::Command::new("git").args(["init", "-q"]).current_dir(&copy).status().unwrap().success());
        for name in ["dist/deep/b.dll", "src/my.local", "obj/x.o", "node_modules/x/index.js", "seen.txt", "src/main.txt"] {
            write(&copy, name, name);
        }
        write(&elsewhere, "private.txt", "private");
        link(&elsewhere, &copy.join("linked")).unwrap();
        // Left from an earlier time.
        write(&aside, "dist/old.txt", "old");
        write(&aside, "first.local", "first");
        let (safe, lost) = set_aside(&copy, &aside);
        assert_eq!((safe, lost.len()), (vec!["dist/".to_owned(), "src/my.local".into()], 3), "{lost:?}");
        assert!(covers(&lost, "obj/x.o") && !covers(&lost, "dist/app.exe") && !copy.join("dist").exists() && read(&copy, "seen.txt") == "seen.txt" && read(&elsewhere, "private.txt") == "private");

        write(&next, "src/my.local", "newer");
        put_back(&aside, &next);
        assert_eq!(["dist/app.exe", "dist/deep/b.dll", "dist/old.txt", "first.local", "src/my.local"].map(|name| read(&next, name)), ["app", "dist/deep/b.dll", "", "first", "newer"]);
        assert!(!aside.exists());
        put_back(&aside, &next);
    }
}
