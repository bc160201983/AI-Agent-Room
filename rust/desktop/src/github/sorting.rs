//! An agent reads the open issues and suggests labels, duplicates and replies. The user decides what is applied.

use super::*;
use crate::icons::mark;
use crate::menu::{Item, Menu, sheet, tick, title, words};
use crate::window::{small_button, tip};
use agent_room_core::catalog::short_label;
use agent_room_core::model::ProviderId;
use agent_room_engine::github::Guess;
use gpui_kit::component::input::Textarea;

fn of_kind(row: &Guess, kind: Kind) -> bool {
    match kind {
        Kind::All => true,
        Kind::Labels => row.label.is_some(),
        Kind::Duplicates => row.of.is_some(),
        Kind::Replies => row.reply.is_some(),
    }
}

/// What applying the ticked rows does, in words.
fn result(rows: &[Guess]) -> String {
    let count = |what: fn(&Guess) -> bool| rows.iter().filter(|row| row.on && what(row)).count() as u64;
    let parts = [
        (count(|row| row.label.is_some()), "set 1 label", "set {} labels"),
        (count(|row| row.reply.is_some()), "post 1 reply as you", "post {} replies as you"),
        (count(|row| row.of.is_some()), "close 1 duplicate with a link to the original", "close {} duplicates with a link to the original"),
    ];
    let parts: Vec<String> = parts.into_iter().filter(|(count, ..)| *count > 0).map(|(count, one, many)| if count == 1 { one.to_owned() } else { many.replace("{}", &count.to_string()) }).collect();
    let text = match parts.as_slice() {
        [] => "do nothing".to_owned(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    };
    format!("This will {text}. Everyone can see it on GitHub.")
}

impl RoomWindow {
    /// Starts the sorting, or shows what it suggested.
    pub(super) fn sort_button(&self, cx: &Context<Self>) -> AnyElement {
        let Some(page) = self.github.open.as_ref().and_then(|project| project.page.clone()) else { return div().into_any_element() };
        let look = |label: &'static str| small("sort", label, false).min_h(px(30.)).text_size(px(13.));
        let show = cx.listener(|this: &mut Self, _: &ClickEvent, window, cx| {
            this.keep_typed(window, cx);
            if let Some(project) = &mut this.github.open {
                (project.sorting, project.making) = (true, None);
            }
            cx.notify();
        });
        if self.job_runs("sort") || self.job_runs("apply") {
            let label = if self.job_runs("sort") { "Sorting…" } else { "Applying…" };
            return look(label).child(spinner(13.0, self.beat)).child(label).on_click(show).into_any_element();
        }
        if let Some(sort) = &page.sort {
            return look("Look at the suggestions").border_color(c(LIVE)).children(sort.by.as_ref().map(|by| mark(by, 14.0))).child(plural(sort.rows.len(), "suggestion", "suggestions")).on_click(show).into_any_element();
        }
        let trigger = look("Sort with an agent").tooltip(tip("An agent reads the open issues and suggests labels, duplicates and replies. Nothing changes on GitHub until you agree.")).child(match page.writers.first() {
            Some(by) if page.writers.len() == 1 => mark(by, 14.0),
            _ => icon(glyph::SPARKLES, 14.0, MUTED),
        }).child(if self.fits.main < 640.0 { "Sort" } else { "Sort with an agent" });
        if page.writers.len() < 2 {
            return trigger.on_click(cx.listener(|this, _, window, cx| this.start_sorting(None, window, cx))).into_any_element();
        }
        let writers = page.writers.clone();
        self.menu(Menu::GitHub("sort"), Anchor::TopRight, trigger, move |_, _, cx| {
            sheet(300.)
                .child(title("Who reads the issues?"))
                .children(writers.iter().map(|id| {
                    let agent = id.clone();
                    Item::new(SharedString::from(format!("sorter-{id}")), short_label(id).to_owned()).icon(mark(id, 16.0)).on(cx, move |this, window, cx| this.start_sorting(Some(agent.clone()), window, cx))
                }))
                .child(words("It gets the issues as text and has no tools. This uses your plan like a long message."))
                .into_any_element()
        }, cx).into_any_element()
    }

    fn start_sorting(&mut self, agent: Option<ProviderId>, window: &mut Window, cx: &mut Context<Self>) {
        self.keep_typed(window, cx);
        if let Some(project) = &mut self.github.open {
            (project.sorting, project.kind, project.wording, project.making) = (true, Kind::All, None, None);
        }
        self.on_page(Act::Sort { agent }, "", window, cx, |_, _, _, _| {});
    }

    pub(super) fn render_sorting(&mut self, page: &Rc<Page>, window: &Window, cx: &mut Context<Self>) -> Div {
        let Some(project) = &self.github.open else { return div() };
        let back = || quiet("back-to-issues", "Back to the issues").on_click(cx.listener(|this, _, window, cx| {
            this.leave_sorting(window, cx);
            cx.notify();
        }));
        let stop = |job: &'static str| quiet("stop-job", "Stop").on_click(cx.listener(move |this, _, window, cx| this.on_page(Act::Stop { job: job.into() }, "", window, cx, |_, _, _, _| {})));
        let body = div().flex_1().min_h_0().min_w_0().flex().flex_col().px(px(28.)).pt(px(20.)).pb(px(20.));
        let open = page.overview.as_ref().map_or(0, |overview| overview.issue_count);
        if self.job_runs("sort") {
            return body.child(at_work(format!("An agent reads {}. This takes a few minutes, and you can do something else.", plural(open, "open issue", "open issues")), self.beat).child(div().flex().justify_end().gap(px(4.)).px(px(8.)).pb(px(8.)).child(back()).child(stop("sort"))));
        }
        let failed = page.failed.get("sort").or_else(|| page.failed.get("apply")).cloned();
        let Some(sort) = &page.sort else {
            let text = failed.unwrap_or_else(|| "One moment…".into());
            return body.child(card().p(px(14.)).child(div().line_height(px(21.)).text_color(c(ASKS)).child(text)).child(div().flex().mt(px(10.)).child(back()).child(quiet("sort-again", "Try again").on_click(cx.listener(|this, _, window, cx| this.start_sorting(None, window, cx))))));
        };
        let applying = self.job_runs("apply") || self.sending("apply");
        let ticked = sort.rows.iter().filter(|row| row.on).count();
        let by = sort.by.as_ref().map_or("The agent", short_label).to_owned();
        let head = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(12.))
            .child(div().size(px(28.)).flex_none().flex().items_center().justify_center().rounded(px(8.)).bg(c(HOVER)).children(sort.by.as_ref().map(|by| mark(by, 16.0))))
            .child(
                div()
                    .flex_1()
                    .min_w(px(280.))
                    .child(div().text_size(px(15.5)).font_weight(FontWeight::MEDIUM).child(format!("{by} read {}", plural(sort.read as u64, "open issue", "open issues"))))
                    .child(div().text_size(px(13.5)).line_height(px(20.)).text_color(c(MUTED)).child(if applying { "Applying what you ticked, one after another, the way GitHub asks for." } else { "Nothing has changed on GitHub yet. Untick what you don’t agree with." })),
            )
            .map(|this| if applying {
                this.child(spinner(16.0, self.beat)).child(stop("apply"))
            } else {
                let rows = sort.rows.clone();
                let label = format!("Apply the {ticked} ticked");
                let repo = page.line.repo.clone();
                this.child(back())
                    .child(quiet("drop-sort", "Discard").on_click(cx.listener(|this, _, window, cx| this.on_page(Act::DropSort, "", window, cx, |_, _, _, _| {}))))
                    .child(button("apply", label.clone(), true).min_h(px(30.)).when(ticked == 0, |this| this.opacity(0.45)).child(label.clone()).on_click(cx.listener(move |this, _, window, cx| if ticked > 0 {
                        // The words in the open reply count, not the ones from before it was changed.
                        this.keep_wording(window, cx);
                        this.be_sure(format!("Apply {}?", plural(ticked, "suggestion", "suggestions")), result(&rows), "Apply", &repo, Act::Apply, "", window, cx);
                    })))
            });
        let count = |kind: Kind| sort.rows.iter().filter(|row| of_kind(row, kind)).count();
        let kind = project.kind;
        let filters = [(Kind::All, "All"), (Kind::Labels, "Labels"), (Kind::Duplicates, "Duplicates to close"), (Kind::Replies, "Replies")].map(|(one, label)| {
            pressable(label, label).flex().items_center().gap(px(8.)).h(px(31.)).px(px(11.)).rounded(px(7.)).text_size(px(14.)).text_color(c(if one == kind { TEXT } else { MUTED })).when(one == kind, |this| this.bg(c(HOVER)).font_weight(FontWeight::MEDIUM)).hover(|s| s.text_color(c(TEXT))).child(label).child(div().text_size(px(12.5)).font_weight(FontWeight::NORMAL).text_color(c(MUTED)).child(count(one).to_string())).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(project) = &mut this.github.open {
                    project.kind = one;
                }
                cx.notify();
            }))
        });
        let shown: Vec<&Guess> = sort.rows.iter().filter(|row| of_kind(row, kind)).collect();
        let numbers: Vec<u64> = shown.iter().map(|row| row.number).collect();
        let every = !shown.is_empty() && shown.iter().all(|row| row.on);
        let all = pressable("tick-all", "Tick all of these").child(tick(every, false)).on_click(cx.listener(move |this, _, window, cx| if !applying { this.on_page(Act::Tick { numbers: numbers.clone(), on: !every }, "", window, cx, |_, _, _, _| {}) }));
        let labels = page.overview.as_ref().map(|overview| overview.labels.as_slice()).unwrap_or_default();
        let rows: Vec<Div> = shown.iter().map(|row| self.guess_row(row, labels, applying, window.viewport_size().width < px(1000.), cx)).collect();
        body.child(head)
            .children(failed.map(|problem| div().mt(px(10.)).text_size(px(13.5)).line_height(px(20.)).text_color(c(ASKS)).child(problem)))
            .child(div().flex().gap(px(6.)).mt(px(16.)).children(filters))
            .child(
                card()
                    .mt(px(14.))
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .child(div().flex().flex_none().items_center().gap(px(13.)).h(px(36.)).px(px(16.)).text_size(px(13.)).text_color(c(MUTED)).child(all).child(div().w(px(330.)).min_w(px(120.)).child("Issue")).child(div().w(px(122.)).flex_none().child("Label")).child(div().flex_1().min_w(px(110.)).child("Why")))
                    .child(div().id("guesses").min_h_0().overflow_y_scroll().children(rows)),
            )
    }

    fn guess_row(&self, row: &Guess, labels: &[Label], applying: bool, narrow: bool, cx: &Context<Self>) -> Div {
        let (number, on) = (row.number, row.on);
        let label = row.label.as_ref().map(|name| label_chip(labels.iter().find(|label| label.name == *name).unwrap_or(&Label { name: name.clone(), color: String::new() })));
        let writing = self.github.open.as_ref().and_then(|project| (project.wording == Some(number)).then(|| project.fields.reply.clone()));
        let open = writing.is_some();
        let why = match row.of {
            Some(of) => format!("{} It would be closed with a link to #{of}.", row.why),
            None => row.why.clone(),
        };
        let reply = row.reply.clone();
        let line = div()
            .flex()
            .items_center()
            .gap(px(13.))
            .min_h(px(58.))
            .px(px(16.))
            .py(px(10.))
            .child(pressable(("tick", number as usize), format!("Apply to #{number}")).child(tick(on, false)).on_click(cx.listener(move |this, _, window, cx| if !applying { this.on_page(Act::Tick { numbers: vec![number], on: !on }, "", window, cx, |_, _, _, _| {}) })))
            .child(
                pressable(("guess", number as usize), row.title.clone()).w(px(330.)).min_w(px(120.)).child(div().truncate().text_size(px(14.)).line_height(px(21.)).text_color(c(BODY)).child(row.title.clone())).child(aside(format!("#{number}"))).tooltip(tip("Read this issue")).on_click(cx.listener(move |this, _, window, cx| {
                    this.leave_sorting(window, cx);
                    this.choose_number(number, window, cx);
                })),
            )
            .child(div().flex().w(px(122.)).flex_none().overflow_hidden().children(label))
            .child(div().flex_1().min_w(px(110.)).text_size(px(13.5)).line_height(px(20.)).text_color(c(MUTED)).child(why))
            .when(narrow && reply.is_none(), |this| this.child(div().size(px(26.)).flex_none()))
            .when(reply.is_some(), |this| {
                let words = if open { "Hide the reply" } else { "Reply ready" };
                let button = if narrow { small_button(("see-reply", number as usize), glyph::MESSAGE_SQUARE, 14.0, words) } else { quiet(("see-reply", number as usize), words).child(icon(glyph::MESSAGE_SQUARE, 13.0, MUTED)) };
                this.child(button.on_click(cx.listener(move |this, _, window, cx| {
                    this.keep_wording(window, cx);
                    let Some(project) = &mut this.github.open else { return };
                    project.wording = if open { None } else { Some(number) };
                    project.fields.reply.update(cx, |state, cx| state.set_value(if open { String::new() } else { reply.clone().unwrap_or_default() }, window, cx));
                    cx.notify();
                })))
            });
        div().border_t_1().border_color(c(LINE)).child(line).children(writing.map(|state| {
            let field = state.clone();
            div()
                .pl(px(44.))
                .pr(px(16.))
                .pb(px(14.))
                .child(div().border_1().border_color(c(EDGE_STRONG)).rounded(px(8.)).bg(c(WELL)).child(Textarea::new(&state).appearance(false).bordered(false).aria_label("Suggested reply").text_size(px(14.)).line_height(px(21.))))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .mt(px(8.))
                        .child(aside("It is posted as you when you apply.").flex_1())
                        .child(quiet("no-reply", "Without a reply").on_click(cx.listener(move |this, _, window, cx| this.reword(number, None, window, cx))))
                        .child(small("keep-words", "Use this reply", false).min_h(px(30.)).child("Use this reply").on_click(cx.listener(move |this, _, window, cx| {
                            let text = field.read(cx).value().to_string();
                            this.reword(number, Some(text), window, cx);
                        }))),
                )
        }))
    }

    /// Keeps the suggested reply that is open, as it is written now.
    pub(super) fn keep_wording(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = self.github.open.as_ref().filter(|project| project.sorting) else { return };
        let (Some(number), Some(page)) = (project.wording, &project.page) else { return };
        let text = project.fields.reply.read(cx).value().to_string();
        let known = page.sort.as_ref().and_then(|sort| sort.rows.iter().find(|row| row.number == number));
        if known.is_some_and(|row| row.reply.as_deref().unwrap_or_default().trim() != text.trim()) && !self.job_runs("apply") {
            self.on_page(Act::Reword { number, text: Some(text) }, "", window, cx, |_, _, _, _| {});
        }
    }

    fn reword(&mut self, number: u64, text: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = &mut self.github.open else { return };
        project.wording = None;
        project.fields.reply.update(cx, |state, cx| state.set_value("", window, cx));
        self.on_page(Act::Reword { number, text }, "", window, cx, |_, _, _, _| {});
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn says_what_applying_does() {
        let row = |label: Option<&str>, of, reply: Option<&str>, on| Guess { label: label.map(str::to_owned), of, reply: reply.map(str::to_owned), on, ..Default::default() };
        let rows = [row(Some("bug"), None, None, true), row(Some("bug"), Some(2), Some("x"), true), row(None, None, Some("x"), false)];
        assert_eq!(result(&rows), "This will set 2 labels, post 1 reply as you and close 1 duplicate with a link to the original. Everyone can see it on GitHub.");
        assert_eq!([Kind::All, Kind::Labels, Kind::Duplicates, Kind::Replies].map(|kind| rows.iter().filter(|row| of_kind(row, kind)).count()), [3, 2, 1, 2]);
    }
}
