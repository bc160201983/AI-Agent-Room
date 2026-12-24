//! What the message box suggests while a /command or an @name is being typed. Mirrors `src/composer.ts`.

use agent_room_core::model::{MessageRole, RoomMessage};
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Command,
    Mention,
}

/// The word being typed: what it could be, its text without the sign, and where it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub kind: Kind,
    pub query: String,
    pub start: usize,
    pub end: usize,
}

/// The /command or @mention being typed at the caret. Commands only count at the start of the message.
pub fn token_at(text: &str, caret: usize) -> Option<Token> {
    let (before, after) = text.split_at_checked(caret)?;
    if after.chars().next().is_some_and(|c| !c.is_whitespace()) {
        return None;
    }
    if let Some(name) = before.strip_prefix('/')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
    {
        return Some(Token { kind: Kind::Command, query: name.to_ascii_lowercase(), start: 0, end: caret });
    }
    let start = before.char_indices().rev().find(|(_, c)| c.is_whitespace()).map_or(0, |(at, c)| at + c.len_utf8());
    let name = before[start..].strip_prefix('@').filter(|name| !name.contains('@'))?;
    Some(Token { kind: Kind::Mention, query: name.replace('\\', "/"), start, end: caret })
}

/// The items that match, best first. A lower rank is a better match, and equal ones keep their order.
fn best<T>(items: impl IntoIterator<Item = T>, rank: impl Fn(&T) -> Option<f64>) -> Vec<T> {
    let mut found: Vec<(f64, T)> = items.into_iter().filter_map(|item| Some((rank(&item)?, item))).collect();
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.into_iter().map(|(_, item)| item).collect()
}

/// Commands by their name, or by a word in their name or description.
pub fn match_commands<T>(commands: Vec<T>, query: &str, about: impl Fn(&T) -> (&str, &str)) -> Vec<T> {
    let has_word = |text: &str| text.to_lowercase().split(|c: char| !c.is_ascii_alphanumeric()).any(|word| word.starts_with(query));
    best(commands, |command| {
        let (id, title) = about(command);
        if query.is_empty() || id == query {
            Some(0.0)
        } else if id.starts_with(query) {
            Some(1.0)
        } else {
            (has_word(id) || has_word(title)).then_some(2.0)
        }
    })
}

pub fn match_files(paths: &[String], query: &str) -> Vec<String> {
    const MOST: usize = 8;
    let wanted = query.to_lowercase();
    let mut found = best(paths, |path| {
        let full = path.to_lowercase();
        let name = full.trim_end_matches('/').rsplit('/').next().unwrap_or_default();
        // A shorter path is the better guess between equally good matches.
        let depth = full.chars().count().min(999) as f64 / 1000.0;
        let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
        if wanted.is_empty() {
            Some(0.0)
        } else if name == wanted || stem == wanted {
            Some(depth)
        } else if name.starts_with(&wanted) {
            Some(1.0 + depth)
        } else if name.contains(&wanted) {
            Some(2.0 + depth)
        } else {
            full.contains(&wanted).then_some(3.0 + depth)
        }
    });
    found.truncate(MOST);
    found.into_iter().cloned().collect()
}

/// Earlier messages from this room, newest first and without repeats.
pub fn past_prompts(messages: &[RoomMessage]) -> Vec<&str> {
    let mut seen = HashSet::new();
    messages.iter().rev().filter(|m| m.role == MessageRole::User && !m.content.trim().is_empty()).map(|m| m.content.as_str()).filter(|text| seen.insert(*text)).collect()
}

/// The question in a message that starts with /btw. It goes to the side chat, never behind the main work.
pub fn aside(text: &str) -> Option<&str> {
    let rest = text.trim().strip_prefix("/btw")?;
    (rest.is_empty() || rest.starts_with(char::is_whitespace)).then(|| rest.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_word_being_typed() {
        let at = |text: &str, caret| token_at(text, caret).map(|t| (t.kind, t.query, t.start));
        assert_eq!(at("/Co", 3), Some((Kind::Command, "co".into(), 0)));
        assert_eq!(at("/", 1), Some((Kind::Command, String::new(), 0)));
        assert_eq!(at("a /co", 5), None);
        assert_eq!(at("/a b", 4), None);
        assert_eq!(at("see @src\\a", 10), Some((Kind::Mention, "src/a".into(), 4)));
        assert_eq!(at("é @", 4), Some((Kind::Mention, String::new(), 3)));
        assert_eq!(at("me@here", 7), None);
        // In the middle of a word nothing is suggested, and an odd place is no problem.
        assert_eq!(at("@abc", 2), None);
        assert_eq!(at("é", 1), None);
    }

    #[test]
    fn puts_the_best_match_first() {
        let commands = vec![("compact", "Summarize older messages"), ("costs", "Check spending"), ("council", "Every agent answers"), ("fresh", "Continue in a new room")];
        let names = |query: &str| match_commands(commands.clone(), query, |c| *c).into_iter().map(|c| c.0).collect::<Vec<_>>();
        assert_eq!(names("co"), ["compact", "costs", "council", "fresh"]);
        assert_eq!(names("spend"), ["costs"]);
        assert_eq!(names("").len(), 4);
        assert!(names("zzz").is_empty());
        let paths = ["src/deep/app.ts", "app.ts", "src/apple.ts", "lib/snapper.ts", "app/x.ts", "z.md"].map(String::from);
        assert_eq!(match_files(&paths, "app"), ["app.ts", "src/deep/app.ts", "src/apple.ts", "lib/snapper.ts", "app/x.ts"]);
    }

    #[test]
    fn remembers_earlier_messages() {
        let said = |text: &str, role| RoomMessage { content: text.into(), role, ..Default::default() };
        let messages = [said("a", MessageRole::User), said("b", MessageRole::User), said("x", MessageRole::Assistant), said("a", MessageRole::User), said(" ", MessageRole::User)];
        assert_eq!(past_prompts(&messages), ["a", "b"]);
    }

    #[test]
    fn knows_a_question_for_the_side_chat() {
        assert_eq!([" /btw how far?\nReally ", "/btw", "/btwx", "a /btw b"].map(aside), [Some("how far?\nReally"), Some(""), None, None]);
    }
}
