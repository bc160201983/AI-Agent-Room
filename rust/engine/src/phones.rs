//! Lets the phone app, and the app on the user's other PCs, follow and steer rooms from anywhere, through Tailscale.
//! Mirrors `electron/services/phoneRemote.ts` and `shared/phone.ts`.
//!
//! It listens only on this PC's Tailscale address, and every request but pairing needs a paired device's key.

use crate::events::{CommandRequest, Event};
use crate::github::{self, Hub};
use crate::phone_new::{self, New};
use crate::phone_view;
pub use crate::phone_view::PlanLimit;
use crate::run::locked;
use crate::trouble::Outcome;
use crate::{Engine, SendOptions};
use agent_room_agents::serve::{Line, Reply, Request, Server};
use agent_room_core::context::{js_end, js_len, js_start};
use agent_room_core::json::Num;
use agent_room_core::ledger::Entry;
use agent_room_core::model::*;
use agent_room_core::rooms::now_ms;
use agent_room_core::secrets::random;
use agent_room_core::store::Store;
use agent_room_core::work::{LiveRun, Phase, current_plans, current_replies, live_work};
use base64::Engine as _;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::net::{Ipv4Addr, SocketAddr};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex, PoisonError, Weak};
use std::time::{Duration, Instant};
use uuid::Uuid;

pub const PORT: u16 = 47821;
const FILE: &str = "phone.json";
/// No letters or digits that look alike.
const LETTERS: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const CODE_MS: f64 = 10.0 * 60_000.0;
const TRIES: u32 = 5;
const SHOWN: usize = 60;
const LONG: usize = 12_000;
/// Another PC gets this many of a room's latest messages, whole.
const FULL: usize = 200;
const FULL_TEXT: usize = 200_000;
/// Tailscale may start after the app, or its address may change.
const LOOK_AGAIN: Duration = Duration::from_secs(30);
/// A line that says nothing for longer looks broken to the other side.
const STILL_HERE: Duration = Duration::from_secs(25);
/// Reply text goes to devices at most five times a second.
const GATHER: Duration = Duration::from_millis(200);
/// A phone gets the text being written in the rooms it opened last: the one on screen, and others it only looked into.
const OPENED: usize = 4;
/// Messages waiting on this PC go first, so a device's unread message waits this long after a run.
const PASS_ON: Duration = Duration::from_millis(500);
const UNREAD: usize = 20;
/// How many rooms made for devices, and how many of their messages, are kept in mind.
const REMEMBERED: usize = 50;
/// Asking the agents' programs about their plans takes seconds, so an answer is used again for this long.
const LIMITS_LAST: f64 = 5.0 * 60_000.0;

// --- What the other side gets

/// What an agent is doing, and when that step started by this PC's clock.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Doing {
    pub agent: ProviderId,
    pub text: String,
    pub since: Num,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskCount {
    pub done: usize,
    pub total: usize,
}

/// A room in the list of a phone or another PC.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomSummary {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub workstream: bool,
    #[serde(default)]
    pub busy: bool,
    #[serde(default)]
    pub work: Vec<Doing>,
    /// Commands waiting for approval in this room.
    #[serde(default)]
    pub asking: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tasks: Option<TaskCount>,
    #[serde(default)]
    pub preview: String,
    #[serde(default)]
    pub updated_at: Num,
    /// This PC's clock when it answered, so the other side can count up without trusting its own.
    #[serde(default)]
    pub clock: Num,
}

/// A whole room, for another PC's window to show the way it shows its own rooms.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FullRoom {
    pub room: Room,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<LiveRun>,
    #[serde(default)]
    pub commands: Vec<CommandRequest>,
    #[serde(default)]
    pub busy: bool,
    /// How many older messages were left out.
    #[serde(default)]
    pub earlier: usize,
    #[serde(default)]
    pub clock: Num,
}

// --- What the window shows

/// A phone or PC that may connect.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub paired_at: f64,
    pub last_seen: Option<f64>,
    /// Another PC running AI Agent Room, rather than the phone app.
    pub pc: bool,
}

/// Shown on this PC while a device pairs. Never sent anywhere.
#[derive(Clone, Debug, PartialEq)]
pub struct Code {
    pub value: String,
    pub expires_at: f64,
    pub tries_left: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Access {
    Off,
    /// Allowed, but this PC has no Tailscale address yet.
    Waiting,
    Listening(Ipv4Addr),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    pub enabled: bool,
    pub access: Access,
    pub port: u16,
    pub code: Option<Code>,
    pub devices: Vec<Device>,
}

// --- What it needs from the app

pub trait Host: Send + Sync {
    fn rooms(&self) -> Outcome<Vec<Arc<Room>>>;
    fn room(&self, id: &str) -> Option<Arc<Room>>;
    fn busy(&self, id: &str) -> bool;
    fn commands(&self) -> Vec<CommandRequest>;
    /// Starts the agents. The run goes on by itself.
    fn send(&self, room: &str, text: &str) -> Outcome<()>;
    fn note(&self, room: &str, id: &str, text: &str) -> bool;
    fn stop(&self, room: &str);
    /// Makes a room or a workstream. Nothing starts in it yet.
    fn make(&self, new: New) -> Outcome<Arc<Room>>;
    /// Archives a room, or deletes it for good.
    fn take_away(&self, room: &str, for_good: bool) -> Outcome<()>;
    fn answer(&self, command: &str, approved: bool);
    /// Asks a question beside the work. The answer comes into the room by itself.
    fn ask_side(&self, room: &str, text: &str) -> Outcome<()>;
    fn answering(&self, room: &str) -> bool;
    fn settings(&self) -> AppSettings;
    /// The requests to agents that a room made.
    fn used(&self, room: &str) -> Vec<Arc<Entry>>;
    /// How much of the agents' plans is used. This takes seconds.
    fn limits(&self) -> Vec<PlanLimit>;
    /// The user's projects on GitHub, when this app shows them.
    fn hub(&self) -> Option<Arc<Hub>> {
        None
    }
}

impl Host for Arc<Engine> {
    fn rooms(&self) -> Outcome<Vec<Arc<Room>>> {
        Ok(self.store.each_room()?)
    }

    fn room(&self, id: &str) -> Option<Arc<Room>> {
        self.store.room(id).ok().flatten()
    }

    fn busy(&self, id: &str) -> bool {
        self.is_running(id)
    }

    fn commands(&self) -> Vec<CommandRequest> {
        self.command_requests()
    }

    fn send(&self, room: &str, text: &str) -> Outcome<()> {
        Engine::send(self, room, text, SendOptions::default()).map(|_| ())
    }

    fn note(&self, room: &str, id: &str, text: &str) -> bool {
        self.add_note(room, id, text)
    }

    fn stop(&self, room: &str) {
        Engine::stop(self, room);
    }

    fn make(&self, new: New) -> Outcome<Arc<Room>> {
        Engine::make(self, new)
    }

    fn take_away(&self, room: &str, for_good: bool) -> Outcome<()> {
        Engine::take_away(self, room, for_good)
    }

    fn answer(&self, command: &str, approved: bool) {
        self.answer_command(command, approved);
    }

    fn ask_side(&self, room: &str, text: &str) -> Outcome<()> {
        Engine::ask_side(self, room, text).map(|_| ())
    }

    fn answering(&self, room: &str) -> bool {
        self.is_answering_side(room)
    }

    fn settings(&self) -> AppSettings {
        Engine::settings(self)
    }

    fn used(&self, room: &str) -> Vec<Arc<Entry>> {
        self.meter.ledger.of_room(room)
    }

    fn limits(&self) -> Vec<PlanLimit> {
        phone_view::limits(self)
    }

    fn hub(&self) -> Option<Arc<Hub>> {
        Engine::hub(self).ok().cloned()
    }
}

// --- What is kept

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stored {
    id: String,
    name: String,
    #[serde(default)]
    paired_at: Num,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_seen: Option<Num>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kind: Option<String>,
    /// The key itself is only on the device.
    key_hash: String,
}

#[derive(Serialize)]
struct Saved {
    enabled: bool,
    port: u16,
    phones: Vec<Stored>,
}

fn load(store: &Store) -> Saved {
    let mut data = store.read_object(FILE);
    let phones = match data.remove("phones") {
        Some(Value::Array(rows)) => rows.into_iter().filter_map(|row| serde_json::from_value(row).ok()).collect(),
        _ => vec![],
    };
    let port = data.get("port").and_then(Value::as_u64).and_then(|port| u16::try_from(port).ok()).filter(|port| *port > 1023);
    Saved { enabled: data.get("enabled") == Some(&Value::Bool(true)), port: port.unwrap_or(PORT), phones }
}

/// A connection that hears about everything. A full one also gets each reply as it is written; other PCs ask for one.
struct Stream {
    device: String,
    line: Line,
    full: bool,
}

/// A message from a device to agents at work.
#[derive(Clone)]
struct Passed {
    id: String,
    text: String,
    from: String,
}

struct State {
    saved: Saved,
    server: Option<Server>,
    address: Option<Ipv4Addr>,
    error: Option<String>,
    code: Option<Code>,
    streams: Vec<Stream>,
    live: HashMap<String, LiveRun>,
    /// Runs that ended with a problem, which was told already.
    failed: HashSet<String>,
    /// The rooms each device opened last, newest first.
    opened: HashMap<String, Vec<String>>,
    /// Messages passed to agents at work that none of them has read yet, by room.
    notes: HashMap<String, Vec<Passed>>,
    /// Rooms whose unread messages are about to be passed on.
    passing: HashSet<String>,
    /// Messages nobody read because the work stopped. The room shows them where that happened, so they aren't lost.
    unread: HashMap<String, Vec<RoomMessage>>,
    /// Reply text waiting to go to devices: the room, the message and the agent, with the latest event.
    pending: Vec<((String, Option<String>, ProviderId), Value)>,
    send_at: Option<Instant>,
    /// Grows each time access is turned on or off, which ends the thread that looked after it.
    turn: u64,
    /// What the agents' programs said about their plans, and when.
    limits: Option<(f64, Vec<PlanLimit>)>,
    checking: bool,
}

pub type Find = Box<dyn Fn() -> Option<Ipv4Addr> + Send + Sync>;

pub struct Phones {
    store: Arc<Store>,
    host: Box<dyn Host>,
    find: Find,
    /// Something in [`Status`] changed.
    changed: Box<dyn Fn() + Send + Sync>,
    state: Mutex<State>,
    wake: Condvar,
    /// One address at a time.
    binding: Mutex<()>,
    /// The rooms that devices had made, by the name each gave its request. One that asks again, because the answer got lost,
    /// gets the same room.
    made: Mutex<Vec<(String, Arc<Room>)>>,
    /// The messages and questions that were taken, by device and the name it gave them, with the answer.
    pub(crate) taken: Mutex<Vec<(String, u16, Value)>>,
    me: Weak<Phones>,
}

/// Tailscale gives each device an address in 100.64.0.0/10. Mobile networks and other VPNs use the same range, and nothing
/// may listen there, so its network must have Tailscale's name. A Mac names every VPN utun and a number.
fn tailscale_among(rows: &[(String, Ipv4Addr)], mac: bool) -> Option<Ipv4Addr> {
    let found: Vec<_> = rows.iter().filter(|(_, ip)| ip.octets()[0] == 100 && (64..=127).contains(&ip.octets()[1])).collect();
    let named = found.iter().find(|(name, _)| name.to_lowercase().contains("tailscale"));
    named.or(found.iter().find(|(name, _)| mac && name.starts_with("utun"))).map(|(_, ip)| *ip)
}

/// The networks of this PC with their addresses.
#[cfg(not(windows))]
fn networks() -> Vec<(String, Ipv4Addr)> {
    use std::net::IpAddr;
    sysinfo::Networks::new_with_refreshed_list()
        .iter()
        .flat_map(|(name, network)| network.ip_networks().iter().filter_map(move |ip| match ip.addr {
            IpAddr::V4(ip) => Some((name.clone(), ip)),
            IpAddr::V6(_) => None,
        }))
        .collect()
}

/// The networks of this PC that are up, with their addresses. This asks Windows itself, because sysinfo leaves out every
/// network without a hardware address, and Tailscale's has none.
#[cfg(windows)]
fn networks() -> Vec<(String, Ipv4Addr)> {
    use windows_sys::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, NO_ERROR};
    use windows_sys::Win32::NetworkManagement::IpHelper::{GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH};
    use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows_sys::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};

    let words = |text: *const u16| unsafe {
        if text.is_null() {
            return String::new();
        }
        let length = (0..).take_while(|at| *text.add(*at) != 0).count();
        String::from_utf16_lossy(std::slice::from_raw_parts(text, length))
    };
    let mut found = Vec::new();
    let mut size = 16 * 1024;
    // A network can appear between two calls, and then the answer needs more room than Windows said.
    for _ in 0..4 {
        let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
        let first = buffer.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        let skip = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
        match unsafe { GetAdaptersAddresses(AF_INET.into(), skip, std::ptr::null(), first, &mut size) } {
            NO_ERROR => {}
            ERROR_BUFFER_OVERFLOW => continue,
            _ => break,
        }
        let mut next = first.cast_const();
        // Windows wrote a list into the buffer. Everything in it stays valid while the buffer is there.
        while let Some(network) = unsafe { next.as_ref() } {
            next = network.Next;
            if network.OperStatus != IfOperStatusUp {
                continue;
            }
            // The user can change the first name, but not the second.
            let name = format!("{} {}", words(network.FriendlyName), words(network.Description));
            let mut one = network.FirstUnicastAddress.cast_const();
            while let Some(address) = unsafe { one.as_ref() } {
                one = address.Next;
                let socket = address.Address.lpSockaddr;
                if !socket.is_null() && unsafe { (*socket).sa_family } == AF_INET {
                    let ip = unsafe { (*socket.cast::<SOCKADDR_IN>()).sin_addr.S_un.S_addr };
                    found.push((name.clone(), Ipv4Addr::from(ip.to_ne_bytes())));
                }
            }
        }
        break;
    }
    found
}

pub fn tailscale_address() -> Option<Ipv4Addr> {
    let mut rows = networks();
    rows.sort();
    tailscale_among(&rows, cfg!(target_os = "macos"))
}

/// The name of this PC, as another one shows it.
pub fn this_pc() -> String {
    gethostname::gethostname().to_string_lossy().into_owned()
}

fn hash(key: &str) -> String {
    Sha256::digest(key.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// Takes the same time wherever the two differ.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && std::hint::black_box(a.bytes().zip(b.bytes()).fold(0, |all, (a, b)| all | (a ^ b))) == 0
}

fn tail(text: &str, size: usize) -> String {
    let end = js_end(text, size);
    if end.len() == text.len() { text.to_owned() } else { format!("…{end}") }
}

fn number(value: f64) -> Value {
    json!(Num(value))
}

/// Leaves out what isn't there, as JavaScript does.
pub(crate) fn object<const N: usize>(rows: [(&str, Value); N]) -> Value {
    Value::Object(rows.into_iter().filter(|(_, value)| !value.is_null()).map(|(name, value)| (name.to_owned(), value)).collect::<Map<_, _>>())
}

fn trouble(status: u16, text: impl Into<String>) -> (u16, Value) {
    (status, json!({ "error": text.into() }))
}

fn asked(request: &Request) -> Result<Map<String, Value>, (u16, Value)> {
    if request.body.is_empty() {
        return Ok(Map::new());
    }
    match agent_room_core::json::parse(&String::from_utf8_lossy(&request.body)) {
        Ok(Value::Object(body)) => Ok(body),
        Ok(_) => Ok(Map::new()),
        Err(_) => Err(trouble(400, "The request is not valid JSON.")),
    }
}

/// What the user wrote on a device.
fn message_text(input: &Map<String, Value>) -> Result<&str, (u16, Value)> {
    let text = input.get("text").and_then(Value::as_str).unwrap_or_default().trim();
    if text.is_empty() {
        return Err(trouble(400, "Write a message first."));
    }
    if js_len(text) > 20_000 {
        return Err(trouble(400, "This message is too long for the phone. Send it from the PC."));
    }
    Ok(text)
}

/// The messages of a room, with those that nobody read where the work stopped.
fn with_unread<'a>(room: &'a Room, unread: &'a [RoomMessage]) -> Vec<&'a RoomMessage> {
    let mut all: Vec<&RoomMessage> = room.messages.iter().collect();
    for message in unread {
        let at = all.iter().rposition(|m| *m.timestamp <= *message.timestamp).map_or(0, |at| at + 1);
        all.insert(at, message);
    }
    all
}

fn message(m: &RoomMessage) -> Value {
    let combined = [m.council.as_ref().and_then(|c| c.synthesis.as_ref()), m.war_room.as_ref().and_then(|w| w.synthesis.as_ref())];
    let answers = std::iter::once(m.content.as_str()).chain(combined.into_iter().flatten().map(|s| s.content.as_str()));
    let content = answers.into_iter().find(|text| !text.is_empty()).unwrap_or_default();
    let short = js_start(content, LONG);
    let task = m.workstream.as_ref().filter(|by| by.by == StreamPart::Agent).and_then(|by| by.label.clone());
    let steps = &m.steps()[m.steps().len().saturating_sub(8)..];
    let notes = m.notes.as_deref().unwrap_or_default();
    object([
        ("id", json!(m.id)),
        ("role", json!(m.role)),
        ("agent", json!(m.provider_id)),
        ("task", json!(task)),
        ("content", json!(short)),
        ("shortened", if short.len() < content.len() { json!(true) } else { Value::Null }),
        ("timestamp", json!(m.timestamp)),
        ("steps", steps.iter().map(|step| json!({ "agent": step.provider_id, "kind": step.kind, "target": js_start(&step.target, 200), "state": step.state })).collect()),
        ("notes", if notes.is_empty() { Value::Null } else { notes.iter().map(|note| json!(note.text)).collect() }),
    ])
}

impl Phones {
    /// `changed` is called on any thread, whenever [`Phones::status`] would say something else.
    pub fn new(store: Arc<Store>, host: Box<dyn Host>, find: Find, changed: Box<dyn Fn() + Send + Sync>) -> Arc<Self> {
        let state = State {
            saved: load(&store),
            server: None,
            address: None,
            error: None,
            code: None,
            streams: vec![],
            live: HashMap::new(),
            failed: HashSet::new(),
            opened: HashMap::new(),
            notes: HashMap::new(),
            passing: HashSet::new(),
            unread: HashMap::new(),
            pending: vec![],
            send_at: None,
            turn: 0,
            limits: None,
            checking: false,
        };
        Arc::new_cyclic(|me| Phones { store, host, find, changed, state: Mutex::new(state), wake: Condvar::new(), binding: Mutex::new(()), made: Mutex::default(), taken: Mutex::default(), me: me.clone() })
    }

    fn save(&self, saved: &Saved) -> Outcome<()> {
        Ok(self.store.write_json(FILE, saved)?)
    }

    pub fn status(&self) -> Status {
        let mut state = locked(&self.state);
        if state.code.as_ref().is_some_and(|code| code.expires_at <= now_ms() || code.tries_left == 0) {
            state.code = None;
        }
        let access = match (state.saved.enabled, &state.server, state.address, &state.error) {
            (false, ..) => Access::Off,
            (_, Some(_), Some(address), _) => Access::Listening(address),
            (_, _, _, Some(error)) => Access::Failed(error.clone()),
            _ => Access::Waiting,
        };
        let device = |p: &Stored| Device { id: p.id.clone(), name: p.name.clone(), paired_at: *p.paired_at, last_seen: p.last_seen.map(|t| *t), pc: p.kind.as_deref() == Some("pc") };
        Status { enabled: state.saved.enabled, access, port: state.saved.port, code: state.code.clone(), devices: state.saved.phones.iter().map(device).collect() }
    }

    /// Starts listening if devices are allowed. Call at startup, beside the window, and again after [`Phones::close`] if
    /// the app goes on.
    pub fn start(&self) {
        if locked(&self.state).saved.enabled {
            self.listen();
        }
    }

    pub fn set_enabled(&self, on: bool) -> Outcome<()> {
        {
            let mut state = locked(&self.state);
            state.saved.enabled = on;
            self.save(&state.saved)?;
        }
        if on { self.listen() } else { self.close() }
        Ok(())
    }

    /// Shows a new code. It works once.
    pub fn pair_code(&self) -> Outcome<()> {
        let mut state = locked(&self.state);
        if !state.saved.enabled {
            return crate::trouble::fail("Turn on phone access first.");
        }
        let value = random::<8>().iter().map(|byte| LETTERS[*byte as usize % LETTERS.len()] as char).collect();
        state.code = Some(Code { value, expires_at: now_ms() + CODE_MS, tries_left: TRIES });
        drop(state);
        (self.changed)();
        Ok(())
    }

    pub fn cancel_code(&self) {
        locked(&self.state).code = None;
        (self.changed)();
    }

    /// Shuts a device out. Its open connections end at once.
    pub fn remove(&self, id: &str) -> Outcome<()> {
        {
            let mut state = locked(&self.state);
            state.saved.phones.retain(|phone| phone.id != id);
            state.opened.remove(id);
            let gone = state.streams.extract_if(.., |stream| stream.device == id).collect::<Vec<_>>();
            for stream in gone {
                push(&stream, "removed", &json!({ "type": "removed" }));
            }
            self.save(&state.saved)?;
        }
        (self.changed)();
        Ok(())
    }

    // --- Listening

    fn listen(&self) {
        let turn = {
            let mut state = locked(&self.state);
            state.turn += 1;
            state.turn
        };
        self.wake.notify_all();
        self.bind();
        let me = self.me.clone();
        let _ = std::thread::Builder::new().name("phones".into()).spawn(move || {
            if let Some(me) = me.upgrade() {
                me.look_after(turn);
            }
        });
    }

    /// Stops listening. Paired devices stay paired.
    pub fn close(&self) {
        let server = {
            let mut state = locked(&self.state);
            state.turn += 1;
            // The app may be closing, so nothing starts now.
            for room in std::mem::take(&mut state.passing) {
                state.put_unread(&room);
            }
            state.streams.clear();
            state.address = None;
            state.error = None;
            state.server.take()
        };
        self.wake.notify_all();
        drop(server);
        (self.changed)();
    }

    /// Listens on the Tailscale address there is now.
    fn bind(&self) {
        let _one = locked(&self.binding);
        let address = (self.find)();
        let (old, port, turn) = {
            let mut state = locked(&self.state);
            if !state.saved.enabled || (state.server.is_some() && state.address == address) {
                return;
            }
            state.streams.clear();
            (state.server.take(), state.saved.port, state.turn)
        };
        drop(old);
        let me = self.me.clone();
        let started = address.map(|ip| {
            Server::start(SocketAddr::from((ip, port)), Arc::new(move |request| match me.upgrade() {
                Some(me) => me.answer(&request),
                None => Reply::Json(503, json!({ "error": "The app is closing." })),
            }))
        });
        let mut state = locked(&self.state);
        if state.turn != turn {
            // Access was turned off meanwhile.
            drop(state);
            return drop(started);
        }
        (state.address, state.error, state.server) = match started {
            None => (None, None, None),
            Some(Ok(server)) => (address, None, Some(server)),
            Some(Err(error)) => {
                let why = match error.kind() {
                    std::io::ErrorKind::AddrInUse => format!("Port {port} is in use by another program."),
                    _ => format!("Could not listen on {}: {error}", address.unwrap_or(Ipv4Addr::UNSPECIFIED)),
                };
                (address, Some(why), None)
            }
        };
        drop(state);
        (self.changed)();
    }

    /// Sends what is due, and looks for another address from time to time.
    fn look_after(&self, turn: u64) {
        let mut look = Instant::now() + LOOK_AGAIN;
        let mut say = Instant::now() + STILL_HERE;
        loop {
            let mut state = locked(&self.state);
            if state.turn != turn {
                return;
            }
            let now = Instant::now();
            if state.send_at.is_some_and(|at| at <= now) {
                state.flush();
            }
            if say <= now {
                state.streams.retain(|stream| stream.line.send(": still here\n\n".into()));
                say = now + STILL_HERE;
            }
            if look <= now {
                drop(state);
                self.bind();
                look = Instant::now() + LOOK_AGAIN;
                continue;
            }
            let next = state.send_at.into_iter().chain([look, say]).min().unwrap_or(look);
            drop(self.wake.wait_timeout(state, next.saturating_duration_since(now)).unwrap_or_else(PoisonError::into_inner));
        }
    }

    // --- What happens in the rooms

    /// Every event of the rooms passes through here, so devices see work as it happens. It never asks the app anything
    /// back, because the app may be in the middle of something.
    pub fn observe(&self, room: &str, event: &Event) {
        let mut state = locked(&self.state);
        let state = &mut *state;
        let refetch = |state: &mut State, reason: &str| {
            if !state.streams.is_empty() {
                state.tell("room", &json!({ "type": "room", "roomId": room, "reason": reason }), false);
            }
        };
        match event {
            Event::RunStarted { run_id, at, lead } => {
                state.failed.remove(room);
                state.live.insert(room.into(), LiveRun::new(run_id.clone(), *at, lead.clone()));
                state.tell("run", &json!({ "type": "run", "roomId": room, "state": "started" }), false);
            }
            Event::Failed { error } => {
                if state.live.contains_key(room) {
                    state.failed.insert(room.into());
                }
                state.tell("run", &json!({ "type": "run", "roomId": room, "state": "failed", "error": error }), false);
            }
            Event::RunEnded { stopped } => {
                state.flush();
                state.live.remove(room);
                let failed = state.failed.remove(room);
                if failed || *stopped {
                    state.put_unread(room);
                } else if state.notes.contains_key(room) {
                    self.pass_on(state, room);
                }
                if failed {
                    refetch(state, "run_ended");
                } else {
                    state.tell("run", &json!({ "type": "run", "roomId": room, "state": if *stopped { "stopped" } else { "finished" } }), false);
                }
            }
            Event::Status { text } => {
                let Some(run) = state.live.get_mut(room) else { return };
                run.status(text.clone(), now_ms());
                state.tell("stream", &json!({ "type": "stream", "roomId": room, "event": { "type": "status", "roomId": room, "text": text } }), true);
                // A new status restarts the phone's timer.
                refetch(state, "status");
            }
            Event::Progress { agent, text, at, message_id, phase } => {
                let Some(run) = state.live.get_mut(room) else { return };
                let long = tail(text, FULL_TEXT);
                if !state.streams.is_empty() {
                    let event = object([
                        ("type", json!("progress")),
                        ("roomId", json!(room)),
                        ("providerId", json!(agent)),
                        ("text", json!(long)),
                        ("at", number(*at)),
                        ("messageId", json!(message_id)),
                        ("phase", json!(phase)),
                    ]);
                    let key = (room.to_owned(), message_id.clone(), agent.clone());
                    match state.pending.iter_mut().find(|(known, _)| *known == key) {
                        Some((_, waiting)) => *waiting = event,
                        None => state.pending.push((key, event)),
                    }
                    if state.send_at.is_none() {
                        state.send_at = Some(Instant::now() + GATHER);
                        self.wake.notify_all();
                    }
                }
                run.progress(agent.clone(), long, message_id.clone(), *phase, Some(*at));
            }
            Event::CommandRequested(request) => state.tell("command", &json!({ "type": "command", "request": request }), false),
            Event::CommandResolved { request_id } => state.tell("command_done", &json!({ "type": "command_done", "roomId": room, "requestId": request_id }), false),
            Event::MessageAdded(_) => refetch(state, "message_added"),
            Event::MessageUpdated(message) => {
                // What was being written is a part of the reply now, and nothing older may arrive after it.
                state.flush();
                if let Some(run) = state.live.get_mut(room) {
                    run.texts.remove(&message.id);
                }
                refetch(state, "message_updated");
            }
            Event::Step { .. } => refetch(state, "work_step"),
            Event::StreamUpdated(_) => refetch(state, "workstream_updated"),
            Event::RoomUpdated(_) => refetch(state, "room_updated"),
            Event::NotesRead { note_ids, .. } => {
                state.keep_notes(room, |note| !note_ids.contains(&note.id));
                refetch(state, "note_read");
            }
            Event::Plan { .. } => refetch(state, "plan_updated"),
            Event::ChangeProposed(_) | Event::ChangeUpdated(_) => refetch(state, "change_updated"),
            Event::MemoryUpdated(_) => refetch(state, "memory_updated"),
            Event::SideEnded { .. } => refetch(state, "side_ended"),
            Event::RoomMade(_) => refetch(state, "rooms_changed"),
            Event::GitHub { repo } => state.tell("github", &json!({ "type": "github", "repo": repo }), false),
            Event::GitHubNews(news) => {
                let mut told = json!(news);
                told["type"] = json!("github_news");
                state.tell("github_news", &told, false);
            }
            Event::RoomGone { .. } => {
                state.forget(room);
                refetch(state, "rooms_changed");
            }
            _ => {}
        }
    }

    /// Rooms were made, restored or put away on this PC. No event says so.
    pub fn rooms_changed(&self, room: &str) {
        locked(&self.state).tell("room", &json!({ "type": "room", "roomId": room, "reason": "rooms_changed" }), false);
    }

    /// The agents finished before they read these messages, so they start the next run.
    fn pass_on(&self, state: &mut State, room: &str) {
        if !state.passing.insert(room.into()) {
            return;
        }
        let (me, room) = (self.me.clone(), room.to_owned());
        let _ = std::thread::Builder::new().name("phone-notes".into()).spawn(move || loop {
            std::thread::sleep(PASS_ON);
            if !me.upgrade().is_some_and(|me| me.pass_on_now(&room)) {
                return;
            }
        });
    }

    /// True when it has to be tried again.
    fn pass_on_now(&self, room: &str) -> bool {
        let notes = {
            let mut state = locked(&self.state);
            state.passing.remove(room);
            state.notes.get(room).cloned().unwrap_or_default()
        };
        if notes.is_empty() {
            return false;
        }
        if self.host.busy(room) {
            // Other work started first. Its agents read them, once they can.
            let taken = notes.iter().all(|note| self.host.note(room, &note.id, &note.text));
            return !taken && locked(&self.state).passing.insert(room.into());
        }
        let text = locked(&self.state).take_notes(room);
        if !text.is_empty() && self.host.room(room).is_some() {
            if let Err(error) = self.host.send(room, &text.join("\n\n")) {
                locked(&self.state).tell("run", &json!({ "type": "run", "roomId": room, "state": "failed", "error": error.to_string() }), false);
            }
        }
        false
    }

    // --- Requests

    fn answer(&self, request: &Request) -> Reply {
        match self.route(request) {
            Ok(reply) => reply,
            Err((status, body)) => Reply::Json(status, body),
        }
    }

    /// The device a key belongs to.
    fn device(&self, request: &Request) -> Option<String> {
        let given = request.bearer.as_deref().filter(|key| key.len() >= 20).map(hash)?;
        locked(&self.state).saved.phones.iter().find(|phone| same(&phone.key_hash, &given)).map(|phone| phone.id.clone())
    }

    /// Notes when a device was last there, at most once a minute.
    fn seen(&self, device: &str) {
        let mut state = locked(&self.state);
        let now = now_ms();
        let Some(phone) = state.saved.phones.iter_mut().find(|phone| phone.id == device) else { return };
        if phone.last_seen.is_none_or(|at| now - *at > 60_000.0) {
            phone.last_seen = Some(now.into());
            // It is only a time. The next one is saved again.
            let _ = self.save(&state.saved);
            drop(state);
            (self.changed)();
        }
    }

    fn route(&self, request: &Request) -> Result<Reply, (u16, Value)> {
        let missing = || trouble(404, "Not found.");
        let parts: Vec<&str> = request.path.iter().map(String::as_str).collect();
        let (get, post) = (request.method == "GET", request.method == "POST");
        let Some((&"api", parts)) = parts.split_first() else { return Err(missing()) };
        // Browsers can't send JSON to another site without asking first, and nothing here answers that question.
        if post && !request.json {
            return Err(trouble(415, "Send JSON."));
        }
        let ok = |status: u16| Ok(Reply::Json(status, json!({ "ok": true })));
        match parts {
            ["hello", ..] if get => return Ok(Reply::Json(200, json!({ "app": "AI Agent Room", "paired": self.device(request).is_some() }))),
            ["pair", ..] if post => return self.pair(&asked(request)?).map(|body| Reply::Json(200, body)),
            _ => {}
        }
        let Some(device) = self.device(request) else { return Err(trouble(401, "This device is not paired. Pair it again in Settings → General on the PC.")) };
        self.seen(&device);
        match parts {
            ["events", ..] if get => Ok(self.open_line(device, request.query.split('&').any(|part| part == "full=1"))),
            ["unpair", ..] if post => {
                self.remove(&device).map_err(|error| trouble(500, error.to_string()))?;
                ok(200)
            }
            ["rooms"] if get => Ok(Reply::Json(200, self.summaries()?)),
            ["limits"] if get => Ok(Reply::Json(200, self.limits())),
            ["new"] if get => Ok(Reply::Json(200, phone_new::choices(&self.host.settings(), &self.all_rooms()?))),
            ["new"] if post => self.make(&asked(request)?),
            ["folders"] if post => {
                let input = asked(request)?;
                let path = input.get("path").and_then(Value::as_str).unwrap_or_default();
                phone_new::folders(path).map(|found| Reply::Json(200, found)).map_err(|why| trouble(400, why))
            }
            ["folder"] if post => {
                let input = asked(request)?;
                let path = input.get("path").and_then(Value::as_str).unwrap_or_default();
                phone_new::about(path, &self.all_rooms()?).map(|found| Reply::Json(200, found)).map_err(|why| trouble(400, why))
            }
            ["github", rest @ ..] if get || post => {
                let hub = self.host.hub().ok_or_else(missing)?;
                let known: Vec<String> = if post { self.all_rooms()?.iter().filter_map(|room| room.workspace_path.clone()).collect() } else { vec![] };
                github::phone::route(&hub, get, rest, &asked(request)?, &known).map(|found| Reply::Json(200, found))
            }
            ["rooms", id, rest @ ..] => {
                let room = self.host.room(id).ok_or_else(|| trouble(404, "This room no longer exists."))?;
                locked(&self.state).open(&device, id);
                match rest {
                    [] if get => Ok(Reply::Json(200, self.detail(&room))),
                    ["full", ..] if get => Ok(Reply::Json(200, self.full(&room))),
                    ["messages", ..] if post => {
                        let input = asked(request)?;
                        self.once(&device, &input, || self.take_message(&device, &room, &input))
                    }
                    ["github", rest @ ..] => {
                        let hub = self.host.hub().ok_or_else(missing)?;
                        github::phone::beside(&hub, &room.id, get, rest, &if get { Map::new() } else { asked(request)? }).map(|found| Reply::Json(200, found))
                    }
                    ["side"] if post => {
                        let input = asked(request)?;
                        self.once(&device, &input, || {
                            self.host.ask_side(&room.id, message_text(&input)?).map_err(|error| trouble(409, error.to_string()))?;
                            ok(202)
                        })
                    }
                    ["changes", id] if get => {
                        let change = room.diff_proposals.iter().find(|change| change.id == *id).ok_or_else(|| trouble(404, "This change is no longer in the room."))?;
                        Ok(Reply::Json(200, phone_view::change(change, true)))
                    }
                    ["stop", ..] if post => {
                        self.host.stop(&room.id);
                        ok(200)
                    }
                    ["delete"] if post => {
                        // Nothing is deleted for good unless the device says so.
                        let Some(archive) = asked(request)?.get("archive").and_then(Value::as_bool) else { return Err(trouble(400, "Say whether to archive the room or to delete it.")) };
                        self.host.take_away(&room.id, !archive).map_err(|error| trouble(500, error.to_string()))?;
                        ok(200)
                    }
                    ["continue", ..] if post => {
                        if self.host.busy(&room.id) {
                            return Err(trouble(409, "Agents are already working."));
                        }
                        self.begin(&room.id, if room.workstream.is_some() { "Continue with the remaining tasks." } else { "Continue from where you stopped." })
                    }
                    _ => Err(missing()),
                }
            }
            ["commands", id, ..] if post => {
                let Some(approved) = asked(request)?.get("approved").and_then(Value::as_bool) else { return Err(trouble(400, "Say whether the command is approved.")) };
                if !self.host.commands().iter().any(|command| command.id == *id) {
                    return Err(trouble(404, "This command was already answered."));
                }
                self.host.answer(id, approved);
                ok(200)
            }
            _ => Err(missing()),
        }
    }

    fn all_rooms(&self) -> Result<Vec<Arc<Room>>, (u16, Value)> {
        self.host.rooms().map_err(|error| trouble(500, error.to_string()))
    }

    /// Makes a room or a workstream, and starts the agents when there is a goal or a first message.
    fn make(&self, input: &Map<String, Value>) -> Result<Reply, (u16, Value)> {
        let Some(asked) = input.get("request").and_then(Value::as_str).filter(|id| (8..=64).contains(&id.len())) else { return Err(trouble(400, "The request has no name.")) };
        let answer = |room: &Room, problem: Option<String>| Ok(Reply::Json(201, object([("id", json!(room.id)), ("name", json!(room.name)), ("problem", json!(problem))])));
        let mut made = locked(&self.made);
        if let Some((_, room)) = made.iter().find(|(id, _)| id == asked) {
            return answer(room, None);
        }
        // Only a room can wait for its first message.
        let empty = input.get("text").and_then(Value::as_str).is_none_or(|text| text.trim().is_empty());
        let text = if empty { "" } else { message_text(input)? };
        let new = phone_new::read(input, text, &self.host.settings(), &self.all_rooms()?).map_err(|why| trouble(400, why))?;
        let room = self.host.make(new).map_err(|error| trouble(500, error.to_string()))?;
        made.push((asked.to_owned(), room.clone()));
        if let Some(hub) = self.host.hub() {
            // The room is there already. Without the link it only doesn't show its issue.
            let _ = github::phone::link(&hub, &room.id, input);
        }
        let old = made.len().saturating_sub(REMEMBERED);
        made.drain(..old);
        drop(made);
        // The room is there already, so a problem with its agents comes beside it.
        let problem = if empty { None } else { self.host.send(&room.id, text).err().map(|error| error.to_string()) };
        answer(&room, problem)
    }

    fn pair(&self, input: &Map<String, Value>) -> Result<Value, (u16, Value)> {
        let text = |name: &str| input.get(name).and_then(Value::as_str).unwrap_or_default();
        let mut state = locked(&self.state);
        let Some(mut code) = state.code.take().filter(|code| code.expires_at > now_ms() && code.tries_left > 0) else {
            return Err(trouble(403, "No pairing code is showing on the PC. Choose Pair a phone or PC in Settings → General."));
        };
        let given: String = text("code").to_uppercase().chars().filter(char::is_ascii_alphanumeric).collect();
        if !same(&given, &code.value) {
            code.tries_left -= 1;
            let left = code.tries_left;
            state.code = (left > 0).then_some(code);
            drop(state);
            (self.changed)();
            return Err(trouble(403, match left {
                0 => "That code is not right. Show a new code on the PC.".to_owned(),
                1 => "That code is not right. 1 try left.".into(),
                n => format!("That code is not right. {n} tries left."),
            }));
        }
        let key = BASE64_URL_SAFE_NO_PAD.encode(random::<32>());
        let pc = text("kind") == "pc";
        let name: String = text("device").chars().filter(|c| !c.is_control()).collect();
        let name = js_start(name.trim(), 60);
        let phone = Stored {
            id: Uuid::new_v4().to_string(),
            name: if !name.is_empty() { name } else if pc { "PC" } else { "Phone" }.to_owned(),
            paired_at: now_ms().into(),
            last_seen: None,
            kind: Some(if pc { "pc" } else { "phone" }.into()),
            key_hash: hash(&key),
        };
        let answer = json!({ "key": key, "phoneId": phone.id, "pc": this_pc() });
        state.saved.phones.push(phone);
        if let Err(error) = self.save(&state.saved) {
            state.saved.phones.pop();
            return Err(trouble(500, error.to_string()));
        }
        drop(state);
        (self.changed)();
        Ok(answer)
    }

    fn open_line(&self, device: String, full: bool) -> Reply {
        let (line, waiting) = Line::new();
        line.send(": connected\n\n".into());
        locked(&self.state).streams.push(Stream { device, line, full });
        Reply::Open(waiting)
    }

    /// Takes what a device sends one time, also when it sends it again under the same name because the answer got lost.
    /// Older devices give no name.
    fn once(&self, device: &str, input: &Map<String, Value>, take: impl FnOnce() -> Result<Reply, (u16, Value)>) -> Result<Reply, (u16, Value)> {
        let Some(name) = input.get("request").and_then(Value::as_str).filter(|id| (8..=64).contains(&id.len())) else { return take() };
        let name = format!("{device} {name}");
        let mut taken = locked(&self.taken);
        if let Some((_, status, answer)) = taken.iter().find(|(before, ..)| *before == name) {
            return Ok(Reply::Json(*status, answer.clone()));
        }
        // What was turned down can be sent again.
        let reply = take()?;
        if let Reply::Json(status, answer) = &reply {
            taken.push((name, *status, answer.clone()));
            let old = taken.len().saturating_sub(REMEMBERED);
            taken.drain(..old);
        }
        Ok(reply)
    }

    fn take_message(&self, device: &str, room: &Room, input: &Map<String, Value>) -> Result<Reply, (u16, Value)> {
        let text = message_text(input)?;
        if !self.host.busy(&room.id) {
            let mut all = locked(&self.state).take_notes(&room.id);
            all.push(text.to_owned());
            return self.begin(&room.id, &all.join("\n\n"));
        }
        // Starting a new run would stop the agents at work, so a message sent now goes to them as a note.
        let busy = |why: &str| (409, json!({ "error": why, "busy": true }));
        if input.get("now") != Some(&Value::Bool(true)) {
            return Err(busy("Agents are working. Send it now, and they read it at their next step, or wait until they finish."));
        }
        let id = Uuid::new_v4().to_string();
        // The agents may finish without another step, so it is kept until one of them reads it.
        {
            let mut state = locked(&self.state);
            let from = state.saved.phones.iter().find(|phone| phone.id == device).map_or_else(|| "a device".into(), |phone| phone.name.clone());
            state.notes.entry(room.id.clone()).or_default().push(Passed { id: id.clone(), text: text.to_owned(), from });
        }
        if !self.host.note(&room.id, &id, text) && locked(&self.state).keep_notes(&room.id, |note| note.id != id) {
            return Err(busy("The agents can't read messages at this moment. Wait until they finish, then send it."));
        }
        Ok(Reply::Json(200, json!({ "ok": true, "note": id })))
    }

    /// The run takes as long as the agents work, so the device hears about it from its open line.
    fn begin(&self, room: &str, text: &str) -> Result<Reply, (u16, Value)> {
        self.host.send(room, text).map_err(|error| trouble(409, error.to_string()))?;
        Ok(Reply::Json(202, json!({ "ok": true })))
    }

    // --- Rooms the way devices see them

    fn commands(&self, room: &str) -> Vec<CommandRequest> {
        self.host.commands().into_iter().filter(|command| command.room_id == room).collect()
    }

    fn unread(&self, room: &str) -> Vec<RoomMessage> {
        locked(&self.state).unread.get(room).cloned().unwrap_or_default()
    }

    fn live(&self, room: &str) -> Option<LiveRun> {
        locked(&self.state).live.get(room).cloned()
    }

    fn summary(&self, room: &Room, live: Option<&LiveRun>, busy: bool, commands: &[CommandRequest]) -> RoomSummary {
        let asking: Vec<_> = commands.iter().map(|command| (command.provider_id.clone(), command.requested_at)).collect();
        // The same lines the window shows, with when each step started by this PC's clock.
        let work = if busy { live_work(room, live, &asking) } else { vec![] };
        let last = room.messages.iter().rev().find(|m| !m.content.trim().is_empty());
        let preview = last.map(|m| m.content.split_whitespace().take(200).collect::<Vec<_>>().join(" ")).unwrap_or_default();
        RoomSummary {
            id: room.id.clone(),
            name: room.name.clone(),
            workstream: room.is_workstream(),
            busy,
            work: work.into_iter().map(|line| Doing { agent: line.agent, text: line.text, since: line.since.into() }).collect(),
            asking: commands.len(),
            tasks: room.workstream.as_ref().map(|stream| TaskCount { done: stream.tasks.iter().filter(|t| t.status == TaskStatus::Done).count(), total: stream.tasks.len() }),
            preview: js_start(&preview, 140).to_owned(),
            updated_at: room.updated_at,
            clock: now_ms().into(),
        }
    }

    fn summaries(&self) -> Result<Value, (u16, Value)> {
        let rooms = self.host.rooms().map_err(|error| trouble(500, error.to_string()))?;
        let one = |room: &Arc<Room>| self.summary(room, self.live(&room.id).as_ref(), self.host.busy(&room.id), &self.commands(&room.id));
        let mut list: Vec<RoomSummary> = rooms.iter().map(one).collect();
        list.sort_by(|a, b| b.busy.cmp(&a.busy).then(b.updated_at.total_cmp(&a.updated_at)));
        Ok(json!(list))
    }

    fn detail(&self, room: &Room) -> Value {
        let (live, busy, commands) = (self.live(&room.id), self.host.busy(&room.id), self.commands(&room.id));
        let run = live.as_ref().filter(|_| busy);
        let unread = self.unread(&room.id);
        let all = with_unread(room, &unread);
        let shown: Vec<&RoomMessage> = all.iter().copied().filter(|m| m.role != MessageRole::System || !m.content.trim().is_empty()).collect();
        let shown = &shown[shown.len().saturating_sub(SHOWN)..];
        let step = |step: &PlanStep| object([("text", json!(js_start(&step.text, 300))), ("status", json!(step.status)), ("active", json!(step.active_text.as_deref().map(|text| js_start(text, 300))))]);
        let plans = run.map(|run| current_plans(&current_replies(room, run)).into_iter().map(|plan| {
            object([("agent", json!(plan.provider_id)), ("steps", plan.steps.iter().map(step).collect()), ("more", json!(plan.more)), ("doneOnly", json!(plan.done_only))])
        }).collect::<Vec<_>>());
        let (used, settings) = (self.host.used(&room.id), self.host.settings());
        let task = |task: &WorkstreamTask| phone_view::task(task, busy, &used);
        let project: Vec<String> = room.workspace_path.iter().flat_map(|folder| self.store.project_notes(folder)).rev().map(|note| note.text).collect();
        let can_continue = !busy && match &room.workstream {
            Some(stream) => stream.tasks.iter().any(|t| matches!(t.status, TaskStatus::Todo | TaskStatus::Doing)),
            None => !room.messages.is_empty(),
        };
        let more = object([
            ("status", json!(run.map(|run| &run.status))),
            ("started", json!(run.map(|run| Num(run.start)))),
            ("plans", json!(plans.unwrap_or_default())),
            ("live", json!(run.map(|run| run.streams.iter().map(|(agent, text)| (agent.clone(), tail(text, 600))).collect::<HashMap<_, _>>()).unwrap_or_default())),
            ("goal", json!(room.workstream.as_ref().map(|stream| &stream.goal))),
            ("taskList", json!(room.workstream.as_ref().map(|stream| stream.tasks.iter().map(task).collect::<Vec<_>>()))),
            ("messages", shown.iter().map(|m| message(m)).collect()),
            ("earlier", json!(all.len() - shown.len())),
            ("commands", json!(commands)),
            ("canContinue", json!(can_continue)),
            ("canDelete", json!(true)),
            ("github", json!(self.host.hub().and_then(|hub| hub.repo_of_room(room)))),
            ("side", phone_view::side(room, self.host.answering(&room.id), &settings)),
            ("overview", phone_view::overview(room, &project, &used, &settings)),
        ]);
        let mut detail = json!(self.summary(room, live.as_ref(), busy, &commands));
        if let (Value::Object(detail), Value::Object(more)) = (&mut detail, more) {
            detail.extend(more);
        }
        detail
    }

    /// What is known about the agents' plans. When that is old, they are asked again and the devices hear when it is there.
    fn limits(&self) -> Value {
        let (known, checking) = {
            let mut state = locked(&self.state);
            let old = state.limits.as_ref().is_none_or(|(at, _)| now_ms() - at > LIMITS_LAST);
            if old && !state.checking {
                let me = self.me.clone();
                let ask = move || {
                    let Some(me) = me.upgrade() else { return };
                    let found = catch_unwind(AssertUnwindSafe(|| me.host.limits())).unwrap_or_default();
                    let mut state = locked(&me.state);
                    (state.limits, state.checking) = (Some((now_ms(), found)), false);
                    state.tell("limits", &json!({ "type": "limits" }), false);
                };
                state.checking = std::thread::Builder::new().name("plan-limits".into()).spawn(ask).is_ok();
            }
            (state.limits.as_ref().map(|(_, limits)| limits.clone()).unwrap_or_default(), state.checking)
        };
        json!({ "limits": known, "checking": checking, "clock": Num(now_ms()) })
    }

    /// Another PC shows the room with the same view as its own, so it gets the room as it is, recent messages whole.
    fn full(&self, room: &Room) -> Value {
        let busy = self.host.busy(&room.id);
        let unread = self.unread(&room.id);
        let all = with_unread(room, &unread);
        let earlier = all.len().saturating_sub(FULL);
        // A change holds whole files, so only those the shown messages link to go along.
        let linked: HashSet<&String> = all[earlier..].iter().flat_map(|m| {
            let council = m.council.iter().flat_map(|council| &council.entries).flat_map(|entry| entry.diff_proposal_ids.iter().flatten());
            m.diff_proposal_ids.iter().flatten().chain(council).chain(m.steps().iter().filter_map(|step| step.proposal_id.as_ref()))
        }).collect();
        let mut shown = room.clone();
        shown.diff_proposals.retain(|change| linked.contains(&change.id));
        shown.messages = all[earlier..].iter().map(|m| (*m).clone()).collect();
        json!(FullRoom { room: shown, run: self.live(&room.id).filter(|_| busy), commands: self.commands(&room.id), busy, earlier, clock: now_ms().into() })
    }
}

fn push(stream: &Stream, kind: &str, event: &Value) -> bool {
    stream.line.send(format!("event: {kind}\ndata: {event}\n\n"))
}

impl State {
    /// Full events go only to other PCs; phones get the short form. A device that left is forgotten.
    fn tell(&mut self, kind: &str, event: &Value, full_only: bool) {
        self.streams.retain(|stream| (full_only && !stream.full) || push(stream, kind, event));
    }

    fn flush(&mut self) {
        self.send_at = None;
        for ((room, _, agent), event) in std::mem::take(&mut self.pending) {
            self.tell("stream", &json!({ "type": "stream", "roomId": room, "event": event }), true);
            let live = json!({ "type": "live", "roomId": room, "agent": agent, "text": tail(event["text"].as_str().unwrap_or_default(), 600) });
            let opened = &self.opened;
            let on_screen = |stream: &Stream| !stream.full && opened.get(&stream.device).is_some_and(|rooms| rooms.contains(&room));
            self.streams.retain(|stream| !on_screen(stream) || push(stream, "live", &live));
        }
    }

    fn open(&mut self, device: &str, room: &str) {
        let rooms = self.opened.entry(device.into()).or_default();
        rooms.retain(|known| known != room);
        rooms.insert(0, room.into());
        rooms.truncate(OPENED);
    }

    /// The room is gone, and so is what was kept for it here.
    fn forget(&mut self, room: &str) {
        self.live.remove(room);
        self.failed.remove(room);
        self.notes.remove(room);
        self.unread.remove(room);
        self.pending.retain(|((known, ..), _)| known != room);
        self.opened.values_mut().for_each(|rooms| rooms.retain(|known| known != room));
    }

    /// False when none of them had to go.
    fn keep_notes(&mut self, room: &str, keep: impl FnMut(&Passed) -> bool) -> bool {
        let Some(notes) = self.notes.get_mut(room) else { return false };
        let before = notes.len();
        notes.retain(keep);
        let fewer = notes.len() < before;
        if notes.is_empty() {
            self.notes.remove(room);
        }
        fewer
    }

    fn take_notes(&mut self, room: &str) -> Vec<String> {
        self.notes.remove(room).unwrap_or_default().into_iter().map(|note| note.text).collect()
    }

    fn put_unread(&mut self, room: &str) {
        let Some(notes) = self.notes.remove(room) else { return };
        let unread = self.unread.entry(room.into()).or_default();
        unread.extend(notes.into_iter().map(|note| RoomMessage {
            id: format!("unread-{}", note.id),
            role: MessageRole::System,
            content: format!("The work stopped before the agents read this message from {}. Send it again if you still need it: {}", note.from, note.text),
            timestamp: now_ms().into(),
            ..Default::default()
        }));
        unread.drain(..unread.len().saturating_sub(UNREAD));
    }
}

/// A `stream` event from another PC: a reply being written there, or its status.
pub(crate) fn read_stream(event: &Value) -> Option<Event> {
    let text = event["text"].as_str()?.to_owned();
    match event["type"].as_str()? {
        "status" => Some(Event::Status { text }),
        "progress" => Some(Event::Progress {
            agent: serde_json::from_value(event["providerId"].clone()).ok()?,
            text,
            at: event["at"].as_f64().unwrap_or_else(now_ms),
            message_id: event["messageId"].as_str().map(str::to_owned),
            phase: serde_json::from_value::<Phase>(event["phase"].clone()).ok(),
        }),
        _ => None,
    }
}

#[cfg(test)]
#[path = "phones_tests.rs"]
pub(crate) mod tests;

#[cfg(test)]
#[path = "phone_app_tests.rs"]
mod phone_app;
