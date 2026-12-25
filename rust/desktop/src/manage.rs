//! Each agent's account, limits, models, health and abilities, as the agent itself reports them.
//! Mirrors `src/components/AgentsManager.tsx` and `AgentCliPanel.tsx`.

use crate::format::{date_time, moment, until};
use crate::glyphs as glyph;
use crate::icons::{icon, mark, spinner};
use crate::menu::{button, small, switch, tick};
use crate::settings::{PROBLEM, Page, Prefs, words};
use crate::theme::*;
use crate::window::{RoomWindow, mono, pressable, tip};
use agent_room_agents::accounts::{Account, AgentModel, Limit, ModelList, SignIn, Support, abilities, program_name};
use agent_room_agents::sessions::{self, Session, Source};
use agent_room_agents::updates::{CliUpdate, State};
use agent_room_agents::{CliStatus, TestResult};
use agent_room_core::catalog::{PROVIDERS, meta, picker_models, short_label};
use agent_room_core::model::*;
use agent_room_core::rooms::now_ms;
use agent_room_core::secrets::KeyStatus;
use agent_room_engine::Trouble;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    Account,
    Models,
    Health,
    Abilities,
}

/// What was read so far. A missing answer inside means that it is being read.
pub struct Manage {
    selected: ProviderId,
    tab: Tab,
    /// By connection, so that another command or mode is read again. The flag says whether the limits were asked for.
    accounts: HashMap<(String, bool), Option<Account>>,
    models: HashMap<String, Option<ModelList>>,
    tests: HashMap<ProviderId, Option<TestResult>>,
    sessions: HashMap<Source, Option<Vec<Session>>>,
    importing: bool,
    /// Asks before running the update that is shown.
    confirm: Option<ProviderId>,
}

impl Manage {
    pub fn new(selected: ProviderId) -> Self {
        Manage { selected, tab: Tab::Account, accounts: HashMap::new(), models: HashMap::new(), tests: HashMap::new(), sessions: HashMap::new(), importing: false, confirm: None }
    }

    pub fn choose(&mut self, id: ProviderId) {
        self.selected = id;
        self.confirm = None;
    }

    fn account(&self, key: &str) -> Option<&Account> {
        [true, false].into_iter().find_map(|usage| self.accounts.get(&(key.to_owned(), usage))?.as_ref())
    }

    fn reading(&self, key: &str) -> bool {
        [true, false].into_iter().any(|usage| matches!(self.accounts.get(&(key.to_owned(), usage)), Some(None)))
    }
}

/// Whether the program found for Gemini is Antigravity.
pub fn cli_is_agy(clis: &[CliStatus]) -> bool {
    clis.iter().find(|cli| cli.provider_id == ProviderId::Gemini).and_then(|cli| cli.path.as_ref()).is_some_and(|path| agent_room_agents::find::is_agy(path.as_ref()))
}

fn key(config: &ProviderConfig) -> String {
    [config.id.as_str(), config.mode.as_str(), config.cli_path.as_deref().unwrap_or_default(), config.base_url.as_deref().unwrap_or_default()].join("\u{1f}")
}

fn by_program(config: &ProviderConfig) -> bool {
    config.mode == ConnectionMode::Cli && meta(&config.id).is_some_and(|m| m.supports_cli())
}

#[derive(Clone, Copy, PartialEq)]
enum Tone {
    Good,
    Warning,
    Bad,
    Unknown,
}

fn tone_icon(tone: Tone) -> Svg {
    let (glyph, color) = match tone {
        Tone::Good => (glyph::CIRCLE_CHECK, LIVE),
        Tone::Warning => (glyph::TRIANGLE_ALERT, ASK),
        Tone::Bad => (glyph::CIRCLE_X, BAD),
        Tone::Unknown => (glyph::CIRCLE_HELP, FAINT),
    };
    icon(glyph, 15.0, color)
}

fn block() -> Div {
    div().flex().flex_col().gap(px(11.)).pt(px(15.)).pb(px(13.))
}

fn title(text: impl Into<SharedString>) -> Div {
    div().text_size(px(15.)).font_weight(FontWeight::MEDIUM).child(text.into())
}

fn fine(text: impl Into<SharedString>) -> Div {
    words(FAINT, text).text_size(px(13.))
}

fn fact(name: &'static str, value: Option<&str>) -> Div {
    let value = value.unwrap_or("—").to_owned();
    div().flex_1().min_w_0().child(words(MUTED, name)).child(div().id(name).truncate().tooltip(tip(value.clone())).child(value))
}

/// How full a limit is.
pub fn meter(share: f64, color: u32) -> Div {
    div().h(px(4.)).w_full().overflow_hidden().rounded(px(2.)).bg(c(EDGE)).child(div().h_full().w(relative((share / 100.0).clamp(0.0, 1.0) as f32)).rounded(px(2.)).bg(c(color)))
}

fn limit_row(limit: &Limit) -> Div {
    let share = limit.share();
    let color = match share {
        Some(share) if share >= 95.0 => BAD,
        Some(share) if share >= 80.0 => ASK,
        _ => PAPER,
    };
    let amount = match (limit.used, limit.left) {
        (Some(used), _) => format!("{used:.0}% used"),
        (_, Some(left)) => format!("{left:.0}% left"),
        _ => "Not reported".into(),
    };
    let reset = limit.resets_at.map(|at| format!("Resets {} · {}", moment(at), until(at - now_ms()))).or_else(|| Some(format!("Resets {}", limit.reset_text.as_ref()?))).unwrap_or_else(|| "No reset time reported".into());
    let name = limit.scope.as_ref().map_or_else(|| limit.label.clone(), |scope| format!("{} · {scope}", limit.label));
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .pb(px(5.))
        .child(div().flex().justify_between().gap(px(12.)).child(name).child(div().when(color != PAPER, |this| this.text_color(c(color))).child(amount)))
        .child(meter(share.unwrap_or(0.0), color))
        .child(words(MUTED, reset).text_size(px(13.)))
}

/// Small print a program wrote.
fn output(id: &'static str, text: String, cx: &App) -> Stateful<Div> {
    div().id(id).max_h(px(190.)).overflow_y_scroll().px(px(12.)).py(px(10.)).rounded(px(8.)).bg(c(WELL)).font_family(mono(cx)).text_size(px(12.5)).line_height(px(19.5)).text_color(c(SOFT)).child(text)
}

fn update_state(cli: &CliUpdate) -> (String, u32) {
    match cli.state {
        State::Checking => ("Checking…".into(), MUTED),
        State::Waiting => ("Waiting for agents".into(), ASK),
        State::Updating => (if cli.found { "Updating…" } else { "Installing…" }.into(), LIVE),
        State::Failed => (if cli.found { "Update failed" } else { "Install failed" }.into(), PROBLEM),
        _ if cli.checked_at.is_none() => ("Not checked yet".into(), MUTED),
        _ if !cli.found => ("Not installed".into(), MUTED),
        _ if cli.ready() => (format!("Update available · {}", cli.latest.as_deref().unwrap_or_default()), LIVE),
        State::Updated => ("Updated".into(), LIVE),
        _ if cli.latest.is_some() && cli.installed.is_some() => ("Up to date".into(), LIVE),
        _ => ("Newest version unknown".into(), MUTED),
    }
}

impl RoomWindow {
    /// Reads what the open page needs and doesn't have yet: every agent's sign-in, and the limits or models of the
    /// one that is open.
    pub fn read_accounts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prefs) = &self.prefs else { return };
        let (selected, tab) = (prefs.manage.selected.clone(), prefs.manage.tab);
        let found = |id: &ProviderId| self.clis.iter().any(|cli| cli.provider_id == *id && cli.available);
        let mut wanted = Vec::new();
        for id in PROVIDERS {
            let config = prefs.agent(id, cx);
            if by_program(&config) && (*id == selected || found(id)) {
                let usage = *id == selected && matches!(tab, Tab::Account | Tab::Health);
                let known = prefs.manage.accounts.contains_key(&(key(&config), true)) || (!usage && prefs.manage.accounts.contains_key(&(key(&config), false)));
                if !known {
                    wanted.push((config, usage));
                }
            }
        }
        let config = prefs.agent(&selected, cx);
        let models = matches!(tab, Tab::Models | Tab::Health) && !prefs.manage.models.contains_key(&key(&config));
        for (config, usage) in wanted {
            self.read_account(config, usage, window, cx);
        }
        if models {
            self.read_models(config, window, cx);
        }
        cx.notify();
    }

    fn read_account(&mut self, config: ProviderConfig, usage: bool, window: &mut Window, cx: &mut Context<Self>) {
        let place = (key(&config), usage);
        self.pref(cx, |prefs| drop(prefs.manage.accounts.insert(place.clone(), None)));
        self.work(window, cx, move |engine| Ok(engine.brain().account(&config, usage)), |this, account, _, cx| this.pref(cx, |prefs| drop(prefs.manage.accounts.insert(place, Some(account)))));
        self.start_clock(window, cx);
    }

    fn read_models(&mut self, config: ProviderConfig, window: &mut Window, cx: &mut Context<Self>) {
        let place = key(&config);
        let typed = self.prefs.as_ref().and_then(|prefs| prefs.typed_key(&config.id, cx));
        self.pref(cx, |prefs| drop(prefs.manage.models.insert(place.clone(), None)));
        self.work(window, cx, move |engine| {
            let key = typed.or_else(|| engine.store.api_key(&config.id));
            Ok(engine.brain().own_models(&config, key.as_deref()))
        }, |this, list, _, cx| this.pref(cx, |prefs| drop(prefs.manage.models.insert(place, Some(list)))));
        self.start_clock(window, cx);
    }

    pub fn check_updates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(updater) = self.updater.clone() else { return };
        let settings = self.prefs.as_ref().map_or_else(|| self.settings.as_ref().clone(), |prefs| prefs.written(cx));
        // This can take a while on a slow connection, so it has its own thread.
        std::thread::spawn(move || updater.check(&settings));
        self.start_clock(window, cx);
    }

    fn run_update(&mut self, id: ProviderId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(updater) = self.updater.clone() else { return };
        let settings = self.settings.as_ref().clone();
        self.pref(cx, |prefs| prefs.manage.confirm = None);
        let (tell, told) = async_channel::bounded(1);
        std::thread::spawn(move || drop(tell.send_blocking(updater.update(&id, &settings))));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Err(problem)) = told.recv().await else { return };
            this.update(cx, |this, cx| {
                this.pref(cx, |prefs| prefs.failure = Some(problem));
            })
            .ok();
        })
        .detach();
        self.start_clock(window, cx);
    }

    /// Whether something here turns while it is read.
    pub fn managing(&self) -> bool {
        use agent_room_agents::release::Step;
        matches!(self.update.step, Step::Checking | Step::Downloading(_))
            || self.updates.iter().any(|cli| matches!(cli.state, State::Checking | State::Updating | State::Waiting))
            || self.prefs.as_ref().is_some_and(|prefs| {
                let manage = &prefs.manage;
                manage.accounts.values().any(Option::is_none) || manage.models.values().any(Option::is_none) || manage.tests.values().any(Option::is_none) || manage.sessions.values().any(Option::is_none) || manage.importing || prefs.busy()
            })
    }

    fn line(&self, prefs: &Prefs, id: &ProviderId, cx: &App) -> String {
        let config = prefs.agent(id, cx);
        if !config.enabled {
            return "Off".into();
        }
        if !by_program(&config) {
            return if *id == ProviderId::Ollama { "Local server" } else if prefs.saved_key(id) == KeyStatus::Missing { "No API key" } else { "API key saved" }.into();
        }
        if !self.clis.iter().any(|cli| cli.provider_id == *id && cli.available) {
            return "CLI not found".into();
        }
        let key = key(&config);
        match prefs.manage.account(&key) {
            Some(account) => account.identity.clone().unwrap_or_else(|| {
                match account.state {
                    SignIn::In => "Signed in",
                    SignIn::Out => "Signed out",
                    SignIn::Unknown => "Sign-in unknown",
                    SignIn::Missing => "CLI not found",
                    SignIn::Error => "Status unavailable",
                }
                .into()
            }),
            None => if prefs.manage.reading(&key) { "Checking…" } else { "CLI found" }.into(),
        }
    }

    pub fn manage_page(&self, cx: &Context<Self>) -> Div {
        let Some(prefs) = &self.prefs else { return div() };
        let id = prefs.manage.selected.clone();
        let config = prefs.agent(&id, cx);
        let agents = PROVIDERS.iter().map(|agent| {
            let chosen = *agent == id;
            let on = prefs.draft.providers.get(agent).is_some_and(|p| p.enabled);
            let newer = self.updates.iter().any(|cli| cli.id == *agent && cli.ready());
            let own = agent.clone();
            pressable(SharedString::from(format!("manage-{agent}")), short_label(agent).to_owned())
                .flex()
                .items_center()
                .gap(px(12.))
                .px(px(11.))
                .py(px(8.))
                .rounded(px(9.))
                .when(chosen, |this| this.bg(c(HOVER)))
                .when(!chosen, |this| this.hover(|s| s.bg(rgba(0xffffff06))))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.pref(cx, |prefs| prefs.manage.choose(own.clone()));
                    this.read_accounts(window, cx);
                }))
                .child(mark(agent, 18.0).when(!on, |this| this.opacity(0.6)))
                .child(div().flex_1().min_w_0().when(!on, |this| this.opacity(0.6)).child(short_label(agent).to_owned()).child(div().truncate().text_size(px(13.)).text_color(c(MUTED)).child(self.line(prefs, agent, cx))))
                .when(newer, |this| this.child(div().size(px(7.)).rounded_full().bg(c(LIVE))))
        });
        let program = by_program(&config);
        let name = if program { program_name(&id, cli_is_agy(&self.clis)) } else { meta(&id).map_or("", |m| m.label) };
        let tabs = [(Tab::Account, "Account"), (Tab::Models, "Models"), (Tab::Health, "Health"), (Tab::Abilities, "Abilities & import")].map(|(tab, label)| {
            let on = prefs.manage.tab == tab;
            pressable(label, label).h(px(36.)).flex().items_center().border_b_1().border_color(if on { c(TEXT) } else { transparent_black() }).text_color(c(if on { TEXT } else { MUTED })).hover(|s| s.text_color(c(TEXT))).child(label).on_click(cx.listener(move |this, _, window, cx| {
                this.pref(cx, |prefs| prefs.manage.tab = tab);
                this.read_accounts(window, cx);
            }))
        });
        let body = match prefs.manage.tab {
            Tab::Account => self.account_tab(prefs, &config, name, cx),
            Tab::Models => self.models_tab(prefs, &config, name, cx),
            Tab::Health => self.health_tab(prefs, &config, name, cx),
            Tab::Abilities => self.abilities_tab(prefs, &config, cx),
        };
        let kind = format!("{}{}", if program { "Local CLI" } else { "API" }, if config.enabled { "" } else { ", off" });
        div().flex().gap(px(28.)).child(div().w(px(196.)).flex_none().ml(px(-9.)).flex().flex_col().gap(px(3.)).children(agents)).child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(13.))
                        .min_h(px(42.))
                        .child(mark(&id, 22.0))
                        .child(div().flex().flex_1().min_w_0().items_baseline().gap(px(9.)).text_size(px(16.)).font_weight(FontWeight::MEDIUM).child(name).child(words(MUTED, kind).font_weight(FontWeight::NORMAL)))
                        .child(button("edit-connection", "Edit connection", false).child("Edit connection").on_click(cx.listener(|this, _, window, cx| this.open_page(Page::Agents, window, cx)))),
                )
                .child(div().flex().flex_wrap().gap_x(px(22.)).mt(px(7.)).mb(px(4.)).border_b_1().border_color(c(LINE)).children(tabs))
                .children(body),
        )
    }

    fn turning(&self, text: impl Into<SharedString>) -> Div {
        div().flex().items_center().gap(px(9.)).child(spinner(14.0, self.beat)).child(words(MUTED, text))
    }

    fn account_tab(&self, prefs: &Prefs, config: &ProviderConfig, name: &'static str, cx: &Context<Self>) -> Vec<Div> {
        let id = &config.id;
        if !by_program(config) {
            if *id == ProviderId::Ollama {
                let address = config.base_url.as_deref().unwrap_or("http://127.0.0.1:11434");
                return vec![block().child(title("Local server")).child(words(MUTED, format!("Ollama runs on this computer at {address}. It has no account or usage limits.")))];
            }
            let saved = match prefs.saved_key(id) {
                KeyStatus::Saved(masked) => format!("Saved: {masked}"),
                KeyStatus::Locked => "Saved, but it can’t be read here.".into(),
                KeyStatus::Missing => "No API key saved.".into(),
            };
            let switchable = meta(id).is_some_and(|m| m.supports_cli());
            return vec![
                block()
                    .child(title("API key"))
                    .child(words(MUTED, format!("{saved} Change it on the Agents page.")))
                    .child(words(MUTED, "API use is billed per request, so there are no plan limits to show. The app tracks spending under Costs."))
                    .when(switchable, |this| this.child(words(MUTED, format!("Switch {} to CLI mode to see the signed-in account and its plan limits.", short_label(id))))),
            ];
        }
        let key = key(config);
        let (account, reading) = (prefs.manage.account(&key), prefs.manage.reading(&key));
        let (badge, tone) = match account.map(|a| a.state) {
            None if reading => ("Checking…", Tone::Unknown),
            Some(SignIn::In) => ("Signed in", Tone::Good),
            Some(SignIn::Out) => ("Signed out", Tone::Bad),
            Some(SignIn::Missing) => ("Not installed", Tone::Bad),
            Some(SignIn::Error) => ("Could not check", Tone::Bad),
            _ => ("Unknown", Tone::Unknown),
        };
        let color = match tone {
            Tone::Good => LIVE,
            Tone::Bad => PROBLEM,
            _ => MUTED,
        };
        let again = config.clone();
        let get = |field: fn(&Account) -> &Option<String>| account.and_then(|a| field(a).as_deref());
        let who = block()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .child(title("Account"))
                    .child(div().flex_1().flex().items_center().gap(px(6.)).child(tone_icon(tone)).child(words(color, badge)))
                    .child(small("check-account", "Check again", false).when(reading, |this| this.child(spinner(13.0, self.beat))).child("Check again").when(!reading, |this| this.on_click(cx.listener(move |this, _, window, cx| this.read_account(again.clone(), true, window, cx))))),
            )
            .child(div().flex().gap(px(34.)).child(fact("Signed in as", get(|a| &a.identity)).flex_grow(1.8)).child(fact("Method", get(|a| &a.method))).child(fact("Plan", get(|a| &a.plan))))
            .children(account.filter(|a| !a.detail.is_empty()).map(|a| words(if a.state == SignIn::Error { PROBLEM } else { MUTED }, a.detail.clone())))
            .children(account.and_then(|a| a.sign_in).map(|command| {
                div().flex().items_center().gap(px(10.)).text_color(c(SOFT)).child("Sign in from a terminal:").child(div().px(px(9.)).py(px(4.)).rounded(px(6.)).bg(c(WELL)).text_color(c(TEXT)).font_family(mono(cx)).text_size(px(13.)).child(command)).child(self.copy_button("copy-sign-in".into(), "Copy the command", command, cx))
            }))
            .child(fine(format!("{name} reports this itself. The app does not sign in for you or open its sign-in files.")));

        let usage = account.and_then(|a| a.usage.as_ref());
        let limits = block().child(title("Usage limits")).map(|this| {
            if reading {
                return this.child(self.turning(format!("Asking {name}…")));
            }
            let Some(usage) = usage else {
                return this.child(words(MUTED, account.and_then(|a| a.usage_note.clone()).unwrap_or_else(|| "Not checked yet.".into())));
            };
            this.children(usage.limits.iter().map(limit_row)).children(usage.note.map(|note| words(MUTED, note))).children(usage.raw.clone().map(|text| output("usage-raw", text, cx))).child(fine(format!("From {} · checked {}", usage.source, moment(usage.checked_at))))
        });
        let mut parts = vec![who, limits];
        if let Some(cli) = self.updates.iter().find(|cli| cli.id == *id) {
            let checking = self.updates.iter().any(|cli| cli.state == State::Checking);
            let on = prefs.draft.cli_update_checks;
            parts.push(
                block()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(16.))
                            .child(title("Installation and updates").flex_1().min_w(px(170.)))
                            .child(pressable("cli-checks", "Check every 6 hours").role(Role::Switch).flex().items_center().gap(px(10.)).text_size(px(13.5)).text_color(c(SOFT)).child(switch(on, false)).child("Check every 6 hours").on_click(cx.listener(|this, _, _, cx| this.pref(cx, |prefs| prefs.draft.cli_update_checks = !prefs.draft.cli_update_checks))))
                            .child(button("check-updates", "Check for updates", false).when(checking, |this| this.child(spinner(14.0, self.beat))).child("Check for updates").when(!checking, |this| this.on_click(cx.listener(|this, _, window, cx| this.check_updates(window, cx))))),
                    )
                    .child(self.update_card(prefs, cli, cx)),
            );
        }
        parts
    }

    /// One program's version, where it came from, and its update. That runs only after the exact command was shown.
    fn update_card(&self, prefs: &Prefs, cli: &CliUpdate, cx: &Context<Self>) -> Div {
        let id = cli.id.clone();
        let (state, color) = update_state(cli);
        let busy = matches!(cli.state, State::Checking | State::Waiting | State::Updating);
        let offer = cli.command.is_some() && !busy && (!cli.found || cli.ready() || cli.latest.is_none());
        let label = if cli.found { "Update" } else { "Install" };
        let (ask, cancel, run) = (id.clone(), id.clone(), id.clone());
        let head = div()
            .flex()
            .items_center()
            .gap(px(14.))
            .child(icon(glyph::TERMINAL, 17.0, MUTED))
            .child(div().flex_1().min_w_0().child(cli.name).child(words(color, state)))
            .when(cli.state == State::Waiting, |this| this.child(button("cancel-update", "Cancel update", false).child("Cancel update").on_click(cx.listener(move |this, _, _, _| if let Some(updater) = &this.updater { updater.cancel(&cancel) }))))
            .when(cli.state == State::Updating, |this| this.child(spinner(16.0, self.beat)))
            .when(offer, |this| {
                this.child(button("offer-update", label, false).child(icon(if cli.found { glyph::CIRCLE_ARROW_UP } else { glyph::DOWNLOAD }, 14.0, MUTED)).child(format!("{label}…")).on_click(cx.listener(move |this, _, _, cx| this.pref(cx, |prefs| prefs.manage.confirm = if prefs.manage.confirm.is_some() { None } else { Some(ask.clone()) }))))
            });
        // Before the first check nothing is known, and that isn't the same as missing.
        let checked = cli.checked_at.is_some();
        let missing = if cli.found || !checked { "Unknown" } else { "—" };
        let facts = div().flex().gap(px(34.)).ml(px(31.)).text_size(px(13.5)).child(fact("Installed", cli.installed.as_deref().or(Some(missing)))).child(fact("Newest", cli.latest.as_deref().or(Some("Unknown")))).child(fact("Source", Some(if checked { cli.origin_name() } else { "Unknown" }))).child(fact("Location", cli.path.as_deref().or(Some(if checked { "Not found on PATH" } else { "Unknown" }))).flex_grow(1.8));
        let indented = |color: u32, text: &str| words(color, text.to_owned()).ml(px(31.));
        let note = cli.manual.as_deref().or(cli.note.as_deref()).filter(|_| cli.result.is_none());
        let confirm = (offer && prefs.manage.confirm.as_ref() == Some(&id)).then(|| {
            let question = match (&cli.installed, &cli.latest) {
                _ if !cli.found => format!("Install {}?", cli.name),
                (Some(old), Some(new)) => format!("Update {} from {old} to {new}?", cli.name),
                _ => format!("Update {}?", cli.name),
            };
            let after = if cli.found { format!("{} work waits while it runs. If an agent is using it now, the update starts when that agent finishes.", short_label(&id)) } else { "It is installed for your user with npm.".into() };
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .px(px(16.))
                .py(px(14.))
                .border_1()
                .border_color(c(EDGE_STRONG))
                .rounded(px(11.))
                .child(div().child(format!("{question} The app runs this command:")))
                .child(output("update-command", cli.command.clone().unwrap_or_default(), cx))
                .child(words(MUTED, after))
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(button("update-now", format!("{label} now"), true).child(format!("{label} now")).on_click(cx.listener(move |this, _, window, cx| this.run_update(run.clone(), window, cx))))
                        .child(button("update-later", "Not now", false).child("Not now").on_click(cx.listener(|this, _, _, cx| this.pref(cx, |prefs| prefs.manage.confirm = None)))),
                )
        });
        div()
            .flex()
            .flex_col()
            .gap(px(11.))
            .pt(px(13.))
            .pb(px(4.))
            .border_t_1()
            .border_color(c(LINE))
            .child(head)
            .child(facts)
            .children(cli.waiting_for.as_deref().map(|text| indented(ASKS, text)))
            .children(cli.result.as_deref().map(|text| indented(if cli.state == State::Failed { PROBLEM } else { LIVE }, text)))
            .children(note.map(|text| indented(MUTED, text)))
            .children(confirm)
            .when(!cli.log.is_empty(), |this| this.child(output("update-log", cli.log.trim_end().to_owned(), cx)))
    }

    fn models_tab(&self, prefs: &Prefs, config: &ProviderConfig, name: &'static str, cx: &Context<Self>) -> Vec<Div> {
        let id = config.id.clone();
        let chosen = picker_models(&prefs.draft, &id);
        let custom = prefs.draft.picker_models.as_ref().is_some_and(|all| all.contains_key(&id));
        let place = key(config);
        let reading = matches!(prefs.manage.models.get(&place), Some(None));
        let list = prefs.manage.models.get(&place).and_then(Option::as_ref);
        let reported: &[AgentModel] = list.map(|l| l.models.as_slice()).unwrap_or_default();
        let extra = chosen.iter().filter(|m| !reported.iter().any(|r| r.id == **m)).map(|m| AgentModel { id: m.clone(), ..Default::default() }).collect::<Vec<_>>();
        let from_agent = list.is_some_and(|l| l.from_agent);
        let rows = reported.iter().map(|m| (m, true)).chain(extra.iter().map(|m| (m, false))).enumerate().map(|(at, (model, listed))| {
            let on = chosen.contains(&model.id);
            let usual = model.id == "default";
            let shown = if usual { "Default model".to_owned() } else { model.name.clone().unwrap_or_else(|| model.id.clone()) };
            let details = [
                (!usual && model.name.is_some()).then(|| model.id.clone()),
                (!model.efforts.is_empty()).then(|| format!("effort {}", model.efforts.join(", "))),
                model.context.map(|n| format!("{:.0}K context", n / 1000.0)),
                model.description.clone(),
                usual.then(|| "The agent chooses its own model.".to_owned()),
            ];
            let details = details.into_iter().flatten().collect::<Vec<_>>().join(" · ");
            let mark = if model.hidden { Some((MUTED, format!("Hidden by {name}"))) } else { (from_agent && !listed && !usual).then(|| (ASKS, format!("Not listed by {name}"))) };
            let (own, picked, all) = (id.clone(), model.id.clone(), chosen.clone());
            let (user, make) = (id.clone(), model.id.clone());
            div()
                .flex()
                .items_center()
                .gap(px(13.))
                .min_h(px(52.))
                .py(px(8.))
                .when(at > 0, |this| this.border_t_1().border_color(c(LINE)))
                .child(pressable(("show-model", at), format!("Show {shown} in pickers")).role(Role::CheckBox).child(tick(on, false)).on_click(cx.listener(move |this, _, _, cx| {
                    let mut next = all.clone();
                    if on { next.retain(|m| *m != picked) } else { next.push(picked.clone()) }
                    this.pref(cx, |prefs| drop(prefs.draft.picker_models.get_or_insert_default().insert(own.clone(), next)));
                })))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().flex().items_baseline().gap(px(9.)).child(div().min_w_0().truncate().child(shown)).children(mark.map(|(color, text)| words(color, text).flex_none().text_size(px(13.)))))
                        .when(!details.is_empty(), |this| this.child(div().truncate().text_size(px(13.)).text_color(c(MUTED)).child(details))),
                )
                .child(if config.model == model.id {
                    words(MUTED, "Default").flex_none().px(px(10.)).text_size(px(12.5)).into_any_element()
                } else {
                    small(("make-default", at), "Make default", false).border_color(transparent_black()).text_color(c(SOFT)).child("Make default").on_click(cx.listener(move |this, _, window, cx| if let Some(prefs) = &mut this.prefs { prefs.set_model(&user, &make, window, cx) })).into_any_element()
                })
        });
        let rows: Vec<Div> = rows.collect();
        let (own, again) = (id.clone(), config.clone());
        let about = format!("Ticked models appear in the model pickers for rooms and workstreams. {}", if custom { "You chose this list." } else { "Until you change this, the pickers show the models the app knows." });
        vec![
            block()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(9.))
                        .child(words(MUTED, about).flex_1().min_w_0())
                        .when(custom, |this| this.child(small("reset-models", "Use the app’s list", false).child("Use the app’s list").on_click(cx.listener(move |this, _, _, cx| this.pref(cx, |prefs| if let Some(all) = &mut prefs.draft.picker_models { all.remove(&own); })))))
                        .child(small("list-models", "List again", false).when(reading, |this| this.child(spinner(13.0, self.beat))).child("List again").when(!reading, |this| this.on_click(cx.listener(move |this, _, window, cx| this.read_models(again.clone(), window, cx))))),
                )
                .when(reading, |this| this.child(self.turning("Listing models…")))
                .children(list.and_then(|l| l.error.clone()).map(|text| words(PROBLEM, text)))
                .children(list.and_then(|l| l.note.clone()).map(|text| words(MUTED, text)))
                .when(rows.is_empty(), |this| this.child(words(MUTED, "No models to show.")))
                .child(div().children(rows))
                .children(list.map(|l| fine(format!("From {} · {}", l.source, moment(l.checked_at))))),
        ]
    }

    fn health_tab(&self, prefs: &Prefs, config: &ProviderConfig, name: &'static str, cx: &Context<Self>) -> Vec<Div> {
        use Tone::*;
        let id = config.id.clone();
        let place = key(config);
        let mut checks: Vec<(&str, Tone, String)> = vec![if config.enabled { ("Team", Good, "On. Rooms can use it.".into()) } else { ("Team", Warning, "Off. Turn it on in the Agents page.".into()) }];
        if by_program(config) {
            let cli = self.clis.iter().find(|cli| cli.provider_id == id);
            let (account, reading) = (prefs.manage.account(&place), prefs.manage.reading(&place));
            match cli.filter(|cli| cli.available) {
                Some(cli) => {
                    checks.push(("CLI", Good, format!("{name}{} found.", cli.version.as_ref().map(|v| format!(" {v}")).unwrap_or_default())));
                    checks.push(match account {
                        None => ("Sign-in", Unknown, if reading { "Checking…" } else { "Not checked." }.into()),
                        Some(a) if a.state == SignIn::In => ("Sign-in", Good, format!("Signed in{}.", a.identity.as_ref().map(|who| format!(" as {who}")).unwrap_or_default())),
                        Some(a) if a.state == SignIn::Out => ("Sign-in", Bad, format!("Signed out. Run {} in a terminal.", a.sign_in.unwrap_or_default())),
                        Some(a) => ("Sign-in", if a.state == SignIn::Error { Bad } else { Unknown }, a.detail.clone()),
                    });
                }
                None => checks.push(("CLI", Bad, cli.map(|cli| cli.install_hint.clone()).filter(|hint| !hint.is_empty()).unwrap_or_else(|| format!("{name} was not found.")))),
            }
            if let Some(update) = self.updates.iter().find(|u| u.id == id) {
                let version = |v: &Option<String>| v.clone().unwrap_or_default();
                checks.push(if update.ready() {
                    ("Updates", Warning, format!("Version {} is available. You have {}.", version(&update.latest), version(&update.installed)))
                } else if update.latest.is_some() && update.installed.is_some() {
                    ("Updates", Good, "Up to date.".into())
                } else {
                    ("Updates", Unknown, update.note.clone().unwrap_or_else(|| "Newest version not known yet.".into()))
                });
            }
            let limits = account.and_then(|a| a.usage.as_ref()).map(|u| u.limits.as_slice()).unwrap_or_default();
            if let Some((limit, share)) = limits.iter().filter_map(|l| Some((l, l.share()?))).max_by(|a, b| a.1.total_cmp(&b.1)) {
                let what = limit.scope.as_ref().map_or_else(|| limit.label.clone(), |scope| format!("{} ({scope})", limit.label));
                let when = limit.resets_at.map(moment).or_else(|| limit.reset_text.clone()).map(|when| format!(" until {when}")).unwrap_or_default();
                checks.push(if share >= 100.0 { ("Limits", Bad, format!("{what} is used up{when}.")) } else if share >= 80.0 { ("Limits", Warning, format!("{what} is {share:.0}% used.")) } else { ("Limits", Good, "Every reported limit is under 80% used.".into()) });
            }
        } else if id != ProviderId::Ollama {
            checks.push(if prefs.saved_key(&id) == KeyStatus::Missing { ("API key", Bad, "No API key saved.".into()) } else { ("API key", Good, "Saved.".into()) });
        }
        match prefs.manage.models.get(&place) {
            Some(None) => checks.push(("Models", Unknown, "Listing…".into())),
            Some(Some(list)) => {
                checks.push(match (&list.error, list.from_agent) {
                    (Some(error), _) => ("Models", Bad, error.clone()),
                    (None, true) => ("Models", Good, format!("{} listed by {}.", list.models.len(), list.source)),
                    (None, false) => ("Models", Unknown, list.note.clone().unwrap_or_else(|| "Not listed by the agent.".into())),
                });
                if list.from_agent && list.error.is_none() && config.model != "default" && !list.models.iter().any(|m| m.id == config.model) {
                    checks.push(("Default model", Warning, format!("{} is not in the list. Rooms may fail until you choose another.", config.model)));
                }
            }
            None => {}
        }
        let test = prefs.manage.tests.get(&id);
        if let Some(Some(result)) = test {
            checks.push(("Test", if result.ok { Good } else { Bad }, format!("{} ({} ms)", result.message, result.took.as_millis())));
        }
        let testing = matches!(test, Some(None));
        vec![
            block()
                .child(div().children(checks.into_iter().map(|(label, tone, text)| {
                    div().flex().items_start().gap(px(12.)).py(px(9.)).border_b_1().border_color(c(LINE)).line_height(px(20.3)).child(tone_icon(tone).mt(px(3.))).child(div().w(px(96.)).flex_none().text_color(c(MUTED)).child(label)).child(div().flex_1().min_w_0().child(text))
                })))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(13.))
                        .mt(px(3.))
                        .child(button("test-connection", "Test connection", false).when(testing, |this| this.child(spinner(14.0, self.beat))).child("Test connection").when(!testing, |this| {
                            this.on_click(cx.listener(move |this, _, window, cx| {
                                this.pref(cx, |prefs| drop(prefs.manage.tests.insert(id.clone(), None)));
                                let own = id.clone();
                                this.test_agent(&id, window, cx, move |this, result, cx| this.pref(cx, |prefs| drop(prefs.manage.tests.insert(own, Some(result)))));
                                this.start_clock(window, cx);
                            }))
                        }))
                        .child(words(MUTED, "Sends one short message, which counts toward usage.").text_size(px(13.))),
                ),
        ]
    }

    fn abilities_tab(&self, prefs: &Prefs, config: &ProviderConfig, cx: &Context<Self>) -> Vec<Div> {
        let id = &config.id;
        let agy = cli_is_agy(&self.clis);
        let programs = meta(id).is_some_and(|m| m.supports_cli());
        let row = || div().flex().gap(px(14.)).py(px(9.)).text_size(px(13.5)).line_height(px(19.5));
        let cell = |cell: Option<(Support, String)>| {
            div().flex_1().min_w_0().flex().gap(px(8.)).text_color(c(SOFT)).map(|this| match cell {
                None => this.child("—"),
                Some((support, how)) => this
                    .child(tone_icon(match support {
                        Support::Yes => Tone::Good,
                        Support::Partly => Tone::Warning,
                        Support::No => Tone::Unknown,
                    }).mt(px(2.)))
                    .child(div().flex_1().min_w_0().child(how)),
            })
        };
        let now = |mode: ConnectionMode, name: &str| if config.mode == mode { format!("{name} (current)") } else { name.to_owned() };
        let table = block()
            .child(title(format!("What the app can do with {}", short_label(id))))
            .child(
                div()
                    .child(row().text_color(c(MUTED)).child(div().w(relative(0.27)).flex_none().child("Ability")).child(div().flex_1().child(now(ConnectionMode::Api, "API mode"))).when(programs, |this| this.child(div().flex_1().child(now(ConnectionMode::Cli, "CLI mode")))))
                    .children(abilities(id, agy).into_iter().map(|a| row().border_t_1().border_color(c(LINE)).child(div().w(relative(0.27)).flex_none().child(a.label)).child(cell(a.api)).when(programs, |this| this.child(cell(a.cli))))),
            )
            .when(programs, |this| this.child(fine(format!("MCP servers, plugins and skills set up in {} still work when it runs, but the app does not list them here.", program_name(id, agy)))));
        let mut parts = vec![table];
        let Some(source) = Source::of(id) else { return parts };
        let program = program_name(id, false);
        let found = prefs.manage.sessions.get(&source);
        let looking = matches!(found, Some(None));
        let list = found.and_then(Option::as_ref);
        let importing = prefs.manage.importing;
        let rows = list.into_iter().flatten().enumerate().map(|(at, session)| {
            let session_ = session.clone();
            let place = session.folder.as_ref().map(|folder| format!(" · {folder}")).unwrap_or_default();
            div()
                .flex()
                .items_center()
                .gap(px(13.))
                .min_h(px(52.))
                .py(px(8.))
                .when(at > 0, |this| this.border_t_1().border_color(c(LINE)))
                .child(div().flex_1().min_w_0().child(div().truncate().child(session.title.clone())).child(div().truncate().text_size(px(13.)).text_color(c(MUTED)).child(format!("{}{place}", date_time(session.updated_at)))))
                .child(small(("import", at), "Import", false).when(importing, |this| this.opacity(0.5)).child(icon(glyph::DOWNLOAD, 13.0, MUTED)).child("Import").when(!importing, |this| this.on_click(cx.listener(move |this, _, window, cx| this.import_session(source, session_.clone(), window, cx)))))
        });
        let rows: Vec<Div> = rows.collect();
        parts.push(
            block()
                .child(div().flex().items_center().gap(px(9.)).child(title(format!("Import past {program} sessions")).flex_1()).child(small("find-sessions", "Find sessions", false).when(looking, |this| this.child(spinner(13.0, self.beat))).child(if found.is_some() { "Look again" } else { "Find sessions" }).when(!looking, |this| {
                    this.on_click(cx.listener(move |this, _, window, cx| {
                        this.pref(cx, |prefs| drop(prefs.manage.sessions.insert(source, None)));
                        this.work(window, cx, move |engine| Ok(sessions::list(source, &engine.brain().sessions(source))), move |this, list, _, cx| this.pref(cx, |prefs| drop(prefs.manage.sessions.insert(source, Some(list)))));
                        this.start_clock(window, cx);
                    }))
                })))
                .child(words(MUTED, format!("Copies a session’s messages into a new room. Tool calls, tool output and the agent’s own instructions are left out, and the original stays as it is. The app reads {program}’s session folder only when you ask.")))
                .when(list.is_some_and(Vec::is_empty), |this| this.child(words(MUTED, "No sessions found.")))
                .when(!rows.is_empty(), |this| this.child(div().h(px((rows.len() as f32 * 56.0).min(300.0))).child(div().id("sessions").size_full().overflow_y_scrollbar().child(div().pr(px(10.)).children(rows))))),
        );
        parts
    }

    fn import_session(&mut self, source: Source, session: Session, window: &mut Window, cx: &mut Context<Self>) {
        self.pref(cx, |prefs| prefs.manage.importing = true);
        self.work_or(window, cx, move |engine| {
            let read = sessions::import(source, &engine.brain().sessions(source), &session.file).map_err(Trouble::Message)?;
            let from = ImportSource { source: source.as_str().to_owned().into(), title: read.title, folder: read.folder, skipped: (read.skipped as f64).into(), ..Default::default() };
            Ok(engine.store.import_room(from, read.messages)?)
        }, |this, room, window, cx| {
            this.close_settings(window, cx);
            this.add_room(room, window, cx);
            this.tell("Session imported into a new room".into(), cx);
        }, |this, _, cx| this.pref(cx, |prefs| prefs.manage.importing = false));
    }
}
