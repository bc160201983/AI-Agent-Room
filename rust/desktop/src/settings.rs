//! The settings: which agents take part and how they connect, how they work together, and the app itself.
//! Mirrors `src/components/SettingsModal.tsx`. Nothing changes until Save, apart from what says so.

use crate::general::{General, PARTS};
use crate::glyphs as glyph;
use crate::icons::{Glyph, icon, mark, spinner};
use crate::manage::{Manage, cli_is_agy};
use crate::menu::{Item, Menu, button, sheet, switch};
use crate::setup::{leave_row, select, well};
use crate::theme::*;
use crate::window::{RoomWindow, backdrop, icon_button, pressable, tip};
use agent_room_agents::TestResult;
use agent_room_core::catalog::{AGENT_ROLES, PROVIDERS, effective_effort, effort_label, effort_levels, meta, picker_models, price_note, short_label};
use agent_room_core::model::*;
use agent_room_core::secrets::KeyStatus;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Agents,
    Collaboration,
    Manage,
    General,
}

const PAGES: [(Page, &str, Glyph); 4] = [(Page::Agents, "Agents", glyph::BOT), (Page::Collaboration, "Collaboration", glyph::USERS), (Page::Manage, "Manage agents", glyph::USER_COG), (Page::General, "General", glyph::SLIDERS_HORIZONTAL)];
const OLLAMA: &str = "http://127.0.0.1:11434";

/// A number that is written, and its limits.
struct Number {
    title: &'static str,
    text: &'static str,
    range: (f64, f64),
    /// Used when what is written isn't a number.
    usual: f64,
    place: fn(&mut AppSettings) -> &mut agent_room_core::json::Num,
}

static NUMBERS: [Number; 6] = [
    Number { title: "Steps per message", text: "How many times an agent can read, edit or run something before it must answer. You can choose Continue to give it more. Workstream tasks use this limit too.", range: (5.0, 100.0), usual: 30.0, place: |s| &mut s.max_tool_steps },
    Number { title: "Lead time before teammates join, in seconds", text: "Calls in teammates when the lead is stuck. Time spent writing a reply, or waiting for your approval or a review, doesn’t count.", range: (10.0, 300.0), usual: 180.0, place: |s| &mut s.max_lead_seconds_before_collaborate },
    Number { title: "Unproductive lead steps before teammates join", text: "", range: (1.0, 30.0), usual: 8.0, place: |s| &mut s.max_lead_steps_before_collaborate },
    Number { title: "Consults per turn, at most", text: "", range: (1.0, 10.0), usual: 3.0, place: |s| &mut s.max_handoffs_per_turn },
    Number { title: "Failed commands before the lead counts as stuck", text: "", range: (1.0, 5.0), usual: 2.0, place: |s| &mut s.stuck_failure_threshold },
    Number { title: "Context budget, in tokens", text: "The app uses this estimate to decide when to summarize older messages.", range: (4000.0, 64_000.0), usual: 16_000.0, place: |s| &mut s.context_budget_tokens },
];

impl Number {
    fn read(&self, text: &str) -> f64 {
        text.trim().parse::<f64>().ok().filter(|n| n.is_finite()).unwrap_or(self.usual).round().clamp(self.range.0, self.range.1)
    }
}

/// What is written about one agent.
struct Agent {
    id: ProviderId,
    model: Entity<InputState>,
    key: Entity<InputState>,
    command: Entity<InputState>,
    address: Entity<InputState>,
    /// The saved key goes away on save.
    clear: bool,
    saved: KeyStatus,
    /// The last test. Missing inside while it runs.
    test: Option<Option<TestResult>>,
    fetched: Vec<String>,
    fetching: bool,
}

pub struct Prefs {
    pub page: Page,
    /// The settings as they are chosen so far. What is written comes from the fields.
    pub draft: AppSettings,
    agents: Vec<Agent>,
    numbers: Vec<Entity<InputState>>,
    pub failure: Option<String>,
    saving: bool,
    looking: bool,
    pub manage: Manage,
    pub general: General,
    scroll: ScrollHandle,
    /// The part of the page that was chosen last.
    part: Option<usize>,
    /// The settings as they were when they opened.
    before: AppSettings,
    /// The user wants to close them, and is asked about what they changed.
    leaving: bool,
}

impl Prefs {
    /// Something was changed that isn't saved yet.
    fn changed(&self, cx: &App) -> bool {
        self.before != self.written(cx) || self.agents.iter().any(|agent| agent.clear || !agent.key.read(cx).value().trim().is_empty())
    }

    /// An agent's connection as it is chosen and written now.
    pub fn agent(&self, id: &ProviderId, cx: &App) -> ProviderConfig {
        let mut config = self.draft.providers.get(id).cloned().unwrap_or_default();
        let Some(fields) = self.agents.iter().find(|a| a.id == *id) else { return config };
        let text = |state: &Entity<InputState>| Some(state.read(cx).value().trim().to_owned()).filter(|text| !text.is_empty());
        config.model = text(&fields.model).unwrap_or_else(|| "default".into());
        config.cli_path = text(&fields.command);
        if *id == ProviderId::Ollama {
            config.base_url = text(&fields.address);
        }
        config
    }

    /// Everything as it would be saved.
    pub fn written(&self, cx: &App) -> AppSettings {
        let mut settings = self.draft.clone();
        for id in PROVIDERS {
            settings.providers.insert(id.clone(), self.agent(id, cx));
        }
        for (number, state) in NUMBERS.iter().zip(&self.numbers) {
            *(number.place)(&mut settings) = number.read(&state.read(cx).value()).into();
        }
        settings.auto_apply_edits &= settings.auto_review_edits;
        settings
    }

    /// Whether something is being saved, read or tried.
    pub fn busy(&self) -> bool {
        self.saving || self.looking || self.agents.iter().any(|a| a.fetching || matches!(a.test, Some(None)))
    }

    fn fields(&mut self, id: &ProviderId) -> Option<&mut Agent> {
        self.agents.iter_mut().find(|a| a.id == *id)
    }

    /// A key that was typed but isn't saved yet.
    pub fn typed_key(&self, id: &ProviderId, cx: &App) -> Option<String> {
        let fields = self.agents.iter().find(|a| a.id == *id)?;
        Some(fields.key.read(cx).value().trim().to_owned()).filter(|key| !key.is_empty())
    }

    pub fn saved_key(&self, id: &ProviderId) -> KeyStatus {
        self.agents.iter().find(|a| a.id == *id).map_or(KeyStatus::Missing, |a| a.saved.clone())
    }

    pub fn set_model(&mut self, id: &ProviderId, model: &str, window: &mut Window, cx: &mut Context<RoomWindow>) {
        if let Some(fields) = self.fields(id) {
            fields.model.clone().update(cx, |state, cx| state.set_value(model.to_owned(), window, cx));
        }
    }
}

/// Words that open something.
pub fn link(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    let label = label.into();
    pressable(id, label.clone()).flex_none().text_color(c(TEXT)).underline().child(label)
}

pub fn group(title: &'static str) -> Div {
    div().pt(px(8.)).pb(px(24.)).child(div().mb(px(4.)).text_size(READ).font_weight(FontWeight::MEDIUM).child(title))
}

/// One setting: what it does on the left, its control on the right.
pub fn setting(title: impl Into<SharedString>, text: impl Into<SharedString>) -> Div {
    let text = text.into();
    div().flex().items_center().gap(px(24.)).min_h(px(48.)).py(px(8.)).border_b_1().border_color(c(LINE)).child(
        div().flex_1().min_w_0().child(title.into()).when(!text.is_empty(), |this| this.child(div().max_w(px(560.)).mt(px(1.)).text_size(BASE).line_height(px(19.)).text_color(c(MUTED)).child(text))),
    )
}

pub fn words(color: u32, text: impl Into<SharedString>) -> Div {
    div().text_size(BASE).line_height(px(19.)).text_color(c(color)).child(text.into())
}

impl RoomWindow {
    pub fn open_settings(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        let Some(engine) = self.engine.clone() else { return };
        self.menu = None;
        self.picture = None;
        if let Some(prefs) = &mut self.prefs {
            prefs.page = page;
            return self.open_page(page, window, cx);
        }
        let draft = self.settings.as_ref().clone();
        let line = |text: String, hint: String, hidden: bool, window: &mut Window, cx: &mut Context<Self>| {
            let state = cx.new(|cx| InputState::new(window, cx).placeholder(hint).default_value(text).masked(hidden));
            cx.subscribe(&state, |_, _, event: &InputEvent, cx| if matches!(event, InputEvent::Change) { cx.notify() }).detach();
            state
        };
        let agents = PROVIDERS.iter().map(|id| {
            let config = draft.providers.get(id).cloned().unwrap_or_default();
            let saved = engine.store.key_status(id);
            let found = self.clis.iter().find(|cli| cli.provider_id == *id).and_then(|cli| cli.path.clone());
            let command = found.or_else(|| meta(id)?.cli_command.map(str::to_owned)).unwrap_or_default();
            let hint = if saved == KeyStatus::Missing { "Paste API key…" } else { "Enter new key to replace…" };
            Agent {
                id: id.clone(),
                model: line(config.model, "default or model ID".into(), false, window, cx),
                key: line(String::new(), hint.into(), true, window, cx),
                command: line(config.cli_path.unwrap_or_default(), command, false, window, cx),
                address: line(config.base_url.unwrap_or_else(|| OLLAMA.into()), OLLAMA.into(), false, window, cx),
                clear: false,
                saved,
                test: None,
                fetched: vec![],
                fetching: false,
            }
        });
        let agents: Vec<Agent> = agents.collect();
        let numbers = NUMBERS.iter().map(|number| {
            let value = *(number.place)(&mut draft.clone());
            let state = cx.new(|cx| InputState::new(window, cx).default_value(value.0.to_string()));
            cx.subscribe_in(&state, window, |_, state, event: &InputEvent, window, cx| {
                // A number outside the limits is put right when you leave the field.
                if matches!(event, InputEvent::Blur) {
                    let read = number.read(&state.read(cx).value()).to_string();
                    state.update(cx, |state, cx| if state.value() != read { state.set_value(read, window, cx) });
                }
            })
            .detach();
            state
        });
        let numbers = numbers.collect();
        let first = PROVIDERS.iter().find(|id| draft.providers.get(id).is_some_and(|p| p.enabled)).cloned().unwrap_or_default();
        self.prefs = Some(Prefs { page, draft, agents, numbers, failure: None, saving: false, looking: false, manage: Manage::new(first), general: General::new(window, cx), scroll: ScrollHandle::new(), part: None, before: AppSettings::default(), leaving: false });
        if let Some(prefs) = &mut self.prefs {
            prefs.before = prefs.written(cx);
        }
        self.layers.prefs.focus(window, cx);
        crate::window::settle(window);
        self.open_page(page, window, cx);
    }

    /// Opens what is known about one agent.
    pub fn manage(&mut self, id: ProviderId, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(Page::Agents, window, cx);
        self.pref(cx, |prefs| prefs.manage.choose(id));
        self.open_page(Page::Manage, window, cx);
    }

    pub fn open_page(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.pref(cx, |prefs| {
            prefs.page = page;
            prefs.scroll = ScrollHandle::new();
        });
        match page {
            Page::Manage => self.read_accounts(window, cx),
            Page::General => self.read_general(window, cx),
            _ => {}
        }
    }

    /// Changes something in the open settings.
    pub fn pref(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Prefs)) {
        if let Some(prefs) = &mut self.prefs {
            (prefs.failure, prefs.leaving) = (None, false);
            change(prefs);
            cx.notify();
        }
    }

    /// Closes the settings. What was changed and not saved asks first.
    pub fn leave_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(prefs) = self.prefs.as_mut().filter(|prefs| !prefs.saving && prefs.changed(cx)) {
            prefs.leaving = !prefs.leaving;
            return cx.notify();
        }
        self.close_settings(window, cx);
    }

    pub fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prefs = None;
        self.menu = None;
        self.focus_prompt(window, cx);
        cx.notify();
    }

    fn set_agent(&mut self, id: &ProviderId, cx: &mut Context<Self>, change: impl FnOnce(&mut ProviderConfig)) {
        self.pref(cx, |prefs| if let Some(config) = prefs.draft.providers.get_mut(id) { change(config) });
    }

    /// Saves the keys first, then the settings, and finds out who can work with them.
    fn save_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prefs) = self.prefs.as_mut().filter(|p| !p.saving) else { return };
        prefs.saving = true;
        prefs.failure = None;
        let settings = prefs.written(cx);
        let keys: Vec<(ProviderId, String)> = prefs.agents.iter().filter_map(|a| {
            let typed = a.key.read(cx).value().trim().to_owned();
            (a.clear || !typed.is_empty()).then(|| (a.id.clone(), typed))
        }).collect();
        self.work_or(window, cx, move |engine| {
            for (id, key) in &keys {
                engine.store.save_api_key(id, key)?;
            }
            engine.store.save_settings(&settings)?;
            let found = engine.brain().detect(&settings);
            Ok((settings, engine.store.costs(), engine.settings(), found))
        }, |this, (settings, costs, team, found), window, cx| {
            (this.settings, this.costs, this.team, this.clis) = (settings.into(), costs.into(), Some(team.into()), found);
            this.close_settings(window, cx);
            this.follow_tray();
            this.send_waiting(window, cx);
            this.tell("Settings saved".into(), cx);
        }, |this, _, cx| this.pref(cx, |prefs| {
            prefs.saving = false;
            prefs.failure = Some("Not everything was saved. Try again.".into());
        }));
        self.start_clock(window, cx);
        cx.notify();
    }

    fn look_for_programs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prefs) = &mut self.prefs else { return };
        prefs.looking = true;
        let settings = prefs.written(cx);
        self.work(window, cx, move |engine| Ok(engine.brain().detect(&settings)), |this, found, _, cx| {
            this.clis = found;
            this.pref(cx, |prefs| prefs.looking = false);
        });
        self.start_clock(window, cx);
        cx.notify();
    }

    /// Sends the agent one short message, over the connection as it is written now.
    pub fn test_agent(&mut self, id: &ProviderId, window: &mut Window, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, TestResult, &mut Context<Self>) + 'static) {
        let Some(prefs) = &self.prefs else { return };
        let (config, typed) = (prefs.agent(id, cx), prefs.typed_key(id, cx));
        self.work(window, cx, move |engine| {
            let key = typed.or_else(|| engine.store.api_key(&config.id));
            Ok(engine.brain().test(&config, key))
        }, |this, result, _, cx| then(this, result, cx));
        self.start_clock(window, cx);
    }

    fn fetch_models(&mut self, id: &ProviderId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prefs) = &mut self.prefs else { return };
        let (config, typed) = (prefs.agent(id, cx), prefs.typed_key(id, cx));
        if let Some(fields) = prefs.fields(id) {
            fields.fetching = true;
        }
        prefs.failure = None;
        self.work(window, cx, move |engine| {
            let key = typed.or_else(|| engine.store.api_key(&config.id));
            let models = engine.brain().models(&config, key.as_deref());
            Ok((config, models))
        }, |this, (config, models), window, cx| {
            let Some(prefs) = &mut this.prefs else { return };
            if models.is_empty() {
                prefs.failure = Some("No models returned. Check this connection.".into());
            } else if config.model.trim().is_empty() || (config.id == ProviderId::Ollama && !models.iter().any(|m| m.strip_suffix(":latest").unwrap_or(m) == config.model.trim().trim_end_matches(":latest"))) {
                // Ollama only runs what is installed. Other lists leave models out, so a name someone typed stays.
                prefs.set_model(&config.id, &models[0], window, cx);
            }
            if let Some(fields) = prefs.fields(&config.id) {
                (fields.fetching, fields.fetched) = (false, models);
            }
            cx.notify();
        });
        self.start_clock(window, cx);
        cx.notify();
    }

    // --- Drawing

    pub fn render_settings(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let view = window.viewport_size();
        let Some(prefs) = &self.prefs else { return div().into_any_element() };
        let page = prefs.page;
        let newer = self.updates.iter().any(|cli| cli.ready());
        let scroll = prefs.scroll.clone();
        // In a small window the pages are only their icons.
        let small = view.width < px(760.);
        let nav = PAGES.map(|(id, title, glyph)| {
            let on = id == page;
            pressable(SharedString::from(format!("page-{title}")), title)
                .flex()
                .items_center()
                .gap(px(12.))
                .h(px(30.))
                .px(px(8.))
                .rounded(R_PART)
                .text_color(c(if on { TEXT } else { SOFT }))
                .when(on, |this| this.bg(c(HOVER)))
                .hover(|s| s.text_color(c(TEXT)))
                .on_click(cx.listener(move |this, _, window, cx| this.open_page(id, window, cx)))
                .child(icon(glyph, 16.0, if on && small { TEXT } else { MUTED }))
                .map(|this| if small { this.tooltip(tip(title)) } else { this.child(div().flex_1().child(title)) })
                .when(id == Page::Manage && newer, |this| this.child(div().size(px(7.)).rounded_full().bg(c(LIVE))))
        });
        // The last parts can't reach the top. There, the one that was chosen counts, or else the last one.
        let end = scroll.max_offset().y > px(1.) && scroll.offset().y <= px(1.) - scroll.max_offset().y;
        let reading = if end { prefs.part.unwrap_or(PARTS.len() - 1).max(scroll.top_item()) } else { scroll.top_item() };
        let parts = (page == Page::General && !small).then(|| {
            div().flex().flex_col().mt(px(4.)).ml(px(16.)).border_l_1().border_color(c(EDGE)).children(PARTS.iter().enumerate().map(|(at, title)| {
                let scroll = scroll.clone();
                pressable(("part", at), *title).flex().items_center().h(px(26.)).pl(px(16.)).text_size(BASE).text_color(c(if at == reading { TEXT } else { MUTED })).hover(|s| s.text_color(c(TEXT))).child(*title).on_click(cx.listener(move |this, _, _, cx| {
                    scroll.scroll_to_top_of_item(at);
                    if let Some(prefs) = &mut this.prefs {
                        prefs.part = Some(at);
                    }
                    cx.notify();
                }))
            }))
        });
        let (failure, saving, leaving) = (prefs.failure.clone(), prefs.saving, prefs.leaving);
        let body: Vec<AnyElement> = match page {
            Page::Agents => self.agents_page(cx),
            Page::Collaboration => self.collaboration_page(cx),
            Page::Manage => vec![self.manage_page(cx).into_any_element()],
            Page::General => self.general_page(cx),
        };
        let title = PAGES.iter().find(|p| p.0 == page).map_or("", |p| p.1);
        let foot = |id: &'static str, label: &'static str, primary: bool| button(id, label, primary).min_h(px(32.)).px(px(12.)).text_size(BASE);
        let card = div()
            .id("settings")
            .role(Role::Dialog)
            .aria_label("Settings")
            .occlude()
            .flex()
            .w((view.width * 0.94).min(px(1080.)))
            .h((view.height * 0.9).min(px(836.)))
            .overflow_hidden()
            .border_1()
            .border_color(c(EDGE_STRONG))
            .rounded(R_SHEET)
            .bg(c(CARD))
            .shadow(float())
            .child(div().w(px(if small { 61. } else if view.width < px(960.) { 176. } else { 224. })).flex_none().h_full().px(px(8.)).py(px(16.)).border_r_1().border_color(c(EDGE)).rounded_l(R_SHEET).bg(c(RAIL)).children(nav).children(parts))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(
                        div().flex().flex_none().items_center().justify_between().pt(px(12.)).pr(px(16.)).pb(px(8.)).pl(px(24.)).child(div().text_size(TITLE).font_weight(FontWeight::MEDIUM).child(title)).child(icon_button("close-settings", glyph::X, "Close settings").on_click(cx.listener(|this, _, window, cx| this.leave_settings(window, cx)))),
                    )
                    .child(
                        // The bar stands beside the page. Inside, its height would count as something to scroll to.
                        div().relative().flex_1().min_h_0().child(div().id(SharedString::from(format!("settings-{title}"))).size_full().overflow_y_scroll().track_scroll(&scroll).px(px(24.)).pt(px(4.)).pb(px(32.)).children(body)).vertical_scrollbar(&scroll),
                    )
                    .children(failure.map(|text| words(PROBLEM, text).flex_none().px(px(24.)).py(px(8.))))
                    .when(leaving, |this| this.child(leave_row("Your changes are not saved.", |this, _, cx| this.pref(cx, |_| {}), Self::close_settings, cx)))
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .justify_end()
                            .gap(px(8.))
                            .px(px(16.))
                            .py(px(12.))
                            .border_t_1()
                            .border_color(c(LINE))
                            .child(foot("cancel-settings", "Cancel", false).child("Cancel").on_click(cx.listener(|this, _, window, cx| this.close_settings(window, cx))))
                            .child(foot("save-settings", "Save settings", true).when(saving, |this| this.child(spinner(15.0, self.beat))).child("Save settings").on_click(cx.listener(|this, _, window, cx| this.save_settings(window, cx)))),
                    ),
            );
        backdrop("settings-layer", &self.layers.prefs).child(card).into_any_element()
    }

    /// A box that opens a list of choices.
    pub fn dropdown(&self, name: impl Into<String>, shown: impl Into<SharedString>, choices: Vec<(SharedString, bool)>, pick: impl Fn(&mut Self, usize, &mut Window, &mut Context<Self>) + 'static, cx: &Context<Self>) -> AnyElement {
        let name = name.into();
        let shown = shown.into();
        let about = crate::format::capitalized(name.split('-').next().unwrap_or_default());
        let trigger = crate::window::named(select(SharedString::from(name.clone()), format!("{about}, {shown}")), &name.clone().into()).child(div().flex_1().min_w_0().truncate().child(shown)).child(icon(glyph::CHEVRON_DOWN, 14.0, FAINT));
        let pick = std::rc::Rc::new(pick);
        self.menu(Menu::Setting(name), Anchor::TopLeft, trigger, move |_, _, cx| {
            sheet(280.)
                .children(choices.iter().enumerate().map(|(at, (label, chosen))| {
                    let pick = pick.clone();
                    Item::new(("choice", at), label.clone()).chosen(*chosen).on(cx, move |this, window, cx| pick(this, at, window, cx))
                }))
                .into_any_element()
        }, cx)
        .trigger_style(StyleRefinement::default().w_full())
        .into_any_element()
    }

    /// A switch with its name and what it does.
    pub fn toggle(&self, id: &'static str, title: &'static str, text: impl Into<SharedString>, on: bool, usable: bool, flip: fn(&mut AppSettings), cx: &Context<Self>) -> Stateful<Div> {
        let row = crate::window::named(setting(title, text).id(id), &title.into()).role(Role::Switch).aria_label(title).child(switch(on, !usable));
        if usable { row.tab_index(0).focus_visible(ring).cursor_pointer().on_click(cx.listener(move |this, _, _, cx| this.pref(cx, |prefs| flip(&mut prefs.draft)))) } else { row.opacity(0.5) }
    }

    fn agents_page(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let Some(prefs) = &self.prefs else { return vec![] };
        let intro = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(20.))
            .pb(px(12.))
            .child(words(MUTED, "Turn on the agents you want in your rooms and choose how each one connects.").min_w_0())
            .child(
                button("detect", "Detect local CLIs", false)
                    .tooltip(tip("Looks again for the claude, codex, agy and gemini programs on this computer, and their versions"))
                    .map(|this| if prefs.looking { this.child(spinner(14.0, self.beat)) } else { this.child(icon(glyph::REFRESH_CW, 14.0, MUTED)) })
                    .child("Detect local CLIs")
                    .on_click(cx.listener(|this, _, window, cx| this.look_for_programs(window, cx))),
            );
        std::iter::once(intro.into_any_element()).chain(prefs.agents.iter().map(|agent| self.connection(prefs, agent, cx).into_any_element())).collect()
    }

    fn connection(&self, prefs: &Prefs, agent: &Agent, cx: &Context<Self>) -> Div {
        let id = agent.id.clone();
        let Some(meta) = meta(&id) else { return div() };
        let config = prefs.agent(&id, cx);
        let name = |part: &str| SharedString::from(format!("{part}-{id}"));
        let cli = self.clis.iter().find(|cli| cli.provider_id == id);
        let found = cli.is_some_and(|cli| cli.available);
        let small = self.fits.window < 760.0;
        let state = if !meta.supports_cli() {
            if id == ProviderId::Ollama { "Local models".to_owned() } else if agent.saved == KeyStatus::Missing { "Needs an API key".into() } else { "API key saved".into() }
        } else {
            match cli {
                Some(cli) if cli.available && small => "CLI detected".into(),
                Some(cli) if cli.available => format!("CLI detected · {}", cli.version.as_deref().or(meta.cli_command).unwrap_or_default()),
                Some(_) => "CLI unavailable".into(),
                None => "Checking CLI…".into(),
            }
        };
        let newer = self.updates.iter().find(|u| u.id == id && u.ready() && config.mode == ConnectionMode::Cli);
        let segments = [(ConnectionMode::Api, "API Key", "Use your API key. Requests may incur provider charges."), (ConnectionMode::Cli, "Local CLI", "Uses your local CLI account. Provider usage limits and billing may still apply.")].map(|(mode, label, about)| {
            let on = config.mode == mode;
            let own = id.clone();
            pressable(name(label), label)
                .flex()
                .items_center()
                .h(px(24.))
                .px(px(8.))
                .rounded(R_SIGN)
                .text_size(BASE)
                .text_color(c(if on { TEXT } else { MUTED }))
                .when(on, |this| this.bg(c(HOVER)))
                .hover(|s| s.text_color(c(TEXT)))
                .tooltip(tip(about))
                .child(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    if on {
                        return;
                    }
                    let mode = mode.clone();
                    this.set_agent(&own, cx, |config| (config.mode, config.reasoning_effort) = (mode, ReasoningEffort::Default));
                    if let Some(prefs) = &mut this.prefs {
                        prefs.set_model(&own, "default", window, cx);
                    }
                }))
        });
        let testing = matches!(agent.test, Some(None));
        let (test, flip) = (id.clone(), id.clone());
        let head = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .min_h(px(28.))
            .child(mark(&id, 20.0).when(!config.enabled, |this| this.opacity(0.6)))
            .child(div().min_w(px(70.)).truncate().text_size(READ).font_weight(FontWeight::MEDIUM).when(!config.enabled, |this| this.opacity(0.6)).child(if small { meta.short_label } else { meta.label }))
            .child(div().id(name("state")).min_w_0().truncate().text_size(BASE).text_color(c(if found { LIVE } else { MUTED })).tooltip(tip(state.clone())).child(state))
            .children(newer.map(|u| link(name("newer"), format!("Update {} available", u.latest.as_deref().unwrap_or_default())).text_size(BASE).on_click(cx.listener({
                let id = id.clone();
                move |this, _, window, cx| {
                    this.pref(cx, |prefs| prefs.manage.choose(id.clone()));
                    this.open_page(Page::Manage, window, cx);
                }
            }))))
            .child(div().flex_1())
            .when(meta.supports_cli(), |this| this.child(div().flex().flex_none().p(px(2.)).border_1().border_color(c(EDGE_STRONG)).rounded(R_PART).children(segments)))
            .child(button(name("test"), format!("Test {}", meta.short_label), false).tooltip(tip("Sends a tiny message with the chosen model and effort to confirm this account works")).when(testing, |this| this.child(spinner(14.0, self.beat))).child("Test").when(!testing, |this| {
                this.on_click(cx.listener(move |this, _, window, cx| {
                    let id = test.clone();
                    this.pref(cx, |prefs| if let Some(agent) = prefs.fields(&id) { agent.test = Some(None) });
                    let own = id.clone();
                    this.test_agent(&id, window, cx, move |this, result, cx| this.pref(cx, |prefs| if let Some(agent) = prefs.fields(&own) { agent.test = Some(Some(result)) }));
                }))
            }))
            .child(pressable(name("use"), format!("Use {}", meta.short_label)).role(Role::Switch).ml(px(4.)).child(switch(config.enabled, false)).on_click(cx.listener(move |this, _, _, cx| this.set_agent(&flip, cx, |config| config.enabled = !config.enabled))));
        div()
            .py(px(if config.enabled { 17. } else { 13. }))
            .border_t_1()
            .border_color(c(LINE))
            .child(head)
            .when(config.enabled, |this| this.child(self.connection_fields(agent, &config, found, cx)))
            .children(agent.test.clone().flatten().map(|result| {
                let (glyph, color) = if result.ok { (glyph::CIRCLE_CHECK, LIVE) } else { (glyph::CIRCLE_X, PROBLEM) };
                div().flex().items_center().gap(px(8.)).mt(px(12.)).child(icon(glyph, 16.0, color)).child(words(color, format!("{} ({}ms)", result.message, result.took.as_millis())).flex_1().min_w_0())
            }))
    }

    fn connection_fields(&self, agent: &Agent, config: &ProviderConfig, found: bool, cx: &Context<Self>) -> Div {
        let id = agent.id.clone();
        let label = |text: String| div().flex().justify_between().gap(px(8.)).mb(px(6.)).text_size(BASE).text_color(c(MUTED)).child(div().min_w_0().truncate().child(text));
        let small_window = self.fits.window < 860.0;
        let field = || div().w(relative(if small_window { 0.5 } else { 0.25 })).min_w_0().px(px(4.)).text_size(BASE);
        let small = |text: String| div().mt(px(6.)).text_size(SMALL).line_height(px(17.)).text_color(c(MUTED)).child(text);
        let name = |part: &str| format!("{part}-{id}");
        let own = id.clone();
        let role = AGENT_ROLES.iter().find(|r| r.id == config.role).map_or_else(|| config.role.to_string(), |r| r.label.into());
        let role = self.dropdown(name("role"), role, AGENT_ROLES.iter().map(|r| (r.label.into(), r.id == config.role)).collect(), move |this, at, _, cx| this.set_agent(&own, cx, |config| config.role = AGENT_ROLES[at].id.clone()), cx);

        let agy = cli_is_agy(&self.clis);
        let mut models = picker_models(&self.prefs.as_ref().map(|p| p.draft.clone()).unwrap_or_default(), &id);
        models.extend(agent.fetched.iter().filter(|m| !models.contains(m)).cloned().collect::<Vec<_>>());
        let listed: Vec<(SharedString, bool)> = models.iter().map(|m| (SharedString::from(if m == "default" { "Default model".to_owned() } else { m.clone() }), *m == config.model)).collect();
        let own = id.clone();
        let list = self.menu(Menu::Setting(name("models")), Anchor::TopRight, pressable(SharedString::from(name("models")), "Choose a model").size(px(30.)).flex().items_center().justify_center().rounded(R_SIGN).child(icon(glyph::CHEVRON_DOWN, 14.0, FAINT)), move |_, _, cx| {
            sheet(300.).children(listed.iter().zip(&models).enumerate().map(|(at, ((label, chosen), model))| {
                let (own, model) = (own.clone(), model.clone());
                Item::new(("model", at), label.clone()).chosen(*chosen).on(cx, move |this, window, cx| if let Some(prefs) = &mut this.prefs { prefs.set_model(&own, &model, window, cx) })
            })).into_any_element()
        }, cx);
        let can_fetch = config.mode == ConnectionMode::Api || matches!(id, ProviderId::Ollama | ProviderId::Gemini);
        let own = id.clone();
        let model = field()
            .child(label("Model".into()).when(can_fetch, |this| {
                this.child(link(SharedString::from(name("fetch")), if agent.fetching { "Loading…" } else { "Fetch list" }).text_size(SMALL).when(!agent.fetching, |this| this.on_click(cx.listener(move |this, _, window, cx| this.fetch_models(&own, window, cx)))))
            }))
            .child(well(Input::new(&agent.model).aria_label(format!("{} model", short_label(&id)))).pr(px(2.)).child(list))
            .when(config.mode == ConnectionMode::Api && id != ProviderId::Ollama, |this| this.child(small(price_note(&id, &config.model))));

        let levels = effort_levels(&id, &config.mode, &config.model, agy);
        let effort = effective_effort(&id, &config.mode, &config.model, &config.reasoning_effort, agy);
        let effort_field = if levels.len() < 2 {
            select(SharedString::from(name("effort")), "Effort").opacity(0.55).cursor_default().tooltip(tip(format!("{} has no effort setting here.", short_label(&id)))).child(div().flex_1().child(effort_label(&effort).0.to_owned())).into_any_element()
        } else {
            let own = id.clone();
            let choices = levels.iter().map(|level| (SharedString::from(effort_label(level).0.to_owned()), *level == effort)).collect();
            self.dropdown(name("effort"), effort_label(&effort).0.to_owned(), choices, move |this, at, _, cx| {
                let level = levels[at].clone();
                this.set_agent(&own, cx, |config| config.reasoning_effort = level);
            }, cx)
        };

        let last = if config.mode == ConnectionMode::Api && id != ProviderId::Ollama {
            let shown = match &agent.saved {
                KeyStatus::Saved(masked) => format!("API key ({masked})"),
                KeyStatus::Locked => "API key (can’t be read here)".into(),
                KeyStatus::Missing => "API key (not set)".into(),
            };
            let saved = agent.saved != KeyStatus::Missing;
            let clears = agent.clear && agent.key.read(cx).value().is_empty();
            let own = id.clone();
            field()
                .child(label(shown).when(saved && !clears, |this| {
                    this.child(link(SharedString::from(name("clear")), "Clear").text_size(SMALL).on_click(cx.listener(move |this, _, window, cx| {
                        let Some(agent) = this.prefs.as_mut().and_then(|prefs| prefs.fields(&own)) else { return };
                        agent.clear = true;
                        agent.key.clone().update(cx, |state, cx| state.set_value("", window, cx));
                        cx.notify();
                    })))
                }))
                .child(well(Input::new(&agent.key).aria_label("API key")))
                .when(clears, |this| this.child(small("Clears on save".into())))
        } else if config.mode == ConnectionMode::Cli {
            field().child(label("Command (optional)".into())).child(well(Input::new(&agent.command).aria_label("Command"))).when(!found, |this| this.child(small(format!("Install: {}", meta(&id).map_or("", |m| m.cli_install_hint))).text_color(c(ASKS))))
        } else {
            field().child(label("Ollama address".into())).child(well(Input::new(&agent.address).aria_label("Ollama address")))
        };
        div().flex().flex_wrap().gap_y(px(12.)).mx(px(-4.)).mt(px(12.)).child(field().child(label("Role".into())).child(role)).child(model).child(field().child(label("Effort".into())).child(effort_field)).child(last)
    }

    fn collaboration_page(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let Some(prefs) = &self.prefs else { return vec![] };
        let draft = &prefs.draft;
        let number = |at: usize| setting(NUMBERS[at].title, NUMBERS[at].text).child(div().w(px(96.)).flex_none().child(well(Input::new(&prefs.numbers[at]).aria_label(NUMBERS[at].title))));
        let joins = [(EscalationStrategy::WarRoom, "War Room: everyone, then a judge"), (EscalationStrategy::Teammate, "One specialist, the fastest and cheapest")];
        let shown = joins.iter().find(|j| j.0 == draft.escalation_strategy).unwrap_or(&joins[0]).1;
        let choices = joins.iter().map(|(id, label)| (SharedString::from(*label), *id == draft.escalation_strategy)).collect();
        let who = self.dropdown("escalation", shown, choices, move |this, at, _, cx| this.pref(cx, |prefs| prefs.draft.escalation_strategy = if at == 0 { EscalationStrategy::WarRoom } else { EscalationStrategy::Teammate }), cx);
        let review = draft.auto_review_edits;
        vec![
            group("Limits and escalation")
                .child(number(0))
                .child(number(1))
                .child(number(2))
                .child(setting("Who joins when the lead is stuck", "").child(div().w(px(300.)).flex_none().child(who)))
                .child(number(3))
                .child(number(4))
                .child(self.toggle("escalate", "Call teammates when commands keep failing", "Automatically summon teammates when builds or tests fail repeatedly.", draft.auto_escalate_terminal, true, |s| s.auto_escalate_terminal = !s.auto_escalate_terminal, cx))
                .into_any_element(),
            group("Context and approvals")
                .child(number(5))
                .child(self.toggle("compact", "Summarize long rooms", "Automatically distills older messages into a Rolling Brief once context passes 72%, also while a workstream runs.", draft.auto_compact_context, true, |s| s.auto_compact_context = !s.auto_compact_context, cx))
                .child(self.toggle("review", "Review every file change", "Automatically ask a second model to audit every proposed file diff.", review, true, |s| { s.auto_review_edits = !s.auto_review_edits; s.auto_apply_edits &= s.auto_review_edits; }, cx))
                .child(self.toggle("apply", "Apply approved changes", "Turn on review first. Only an explicit approval from another agent allows a write.", review && draft.auto_apply_edits, review, |s| s.auto_apply_edits = !s.auto_apply_edits, cx))
                .into_any_element(),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn keeps_numbers_within_their_limits() {
        assert_eq!(["", "abc", "1", "7.6", "1000", "NaN"].map(|text| NUMBERS[0].read(text)), [30.0, 30.0, 5.0, 8.0, 100.0, 30.0]);
        let mut settings = agent_room_core::catalog::default_settings();
        for number in &NUMBERS {
            let value = (number.place)(&mut settings).0;
            assert_eq!((value, number.read(&value.to_string())), (number.usual, value), "{}", number.title);
        }
    }
}
