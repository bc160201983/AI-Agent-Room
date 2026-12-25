//! A record of every request to an agent and every time a conversation was made shorter.
//!
//! It is a file for each month in the folder `usage`, with one line for each event, written as it happens. It holds no
//! words of a conversation: only which room and task it was for, how much was used and the provider's own report.
//! The Electron app doesn't know these files and leaves them alone.

use crate::json;
use crate::model::{ConnectionMode, ProviderId};
use crate::usage::{Check, Count, Report, Usage, round6};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// What a request was for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Purpose {
    #[default]
    Answer,
    Task,
    Orchestrator,
    Plan,
    Review,
    Council,
    Judge,
    Help,
    SideChat,
    Summary,
}

impl Purpose {
    pub fn label(self) -> &'static str {
        match self {
            Purpose::Answer => "Answers",
            Purpose::Task => "Work on tasks",
            Purpose::Orchestrator => "Orchestration",
            Purpose::Plan => "Planning",
            Purpose::Review => "Reviews",
            Purpose::Council => "Council and War Room",
            Purpose::Judge => "Judging",
            Purpose::Help => "Help between agents",
            Purpose::SideChat => "Side chat",
            Purpose::Summary => "Summaries for compaction",
        }
    }

    /// One request of this kind.
    pub fn one(self) -> &'static str {
        match self {
            Purpose::Answer => "answer",
            Purpose::Task => "task",
            Purpose::Orchestrator => "orchestration",
            Purpose::Plan => "plan",
            Purpose::Review => "review",
            Purpose::Council => "council",
            Purpose::Judge => "judging",
            Purpose::Help => "help",
            Purpose::SideChat => "side chat",
            Purpose::Summary => "summary",
        }
    }

    /// Work that only keeps the other work going.
    pub fn overhead(self) -> bool {
        matches!(self, Purpose::Orchestrator | Purpose::Plan | Purpose::Review | Purpose::Judge | Purpose::Summary)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Ended {
    #[default]
    Answered,
    Failed,
    /// The user stopped it, or its time was up.
    Stopped,
    /// The app ended while the request ran, so nobody knows what it used.
    CutOff,
}

/// What an amount of money means. The kinds are never added together.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Money {
    /// It isn't known what the request cost.
    #[default]
    Unknown,
    /// The provider said that it charged this.
    Charged,
    /// An API that you pay for. The provider doesn't say what one request costs, so this is its list price.
    Billed,
    /// A command-line agent on a plan. Nothing is charged: this is what its API would cost, as the agent reports it.
    Worth,
    /// The same, worked out from the list price.
    WorthAbout,
    /// A model on your own PC.
    Free,
}

impl Money {
    /// Nothing was charged for it beyond a plan.
    pub fn equivalent(self) -> bool {
        matches!(self, Money::Worth | Money::WorthAbout)
    }
}

/// How full one limit of a plan is, as the agent's program reports it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PlanWindow {
    /// Such as "five_hour".
    pub name: String,
    pub percent: u32,
    /// In seconds since 1970.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<u64>,
}

/// One request to an agent.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Entry {
    pub id: String,
    /// When it ended, in milliseconds.
    pub at: f64,
    /// How long it took.
    pub ms: f64,
    /// One session lasts from the start of the app until it quits.
    pub session: String,
    pub room: String,
    /// The room was a workstream.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub workstream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    pub agent: ProviderId,
    pub model: String,
    pub mode: ConnectionMode,
    pub purpose: Purpose,
    /// 1 for the first try. The same request after a failure, also with another agent, counts up.
    pub attempt: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stands_in_for: Option<ProviderId>,
    pub ended: Ended,
    pub usage: Usage,
    pub money: Money,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usd: Option<f64>,
    /// The model has no listed price, so a high one was assumed.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unlisted: bool,
    /// What the provider's cache saved, at list prices.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saved: Option<f64>,
    /// About how many tokens at the start were the same as in the request before it. A cache can only serve those.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repeated: Option<u64>,
    /// At least about how many of those did come from a cache.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reused: Option<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub plan: Vec<PlanWindow>,
    /// What the provider said, word for word.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub report: Option<Report>,
    #[serde(skip)]
    pub check: Check,
}

impl Entry {
    pub fn retry(&self) -> bool {
        self.attempt > 1
    }

    /// Whether it counts towards a plan's limit, and how much. Not known counts as nothing, and shows as unknown.
    fn weighs(&self, agent: &ProviderId) -> Option<u64> {
        if self.agent != *agent || self.mode != ConnectionMode::Cli {
            return None;
        }
        self.usage.fresh().known()
    }
}

/// How a conversation was made shorter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Way {
    /// An agent wrote a summary of a room's older messages.
    #[default]
    Summary,
    /// This app wrote it, because no agent could or in time.
    Quick,
    /// The older steps of a run became one line each.
    Steps,
    /// The agent's own program did it.
    Own,
}

impl Way {
    pub fn label(self) -> &'static str {
        match self {
            Way::Summary => "Summary by an agent",
            Way::Quick => "Quick summary by the app",
            Way::Steps => "Earlier steps shortened",
            Way::Own => "Done by the agent’s own program",
        }
    }
}

/// One time a conversation was made shorter.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Compaction {
    pub id: String,
    pub at: f64,
    pub ms: f64,
    pub session: String,
    pub room: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    /// The line in the conversation that shows it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<ProviderId>,
    pub way: Way,
    /// Nobody asked for it.
    pub automatic: bool,
    #[serde(skip_serializing_if = "Count::is_missing")]
    pub before: Count,
    #[serde(skip_serializing_if = "Count::is_missing")]
    pub after: Count,
    /// The size the conversation is kept under, in tokens.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<f64>,
    /// How many messages or steps were made shorter.
    pub parts: usize,
    /// The requests that wrote the summary, by their IDs.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub requests: Vec<String>,
    /// What the summary holds on to, such as "3 constraints".
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub kept: Vec<String>,
}

impl Compaction {
    pub fn removed(&self) -> Count {
        self.before.less(self.after)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "what", rename_all = "kebab-case")]
enum Line<R, C> {
    /// Written before a request is sent, so one that was cut off isn't lost.
    Started(R),
    Request(R),
    Compaction(C),
}

#[derive(Default)]
struct State {
    loaded: bool,
    entries: Vec<Arc<Entry>>,
    compactions: Vec<Arc<Compaction>>,
    /// Lines that can't be read, such as one that was cut off when the PC went down.
    damaged: usize,
    /// Why the last event could not be written.
    problem: Option<String>,
}

pub struct Ledger {
    folder: PathBuf,
    writes: bool,
    /// This run of the app.
    pub session: String,
    state: Mutex<State>,
}

/// Checks an entry against its own report. The report itself can stay on the disk after that.
fn checked(mut entry: Entry) -> Entry {
    if let Some(report) = entry.report.take() {
        let rate = (!entry.unlisted).then(|| crate::catalog::model_rate(&entry.agent, plain_model(&entry.model))).filter(|(_, listed)| *listed);
        entry.check = report.check(&entry.usage, rate.as_ref().map(|(rate, _)| rate));
    }
    entry
}

/// The name of a model without what this app adds to it.
pub fn plain_model(name: &str) -> &str {
    name.strip_suffix(" (CLI)").unwrap_or(name)
}

impl Ledger {
    pub fn open(base: impl Into<PathBuf>, writes: bool) -> Self {
        Ledger { folder: base.into().join("usage"), writes, session: uuid::Uuid::new_v4().to_string(), state: Mutex::default() }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if !state.loaded {
            state.loaded = true;
            self.load(&mut state);
        }
        state
    }

    fn load(&self, state: &mut State) {
        let mut files: Vec<PathBuf> = fs::read_dir(&self.folder).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "jsonl")).collect();
        files.sort();
        let mut open: BTreeMap<String, Entry> = BTreeMap::new();
        for file in files {
            let Ok(bytes) = fs::read(&file) else {
                state.problem = Some(format!("{} can’t be read.", file.display()));
                continue;
            };
            for line in String::from_utf8_lossy(&bytes).lines().filter(|l| !l.trim().is_empty()) {
                match json::parse::<Line<Entry, Compaction>>(line) {
                    Ok(Line::Started(entry)) => drop(open.insert(entry.id.clone(), entry)),
                    Ok(Line::Request(entry)) => {
                        open.remove(&entry.id);
                        state.entries.push(Arc::new(checked(entry)));
                    }
                    Ok(Line::Compaction(made)) => state.compactions.push(Arc::new(made)),
                    Err(_) => state.damaged += 1,
                }
            }
        }
        if !open.is_empty() {
            state.entries.extend(open.into_values().map(|entry| Arc::new(Entry { ended: Ended::CutOff, ..entry })));
            state.entries.sort_by(|a, b| a.at.total_cmp(&b.at));
        }
    }

    fn write(&self, state: &mut State, at: f64, line: &impl Serialize) {
        if !self.writes {
            return;
        }
        let written = (|| -> std::io::Result<()> {
            fs::create_dir_all(&self.folder)?;
            let path = self.folder.join(format!("{}.jsonl", month(at)));
            let mut file = fs::OpenOptions::new().create(true).append(true).read(true).open(path)?;
            // A line that was cut off must not take the next one with it.
            let mut text = if ends_open(&mut file)? { "\n".to_owned() } else { String::new() };
            text += &serde_json::to_string(line)?;
            text.push('\n');
            file.write_all(text.as_bytes())
        })();
        // The work goes on without it, and the Costs panel says so.
        state.problem = written.err().map(|error| format!("The last request could not be written down: {error}"));
    }

    /// Writes down that a request is about to be sent.
    pub fn start(&self, entry: &mut Entry) {
        let mut state = self.state();
        entry.session.clone_from(&self.session);
        self.write(&mut state, entry.at, &Line::<_, &Compaction>::Started(&*entry));
    }

    /// Writes a request down.
    pub fn add(&self, mut entry: Entry) -> Arc<Entry> {
        let mut state = self.state();
        entry.session.clone_from(&self.session);
        self.write(&mut state, entry.at, &Line::<_, &Compaction>::Request(&entry));
        let entry = Arc::new(checked(entry));
        state.entries.push(entry.clone());
        entry
    }

    /// What the provider reported about a request, as it was written down.
    pub fn report(&self, entry: &Entry) -> Option<Report> {
        use std::io::BufRead;
        let file = fs::File::open(self.folder.join(format!("{}.jsonl", month(entry.at)))).ok()?;
        std::io::BufReader::new(file).split(b'\n').map_while(Result::ok).filter(|line| line.windows(entry.id.len()).any(|part| part == entry.id.as_bytes())).find_map(|line| {
            match json::parse::<Line<Entry, Compaction>>(&String::from_utf8_lossy(&line)) {
                Ok(Line::Request(found)) if found.id == entry.id => found.report,
                _ => None,
            }
        })
    }

    pub fn add_compaction(&self, mut made: Compaction) -> Arc<Compaction> {
        let mut state = self.state();
        made.session.clone_from(&self.session);
        self.write(&mut state, made.at, &Line::<&Entry, _>::Compaction(&made));
        let made = Arc::new(made);
        state.compactions.push(made.clone());
        made
    }

    /// Everything so far, the oldest first.
    pub fn read(&self) -> Book {
        let state = self.state();
        Book { entries: state.entries.clone(), compactions: state.compactions.clone(), damaged: state.damaged, problem: state.problem.clone() }
    }

    /// The requests that one room made, the oldest first.
    pub fn of_room(&self, room: &str) -> Vec<Arc<Entry>> {
        self.state().entries.iter().filter(|entry| entry.room == room).cloned().collect()
    }

    /// The tokens that weigh on an agent's plan since a moment, and when the oldest of them was used.
    pub fn plan_use(&self, agent: &ProviderId, since: f64) -> (u64, Option<f64>) {
        let state = self.state();
        let mut oldest = None;
        let mut sum = 0;
        for entry in state.entries.iter().rev() {
            // Requests that ended together can be written in either order, so a few more are looked at.
            if entry.at < since - 60.0 * 60_000.0 {
                break;
            }
            if entry.at >= since && let Some(used) = entry.weighs(agent) {
                sum += used;
                oldest = Some(entry.at);
            }
        }
        (sum, oldest)
    }

    /// When enough of what an agent used since a moment is out of the count again to go below a limit.
    pub fn frees_at(&self, agent: &ProviderId, limit: u64, window: f64, now: f64) -> Option<f64> {
        let (mut sum, _) = self.plan_use(agent, now - window);
        let state = self.state();
        let first = state.entries.partition_point(|e| e.at < now - window - 60.0 * 60_000.0);
        for entry in state.entries[first..].iter().filter(|e| e.at >= now - window) {
            if sum < limit {
                break;
            }
            let Some(used) = entry.weighs(agent) else { continue };
            sum -= used.min(sum);
            if sum < limit {
                return Some(entry.at + window);
            }
        }
        None
    }

    /// How full the limits of an agent's plan were the last time its program said so.
    pub fn plan_windows(&self, agent: &ProviderId) -> Option<(f64, Vec<PlanWindow>)> {
        let state = self.state();
        state.entries.iter().rev().find(|e| e.agent == *agent && !e.plan.is_empty()).map(|e| (e.at, e.plan.clone()))
    }
}

/// Whether the file ends in the middle of a line.
fn ends_open(file: &mut fs::File) -> std::io::Result<bool> {
    use std::io::{Read, Seek, SeekFrom};
    if file.metadata()?.len() == 0 {
        return Ok(false);
    }
    file.seek(SeekFrom::End(-1))?;
    let mut last = [0];
    file.read_exact(&mut last)?;
    Ok(last[0] != b'\n')
}

/// The month of a moment, such as 2026-12, in UTC.
fn month(at: f64) -> String {
    // From days since 1970 to a date, after Howard Hinnant's "days from civil".
    let days = (at / 86_400_000.0).floor() as i64 + 719_468;
    let era = days.div_euclid(146_097);
    let day = days.rem_euclid(146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let month = (5 * (day - (365 * year + year / 4 - year / 100)) + 2) / 153;
    let month = if month < 10 { month + 3 } else { month - 9 };
    format!("{:04}-{month:02}", year + era * 400 + i64::from(month <= 2))
}

/// The ledger as it was at one moment.
#[derive(Clone, Default)]
pub struct Book {
    pub entries: Vec<Arc<Entry>>,
    pub compactions: Vec<Arc<Compaction>>,
    pub damaged: usize,
    pub problem: Option<String>,
}

/// Tokens of one kind over several requests. What nobody knows stays apart from what is zero.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sum {
    pub tokens: u64,
    /// How much of it this app worked out itself.
    pub about: u64,
    /// Requests that reported it, that needed an estimate and for which it isn't known.
    pub reported: u64,
    pub estimated: u64,
    pub missing: u64,
}

impl Sum {
    pub fn add(&mut self, count: Count) {
        match count {
            Count::Missing => self.missing += 1,
            Count::About(n) => {
                self.tokens += n;
                self.about += n;
                self.estimated += 1;
            }
            Count::Exact(n) => {
                self.tokens += n;
                self.reported += 1;
            }
        }
    }

    /// None when not a single request says anything about it.
    pub fn known(&self) -> Option<u64> {
        (self.reported + self.estimated > 0).then_some(self.tokens)
    }
}

/// Everything that a number of requests used.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Totals {
    pub requests: u64,
    pub failed: u64,
    pub stopped: u64,
    pub cut_off: u64,
    pub retries: u64,
    pub ms: f64,
    pub input: Sum,
    pub cached: Sum,
    pub written: Sum,
    pub uncached: Sum,
    pub output: Sum,
    pub reasoning: Sum,
    /// The input of the requests that say how much of it came from a cache.
    pub cache_input: u64,
    pub usd: BTreeMap<Money, f64>,
    /// How many requests each kind of money is for.
    pub paid: BTreeMap<Money, u64>,
    pub unlisted: u64,
    pub saved: Option<f64>,
    pub repeated: u64,
    /// At least how many of those came from a cache, and how many of them went out in requests that say.
    pub reused: u64,
    pub reusable: u64,
}

impl Totals {
    pub fn of<'a>(entries: impl IntoIterator<Item = &'a Arc<Entry>>) -> Self {
        let mut totals = Totals::default();
        entries.into_iter().for_each(|entry| totals.add(entry));
        totals
    }

    pub fn add(&mut self, entry: &Entry) {
        let usage = &entry.usage;
        self.requests += 1;
        self.failed += u64::from(entry.ended == Ended::Failed);
        self.stopped += u64::from(entry.ended == Ended::Stopped);
        self.cut_off += u64::from(entry.ended == Ended::CutOff);
        self.retries += u64::from(entry.retry());
        self.ms += entry.ms;
        for (sum, count) in [(&mut self.input, usage.input), (&mut self.cached, usage.cached), (&mut self.written, usage.written), (&mut self.uncached, usage.uncached()), (&mut self.output, usage.output), (&mut self.reasoning, usage.reasoning)] {
            sum.add(count);
        }
        if usage.cached.known().is_some() {
            self.cache_input += usage.input.known().unwrap_or(0);
        }
        if let Some(usd) = entry.usd {
            let sum = self.usd.entry(entry.money).or_default();
            *sum = round6(*sum + usd);
        }
        *self.paid.entry(entry.money).or_default() += 1;
        self.unlisted += u64::from(entry.unlisted);
        if let Some(saved) = entry.saved {
            self.saved = Some(round6(self.saved.unwrap_or(0.0) + saved));
        }
        if let Some(repeated) = entry.repeated.filter(|n| *n > 0) {
            self.repeated += repeated;
            if let Some(reused) = entry.reused {
                self.reused += reused;
                self.reusable += repeated;
            }
        }
    }

    /// The part of the input that came from a cache, among the requests that say so.
    pub fn cache_hit(&self) -> Option<f64> {
        (self.cache_input > 0).then(|| self.cached.tokens as f64 / self.cache_input as f64)
    }

    fn sum(&self, wanted: impl Fn(Money) -> bool) -> Option<f64> {
        let known: Vec<f64> = self.usd.iter().filter(|(money, _)| wanted(**money)).map(|(_, usd)| *usd).collect();
        (!known.is_empty()).then(|| round6(known.iter().sum()))
    }

    /// What providers said that they charged.
    pub fn charged(&self) -> Option<f64> {
        self.sum(|m| m == Money::Charged)
    }

    /// What paid APIs cost at their list price.
    pub fn billed(&self) -> Option<f64> {
        self.sum(|m| m == Money::Billed)
    }

    /// What the work on plans would have cost through an API.
    pub fn worth(&self) -> Option<f64> {
        self.sum(Money::equivalent)
    }

    /// Requests for which no amount is known, though one may be due.
    pub fn unpriced(&self) -> u64 {
        self.paid.get(&Money::Unknown).copied().unwrap_or(0)
    }
}

/// How the ledger compares with the providers' own reports.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Audit {
    pub matches: u64,
    pub no_total: u64,
    pub no_report: u64,
    /// The requests that differ, with the reason.
    pub differs: Vec<(String, String)>,
}

impl Audit {
    pub fn of<'a>(entries: impl IntoIterator<Item = &'a Arc<Entry>>) -> Self {
        let mut audit = Audit::default();
        for entry in entries {
            match &entry.check {
                Check::Matches => audit.matches += 1,
                Check::NoTotal => audit.no_total += 1,
                Check::NoReport => audit.no_report += 1,
                Check::Differs(why) => audit.differs.push((entry.id.clone(), why.clone())),
            }
        }
        audit
    }
}

/// Adds up requests by something they share, the largest first: by money, then by tokens.
pub fn group<K: Ord + Clone>(entries: &[Arc<Entry>], key: impl Fn(&Entry) -> Option<K>) -> Vec<(K, Totals)> {
    let mut groups: BTreeMap<K, Totals> = BTreeMap::new();
    for entry in entries {
        if let Some(key) = key(entry) {
            groups.entry(key).or_default().add(entry);
        }
    }
    let mut groups: Vec<_> = groups.into_iter().collect();
    let size = |t: &Totals| (t.charged().unwrap_or(0.0) + t.billed().unwrap_or(0.0) + t.worth().unwrap_or(0.0), t.input.tokens + t.output.tokens);
    groups.sort_by(|(_, a), (_, b)| size(b).partial_cmp(&size(a)).unwrap_or(std::cmp::Ordering::Equal));
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usage::Source;
    use serde_json::json;

    /// 25 December 2026, 12:00 UTC.
    const NOON: f64 = 1_798_200_000_000.0;

    fn asked(at: f64, agent: ProviderId, raw: serde_json::Value) -> Entry {
        let report = Report::new(Source::Codex, raw);
        let usage = report.as_ref().map(Report::usage).unwrap_or_default();
        Entry { id: format!("{at}"), at, room: "r".into(), agent, model: "gpt-6.3-astra".into(), mode: ConnectionMode::Cli, attempt: 1, usage, report, ..Default::default() }
    }

    #[test]
    fn the_month_of_a_moment() {
        let months = [(0.0, "1970-01"), (NOON, "2026-12"), (951_782_400_000.0, "2000-02"), (951_868_800_000.0, "2000-03"), (1_798_761_600_000.0, "2027-01"), (1_798_761_599_999.0, "2026-12")];
        for (at, name) in months {
            assert_eq!(month(at), name);
        }
    }

    #[test]
    fn everything_is_there_after_a_restart_and_a_crash() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::open(dir.path(), true);
        let raw = json!({ "input_tokens": 100, "cached_input_tokens": 60, "output_tokens": 10, "reasoning_output_tokens": 4 });
        ledger.add(asked(NOON, ProviderId::ChatGpt, raw.clone()));
        ledger.add_compaction(Compaction { id: "c".into(), at: NOON, before: Count::About(900), after: Count::About(100), ..Default::default() });
        let before = ledger.read();
        // The PC goes down in the middle of a line.
        let file = dir.path().join("usage/2026-12.jsonl");
        let whole = fs::read_to_string(&file).unwrap();
        fs::write(&file, format!("{whole}{{\"what\":\"request\",\"id\":\"cut")).unwrap();

        let again = Ledger::open(dir.path(), true);
        assert_ne!(again.session, ledger.session);
        assert_eq!(again.read().entries, before.entries);
        assert_eq!((again.read().damaged, again.read().compactions[0].removed()), (1, Count::About(800)));
        again.add(asked(NOON + 40.0 * 86_400_000.0, ProviderId::ChatGpt, raw));
        again.add(asked(NOON + 1.0, ProviderId::ChatGpt, json!({})));
        assert!(dir.path().join("usage/2027-02.jsonl").exists());
        let third = Ledger::open(dir.path(), false).read();
        assert_eq!((third.entries.len(), third.damaged, third.problem), (3, 1, None));
        assert_eq!(Audit::of(&third.entries), Audit { no_total: 2, no_report: 1, ..Default::default() });
        // The report stays in the file, for anyone who wants to check it.
        assert_eq!(again.report(&before.entries[0]).unwrap().raw, json!({ "input_tokens": 100, "cached_input_tokens": 60, "output_tokens": 10, "reasoning_output_tokens": 4 }));
        assert!(again.report(&Entry { id: "other".into(), at: NOON, ..Default::default() }).is_none());
    }

    #[test]
    fn a_reader_writes_nothing_and_a_full_disk_stops_nothing() {
        let dir = tempfile::tempdir().unwrap();
        Ledger::open(dir.path(), false).add(asked(NOON, ProviderId::ChatGpt, json!({})));
        assert!(!dir.path().join("usage").exists());
        fs::write(dir.path().join("usage"), "in the way").unwrap();
        let ledger = Ledger::open(dir.path(), true);
        ledger.add(asked(NOON, ProviderId::ChatGpt, json!({})));
        let book = ledger.read();
        assert!(book.entries.len() == 1 && book.problem.unwrap().contains("could not be written down"));
    }

    #[test]
    fn many_agents_write_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::open(dir.path(), true);
        std::thread::scope(|scope| {
            for agent in [ProviderId::ChatGpt, ProviderId::Claude, ProviderId::Gemini, ProviderId::OpenRouter] {
                let ledger = &ledger;
                scope.spawn(move || {
                    for n in 0..50 {
                        ledger.add(asked(NOON + f64::from(n), agent.clone(), json!({ "input_tokens": 7, "cached_input_tokens": 3, "output_tokens": 1 })));
                    }
                });
            }
        });
        let book = Ledger::open(dir.path(), true).read();
        let totals = Totals::of(&book.entries);
        assert_eq!((totals.requests, totals.input.tokens, totals.cached.tokens, totals.output.tokens, book.damaged), (200, 1400, 600, 200, 0));
        assert_eq!(group(&book.entries, |e| Some(e.agent.clone())).iter().map(|(_, t)| t.requests).collect::<Vec<_>>(), [50; 4]);
    }

    #[test]
    fn unknown_stays_apart_from_zero() {
        let usage = |cached| Usage { input: Count::Exact(100), cached, output: Count::Exact(10), ..Default::default() };
        let entry = |usage, money, usd| Arc::new(Entry { usage, money, usd, attempt: 1, ..Default::default() });
        let totals = Totals::of(&[
            entry(usage(Count::Exact(80)), Money::Worth, Some(1.0)),
            entry(usage(Count::Exact(0)), Money::Charged, Some(0.25)),
            entry(usage(Count::Missing), Money::Billed, Some(0.5)),
            entry(Usage::default(), Money::Unknown, None),
        ]);
        assert_eq!((totals.input, totals.cached.known(), totals.cached.missing), (Sum { tokens: 300, about: 0, reported: 3, estimated: 0, missing: 1 }, Some(80), 2));
        // Only the two requests that say something about their cache count.
        assert_eq!((totals.cache_hit(), totals.uncached.tokens), (Some(0.4), 120));
        assert_eq!((totals.charged(), totals.billed(), totals.worth(), totals.unpriced()), (Some(0.25), Some(0.5), Some(1.0), 1));
        assert_eq!((Totals::default().cache_hit(), Totals::default().charged(), Sum::default().known()), (None, None, None));
    }

    #[test]
    fn a_request_that_the_app_took_down_is_not_lost() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::open(dir.path(), true);
        let raw = json!({ "input_tokens": 100, "cached_input_tokens": 60, "output_tokens": 10 });
        let started = |id: &str, at| Entry { id: id.into(), usage: Usage::default(), report: None, ..asked(at, ProviderId::ChatGpt, json!({})) };
        for (id, at) in [("lost", NOON), ("done", NOON + 1.0)] {
            ledger.start(&mut started(id, at));
        }
        ledger.add(Entry { id: "done".into(), ..asked(NOON + 2.0, ProviderId::ChatGpt, raw) });
        // While the app runs, a request on its way isn't in the figures yet.
        assert_eq!(ledger.read().entries.len(), 1);
        for _ in 0..2 {
            let book = Ledger::open(dir.path(), true).read();
            assert_eq!(book.entries.iter().map(|e| (e.id.as_str(), e.ended)).collect::<Vec<_>>(), [("lost", Ended::CutOff), ("done", Ended::Answered)]);
            assert_eq!(book.entries[0].session, ledger.session);
            let totals = Totals::of(&book.entries);
            assert_eq!((totals.cut_off, totals.input.tokens, totals.input.missing, totals.unpriced()), (1, 100, 1, 2));
        }
    }

    #[test]
    fn tells_when_a_limit_has_room_again() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::open(dir.path(), true);
        let (hour, window) = (3_600_000.0, 5.0 * 3_600_000.0);
        for (hours, tokens) in [(6.0, 900), (4.0, 100), (3.0, 100), (1.0, 100)] {
            ledger.add(asked(NOON - hours * hour, ProviderId::ChatGpt, json!({ "input_tokens": tokens, "cached_input_tokens": 0, "output_tokens": 0 })));
        }
        let frees = |limit| ledger.frees_at(&ProviderId::ChatGpt, limit, window, NOON).map(|at| (at - NOON) / hour);
        assert_eq!((frees(301), frees(300), frees(200), frees(150), frees(1)), (None, Some(1.0), Some(2.0), Some(2.0), Some(4.0)));
        let plan = |percent| vec![PlanWindow { name: "five_hour".into(), percent, resets_at: Some(1) }];
        assert_eq!(ledger.plan_windows(&ProviderId::Claude), None);
        for percent in [10, 20] {
            ledger.add(Entry { plan: plan(percent), ..asked(NOON, ProviderId::Claude, json!({})) });
        }
        ledger.add(asked(NOON, ProviderId::Claude, json!({})));
        assert_eq!(ledger.plan_windows(&ProviderId::Claude), Some((NOON, plan(20))));
    }

    #[test]
    fn a_plan_counts_only_its_own_window() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::open(dir.path(), true);
        let raw = json!({ "input_tokens": 100, "cached_input_tokens": 60, "output_tokens": 10 });
        for hours in [6.0, 4.0, 1.0] {
            ledger.add(asked(NOON - hours * 3_600_000.0, ProviderId::ChatGpt, raw.clone()));
        }
        ledger.add(Entry { mode: ConnectionMode::Api, ..asked(NOON, ProviderId::ChatGpt, raw.clone()) });
        ledger.add(asked(NOON, ProviderId::Claude, raw));
        assert_eq!(ledger.plan_use(&ProviderId::ChatGpt, NOON - 5.0 * 3_600_000.0), (100, Some(NOON - 4.0 * 3_600_000.0)));
        assert_eq!(ledger.plan_use(&ProviderId::Gemini, 0.0), (0, None));
    }
}
