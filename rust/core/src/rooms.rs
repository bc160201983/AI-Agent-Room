//! Room files. Mirrors `electron/services/roomRepository.ts`: one file and one backup per room, in the same places.

use crate::json;
use crate::model::Room;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fmt;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

#[derive(Debug)]
pub enum StoreError {
    /// Something the user should read.
    Message(String),
    Io(io::Error),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::Message(text) => f.write_str(text),
            StoreError::Io(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<io::Error> for StoreError {
    fn from(error: io::Error) -> Self {
        StoreError::Io(error)
    }
}

impl From<serde_json::Error> for StoreError {
    fn from(error: serde_json::Error) -> Self {
        StoreError::Io(error.into())
    }
}

pub type Result<T> = std::result::Result<T, StoreError>;

pub(crate) fn message<T>(text: impl Into<String>) -> Result<T> {
    Err(StoreError::Message(text.into()))
}

const UNREADABLE: &str = "Room history could not be read. Restore the last good backup to continue.";

pub fn now_ms() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |t| t.as_millis() as f64)
}

/// Writes a whole new file and then swaps it in, so a crash never leaves half a file. It is on the disk before it takes
/// the old one's place. Otherwise a power cut could leave a room and its backup empty, as both are written moments apart.
pub(crate) fn write_atomic(target: &Path, text: &str) -> Result<()> {
    let mut name = target.file_name().unwrap_or_default().to_owned();
    name.push(format!(".{}.tmp", Uuid::new_v4()));
    let tmp = target.with_file_name(name);
    let write = || {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()
    };
    let written = write().and_then(|()| swap_in(&tmp, target));
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    Ok(written?)
}

/// Windows refuses to replace a file while something else, such as a virus scanner, looks at it. That takes a moment.
fn swap_in(from: &Path, to: &Path) -> io::Result<()> {
    for _ in 0..12 {
        match fs::rename(from, to) {
            Err(error) if cfg!(windows) && error.kind() == io::ErrorKind::PermissionDenied && !to.is_dir() => std::thread::sleep(std::time::Duration::from_millis(25)),
            done => return done,
        }
    }
    fs::rename(from, to)
}

fn write_room(target: &Path, room: &Room) -> Result<()> {
    write_atomic(target, &serde_json::to_string(room)?)
}

fn with_ending(file: &Path, ending: &str) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(ending);
    name.into()
}

fn backup_of(file: &Path) -> PathBuf {
    with_ending(file, ".bak")
}

pub(crate) enum ReadProblem {
    /// Broken JSON, or not a room. A backup may be better.
    Damaged,
    /// A good room this version can't show, such as one a newer version changed. It must be left alone.
    Unsupported,
}

/// What reading a folder of rooms found.
#[derive(Debug, Default)]
pub struct RoomList {
    pub rooms: Vec<Room>,
    /// Rooms whose files are damaged.
    pub damaged: usize,
    /// Good rooms that this version can't open.
    pub unsupported: usize,
}

/// What happened to each damaged room.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct RoomRecovery {
    pub restored: usize,
    pub set_aside: usize,
    pub failed: usize,
    pub folder: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    ReadWrite,
    /// Nothing is created, moved or changed.
    ReadOnly,
}

pub struct RoomRepository {
    base: PathBuf,
    dir: PathBuf,
    archive: PathBuf,
    access: Access,
}

pub(crate) fn stamp_of(file: &Path) -> Option<(SystemTime, u64)> {
    let about = fs::metadata(file).ok()?;
    Some((about.modified().ok()?, about.len()))
}

impl RoomRepository {
    pub fn new(base: impl Into<PathBuf>, access: Access) -> Self {
        let base = base.into();
        RoomRepository { dir: base.join("rooms-v2"), archive: base.join("room-archive"), base, access }
    }

    fn file_in(dir: &Path, id: &str) -> PathBuf {
        dir.join(format!("{:x}.json", Sha256::digest(id.as_bytes())))
    }

    pub(crate) fn file(&self, id: &str) -> PathBuf {
        Self::file_in(&self.dir, id)
    }

    fn writable(&self) -> Result<()> {
        if self.access == Access::ReadOnly { message("This version only shows your rooms. It doesn’t change them yet.") } else { Ok(()) }
    }

    /// Moves rooms out of the old single file once. Renaming a finished folder commits it, and rooms.json stays untouched.
    fn initialize(&self) -> Result<()> {
        if self.dir.exists() || self.access == Access::ReadOnly {
            return Ok(());
        }
        let records = self.legacy_rooms()?;
        let staging = self.base.join(format!("rooms-migration-{}", Uuid::new_v4()));
        fs::create_dir_all(&staging)?;
        for (id, room) in &records {
            let target = Self::file_in(&staging, id);
            write_atomic(&target, &room.to_string())?;
            fs::copy(&target, backup_of(&target))?;
        }
        Ok(fs::rename(&staging, &self.dir)?)
    }

    fn legacy_rooms(&self) -> Result<Vec<(String, Value)>> {
        let legacy = self.base.join("rooms.json");
        if !legacy.exists() {
            return Ok(vec![]);
        }
        let read = || -> Option<Vec<(String, Value)>> {
            let rows: Vec<Value> = json::parse(&fs::read_to_string(&legacy).ok()?).ok()?;
            let mut records: Vec<(String, Value)> = Vec::new();
            for row in rows {
                let id = room_id(&row)?.to_owned();
                if records.iter().any(|(known, _)| *known == id) {
                    return None;
                }
                records.push((id, row));
            }
            Some(records)
        };
        read().ok_or_else(|| {
            StoreError::Message("Could not read rooms.json. Your original history is intact. Restore a valid copy and retry.".into())
        })
    }

    pub(crate) fn files(&self) -> Result<Vec<PathBuf>> {
        self.initialize()?;
        Self::entries(&self.dir)
    }

    pub(crate) fn read(&self, file: &Path) -> std::result::Result<Room, ReadProblem> {
        let text = fs::read_to_string(file).map_err(|_| ReadProblem::Damaged)?;
        let data: Value = json::parse(&text).map_err(|_| ReadProblem::Damaged)?;
        let id = room_id(&data).ok_or(ReadProblem::Damaged)?;
        let expected = self.file(id);
        let name = file.to_string_lossy();
        if Path::new(name.strip_suffix(".bak").unwrap_or(&name)).file_name() != expected.file_name() {
            return Err(ReadProblem::Damaged);
        }
        serde_json::from_value(data).map_err(|_| ReadProblem::Unsupported)
    }

    /// When a room's file last changed and its size, to notice what another program wrote.
    pub fn stamp(&self, id: &str) -> Option<(SystemTime, u64)> {
        stamp_of(&self.file(id))
    }

    pub fn get(&self, id: &str) -> Result<Option<Room>> {
        self.initialize()?;
        let file = self.file(id);
        if !file.exists() && !backup_of(&file).exists() {
            return Ok(None);
        }
        match self.read(&file) {
            Ok(room) => Ok(Some(room)),
            Err(ReadProblem::Damaged) => message(UNREADABLE),
            Err(ReadProblem::Unsupported) => message("This room was saved by a different version of the app and can’t be opened here."),
        }
    }

    /// The main file of every room in a folder, also when only its backup is left.
    fn entries(dir: &Path) -> Result<Vec<PathBuf>> {
        if !dir.exists() {
            return Ok(vec![]);
        }
        let mut files = Vec::new();
        for entry in fs::read_dir(dir)? {
            let name = entry?.file_name();
            let Some(name) = name.to_str() else { continue };
            let main = name.strip_suffix(".bak").unwrap_or(name);
            if main.ends_with(".json") {
                files.push(dir.join(main));
            }
        }
        files.sort();
        files.dedup();
        Ok(files)
    }

    /// Every room that can be read, newest first. Fails only when there are rooms and none of them can be.
    pub fn list(&self, archived: bool) -> Result<RoomList> {
        self.initialize()?;
        let files = Self::entries(if archived { &self.archive } else { &self.dir })?;
        let mut read: Vec<_> = files.iter().map(|file| self.read(file)).collect();
        if !archived && !self.dir.exists() {
            // Read only, so these rooms were not moved out of the old single file.
            read.extend(self.legacy_rooms()?.into_iter().map(|(_, room)| serde_json::from_value(room).map_err(|_| ReadProblem::Unsupported)));
        }
        let mut found = RoomList::default();
        let any = !read.is_empty();
        for room in read {
            match room {
                Ok(room) => found.rooms.push(room),
                Err(ReadProblem::Damaged) => found.damaged += 1,
                Err(ReadProblem::Unsupported) => found.unsupported += 1,
            }
        }
        if any && found.rooms.is_empty() {
            return message(UNREADABLE);
        }
        found.rooms.sort_by(|a, b| b.created_at.total_cmp(&a.created_at));
        Ok(found)
    }

    pub fn create(&self, mut room: Room) -> Result<Room> {
        self.writable()?;
        self.initialize()?;
        let file = self.file(&room.id);
        if file.exists() || backup_of(&file).exists() {
            return message("Room already exists");
        }
        room.revision = Some(1.0.into());
        write_room(&file, &room)?;
        write_room(&backup_of(&file), &room)?;
        Ok(room)
    }

    /// Saves a room, unless it changed since this copy was read.
    pub fn save(&self, mut room: Room) -> Result<Room> {
        self.writable()?;
        let Some(current) = self.get(&room.id)? else { return message("Room no longer exists") };
        let revision = |r: &Room| r.revision.map_or(0.0, |n| *n);
        if revision(&room) != revision(&current) {
            return message("Room changed. Reload the latest version.");
        }
        room.revision = Some((revision(&current) + 1.0).into());
        self.replace(&current, &room)?;
        Ok(room)
    }

    /// Writes the next version of a room over the one on disk, which stays as the backup. The caller knows it is `current`.
    pub(crate) fn replace(&self, current: &Room, next: &Room) -> Result<()> {
        self.writable()?;
        let file = self.file(&next.id);
        write_room(&backup_of(&file), current)?;
        write_room(&file, next)
    }

    fn write_archive(&self, room: &Room) -> Result<()> {
        fs::create_dir_all(&self.archive)?;
        let file = Self::file_in(&self.archive, &room.id);
        write_room(&file, room)?;
        write_room(&backup_of(&file), room)
    }

    /// Keeps a copy of a room in the archive and gives back the copy's id.
    pub fn checkpoint(&self, source: &Room) -> Result<String> {
        self.writable()?;
        let id = Uuid::new_v4().to_string();
        let now = now_ms().into();
        let mut copy = Room { id: id.clone(), revision: Some(1.0.into()), name: format!("Checkpoint · {}", source.name), created_at: now, updated_at: now, ..source.clone() };
        for proposal in &mut copy.diff_proposals {
            proposal.room_id = id.clone();
        }
        self.write_archive(&copy)?;
        Ok(id)
    }

    /// Moves a room to the archive.
    pub fn remove(&self, id: &str) -> Result<()> {
        self.writable()?;
        let Some(current) = self.get(id)? else { return Ok(()) };
        self.write_archive(&current)?;
        remove_pair(&self.file(id))
    }

    /// Deletes an archived room for good. Rooms in use are never removed this way.
    pub fn purge(&self, id: &str) -> Result<()> {
        self.writable()?;
        let file = Self::file_in(&self.archive, id);
        if !file.exists() {
            return message("That room is no longer in the archive.");
        }
        remove_pair(&file)
    }

    pub fn restore(&self, id: &str) -> Result<Room> {
        self.writable()?;
        let file = Self::file_in(&self.archive, id);
        let Ok(mut room) = self.read(&file) else { return message(UNREADABLE) };
        room.updated_at = now_ms().into();
        let restored = self.create(room)?;
        remove_pair(&file)?;
        Ok(restored)
    }

    /// Restores each damaged room from its backup. If that is damaged too, both files are renamed so the room stops
    /// blocking the list. Nothing is deleted, and one bad room never stops the rest.
    pub fn recover(&self) -> Result<RoomRecovery> {
        self.writable()?;
        self.initialize()?;
        let mut result = RoomRecovery { folder: self.base.clone(), ..Default::default() };
        let files = [Self::entries(&self.dir)?, Self::entries(&self.archive)?].concat();
        for file in files {
            if !matches!(self.read(&file), Err(ReadProblem::Damaged)) {
                continue;
            }
            match self.recover_one(&file) {
                Ok(true) => result.restored += 1,
                Ok(false) => result.set_aside += 1,
                Err(_) => result.failed += 1,
            }
        }
        Ok(result)
    }

    fn recover_one(&self, file: &Path) -> Result<bool> {
        let ending = format!(".{}.damaged", now_ms());
        let backup = backup_of(file);
        if !matches!(self.read(&backup), Err(ReadProblem::Damaged)) {
            if file.exists() {
                fs::copy(file, with_ending(file, &ending))?;
            }
            write_atomic(file, &fs::read_to_string(&backup)?)?;
            return Ok(true);
        }
        for copy in [file, backup.as_path()] {
            if copy.exists() {
                fs::rename(copy, with_ending(copy, &ending))?;
            }
        }
        Ok(false)
    }
}

/// The room's id, if this is a room at all.
fn room_id(value: &Value) -> Option<&str> {
    let id = value.get("id")?.as_str().filter(|id| !id.is_empty())?;
    value.get("messages").is_none_or(Value::is_array).then_some(id)
}

fn remove_pair(file: &Path) -> Result<()> {
    let backup = backup_of(file);
    if backup.exists() {
        fs::remove_file(backup)?;
    }
    Ok(fs::remove_file(file)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, RoomRepository) {
        let dir = tempfile::tempdir().unwrap();
        let rooms = RoomRepository::new(dir.path(), Access::ReadWrite);
        (dir, rooms)
    }

    fn room(id: &str) -> Room {
        Room { id: id.into(), name: format!("Room {id}"), ..Default::default() }
    }

    fn files(dir: &Path) -> Vec<(String, Vec<u8>)> {
        let mut found: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .flat_map(|p| if p.is_dir() { files(&p) } else { vec![(p.to_string_lossy().into_owned(), fs::read(&p).unwrap())] })
            .collect();
        found.sort();
        found
    }

    #[test]
    fn saves_with_a_backup_of_the_version_before() {
        let (_dir, rooms) = store();
        let first = rooms.create(room("a")).unwrap();
        let second = rooms.save(Room { name: "New".into(), ..first.clone() }).unwrap();
        assert_eq!(second.revision, Some(2.0.into()));
        assert_eq!(rooms.get("a").unwrap(), Some(second));
        assert!(matches!(rooms.read(&backup_of(&rooms.file("a"))), Ok(old) if old == first));
        assert_eq!(rooms.save(first).unwrap_err().to_string(), "Room changed. Reload the latest version.");
        assert_eq!(rooms.create(room("a")).unwrap_err().to_string(), "Room already exists");
        assert_eq!(rooms.save(room("b")).unwrap_err().to_string(), "Room no longer exists");
    }

    #[test]
    fn moves_the_old_file_without_changing_it() {
        let (dir, rooms) = store();
        let old = r#"[{"id":"a","messages":[],"createdAt":1},{"id":"b","createdAt":2,"odd":[1]}]"#;
        fs::write(dir.path().join("rooms.json"), old).unwrap();
        let ids: Vec<_> = rooms.list(false).unwrap().rooms.into_iter().map(|r| r.id).collect();
        assert_eq!(ids, ["b", "a"]);
        assert_eq!(fs::read_to_string(dir.path().join("rooms.json")).unwrap(), old);
        assert!(fs::read_to_string(rooms.file("b")).unwrap().contains(r#""odd":[1]"#));
    }

    #[test]
    fn never_starts_over_when_the_old_file_is_broken() {
        for old in ["[{", "{}", r#"[{"id":""}]"#, r#"[{"id":"a"},{"id":"a"}]"#] {
            let (dir, rooms) = store();
            fs::write(dir.path().join("rooms.json"), old).unwrap();
            assert!(rooms.list(false).unwrap_err().to_string().starts_with("Could not read rooms.json"));
            assert!(!rooms.dir.exists());
        }
    }

    #[test]
    fn restores_a_damaged_room_and_keeps_the_damaged_file() {
        let (_dir, rooms) = store();
        rooms.create(room("a")).unwrap();
        rooms.create(room("b")).unwrap();
        fs::write(rooms.file("a"), "{ half").unwrap();
        assert_eq!(rooms.list(false).unwrap().damaged, 1);
        assert_eq!(rooms.get("a").unwrap_err().to_string(), UNREADABLE);
        let result = rooms.recover().unwrap();
        assert_eq!((result.restored, result.set_aside, result.failed), (1, 0, 0));
        assert_eq!(rooms.get("a").unwrap().unwrap().name, "Room a");
        assert!(files(&rooms.dir).iter().any(|(name, bytes)| name.ends_with(".damaged") && bytes == b"{ half"));

        fs::write(rooms.file("b"), "").unwrap();
        fs::write(backup_of(&rooms.file("b")), "").unwrap();
        assert_eq!(rooms.recover().unwrap().set_aside, 1);
        assert_eq!(rooms.list(false).unwrap().rooms.len(), 1);
    }

    #[test]
    fn leaves_a_room_it_cannot_open_alone() {
        let (_dir, rooms) = store();
        rooms.create(room("a")).unwrap();
        rooms.create(room("b")).unwrap();
        // A newer version might store the name another way.
        fs::write(rooms.file("a"), r#"{"id":"a","name":{"text":"A"},"messages":[]}"#).unwrap();
        let before = files(&rooms.dir);
        let list = rooms.list(false).unwrap();
        assert_eq!((list.rooms.len(), list.damaged, list.unsupported), (1, 0, 1));
        assert!(rooms.get("a").unwrap_err().to_string().contains("different version"));
        assert!(rooms.save(room("a")).is_err());
        assert_eq!(rooms.recover().unwrap().restored, 0);
        assert_eq!(files(&rooms.dir), before);
    }

    #[test]
    fn refuses_a_room_file_under_the_wrong_name() {
        let (_dir, rooms) = store();
        rooms.create(room("a")).unwrap();
        fs::copy(rooms.file("a"), rooms.file("b")).unwrap();
        assert_eq!(rooms.list(false).unwrap().damaged, 1);
    }

    #[test]
    fn archives_restores_and_deletes() {
        let (_dir, rooms) = store();
        rooms.create(room("a")).unwrap();
        rooms.remove("a").unwrap();
        assert_eq!(rooms.get("a").unwrap(), None);
        assert_eq!(rooms.list(true).unwrap().rooms.len(), 1);
        assert_eq!(rooms.restore("a").unwrap().name, "Room a");
        assert_eq!(rooms.list(true).unwrap().rooms.len(), 0);
        let copy = rooms.checkpoint(&rooms.get("a").unwrap().unwrap()).unwrap();
        assert_eq!(rooms.list(true).unwrap().rooms[0].name, "Checkpoint · Room a");
        rooms.purge(&copy).unwrap();
        assert!(rooms.purge(&copy).is_err());
        assert!(files(&rooms.archive).is_empty());
    }

    #[test]
    fn read_only_changes_nothing() {
        let (dir, rooms) = store();
        rooms.create(room("a")).unwrap();
        fs::write(rooms.file("b"), "broken").unwrap();
        let before = files(dir.path());
        let view = RoomRepository::new(dir.path(), Access::ReadOnly);
        let shown = view.list(false).unwrap().rooms.remove(0);
        assert!(view.save(shown.clone()).is_err() && view.create(room("c")).is_err() && view.remove("a").is_err());
        assert!(view.recover().is_err() && view.checkpoint(&shown).is_err() && view.restore("a").is_err() && view.purge("a").is_err());
        assert_eq!(files(dir.path()), before);

        // It shows an older version's rooms without moving them.
        let old = tempfile::tempdir().unwrap();
        fs::write(old.path().join("rooms.json"), r#"[{"id":"a"}]"#).unwrap();
        assert_eq!(RoomRepository::new(old.path(), Access::ReadOnly).list(false).unwrap().rooms.len(), 1);
        assert_eq!(files(old.path()).len(), 1);
    }
}
