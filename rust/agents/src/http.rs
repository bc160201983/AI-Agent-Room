//! The web requests behind the API agents. Keys go into headers only, and never into an address or an error.

use crate::cancel::Cancel;
use crate::stream::StreamReader;
use crate::types::{AgentError, Watch};
use reqwest::header::{CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use reqwest::redirect::{Attempt, Policy};
use reqwest::{Client, Response, Url};
use serde_json::{Value, json};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::Duration;
use tokio::runtime::Runtime;

/// The longest silence of a provider, as in the current app.
const SILENT: Duration = Duration::from_secs(300);
/// A model on someone's own PC can take this long to load and to read a long request before its first word.
const PATIENT: Duration = Duration::from_secs(60 * 60);
const CONNECT: Duration = Duration::from_secs(10);
/// Notices that a server went away while nothing arrives from it.
const KEEP_ALIVE: Duration = Duration::from_secs(60);
/// How long a list of models or prices may take.
pub const LOOKUP: Duration = Duration::from_secs(15);

pub(crate) struct Web {
    pub runtime: Runtime,
    pub client: Client,
    /// For programs on this PC, such as Ollama. A company proxy can't reach those.
    pub local: Client,
    patient: [Client; 2],
}

pub(crate) static WEB: LazyLock<Result<Web, String>> = LazyLock::new(|| {
    let build = |silent| {
        // A redirect to another server would take the key with it.
        let same_server = |attempt: Attempt| {
            let before = attempt.previous().last();
            let safe = before.is_some_and(|from| {
                let to = attempt.url();
                from.host_str() == to.host_str() && (to.scheme() == "https" || (from.scheme() == to.scheme() && from.port() == to.port()))
            });
            if safe && attempt.previous().len() < 10 { attempt.follow() } else { attempt.stop() }
        };
        Client::builder().user_agent("agent-client").connect_timeout(CONNECT).read_timeout(silent).tcp_keepalive(KEEP_ALIVE).redirect(Policy::custom(same_server))
    };
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(1).thread_name("agents-web").enable_all().build().map_err(|e| e.to_string())?;
    let pair = |silent| Ok::<_, reqwest::Error>([build(silent).build()?, build(silent).no_proxy().build()?]);
    let ([client, local], patient) = pair(SILENT).and_then(|usual| Ok((usual, pair(PATIENT)?))).map_err(|e| cause(&e))?;
    Ok(Web { runtime, client, local, patient })
});

/// The part of an error that says what went wrong.
pub(crate) fn cause(error: &reqwest::Error) -> String {
    let mut last: &dyn std::error::Error = error;
    while let Some(next) = last.source() {
        last = next;
    }
    if error.is_timeout() { "it took too long to answer".into() } else { last.to_string() }
}

pub struct Call {
    pub url: String,
    pub headers: Vec<(&'static str, String)>,
    /// Sent as JSON. Without one this only reads.
    pub body: Option<Value>,
}

/// How a call is made: its name in errors, what is told meanwhile, what stops it and its longest time.
pub struct Way<'a> {
    pub label: &'a str,
    pub watch: &'a Watch,
    pub cancel: &'a Cancel,
    pub limit: Option<Duration>,
    /// For models that run on someone's own PC.
    pub patient: bool,
    pub partial: &'a Mutex<Partial>,
}

/// What is known of a reply before it is complete.
#[derive(Default)]
pub struct Partial {
    /// The provider has the request, so it counts even when no answer comes.
    pub taken: bool,
    /// The provider's report so far.
    pub usage: Value,
    /// Everything written so far, in characters.
    pub written: usize,
}

impl Way<'_> {
    fn taken(&self) {
        self.partial.lock().unwrap_or_else(PoisonError::into_inner).taken = true;
    }
}

pub fn send(call: &Call, way: &Way) -> Result<Value, AgentError> {
    let web = WEB.as_ref().map_err(|e| AgentError::new(format!("{} could not start: {e}", way.label)))?;
    web.runtime.block_on(async {
        tokio::select! {
            biased;
            () = way.cancel.cancelled() => Err(AgentError::stopped()),
            answer = answer(web, call, way) => answer,
        }
    })
}

fn is_local(url: &Url) -> bool {
    url.host_str().is_some_and(|host| host == "localhost" || host.trim_matches(['[', ']']).parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback()))
}

async fn answer(web: &Web, call: &Call, way: &Way<'_>) -> Result<Value, AgentError> {
    let label = way.label;
    let url = Url::parse(&call.url).map_err(|e| AgentError::new(format!("{label}: the server address is not valid ({e}).")))?;
    let mut headers = HeaderMap::new();
    for (name, value) in &call.headers {
        let mut value = HeaderValue::from_str(value.trim()).map_err(|_| AgentError::new(format!("{label}: the API key has characters that can't be sent. Enter it again.")))?;
        value.set_sensitive(true);
        headers.insert(HeaderName::from_static(name), value);
    }
    let client = match (way.patient, is_local(&url)) {
        (true, local) => &web.patient[usize::from(local)],
        (false, true) => &web.local,
        (false, false) => &web.client,
    };
    let mut request = match &call.body {
        Some(body) => client.post(url).header(CONTENT_TYPE, "application/json").body(body.to_string()),
        None => client.get(url),
    }
    .headers(headers);
    if let Some(limit) = way.limit {
        request = request.timeout(limit);
    }
    let offline = |e: reqwest::Error| {
        // It was sent, but the answer took too long.
        if e.is_timeout() && !e.is_connect() {
            way.taken();
        }
        AgentError { retryable: true, outage: true, ..AgentError::new(format!("{label} network error: {}", cause(&e))) }
    };
    let mut response = request.send().await.map_err(offline)?;
    let status = response.status().as_u16();
    if response.status().is_success() {
        way.taken();
    }
    if response.status().is_success() && way.watch.progress && is_stream(&response) {
        let mut reader = StreamReader::new(way.watch, way.partial);
        let read = async {
            while !reader.done
                && let Some(piece) = response.chunk().await.map_err(|e| cause(&e))?
            {
                reader.write(&piece)?;
            }
            reader.end()
        };
        return read.await.map_err(|e: String| AgentError::retryable(format!("{label} stream error. {e}")));
    }
    let ok = response.status().is_success();
    let raw = String::from_utf8_lossy(&response.bytes().await.map_err(offline)?).into_owned();
    // Anything but an object, such as a web page, isn't an answer.
    let data = agent_room_core::json::parse::<Value>(&raw).ok().filter(Value::is_object).unwrap_or_else(|| json!({ "rawText": raw }));
    if ok {
        return Ok(data);
    }
    let said = [&data["error"]["message"], &data["message"]].into_iter().find_map(|m| m.as_str().filter(|m| !m.is_empty()).map(str::to_owned));
    let detail = said.unwrap_or_else(|| raw.chars().take(300).collect());
    let retryable = matches!(status, 408 | 429 | 500 | 502 | 503 | 504 | 529);
    Err(AgentError {
        retryable,
        status: Some(status),
        // An account without credit doesn't recover by waiting.
        rate_limit: status == 429 && !raw.to_lowercase().contains("insufficient_quota"),
        outage: status >= 500 && retryable,
        ..AgentError::new(format!("{label} HTTP {status}: {detail}"))
    })
}

fn is_stream(response: &Response) -> bool {
    let kind = response.headers().get(CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("");
    kind.contains("event-stream") || kind.contains("ndjson")
}
