//! Web requests that don't go to an agent: newest versions, another PC's rooms, and downloads the user asked for.

use crate::cancel::Cancel;
use crate::http::{WEB, Web, cause};
use reqwest::header::{ACCEPT, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue, USER_AGENT};
use reqwest::redirect::Policy;
use reqwest::{Client, RequestBuilder};
use serde_json::Value;
use std::io::Write;
use std::path::Path;
use std::time::Duration;

/// A request for JSON.
pub struct Ask<'a> {
    pub url: &'a str,
    /// Sent in a header and never shown.
    pub bearer: Option<&'a str>,
    pub agent: Option<&'a str>,
    /// Sent as JSON. Without one this only reads.
    pub body: Option<&'a Value>,
    pub limit: Duration,
    /// Goes straight to another PC of the user, never through a proxy.
    pub direct: bool,
}

impl<'a> Ask<'a> {
    pub fn get(url: &'a str) -> Self {
        Ask { url, bearer: None, agent: None, body: None, limit: Duration::from_secs(15), direct: false }
    }

    fn build(&self, web: &Web) -> Result<RequestBuilder, String> {
        let client = if self.direct { &web.local } else { &web.client };
        let mut headers = HeaderMap::from_iter([(ACCEPT, HeaderValue::from_static("application/json"))]);
        let mut add = |name: HeaderName, value: String, secret: bool| {
            let mut value = HeaderValue::from_str(&value).map_err(|_| "A header has characters that can't be sent.".to_owned())?;
            value.set_sensitive(secret);
            headers.insert(name, value);
            Ok::<_, String>(())
        };
        if let Some(key) = self.bearer {
            add(reqwest::header::AUTHORIZATION, format!("Bearer {key}"), true)?;
        }
        if let Some(agent) = self.agent {
            add(USER_AGENT, agent.into(), false)?;
        }
        Ok(match self.body {
            Some(body) => client.post(self.url).header(CONTENT_TYPE, "application/json").body(body.to_string()),
            None => client.get(self.url),
        }
        .headers(headers))
    }
}

/// Sends a request and gives back the status and what came with it. Anything but JSON comes back as null.
pub fn fetch(ask: &Ask) -> Result<(u16, Value), String> {
    let web = WEB.as_ref()?;
    let request = ask.build(web)?.timeout(ask.limit);
    web.runtime.block_on(async {
        let response = request.send().await.map_err(|e| cause(&e))?;
        let status = response.status().as_u16();
        let body = response.bytes().await.map_err(|e| cause(&e))?;
        Ok((status, agent_room_core::json::parse(&String::from_utf8_lossy(&body)).unwrap_or(Value::Null)))
    })
}

/// Reads a response that never ends, piece by piece, until it is stopped or says nothing for too long.
/// `hear` gets the status first. It returns false to end it.
pub fn listen(ask: &Ask, silent: Duration, cancel: &Cancel, mut hear: impl FnMut(Piece) -> bool) -> Result<(), String> {
    let web = WEB.as_ref()?;
    let request = ask.build(web)?;
    let work = async {
        let quiet = || "it stopped answering".to_owned();
        let mut response = tokio::time::timeout(ask.limit, request.send()).await.map_err(|_| "it took too long to answer".to_owned())?.map_err(|e| cause(&e))?;
        if !hear(Piece::Status(response.status().as_u16())) {
            return Ok(());
        }
        while let Some(piece) = tokio::time::timeout(silent, response.chunk()).await.map_err(|_| quiet())?.map_err(|e| cause(&e))? {
            if !hear(Piece::Bytes(&piece)) {
                return Ok(());
            }
        }
        Err("it closed the connection".into())
    };
    web.runtime.block_on(async {
        tokio::select! {
            biased;
            () = cancel.cancelled() => Ok(()),
            done = work => done,
        }
    })
}

pub enum Piece<'a> {
    Status(u16),
    Bytes(&'a [u8]),
}

/// Downloads a file the user asked for. Only over https, also after a redirect. Half a file is never left behind.
pub fn download(url: &str, to: &Path, cancel: &Cancel, mut progress: impl FnMut(u64, Option<u64>)) -> Result<(), String> {
    let web = WEB.as_ref()?;
    let part = to.with_extension("part");
    let client = Client::builder().https_only(true).user_agent("AI-Agent-Room").connect_timeout(Duration::from_secs(15)).read_timeout(Duration::from_secs(60)).redirect(Policy::limited(5)).build().map_err(|e| cause(&e))?;
    let work = async {
        let mut response = client.get(url).send().await.map_err(|e| cause(&e))?;
        if !response.status().is_success() {
            return Err(format!("the server answered {}", response.status().as_u16()));
        }
        let total = response.content_length();
        let mut file = std::fs::File::create(&part).map_err(|e| e.to_string())?;
        let mut done = 0;
        while let Some(piece) = response.chunk().await.map_err(|e| cause(&e))? {
            file.write_all(&piece).map_err(|e| e.to_string())?;
            done += piece.len() as u64;
            progress(done, total);
        }
        file.sync_all().map_err(|e| e.to_string())?;
        if total.is_some_and(|total| total != done) { Err("the download was cut off".into()) } else { Ok(()) }
    };
    let done: Result<(), String> = web.runtime.block_on(async {
        tokio::select! {
            biased;
            () = cancel.cancelled() => Err("it was stopped".into()),
            done = work => done,
        }
    });
    let done = done.and_then(|()| std::fs::rename(&part, to).map_err(|e| e.to_string()));
    if done.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    done
}
