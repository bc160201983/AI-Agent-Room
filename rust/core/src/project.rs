//! What agents and the user want remembered about a project, in every room that works in its folder.

use crate::context::js_start;
use crate::model::ProviderId;
use crate::rooms::{Result, now_ms};
use crate::store::Store;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const FILE: &str = "project-memory.json";
const MOST: usize = 40;
const LONGEST: usize = 400;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectNote {
    pub id: String,
    pub text: String,
    /// The agent that wrote it, or none for the user.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<ProviderId>,
    pub at: f64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Project {
    folder: String,
    notes: Vec<ProjectNote>,
}

/// The same folder written another way is the same project.
fn same(a: &str, b: &str) -> bool {
    let plain = |path: &str| path.replace('\\', "/").trim_end_matches('/').to_owned();
    let (a, b) = (plain(a), plain(b));
    if cfg!(any(windows, target_os = "macos")) { a.to_lowercase() == b.to_lowercase() } else { a == b }
}

impl Store {
    fn projects(&self) -> Vec<Project> {
        self.read_object(FILE).remove("projects").and_then(|list| serde_json::from_value(list).ok()).unwrap_or_default()
    }

    pub fn project_notes(&self, folder: &str) -> Vec<ProjectNote> {
        self.projects().into_iter().find(|p| same(&p.folder, folder)).map(|p| p.notes).unwrap_or_default()
    }

    fn change_project<T>(&self, folder: &str, change: impl FnOnce(&mut Vec<ProjectNote>) -> T) -> Result<T> {
        // Agents in several rooms can remember something at the same time.
        let _turn = self.one_at_a_time();
        let mut projects = self.projects();
        let at = projects.iter().position(|p| same(&p.folder, folder)).unwrap_or_else(|| {
            projects.push(Project { folder: folder.into(), notes: vec![] });
            projects.len() - 1
        });
        let value = change(&mut projects[at].notes);
        projects.retain(|p| !p.notes.is_empty());
        self.write_json(FILE, &serde_json::json!({ "projects": projects }))?;
        Ok(value)
    }

    /// False when it is empty or already known. The oldest note goes when there are too many.
    pub fn remember(&self, folder: &str, text: &str, by: Option<ProviderId>) -> Result<bool> {
        let text = js_start(text.split_whitespace().collect::<Vec<_>>().join(" ").as_str(), LONGEST).to_owned();
        if text.is_empty() {
            return Ok(false);
        }
        self.change_project(folder, |notes| {
            if notes.iter().any(|n| n.text.eq_ignore_ascii_case(&text)) {
                return false;
            }
            notes.push(ProjectNote { id: Uuid::new_v4().to_string(), text, by, at: now_ms() });
            let extra = notes.len().saturating_sub(MOST);
            notes.drain(..extra);
            true
        })
    }

    pub fn forget(&self, folder: &str, id: &str) -> Result<()> {
        self.change_project(folder, |notes| notes.retain(|n| n.id != id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rooms::Access;

    #[test]
    fn remembers_by_project() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), Access::ReadWrite);
        assert!(store.remember("C:/Shop", " Prices  are in cents ", Some(ProviderId::Claude)).unwrap());
        assert!(!store.remember("C:\\Shop\\", "prices are in cents", None).unwrap() && !store.remember("C:/Shop", " ", None).unwrap());
        assert!(store.project_notes("C:/Other").is_empty());
        let notes = store.project_notes("C:/Shop/");
        assert_eq!((notes.len(), notes[0].text.as_str(), &notes[0].by), (1, "Prices are in cents", &Some(ProviderId::Claude)));
        for n in 0..45 {
            store.remember("C:/Shop", &format!("Note {n}"), None).unwrap();
        }
        assert_eq!((store.project_notes("C:/Shop").len(), store.project_notes("C:/Shop")[0].text.as_str()), (40, "Note 5"));
        let id = store.project_notes("C:/Shop")[0].id.clone();
        store.forget("C:/Shop", &id).unwrap();
        assert_eq!(store.project_notes("C:/Shop").len(), 39);
    }
}
