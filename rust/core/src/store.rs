//! Settings, costs and rooms on disk. Mirrors `electron/services/secretStore.ts`. Rooms are made in `make.rs`.

use crate::catalog::{PROVIDERS, default_settings, empty_costs, replacement_for};
use crate::json;
use crate::model::*;
use crate::secrets::Vault;
use crate::rooms::{Access, Result, RoomList, RoomRepository, StoreError, message, now_ms, stamp_of, write_atomic};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

pub struct Store {
    base: PathBuf,
    access: Access,
    pub rooms: RoomRepository,
    /// Rooms being worked on, as they are on disk. Holding this lock is what lets agents change one room in turn.
    kept: Mutex<HashMap<String, Kept>>,
    /// Taken while a smaller file is read, changed and saved.
    turn: Mutex<()>,
    pub(crate) vault: Vault,
}

/// Held while this program uses a folder of rooms.
#[derive(Debug)]
pub struct Claim(#[allow(dead_code)] fs::File);

/// A room's own folder for something beside the rooms.
fn folder_name(room_id: &str) -> String {
    room_id.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).collect()
}

fn copy_all(from: &Path, to: &Path) -> std::io::Result<()> {
    if !from.is_dir() {
        return fs::copy(from, to).map(drop);
    }
    fs::create_dir_all(to)?;
    for item in fs::read_dir(from)? {
        let item = item?;
        copy_all(&item.path(), &to.join(item.file_name()))?;
    }
    Ok(())
}

struct Kept {
    room: Arc<Room>,
    stamp: Option<(SystemTime, u64)>,
}

impl Store {
    pub fn open(base: impl Into<PathBuf>, access: Access) -> Self {
        let base = base.into();
        Store { rooms: RoomRepository::new(&base, access), base, access, kept: Mutex::default(), turn: Mutex::default(), vault: Vault::default() }
    }

    pub fn folder(&self) -> &Path {
        &self.base
    }

    pub fn writes(&self) -> bool {
        self.access == Access::ReadWrite
    }

    pub(crate) fn one_at_a_time(&self) -> MutexGuard<'_, ()> {
        self.turn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn kept(&self) -> MutexGuard<'_, HashMap<String, Kept>> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The room as it is on disk, read again only when something else wrote it.
    fn current(&self, kept: &mut HashMap<String, Kept>, id: &str) -> Result<Option<Arc<Room>>> {
        let stamp = self.rooms.stamp(id);
        if let Some(known) = kept.get(id).filter(|known| stamp.is_some() && known.stamp == stamp) {
            return Ok(Some(known.room.clone()));
        }
        kept.remove(id);
        let Some(mut room) = self.rooms.get(id)? else { return Ok(None) };
        fill_in(&mut room, &self.settings());
        let room = Arc::new(room);
        kept.insert(id.to_owned(), Kept { room: room.clone(), stamp });
        Ok(Some(room))
    }

    pub fn room(&self, id: &str) -> Result<Option<Arc<Room>>> {
        self.current(&mut self.kept(), id)
    }

    /// Every room that can be read, for those who ask often: a room that didn't change isn't read again.
    pub fn each_room(&self) -> Result<Vec<Arc<Room>>> {
        let files = self.rooms.files()?;
        let mut kept = self.kept();
        let known: HashMap<PathBuf, String> = kept.keys().map(|id| (self.rooms.file(id), id.clone())).collect();
        let settings = self.settings();
        let each = files.iter().filter_map(|file| {
            if let Some(id) = known.get(file) {
                return self.current(&mut kept, id).ok().flatten();
            }
            let stamp = stamp_of(file);
            let mut room = self.rooms.read(file).ok()?;
            fill_in(&mut room, &settings);
            let room = Arc::new(room);
            kept.insert(room.id.clone(), Kept { room: room.clone(), stamp });
            Some(room)
        });
        Ok(each.collect())
    }

    /// Changes the latest version of a room and saves it. Changes from several agents take turns, so none is lost.
    /// Nothing is saved when `change` fails.
    pub fn change<T, E: From<StoreError>>(&self, id: &str, change: impl FnOnce(&mut Room) -> std::result::Result<T, E>) -> std::result::Result<(Arc<Room>, T), E> {
        let mut kept = self.kept();
        let Some(current) = self.current(&mut kept, id)? else { return Err(StoreError::Message("Room no longer exists".into()).into()) };
        let mut next = (*current).clone();
        let value = change(&mut next)?;
        next.id.clone_from(&current.id);
        next.updated_at = now_ms().into();
        next.revision = Some((current.revision.map_or(0.0, |n| *n) + 1.0).into());
        self.rooms.replace(&current, &next)?;
        let room = Arc::new(next);
        kept.insert(id.to_owned(), Kept { room: room.clone(), stamp: self.rooms.stamp(id) });
        Ok((room, value))
    }

    /// Moves a room to the archive.
    pub fn remove(&self, id: &str) -> Result<()> {
        let mut kept = self.kept();
        kept.remove(id);
        self.rooms.remove(id)
    }

    /// Does the same if the room still is as it has to be, and says whether it did. No change comes in between.
    pub fn remove_if(&self, id: &str, may: impl FnOnce(&Room) -> bool) -> Result<bool> {
        let mut kept = self.kept();
        if !self.current(&mut kept, id)?.is_some_and(|room| may(&room)) {
            return Ok(false);
        }
        kept.remove(id);
        self.rooms.remove(id)?;
        Ok(true)
    }

    /// Where a workstream keeps each task's separate copy while it works.
    pub fn copies_dir(&self, room_id: &str) -> PathBuf {
        self.base.join("copies").join(folder_name(room_id))
    }

    /// Where it keeps what Git can't keep of an unfinished task, until the task's next copy.
    pub fn aside_dir(&self, room_id: &str) -> PathBuf {
        self.base.join("aside").join(folder_name(room_id))
    }

    /// Whether the Electron app is running with this folder. On Windows it fails to save a file that something else
    /// is reading at that moment, so this app leaves the folder alone until that one is closed.
    pub fn in_use(&self) -> bool {
        // Chromium holds this lock for as long as the app runs. Others may still read it, but Windows refuses to open it
        // for writing. Nothing is written here.
        let lock = |name| fs::symlink_metadata(self.base.join(name)).is_ok();
        if cfg!(windows) {
            matches!(fs::OpenOptions::new().write(true).open(self.base.join("lockfile")), Err(error) if error.kind() != std::io::ErrorKind::NotFound)
        } else {
            lock("SingletonLock")
        }
    }

    /// Takes the folder for this program alone, for as long as the result is kept. Two programs that save the same rooms
    /// would undo each other's work.
    pub fn claim(&self) -> Result<Claim> {
        const TAKEN: &str = "Another AI Agent Room is using these rooms. Close it first, so that the two don’t save over each other.";
        fs::create_dir_all(&self.base)?;
        // On Windows this is the Electron app's own lock, taken the same way. So that app won't open these rooms either.
        #[cfg(windows)]
        let taken = {
            use std::os::windows::fs::OpenOptionsExt;
            const SHARE_READ: u32 = 1;
            const DELETE_ON_CLOSE: u32 = 0x0400_0000;
            fs::OpenOptions::new().write(true).create(true).truncate(true).share_mode(SHARE_READ).custom_flags(DELETE_ON_CLOSE).open(self.base.join("lockfile")).ok()
        };
        #[cfg(not(windows))]
        let taken = {
            let file = fs::OpenOptions::new().write(true).create(true).truncate(false).open(self.base.join("rust-desktop.lock"))?;
            (!self.in_use() && file.try_lock().is_ok()).then_some(file)
        };
        taken.map(Claim).ok_or_else(|| StoreError::Message(TAKEN.into()))
    }

    /// Copies the rooms and settings another version made, before this one changes any of them for the first time.
    /// Returns where the copy is when one was made now.
    pub fn keep_original(&self) -> Result<Option<PathBuf>> {
        let (kept, partial) = (self.base.join("before-rust"), self.base.join("before-rust.part"));
        if kept.exists() {
            return Ok(None);
        }
        // Left over from a copy that was cut off.
        if partial.exists() {
            fs::remove_dir_all(&partial)?;
        }
        fs::create_dir_all(&partial)?;
        let mut copied = false;
        for name in ["rooms-v2", "rooms.json", "settings.json", "costs.json", "queues.json", "secrets.enc.json", "notifications.json", "phone.json", "pcs.json"] {
            let from = self.base.join(name);
            if from.exists() {
                copy_all(&from, &partial.join(name))?;
                copied = true;
            }
        }
        // The full copy gets its name in one step, so half of one is never taken for all of it.
        fs::rename(&partial, &kept)?;
        Ok(copied.then_some(kept))
    }

    pub fn read_object(&self, name: &str) -> Map<String, Value> {
        let text = fs::read_to_string(self.base.join(name)).unwrap_or_default();
        json::parse(&text).unwrap_or_default()
    }

    pub fn write_json(&self, name: &str, value: &impl serde::Serialize) -> Result<()> {
        if self.access == Access::ReadOnly {
            return message("This version only shows your settings. It doesn’t change them yet.");
        }
        fs::create_dir_all(&self.base)?;
        self.keep_unreadable(name)?;
        write_atomic(&self.base.join(name), &serde_json::to_string_pretty(value)?)
    }

    /// A damaged file counts as an empty one, so this version works on with the defaults. What was in it is kept beside it,
    /// because a person may still get something out of it.
    fn keep_unreadable(&self, name: &str) -> Result<()> {
        let file = self.base.join(name);
        let Ok(bytes) = fs::read(&file) else { return Ok(()) };
        let empty = bytes.iter().all(|byte| *byte == 0 || byte.is_ascii_whitespace());
        let kept = self.base.join(format!("{name}.damaged"));
        if !empty && !kept.exists() && std::str::from_utf8(&bytes).ok().and_then(|text| json::parse::<Value>(text).ok()).is_none_or(|value| !value.is_object() && !value.is_array()) {
            fs::copy(&file, &kept)?;
        }
        Ok(())
    }

    /// The saved settings over the defaults. A saved value this version can't use falls back to its default alone.
    pub fn settings(&self) -> AppSettings {
        let mut stored = self.read_object("settings.json");
        let defaults = default_settings();
        let old_limits = stored.get("limitsVersion").and_then(Value::as_f64).unwrap_or(1.0) < 2.0;
        let saved_agents = take_object(&mut stored, "providers");
        let mut saved_alerts = take_object(&mut stored, "notifications");
        let saved_kinds = take_object(&mut saved_alerts, "kinds");

        let mut settings: AppSettings = overlay(&defaults, stored);
        settings.notifications = overlay(&defaults.notifications, saved_alerts);
        for (kind, on) in saved_kinds {
            if let Some(on) = on.as_bool() {
                settings.notifications.kinds.insert(kind.into(), on);
            }
        }
        for id in PROVIDERS {
            if let (Some(Value::Object(saved)), Some(cfg)) = (saved_agents.get(id.as_str()), settings.providers.get_mut(id)) {
                *cfg = overlay(cfg, saved.clone());
                update_model(cfg);
            }
        }
        // The first limits stopped agents too early for real coding work. Replace the ones still at their old
        // default, once. After this the number is whatever the user chooses.
        if old_limits {
            for (value, old, new) in [
                (&mut settings.max_tool_steps, 6.0, defaults.max_tool_steps),
                (&mut settings.max_lead_steps_before_collaborate, 2.0, defaults.max_lead_steps_before_collaborate),
                (&mut settings.max_lead_seconds_before_collaborate, 45.0, defaults.max_lead_seconds_before_collaborate),
            ] {
                if **value == old {
                    *value = new;
                }
            }
            settings.limits_version = defaults.limits_version;
        }
        settings
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<()> {
        self.write_json("settings.json", settings)?;
        // The budgets in the costs file follow the settings.
        self.save_costs(&self.costs())
    }

    pub fn costs(&self) -> CostSummary {
        let settings = self.settings();
        let mut stored = self.read_object("costs.json");
        let saved = take_object(&mut stored, "byProvider");
        let empty = empty_costs(settings.session_budget_usd, settings.task_budget_usd);
        let mut costs: CostSummary = overlay(&empty, stored);
        (costs.session_budget_usd, costs.task_budget_usd) = (settings.session_budget_usd, settings.task_budget_usd);
        for (id, usage) in saved {
            if let Ok(usage) = serde_json::from_value(usage) {
                costs.by_provider.insert(id.into(), usage);
            }
        }
        costs
    }

    pub fn save_costs(&self, costs: &CostSummary) -> Result<()> {
        self.write_json("costs.json", costs)
    }

    /// Rooms in use, newest first, with anything an older version left out filled in.
    pub fn list_rooms(&self) -> Result<RoomList> {
        let settings = self.settings();
        let mut list = self.rooms.list(false)?;
        for room in &mut list.rooms {
            fill_in(room, &settings);
        }
        Ok(list)
    }
}

fn take_object(from: &mut Map<String, Value>, key: &str) -> Map<String, Value> {
    match from.remove(key) {
        Some(Value::Object(found)) => found,
        _ => Map::new(),
    }
}

/// Puts saved values over a record, one at a time, so one bad value doesn't lose the others.
fn overlay<T: serde::Serialize + serde::de::DeserializeOwned + Clone>(base: &T, saved: Map<String, Value>) -> T {
    let Ok(Value::Object(mut merged)) = serde_json::to_value(base) else { return base.clone() };
    let mut best = base.clone();
    for (key, value) in saved {
        let before = merged.insert(key.clone(), value);
        match serde_json::from_value::<T>(Value::Object(merged.clone())) {
            Ok(next) => best = next,
            Err(_) => {
                merged.remove(&key);
                merged.extend(before.map(|value| (key, value)));
            }
        }
    }
    best
}

/// Replaces model names that no longer work.
fn update_model(cfg: &mut ProviderConfig) {
    let cli = cfg.mode == ConnectionMode::Cli;
    let next = match (&cfg.id, cfg.model.as_str()) {
        (ProviderId::ChatGpt, "astra-6.3") if cli => Some("gpt-6.3-astra"),
        (ProviderId::Gemini, "gemini-4-neon") if cli => Some("gemini-4-neon-high"),
        (ProviderId::Claude | ProviderId::OpenRouter, model) => replacement_for(model),
        _ => None,
    };
    if let Some(model) = next {
        cfg.model = model.into();
    }
}

fn fill_in(room: &mut Room, settings: &AppSettings) {
    if room.name.is_empty() {
        room.name = "Default Room".into();
    }
    let now = now_ms().into();
    for time in [&mut room.created_at, &mut room.updated_at] {
        if **time == 0.0 {
            *time = now;
        }
    }
    room.revision.get_or_insert_default();
    // An agent from a newer version stays, so that version still finds it.
    for (agent, usual) in [(&mut room.lead_provider, &settings.default_lead), (&mut room.judge_provider, &settings.default_judge)] {
        if agent.as_str().is_empty() {
            *agent = usual.clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Num;
    use serde_json::json;

    fn store(files: &[(&str, Value)]) -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        for (name, value) in files {
            fs::write(dir.path().join(name), value.to_string()).unwrap();
        }
        let store = Store::open(dir.path(), Access::ReadWrite);
        (dir, store)
    }

    #[test]
    fn only_one_program_uses_a_folder() {
        let (dir, store) = store(&[]);
        assert!(!store.in_use());
        let mine = store.claim().unwrap();
        assert!(Store::open(dir.path(), Access::ReadWrite).claim().unwrap_err().to_string().contains("Close it first"));
        assert!(!cfg!(windows) || store.in_use());
        drop(mine);
        assert!(!store.in_use() && store.claim().is_ok());
    }

    #[test]
    fn keeps_a_damaged_file_before_it_is_written_again() {
        let (dir, store) = store(&[]);
        let file = |name: &str| dir.path().join(name);
        fs::write(file("costs.json"), "{\"limit\": 5, \"ha").unwrap();
        fs::write(file("queues.json"), [0; 40]).unwrap();
        for name in ["costs.json", "queues.json", "new.json"] {
            store.write_json(name, &json!({ "a": 1 })).unwrap();
            store.write_json(name, &json!({ "a": 2 })).unwrap();
        }
        assert_eq!(fs::read_to_string(file("costs.json.damaged")).unwrap(), "{\"limit\": 5, \"ha");
        assert_eq!(store.read_object("costs.json")["a"], 2);
        // There is nothing to keep of zeros, or of a file that was fine.
        assert!(!file("queues.json.damaged").exists() && !file("new.json.damaged").exists());
    }

    #[test]
    fn lists_rooms_without_reading_unchanged_ones_again() {
        let (dir, store) = store(&[]);
        for id in ["a", "b"] {
            let messages = (0..2_000).map(|n| RoomMessage { id: format!("{id}{n}"), content: "The total is wrong. ".repeat(250), ..Default::default() }).collect();
            store.rooms.create(Room { id: id.into(), name: id.into(), messages, ..Default::default() }).unwrap();
        }
        // As after a start: nothing is in memory yet.
        let store = { drop(store); Store::open(dir.path(), Access::ReadWrite) };
        let timed = || {
            let start = std::time::Instant::now();
            (store.each_room().unwrap(), start.elapsed())
        };
        let (first, slow) = timed();
        // The best of a few, because a busy computer can hold up any single one.
        let again: Vec<_> = (0..10).map(|_| timed()).collect();
        let quick = again.iter().map(|(_, time)| *time).min().unwrap();
        println!("20 MB of rooms: {slow:?}, then {quick:?}");
        assert!(first.len() == 2 && again.iter().all(|(rooms, _)| rooms.len() == 2 && first.iter().zip(rooms).all(|(a, b)| Arc::ptr_eq(a, b))), "a room was read again");
        assert!(quick < slow / 10, "{slow:?}, then {quick:?}");
        // What this app and other programs change shows at once, and a broken file doesn't hide the others.
        store.change("a", |room| { room.name = "New".into(); Ok::<_, StoreError>(()) }).unwrap();
        let other = Store::open(dir.path(), Access::ReadWrite);
        other.change("b", |room| { room.name = "Elsewhere".into(); Ok::<_, StoreError>(()) }).unwrap();
        fs::write(dir.path().join("rooms-v2/broken.json"), "{").unwrap();
        let mut names: Vec<_> = store.each_room().unwrap().iter().map(|room| room.name.clone()).collect();
        names.sort();
        assert_eq!(names, ["Elsewhere", "New"]);
        store.remove("a").unwrap();
        assert_eq!(store.each_room().unwrap().len(), 1);
    }

    #[test]
    fn copies_what_another_version_made_once() {
        let (dir, store) = store(&[("settings.json", json!({ "a": 1 }))]);
        fs::create_dir_all(dir.path().join("rooms-v2/x")).unwrap();
        fs::write(dir.path().join("rooms-v2/x/room.json"), "{}").unwrap();
        // A copy that was cut off is made again.
        fs::create_dir_all(dir.path().join("before-rust.part/rooms-v2/old")).unwrap();
        let copy = store.keep_original().unwrap().unwrap();
        assert!(copy.join("rooms-v2/x/room.json").exists() && copy.join("settings.json").exists() && !copy.join("rooms-v2/old").exists());
        fs::write(dir.path().join("settings.json"), "{}").unwrap();
        assert_eq!(store.keep_original().unwrap(), None);
        assert_eq!(fs::read_to_string(copy.join("settings.json")).unwrap(), r#"{"a":1}"#);
        // A new folder has nothing to copy, now or later.
        let new = tempfile::tempdir().unwrap();
        let store = Store::open(new.path(), Access::ReadWrite);
        assert_eq!(store.keep_original().unwrap(), None);
        store.create_room("", None, false).unwrap();
        assert_eq!(store.keep_original().unwrap(), None);
    }

    #[test]
    fn puts_saved_settings_over_the_defaults() {
        let (_dir, store) = store(&[("settings.json", json!({
            "providers": { "claude": { "model": "claude-3-7-sonnet-latest", "enabled": false }, "chatgpt": { "model": "astra-6.3" }, "mistral": { "enabled": true } },
            "notifications": { "sound": true, "kinds": { "failed": false } }, "maxToolSteps": 12, "limitsVersion": 2, "later": [1] }))]);
        let settings = store.settings();
        let claude = &settings.providers[&ProviderId::Claude];
        assert_eq!((claude.model.as_str(), claude.enabled, claude.name.as_str()), ("claude-sonnet-5-5", false, "Claude"));
        assert_eq!(settings.providers[&ProviderId::ChatGpt].model, "gpt-6.3-astra");
        assert_eq!(settings.providers.len(), 5);
        assert!(settings.notifications.sound && settings.notifications.enabled);
        assert!(!settings.notifications.kinds[&NotificationKind::Failed] && settings.notifications.kinds[&NotificationKind::Approval]);
        assert_eq!(settings.max_tool_steps, Num(12.0));
        assert_eq!(settings.extra["later"], json!([1]));
        store.save_settings(&settings).unwrap();
        assert_eq!(store.settings(), settings);
    }

    #[test]
    fn agents_change_a_room_in_turn_and_lose_nothing() {
        let (dir, store) = store(&[]);
        let id = store.create_room("Shop", None, false).unwrap().id.clone();
        std::thread::scope(|scope| {
            for agent in 0..4 {
                let (store, id) = (&store, &id);
                scope.spawn(move || {
                    for n in 0..10 {
                        store.change(id, |room| Ok::<_, StoreError>(room.memory.decisions.push(format!("{agent}.{n}")))).unwrap();
                    }
                });
            }
        });
        let room = store.room(&id).unwrap().unwrap();
        assert_eq!((room.memory.decisions.len(), room.revision), (40, Some(Num(41.0))));
        assert_eq!(*Store::open(dir.path(), Access::ReadOnly).room(&id).unwrap().unwrap(), *room);

        // A change that fails leaves the room as it was, and what another program wrote is read again.
        assert!(store.change(&id, |room| { room.name = "Lost".into(); message::<()>("no") }).is_err());
        assert_eq!(store.room(&id).unwrap().unwrap().name, "Shop");
        let other = Store::open(dir.path(), Access::ReadWrite);
        other.change(&id, |room| Ok::<_, StoreError>(room.name = "Renamed elsewhere".into())).unwrap();
        assert_eq!(store.room(&id).unwrap().unwrap().name, "Renamed elsewhere");
        assert_eq!(store.change("gone", |_| Ok::<_, StoreError>(())).unwrap_err().to_string(), "Room no longer exists");
        assert_eq!([store.copies_dir("a/../b"), store.aside_dir("a/../b")], ["copies", "aside"].map(|name| dir.path().join(name).join("ab")));
    }

    #[test]
    fn raises_only_the_old_limits() {
        let (_dir, old) = store(&[("settings.json", json!({ "maxToolSteps": 6, "maxLeadStepsBeforeCollaborate": 5 }))]);
        assert_eq!((old.settings().max_tool_steps, old.settings().max_lead_steps_before_collaborate), (Num(30.0), Num(5.0)));
        let (_dir, chosen) = store(&[("settings.json", json!({ "maxToolSteps": 6, "limitsVersion": 2 }))]);
        assert_eq!(chosen.settings().max_tool_steps, Num(6.0));
    }

    #[test]
    fn one_bad_value_does_not_lose_the_rest() {
        let (_dir, store) = store(&[("settings.json", json!({ "maxToolSteps": "many", "editor": "zed", "autoApplyEdits": true, "limitsVersion": 2 }))]);
        let settings = store.settings();
        assert_eq!((settings.max_tool_steps, settings.editor.as_str(), settings.auto_apply_edits), (Num(30.0), "zed", true));
        let (_dir, broken) = self::store(&[]);
        fs::write(broken.base.join("settings.json"), "{ half").unwrap();
        assert_eq!(broken.settings(), default_settings());
    }

    #[test]
    fn keeps_a_copy_of_a_damaged_file_only() {
        let (dir, store) = store(&[("notifications.json", json!([{ "id": "a" }])), ("settings.json", json!({ "editor": "zed" }))]);
        fs::write(store.base.join("costs.json"), "{ half").unwrap();
        for name in ["notifications.json", "settings.json", "costs.json"] {
            store.write_json(name, &json!({})).unwrap();
        }
        let mut kept: Vec<_> = fs::read_dir(&store.base).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).filter(|name| name.ends_with(".damaged")).collect();
        kept.sort();
        assert_eq!(kept, ["costs.json.damaged"]);
        drop(dir);
    }

    #[test]
    fn fills_in_what_an_old_room_left_out() {
        let (_dir, store) = store(&[
            ("settings.json", json!({ "defaultLead": "gemini", "defaultJudge": "chatgpt" })),
            ("rooms.json", json!([{ "id": "a", "createdAt": 2 }, { "id": "b", "createdAt": 1, "name": "B", "leadProvider": "mistral", "testCommand": "" }])),
        ]);
        let rooms = store.list_rooms().unwrap().rooms;
        let shown: Vec<_> = rooms.iter().map(|r| (r.name.as_str(), r.lead_provider.as_str(), r.judge_provider.as_str(), r.test_command.as_str())).collect();
        assert_eq!(shown, [("Default Room", "gemini", "chatgpt", "npm test"), ("B", "mistral", "chatgpt", "")]);
    }

    #[test]
    fn shows_rooms_in_the_old_single_file_without_moving_them() {
        let (dir, _) = store(&[("rooms.json", json!([{ "id": "a", "createdAt": 1 }, { "id": "b", "createdAt": 2 }]))]);
        let list = Store::open(dir.path(), Access::ReadOnly).list_rooms().unwrap();
        assert_eq!(list.rooms.iter().map(|room| room.id.as_str()).collect::<Vec<_>>(), ["b", "a"]);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    #[cfg(windows)]
    fn knows_when_the_current_app_is_running() {
        use std::os::windows::fs::OpenOptionsExt;
        let (dir, store) = store(&[]);
        assert!(!store.in_use());
        // As Chromium opens it: for writing, while others may read (FILE_SHARE_READ).
        let lock = dir.path().join("lockfile");
        let held = fs::OpenOptions::new().write(true).create(true).truncate(true).share_mode(1).open(&lock).unwrap();
        assert!(fs::File::open(&lock).is_ok() && store.in_use());
        drop(held);
        assert!(!store.in_use());
    }

    #[test]
    fn the_app_stays_running_unless_it_was_turned_off() {
        let (dir, store) = store(&[("settings.json", json!({ "limitsVersion": 2 }))]);
        let mut settings = store.settings();
        assert!(settings.stays_running());
        // The Electron app doesn't know the setting, so it is only written once it was chosen.
        store.save_settings(&settings).unwrap();
        assert!(!fs::read_to_string(dir.path().join("settings.json")).unwrap().contains("runInBackground"));
        settings.run_in_background = Some(false);
        store.save_settings(&settings).unwrap();
        assert!(!store.settings().stays_running());
    }

    #[test]
    fn costs_take_their_budgets_from_the_settings() {
        let (_dir, store) = store(&[
            ("settings.json", json!({ "sessionBudgetUsd": 25 })),
            ("costs.json", json!({ "sessionBudgetUsd": 1, "totalCostUsd": 1.5, "byProvider": { "claude": { "costUsd": 1.5, "requests": 3 } } })),
        ]);
        let costs = store.costs();
        assert_eq!((costs.session_budget_usd, costs.total_cost_usd), (Num(25.0), Num(1.5)));
        assert_eq!(costs.by_provider[&ProviderId::Claude].requests, Num(3.0));
        assert_eq!(costs.by_provider.len(), 5);
    }
}
