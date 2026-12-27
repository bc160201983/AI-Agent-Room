//! The rules an orchestrator works under, as the user sets them, and the measurements that came of them.

use crate::format::{short_date, usd};
use crate::glyphs as glyph;
use crate::icons::{icon, mark};
use crate::menu::{Item, Menu, sheet, switch};
use crate::setup::{Setup, field, hint, select, well};
use crate::theme::*;
use crate::window::{RoomWindow, heading, pressable};
use agent_room_core::catalog::short_label;
use agent_room_core::model::*;
use agent_room_core::work::duration;
use agent_room_core::rules::{better_by, usual_rules};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::BTreeMap;

/// The parts of the settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Team,
    Rules,
    Checks,
}

/// Everything about the rules that is written or chosen so far.
pub struct RuleFields {
    /// The rules as they are switched. What is written comes from the fields below.
    pub rules: StreamRules,
    /// Workstreams from before the rules can go on without them.
    pub on: bool,
    pub measures: bool,
    minutes: Entity<InputState>,
    spend: Entity<InputState>,
    bench: Entity<InputState>,
    label: Entity<InputState>,
    tolerance: Entity<InputState>,
    run: Entity<TextareaState>,
    ask: Entity<TextareaState>,
}

fn shown(number: f64) -> String {
    if number > 0.0 { number.to_string() } else { String::new() }
}

/// The lines of a list of commands.
fn lines(text: &str) -> Vec<String> {
    text.lines().map(str::trim).filter(|line| !line.is_empty()).map(str::to_owned).collect()
}

impl RuleFields {
    pub fn new(stream: Option<&Workstream>, commands: Option<&CommandRules>, reviewers: bool, window: &mut Window, cx: &mut Context<RoomWindow>) -> Self {
        // A workstream that had no rules keeps going without them until the user switches them on.
        let on = stream.is_none_or(|s| s.rules.is_some());
        let rules = stream.and_then(|s| s.rules.clone()).unwrap_or_else(|| StreamRules { review: reviewers, ..usual_rules() });
        let benchmark = rules.benchmark.clone();
        let line = |text: String, hint: &'static str, window: &mut Window, cx: &mut Context<RoomWindow>| cx.new(|cx| InputState::new(window, cx).placeholder(hint).default_value(text));
        let list = |items: Vec<String>, hint: &'static str, window: &mut Window, cx: &mut Context<RoomWindow>| cx.new(|cx| {
            let mut state = TextareaState::new(window, cx).auto_grow(3, 6).placeholder(hint);
            state.set_value(items.join("\n"), window, cx);
            state
        });
        let commands = commands.cloned().unwrap_or_default();
        RuleFields {
            on,
            measures: benchmark.is_some(),
            minutes: line(shown(*rules.minutes), "No limit", window, cx),
            spend: line(shown(*rules.spend_usd), "No limit", window, cx),
            bench: line(benchmark.as_ref().map(|b| b.command.clone()).unwrap_or_default(), "For example python bench.py", window, cx),
            label: line(benchmark.as_ref().map(|b| b.label.clone()).unwrap_or_default(), "For example fps", window, cx),
            tolerance: line(benchmark.as_ref().map_or("5".into(), |b| b.tolerance.to_string()), "5", window, cx),
            run: list(commands.run, "One per line, for example\nnpm run bench", window, cx),
            ask: list(commands.ask, "One per line, for example\ngit push", window, cx),
            rules,
        }
    }

    /// The fields that are written in, by their names.
    fn lines(&self) -> [(&'static str, &Entity<InputState>); 5] {
        [("minutes", &self.minutes), ("spend", &self.spend), ("bench", &self.bench), ("label", &self.label), ("tolerance", &self.tolerance)]
    }

    /// What stands in every field, just as it was typed.
    pub fn typed(&self, cx: &App) -> BTreeMap<String, String> {
        let lines = self.lines().map(|(name, state)| (name.to_owned(), state.read(cx).value().to_string()));
        let lists = [("run", &self.run), ("ask", &self.ask)].map(|(name, state)| (name.to_owned(), state.read(cx).value().to_string()));
        lines.into_iter().chain(lists).collect()
    }

    /// Puts that back.
    pub fn write(&self, typed: &BTreeMap<String, String>, window: &mut Window, cx: &mut Context<RoomWindow>) {
        for (name, state) in self.lines() {
            if let Some(text) = typed.get(name) {
                state.update(cx, |state, cx| state.set_value(text.clone(), window, cx));
            }
        }
        for (name, state) in [("run", &self.run), ("ask", &self.ask)] {
            if let Some(text) = typed.get(name) {
                state.update(cx, |state, cx| state.set_value(text.clone(), window, cx));
            }
        }
    }

    /// The finished rules, or what is wrong with them.
    pub fn read(&self, cx: &App) -> Result<Option<StreamRules>, String> {
        if !self.on {
            return Ok(None);
        }
        let number = |state: &Entity<InputState>, name: &str| match state.read(cx).value().trim().trim_start_matches('$') {
            "" => Ok(0.0),
            text => text.replace(',', ".").parse::<f64>().ok().filter(|n| n.is_finite() && *n >= 0.0).ok_or_else(|| format!("Write a number for {name}, or leave it empty.")),
        };
        let command = self.bench.read(cx).value().trim().to_owned();
        if self.measures && command.is_empty() {
            return Err("Write the benchmark command, or switch the benchmark off.".into());
        }
        let benchmark = if self.measures {
            Some(Benchmark { command, label: self.label.read(cx).value().trim().into(), tolerance: number(&self.tolerance, "how much worse is still fine")?.into(), ..self.rules.benchmark.clone().unwrap_or_default() })
        } else {
            None
        };
        Ok(Some(StreamRules { minutes: number(&self.minutes, "the time limit")?.into(), spend_usd: number(&self.spend, "the spending limit")?.into(), benchmark, ..self.rules.clone() }))
    }

    pub fn commands(&self, cx: &App) -> Option<CommandRules> {
        let rules = CommandRules { run: lines(&self.run.read(cx).value()), ask: lines(&self.ask.read(cx).value()), ..Default::default() };
        (!rules.run.is_empty() || !rules.ask.is_empty()).then_some(rules)
    }

    fn duty(&self, agent: &ProviderId) -> Duty {
        self.rules.duties.iter().find(|d| d.provider_id == *agent).map(|d| d.duty.clone()).unwrap_or_default()
    }
}

fn duty_name(duty: &Duty) -> &'static str {
    match duty {
        Duty::Research => "Research and plan",
        Duty::Build => "Build",
        Duty::Review => "Review",
        _ => "Anything",
    }
}

impl RoomWindow {
    /// A switch with its name and what it does.
    fn rule(&self, id: &'static str, name: &'static str, about: &'static str, on: bool, usable: bool, flip: fn(&mut RuleFields), cx: &Context<Self>) -> Stateful<Div> {
        let row = pressable(id, name)
            .role(Role::Switch)
            .flex()
            .items_start()
            .gap(px(12.))
            .py(px(8.))
            .border_b_1()
            .border_color(c(LINE))
            .child(div().flex_1().min_w_0().child(div().text_size(BASE).child(name)).child(div().mt(px(2.)).text_size(SMALL).line_height(px(18.)).text_color(c(MUTED)).child(about)))
            .child(div().pt(px(2.)).child(switch(on, !usable)));
        if usable { row.on_click(cx.listener(move |this, _, _, cx| this.pick(cx, |setup| flip(&mut setup.rules)))) } else { row.cursor_default() }
    }

    pub fn rules_page(&self, setup: &Setup, cx: &Context<Self>) -> Div {
        let fields = &setup.rules;
        let rules = &fields.rules;
        let others = setup.agents().len() > 1 || setup.agents().first().is_some_and(|a| a.provider_id != setup.orchestrator().provider_id);
        let small = self.fits.window < 760.0;
        let column = || div().map(|this| if small { this.w_full().flex_none() } else { this.flex_1().min_w_0() }).flex().flex_col();
        let retries = *rules.retries as usize;
        let tries = |n: usize| match n {
            0 => "Never".to_owned(),
            1 => "Once".into(),
            n => format!("Up to {n} times"),
        };
        let trigger = select("rule-retries", format!("Retries, {}", tries(retries))).child(div().flex_1().child(tries(retries))).child(icon(glyph::CHEVRON_DOWN, 14.0, FAINT));
        let retry = self.menu(Menu::Setup("retries"), Anchor::TopLeft, trigger, move |_, _, cx| {
            sheet(240.).children((0..=5).map(|n| Item::new(("retry", n), tries(n)).chosen(n == retries).on(cx, move |this, _, cx| this.pick(cx, |setup| setup.rules.rules.retries = (n as f64).into())))).into_any_element()
        }, cx)
        .trigger_style(StyleRefinement::default().w_full());
        let chosen = rules.reviewer.as_ref().map(|r| r.provider_id.clone());
        let trigger = select("rule-reviewer", "Who reviews").children(chosen.as_ref().map(|id| mark(id, 16.0))).child(div().flex_1().child(chosen.as_ref().map_or("Any other agent".to_owned(), |id| short_label(id).into()))).child(icon(glyph::CHEVRON_DOWN, 14.0, FAINT));
        let reviewer = self.menu(Menu::Setup("reviewer"), Anchor::TopLeft, trigger, move |this, _, cx| {
            let any = Item::new("reviewer-any", "Any other agent").detail("Never the one that did the work").chosen(chosen.is_none()).on(cx, |this, _, cx| this.pick(cx, |setup| setup.rules.rules.reviewer = None));
            let list: Vec<AgentChoice> = this.connected().into_iter().map(|a| AgentChoice { provider_id: a.id.clone(), model: a.model.clone(), reasoning_effort: a.reasoning_effort.clone(), ..Default::default() }).collect();
            sheet(292.)
                .child(any)
                .children(list.into_iter().map(|agent| {
                    let id = agent.provider_id.clone();
                    Item::new(SharedString::from(format!("reviewer-{id}")), short_label(&id).to_owned()).icon(mark(&id, 16.0)).chosen(chosen.as_ref() == Some(&id)).on(cx, move |this, _, cx| {
                        let agent = agent.clone();
                        this.pick(cx, |setup| setup.rules.rules.reviewer = Some(agent));
                    })
                }))
                .into_any_element()
        }, cx)
        .trigger_style(StyleRefinement::default().w_full());
        let limit = |name: &'static str, state: &Entity<InputState>, about: &'static str| field(name).flex_1().child(well(Input::new(state).aria_label(name))).child(hint(about));
        let left = column()
            .when(setup.may_skip_rules(), |this| this.child(self.rule("rules-on", "Keep these rules", "This workstream was made before the rules. Switch them on to use them from the next step.", fields.on, true, |f| f.on = !f.on, cx)))
            .child(
                div()
                    .when(!fields.on, |this| this.opacity(0.45))
                    .child(self.rule("rule-evidence", "Evidence before done", "A task is done only when the app saw it work: a check or test passed after the changes, someone approved it, or for research, what was read.", rules.evidence, fields.on, |f| f.rules.evidence = !f.rules.evidence, cx))
                    .child(self.rule("rule-review", "Independent review", if others { "Another agent than the one that did the work must approve every change. Objections go back by themselves." } else { "Needs a second agent. Allow one on the Team page." }, rules.review && others, fields.on && others, |f| f.rules.review = !f.rules.review, cx))
                    .child(self.rule("rule-recover", "Take back broken work", "When work still breaks the check after its retries, its changes are reverted and the check runs again.", rules.recover, fields.on, |f| f.rules.recover = !f.rules.recover, cx))
                    .child(self.rule("rule-build", "Build before more testing", "After two tasks in a row that only looked, tested or measured, something has to be built first, such as a fix. Inside a task, 20 commands in a row without a change are the most.", rules.only_looking != Some(true), fields.on, |f| f.rules.only_looking = (f.rules.only_looking != Some(true)).then_some(true), cx))
                    .child(self.rule("rule-effort", "Think only as hard as needed", "The orchestrator and the agents work at High at the most. Hard tasks get the level you chose on the Team page. A task keeps its level from start to finish.", rules.full_effort != Some(true), fields.on, |f| f.rules.full_effort = (f.rules.full_effort != Some(true)).then_some(true), cx)),
            );
        let duties = setup.agents().into_iter().enumerate().map(|(at, agent)| {
            let (id, duty) = (agent.provider_id.clone(), fields.duty(&agent.provider_id));
            let names: [&'static str; 5] = ["duty-0", "duty-1", "duty-2", "duty-3", "duty-4"];
            let name = names[at.min(4)];
            let trigger = select(name, format!("{}, {}", short_label(&agent.provider_id), duty_name(&duty))).w(px(170.)).h(px(28.)).child(div().flex_1().child(duty_name(&duty))).child(icon(glyph::CHEVRON_DOWN, 14.0, FAINT));
            let agent = id.clone();
            let choice = self.menu(Menu::Setup(name), Anchor::TopRight, trigger, move |_, _, cx| {
                sheet(240.)
                    .children(Duty::ALL.iter().enumerate().map(|(n, duty_of)| {
                        let (agent, wanted) = (agent.clone(), duty_of.clone());
                        Item::new(("duty", n), duty_name(duty_of)).chosen(*duty_of == duty).on(cx, move |this, _, cx| {
                            let (agent, wanted) = (agent.clone(), wanted.clone());
                            this.pick(cx, |setup| {
                                let duties = &mut setup.rules.rules.duties;
                                duties.retain(|d| d.provider_id != agent);
                                if wanted != Duty::Any {
                                    duties.push(DutyOf { provider_id: agent, duty: wanted, ..Default::default() });
                                }
                            });
                        })
                    }))
                    .into_any_element()
            }, cx);
            div().flex().items_center().gap(px(8.)).min_h(px(40.)).pl(px(8.)).pr(px(6.)).when(at > 0, |this| this.border_t_1().border_color(c(EDGE))).child(mark(&id, 17.0)).child(div().flex_1().child(short_label(&id).to_owned())).child(choice)
        });
        let right = column()
            .gap(px(16.))
            .when(!fields.on, |this| this.opacity(0.45))
            .child(field("Who reviews").child(reviewer).child(hint("If its plan limit is used up, the next agent reviews instead.")))
            .child(field("What each agent is for").child(div().border_1().border_color(c(EDGE)).rounded(R_PART).children(duties)).child(hint("Work goes to agents that suit it first. Someone else only steps in when nobody else is there.")))
            .child(field("Try again by itself").child(retry).child(hint("A task that isn’t accepted goes back with the reason. When an agent’s work was refused twice, another agent takes over.")))
            .child(div().flex().gap(px(12.)).child(limit("Minutes for one run", &fields.minutes, "New tasks stop. Work underway finishes.")).child(limit("Dollars for one run", &fields.spend, "Counts API costs. Plans cost nothing extra.")));
        div().flex().when(small, |this| this.flex_col()).gap(px(if small { 19. } else { 34. })).px(px(24.)).pt(px(2.)).pb(px(20.)).child(left).child(right)
    }

    pub fn checks_page(&self, setup: &Setup, cx: &Context<Self>) -> Div {
        let fields = &setup.rules;
        let bench = fields.rules.benchmark.clone().unwrap_or_default();
        let usable = fields.on && fields.measures;
        let list = |name: &'static str, state: &Entity<TextareaState>, about: &'static str| {
            field(name).child(div().border_1().border_color(c(EDGE_STRONG)).rounded(R_PART).bg(c(WELL)).child(Textarea::new(state).appearance(false).bordered(false).aria_label(name).text_size(BASE).line_height(px(19.)))).child(hint(about))
        };
        let small = self.fits.window < 760.0;
        let column = || div().map(|this| if small { this.w_full().flex_none() } else { this.flex_1().min_w_0() }).flex().flex_col().gap(px(16.));
        let left = column()
            .child(self.rule("bench-on", "Benchmark", "Measures the project with a command and keeps every result. A task that makes it worse is not accepted.", fields.measures, fields.on, |f| f.measures = !f.measures, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .when(!usable, |this| this.opacity(0.45))
                    .child(field("Command").child(well(Input::new(&fields.bench).aria_label("Benchmark command"))).child(hint("It runs without asking, like a command you type.")))
                    .child(
                        div()
                            .flex()
                            .gap(px(12.))
                            .child(field("Word beside the number").flex_1().child(well(Input::new(&fields.label).aria_label("Word beside the number"))).child(hint("Empty takes the last number.")))
                            .child(field("Percent worse is still fine").flex_1().child(well(Input::new(&fields.tolerance).aria_label("Percent worse is still fine"))).child(hint("Measurements always vary a little."))),
                    )
                    .child(self.rule("bench-lower", "Lower is better", "For times and memory. Off for frames per second.", bench.lower_is_better, usable, |f| { let b = f.rules.benchmark.get_or_insert_default(); b.lower_is_better = !b.lower_is_better; }, cx))
                    .child(self.rule("bench-every", "After every task", "Otherwise only when the orchestrator asks. Leave it off when a run takes long.", bench.every_task, usable, |f| { let b = f.rules.benchmark.get_or_insert_default(); b.every_task = !b.every_task; }, cx)),
            );
        let right = column()
            .child(list("Commands that always run", &fields.run, "They run without asking, whatever the autonomy. Anything joined to them with && or > still asks."))
            .child(list("Commands that always ask", &fields.ask, "You approve these every time, even with Full access. This wins over the list above."));
        div().flex().when(small, |this| this.flex_col()).gap(px(if small { 19. } else { 34. })).px(px(24.)).pt(px(2.)).pb(px(20.)).child(left).child(right)
    }
}

/// The measurements as a line, with the ones that were a step back marked.
pub fn benchmark_history(stream: &Workstream) -> Option<Div> {
    let runs = stream.benchmarks.as_ref().filter(|runs| !runs.is_empty())?;
    let benchmark = stream.rules.as_ref().and_then(|r| r.benchmark.clone()).unwrap_or_default();
    let label = benchmark.label.clone();
    let recent: Vec<BenchmarkRun> = runs[runs.len().saturating_sub(40)..].to_vec();
    let values: Vec<f64> = recent.iter().map(|r| *r.value).collect();
    let (low, high) = values.iter().fold((f64::MAX, f64::MIN), |(low, high), v| (low.min(*v), high.max(*v)));
    // A flat line sits in the middle instead of at the bottom.
    let space = if high > low { (high - low) * 0.12 } else { high.abs().max(1.0) * 0.1 };
    let (low, high) = (low - space, high + space);
    let marks: Vec<(f64, bool)> = recent.iter().map(|r| (*r.value, r.regression)).collect();
    let plot = canvas(|_, _, _| {}, move |bounds, _, window, _| {
        let place = |at: usize, value: f64| {
            let across = if marks.len() > 1 { at as f32 / (marks.len() - 1) as f32 } else { 0.5 };
            point(bounds.left() + px(5.) + (bounds.size.width - px(10.)) * across, bounds.bottom() - px(5.) - (bounds.size.height - px(10.)) * ((value - low) / (high - low)) as f32)
        };
        if marks.len() > 1 {
            let mut path = PathBuilder::stroke(px(2.));
            for (at, (value, _)) in marks.iter().enumerate() {
                if at == 0 { path.move_to(place(at, *value)) } else { path.line_to(place(at, *value)) }
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, c(MUTED));
            }
        }
        for (at, (value, worse)) in marks.iter().enumerate() {
            let size = if *worse || at + 1 == marks.len() { px(8.) } else { px(5.) };
            let middle = place(at, *value);
            window.paint_quad(fill(Bounds::centered_at(middle, gpui_kit::size(size, size)), c(if *worse { BAD } else if at + 1 == marks.len() { LIVE } else { MUTED })).corner_radii(size / 2.));
        }
    })
    .w_full()
    .h(px(96.));
    let first = values[0];
    let last = *values.last()?;
    let change = better_by(&benchmark, first, last);
    let named = |value: f64| if label.is_empty() { value.to_string() } else { format!("{value} {label}") };
    let summary = if values.len() < 2 { "First measurement".to_owned() } else if change.abs() < 0.05 { "The same as the first".into() } else { format!("{:.1}% {} than the first", change.abs(), if change > 0.0 { "better" } else { "worse" }) };
    let rows = recent.iter().rev().take(6).map(|run| {
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .py(px(4.))
            .border_b_1()
            .border_color(c(LINE))
            .text_size(SMALL)
            .child(div().flex_1().min_w_0().truncate().child(run.task.clone().unwrap_or_else(|| "Project".into())))
            .when(run.regression, |this| this.child(div().flex_none().text_color(c(BAD)).child("Worse")))
            .child(div().flex_none().child(named(*run.value)))
            .child(div().flex_none().text_color(c(FAINT)).child(short_date(*run.at)))
    });
    Some(
        div()
            .child(heading("Benchmark"))
            .child(div().flex().items_baseline().gap(px(8.)).child(div().text_size(HEAD).line_height(px(31.)).child(named(last))).child(div().text_size(SMALL).text_color(c(MUTED)).child(summary)))
            .child(div().my(px(8.)).child(plot))
            .children(rows),
    )
}

/// How each agent did: what it finished, how much of that at the first try, and what it took.
pub fn agent_history(room: &Room) -> Option<Div> {
    let stream = room.workstream.as_ref()?;
    stream.rules.as_ref()?;
    let mut agents: Vec<(ProviderId, usize, usize, f64, f64)> = Vec::new();
    for message in room.messages.iter().filter(|m| m.workstream.as_ref().is_some_and(|w| w.by == StreamPart::Agent)) {
        let Some(id) = &message.provider_id else { continue };
        let at = agents.iter().position(|a| a.0 == *id).unwrap_or_else(|| {
            agents.push((id.clone(), 0, 0, 0.0, 0.0));
            agents.len() - 1
        });
        agents[at].3 += message.duration_ms.map_or(0.0, |n| *n);
        agents[at].4 += message.cost_usd.map_or(0.0, |n| *n);
    }
    for (id, done, first, ..) in &mut agents {
        for task in stream.tasks.iter().filter(|t| t.status == TaskStatus::Done && t.agent.as_ref() == Some(id)) {
            *done += 1;
            *first += usize::from(task.tries.is_none_or(|n| *n == 0.0));
        }
    }
    (!agents.is_empty()).then(|| {
        div().child(heading("By agent")).children(agents.into_iter().map(|(id, done, first, time, cost)| {
            let words = if done == 0 { "Helped with tasks".to_owned() } else { format!("{done} done, {first} at the first try") };
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .py(px(6.))
                .border_b_1()
                .border_color(c(LINE))
                .child(mark(&id, 16.0))
                .child(div().flex_1().min_w_0().child(short_label(&id).to_owned()).child(div().text_size(SMALL).text_color(c(MUTED)).child(words)))
                .child(div().flex_none().child(duration(time)))
                .child(div().flex_none().child(usd(cost)))
        }))
    })
}

/// One word for how agents work on a task.
pub fn mode_name(mode: Option<&TaskMode>) -> &'static str {
    match mode {
        Some(TaskMode::Lead) => "Lead",
        Some(TaskMode::Council) => "Council",
        Some(TaskMode::Pipeline) => "Pipeline",
        _ => "Auto",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn reads_lists_and_draws_history() {
        assert_eq!(lines(" npm test \n\n git push\n"), ["npm test", "git push"]);
        assert_eq!([shown(0.0), shown(30.0), shown(0.5)], ["", "30", "0.5"]);
        assert!(benchmark_history(&Workstream::default()).is_none());
        let run = |value: f64| BenchmarkRun { value: value.into(), ..Default::default() };
        assert!(benchmark_history(&Workstream { benchmarks: Some(vec![run(60.0)]), ..Default::default() }).is_some());
        assert_eq!([None, Some(&TaskMode::Council), Some(&TaskMode::Other("x".into()))].map(mode_name), ["Auto", "Council", "Auto"]);
    }
}
