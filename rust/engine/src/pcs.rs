//! Connects to the user's other PCs through the same server their phone uses, and keeps a live line to each. Each PC keeps
//! its own rooms; this one only shows them and passes on what the user does. Mirrors `electron/services/pcLinks.ts`.

use crate::events::Event;
use crate::phones::{FullRoom, PORT, RoomSummary, read_stream};
use crate::run::locked;
use crate::trouble::{Outcome, fail};
use agent_room_agents::Cancel;
use agent_room_agents::serve::in_address;
use agent_room_agents::web::{Ask, Piece, fetch, listen};
use agent_room_core::context::js_start;
use agent_room_core::json::{Num, parse};
use agent_room_core::rooms::now_ms;
use agent_room_core::secrets::Sealed;
use agent_room_core::store::Store;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};
use uuid::Uuid;

const FILE: &str = "pcs.json";
/// Pauses between tries while another PC can't be reached.
const RETRY: [u64; 5] = [2, 5, 10, 20, 30];
/// The other PC says something at least every 25 seconds. Silence longer than this means the line is gone.
const QUIET: Duration = Duration::from_secs(70);
const LIMIT: Duration = Duration::from_secs(15);
/// Many events come together while agents work, so the room list is fetched once they settle.
const SETTLE: Duration = Duration::from_millis(300);
/// A list that didn't arrive is asked for again after this, also when nothing happens there.
const ASK_AGAIN: Duration = Duration::from_secs(5);
/// How long the same words after a lost answer count as the same message, and not as a new one.
const SAME_MESSAGE: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PcState {
    Connecting,
    Online,
    Offline,
    Unpaired,
}

/// One of the user's other PCs, as the window shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Pc {
    pub id: String,
    pub name: String,
    /// Its Tailscale address and port, as in 100.101.102.103:47821.
    pub address: String,
    pub added_at: f64,
    pub state: PcState,
    /// Why it is offline or no longer paired.
    pub error: Option<String>,
    pub rooms: Vec<RoomSummary>,
    /// How far its clock is ahead of this PC's, so timers from it count up correctly here.
    pub skew: f64,
}

#[derive(Clone, Debug)]
pub enum PcEvent {
    /// The list, or something in it, is different.
    List(Vec<Pc>),
    /// Something changed in one of its rooms.
    Room { pc: String, room: String },
    /// A reply being written there, or its status.
    Stream { pc: String, room: String, event: Event },
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stored {
    id: String,
    name: String,
    address: String,
    #[serde(default)]
    added_at: Num,
    /// Kept the way the app keeps its API keys.
    key: Sealed,
}

struct Link {
    state: PcState,
    error: Option<String>,
    rooms: Vec<RoomSummary>,
    skew: f64,
    /// Ends the connection and the tries.
    stop: Cancel,
}

struct State {
    saved: Vec<Stored>,
    links: HashMap<String, Link>,
}

pub struct Pcs {
    store: Arc<Store>,
    tell: Box<dyn Fn(PcEvent) + Send + Sync>,
    /// The name the other PC shows for this one.
    device: String,
    state: Mutex<State>,
    /// The last message to each room there that got no good answer, and its name. Sent again, it is still the same message.
    unanswered: Mutex<HashMap<String, (String, String, Instant)>>,
    me: Weak<Pcs>,
}

/// The address the user typed, with the usual port when they gave none.
fn address(text: &str) -> Outcome<String> {
    let value = text.trim();
    let value = ["http://", "https://"].iter().find_map(|start| value.get(..start.len()).filter(|s| s.eq_ignore_ascii_case(start)).map(|_| &value[start.len()..])).unwrap_or(value);
    let value = value.split('/').next().unwrap_or_default();
    if value.is_empty() {
        return fail("Enter the other PC's address.");
    }
    let (host, port) = match value.split_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (value, None),
    };
    let right = !host.is_empty() && host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-') && port.is_none_or(|port| (2..=5).contains(&port.len()) && port.parse::<u16>().is_ok());
    if !right {
        return fail("That address doesn't look right. Copy it from Settings → General on the other PC.");
    }
    Ok(if port.is_some() { value.to_owned() } else { format!("{value}:{PORT}") })
}

fn unreachable(name: &str) -> String {
    format!("Can't reach {name}. It may be off, asleep or not connected to Tailscale.")
}

fn shut_out(name: &str) -> String {
    format!("{name} no longer accepts this PC. Remove it and pair again.")
}

/// The other PC's clock may be off, and what it shows as running counts up here.
fn by_our_clock(full: &mut FullRoom) {
    let by = if *full.clock > 0.0 { now_ms() - *full.clock } else { 0.0 };
    for message in &mut full.room.messages {
        message.timestamp.0 += by;
        for step in message.steps.iter_mut().flatten() {
            step.started_at.0 += by;
            if let Some(end) = &mut step.finished_at {
                end.0 += by;
            }
        }
    }
    for task in full.room.workstream.iter_mut().chain(&mut full.room.put_away).flat_map(|stream| &mut stream.tasks) {
        let gate = task.gate.as_mut().map(|gate| &mut gate.at);
        for time in [&mut task.started_at, &mut task.stopped_at, &mut task.finished_at].into_iter().flatten().chain(gate) {
            time.0 += by;
        }
    }
    for command in &mut full.commands {
        command.requested_at += by;
    }
    if let Some(run) = &mut full.run {
        run.shift(by);
    }
    full.clock.0 += by;
}

impl Pcs {
    /// `tell` is called on any thread.
    pub fn new(store: Arc<Store>, device: String, tell: Box<dyn Fn(PcEvent) + Send + Sync>) -> Arc<Self> {
        let saved = match store.read_object(FILE).remove("pcs") {
            Some(Value::Array(rows)) => rows.into_iter().filter_map(|row| serde_json::from_value(row).ok()).collect(),
            _ => vec![],
        };
        Arc::new_cyclic(|me| Pcs { store, tell, device, state: Mutex::new(State { saved, links: HashMap::new() }), unanswered: Mutex::default(), me: me.clone() })
    }

    fn save(&self, saved: &[Stored]) -> Outcome<()> {
        Ok(self.store.write_json(FILE, &json!({ "pcs": saved }))?)
    }

    pub fn list(&self) -> Vec<Pc> {
        let state = locked(&self.state);
        let one = |pc: &Stored| {
            let link = state.links.get(&pc.id);
            Pc {
                id: pc.id.clone(),
                name: pc.name.clone(),
                address: pc.address.clone(),
                added_at: *pc.added_at,
                state: link.map_or(PcState::Connecting, |link| link.state),
                error: link.and_then(|link| link.error.clone()),
                rooms: link.map(|link| link.rooms.clone()).unwrap_or_default(),
                skew: link.map_or(0.0, |link| link.skew),
            }
        };
        state.saved.iter().map(one).collect()
    }

    fn changed(&self) {
        (self.tell)(PcEvent::List(self.list()));
    }

    /// Connects to every saved PC. Call once at startup.
    pub fn start(&self) {
        let ids: Vec<String> = locked(&self.state).saved.iter().map(|pc| pc.id.clone()).collect();
        for id in ids {
            self.connect(&id);
        }
    }

    pub fn close(&self) {
        let links = std::mem::take(&mut locked(&self.state).links);
        for link in links.into_values() {
            link.stop.cancel();
        }
    }

    /// Pairs with another PC using the code it shows, then keeps a line open to it. Returns its ID.
    pub fn add(&self, address_text: &str, code: &str) -> Outcome<String> {
        let address = address(address_text)?;
        let code: String = code.to_uppercase().chars().filter(char::is_ascii_alphanumeric).collect();
        if code.len() != 8 {
            return fail("Enter the 8-character code the other PC shows.");
        }
        let body = json!({ "code": code, "device": self.device, "kind": "pc" });
        let url = format!("http://{address}/api/pair");
        let answer = fetch(&Ask { body: Some(&body), direct: true, limit: LIMIT, ..Ask::get(&url) });
        let Ok((status, data)) = answer else {
            return fail(format!("Can't reach {address}. Check that the other PC is on and connected to Tailscale, and that Let phones and other PCs connect is on there."));
        };
        let Some(key) = data["key"].as_str().filter(|_| status == 200) else {
            return fail(data["error"].as_str().map_or_else(|| format!("The other PC did not pair ({status})."), str::to_owned));
        };
        let name = js_start(data["pc"].as_str().filter(|name| !name.is_empty()).unwrap_or(&address), 60).to_owned();
        let pc = Stored { id: Uuid::new_v4().to_string(), name, address: address.clone(), added_at: now_ms().into(), key: self.store.seal(key) };
        let id = pc.id.clone();
        let (replaced, links): (Vec<Stored>, Vec<Link>) = {
            let mut state = locked(&self.state);
            // Pairing again with the same PC replaces the old pairing.
            let (replaced, mut saved): (Vec<_>, Vec<_>) = state.saved.iter().cloned().partition(|known| known.address == address);
            saved.push(pc);
            self.save(&saved)?;
            state.saved = saved;
            let links = replaced.iter().filter_map(|old| state.links.remove(&old.id)).collect();
            (replaced, links)
        };
        for link in links {
            link.stop.cancel();
        }
        self.connect(&id);
        self.changed();
        // The old key would stay valid otherwise, and the other PC would list this one twice.
        replaced.iter().for_each(|old| self.goodbye(old));
        Ok(id)
    }

    /// Tells the other PC to forget a pairing. If it can't be reached, Remove there does the same.
    fn goodbye(&self, pc: &Stored) {
        let _ = self.call(pc, "/api/unpair", Some(&json!({})), Duration::from_secs(3));
    }

    pub fn remove(&self, id: &str) -> Outcome<()> {
        let Some(pc) = self.pc(id) else { return Ok(()) };
        if let Some(link) = locked(&self.state).links.remove(id) {
            link.stop.cancel();
        }
        self.goodbye(&pc);
        {
            let mut state = locked(&self.state);
            let saved: Vec<Stored> = state.saved.iter().filter(|known| known.id != id).cloned().collect();
            self.save(&saved)?;
            state.saved = saved;
        }
        self.changed();
        Ok(())
    }

    // --- What the user does in a room there

    /// Its times are told by this PC's clock.
    pub fn room(&self, pc: &str, room: &str) -> Outcome<FullRoom> {
        let answer = self.ask(pc, &format!("/api/rooms/{}/full", in_address(room)), None)?;
        let Ok(mut full) = serde_json::from_value(answer) else {
            return fail("This room was saved by another version of the app and can't be shown here. Update both PCs.");
        };
        by_our_clock(&mut full);
        // The Electron app doesn't forget it.
        if let Some(run) = &mut full.run {
            run.forget_written(&full.room);
        }
        Ok(full)
    }

    /// While agents work there, a message goes to them at their next step, as Send now does here.
    pub fn send(&self, pc: &str, room: &str, text: &str, now: bool) -> Outcome<()> {
        let place = format!("{pc} {room}");
        // Much later, the same words are a new message.
        let before = locked(&self.unanswered).get(&place).filter(|(words, _, at)| words == text && at.elapsed() < SAME_MESSAGE).map(|(_, name, _)| name.clone());
        let name = before.unwrap_or_else(|| Uuid::new_v4().to_string());
        locked(&self.unanswered).insert(place.clone(), (text.to_owned(), name.clone(), Instant::now()));
        self.ask(pc, &format!("/api/rooms/{}/messages", in_address(room)), Some(&json!({ "text": text, "now": now, "request": name })))?;
        locked(&self.unanswered).remove(&place);
        Ok(())
    }

    pub fn stop(&self, pc: &str, room: &str) -> Outcome<()> {
        self.ask(pc, &format!("/api/rooms/{}/stop", in_address(room)), Some(&json!({}))).map(|_| ())
    }

    pub fn carry_on(&self, pc: &str, room: &str) -> Outcome<()> {
        self.ask(pc, &format!("/api/rooms/{}/continue", in_address(room)), Some(&json!({}))).map(|_| ())
    }

    pub fn answer(&self, pc: &str, command: &str, approved: bool) -> Outcome<()> {
        self.ask(pc, &format!("/api/commands/{}", in_address(command)), Some(&json!({ "approved": approved }))).map(|_| ())
    }

    fn pc(&self, id: &str) -> Option<Stored> {
        locked(&self.state).saved.iter().find(|pc| pc.id == id).cloned()
    }

    fn call(&self, pc: &Stored, route: &str, body: Option<&Value>, limit: Duration) -> Result<(u16, Value), String> {
        let key = self.store.unseal(&pc.key).unwrap_or_default();
        let url = format!("http://{}{route}", pc.address);
        fetch(&Ask { bearer: Some(&key), body, direct: true, limit, ..Ask::get(&url) })
    }

    fn ask(&self, id: &str, route: &str, body: Option<&Value>) -> Outcome<Value> {
        let Some(pc) = self.pc(id) else { return fail("That PC was removed.") };
        let Ok((status, data)) = self.call(&pc, route, body, LIMIT) else { return fail(unreachable(&pc.name)) };
        match status {
            200..300 => Ok(data),
            401 => {
                self.unpaired(&pc.id, shut_out(&pc.name));
                fail(shut_out(&pc.name))
            }
            _ => fail(data["error"].as_str().map_or_else(|| format!("{} could not do that ({status}).", pc.name), str::to_owned)),
        }
    }

    // --- The open line

    /// Changes a link, unless it was ended or replaced meanwhile.
    fn set(&self, id: &str, stop: &Cancel, change: impl FnOnce(&mut Link)) {
        {
            let mut state = locked(&self.state);
            let Some(link) = state.links.get_mut(id).filter(|_| !stop.is_set()) else { return };
            change(link);
        }
        self.changed();
    }

    /// The other PC shut this one out. Nothing is tried again until it is paired anew.
    fn unpaired(&self, id: &str, why: String) {
        let stop = {
            let mut state = locked(&self.state);
            let Some(link) = state.links.get_mut(id) else { return };
            (link.state, link.error) = (PcState::Unpaired, Some(why));
            link.rooms.clear();
            link.stop.clone()
        };
        stop.cancel();
        self.changed();
    }

    fn connect(&self, id: &str) {
        let stop = Cancel::new();
        let link = Link { state: PcState::Connecting, error: None, rooms: vec![], skew: 0.0, stop: stop.clone() };
        if let Some(old) = locked(&self.state).links.insert(id.to_owned(), link) {
            old.stop.cancel();
        }
        let (me, id) = (self.me.clone(), id.to_owned());
        let _ = std::thread::Builder::new().name("pc".into()).spawn(move || {
            let mut attempt = 0;
            while let Some(me) = me.upgrade().filter(|_| !stop.is_set()) {
                me.follow(&id, &stop, &mut attempt);
                drop(me);
                let wait = RETRY[attempt.min(RETRY.len() - 1)];
                attempt += 1;
                if !stop.sleep(Duration::from_secs(wait)) {
                    return;
                }
            }
        });
    }

    /// Keeps the line open for as long as it lasts.
    fn follow(&self, id: &str, stop: &Cancel, attempt: &mut usize) {
        let Some(pc) = self.pc(id) else { return stop.cancel() };
        let Some(key) = self.store.unseal(&pc.key).filter(|key| !key.is_empty()) else {
            return self.unpaired(id, format!("The key for {} can't be read on this PC. Remove it and pair again.", pc.name));
        };
        // The list is fetched on a thread of its own, because this one is busy listening.
        let (look, looked) = channel();
        let (me, of, ends) = (self.me.clone(), id.to_owned(), stop.clone());
        let refresher = std::thread::Builder::new().name("pc-rooms".into()).spawn(move || refresh(&me, &of, &ends, &looked));
        let url = format!("http://{}/api/events?full=1", pc.address);
        let ask = Ask { bearer: Some(&key), direct: true, limit: LIMIT, ..Ask::get(&url) };
        let (mut answered, mut buffer) = (0, Vec::new());
        let ended = listen(&ask, QUIET, stop, |piece| match piece {
            Piece::Status(status) => {
                answered = status;
                if status == 200 {
                    *attempt = 0;
                    let _ = look.send(());
                }
                status == 200
            }
            Piece::Bytes(bytes) => {
                buffer.extend_from_slice(bytes);
                while let Some(end) = buffer.windows(2).position(|w| w == b"\n\n") {
                    let block: Vec<u8> = buffer.drain(..end + 2).collect();
                    self.take(&pc, &String::from_utf8_lossy(&block), &look);
                }
                !stop.is_set()
            }
        });
        drop(look);
        if let Ok(refresher) = refresher {
            let _ = refresher.join();
        }
        let why = match (answered, ended) {
            (401, _) => return self.unpaired(id, shut_out(&pc.name)),
            (0 | 200, _) => unreachable(&pc.name),
            (status, _) => format!("{} answered with {status}.", pc.name),
        };
        self.set(id, stop, |link| (link.state, link.error) = (PcState::Offline, Some(why)));
    }

    /// Takes in one event. A broken one is skipped.
    fn take(&self, pc: &Stored, block: &str, look: &Sender<()>) {
        let data: Vec<&str> = block.lines().filter_map(|line| line.strip_prefix("data:")).map(str::trim_start).collect();
        let Ok(event) = parse::<Value>(&data.join("\n")) else { return };
        let room = event["roomId"].as_str().or_else(|| event["request"]["roomId"].as_str()).map(str::to_owned);
        match (event["type"].as_str(), room) {
            (Some("removed"), _) => self.unpaired(&pc.id, format!("{} removed this PC. Pair it again to see its rooms.", pc.name)),
            (Some("live") | None, _) | (_, None) => {}
            (Some("stream"), Some(room)) => {
                if let Some(mut event) = read_stream(&event["event"]) {
                    if let Event::Progress { at, .. } = &mut event {
                        *at -= locked(&self.state).links.get(&pc.id).map_or(0.0, |link| link.skew);
                    }
                    (self.tell)(PcEvent::Stream { pc: pc.id.clone(), room, event });
                }
            }
            (Some(_), Some(room)) => {
                (self.tell)(PcEvent::Room { pc: pc.id.clone(), room });
                let _ = look.send(());
            }
        }
    }
}

/// Fetches the list of rooms when it may be different, until the line ends.
fn refresh(me: &Weak<Pcs>, id: &str, stop: &Cancel, looked: &Receiver<()>) {
    let (mut first, mut missed) = (true, false);
    loop {
        let heard = if missed { looked.recv_timeout(ASK_AGAIN) } else { looked.recv().map_err(RecvTimeoutError::from) };
        if heard == Err(RecvTimeoutError::Disconnected) || !std::mem::take(&mut first) && !stop.sleep(SETTLE) {
            return;
        }
        while looked.try_recv().is_ok() {}
        let Some(me) = me.upgrade() else { return };
        // An answer that breaks off or can't be read leaves the list as it was.
        let list = me.ask(id, "/api/rooms", None).ok();
        missed = !list.as_ref().is_some_and(Value::is_array);
        let Some(Value::Array(rows)) = list else { continue };
        let rooms: Vec<RoomSummary> = rows.into_iter().filter_map(|row| serde_json::from_value(row).ok()).collect();
        me.set(id, stop, |link| {
            if let Some(room) = rooms.first().filter(|room| *room.clock > 0.0) {
                link.skew = *room.clock - now_ms();
            }
            (link.state, link.error, link.rooms) = (PcState::Online, None, rooms);
        });
    }
}

#[cfg(test)]
#[path = "pcs_tests.rs"]
mod tests;
