//! Writes down every request to an agent with what it used and what that costs, and watches the limits of agents on a
//! plan. The Electron app has nothing like it.

use crate::run::locked;
use agent_room_agents::{AgentError, Reply, Request, Role, Spent};
use agent_room_core::catalog::{ModelRate, model_rate, short_label};
use agent_room_core::ledger::{Compaction, Ended, Entry, Ledger, Money, PlanWindow, Purpose, plain_model};
use agent_room_core::model::*;
use agent_room_core::rooms::now_ms;
use agent_room_core::usage::{Report, Usage};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

const HOUR: f64 = 3_600_000.0;

/// One piece of work. Asking for it again after a failure is a retry, also when another agent does it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Work {
    pub room: String,
    pub task: Option<String>,
    pub message: Option<String>,
    pub purpose: Purpose,
}

/// A request on its way.
pub(crate) struct Sent {
    work: Work,
    entry: Entry,
    /// About how many tokens of text from this app it has.
    own: u64,
}

impl Sent {
    pub fn id(&self) -> &str {
        &self.entry.id
    }
}

/// What is known once it came back.
pub(crate) struct Counted {
    pub entry: Arc<Entry>,
    pub shortened: Vec<Compaction>,
    pub alerts: Vec<UsageAlert>,
}

/// Something about an agent's limits that the user should know.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsageAlert {
    pub agent: ProviderId,
    pub title: String,
    pub body: String,
}

/// The parts of a request in the order a cache compares them: a fingerprint and about how many tokens it has.
type Shape = Vec<(u64, u64)>;

#[derive(Default)]
struct State {
    /// Failures in a row.
    failures: HashMap<Work, u32>,
    /// The last request of each conversation with an agent.
    shapes: HashMap<(Work, ProviderId), Shape>,
    /// When the user last heard about each limit, by agent and by whether it was full.
    told: HashMap<(ProviderId, bool), f64>,
}

pub struct Meter {
    pub ledger: Ledger,
    state: Mutex<State>,
}

fn shape(request: &Request) -> Shape {
    let part = |texts: &[&str]| {
        let mut hash = DefaultHasher::new();
        texts.hash(&mut hash);
        (hash.finish(), texts.iter().map(|t| t.len() as u64).sum::<u64>().div_ceil(4))
    };
    let tools: Vec<String> = request.offered().0.iter().map(|t| format!("{}{}{}", t.name, t.description, t.parameters)).collect();
    let pictures: Vec<String> = request.images.iter().map(|i| i.path.display().to_string()).collect();
    let texts = |list: &[String]| part(&list.iter().map(String::as_str).collect::<Vec<_>>());
    let mut parts = vec![texts(&tools), part(&[&request.system_prompt]), (texts(&pictures).0, 0)];
    parts.extend(request.messages.iter().map(|turn| {
        let who = match turn.role {
            Role::User => "user",
            Role::Assistant => "assistant",
            Role::Tool => "tool",
        };
        let calls: Vec<String> = turn.tool_calls.iter().map(|c| format!("{}{}", c.name, serde_json::to_string(&c.arguments).unwrap_or_default())).collect();
        let mut all = vec![who, &turn.content];
        all.extend(calls.iter().map(String::as_str));
        part(&all)
    }));
    parts
}

/// About how many tokens two requests share from their start. A cache can only serve those.
fn same_start(before: &Shape, now: &Shape) -> u64 {
    before.iter().zip(now).take_while(|(a, b)| a == b).map(|(_, (_, tokens))| tokens).sum()
}

/// At least how many of the `repeated` tokens a cache served. What it didn't serve can all be text from this app, which
/// is `own` tokens long. The rest comes from the instructions that a command-line agent adds itself, and those are first
/// in its cache, so a large number there says nothing about this app's text.
fn reused(own: u64, repeated: u64, usage: &Usage) -> Option<u64> {
    let cached = usage.cached.known()?;
    Some(own.saturating_sub(usage.uncached().known()?).min(repeated).min(cached))
}

/// What a request cost, or would have cost, and what the cache took off.
#[derive(Debug, Default, PartialEq)]
struct Price {
    money: Money,
    usd: Option<f64>,
    unlisted: bool,
    saved: Option<f64>,
}

fn price(config: &ProviderConfig, model: &str, known: Option<ModelRate>, spent: &Spent, usage: &Usage, charged: Option<f64>) -> Price {
    if config.id == ProviderId::Ollama {
        return Price { money: Money::Free, usd: Some(0.0), ..Default::default() };
    }
    let cli = config.mode == ConnectionMode::Cli;
    // Providers can answer with a more specific name that has no listed price.
    let named = plain_model(model);
    let (listed, is_listed) = Some(model_rate(&config.id, named)).filter(|(_, listed)| *listed).unwrap_or_else(|| model_rate(&config.id, &config.model));
    // Codex doesn't say which model it chose by itself, and a guess would look like a fact.
    let nameless = cli && matches!(named, "" | "default");
    let (rate, sure) = known.filter(|_| !cli).map_or((listed, is_listed && !nameless), |rate| (rate, true));
    // One turn of a command-line agent is many requests, so its size says nothing about prices that rise with it.
    let (worked_out, saved) = (usage.cost(&rate, !cli), usage.saved(&rate, !cli).filter(|_| sure));
    let stated = spent.report.as_ref().and_then(Report::stated_usd);
    let (money, usd) = match (cli, stated, worked_out) {
        _ if charged.is_some() => (Money::Charged, charged),
        (true, Some(usd), _) => (if spent.charged { Money::Billed } else { Money::Worth }, Some(usd)),
        (true, None, Some(usd)) if sure => (if spent.charged { Money::Billed } else { Money::WorthAbout }, Some(usd)),
        (false, Some(usd), _) => (Money::Charged, Some(usd)),
        (false, None, Some(usd)) => (Money::Billed, Some(usd)),
        _ => (Money::Unknown, None),
    };
    Price { money, usd, unlisted: !sure && money == Money::Billed, saved }
}

/// 1234567 as "1,234,567".
pub fn grouped(number: u64) -> String {
    let digits = number.to_string();
    let first = digits.len() % 3;
    digits.char_indices().fold(String::new(), |mut text, (at, digit)| {
        if at > 0 && at % 3 == first {
            text.push(',');
        }
        text.push(digit);
        text
    })
}

/// A plan's limit in words.
pub fn window_label(name: &str) -> String {
    match name {
        "five_hour" => "5-hour limit".into(),
        "seven_day" => "weekly limit".into(),
        name => match name.strip_prefix("seven_day_") {
            Some(model) => format!("weekly limit for {}", model.replace('_', " ")),
            None => format!("{} limit", name.replace('_', " ")),
        },
    }
}

fn hours(limit: &UsageLimit) -> String {
    match *limit.hours {
        168.0 => "a week".into(),
        24.0 => "a day".into(),
        1.0 => "an hour".into(),
        hours => format!("{hours} hours"),
    }
}

/// A moment in local time: the hour, with the day when it isn't today.
fn clock(at: f64) -> Option<String> {
    let at = chrono::DateTime::from_timestamp_millis(at as i64)?.with_timezone(&chrono::Local);
    let today = at.date_naive() == chrono::Local::now().date_naive();
    Some(at.format(if today { "%H:%M" } else { "%A %H:%M" }).to_string())
}

impl Meter {
    pub fn new(ledger: Ledger) -> Self {
        Meter { ledger, state: Mutex::default() }
    }

    /// A request is about to go out.
    pub(crate) fn begin(&self, work: Work, workstream: bool, config: &ProviderConfig, stands_in_for: Option<ProviderId>, request: &Request) -> Sent {
        let now = shape(request);
        let own = now.iter().map(|(_, tokens)| tokens).sum();
        // A conversation can go on in the next message, so the message isn't part of its name.
        let talk = (Work { message: None, ..work.clone() }, config.id.clone());
        let (attempt, repeated) = {
            let mut state = locked(&self.state);
            if state.shapes.len() > 2000 {
                state.shapes.clear();
            }
            let repeated = state.shapes.insert(talk, now.clone()).map(|before| same_start(&before, &now));
            (state.failures.get(&work).copied().unwrap_or(0) + 1, repeated)
        };
        let mut entry = Entry {
            id: Uuid::new_v4().to_string(),
            at: now_ms(),
            room: work.room.clone(),
            workstream,
            task: work.task.clone(),
            message: work.message.clone(),
            agent: config.id.clone(),
            model: config.model.clone(),
            mode: config.mode.clone(),
            purpose: work.purpose,
            attempt,
            stands_in_for,
            repeated,
            ..Default::default()
        };
        self.ledger.start(&mut entry);
        Sent { work, entry, own }
    }

    /// The request came back, with a reply or without one.
    pub(crate) fn end(&self, sent: Sent, config: &ProviderConfig, result: &Result<Reply, AgentError>, known: Option<ModelRate>, settings: &AppSettings) -> Counted {
        let Sent { work, entry, own } = sent;
        let nothing = Spent::default();
        let (spent, usage, model, charged, ended) = match result {
            Ok(reply) => {
                let model = if reply.raw_model.is_empty() { config.model.as_str() } else { &reply.raw_model };
                (&reply.spent, reply.spent.usage.or_about(reply.input_tokens, reply.output_tokens), model, reply.cost_usd, Ended::Answered)
            }
            Err(error) => {
                let spent = error.spent.as_deref().unwrap_or(&nothing);
                // A request that failed can still say which model it used, and that decides its price.
                let model = spent.report.as_ref().and_then(Report::model).unwrap_or(&config.model);
                (spent, spent.usage, model, None, if error.stopped { Ended::Stopped } else { Ended::Failed })
            }
        };
        let price = price(config, model, known, spent, &usage, charged);
        let now = now_ms();
        let entry = Entry {
            ms: now - entry.at,
            at: now,
            model: model.to_owned(),
            ended,
            reused: entry.repeated.filter(|n| *n > 0).and_then(|repeated| reused(own, repeated, &usage)),
            usage,
            money: price.money,
            usd: price.usd,
            unlisted: price.unlisted,
            saved: price.saved,
            plan: spent.plan.clone(),
            report: spent.report.clone(),
            ..entry
        };
        // Agents can finish at the same time. One after another, so that only one of them goes over a limit.
        let mut state = locked(&self.state);
        match ended {
            Ended::Answered => drop(state.failures.remove(&work)),
            Ended::Failed => *state.failures.entry(work).or_default() += 1,
            Ended::Stopped | Ended::CutOff => {}
        }
        let before = (!entry.plan.is_empty()).then(|| self.ledger.plan_windows(&entry.agent)).flatten();
        let entry = self.ledger.add(entry);
        let alerts = settings.usage_warning().map(|share| self.look(&mut state, &entry, before.map(|(_, w)| w).unwrap_or_default(), share, settings)).unwrap_or_default();
        let shortened = spent.shortened.iter().map(|s| Compaction {
            task: entry.task.clone(),
            agent: Some(entry.agent.clone()),
            way: agent_room_core::ledger::Way::Own,
            automatic: s.automatic,
            before: s.before,
            after: s.after,
            requests: vec![entry.id.clone()],
            ..Default::default()
        }).collect();
        Counted { entry, shortened, alerts }
    }

    /// The limits that this request went over.
    fn look(&self, state: &mut State, entry: &Entry, before: Vec<PlanWindow>, share: f64, settings: &AppSettings) -> Vec<UsageAlert> {
        let name = short_label(&entry.agent);
        let mut alerts = Vec::new();
        let mut tell = |title: String, body: String| alerts.push(UsageAlert { agent: entry.agent.clone(), title, body });
        for window in &entry.plan {
            // The reset time can be told a little differently each time. A window that began again ends hours later.
            let same = |w: &PlanWindow| match (w.resets_at, window.resets_at) {
                (Some(a), Some(b)) => a.abs_diff(b) < 1800,
                (a, b) => a == b,
            };
            let was = before.iter().find(|w| w.name == window.name && same(w)).map_or(0.0, |w| f64::from(w.percent));
            let now = f64::from(window.percent);
            let resets = window.resets_at.and_then(|at| clock(at as f64 * 1000.0)).map(|at| format!("It resets at {at}.")).unwrap_or_default();
            let label = window_label(&window.name);
            if was < 100.0 && now >= 100.0 {
                tell(format!("{name} has used up its {label}"), resets);
            } else if was < share && now >= share {
                tell(format!("{name} has used {now}% of its {label}"), resets);
            }
        }
        if let (Some(limit), Some(mine)) = (settings.usage_limit(&entry.agent), entry.usage.fresh().known()) {
            let span = *limit.hours * HOUR;
            let used = self.ledger.plan_use(&entry.agent, entry.at - span).0 as f64;
            let was = used - mine as f64;
            let crossed = |at: f64| was < at && used >= at;
            let full = crossed(*limit.tokens);
            // Use goes down again as time passes, so the same limit can be crossed over and over.
            let lately = state.told.get(&(entry.agent.clone(), full)).is_some_and(|at| entry.at - at < span / 2.0);
            if (full || crossed(*limit.tokens * share / 100.0)) && !lately {
                state.told.insert((entry.agent.clone(), full), entry.at);
                let about = format!("{} of the {} new tokens you allow in {} are used.", grouped(used as u64), grouped(*limit.tokens as u64), hours(limit));
                match (full, limit.stop) {
                    (false, _) => tell(format!("{name} has used {}% of your limit", (used / *limit.tokens * 100.0) as u64), about),
                    (true, false) => tell(format!("{name} went over your limit"), format!("{about} It keeps working, because you chose only to be told.")),
                    (true, true) => {
                        let again = self.ledger.frees_at(&entry.agent, *limit.tokens as u64, span, entry.at).and_then(clock);
                        tell(format!("{name} reached your limit"), format!("{about} Nothing more is sent to it{}.", again.map(|at| format!(" until about {at}")).unwrap_or_default()));
                    }
                }
            }
        }
        alerts
    }

    /// Why nothing may be sent to an agent now: the user's own limit is reached. It passes by itself, like a plan limit.
    pub(crate) fn refuse(&self, id: &ProviderId, settings: &AppSettings) -> Option<AgentError> {
        let limit = settings.usage_limit(id).filter(|l| l.stop)?;
        let (now, span) = (now_ms(), *limit.hours * HOUR);
        if (self.ledger.plan_use(id, now - span).0 as f64) < *limit.tokens {
            return None;
        }
        let again = self.ledger.frees_at(id, *limit.tokens as u64, span, now).and_then(clock);
        let message = format!("{} reached your limit of {} new tokens in {}.{} You can change the limit in the Costs panel.",
            short_label(id), grouped(*limit.tokens as u64), hours(limit), again.map(|at| format!(" It can go on at about {at}.")).unwrap_or_default());
        Some(AgentError { rate_limit: true, ..AgentError::retryable(message) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_room_agents::Turn;
    use agent_room_core::catalog::default_settings;
    use agent_room_core::usage::{Count, Source};
    use serde_json::json;

    fn config(id: ProviderId, mode: ConnectionMode, model: &str) -> ProviderConfig {
        ProviderConfig { mode, model: model.into(), ..default_settings().providers[&id].clone() }
    }

    fn work() -> Work {
        Work { room: "r".into(), message: Some("m".into()), ..Default::default() }
    }

    fn codex(input: u64, cached: u64, output: u64) -> Reply {
        let report = Report::new(Source::Codex, json!({ "input_tokens": input, "cached_input_tokens": cached, "output_tokens": output }));
        Reply { spent: Spent { usage: report.as_ref().unwrap().usage(), report, ..Default::default() }, input_tokens: input, output_tokens: output, ..Default::default() }
    }

    fn open(dir: &tempfile::TempDir) -> Meter {
        Meter::new(Ledger::open(dir.path(), true))
    }

    fn ask(meter: &Meter, config: &ProviderConfig, settings: &AppSettings, reply: Result<Reply, AgentError>) -> Counted {
        let sent = meter.begin(work(), false, config, None, &Request::default());
        meter.end(sent, config, &reply, None, settings)
    }

    #[test]
    fn real_charges_and_what_a_plan_is_worth_stay_apart() {
        let usage = Usage { input: Count::Exact(1_000_000), cached: Count::Exact(0), output: Count::Exact(100_000), ..Default::default() };
        let of = |id, mode: ConnectionMode, model: &str, charged, stated: Option<f64>| {
            let report = stated.and_then(|usd| match id {
                ProviderId::Claude => Report::new(Source::ClaudeCli, json!({ "total_cost_usd": usd })),
                _ => Report::new(Source::OpenAi, json!({ "cost": usd })),
            });
            let price = price(&config(id, mode, model), model, None, &Spent { charged, report, ..Default::default() }, &usage, None);
            (price.money, price.usd, price.unlisted)
        };
        use {ConnectionMode::*, ProviderId::*};
        assert_eq!(of(Claude, Cli, "claude-opus-5-5", false, Some(3.0)), (Money::Worth, Some(3.0), false));
        assert_eq!(of(Claude, Cli, "claude-opus-5-5", false, None), (Money::WorthAbout, Some(6.0), false));
        assert_eq!(of(Claude, Cli, "claude-opus-5-5", true, Some(3.0)), (Money::Billed, Some(3.0), false));
        assert_eq!(of(Claude, Api, "claude-opus-5-5", false, None), (Money::Billed, Some(6.0), false));
        assert_eq!(of(OpenRouter, Api, "some/model", false, Some(0.5)), (Money::Charged, Some(0.5), false));
        assert_eq!(of(ChatGpt, Cli, "default", false, None), (Money::Unknown, None, false));
        assert!(of(ChatGpt, Api, "gpt-unheard-of", false, None).2);
        assert_eq!(of(Ollama, Api, "llama", false, None), (Money::Free, Some(0.0), false));
        let none = price(&config(Claude, Api, "claude-opus-5-5"), "claude-opus-5-5", None, &Spent::default(), &Usage::default(), None);
        assert_eq!((none.money, none.usd), (Money::Unknown, None));
    }

    #[test]
    fn a_failure_makes_the_next_request_a_retry() {
        let dir = tempfile::tempdir().unwrap();
        let (meter, settings) = (open(&dir), default_settings());
        let agent = config(ProviderId::ChatGpt, ConnectionMode::Cli, "gpt-6.3-astra");
        let half = AgentError { spent: Some(Box::new(Spent { usage: Usage { output: Count::About(12), ..Default::default() }, ..Default::default() })), ..AgentError::retryable("Broke off") };
        let tries = [Err(AgentError::retryable("Busy")), Err(half), Err(AgentError::stopped()), Ok(codex(100, 40, 10)), Ok(codex(100, 40, 10))];
        let made: Vec<_> = tries.into_iter().map(|t| ask(&meter, &agent, &settings, t).entry).collect();
        assert_eq!(made.iter().map(|e| (e.attempt, e.ended)).collect::<Vec<_>>(), [(1, Ended::Failed), (2, Ended::Failed), (3, Ended::Stopped), (3, Ended::Answered), (1, Ended::Answered)]);
        assert!(made[0].usage.is_missing() && made[1].usage.output == Count::About(12) && made[1].usage.input == Count::Missing);
        assert_eq!((made[1].money, made[3].money), (Money::Unknown, Money::WorthAbout));
        // An agent that doesn't report anything is estimated, and marked so.
        let quiet = ask(&meter, &agent, &settings, Ok(Reply { input_tokens: 50, output_tokens: 5, ..Default::default() })).entry;
        assert_eq!((quiet.usage.input, quiet.usage.cached, quiet.check.clone()), (Count::About(50), Count::Missing, agent_room_core::usage::Check::NoReport));
    }

    #[test]
    fn knows_what_was_sent_before() {
        let dir = tempfile::tempdir().unwrap();
        let (meter, settings) = (open(&dir), default_settings());
        let agent = config(ProviderId::Claude, ConnectionMode::Api, "claude-opus-5-5");
        let send = |system: &str, texts: &[&str]| {
            let request = Request { system_prompt: system.repeat(400), messages: texts.iter().map(|t| Turn::user(t.repeat(400))).collect(), ..Default::default() };
            let sent = meter.begin(work(), false, &agent, None, &request);
            meter.end(sent, &agent, &Ok(Reply::default()), None, &settings).entry.repeated
        };
        assert_eq!([send("S", &["a"]), send("S", &["a", "b"]), send("S", &["a", "c", "d"]), send("T", &["a", "c", "d"])], [None, Some(201), Some(201), Some(0)]);
    }

    #[test]
    fn says_only_what_is_sure_about_repeated_text() {
        let usage = |input: u64, cached: Count| Usage { input: Count::Exact(input), cached, ..Default::default() };
        // A real second message to Claude Code: everything from the cache was its own instructions, nothing was from the room.
        assert_eq!(reused(1600, 1569, &usage(15_878, Count::Exact(13_604))), Some(0));
        // The same message once the cache holds the room's text too.
        assert_eq!(reused(1600, 1569, &usage(15_878, Count::Exact(15_478))), Some(1200));
        // Without instructions of its own, as through an API.
        assert_eq!(reused(1000, 900, &usage(1000, Count::Exact(900))), Some(900));
        // The size of a text is only an estimate, and can come out larger than what the provider counted.
        assert_eq!(reused(1600, 1569, &usage(900, Count::Exact(0))), Some(0));
        assert_eq!((reused(1000, 900, &usage(1000, Count::Exact(0))), reused(1000, 900, &usage(1000, Count::Missing))), (Some(0), None));
    }

    fn limited(tokens: f64, stop: bool) -> AppSettings {
        let limit = UsageLimit { tokens: tokens.into(), hours: 5.0.into(), stop, ..Default::default() };
        let mut settings = default_settings();
        settings.providers.get_mut(&ProviderId::ChatGpt).unwrap().mode = ConnectionMode::Cli;
        settings.usage_limits = Some(UsageLimits { agents: [(ProviderId::ChatGpt, limit)].into(), ..Default::default() });
        settings
    }

    #[test]
    fn warns_once_when_a_limit_comes_near_and_when_it_is_reached() {
        let dir = tempfile::tempdir().unwrap();
        let (meter, settings) = (open(&dir), limited(1000.0, true));
        let agent = settings.providers[&ProviderId::ChatGpt].clone();
        let use_up = |meter: &Meter, tokens: u64| ask(meter, &agent, &settings, Ok(codex(tokens + 5000, 5000, 0))).alerts.into_iter().map(|a| a.title).collect::<Vec<_>>();
        // What came from the cache doesn't count.
        assert_eq!((use_up(&meter, 700), use_up(&meter, 120), use_up(&meter, 50)), (vec![], vec!["ChatGPT has used 82% of your limit".to_owned()], vec![]));
        assert!(meter.refuse(&agent.id, &settings).is_none());
        // After a restart it goes on from the same figures.
        let meter = open(&dir);
        assert_eq!((use_up(&meter, 100), use_up(&meter, 200), use_up(&meter, 10)), (vec![], vec!["ChatGPT reached your limit".to_owned()], vec![]));
        let refused = meter.refuse(&agent.id, &settings).unwrap();
        assert!(refused.rate_limit && refused.retryable && refused.message.starts_with("ChatGPT reached your limit of 1,000 new tokens in 5 hours. It can go on at about "), "{refused}");
        assert!(meter.refuse(&agent.id, &limited(1000.0, false)).is_none() && meter.refuse(&agent.id, &limited(5000.0, true)).is_none());
        assert!(meter.refuse(&ProviderId::Claude, &settings).is_none());
    }

    #[test]
    fn agents_working_side_by_side_go_over_a_limit_once() {
        let dir = tempfile::tempdir().unwrap();
        let (meter, settings) = (open(&dir), limited(10_000.0, false));
        let agent = settings.providers[&ProviderId::ChatGpt].clone();
        let mut told: Vec<String> = std::thread::scope(|scope| {
            let all: Vec<_> = (0..8).map(|_| scope.spawn(|| (0..25).flat_map(|_| ask(&meter, &agent, &settings, Ok(codex(100, 0, 0))).alerts).collect::<Vec<_>>())).collect();
            all.into_iter().flat_map(|a| a.join().unwrap()).map(|a| a.title).collect()
        });
        told.sort();
        assert_eq!(told, ["ChatGPT has used 80% of your limit", "ChatGPT went over your limit"]);
        assert_eq!(meter.ledger.plan_use(&agent.id, 0.0).0, 20_000);
    }

    #[test]
    fn tells_when_a_plan_fills_up() {
        let dir = tempfile::tempdir().unwrap();
        let (mut meter, mut settings) = (open(&dir), default_settings());
        let agent = config(ProviderId::Claude, ConnectionMode::Cli, "claude-opus-5-5");
        let reply = |percent, resets| Reply { spent: Spent { plan: vec![PlanWindow { name: "five_hour".into(), percent, resets_at: Some(resets) }], ..Default::default() }, ..Default::default() };
        let mut told = Vec::new();
        for (percent, resets) in [(40, 50_000), (81, 50_000), (90, 50_004), (100, 49_998), (100, 50_000), (3, 68_000), (85, 68_000)] {
            told.push(ask(&meter, &agent, &settings, Ok(reply(percent, resets))).alerts.len());
            // The app starts again every time.
            meter = open(&dir);
        }
        assert_eq!(told, [0, 1, 0, 1, 0, 0, 1]);
        settings.usage_limits = Some(UsageLimits { warn_percent: Some(0.0.into()), ..Default::default() });
        assert!(ask(&meter, &agent, &settings, Ok(reply(99, 86_000))).alerts.is_empty());
        assert_eq!([window_label("seven_day"), window_label("seven_day_opus"), window_label("other_kind")], ["weekly limit", "weekly limit for opus", "other kind limit"]);
        assert_eq!([grouped(0), grouped(999), grouped(1000), grouped(1_234_567)], ["0", "999", "1,000", "1,234,567"]);
    }
}
