//! The command-line agents keep a copy of each conversation themselves. An agent that carries on in its own gets only
//! what is new. It doesn't read everything again, and its provider's cache can serve the rest. The Electron app starts
//! over with every step.

use crate::types::*;
use agent_room_core::model::*;
use agent_room_core::rooms::now_ms;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Nobody goes on with something this old, and the programs delete their copies some day too.
const KEPT_MS: f64 = 7.0 * 24.0 * 3_600_000.0;
/// Conversations with names that start like this last only as long as the app runs.
pub const ONCE: &str = "once/";

/// What a conversation of an agent's program has in it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Known {
    /// The program's own name for it.
    pub(crate) id: String,
    /// The parts of the instructions, and fingerprints of everything said since the app last started a piece of work
    /// with it.
    pub(crate) rules: Vec<Part>,
    pub(crate) turns: Vec<u64>,
    /// How many characters the app and the agent have written there.
    pub size: usize,
    /// Pictures it got.
    pub(crate) images: Vec<PathBuf>,
    /// What the program last reported for all of it.
    pub(crate) total: Option<Value>,
    /// The agent's to-do list there.
    pub(crate) tasks: Vec<(String, PlanStep)>,
    /// When the last request to it began. A file that changed after that may be new to the agent.
    pub at: f64,
    /// The piece of work it was last used for, and whether that came to its end.
    pub run: String,
    pub ended: bool,
    /// A later piece of work that was cut short before its first reply. The program may know some of it.
    pub cut: String,
    /// The room's messages it knows.
    pub seen: Vec<String>,
    /// Grows with each failure in a row that wasn't a limit or a stop.
    pub(crate) trouble: u32,
}

/// The title a part of the instructions stands under, its first words, and a fingerprint of all of it.
type Part = (String, String, u64);

type All = HashMap<String, Known>;

/// The conversations that agents can carry on in, by the app's names for them.
#[derive(Default)]
pub struct Conversations {
    all: Mutex<All>,
    save: Option<Box<dyn Fn(&All) + Send + Sync>>,
}

/// How a request goes on in the agent's own conversation.
#[derive(Clone)]
pub struct Carry {
    pub all: Arc<Conversations>,
    /// The app's name for the conversation. Each agent has its own.
    pub name: String,
    /// The piece of work this request belongs to. Its requests only ever add to each other.
    pub run: String,
    /// The room's messages that this request tells about.
    pub seen: Vec<String>,
    /// What to tell a conversation from an earlier piece of work, which knows the rest, instead of the first `head`
    /// messages. Without it that conversation isn't used again.
    pub instead: Option<Vec<Turn>>,
    pub head: usize,
    /// How long the last of those messages was before words for this request were added to it.
    pub head_size: usize,
    /// A conversation with more characters than this makes way for a new one, if that is a good deal shorter.
    pub most: usize,
}

/// What a conversation still has to be told.
pub(crate) struct Next {
    pub request: Request,
    /// What changed in the instructions since.
    pub rules: String,
}

/// The instructions, cut at each title and after each empty line, with the title that each piece stands under.
fn pieces(text: &str) -> Vec<(&str, &str)> {
    let mut pieces = Vec::new();
    let (mut title, mut from, mut at) = ("", 0, 0);
    for line in text.split_inclusive('\n') {
        let heading = line.starts_with("=== ");
        if at > from && (heading || text[..at].ends_with("\n\n")) {
            pieces.push((title, text[from..at].trim_end()));
            from = at;
        }
        if heading {
            title = line.trim_end();
        }
        at += line.len();
    }
    pieces.push((title, text[from..].trim_end()));
    pieces
}

fn parts(text: &str) -> Vec<Part> {
    pieces(text).into_iter().map(|(title, piece)| (title.to_owned(), piece.lines().next().unwrap_or_default().chars().take(80).collect(), print(piece))).collect()
}

/// What to say when the instructions changed: only the parts that did, or everything when that is most of it.
fn changed_rules(before: &[Part], text: &str) -> String {
    let now = parts(text);
    if now == before {
        return String::new();
    }
    let new: Vec<(&str, &str)> = pieces(text).into_iter().zip(&now).filter(|(_, part)| !before.contains(part)).map(|(piece, _)| piece).collect();
    if new.iter().map(|(_, piece)| piece.len()).sum::<usize>() > text.len() / 2 {
        return format!("[The instructions changed since your last reply. These replace all the earlier ones.]\n\n{text}");
    }
    let mut said = "[Some parts of your instructions changed since your last reply. The rest still applies.]".to_owned();
    let mut under = "";
    for (title, piece) in new {
        if title != under && !piece.starts_with(title) {
            said += &format!("\n\n{title}");
        }
        under = title;
        said += &format!("\n\n{piece}");
    }
    let gone: Vec<String> = before.iter().filter(|(title, first, _)| !now.iter().any(|(t, f, _)| t == title && f == first))
        .map(|(title, first, _)| if first == title || title.is_empty() { format!("- {first}") } else { format!("- {title} {first}") }).collect();
    if !gone.is_empty() {
        said += &format!("\n\n[These parts no longer apply:\n{}]", gone.join("\n"));
    }
    said
}

fn print(of: impl Hash) -> u64 {
    let mut hash = DefaultHasher::new();
    of.hash(&mut hash);
    hash.finish()
}

fn turn_print(turn: &Turn) -> u64 {
    let calls: Vec<String> = turn.tool_calls.iter().map(|call| format!("{} {}", call.name, serde_json::to_string(&call.arguments).unwrap_or_default())).collect();
    print((turn.role as u8, &turn.content, calls, turn.image.as_ref().map(|image| &image.path)))
}

pub(crate) fn size(turns: &[Turn]) -> usize {
    turns.iter().map(|t| t.content.len() + t.tool_calls.iter().map(|c| serde_json::to_string(&c.arguments).map_or(0, |text| text.len())).sum::<usize>()).sum()
}

impl Conversations {
    /// With the ones known from last time. `save` gets all of them after each change.
    pub fn new(mut all: All, save: impl Fn(&All) + Send + Sync + 'static) -> Self {
        let now = now_ms();
        all.retain(|_, known| !known.id.is_empty() && now - known.at < KEPT_MS);
        Conversations { all: Mutex::new(all), save: Some(Box::new(save)) }
    }

    fn all(&self) -> MutexGuard<'_, All> {
        self.all.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change<T>(&self, change: impl FnOnce(&mut All) -> T) -> T {
        let mut all = self.all();
        let result = change(&mut all);
        if let Some(save) = &self.save {
            save(&all.iter().filter(|(name, _)| !name.starts_with(ONCE)).map(|(name, known)| (name.clone(), known.clone())).collect());
        }
        result
    }

    pub fn known(&self, name: &str) -> Option<Known> {
        self.all().get(name).cloned()
    }

    /// The next request to these starts a new conversation.
    pub fn forget(&self, names_start: &str) {
        if self.all().keys().any(|name| name.starts_with(names_start)) {
            self.change(|all| all.retain(|name, _| !name.starts_with(names_start)));
        }
    }

    /// The piece of work is done, and the conversation knows these messages of the room.
    pub fn ended(&self, name: &str, run: &str, seen: Vec<String>) {
        if self.all().get(name).is_some_and(|known| known.run == run) {
            self.change(|all| all.get_mut(name).into_iter().for_each(|known| (known.ended, known.seen) = (true, seen.clone())));
        }
    }

    pub(crate) fn put(&self, name: &str, known: Known) {
        let now = now_ms();
        self.change(|all| {
            all.retain(|_, known| now - known.at < KEPT_MS);
            all.insert(name.to_owned(), known);
        });
    }
}

impl Carry {
    /// What to tell a known conversation. None when it can't be told from what it has.
    pub(crate) fn next(&self, request: &Request, known: &Known, instructions: &str) -> Option<Next> {
        let anew = instructions.len() + size(&request.messages);
        if known.size > self.most && known.size > anew + anew / 4 {
            return None;
        }
        let rules = changed_rules(&known.rules, instructions);
        let messages = if known.run == self.run {
            // Anything but more of the same means that the app changed what was said, so it starts over.
            let old = known.turns.len();
            let goes_on = rules.is_empty() && request.messages.len() > old && request.messages.iter().map(turn_print).zip(&known.turns).all(|(now, before)| now == *before);
            goes_on.then(|| request.messages[old..].to_vec())?
        } else {
            let mut messages = self.instead.clone()?;
            // What was added for this request, such as a message the user just sent.
            let added = self.head.checked_sub(1).and_then(|last| request.messages.get(last)?.content.get(self.head_size..)).unwrap_or_default();
            if !added.trim().is_empty() {
                messages.push(Turn::user(added.trim()));
            }
            messages.extend(request.messages.iter().skip(self.head).cloned());
            messages
        };
        let images = request.images.iter().filter(|image| !known.images.contains(&image.path)).cloned().collect();
        (!messages.is_empty()).then(|| Next { request: Request { messages, images, ..request.clone() }, rules })
    }

    /// The conversation after a reply. `before` is what it knew, if it isn't new.
    pub(crate) fn after(&self, request: &Request, reply: &Reply, before: Option<(Known, &Next)>, instructions: &str, at: f64) -> Known {
        let answer = Turn::reply(reply);
        let mut turns: Vec<u64> = request.messages.iter().map(turn_print).collect();
        turns.push(turn_print(&answer));
        let (old, told, again) = match &before {
            Some((known, next)) => (known.size, &next.request.messages, next.rules.len()),
            None => (0, &request.messages, instructions.len()),
        };
        let size = old + size(told) + size(&[answer]) + again;
        let mut images = before.map(|(known, _)| known.images).unwrap_or_default();
        images.extend(request.images.iter().map(|image| &image.path).filter(|path| !images.contains(path)).cloned().collect::<Vec<_>>());
        Known { rules: parts(instructions), turns, size, images, at, run: self.run.clone(), seen: self.seen.clone(), ..Default::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(turns: &[Turn]) -> Request {
        Request { messages: turns.to_vec(), ..Default::default() }
    }

    fn told(next: Option<Next>) -> Option<(Vec<String>, bool)> {
        next.map(|n| (n.request.messages.into_iter().map(|t| t.content).collect(), !n.rules.is_empty()))
    }

    #[test]
    fn tells_only_what_is_new() {
        let carry = Carry { all: Arc::default(), name: "a".into(), run: "1".into(), seen: vec!["m1".into()], instead: None, head: 1, head_size: 5, most: 1000 };
        let reply = Reply { text: "Reading".into(), tool_calls: vec![ToolCall { id: "c".into(), name: "read_file".into(), ..Default::default() }], ..Default::default() };
        let mut turns = vec![Turn::user("Hello")];
        let known = carry.after(&asked(&turns), &reply, None, "Rules", 1.0);
        assert_eq!((known.size, known.seen.as_slice(), known.ended), (5 + 7 + 2 + 5, &["m1".to_owned()][..], false));
        // Nothing is new yet.
        assert_eq!(told(carry.next(&asked(&turns), &known, "Rules")), None);
        turns.extend([Turn::reply(&reply), Turn::result(&reply.tool_calls[0], "code"), Turn::user("Quick")]);
        assert_eq!(told(carry.next(&asked(&turns), &known, "Rules")), Some((vec!["code".into(), "Quick".into()], false)));
        // Something else than what was said starts over, and so do other instructions in the middle of the work.
        assert_eq!(told(carry.next(&asked(&turns), &known, "New rules")), None);
        let mut other = turns.clone();
        other[1].content = "Not what it said".into();
        assert_eq!(told(carry.next(&asked(&other), &known, "Rules")), None);

        // Later work tells only what the conversation doesn't know, with what was added to it for this request.
        let later = Carry { run: "2".into(), instead: Some(vec![Turn::user("Go on")]), ..carry.clone() };
        let more = [Turn::user("Hello\n\nLast step"), Turn::user("Quick")];
        assert_eq!(told(later.next(&asked(&more), &known, "New rules")), Some((vec!["Go on".into(), "Last step".into(), "Quick".into()], true)));
        assert_eq!(told(Carry { instead: None, ..later.clone() }.next(&asked(&more), &known, "Rules")), None);

        // One that has become long makes way, but only when a new one is shorter.
        let long = Known { size: 2000, ..known };
        assert_eq!(told(later.next(&asked(&more), &long, "Rules")), None);
        assert!(told(later.next(&asked(&[Turn::user("Hello"), Turn::user("x".repeat(1900))]), &long, "Rules")).is_some());
    }

    #[test]
    fn tells_which_instructions_changed() {
        let old = "You are Claude.\n=== MEMORY ===\nGoal: Ship\n\nBrief one\n=== WAITING ===\n- a.txt\n=== RULES ===\n1. Read first, and look at the related code and its tests before anything else.\n2. Be brief, and never say that something works when it was not checked.\n\nFiles\na.txt";
        let known = parts(old);
        assert_eq!(changed_rules(&known, old), "");
        let new = old.replace("Brief one", "Brief two").replace("Files\na.txt", "Files\na.txt\nb.txt");
        assert_eq!(changed_rules(&known, &new), "[Some parts of your instructions changed since your last reply. The rest still applies.]\n\n=== MEMORY ===\n\nBrief two\n\n=== RULES ===\n\nFiles\na.txt\nb.txt\n\n[These parts no longer apply:\n- === MEMORY === Brief one]");
        let new = old.replace("=== WAITING ===\n- a.txt\n", "").replace("Goal: Ship", "Goal: Rest");
        assert_eq!(changed_rules(&known, &new), "[Some parts of your instructions changed since your last reply. The rest still applies.]\n\n=== MEMORY ===\nGoal: Rest\n\n[These parts no longer apply:\n- === WAITING ===]");
        assert_eq!(changed_rules(&known, "Other rules"), "[The instructions changed since your last reply. These replace all the earlier ones.]\n\nOther rules");
        assert!(changed_rules(&[], old).ends_with(old));
    }

    #[test]
    fn remembers_until_it_is_too_old() {
        let saved: Arc<Mutex<All>> = Arc::default();
        let into = saved.clone();
        let old = |at: f64| Known { id: "x".into(), at, run: "1".into(), ..Default::default() };
        let all = Conversations::new([("room/a".to_owned(), old(now_ms())), ("room/b".into(), old(now_ms() - KEPT_MS - 1.0))].into(), move |all| *into.lock().unwrap() = all.clone());
        assert!(all.known("room/a").is_some() && all.known("room/b").is_none());
        all.put(&format!("{ONCE}1"), old(now_ms()));
        all.ended("room/a", "2", vec!["m".into()]);
        assert!(!all.known("room/a").unwrap().ended);
        all.ended("room/a", "1", vec!["m".into()]);
        assert!(saved.lock().unwrap()["room/a"].ended && saved.lock().unwrap().len() == 1 && all.known("once/1").is_some());
        // It comes back as it was after a restart.
        let text = serde_json::to_string(&*saved.lock().unwrap()).unwrap();
        assert_eq!(serde_json::from_str::<All>(&text).unwrap()["room/a"], all.known("room/a").unwrap());
        all.forget("room/");
        assert!(all.known("room/a").is_none() && saved.lock().unwrap().is_empty());
    }
}
