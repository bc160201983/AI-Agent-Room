use super::*;
use agent_room_agents::Cancel;
use agent_room_agents::web::{Ask, Piece, fetch, listen};
use agent_room_core::catalog::default_settings;
use agent_room_core::json::parse;
use agent_room_core::rooms::Access as Files;
use std::sync::mpsc::{Receiver, channel};

pub fn room(id: &str, more: Value) -> Room {
    let mut room = json!({
        "id": id, "name": format!("Room {id}"), "workspacePath": null, "readOnlyWorkspace": false, "mode": "lead", "leadProvider": "claude", "judgeProvider": "claude",
        "messages": [{ "id": format!("{id}-1"), "role": "user", "content": "Fix the login page", "timestamp": 1 }], "compactedBeforeMessageId": null,
        "memory": { "goal": "", "invariants": [], "decisions": [], "deadEnds": [], "filesChanged": [], "blockers": [], "rollingBrief": "", "notes": "", "updatedAt": 0 },
        "diffProposals": [], "testCommand": "", "createdAt": 1, "updatedAt": 1
    });
    room.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    parse(&room.to_string()).unwrap()
}

pub fn stream(tasks: Value) -> Value {
    json!({ "tasks": tasks, "goal": "Ship it", "orchestrator": { "providerId": "claude", "mode": "cli", "model": "default" }, "autonomy": "balanced", "status": "working", "side": [] })
}

fn task(number: u32, status: &str, more: Value) -> Value {
    let mut task = json!({ "id": format!("t{number}"), "number": number, "title": format!("Task {number}"), "details": "", "status": status, "costUsd": 0, "createdAt": 1 });
    task.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    task
}

/// A made-up app: rooms, runs and approvals a device can see and change.
#[derive(Default)]
pub struct App {
    pub rooms: Mutex<Vec<Arc<Room>>>,
    pub busy: Mutex<HashSet<String>>,
    pub commands: Mutex<Vec<CommandRequest>>,
    pub calls: Mutex<Vec<String>>,
    notes: Mutex<Vec<String>>,
    deaf: Mutex<bool>,
    /// The rooms whose side chat is answering.
    pub aside: Mutex<HashSet<String>>,
    pub limits: Mutex<Vec<PlanLimit>>,
}

impl App {
    fn did(&self, what: String) {
        locked(&self.calls).push(what);
    }
}

impl Host for Arc<App> {
    fn rooms(&self) -> Outcome<Vec<Arc<Room>>> {
        Ok(locked(&self.rooms).clone())
    }
    fn room(&self, id: &str) -> Option<Arc<Room>> {
        locked(&self.rooms).iter().find(|room| room.id == id).cloned()
    }
    fn busy(&self, id: &str) -> bool {
        locked(&self.busy).contains(id)
    }
    fn commands(&self) -> Vec<CommandRequest> {
        locked(&self.commands).clone()
    }
    fn send(&self, room: &str, text: &str) -> Outcome<()> {
        self.did(format!("send {room}: {text}"));
        Ok(())
    }
    fn note(&self, room: &str, id: &str, text: &str) -> bool {
        locked(&self.notes).push(id.into());
        self.did(format!("note {room}: {text}"));
        !*locked(&self.deaf)
    }
    fn stop(&self, room: &str) {
        self.did(format!("stop {room}"));
        locked(&self.busy).remove(room);
    }
    fn make(&self, new: New) -> Outcome<Arc<Room>> {
        let id = format!("new{}", locked(&self.rooms).len());
        let made = Arc::new(room(&id, json!({ "messages": [] })));
        self.did(match new {
            New::Room { mode, lead, .. } => format!("make {id}: {} {}", mode.as_str(), lead.as_str()),
            New::Stream(setup) => format!("make {id}: {}", setup.goal),
        });
        locked(&self.rooms).push(made.clone());
        Ok(made)
    }
    fn take_away(&self, room: &str, for_good: bool) -> Outcome<()> {
        self.did(format!("{} {room}", if for_good { "delete" } else { "archive" }));
        locked(&self.rooms).retain(|one| one.id != room);
        Ok(())
    }
    fn answer(&self, command: &str, approved: bool) {
        self.did(format!("answer {command} {approved}"));
    }
    fn ask_side(&self, room: &str, text: &str) -> Outcome<()> {
        if !locked(&self.aside).insert(room.into()) {
            return crate::trouble::fail("Wait for the current answer first.");
        }
        self.did(format!("ask {room}: {text}"));
        Ok(())
    }
    fn answering(&self, room: &str) -> bool {
        locked(&self.aside).contains(room)
    }
    fn settings(&self) -> AppSettings {
        default_settings()
    }
    fn used(&self, room: &str) -> Vec<Arc<Entry>> {
        let usage = agent_room_core::usage::Usage { input: agent_room_core::usage::Count::Exact(100), ..Default::default() };
        vec![Arc::new(Entry { room: room.into(), agent: ProviderId::Claude, task: Some("t1".into()), usage, ..Default::default() })]
    }
    fn limits(&self) -> Vec<PlanLimit> {
        self.did("limits".into());
        locked(&self.limits).clone()
    }
}

struct Setup {
    dir: tempfile::TempDir,
    app: Arc<App>,
    phones: Arc<Phones>,
    found: Arc<Mutex<Option<Ipv4Addr>>>,
    port: u16,
}

pub const HOME: Ipv4Addr = Ipv4Addr::LOCALHOST;

fn setup(found: Option<Ipv4Addr>) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let port = std::net::TcpListener::bind((HOME, 0)).unwrap().local_addr().unwrap().port();
    std::fs::write(dir.path().join(FILE), json!({ "enabled": false, "port": port, "phones": [{ "id": "broken" }] }).to_string()).unwrap();
    let app = Arc::new(App::default());
    *locked(&app.rooms) = vec![Arc::new(room("a", json!({}))), Arc::new(room("b", json!({ "updatedAt": 5 })))];
    let found = Arc::new(Mutex::new(found));
    let find = found.clone();
    let phones = Phones::new(Arc::new(Store::open(dir.path(), Files::ReadWrite)), Box::new(app.clone()), Box::new(move || *locked(&find)), Box::new(|| {}));
    Setup { dir, app, phones, found, port }
}

impl Setup {
    fn call(&self, key: Option<&str>, route: &str, body: Option<Value>) -> Result<(u16, Value), String> {
        let url = format!("http://127.0.0.1:{}/api{route}", self.port);
        fetch(&Ask { bearer: key, body: body.as_ref(), direct: true, ..Ask::get(&url) })
    }

    fn code(&self) -> String {
        self.phones.pair_code().unwrap();
        self.phones.status().code.unwrap().value
    }

    fn pair(&self, code: &str) -> (u16, Value) {
        self.call(None, "/pair", Some(json!({ "code": code, "device": "Pixel 10" }))).unwrap()
    }

    fn paired() -> (Self, String) {
        let setup = setup(Some(HOME));
        setup.phones.set_enabled(true).unwrap();
        let (_, body) = setup.pair(&setup.code());
        let key = body["key"].as_str().unwrap().to_owned();
        (setup, key)
    }

    fn say(&self, key: &str, text: &str) -> u16 {
        self.call(Some(key), "/rooms/a/messages", Some(json!({ "text": text, "now": true }))).unwrap().0
    }

    fn run(&self) {
        locked(&self.app.busy).insert("a".into());
        self.phones.observe("a", &Event::RunStarted { run_id: "r".into(), at: 1.0, lead: ProviderId::Claude });
    }

    fn end(&self, stopped: bool) {
        locked(&self.app.busy).remove("a");
        self.phones.observe("a", &Event::RunEnded { stopped });
    }

    /// Waits until the app was asked for this many things, and gives them back.
    fn calls(&self, count: usize) -> Vec<String> {
        let start = Instant::now();
        while locked(&self.app.calls).len() < count {
            assert!(start.elapsed() < Duration::from_secs(10), "only {:?}", locked(&self.app.calls));
            std::thread::sleep(Duration::from_millis(20));
        }
        std::mem::take(&mut locked(&self.app.calls))
    }

    /// Everything that arrives on an open line, until it ends.
    fn line(&self, key: &str, route: &str) -> (Receiver<String>, Cancel) {
        let (to, from) = channel();
        let (url, key, cancel) = (format!("http://127.0.0.1:{}/api{route}", self.port), key.to_owned(), Cancel::new());
        let stop = cancel.clone();
        std::thread::spawn(move || {
            let ask = Ask { bearer: Some(&key), direct: true, ..Ask::get(&url) };
            let _ = listen(&ask, Duration::from_secs(20), &stop, |piece| match piece {
                Piece::Status(status) => status == 200,
                Piece::Bytes(bytes) => to.send(String::from_utf8(bytes.to_vec()).unwrap()).is_ok(),
            });
        });
        (from, cancel)
    }
}

fn read(line: &Receiver<String>, text: &mut String, until: &str) {
    while !text.contains(until) {
        *text += &line.recv_timeout(Duration::from_secs(5)).unwrap_or_else(|_| panic!("no {until} in {text}"));
    }
}

fn wrong(code: &str) -> &'static str {
    if code == "AAAAAAAA" { "BBBBBBBB" } else { "AAAAAAAA" }
}

#[test]
fn finds_the_tailscale_address_and_nothing_else() {
    let on = |mac: bool, rows: &[(&str, [u8; 4])]| tailscale_among(&rows.iter().map(|(name, ip)| ((*name).to_owned(), Ipv4Addr::from(*ip))).collect::<Vec<_>>(), mac);
    let rows = |rows: &[(&str, [u8; 4])]| on(false, rows);
    assert_eq!(rows(&[("Ethernet", [192, 168, 1, 20]), ("Tailscale", [100, 101, 5, 7])]), Some(Ipv4Addr::new(100, 101, 5, 7)));
    assert_eq!(rows(&[("Ethernet", [100, 130, 0, 1]), ("Ethernet", [10, 0, 0, 4])]), None);
    assert_eq!(rows(&[("eth0", [100, 64, 0, 9]), ("tailscale0", [100, 88, 1, 2])]), Some(Ipv4Addr::new(100, 88, 1, 2)));
    // Mobile networks and other VPNs hand out the same addresses, and nothing may listen there.
    for mac in [true, false] {
        assert_eq!(on(mac, &[("Mobile Broadband", [100, 72, 10, 4]), ("CloudflareWARP", [100, 96, 0, 7])]), None);
    }
    // A Mac gives every VPN a name like this.
    let vpn = [("en0", [100, 72, 10, 4]), ("utun4", [100, 88, 1, 2])];
    assert_eq!((on(true, &vpn), on(false, &vpn)), (Some(Ipv4Addr::new(100, 88, 1, 2)), None));
    // Asking the system works, whatever it answers. Like Tailscale's network, the one of the PC itself has no hardware
    // address, and it must be among them.
    tailscale_address();
    assert!(networks().iter().any(|(_, ip)| ip.is_loopback()), "{:?}", networks());
    assert!(!this_pc().is_empty());
}

#[test]
fn stays_off_until_turned_on_and_waits_for_tailscale() {
    let app = setup(None);
    app.phones.start();
    assert_eq!((app.phones.status().access, app.phones.status().devices.len()), (Access::Off, 0));
    app.phones.set_enabled(true).unwrap();
    assert_eq!(app.phones.status().access, Access::Waiting);
    assert!(app.call(None, "/hello", None).is_err());
    *locked(&app.found) = Some(HOME);
    app.phones.bind();
    assert_eq!(app.phones.status().access, Access::Listening(HOME));
    assert_eq!(app.call(None, "/hello", None).unwrap(), (200, json!({ "app": "AI Agent Room", "paired": false })));
    // Another program has the port.
    let taken = std::net::TcpListener::bind((HOME, 0)).unwrap();
    locked(&app.phones.state).saved.port = taken.local_addr().unwrap().port();
    app.phones.set_enabled(false).unwrap();
    assert_eq!(app.phones.status().access, Access::Off);
    assert!(app.call(None, "/hello", None).is_err());
    app.phones.set_enabled(true).unwrap();
    assert!(matches!(app.phones.status().access, Access::Failed(why) if why.contains("in use by another program")));
}

#[test]
fn listens_again_after_it_was_closed() {
    let (app, key) = Setup::paired();
    // Nothing starts while the app closes, and a message that waited isn't lost.
    app.run();
    app.say(&key, "Use blue");
    app.end(false);
    app.phones.close();
    assert!(app.call(None, "/hello", None).is_err());
    std::thread::sleep(PASS_ON + PASS_ON);
    app.phones.start();
    assert_eq!(app.call(Some(&key), "/rooms", None).unwrap().0, 200);
    let (_, room) = app.call(Some(&key), "/rooms/a", None).unwrap();
    assert!(room["messages"].as_array().unwrap().last().unwrap()["content"].as_str().unwrap().ends_with("Use blue"));
    assert_eq!(app.calls(1), ["note a: Use blue"]);
}

#[test]
fn pairs_a_phone_only_with_the_code_on_the_screen() {
    let app = setup(Some(HOME));
    assert!(app.phones.pair_code().unwrap_err().to_string().contains("Turn on phone access"));
    app.phones.set_enabled(true).unwrap();
    assert_eq!(app.pair("ABCDEFGH").0, 403);

    let code = app.code();
    assert!(code.len() == 8 && code.bytes().all(|letter| LETTERS.contains(&letter)));
    let (status, body) = app.pair(wrong(&code));
    assert!(status == 403 && body["error"].as_str().unwrap().contains("4 tries left"));
    let (status, body) = app.pair(&format!("{}-{}", code[..4].to_lowercase(), &code[4..]));
    let key = body["key"].as_str().unwrap();
    assert!(status == 200 && key.len() > 30);
    // The code works once, and only a hash of the key is kept.
    assert_eq!(app.phones.status().code, None);
    assert_eq!(app.pair(&code).0, 403);
    let saved = std::fs::read_to_string(app.dir.path().join(FILE)).unwrap();
    assert!(!saved.contains(key) && saved.contains("Pixel 10"));

    // Five wrong tries, or ten minutes, end a code.
    let code = app.code();
    for _ in 0..5 {
        app.pair(wrong(&code));
    }
    assert_eq!((app.phones.status().code, app.pair(&code).0), (None, 403));
    let code = app.code();
    locked(&app.phones.state).code.as_mut().unwrap().expires_at = now_ms() - 1.0;
    assert_eq!((app.pair(&code).0, app.phones.status().code), (403, None));
}

#[test]
fn lets_only_paired_devices_in_and_keeps_them_after_a_restart() {
    let (app, key) = Setup::paired();
    assert_eq!(app.call(Some("not-a-real-key-but-long-enough"), "/rooms", None).unwrap().0, 401);
    assert_eq!(app.call(None, "/rooms", None).unwrap().0, 401);
    assert_eq!(app.call(Some(&key), "/rooms", None).unwrap().0, 200);
    // A web page can't post plain text here to get around the check.
    let form = Request { method: "POST".into(), path: ["api", "rooms", "a", "stop"].map(str::to_owned).to_vec(), query: String::new(), bearer: Some(key.clone()), json: false, gzip: false, body: b"{}".to_vec() };
    assert!(matches!(app.phones.answer(&form), Reply::Json(415, _)));

    app.phones.close();
    let again = Phones::new(Arc::new(Store::open(app.dir.path(), Files::ReadWrite)), Box::new(app.app.clone()), Box::new(|| Some(HOME)), Box::new(|| {}));
    again.start();
    assert_eq!(app.call(Some(&key), "/rooms", None).unwrap().0, 200);
    let device = again.status().devices.remove(0);
    assert!(device.last_seen.is_some() && !device.pc);
    again.remove(&device.id).unwrap();
    assert_eq!((again.status().devices.len(), app.call(Some(&key), "/rooms", None).unwrap().0), (0, 401));
}

#[test]
fn lists_rooms_with_what_each_agent_is_doing() {
    let (app, key) = Setup::paired();
    let work = room("w", json!({
        "name": "Release", "updatedAt": 3,
        "workstream": stream(json!([task(1, "done", json!({})), task(2, "doing", json!({ "agent": "chatgpt", "startedAt": 3 })), task(3, "todo", json!({ "stoppedAt": 2 }))])),
        "messages": [{ "id": "m", "role": "assistant", "providerId": "claude", "content": "Working", "timestamp": 2,
            "steps": [{ "id": "s", "providerId": "claude", "kind": "read", "target": "src/app.ts", "state": "running", "startedAt": 4 }],
            "plans": [{ "providerId": "claude", "source": "claude", "updatedAt": 4, "steps": [
                { "text": "Read the app", "status": "completed" }, { "text": "Fix the bug", "status": "in_progress", "activeText": "Fixing the bug" }, { "text": "Run the tests", "status": "pending" }] }] }]
    }));
    locked(&app.app.rooms).push(Arc::new(work));
    locked(&app.app.busy).insert("w".into());
    app.phones.observe("w", &Event::RunStarted { run_id: "r".into(), at: 1.0, lead: ProviderId::Claude });
    locked(&app.app.commands).push(CommandRequest { id: "c1".into(), room_id: "w".into(), provider_id: ProviderId::Gemini, command: "npm test".into(), folder: "/x".into(), requested_at: 5.0 });

    let before = now_ms();
    let (_, list) = app.call(Some(&key), "/rooms", None).unwrap();
    let ids: Vec<_> = list.as_array().unwrap().iter().map(|room| room["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["w", "b", "a"]);
    assert_eq!((&list[0]["busy"], &list[0]["asking"], &list[0]["tasks"]), (&json!(true), &json!(1), &json!({ "done": 1, "total": 3 })));
    assert_eq!(list[0]["work"], json!([
        { "agent": "gemini", "text": "Waiting for your approval", "since": 5 },
        { "agent": "claude", "text": "Reading src/app.ts", "since": 4 },
        { "agent": "chatgpt", "text": "Working on TASK-2", "since": 3 },
    ]));
    // The phone counts up from this PC's clock, not its own.
    let clock = list[0]["clock"].as_f64().unwrap();
    assert!(before <= clock && clock <= now_ms());

    let (_, detail) = app.call(Some(&key), "/rooms/w", None).unwrap();
    assert_eq!(detail["plans"], json!([{ "agent": "claude", "steps": [
        { "text": "Read the app", "status": "completed" }, { "text": "Fix the bug", "status": "in_progress", "active": "Fixing the bug" }, { "text": "Run the tests", "status": "pending" }] }]));
    assert_eq!((&detail["goal"], &detail["started"], &detail["canContinue"]), (&json!("Ship it"), &json!(1), &json!(false)));
    assert_eq!(detail["commands"], json!([{ "id": "c1", "roomId": "w", "providerId": "gemini", "command": "npm test", "cwd": "/x", "requestedAt": 5 }]));
    let partway: Vec<_> = detail["taskList"].as_array().unwrap().iter().map(|task| task["stoppedPartway"].as_bool().unwrap()).collect();
    assert_eq!(partway, [false, false, true]);
    assert_eq!(app.call(Some(&key), "/rooms/nope", None).unwrap().0, 404);

    // Another PC gets the same room, whole.
    let (_, full) = app.call(Some(&key), "/rooms/w/full", None).unwrap();
    let full: FullRoom = serde_json::from_value(full).unwrap();
    assert_eq!((full.room.messages.len(), full.earlier, full.busy, full.run.unwrap().status.as_str(), full.commands.len()), (1, 0, true, "Starting…", 1));
}

#[test]
fn starts_work_when_agents_are_idle_and_passes_a_note_when_they_are_busy() {
    let (app, key) = Setup::paired();
    let say = |body: Value| app.call(Some(&key), "/rooms/a/messages", Some(body)).unwrap();
    assert_eq!(say(json!({ "text": "  " })).0, 400);
    assert_eq!(say(json!({ "text": "x".repeat(20_001) })).0, 400);
    assert_eq!(say(json!({ "text": "Add a dark mode" })).0, 202);
    locked(&app.app.busy).insert("a".into());
    let (status, body) = say(json!({ "text": "Use blue" }));
    assert_eq!((status, &body["busy"]), (409, &json!(true)));
    assert_eq!(say(json!({ "text": "Use blue", "now": true })).0, 200);
    assert_eq!(*locked(&app.app.calls), ["send a: Add a dark mode", "note a: Use blue"]);
    *locked(&app.app.deaf) = true;
    assert_eq!(say(json!({ "text": "And green", "now": true })).0, 409);
}

#[test]
fn takes_a_message_once_when_its_answer_got_lost() {
    let (app, key) = Setup::paired();
    let ask = |route: &str, body: Value| app.call(Some(&key), route, Some(body)).unwrap();
    let say = |text: &str, request: &str, now: bool| ask("/rooms/a/messages", json!({ "text": text, "now": now, "request": request }));
    assert_eq!((say("Add a dark mode", "message-1", false).0, say("Add a dark mode", "message-1", false).0), (202, 202));
    // The agents started with it, so the phone sends it for them now. It is still the same message.
    app.run();
    assert_eq!(say("Add a dark mode", "message-1", true).0, 202);
    let first = say("Use blue", "message-2", true);
    assert_eq!((first.0, say("Use blue", "message-2", true)), (200, first));
    // The same words under another name are another message, and what was turned down can be sent again.
    assert_eq!(say("Use blue", "message-3", true).0, 200);
    assert_eq!((say("And green", "message-4", false).0, say("And green", "message-4", true).0), (409, 200));
    let side = json!({ "text": "What is left?", "request": "question-1" });
    assert_eq!((ask("/rooms/a/side", side.clone()).0, ask("/rooms/a/side", side).0), (202, 202));
    assert_eq!(app.calls(5), ["send a: Add a dark mode", "note a: Use blue", "note a: Use blue", "note a: And green", "ask a: What is left?"]);
}

#[test]
fn sends_a_message_that_the_agents_finished_without_reading_as_the_next_one() {
    let (app, key) = Setup::paired();
    app.run();
    assert_eq!((app.say(&key, "Use blue"), app.say(&key, "Then test it")), (200, 200));
    // An agent read the first one, so only the second is left.
    let read = locked(&app.app.notes)[0].clone();
    app.phones.observe("a", &Event::NotesRead { message_id: "m".into(), note_ids: vec![read] });
    app.end(false);
    assert_eq!(app.calls(3), ["note a: Use blue", "note a: Then test it", "send a: Then test it"]);

    // A message waiting on this PC started other work first. Its agents get it, once they can read.
    app.run();
    app.say(&key, "Use port 3000");
    app.end(false);
    *locked(&app.app.deaf) = true;
    app.run();
    app.calls(2);
    *locked(&app.app.deaf) = false;
    app.calls(1);
    std::thread::sleep(PASS_ON + PASS_ON);
    assert!(locked(&app.app.calls).iter().all(|call| call == "note a: Use port 3000"));
    // It was read, so nothing is left for later.
    let read = locked(&app.app.notes).last().cloned().unwrap();
    app.phones.observe("a", &Event::NotesRead { message_id: "m".into(), note_ids: vec![read] });
    app.end(false);
    std::thread::sleep(PASS_ON + PASS_ON);
    assert!(locked(&app.app.calls).iter().all(|call| call == "note a: Use port 3000"));
    locked(&app.app.calls).clear();

    // The next message from a device takes it along.
    app.run();
    app.say(&key, "One");
    app.end(false);
    app.say(&key, "Two");
    std::thread::sleep(PASS_ON + PASS_ON);
    assert_eq!(app.calls(2), ["note a: One", "send a: One\n\nTwo"]);
    // One that could not be passed is not kept, because the device was told so.
    *locked(&app.app.deaf) = true;
    app.run();
    assert_eq!(app.say(&key, "Three"), 409);
    app.end(false);
    std::thread::sleep(PASS_ON + PASS_ON);
    assert_eq!(app.calls(1), ["note a: Three"]);
}

#[test]
fn shows_a_message_that_nobody_read_when_the_work_was_stopped_or_failed() {
    let (app, key) = Setup::paired();
    let shown = |route: &str| {
        let (_, body) = app.call(Some(&key), route, None).unwrap();
        let messages = if body["room"].is_object() { &body["room"]["messages"] } else { &body["messages"] };
        messages.as_array().unwrap().iter().map(|m| format!("{} {}", m["role"].as_str().unwrap(), m["content"].as_str().unwrap())).collect::<Vec<_>>()
    };
    app.run();
    app.say(&key, "Use blue");
    app.end(true);
    let lost = "system The work stopped before the agents read this message from Pixel 10. Send it again if you still need it: Use blue";
    for route in ["/rooms/a", "/rooms/a/full"] {
        assert_eq!(shown(route), ["user Fix the login page", lost]);
    }
    // It stays where it happened when the room goes on.
    let later = room("a", json!({ "messages": [
        { "id": "a-1", "role": "user", "content": "Fix the login page", "timestamp": 1 }, { "id": "later", "role": "user", "content": "Go on", "timestamp": now_ms() + 1000.0 }] }));
    locked(&app.app.rooms)[0] = Arc::new(later);
    assert_eq!(shown("/rooms/a"), ["user Fix the login page", lost, "user Go on"]);

    app.run();
    app.say(&key, "Use red");
    app.phones.observe("a", &Event::Failed { error: "No credit".into() });
    app.end(false);
    assert!(shown("/rooms/a")[2].ends_with("if you still need it: Use red"));
    std::thread::sleep(PASS_ON + PASS_ON);
    assert_eq!(app.calls(2), ["note a: Use blue", "note a: Use red"]);
}

#[test]
fn sends_another_pc_only_the_changes_its_messages_link_to() {
    let (app, key) = Setup::paired();
    let change = |id: &str| json!({ "id": id, "roomId": "a", "filePath": format!("{id}.ts"), "originalContent": "", "newContent": "x", "providerId": "claude", "status": "applied", "createdAt": 1 });
    let mut messages = vec![json!({ "id": "first", "role": "assistant", "content": "x", "timestamp": 1, "diffProposalIds": ["old"] })];
    messages.extend((0..198).map(|i| json!({ "id": format!("m{i}"), "role": "assistant", "content": "x", "timestamp": 2 })));
    messages.push(json!({ "id": "x", "role": "assistant", "content": "x", "timestamp": 3, "diffProposalIds": ["shown"] }));
    let step = json!({ "id": "s", "providerId": "claude", "kind": "edit", "target": "a", "state": "done", "startedAt": 1, "proposalId": "step" });
    messages.push(json!({ "id": "y", "role": "assistant", "content": "x", "timestamp": 4, "steps": [step] }));
    locked(&app.app.rooms)[0] = Arc::new(room("a", json!({ "messages": messages, "diffProposals": [change("old"), change("shown"), change("step")] })));
    let (_, full) = app.call(Some(&key), "/rooms/a/full", None).unwrap();
    let ids: Vec<_> = full["room"]["diffProposals"].as_array().unwrap().iter().map(|change| change["id"].as_str().unwrap()).collect();
    assert_eq!((&full["earlier"], full["room"]["messages"].as_array().unwrap().len(), ids), (&json!(1), FULL, vec!["shown", "step"]));
}

#[test]
fn stops_continues_and_answers_commands() {
    let (app, key) = Setup::paired();
    let call = |route: &str, body: Value| app.call(Some(&key), route, Some(body)).unwrap().0;
    locked(&app.app.rooms).push(Arc::new(room("w", json!({ "workstream": stream(json!([task(1, "todo", json!({}))])) }))));
    assert_eq!(app.call(Some(&key), "/rooms/w", None).unwrap().1["canContinue"], json!(true));
    assert_eq!((call("/rooms/w/continue", json!({})), call("/rooms/a/continue", json!({}))), (202, 202));
    locked(&app.app.busy).insert("a".into());
    assert_eq!((call("/rooms/a/continue", json!({})), call("/rooms/a/stop", json!({}))), (409, 200));

    assert_eq!(call("/commands/c9", json!({ "approved": true })), 404);
    locked(&app.app.commands).push(CommandRequest { id: "c9".into(), room_id: "a".into(), provider_id: ProviderId::Claude, command: "rm -rf build".into(), folder: "/x".into(), requested_at: 1.0 });
    assert_eq!((call("/commands/c9", json!({ "approved": "yes" })), call("/commands/c9", json!({ "approved": false }))), (400, 200));
    assert_eq!(*locked(&app.app.calls), ["send w: Continue with the remaining tasks.", "send a: Continue from where you stopped.", "stop a", "answer c9 false"]);
}

#[test]
fn takes_a_question_beside_the_work_and_tells_when_it_is_answered() {
    let (app, key) = Setup::paired();
    let (line, _open) = app.line(&key, "/events");
    let mut text = String::new();
    read(&line, &mut text, ": connected");
    let ask = |body: Value| app.call(Some(&key), "/rooms/a/side", Some(body)).unwrap();
    assert_eq!((ask(json!({ "text": " " })).0, ask(json!({ "text": "x".repeat(20_001) })).0), (400, 400));
    // Agents at work don't stand in the way.
    app.run();
    assert_eq!(ask(json!({ "text": " What is left? " })).0, 202);
    let side = |shown: &Value| (shown["side"]["agent"].clone(), shown["side"]["answering"].clone());
    let shown = app.call(Some(&key), "/rooms/a", None).unwrap().1;
    assert_eq!((side(&shown), &shown["busy"]), ((json!("claude"), json!(true)), &json!(true)));
    assert_eq!(ask(json!({ "text": "And then?" })), (409, json!({ "error": "Wait for the current answer first." })));
    assert_eq!(app.calls(1), ["ask a: What is left?"]);
    locked(&app.app.aside).clear();
    app.phones.observe("a", &Event::SideEnded { error: None });
    read(&line, &mut text, "side_ended");
    assert_eq!(app.call(Some(&key), "/rooms/a", None).unwrap().1["side"]["answering"], json!(false));
}

#[test]
fn archives_or_deletes_a_room_when_the_device_says_which() {
    let (app, key) = Setup::paired();
    locked(&app.app.rooms).push(Arc::new(room("w", json!({ "workstream": stream(json!([task(1, "todo", json!({}))])) }))));
    let (line, _open) = app.line(&key, "/events");
    let mut text = String::new();
    read(&line, &mut text, ": connected");
    let ask = |room: &str, body: Value| app.call(Some(&key), &format!("/rooms/{room}/delete"), Some(body)).unwrap().0;
    assert_eq!(app.call(Some(&key), "/rooms/a", None).unwrap().1["canDelete"], json!(true));
    assert_eq!((ask("a", json!({})), ask("a", json!({ "archive": "no" })), ask("none", json!({ "archive": true }))), (400, 400, 404));
    assert_eq!(app.call(None, "/rooms/a/delete", Some(json!({ "archive": false }))).unwrap().0, 401);
    assert!(app.calls(0).is_empty());
    // What was kept for the room goes with it.
    app.phones.observe("a", &Event::RunStarted { run_id: "r".into(), at: 1.0, lead: ProviderId::Claude });
    assert_eq!((ask("a", json!({ "archive": false })), ask("w", json!({ "archive": true }))), (200, 200));
    assert_eq!(app.calls(2), ["delete a", "archive w"]);
    app.phones.observe("a", &Event::RoomGone { next: None });
    read(&line, &mut text, "rooms_changed");
    assert!(app.phones.live("a").is_none());
    assert_eq!((app.call(Some(&key), "/rooms/a", None).unwrap().0, ask("a", json!({ "archive": false }))), (404, 404));
}

#[test]
fn makes_a_room_once_and_starts_it_with_its_first_message() {
    let (app, key) = Setup::paired();
    let key = Some(&*key);
    for (route, body) in [("/new", None), ("/new", Some(json!({}))), ("/folders", Some(json!({}))), ("/folder", Some(json!({})))] {
        assert_eq!(app.call(None, route, body).unwrap().0, 401, "{route}");
    }
    let (status, found) = app.call(key, "/new", None).unwrap();
    assert!(status == 200 && !found["agents"].as_array().unwrap().is_empty());
    let (status, found) = app.call(key, "/folders", Some(json!({ "path": app.dir.path().to_string_lossy() }))).unwrap();
    assert!(status == 200 && found["folders"] == json!([]));
    assert_eq!(app.call(key, "/folders", Some(json!({ "path": "shop" }))).unwrap().0, 400);
    assert_eq!(app.call(key, "/folder", Some(json!({ "path": app.dir.path().to_string_lossy() }))).unwrap().1["repo"], false);

    let ask = json!({ "request": "phone-0001", "lead": "claude", "mode": "lead", "text": " Fix the login " });
    let first = app.call(key, "/new", Some(ask.clone())).unwrap();
    assert_eq!(first, (201, json!({ "id": "new2", "name": "Room new2" })));
    // The answer got lost and the phone asks again.
    assert_eq!(app.call(key, "/new", Some(ask)).unwrap(), first);
    // Without a first message nothing starts.
    assert_eq!(app.call(key, "/new", Some(json!({ "request": "phone-0002", "lead": "claude", "mode": "council", "text": " " }))).unwrap().1["id"], "new3");
    assert_eq!(*locked(&app.app.calls), ["make new2: lead claude", "send new2: Fix the login", "make new3: council claude"]);
    for (body, words) in [(json!({ "lead": "claude" }), "no name"), (json!({ "request": "phone-0003" }), "Choose an agent"), (json!({ "request": "phone-0003", "workstream": true }), "goal"), (json!({ "request": "phone-0003", "text": "x".repeat(20_001) }), "too long")] {
        let (status, said) = app.call(key, "/new", Some(body)).unwrap();
        assert!(status == 400 && said["error"].as_str().unwrap().contains(words), "{said}");
    }
    assert_eq!(locked(&app.app.rooms).len(), 4);
}

#[test]
fn sends_the_overview_and_one_change_with_its_lines() {
    let (app, key) = Setup::paired();
    let change = json!({ "id": "d1", "roomId": "w", "filePath": "src/a.ts", "proposedBy": "claude", "explanation": "", "originalContent": "a", "newContent": "secret", "unifiedDiff": "@@ -1,1 +1,1 @@\n-a\n+secret\n", "status": "pending", "createdAt": 1 });
    let work = room("w", json!({ "workspacePath": "C:/shop", "workstream": stream(json!([task(1, "done", json!({ "details": "Read it all" }))])), "diffProposals": [change] }));
    locked(&app.app.rooms).push(Arc::new(work));
    app.phones.store.remember("C:/shop", "Uses npm", None).unwrap();
    app.phones.store.remember("C:/shop", "Runs on Node", None).unwrap();
    let (_, detail) = app.call(Some(&key), "/rooms/w", None).unwrap();
    assert_eq!((&detail["taskList"][0]["details"], &detail["taskList"][0]["tokens"]), (&json!("Read it all"), &json!(100)));
    let about = &detail["overview"];
    assert_eq!((&about["changes"][0]["id"], &about["changes"][0]["added"], &about["usage"]["fresh"]), (&json!("d1"), &json!(1), &json!(100)));
    assert_eq!(about["memory"], json!([{ "title": "Project memory", "items": ["Runs on Node", "Uses npm"] }]));
    // The lines come only when the change is opened.
    assert!(!detail.to_string().contains("secret"));
    let (status, whole) = app.call(Some(&key), "/rooms/w/changes/d1", None).unwrap();
    assert_eq!((status, whole["diff"].as_str().unwrap()), (200, "@@ -1,1 +1,1 @@\n-a\n+secret\n"));
    assert_eq!(app.call(Some(&key), "/rooms/w/changes/gone", None).unwrap().0, 404);
    assert_eq!(app.call(None, "/rooms/w/changes/d1", None).unwrap().0, 401);
}

#[test]
fn asks_about_plans_beside_the_answer_and_not_every_time() {
    let (app, key) = Setup::paired();
    let (line, _open) = app.line(&key, "/events");
    let mut text = String::new();
    read(&line, &mut text, ": connected");
    *locked(&app.app.limits) = vec![PlanLimit { agent: ProviderId::Claude, name: "Week".into(), percent: 84, resets: Some(Num(9.0)), reset_text: None }];
    let look = || app.call(Some(&key), "/limits", None).unwrap().1;
    let first = look();
    assert_eq!((&first["limits"], &first["checking"]), (&json!([]), &json!(true)));
    read(&line, &mut text, "event: limits");
    let second = look();
    assert_eq!((&second["limits"], &second["checking"]), (&json!([{ "agent": "claude", "name": "Week", "percent": 84, "resets": 9 }]), &json!(false)));
    assert!(second["clock"].as_f64().unwrap() > 1.0);
    assert_eq!(app.calls(1), ["limits"]);
    // An old answer still shows while the programs are asked again.
    locked(&app.phones.state).limits.as_mut().unwrap().0 -= LIMITS_LAST + 1.0;
    let third = look();
    assert_eq!((&third["limits"][0]["percent"], &third["checking"]), (&json!(84), &json!(true)));
    assert_eq!(app.calls(1), ["limits"]);
}

#[test]
fn tells_devices_what_happens_and_ends_the_line_of_a_removed_one() {
    let (app, key) = Setup::paired();
    // The phone has this room on screen, and not the other one.
    app.call(Some(&key), "/rooms/a", None).unwrap();
    let ((short, _a), (full, _b)) = (app.line(&key, "/events"), app.line(&key, "/events?full=1"));
    let (mut text, mut whole) = (String::new(), String::new());
    read(&short, &mut text, ": connected");
    read(&full, &mut whole, ": connected");
    let progress = |text: String| Event::Progress { agent: ProviderId::Claude, text, at: 2.0, message_id: Some("m".into()), phase: None };
    app.phones.observe("a", &Event::RunStarted { run_id: "r".into(), at: 1.0, lead: ProviderId::Claude });
    app.phones.observe("a", &Event::CommandRequested(CommandRequest { id: "c1".into(), room_id: "a".into(), provider_id: ProviderId::Claude, command: "npm i".into(), folder: "/".into(), requested_at: 1.0 }));
    app.phones.observe("a", &progress("x".repeat(1000)));
    app.phones.observe("a", &progress("y".repeat(2000)));
    app.phones.observe("b", &Event::RunStarted { run_id: "other".into(), at: 1.0, lead: ProviderId::Claude });
    app.phones.observe("b", &progress("elsewhere".into()));
    app.phones.observe("a", &Event::SideEnded { error: Some("private".into()) });
    // The text for other PCs goes by itself after a moment.
    read(&full, &mut whole, "event: stream");
    app.phones.observe("a", &Event::RunEnded { stopped: true });
    read(&short, &mut text, "\"state\":\"stopped\"");
    read(&full, &mut whole, "\"state\":\"stopped\"");
    assert!(text.contains("event: run\ndata: {\"type\":\"run\",\"roomId\":\"a\",\"state\":\"started\"}") && text.contains("event: command\n"));
    let data = |text: &str, kind: &str| parse::<Value>(text.split(&format!("event: {kind}\ndata: ")).nth(1).unwrap().lines().next().unwrap()).unwrap();
    assert_eq!(data(&text, "live")["text"].as_str().unwrap().chars().count(), 601);
    assert!(!text.contains("private") && !text.contains("event: stream"));
    // Only the latest text is sent: its end to a phone with the room open, and the whole of it to another PC.
    assert_eq!((text.matches("event: live").count(), text.contains("elsewhere"), whole.contains("event: live")), (1, false, false));
    let event = data(&whole, "stream");
    assert_eq!(whole.matches("event: stream").count(), 2);
    assert!(matches!(read_stream(&event["event"]), Some(Event::Progress { text, message_id, .. }) if text == "y".repeat(2000) && message_id.as_deref() == Some("m")));

    // A run that failed says so once.
    app.phones.observe("a", &Event::RunStarted { run_id: "r2".into(), at: 3.0, lead: ProviderId::Claude });
    app.phones.observe("a", &Event::Failed { error: "No answer".into() });
    app.phones.observe("a", &Event::RunEnded { stopped: false });
    read(&short, &mut text, "run_ended");
    assert!(text.contains("\"state\":\"failed\",\"error\":\"No answer\"") && !text.contains("finished"));

    app.phones.rooms_changed("new");
    read(&short, &mut text, "{\"type\":\"room\",\"roomId\":\"new\"");

    let device = app.phones.status().devices.remove(0);
    app.phones.remove(&device.id).unwrap();
    read(&short, &mut text, "event: removed");
    assert!(short.recv_timeout(Duration::from_secs(5)).is_err_and(|end| end == std::sync::mpsc::RecvTimeoutError::Disconnected));
}
