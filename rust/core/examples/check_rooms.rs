//! Checks that rooms come back the same after reading and saving. Prints counts only, never what a room says.
//! Usage: cargo run --example check_rooms -- <a copy of the app's data folder>

use agent_room_core::json;
use agent_room_core::model::Room;
use agent_room_core::rooms::Access;
use agent_room_core::store::Store;
use serde_json::Value;
use std::time::Instant;

fn differences(path: &str, a: &Value, b: &Value, found: &mut Vec<String>) {
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => {
            for key in a.keys().chain(b.keys().filter(|k| !a.contains_key(*k))) {
                differences(&format!("{path}.{key}"), a.get(key).unwrap_or(&Value::Null), b.get(key).unwrap_or(&Value::Null), found);
            }
            if a.len() != b.len() {
                found.push(format!("{path}: {} fields became {}", a.len(), b.len()));
            }
        }
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => a.iter().zip(b).for_each(|(a, b)| differences(&format!("{path}[]"), a, b, found)),
        _ if a == b => {}
        _ => found.push(format!("{path} changed")),
    }
}

fn main() {
    let dir = std::env::args().nth(1).expect("the folder to check");
    let mut found = vec![];
    for entry in std::fs::read_dir(format!("{dir}/rooms-v2")).expect("rooms") {
        let file = entry.expect("file").path();
        let text = std::fs::read_to_string(&file).expect("text");
        let before: Value = json::parse(&text).expect("JSON");
        let room: Room = json::parse(&text).expect("a room");
        differences("room", &before, &serde_json::to_value(&room).expect("JSON"), &mut found);
        let same_text = serde_json::to_string(&room).expect("JSON") == text;
        println!("{} KB, {} messages, {} changes, {} tasks, identical text: {same_text}", text.len() / 1024, room.messages.len(), room.diff_proposals.len(), room.tasks().len());
    }
    found.sort();
    found.dedup();
    println!("{} differences {found:?}", found.len());
    let start = Instant::now();
    let store = Store::open(&dir, Access::ReadOnly);
    let list = store.list_rooms().expect("rooms");
    println!("{} rooms, {} damaged, {} unsupported, read in {} ms", list.rooms.len(), list.damaged, list.unsupported, start.elapsed().as_millis());
}
