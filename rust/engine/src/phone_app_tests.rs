//! Stand-in PCs for the phone app's own connection tests in `mobile/test`. For as many PCs as `PHONE_APP_PCS` says, this
//! prints an address and a code, and does what the app would do. It ends after `PHONE_APP_SECONDS`.
//!
//! `cargo test -p agent-room-engine --lib phone_app -- --ignored --nocapture`

use super::tests::{HOME, room, stream};
use super::*;
use agent_room_core::json::parse;
use agent_room_core::rooms::Access as Files;
use std::sync::OnceLock;

#[derive(Default)]
struct Acting {
    rooms: Mutex<Vec<Room>>,
    busy: Mutex<HashSet<String>>,
    commands: Mutex<Vec<CommandRequest>>,
    count: Mutex<u32>,
    /// The rooms whose side chat is answering.
    aside: Mutex<HashSet<String>>,
    phones: OnceLock<Weak<Phones>>,
}

impl Acting {
    fn emit(&self, room: &str, event: &Event) {
        if let Some(phones) = self.phones.get().and_then(Weak::upgrade) {
            phones.observe(room, event);
        }
    }

    fn id(&self, kind: &str) -> String {
        let mut count = locked(&self.count);
        *count += 1;
        format!("{kind}{count}")
    }

    fn add(&self, room: &str, mut message: Value) {
        message["id"] = json!(self.id("m"));
        message["timestamp"] = number(now_ms());
        let message: RoomMessage = parse(&message.to_string()).unwrap();
        locked(&self.rooms).iter_mut().find(|r| r.id == room).unwrap().messages.push(message.clone());
        self.emit(room, &Event::MessageAdded(Arc::new(message)));
    }
}

impl Acting {
    fn say_aside(&self, room: &str, mut message: Value) {
        message["id"] = json!(self.id("s"));
        message["timestamp"] = number(now_ms());
        let message: SideMessage = parse(&message.to_string()).unwrap();
        let mut rooms = locked(&self.rooms);
        let room = rooms.iter_mut().find(|r| r.id == room).unwrap();
        match &mut room.workstream {
            Some(stream) => stream.side.push(message),
            None => room.side.get_or_insert_default().push(message),
        }
    }
}

impl Host for Arc<Acting> {
    fn rooms(&self) -> Outcome<Vec<Arc<Room>>> {
        Ok(locked(&self.rooms).iter().cloned().map(Arc::new).collect())
    }
    fn room(&self, id: &str) -> Option<Arc<Room>> {
        locked(&self.rooms).iter().find(|room| room.id == id).cloned().map(Arc::new)
    }
    fn busy(&self, id: &str) -> bool {
        locked(&self.busy).contains(id)
    }
    fn commands(&self) -> Vec<CommandRequest> {
        locked(&self.commands).clone()
    }
    fn send(&self, room: &str, text: &str) -> Outcome<()> {
        locked(&self.busy).insert(room.into());
        self.emit(room, &Event::RunStarted { run_id: self.id("run"), at: now_ms(), lead: ProviderId::Claude });
        self.add(room, json!({ "role": "user", "content": text }));
        let steps = json!([{ "id": "1", "text": "Read the tests", "status": "completed" }, { "id": "2", "text": "Run the tests", "status": "in_progress", "activeText": "Running the tests" }, { "id": "3", "text": "Report", "status": "pending" }]);
        self.add(room, json!({ "role": "assistant", "providerId": "claude", "content": "", "plans": [{ "providerId": "claude", "source": "claude", "updatedAt": now_ms(), "steps": steps }] }));
        self.emit(room, &Event::Progress { agent: ProviderId::Claude, text: "Looking at the tests".into(), at: now_ms(), message_id: None, phase: None });
        let request = CommandRequest { id: self.id("cmd"), room_id: room.into(), provider_id: ProviderId::Claude, command: "npm test".into(), folder: "C:/project".into(), requested_at: now_ms() };
        locked(&self.commands).push(request.clone());
        self.emit(room, &Event::CommandRequested(request));
        Ok(())
    }
    fn note(&self, room: &str, id: &str, text: &str) -> bool {
        let note = parse(&json!([{ "id": id, "text": text, "at": now_ms() }]).to_string()).unwrap();
        let mut rooms = locked(&self.rooms);
        let last = rooms.iter_mut().find(|r| r.id == room).and_then(|r| r.messages.last_mut()).unwrap();
        last.notes = Some(note);
        let message_id = last.id.clone();
        drop(rooms);
        self.emit(room, &Event::NotesRead { message_id, note_ids: vec![id.into()] });
        true
    }
    fn stop(&self, room: &str) {
        let waiting = locked(&self.commands).extract_if(.., |command| command.room_id == room).collect::<Vec<_>>();
        for command in waiting {
            self.emit(room, &Event::CommandResolved { request_id: command.id });
        }
        locked(&self.busy).remove(room);
        self.emit(room, &Event::RunEnded { stopped: true });
    }
    fn make(&self, new: New) -> Outcome<Arc<Room>> {
        let id = self.id("new");
        let made = match new {
            New::Room { folder, read_only, mode, lead, .. } => room(&id, json!({ "name": "Room 3", "workspacePath": folder, "readOnlyWorkspace": read_only, "mode": mode, "leadProvider": lead, "messages": [] })),
            New::Stream(setup) => {
                let mut plan = stream(json!([]));
                plan["goal"] = json!(setup.goal);
                room(&id, json!({ "name": setup.goal, "workspacePath": setup.workspace_path, "messages": [], "workstream": plan }))
            }
        };
        locked(&self.rooms).push(made.clone());
        let made = Arc::new(made);
        self.emit(&id, &Event::RoomMade(made.clone()));
        Ok(made)
    }
    fn take_away(&self, room: &str, _: bool) -> Outcome<()> {
        if self.busy(room) {
            self.stop(room);
        }
        locked(&self.rooms).retain(|one| one.id != room);
        self.emit(room, &Event::RoomGone { next: None });
        Ok(())
    }
    fn answer(&self, command: &str, approved: bool) {
        let Some(done) = locked(&self.commands).extract_if(.., |one| one.id == command).next() else { return };
        self.emit(&done.room_id, &Event::CommandResolved { request_id: done.id });
        self.add(&done.room_id, json!({ "role": "assistant", "providerId": "claude", "content": if approved { "Tests pass." } else { "Skipped the tests." } }));
        locked(&self.busy).remove(&done.room_id);
        self.emit(&done.room_id, &Event::RunEnded { stopped: false });
    }
    fn ask_side(&self, room: &str, text: &str) -> Outcome<()> {
        if !locked(&self.aside).insert(room.into()) {
            return crate::trouble::fail("Wait for the current answer first.");
        }
        self.say_aside(room, json!({ "role": "user", "content": text, "passed": text.starts_with("Skip").then_some("read") }));
        let (me, room) = (self.clone(), room.to_owned());
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            me.say_aside(&room, json!({ "role": "assistant", "content": "One task is left." }));
            locked(&me.aside).remove(&room);
            me.emit(&room, &Event::SideEnded { error: None });
        });
        Ok(())
    }
    fn answering(&self, room: &str) -> bool {
        locked(&self.aside).contains(room)
    }
    fn settings(&self) -> AppSettings {
        agent_room_core::catalog::default_settings()
    }
    fn used(&self, _: &str) -> Vec<Arc<Entry>> {
        vec![]
    }
    fn limits(&self) -> Vec<PlanLimit> {
        std::thread::sleep(Duration::from_millis(300));
        vec![PlanLimit { agent: ProviderId::Claude, name: "5 hours".into(), percent: 62, resets: Some(Num(now_ms() + 3_600_000.0)), reset_text: None }]
    }
}

#[test]
#[ignore = "Runs beside the phone app's tests"]
fn stands_in_for_pcs() {
    let set = |name: &str, usual: u64| std::env::var(name).ok().and_then(|value| value.parse().ok()).unwrap_or(usual);
    let tasks = json!([
        { "id": "t1", "number": 1, "title": "Update the changelog", "details": "", "status": "done", "costUsd": 0, "createdAt": 1 },
        { "id": "t2", "number": 2, "title": "Build installers", "details": "", "status": "todo", "stoppedAt": 2, "costUsd": 0, "createdAt": 1 }
    ]);
    let mut release = stream(tasks);
    release["goal"] = json!("Ship version 2.0");
    let change = json!({ "id": "d1", "roomId": "w1", "filePath": "CHANGELOG.md", "proposedBy": "claude", "explanation": "Lists what is new.", "originalContent": "", "newContent": "",
        "unifiedDiff": "--- CHANGELOG.md\n+++ CHANGELOG.md\n@@ -1,1 +1,2 @@\n # Changes\n+## 2.0\n", "status": "applied", "createdAt": 1 });
    let pcs = (0..set("PHONE_APP_PCS", 1)).map(|_| {
        let dir = tempfile::tempdir().unwrap();
        let port = std::net::TcpListener::bind((HOME, 0)).unwrap().local_addr().unwrap().port();
        std::fs::write(dir.path().join(FILE), json!({ "enabled": true, "port": port, "phones": [] }).to_string()).unwrap();
        let app = Arc::new(Acting::default());
        *locked(&app.rooms) = vec![room("r1", json!({ "name": "Login page" })), room("w1", json!({ "name": "Release 2.0", "workstream": release, "diffProposals": [change] }))];
        let phones = Phones::new(Arc::new(Store::open(dir.path(), Files::ReadWrite)), Box::new(app.clone()), Box::new(|| Some(HOME)), Box::new(|| {}));
        let _ = app.phones.set(Arc::downgrade(&phones));
        phones.start();
        phones.pair_code().unwrap();
        println!("PC {HOME}:{port}={}", phones.status().code.unwrap().value);
        (dir, app, phones)
    });
    let pcs = pcs.collect::<Vec<_>>();
    std::thread::sleep(Duration::from_secs(set("PHONE_APP_SECONDS", 50)));
    for (.., phones) in &pcs {
        phones.close();
    }
}
