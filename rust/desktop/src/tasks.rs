//! A workstream's goal, tasks and figures. Mirrors `src/components/TasksPanel.tsx`.

use crate::changes::empty;
use crate::figures::{Sums, short};
use crate::figures::worth;
use crate::format::{short_date, usd};
use crate::glyphs as glyph;
use crate::icons::{icon, mark, sign, state_icon};
use crate::menu::{small, tab};
use crate::text::answer;
use crate::theme::*;
use crate::topbar::state_color;
use crate::window::{RoomWindow, heading, mono, pressable, tip};
use agent_room_core::catalog::short_label;
use agent_room_core::json::total;
use agent_room_core::ledger::Totals;
use agent_room_core::model::*;
use agent_room_core::rules::progress;
use agent_room_core::work::duration;
use agent_room_core::workstream::*;
use gpui_kit::component::ActiveTheme;
use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

#[derive(Clone, Copy, PartialEq)]
pub enum View {
    List,
    Board,
    Insights,
}

pub fn state_title(state: &TaskStatus) -> &str {
    match state {
        TaskStatus::Doing => "In progress",
        TaskStatus::Blocked => "Blocked",
        TaskStatus::Todo => "To do",
        TaskStatus::Done => "Done",
        TaskStatus::Other(name) => name,
    }
}

/// The tasks in one state that contain the searched text, in their own order.
fn matching(tasks: &[WorkstreamTask], state: &TaskStatus, query: &str, running: bool) -> Vec<usize> {
    let wanted = query.trim().to_lowercase();
    let has = |task: &WorkstreamTask| [&task_name(task), &task.title, &task.details].iter().any(|text| text.to_lowercase().contains(&wanted));
    tasks.iter().enumerate().filter(|(_, t)| task_state(t, running) == *state && has(t)).map(|(at, _)| at).collect()
}

/// Whether the task's work passed its check and went in, and whether that is a problem.
pub fn gate_text(gate: &TaskGate) -> (&'static str, bool) {
    // Without a check, what the reviewer said is what decided.
    match gate.review.as_ref().map(|r| &r.verdict).filter(|_| gate.check == GateCheck::None && gate.outcome != GateOutcome::Empty) {
        Some(Verdict::Approved) if gate.outcome == GateOutcome::In => return ("Approved", false),
        Some(Verdict::ChangesRequested) => return ("Changes requested", true),
        _ => {}
    }
    match (&gate.outcome, &gate.check) {
        (GateOutcome::Empty, check) => ("No files changed", *check == GateCheck::Failed),
        (GateOutcome::Out, GateCheck::Failed) => ("Check failed · not merged", true),
        (GateOutcome::Out, _) => ("Not merged", true),
        (_, GateCheck::Failed) => ("Check failed", true),
        (_, GateCheck::Passed) => ("Check passed · in", false),
        _ => ("Merged", false),
    }
}

/// The part of a ring that is done, starting at the top.
fn ring(done: usize, total: usize) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let (middle, radius) = (bounds.center(), 19.0_f32);
            let mut arc = |share: f32, color: u32| {
                let points = (64.0 * share).ceil() as usize;
                let mut path = PathBuilder::stroke(px(2.5));
                for at in 0..=points {
                    let turn = std::f32::consts::TAU * share * at as f32 / points as f32;
                    let place = point(middle.x + px(radius * turn.sin()), middle.y - px(radius * turn.cos()));
                    if at == 0 { path.move_to(place) } else { path.line_to(place) }
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, c(color));
                }
            };
            arc(1.0, EDGE);
            if done > 0 {
                arc(done as f32 / total as f32, ACCENT);
            }
        },
    )
    .absolute()
    .inset_0()
}

impl RoomWindow {
    pub fn render_tasks_panel(&mut self, room: &Room, cx: &mut Context<Self>) -> Div {
        let Some(stream) = room.board() else { return div() };
        let tasks = &stream.tasks;
        let running = self.live.busy(&room.id);
        let query = self.search.read(cx).value().to_string();
        let order = if self.view == View::Board { [TaskStatus::Todo, TaskStatus::Doing, TaskStatus::Blocked, TaskStatus::Done] } else { [TaskStatus::Doing, TaskStatus::Blocked, TaskStatus::Todo, TaskStatus::Done] };
        let groups = order.map(|state| (matching(tasks, &state, &query, running), state));
        let none = groups.iter().all(|(found, _)| found.is_empty());
        let content = match self.view {
            View::Insights => insights(room, running, &self.usage.sums),
            _ if tasks.is_empty() => empty("No tasks yet.".into()),
            _ if none => empty("No tasks match.".into()),
            View::List => {
                let sections: Vec<_> = groups
                    .iter()
                    .filter(|(found, _)| !found.is_empty())
                    .map(|(found, state)| {
                        let rows: Vec<_> = found.iter().map(|at| self.task_row(&tasks[*at], state, running, cx)).collect();
                        div().child(heading(state_title(state).to_owned()).child(div().text_color(c(FAINT)).child(found.len().to_string()))).children(rows)
                    })
                    .collect();
                div().flex().flex_col().gap(px(16.)).children(sections)
            }
            View::Board => {
                // As many beside each other as fit, so that a title never becomes a tower of single words.
                let width = if self.fits.alone { self.fits.top() } else { self.fits.panel };
                let columns: Vec<_> = groups
                    .iter()
                    .filter(|(found, state)| *state != TaskStatus::Blocked || !found.is_empty())
                    .map(|(found, state)| {
                        let cards: Vec<_> = found.iter().map(|at| self.task_card(room, &tasks[*at], state, cx)).collect();
                        div()
                            .min_w_0()
                            .child(div().flex().items_center().gap(px(8.)).h(px(24.)).child(sign(state_title(state).to_owned(), state_hue(state))).child(div().text_size(SMALL).text_color(c(MUTED)).child(found.len().to_string())))
                            .children(cards)
                    })
                    .collect();
                let beside = if width < 300.0 { 1 } else if width < 620.0 { 2 } else { columns.len() as u16 };
                div().grid().grid_cols(beside).items_start().gap_x(px(12.)).gap_y(px(16.)).children(columns)
            }
        };
        let done = tasks.iter().filter(|t| t.status == TaskStatus::Done).count();
        let tabs = [(View::List, "List"), (View::Board, "Board"), (View::Insights, "Insights")].map(|(view, title)| {
            let on = self.view == view;
            tab(title, title, on)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.view = view;
                    cx.notify();
                }))
                .child(title)
        });
        div()
            .child(self.task_goal(room, &stream.goal, done, tasks.len(), cx))
            .child(div().flex().gap(px(16.)).mb(px(12.)).border_b_1().border_color(c(LINE)).children(tabs))
            .when(self.view != View::Insights && !tasks.is_empty(), |this| this.child(div().mb(px(12.)).child(Input::new(&self.search).prefix(icon(glyph::SEARCH, 14.0, MUTED)).cleanable(true))))
            .child(content)
    }

    /// The goal, and how many of its tasks are done.
    fn task_goal(&self, room: &Room, goal: &str, done: usize, total: usize, cx: &Context<Self>) -> Div {
        let key = format!("task-goal:{}", room.id);
        let full = self.flipped(&key);
        let so_far = progress(room.tasks());
        div()
            .flex()
            .items_center()
            .gap(px(16.))
            .mb(px(12.))
            .child(div().relative().size(px(42.)).flex_none().flex().items_center().justify_center().text_size(SMALL).font_weight(FontWeight::MEDIUM).child(ring(done, total)).child(format!("{done}/{total}")))
            .child(
                pressable("task-goal", if full { "Show less" } else { "Show the full goal" })
                    .aria_expanded(full)
                    .flex_1()
                    .min_w_0()
                    .line_height(px(19.))
                    .on_click(self.flip(key, cx))
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .gap(px(12.))
                            .text_size(SMALL)
                            .text_color(c(MUTED))
                            .child("Goal")
                            .when(so_far.built + so_far.looked > 0, |this| this.child(div().id("built-looked").min_w_0().truncate().tooltip(tip("Finished tasks that changed the project, and those that only looked, tested or measured")).child(format!("Built {}, tested or looked {}", so_far.built, so_far.looked)))),
                    )
                    .child(if full { div().id("task-goal-text").max_h(px(360.)).overflow_y_scroll().child(goal.to_owned()).into_any_element() } else { div().line_clamp(2).text_ellipsis().child(goal.split_whitespace().collect::<Vec<_>>().join(" ")).into_any_element() }),
            )
    }

    fn open_task(&self, task: &WorkstreamTask, cx: &Context<Self>) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let id = task.id.clone();
        cx.listener(move |this, _, _, cx| {
            this.task = if this.task.as_ref() == Some(&id) { None } else { Some(id.clone()) };
            cx.notify();
        })
    }

    fn task_row(&mut self, task: &WorkstreamTask, state: &TaskStatus, running: bool, cx: &mut Context<Self>) -> Div {
        let open = self.task.as_ref() == Some(&task.id);
        let done = *state == TaskStatus::Done;
        div()
            .mx(px(-8.))
            .rounded(R_PART)
            .when(open, |this| this.bg(c(CARD)))
            .child(
                pressable(SharedString::from(format!("task-{}", task.id)), task.title.clone())
                    .aria_expanded(open)
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .min_h(px(30.))
                    .px(px(8.))
                    .py(px(4.))
                    .rounded(R_PART)
                    .hover(|s| s.bg(c(TINT)))
                    .on_click(self.open_task(task, cx))
                    .child(state_icon(state))
                    .child(div().flex_1().min_w_0().when(!open, |this| this.truncate()).when(done, |this| this.text_color(c(MUTED))).child(task.title.clone()))
                    .child(div().flex_none().font_family(mono(cx)).font_weight(CODE).text_size(SMALL).text_color(c(FAINT)).child(task_name(task).to_string()))
                    .children(task.agent.as_ref().map(|agent| mark(agent, 14.0).when(done, |this| this.opacity(0.55)))),
            )
            .children(self.now_line(&task.id).or_else(|| starts_line(task, running)).filter(|_| !open).map(|line| line.pl(px(32.)).pr(px(8.)).pb(px(6.))))
            .when(open, |this| {
                let id = task.id.clone();
                let whole = small("open-task", "Open the whole task", false).child(icon(glyph::MAXIMIZE_2, 13.0, MUTED)).child("Open the whole task").on_click(cx.listener(move |this, _, window, cx| this.show_task(&id, window, cx)));
                this.child(self.task_details(task, cx).pl(px(32.)).pr(px(12.)).pb(px(8.))).child(div().flex().pl(px(32.)).pb(px(12.)).child(whole))
            })
    }

    fn task_card(&mut self, room: &Room, task: &WorkstreamTask, state: &TaskStatus, cx: &mut Context<Self>) -> Div {
        let id = task.id.clone();
        let done = if *state == TaskStatus::Done { Self::done_in_task(room, &task.id) } else { None };
        div()
            .mt(px(8.))
            .border_1()
            .border_color(if *state == TaskStatus::Blocked { c(ASK_SOFT) } else { c(EDGE) })
            .rounded(R_CARD)
            .bg(c(RAISED))
            .shadow(lift())
            .hover(|s| s.border_color(c(EDGE_STRONG)))
            .child(
                pressable(SharedString::from(format!("card-{}", task.id)), task.title.clone())
                    .px(px(12.))
                    .py(px(8.))
                    .line_height(px(19.))
                    .tooltip(tip(format!("Open {}", task_name(task))))
                    // A card is too narrow to read in, so the task opens over the window.
                    .on_click(cx.listener(move |this, _, window, cx| this.show_task(&id, window, cx)))
                    .child(div().when(*state == TaskStatus::Done, |this| this.text_color(c(SOFT))).child(task.title.clone()))
                    .child(div().flex().items_center().justify_between().min_h(px(18.)).mt(px(4.)).font_family(mono(cx)).font_weight(CODE).text_size(SMALL).text_color(c(FAINT)).child(task_name(task).to_string()).children(done.map(|done| div().flex_1().min_w_0().px(px(8.)).truncate().font_family(cx.theme().font_family.clone()).child(done))).children(task.agent.as_ref().map(|agent| mark(agent, 14.0))))
                    .children(self.now_line(&task.id).or_else(|| starts_line(task, self.live.busy(&room.id))).map(|line| line.mt(px(4.)))),
            )
    }

    fn task_details(&mut self, task: &WorkstreamTask, cx: &mut Context<Self>) -> Div {
        let gate = task.gate.as_ref().map(|gate| (gate_text(gate), gate.detail.clone()));
        let took = task.started_at.zip(task.finished_at).map(|(start, end)| duration(*end - *start));
        let result = task.result.as_deref().filter(|r| !r.is_empty());
        let result = result.map(|result| {
            let key = format!("task-{}", task.id);
            let text = self.answer_text(&key, result);
            let title = if task.status == TaskStatus::Blocked { "Why it stopped" } else { "Result" };
            div().child(div().mt(px(8.)).font_weight(FontWeight::MEDIUM).text_color(c(SOFT)).child(title)).child(answer(SharedString::from(format!("result-{key}")), text, 13.5, cx).text_color(c(SOFT)))
        });
        let nothing = result.is_none() && task.details.is_empty();
        div()
            .text_size(BASE)
            .line_height(px(20.))
            .text_color(c(MUTED))
            .when(task.agent.is_some() || gate.is_some(), |this| {
                this.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_size(SMALL)
                        .children(task.agent.as_ref().map(|agent| div().flex().items_center().gap(px(6.)).child(mark(agent, 13.0)).child(short_label(agent).to_owned())))
                        .children(gate.map(|((text, failed), detail)| div().id(SharedString::from(format!("gate-{}", task.id))).text_color(c(if failed { ASK } else { LIVE })).when_some(Some(detail).filter(|d| !d.is_empty()), |this, detail| this.tooltip(tip(detail))).child(text))),
                )
            })
            .children(facts_of(task, self.live.busy(&self.room().id)))
            .when(!task.details.is_empty(), |this| this.child(task.details.clone()))
            .children(task.proof.as_ref().filter(|p| !p.is_empty()).map(|proof| {
                div().mt(px(8.)).child(div().font_weight(FontWeight::MEDIUM).text_color(c(SOFT)).child("Evidence")).children(proof.iter().map(|p| {
                    div().flex().items_start().gap(px(8.)).child(icon(proof_glyph(&p.kind), 13.0, LIVE).mt(px(4.))).child(div().flex_1().min_w_0().child(p.text.clone()))
                }))
            }))
            .children(task.gate.as_ref().and_then(|g| g.review.as_ref()).filter(|r| r.verdict != Verdict::Approved).map(|review| {
                div().mt(px(8.)).child(div().font_weight(FontWeight::MEDIUM).text_color(c(ASK)).child(format!("{} asked for changes", short_label(&review.reviewer_provider)))).child(review.comments.lines().skip(1).collect::<Vec<_>>().join("\n").trim().to_owned())
            }))
            .children(result)
            .when(nothing, |this| this.child("No details yet."))
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .mt(px(8.))
                    .text_size(SMALL)
                    .when(*task.cost_usd > 0.0, |this| this.child(usd(*task.cost_usd)))
                    .children(took)
                    .child(short_date(*task.finished_at.or(task.started_at).unwrap_or(task.created_at))),
            )
    }
}

/// When a task that was lined up starts, such as "Starts once TASK-1 is done". Nothing starts by itself while nobody works.
pub fn starts(task: &WorkstreamTask, running: bool) -> Option<String> {
    task.lined_up.as_ref().filter(|_| running && task.status == TaskStatus::Todo).map(|when| format!("Starts {when}"))
}

fn starts_line(task: &WorkstreamTask, running: bool) -> Option<Div> {
    // A card is narrow, so why it waits is only in the task itself.
    let words = starts(task, running)?;
    let short = words.split(',').next().unwrap_or_default().to_owned();
    Some(div().text_size(SMALL).text_color(c(MUTED)).truncate().child(short))
}

pub fn state_hue(state: &TaskStatus) -> Hue {
    match state {
        TaskStatus::Doing => BLUE,
        TaskStatus::Blocked => AMBER,
        TaskStatus::Done => GREEN,
        _ => GREY,
    }
}

/// What a task waits for, how it is worked on and how often it was tried again.
fn facts_of(task: &WorkstreamTask, running: bool) -> Option<Div> {
    let mut facts = Vec::from_iter(starts(task, running));
    if let Some(mode) = &task.mode {
        facts.push(crate::rules::mode_name(Some(mode)).to_owned());
    }
    if let Some(after) = task.after.as_ref().filter(|a| !a.is_empty()) {
        facts.push(format!("After {}", after.iter().map(|n| format!("TASK-{}", **n)).collect::<Vec<_>>().join(", ")));
    }
    if let Some(tries) = task.tries.map(|n| *n).filter(|n| *n > 0.0) {
        facts.push(if tries == 1.0 { "Tried again once".into() } else { format!("Tried again {tries} times") });
    }
    (!facts.is_empty()).then(|| div().text_size(SMALL).text_color(c(FAINT)).child(facts.join(" · ")))
}

pub fn proof_glyph(kind: &ProofKind) -> crate::icons::Glyph {
    match kind {
        ProofKind::Review => glyph::SHIELD_CHECK,
        ProofKind::Command | ProofKind::Check => glyph::TERMINAL,
        ProofKind::Answer => glyph::USERS,
        ProofKind::Read => glyph::FILE_TEXT,
        ProofKind::Picture => glyph::IMAGE,
        _ => glyph::CHECK,
    }
}

/// How the rules worked out so far.
fn quality(stream: &Workstream) -> Option<Div> {
    stream.rules.as_ref()?;
    let tasks = &stream.tasks;
    let done: Vec<_> = tasks.iter().filter(|t| t.status == TaskStatus::Done).collect();
    let proven = done.iter().filter(|t| t.proof.as_ref().is_some_and(|p| !p.is_empty())).count();
    let approved = tasks.iter().filter(|t| t.gate.as_ref().and_then(|g| g.review.as_ref()).is_some_and(|r| r.verdict == Verdict::Approved)).count();
    let tries = total(tasks.iter().filter_map(|t| t.tries).map(|n| *n));
    let worse = stream.benchmarks.iter().flatten().filter(|r| r.regression).count();
    let row = |name: &'static str, value: String| div().flex().justify_between().py(px(6.)).border_b_1().border_color(c(LINE)).child(div().text_color(c(MUTED)).child(name)).child(value);
    Some(div().child(heading("Quality")).child(row("Done with evidence", format!("{proven} of {}", done.len()))).child(row("Approved by another agent", approved.to_string())).child(row("Automatic retries", tries.to_string())).child(row("Regressions stopped", worse.to_string())))
}

fn insights(room: &Room, running: bool, sums: &Sums) -> Div {
    let Some(stats) = workstream_stats(room, running) else { return div() };
    // What each task used, as the app wrote it down. Tasks from before that have only their cost.
    let mut by_task: Vec<(&WorkstreamTask, Option<&Totals>)> = room.board().map_or(&[][..], |stream| &stream.tasks).iter().map(|t| (t, sums.tasks.get(&t.id))).filter(|(t, used)| used.is_some() || *t.cost_usd > 0.0).collect();
    let tokens = |used: Option<&Totals>| used.map_or(0, |u| u.input.tokens + u.output.tokens);
    by_task.sort_by_key(|(_, used)| std::cmp::Reverse(tokens(*used)));
    let most = by_task.iter().map(|(_, used)| tokens(*used)).max().unwrap_or(0).max(1);
    // A request without a known price must not look as if it was free.
    let on_plans = sums.rooms.get(&room.id).and_then(|used| {
        let known = worth(used).map(|worth| format!("Plan work here would have cost {worth} at API prices."));
        let unknown = (used.unpriced() > 0).then(|| format!("{} {} no known price.", used.unpriced(), if used.unpriced() == 1 { "request has" } else { "requests have" }));
        (known.is_some() || unknown.is_some()).then(|| [known, unknown, Some("Costs has the details.".into())].into_iter().flatten().collect::<Vec<_>>().join(" "))
    });
    let counts = [(TaskStatus::Done, stats.done), (TaskStatus::Doing, stats.doing), (TaskStatus::Blocked, stats.blocked), (TaskStatus::Todo, stats.todo)];
    let tile = |title: &'static str, value: String, of: String| {
        div()
            .min_w_0()
            .px(px(12.))
            .py(px(8.))
            .border_1()
            .border_color(c(EDGE))
            .rounded(R_CARD)
            .bg(c(CARD))
            .child(div().text_size(SMALL).text_color(c(MUTED)).child(title))
            .child(div().flex().items_baseline().gap(px(4.)).child(div().text_size(HEAD).line_height(px(28.)).font_weight(FontWeight::MEDIUM).child(value)).child(div().text_size(SMALL).text_color(c(MUTED)).child(of)))
    };
    div()
        .flex()
        .flex_col()
        .gap(px(20.))
        .child(
            div()
                .grid()
                .grid_cols(2)
                .gap(px(8.))
                .child(tile("Tasks done", stats.done.to_string(), format!("of {}", stats.total)))
                .child(tile("Paid APIs", usd(stats.cost_usd()), String::new()))
                .child(tile("Time working", duration(stats.work_ms()), String::new()))
                .child(tile("Files changed", stats.files.to_string(), String::new())),
        )
        .when(stats.total > 0, |this| {
            this.child(
                div()
                    .child(heading("Progress"))
                    .child(div().flex().gap(px(2.)).h(px(8.)).children(counts.iter().filter(|(_, count)| *count > 0).map(|(state, count)| {
                        let mut part = div().h_full().min_w(px(4.)).rounded(R_MARK).bg(c(state_color(state)));
                        part.style().flex_grow = Some(*count as f32);
                        part.style().flex_basis = Some(px(0.).into());
                        part
                    })))
                    .child(div().flex().flex_wrap().gap_x(px(16.)).gap_y(px(4.)).mt(px(8.)).text_size(SMALL).text_color(c(SOFT)).children(
                        counts.iter().map(|(state, count)| div().flex().items_center().gap(px(6.)).child(div().size(px(8.)).rounded(R_MARK).bg(c(state_color(state)))).child(state_title(state).to_owned()).child(div().text_color(c(TEXT)).child(count.to_string()))),
                    )),
            )
        })
        .when_some(on_plans, |this, text| this.child(div().text_size(SMALL).line_height(px(19.)).text_color(c(MUTED)).child(text)))
        .when(!by_task.is_empty(), |this| {
            this.child(div().child(heading("Tokens by task")).child(div().flex().flex_col().gap(px(8.)).children(by_task.into_iter().map(|(task, used)| {
                let share = (tokens(used) as f64 / most as f64).max(0.01) as f32;
                let figures = [used.map(|used| short(used.input.tokens + used.output.tokens)), Some(usd(*task.cost_usd)).filter(|_| *task.cost_usd > 0.0)].into_iter().flatten().collect::<Vec<_>>().join(", ");
                div()
                    .child(div().flex().gap(px(12.)).mb(px(4.)).child(div().flex_1().min_w_0().truncate().child(task.title.clone())).child(div().flex_none().child(figures)))
                    .child(div().h(px(4.)).rounded(R_MARK).bg(c(HOVER)).child(div().h_full().w(relative(share)).rounded(R_MARK).bg(c(MUTED))))
            }))))
        })
        .children(room.workstream.as_ref().and_then(crate::rules::benchmark_history))
        .children(room.workstream.as_ref().and_then(quality))
        .children(crate::rules::agent_history(room))
        .child(div().child(heading("By role")).children(stats.by_role.iter().take(if room.workstream.as_ref().is_some_and(|s| s.rules.is_some()) { 1 } else { 2 }).map(|role| {
            div()
                .flex()
                .items_center()
                .gap(px(16.))
                .py(px(6.))
                .border_b_1()
                .border_color(c(LINE))
                .child(div().flex_1().min_w_0().child(role.title.to_string()).child(div().text_size(SMALL).text_color(c(MUTED)).child(model_name(&role.choice).to_string())))
                .child(div().flex_none().child(duration(role.work_ms)))
                .child(div().flex_none().child(usd(role.cost_usd)))
        })))
        .child(div().text_size(SMALL).line_height(px(19.)).text_color(c(MUTED)).child("Costs are for paid APIs and leave out the side chat. Time includes waiting for your approval."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn finds_tasks() {
        let task = |number: f64, title: &str, status| WorkstreamTask { number: number.into(), title: title.into(), status, ..Default::default() };
        let tasks = [task(1.0, "Fix Login", TaskStatus::Done), task(12.0, "Tests", TaskStatus::Doing), task(3.0, "Docs", TaskStatus::Todo)];
        assert_eq!(matching(&tasks, &TaskStatus::Done, " login ", false), [0]);
        // While nothing runs, a task in progress is one to do.
        assert_eq!(matching(&tasks, &TaskStatus::Todo, "", false), [1, 2]);
        assert_eq!(matching(&tasks, &TaskStatus::Todo, "task-12", false), [1]);
        assert!(matching(&tasks, &TaskStatus::Doing, "", false).is_empty() && matching(&tasks, &TaskStatus::Doing, "", true) == [1]);
    }

    #[test]
    fn says_when_a_task_starts() {
        let task = |status, when: Option<&str>| WorkstreamTask { status, lined_up: when.map(Into::into), ..Default::default() };
        let lined_up = task(TaskStatus::Todo, Some("once TASK-1 is done"));
        assert_eq!((starts(&lined_up, true).as_deref(), starts(&lined_up, false)), (Some("Starts once TASK-1 is done"), None));
        assert_eq!((starts(&task(TaskStatus::Todo, None), true), starts(&task(TaskStatus::Doing, Some("once TASK-1 is done")), true)), (None, None));
    }

    #[test]
    fn says_how_a_check_went() {
        let gate = |outcome, check| gate_text(&TaskGate { outcome, check, ..Default::default() });
        assert_eq!(gate(GateOutcome::Out, GateCheck::Failed), ("Check failed · not merged", true));
        assert_eq!(gate(GateOutcome::Out, GateCheck::None), ("Not merged", true));
        assert_eq!(gate(GateOutcome::In, GateCheck::Passed), ("Check passed · in", false));
        assert_eq!(gate(GateOutcome::In, GateCheck::None), ("Merged", false));
        assert_eq!(gate(GateOutcome::Empty, GateCheck::None), ("No files changed", false));
        let reviewed = |outcome, verdict| gate_text(&TaskGate { outcome, check: GateCheck::None, review: Some(DiffReview { verdict, ..Default::default() }), ..Default::default() });
        assert_eq!(reviewed(GateOutcome::In, Verdict::Approved), ("Approved", false));
        assert_eq!(reviewed(GateOutcome::In, Verdict::ChangesRequested), ("Changes requested", true));
    }
}
