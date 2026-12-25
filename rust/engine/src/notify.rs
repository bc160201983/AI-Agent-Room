//! What happened while the user looked elsewhere. Kept across restarts. Mirrors `electron/services/notificationCenter.ts`.

use crate::events::{Event, News};
use agent_room_core::catalog::short_label;
use agent_room_core::model::*;
use agent_room_core::rooms::now_ms;
use agent_room_core::store::Store;
use regex::Regex;
use std::collections::HashSet;
use std::sync::LazyLock;
use uuid::Uuid;

const FILE: &str = "notifications.json";
const LIMIT: usize = 200;
/// Marks an alert about what an agent used. It has no kind of its own, because the Electron app reads the same file and
/// stops at a kind it doesn't know.
const USAGE: &str = "usage";
/// Marks an alert about a project on GitHub, for the same reason. It holds what the alert is about.
const GITHUB: &str = "github";

fn excerpt(text: &str, size: usize) -> String {
    static CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)```.*?```").expect("a valid pattern"));
    let plain = CODE.replace_all(text, " ").replace(['`', '*', '_', '#', '>', '|', '[', ']'], "");
    let plain = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    if plain.chars().count() <= size {
        return plain;
    }
    let short: String = plain.chars().take(size - 1).collect();
    format!("{}…", short.trim_end())
}

#[derive(Default)]
pub struct Alerts {
    pub items: Vec<AppNotification>,
    /// Rooms whose run just failed, so the end of the same run doesn't also say it finished.
    failed: HashSet<String>,
}

fn alert(kind: NotificationKind, title: String, body: String) -> AppNotification {
    AppNotification { kind, title, body, ..Default::default() }
}

impl Alerts {
    pub fn load(store: &Store) -> Self {
        let saved = std::fs::read(store.folder().join(FILE)).ok().and_then(|text| serde_json::from_slice::<Vec<serde_json::Value>>(&text).ok()).unwrap_or_default();
        let whole = |item: &AppNotification| !item.id.is_empty() && !item.title.is_empty();
        Alerts { items: saved.into_iter().filter_map(|item| serde_json::from_value(item).ok()).filter(whole).take(LIMIT).collect(), ..Default::default() }
    }

    pub fn save(items: &[AppNotification], store: &Store) {
        // Alerts are a convenience. Failing to keep one must not stop the work.
        let _ = store.write_json(FILE, &items);
    }

    pub fn unread(&self) -> usize {
        self.items.iter().filter(|item| !item.read).count()
    }

    /// Makes an alert of something that happened in a room. `seen` says that the user is looking at it.
    pub fn observe(&mut self, room_id: &str, event: &Event, room: Option<&Room>, seen: bool) -> Option<AppNotification> {
        let made = match event {
            Event::CommandRequested(request) if !seen => {
                let place = room.map(|room| format!("{}: ", room.name)).unwrap_or_default();
                let made = alert(NotificationKind::Approval, format!("{} wants to run a command", short_label(&request.provider_id)), place + &excerpt(&request.command, 120));
                AppNotification { provider_id: Some(request.provider_id.clone()), ..made }
            }
            Event::Failed { error } => {
                self.failed.insert(room_id.to_owned());
                if seen {
                    return None;
                }
                alert(NotificationKind::Failed, format!("{} stopped with an error", room.map_or("A room", |room| &room.name)), excerpt(error, 160))
            }
            Event::RunEnded { stopped } => {
                let failed = self.failed.remove(room_id);
                let room = room.filter(|_| !failed && !stopped && !seen)?;
                let last = room.messages.iter().rev().find(|m| m.role == MessageRole::Assistant && !m.content.trim().is_empty());
                let agent = last.and_then(|m| m.provider_id.clone());
                let title = if room.workstream.is_none() {
                    format!("{} replied in {}", agent.as_ref().map_or("The agents", short_label), room.name)
                } else if !room.tasks().is_empty() && room.tasks().iter().all(|task| task.status == TaskStatus::Done) {
                    format!("{} is done", room.name)
                } else {
                    format!("{} needs you", room.name)
                };
                AppNotification { provider_id: agent, ..alert(NotificationKind::Finished, title, last.map(|m| excerpt(&m.content, 160)).unwrap_or_default()) }
            }
            // It is about the agent, not about the room where the last request happened to come from.
            Event::UsageAlert(told) => {
                let mut made = AppNotification { provider_id: Some(told.agent.clone()), ..alert(NotificationKind::Update, told.title.clone(), told.body.clone()) };
                made.extra.insert(USAGE.into(), true.into());
                return Some(made);
            }
            Event::GitHubNews(news) => {
                let body = excerpt(&news.body, 160);
                // The number of an issue keeps its sign, which is otherwise the start of a heading.
                let numbered = news.body.starts_with('#') && body.starts_with(|first: char| first.is_ascii_digit());
                let mut made = alert(NotificationKind::Update, news.title.clone(), if numbered { format!("#{body}") } else { body });
                made.extra.insert(GITHUB.into(), serde_json::json!(news));
                return Some(made);
            }
            _ => return None,
        };
        Some(AppNotification { room_id: Some(room_id.to_owned()), ..made })
    }

    /// Keeps an alert, unless the user doesn't want this kind.
    pub fn add(&mut self, item: AppNotification, wanted: &NotificationSettings) -> Option<AppNotification> {
        // The user turns warnings about usage on and off beside the limits.
        if !wanted.enabled || (wanted.kinds.get(&item.kind) == Some(&false) && !about_usage(&item)) {
            return None;
        }
        let item = AppNotification { id: Uuid::new_v4().to_string(), created_at: now_ms().into(), read: false, ..item };
        self.items.insert(0, item.clone());
        self.items.truncate(LIMIT);
        Some(item)
    }
}

/// Whether an alert is about the limits of an agent.
pub fn about_usage(item: &AppNotification) -> bool {
    item.extra.get(USAGE).is_some_and(|mark| *mark == true)
}

/// What an alert about GitHub is about.
pub fn about_github(item: &AppNotification) -> Option<News> {
    serde_json::from_value(item.extra.get(GITHUB)?.clone()).ok()
}

/// An alert about a new version, of this app or of an agent's program.
pub fn about_update(title: String, body: String, agent: Option<ProviderId>) -> AppNotification {
    AppNotification { provider_id: agent, ..alert(NotificationKind::Update, title, body) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_room_core::catalog::default_settings;
    use agent_room_core::rooms::Access;

    #[test]
    fn tells_what_was_missed_and_nothing_else() {
        let reply = RoomMessage { role: MessageRole::Assistant, content: "Fixed `cart.js`.\n```js\nlong code\n```\n**Done.**".into(), provider_id: Some(ProviderId::Claude), ..Default::default() };
        let mut room = Room { id: "r".into(), name: "Shop".into(), messages: vec![reply], ..Default::default() };
        let mut alerts = Alerts::default();
        let ended = |stopped| Event::RunEnded { stopped };
        let made = alerts.observe("r", &ended(false), Some(&room), false).unwrap();
        assert_eq!((made.title.as_str(), made.body.as_str(), made.room_id.as_deref()), ("Claude replied in Shop", "Fixed cart.js. Done.", Some("r")));
        assert!(alerts.observe("r", &ended(false), Some(&room), true).is_none() && alerts.observe("r", &ended(true), Some(&room), false).is_none());
        // A failure is told once, not again when the same run ends.
        assert_eq!(alerts.observe("r", &Event::Failed { error: "No credit".into() }, Some(&room), false).unwrap().title, "Shop stopped with an error");
        assert!(alerts.observe("r", &ended(false), Some(&room), false).is_none());
        room.workstream = Some(Workstream { tasks: vec![WorkstreamTask { status: TaskStatus::Done, ..Default::default() }], ..Default::default() });
        assert_eq!(alerts.observe("r", &ended(false), Some(&room), false).unwrap().title, "Shop is done");
        assert_eq!(excerpt(&"word ".repeat(60), 20), "word word word word…");
    }

    #[test]
    fn a_warning_about_usage_shows_in_any_room_and_stays_known_as_one() {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::open(folder.path(), Access::ReadWrite);
        let mut wanted = default_settings().notifications;
        wanted.kinds.insert(NotificationKind::Update, false);
        let event = Event::UsageAlert(crate::UsageAlert { agent: ProviderId::Claude, title: "Claude has used 80% of its 5-hour limit".into(), body: "It resets at 15:00.".into() });
        let mut alerts = Alerts::default();
        let made = alerts.observe("r", &event, None, true).unwrap();
        assert!(made.room_id.is_none() && alerts.add(made, &wanted).is_some());
        Alerts::save(&alerts.items, &store);
        let again = Alerts::load(&store);
        assert!(about_usage(&again.items[0]) && again.items[0].kind == NotificationKind::Update && again.items[0].provider_id == Some(ProviderId::Claude));
    }

    #[test]
    fn keeps_what_the_user_wants_and_reads_it_again() {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::open(folder.path(), Access::ReadWrite);
        let mut wanted = default_settings().notifications;
        let mut alerts = Alerts::default();
        for n in 0..LIMIT + 5 {
            alerts.add(about_update(format!("Version {n}"), String::new(), None), &wanted).unwrap();
        }
        wanted.kinds.insert(NotificationKind::Update, false);
        assert!(alerts.add(about_update("No".into(), String::new(), None), &wanted).is_none());
        Alerts::save(&alerts.items, &store);
        let again = Alerts::load(&store);
        assert_eq!((again.items.len(), again.items[0].title.as_str(), again.unread()), (LIMIT, "Version 204", LIMIT));
        std::fs::write(folder.path().join(FILE), r#"[{"id":"a","title":"Kept","kind":"update"},{"id":7},"x"]"#).unwrap();
        assert_eq!(Alerts::load(&store).items.len(), 1);
    }
}
