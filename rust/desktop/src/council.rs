//! Several agents' answers side by side, and the one combined from them. Mirrors `src/components/CouncilPanel.tsx`.

use crate::format::{grouped, usd};
use crate::glyphs as glyph;
use crate::icons::{Glyph, icon, mark, mark_tile, spinner};
use crate::menu::button;
use crate::text::answer;
use crate::theme::*;
use crate::window::{RoomWindow, pressable, small_button, tip};
use agent_room_core::catalog::short_label;
use agent_room_core::model::*;
use agent_room_core::rooms::now_ms;
use agent_room_core::work::{Phase, duration, step_verb};
use gpui_kit::component::ElementExt;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// How much of an answer its card shows while several are side by side.
const PREVIEW: f32 = 168.0;

/// Files Gemini did read before one was blocked, so a retry is worth it.
fn completed_reads(entry: &CouncilEntry, steps: &[WorkStep]) -> usize {
    let blocked = entry.provider_id == ProviderId::Gemini && entry.error.as_deref().is_some_and(|e| e.contains("A file read was blocked."));
    if !blocked {
        return 0;
    }
    steps.iter().filter(|s| s.provider_id == entry.provider_id && s.kind == WorkKind::Read && s.state == StepState::Done).count()
}

/// The model as people know it, or how the agent is connected when it uses its own default.
fn model_label(entry: &CouncilEntry) -> String {
    let model = entry.model.trim_end();
    let cut = model.len().saturating_sub(5);
    let model = if model.get(cut..).is_some_and(|end| end.eq_ignore_ascii_case("(cli)")) { model[..cut].trim_end() } else { &entry.model };
    match model {
        "" | "default" if entry.mode == ConnectionMode::Cli => "Local CLI".into(),
        "" | "default" => "API".into(),
        model => model.into(),
    }
}

fn choice(id: String, on: bool, label: &str) -> Stateful<Div> {
    pressable(SharedString::from(id), label.to_owned()).flex().items_center().gap(px(6.)).h(px(24.)).px(px(8.)).rounded(R_PART).text_size(SMALL).text_color(c(if on { TEXT } else { MUTED })).when(on, |this| this.bg(c(HOVER))).hover(|s| s.text_color(c(TEXT)))
}

/// The latest thing an agent did in this run, or is doing.
fn latest_work<'a>(steps: &'a [WorkStep], agent: &ProviderId, start: f64) -> Option<&'a WorkStep> {
    let mine = || steps.iter().rev().filter(|s| s.provider_id == *agent && *s.started_at >= start);
    mine().find(|s| s.state == StepState::Running).or_else(|| mine().next())
}

fn work_line(step: &WorkStep) -> Div {
    let running = step.state == StepState::Running;
    let words = format!("{} {}", step_verb(step, &step.state), crate::dock::one_line(&step.target));
    let time = duration((now_ms() - *step.finished_at.unwrap_or(step.started_at)).max(0.0));
    div().flex().items_center().gap(px(8.)).mt(px(8.)).text_size(SMALL).text_color(c(if running { LIVE } else { MUTED })).child(div().flex_1().min_w_0().truncate().child(words)).child(div().flex_none().text_color(c(MUTED)).child(if running { time } else { format!("{time} ago") }))
}

impl RoomWindow {
    fn retry(&self, message: &str, agent: &ProviderId, cx: &Context<Self>) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let (message, agent) = (message.to_owned(), agent.clone());
        cx.listener(move |this, _, window, cx| {
            let (room, message, agent) = (this.room().id.clone(), message.clone(), agent.clone());
            this.start(&room.clone(), window, cx, move |engine| engine.retry_answer(&room, &message, agent), |_, _, _| {});
        })
    }

    fn combine(&self, message: &str, cx: &Context<Self>) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let message = message.to_owned();
        cx.listener(move |this, _, window, cx| {
            let (room, message) = (this.room().id.clone(), message.clone());
            this.start(&room.clone(), window, cx, move |engine| engine.combine(&room, &message, None), |_, _, _| {});
        })
    }

    fn focus_on(&self, message: &str, agent: Option<ProviderId>, cx: &Context<Self>) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let message = message.to_owned();
        cx.listener(move |this, _, _, cx| {
            match &agent {
                Some(agent) => this.focused.insert(message.clone(), agent.clone()),
                None => this.focused.remove(&message),
            };
            cx.notify();
        })
    }

    pub fn render_group(&mut self, room: &Room, message: &RoomMessage, changes: &[usize], cx: &mut Context<Self>) -> Div {
        let entries = message.entries();
        let war = message.war_room.as_ref().filter(|_| message.council.is_none());
        let synthesis = message.council.as_ref().map_or_else(|| war.and_then(|w| w.synthesis.as_ref()), |c| c.synthesis.as_ref());
        // Answers on another PC are asked for again there.
        let busy = self.live.busy(&room.id) || self.remote.is_some();
        let run = self.live.runs.get(&room.id).filter(|_| self.working.contains(&message.id)).cloned();
        let judging = run.as_ref().filter(|run| run.phase == Some(Phase::Judge));
        let ready = entries.iter().filter(|e| e.status == EntryStatus::Done).count();
        let chosen = self.focused.get(&message.id).cloned();
        let shown: Vec<_> = entries.iter().filter(|e| chosen.as_ref().is_none_or(|id| e.provider_id == *id)).collect();
        let first = entries.first().map(|e| e.provider_id.clone());
        let view = |on: bool, label: &'static str, glyph: Glyph, size: f32, to: Option<ProviderId>| choice(format!("{label}-{}", message.id), on, label).child(icon(glyph, size, if on { TEXT } else { MUTED })).child(label).on_click(self.focus_on(&message.id, to, cx));
        let heading = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .min_h(px(28.))
            .child(icon(if war.is_some() { glyph::FLAME } else { glyph::USERS }, 17.0, MUTED))
            .child(div().text_size(READ).font_weight(FontWeight::MEDIUM).child(if war.is_some() { "War Room" } else { "Council" }))
            .child(div().text_size(BASE).text_color(c(MUTED)).child(format!("{ready} of {} ready", entries.len())))
            .child(div().flex_1())
            .when(entries.len() > 1, |this| {
                this.child(div().flex().gap(px(2.)).child(view(chosen.is_none(), "Compare", glyph::COLUMNS_3, 14.0, None)).child(view(chosen.is_some(), "Focus", glyph::MAXIMIZE_2, 13.0, chosen.clone().or(first))))
            });
        let tabs = chosen.is_some().then(|| {
            div().flex().flex_wrap().gap(px(4.)).children(entries.iter().map(|entry| {
                let id = &entry.provider_id;
                choice(format!("tab-{}-{id}", message.id), chosen.as_ref() == Some(id), short_label(id)).child(mark(id, 15.0)).child(short_label(id).to_owned()).on_click(self.focus_on(&message.id, Some(id.clone()), cx))
            }))
        });
        let columns = match shown.len() {
            0 | 1 => 1,
            2 | 4 => 2,
            _ => 3,
        };
        let several = shown.len() > 1;
        let answers: Vec<_> = shown.into_iter().map(|entry| self.answer_card(message, entry, several, run.as_ref(), busy, cx)).collect();
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .min_w_0()
            .child(heading)
            .children(war.map(|war| div().text_size(BASE).line_height(px(19.)).text_color(c(ASKS)).child(war.trigger_reason.clone())))
            .children(tabs)
            .child(div().grid().grid_cols(columns).gap(px(12.)).children(answers))
            .children(self.render_plans(message, None, cx))
            .children(self.render_work(room, message, changes, true, 4, cx))
            .map(|this| match (judging, synthesis) {
                (Some(run), _) => this.child(self.judging(run, war.is_some(), message, cx)),
                (None, Some(answer)) => this.child(self.combined(message, answer, war.is_some(), busy, cx)),
                (None, None) if ready > 0 && !busy => this.child(button(SharedString::from(format!("combine-{}", message.id)), "Synthesize with judge", true).self_start().min_h(px(30.)).child(icon(glyph::SCALE, 14.0, ON_ACCENT)).child("Synthesize with judge").on_click(self.combine(&message.id, cx))),
                _ => this,
            })
    }

    fn judging(&mut self, run: &agent_room_core::work::LiveRun, war: bool, message: &RoomMessage, cx: &mut Context<Self>) -> Div {
        let text = self.answer_text(&format!("judge-{}", message.id), &run.text);
        let since = run.phase_started_at.unwrap_or(run.start);
        let step = latest_work(message.steps(), &run.agent, since).map(work_line);
        div()
            .px(px(16.))
            .pt(px(12.))
            .pb(px(16.))
            .border_1()
            .border_color(c(EDGE_STRONG))
            .rounded(R_CARD)
            .bg(c(RAISED))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .mb(px(8.))
                    .child(div().text_size(READ).font_weight(FontWeight::MEDIUM).child(if war { "Team diagnosis" } else { "Council answer" }))
                    .child(div().flex().items_center().gap(px(6.)).text_size(BASE).text_color(c(MUTED)).child(mark(&run.agent, 14.0)).child(short_label(&run.agent).to_owned()))
                    .child(div().flex_1())
                    .child(spinner(14.0, self.beat))
                    .child(div().text_size(SMALL).text_color(c(MUTED)).child(duration((now_ms() - since).max(0.0)))),
            )
            .child(if run.text.is_empty() { div().text_color(c(MUTED)).child("Combining the answers…").into_any_element() } else { answer(SharedString::from(format!("judge-{}", message.id)), text, 14.0, cx).into_any_element() })
            .children(step)
    }

    fn answer_card(&mut self, message: &RoomMessage, entry: &CouncilEntry, several: bool, run: Option<&agent_room_core::work::LiveRun>, busy: bool, cx: &mut Context<Self>) -> Div {
        let name = short_label(&entry.provider_id).to_owned();
        let key = format!("{}-{}", message.id, entry.provider_id);
        let done = entry.status == EntryStatus::Done;
        let failed = entry.status == EntryStatus::Error;
        // An answer still marked as pending without a run was cut off.
        let streaming = run.filter(|_| entry.status == EntryStatus::Pending);
        let (glyph, tone) = if done { (glyph::CIRCLE_CHECK, LIVE) } else if failed { (glyph::CIRCLE_ALERT, PROBLEM) } else { (glyph::CIRCLE_STOP, MUTED) };
        let tokens = *entry.tokens.input + *entry.tokens.output;
        let mut facts = duration(*entry.duration_ms);
        if tokens > 0.0 {
            facts += &format!(" · {} tokens", grouped(tokens));
        }
        let words = if let Some(run) = streaming {
            let step = latest_work(message.steps(), &entry.provider_id, run.start);
            let written = run.streams.get(&entry.provider_id).filter(|text| run.phase == Some(Phase::Answer) && !text.is_empty()).cloned();
            let text = written.map(|text| self.answer_text(&key, &text));
            div()
                .children(text.clone().map(|text| answer(SharedString::from(format!("answer-{key}")), text, if several { 14.0 } else { 15.0 }, cx)))
                .when(text.is_none() && step.is_none(), |this| this.child(div().text_size(BASE).text_color(c(MUTED)).child("Waiting for response…")))
                .children(step.map(work_line))
                .into_any_element()
        } else if done {
            let text = self.answer_text(&key, &entry.content);
            self.marked_answer(format!("answer-{key}"), text, if several { 14.0 } else { 15.0 }, cx).into_any_element()
        } else {
            let reads = completed_reads(entry, message.steps());
            let enabled = self.remote.is_some() || self.settings.providers.get(&entry.provider_id).is_some_and(|cfg| cfg.enabled);
            let hint = |text: String| div().mt(px(4.)).text_size(SMALL).text_color(c(MUTED)).child(text);
            let why = if failed { entry.error.as_deref().filter(|e| !e.is_empty()).unwrap_or("No answer received.") } else { "Stopped before a response arrived." };
            div()
                .text_size(BASE)
                .line_height(px(19.))
                .text_color(c(if failed { PROBLEM } else { MUTED }))
                .child(why.to_owned())
                .when(reads > 0, |this| this.child(hint(format!("Activity shows {reads} completed {}", if reads == 1 { "read." } else { "reads." }))))
                .when(!enabled, |this| this.child(hint(format!("{name} is turned off in Settings."))))
                .into_any_element()
        };
        // Only a cut-off answer gets the button that shows all of it.
        let (measured, view) = (key.clone(), cx.weak_entity());
        let words = div().w_full().child(words).on_prepaint(move |bounds, window, _| {
            let tall = bounds.size.height > px(PREVIEW + 2.0);
            window.on_next_frame(move |_, cx| {
                view.update(cx, |this, cx| {
                    let changed = if tall { this.tall.insert(measured) } else { this.tall.remove(&measured) };
                    if changed {
                        cx.notify();
                    }
                })
                .ok();
            });
        });
        let open = |id: String, this: &Self| pressable(SharedString::from(id), format!("Focus on {name}")).on_click(this.focus_on(&message.id, Some(entry.provider_id.clone()), cx));
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .overflow_hidden()
            .border_1()
            .border_color(if failed { c(BAD_SOFT) } else { c(EDGE) })
            .rounded(R_CARD)
            .bg(c(CARD))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .pt(px(12.))
                    .pl(px(12.))
                    .pr(px(12.))
                    .child(mark_tile(Some(&entry.provider_id), 24.0))
                    .child(div().flex_1().min_w_0().child(div().text_size(BASE).line_height(px(18.)).font_weight(FontWeight::MEDIUM).child(name.clone())).child(div().truncate().text_size(SMALL).line_height(px(17.)).text_color(c(MUTED)).child(model_label(entry))))
                    .child(if streaming.is_some() { spinner(15.0, self.beat).into_any_element() } else { icon(glyph, 14.0, tone).into_any_element() }),
            )
            .child(div().mt(px(8.)).mx(px(12.)).mb(px(12.)).min_h(px(40.)).when(several, |this| this.relative().max_h(px(PREVIEW)).overflow_hidden()).child(words)
                .when(several && self.tall.contains(&key), |this| this.child(div().absolute().left_0().right_0().bottom_0().h(px(48.)).bg(fade(CARD)))))
            .when(several && self.tall.contains(&key), |this| this.child(open(format!("read-{key}"), self).self_start().mx(px(12.)).mt(px(-4.)).mb(px(12.)).text_size(SMALL).text_color(c(SOFT)).hover(|s| s.text_color(c(TEXT))).child("Read full response")))
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .min_h(px(32.))
                    .pl(px(12.))
                    .pr(px(6.))
                    .border_t_1()
                    .border_color(c(LINE))
                    .text_size(SMALL)
                    .text_color(c(MUTED))
                    .when(done, |this| this.child(div().id(SharedString::from(format!("facts-{key}"))).min_w_0().truncate().tooltip(tip(format!("{} tokens · {}", grouped(tokens), usd(*entry.cost_usd)))).child(facts)))
                    .children(streaming.map(|run| div().flex().items_center().gap(px(6.)).text_color(c(FOCUS)).child(div().size(px(6.)).rounded_full().bg(c(FOCUS))).child(format!("Live · {}", duration((now_ms() - run.start).max(0.0))))))
                    .when(!done && streaming.is_none(), |this| {
                        let on = !busy && self.connected().iter().any(|a| a.id == entry.provider_id);
                        let look = pressable(SharedString::from(format!("retry-{key}")), format!("Retry {name}")).flex().items_center().gap(px(8.)).text_size(SMALL).text_color(c(TEXT)).child(icon(glyph::ROTATE_CW, 14.0, TEXT)).child(format!("Retry {name}"));
                        this.child(if on { look.hover(|s| s.underline()).on_click(self.retry(&message.id, &entry.provider_id, cx)) } else { look.opacity(0.45).cursor_default() })
                    })
                    .child(div().flex_1())
                    .when(done, |this| this.child(self.copy_button(format!("copy-{key}"), &format!("Copy {name} response"), &entry.content, cx)))
                    .when(done && !busy && self.connected().iter().any(|a| a.id == entry.provider_id), |this| this.child(small_button(SharedString::from(format!("again-{key}")), glyph::ROTATE_CW, 14.0, format!("Retry {name}")).on_click(self.retry(&message.id, &entry.provider_id, cx))))
                    .when(several, |this| this.child(small_button(SharedString::from(format!("focus-{key}")), glyph::MAXIMIZE_2, 13.0, format!("Focus on {name}")).on_click(self.focus_on(&message.id, Some(entry.provider_id.clone()), cx)))),
            )
    }

    fn combined(&mut self, message: &RoomMessage, given: &Synthesis, war: bool, busy: bool, cx: &mut Context<Self>) -> Div {
        let key = format!("combined:{}", message.id);
        let text = self.answer_text(&key, &given.content);
        let open = self.flipped(&key);
        let names = given.blind_key.as_ref().filter(|names| !names.is_empty() && !war);
        div()
            .px(px(16.))
            .pt(px(12.))
            .pb(px(16.))
            .border_1()
            .border_color(c(EDGE_STRONG))
            .rounded(R_CARD)
            .bg(c(RAISED))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .mb(px(8.))
                    .child(div().text_size(READ).font_weight(FontWeight::MEDIUM).child(if war { "Team diagnosis" } else { "Council answer" }))
                    .child(div().flex().items_center().gap(px(6.)).text_size(BASE).text_color(c(MUTED)).child(mark(&given.provider_id, 14.0)).child(short_label(&given.provider_id).to_owned()))
                    .child(div().flex_1())
                    .child(self.copy_button(format!("copy-{key}"), "Copy combined answer", &given.content, cx))
                    .when(!busy, |this| this.child(small_button(SharedString::from(format!("again-{key}")), glyph::REFRESH_CW, 14.0, "Combine again").on_click(self.combine(&message.id, cx)))),
            )
            .child(self.marked_answer(format!("text-{key}"), text, 14.0, cx))
            .children(given.fallback_from.as_ref().filter(|_| !war).map(|from| div().mt(px(8.)).text_size(SMALL).text_color(c(ASKS)).child(format!("Switched from {} · {}", short_label(&from.from), from.reason))))
            .children(names.map(|names| {
                div()
                    .mt(px(12.))
                    .text_size(SMALL)
                    .text_color(c(MUTED))
                    .child(pressable(SharedString::from(key.clone()), "Anonymous proposal key").aria_expanded(open).flex().items_center().gap(px(4.)).hover(|s| s.text_color(c(TEXT))).on_click(self.flip(key.clone(), cx)).child(icon(if open { glyph::CHEVRON_DOWN } else { glyph::CHEVRON_RIGHT }, 14.0, MUTED)).child("Anonymous proposal key"))
                    .when(open, |this| {
                        this.child(div().flex().flex_wrap().gap(px(16.)).mt(px(8.)).text_color(c(SOFT)).children(names.iter().map(|item| div().flex().items_center().gap(px(6.)).child(mark(&item.provider_id, 14.0)).child(format!("{} · {}", item.label, short_label(&item.provider_id))))))
                    })
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn names_the_model() {
        let label = |model: &str, mode| model_label(&CouncilEntry { model: model.into(), mode, ..Default::default() });
        assert_eq!(label("opus (CLI)", ConnectionMode::Cli), "opus");
        assert_eq!(label("default (cli) ", ConnectionMode::Cli), "Local CLI");
        assert_eq!(label("", ConnectionMode::Api), "API");
        assert_eq!(label("é", ConnectionMode::Api), "é");
    }
}
