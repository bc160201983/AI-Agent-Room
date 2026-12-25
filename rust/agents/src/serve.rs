//! A small web server for the user's own phone and PCs. It reads one request on each connection and answers it with JSON,
//! or keeps the connection open and passes on what happens.

use crate::cancel::Cancel;
use crate::http::WEB;
use flate2::{Compression, write::GzEncoder};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{self, Write as _};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::{Receiver, Sender, channel};
use tokio::task::{JoinHandle, JoinSet, spawn_blocking};
use tokio::time::timeout;

/// The most text a request may bring, and the most its first lines may take.
const MAX_BODY: usize = 64 * 1024;
const MAX_HEAD: usize = 16 * 1024;
/// How long a request may take to arrive, or a piece of an answer to leave.
const PATIENCE: Duration = Duration::from_secs(30);
/// Connections open at the same time. A few devices need a few each.
const MOST: usize = 128;
/// And from one address, so that one device can't take the places of all the others.
const EACH: usize = 40;
/// Answers shorter than this aren't worth packing.
const SMALL: usize = 1024;
/// Pieces that wait for a slow device. One that falls further behind is cut off, and connects again.
const BEHIND: usize = 256;

pub struct Request {
    pub method: String,
    /// The parts of the path, between the slashes.
    pub path: Vec<String>,
    pub query: String,
    pub bearer: Option<String>,
    /// Whether it says it brings JSON.
    pub json: bool,
    /// Whether the answer may be packed.
    pub gzip: bool,
    pub body: Vec<u8>,
}

pub enum Reply {
    Json(u16, Value),
    /// Stays open until the other half is dropped.
    Open(Waiting),
}

/// Writes to a connection that stays open.
#[derive(Clone)]
pub struct Line(Sender<String>);

pub struct Waiting(Receiver<String>);

impl Line {
    pub fn new() -> (Self, Waiting) {
        let (to, from) = channel(BEHIND);
        (Line(to), Waiting(from))
    }

    /// False when nobody is there anymore, or they are too far behind.
    pub fn send(&self, text: String) -> bool {
        self.0.try_send(text).is_ok()
    }
}

pub type Answer = Arc<dyn Fn(Request) -> Reply + Send + Sync>;

/// Listens until it is dropped.
pub struct Server {
    stop: Cancel,
    work: Option<JoinHandle<()>>,
}

impl Server {
    /// Listens on this one address, never on every network.
    pub fn start(address: SocketAddr, answer: Answer) -> io::Result<Self> {
        let web = WEB.as_ref().map_err(|error| io::Error::other(error.clone()))?;
        let listener = web.runtime.block_on(TcpListener::bind(address))?;
        let stop = Cancel::new();
        let work = web.runtime.spawn(accept(listener, answer, stop.clone()));
        Ok(Server { stop, work: Some(work) })
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.cancel();
        // The port is free once this returns.
        if let (Ok(web), Some(work)) = (WEB.as_ref(), self.work.take()) {
            let _ = web.runtime.block_on(work);
        }
    }
}

async fn accept(listener: TcpListener, answer: Answer, stop: Cancel) {
    let mut open = JoinSet::new();
    let callers: Arc<Mutex<HashMap<IpAddr, usize>>> = Arc::default();
    let stopped = stop.cancelled();
    tokio::pin!(stopped);
    loop {
        tokio::select! {
            () = &mut stopped => break,
            Some(_) = open.join_next(), if !open.is_empty() => {}
            found = listener.accept(), if open.len() < MOST => match found {
                Ok((socket, from)) => {
                    if let Some(place) = Place::take(&callers, from.ip()) {
                        let answer = answer.clone();
                        open.spawn(async move {
                            serve(socket, answer).await;
                            drop(place);
                        });
                    }
                }
                // Out of handles for a moment, or the caller left already.
                Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
            },
        }
    }
    drop(listener);
    // What was said last still leaves, such as that a device was removed.
    let _ = timeout(Duration::from_millis(300), async { while open.join_next().await.is_some() {} }).await;
    open.shutdown().await;
}

/// One connection of an address, counted until it closes.
struct Place(Arc<Mutex<HashMap<IpAddr, usize>>>, IpAddr);

impl Place {
    fn take(callers: &Arc<Mutex<HashMap<IpAddr, usize>>>, from: IpAddr) -> Option<Self> {
        let mut all = callers.lock().unwrap_or_else(PoisonError::into_inner);
        let open = all.entry(from).or_default();
        if *open >= EACH {
            return None;
        }
        *open += 1;
        Some(Place(callers.clone(), from))
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(open) = all.get_mut(&self.1) {
            *open -= 1;
            if *open == 0 {
                all.remove(&self.1);
            }
        }
    }
}

/// Why a request can't be read, with the status to answer.
struct Refused(u16, &'static str);

/// An answer as it leaves, and whether it is packed.
enum Ready {
    Whole(u16, (Vec<u8>, bool)),
    Open(Waiting),
}

fn plainly(status: u16, why: &str) -> Ready {
    Ready::Whole(status, (json!({ "error": why }).to_string().into_bytes(), false))
}

/// A long room is mostly text, which packs to a fraction of its size.
fn pack(text: String, wanted: bool) -> (Vec<u8>, bool) {
    if !wanted || text.len() < SMALL {
        return (text.into_bytes(), false);
    }
    let mut to = GzEncoder::new(Vec::new(), Compression::fast());
    match to.write_all(text.as_bytes()).and_then(|()| to.finish()) {
        Ok(packed) => (packed, true),
        Err(_) => (text.into_bytes(), false),
    }
}

/// Whether a list such as `gzip;q=0.8, br` allows gzip.
fn takes_gzip(list: &str) -> bool {
    list.split(',').any(|item| {
        let (name, rest) = item.split_once(';').unwrap_or((item, ""));
        name.trim().eq_ignore_ascii_case("gzip") && rest.trim().strip_prefix("q=").is_none_or(|q| q.trim().parse::<f32>().is_ok_and(|q| q > 0.))
    })
}

async fn serve(mut socket: TcpStream, answer: Answer) {
    let _ = socket.set_nodelay(true);
    let reply = match timeout(PATIENCE, read(&mut socket)).await {
        Ok(Ok(Some(request))) => spawn_blocking(move || {
            let gzip = request.gzip;
            match answer(request) {
                Reply::Json(status, value) => Ready::Whole(status, pack(value.to_string(), gzip)),
                Reply::Open(waiting) => Ready::Open(waiting),
            }
        }).await.unwrap_or_else(|_| plainly(500, "Something went wrong.")),
        Ok(Err(Refused(status, why))) => plainly(status, why),
        Ok(Ok(None)) | Err(_) => return,
    };
    match reply {
        Ready::Whole(status, (body, packed)) => {
            let head = format!("HTTP/1.1 {status} {}\r\nContent-Type: application/json; charset=utf-8\r\nCache-Control: no-store\r\n{}Content-Length: {}\r\nConnection: close\r\n\r\n",
                reason(status), if packed { "Content-Encoding: gzip\r\n" } else { "" }, body.len());
            let sent = timeout(PATIENCE, async {
                socket.write_all(head.as_bytes()).await?;
                socket.write_all(&body).await?;
                socket.shutdown().await
            });
            if !matches!(sent.await, Ok(Ok(()))) {
                return;
            }
            // Closing with something unread would take the answer away again.
            let mut rest = [0; 4096];
            let _ = timeout(Duration::from_secs(1), async { while matches!(socket.read(&mut rest).await, Ok(n) if n > 0) {} }).await;
        }
        Ready::Open(mut waiting) => {
            let (mut from, mut to) = socket.split();
            let write = async {
                to.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n").await?;
                while let Some(text) = waiting.0.recv().await {
                    timeout(PATIENCE, to.write_all(text.as_bytes())).await.map_err(io::Error::other)??;
                }
                to.shutdown().await
            };
            // Nothing more comes from the other side but its end.
            let gone = async {
                let mut rest = [0; 256];
                while matches!(from.read(&mut rest).await, Ok(n) if n > 0) {}
            };
            tokio::select! {
                _ = write => {}
                () = gone => {}
            }
        }
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        202 => "Accepted",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        413 => "Payload Too Large",
        415 => "Unsupported Media Type",
        _ => "Error",
    }
}

/// Reads one request. None when the caller left without asking.
async fn read(socket: &mut TcpStream) -> Result<Option<Request>, Refused> {
    const BROKEN: Refused = Refused(400, "The request could not be read.");
    const LARGE: Refused = Refused(413, "The request is too large.");
    let mut got: Vec<u8> = Vec::with_capacity(1024);
    let mut piece = [0; 4096];
    let end = loop {
        if let Some(at) = got.windows(4).position(|w| w == b"\r\n\r\n") {
            break at + 4;
        }
        if got.len() > MAX_HEAD {
            return Err(LARGE);
        }
        match socket.read(&mut piece).await {
            Ok(0) | Err(_) => return Ok(None),
            Ok(n) => got.extend_from_slice(&piece[..n]),
        }
    };
    let mut headers = [httparse::EMPTY_HEADER; 64];
    let mut head = httparse::Request::new(&mut headers);
    if !matches!(head.parse(&got[..end]), Ok(httparse::Status::Complete(_))) {
        return Err(BROKEN);
    }
    let header = |name: &str| head.headers.iter().find(|h| h.name.eq_ignore_ascii_case(name)).and_then(|h| std::str::from_utf8(h.value).ok()).map(str::trim);
    let (path, query) = head.path.unwrap_or("/").split_once('?').unwrap_or((head.path.unwrap_or("/"), ""));
    let mut request = Request {
        method: head.method.unwrap_or_default().to_owned(),
        path: path.split('/').filter(|part| !part.is_empty()).map(plain).collect(),
        query: query.to_owned(),
        bearer: header("authorization").and_then(|value| value.strip_prefix("Bearer ")).map(|key| key.trim().to_owned()),
        json: header("content-type").is_some_and(|kind| kind.split(';').next().unwrap_or_default().trim().eq_ignore_ascii_case("application/json")),
        gzip: header("accept-encoding").is_some_and(takes_gzip),
        body: Vec::new(),
    };
    let chunked = header("transfer-encoding").is_some_and(|value| value.to_ascii_lowercase().contains("chunked"));
    let length = match header("content-length") {
        Some(text) => text.parse::<usize>().map_err(|_| BROKEN)?,
        None => 0,
    };
    let mut rest = got.split_off(end);
    if chunked {
        // The size of each piece comes before it.
        loop {
            match httparse::parse_chunk_size(&rest) {
                Ok(httparse::Status::Complete((start, size))) => {
                    let size = usize::try_from(size).unwrap_or(usize::MAX);
                    if size > MAX_BODY || request.body.len() + size > MAX_BODY {
                        return Err(LARGE);
                    }
                    if size == 0 {
                        return Ok(Some(request));
                    }
                    if rest.len() >= start + size + 2 {
                        request.body.extend_from_slice(&rest[start..start + size]);
                        rest.drain(..start + size + 2);
                        continue;
                    }
                }
                Ok(httparse::Status::Partial) => {}
                Err(_) => return Err(BROKEN),
            }
            if rest.len() > MAX_BODY + 1024 {
                return Err(LARGE);
            }
            match socket.read(&mut piece).await {
                Ok(0) | Err(_) => return Ok(None),
                Ok(n) => rest.extend_from_slice(&piece[..n]),
            }
        }
    }
    if length > MAX_BODY {
        return Err(LARGE);
    }
    while rest.len() < length {
        match socket.read(&mut piece).await {
            Ok(0) | Err(_) => return Ok(None),
            Ok(n) => rest.extend_from_slice(&piece[..n]),
        }
    }
    rest.truncate(length);
    request.body = rest;
    Ok(Some(request))
}

/// A part of an address as it was before `%20` and the like.
fn plain(part: &str) -> String {
    let bytes = part.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = (bytes[at] == b'%').then(|| bytes.get(at + 1..at + 3)).flatten().and_then(|two| std::str::from_utf8(two).ok()).and_then(|two| u8::from_str_radix(two, 16).ok());
        out.push(hex.unwrap_or(bytes[at]));
        at += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A part of an address, with everything that has a meaning there written as `%20` and the like.
pub fn in_address(part: &str) -> String {
    part.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::net::TcpStream as Plain;


    fn say(address: SocketAddr, pieces: &[&[u8]]) -> String {
        let mut socket = Plain::connect(address).unwrap();
        for piece in pieces {
            socket.write_all(piece).unwrap();
            std::thread::sleep(Duration::from_millis(20));
        }
        let mut text = String::new();
        let _ = socket.read_to_string(&mut text);
        text
    }

    fn free() -> SocketAddr {
        std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap()
    }

    #[test]
    fn reads_requests_whole_or_in_pieces_and_refuses_large_ones() {
        let address = free();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let kept = seen.clone();
        let server = Server::start(address, Arc::new(move |request: Request| {
            kept.lock().unwrap().push((request.method.clone(), request.path.join("|"), request.query.clone(), request.bearer.clone(), request.json, String::from_utf8(request.body).unwrap()));
            Reply::Json(200, json!({ "ok": true }))
        }))
        .unwrap();
        assert!(Server::start(address, Arc::new(|_| Reply::Json(200, Value::Null))).is_err_and(|error| error.kind() == io::ErrorKind::AddrInUse));

        let whole = say(address, &[b"GET /api/a%20b?full=1 HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer key\r\n\r\n"]);
        assert!(whole.starts_with("HTTP/1.1 200 OK\r\n") && whole.ends_with("{\"ok\":true}"), "{whole}");
        say(address, &[b"POST /api HTTP/1.1\r\ncontent-type: Application/JSON; charset=utf-8\r\nContent-Le", b"ngth: 5\r\n\r\nhe", b"llo"]);
        say(address, &[b"POST /api HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2", b"\r\nde\r\n0\r\n\r\n"]);
        assert_eq!(*seen.lock().unwrap(), [
            ("GET".to_owned(), "api|a b".to_owned(), "full=1".to_owned(), Some("key".to_owned()), false, String::new()),
            ("POST".into(), "api".into(), String::new(), None, true, "hello".into()),
            ("POST".into(), "api".into(), String::new(), None, false, "abcde".into()),
        ]);

        assert!(say(address, &[b"POST /api HTTP/1.1\r\nContent-Length: 70000\r\n\r\n"]).starts_with("HTTP/1.1 413"));
        assert!(say(address, &[b"POST /api HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\nfffff\r\n"]).starts_with("HTTP/1.1 413"));
        assert!(say(address, &[b"nonsense\r\n\r\n"]).starts_with("HTTP/1.1 400"));
        assert_eq!(seen.lock().unwrap().len(), 3);
        drop(server);
        assert!(Plain::connect(address).is_err());
        assert!(Server::start(address, Arc::new(|_| Reply::Json(200, Value::Null))).is_ok());
    }

    #[test]
    fn one_address_cannot_take_every_place() {
        let address = free();
        let _server = Server::start(address, Arc::new(|_| Reply::Json(200, json!({})))).unwrap();
        let mut silent: Vec<Plain> = (0..EACH).map(|_| Plain::connect(address).unwrap()).collect();
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(say(address, &[b"GET /api HTTP/1.1\r\n\r\n"]), "");
        // One that closes makes room again.
        drop(silent.pop());
        std::thread::sleep(Duration::from_millis(100));
        assert!(say(address, &[b"GET /api HTTP/1.1\r\n\r\n"]).starts_with("HTTP/1.1 200"));
    }

    #[test]
    fn packs_long_answers_for_those_that_can_unpack_them() {
        let address = free();
        let long = json!({ "text": "word ".repeat(2000) });
        let kept = long.clone();
        let _server = Server::start(address, Arc::new(move |request: Request| Reply::Json(200, if request.path == ["long"] { kept.clone() } else { json!({}) }))).unwrap();
        let ask = |path: &str, list: &str| {
            let mut socket = Plain::connect(address).unwrap();
            write!(socket, "GET /{path} HTTP/1.1\r\nAccept-Encoding: {list}\r\n\r\n").unwrap();
            let mut got = Vec::new();
            socket.read_to_end(&mut got).unwrap();
            let at = got.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
            let head = String::from_utf8(got[..at].to_vec()).unwrap();
            assert!(head.contains(&format!("Content-Length: {}\r\n", got.len() - at)), "{head}");
            (head.contains("Content-Encoding: gzip\r\n"), got[at..].to_vec())
        };
        let (packed, body) = ask("long", "deflate, gzip;q=0.8");
        assert!(packed && body.len() < 1000);
        let mut text = String::new();
        flate2::read::GzDecoder::new(&body[..]).read_to_string(&mut text).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), long);
        for list in ["identity", "gzip;q=0", "br"] {
            assert_eq!(ask("long", list), (false, long.to_string().into_bytes()));
        }
        assert_eq!(ask("short", "gzip"), (false, b"{}".to_vec()));
    }

    #[test]
    fn keeps_a_line_open_until_it_is_dropped() {
        let address = free();
        let line = Arc::new(Mutex::new(None));
        let kept = line.clone();
        let _server = Server::start(address, Arc::new(move |_| {
            let (line, waiting) = Line::new();
            assert!(line.send("first\n".into()));
            *kept.lock().unwrap() = Some(line);
            Reply::Open(waiting)
        }))
        .unwrap();
        let mut socket = Plain::connect(address).unwrap();
        socket.write_all(b"GET / HTTP/1.1\r\n\r\n").unwrap();
        let mut text = Vec::new();
        let mut piece = [0; 256];
        while !text.ends_with(b"first\n") {
            let n = socket.read(&mut piece).unwrap();
            assert!(n > 0);
            text.extend_from_slice(&piece[..n]);
        }
        let open = line.lock().unwrap().take().unwrap();
        assert!(open.send("last\n".into()));
        drop(open);
        let mut rest = String::new();
        socket.read_to_string(&mut rest).unwrap();
        assert_eq!(rest, "last\n");

        // A device that left is noticed.
        let mut socket = Plain::connect(address).unwrap();
        socket.write_all(b"GET / HTTP/1.1\r\n\r\n").unwrap();
        let _ = socket.read(&mut piece).unwrap();
        drop(socket);
        let open = line.lock().unwrap().take().unwrap();
        let started = std::time::Instant::now();
        while open.send("more\n".into()) {
            assert!(started.elapsed() < Duration::from_secs(5), "the line stayed open");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
