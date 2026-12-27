//! What agents did, and their plans. Mirrors `src/components/WorkHistory.tsx` and `PlanCard.tsx`.

use crate::dock::one_line;
use crate::glyphs as glyph;
use crate::icons::{Glyph, icon, mark, spinner};
use crate::pictures::{is_picture, link_address};
use crate::theme::*;
use crate::window::{RoomWindow, mono, pressable, tip};
use agent_room_core::catalog::short_label;
use agent_room_core::changes::{ChangeKind, change_kind};
use agent_room_core::model::*;
use agent_room_core::rooms::now_ms;
use agent_room_core::work::*;
use gpui_kit::base::SelectableText;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::BTreeSet;

fn work_icon(kind: &WorkKind) -> Glyph {
    match kind {
        WorkKind::Read => glyph::FILE_TEXT,
        WorkKind::Search => glyph::SEARCH,
        WorkKind::List => glyph::FOLDER_OPEN,
        WorkKind::Edit => glyph::FILE_PEN_LINE,
        WorkKind::Command => glyph::TERMINAL,
        WorkKind::Review => glyph::SHIELD_CHECK,
        WorkKind::Consult => glyph::MESSAGES_SQUARE,
        WorkKind::Handoff => glyph::ARROW_RIGHT_LEFT,
        WorkKind::Memory => glyph::NOTEBOOK_TEXT,
        WorkKind::Plan => glyph::LIST_TODO,
        // A kind that a newer version added.
        WorkKind::Other(_) => glyph::CIRCLE_DOT,
    }
}

pub fn proposal_state(status: &ProposalStatus) -> &str {
    match status {
        ProposalStatus::Pending => "Pending approval",
        ProposalStatus::Applied => "Applied",
        ProposalStatus::Rejected => "Rejected",
        ProposalStatus::Reverted => "Reverted",
        ProposalStatus::Withdrawn => "Withdrawn",
        ProposalStatus::Other(name) => name,
    }
}

/// How much of each kind of work there was, such as "2 searches, 1 file read".
fn summary(steps: &[WorkStep]) -> String {
    let count = |kind: WorkKind, wanted: fn(&&WorkStep) -> bool| steps.iter().filter(|s| s.kind == kind).filter(wanted).count();
    let done: fn(&&WorkStep) -> bool = |s| s.state == StepState::Done;
    let reads = steps.iter().filter(|s| s.kind == WorkKind::Read && s.state == StepState::Done && s.picture.is_none()).map(|s| &s.target).collect::<BTreeSet<_>>().len();
    let parts = [
        (count(WorkKind::Search, done), "search", "searches"),
        (reads, "file read", "files read"),
        (count(WorkKind::Edit, |s| s.proposal_id.is_some()), "edit", "edits"),
        (count(WorkKind::Command, |s| s.state != StepState::Skipped && s.picture.is_none()), "command", "commands"),
        (steps.iter().filter(|s| s.picture.as_ref().is_some_and(|p| !p.set.is_empty())).count(), "picture", "pictures"),
    ];
    parts.iter().filter(|(n, ..)| *n > 0).map(|(n, one, more)| format!("{n} {}", if *n == 1 { one } else { more })).collect::<Vec<_>>().join(", ")
}

/// The list that hangs from a hairline under a quiet line.
fn hanging(id: String) -> Stateful<Div> {
    div().id(SharedString::from(id)).mt(px(4.)).ml(px(6.)).pl(px(16.)).py(px(1.)).border_l_1().border_color(c(EDGE)).max_h(px(330.)).overflow_y_scroll()
}

impl RoomWindow {
    fn quiet_line(&self, key: String, open: bool, title: &'static str, cx: &Context<Self>) -> Stateful<Div> {
        pressable(SharedString::from(format!("line-{key}")), title)
            .aria_expanded(open)
            .flex()
            .items_center()
            .gap(px(8.))
            .min_h(px(24.))
            .ml(px(-2.))
            .pl(px(2.))
            .text_size(BASE)
            .text_color(c(MUTED))
            .hover(|s| s.text_color(c(TEXT)))
            .on_click(self.flip(key, cx))
            .child(icon(if open { glyph::CHEVRON_DOWN } else { glyph::CHEVRON_RIGHT }, 14.0, FAINT))
            .child(title)
    }

    /// `named` shows the agent on every row. A reply by one agent already says who it is. Of a long list, only the last
    /// `count` steps show at first.
    pub fn render_work(&self, room: &Room, message: &RoomMessage, changes: &[usize], named: bool, count: usize, cx: &Context<Self>) -> Option<Div> {
        let steps = message.steps();
        let first = steps.first()?;
        let (key, all_key) = (format!("work:{}", message.id), format!("all:{}", message.id));
        let (open, all) = (!self.flipped(&key), self.flipped(&all_key));
        let live = self.working.contains(&message.id);
        let recent = visible_steps(steps, live, count);
        let hidden = steps.len() - recent.len();
        let shown: Vec<&WorkStep> = if all { steps.iter().collect() } else { recent };
        let named = named || steps.iter().any(|s| s.provider_id != first.provider_id);
        let change = |step: &WorkStep| step.proposal_id.as_ref().and_then(|id| changes.iter().map(|i| &room.diff_proposals[*i]).find(|p| p.id == *id));
        let length = if steps.len() == 1 { "1 step".to_owned() } else { format!("{} steps", steps.len()) };
        Some(
            div()
                .child(self.quiet_line(key.clone(), open, "Activity", cx).child(length).child(div().min_w_0().truncate().text_color(c(FAINT)).child(summary(steps))))
                .when(open, |this| {
                    this.child(
                        hanging(key)
                            .when(hidden > 0, |this| {
                                let text = if all { "Show recent activity".to_owned() } else if hidden == 1 { "Show 1 earlier action".into() } else { format!("Show {hidden} earlier actions") };
                                this.child(pressable(SharedString::from(format!("earlier-{}", message.id)), text.clone()).my(px(2.)).text_size(SMALL).text_color(c(MUTED)).hover(|s| s.text_color(c(TEXT))).on_click(self.flip(all_key, cx)).child(text))
                            })
                            .children(shown.into_iter().map(|step| self.work_row(&message.id, step, change(step), named, live, cx))),
                    )
                }),
        )
    }

    fn work_row(&self, message: &str, step: &WorkStep, change: Option<&DiffProposal>, named: bool, live: bool, cx: &Context<Self>) -> Div {
        let key = format!("step:{message}:{}", step.id);
        // A step that was saved while running and has no run any more was cut off.
        let state = if step.state == StepState::Running && !live { StepState::Stopped } else { step.state.clone() };
        let done = state == StepState::Done;
        let running = state == StepState::Running;
        let asks = running && step.detail.as_deref() == Some(AWAITING_APPROVAL);
        let detail = match change {
            Some(change) => proposal_state(&change.status),
            None if state == StepState::Stopped => "Stopped",
            None => step.detail.as_deref().unwrap_or_default(),
        };
        // A step that runs counts on.
        let until = if running { Some(now_ms()) } else { step.finished_at.map(|end| *end) };
        let took = until.map(|end| end - *step.started_at).filter(|ms| *ms >= 1000.0).map(duration).unwrap_or_default();
        let result = [detail, &took].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ");
        let title = match &step.picture {
            // The user decides about the command itself.
            Some(picture) if !asks => picture.shows.clone(),
            _ => step.command.as_deref().map_or_else(|| step.target.clone(), visible_command),
        };
        let verb = match change {
            Some(change) if done => match change_kind(change) {
                ChangeKind::Create => "Proposed new file".into(),
                ChangeKind::Edit => "Proposed edit".into(),
                ChangeKind::Delete => "Proposed delete".into(),
                ChangeKind::Rename => "Proposed rename".into(),
            },
            _ => step_verb(step, &state).to_string(),
        };
        let locations = step.locations.as_deref().unwrap_or_default();
        let output = step.output.as_deref().filter(|text| !text.is_empty());
        // A picture the agent looked at opens when its row is clicked.
        let picture = (step.kind == WorkKind::Read && step.picture.is_none() && is_picture(&step.target)).then(|| link_address(&step.target));
        let shot = step.picture.as_ref().filter(|p| !p.set.is_empty()).and_then(|p| self.work_picture(&key, p, cx));
        let more = !locations.is_empty() || output.is_some();
        let open = more && self.flipped(&key);
        let waiting = change.is_some_and(|change| change.status == ProposalStatus::Pending);
        let sign = match state {
            _ if waiting => ASK,
            StepState::Done => LIVE,
            StepState::Failed => BAD,
            _ => ASK,
        };
        let colour = if waiting || asks { ASK } else if state == StepState::Failed { BAD } else { MUTED };
        let indent = if named { 121.0 } else { 23.0 };
        let short = |text: &str| text.chars().take(600).collect::<String>();
        div()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .min_h(px(26.))
                    .text_size(BASE)
                    .when(named, |this| this.child(div().w(px(86.)).flex_none().flex().items_center().gap(px(8.)).text_size(SMALL).text_color(c(MUTED)).child(mark(&step.provider_id, 14.0)).child(short_label(&step.provider_id).to_owned())))
                    .child(
                        div()
                            .id(SharedString::from(format!("row-{key}")))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .flex_1()
                            .min_w_0()
                            .text_color(c(SOFT))
                            .tooltip(tip(short(&title)))
                            .when(more, |this| this.role(Role::Button).aria_label(format!("{verb} {}", one_line(&title))).aria_expanded(open).tab_index(0).focus_visible(ring).cursor_pointer().on_click(self.flip(key.clone(), cx)))
                            .when_some(picture.filter(|_| !more), |this, address| this.role(Role::Button).aria_label(format!("Open {}", one_line(&title))).tab_index(0).focus_visible(ring).cursor_pointer().hover(|s| s.text_color(c(TEXT))).on_click(cx.listener(move |this, _, window, cx| this.follow(&address, window, cx))))
                            .child(icon(if step.picture.is_some() { glyph::IMAGE } else { work_icon(&step.kind) }, 14.0, FAINT))
                            .child(div().flex_none().child(verb))
                            .child(div().min_w_0().truncate().text_color(c(TEXT)).when(step.picture.is_none() || asks, |this| this.font_family(mono(cx)).font_weight(CODE).text_size(SMALL)).child(short(&one_line(&title))))
                            .when(more, |this| this.child(icon(if open { glyph::CHEVRON_DOWN } else { glyph::CHEVRON_RIGHT }, 12.0, FAINT))),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .flex_none()
                            .max_w(relative(0.34))
                            .text_size(SMALL)
                            .text_color(c(colour))
                            .child(div().min_w_0().truncate().child(one_line(&result)))
                            .child(if running && !asks { spinner(12.0, self.beat).into_any_element() } else { icon(if done && !waiting { glyph::CHECK } else { glyph::CIRCLE_ALERT }, 14.0, sign).into_any_element() }),
                    ),
            )
            .when_some(shot, |this, shot| this.child(shot.ml(px(indent)).mt(px(4.)).mb(px(8.))))
            .when_some(output.filter(|_| open), |this, output| {
                let id = format!("output-{key}");
                this.child(
                    div()
                        .id(SharedString::from(format!("scroll-{key}")))
                        .max_h(px(240.))
                        .overflow_y_scroll()
                        .mt(px(2.))
                        .mb(px(8.))
                        .ml(px(indent))
                        .px(px(12.))
                        .py(px(8.))
                        .rounded(R_PART)
                        .bg(c(WELL))
                        // What a reviewer wrote is no output of a command.
                        .when(step.kind == WorkKind::Command, |this| this.font_family(mono(cx)).font_weight(CODE))
                        .text_size(SMALL)
                        .line_height(px(19.))
                        .text_color(c(SOFT))
                        .child(SelectableText::new(SharedString::from(id), if step.kind == WorkKind::Command { format!("$ {}\n{output}", step.command.as_deref().map_or_else(|| title.clone(), visible_command)) } else { output.to_owned() })),
                )
            })
            .when(open && !locations.is_empty(), |this| {
                this.child(
                    div().ml(px(indent)).pt(px(2.)).pb(px(8.)).flex().flex_col().gap(px(4.)).font_family(mono(cx)).font_weight(CODE).text_size(SMALL).text_color(c(SOFT)).children(locations.iter().map(|place| div().child(format!("{}:{}", place.file_path, *place.line)))),
                )
            })
    }

    /// Each agent's plan as it last reported it. `agent` wrote the message, so only other agents' plans are named.
    pub fn render_plans(&self, message: &RoomMessage, agent: Option<&ProviderId>, cx: &Context<Self>) -> Vec<Div> {
        let live = self.working.contains(&message.id);
        let shown: Vec<_> = message.plans().iter().filter(|p| !p.steps.is_empty()).collect();
        let named = shown.len() > 1 || shown.iter().any(|p| Some(&p.provider_id) != agent);
        shown.into_iter().map(|plan| self.plan(&message.id, plan, named, live, cx)).collect()
    }

    /// `live` says that the agent is still following the plan.
    pub fn plan(&self, message: &str, plan: &AgentPlan, named: bool, live: bool, cx: &Context<Self>) -> Div {
        let key = format!("plan:{message}:{}", plan.provider_id);
        let open = !self.flipped(&key);
        let (done, total, current) = plan_progress(plan);
        let now = current.filter(|_| live).map(|step| step.active_text.clone().filter(|t| !t.is_empty()).unwrap_or_else(|| step.text.clone()));
        let summary = now.unwrap_or_else(|| if total > 0 && done == total { "All steps done".to_owned() } else { format!("{done} of {total} done") });
        let name = short_label(&plan.provider_id).to_owned();
        let done_only = plan.done_only == Some(true);
        let more = plan.more.map_or(0.0, |n| *n);
        div()
            .child(
                self.quiet_line(key.clone(), open, "Plan", cx)
                    .child(div().text_color(c(FAINT)).child(format!("{done}/{total}")))
                    .when(named, |this| this.child(div().flex().items_center().gap(px(6.)).text_color(c(SOFT)).child(mark(&plan.provider_id, 14.0)).child(name)))
                    .child(div().min_w_0().truncate().child(summary)),
            )
            .when(open, |this| {
                this.child(
                    hanging(key)
                        .children(plan.steps.iter().map(|step| plan_row(step, done_only, live, self.beat)))
                        .when(more > 0.0, |this| this.child(div().pl(px(24.)).pt(px(4.)).text_size(SMALL).text_color(c(MUTED)).child(if more == 1.0 { "1 more step not shown".to_owned() } else { format!("{more} more steps not shown") }))),
                )
            })
    }
}

fn plan_row(step: &PlanStep, done_only: bool, live: bool, beat: usize) -> Div {
    let working = live && step.status == PlanStatus::InProgress;
    // Say what the agent last reported. A step it never finished stays unfinished after the run.
    let (glyph, label, sign, words) = match &step.status {
        PlanStatus::Pending => (glyph::CIRCLE, if done_only { "Not done" } else { "To do" }, FAINT, SOFT),
        PlanStatus::InProgress if live => (glyph::CIRCLE_DOT, "In progress", FOCUS, TEXT),
        PlanStatus::InProgress => (glyph::CIRCLE_DOT, "Not finished", ASK, SOFT),
        PlanStatus::Completed => (glyph::CIRCLE_CHECK, "Done", LIVE, MUTED),
        PlanStatus::Cancelled => (glyph::CIRCLE_SLASH, "Cancelled", FAINT, FAINT),
        PlanStatus::Blocked => (glyph::CIRCLE_ALERT, "Blocked", ASK, SOFT),
        PlanStatus::Other(name) => (glyph::CIRCLE, name.as_str(), FAINT, SOFT),
    };
    let flagged = !matches!(step.status, PlanStatus::Pending | PlanStatus::Completed);
    let cancelled = step.status == PlanStatus::Cancelled;
    div()
        .flex()
        .items_start()
        .gap(px(8.))
        .py(px(4.))
        .text_size(BASE)
        .line_height(px(19.))
        .child(div().mt(px(2.)).child(if working { spinner(14.0, beat).into_any_element() } else { icon(glyph, 14.0, sign).into_any_element() }))
        .child(div().flex_1().min_w_0().text_color(c(words)).when(cancelled, |this| this.line_through()).child(step.text.clone()))
        .when(flagged, |this| this.child(div().flex_none().text_size(SMALL).text_color(c(if cancelled { MUTED } else { sign })).child(label.to_owned())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn sums_up_the_work() {
        let step = |kind, target: &str| WorkStep { kind, target: target.into(), state: StepState::Done, ..Default::default() };
        let mut steps = vec![step(WorkKind::Search, "a"), step(WorkKind::Read, "x"), step(WorkKind::Read, "x"), step(WorkKind::Read, "y"), step(WorkKind::Edit, "x"), step(WorkKind::Command, "npm test")];
        steps.push(WorkStep { state: StepState::Skipped, ..step(WorkKind::Command, "rm x") });
        assert_eq!(summary(&steps), "1 search, 2 files read, 1 command");
        steps[4].proposal_id = Some("p".into());
        steps.push(step(WorkKind::Search, "b"));
        assert_eq!(summary(&steps), "2 searches, 2 files read, 1 edit, 1 command");
        assert_eq!(one_line(" a\n  b\tc "), "a b c");
    }
}
