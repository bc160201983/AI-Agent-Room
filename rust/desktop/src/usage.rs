//! The Costs panel: what the agents used and what that cost, how often conversations were made shorter, and the limits
//! the user sets. The figures come from the app's own record of every request, in `figures.rs`.

use crate::console::Fields;
use crate::figures::{By, Figures, Group, Question, Shortened, Span, Sums, amounts, by_id, checked, ended, model, paid, percent, priced, said, short, summary, told, typed, worth as worth_of};
use crate::format::{about_usd, capitalized, grouped, moment, until, usd};
use crate::glyphs as glyph;
use crate::icons::{icon, mark};
use crate::manage::meter;
use crate::menu::{small, switch};
use crate::settings::link;
use crate::setup::well;
use crate::theme::*;
use crate::window::{RoomWindow, heading, mono, named, pressable, tip};
use agent_room_core::catalog::{PROVIDERS, short_label};
use agent_room_core::ledger::{Compaction, Ended, Entry, PlanWindow, Sum, Totals};
use agent_room_core::model::*;
use agent_room_core::rooms::now_ms;
use agent_room_core::usage::{Check, Count};
use agent_room_core::work::duration;
use agent_room_engine::window_label;
use gpui_kit::base::SelectableText;
use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

const HOUR: f64 = 3_600_000.0;
/// How many rows a list has before "Show all".
const FEW: usize = 8;
const WINDOWS: [(f64, &str); 3] = [(5.0, "5 hours"), (24.0, "24 hours"), (168.0, "7 days")];
const WARNINGS: [(f64, &str); 6] = [(0.0, "Never"), (50.0, "At 50%"), (70.0, "At 70%"), (80.0, "At 80%"), (90.0, "At 90%"), (95.0, "At 95%")];

/// What is known about one agent's limits.
#[derive(Clone, Default)]
struct Standing {
    /// What its own program said about its plan, and when.
    plan: Option<(f64, Vec<PlanWindow>)>,
    /// New tokens within the user's own limit, and when it has room again if it is full.
    used: u64,
    frees: Option<f64>,
}

struct Counted {
    question: (Question, u64),
    figures: Figures,
    standings: HashMap<ProviderId, Standing>,
}

#[derive(Default)]
pub struct Usage {
    /// All rooms rather than the open one.
    everywhere: bool,
    span: Span,
    by: By,
    /// Goes up when something new was used.
    version: u64,
    shown: Option<Rc<Counted>>,
    counting: bool,
    pub sums: Sums,
    /// False until the record was read. What happens meanwhile is read again after it.
    read: bool,
    missed: bool,
    /// The names of rooms that aren't in the window any more. A deleted one has none.
    names: HashMap<String, Option<String>>,
    /// The provider's own report for a request that was opened, by the request's id.
    reports: HashMap<String, Option<String>>,
}

fn faint(text: impl Into<SharedString>) -> Div {
    div().text_size(px(13.)).line_height(px(19.5)).text_color(c(MUTED)).child(text.into())
}

/// A name on the left and a value on the right, with a hairline under it.
fn row(name: impl Into<SharedString>, value: impl Into<SharedString>) -> Div {
    div().flex().justify_between().gap(px(12.)).py(px(6.)).border_b_1().border_color(c(LINE)).line_height(px(20.)).child(div().text_color(c(MUTED)).child(name.into())).child(div().min_w_0().text_align(TextAlign::Right).child(value.into()))
}

/// The money of a group: what was paid over what a plan covered.
fn money_of(totals: &Totals) -> Div {
    let (paid, worth) = amounts(totals);
    let both = paid.is_some();
    div().flex_none().flex().flex_col().items_end().children(paid.map(|text| div().when(!text.contains('$'), |this| this.text_color(c(FAINT))).child(text))).children(worth.map(|text| div().when(both, |this| this.text_size(px(13.))).text_color(c(SOFT)).child(text)))
}

/// A line of a list: a name with its figures under it, and the money.
fn line(name: Div, about: String, totals: &Totals) -> Div {
    div().flex().items_start().gap(px(12.)).py(px(7.)).border_b_1().border_color(c(LINE)).line_height(px(20.)).child(div().flex_1().min_w_0().child(name).child(faint(about))).child(money_of(totals))
}

/// Tokens before and after, such as "About 41,200 → 6,300 tokens". Only what a provider reported has no "about".
pub fn change(made: &Compaction) -> String {
    let about = if [made.before, made.after].iter().any(|n| matches!(n, Count::About(_))) { "About " } else { "" };
    match (made.before.known(), made.after.known()) {
        (Some(before), Some(after)) => format!("{about}{} → {} tokens", grouped(before as f64), grouped(after as f64)),
        (Some(before), None) => format!("{about}{} tokens before. The size after isn’t reported", grouped(before as f64)),
        _ => "Sizes not reported".into(),
    }
}

/// Everything else about one time a conversation was made shorter.
pub fn details(made: &Compaction, used: Option<&Totals>) -> String {
    let mut facts = Vec::new();
    if let Some(removed) = made.removed().known() {
        facts.push(format!("{}{} tokens removed", if matches!(made.removed(), Count::About(_)) { "about " } else { "" }, grouped(removed as f64)));
    }
    if made.ms > 0.0 {
        facts.push(format!("took {}", duration(made.ms)));
    }
    facts.push(match used {
        Some(totals) => format!("the summary used {}{}", summary(totals), match amounts(totals) {
            (Some(paid), _) if paid.contains('$') => format!(", {paid}"),
            (_, Some(worth)) => format!(", {worth}"),
            _ => ", no price known".into(),
        }),
        None if made.way == agent_room_core::ledger::Way::Own => "its cost is part of the agent’s turn and isn’t reported on its own".into(),
        None => "no request was needed".into(),
    });
    let mut text = facts.join(", ") + ".";
    if !made.kept.is_empty() {
        text += &format!(" Kept: {}.", made.kept.join(", "));
    }
    text
}

impl RoomWindow {
    /// Reads the record of earlier requests beside the window, for the figures at messages, tasks and rooms.
    pub fn read_usage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.usage.missed = false;
        self.work(window, cx, |engine| Ok(Sums::of(&engine.meter.ledger.read())), |this, sums, window, cx| {
            if this.usage.missed {
                return this.read_usage(window, cx);
            }
            (this.usage.sums, this.usage.read) = (sums, true);
            cx.notify();
        });
    }

    /// Something about the figures is different, so the panel counts again when it shows.
    pub fn count_again(&mut self) {
        self.usage.version += 1;
    }

    /// An agent used something.
    pub fn used(&mut self, entry: &Entry) {
        self.count_again();
        if self.usage.read { self.usage.sums.add(entry) } else { self.usage.missed = true }
    }

    /// A conversation was made shorter.
    pub fn made_shorter(&mut self, made: &Arc<Compaction>) {
        self.count_again();
        if !self.usage.read {
            self.usage.missed = true;
        } else if made.message.is_some() && let Some(engine) = &self.engine {
            self.usage.sums.shorten(Shortened::of(made, &by_id(&engine.meter.ledger.read())));
        }
    }

    /// Counts again beside the window when the panel shows something else than what was counted last.
    fn follow_usage(&mut self, room: &Room, window: &mut Window, cx: &mut Context<Self>) {
        let usage = &mut self.usage;
        let question = Question { room: (!usage.everywhere).then(|| room.id.clone()), span: usage.span, by: usage.by };
        let question = (question, usage.version);
        if usage.counting || usage.shown.as_ref().is_some_and(|shown| shown.question == question) {
            return;
        }
        usage.counting = true;
        let known: HashSet<String> = self.rooms.iter().map(|r| r.id.clone()).chain(self.usage.names.keys().cloned()).collect();
        self.work_or(window, cx, move |engine| {
            let (ledger, now) = (&engine.meter.ledger, now_ms());
            let figures = Figures::of(&ledger.read(), &ledger.session, &question.0, now);
            let settings = engine.store.settings();
            let standings = PROVIDERS.iter().map(|id| {
                let limit = settings.usage_limit(id).map(|limit| (*limit.tokens as u64, *limit.hours * HOUR));
                let used = limit.map_or(0, |(_, span)| ledger.plan_use(id, now - span).0);
                let frees = limit.filter(|(tokens, _)| used >= *tokens).and_then(|(tokens, span)| ledger.frees_at(id, tokens, span, now));
                (id.clone(), Standing { plan: ledger.plan_windows(id), used, frees })
            }).collect();
            let strangers = if matches!(question.0.by, By::Room | By::Workstream) { crate::figures::strangers(&figures.groups, &known) } else { vec![] };
            let mut names: HashMap<String, Option<String>> = strangers.into_iter().map(|id| (id, None)).collect();
            if !names.is_empty() {
                for room in engine.store.rooms.list(true).map(|list| list.rooms).unwrap_or_default() {
                    if let Some(name) = names.get_mut(&room.id) {
                        *name = Some(room.name);
                    }
                }
            }
            Ok((Counted { question, figures, standings }, names))
        }, |this, (counted, names), _, cx| {
            this.usage.counting = false;
            this.usage.shown = Some(counted.into());
            this.usage.names.extend(names);
            cx.notify();
        }, |this, _, _| this.usage.counting = false);
    }

    fn room_name(&self, id: &str) -> String {
        // Sorting issues and writing replies belongs to a project, not to a room.
        if let Some(repo) = id.strip_prefix(agent_room_engine::github::PLACE) {
            return format!("GitHub, {}", agent_room_engine::github::short(repo));
        }
        if let Some(room) = self.rooms.iter().find(|r| r.id == id) {
            return room.name.clone();
        }
        match self.usage.names.get(id) {
            Some(Some(name)) => format!("{name} (archived)"),
            _ => "A deleted room".into(),
        }
    }

    fn task_name(&self, id: &str) -> String {
        let task = self.rooms.iter().flat_map(|room| room.board().or(room.put_away.as_ref()).into_iter().flat_map(|s| &s.tasks)).find(|t| t.id == *id);
        task.map_or_else(|| "A task that is gone".into(), |task| format!("TASK-{} {}", *task.number, task.title))
    }

    pub fn costs_panel(&mut self, room: &Room, window: &mut Window, cx: &mut Context<Self>) -> Div {
        self.follow_usage(room, window, cx);
        let usage = &self.usage;
        let shown = usage.shown.clone();
        let pick = |name: &'static str, shown: &'static str, list: Vec<(SharedString, bool)>, choose: fn(&mut Usage, usize)| self.dropdown(name, shown, list, move |this, at, _, cx| { choose(&mut this.usage, at); cx.notify() }, cx);
        let here = if room.is_workstream() { "This workstream" } else { "This room" };
        let place = pick("Whose use", if usage.everywhere { "All rooms" } else { here }, vec![(here.into(), !usage.everywhere), ("All rooms".into(), usage.everywhere)], |usage, at| usage.everywhere = at == 1);
        let span = pick("Since when", Span::ALL.iter().find(|s| s.0 == usage.span).map_or("", |s| s.1), Span::ALL.iter().map(|(span, name)| ((*name).into(), *span == usage.span)).collect(), |usage, at| usage.span = Span::ALL[at].0);
        let bar = div().flex().gap(px(8.)).child(div().flex_1().min_w_0().child(place)).child(div().flex_1().min_w_0().child(span));
        let panel = div().flex().flex_col().gap(px(22.)).child(bar);
        let Some(shown) = shown else { return panel.child(faint("Adding up…")).child(self.caps(cx)) };
        let figures = &shown.figures;
        let none = figures.total.requests == 0;
        panel
            .when(none, |this| this.child(faint("No requests here yet. The app writes down every request it sends to an agent from now on. Work from before this version isn’t in these figures.")))
            .when(!none, |this| this.child(spent(&figures.total)).child(tokens(&figures.total)).child(self.breakdown(figures, cx)))
            .when(!figures.extra.is_empty(), |this| this.child(extra(figures)))
            .when(!figures.shortened.is_empty(), |this| this.child(self.shortenings(figures, cx)))
            .child(self.limits(&shown.standings, cx))
            .child(self.caps(cx))
            .when(!none, |this| this.child(self.audit(figures, cx)))
    }

    /// The same use, divided in the way the user picked.
    fn breakdown(&self, figures: &Figures, cx: &Context<Self>) -> Div {
        let by = self.usage.by;
        let choices = By::ALL.iter().map(|(one, name)| ((*name).into(), *one == by)).collect();
        let picker = self.dropdown("Divided by", By::ALL.iter().find(|b| b.0 == by).map_or("", |b| b.1), choices, |this, at, _, cx| { this.usage.by = By::ALL[at].0; cx.notify() }, cx);
        let count = figures.groups.len().max(figures.requests.len());
        let open = self.flipped("usage:all");
        // A row for each of thousands of requests would take long to draw.
        let most = if open { 200 } else { FEW };
        let rows: Vec<AnyElement> = if by == By::Request {
            figures.requests.iter().take(most).map(|entry| self.request(entry, cx).into_any_element()).collect()
        } else {
            figures.groups.iter().take(most).map(|group| self.group(group, cx).into_any_element()).collect()
        };
        let empty = match by {
            By::Task => "Nothing here belongs to a task.",
            By::Workstream => "Nothing here belongs to a workstream.",
            _ => "",
        };
        div()
            .child(div().mb(px(4.)).child(picker))
            .when(rows.is_empty() && !empty.is_empty(), |this| this.child(faint(empty).mt(px(6.))))
            .children(rows)
            .when(count > FEW, |this| {
                let label = if open { "Show fewer".to_owned() } else { format!("Show all {}", grouped(count as f64)) };
                this.child(div().flex().mt(px(9.)).child(link("usage-all", label).text_size(px(13.)).on_click(self.flip("usage:all".into(), cx))))
                    .when(open && count > most, |this| this.child(faint(format!("The newest {most} of {} are shown.", grouped(count as f64)))))
            })
    }

    fn group(&self, group: &Group, _: &Context<Self>) -> Div {
        let agent = |id: &ProviderId, name: String| div().flex().items_center().gap(px(8.)).child(mark(id, 15.0)).child(div().min_w_0().truncate().child(name));
        let plain = |name: String| div().truncate().child(name);
        let name = match (self.usage.by, &group.agent) {
            (By::Agent, Some(id)) => agent(id, short_label(id).to_owned()),
            (By::Model, Some(id)) => agent(id, model(&group.key, id)),
            (By::Task, _) => plain(self.task_name(&group.key)),
            (By::Room | By::Workstream, _) => plain(self.room_name(&group.key)),
            (By::Session, _) => {
                let now = self.engine.as_ref().is_some_and(|e| e.meter.ledger.session == group.key);
                let (from, to) = (moment(group.from), moment(group.to));
                plain(if now { format!("Since {from}") } else if from == to { from } else { format!("{from} to {to}") })
            }
            _ => plain(group.key.clone()),
        };
        line(name, summary(&group.totals), &group.totals)
    }

    /// One request. A click shows everything that is known about it, with what the provider reported.
    fn request(&self, entry: &Entry, cx: &Context<Self>) -> Div {
        let key = format!("request:{}", entry.id);
        let open = self.flipped(&key);
        let (amount, about) = priced(entry);
        let totals = Totals::of([&Arc::new(entry.clone())]);
        let tokens = |count: Count| count.known().map_or_else(|| "?".into(), |n| format!("{}{}", if matches!(count, Count::About(_)) { "~" } else { "" }, short(n)));
        let used = if entry.usage.is_missing() { "tokens not reported".into() } else { format!("{} in, {} out{}", tokens(entry.usage.input), tokens(entry.usage.output), totals.cache_hit().map(|s| format!(", {}% cached", percent(s))).unwrap_or_default()) };
        let name = format!("{}, {}", short_label(&entry.agent), entry.purpose.one());
        // The reports stay on the disk. One is read when its request is opened.
        let flip = self.flip(key.clone(), cx);
        let asked = entry.clone();
        let read = cx.listener(move |this, _: &ClickEvent, window, cx| {
            if !this.usage.reports.contains_key(&asked.id) {
                let (entry, id) = (asked.clone(), asked.id.clone());
                this.work(window, cx, move |engine| Ok(engine.meter.ledger.report(&entry).map(|report| format!("{:#}", report.raw))), move |this, report, _, cx| {
                    this.usage.reports.insert(id, report);
                    cx.notify();
                });
            }
        });
        let state = ended(entry).map(|text| div().text_color(c(ASK)).text_size(px(13.)).child(text)).or_else(|| entry.retry().then(|| div().text_color(c(MUTED)).text_size(px(13.)).child(format!("Try {}", entry.attempt))));
        let head = pressable(SharedString::from(key.clone()), name.clone()).aria_expanded(open).flex().items_start().gap(px(12.)).py(px(7.)).line_height(px(20.)).on_click(move |event, window, cx| {
                flip(event, window, cx);
                read(event, window, cx);
            })
            .child(div().flex_1().min_w_0().child(div().flex().items_center().gap(px(8.)).child(mark(&entry.agent, 15.0)).child(div().min_w_0().truncate().child(name))).child(faint(format!("{}, {used}", moment(entry.at)))))
            .child(div().flex_none().flex().flex_col().items_end().child(div().when(!amount.contains('$'), |this| this.text_color(c(FAINT))).child(amount.clone())).children(state));
        let body = open.then(|| {
            let usage = &entry.usage;
            let check = match &entry.check {
                Check::Matches => "Matches the provider’s total".to_owned(),
                Check::NoTotal => "The report has no total to compare with".into(),
                Check::NoReport => "The provider sent no report".into(),
                Check::Differs(why) => why.clone(),
            };
            let raw = self.usage.reports.get(&entry.id).cloned().flatten();
            div().pb(px(10.)).text_size(px(13.))
                .child(row("Model", model(agent_room_core::ledger::plain_model(&entry.model), &entry.agent)))
                .when_some(entry.task.as_ref(), |this, task| this.child(row("Task", self.task_name(task))))
                .when(self.usage.everywhere, |this| this.child(row("Room", self.room_name(&entry.room))))
                .when_some(entry.stands_in_for.as_ref(), |this, id| this.child(row("Stands in for", short_label(id).to_owned())))
                .map(|this| if entry.ended == Ended::CutOff { this.child(faint("The app closed while this request ran, so nobody knows what it used.").py(px(6.))) } else { this.child(row("Took", duration(entry.ms))) })
                .when(entry.retry(), |this| this.child(row("Try", entry.attempt.to_string())))
                .child(row("Input", told(usage.input)))
                .child(row("From cache", told(usage.cached)))
                .child(row("Not from cache", told(usage.uncached())))
                .child(row("Written to cache", told(usage.written)))
                .child(row("Output", told(usage.output)))
                .child(row("Reasoning, part of output", told(usage.reasoning)))
                .when_some(entry.repeated.filter(|n| *n > 0), |this, n| this.child(row("Same as the request before", format!("About {}", grouped(n as f64)))).when_some(entry.reused, |this, reused| this.child(row("Of that, from cache", if reused >= n { "All of it".into() } else if reused > 0 { format!("At least {}%", percent(reused as f64 / n as f64)) } else { "None that is known".into() }))))
                .when_some(entry.saved.filter(|v| *v > 0.0), |this, saved| this.child(row("Saved by the cache", capitalized(&about_usd(saved)))))
                .child(row("Check", check))
                .child(faint(about).mt(px(7.)))
                .children(raw.map(|raw| div().mt(px(7.)).child(faint("What the provider reported")).child(div().id(SharedString::from(format!("raw-{}", entry.id))).mt(px(4.)).max_h(px(220.)).overflow_y_scroll().px(px(11.)).py(px(9.)).rounded(px(8.)).bg(c(WELL)).font_family(mono(cx)).font_weight(CODE).text_size(px(12.)).line_height(px(18.)).text_color(c(SOFT)).child(SelectableText::new(SharedString::from(format!("raw-text-{}", entry.id)), raw)))))
        });
        div().border_b_1().border_color(c(LINE)).child(head).children(body)
    }

    /// Each time a conversation was made shorter.
    fn shortenings(&self, figures: &Figures, cx: &Context<Self>) -> Div {
        let open = self.flipped("usage:shortened");
        let count = figures.shortened.len();
        let rows = figures.shortened.iter().take(if open { 200 } else { 3 }).map(|one| {
            let made = &one.made;
            let who = made.agent.as_ref().map(|id| format!(", {}", short_label(id))).unwrap_or_default();
            div().py(px(7.)).border_b_1().border_color(c(LINE)).line_height(px(20.))
                .child(div().flex().justify_between().gap(px(12.)).child(div().min_w_0().child(made.way.label())).child(div().flex_none().text_color(c(FAINT)).text_size(px(13.)).child(moment(made.at))))
                .child(div().text_color(c(SOFT)).child(change(made)))
                .child(faint(format!("{}{who}. {}", if made.automatic { "Automatic" } else { "Asked for by you" }, capitalized(&details(made, one.used.as_ref())))))
        });
        let removed: Vec<u64> = figures.shortened.iter().filter_map(|s| s.made.removed().known()).collect();
        let sizes = if removed.is_empty() { String::new() } else { format!(", about {} tokens removed", grouped(removed.iter().sum::<u64>() as f64)) };
        div().child(heading("Compaction")).child(faint(format!("{} {}{sizes}.", grouped(count as f64), if count == 1 { "time" } else { "times" })))
            .children(rows)
            .when(count > 3, |this| this.child(div().flex().mt(px(9.)).child(link("usage-shortened", if open { "Show fewer".to_owned() } else { format!("Show all {count}") }).text_size(px(13.)).on_click(self.flip("usage:shortened".into(), cx)))))
    }

    /// What each agent on a plan may use: its plan's own limits, and the user's.
    fn limits(&self, standings: &HashMap<ProviderId, Standing>, cx: &Context<Self>) -> Div {
        let settings = &self.settings;
        let warning = settings.usage_warning().unwrap_or(0.0);
        let warn = {
            let shown = WARNINGS.iter().find(|w| w.0 == warning).map_or_else(|| format!("At {warning}%"), |w| w.1.to_owned());
            self.dropdown("Warn me", shown, WARNINGS.iter().map(|(at, name)| ((*name).into(), *at == warning)).collect(), |this, at, window, cx| {
                this.change_limits(window, cx, move |limits| limits.warn_percent = Some(WARNINGS[at].0.into()));
            }, cx)
        };
        let agents = PROVIDERS.iter().zip(&self.fields.limits).filter(|(id, _)| settings.providers.get(id).is_some_and(|cfg| cfg.enabled && cfg.mode == ConnectionMode::Cli)).map(|(id, field)| {
            let standing = standings.get(id).cloned().unwrap_or_default();
            let limit = settings.usage_limits.as_ref().and_then(|l| l.agents.get(id)).cloned().unwrap_or_default();
            let name = short_label(id);
            let hours = if *limit.hours > 0.0 { *limit.hours } else { WINDOWS[0].0 };
            let (wide, stops) = (id.clone(), id.clone());
            let window_picker = self.dropdown(format!("{name} limit window"), WINDOWS.iter().find(|w| w.0 == hours).map_or_else(|| format!("{hours} hours"), |w| w.1.to_owned()), WINDOWS.iter().map(|(h, name)| ((*name).into(), *h == hours)).collect(), move |this, at, window, cx| {
                let id = wide.clone();
                this.change_limits(window, cx, move |limits| limits.agents.entry(id.clone()).or_default().hours = WINDOWS[at].0.into());
            }, cx);
            let plan = standing.plan.map(|(at, windows)| div().flex().flex_col().gap(px(9.)).mt(px(8.)).children(windows.into_iter().map(|w| {
                // A window that began again since then says nothing about now.
                let over = w.resets_at.is_some_and(|resets| (resets as f64) * 1000.0 < now_ms());
                let share = f64::from(w.percent);
                let state = if over { "Began again since then".to_owned() } else { format!("{}% used", w.percent) };
                let resets = w.resets_at.filter(|_| !over).map(|at| format!("Resets {}. ", until(at as f64 * 1000.0 - now_ms()))).unwrap_or_default();
                div().child(div().flex().justify_between().gap(px(12.)).child(capitalized(&window_label(&w.name))).child(state)).child(meter(if over { 0.0 } else { share }, color(share)).mt(px(5.))).child(faint(format!("{resets}As {name} reported at {}.", moment(at))).mt(px(4.)))
            })));
            let mine = (*limit.tokens > 0.0).then(|| {
                let share = standing.used as f64 / *limit.tokens * 100.0;
                let frees = standing.frees.map(|at| format!(" There is room again {}.", until(at - now_ms()))).unwrap_or_default();
                let id = stops.clone();
                let toggle = named(div().id(SharedString::from(format!("stop-at-{name}"))), &SharedString::from(format!("Stop {name} at the limit"))).role(Role::Switch).aria_label(format!("Stop {name} at the limit")).tab_index(0).focus_visible(ring).cursor_pointer().flex().items_center().justify_between().gap(px(14.)).mt(px(9.)).text_color(c(SOFT)).child(div().flex_1().min_w_0().child("Send nothing more at the limit")).child(switch(limit.stop, false)).on_click(cx.listener(move |this, _, window, cx| {
                    let id = id.clone();
                    this.change_limits(window, cx, move |limits| limits.agents.entry(id.clone()).or_default().stop ^= true);
                }));
                div().mt(px(9.)).child(meter(share, color(share))).child(faint(format!("{} of {} new tokens used, {}%.{frees}", grouped(standing.used as f64), grouped(*limit.tokens), percent(share / 100.0))).mt(px(5.))).child(toggle)
            });
            div().py(px(11.)).border_b_1().border_color(c(LINE)).line_height(px(20.))
                .child(div().flex().items_center().gap(px(8.)).child(mark(id, 15.0)).child(name.to_owned()))
                .children(plan)
                .child(faint("Your own limit, in new tokens").mt(px(10.)))
                .child(div().flex().items_center().gap(px(8.)).mt(px(6.)).child(div().flex_1().min_w_0().child(well(Input::new(field.state()).aria_label(format!("{name} token limit"))).h(px(33.)))).child(div().text_color(c(MUTED)).child("in")).child(div().w(px(116.)).flex_none().child(window_picker)))
                .children(mine)
        });
        let agents: Vec<_> = agents.collect();
        div()
            .child(heading("Limits for agents on a plan"))
            .child(faint("New tokens are input that didn’t come from a cache, and all output. Write a limit as 2,000,000, 500K or 2M. Leave it empty for none."))
            .child(div().flex().items_center().justify_between().gap(px(12.)).mt(px(10.)).child(div().flex_1().min_w_0().child("Warn me before a limit")).child(div().w(px(116.)).flex_none().child(warn)))
            .map(|this| if agents.is_empty() { this.child(faint("No agent here works through a plan. Paid APIs have spending caps instead.").mt(px(9.))) } else { this.children(agents) })
    }

    /// Changes the user's limits. What counts towards them is looked up again once they are saved.
    pub fn change_limits(&mut self, window: &mut Window, cx: &mut Context<Self>, change: impl Fn(&mut UsageLimits) + Send + 'static) {
        self.change_settings(window, cx, move |settings| change(settings.usage_limits.get_or_insert_default()));
    }

    /// Caps on what paid APIs may cost, and who stands in for whom.
    fn caps(&self, cx: &Context<Self>) -> Div {
        let words = |text: String| div().text_size(px(13.5)).line_height(px(20.)).text_color(c(MUTED)).child(text);
        let cap = |label: &'static str, field: &crate::console::Line| div().flex_1().min_w_0().child(words(label.into()).mb(px(7.))).child(well(Input::new(field.state()).aria_label(label)).h(px(33.)));
        let rows = PROVIDERS.iter().zip(&self.fields.orders).filter_map(|(id, order)| Some((self.settings.providers.get(id)?, self.costs.by_provider.get(id)?, order)));
        div()
            .flex()
            .flex_col()
            .gap(px(22.))
            .child(
                div()
                    .child(
                        div().flex().items_end().justify_between().gap(px(12.)).mb(px(12.))
                            .child(div().child(words("Paid APIs since reset".into())).child(div().text_size(px(23.)).line_height(px(31.)).child(usd(*self.costs.total_cost_usd))))
                            .child(small("reset-costs", "Reset counter", false).child(icon(glyph::ROTATE_CCW, 13.0, TEXT)).child("Reset counter").tooltip(tip("Sets what counts towards the caps back to zero. The figures above stay.")).on_click(cx.listener(|this, _, window, cx| this.work(window, cx, |engine| engine.reset_costs(), |this, costs, _, cx| {
                                this.costs = costs.into();
                                cx.notify();
                            })))),
                    )
                    .child(div().flex().gap(px(9.)).mb(px(10.)).child(cap("Session cap ($)", &self.fields.session_cap)).child(cap("Cap for each task ($)", &self.fields.task_cap)))
                    .child(words("Set 0 for no cap. Requests reserve an estimate before they start. Actual charges may differ. Models without a listed price count at a high rate, so a cap may stop a run early. Work on plans is not counted here.".into())),
            )
            .child(div().child(heading("Usage and fallback order")).children(rows.map(|(cfg, used, order)| {
                let label = format!("{} fallback order", short_label(&cfg.id));
                div()
                    .flex()
                    .items_center()
                    .gap(px(13.))
                    .py(px(9.))
                    .border_b_1()
                    .border_color(c(LINE))
                    .child(mark(&cfg.id, 16.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().flex().items_baseline().gap(px(5.)).child(short_label(&cfg.id).to_owned()).child(div().text_size(px(12.5)).text_color(c(FAINT)).child(cfg.mode.as_str().to_uppercase())))
                            .child(words(format!("{}, {} tokens, {}", if *used.requests == 1.0 { "1 request".to_owned() } else { format!("{} requests", grouped(*used.requests)) }, grouped(*used.input_tokens + *used.output_tokens), usd(*used.cost_usd))).text_size(px(13.))),
                    )
                    .child(div().flex_none().flex().items_center().gap(px(10.)).text_size(px(13.5)).text_color(c(MUTED)).child("Order").child(div().w(px(46.)).child(well(Input::new(order.state()).aria_label(label)).h(px(30.)))))
            })))
    }

    /// Whether the app's figures agree with what the providers reported.
    fn audit(&self, figures: &Figures, cx: &Context<Self>) -> Div {
        let differs = &figures.audit.differs;
        let open = self.flipped("usage:differs");
        div()
            .child(heading("Checked against the providers"))
            .child(faint(checked(&figures.audit)))
            .when(!differs.is_empty(), |this| {
                this.child(div().flex().mt(px(6.)).child(link("usage-differs", if open { "Hide the differences" } else { "Show the differences" }).text_size(px(13.)).on_click(self.flip("usage:differs".into(), cx))))
                    .when(open, |this| this.children(differs.iter().rev().take(50).map(|(_, why)| faint(why.clone()).py(px(5.)).border_b_1().border_color(c(LINE)))))
            })
            .when(figures.damaged > 0, |this| this.child(faint(format!("{} of the record could not be read and {} left out.", if figures.damaged == 1 { "1 line".to_owned() } else { format!("{} lines", figures.damaged) }, if figures.damaged == 1 { "is" } else { "are" })).text_color(c(ASKS)).mt(px(6.))))
            .when_some(figures.problem.clone(), |this, problem| this.child(faint(format!("New requests can’t be written down: {problem}")).text_color(c(ASKS)).mt(px(6.))))
    }
}

/// A limit gets a colour when it is nearly full.
fn color(share: f64) -> u32 {
    if share >= 95.0 { BAD } else if share >= 80.0 { ASK } else { PAPER }
}

/// What was charged, and apart from that what work on plans would have cost.
fn spent(total: &Totals) -> Div {
    let tile = |title: &'static str, value: String, quiet: bool, notes: Vec<String>| {
        div().py(px(10.)).border_b_1().border_color(c(LINE)).child(div().text_size(px(13.5)).text_color(c(MUTED)).child(title)).child(div().text_size(px(23.)).line_height(px(31.)).when(quiet, |this| this.text_color(c(MUTED))).child(value)).children(notes.into_iter().map(faint))
    };
    let requests = |n: u64| if n == 1 { "1 request".to_owned() } else { format!("{} requests", grouped(n as f64)) };
    let count = |money| total.paid.get(&money).copied().unwrap_or(0);
    use agent_room_core::ledger::Money::*;
    let mut charges = Vec::new();
    if let Some(usd_) = total.charged() {
        charges.push(format!("{} reported by the provider, for {}.", usd(usd_), requests(count(Charged))));
    }
    if let Some(usd_) = total.billed() {
        charges.push(format!("{} estimated from list prices, for {}.", usd(usd_), requests(count(Billed))));
    }
    if total.unlisted > 0 {
        charges.push(format!("{} used a model without a listed price, so a high one was assumed.", requests(total.unlisted)));
    }
    let on_plans = count(Worth) + count(WorthAbout);
    let mut worth = Vec::new();
    if on_plans > 0 {
        worth.push("Not charged. Your plans cover it.".to_owned());
        if count(Worth) > 0 {
            worth.push(format!("{} as the agent reported, for {}.", usd(total.usd.get(&Worth).copied().unwrap_or(0.0)), requests(count(Worth))));
        }
        if count(WorthAbout) > 0 {
            worth.push(format!("{} estimated from list prices, for {}.", usd(total.usd.get(&WorthAbout).copied().unwrap_or(0.0)), requests(count(WorthAbout))));
        }
    }
    let unknown = total.unpriced();
    if charges.is_empty() {
        charges.push("No paid API was used here.".into());
    }
    div()
        .child(tile("Paid APIs", paid(total).map_or_else(|| "$0".into(), usd), paid(total).is_none(), charges))
        .when(on_plans > 0, |this| this.child(tile("Plan work at API prices", worth_of(total).map_or_else(|| "Not known".into(), |text| capitalized(&text)), false, worth)))
        .when(unknown > 0, |this| this.child(faint(format!("{} without a known price {} in neither amount. An agent on its default model may not say which one it used. Choose a model for it in Settings to see a price.", requests(unknown), if unknown == 1 { "is" } else { "are" })).mt(px(8.))))
}

/// What was read and written, and what of it came from a cache.
fn tokens(total: &Totals) -> Div {
    let dot = |color: u32| div().size(px(8.)).flex_none().rounded(px(3.)).bg(c(color));
    let one = |name: &'static str, sum: &Sum, swatch: Option<u32>, part: bool, aside: Option<String>| {
        let (value, note) = said(sum);
        let known = sum.known().is_some();
        div().py(px(6.)).border_b_1().border_color(c(LINE)).line_height(px(20.))
            .child(div().flex().items_center().gap(px(8.)).when(part, |this| this.pl(px(14.))).children(swatch.map(dot)).child(div().flex_1().min_w_0().when(part, |this| this.text_color(c(MUTED))).child(name)).children(aside.map(|text| div().text_color(c(MUTED)).child(text))).child(div().flex_none().when(!known, |this| this.text_color(c(FAINT))).child(value)))
            .children(note.map(|text| faint(text).when(part, |this| this.pl(px(14.)))))
    };
    let (cached, written, uncached) = (total.cached.tokens, total.written.tokens, total.uncached.tokens);
    let parts = [(cached, PAPER), (written.min(uncached), 0x8f8f98), (uncached.saturating_sub(written), 0x4b4b53)];
    let hit = total.cache_hit();
    let bar = hit.map(|_| div().flex().gap(px(2.)).h(px(8.)).my(px(10.)).children(parts.into_iter().filter(|(n, _)| *n > 0).map(|(n, color)| {
        let mut part = div().h_full().min_w(px(3.)).rounded(px(3.)).bg(c(color));
        part.style().flex_grow = Some(n as f32);
        part.style().flex_basis = Some(px(0.).into());
        part
    })));
    let share = |n: u64| Some(format!("{}%", percent(n as f64 / total.cache_input as f64))).filter(|_| total.cache_input > 0);
    let again = (total.reusable > 0).then(|| {
        let served = if total.reused >= total.reusable { "They all came from a cache.".into() } else if total.reused > 0 { format!("At least {}% of them came from a cache.", percent(total.reused as f64 / total.reusable as f64)) } else { "None of them are known to have come from a cache.".into() };
        format!("About {} tokens were sent again because agents work in steps. {served}", grouped(total.reusable as f64))
    });
    div()
        .child(heading("Tokens"))
        .child(one("Input", &total.input, None, false, None))
        .children(bar)
        .child(one("From cache", &total.cached, hit.map(|_| PAPER), true, share(cached)))
        .child(one("Not from cache", &total.uncached, hit.map(|_| 0x4b4b53), true, share(uncached)))
        .child(one("Written to cache, part of that", &total.written, hit.filter(|_| written > 0).map(|_| 0x8f8f98), true, None))
        .child(one("Output", &total.output, None, false, None))
        .child(one("Reasoning, part of output", &total.reasoning, None, true, None))
        .when_some(total.saved, |this, saved| this.child(row("Saved by the cache", if saved >= 0.0 { capitalized(&about_usd(saved)) } else { format!("Cost {} more so far", usd(-saved)) })))
        .children(again.map(|text| faint(text).mt(px(8.))))
}

/// Work that only kept the other work going.
fn extra(figures: &Figures) -> Div {
    let all = figures.total.input.tokens + figures.total.output.tokens;
    let part = figures.overhead.input.tokens + figures.overhead.output.tokens;
    let share = if all > 0 { format!("{}% of all tokens went into work around the work itself. ", percent(part as f64 / all as f64)) } else { String::new() };
    div().child(heading("Extra work")).child(faint(format!("{share}A review that was tried again is in two rows."))).children(figures.extra.iter().map(|(name, totals)| line(div().child(*name), summary(totals), totals)))
}

impl Fields {
    /// The limits that were written, for each agent whose limit is different now.
    pub fn written_limits(&mut self, cx: &App) -> Vec<(ProviderId, f64)> {
        PROVIDERS.iter().zip(&mut self.limits).filter_map(|(id, field)| Some((id.clone(), typed(&field.changed(cx)?.1)))).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_room_core::ledger::{Money, Way};
    use std::prelude::v1::test;

    #[test]
    fn tells_what_a_compaction_did_and_cost() {
        let made = Compaction { ms: 12_000.0, before: Count::About(41_200), after: Count::About(6300), kept: vec!["3 rules word for word".into()], ..Default::default() };
        let used = Totals::of([&Arc::new(Entry { usage: agent_room_core::usage::Usage { input: Count::Exact(9000), output: Count::Exact(400), ..Default::default() }, money: Money::Worth, usd: Some(0.0312), ..Default::default() })]);
        assert_eq!(change(&made), "About 41,200 → 6,300 tokens");
        assert_eq!(details(&made, Some(&used)), "about 34,900 tokens removed, took 12s, the summary used 1 request, 9.0K in, 400 out, worth $0.031. Kept: 3 rules word for word.");
        let own = Compaction { way: Way::Own, before: Count::Exact(150_000), ..Default::default() };
        assert_eq!((change(&own).as_str(), details(&own, None).as_str()), ("150,000 tokens before. The size after isn’t reported", "its cost is part of the agent’s turn and isn’t reported on its own."));
    }
}
