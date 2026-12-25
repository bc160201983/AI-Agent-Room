//! What sits between the conversation and the message box: the plans and work of now, a command that waits for an
//! answer, or a way to go on after a stop. Mirrors `LiveLine.tsx`, `CommandApproval.tsx` and `StoppedLine`.

use crate::glyphs as glyph;
use crate::icons::{icon, mark, mark_tile, spinner};
use crate::menu::{button, plain};
use crate::theme::*;
use crate::window::{RoomWindow, mono, pressable, tip};
use agent_room_core::catalog::short_label;
use agent_room_core::model::*;
use agent_room_core::rooms::now_ms;
use agent_room_core::work::{AWAITING_APPROVAL, LiveWork, current_plans, duration, visible_command};
use agent_room_engine::CommandRequest;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::time::{Duration, Instant};

/// A double-click meant for the last command must not approve the next one.
const SURE: Duration = Duration::from_millis(600);

/// Says how long a command is when its end can't be seen at once.
fn command_size(command: &str) -> Option<String> {
    let (lines, letters) = (command.lines().count(), command.chars().count());
    (lines > 8 || letters > 700).then(|| format!("{lines} {}, {} characters. Scroll to read all of it.", if lines == 1 { "line" } else { "lines" }, crate::format::grouped(letters as f64)))
}

fn since(time: f64) -> String {
    duration((now_ms() - time).max(0.0))
}

impl RoomWindow {
    /// The part above the message box, or nothing when the room is quiet.
    pub fn render_above(&mut self, room: &Room, lines: &[LiveWork], cx: &mut Context<Self>) -> Option<Div> {
        let ask = self.live.asks.iter().find(|ask| ask.room_id == room.id).cloned();
        self.note_ask(ask.as_ref(), cx);
        let docked: Vec<&RoomMessage> = room.messages.iter().filter(|m| self.docked.contains(&m.id)).collect();
        let writer = if let [only] = docked[..] { only.provider_id.as_ref() } else { None };
        let plans: Vec<Div> = current_plans(&docked).into_iter().map(|plan| self.plan("now", plan, docked.len() > 1 || Some(&plan.provider_id) != writer, true, cx).px(px(13.)).py(px(7.)).border_b_1().border_color(c(EDGE))).collect();
        // One agent's request already shows under this line, so the line gives way to it.
        let only_asks = lines.len() == 1 && lines[0].text == AWAITING_APPROVAL && ask.is_some();
        let live = (!lines.is_empty() && !only_asks).then(|| self.live_line(room, lines, cx));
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
            .rounded_t(px(12.))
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

    fn live_line(&self, room: &Room, lines: &[LiveWork], cx: &Context<Self>) -> Div {
        let key = format!("live:{}", room.id);
        let open = self.flipped(&key);
        let head = &lines[0];
        let others = lines.len() - 1;
        let run = self.live.runs.get(&room.id);
        let time = |text: String| div().flex_none().text_size(px(13.)).child(text);
        div()
            .child(
                pressable("live-line", if open { "Hide what each agent is doing" } else { "Show what each agent is doing" })
                    .aria_expanded(open)
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .min_h(px(43.))
                    .pl(px(9.))
                    .pr(px(13.))
                    .text_color(c(if head.text == AWAITING_APPROVAL { ASK } else { MUTED }))
                    .hover(|s| s.bg(rgba(0xffffff05)))
                    .on_click(self.flip(key, cx))
                    .child(mark_tile(Some(&head.agent), 16.0).size(px(27.)).rounded(px(7.)))
                    .child(div().flex_none().font_weight(FontWeight::MEDIUM).text_color(c(TEXT)).child(short_label(&head.agent).to_owned()))
                    .child(div().flex_1().min_w_0().truncate().child(one_line(&head.text)))
                    .when(others > 0, |this| this.child(div().flex_none().mr(px(6.)).child(if others == 1 { "+1 agent".to_owned() } else { format!("+{others} agents") })))
                    .child(spinner(13.0, self.beat))
                    .child(time(since(head.since)))
                    .child(icon(if open { glyph::CHEVRON_DOWN } else { glyph::CHEVRON_RIGHT }, 14.0, MUTED)),
            )
            .when(open, |this| {
                let rows = lines.iter().enumerate().map(|(at, line)| {
                    div()
                        .id(("live", at))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .min_h(px(27.))
                        .tooltip(tip(line.text.clone()))
                        .child(mark(&line.agent, 13.0))
                        .child(div().flex_none().text_color(c(SOFT)).child(short_label(&line.agent).to_owned()))
                        .child(div().flex_1().min_w_0().truncate().child(one_line(&line.text)))
                        .child(time(since(line.since)))
                });
                // The run's status, unless an agent's line already says it.
                let total = run.map(|run| {
                    let status = if lines.iter().any(|line| line.text == run.status) { String::new() } else { run.status.clone() };
                    div().flex().items_center().gap(px(8.)).min_h(px(27.)).child(div().flex_1().min_w_0().truncate().child(status)).child(time(format!("Working for {}", since(run.start))))
                });
                this.child(div().flex().flex_col().px(px(14.)).pt(px(5.)).pb(px(9.)).border_t_1().border_color(c(EDGE)).text_size(px(13.5)).text_color(c(MUTED)).children(rows).children(total))
            })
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
        let quiet = |id: &'static str, label: &'static str| button(id, label, false).min_h(px(31.)).border_color(transparent_black()).text_size(px(13.5)).child(label);
        // What later commands may do is set on the PC that runs them.
        let here = self.remote.is_none();
        let place = if room.workstream.is_some() { "Sets this workstream to Full access. Change it beside the message box." } else { "Turn it off below the message box." };
        div()
            .id("approval")
            .role(Role::Group)
            .aria_label("Command waiting for approval")
            .p(px(9.))
            .pb(px(10.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .text_color(c(MUTED))
                    .child(mark_tile(Some(&ask.provider_id), 16.0).size(px(27.)).rounded(px(7.)))
                    .child(div().font_weight(FontWeight::MEDIUM).text_color(c(TEXT)).child(short_label(&ask.provider_id).to_owned()))
                    .child("wants to run a command"),
            )
            .child(
                div()
                    .id(SharedString::from(format!("command-{}", ask.id)))
                    .mt(px(8.))
                    .px(px(12.))
                    .py(px(9.))
                    .max_h(px(168.))
                    .overflow_y_scroll()
                    .rounded(px(8.))
                    .bg(c(WELL))
                    .font_family(mono(cx))
                    .font_weight(CODE)
                    .text_size(px(13.))
                    .line_height(px(20.))
                    .text_color(c(ASKS))
                    .child(visible_command(&ask.command)),
            )
            .children(command_size(&ask.command).map(|size| div().mt(px(6.)).mx(px(4.)).text_size(px(13.)).text_color(c(MUTED)).child(size)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .mt(px(9.))
                    .child(div().id("runs-in").flex_1().min_w_0().pl(px(4.)).truncate().text_size(px(13.)).text_color(c(MUTED)).tooltip(tip(ask.folder.clone())).child(format!("Runs in {}", ask.folder)))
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
                            .min_h(px(31.))
                            .border_color(c(ASK))
                            .bg(c(ASK))
                            .text_color(c(0x1f1503))
                            .text_size(px(13.5))
                            .hover(|s| s.bg(c(0xffcb70)))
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
            .gap(px(10.))
            .min_h(px(44.))
            .pl(px(9.))
            .pr(px(7.))
            .child(div().size(px(27.)).flex_none().flex().items_center().justify_center().border_1().border_color(c(EDGE)).rounded(px(7.)).bg(c(RAISED)).child(icon(glyph::PAUSE, 14.0, SOFT)))
            .child(div().flex_none().font_weight(FontWeight::MEDIUM).child("Stopped"))
            .child(div().flex_1().min_w_0().truncate().text_color(c(MUTED)).child(format!("{done} of {} done. Continue picks up where it left off.", crate::format::plural(room.tasks().len(), "task", "tasks"))))
            .child(button("continue", "Continue", true).child(icon(glyph::PLAY, 14.0, INK)).child("Continue").on_click(cx.listener(|this, _, window, cx| {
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
