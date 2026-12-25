//! Files sent with a message. Mirrors `shared/attachments.ts` and `electron/services/attachments.ts`.

use crate::files::{is_private, project_path, relative_path};
use crate::trouble::{Outcome, fail};
use agent_room_agents::Image;
use agent_room_core::context::js_start;
use agent_room_core::model::{MessageRole, Room, RoomMessage};
use agent_room_core::store::Store;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::Path;
use std::time::Duration;
use uuid::Uuid;

pub const MAX_FILES: usize = 12;
pub const MAX_FILE: u64 = 16 * 1024 * 1024;
pub const MAX_IMAGE: usize = 5 * 1024 * 1024;
const MAX_TEXT: usize = 12_000;
const MAX_QUEUED: usize = 50;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Content {
    /// The text, or its start when it is long.
    Text { data: String, #[serde(default)] truncated: bool },
    /// The picture's bytes in base64.
    Image { data: String, mime: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    pub name: String,
    pub size: u64,
    #[serde(flatten)]
    pub content: Content,
}

/// A message waiting to be sent to a busy room, kept so that it survives closing the app.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Queued {
    pub id: String,
    pub text: String,
    pub files: Vec<Attachment>,
}

pub(crate) fn image_type(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [255, 216, 255, ..] => Some("image/jpeg"),
        [137, 80, 78, 71, ..] => Some("image/png"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("image/webp"),
        _ => None,
    }
}

fn check_name(name: &str) -> Outcome<()> {
    if name.is_empty() || name.chars().any(|c| c.is_control()) || name.split(['/', '\\']).any(|part| is_private(part) || part == "..") {
        return fail("Private files and invalid file names cannot be attached.");
    }
    Ok(())
}

/// Reads a file the user chose. Inside the project its name is the project's, and the project's rules apply.
pub fn load(file: &Path, root: Option<&str>) -> Outcome<Attachment> {
    let full = file.display().to_string();
    let inside = root.and_then(|root| relative_path(root, &full).ok().map(|name| (root, name)));
    let (name, path) = match &inside {
        Some((root, name)) => (name.clone(), project_path(root, name)?),
        None => (file.file_name().unwrap_or_default().to_string_lossy().into_owned(), file.to_owned()),
    };
    check_name(&name)?;
    let Ok(about) = fs::symlink_metadata(&path) else { return fail("Unable to open this file.") };
    if !about.is_file() {
        return fail("Choose a regular file.");
    }
    if about.len() == 0 {
        return fail("This file is empty.");
    }
    if about.len() > MAX_FILE {
        return fail("Choose a file up to 16 MB.");
    }
    from_bytes(name, fs::read(&path)?)
}

/// A file or picture that is already in memory, such as a pasted one.
pub fn from_bytes(name: String, bytes: Vec<u8>) -> Outcome<Attachment> {
    let size = bytes.len() as u64;
    if let Some(mime) = image_type(&bytes) {
        if bytes.len() > MAX_IMAGE {
            return fail("Choose an image up to 5 MB.");
        }
        return Ok(Attachment { name, size, content: Content::Image { data: STANDARD.encode(bytes), mime: mime.into() } });
    }
    let Some(text) = String::from_utf8(bytes).ok().filter(|text| !text.contains('\0')) else { return fail("Attach a text file or a PNG, JPEG or WebP picture.") };
    let start = js_start(&text, MAX_TEXT);
    Ok(Attachment { name, size, content: Content::Text { truncated: start.len() < text.len(), data: start.into() } })
}

/// Checks files again before they go to an agent.
pub fn validate(files: &[Attachment]) -> Outcome<()> {
    if files.len() > MAX_FILES {
        return fail(format!("Attach up to {MAX_FILES} files."));
    }
    for file in files {
        check_name(&file.name)?;
        match &file.content {
            Content::Text { data, .. } if data.is_empty() => return fail("Invalid attachment."),
            Content::Text { data, .. } if agent_room_core::context::js_len(data) > MAX_TEXT => return fail("Text excerpt is too large."),
            Content::Text { .. } => {}
            Content::Image { data, mime } => {
                let bytes = STANDARD.decode(data).unwrap_or_default();
                if bytes.len() > MAX_IMAGE {
                    return fail("Choose an image up to 5 MB.");
                }
                if bytes.len() as u64 != file.size || image_type(&bytes) != Some(mime) {
                    return fail("Invalid image.");
                }
            }
        }
    }
    Ok(())
}

impl Attachment {
    /// A picture's bytes and type.
    pub fn picture(&self) -> Option<(Vec<u8>, &str)> {
        let Content::Image { data, mime } = &self.content else { return None };
        Some((STANDARD.decode(data).ok()?, mime))
    }
}

/// The attached text as the agent reads it.
pub fn in_words(files: &[Attachment]) -> Vec<String> {
    files.iter().map(|file| match &file.content {
        Content::Image { .. } => format!("Attached image: {}", file.name),
        Content::Text { data, truncated } => format!("--- Attached file: {}{} ---\n{data}\n--- End of file ---", file.name, if *truncated { " (opening excerpt)" } else { "" }),
    }).collect()
}

/// Keeps pictures out of the room's file, and gives a command-line agent only this message's copies.
pub fn save_images(store: &Store, files: &[Attachment]) -> Outcome<Option<String>> {
    let images: Vec<_> = files.iter().filter_map(|f| if let Content::Image { data, mime } = &f.content { Some((data, mime)) } else { None }).collect();
    if images.is_empty() {
        return Ok(None);
    }
    let id = Uuid::new_v4().to_string();
    let folder = store.folder().join("attachments").join(&id);
    fs::create_dir_all(&folder)?;
    for (n, (data, mime)) in images.into_iter().enumerate() {
        let Ok(bytes) = STANDARD.decode(data) else { return fail("Invalid image.") };
        fs::write(folder.join(format!("image-{}.{}", n + 1, mime.trim_start_matches("image/"))), bytes)?;
    }
    Ok(Some(id))
}

/// The sets of pictures in a room's messages.
pub fn image_sets(room: &Room) -> BTreeSet<String> {
    room.messages.iter().filter_map(|m| m.image_set.clone()).collect()
}

/// Deletes pictures of a room that is gone for good. A copy of a room shares its pictures, so what another room still has
/// stays, and so does everything when a room can't be read to tell.
pub fn forget_images(store: &Store, room_id: &str, sets: BTreeSet<String>) {
    let all = store.folder().join("attachments");
    let _ = fs::remove_dir_all(all.join("opened").join(short_hash(room_id.as_bytes())));
    let mut left: BTreeSet<String> = sets.into_iter().filter(|id| id.len() == 36 && Uuid::parse_str(id).is_ok()).collect();
    for archived in [false, true] {
        match store.rooms.list(archived) {
            Ok(list) if list.damaged + list.unsupported == 0 => list.rooms.iter().flat_map(image_sets).for_each(|id| { left.remove(&id); }),
            _ => return,
        }
    }
    for id in left {
        let _ = fs::remove_dir_all(all.join(id));
    }
}

/// A name for something, that says nothing about what it is.
fn short_hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().take(16).map(|byte| format!("{byte:02x}")).collect()
}

/// A copy of a picture an agent opened. A command-line agent needs the picture's folder, and this one holds only what
/// was opened in the same room, never the user's other files.
pub(crate) fn keep_opened(store: &Store, room_id: &str, bytes: &[u8], mime: &str) -> Outcome<Image> {
    const WEEK: Duration = Duration::from_secs(7 * 24 * 60 * 60);
    let all = store.folder().join("attachments").join("opened");
    let folder = all.join(short_hash(room_id.as_bytes()));
    fs::create_dir_all(&folder)?;
    let path = folder.join(format!("{}.{}", short_hash(bytes), mime.trim_start_matches("image/")));
    // Written again, a copy counts as new.
    fs::write(&path, bytes)?;
    // Copies are only needed while agents work, so old ones go.
    for file in fs::read_dir(&all)?.flatten().filter_map(|room| fs::read_dir(room.path()).ok()).flatten().flatten() {
        let old = file.metadata().and_then(|about| about.modified()).ok().and_then(|at| at.elapsed().ok()).is_some_and(|age| age > WEEK);
        if old {
            let _ = fs::remove_file(file.path());
        }
    }
    Ok(Image { path, mime: mime.into() })
}

/// The pictures of the latest message from the user.
pub fn images_for<'a>(store: &Store, messages: impl Iterator<Item = &'a RoomMessage>) -> Outcome<Vec<Image>> {
    let latest = messages.filter(|m| m.role == MessageRole::User).last().and_then(|m| m.image_set.as_deref());
    let Some(id) = latest else { return Ok(vec![]) };
    if Uuid::parse_str(id).is_err() || id.len() != 36 {
        return fail("Invalid image reference.");
    }
    let Ok(items) = fs::read_dir(store.folder().join("attachments").join(id)) else { return fail("Attached images are missing. Please attach them again.") };
    let mut images: Vec<(u32, Image)> = items.flatten().filter_map(|item| {
        let name = item.file_name().to_string_lossy().into_owned();
        let (number, kind) = name.strip_prefix("image-")?.split_once('.')?;
        matches!(kind, "png" | "jpeg" | "webp").then_some(())?;
        Some((number.parse().ok()?, Image { path: item.path(), mime: format!("image/{kind}") }))
    }).collect();
    images.sort_by_key(|(number, _)| *number);
    Ok(images.into_iter().map(|(_, image)| image).collect())
}

fn clean(value: &Value) -> Option<Queued> {
    let files = value.get("files")?.as_array()?.iter().take(MAX_FILES).filter_map(|f| serde_json::from_value(f.clone()).ok()).collect::<Vec<Attachment>>();
    let queued = Queued { id: value.get("id")?.as_str()?.into(), text: value.get("text")?.as_str()?.into(), files };
    (!queued.text.trim().is_empty() || !queued.files.is_empty()).then_some(queued)
}

/// Something that is being written for GitHub: a reply, which is only a text, or a new issue or pull request.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Written {
    pub title: String,
    pub text: String,
    pub labels: Vec<String>,
    /// The branches of a pull request.
    pub from: String,
    pub into: String,
}

impl Written {
    pub fn is_empty(&self) -> bool {
        self.title.trim().is_empty() && self.text.trim().is_empty()
    }
}

/// What was typed but not sent yet, kept so that it survives closing the app.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Unsent {
    /// The message box of each room.
    pub messages: BTreeMap<String, Queued>,
    /// Questions for each room's side chat.
    pub side: BTreeMap<String, String>,
    /// Messages for rooms on other PCs.
    pub away: BTreeMap<String, String>,
    pub github: BTreeMap<String, Written>,
}

/// The rooms there are. Missing when a part of the history can't be read: a room that isn't found may still be restored.
fn known_rooms(store: &Store) -> Option<BTreeSet<String>> {
    store.rooms.list(false).ok().filter(|list| list.damaged + list.unsupported == 0).map(|list| list.rooms.into_iter().map(|r| r.id).collect())
}

/// Damaged parts and rooms that no longer exist are left out.
pub fn unsent(store: &Store) -> Unsent {
    let known = known_rooms(store);
    let there = |room: &String| known.as_ref().is_none_or(|known| known.contains(room));
    let mut saved = store.read_object("unsent.json");
    let mut part = |name: &str| match saved.remove(name) {
        Some(Value::Object(part)) => part.into_iter().collect::<Vec<_>>(),
        _ => vec![],
    };
    let text = |(place, text): (String, Value)| Some((place, text.as_str().filter(|text| !text.trim().is_empty())?.to_owned()));
    Unsent {
        messages: part("messages").into_iter().filter_map(|(room, message)| Some((room, clean(&message)?))).filter(|(room, _)| there(room)).collect(),
        side: part("side").into_iter().filter_map(text).filter(|(room, _)| there(room)).collect(),
        away: part("away").into_iter().filter_map(text).collect(),
        github: part("github").into_iter().filter_map(|(place, written)| Some((place, serde_json::from_value::<Written>(written).ok().filter(|written| !written.is_empty())?))).collect(),
    }
}

pub fn save_unsent(store: &Store, unsent: &Unsent) -> Outcome<()> {
    Ok(store.write_json("unsent.json", unsent)?)
}

/// Messages waiting for a busy room. They live apart from the room, so an agent's own saves never overwrite them.
/// Damaged ones and rooms that no longer exist are left out.
pub fn queues(store: &Store) -> BTreeMap<String, Vec<Queued>> {
    let known = known_rooms(store);
    let saved = store.read_object("queues.json");
    saved.into_iter().filter(|(room, _)| known.as_ref().is_none_or(|known| known.contains(room)))
        .map(|(room, items)| (room, items.as_array().into_iter().flatten().filter_map(clean).take(MAX_QUEUED).collect::<Vec<_>>()))
        .filter(|(_, items)| !items.is_empty()).collect()
}

pub fn save_queues(store: &Store, queues: &BTreeMap<String, Vec<Queued>>) -> Outcome<()> {
    let kept: BTreeMap<_, _> = queues.iter().filter(|(_, items)| !items.is_empty()).collect();
    Ok(store.write_json("queues.json", &kept)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_room_core::rooms::Access;
    use serde_json::json;

    const PNG: &[u8] = &[137, 80, 78, 71, 13, 10, 26, 10, 1, 2];

    #[test]
    fn pictures_go_with_the_last_room_that_has_them() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), Access::ReadWrite);
        let picture = |name: &str| Attachment { name: name.into(), size: PNG.len() as u64, content: Content::Image { data: STANDARD.encode(PNG), mime: "image/png".into() } };
        let sets = [(); 2].map(|()| save_images(&store, &[picture("a.png")]).unwrap().unwrap());
        let there = |set: &str| dir.path().join("attachments").join(set).exists();
        let with = |name: &str, sets: &[&String]| {
            let id = store.create_room(name, None, false).unwrap().id.clone();
            let say = |set: &&String| RoomMessage { id: (*set).clone(), image_set: Some((*set).clone()), ..Default::default() };
            store.change(&id, |room| -> Outcome<()> { room.messages.extend(sets.iter().map(say)); Ok(()) }).unwrap();
            id
        };
        let (first, second) = (with("First", &[&sets[0], &sets[1]]), with("Second", &[&sets[1]]));
        keep_opened(&store, &first, PNG, "image/png").unwrap();
        let of = |id: &str| image_sets(&store.room(id).unwrap().unwrap());
        let gone = |id: &str| { let had = of(id); store.remove(id).unwrap(); store.rooms.purge(id).unwrap(); forget_images(&store, id, had); };
        gone(&first);
        assert_eq!((there(&sets[0]), there(&sets[1])), (false, true), "the other room still shows the second one");
        assert_eq!(fs::read_dir(dir.path().join("attachments/opened")).unwrap().count(), 0);
        gone(&second);
        assert!(!there(&sets[1]));
        // A name that isn't one of ours never leaves the folder.
        fs::create_dir(dir.path().join("mine")).unwrap();
        forget_images(&store, "x", BTreeSet::from(["../mine".to_owned(), String::new()]));
        assert!(dir.path().join("mine").exists() && dir.path().join("attachments").exists());
    }

    #[test]
    fn reads_checks_and_keeps_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        fs::create_dir_all(root.join("src")).unwrap();
        for (name, bytes) in [("src/a.ts", b"let a;".as_slice()), ("pic.png", PNG), (".env", b"KEY=1"), ("empty", b""), ("odd.bin", b"a\0b")] {
            fs::write(root.join(name), bytes).unwrap();
        }
        fs::write(dir.path().join("long.txt"), "é".repeat(20_000)).unwrap();
        let project = root.display().to_string();
        let load = |name: &str| super::load(&root.join(name), Some(&project));
        let text = load("src/a.ts").unwrap();
        assert_eq!((text.name.as_str(), &text.content), ("src/a.ts", &Content::Text { data: "let a;".into(), truncated: false }));
        assert!(load(".env").is_err() && load("empty").is_err() && load("odd.bin").is_err() && load("gone").is_err() && load("src").is_err());
        let long = super::load(&dir.path().join("long.txt"), Some(&project)).unwrap();
        assert!(long.name == "long.txt" && matches!(&long.content, Content::Text { truncated: true, data } if data.chars().count() == 12_000));
        let image = load("pic.png").unwrap();
        let files = vec![text, long, image.clone()];
        validate(&files).unwrap();
        assert!(validate(&vec![image.clone(); 13]).is_err() && validate(&[Attachment { size: 3, ..image.clone() }]).is_err());
        assert!(in_words(&files)[1].contains("(opening excerpt)") && in_words(&files)[2] == "Attached image: pic.png");

        let store = Store::open(dir.path().join("data"), Access::ReadWrite);
        let set = save_images(&store, &vec![image; 11]).unwrap();
        let message = |role, image_set| RoomMessage { role, image_set, ..Default::default() };
        let messages = [message(MessageRole::User, set), message(MessageRole::Assistant, None)];
        let images = images_for(&store, messages.iter()).unwrap();
        assert!(images.len() == 11 && images[1].path.ends_with("image-2.png") && fs::read(&images[10].path).unwrap() == PNG);
        assert!(images_for(&store, [message(MessageRole::User, Some("../../x".into()))].iter()).is_err());
        assert!(images_for(&store, [message(MessageRole::User, None)].iter()).unwrap().is_empty());
    }

    #[test]
    fn what_was_typed_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), Access::ReadWrite);
        assert_eq!(unsent(&store), Unsent::default());
        let room = store.create_room("A", None, false).unwrap().id.clone();
        let one = |place: &str, text: &str| BTreeMap::from([(place.to_owned(), text.to_owned())]);
        let typed = Unsent {
            messages: BTreeMap::from([(room.clone(), Queued { text: "Fix the".into(), files: vec![Attachment { name: "a.ts".into(), size: 1, content: Content::Text { data: "a".into(), truncated: false } }], ..Default::default() })]),
            side: one(&room, "Why?"),
            away: one("pc/room", "Hello"),
            github: BTreeMap::from([("mira/Night-Sky new issue".to_owned(), Written { title: "Stars".into(), labels: vec!["bug".into()], ..Default::default() })]),
        };
        save_unsent(&store, &typed).unwrap();
        assert_eq!(unsent(&store), typed);
        // Empty and damaged ones, and rooms that are gone, are left out. The rest stays.
        store.write_json("unsent.json", &json!({ "messages": { "gone": { "id": "", "text": "x", "files": [] }, room.clone(): { "text": 1 } }, "side": { "gone": "x", room.clone(): " " }, "away": { "pc/room": "Hello", "pc/two": 2 }, "github": { "a#1": { "text": "Thanks" }, "a#2": { "text": " " }, "a#3": 3 } })).unwrap();
        assert_eq!(unsent(&store), Unsent { away: one("pc/room", "Hello"), github: BTreeMap::from([("a#1".to_owned(), Written { text: "Thanks".into(), ..Default::default() })]), ..Default::default() });
        store.write_json("unsent.json", &json!({ "messages": 3 })).unwrap();
        assert_eq!(unsent(&store), Unsent::default());
    }

    #[test]
    fn waiting_messages_survive_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), Access::ReadWrite);
        let room = store.create_room("A", None, false).unwrap();
        // As the current app writes them, with a damaged one and a room that is gone.
        store.write_json("queues.json", &json!({ room.id.clone(): [{ "id": "1", "text": "Next", "files": [{ "name": "a.ts", "size": 3, "kind": "text", "data": "abc", "truncated": false }, { "name": 1 }] }, { "id": 2 }, { "id": "3", "text": " ", "files": [] }], "gone": [{ "id": "1", "text": "x", "files": [] }] })).unwrap();
        let read = queues(&store);
        assert_eq!((read.len(), read[&room.id].len(), read[&room.id][0].files.len()), (1, 1, 1));
        save_queues(&store, &read).unwrap();
        assert_eq!(queues(&store), read);
        // A room whose file is damaged keeps its waiting messages until it is restored.
        store.create_room("B", None, false).unwrap();
        let file = fs::read_dir(dir.path().join("rooms-v2")).unwrap().flatten().map(|entry| entry.path())
            // Not its backup, which is beside it.
            .find(|path| path.extension().is_some_and(|end| end == "json") && fs::read_to_string(path).is_ok_and(|text| text.contains(&room.id))).unwrap();
        fs::write(file, "{ half").unwrap();
        assert_eq!(store.rooms.list(false).unwrap().damaged, 1);
        assert_eq!(queues(&store), read);
    }
}
