//! What a paired phone or PC may ask about GitHub. It all goes through this PC, where the user is signed in.

use super::create::{COPIED, large, too_much};
use super::{Act, First, Hub, NewPull, NewRepo, Which};
use crate::phone_new;
use crate::trouble::{Outcome, Trouble, fail};
use serde_json::{Map, Value, json};

type Answer = Result<Value, (u16, Value)>;

/// A phone shows this many of the files that stay on the PC.
const NAMED: usize = 20;

fn no(status: u16, text: impl Into<String>) -> (u16, Value) {
    (status, json!({ "error": text.into() }))
}

fn told<T: serde::Serialize>(result: Outcome<T>) -> Answer {
    result.map(|value| json!(value)).map_err(|error| no(409, error.to_string()))
}

fn words<'a>(input: &'a Map<String, Value>, name: &str) -> &'a str {
    input.get(name).and_then(Value::as_str).unwrap_or_default()
}

/// The name of a request, with which it is done only once.
fn request(input: &Map<String, Value>) -> Result<&str, (u16, Value)> {
    let request = words(input, "request");
    if (8..=64).contains(&request.len()) { Ok(request) } else { Err(no(400, "The request has no name.")) }
}

/// What would go to GitHub, and how many files that stay here aren't named.
fn first(found: Outcome<First>) -> Answer {
    // A device can't choose what stays on the PC, so it is told where that is possible.
    let found = found.and_then(|first| match too_much(&first) {
        Some(why) => fail(format!("{why} On the PC, the app lets you choose what stays there.")),
        // It waits half an hour at most.
        None if first.bytes > COPIED => fail(format!("This is {}, which takes long to send. Send it from the app on the PC{}.", large(first.bytes), if first.commits == 0 { ", which also lets you choose what stays there" } else { "" })),
        None => Ok(first),
    });
    told(found.map(|mut first| {
        let more = first.left_out.len().saturating_sub(NAMED);
        first.left_out.truncate(NAMED);
        let mut first = json!(first);
        first["more"] = json!(more);
        first
    }))
}

/// Makes a new project. It is private unless the device says otherwise.
fn create(hub: &Hub, room: Option<&str>, input: &Map<String, Value>) -> Answer {
    let new = NewRepo { name: words(input, "name").into(), about: words(input, "about").into(), public: input.get("public").and_then(Value::as_bool).unwrap_or_default(), without: vec![] };
    told(hub.make_once(request(input)?, || hub.create(room, &new).map(|made| json!(made))))
}

/// The requests after `/api/github`. `known` are the folders that rooms use here.
pub(crate) fn route(hub: &Hub, get: bool, parts: &[&str], input: &Map<String, Value>, known: &[String]) -> Answer {
    let words = |name: &str| words(input, name);
    let number = |text: &str| text.parse::<u64>().map_err(|_| no(404, "Not found."));
    match (get, parts) {
        (true, []) => Ok(json!({ "there": hub.there(), "creates": hub.there(), "projects": hub.projects() })),
        (true, ["choices"]) => told(hub.choices()),
        (false, ["follow"]) => told(hub.follow(words("repo"), None)).map(|repo| json!({ "repo": repo })),
        (true, ["first"]) => first(hub.first(None)),
        (false, ["create"]) => create(hub, None, input),
        (_, [owner, name, rest @ ..]) => {
            let repo = &format!("{owner}/{name}");
            match (get, rest) {
                (true, []) => told(hub.page(repo)),
                (true, ["issues", one]) => told(hub.issue(repo, number(one)?)),
                (true, ["pulls", one]) => told(hub.pull(repo, number(one)?)),
                (true, ["pulls", one, "changes"]) => told(hub.changes(repo, number(one)?)),
                (true, ["issues", one, "brief"]) => told(hub.brief(repo, number(one)?)),
                (false, ["find"]) => {
                    let which: Which = input.get("which").and_then(|which| serde_json::from_value(which.clone()).ok()).unwrap_or_default();
                    if words("what") == "pulls" { told(hub.find_pulls(repo, words("words"), which)) } else { told(hub.find_issues(repo, words("words"), which)) }
                }
                (false, ["pulls", one, "wanted"]) => told(hub.wanted(repo, number(one)?, words("text"))).map(|text| json!({ "text": text })),
                (false, ["act"]) => {
                    let act = input.get("act").cloned().and_then(|act| serde_json::from_value::<Act>(act).ok()).ok_or_else(|| no(400, "This PC doesn’t know that. Update AI Agent Room there."))?;
                    let act = allowed(hub, repo, act, known).map_err(|error| no(400, error.to_string()))?;
                    told(hub.act_once(request(input)?, repo, act))
                }
                _ => Err(no(404, "Not found.")),
            }
        }
        _ => Err(no(404, "Not found.")),
    }
}

/// A device can take files off a release but never add one, so it can't make any file of this PC public.
fn allowed(hub: &Hub, repo: &str, act: Act, known: &[String]) -> Outcome<Act> {
    match act {
        Act::KeepRelease { release: Some(mut new) } => {
            let there = hub.page(repo)?.release.map(|release| release.files).unwrap_or_default();
            new.files.retain(|file| there.contains(file));
            Ok(Act::KeepRelease { release: Some(new) })
        }
        Act::Folder { path: Some(path) } => match phone_new::folder(&path, known) {
            Ok(_) => Ok(Act::Folder { path: Some(path) }),
            Err(why) => fail(why),
        },
        other => Ok(other),
    }
}

/// The GitHub part of a room: its project, the pull request that could be made from its work, and the issue it works on.
pub(crate) fn beside(hub: &Hub, room: &str, get: bool, parts: &[&str], input: &Map<String, Value>) -> Answer {
    match (get, parts) {
        (true, []) => told(hub.beside(room)),
        (true, ["pull"]) => told::<NewPull>(hub.pull_for(room)),
        (false, ["issue"]) => told(hub.choose_issue(room, input.get("number").and_then(Value::as_u64))),
        (false, ["connect"]) => match input.get("repo") {
            Some(Value::String(repo)) => told(hub.follow(repo, None).and_then(|repo| hub.connect(room, Some(&repo)).map(|()| json!({ "repo": repo })))),
            Some(Value::Null) => told(hub.connect(room, None)),
            _ => Err(no(400, "Say which project the room is connected to.")),
        },
        (true, ["first"]) => first(hub.first(Some(room))),
        (false, ["create"]) => create(hub, Some(room), input),
        (false, ["send"]) => told(hub.make_once(request(input)?, || hub.send_first(room, &[]).map(|()| json!({})))),
        _ => Err(no(404, "Not found.")),
    }
}

/// Notes the issue that a new workstream from a device works on.
pub(crate) fn link(hub: &Hub, room: &str, input: &Map<String, Value>) -> Result<(), Trouble> {
    let Some(from) = input.get("github") else { return Ok(()) };
    let Some(repo) = from["repo"].as_str().and_then(super::repo_in) else { return Ok(()) };
    hub.link(room, &repo, from["issue"].as_u64())
}
