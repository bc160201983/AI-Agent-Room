//! Finds words in the conversation and marks them, and does things with text that is selected there.
//! Mirrors `src/components/FindBar.tsx` and the selection buttons in `src/App.tsx`.

use crate::glyphs as glyph;
use crate::icons::icon;
use crate::menu::plain;
use crate::text::{answer, prepared, style};
use crate::theme::*;
use crate::window::{RoomWindow, small_button};
use agent_room_core::model::*;
use gpui_kit::base::{SelectableText, TextSelection};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::text::{RangeHighlight, TextView, TextViewState};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use pulldown_cmark::{Event, Options, Parser, TagEnd};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

/// More than this isn't counted.
const MOST: usize = 1000;

/// One place where the words are.
#[derive(Clone, Debug, PartialEq)]
struct Hit {
    /// The message, by its place in the room.
    at: usize,
    /// The text on the screen it is in.
    key: String,
    /// Which one it is in that text.
    nth: usize,
    /// The agent whose answer it is, when several answered.
    agent: Option<ProviderId>,
}

/// An answer that has the words in it. It keeps its own state, so that it can be marked.
struct Marked {
    state: Entity<TextViewState>,
    text: SharedString,
    /// What is marked now: the words, and the one that was moved to.
    done: Option<(String, Option<usize>)>,
}

pub struct Find {
    input: Entity<InputState>,
    /// The words the hits are for, in small letters.
    query: String,
    hits: Vec<Hit>,
    at: usize,
    views: HashMap<String, Marked>,
    /// The hit that was moved to still has to come into view.
    reveal: bool,
    /// The conversation the hits are from, and the latest look for them.
    version: (f64, usize, usize),
    run: usize,
}

impl Find {
    pub fn is_focused(&self, window: &Window, cx: &App) -> bool {
        self.input.read(cx).focus_handle(cx).is_focused(window)
    }

    /// Which place in a text is the one that was moved to.
    fn current(&self, key: &str) -> Option<usize> {
        self.hits.get(self.at).filter(|hit| hit.key == key).map(|hit| hit.nth)
    }
}

/// Where words are in a text, whatever the size of their letters. A line break counts as a space.
fn places(text: &str, words: &str) -> Vec<Range<usize>> {
    let small = |c: char| if c.is_whitespace() { ' ' } else { c.to_lowercase().next().unwrap_or(c) };
    let wanted: Vec<char> = words.chars().map(small).collect();
    let Some(first) = wanted.first() else { return vec![] };
    let mut found = Vec::new();
    let mut free = 0;
    for (start, c) in text.char_indices() {
        if start < free || small(c) != *first {
            continue;
        }
        let mut rest = text[start..].char_indices();
        if wanted.iter().all(|want| rest.next().is_some_and(|(_, c)| small(c) == *want)) {
            free = rest.next().map_or(text.len(), |(at, _)| start + at);
            found.push(start..free);
            if found.len() >= MOST {
                break;
            }
        }
    }
    found
}

/// An answer's words as they are on the screen, without the signs that format them.
fn words(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for event in Parser::new_ext(text, Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS) {
        match event {
            Event::Text(text) | Event::Code(text) => out += &text,
            Event::SoftBreak => out.push(' '),
            // Words that are partly bold are still one word.
            Event::End(TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough | TagEnd::Link | TagEnd::Image) => {}
            Event::HardBreak | Event::End(_) => out.push('\n'),
            _ => {}
        }
    }
    out
}

fn look(room: &Room, query: &str) -> Vec<Hit> {
    let mut hits = Vec::new();
    for (at, message) in room.messages.iter().enumerate().filter(|(_, m)| m.compaction_marker.is_none()) {
        let mut add = |key: String, text: &str, agent: Option<&ProviderId>| {
            hits.extend((0..places(text, query).len()).map(|nth| Hit { at, key: key.clone(), nth, agent: agent.cloned() }));
        };
        match message.role {
            MessageRole::User => add(format!("said-{}", message.id), &message.content, None),
            MessageRole::System => add(format!("system-{}", message.id), &message.content, None),
            _ if message.is_group() => {
                let synthesis = message.council.as_ref().map_or_else(|| message.war_room.as_ref().and_then(|w| w.synthesis.as_ref()), |c| c.synthesis.as_ref());
                for entry in message.entries().iter().filter(|entry| entry.status == EntryStatus::Done) {
                    add(format!("answer-{}-{}", message.id, entry.provider_id), &words(&prepared(&entry.content)), Some(&entry.provider_id));
                }
                if let Some(given) = synthesis {
                    add(format!("text-combined:{}", message.id), &words(&prepared(&given.content)), None);
                }
            }
            _ => add(format!("answer-{}", message.id), &words(&prepared(&message.content)), None),
        }
        if hits.len() >= MOST {
            hits.truncate(MOST);
            break;
        }
    }
    hits
}

/// Puts `> ` before each line, as a quote.
fn quoted(text: &str) -> String {
    text.trim().lines().map(|line| format!("> {line}").trim_end().to_owned()).collect::<Vec<_>>().join("\n")
}

impl RoomWindow {
    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.github.open.is_some() || self.shown().messages.is_empty() || self.remote.as_ref().is_some_and(|remote| remote.opening()) {
            return;
        }
        if self.find.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("Find in chat"));
            cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => this.look_for_words(true, window, cx),
                InputEvent::PressEnter { shift, .. } => this.next_hit(!shift, cx),
                _ => {}
            })
            .detach();
            self.find = Some(Find { input, query: String::new(), hits: vec![], at: 0, views: HashMap::new(), reveal: false, version: (0.0, 0, 0), run: 0 });
        }
        if let Some(find) = &self.find {
            find.input.update(cx, |state, cx| {
                state.focus(window, cx);
                state.select_all(window, cx);
            });
        }
        cx.notify();
    }

    pub fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find = None;
        self.focus_prompt(window, cx);
        cx.notify();
    }

    /// Looks again when the conversation changed since the last look.
    pub fn follow_find(&mut self, room: &Room, window: &mut Window, cx: &mut Context<Self>) {
        let version = (*room.updated_at, room.messages.len(), room.messages.last().map_or(0, |m| m.content.len()));
        if let Some(find) = self.find.as_mut().filter(|find| find.version != version) {
            find.version = version;
            self.look_for_words(false, window, cx);
        }
    }

    /// Looks beside the window, because a conversation can be long. `typed` moves to the first place.
    fn look_for_words(&mut self, typed: bool, window: &mut Window, cx: &mut Context<Self>) {
        let room: Arc<Room> = self.shown();
        let Some(find) = &mut self.find else { return };
        find.run += 1;
        let (run, query) = (find.run, find.input.read(cx).value().trim().to_lowercase());
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(90)).await;
            if this.read_with(cx, |this, _| this.find.as_ref().is_none_or(|find| find.run != run)).unwrap_or(true) {
                return;
            }
            let words = query.clone();
            let hits = cx.background_executor().spawn(async move { look(&room, &words) }).await;
            this.update(cx, |this, cx| {
                let Some(find) = this.find.as_mut().filter(|find| find.run == run) else { return };
                find.at = if typed { 0 } else { find.at.min(hits.len().saturating_sub(1)) };
                find.views.retain(|key, _| hits.iter().any(|hit| hit.key == *key));
                (find.query, find.hits) = (query, hits);
                if typed {
                    this.show_hit(cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn next_hit(&mut self, on: bool, cx: &mut Context<Self>) {
        let Some(find) = self.find.as_mut().filter(|find| !find.hits.is_empty()) else { return };
        let count = find.hits.len();
        find.at = (find.at + if on { 1 } else { count - 1 }) % count;
        self.show_hit(cx);
    }

    /// Brings the hit that was moved to into view.
    fn show_hit(&mut self, cx: &mut Context<Self>) {
        let room = self.shown();
        let Some(find) = &mut self.find else { return };
        let Some(hit) = find.hits.get(find.at).cloned() else { return };
        find.reveal = true;
        // Side by side, answers are cut short. This one shows whole.
        if let (Some(agent), Some(message)) = (hit.agent, room.messages.get(hit.at)) {
            self.focused.insert(message.id.clone(), agent);
        }
        self.scroller.update(cx, |scroller, cx| scroller.scroll_to_item(hit.at, cx));
        cx.notify();
    }

    /// An answer, with the words marked that are being looked for.
    pub fn marked_answer(&mut self, key: String, text: SharedString, size: f32, cx: &mut Context<Self>) -> TextView {
        let Some(find) = self.find.as_mut().filter(|find| !find.query.is_empty() && find.hits.iter().any(|hit| hit.key == key)) else {
            return answer(SharedString::from(key), text, size, cx);
        };
        let marked = find.views.entry(key.clone()).or_insert_with(|| {
            let state = cx.new(|cx| TextViewState::markdown(&text, cx));
            // What is marked is drawn again when the text is ready.
            cx.observe(&state, |_, _, cx| cx.notify()).detach();
            Marked { state, text: text.clone(), done: None }
        });
        if marked.text != text {
            marked.state.update(cx, |state, cx| state.set_text(&text, cx));
            (marked.text, marked.done) = (text, None);
        }
        let current = find.hits.get(find.at).filter(|hit| hit.key == key).map(|hit| hit.nth);
        let wanted = Some((find.query.clone(), current));
        let reveal = find.reveal && current.is_some();
        if (marked.done != wanted || reveal) && !marked.state.read(cx).is_parsing() {
            marked.state.update(cx, |state, cx| {
                let shown = state.rendered_text();
                let places = places(shown.as_str(), &find.query);
                let current = current.map(|nth| nth.min(places.len().saturating_sub(1)));
                let marks = places.iter().enumerate().map(|(at, place)| mark(place.clone(), Some(at) == current));
                // A text that can't be marked is still found and shown.
                let _ = state.set_range_highlights(marks.collect::<Vec<_>>(), cx);
                if reveal && let Some(place) = current.and_then(|nth| places.get(nth)) {
                    let _ = state.reveal_range(place.clone(), cx);
                }
            });
            marked.done = wanted;
            if reveal {
                find.reveal = false;
            }
        }
        style(TextView::new(&marked.state), size, cx)
    }

    /// Words that aren't formatted, with the ones marked that are being looked for.
    pub fn marked_text(&self, key: String, text: String) -> SelectableText {
        let find = self.find.as_ref().filter(|find| !find.query.is_empty() && find.hits.iter().any(|hit| hit.key == key));
        let places = find.map(|find| places(&text, &find.query)).unwrap_or_default();
        let current = find.and_then(|find| find.current(&key)).and_then(|nth| places.get(nth).cloned());
        let look = |place: &Range<usize>| {
            let now = Some(place) == current.as_ref();
            HighlightStyle { background_color: Some(c(if now { ASK_FILL } else { FOUND })), color: now.then(|| c(ON_ASK)), ..Default::default() }
        };
        let marks: Vec<_> = places.iter().map(|place| (place.clone(), look(place))).collect();
        SelectableText::new(SharedString::from(key), text).when(!marks.is_empty(), |this| this.highlights(marks)).when_some(current, |this, place| this.reveal_range(place))
    }

    pub fn render_find(&self, find: &Find, cx: &Context<Self>) -> Div {
        let count = find.hits.len();
        let words = if find.query.is_empty() { String::new() } else if count == 0 { "No matches".into() } else { format!("{} of {count}{}", find.at + 1, if count >= MOST { "+" } else { "" }) };
        let step = |id: &'static str, glyph, label: &'static str, on: bool| {
            let button = small_button(id, glyph, 16.0, label);
            if count > 1 { button.on_click(cx.listener(move |this, _, _, cx| this.next_hit(on, cx))) } else { button.opacity(0.4) }
        };
        div()
            .absolute()
            .top(px(10.))
            .right(px(26.))
            .occlude()
            .flex()
            .items_center()
            .gap(px(2.))
            .h(px(36.))
            .pl(px(12.))
            .pr(px(6.))
            .border_1()
            .border_color(c(EDGE_STRONG))
            .rounded(R_CARD)
            .bg(c(RAISED))
            .shadow(float())
            .child(icon(glyph::SEARCH, 14.0, MUTED))
            .child(div().w(px(190.)).child(Input::new(&find.input).appearance(false).bordered(false).aria_label("Find in chat").text_size(BASE)))
            .child(div().min_w(px(66.)).pr(px(4.)).text_right().text_size(SMALL).text_color(c(MUTED)).child(words))
            .child(step("previous-hit", glyph::CHEVRON_UP, "Previous · Shift Enter", false))
            .child(step("next-hit", glyph::CHEVRON_DOWN, "Next · Enter", true))
            .child(small_button("close-find", glyph::X, 15.0, "Close · Esc").on_click(cx.listener(|this, _, window, cx| this.close_find(window, cx))))
    }

    // --- Selected text

    /// Shows what can be done with the text that was just selected.
    pub fn selection_made(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        // A quote goes into a message here, not on another PC.
        if !self.room_shows() {
            return;
        }
        cx.defer_in(window, move |this, window, cx| {
            let text = TextSelection::selected_text(window, cx);
            this.selection = (!text.trim().is_empty()).then_some((at, text));
            cx.notify();
        });
    }

    pub fn quote_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.selection.take().map_or_else(|| TextSelection::selected_text(window, cx), |(_, text)| text);
        if text.trim().is_empty() {
            return self.tell("Select text in the conversation first.".into(), cx);
        }
        let draft = self.prompt_text(cx);
        let before = if draft.trim().is_empty() { String::new() } else { format!("{}\n\n", draft.trim_end()) };
        self.write(&format!("{before}{}\n\n", quoted(&text)), None, window, cx);
        self.focus_prompt(window, cx);
        TextSelection::clear(window, cx);
        cx.notify();
    }

    fn ask_about_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, text)) = self.selection.take() else { return };
        let draft = self.writing.side.read(cx).value().to_string();
        self.set_panel(Some(crate::inspector::Panel::Side), cx);
        self.writing.side.update(cx, |state, cx| {
            let quote = format!("{}\n\n", quoted(&text));
            state.set_value(format!("{quote}{draft}"), window, cx);
            // Ready to type the question under the quote.
            state.set_cursor_position(gpui_kit::component::input::Position::new(quote.matches('\n').count() as u32, 0), window, cx);
            state.focus(window, cx);
        });
        TextSelection::clear(window, cx);
        cx.notify();
    }

    pub fn render_selection(&self, at: Point<Pixels>, window: &Window, cx: &Context<Self>) -> AnyElement {
        let choice = |id: &'static str, label: &'static str| plain(id, label).min_h(px(24.)).px(px(8.)).border_color(gpui_kit::transparent_black()).font_weight(FontWeight::NORMAL).hover(|s| s.bg(c(EDGE))).child(label);
        // Above the text, or under it at the top of the window.
        let above = at.y > px(120.);
        let left = (at.x - px(110.)).clamp(px(8.), (window.viewport_size().width - px(230.)).max(px(8.)));
        div()
            .absolute()
            .left(left)
            .top(if above { at.y - px(50.) } else { at.y + px(14.) })
            .occlude()
            .flex()
            .gap(px(2.))
            .p(px(4.))
            .border_1()
            .border_color(c(EDGE_STRONG))
            .rounded(R_CARD)
            .bg(c(RAISED))
            .shadow(float())
            .child(choice("quote", "Quote").child(div().text_size(SMALL).text_color(c(MUTED)).child(crate::keys("L"))).on_click(cx.listener(|this, _, window, cx| this.quote_selection(window, cx))))
            .child(choice("ask-aside", if self.room().workstream.is_some() { "Ask the orchestrator" } else { "Ask in side chat" }).on_click(cx.listener(|this, _, window, cx| this.ask_about_selection(window, cx))))
            .into_any_element()
    }
}

fn mark(place: Range<usize>, current: bool) -> RangeHighlight {
    if current { RangeHighlight::new(place, c(ASK_FILL)).with_foreground(c(ON_ASK)) } else { RangeHighlight::new(place, c(FOUND)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn finds_words_whatever_their_letters() {
        assert_eq!(places("Plan the plan", "PLAN"), [0..4, 9..13]);
        assert_eq!(places("a\nb a  b", "a b"), [0..3]);
        assert_eq!(places("ÉTÉ été", "été"), [0..5, 6..11]);
        assert_eq!(places("aaaa", "aa"), [0..2, 2..4]);
        assert_eq!(places("İstanbul", "stan"), [2..6]);
        assert!(places("abc", "").is_empty() && places("", "a").is_empty() && places("ab", "abc").is_empty());
    }

    #[test]
    fn looks_only_at_what_is_on_the_screen() {
        let message = |id: &str, role, content: &str| RoomMessage { id: id.into(), role, content: content.into(), ..Default::default() };
        let room = Room {
            messages: vec![message("a", MessageRole::User, "Fix **tests** and tests"), message("b", MessageRole::Assistant, "The **te**sts [pass](http://tests.example) in `tests/a.rs`\n\n```\ntests\n```")],
            ..Default::default()
        };
        let found: Vec<_> = look(&room, "tests").into_iter().map(|hit| (hit.at, hit.key, hit.nth)).collect();
        let hit = |at, key: &str, nth| (at, key.to_owned(), nth);
        // The address of a link isn't on the screen.
        assert_eq!(found, [hit(0, "said-a", 0), hit(0, "said-a", 1), hit(1, "answer-b", 0), hit(1, "answer-b", 1), hit(1, "answer-b", 2)]);
        assert!(look(&room, "").is_empty());
    }

    #[test]
    fn quotes_each_line() {
        assert_eq!(quoted("one\n\ntwo\n"), "> one\n>\n> two");
    }
}
