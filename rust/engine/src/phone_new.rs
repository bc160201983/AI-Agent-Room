//! Starting a room or a workstream from a phone: what it can choose from, the folders of this PC, and what is checked
//! before anything is made.

use crate::files::is_private;
use crate::phones::object;
use crate::router::{enabled, ordered_team, pipeline_team};
use crate::terminal::{GitInfo, git_info};
use agent_room_core::autonomy::AUTONOMY_LEVELS;
use agent_room_core::catalog::{effective_effort, effort_ending, effort_levels, offered_models, short_label, uses_agy};
use agent_room_core::make::WorkstreamSetup;
use agent_room_core::model::*;
use agent_room_core::rules::usual_rules;
use agent_room_core::workstream::{DECIDES, MAX_PARALLEL, setup_problem};
use serde_json::{Map, Value, json};
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::Arc;

/// The most folders in one list.
const MOST: usize = 500;
/// The most projects of earlier rooms.
const PROJECTS: usize = 20;

/// What a phone asks this PC to make.
#[derive(Clone, Debug, PartialEq)]
pub enum New {
    Room { folder: Option<String>, read_only: bool, mode: CollaborationMode, lead: ProviderId, run_commands: bool },
    Stream(Box<WorkstreamSetup>),
}

/// Reads a name such as "lead". One this version doesn't know counts as missing.
fn named<T: for<'a> From<&'a str>>(value: Option<&Value>, known: impl Fn(&T) -> bool) -> Option<T> {
    Some(T::from(value?.as_str()?)).filter(known)
}

fn agy(cfg: &ProviderConfig) -> bool {
    uses_agy(cfg.cli_path.as_deref())
}

// --- What there is to choose from

/// Antigravity lists a model once for each effort, such as "gemini-4-neon-high". A phone shows it once, and the effort
/// beside it decides.
fn named_effort(cfg: &ProviderConfig, model: &str) -> Option<ReasoningEffort> {
    effort_ending(model).filter(|_| cfg.id == ProviderId::Gemini && cfg.mode == ConnectionMode::Cli && agy(cfg))
}

fn agent(cfg: &ProviderConfig, settings: &AppSettings) -> Value {
    let mut shown: Vec<String> = Vec::new();
    let models: Vec<Value> = offered_models(settings, cfg, None).into_iter().filter_map(|model| {
        let own = named_effort(cfg, &model);
        let name = own.as_ref().and_then(|own| model.strip_suffix(&format!("-{}", own.as_str()))).unwrap_or(&model).to_owned();
        if shown.contains(&name) {
            return None;
        }
        shown.push(name.clone());
        let levels: Vec<_> = effort_levels(&cfg.id, &cfg.mode, &model, agy(cfg)).into_iter().filter(|level| own.is_none() || *level != ReasoningEffort::Default).collect();
        Some(object([("id", json!(model)), ("name", json!(name)), ("efforts", json!(levels)), ("own", json!(own))]))
    }).collect();
    let effort = effective_effort(&cfg.id, &cfg.mode, &cfg.model, &cfg.reasoning_effort, agy(cfg));
    json!({ "agent": cfg.id, "effort": effort, "models": models })
}

/// The projects that rooms used, the latest first. Folders that are gone are left out.
fn projects(rooms: &[Arc<Room>]) -> Vec<String> {
    let mut rooms: Vec<_> = rooms.iter().filter_map(|room| Some((room.updated_at, room.workspace_path.as_ref().filter(|folder| !folder.is_empty())?))).collect();
    rooms.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut found: Vec<String> = Vec::new();
    for (_, folder) in rooms {
        if found.len() < PROJECTS && !found.contains(folder) && Path::new(folder).is_dir() {
            found.push(folder.clone());
        }
    }
    found
}

/// Everything a phone needs to fill in its form.
pub(crate) fn choices(settings: &AppSettings, rooms: &[Arc<Room>]) -> Value {
    let team = ordered_team(settings);
    // The window starts with the same agents.
    let or_first = |id: &ProviderId| Some(id.clone()).filter(|id| enabled(settings, id)).or_else(|| team.first().map(|cfg| cfg.id.clone()));
    json!({
        "agents": team.iter().map(|cfg| agent(cfg, settings)).collect::<Vec<_>>(),
        "lead": or_first(&settings.default_lead),
        "judge": or_first(&settings.default_judge),
        "pipeline": pipeline_team(settings).map(|stages| stages.map(|cfg| cfg.id).to_vec()).unwrap_or_default(),
        "projects": projects(rooms),
        "levels": AUTONOMY_LEVELS.iter().map(|level| json!({ "id": level.id, "title": level.title, "about": level.desc })).collect::<Vec<_>>(),
        "most": MAX_PARALLEL,
    })
}

// --- Folders

/// A folder on one of this PC's own drives. Windows signs in by itself to a server that a path names, so those only count
/// when a room here uses them already.
pub(crate) fn folder(path: &str, known: &[String]) -> Result<PathBuf, String> {
    let given = Path::new(path);
    let on_drive = !cfg!(windows) || matches!(given.components().next(), Some(Component::Prefix(start)) if matches!(start.kind(), Prefix::Disk(_)));
    let plain = given.is_absolute() && on_drive && !given.components().any(|part| part == Component::ParentDir);
    if !plain && !known.iter().any(|one| one == path) {
        return Err("Choose a folder on this PC.".into());
    }
    if given.is_dir() { Ok(given.to_owned()) } else { Err("This folder is no longer on the PC.".into()) }
}

#[cfg(windows)]
fn drives() -> Vec<String> {
    use windows_sys::Win32::Storage::FileSystem::GetLogicalDrives;
    let there = unsafe { GetLogicalDrives() };
    (0..26u8).filter(|n| there & (1 << n) != 0).map(|n| format!("{}:\\", char::from(b'A' + n))).collect()
}

#[cfg(not(windows))]
fn drives() -> Vec<String> {
    vec!["/".into()]
}

/// Without a window for it, an empty card reader only gives an error.
#[cfg(windows)]
fn no_questions() {
    use windows_sys::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetThreadErrorMode};
    unsafe { SetThreadErrorMode(SEM_FAILCRITICALERRORS, std::ptr::null_mut()) };
}

#[cfg(not(windows))]
fn no_questions() {}

#[cfg(windows)]
fn hidden(item: &std::fs::DirEntry) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM};
    item.metadata().is_ok_and(|about| about.file_attributes() & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) != 0)
}

#[cfg(not(windows))]
fn hidden(_: &std::fs::DirEntry) -> bool {
    false
}

fn row(name: &str, path: &Path) -> Value {
    json!({ "name": name, "path": path.to_string_lossy() })
}

/// The folders in a folder, by name, or the places to start from. Files are never named.
pub(crate) fn folders(path: &str) -> Result<Value, String> {
    no_questions();
    if path.is_empty() {
        let home = std::env::home_dir().filter(|home| home.is_dir());
        let near = home.iter().flat_map(|home| ["Desktop", "Documents", "Downloads"].map(|name| (name.to_owned(), home.join(name)))).filter(|(_, path)| path.is_dir());
        let places = home.iter().map(|home| ("Home".to_owned(), home.clone())).chain(near).chain(drives().into_iter().map(|drive| (drive.clone(), drive.into())));
        return Ok(json!({ "path": "", "folders": places.map(|(name, path)| row(&name, &path)).collect::<Vec<_>>() }));
    }
    let place = folder(path, &[])?;
    let items = std::fs::read_dir(&place).map_err(|error| match error.kind() {
        ErrorKind::PermissionDenied => "This PC doesn’t let the app look into that folder.".to_owned(),
        _ => format!("That folder could not be read: {error}"),
    })?;
    let mut found: Vec<(String, String, PathBuf)> = items.flatten().filter_map(|item| {
        let name = item.file_name().to_string_lossy().into_owned();
        let shown = !name.starts_with(['.', '$']) && !is_private(&name) && !hidden(&item);
        let path = item.path();
        (shown && item.file_type().is_ok_and(|kind| kind.is_dir() || kind.is_symlink() && path.is_dir())).then(|| (name.to_lowercase(), name, path))
    }).collect();
    found.sort();
    Ok(object([
        ("path", json!(place.to_string_lossy())),
        ("parent", json!(place.parent().map(|up| up.to_string_lossy()))),
        ("folders", found.iter().take(MOST).map(|(_, name, path)| row(name, path)).collect()),
        ("more", json!(Some(found.len().saturating_sub(MOST)).filter(|n| *n > 0))),
    ]))
}

/// What Git says about a folder. The phone offers branches, and agents working at once, only where they are possible.
pub(crate) fn about(path: &str, rooms: &[Arc<Room>]) -> Result<Value, String> {
    let folder = folder(path, &projects(rooms))?;
    let git = git_info(&folder.to_string_lossy());
    Ok(object([("path", json!(path)), ("repo", json!(git.repo)), ("commits", json!(git.commits)), ("branch", json!(git.branch)), ("github", json!(git.origin.is_some()))]))
}

// --- What was chosen

fn choice(value: Option<&Value>, settings: &AppSettings) -> Result<AgentChoice, String> {
    let text = |name: &str| value.and_then(|v| v.get(name)).and_then(Value::as_str).unwrap_or_default();
    let id: ProviderId = named(value.and_then(|v| v.get("agent")), ProviderId::known).ok_or("Choose an agent.")?;
    let cfg = settings.providers.get(&id).filter(|cfg| cfg.enabled).ok_or_else(|| format!("{} isn’t connected on this PC.", short_label(&id)))?;
    let model = text("model");
    if !offered_models(settings, cfg, None).iter().any(|known| known == model) {
        return Err(format!("This PC no longer offers that model for {}. Choose another one.", short_label(&id)));
    }
    let reasoning_effort = named(value.and_then(|v| v.get("effort")), ReasoningEffort::known).unwrap_or_default();
    Ok(AgentChoice { provider_id: id, model: model.into(), reasoning_effort, ..Default::default() })
}

/// Reads what a phone sent, and checks it the way the window does. `text` is the goal or the first message.
pub(crate) fn read(input: &Map<String, Value>, text: &str, settings: &AppSettings, rooms: &[Arc<Room>]) -> Result<New, String> {
    let on = |name: &str| input.get(name).and_then(Value::as_bool);
    let words = |name: &str| input.get(name).and_then(Value::as_str).unwrap_or_default().trim();
    let read_only = on("readOnly").unwrap_or_default();
    let place = match words("folder") {
        "" => None,
        path => Some(folder(path, &projects(rooms))?.to_string_lossy().into_owned()),
    };
    if on("workstream") != Some(true) {
        let lead: ProviderId = named(input.get("lead"), ProviderId::known).ok_or("Choose an agent.")?;
        if !enabled(settings, &lead) {
            return Err(format!("{} isn’t connected on this PC.", short_label(&lead)));
        }
        let mode = named(input.get("mode"), CollaborationMode::known).unwrap_or_default();
        return Ok(New::Room { folder: place, read_only, mode, lead, run_commands: on("runCommands") == Some(true) });
    }
    if text.is_empty() {
        return Err("Describe the goal first.".into());
    }
    let Some(place) = place else { return Err("Choose the folder to work in first.".into()) };
    let orchestrator = choice(input.get("orchestrator"), settings)?;
    let agents = input.get("agents").and_then(Value::as_array).into_iter().flatten().map(|one| choice(Some(one), settings)).collect::<Result<Vec<_>, _>>()?;
    let asked = input.get("branch");
    let mode: BranchMode = named(asked.and_then(|b| b.get("mode")), BranchMode::known).unwrap_or_default();
    let name = asked.and_then(|b| b.get("name")).and_then(Value::as_str).map(|name| name.trim().to_owned());
    let branch = WorkstreamBranch { name: name.filter(|_| mode != BranchMode::Current), mode, ..Default::default() };
    // Phones from before the orchestrator could decide send a 1 for what nobody chose.
    let parallel = match input.get("parallel").and_then(Value::as_u64).map_or(DECIDES, |n| u32::try_from(n).unwrap_or(u32::MAX)) {
        1 if on("fixed") != Some(true) => DECIDES,
        number => number,
    };
    let check = words("check");
    if let Some(problem) = setup_problem(Some(&agents), (parallel != DECIDES).then(|| parallel.into()), Some(&branch), Some(check)) {
        return Err(problem);
    }
    let git = if parallel > 1 || branch.mode != BranchMode::Current { git_info(&place) } else { GitInfo::default() };
    if let Some(needs) = git.silent.filter(|_| branch.mode != BranchMode::Current) {
        return Err(format!("A new branch can’t be made, because {}.", needs.short()));
    }
    if branch.mode != BranchMode::Current && !git.committed() {
        return Err("A new branch needs a Git repository with a commit. Choose the current branch.".into());
    }
    if branch.mode == BranchMode::GitHub && git.origin.is_none() {
        return Err("This repository has no origin on GitHub. Choose another branch.".into());
    }
    let others = agents.len() > 1 || agents[0].provider_id != orchestrator.provider_id;
    Ok(New::Stream(Box::new(WorkstreamSetup {
        workspace_path: Some(place),
        read_only,
        goal: text.into(),
        parallel: if parallel <= 1 || git.together(&branch.mode) { parallel } else { DECIDES },
        check: check.into(),
        autonomy: named(input.get("autonomy"), Autonomy::known).unwrap_or(Autonomy::Low),
        // An agent doesn't review its own work.
        rules: Some(StreamRules { review: others, ..usual_rules() }),
        branch: Some(branch),
        orchestrator,
        agents,
        ..Default::default()
    })))
}

#[cfg(test)]
#[path = "phone_new_tests.rs"]
mod tests;
