//! Pull requests: what they change, whether they can go in, and merging them.

use super::*;
use crate::changes::diff_lines;
use crate::menu::{Item, Menu, sheet};
use crate::text::answer;
use crate::window::{mono, small_button, tip};
use agent_room_engine::github::{Changed, Check, Fit, NewPull, Review, Standing, Worker};
use agent_room_core::model::TaskStatus;

fn standing(state: Standing) -> Option<(Glyph, u32, &'static str)> {
    Some(match state {
        Standing::Passed => (glyph::CIRCLE_CHECK, LIVE, "Passed"),
        Standing::Failed => (glyph::CIRCLE_X, BAD, "Failed"),
        Standing::Running => (glyph::CIRCLE_DOT, ASK, "Running"),
        Standing::None => return None,
    })
}

fn row(line: &PullLine, on: bool) -> Stateful<Div> {
    let (glyph, color) = if line.merged { (glyph::GIT_MERGE, FAINT) } else if !line.open { (glyph::GIT_PULL_REQUEST_CLOSED, FAINT) } else { (glyph::GIT_PULL_REQUEST, if line.draft { FAINT } else { LIVE }) };
    entry(("pull", line.number as usize), format!("Pull request {}: {}", line.number, line.title).into(), on)
        .child(sign(glyph, color))
        .child(entry_words(line.title.clone(), format!("#{} by {}, {}", line.number, line.by, when(*line.at)), on))
        .children(standing(line.checks).map(|(glyph, color, words)| div().id(("checks", line.number as usize)).tooltip(tip(format!("Checks on GitHub: {words}"))).child(sign(glyph, color))))
}

/// Whether it can go in, in few words.
pub(super) fn fits(pull: &Pull) -> (&'static str, &'static str, u32) {
    if pull.line.merged {
        return ("Merged", "", MUTED);
    }
    if !pull.line.open {
        return ("Closed", "", MUTED);
    }
    if pull.line.draft {
        return ("Still a draft", "Mark it as ready on GitHub first", MUTED);
    }
    match pull.fit {
        Fit::Clean => ("Ready to merge", "No conflicts", LIVE),
        Fit::Conflicts => ("Can’t be merged yet", "Has conflicts", BAD),
        Fit::Blocked => ("Can’t be merged yet", "A rule of the project is in the way", ASKS),
        Fit::Unknown => ("GitHub is still looking at it", "", MUTED),
    }
}

/// Why the button for merging does nothing now.
fn why_not(pull: &Pull, sending: bool) -> String {
    let (title, about, _) = fits(pull);
    if sending {
        "It is being merged.".into()
    } else if may_merge(pull) {
        "This project lets you read, but not merge.".into()
    } else if about.is_empty() {
        format!("{title}.")
    } else {
        format!("{title}: {}{}.", about[..1].to_lowercase(), &about[1..])
    }
}

/// Merging is offered when GitHub would let it through.
pub(super) fn may_merge(pull: &Pull) -> bool {
    pull.line.open && !pull.line.draft && pull.fit == Fit::Clean
}

fn check_row(glyph: Glyph, color: u32, text: String, about: String) -> Div {
    card_line().child(icon(glyph, 16.0, color)).child(div().flex_1().min_w_0().truncate().child(text)).child(aside(about).flex_none())
}

fn review_words(review: &Review) -> (Glyph, u32, &'static str) {
    match review.state.as_str() {
        "approved" => (glyph::CIRCLE_CHECK, LIVE, "Approved"),
        "changes_requested" => (glyph::CIRCLE_ALERT, ASK, "Asks for changes"),
        _ => (glyph::MESSAGE_SQUARE, MUTED, "Commented"),
    }
}

pub(super) fn merge_words(pull: &Pull) -> String {
    let fixes: Vec<String> = pull.fixes.iter().map(|issue| format!("#{}", issue.number)).collect();
    let checks = match pull.line.checks {
        Standing::Failed => " A check on GitHub failed.",
        Standing::Running => " A check on GitHub is still running.",
        _ => "",
    };
    let closes = if fixes.is_empty() { String::new() } else { format!(" It also closes {}.", fixes.join(", ")) };
    format!("“{}” goes into {} for everyone.{closes}{checks} This can’t be taken back with a button.", pull.line.title, pull.line.base)
}

impl RoomWindow {
    pub(super) fn render_pulls(&mut self, page: &Rc<Page>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let Some(project) = &self.github.open else { return div() };
        let shown = project.pull.filter(|_| project.making.is_none());
        let known = page.overview.as_ref().map(|overview| overview.pulls.as_slice()).unwrap_or_default();
        let mut lines: Vec<&PullLine> = match &project.found {
            Some(Found::Pulls(found)) => found.iter().collect(),
            _ if project.which == Which::Open => known.iter().filter(|line| project.has(&line.title, &line.by, line.number, cx)).collect(),
            _ => vec![],
        };
        project.order.put(&mut lines, |line| (*line.at, *line.last, line.comments));
        let rows = lines.into_iter().map(|line| {
            let number = line.number;
            row(line, shown == Some(number)).on_click(cx.listener(move |this, _, window, cx| this.choose_number(number, window, cx))).into_any_element()
        }).collect();
        let (making, trouble) = (project.making, shown.and_then(|number| project.trouble.get(&number).cloned()));
        let pull = shown.and_then(|number| project.pulls.get(&number).cloned());
        let list = self.listing(rows, cx);
        let right = if making == Some(Making::Pull) {
            self.new_pull_form(page, cx)
        } else if let Some(pull) = pull {
            self.render_pull(page, &pull, window, cx)
        } else if let Some(problem) = trouble {
            middle(problem)
        } else if shown.is_some() {
            waiting("Reading the pull request…", self.beat)
        } else {
            middle("When agents finish work on a branch of its own, you can make a pull request from it in the room. It shows here with its checks and its changes.")
        };
        div().flex().flex_1().min_h_0().child(list).child(right)
    }

    fn render_pull(&mut self, page: &Rc<Page>, pull: &Rc<Pull>, _: &Window, cx: &mut Context<Self>) -> Div {
        let Some(overview) = page.overview.clone() else { return div() };
        let (number, open) = (pull.line.number, pull.line.open);
        let worker = page.rooms.iter().find(|worker| worker.pull == Some(number)).cloned();
        let state = if pull.line.merged { signed_chip(glyph::GIT_MERGE, "Merged", VIOLET) } else if !open { chip("Closed", RED) } else if pull.line.draft { chip("Draft", GREY) } else { signed_chip(glyph::GIT_PULL_REQUEST, "Open", GREEN) };
        let url = pull.url.clone();
        let code = |text: &str| div().min_w_0().truncate().font_family(mono(cx)).font_weight(CODE).text_size(SMALL).text_color(c(MUTED)).child(text.to_owned());
        let busy = self.sending(&format!("closePull{number}")) || self.sending(&format!("reopenPull{number}"));
        let close = quiet("close-pull", if busy { "One moment…" } else if open { "Close" } else { "Open it again" }).on_click(cx.listener(move |this, _, window, cx| {
            let (act, said) = if open { (Act::ClosePull { number }, "Pull request closed. Its branch stays.") } else { (Act::ReopenPull { number }, "Pull request opened again.") };
            this.on_page(act, said, window, cx, |this, _, window, cx| this.read_shown(window, cx));
        }));
        let there = worker.as_ref().is_some_and(|worker| self.place(&worker.room).is_some());
        let ask = small("ask-changes", "Ask for changes", false).min_h(px(28.)).text_size(SMALL).child(icon(glyph::MESSAGE_SQUARE, 14.0, SOFT)).child("Ask for changes").map(|this| if there {
            this.tooltip(tip("Tells the agents that made this what to change")).on_click(cx.listener(|this, _, window, cx| this.ask_changes(window, cx)))
        } else {
            this.opacity(0.45).cursor_default().tooltip(tip("No room in this app made this pull request."))
        });
        let head = div().child(headline(pull.line.title.clone(), Some(number))).child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .mt(px(8.))
                .child(state)
                .child(code(&pull.line.branch))
                .child(aside("into"))
                .child(code(&pull.line.base))
                .child(
                    actions()
                        .child(small_button("pull-on-github", glyph::EXTERNAL_LINK, 15.0, "Open on github.com").on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url))))
                        .when(overview.may_write && !pull.line.merged, |this| this.child(close))
                        .when(open, |this| this.child(ask))
                        .when(open && overview.may_write, |this| this.child(self.merge_button(&page.line.repo, pull, &overview.ways, cx))),
                ),
        );
        let body = if pull.body.trim().is_empty() { aside("Nothing was written about it.").into_any_element() } else {
            let id = format!("pull-{}-{number}", page.line.repo);
            let text = self.answer_text(&id, &pull.body);
            div().max_w(px(COLUMN)).child(answer(SharedString::from(id), typed_lines(&text).into(), 14.5, cx)).into_any_element()
        };
        let asking = self.github.open.as_ref().is_some_and(|project| project.asking);
        let ready = self.ready_card(pull, worker.as_ref());
        let files = self.files_card(pull, cx);
        let said = self.comments(page, number, &pull.said, pull.earlier, cx);
        let changes = self.patches(number, cx);
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(
                div().flex_1().min_h_0().child(div().size_full().overflow_y_scrollbar().id(SharedString::from(format!("read-pull-{}-{number}", page.line.repo))).child(
                    div()
                        .px(px(24.))
                        .pt(px(20.))
                        .pb(px(24.))
                        .child(head)
                        .child(div().mt(px(20.)).child(body))
                        .child(div().flex().flex_wrap().items_start().gap(px(20.)).mt(px(20.)).child(ready.flex_1().min_w(px(290.))).child(files.flex_1().min_w(px(290.))))
                        .children(changes)
                        .children(worker.as_ref().map(|worker| self.worker_card(worker, cx).mt(px(20.))))
                        .when(!said.is_empty(), |this| this.child(div().flex().flex_col().gap(px(24.)).mt(px(24.)).children(said))),
                )),
            )
            .child(if asking { self.asking_box(number, cx) } else { self.reply_box(page, number, &pull.line.by, false, cx) })
    }

    pub(super) fn merge_button(&self, repo: &str, pull: &Pull, ways: &[String], cx: &Context<Self>) -> Stateful<Div> {
        let number = pull.line.number;
        let label = format!("Merge into {}", pull.line.base);
        let sending = self.sending(&format!("merge{number}"));
        let look = button("merge", label.clone(), true).min_h(px(28.)).child(icon(glyph::GIT_MERGE, 14.0, ON_ACCENT)).child(if sending { "Merging…".to_owned() } else { label });
        let (true, Some(way)) = (may_merge(pull) && !sending, ways.first().cloned()) else { return look.opacity(0.45).cursor_default().tooltip(tip(why_not(pull, sending))) };
        let (repo, head, words) = (repo.to_owned(), pull.head.clone(), merge_words(pull));
        look.on_click(cx.listener(move |this, _, window, cx| this.be_sure(format!("Merge #{number}?"), words.clone(), "Merge", &repo, Act::Merge { number, head: head.clone(), way: way.clone() }, "Merged.", window, cx)))
    }

    /// What speaks for merging it, and what doesn't.
    fn ready_card(&self, pull: &Pull, worker: Option<&Worker>) -> Div {
        let (title, about, color) = fits(pull);
        let reviews = pull.reviews.iter().map(|review| {
            let (glyph, color, words) = review_words(review);
            check_row(glyph, color, format!("Reviewed by {}", review.by), words.into())
        });
        let checks = pull.parts.iter().filter_map(|Check { name, state }| standing(*state).map(|(glyph, color, words)| check_row(glyph, color, name.clone(), words.into())));
        let tasks = worker.and_then(|worker| self.place(&worker.room)).map(|at| self.rooms[at].tasks()).unwrap_or_default();
        let done = tasks.iter().filter(|task| task.status == TaskStatus::Done).count();
        let none = pull.reviews.is_empty() && pull.parts.iter().all(|check| check.state == Standing::None);
        card()
            .child(card_head().child(div().flex_1().min_w_0().font_weight(FontWeight::MEDIUM).child(title)).child(div().text_size(SMALL).text_color(c(color)).child(about)))
            .children(reviews)
            .children(checks)
            .when(!tasks.is_empty(), |this| {
                let all = done == tasks.len();
                this.child(check_row(if all { glyph::CIRCLE_CHECK } else { glyph::CIRCLE_ALERT }, if all { LIVE } else { ASK }, if all { "The workstream finished its tasks".into() } else { "The workstream still has tasks".into() }, format!("{done}/{}", tasks.len())))
            })
            .children(pull.fixes.iter().filter(|_| pull.line.open || pull.line.merged).map(|issue| {
                let named = format!("#{} {}", issue.number, issue.title);
                if pull.line.merged { check_row(glyph::CIRCLE_CHECK, LIVE, format!("Closed {named}"), String::new()) } else { check_row(glyph::CIRCLE_DOT, MUTED, format!("Closes {named}"), "When merged".into()) }
            }))
            .when(none, |this| this.child(check_row(glyph::CIRCLE_ALERT, FAINT, "No checks and no reviews on GitHub".into(), String::new())))
    }

    fn files_card(&self, pull: &Pull, cx: &Context<Self>) -> Div {
        let number = pull.line.number;
        let open = self.patches_open(number);
        let line = |file: &Changed| {
            card_line()
                .child(icon(glyph::FILE_PEN_LINE, 14.0, MUTED))
                .child(div().id(SharedString::from(format!("file-{}", file.path))).flex_1().min_w_0().truncate().font_family(mono(cx)).font_weight(CODE).text_size(SMALL).tooltip(tip(file.path.clone())).child(file.path.clone()))
                .child(counts(file.added, file.removed))
        };
        let more = pull.count.saturating_sub(pull.files.len() as u64);
        card()
            .child(
                card_head()
                    .pr(px(6.))
                    .child(div().flex_1().min_w_0().font_weight(FontWeight::MEDIUM).child(plural(pull.count, "changed file", "changed files")))
                    .child(counts(pull.added, pull.removed))
                    .child(quiet("show-patches", if open { "Hide changes" } else { "Show changes" }).on_click(cx.listener(move |this, _, window, cx| this.show_patches(number, window, cx)))),
            )
            .children(pull.files.iter().take(12).map(line))
            .when(more > 0 || pull.files.len() > 12, |this| this.child(card_line().child(aside(format!("and {} more", more + pull.files.len().saturating_sub(12) as u64)))))
    }

    fn patches_open(&self, number: u64) -> bool {
        self.flipped(&patches_key(number))
    }

    fn show_patches(&mut self, number: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.turn(patches_key(number));
        cx.notify();
        self.read_patches(number, window, cx);
    }

    /// Reads the changed lines, when they show and aren't here yet.
    pub(super) fn read_patches(&mut self, number: u64, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.patches_open(number);
        let Some(project) = self.github.open.as_mut().filter(|project| open && !project.patches.contains_key(&number)) else { return };
        if !project.reading.insert(number) {
            return;
        }
        project.unread.remove(&number);
        let repo = project.repo.clone();
        let of = repo.clone();
        self.with_hub(window, cx, move |hub| hub.changes(&repo, number), move |this, found, _, cx| {
            let Some(project) = this.github.open.as_mut().filter(|project| project.repo == of) else { return };
            project.reading.remove(&number);
            match found {
                Ok(found) => {
                    let ready = found.into_iter().map(|patch| {
                        let lines = patch.patch.lines().map(|line| SharedString::from(line.replace('\t', "    "))).collect();
                        (patch, Rc::new(lines))
                    });
                    project.patches.insert(number, Rc::new(ready.collect()));
                }
                Err(problem) => drop(project.unread.insert(number, problem.to_string())),
            }
            cx.notify();
        });
        self.start_clock(window, cx);
    }

    /// The changed lines of each file.
    fn patches(&self, number: u64, cx: &Context<Self>) -> Vec<AnyElement> {
        let Some(project) = self.github.open.as_ref().filter(|_| self.patches_open(number)) else { return vec![] };
        if let Some(problem) = project.unread.get(&number) {
            let again = quiet("read-again", "Try again").on_click(cx.listener(move |this, _, window, cx| {
                this.read_patches(number, window, cx);
                cx.notify();
            }));
            return vec![card().mt(px(20.)).child(card_head().pr(px(6.)).child(icon(glyph::CIRCLE_ALERT, 14.0, ASK)).child(div().flex_1().min_w_0().child(problem.clone())).child(again)).into_any_element()];
        }
        let Some(patches) = project.patches.get(&number) else { return vec![at_work("Reading the changes…", self.beat).mt(px(20.)).into_any_element()] };
        patches
            .iter()
            .enumerate()
            .map(|(at, (patch, lines))| {
                card()
                    .mt(px(12.))
                    .child(card_head().child(icon(glyph::FILE_PEN_LINE, 14.0, MUTED)).child(div().flex_1().min_w_0().truncate().text_size(SMALL).child(patch.path.clone())).child(aside(match patch.status.as_str() {
                        "added" => "New file",
                        "removed" => "Deleted",
                        "renamed" => "Renamed",
                        _ => "",
                    })).child(counts(patch.added, patch.removed)))
                    .child(div().border_t_1().border_color(c(LINE)).child(if lines.is_empty() { aside("GitHub shows no lines for this file. It may be a picture, or too large.").p(px(12.)).into_any_element() } else { diff_lines(format!("patch-{number}-{at}"), lines.clone(), 420.0, cx).into_any_element() }))
                    .when(patch.cut, |this| this.child(card_line().child(aside("The rest is on github.com."))))
                    .into_any_element()
            })
            .collect()
    }

    // --- Asking for changes

    fn ask_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.keep_typed(window, cx);
        let Some(project) = &mut self.github.open else { return };
        project.asking = true;
        let field = project.fields.reply.clone();
        self.fill_reply(window, cx);
        field.update(cx, |state, cx| state.focus(window, cx));
        cx.notify();
    }

    fn asking_box(&self, number: u64, cx: &Context<Self>) -> Div {
        let Some(project) = &self.github.open else { return div() };
        let ready = !project.fields.reply.read(cx).value().trim().is_empty() && !self.sending(&format!("wanted{number}"));
        div().flex_none().px(px(24.)).pb(px(16.)).child(
            div()
                .border_1()
                .border_color(c(EDGE_STRONG))
                .rounded(R_SHEET)
                .bg(c(CARD))
                .px(px(12.))
                .pt(px(12.))
                .pb(px(8.))
                .child(aside("What should the agents change?").mb(px(6.)))
                .child(div().mx(px(-8.)).child(gpui_kit::component::input::Textarea::new(&project.fields.reply).appearance(false).bordered(false).p_0().aria_label("What to change").text_size(BASE).line_height(px(20.))))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .mt(px(8.))
                        .child(aside("This goes to the agents here, not to GitHub.").flex_1())
                        .child(quiet("dont-ask", "Cancel").on_click(cx.listener(|this, _, window, cx| {
                            this.keep_typed(window, cx);
                            if let Some(project) = &mut this.github.open {
                                project.asking = false;
                            }
                            this.fill_reply(window, cx);
                            cx.notify();
                        })))
                        .child(small("send-changes", "Send to the agents", true).min_h(px(28.)).text_size(SMALL).when(!ready, |this| this.opacity(0.45)).child("Send to the agents").on_click(cx.listener(move |this, _, window, cx| this.send_changes(number, window, cx)))),
                ),
        )
    }

    /// Tells the agents in the room what the user wants changed in their pull request.
    fn send_changes(&mut self, number: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = &self.github.open else { return };
        let (repo, text) = (project.repo.clone(), project.fields.reply.read(cx).value().trim().to_owned());
        let Some(room) = project.page.as_ref().and_then(|page| page.rooms.iter().find(|worker| worker.pull == Some(number))).map(|worker| worker.room.clone()) else { return };
        // A second click sends nothing more.
        let name = format!("wanted{number}");
        if text.is_empty() || !self.github.sending.insert(name.clone()) {
            return;
        }
        let of = repo.clone();
        self.with_hub(window, cx, move |hub| hub.wanted(&repo, number, &text), move |this, words, window, cx| {
            this.github.sending.remove(&name);
            match words {
                Ok(words) => {
                    if let Some(project) = this.github.open.as_mut().filter(|project| project.repo == of) {
                        project.asking = false;
                        this.fill_reply(window, cx);
                    }
                    this.github.written.remove(&reply_place(&of, number, true));
                    this.typed(cx);
                    this.open_worker(&room, window, cx);
                    this.send_to(&room, words, window, cx);
                }
                Err(problem) => this.tell(problem.to_string(), cx),
            }
            cx.notify();
        });
        cx.notify();
    }

    // --- A new one

    fn new_pull_form(&self, page: &Rc<Page>, cx: &Context<Self>) -> Div {
        let (Some(project), Some(overview)) = (&self.github.open, page.overview.clone()) else { return div() };
        let ready = !project.fields.title.read(cx).value().trim().is_empty() && !project.from.is_empty();
        let sending = self.sending("newPull");
        let pick = |id: &'static str, now: &str, from: bool| {
            let (now, branches) = (now.to_owned(), overview.branches.clone());
            let base = project.into.clone();
            self.menu(Menu::GitHub(id), Anchor::TopLeft, picker(id, if now.is_empty() { "Choose a branch".to_owned() } else { now.clone() }), move |_, _, cx| {
                sheet(300.).children(branches.iter().enumerate().filter(|(_, name)| !from || **name != base).map(|(at, name)| {
                    let one = name.clone();
                    Item::new((id, at), name.clone()).glyph(glyph::GIT_BRANCH).chosen(*name == now).on(cx, move |this, _, cx| {
                        if let Some(project) = &mut this.github.open {
                            if from { project.from = one.clone() } else { project.into = one.clone() }
                        }
                        cx.notify();
                    })
                })).into_any_element()
            }, cx)
        };
        let make = button("make-pull", "Make pull request", true).min_h(px(28.)).when(!ready || sending, |this| this.opacity(0.45)).child(if sending { "Making it…" } else { "Make pull request" });
        self.form("New pull request", cx)
            .child(div().flex().flex_wrap().items_center().gap(px(8.)).mt(px(12.)).child(aside("From")).child(pick("from", &project.from, true)).child(aside("into")).child(pick("into", &project.into, false)).child(div().flex_1()).child(quiet("drop-form", "Cancel").on_click(cx.listener(|this, _, window, cx| this.drop_form(window, cx)))).child(make.on_click(cx.listener(|this, _, window, cx| this.make_pull(window, cx)))))
            .child(aside("The branch has to be on GitHub already. Work that agents did in a room here is easier from that room: its GitHub panel sends the branch too.").mt(px(12.)))
    }

    fn make_pull(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = &self.github.open else { return };
        let new = NewPull {
            title: project.fields.title.read(cx).value().trim().to_owned(),
            text: project.fields.text.read(cx).value().trim().to_owned(),
            branch: project.from.clone(),
            base: project.into.clone(),
            room: None,
            draft: false,
        };
        if new.title.is_empty() || new.branch.is_empty() {
            return;
        }
        let repo = project.repo.clone();
        self.on_page(Act::NewPull(new), "Pull request made.", window, cx, move |this, made, window, cx| this.show_made(&repo, Making::Pull, made, window, cx));
    }
}

fn patches_key(number: u64) -> String {
    format!("patches:{number}")
}

/// How many lines came and went.
pub(super) fn counts(added: u64, removed: u64) -> Div {
    div().flex().flex_none().gap(px(8.)).text_size(SMALL).child(div().text_color(c(LIVE)).child(format!("+{added}"))).child(div().text_color(c(BAD)).child(format!("−{removed}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_room_engine::github::Named;
    use std::prelude::v1::test;

    #[test]
    fn offers_merging_only_when_it_can_go_in() {
        let mut pull = Pull { line: PullLine { open: true, title: "Fix it".into(), base: "main".into(), ..Default::default() }, fit: Fit::Clean, fixes: vec![Named { number: 63, title: "x".into() }], ..Default::default() };
        assert!(may_merge(&pull));
        assert_eq!(merge_words(&pull), "“Fix it” goes into main for everyone. It also closes #63. This can’t be taken back with a button.");
        pull.line.checks = Standing::Failed;
        assert!(merge_words(&pull).contains("A check on GitHub failed."));
        for change in [|pull: &mut Pull| pull.line.draft = true, |pull: &mut Pull| pull.fit = Fit::Conflicts, |pull: &mut Pull| pull.line.open = false] {
            let mut other = pull.clone();
            change(&mut other);
            assert!(!may_merge(&other));
        }
    }
}
