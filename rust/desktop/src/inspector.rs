//! The side panel. Mirrors `src/components/InspectorPanel.tsx` and `SideChat.tsx`.

use crate::glyphs as glyph;
use crate::icons::{icon, mark, spinner};
use crate::text::answer;
use crate::theme::*;
use crate::topbar::badge;
use crate::window::{RoomWindow, heading, icon_button, pressable, tip};
use agent_room_core::workstream::model_name;
use gpui_kit::component::input::{Input, Textarea};
use agent_room_core::catalog::short_label;
use agent_room_core::model::*;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    Tasks,
    Side,
    Memory,
    Changes,
    Terminal,
    Costs,
    /// The project on GitHub that the room belongs to, or a way to connect it to one.
    GitHub,
}

fn words(color: u32, text: impl Into<SharedString>) -> Div {
    div().text_size(px(13.5)).line_height(px(20.)).text_color(c(color)).child(text.into())
}

/// One line of a list, with a hairline under it.
fn item() -> Div {
    div().py(px(6.)).border_b_1().border_color(c(LINE)).line_height(px(20.3))
}

impl RoomWindow {
    pub fn render_panel(&mut self, panel: Panel, room: &Room, window: &mut Window, cx: &mut Context<Self>) -> Div {
        self.follow_fields(room, window, cx);
        let pending = room.diff_proposals.iter().filter(|p| p.status == ProposalStatus::Pending).count();
        let stream = room.board().is_some();
        let tabs = [
            (Panel::Tasks, "Tasks", glyph::LIST_TODO),
            (Panel::Side, "Side chat", glyph::MESSAGE_CIRCLE_QUESTION),
            (Panel::Memory, "Memory", glyph::BRAIN),
            (Panel::Changes, "Changes", glyph::FILE_DIFF),
            (Panel::Terminal, "Terminal", glyph::SQUARE_TERMINAL),
            (Panel::Costs, "Costs", glyph::COINS),
            (Panel::GitHub, "GitHub", glyph::GITHUB),
        ];
        let bar = div()
            .flex()
            .items_center()
            .gap(px(2.))
            .flex_none()
            .h(px(52.))
            .px(px(12.))
            .border_b_1()
            .border_color(c(LINE))
            .children(tabs.into_iter().filter(|tab| stream || tab.0 != Panel::Tasks).map(|(id, label, glyph)| {
                let on = panel == id;
                pressable(SharedString::from(format!("panel-{label}")), label)
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .h(px(30.))
                    .min_w(px(32.))
                    .px(px(if on { 11. } else { 8. }))
                    .rounded(px(7.))
                    .when(on, |this| this.bg(c(HOVER)))
                    .hover(|s| s.bg(c(HOVER)))
                    .when(!on, |this| this.tooltip(tip(label)))
                    .on_click(cx.listener(move |this, _, window, cx| if id == Panel::GitHub { this.open_beside(window, cx) } else { this.set_panel(Some(id), cx) }))
                    .child(icon(glyph, 16.0, if on { TEXT } else { MUTED }))
                    .when(on, |this| this.child(label))
                    .when(id == Panel::Changes && pending > 0, |this| this.child(if on { badge(pending) } else { badge(pending).absolute().top(px(-3.)).right(px(-1.)) }))
            }))
            .child(div().flex_1())
            .child(icon_button("close-panel", glyph::X, "Close the side panel").on_click(cx.listener(|this, _, _, cx| this.set_panel(None, cx))));
        if panel != Panel::Side {
            self.side_seen = None;
        }
        let body = match panel {
            Panel::Tasks => self.render_tasks_panel(room, cx),
            Panel::Side => self.side_chat(room, cx),
            Panel::Memory => div().flex().flex_col().gap(px(22.)).child(self.project_memory(room, cx)).child(self.memory_panel(room, cx)),
            Panel::Changes => self.render_changes_panel(room, cx),
            Panel::Terminal => self.terminal_panel(room, cx),
            Panel::Costs => self.costs_panel(room, window, cx),
            Panel::GitHub => self.github_panel(cx),
        };
        let foot = (panel == Panel::Side).then(|| self.side_box(room, cx));
        div()
            .flex()
            .flex_col()
            .h_full()
            .map(|this| if self.fits.alone { this.flex_1().min_w_0() } else { this.flex_none().w(px(self.fits.panel)).border_l_1().border_color(c(LINE)) })
            .child(bar)
            .child(div().flex_1().min_h_0().map(|this| match panel {
                // The terminal's output scrolls by itself.
                Panel::Terminal => this.child(body.p(px(18.))),
                Panel::Side => this.child(body.p(px(18.)).id("side-list").size_full().overflow_y_scroll().track_scroll(&self.side_list).vertical_scrollbar(&self.side_list)),
                // Every room and panel has its own place to scroll to.
                _ => this.child(div().size_full().overflow_y_scrollbar().id(SharedString::from(format!("body-{panel:?}-{}", room.id))).child(body.p(px(18.)))),
            }))
            .children(foot)
    }

    /// Questions asked beside the chat, and their answers.
    fn side_chat(&mut self, room: &Room, cx: &Context<Self>) -> Div {
        let side = room.workstream.as_ref().map_or_else(|| room.side.as_deref().unwrap_or_default(), |s| &s.side);
        let asking = self.live.answering.contains(&room.id);
        let stream = room.workstream.is_some();
        if side.is_empty() && !asking {
            let (title, about, ideas) = if stream {
                ("Ask the orchestrator", "Ask about this work, or tell the orchestrator what to change. Questions are answered here. Instructions go to the orchestrator, which acts on them at its next step.", ["What has changed so far?", "What is left to do?", "Is anything stuck or risky?"])
            } else {
                ("Ask on the side", "Ask about this conversation without adding to it. Nothing here changes files. You can also type /btw in the message box.", ["Summarize this conversation", "What is left to do?", "Is anything risky in these changes?"])
            };
            return div().child(div().text_size(px(15.)).font_weight(FontWeight::MEDIUM).child(title)).child(words(MUTED, about).mt(px(3.)).mb(px(12.))).children(ideas.map(|idea| {
                pressable(idea, idea).w_full().py(px(9.)).border_t_1().border_color(c(LINE)).text_color(c(SOFT)).hover(|s| s.text_color(c(TEXT))).child(idea).on_click(cx.listener(move |this, _, window, cx| this.ask_side(idea.into(), window, cx)))
            }));
        }
        // A new question comes to the top, with its answer under it.
        let seen = (room.id.clone(), side.len(), asking);
        if self.side_seen.as_ref() != Some(&seen) {
            self.side_list.scroll_to_top_of_item(side.iter().rposition(|message| message.role == MessageRole::User).unwrap_or(0));
            self.side_seen = Some(seen);
        }
        let messages: Vec<_> = side
            .iter()
            .map(|message| {
                if message.role != MessageRole::User {
                    let text = self.answer_text(&message.id, &message.content);
                    return answer(SharedString::from(format!("side-{}", message.id)), text, 14.0, cx).into_any_element();
                }
                let passed = match &message.passed {
                    Some(SidePassed::Read) => Some("Passed to the orchestrator"),
                    Some(SidePassed::Started) => Some("Sent to the orchestrator. It started the work"),
                    _ => None,
                };
                div()
                    .flex()
                    .justify_end()
                    .child(
                        div()
                            .min_w_0()
                            .max_w(relative(0.88))
                            .px(px(13.))
                            .py(px(8.))
                            .rounded(px(14.))
                            .bg(c(LINE))
                            .line_height(px(21.))
                            .child(message.content.clone())
                            .children(passed.map(|text| div().mt(px(3.)).text_size(px(13.)).text_color(c(LIVE)).child(text))),
                    )
                    .into_any_element()
            })
            .collect();
        div().flex().flex_col().gap(px(17.)).children(messages.into_iter().map(|message| div().flex_none().w_full().child(message))).when(asking, |this| this.child(div().flex().flex_none().items_center().gap(px(8.)).text_color(c(LIVE)).child(spinner(13.0, self.beat)).child("Looking…")))
    }

    /// Where a side question is written, and who answers it.
    fn side_box(&mut self, room: &Room, cx: &mut Context<Self>) -> Div {
        let asking = self.live.answering.contains(&room.id);
        let connected = self.connected();
        let lead = connected.iter().find(|a| a.id == room.lead_provider).or(connected.first()).map(|a| (a.id.clone(), short_label(&a.id).to_owned()));
        let agent = room.workstream.as_ref().map(|s| (s.orchestrator.provider_id.clone(), model_name(&s.orchestrator))).or(lead);
        let ready = agent.is_some() && !self.writing.side.read(cx).value().trim().is_empty();
        let send = |id: &'static str, label: &'static str| pressable(id, label).size(px(30.)).flex_none().flex().items_center().justify_center().rounded(px(8.)).tooltip(tip(label));
        div().flex_none().mx(px(18.)).mb(px(18.)).pt(px(11.)).pr(px(9.)).pb(px(9.)).pl(px(13.)).border_1().border_color(c(EDGE_STRONG)).rounded(px(12.)).bg(c(RAISED)).child(div().mx(px(-10.)).child(Textarea::new(&self.writing.side).appearance(false).bordered(false).p_0().aria_label("Side chat question").text_size(px(14.)).line_height(px(21.)))).child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .mt(px(8.))
                .text_color(c(SOFT))
                .map(|this| match agent {
                    Some((id, name)) => this.child(mark(&id, 15.0)).child(div().flex_1().min_w_0().truncate().child(name)),
                    None => this.child(div().flex_1().child("Connect an agent first")),
                })
                .child(if asking {
                    send("side-stop", "Stop the answer").bg(c(PAPER)).child(div().size(px(10.)).rounded(px(2.)).bg(c(INK))).on_click(cx.listener(|this, _, window, cx| this.stop_side(window, cx)))
                } else if ready {
                    send("side-ask", "Ask · Enter").bg(c(PAPER)).child(icon(glyph::ARROW_UP, 17.0, INK)).on_click(cx.listener(|this, _, window, cx| this.submit_side(window, cx)))
                } else {
                    send("side-ask", "Ask · Enter").bg(c(EDGE)).cursor_default().child(icon(glyph::ARROW_UP, 17.0, 0x77777f))
                }),
        )
    }

    /// What every room in this project knows, from agents and from the user.
    fn project_memory(&self, room: &Room, cx: &Context<Self>) -> Div {
        let Some(folder) = room.workspace_path.clone() else { return div() };
        // They come from a file, so they are read again only after something happened.
        let known = self.notes.borrow().as_ref().filter(|(of, _)| *of == folder).map(|(_, notes)| notes.clone());
        let notes = known.unwrap_or_else(|| {
            let notes = Rc::new(self.engine.as_ref().map(|e| e.store.project_notes(&folder)).unwrap_or_default());
            *self.notes.borrow_mut() = Some((folder.clone(), notes.clone()));
            notes
        });
        let rows = notes.iter().rev().map(|note| {
            let (id, folder) = (note.id.clone(), folder.clone());
            item()
                .flex()
                .items_start()
                .gap(px(9.))
                .child(div().pt(px(3.)).child(note.by.as_ref().map_or_else(|| icon(glyph::PENCIL, 13.0, FAINT), |by| mark(by, 13.0))))
                .child(div().flex_1().min_w_0().child(note.text.clone()))
                .child(crate::window::small_button(SharedString::from(format!("forget-{id}")), glyph::X, 13.0, "Forget this").on_click(cx.listener(move |this, _, window, cx| {
                    let (id, folder) = (id.clone(), folder.clone());
                    this.work(window, cx, move |engine| Ok(engine.store.forget(&folder, &id)?), |this, (), _, cx| {
                        this.notes.take();
                        cx.notify();
                    });
                })))
        });
        div()
            .child(heading("Project memory").child(div().text_size(px(13.)).text_color(c(FAINT)).child("Every room in this folder")))
            .when(notes.is_empty(), |this| this.child(words(MUTED, "Nothing yet. Agents remember lasting facts here, or write one yourself.")))
            .children(rows)
            .child(div().mt(px(9.)).child(Input::new(&self.writing.note).aria_label("Remember for this project")))
    }
}
