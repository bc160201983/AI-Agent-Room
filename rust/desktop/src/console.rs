//! The fields of the side panel: the user's own terminal, the spending caps and the room's memory.
//! Mirrors `TerminalTab`, `CostsTab` and `MemoryTab` in `src/components/InspectorPanel.tsx`.

use crate::format::grouped;
use crate::glyphs as glyph;
use crate::icons::{icon, mark};
use crate::live::{Back, Log};
use crate::composer::Draft;
use crate::menu::{button, small, switch};
use crate::settings::link;
use crate::setup::well;
use crate::theme::*;
use crate::window::{RoomWindow, heading, mono, named, small_button, tip};
use agent_room_core::catalog::{PROVIDERS, short_label};
use agent_room_core::context::js_end;
use agent_room_core::model::*;
use agent_room_core::rooms::now_ms;
use gpui_kit::base::SelectableText;
use gpui_kit::base::input::InputBaseState;
use gpui_kit::component::input::{Input, InputEvent, InputMode, InputModeKind, InputState, Textarea, TextareaMode, TextareaState};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// A field that follows a saved value until someone writes in it.
struct Field<M: InputModeKind> {
    state: Entity<InputBaseState<M>>,
    /// The saved value it was last filled with, and the room that belongs to.
    shown: (String, String),
}

impl<M: InputModeKind> Field<M> {
    fn follow(&mut self, room: &str, saved: &str, window: &mut Window, cx: &mut App) {
        // What is being written stays, also when an agent changes the same thing meanwhile.
        let writing = self.shown.0 == room && self.state.read(cx).focus_handle(cx).is_focused(window) && *self.state.read(cx).value() != *self.shown.1;
        if !writing && (self.shown.0 != room || self.shown.1 != saved) {
            self.shown = (room.to_owned(), saved.to_owned());
            if *self.state.read(cx).value() != *saved {
                self.state.update(cx, |state, cx| state.set_value(saved.to_owned(), window, cx));
            }
        }
    }

    /// What was written, when it isn't what is saved.
    fn changed(&mut self, cx: &App) -> Option<(String, String)> {
        let text = self.state.read(cx).value().to_string();
        if self.shown.0.is_empty() || text == self.shown.1 {
            return None;
        }
        self.shown.1.clone_from(&text);
        Some((self.shown.0.clone(), text))
    }
}

/// The lists of a room's memory that can be added to.
struct List {
    title: &'static str,
    hint: &'static str,
    color: u32,
    struck: bool,
    placeholder: &'static str,
    button: &'static str,
    items: fn(&mut MemoryState) -> &mut Vec<String>,
}

static LISTS: [List; 4] = [
    List { title: "Pinned rules", hint: "Kept across sprints", color: TEXT, struck: false, placeholder: "Add a rule", button: "Pin", items: |m| &mut m.invariants },
    List { title: "Key decisions", hint: "", color: TEXT, struck: false, placeholder: "Add a decision", button: "Add", items: |m| &mut m.decisions },
    List { title: "Failed attempts", hint: "Rejected or didn’t work", color: MUTED, struck: true, placeholder: "Add what you tried", button: "Add", items: |m| &mut m.dead_ends },
    List { title: "Blockers", hint: "", color: ASKS, struck: false, placeholder: "Add a blocker", button: "Add", items: |m| &mut m.blockers },
];

/// Spending caps and the fallback order don't belong to a room.
const EVERYWHERE: &str = "settings";

pub struct Fields {
    command: Field<InputMode>,
    session_cap: Field<InputMode>,
    task_cap: Field<InputMode>,
    orders: Vec<Field<InputMode>>,
    goal: Field<TextareaMode>,
    brief: Field<TextareaMode>,
    additions: Vec<Entity<InputState>>,
    log: ScrollHandle,
}

impl Fields {
    pub fn new(window: &mut Window, cx: &mut Context<RoomWindow>) -> Self {
        let line = |hint: &'static str, then: fn(&mut RoomWindow, bool, &mut Window, &mut Context<RoomWindow>), window: &mut Window, cx: &mut Context<RoomWindow>| {
            let state = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
            cx.subscribe_in(&state, window, move |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => then(this, true, window, cx),
                InputEvent::Blur => then(this, false, window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            })
            .detach();
            Field { state, shown: Default::default() }
        };
        let area = |hint: &'static str, rows: usize, window: &mut Window, cx: &mut Context<RoomWindow>| {
            let state = cx.new(|cx| TextareaState::new(window, cx).auto_grow(rows, 12).placeholder(hint));
            cx.subscribe_in(&state, window, |this, _, event: &InputEvent, window, cx| if matches!(event, InputEvent::Blur) { this.keep_fields(window, cx) }).detach();
            Field { state, shown: Default::default() }
        };
        let keep: fn(&mut RoomWindow, bool, &mut Window, &mut Context<RoomWindow>) = |this, _, window, cx| this.keep_fields(window, cx);
        let additions = LISTS.iter().enumerate().map(|(at, list)| {
            let state = cx.new(|cx| InputState::new(window, cx).placeholder(list.placeholder));
            cx.subscribe_in(&state, window, move |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => this.add_to_memory(at, window, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            })
            .detach();
            state
        }).collect();
        Fields {
            command: line("cargo test / npm test", |this, entered, window, cx| if entered { this.run_terminal(window, cx) } else { this.keep_fields(window, cx) }, window, cx),
            session_cap: line("0", keep, window, cx),
            task_cap: line("0", keep, window, cx),
            orders: PROVIDERS.iter().map(|_| line("1", keep, window, cx)).collect(),
            goal: area("What is the room solving right now?", 2, window, cx),
            brief: area("", 4, window, cx),
            additions,
            log: ScrollHandle::new(),
        }
    }
}

/// An amount as it is written in a field.
fn amount(text: &str) -> f64 {
    text.trim().trim_start_matches('$').parse::<f64>().ok().filter(|n| n.is_finite()).unwrap_or(0.0).max(0.0)
}

impl RoomWindow {
    /// Shows what is saved now, unless something else is being written.
    pub fn follow_fields(&mut self, room: &Room, window: &mut Window, cx: &mut Context<Self>) {
        let settings = self.settings.clone();
        let fields = &mut self.fields;
        fields.command.follow(&room.id, &room.test_command, window, cx);
        fields.goal.follow(&room.id, &room.memory.goal, window, cx);
        fields.brief.follow(&room.id, &room.memory.rolling_brief, window, cx);
        fields.session_cap.follow(EVERYWHERE, &(*settings.session_budget_usd).to_string(), window, cx);
        fields.task_cap.follow(EVERYWHERE, &(*settings.task_budget_usd).to_string(), window, cx);
        for (id, field) in PROVIDERS.iter().zip(&mut fields.orders) {
            if let Some(config) = settings.providers.get(id) {
                field.follow(EVERYWHERE, &(*config.fallback_priority).to_string(), window, cx);
            }
        }
    }

    /// Saves what was written in the side panel.
    pub fn keep_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let fields = &mut self.fields;
        if let Some((room, command)) = fields.command.changed(cx) {
            self.work(window, cx, move |engine| engine.change_room(&room, |room| Ok(room.test_command = command)).map(drop), |_, (), _, _| {});
        }
        let fields = &mut self.fields;
        let (goal, brief) = (fields.goal.changed(cx), fields.brief.changed(cx));
        if let Some((room, goal)) = goal {
            self.change_memory(room, move |memory| memory.goal = goal, window, cx);
        }
        if let Some((room, brief)) = brief {
            self.change_memory(room, move |memory| memory.rolling_brief = brief, window, cx);
        }
        let fields = &mut self.fields;
        let (session, task) = (fields.session_cap.changed(cx), fields.task_cap.changed(cx));
        let orders: Vec<(ProviderId, f64)> = PROVIDERS.iter().zip(&mut fields.orders).filter_map(|(id, field)| Some((id.clone(), field.changed(cx)?.1.trim().parse::<f64>().ok().filter(|n| *n >= 1.0).unwrap_or(1.0).min(99.0).round()))).collect();
        if session.is_none() && task.is_none() && orders.is_empty() {
            return;
        }
        // What is saved can differ from what was typed, such as "2.50" or "-1". The fields show the saved value then.
        for field in [&mut self.fields.session_cap, &mut self.fields.task_cap].into_iter().chain(&mut self.fields.orders) {
            field.shown.1.clear();
        }
        self.change_settings(window, cx, move |settings| {
            if let Some((_, text)) = &session {
                settings.session_budget_usd = amount(text).into();
            }
            if let Some((_, text)) = &task {
                settings.task_budget_usd = amount(text).into();
            }
            for (id, order) in &orders {
                if let Some(config) = settings.providers.get_mut(id) {
                    config.fallback_priority = (*order).into();
                }
            }
        });
    }

    /// Changes the saved settings beside the window, and shows them.
    pub fn change_settings(&mut self, window: &mut Window, cx: &mut Context<Self>, change: impl Fn(&mut AppSettings) + Send + 'static) {
        // Shown at once, so that nothing jumps back while it is being saved.
        let mut now = self.settings.as_ref().clone();
        change(&mut now);
        self.settings = now.into();
        cx.notify();
        self.work(window, cx, move |engine| {
            let mut settings = engine.store.settings();
            change(&mut settings);
            engine.store.save_settings(&settings)?;
            Ok((settings, engine.store.costs(), engine.settings()))
        }, |this, (settings, costs, team), _, cx| {
            (this.settings, this.costs, this.team) = (settings.into(), costs.into(), Some(team.into()));
            cx.notify();
        });
    }

    fn change_memory(&mut self, room: String, change: impl FnOnce(&mut MemoryState) + Send + 'static, window: &mut Window, cx: &mut Context<Self>) {
        self.work(window, cx, move |engine| engine.change_room(&room, |room| {
            change(&mut room.memory);
            Ok(room.memory.updated_at = now_ms().into())
        }).map(drop), |_, (), _, _| {});
    }

    fn add_to_memory(&mut self, list: usize, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.fields.additions[list].clone();
        let text = state.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return;
        }
        state.update(cx, |state, cx| state.set_value("", window, cx));
        let items = LISTS[list].items;
        self.change_memory(self.room().id.clone(), move |memory| items(memory).push(text), window, cx);
    }

    // --- Terminal

    /// Runs the command in the Terminal tab.
    pub fn run_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.keep_fields(window, cx);
        let room = self.room();
        let command = self.fields.command.state.read(cx).value().trim().to_owned();
        if command.is_empty() || room.workspace_path.is_none() || room.read_only_workspace || self.live.logs.get(&room.id).is_some_and(|log| log.running) {
            return;
        }
        let log = self.live.logs.entry(room.id.clone()).or_default();
        log.running = true;
        log.add(&format!("\n$ {command}\n"));
        self.fields.log.scroll_to_bottom();
        let (id, to) = (room.id.clone(), room.id.clone());
        self.work_or(window, cx, move |engine| engine.run_terminal(&id, &command), |this, run, _, _| this.keep_thread(run), move |this, _, cx| {
            this.live.logs.entry(to).or_default().running = false;
            cx.notify();
        });
        cx.notify();
    }

    /// New output shows as it comes, unless the user looks at what came before.
    pub fn follow_log(&self) {
        let log = &self.fields.log;
        if log.max_offset().y + log.offset().y < px(40.) {
            log.scroll_to_bottom();
        }
    }

    fn send_log(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let room = self.room();
        let Some(log) = self.live.logs.get(&room.id).filter(|log| !log.text.trim().is_empty()) else { return };
        let text = format!("Diagnose the errors in this output and suggest a fix.\n\n{}", js_end(&log.text, 4000));
        self.send_words(text, window, cx);
    }

    /// Sends words that aren't in the message box. They wait their turn while agents work.
    pub fn send_words(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let room = self.room();
        if self.connected().is_empty() {
            return self.tell(self.no_agents().into(), cx);
        }
        if self.live.busy(&room.id) {
            self.enqueue(&room.id, text, vec![], cx);
        } else {
            self.deliver(&room.id, text.clone(), vec![], Back::Box(Draft { text, files: vec![] }), window, cx);
        }
    }

    pub fn terminal_panel(&self, room: &Room, cx: &Context<Self>) -> Div {
        let blocked = room.workspace_path.is_none() || room.read_only_workspace;
        let empty = Log::default();
        let log = self.live.logs.get(&room.id).unwrap_or(&empty);
        let written = !self.fields.command.state.read(cx).value().trim().is_empty();
        let faint = |text: &'static str| div().text_size(px(13.)).line_height(px(19.5)).text_color(c(MUTED)).child(text);
        let auto = self.settings.auto_run_test_after_build;
        let run = if log.running {
            button("stop-terminal", "Stop the command", false).min_h(px(33.)).child(icon(glyph::SQUARE, 13.0, TEXT)).child("Stop").on_click(cx.listener(|this, _, window, cx| {
                let id = this.room().id.clone();
                this.work(window, cx, move |engine| Ok(engine.stop_terminal(&id)), |_, _, _, _| {});
            }))
        } else {
            let usable = !blocked && written;
            button("run-terminal", "Run the command", true).min_h(px(33.)).child(icon(glyph::PLAY, 13.0, INK)).child("Run").when(!usable, |this| this.opacity(0.45)).when(usable, |this| this.on_click(cx.listener(|this, _, window, cx| this.run_terminal(window, cx))))
        };
        let toggle = named(div().id("auto-verify"), &"Verify applied Pipeline changes".into()).role(Role::Switch).aria_label("Verify applied Pipeline changes before final review").flex().items_center().justify_between().gap(px(14.)).mt(px(5.)).line_height(px(20.)).text_color(c(SOFT)).child(div().flex_1().min_w_0().child("Verify applied Pipeline changes before final review")).child(switch(auto, blocked));
        let has_output = !log.text.trim().is_empty();
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(9.))
            .child("Build or test command")
            .when(blocked, |this| this.child(faint("Open a project that agents can change to run commands.").text_color(c(ASKS))))
            .child(div().flex().items_center().gap(px(7.)).child(div().flex_1().min_w_0().child(well(Input::new(&self.fields.command.state).aria_label("Build or test command").font_family(mono(cx))).h(px(33.)))).child(run))
            .child(if blocked { toggle } else { toggle.tab_index(0).cursor_pointer().on_click(cx.listener(|this, _, window, cx| this.change_settings(window, cx, |settings| settings.auto_run_test_after_build ^= true))) })
            .child(faint(if self.settings.auto_escalate_terminal { "Repeated failures bring in the War Room. Change this in Settings." } else { "Repeated failures do not bring in the War Room. Change this in Settings." }))
            .child(
                div().id("terminal-log").flex_1().min_h(px(160.)).px(px(13.)).py(px(11.)).rounded(px(8.)).bg(c(WELL)).overflow_y_scroll().track_scroll(&self.fields.log).font_family(mono(cx)).font_weight(CODE).text_size(px(12.5)).line_height(px(20.)).text_color(c(SOFT))
                    .child(if log.text.is_empty() { "Run a build or test command to see its output here.".into_any_element() } else { SelectableText::new("terminal-text", log.text.trim_start_matches('\n').to_owned()).into_any_element() }),
            )
            .child(
                div().flex().items_center().justify_between().gap(px(8.))
                    .child(small("clear-terminal", "Clear", false).border_color(gpui_kit::transparent_black()).text_color(c(MUTED)).child(icon(glyph::TRASH_2, 13.0, MUTED)).child("Clear").tooltip(tip("Clears the output shown for this room.")).on_click(cx.listener(|this, _, _, cx| {
                        let id = this.room().id.clone();
                        this.live.logs.entry(id).or_default().text.clear();
                        cx.notify();
                    })))
                    .child(small("send-terminal", "Send output to room", false).child(icon(glyph::SEND, 13.0, TEXT)).child("Send output to room").tooltip(tip("Asks the agents to find the cause of the errors in the latest output and suggest a fix.")).when(!has_output, |this| this.opacity(0.45)).when(has_output, |this| this.on_click(cx.listener(|this, _, window, cx| this.send_log(window, cx))))),
            )
    }

    // --- Costs

    pub fn costs_panel(&self, cx: &Context<Self>) -> Div {
        let words = |text: String| div().text_size(px(13.5)).line_height(px(20.)).text_color(c(MUTED)).child(text);
        let cap = |label: &'static str, field: &Field<InputMode>| div().flex_1().min_w_0().child(words(label.into()).mb(px(7.))).child(well(Input::new(&field.state).aria_label(label)).h(px(33.)));
        let rows = PROVIDERS.iter().zip(&self.fields.orders).filter_map(|(id, order)| Some((self.settings.providers.get(id)?, self.costs.by_provider.get(id)?, order)));
        div()
            .flex()
            .flex_col()
            .gap(px(22.))
            .child(
                div().flex().items_end().justify_between().gap(px(12.))
                    .child(div().child(words("Estimated spend since reset".into())).child(div().text_size(px(23.)).line_height(px(31.)).child(format!("${:.4}", *self.costs.total_cost_usd))))
                    .child(small("reset-costs", "Reset Counter", false).child(icon(glyph::ROTATE_CCW, 13.0, TEXT)).child("Reset Counter").tooltip(tip("Sets the spending and the usage of every agent back to zero. What rooms have used stays in their messages.")).on_click(cx.listener(|this, _, window, cx| this.work(window, cx, |engine| engine.reset_costs(), |this, costs, _, cx| {
                        this.costs = costs.into();
                        cx.notify();
                    })))),
            )
            .child(
                div()
                    .child(div().flex().gap(px(9.)).mb(px(10.)).child(cap("Session cap ($)", &self.fields.session_cap)).child(cap("Cap for each task ($)", &self.fields.task_cap)))
                    .child(words("Set 0 for no cap. Requests reserve an estimate before they start. Actual charges may differ. Models without a listed price count at a high rate, so a cap may stop a run early. CLI usage is excluded.".into())),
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
                            .child(words(format!("{} requests, {} tokens, ${:.4}", *used.requests, grouped(*used.input_tokens + *used.output_tokens), *used.cost_usd)).text_size(px(13.))),
                    )
                    .child(div().flex_none().flex().items_center().gap(px(10.)).text_size(px(13.5)).text_color(c(MUTED)).child("Order").child(div().w(px(46.)).child(well(Input::new(&order.state).aria_label(label)).h(px(30.)))))
            })))
    }

    // --- Memory

    pub fn memory_panel(&self, room: &Room, cx: &Context<Self>) -> Div {
        let words = |text: String| div().text_size(px(13.5)).line_height(px(20.)).text_color(c(MUTED)).child(text);
        let area = |field: &Field<TextareaMode>, label: &'static str| {
            div().mt(px(4.)).px(px(1.)).py(px(8.)).border_1().border_color(c(EDGE)).rounded(px(7.)).bg(c(WELL)).child(Textarea::new(&field.state).appearance(false).bordered(false).aria_label(label).text_size(px(14.)).line_height(px(21.)).py_0())
        };
        let writable = room.workspace_path.is_some() && !room.read_only_workspace;
        let mut memory = room.memory.clone();
        let lists: Vec<_> = LISTS.iter().enumerate().map(|(at, list)| {
            let items = std::mem::take((list.items)(&mut memory));
            let state = &self.fields.additions[at];
            let typed = !state.read(cx).value().trim().is_empty();
            div()
                .child(heading(list.title).when(!list.hint.is_empty(), |this| this.child(div().text_size(px(13.)).text_color(c(FAINT)).child(list.hint))))
                .children(items.into_iter().enumerate().map(|(row, text)| {
                    let (gone, change) = (text.clone(), list.items);
                    div().flex().items_start().gap(px(6.)).py(px(6.)).border_b_1().border_color(c(LINE)).line_height(px(20.3))
                        .child(div().flex_1().min_w_0().text_color(c(list.color)).when(list.struck, |this| this.line_through()).child(text.clone()))
                        .child(small_button(SharedString::from(format!("remove-{at}-{row}")), glyph::X, 13.0, "Remove").on_click(cx.listener(move |this, _, window, cx| {
                            let gone = gone.clone();
                            // By its words, because agents may have added others meanwhile.
                            this.change_memory(this.room().id.clone(), move |memory| {
                                let items = change(memory);
                                if let Some(at) = items.iter().position(|item| *item == gone) {
                                    items.remove(at);
                                }
                            }, window, cx);
                        })))
                }))
                .child(
                    div().flex().items_center().gap(px(4.)).mt(px(3.)).min_h(px(32.)).child(icon(glyph::PLUS, 15.0, FAINT))
                        .child(div().flex_1().min_w_0().child(Input::new(state).appearance(false).bordered(false).aria_label(list.title).text_size(px(14.))))
                        .when(typed, |this| this.child(small(SharedString::from(format!("add-{at}")), format!("{} to {}", list.button, list.title), false).child(list.button).on_click(cx.listener(move |this, _, window, cx| this.add_to_memory(at, window, cx))))),
                )
        }).collect();
        div()
            .flex()
            .flex_col()
            .gap(px(22.))
            .child(
                div().flex().items_center().justify_between().gap(px(12.)).child(words("Every agent here reads this.".into())).when(writable, |this| {
                    this.child(small("export-memory", "Save .md", false).child(icon(glyph::SAVE, 13.0, TEXT)).child("Save .md").tooltip(tip("Saves this memory to .ai-agent-room/TASK_STATE.md inside your project folder.")).on_click(cx.listener(|this, _, window, cx| {
                        this.keep_fields(window, cx);
                        let id = this.room().id.clone();
                        this.work(window, cx, move |engine| engine.export_memory(&id), |this, path, window, cx| {
                            this.tell(format!("Saved {path}"), cx);
                            this.look_at_files(window, cx);
                        });
                    })))
                }),
            )
            .child(div().child(heading("Current goal")).child(area(&self.fields.goal, "Current goal")))
            .when(!room.memory.rolling_brief.is_empty(), |this| {
                this.child(div().child(heading("Conversation summary").child(link("clear-brief", "Clear").text_size(px(13.)).text_color(c(MUTED)).on_click(cx.listener(|this, _, window, cx| this.change_memory(this.room().id.clone(), |memory| memory.rolling_brief.clear(), window, cx))))).child(area(&self.fields.brief, "Conversation summary")))
            })
            .children(lists)
            .child(
                div()
                    .child(heading("Files changed"))
                    .when(room.memory.files_changed.is_empty(), |this| this.child(words("No files modified yet.".into())))
                    .children(room.memory.files_changed.iter().enumerate().map(|(at, file)| {
                        let path = file.to_string();
                        crate::window::pressable(("changed-file", at), path.clone()).py(px(6.)).border_b_1().border_color(c(LINE)).font_family(mono(cx)).font_weight(CODE).text_size(px(13.)).line_height(px(20.3)).text_color(c(SOFT)).hover(|s| s.text_color(c(TEXT))).child(path.clone()).on_click(cx.listener(move |this, _, window, cx| this.open_file(&path, None, window, cx)))
                    })),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn reads_amounts() {
        assert_eq!((amount("2.50"), amount(" $3 "), amount("-1"), amount("x"), amount("NaN"), amount("")), (2.5, 3.0, 0.0, 0.0, 0.0, 0.0));
    }
}
