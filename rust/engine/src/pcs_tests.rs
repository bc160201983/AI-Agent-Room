use super::*;
use crate::events::CommandRequest;
use crate::phones::tests::{App, HOME, room, stream};
use crate::phones::{Phones, this_pc};
use agent_room_core::model::*;
use agent_room_core::rooms::Access;
use std::io::{Read, Write};
use std::time::Instant;

// Real servers on this computer stand in for the user's other PCs, and a real client connects to them.

/// Another PC running the app: its own rooms, runs and approvals.
struct Other {
    dir: tempfile::TempDir,
    app: Arc<App>,
    phones: Arc<Phones>,
    address: String,
}

fn switch_on(dir: &tempfile::TempDir, app: &Arc<App>) -> Arc<Phones> {
    let phones = Phones::new(Arc::new(Store::open(dir.path(), Access::ReadWrite)), Box::new(app.clone()), Box::new(|| Some(HOME)), Box::new(|| {}));
    phones.start();
    phones
}

fn other(name: &str) -> Other {
    let dir = tempfile::tempdir().unwrap();
    let port = std::net::TcpListener::bind((HOME, 0)).unwrap().local_addr().unwrap().port();
    std::fs::write(dir.path().join("phone.json"), json!({ "enabled": true, "port": port, "phones": [] }).to_string()).unwrap();
    let app = Arc::new(App::default());
    locked(&app.rooms).push(Arc::new(room("a", json!({ "name": format!("{name} login page"), "updatedAt": 2 }))));
    Other { phones: switch_on(&dir, &app), dir, app, address: format!("127.0.0.1:{port}") }
}

impl Other {
    fn code(&self) -> String {
        self.phones.pair_code().unwrap();
        self.phones.status().code.unwrap().value
    }

    fn change(&self, change: impl FnOnce(&mut Room)) {
        change(Arc::make_mut(&mut locked(&self.app.rooms)[0]));
    }
}

/// A PC in miniature that answers what it is asked, also wrongly. It says how often it was asked for its rooms.
fn odd(answer: impl Fn(&str, usize) -> String + Send + Sync + 'static) -> String {
    let server = std::net::TcpListener::bind((HOME, 0)).unwrap();
    let address = server.local_addr().unwrap().to_string();
    let (answer, asked) = (Arc::new(answer), Arc::new(Mutex::new(0)));
    std::thread::spawn(move || for socket in server.incoming() {
        let (mut socket, answer, asked) = (socket.unwrap(), answer.clone(), asked.clone());
        std::thread::spawn(move || {
            let mut head = [0; 2048];
            let n = socket.read(&mut head).unwrap_or(0);
            let route = String::from_utf8_lossy(&head[..n]).split(' ').nth(1).unwrap_or_default().to_owned();
            let kind = if route.contains("/events") { "text/event-stream" } else { "application/json" };
            let body = match route.as_str() {
                "/api/pair" => json!({ "key": "k".repeat(43), "pc": "Odd PC" }).to_string(),
                "/api/events?full=1" => ": connected\n\n".into(),
                route => {
                    let mut asked = locked(&asked);
                    *asked += usize::from(route == "/api/rooms");
                    answer(route, *asked)
                }
            };
            // It says that more would come than there is, so the end of the connection cuts the answer off.
            let _ = socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", if body.ends_with("...") || kind.starts_with("text") { 9999 } else { body.len() }).as_bytes());
            if kind.starts_with("text") {
                let _ = socket.read(&mut head);
                std::thread::sleep(Duration::from_secs(20));
            }
        });
    });
    address
}

struct Desk {
    dir: Arc<tempfile::TempDir>,
    pcs: Arc<Pcs>,
    events: Arc<Mutex<Vec<PcEvent>>>,
}

impl Drop for Desk {
    fn drop(&mut self) {
        self.pcs.close();
    }
}

fn desk(dir: Arc<tempfile::TempDir>) -> Desk {
    let events = Arc::new(Mutex::new(vec![]));
    let kept = events.clone();
    let store = Store::open(dir.path(), Access::ReadWrite);
    Desk { pcs: Pcs::new(Arc::new(store), "Desk".into(), Box::new(move |event| locked(&kept).push(event))), dir, events }
}

fn new_desk() -> Desk {
    desk(Arc::new(tempfile::tempdir().unwrap()))
}

fn until<T>(what: &str, mut read: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(value) = read() {
            return value;
        }
        assert!(start.elapsed() < Duration::from_secs(15), "timed out: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

impl Desk {
    fn at(&self, address: &str, state: PcState) -> Pc {
        until(&format!("{state:?}"), || self.pcs.list().into_iter().find(|pc| pc.address == address && pc.state == state))
    }

    fn joined(other: &Other) -> (Self, Pc) {
        let desk = new_desk();
        desk.pcs.add(&other.address, &other.code()).unwrap();
        let pc = desk.at(&other.address, PcState::Online);
        (desk, pc)
    }
}

fn says<T>(outcome: Outcome<T>, words: &str) {
    let error = outcome.err().expect("it does not work").to_string();
    assert!(error.contains(words), "{error}");
}

#[test]
fn reads_an_address_the_way_the_other_pc_shows_it() {
    assert_eq!(address(" 100.101.102.103 ").unwrap(), "100.101.102.103:47821");
    assert_eq!(address("HTTP://100.101.102.103:5000/").unwrap(), "100.101.102.103:5000");
    assert_eq!(address("office-pc").unwrap(), "office-pc:47821");
    says(address(""), "Enter the other PC");
    for text in ["100.1.2.3; rm -rf", "a:b", "a:99999", ":80", "user@host"] {
        says(address(text), "doesn't look right");
    }
}

#[test]
fn pairs_with_two_pcs_by_code_and_shows_the_rooms_of_each() {
    let (office, laptop, desk) = (other("office"), other("laptop"), new_desk());
    says(desk.pcs.add(&office.address, "WRONGCOD"), "No pairing code is showing");
    office.code();
    says(desk.pcs.add(&office.address, "WRONGCOD"), "not right");
    says(desk.pcs.add(&office.address, "ABC"), "8-character code");
    says(desk.pcs.add("127.0.0.1:19", "ABCDEFGH"), "Can't reach 127.0.0.1:19");

    desk.pcs.add(&office.address, &office.code()).unwrap();
    let code = laptop.code().to_lowercase();
    desk.pcs.add(&laptop.address, &format!("{}-{}", &code[..4], &code[4..])).unwrap();
    let names: Vec<_> = [&office, &laptop].iter().map(|pc| desk.at(&pc.address, PcState::Online)).map(|pc| (pc.name, pc.rooms[0].name.clone())).collect();
    // A very long name is cut.
    let name: String = this_pc().chars().take(60).collect();
    assert_eq!(names, [(name.clone(), "office login page".to_owned()), (name, "laptop login page".into())]);
    // Each PC lists this one as a PC, under this PC's name.
    let device = office.phones.status().devices.remove(0);
    assert_eq!((device.name.as_str(), device.pc), ("Desk", true));
    // The key is never saved as plain text where the system can lock it.
    let saved: Value = parse(&std::fs::read_to_string(desk.dir.path().join(FILE)).unwrap()).unwrap();
    assert_eq!(saved["pcs"][0]["key"]["encrypted"], json!(cfg!(windows)));

    // Pairing again with the same PC replaces the old pairing, there too, so the old key stops working.
    let old = office.phones.status().devices.remove(0);
    desk.pcs.add(&office.address, &office.code()).unwrap();
    assert_eq!(desk.pcs.list().iter().filter(|pc| pc.address == office.address).count(), 1);
    let devices = office.phones.status().devices;
    assert!(devices.len() == 1 && devices[0].id != old.id);
    desk.at(&office.address, PcState::Online);
}

#[test]
fn says_so_when_an_answer_breaks_off_or_cannot_be_read_and_asks_again_for_the_rooms() {
    let list = json!([{ "id": "a", "name": "Cart" }]).to_string();
    let address = odd(move |route, asked| match (route, asked) {
        // The first list breaks off. Nothing else happens there, and it still arrives in the end.
        ("/api/rooms", 1) => "[{\"id\"...".into(),
        ("/api/rooms", 2) => "{}".into(),
        ("/api/rooms", _) => list.clone(),
        ("/api/rooms/cut/full", _) => "{\"room\"...".into(),
        _ => "{}".into(),
    });
    let desk = new_desk();
    let id = desk.pcs.add(&address, "ABCDEFGH").unwrap();
    says(desk.pcs.room(&id, "cut"), "Can't reach Odd PC");
    says(desk.pcs.room(&id, "odd"), "Update both PCs");
    assert_eq!(desk.at(&address, PcState::Online).rooms[0].name, "Cart");
}

#[test]
fn shows_a_room_there_whole_with_the_reply_as_it_is_written() {
    let office = other("office");
    let long = "x".repeat(15_000);
    office.change(|room| room.messages.push(RoomMessage { id: "old".into(), role: MessageRole::Assistant, provider_id: Some(ProviderId::Claude), content: long.clone(), timestamp: 2.0.into(), ..Default::default() }));
    let (desk, pc) = Desk::joined(&office);
    let started = now_ms();
    locked(&office.app.busy).insert("a".into());
    office.phones.observe("a", &Event::RunStarted { run_id: "r".into(), at: started, lead: ProviderId::Claude });
    let reply = "The total is wrong because ".repeat(40);
    office.phones.observe("a", &Event::Progress { agent: ProviderId::Claude, text: reply.clone(), at: started, message_id: Some("reply".into()), phase: None });
    let command = CommandRequest { id: "c1".into(), room_id: "a".into(), provider_id: ProviderId::Claude, command: "npm test".into(), folder: "/x".into(), requested_at: started };
    locked(&office.app.commands).push(command.clone());
    office.phones.observe("a", &Event::CommandRequested(command));

    // The whole reply arrives, not the phone's short end of it.
    let text = until("the reply", || locked(&desk.events).iter().find_map(|event| match event {
        PcEvent::Stream { room, event: Event::Progress { text, .. }, .. } if room == "a" => Some(text.clone()),
        _ => None,
    }));
    assert_eq!(text, reply);
    let listed = until("the approval", || desk.pcs.list()[0].rooms.iter().find(|room| room.busy && room.asking == 1).cloned());
    assert_eq!(listed.work[0].text, "Waiting for your approval");
    let full = desk.pcs.room(&pc.id, "a").unwrap();
    let run = full.run.unwrap();
    assert_eq!((full.busy, full.room.messages[1].content == long, run.streams[&ProviderId::Claude].as_str()), (true, true, reply.as_str()));
    // The time the answer took to get here can't be told from a clock that differs.
    assert!((run.start - started).abs() < 500.0, "{} and {started}", run.start);
    assert_eq!(full.commands[0].id, "c1");
    // What became a part of the reply isn't shown as being written, also when the other PC still says so.
    office.phones.observe("a", &Event::Progress { agent: ProviderId::Claude, text: "xxx".into(), at: started, message_id: Some("old".into()), phase: None });
    assert_eq!(desk.pcs.room(&pc.id, "a").unwrap().run.unwrap().texts.keys().collect::<Vec<_>>(), ["reply"]);
    let done = RoomMessage { id: "reply".into(), ..Default::default() };
    office.phones.observe("a", &Event::MessageUpdated(Arc::new(done)));
    assert!(desk.pcs.room(&pc.id, "a").unwrap().run.unwrap().texts.is_empty());
    says(desk.pcs.room(&pc.id, "nope"), "no longer exists");
}

#[test]
fn tells_the_times_of_another_pc_by_this_clock() {
    let behind = now_ms() - 3_600_000.0;
    let step = json!({ "id": "s", "providerId": "claude", "kind": "read", "target": "a", "state": "done", "startedAt": behind - 9000.0, "finishedAt": behind - 8000.0 });
    let message = json!({ "id": "m", "role": "assistant", "content": "", "timestamp": behind - 10_000.0, "steps": [step] });
    let mut run = agent_room_core::work::LiveRun::new("r".into(), behind - 10_000.0, ProviderId::Claude);
    run.status("Reading".into(), behind - 5000.0);
    let task = json!({ "id": "t", "number": 1, "title": "Fix", "startedAt": behind - 7000.0, "stoppedAt": behind - 4000.0, "finishedAt": behind - 6000.0, "gate": { "at": behind - 3000.0 } });
    let stream = json!({ "tasks": [task] });
    let mut full = FullRoom { room: room("a", json!({ "messages": [message], "workstream": stream, "putAway": stream })), run: Some(run), commands: vec![], busy: true, earlier: 0, clock: behind.into() };
    by_our_clock(&mut full);
    let ago = |time: f64| ((now_ms() - time) / 1000.0).round();
    let (message, run) = (&full.room.messages[0], full.run.unwrap());
    let step = &message.steps()[0];
    assert_eq!((ago(*message.timestamp), ago(*step.started_at), ago(*step.finished_at.unwrap()), ago(run.start), run.status_at.map(ago)), (10.0, 9.0, 8.0, 10.0, Some(5.0)));
    for stream in [&full.room.workstream, &full.room.put_away] {
        let task = &stream.as_ref().unwrap().tasks[0];
        let times = [task.started_at, task.stopped_at, task.finished_at, task.gate.as_ref().map(|gate| gate.at)];
        assert_eq!(times.map(|time| ago(*time.unwrap())), [7.0, 4.0, 6.0, 3.0]);
    }
}

#[test]
fn passes_on_messages_stop_continue_and_approvals() {
    let office = other("office");
    let (desk, pc) = Desk::joined(&office);
    let (pcs, id) = (&desk.pcs, pc.id.as_str());
    pcs.send(id, "a", "Add a test", false).unwrap();
    locked(&office.app.busy).insert("a".into());
    says(pcs.send(id, "a", "Use port 3000", false), "Agents are working");
    pcs.send(id, "a", "Use port 3000", true).unwrap();
    assert!(locked(&pcs.unanswered).is_empty());
    pcs.stop(id, "a").unwrap();
    office.change(|room| room.workstream = serde_json::from_value(stream(json!([]))).ok());
    pcs.carry_on(id, "a").unwrap();
    locked(&office.app.commands).push(CommandRequest { id: "c2".into(), room_id: "a".into(), provider_id: ProviderId::Claude, command: "npm test".into(), folder: "/x".into(), requested_at: 1.0 });
    pcs.answer(id, "c2", false).unwrap();
    assert_eq!(*locked(&office.app.calls), ["send a: Add a test", "note a: Use port 3000", "stop a", "send a: Continue with the remaining tasks.", "answer c2 false"]);
}

#[test]
fn a_message_whose_answer_got_lost_is_not_taken_twice() {
    let office = other("office");
    let (desk, pc) = Desk::joined(&office);
    let send = |text: &str| desk.pcs.send(&pc.id, "a", text, false);
    send("Add a test").unwrap();
    // The PC took it, and the line went before it could say so.
    let name = locked(&office.phones.taken)[0].0.split(' ').nth(1).unwrap().to_owned();
    let lost = |at: Instant| locked(&desk.pcs.unanswered).insert(format!("{} a", pc.id), ("Add a test".into(), name.clone(), at));
    lost(Instant::now());
    send("Add a test").unwrap();
    // The same words later on are a new message.
    send("Add a test").unwrap();
    assert_eq!(*locked(&office.app.calls), ["send a: Add a test", "send a: Add a test"]);
    // Also when the answer to the first one never came.
    lost(Instant::now().checked_sub(SAME_MESSAGE).unwrap());
    send("Add a test").unwrap();
    assert_eq!(locked(&office.app.calls).len(), 3);
}

#[test]
fn says_when_a_pc_cannot_be_reached_and_comes_back_after_a_restart() {
    let mut office = other("office");
    let (desk, pc) = Desk::joined(&office);
    office.phones.close();
    let away = desk.at(&office.address, PcState::Offline);
    assert!(away.error.unwrap().contains("It may be off, asleep or not connected to Tailscale."));
    says(desk.pcs.room(&pc.id, "a"), "Can't reach");
    office.phones = switch_on(&office.dir, &office.app);
    desk.at(&office.address, PcState::Online);
    // The app closes its lines and opens them again.
    desk.pcs.close();
    assert_eq!(desk.pcs.list()[0].state, PcState::Connecting);
    desk.pcs.start();
    desk.at(&office.address, PcState::Online);

    // This PC starts again, too.
    let dir = desk.dir.clone();
    drop(desk);
    let again = desk_started(dir.clone());
    again.at(&office.address, PcState::Online);
    drop(again);
    // A key from another account can't be read, and the app says so.
    let mut saved: Value = parse(&std::fs::read_to_string(dir.path().join(FILE)).unwrap()).unwrap();
    saved["pcs"][0]["key"] = json!({ "encrypted": true, "value": "bm90IG91cnM=" });
    std::fs::write(dir.path().join(FILE), saved.to_string()).unwrap();
    let stuck = desk_started(dir).at(&office.address, PcState::Unpaired);
    assert!(stuck.error.unwrap().contains("can't be read on this PC"));
}

fn desk_started(dir: Arc<tempfile::TempDir>) -> Desk {
    let desk = desk(dir);
    desk.pcs.start();
    desk
}

#[test]
fn stops_showing_a_pc_that_removed_this_one_and_unpairs_itself_on_remove() {
    let (office, laptop) = (other("office"), other("laptop"));
    let (desk, pc) = Desk::joined(&office);
    desk.pcs.add(&laptop.address, &laptop.code()).unwrap();
    let lap = desk.at(&laptop.address, PcState::Online);
    office.phones.remove(&office.phones.status().devices[0].id).unwrap();
    let gone = desk.at(&office.address, PcState::Unpaired);
    assert!(gone.error.unwrap().contains("removed this PC") && gone.rooms.is_empty());
    says(desk.pcs.room(&pc.id, "a"), "no longer accepts this PC");

    desk.pcs.remove(&lap.id).unwrap();
    assert!(laptop.phones.status().devices.is_empty());
    assert_eq!(desk.pcs.list().iter().map(|pc| pc.address.clone()).collect::<Vec<_>>(), [office.address.clone()]);
}
