//! Adds up the app's record of requests for the Costs panel, and puts the sums into words.

use crate::format::{about_usd, grouped, usd};
use agent_room_core::catalog::short_label;
use agent_room_core::ledger::{Audit, Book, Compaction, Ended, Entry, Money, Purpose, Sum, Totals, group, plain_model};
use agent_room_core::model::{ConnectionMode, ProviderId};
use agent_room_core::usage::Count;
use chrono::{Local, TimeZone};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

const DAY: f64 = 86_400_000.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Span {
    #[default]
    Ever,
    /// Since the app was opened.
    Session,
    Today,
    Week,
    Month,
}

impl Span {
    pub const ALL: [(Span, &'static str); 5] = [(Span::Ever, "All time"), (Span::Session, "This session"), (Span::Today, "Today"), (Span::Week, "Last 7 days"), (Span::Month, "Last 30 days")];
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum By {
    #[default]
    Agent,
    Model,
    Work,
    Task,
    Room,
    Workstream,
    Session,
    Request,
}

impl By {
    pub const ALL: [(By, &'static str); 8] = [(By::Agent, "By agent"), (By::Model, "By model"), (By::Work, "By kind of work"), (By::Task, "By task"), (By::Room, "By room"), (By::Workstream, "By workstream"), (By::Session, "By session"), (By::Request, "Each request")];
}

/// What the panel shows figures of.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Question {
    /// One room, or all of them.
    pub room: Option<String>,
    pub span: Span,
    pub by: By,
}

/// Requests that belong together.
pub struct Group {
    /// The ID, name or label they share.
    pub key: String,
    pub agent: Option<ProviderId>,
    pub totals: Totals,
    /// When the first of them started and the last one ended.
    pub from: f64,
    pub to: f64,
}

/// One time a conversation was made shorter, and what the requests for its summary used.
pub struct Shortened {
    pub made: Arc<Compaction>,
    pub used: Option<Totals>,
}

type ById<'a> = HashMap<&'a str, &'a Arc<Entry>>;

pub fn by_id(book: &Book) -> ById<'_> {
    book.entries.iter().map(|e| (e.id.as_str(), e)).collect()
}

impl Shortened {
    pub fn of(made: &Arc<Compaction>, by_id: &ById) -> Self {
        // An agent's own program does it inside a turn, so its cost can't be told apart.
        let ours = made.requests.iter().filter_map(|id| by_id.get(id.as_str()).copied()).filter(|e| e.purpose == Purpose::Summary);
        Shortened { made: made.clone(), used: Some(Totals::of(ours)).filter(|t| t.requests > 0) }
    }
}

#[derive(Default)]
pub struct Figures {
    pub total: Totals,
    pub groups: Vec<Group>,
    /// Every request, the newest first. Only filled when that is what was asked for.
    pub requests: Vec<Arc<Entry>>,
    /// Work that only kept the other work going. A retry of a review counts in both rows.
    pub extra: Vec<(&'static str, Totals)>,
    /// All of that together, each request once.
    pub overhead: Totals,
    /// The newest first.
    pub shortened: Vec<Shortened>,
    pub audit: Audit,
    pub damaged: usize,
    pub problem: Option<String>,
}

fn midnight(now: f64) -> f64 {
    let day = Local.timestamp_millis_opt(now as i64).single().and_then(|at| at.date_naive().and_hms_opt(0, 0, 0)).and_then(|at| Local.from_local_datetime(&at).earliest());
    day.map_or(now - DAY, |at| at.timestamp_millis() as f64)
}

impl Figures {
    pub fn of(book: &Book, session: &str, question: &Question, now: f64) -> Self {
        let since = match question.span {
            Span::Ever | Span::Session => 0.0,
            Span::Today => midnight(now),
            Span::Week => now - 7.0 * DAY,
            Span::Month => now - 30.0 * DAY,
        };
        let asked = |room: &str, in_session: &str, at: f64| question.room.as_ref().is_none_or(|r| r == room) && at >= since && (question.span != Span::Session || in_session == session);
        let entries: Vec<Arc<Entry>> = book.entries.iter().filter(|e| asked(&e.room, &e.session, e.at)).cloned().collect();

        let key = |e: &Entry| match question.by {
            By::Agent => Some(e.agent.to_string()),
            By::Model => Some(plain_model(&e.model).to_owned()),
            By::Work => Some(e.purpose.label().to_owned()),
            By::Task => e.task.clone(),
            By::Room => Some(e.room.clone()),
            By::Workstream => e.workstream.then(|| e.room.clone()),
            By::Session => Some(e.session.clone()),
            By::Request => None,
        };
        // The same model name can belong to two agents, such as "default".
        let shared = |e: &Entry| Some((key(e)?, matches!(question.by, By::Agent | By::Model).then(|| e.agent.clone())));
        let mut spans: HashMap<_, (f64, f64)> = HashMap::new();
        for entry in &entries {
            if let Some(key) = shared(entry) {
                let span = spans.entry(key).or_insert((f64::MAX, 0.0));
                *span = (span.0.min(entry.at - entry.ms), span.1.max(entry.at));
            }
        }
        let mut groups: Vec<Group> = group(&entries, shared).into_iter().map(|(name, totals)| {
            let (from, to) = spans[&name];
            Group { key: name.0, agent: name.1, totals, from, to }
        }).collect();
        if question.by == By::Session {
            groups.sort_by(|a, b| b.from.total_cmp(&a.from));
        }

        let some = |wanted: &dyn Fn(&Entry) -> bool| Totals::of(entries.iter().filter(|e| wanted(e)));
        let of = |purposes: &'static [Purpose]| some(&|e| purposes.contains(&e.purpose));
        let extra = vec![
            ("Orchestration", of(&[Purpose::Orchestrator])),
            ("Planning and judging", of(&[Purpose::Plan, Purpose::Judge])),
            ("Reviews", of(&[Purpose::Review])),
            ("Summaries for compaction", of(&[Purpose::Summary])),
            ("Retries", some(&Entry::retry)),
            ("Failed requests", some(&|e| e.ended == Ended::Failed)),
            ("Stopped or cut off", some(&|e| matches!(e.ended, Ended::Stopped | Ended::CutOff))),
        ];
        let overhead = some(&|e| e.purpose.overhead() || e.retry() || e.ended != Ended::Answered);

        let by_id = by_id(book);
        let shortened = book.compactions.iter().rev().filter(|m| asked(&m.room, &m.session, m.at)).map(|made| Shortened::of(made, &by_id)).collect();
        Figures {
            total: Totals::of(&entries),
            groups,
            extra: extra.into_iter().filter(|(_, totals)| totals.requests > 0).collect(),
            overhead,
            shortened,
            audit: Audit::of(&entries),
            requests: if question.by == By::Request { entries.into_iter().rev().collect() } else { vec![] },
            damaged: book.damaged,
            problem: book.problem.clone(),
        }
    }
}

/// The running sums that other parts of the window show: what each message, task and room used.
#[derive(Default)]
pub struct Sums {
    pub messages: HashMap<String, Totals>,
    pub tasks: HashMap<String, Totals>,
    pub rooms: HashMap<String, Totals>,
    /// Summaries, by the line in the conversation that shows each of them.
    pub shortened: HashMap<String, Shortened>,
}

impl Sums {
    pub fn of(book: &Book) -> Self {
        let mut sums = Sums::default();
        book.entries.iter().for_each(|entry| sums.add(entry));
        let by_id = by_id(book);
        for made in book.compactions.iter().filter(|m| m.message.is_some()) {
            sums.shorten(Shortened::of(made, &by_id));
        }
        sums
    }

    pub fn shorten(&mut self, one: Shortened) {
        if let Some(message) = one.made.message.clone() {
            self.shortened.insert(message, one);
        }
    }

    pub fn add(&mut self, entry: &Entry) {
        for (sums, id) in [(&mut self.messages, entry.message.as_ref()), (&mut self.tasks, entry.task.as_ref()), (&mut self.rooms, Some(&entry.room))] {
            if let Some(id) = id {
                sums.entry(id.clone()).or_default().add(entry);
            }
        }
    }
}

/// Rooms that the record knows but the window doesn't show, such as archived ones.
pub fn strangers(groups: &[Group], known: &HashSet<String>) -> Vec<String> {
    groups.iter().map(|g| g.key.clone()).filter(|id| !known.contains(id)).collect()
}

/// What was really paid, or is due at list prices. Plans aren't in it.
pub fn paid(totals: &Totals) -> Option<f64> {
    let (charged, billed) = (totals.charged(), totals.billed());
    (charged.is_some() || billed.is_some()).then(|| charged.unwrap_or(0.0) + billed.unwrap_or(0.0))
}

/// What work on plans would have cost, such as "about $0.50". Only what an agent reported itself has no "about".
pub fn worth(totals: &Totals) -> Option<String> {
    totals.worth().map(|v| if totals.usd.contains_key(&Money::WorthAbout) { about_usd(v) } else { usd(v) })
}

/// The amounts of a row: what was paid, and what work on plans would have cost. The two are never added up.
pub fn amounts(totals: &Totals) -> (Option<String>, Option<String>) {
    let none = || if totals.unpriced() > 0 { "No price" } else if totals.paid.contains_key(&Money::Free) { "Free" } else { "$0" };
    // Only what a provider reported is exact.
    let amount = if totals.billed().is_some() { about_usd } else { usd };
    let (paid, worth) = (paid(totals).map(amount), worth(totals).map(|v| format!("worth {v}")));
    if paid.is_none() && worth.is_none() { (Some(none().into()), None) } else { (paid, worth) }
}

/// A number of tokens in a few characters.
pub fn short(tokens: u64) -> String {
    match tokens {
        0..1000 => tokens.to_string(),
        1000..10_000 => format!("{:.1}K", (tokens / 100) as f64 / 10.0),
        10_000..1_000_000 => format!("{}K", tokens / 1000),
        1_000_000..100_000_000 => format!("{:.1}M", (tokens / 100_000) as f64 / 10.0),
        _ => format!("{}M", tokens / 1_000_000),
    }
}

/// Tokens of one kind, with what isn't sure about them. Nobody knowing is not the same as zero.
pub fn said(sum: &Sum) -> (String, Option<String>) {
    let all = sum.reported + sum.estimated + sum.missing;
    let Some(tokens) = sum.known() else { return ("Not reported".into(), None) };
    let mut notes = Vec::new();
    if sum.about > 0 {
        notes.push(if sum.reported == 0 { "Estimated from the size of the text".to_owned() } else { format!("{} of it estimated from the size of the text", grouped(sum.about as f64)) });
    }
    if sum.missing > 0 {
        notes.push(format!("Not reported by {} of {} requests", grouped(sum.missing as f64), grouped(all as f64)));
    }
    let number = grouped(tokens as f64);
    (if sum.about > 0 { format!("About {number}") } else { number }, (!notes.is_empty()).then(|| notes.join(". ") + "."))
}

/// One count of one request.
pub fn told(count: Count) -> String {
    match count {
        Count::Missing => "Not reported".into(),
        Count::About(n) => format!("About {}", grouped(n as f64)),
        Count::Exact(n) => grouped(n as f64),
    }
}

/// A row of figures under a name: how many requests and what they read and wrote.
pub fn summary(totals: &Totals) -> String {
    let tokens = |sum: &Sum| sum.known().map(|n| format!("{}{}", if sum.about > 0 { "~" } else { "" }, short(n)));
    let used = match (tokens(&totals.input), tokens(&totals.output)) {
        (None, None) => "tokens not reported".into(),
        (input, output) => format!("{} in, {} out", input.unwrap_or_else(|| "?".into()), output.unwrap_or_else(|| "?".into())),
    };
    let hit = totals.cache_hit().map(|share| format!(", {}% cached", percent(share))).unwrap_or_default();
    format!("{} {}, {used}{hit}", grouped(totals.requests as f64), if totals.requests == 1 { "request" } else { "requests" })
}

/// A share as a whole percentage. Almost everything is not everything, and almost nothing is not nothing.
pub fn percent(share: f64) -> u64 {
    let whole = (share * 100.0).round() as u64;
    if share < 1.0 && whole == 100 { 99 } else if share > 0.0 && whole == 0 { 1 } else { whole }
}

/// The money of one request in words, with where the amount comes from.
pub fn priced(entry: &Entry) -> (String, &'static str) {
    let (amount, about) = (entry.usd.map(usd).unwrap_or_default(), entry.usd.map(about_usd).unwrap_or_default());
    match entry.money {
        Money::Charged => (amount, "Charged. The provider reported this amount."),
        Money::Billed if entry.unlisted => (about, "Charged at an amount the provider doesn’t report. This model has no listed price, so a high one was assumed."),
        Money::Billed => (about, "Charged at an amount the provider doesn’t report. Worked out from its list price."),
        Money::Worth => (format!("worth {amount}"), "Not charged: your plan covers it. The agent says this is what its API would cost."),
        Money::WorthAbout => (format!("worth {about}"), "Not charged: your plan covers it. Worked out from the API’s list price."),
        Money::Free => ("Free".into(), "It ran on your own PC."),
        Money::Unknown if entry.mode == ConnectionMode::Cli => ("No price".into(), "Not charged: your plan covers it. What an API would cost isn’t known, because the agent didn’t say which model it used or how many tokens."),
        Money::Unknown => ("No price".into(), "It isn’t known what this cost."),
    }
}

/// How a request ended, when it didn't simply bring an answer.
pub fn ended(entry: &Entry) -> Option<&'static str> {
    match entry.ended {
        Ended::Answered => None,
        Ended::Failed => Some("Failed"),
        Ended::Stopped => Some("Stopped"),
        Ended::CutOff => Some("Cut off"),
    }
}

/// The model of a request, or that it isn't known.
pub fn model(name: &str, agent: &ProviderId) -> String {
    match name {
        "" | "default" => format!("{}’s own choice", short_label(agent)),
        name => name.to_owned(),
    }
}

/// How the app's figures compare with what the providers reported.
pub fn checked(audit: &Audit) -> String {
    let requests = |n: u64| format!("{} {}", grouped(n as f64), if n == 1 { "request" } else { "requests" });
    let mut parts = Vec::new();
    if audit.matches > 0 {
        parts.push(format!("{} match the total in the provider’s own report.", requests(audit.matches)));
    }
    if !audit.differs.is_empty() {
        parts.push(format!("{} differ from it.", requests(audit.differs.len() as u64)));
    }
    if audit.no_total > 0 {
        parts.push(format!("{} came with a report that has no total to compare with.", requests(audit.no_total)));
    }
    if audit.no_report > 0 {
        parts.push(format!("{} came without a report.", requests(audit.no_report)));
    }
    parts.join(" ")
}

/// A number of tokens as it is typed: 2000000, 2,000,000, 500k or 2M.
pub fn typed(text: &str) -> f64 {
    let text = text.trim().to_lowercase().replace([',', ' ', '_'], "");
    let (number, times) = match text.char_indices().last() {
        Some((at, 'k')) => (&text[..at], 1e3),
        Some((at, 'm')) => (&text[..at], 1e6),
        _ => (text.as_str(), 1.0),
    };
    number.parse::<f64>().ok().filter(|n| n.is_finite() && *n > 0.0).map_or(0.0, |n| (n * times).round())
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_room_core::ledger::Way;
    use agent_room_core::usage::Usage;
    use std::prelude::v1::test;

    fn entry(id: &str, room: &str, at: f64, input: u64, change: impl FnOnce(&mut Entry)) -> Arc<Entry> {
        let mut entry = Entry { id: id.into(), room: room.into(), at, ms: 1000.0, session: "now".into(), model: "default".into(), agent: ProviderId::Claude, mode: ConnectionMode::Cli, attempt: 1, usage: Usage { input: Count::Exact(input), output: Count::Exact(10), ..Default::default() }, ..Default::default() };
        change(&mut entry);
        entry.into()
    }

    #[test]
    fn adds_up_only_what_was_asked_for() {
        let now = 1_766_664_000_000.0;
        let book = Book {
            entries: vec![
                entry("1", "a", now - 40.0 * DAY, 100, |e| { e.session = "old".into(); e.money = Money::Billed; e.usd = Some(1.0); }),
                entry("2", "a", now - 1000.0, 1000, |e| { e.task = Some("t".into()); e.workstream = true; e.money = Money::Worth; e.usd = Some(0.5); }),
                entry("3", "b", now, 10, |e| { e.agent = ProviderId::ChatGpt; e.purpose = Purpose::Review; e.attempt = 2; e.ended = Ended::Failed; }),
                entry("4", "a", now, 20, |e| { e.purpose = Purpose::Summary; e.usage.input = Count::Missing; }),
            ],
            compactions: vec![Compaction { room: "a".into(), session: "now".into(), at: now, requests: vec!["4".into()], ..Default::default() }.into(), Compaction { room: "a".into(), at: now, way: Way::Own, requests: vec!["2".into()], ..Default::default() }.into()],
            ..Default::default()
        };
        let ask = |room: Option<&str>, span, by| Figures::of(&book, "now", &Question { room: room.map(str::to_owned), span, by }, now);
        let names = |f: &Figures| f.groups.iter().map(|g| (g.key.clone(), g.totals.requests)).collect::<Vec<_>>();
        let all = ask(None, Span::Ever, By::Room);
        assert_eq!((all.total.requests, names(&all)), (4, vec![("a".into(), 3), ("b".into(), 1)]));
        assert_eq!(ask(None, Span::Month, By::Agent).total.requests, 3);
        assert_eq!((ask(Some("a"), Span::Session, By::Agent).total.requests, ask(Some("b"), Span::Ever, By::Agent).total.requests), (2, 1));
        assert_eq!(names(&ask(None, Span::Ever, By::Task)), [("t".into(), 1)]);
        assert_eq!(names(&ask(None, Span::Ever, By::Workstream)), [("a".into(), 1)]);
        // The two agents' own choices stay apart, and sessions show with the newest first.
        assert_eq!(ask(None, Span::Ever, By::Model).groups.len(), 2);
        assert_eq!(names(&ask(None, Span::Ever, By::Session)), [("now".into(), 3), ("old".into(), 1)]);
        assert_eq!(ask(None, Span::Ever, By::Request).requests.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["4", "3", "2", "1"]);
        // The failed retry of a review is in three rows, but only once in the sum.
        assert_eq!(all.extra.iter().map(|(name, t)| (*name, t.requests)).collect::<Vec<_>>(), [("Reviews", 1), ("Summaries for compaction", 1), ("Retries", 1), ("Failed requests", 1)]);
        assert_eq!(all.overhead.requests, 2);
        assert_eq!(all.shortened.iter().map(|s| s.used.as_ref().map(|t| t.requests)).collect::<Vec<_>>(), [None, Some(1)]);
        assert_eq!(ask(None, Span::Session, By::Agent).shortened.len(), 1);

        // What was paid and what a plan covered stay two amounts.
        assert_eq!([0.5, 0.0004].map(about_usd), ["about $0.500", "under $0.001"]);
        assert_eq!(amounts(&all.total), (Some("about $1.00".into()), Some("worth $0.500".into())));
        assert_eq!(amounts(&ask(Some("b"), Span::Ever, By::Agent).total), (Some("No price".into()), None));
        let listed = |money| Totals { usd: [(Money::Worth, 0.25), (money, 0.25)].into(), ..Default::default() };
        assert_eq!((worth(&listed(Money::WorthAbout)).as_deref(), worth(&listed(Money::Worth)).as_deref(), worth(&Totals::default())), (Some("about $0.500"), Some("$0.250"), None));
        assert_eq!(said(&all.total.input), ("1,110".into(), Some("Not reported by 1 of 4 requests.".into())));
        assert_eq!(said(&all.total.cached), ("Not reported".into(), None));
        assert_eq!(summary(&all.groups[1].totals), "1 request, 10 in, 10 out");
    }

    #[test]
    fn keeps_a_running_sum_for_each_message_task_and_room() {
        let one = entry("1", "a", 1.0, 100, |e| { e.message = Some("m".into()); e.task = Some("t".into()); });
        let mut sums = Sums::of(&Book { entries: vec![one.clone()], ..Default::default() });
        sums.add(&entry("2", "a", 2.0, 50, |e| e.message = Some("m".into())));
        assert_eq!((sums.messages["m"].requests, sums.tasks["t"].requests, sums.rooms["a"].input.tokens), (2, 1, 150));
    }

    #[test]
    fn writes_and_reads_numbers_of_tokens() {
        assert_eq!([0, 999, 1000, 9_990, 40_300, 999_999, 1_250_000, 99_990_000, 123_456_789].map(short), ["0", "999", "1.0K", "9.9K", "40K", "999K", "1.2M", "99.9M", "123M"]);
        assert_eq!(["2M", "500k", " 1,500,000 ", "1.5m", "", "x", "-3", "0"].map(typed), [2e6, 5e5, 1.5e6, 1.5e6, 0.0, 0.0, 0.0, 0.0]);
        assert_eq!([0.0, 0.001, 0.904, 0.9999, 1.0].map(percent), [0, 1, 90, 99, 100]);
        let about = Sum { tokens: 1200, about: 200, reported: 2, estimated: 1, missing: 0 };
        assert_eq!(said(&about), ("About 1,200".into(), Some("200 of it estimated from the size of the text.".into())));
    }
}
