//! What sits between the conversation and the message box: the plans and work of now, a command that waits for an
//! answer, or a way to go on after a stop. Mirrors `LiveLine.tsx`, `CommandApproval.tsx` and `StoppedLine`.

use crate::glyphs as glyph;
use crate::icons::{icon, mark_tile, spinner};
use crate::menu::{button, plain};
use crate::theme::*;
use crate::window::{RoomWindow, mono, pressable, tip};
use agent_room_core::catalog::short_label;
use agent_room_core::model::*;
use agent_room_core::rooms::now_ms;
use agent_room_core::work::{AtWork, current_plans, duration, plan_progress, visible_command};
use agent_room_core::workstream::task_name;
use agent_room_engine::CommandRequest;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

/// A double-click meant for the last command must not approve the next one.
const SURE: Duration = Duration::from_millis(600);
/// Below this height, what the agents do starts as one line.
const LOW: f32 = 600.0;
/// After this many milliseconds without a step or a word from an agent, the window says so.
const QUIET: f64 = 180_000.0;

/// Says how long a command is when its end can't be seen at once.
fn command_size(command: &str) -> Option<String> {
    let (lines, letters) = (command.lines().count(), command.chars().count());
    (lines > 8 || letters > 700).then(|| format!("{lines} {}, {} characters. Scroll to read all of it.", if lines == 1 { "line" } else { "lines" }, crate::format::grouped(letters as f64)))
}

pub fn since(time: f64) -> String {
    duration((now_ms() - time).max(0.0))
}

impl RoomWindow {
    /// The part above the message box, or nothing when the room is quiet.
    pub fn render_above(&mut self, room: &Room, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        let ask = self.live.asks.iter().find(|ask| ask.room_id == room.id).cloned();
        self.note_ask(ask.as_ref(), cx);
        let docked: Vec<&RoomMessage> = room.messages.iter().filter(|m| self.docked.contains(&m.id)).collect();
        let writer = if let [only] = docked[..] { only.provider_id.as_ref() } else { None };
        let plans: Vec<Div> = current_plans(&docked).into_iter().map(|plan| self.plan("now", plan, docked.len() > 1 || Some(&plan.provider_id) != writer, true, cx).px(px(12.)).py(px(6.)).border_b_1().border_color(c(EDGE))).collect();
        // One agent's request already shows under this line, so the line gives way to it.
        let only_asks = self.at_work.len() == 1 && self.at_work[0].asks && ask.is_some();
        let live = (!self.at_work.is_empty() && !only_asks).then(|| self.now_card(room, window, cx));
        let open_tasks = room.tasks().iter().any(|t| t.status != TaskStatus::Done);
        let stopped = room.workstream.is_some() && open_tasks && !self.live.busy(&room.id);
        if plans.is_empty() && live.is_none() && ask.is_none() && !stopped {
            return None;
        }
        let card = div()
            .w_full()
            .max_w(px(COLUMN - 24.))
            .overflow_hidden()
            .border_1()
            .border_b_0()
            .border_color(c(EDGE))
            .rounded_t(R_CARD)
            .bg(c(CARD))
            .children(plans)
            .children(live)
            .children(ask.map(|ask| self.approval(room, &ask, cx)))
            .when(stopped, |this| this.child(self.stopped(room, cx)));
        Some(div().flex().flex_none().justify_center().px(px(GUTTER + 12.)).pt(px(8.)).child(card))
    }

    /// Remembers since when a command is being asked about, and draws it again when it can be approved.
    fn note_ask(&mut self, ask: Option<&CommandRequest>, cx: &mut Context<Self>) {
        if self.asked.as_ref().map(|(id, _)| id) == ask.map(|ask| &ask.id) {
            return;
        }
        self.asked = ask.map(|ask| (ask.id.clone(), Instant::now()));
        if ask.is_some() {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SURE + Duration::from_millis(20)).await;
                this.update(cx, |_, cx| cx.notify()).ok();
            })
            .detach();
        }
    }

    /// Who is at work now, on what, and what each one does this moment. It is open unless the user folded it.
    fn now_card(&self, room: &Room, window: &Window, cx: &Context<Self>) -> Div {
        let work = &self.at_work;
        let height = f32::from(window.viewport_size().height);
        let key = format!("live:{}", room.id);
        // In a low window the conversation needs the space.
        let open = self.flipped(&key) == (height < LOW);
        let others = work.len() - 1;
        let head = &work[0];
        let task = |one: &AtWork| one.task.as_ref().and_then(|id| room.tasks().iter().find(|t| t.id == *id));
        let time = |text: String| div().flex_none().text_size(SMALL).text_color(c(MUTED)).child(text);
        let fold = pressable("live-line", if open { "Hide what each agent is doing" } else { "Show what each agent is doing" }).aria_expanded(open).flex().items_center().gap(px(8.)).pl(px(12.)).pr(px(12.)).hover(|s| s.bg(c(TINT))).on_click(self.flip(key, cx));
        let chevron = || icon(if open { glyph::CHEVRON_DOWN } else { glyph::CHEVRON_RIGHT }, 14.0, MUTED);
        if !open {
            let what = task(head).map(|t| format!("{} · ", task_name(t))).unwrap_or_default() + &one_line(&head.now);
            return div().child(
                fold.min_h(px(36.))
                    .pl(px(8.))
                    .text_color(c(if head.asks { ASK } else { MUTED }))
                    .child(mark_tile(Some(&head.agent), 24.0))
                    .child(div().flex_none().font_weight(FontWeight::MEDIUM).text_color(c(TEXT)).child(short_label(&head.agent).to_owned()))
                    .child(div().flex_1().min_w_0().truncate().child(what))
                    .when(others > 0, |this| this.child(div().flex_none().mr(px(6.)).child(format!("+{others} more"))))
                    .child(spinner(13.0, self.beat))
                    .child(time(since(head.since)))
                    .child(chevron()),
            );
        }
        let tasks = room.tasks();
        let done = tasks.iter().filter(|t| t.status == TaskStatus::Done).count();
        let pausing = self.remote.is_none() && self.engine.as_ref().is_some_and(|engine| engine.is_pausing(&room.id));
        let title = if pausing {
            "Pausing after what they do now".to_owned()
        } else if work.iter().all(|one| one.orchestrator) {
            "The orchestrator is at work".into()
        } else if others == 0 {
            format!("{} is at work", short_label(&head.agent))
        } else {
            // One agent can be on two tasks at once, and the orchestrator can do something beside its own task.
            let agents = work.iter().map(|one| &one.agent).collect::<BTreeSet<_>>().len();
            let on = work.iter().filter_map(|one| one.task.as_ref()).collect::<BTreeSet<_>>().len();
            match agents {
                _ if agents < work.len() && on > 1 => format!("{on} tasks are being worked on"),
                1 => format!("{} is at work", short_label(&head.agent)),
                _ => format!("{agents} agents are at work"),
            }
        };
        let rows: Vec<_> = work.iter().enumerate().map(|(at, one)| self.now_row(room, task(one), one, at, cx)).collect();
        div()
            .child(
                fold.min_h(px(32.))
                    .child(spinner(14.0, self.beat))
                    .child(div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(title))
                    .child(div().flex_1())
                    .when(!tasks.is_empty(), |this| {
                        let bar = div().w(px(64.)).h(px(4.)).flex_none().rounded_full().bg(c(EDGE)).child(div().h_full().w(relative(done as f32 / tasks.len() as f32)).rounded_full().bg(c(LIVE)));
                        this.when(self.fits.main >= 620.0, |this| this.child(bar)).child(time(format!("{done} of {} done", crate::format::plural(tasks.len(), "task", "tasks"))))
                    })
                    .children(self.live.runs.get(&room.id).map(|run| time(since(run.start)).id("run-time").tooltip(tip("How long this run has been going"))))
                    .child(chevron()),
            )
            .child(div().id("at-work").max_h(px((height * 0.3).clamp(76.0, 264.0))).overflow_y_scroll().children(rows))
    }

    /// One agent at work: its task, what it does this moment and since when, and what it wrote or did last.
    fn now_row(&self, room: &Room, task: Option<&WorkstreamTask>, one: &AtWork, at: usize, cx: &Context<Self>) -> Div {
        let name = short_label(&one.agent);
        let part = task.map(|t| (task_name(t), t.title.clone())).or_else(|| one.orchestrator.then(|| ("Orchestrator".to_owned(), String::new())));
        let alone = self.at_work.len() == 1 && part.is_none();
        let quiet = one.thinking && now_ms() - one.since > QUIET;
        let message = one.message.as_ref().and_then(|id| room.messages.iter().rev().find(|m| m.id == *id));
        let plan = message.filter(|m| !self.docked.contains(&m.id)).and_then(|m| m.plans().iter().find(|p| p.provider_id == one.agent && !p.steps.is_empty())).map(plan_progress);
        let label = match &part {
            Some((task, _)) if one.task.is_some() => format!("Open {task}"),
            _ => format!("Go to what {name} writes"),
        };
        let small = |text: String| div().flex_none().text_size(SMALL).text_color(c(MUTED)).child(text);
        let below = one.words.as_ref().map(|words| (glyph::MESSAGE_SQUARE_TEXT, words)).or(one.last.as_ref().map(|last| (glyph::CHECK, last)));
        let (task_id, message_id) = (one.task.clone(), one.message.clone());
        // Not beside somebody who reviews the task.
        let give = task.filter(|t| t.agent.as_ref() == Some(&one.agent)).and_then(|t| self.give_menu("card", room, t, cx));
        let row = pressable(SharedString::from(format!("at-work-{at}")), label.clone())
            .group("at-work")
            .flex()
            .flex_1()
            .min_w_0()
            .gap(px(8.))
            .px(px(12.))
            .py(px(6.))
            .tooltip(tip(label))
            .on_click(cx.listener(move |this, _, window, cx| match (&task_id, &message_id) {
                (Some(task), _) => this.show_task(task, window, cx),
                (None, Some(message)) => this.show_message(message, cx),
                _ => {}
            }))
            .child(mark_tile(Some(&one.agent), 24.0).mt(px(1.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .line_height(px(19.))
                    // The line above already names an agent that works alone.
                    .when(!alone, |this| this.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(div().flex_none().font_weight(FontWeight::MEDIUM).child(name.to_owned()))
                            .when(part.is_none(), |this| this.child(div().flex_1()))
                            .children(part.map(|(task, title)| div().flex_1().min_w_0().truncate().text_color(c(MUTED)).child(if title.is_empty() { task } else { format!("{task} · {title}") })))
                            .children(plan.map(|(done, total, _)| small(format!("Plan {done}/{total}"))))
                            .child(small(since(one.started))),
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .text_color(c(if one.asks { ASK } else { TEXT }))
                            .child(if one.asks { icon(glyph::CIRCLE_ALERT, 13.0, ASK).into_any_element() } else { spinner(12.0, self.beat).into_any_element() })
                            .child(div().min_w_0().truncate().child(one_line(&one.now)))
                            .children(one.last.as_ref().filter(|_| one.thinking && one.words.is_some()).map(|last| div().min_w_0().flex_1().truncate().text_size(SMALL).text_color(c(FAINT)).child(format!("after: {}", one_line(last)))))
                            .child(if quiet {
                                div().id(("quiet", at)).flex_none().text_size(SMALL).text_color(c(ASK)).tooltip(tip("It may still be thinking about something long. Stop it with Esc if you don’t want to wait.")).child(format!("nothing new for {}", since(one.since))).into_any_element()
                            } else {
                                small(since(one.since)).into_any_element()
                            }),
                    )
                    .children(below.map(|(glyph, text)| div().flex().items_center().gap(px(8.)).text_size(SMALL).text_color(c(MUTED)).child(icon(glyph, 12.0, FAINT)).child(div().flex_1().min_w_0().truncate().child(one_line(text))))),
            );
        div().flex().items_center().border_t_1().border_color(c(EDGE)).hover(|s| s.bg(c(TINT))).child(row).children(give.map(|menu| div().flex_none().mr(px(8.)).child(menu)))
    }

    /// Brings a message of the conversation into view.
    pub fn show_message(&mut self, message: &str, cx: &mut Context<Self>) {
        self.back_to_room();
        if let Some(at) = self.shown().messages.iter().position(|m| m.id == message) {
            self.scroller.update(cx, |scroller, cx| scroller.scroll_to_item(at, cx));
            cx.notify();
        }
    }

    fn approval(&self, room: &Room, ask: &CommandRequest, cx: &Context<Self>) -> Stateful<Div> {
        let ready = self.asked.as_ref().is_some_and(|(id, at)| *id == ask.id && at.elapsed() >= SURE);
        let answer = |approved: bool| {
            let id = ask.id.clone();
            cx.listener(move |this, _, window, cx| {
                this.answer_command(&id, approved, window, cx);
                this.focus_prompt(window, cx);
            })
        };
        let quiet = |id: &'static str, label: &'static str| button(id, label, false).min_h(px(28.)).border_color(transparent_black()).text_size(BASE).child(label);
        // What later commands may do is set on the PC that runs them.
        let here = self.remote.is_none();
        let place = if room.workstream.is_some() { "Sets this workstream to Full access. Change it beside the message box." } else { "Turn it off below the message box." };
        div()
            .id("approval")
            .role(Role::Group)
            .aria_label("Command waiting for approval")
            .p(px(8.))
            .pb(px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_color(c(MUTED))
                    .child(mark_tile(Some(&ask.provider_id), 24.0))
                    .child(div().font_weight(FontWeight::MEDIUM).text_color(c(TEXT)).child(short_label(&ask.provider_id).to_owned()))
                    .child("wants to run a command"),
            )
            .child(
                div()
                    .id(SharedString::from(format!("command-{}", ask.id)))
                    .mt(px(8.))
                    .px(px(12.))
                    .py(px(8.))
                    .max_h(px(168.))
                    .overflow_y_scroll()
                    .rounded(R_PART)
                    .bg(c(WELL))
                    .font_family(mono(cx))
                    .font_weight(CODE)
                    .text_size(SMALL)
                    .line_height(px(19.))
                    .text_color(c(ASKS))
                    .child(visible_command(&ask.command)),
            )
            .children(command_size(&ask.command).map(|size| div().mt(px(6.)).mx(px(4.)).text_size(SMALL).text_color(c(MUTED)).child(size)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .mt(px(8.))
                    .child(div().id("runs-in").flex_1().min_w_0().pl(px(4.)).truncate().text_size(SMALL).text_color(c(MUTED)).tooltip(tip(ask.folder.clone())).child(format!("Runs in {}", ask.folder)))
                    .child(quiet("decline", "Decline").map(|this| if ready { this.on_click(answer(false)) } else { this.opacity(0.45) }))
                    .children(here.then(|| {
                        let (id, command) = (ask.id.clone(), ask.command.trim().to_owned());
                        // A rule is one line. Longer commands are answered one by one.
                        let short = !command.contains('\n') && command.chars().count() <= 200;
                        quiet("always", "Always run this").tooltip(tip("Runs this command now, and from now on without asking in this room. Change the list in the orchestrator settings.")).when(!short, |this| this.invisible()).map(|this| {
                            if ready && short {
                                this.on_click(cx.listener(move |this, _, window, cx| {
                                    let (rule, id) = (command.clone(), id.clone());
                                    this.patch(window, cx, move |room| {
                                        let rules = room.command_rules.get_or_insert_default();
                                        if !rules.run.contains(&rule) {
                                            rules.run.push(rule);
                                        }
                                    });
                                    this.answer_command(&id, true, window, cx);
                                    this.focus_prompt(window, cx);
                                }))
                            } else {
                                this.opacity(0.45)
                            }
                        })
                    }))
                    .children(here.then(||
                        quiet("run-all", "Run all")
                            .tooltip(tip(format!("Runs this command and every later one without asking, including ones that delete or publish. {place}")))
                            .map(|this| if ready { this.on_click(cx.listener(|this, _, window, cx| {
                                this.run_all_commands(window, cx);
                                this.focus_prompt(window, cx);
                            })) } else { this.opacity(0.45) }),
                    ))
                    .child(
                        plain("approve", "Run command")
                            .min_h(px(28.))
                            .border_color(c(ASK_FILL))
                            .bg(c(ASK_FILL))
                            .text_color(c(ON_ASK))
                            .text_size(BASE)
                            .hover(|s| s.border_color(c(ASK_FILL_HOVER)).bg(c(ASK_FILL_HOVER)))
                            .child("Run command")
                            .map(|this| if ready { this.on_click(answer(true)) } else { this.opacity(0.45) }),
                    ),
            )
    }

    fn stopped(&self, room: &Room, cx: &Context<Self>) -> Div {
        let done = room.tasks().iter().filter(|t| t.status == TaskStatus::Done).count();
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .min_h(px(40.))
            .pl(px(8.))
            .pr(px(6.))
            .child(div().size(px(27.)).flex_none().flex().items_center().justify_center().border_1().border_color(c(EDGE)).rounded(R_PART).bg(c(RAISED)).child(icon(glyph::PAUSE, 14.0, SOFT)))
            .child(div().flex_none().font_weight(FontWeight::MEDIUM).child("Stopped"))
            .child(div().flex_1().min_w_0().truncate().text_color(c(MUTED)).child(format!("{done} of {} done. Continue picks up where it left off.", crate::format::plural(room.tasks().len(), "task", "tasks"))))
            .child(button("continue", "Continue", true).child(icon(glyph::PLAY, 14.0, ON_ACCENT)).child("Continue").on_click(cx.listener(|this, _, window, cx| {
                this.carry_on(window, cx);
                this.focus_prompt(window, cx);
            })))
    }
}

pub fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn says_when_a_command_is_long() {
        assert_eq!(command_size("npm test"), None);
        assert_eq!(command_size(&"a\n".repeat(9)).unwrap(), "9 lines, 18 characters. Scroll to read all of it.");
        assert!(command_size(&"x".repeat(1200)).unwrap().starts_with("1 line, 1,200 characters"));
    }
}
