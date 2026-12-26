//! The conversation. Mirrors `src/components/RoomTimeline.tsx` and `MessageCard`.
//!
//! Only the messages in view are drawn, so a room with thousands of them scrolls like a short one.

use crate::figures::{percent, worth};
use crate::format::{capitalized, grouped, plural, usd};
use crate::glyphs as glyph;
use crate::dock::{one_line, since};
use crate::icons::{Glyph, icon, mark, mark_tile, picture_sign, spinner};
use crate::text::answer;
use crate::menu::{Item, Menu, button, sheet, words};
use crate::theme::*;
use crate::composer::Draft;
use crate::window::{RoomWindow, pressable, small_button, tip};
use agent_room_core::catalog::short_label;
use agent_room_core::changes::proposal_folder_issue;
use agent_room_core::ledger::Totals;
use agent_room_core::model::*;
use agent_room_core::work::duration;
use gpui_kit::base::SelectableText;
use gpui_kit::component::message_scroller::MessageScroller;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// The changes a message proposed, by their place in the room.
fn linked(room: &Room, message: &RoomMessage) -> Vec<usize> {
    message.diff_proposal_ids.iter().flatten().filter_map(|id| room.diff_proposals.iter().position(|p| p.id == *id)).collect()
}

/// Why a run stopped before the agent said it was done.
fn stop_reason(message: &RoomMessage) -> Option<String> {
    let steps = message.step_limit.filter(|n| **n > 0.0)?;
    let by = message.workstream.as_ref().map(|w| &w.by);
    let reason = if message.rereading == Some(true) {
        "Stopped early: it kept asking for what it had already read.".to_owned()
    } else if message.circling == Some(true) {
        format!("Stopped: no agent finished a turn in the last {} steps.", *steps)
    } else if by == Some(&StreamPart::Orchestrator) {
        "Stopped at the app’s limit for one run.".to_owned()
    } else {
        format!("Stopped at the limit of {} steps for one {}.", *steps, if by == Some(&StreamPart::Agent) { "task" } else { "message" })
    };
    Some(reason + " The work may not be finished.")
}

/// Time and cost, short for the header and in full for its tooltip. `used` is what the app wrote down about the requests
/// for this message. What a plan covered only shows in the tooltip, because nobody was charged for it.
fn facts(message: &RoomMessage, used: Option<&Totals>) -> (String, String) {
    let time = message.duration_ms.map(|n| *n).filter(|n| *n > 0.0);
    let cost = message.cost_usd.map(|n| *n).filter(|n| *n > 0.0);
    let tokens = message.tokens.as_ref().map(|t| *t.input + *t.output).filter(|n| *n > 0.0);
    let short = [time.map(duration), cost.map(usd)];
    let full = [time.map(|t| format!("{:.1}s", t / 1000.0)), tokens.map(|n| grouped(n) + " tokens"), cost.map(usd)];
    let more = used.map(|used| {
        let count = format!("{} {}", grouped(used.requests as f64), if used.requests == 1 { "request" } else { "requests" });
        [Some(count), used.cache_hit().map(|share| format!("{}% from cache", percent(share))), worth(used).map(|worth| format!("plan work worth {worth}"))]
    });
    let full = full.into_iter().chain(more.into_iter().flatten());
    (short.into_iter().flatten().collect::<Vec<_>>().join(", "), full.flatten().collect::<Vec<_>>().join(" · "))
}

/// Where a room became a workstream. Only marked when there was a conversation before it.
fn began(room: &Room) -> Option<usize> {
    let since = room.workstream.as_ref()?.since?;
    room.messages.iter().position(|m| *m.timestamp >= *since).filter(|at| *at > 0)
}

/// A line across the conversation with a few words in it.
fn divider(content: impl IntoElement) -> Div {
    let line = || div().h(px(1.)).flex_1().bg(c(EDGE));
    div().flex().items_center().gap(px(12.)).py(px(4.)).text_size(SMALL).text_color(c(MUTED)).child(line()).child(content).child(line())
}

fn note(glyph: Glyph, color: u32, text: impl IntoElement) -> Div {
    div().flex().items_center().gap(px(8.)).text_size(BASE).line_height(px(19.)).text_color(c(MUTED)).child(icon(glyph, 14.0, color)).child(div().flex_1().min_w_0().child(text))
}

fn said(text: SelectableText) -> Div {
    div().min_w_0().max_w(px(560.)).px(px(12.)).py(px(8.)).rounded(R_SHEET).bg(c(HOVER)).text_size(READ).line_height(px(20.)).child(text)
}

/// A line in a card that says why something stopped or what waits.
fn card_line(id: &'static str) -> Stateful<Div> {
    div().id(id).flex().items_center().gap(px(8.)).px(px(12.)).py(px(8.)).border_1().border_color(c(EDGE)).rounded(R_CARD).bg(c(CARD)).text_size(BASE).line_height(px(19.)).text_color(c(SOFT))
}

impl RoomWindow {
    pub fn render_timeline(&mut self, room: &Room, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        self.follow_find(room, window, cx);
        let began = began(room);
        let in_room = !room.is_workstream();
        let draw = cx.processor(move |this: &mut Self, at: usize, _, cx| {
            let room = this.shown();
            let Some(message) = room.messages.get(at) else { return div().into_any_element() };
            // Text keeps the width of the message box. Only answers beside each other get more.
            let column = if message.is_group() { TEAM_COLUMN } else { COLUMN };
            let content = this.message(&room, message, cx);
            div()
                .w_full()
                .flex()
                .justify_center()
                .px(px(GUTTER))
                .pt(px(if at == 0 { 20. } else { 0. }))
                .pb(px(24.))
                .child(
                    div().w_full().max_w(px(column)).min_w_0().flex().flex_col().gap(px(24.))
                        .when(began == Some(at), |this| {
                            this.child(divider(div().flex().items_center().gap(px(8.)).child(icon(glyph::WORKFLOW, 14.0, MUTED)).child(if in_room { "The orchestrator was switched on. It reads the chat above as background" } else { "Became a workstream. The orchestrator reads the chat above as background" })))
                        })
                        .child(content),
                )
                .into_any_element()
        });
        div()
            .relative()
            .flex_1()
            .min_h_0()
            // The find bar must not cover what it finds.
            .when(self.find.is_some(), |this| this.pt(px(48.)))
            .capture_any_mouse_down(cx.listener(|this, _, _, cx| if this.selection.take().is_some() { cx.notify() }))
            .capture_any_mouse_up(cx.listener(|this, event: &MouseUpEvent, window, cx| if event.button == MouseButton::Left { this.selection_made(event.position, window, cx) }))
            .child(
            MessageScroller::new(SharedString::from(format!("timeline-{}", room.id)), self.scroller.clone(), draw)
                .with_jump_button_label("Latest")
                .with_list_style(StyleRefinement::default().p_0())
                .with_row_style(StyleRefinement::default().p_0())
                .size_full(),
            )
            .children(self.find.as_ref().map(|find| self.render_find(find, cx)))
    }

    fn message(&mut self, room: &Room, message: &RoomMessage, cx: &mut Context<Self>) -> AnyElement {
        if let Some(marker) = &message.compaction_marker {
            let key = format!("brief:{}", message.id);
            let open = self.flipped(&key);
            let brief = if room.memory.rolling_brief.is_empty() { marker.brief_preview.clone() } else { room.memory.rolling_brief.clone() };
            let text = format!("Context compacted ({} summarized)", plural(*marker.compacted_count as usize, "older message", "older messages"));
            let about = self.usage.sums.shortened.get(&message.id).map(|one| format!("{}. {}", crate::usage::change(&one.made), capitalized(&crate::usage::details(&one.made, one.used.as_ref()))));
            return div()
                .child(divider(pressable(SharedString::from(key.clone()), text.clone()).aria_expanded(open).flex().items_center().gap(px(8.)).hover(|s| s.text_color(c(TEXT))).on_click(self.flip(key.clone(), cx)).child(icon(glyph::MINIMIZE_2, 14.0, MUTED)).child(text)))
                .when(open, |this| {
                    this.child(div().mt(px(8.)).mx_auto().max_w(px(672.)).p(px(12.)).border_1().border_color(c(EDGE)).rounded(R_CARD).bg(c(CARD)).text_size(SMALL).line_height(px(19.)).text_color(c(SOFT)).children(about.map(|text| div().mb(px(8.)).text_color(c(MUTED)).child(text))).child(SelectableText::new(SharedString::from(format!("text-{key}")), brief)))
                })
                .into_any_element();
        }
        match message.role {
            MessageRole::User => {
                let files = message.attached_files.as_deref().unwrap_or_default().join(", ");
                div()
                    .flex()
                    .flex_col()
                    .items_end()
                    .child(self.said_by_user(message, cx))
                    .when(!files.is_empty(), |this| this.child(div().flex().items_center().gap(px(6.)).max_w(relative(0.85)).mt(px(6.)).text_size(SMALL).text_color(c(MUTED)).child(icon(glyph::PAPERCLIP, 14.0, MUTED)).child(div().min_w_0().truncate().child(files))))
                    .into_any_element()
            }
            MessageRole::System => note(glyph::CIRCLE_ALERT, PROBLEM, self.marked_text(format!("system-{}", message.id), message.content.clone())).text_color(c(PROBLEM)).into_any_element(),
            _ => self.reply(room, message, cx).into_any_element(),
        }
    }

    /// The user's own words, with what can be done with them once more.
    fn said_by_user(&mut self, message: &RoomMessage, cx: &Context<Self>) -> Stateful<Div> {
        let key = format!("copy-{}", message.id);
        let copied = self.copied.as_ref() == Some(&key);
        let text = message.content.clone();
        // They show when the pointer is over the message, or when Tab reaches them.
        let quiet = |button: Stateful<Div>| button.opacity(if copied { 1.0 } else { 0.0 }).group_hover("said", |s| s.opacity(1.0)).focus_visible(|s| ring(s).opacity(1.0));
        // The message box of another PC's room is its own.
        let again = self.remote.is_none().then(|| {
            quiet(small_button(SharedString::from(format!("again-{}", message.id)), glyph::PENCIL, 13.0, "Edit and send again")).on_click(cx.listener(move |this, _, window, cx| {
                let room = this.room().id.clone();
                if this.prompt_text(cx).trim() != text.trim() {
                    this.give_back(&room, Draft { text: text.clone(), files: vec![] }, window, cx);
                }
                this.focus_prompt(window, cx);
            }))
        });
        let tools = div().flex().flex_none().gap(px(2.)).pb(px(6.)).child(quiet(self.copy_button(key, "Copy", &message.content, cx))).children(again);
        div().id(SharedString::from(format!("mine-{}", message.id))).group("said").w_full().flex().items_end().justify_end().gap(px(6.)).child(tools).child(said(self.marked_text(format!("said-{}", message.id), message.content.clone())))
    }

    fn reply(&mut self, room: &Room, message: &RoomMessage, cx: &mut Context<Self>) -> Div {
        let changes = linked(room, message);
        let group = message.is_group();
        // The orchestrator often acts without writing anything. That is a finished turn, not an interrupted one.
        let finished = message.workstream.is_some() && message.steps().last().is_some_and(|s| s.state == StepState::Done);
        let waiting: Vec<_> = changes.iter().map(|i| &room.diff_proposals[*i]).filter(|p| p.status == ProposalStatus::Pending && proposal_folder_issue(room.workspace_path.as_deref(), p).is_none()).collect();
        let flagged = waiting.iter().filter(|p| p.review.as_ref().is_some_and(|r| r.verdict != Verdict::Approved)).count();
        let escalated = message.is_auto_escalation.as_ref().filter(|_| message.war_room.is_none());
        let name = message.provider_id.as_ref().map_or("Assistant", short_label).to_owned();
        let busy = self.live.busy(&room.id);
        let live = self.working.contains(&message.id);
        // What the agent is writing right now. It becomes part of the reply when the agent has finished that part.
        let writing = self.live.runs.get(&room.id).filter(|_| live).and_then(|run| run.texts.get(&message.id)).filter(|text| !text.is_empty() && **text != message.content).cloned();
        let mut body = div().flex_1().min_w_0().flex().flex_col().gap(px(8.));
        if !group {
            body = body.child(self.reply_heading(room, message, &name, live, cx));
        }
        if let Some(fallback) = &message.is_fallback {
            body = body.child(note(glyph::REFRESH_CW, ASK, format!("Auto-fallback from {}: {}", short_label(&fallback.from), fallback.reason)));
        }
        if let Some(escalation) = escalated {
            let from = escalation.from.as_ref().map(|from| format!("Escalated from {}: ", short_label(from))).unwrap_or_default();
            body = body.child(note(glyph::ARROW_RIGHT_LEFT, MUTED, from + &escalation.reason));
        }
        for consultation in message.consultations.iter().flatten() {
            body = body.child(self.consultation(consultation, cx));
        }
        if group {
            body = body.child(self.render_group(room, message, &changes, cx));
        } else {
            if !self.docked.contains(&message.id) {
                body = body.children(self.render_plans(message, message.provider_id.as_ref(), cx));
            }
            body = body.children(self.render_work(room, message, &changes, false, 4, cx));
            for sent in message.notes.iter().flatten() {
                body = body.child(
                    div().flex().flex_col().items_end().child(said(SelectableText::new(SharedString::from(format!("note-{}", sent.id)), sent.text.clone()))).child(div().mt(px(6.)).text_size(SMALL).text_color(c(MUTED)).child(format!("Sent while {name} worked"))),
                );
            }
            if !message.content.is_empty() {
                let text = self.answer_text(&message.id, &message.content);
                body = body.child(self.marked_answer(format!("answer-{}", message.id), text, 14.0, cx));
            }
            if let Some(writing) = &writing {
                let text = self.answer_text(&format!("live-{}", message.id), writing);
                body = body.child(answer(SharedString::from(format!("live-{}", message.id)), text, 14.0, cx));
            }
            if live {
                body = body.children(self.still_there(message, writing.is_some()));
            } else if message.content.is_empty() && changes.is_empty() && !finished {
                body = body.child(div().text_color(c(MUTED)).child("Stopped before a response arrived."));
            }
        }
        if let Some(reason) = stop_reason(message).filter(|_| !live) {
            let last = room.messages.last().is_some_and(|m| m.id == message.id);
            let more = (last && !busy).then(|| button("go-on", "Continue", true).min_h(px(28.)).child(icon(glyph::PLAY, 14.0, ON_ACCENT)).child("Continue").on_click(cx.listener(|this, _, window, cx| this.carry_on(window, cx))));
            body = body.child(card_line("step-limit").child(icon(glyph::CIRCLE_STOP, 16.0, ASK)).child(div().flex_1().min_w_0().child(reason)).children(more));
        }
        if !group && waiting.len() > 1 && self.remote.is_none() {
            let reviewer = if flagged > 0 { format!(" The reviewer asked for changes to {flagged}.") } else { String::new() };
            let ids: Vec<String> = waiting.iter().map(|p| p.id.clone()).collect();
            let label = format!("Apply all {}", ids.len());
            let all = button(SharedString::from(format!("apply-all-{}", message.id)), label.clone(), true).min_h(px(28.)).child(icon(glyph::CHECK, 14.0, ON_ACCENT)).child(label);
            let all = if room.read_only_workspace { all.opacity(0.45).tooltip(tip("The project is read only.")) } else { all.on_click(cx.listener(move |this, _, window, cx| this.with_changes(ids.clone(), "Change applied", agent_room_engine::Engine::apply_change, window, cx))) };
            body = body.child(card_line("waiting").child(div().flex_1().min_w_0().child(format!("{} changes are waiting for you.{reviewer}", waiting.len()))).child(all));
        }
        if !changes.is_empty() {
            let cards: Vec<_> = changes
                .iter()
                .map(|at| {
                    let change = &room.diff_proposals[*at];
                    let named = group || Some(&change.proposed_by) != message.provider_id.as_ref();
                    let compact = group || (room.workstream.is_some() && change.status != ProposalStatus::Pending) || change.status == ProposalStatus::Withdrawn;
                    self.render_change(room, change, "change", named, compact, cx)
                })
                .collect();
            body = body.child(div().flex().flex_col().gap(px(8.)).pt(px(4.)).children(cards));
        }
        if !group && room.workstream.is_none() && !message.content.is_empty() && !live && self.remote.is_none() {
            body = body.child(self.turn_actions(message, busy, cx));
        }
        // An agent's mark sits in the margin, so every reply shares one text edge.
        div().flex().gap(px(12.)).when(!group, |this| this.child(mark_tile(message.provider_id.as_ref(), 26.0))).child(body)
    }

    /// What can be done with an answer: ask another agent about it, let another one go on, or call everyone.
    fn turn_actions(&self, message: &RoomMessage, busy: bool, cx: &Context<Self>) -> Div {
        let others: Vec<ProviderId> = self.connected().into_iter().map(|a| a.id.clone()).filter(|id| Some(id) != message.provider_id.as_ref()).collect();
        let look = |id: &str, glyph: Glyph, label: &'static str, about: &'static str| {
            pressable(SharedString::from(format!("{id}-{}", message.id)), label).flex().items_center().gap(px(6.)).min_h(px(24.)).px(px(8.)).rounded(R_PART).text_size(SMALL).text_color(c(MUTED)).tooltip(tip(about)).child(icon(glyph, 14.0, MUTED)).child(label).when(busy, |this| this.opacity(0.45).cursor_default()).when(!busy, |this| this.hover(|s| s.bg(c(HOVER)).text_color(c(TEXT))))
        };
        let choose = |which: Menu, trigger: Stateful<Div>, verb: &'static str, act: fn(&mut Self, String, ProviderId, &mut Window, &mut Context<Self>)| {
            if busy {
                return trigger.into_any_element();
            }
            let (others, id) = (others.clone(), message.id.clone());
            self.menu(which, Anchor::BottomLeft, trigger, move |_, _, cx| {
                if others.is_empty() {
                    return sheet(220.).child(words("Connect another agent first.").pt(px(8.))).into_any_element();
                }
                sheet(220.)
                    .children(others.iter().enumerate().map(|(at, agent)| {
                        let (agent, id) = (agent.clone(), id.clone());
                        Item::new((verb, at), format!("{verb} {}", short_label(&agent))).icon(mark(&agent, 16.0)).on(cx, move |this, window, cx| act(this, id.clone(), agent.clone(), window, cx))
                    }))
                    .into_any_element()
            }, cx)
            .into_any_element()
        };
        let opinion = choose(Menu::Opinion(message.id.clone()), look("opinion", glyph::CIRCLE_HELP, "Get a second opinion", "Ask another agent to check or improve this answer. The lead stays the same."), "Ask", |this, message, agent, window, cx| {
            let room = this.room().id.clone();
            this.start(&room.clone(), window, cx, move |engine| engine.second_opinion(&room, &message, agent), |_, _, _| {});
        });
        let hand_off = choose(Menu::HandOff(message.id.clone()), look("hand-off", glyph::ARROW_RIGHT_LEFT, "Hand off to…", "Make another agent the lead. It goes on with everything the room knows."), "Hand off to", |this, _, agent, window, cx| {
            let room = this.room().id.clone();
            this.start(&room.clone(), window, cx, move |engine| engine.hand_off(&room, agent, ""), |_, _, _| {});
        });
        let id = message.id.clone();
        let rescue = look("rescue", glyph::FLAME, "War Room rescue", "Every other agent works on this at the same time, and the best answer is put together.");
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(2.))
            .ml(px(-8.))
            .child(opinion)
            .child(hand_off)
            .when(!others.is_empty(), |this| this.child(if busy { rescue } else { rescue.on_click(cx.listener(move |this, _, window, cx| this.call_everyone(Some(id.clone()), window, cx))) }))
    }

    /// The line at the end of a reply where nothing moves by itself: what the agent does between two steps, also when it
    /// `wrote` something before.
    fn still_there(&self, message: &RoomMessage, wrote: bool) -> Option<Div> {
        let one = self.at_work.iter().find(|one| one.message.as_ref() == Some(&message.id));
        let (now, at) = match one {
            Some(one) if one.thinking => (one_line(&one.now), one.since),
            // Before its first step.
            None if !wrote && message.steps().is_empty() && message.content.is_empty() => ("Thinking".to_owned(), *message.timestamp),
            // A step that runs has its own row, and the orchestrator waits for agents who have theirs.
            _ => return None,
        };
        Some(div().flex().items_center().gap(px(8.)).min_h(px(24.)).text_size(BASE).text_color(c(MUTED)).child(spinner(13.0, self.beat)).child(div().min_w_0().truncate().child(now)).child(div().flex_none().text_size(SMALL).text_color(c(FAINT)).child(since(at))))
    }

    fn reply_heading(&self, room: &Room, message: &RoomMessage, name: &str, live: bool, cx: &Context<Self>) -> Stateful<Div> {
        let (short, full) = facts(message, self.usage.sums.messages.get(&message.id));
        let by = match (&message.workstream, &message.agent_role) {
            (Some(by), _) if by.by == StreamPart::Orchestrator => "Orchestrator".to_owned(),
            (Some(by), _) => by.label.clone().unwrap_or_default(),
            (None, role) => role.as_ref().map(|role| crate::format::capitalized(&role.to_string())).unwrap_or_default(),
        };
        let model = message.model.as_deref().filter(|m| !m.is_empty() && !m.starts_with("default"));
        let quiet = || div().min_w_0().truncate().text_size(BASE).text_color(c(MUTED));
        div()
            .id(SharedString::from(format!("heading-{}", message.id)))
            .group("heading")
            .flex()
            .items_center()
            .gap(px(8.))
            .min_h(px(28.))
            .mb(px(-6.))
            .child(div().flex_none().text_size(READ).font_weight(FontWeight::MEDIUM).child(name.to_owned()))
            .when(!by.is_empty(), |this| {
                // A task opens from its name.
                let task = message.workstream.as_ref().and_then(|w| w.task_id.clone()).filter(|id| room.board().is_some_and(|stream| stream.tasks.iter().any(|t| t.id == *id)));
                this.child(match task {
                    Some(task) => pressable(SharedString::from(format!("of-task-{}", message.id)), format!("Open {by}")).min_w_0().truncate().text_size(BASE).text_color(c(MUTED)).hover(|s| s.text_color(c(TEXT)).underline()).tooltip(tip("Open this task")).on_click(cx.listener(move |this, _, window, cx| this.show_task(&task, window, cx))).child(by).into_any_element(),
                    None => quiet().child(by).into_any_element(),
                })
            })
            .when_some(model, |this, model| this.child(quiet().child(model.to_owned())))
            .child(div().flex_1())
            .when(!message.content.is_empty(), |this| {
                let button = self.copy_button(format!("copy-{}", message.id), "Copy response", &message.content, cx);
                this.child(button.opacity(if self.copied.as_ref() == Some(&format!("copy-{}", message.id)) { 1.0 } else { 0.0 }).group_hover("heading", |s| s.opacity(1.0)).focus_visible(|s| ring(s).opacity(1.0)))
            })
            .when(self.remote.is_none() && message.workstream.is_none() && !message.content.is_empty() && !self.live.busy(&self.rooms[self.open].id) && !self.rooms[self.open].is_workstream(), |this| {
                let id = message.id.clone();
                this.child(crate::window::small_button(SharedString::from(format!("fork-{id}")), glyph::GIT_FORK, 14.0, "Fork from here").opacity(0.0).group_hover("heading", |s| s.opacity(1.0)).focus_visible(|s| ring(s).opacity(1.0)).on_click(cx.listener(move |this, _, window, cx| this.fork(Some(id.clone()), window, cx))))
            })
            .when(live, |this| this.child(picture_sign(glyph::CIRCLE_DOT, "Working", BLUE)))
            .when(!live && !short.is_empty(), |this| this.child(div().id(SharedString::from(format!("facts-{}", message.id))).flex_none().text_size(BASE).text_color(c(MUTED)).tooltip(tip(full)).child(short)))
    }

    fn consultation(&mut self, consultation: &ConsultationEvent, cx: &Context<Self>) -> Div {
        let key = format!("asked:{}", consultation.id);
        let open = !self.flipped(&key);
        let (from, to) = (short_label(&consultation.from_provider), short_label(&consultation.to_provider));
        let question: String = consultation.question.chars().take(500).collect();
        let title = format!("{from} asked {to} for help");
        let text = self.answer_text(&key, &consultation.answer);
        div()
            .border_1()
            .border_color(c(EDGE_STRONG))
            .rounded(R_CARD)
            .overflow_hidden()
            .text_size(SMALL)
            .child(
                pressable(SharedString::from(key.clone()), title.clone())
                    .aria_expanded(open)
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(12.))
                    .py(px(8.))
                    .text_color(c(MUTED))
                    .hover(|s| s.bg(c(HOVER)))
                    .on_click(self.flip(key.clone(), cx))
                    .child(icon(if open { glyph::CHEVRON_DOWN } else { glyph::CHEVRON_RIGHT }, 14.0, MUTED))
                    .child(icon(glyph::MESSAGE_SQUARE, 14.0, MUTED))
                    .child(div().flex_none().font_weight(FontWeight::MEDIUM).text_color(c(TEXT)).child(title))
                    .child(div().flex_1().min_w_0().truncate().child(consultation.reason.clone()))
                    .child(div().flex_none().text_size(SMALL).text_color(c(FAINT)).child(format!("{} tokens", grouped(*consultation.tokens.input + *consultation.tokens.output)))),
            )
            .when(open, |this| {
                this.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .px(px(12.))
                        .pt(px(8.))
                        .pb(px(12.))
                        .border_t_1()
                        .border_color(c(EDGE))
                        .child(div().line_height(px(19.)).text_color(c(MUTED)).child(format!("Question: {question}")))
                        .child(div().flex().items_center().gap(px(8.)).font_weight(FontWeight::MEDIUM).child(mark(&consultation.to_provider, 15.0)).child(format!("{to} replied")))
                        .child(answer(SharedString::from(format!("text-{key}")), text, 13.0, cx)),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_room_core::ledger::{Money, Sum};
    use std::prelude::v1::test;

    fn message(limit: f64) -> RoomMessage {
        RoomMessage { step_limit: Some(limit.into()), ..Default::default() }
    }

    #[test]
    fn says_why_a_run_stopped() {
        let by = |by| Some(WrittenBy { by, ..Default::default() });
        assert_eq!(stop_reason(&message(0.0)), None);
        assert_eq!(stop_reason(&message(30.0)).unwrap(), "Stopped at the limit of 30 steps for one message. The work may not be finished.");
        assert!(stop_reason(&RoomMessage { workstream: by(StreamPart::Agent), ..message(30.0) }).unwrap().contains("for one task"));
        assert!(stop_reason(&RoomMessage { workstream: by(StreamPart::Orchestrator), ..message(5.0) }).unwrap().contains("limit for one run"));
        assert!(stop_reason(&RoomMessage { circling: Some(true), ..message(24.0) }).unwrap().contains("last 24 steps"));
        assert!(stop_reason(&RoomMessage { rereading: Some(true), circling: Some(true), ..message(24.0) }).unwrap().contains("already read"));
    }

    #[test]
    fn shows_time_and_cost() {
        let reply = RoomMessage { duration_ms: Some(61_500.0.into()), cost_usd: Some(0.0042.into()), tokens: Some(Tokens { input: 1200.0.into(), ..Default::default() }), ..Default::default() };
        assert_eq!(facts(&reply, None), ("1m 1s, $0.004".into(), "61.5s · 1,200 tokens · $0.004".into()));
        assert_eq!(facts(&RoomMessage::default(), None), (String::new(), String::new()));
        // What a plan covered isn't shown as money that was spent.
        let used = Totals { requests: 3, cache_input: 1000, cached: Sum { tokens: 904, reported: 3, ..Default::default() }, usd: [(Money::Worth, 0.31)].into(), ..Default::default() };
        let plan = RoomMessage { duration_ms: Some(1000.0.into()), ..Default::default() };
        assert_eq!(facts(&plan, Some(&used)), ("1s".into(), "1.0s · 3 requests · 90% from cache · plan work worth $0.310".into()));
    }
}
