//! What a task makes in places that Git ignores, such as a finished installer. It can't go in with the task's branch, so
//! it is copied to the same place in the project before the task's own copy goes.

use crate::files::starts_programs;
use crate::links::{is_link, is_linked};
use crate::stream::some_of;
use crate::terminal::ignored;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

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
}

impl Extras {
    /// For the task's report, after another sentence.
    pub fn words(&self) -> String {
        let mut words = String::new();
        if !self.brought.is_empty() {
            words += &format!(" Git ignores {}, so it was copied into the project’s folder as it is.", some_of(&self.brought));
        }
        if !self.left.is_empty() {
            words += &format!(" Git also ignores {}. That stayed out of the project’s folder, because it has its own there, or because it is too large or fills itself. If it is needed, have it made there with run_command.", some_of(&self.left));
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

fn slashes(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// Copies what is new. A file of the project is only replaced when the task changed exactly that version of it: `known`
/// has what was in the files before the task's own changes, by their names in the project.
pub(crate) fn bring(copy: &Path, project: &Path, known: &HashMap<String, String>) -> Extras {
    let mut extras = Extras::default();
    let (mut count, mut bytes) = (0, 0);
    for name in ignored(&copy.display().to_string()) {
        let plain = name.trim_end_matches('/');
        let from = copy.join(plain);
        if is_link(&from) || is_linked(&from) || plain.split('/').any(|part| CACHES.contains(&part)) {
            continue;
        }
        if plain.split('/').any(|part| PACKAGES.contains(&part)) || from.join("CACHEDIR.TAG").exists() || starts_programs(plain) {
            extras.left.push(name);
            continue;
        }
        let new = fs::symlink_metadata(project.join(plain)).is_err();
        let Some(files) = files_in(copy, plain) else {
            extras.left.push(name);
            continue;
        };
        let wanted: Vec<PathBuf> = files.iter().filter(|file| {
            let own = project.join(file);
            if fs::symlink_metadata(&own).is_err() {
                return true;
            }
            let text = |path: &Path| fs::read_to_string(path).map(|text| text.replace("\r\n", "\n")).ok();
            !same(&copy.join(file), &own) && known.get(&slashes(file)).is_some_and(|before| text(&own) == Some(before.replace("\r\n", "\n")))
        }).cloned().collect();
        let size: u64 = wanted.iter().filter_map(|file| fs::metadata(copy.join(file)).ok()).map(|about| about.len()).sum();
        if count + wanted.len() > MOST_FILES || bytes + size > MOST_BYTES {
            extras.left.push(name);
            continue;
        }
        (count, bytes) = (count + wanted.len(), bytes + size);
        let (mut brought, mut left) = (vec![], vec![]);
        for file in &files {
            let own = project.join(file);
            if wanted.contains(file) {
                let copied = own.parent().is_some_and(|parent| fs::create_dir_all(parent).is_ok()) && fs::copy(copy.join(file), &own).is_ok();
                if copied { &mut brought } else { &mut left }.push(slashes(file));
            } else if !same(&copy.join(file), &own) {
                left.push(slashes(file));
            }
        }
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
            write(top, ".gitignore", "dist/\nout/\ntarget/\n*.local\nnode_modules\n__pycache__/\n.claude/\n");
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
        for name in ["target/CACHEDIR.TAG", "target/x.exe", "src/__pycache__/a.pyc", "node_modules/dep/index.js", ".claude/settings.json", "seen.txt"] {
            write(&copy, name, "x");
        }
        // What a link leads to belongs to somebody else.
        write(&project, "elsewhere/private.txt", "private");
        link(&project.join("elsewhere"), &copy.join("dist/elsewhere")).unwrap();

        let known = HashMap::from([("one.local".to_owned(), "one\n".to_owned()), ("two.local".to_owned(), "other".to_owned())]);
        let extras = bring(&copy, &project, &known);
        let sorted = |mut names: Vec<String>| { names.sort(); names };
        assert_eq!(sorted(extras.brought), ["dist/", "one.local", "out/new.txt", "three.local"]);
        assert_eq!(sorted(extras.left), [".claude/", "node_modules/", "out/old.txt", "target/", "two.local"]);
        let read = |name: &str| fs::read_to_string(project.join(name)).unwrap_or_default();
        assert_eq!(["dist/app.exe", "dist/deep/b.dll", "out/old.txt", "out/new.txt", "one.local", "two.local", "three.local"].map(read), ["app", "b", "mine", "new", "one\ntwo\n", "mine", "three"]);
        assert!(["dist/elsewhere", "seen.txt", "target", "node_modules", "src/__pycache__", ".claude"].iter().all(|name| !project.join(name).exists()));
        assert_eq!(bring(&copy, &project, &known).brought, Vec::<String>::new());
        assert!(Extras::default().words().is_empty());
    }
}
