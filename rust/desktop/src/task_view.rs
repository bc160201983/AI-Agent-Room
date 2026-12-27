//! One task of a workstream with everything about it, large enough to read: what to do, what happens now, how it went.

use crate::composer::Draft;
use crate::dock::{one_line, since};
use crate::figures::short;
use crate::format::{moment, plural, usd};
use crate::glyphs as glyph;
use crate::icons::{icon, mark, mark_tile, sign, spinner, state_icon};
use crate::inspector::Panel;
use crate::menu::{Item, Menu, sheet, small, title};
use crate::tasks::{gate_text, proof_glyph, starts, state_hue, state_title};
use crate::text::answer;
use crate::theme::*;
use crate::window::{Dialog, OVER, RoomWindow, heading, icon_button, mono, tip};
use agent_room_core::catalog::short_label;
use agent_room_core::model::*;
use agent_room_core::work::duration;
use agent_room_core::workstream::*;
use gpui_kit::base::SelectableText;
use gpui_kit::component::popover::Popover;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// From this width on, the figures stand beside the text.
const BESIDE: f32 = 700.0;

/// The replies of the agents that worked on a task, oldest first.
fn attempts<'a>(room: &'a Room, task: &str) -> Vec<&'a RoomMessage> {
    room.messages.iter().filter(|m| m.workstream.as_ref().is_some_and(|w| w.by == StreamPart::Agent && w.task_id.as_deref() == Some(task))).collect()
}

/// The figures of a task, each with its name.
fn facts(room: &Room, task: &WorkstreamTask, running: bool) -> Vec<(&'static str, String)> {
    let mut facts = Vec::new();
    let mut add = |name, value: Option<String>| facts.extend(value.filter(|v| !v.is_empty()).map(|v| (name, v)));
    let last = attempts(room, &task.id).last().copied();
    add("Agent", task.agent.as_ref().map(|agent| short_label(agent).to_owned()));
    add("Model", last.and_then(|m| m.model.clone()).filter(|m| !m.starts_with("default")));
    add("Way of working", task.mode.as_ref().map(|mode| crate::rules::mode_name(Some(mode)).to_owned()));
    add("Comes after", task.after.as_ref().map(|after| after.iter().map(|n| format!("TASK-{}", **n)).collect::<Vec<_>>().join(", ")));
    add("Started", task.started_at.map(|at| moment(*at)));
    add("Time", match (task.started_at, task.finished_at) {
        (Some(start), Some(end)) => Some(duration((*end - *start).max(0.0))),
        (Some(start), None) if running && task.status == TaskStatus::Doing => Some(since(*start)),
        _ => None,
    });
    add("Steps", last.map(|_| attempts(room, &task.id).iter().map(|m| m.steps().len()).sum::<usize>()).filter(|n| *n > 0).map(|n| n.to_string()));
    add("Tried again", task.tries.map(|n| *n).filter(|n| *n > 0.0).map(|n| if n == 1.0 { "Once".into() } else { format!("{n} times") }));
    add("Cost", Some(*task.cost_usd).filter(|cost| *cost > 0.0).map(usd));
    facts
}

/// Pictures of a task, the newest first, each with its time: those its agents had taken, and those the orchestrator kept
/// for it.
fn pictures_of(task: &WorkstreamTask, work: &[&RoomMessage]) -> Vec<(f64, Picture)> {
    const MOST: usize = 9;
    let taken = work.iter().flat_map(|m| m.steps()).filter_map(|step| Some((step.finished_at.map_or(0.0, |at| *at), step.picture.clone()?)));
    let kept = task.proof.iter().flatten().filter_map(|p| Some((*p.at, Picture { set: p.picture.clone()?, shows: p.text.clone(), ..Default::default() })));
    let mut all: Vec<(f64, Picture)> = Vec::new();
    for (at, picture) in taken.chain(kept).filter(|(_, p)| !p.set.is_empty()) {
        if !all.iter().any(|(_, known)| known.set == picture.set) {
            all.push((at, picture));
        }
    }
    all.sort_by(|a, b| b.0.total_cmp(&a.0));
    all.truncate(MOST);
    all
}

/// How the app ends a reply when an agent could not go on.
const GAVE_UP: &str = "**The agent could not finish.** ";

/// What came of a task, as far as it is worth reading.
#[derive(Debug, Default, PartialEq)]
struct Report {
    result: Option<String>,
    /// The result is what the check or the merge said, with the output of a program in it.
    plain: bool,
    /// What the check and the merge said, when the result doesn't say it.
    check: Option<String>,
    /// Who looked at the work and what they said, when the result doesn't say it.
    review: Option<(String, String)>,
}

fn report(task: &WorkstreamTask, work: &[&RoomMessage]) -> Report {
    let kept = |text: &str| Some(text.trim().to_owned()).filter(|text| !text.is_empty());
    let short = task.result.as_deref().and_then(kept);
    let gate = task.gate.as_ref();
    let detail = gate.and_then(|gate| kept(&gate.detail));
    let plain = short.is_some() && short == detail;
    // Only the beginning of a long report is kept with its task.
    let whole = short.as_ref().filter(|_| !plain).and_then(|short| work.iter().rev().map(|m| m.content.trim()).find(|said| said.starts_with(short.as_str()))).map(str::to_owned);
    let result = whole.or(short);
    let review = gate.and_then(|gate| gate.review.as_ref()).map(|review| {
        let words = review.comments.lines().skip_while(|line| line.starts_with("VERDICT")).collect::<Vec<_>>().join("\n").trim().to_owned();
        let who = short_label(&review.reviewer_provider);
        (if review.verdict == Verdict::Approved { format!("{who} approved it") } else { format!("{who} asked for changes") }, words)
    });
    let told = |words: &str| result.as_ref().is_some_and(|result| result.contains(words));
    Report { check: detail.filter(|detail| !told(detail)), review: review.filter(|(_, words)| words.is_empty() || !told(words)), plain, result }
}

/// What an agent wrote in one try, without what the result already tells.
fn said_else(message: &RoomMessage, result: Option<&str>) -> Option<String> {
    let said = message.content.trim();
    let result = result.unwrap_or_default();
    let said = said.strip_suffix(result).and_then(|said| said.trim_end().strip_suffix(GAVE_UP.trim_end())).unwrap_or(said).trim();
    (!said.is_empty() && !result.contains(said)).then(|| said.to_owned())
}

/// Where the card starts. It hangs from there, so the buttons for the next task stay under the pointer while the height
/// changes with what there is to say.
pub fn task_top(height: Pixels) -> Pixels {
    (height * 0.07).max(px(OVER + 8.))
}

impl RoomWindow {
    /// Opens a task of the room that shows.
    pub fn show_task(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.shown().board().is_some_and(|stream| stream.tasks.iter().any(|t| t.id == id)) {
            self.open_dialog(Dialog::Task(id.to_owned()), window, cx);
        }
    }

    /// Leaves the task and writes to the orchestrator about it.
    fn ask_about_task(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.close_dialog(window, cx);
        self.set_panel(Some(Panel::Side), cx);
        let start = format!("About {name}: ");
        self.writing.side.update(cx, |state, cx| {
            let written = state.value().to_string();
            if !written.starts_with(&start) {
                state.set_value(if written.trim().is_empty() { start } else { format!("{start}{written}") }, window, cx);
            }
            let end = state.value().len();
            state.set_selected_range(end..end, cx);
            state.focus(window, cx);
        });
        self.typed(cx);
    }

    /// Leaves the task and writes the next message to the room about it.
    fn write_about_task(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.close_dialog(window, cx);
        self.back_to_room();
        let start = format!("About {name}: ");
        let room = self.room().id.clone();
        if !self.prompt_text(cx).starts_with(&start) {
            self.give_back(&room, Draft { text: start, files: vec![] }, window, cx);
        }
        self.focus_prompt(window, cx);
    }

    pub fn render_task(&mut self, id: &str, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let room = self.shown();
        let tasks = &room.board()?.tasks;
        let at = tasks.iter().position(|t| t.id == id)?;
        let task = &tasks[at];
        let running = self.live.busy(&room.id);
        let state = task_state(task, running);
        let name = task_name(task);
        let view = window.viewport_size();
        let width = f32::from(view.width * 0.94).min(920.0);
        let wide = width >= BESIDE;
        let work = attempts(&room, id);
        let gate = task.gate.as_ref().map(gate_text);
        let Report { result, plain, check, review } = report(task, &work);

        let step = |id: &'static str, glyph, label: String, to: Option<&WorkstreamTask>| {
            let button = icon_button(id, glyph, label);
            match to.map(|t| t.id.clone()) {
                Some(to) => button.on_click(cx.listener(move |this, _, _, cx| {
                    this.dialog = Some(Dialog::Task(to.clone()));
                    cx.notify();
                })),
                None => button.opacity(0.35).cursor_default(),
            }
        };
        let (before, after) = (at.checked_sub(1).and_then(|at| tasks.get(at)), tasks.get(at + 1));
        let top = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .pt(px(12.))
            .pb(px(4.))
            .pl(px(24.))
            .pr(px(16.))
            .child(state_icon(&state))
            .child(div().flex_none().font_family(mono(cx)).font_weight(CODE).text_size(SMALL).text_color(c(MUTED)).child(name.clone()))
            .child(sign(state_title(&state).to_owned(), state_hue(&state)))
            .children(gate.as_ref().map(|(text, failed)| div().min_w_0().truncate().text_size(SMALL).text_color(c(if *failed { ASK } else { LIVE })).child(*text)))
            .child(div().flex_1())
            .child(div().flex_none().text_size(SMALL).text_color(c(FAINT)).child(format!("{} of {}", at + 1, tasks.len())))
            .child(step("task-before", glyph::CHEVRON_UP, before.map_or("This is the first task".into(), |t| format!("{} · {}", task_name(t), t.title)), before))
            .child(step("task-after", glyph::CHEVRON_DOWN, after.map_or("This is the last task".into(), |t| format!("{} · {}", task_name(t), t.title)), after))
            .child(icon_button("close-task", glyph::X, "Close · Esc").on_click(cx.listener(|this, _, window, cx| this.close_dialog(window, cx))));

        let part = |title: SharedString, body: AnyElement| div().child(heading(title)).child(body);
        let mut parts: Vec<Div> = Vec::new();
        parts.extend(self.now_in_task(id));
        // What stopped it matters more than what it was about.
        let told = result.clone().map(|result| {
            let key = SharedString::from(format!("result-{id}"));
            let body = if plain {
                div().line_height(px(20.)).child(SelectableText::new(key, result)).into_any_element()
            } else {
                let text = self.answer_text(&format!("whole-{id}"), &result);
                answer(key, text, 14.0, cx).into_any_element()
            };
            if task.status == TaskStatus::Blocked {
                div().p(px(12.)).rounded(R_CARD).border_1().border_color(c(ASK_SOFT)).child(heading("Why it stopped").text_color(c(ASK))).child(body)
            } else {
                part(if task.status == TaskStatus::Done { "Result" } else { "Last report" }.into(), body)
            }
        });
        let blocked = task.status == TaskStatus::Blocked;
        let (first, later) = if blocked { (told, None) } else { (None, told) };
        parts.extend(first);
        if !task.details.trim().is_empty() {
            let text = self.answer_text(&format!("details-{id}"), &task.details);
            parts.push(part("What to do".into(), answer(SharedString::from(format!("details-{id}")), text, 14.0, cx).into_any_element()));
        }
        parts.extend(later);
        parts.extend(self.task_pictures(task, &work, cx));
        if let Some(proof) = task.proof.as_ref().filter(|p| !p.is_empty()) {
            let rows = proof.iter().map(|p| div().flex().items_start().gap(px(8.)).line_height(px(20.)).child(icon(proof_glyph(&p.kind), 14.0, LIVE).mt(px(4.))).child(div().flex_1().min_w_0().child(p.text.clone())));
            parts.push(part("Evidence".into(), div().flex().flex_col().gap(px(4.)).children(rows).into_any_element()));
        }
        if let Some(check) = check {
            parts.push(part("Check".into(), div().line_height(px(20.)).text_color(c(SOFT)).child(SelectableText::new(SharedString::from(format!("check-{id}")), check)).into_any_element()));
        }
        if let Some((title, words)) = review {
            let text = self.answer_text(&format!("review-{id}"), &words);
            parts.push(div().child(heading(title)).when(!words.is_empty(), |this| this.child(answer(SharedString::from(format!("review-{id}")), text, 14.0, cx))));
        }
        // The last reason is often the result already.
        for (at, refusal) in task.refused.as_deref().unwrap_or_default().iter().enumerate().rev().filter(|(_, r)| !result.as_ref().is_some_and(|told| told.contains(r.why.trim()))).take(4) {
            let why: Vec<&str> = refusal.why.lines().filter(|line| !line.trim_start().starts_with("VERDICT")).collect();
            let text = self.answer_text(&format!("refused-{id}-{at}"), &why.join("\n"));
            parts.push(part(format!("Why {}’s work was refused · {}", short_label(&refusal.agent), moment(*refusal.at)).into(), answer(SharedString::from(format!("refused-{id}-{at}")), text, 14.0, cx).into_any_element()));
        }
        let several = work.len() > 1;
        for (n, message) in work.iter().enumerate() {
            let changes: Vec<usize> = message.diff_proposal_ids.iter().flatten().filter_map(|id| room.diff_proposals.iter().position(|p| p.id == *id)).collect();
            let mut body = div().flex().flex_col().gap(px(8.)).children(self.render_plans(message, message.provider_id.as_ref(), cx)).children(self.render_work(&room, message, &changes, false, 12, cx));
            // The report at the end is the result above.
            let said = said_else(message, result.as_deref());
            if let Some(said) = &said {
                let text = self.answer_text(&format!("said-{}", message.id), said);
                body = body.child(answer(SharedString::from(format!("said-{}", message.id)), text, 14.0, cx));
            }
            let cards: Vec<_> = changes.iter().map(|at| self.render_change(&room, &room.diff_proposals[*at], "task", false, true, cx)).collect();
            let who = message.provider_id.as_ref().map_or("Agent", short_label);
            let title = if several { format!("Try {} · {who} · {}", n + 1, moment(*message.timestamp)) } else { "Work".to_owned() };
            if !message.steps().is_empty() || !message.plans().is_empty() || said.is_some() || !cards.is_empty() {
                parts.push(part(title.into(), body.when(!cards.is_empty(), |this| this.child(div().flex().flex_col().gap(px(8.)).pt(px(4.)).children(cards))).into_any_element()));
            }
        }
        let begins = starts(task, self.live.busy(&room.id)).map(|when| format!("{when}. Its agent begins by itself, and the others go on meanwhile."));
        let words = begins.or_else(|| {
            let waits: Vec<_> = task.after.iter().flatten().filter_map(|n| tasks.iter().find(|t| *t.number == **n && t.status != TaskStatus::Done)).map(task_name).collect();
            let turn = || "No agent has started this yet. The orchestrator gives it out when it is its turn.".to_owned();
            parts.is_empty().then(|| if waits.is_empty() { turn() } else { format!("This starts when {} {} done.", waits.join(", "), if waits.len() == 1 { "is" } else { "are" }) })
        });
        parts.extend(words.map(|words| div().text_color(c(MUTED)).line_height(px(20.)).child(words)));

        let used = self.usage.sums.tasks.get(id).map(|used| used.input.tokens + used.output.tokens).filter(|n| *n > 0);
        let mut figures = facts(&room, task, running);
        figures.extend(used.map(|n| ("Tokens", short(n))));
        let agent = task.agent.clone();
        let value = |name: &str, value: String| div().flex().min_w_0().items_center().gap(px(6.)).children(agent.as_ref().filter(|_| name == "Agent").map(|agent| mark(agent, 14.0))).child(div().min_w_0().truncate().child(value));
        let figures = (!figures.is_empty()).then(|| if wide {
            div().w(px(208.)).flex_none().flex().flex_col().gap(px(12.)).pl(px(20.)).border_l_1().border_color(c(LINE)).children(figures.into_iter().map(|(name, text)| div().child(div().text_size(SMALL).text_color(c(MUTED)).child(name)).child(value(name, text))))
        } else {
            div().flex().flex_wrap().gap_x(px(20.)).gap_y(px(8.)).pb(px(12.)).border_b_1().border_color(c(LINE)).children(figures.into_iter().map(|(name, text)| div().min_w_0().child(div().text_size(SMALL).text_color(c(MUTED)).child(name)).child(value(name, text))))
        });
        let text = div().flex_1().min_w_0().flex().flex_col().gap(px(20.)).children(parts);
        let body = if wide { div().flex().items_start().gap(px(24.)).child(text).children(figures) } else { div().flex().flex_col().gap(px(16.)).children(figures).child(text) };

        let last = work.last().map(|m| m.id.clone());
        let own = self.remote.is_none();
        let foot = (last.is_some() || own).then(|| {
            div()
                .flex()
                .flex_none()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .px(px(24.))
                .py(px(12.))
                .border_t_1()
                .border_color(c(LINE))
                .children(last.map(|message| {
                    small("task-in-chat", "Show in the chat", false).child(icon(glyph::MESSAGE_SQUARE, 14.0, MUTED)).child("Show in the chat").on_click(cx.listener(move |this, _, window, cx| {
                        this.close_dialog(window, cx);
                        this.show_message(&message, cx);
                    }))
                }))
                .children(self.give_menu("task", &room, task, cx))
                .when(own, |this| {
                    let on = room.workstream.is_some();
                    let words = if on { "Ask the orchestrator about it" } else { "Write a message about it" };
                    this.child(small("ask-about-task", words, false).child(icon(if on { glyph::WORKFLOW } else { glyph::PENCIL }, 14.0, MUTED)).child(words).on_click(cx.listener(move |this, _, window, cx| if on { this.ask_about_task(&name, window, cx) } else { this.write_about_task(&name, window, cx) })))
                })
        });
        Some(
            div()
                .id("task-view")
                .role(Role::Dialog)
                .aria_label(task.title.clone())
                .flex()
                .flex_col()
                .w(px(width))
                .min_h(px(320.).min(view.height * 0.8))
                .max_h(view.height - task_top(view.height) - px(24.))
                .border_1()
                .border_color(c(EDGE_STRONG))
                .rounded(R_SHEET)
                .bg(c(CARD))
                .shadow(float())
                .overflow_hidden()
                .child(top)
                .child(div().flex_none().px(px(24.)).pb(px(12.)).text_size(HEAD).line_height(px(27.)).font_weight(FontWeight::MEDIUM).child(task.title.clone()))
                .child(div().flex_1().min_h_0().overflow_y_scrollbar().id(SharedString::from(format!("task-body-{id}"))).child(body.px(px(24.)).pt(px(4.)).pb(px(24.))))
                .children(foot)
                .into_any_element(),
        )
    }

    /// Pictures of what a task made, the newest first.
    fn task_pictures(&self, task: &WorkstreamTask, work: &[&RoomMessage], cx: &Context<Self>) -> Option<Div> {
        let cards: Vec<Div> = pictures_of(task, work).into_iter().filter_map(|(at, picture)| {
            let shot = self.work_picture(&format!("task-{}", picture.set), &picture, cx)?;
            Some(
                div()
                    .w(px(224.))
                    .child(shot)
                    .child(div().mt(px(4.)).text_size(SMALL).line_height(px(17.)).text_color(c(SOFT)).line_clamp(3).child(picture.shows))
                    .child(div().text_size(SMALL).text_color(c(FAINT)).child(moment(at))),
            )
        }).collect();
        (!cards.is_empty()).then(|| div().child(heading("Pictures")).child(div().flex().flex_wrap().gap(px(12.)).children(cards)))
    }

    /// What happens with a task this moment, for each agent that is on it.
    fn now_in_task(&self, id: &str) -> Option<Div> {
        let all: Vec<_> = self.at_work.iter().filter(|one| one.task.as_deref() == Some(id)).map(|one| {
            div()
                .flex()
                .gap(px(12.))
                .p(px(12.))
                .rounded(R_CARD)
                .bg(c(if one.asks { ASK_SOFT } else { TINT }))
                .child(mark_tile(Some(&one.agent), 28.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .line_height(px(20.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(if one.asks { icon(glyph::CIRCLE_ALERT, 14.0, ASK).into_any_element() } else { spinner(13.0, self.beat).into_any_element() })
                                .child(div().flex_1().min_w_0().font_weight(FontWeight::MEDIUM).child(one_line(&one.now)))
                                .child(div().flex_none().text_size(SMALL).text_color(c(MUTED)).child(since(one.since))),
                        )
                        .children(one.words.as_ref().map(|words| div().mt(px(2.)).text_color(c(SOFT)).line_clamp(3).child(words.clone())))
                        .children(one.last.as_ref().map(|last| div().flex().items_center().gap(px(6.)).mt(px(2.)).text_size(SMALL).text_color(c(MUTED)).child(icon(glyph::CHECK, 12.0, LIVE)).child(div().min_w_0().truncate().child(one_line(last))))),
                )
        }).collect();
        (!all.is_empty()).then(|| div().flex().flex_col().gap(px(8.)).children(all))
    }

    /// Lets the user give a task to another agent while one works on it. Only for tasks on this computer.
    pub fn give_menu(&self, place: &'static str, room: &Room, task: &WorkstreamTask, cx: &Context<Self>) -> Option<Popover> {
        if self.remote.is_some() || task.status != TaskStatus::Doing || !self.live.busy(&room.id) {
            return None;
        }
        let others: Vec<ProviderId> = self.connected().into_iter().map(|a| a.id.clone()).filter(|id| task.agent.as_ref() != Some(id)).collect();
        if others.is_empty() {
            return None;
        }
        let key = SharedString::from(format!("give-{place}-{}", task.id));
        let label = format!("Give {} to another agent", task_name(task));
        let trigger = small(key, label.clone(), false).child(icon(glyph::ARROW_RIGHT_LEFT, 14.0, MUTED)).when(place == "task", |this| this.child("Give to…")).when(place != "task", |this| this.border_color(transparent_black()).tooltip(tip(label)));
        let (room_id, task_id, team) = (room.id.clone(), task.id.clone(), room.workstream.as_ref().map(|s| stream_agents(s).into_iter().map(|a| a.provider_id.clone()).collect::<Vec<_>>()).unwrap_or_default());
        let refused: Vec<ProviderId> = task.refused.iter().flatten().map(|r| r.agent.clone()).collect();
        Some(self.menu(Menu::Give(place, task.id.clone()), if place == "task" { Anchor::BottomLeft } else { Anchor::BottomRight }, trigger, move |_, _, cx| {
            sheet(272.)
                .child(title("Goes on from what is there already"))
                .children(others.iter().map(|agent| {
                    let (agent, room, task) = (agent.clone(), room_id.clone(), task_id.clone());
                    let times = refused.iter().filter(|id| **id == agent).count();
                    let row = Item::new(SharedString::from(format!("give-to-{agent}")), short_label(&agent).to_owned()).icon(mark(&agent, 16.0));
                    let row = if times > 0 { row.detail(format!("Its work on this was refused {}", if times == 1 { "once".into() } else { format!("{times} times") })) } else if !team.contains(&agent) { row.detail("Joins the team") } else { row };
                    row.on(cx, move |this, window, cx| {
                        let (room, task, to) = (room.clone(), task.clone(), agent.clone());
                        let name = short_label(&agent).to_owned();
                        this.work(window, cx, move |engine| engine.give_task(&room, &task, &to), move |this, (), _, cx| this.tell(format!("{name} takes over."), cx));
                    })
                }))
                .into_any_element()
        }, cx))
    }

    /// Under a task in a list: what its agent does this moment.
    pub fn now_line(&self, id: &str) -> Option<Div> {
        let all: Vec<_> = self.at_work.iter().filter(|one| one.task.as_deref() == Some(id)).collect();
        let one = all.first()?;
        let now = if one.asks || all.len() == 1 { one_line(&one.now) } else { format!("{} agents are at work", all.len()) };
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(SMALL)
                .text_color(c(if one.asks { ASK } else { MUTED }))
                .child(if one.asks { icon(glyph::CIRCLE_ALERT, 12.0, ASK).into_any_element() } else { spinner(11.0, self.beat).into_any_element() })
                .child(div().flex_1().min_w_0().truncate().child(now))
                .child(div().flex_none().child(since(one.since))),
        )
    }

    /// Says how much an agent did for a task, such as "12 steps, 2 files".
    pub fn done_in_task(room: &Room, id: &str) -> Option<String> {
        let work = attempts(room, id);
        let steps: usize = work.iter().map(|m| m.steps().len()).sum();
        let files = work.iter().flat_map(|m| m.diff_proposal_ids.iter().flatten()).filter_map(|id| room.diff_proposals.iter().find(|p| p.id == *id)).map(|p| &p.file_path).collect::<std::collections::BTreeSet<_>>().len();
        let parts: Vec<_> = [(steps, "step", "steps"), (files, "file", "files")].into_iter().filter(|(n, ..)| *n > 0).map(|(n, one, more)| plural(n, one, more)).collect();
        (!parts.is_empty()).then(|| parts.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn shows_everything_that_was_said_once() {
        let said = |content: &str| RoomMessage { content: content.into(), ..Default::default() };
        let task = |result: &str, gate: Option<TaskGate>| WorkstreamTask { result: Some(result.into()), gate, ..Default::default() };
        let gate = |detail: &str, review: Option<&str>| Some(TaskGate { detail: detail.into(), review: review.map(|words| DiffReview { reviewer_provider: ProviderId::Claude, verdict: Verdict::Approved, comments: words.into(), ..Default::default() }), ..Default::default() });
        let told = |task: &WorkstreamTask, message: &RoomMessage| {
            let report = report(task, &[message]);
            (report.result.clone(), said_else(message, report.result.as_deref()))
        };
        let some = |text: &str| Some(text.to_owned());
        // What it found before it had to give up stays, and the reason isn't there twice.
        assert_eq!(told(&task("No room left", None), &said("I found the bug.\n\n**The agent could not finish.** No room left")), (some("No room left"), some("I found the bug.")));
        assert_eq!(told(&task("No room left", None), &said("**The agent could not finish.** No room left")), (some("No room left"), None));
        // Only the beginning of a long report is kept with the task.
        assert_eq!(told(&task("A long", None), &said("A long report\n")), (some("A long report"), None));
        assert_eq!(told(&task(" ", None), &said("Earlier")), (None, some("Earlier")));

        // The output of a failed check is told once, as it is.
        let failed = report(&task("`npm test` failed\n# 3 errors", gate("`npm test` failed\n# 3 errors", None)), &[]);
        assert!(failed.plain && failed.check.is_none() && failed.result.is_some());
        // Why it could not be pushed is there beside a review, and a review can be without words.
        let sent = report(&task("Done", gate("Merged. Pushing failed: no right", Some("VERDICT: APPROVED\nGood"))), &[]);
        assert_eq!((sent.plain, sent.check, sent.review), (false, some("Merged. Pushing failed: no right"), Some(("Claude approved it".into(), "Good".into()))));
        assert_eq!(report(&task("Done", gate("", Some("VERDICT: APPROVED"))), &[]).review, Some(("Claude approved it".into(), String::new())));
        let held = report(&task("Claude did not approve it:\nNo tests", gate("Claude did not approve it:\nNo tests", Some("No tests"))), &[]);
        assert!(held.plain && held.check.is_none() && held.review.is_none());
    }

    #[test]
    fn sums_up_a_task() {
        let step = |id: &str| WorkStep { id: id.into(), ..Default::default() };
        let reply = |id: &str, by, task: &str, steps: Vec<WorkStep>, changes: &[&str]| RoomMessage { id: id.into(), workstream: Some(WrittenBy { by, task_id: Some(task.into()), ..Default::default() }), steps: Some(steps), diff_proposal_ids: Some(changes.iter().map(|id| (*id).to_owned()).collect()), model: Some(format!("model-{id}")), ..Default::default() };
        let change = |id: &str, path: &str| DiffProposal { id: id.into(), file_path: path.into(), ..Default::default() };
        let room = Room {
            messages: vec![reply("1", StreamPart::Agent, "a", vec![step("x"), step("y")], &["p", "q"]), reply("2", StreamPart::Orchestrator, "a", vec![step("z")], &[]), reply("3", StreamPart::Agent, "b", vec![], &[]), reply("4", StreamPart::Agent, "a", vec![step("w")], &["r"])],
            diff_proposals: vec![change("p", "a.js"), change("q", "b.js"), change("r", "a.js")],
            ..Default::default()
        };
        assert_eq!(attempts(&room, "a").iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["1", "4"]);
        assert_eq!((RoomWindow::done_in_task(&room, "a").as_deref(), RoomWindow::done_in_task(&room, "b")), (Some("3 steps, 2 files"), None));
        let task = WorkstreamTask { id: "a".into(), status: TaskStatus::Done, agent: Some(ProviderId::Gemini), after: Some(vec![2.0.into(), 3.0.into()]), started_at: Some(1000.0.into()), finished_at: Some(66_000.0.into()), tries: Some(1.0.into()), ..Default::default() };
        let known = facts(&room, &task, false);
        let find = |name: &str| known.iter().find(|(n, _)| *n == name).map(|(_, value)| value.as_str());
        assert_eq!((find("Agent"), find("Model"), find("Comes after"), find("Time")), (Some("Gemini"), Some("model-4"), Some("TASK-2, TASK-3"), Some("1m 5s")));
        assert_eq!((find("Steps"), find("Tried again"), find("Cost")), (Some("3"), Some("Once"), None));
    }
}
