//! Issues: reading, answering, labels, closing, and giving one to the agents.

use super::*;
use crate::format::moment;
use crate::icons::mark;
use crate::menu::{Item, Menu, sheet, title, words};
use crate::text::answer;
use crate::window::{small_button, tip};
use agent_room_core::catalog::short_label;
use agent_room_engine::github::{Comment, Draft, Reason, Worker};
use gpui_kit::component::input::Textarea;

fn row(line: &IssueLine, on: bool) -> Stateful<Div> {
    let (glyph, color) = match (line.open, line.reason.as_deref()) {
        (true, _) => (glyph::CIRCLE_DOT, LIVE),
        (false, Some("not_planned" | "duplicate")) => (glyph::CIRCLE_SLASH, FAINT),
        _ => (glyph::CIRCLE_CHECK, FAINT),
    };
    entry(("issue", line.number as usize), format!("Issue {}: {}", line.number, line.title).into(), on)
        .child(sign(glyph, color))
        .child(entry_words(line.title.clone(), format!("#{} by {}, {}", line.number, line.by, when(*line.at)), on))
        .when(!line.labels.is_empty(), |this| this.child(div().flex().flex_none().gap(px(2.)).pt(px(8.)).children(line.labels.iter().take(4).map(|label| div().size(px(7.)).rounded_full().bg(c(hue(label)))))))
        .when(line.comments > 0, |this| this.child(div().flex().flex_none().items_center().gap(px(4.)).h(px(21.)).text_size(SMALL).text_color(c(FAINT)).child(icon(glyph::MESSAGE_SQUARE, 14.0, FAINT)).child(line.comments.to_string())))
}

impl RoomWindow {
    pub(super) fn render_issues(&mut self, page: &Rc<Page>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let Some(project) = &self.github.open else { return div() };
        if project.sorting {
            return self.render_sorting(page, window, cx);
        }
        let shown = project.issue.filter(|_| project.making.is_none());
        let known = page.overview.as_ref().map(|overview| overview.issues.as_slice()).unwrap_or_default();
        let mut lines: Vec<&IssueLine> = match &project.found {
            Some(Found::Issues(found)) => found.iter().collect(),
            _ if project.which == Which::Open => known.iter().filter(|line| project.has(&line.title, &line.by, line.number, cx)).collect(),
            _ => vec![],
        };
        project.order.put(&mut lines, |line| (*line.at, *line.last, line.comments));
        let rows = lines.into_iter().map(|line| {
            let number = line.number;
            row(line, shown == Some(number)).on_click(cx.listener(move |this, _, window, cx| this.choose_number(number, window, cx))).into_any_element()
        }).collect();
        let (making, trouble) = (project.making, shown.and_then(|number| project.trouble.get(&number).cloned()));
        let issue = shown.and_then(|number| project.issues.get(&number).cloned());
        let list = self.listing(rows, cx);
        let right = if making == Some(Making::Issue) {
            self.new_issue_form(page, cx)
        } else if let Some(issue) = issue {
            self.render_issue(page, &issue, cx)
        } else if let Some(problem) = trouble {
            middle(problem)
        } else if shown.is_some() {
            waiting("Reading the issue…", self.beat)
        } else {
            middle("Choose an issue on the left.")
        };
        div().flex().flex_1().min_h_0().child(list).child(right)
    }

    fn render_issue(&mut self, page: &Rc<Page>, issue: &Rc<Issue>, cx: &mut Context<Self>) -> Div {
        let (number, open) = (issue.line.number, issue.line.open);
        let may = page.overview.as_ref().is_some_and(|overview| overview.may_write);
        let worker = page.rooms.iter().find(|worker| worker.issue == Some(number)).cloned();
        let state = if open { signed_chip(glyph::CIRCLE_DOT, "Open", GREEN) } else { chip(match issue.line.reason.as_deref() { Some("not_planned") => "Closed, not planned", Some("duplicate") => "Closed, duplicate", _ => "Closed" }, VIOLET) };
        let url = issue.url.clone();
        let labels = issue.line.labels.clone();
        let busy = self.sending(&format!("close{number}")) || self.sending(&format!("reopen{number}"));
        let close = if busy { quiet("closing", "One moment…").into_any_element() } else if open {
            self.menu(Menu::GitHub("close"), Anchor::TopRight, quiet("close-issue", "Close issue"), move |_, _, cx| {
                let choice = |id: &'static str, label: &'static str, about: &'static str, reason: Reason| Item::new(id, label).detail(about).on(cx, move |this, window, cx| this.on_page(Act::Close { number, reason }, "Issue closed.", window, cx, |this, _, window, cx| this.read_shown(window, cx)));
                sheet(270.)
                    .child(title("Everyone can see this on GitHub"))
                    .child(choice("solved", "Close as solved", "The problem is gone or the wish is done", Reason::Completed))
                    .child(choice("not-planned", "Close as not planned", "It won’t be done, or it can’t be repeated", Reason::NotPlanned))
                    .into_any_element()
            }, cx).into_any_element()
        } else {
            quiet("reopen-issue", "Open it again").on_click(cx.listener(move |this, _, window, cx| this.on_page(Act::Reopen { number }, "Issue opened again.", window, cx, |this, _, window, cx| this.read_shown(window, cx)))).into_any_element()
        };
        let give = match &worker {
            Some(worker) => {
                let room = worker.room.clone();
                button("open-worker", "Open the workstream", true).min_h(px(28.)).child(icon(glyph::WORKFLOW, 14.0, ON_ACCENT)).child(if worker.workstream { "Open the workstream" } else { "Open the room" }).on_click(cx.listener(move |this, _, window, cx| this.open_worker(&room, window, cx)))
            }
            None => button("give-to-agents", "Give it to agents", true).min_h(px(28.)).tooltip(tip("Agents solve it on a branch of its own. You look over the form first.")).child(icon(glyph::WORKFLOW, 14.0, ON_ACCENT)).child("Give it to agents").on_click(cx.listener(move |this, _, window, cx| this.give_to_agents(number, window, cx))),
        };
        let head = div()
            .child(headline(issue.line.title.clone(), Some(number)))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .mt(px(8.))
                    .child(state)
                    .children(labels.iter().map(label_chip))
                    .when(may, |this| this.child(self.label_menu(page, labels.clone(), Some(number), cx)))
                    .child(
                        actions()
                            .child(small_button("issue-on-github", glyph::EXTERNAL_LINK, 15.0, "Open on github.com").on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url))))
                            .when(may, |this| this.child(close))
                            .when(open || worker.is_some(), |this| this.child(give)),
                    ),
            );
        let mut said = vec![self.written(format!("issue-{}-{number}", page.line.repo), &issue.line.by, *issue.line.at, &issue.body, cx)];
        said.extend(self.comments(page, number, &issue.said, issue.earlier, cx));
        let draft = self.draft_card(page, number, cx);
        let failed = page.failed.get(&format!("reply-{number}")).cloned();
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(
                div().flex_1().min_h_0().child(div().size_full().overflow_y_scrollbar().id(SharedString::from(format!("read-{}-{number}", page.line.repo))).child(
                    div().px(px(24.)).pt(px(20.)).pb(px(24.)).child(head).child(div().flex().flex_col().gap(px(24.)).mt(px(24.)).children(said).children(draft)),
                )),
            )
            .children(failed.map(|problem| div().px(px(24.)).pb(px(8.)).text_size(BASE).line_height(px(19.)).text_color(c(ASKS)).child(problem)))
            .child(self.reply_box(page, number, &issue.line.by, true, cx))
    }

    /// Something a person wrote on GitHub.
    pub(super) fn written(&mut self, id: String, by: &str, at: f64, text: &str, cx: &mut Context<Self>) -> AnyElement {
        let body = if text.trim().is_empty() { aside("Nothing more was written.").into_any_element() } else {
            let text = self.answer_text(&id, text);
            div().max_w(px(COLUMN)).child(answer(SharedString::from(id), typed_lines(&text).into(), 14.5, cx)).into_any_element()
        };
        div()
            .flex()
            .items_start()
            .gap(px(12.))
            .child(face(by))
            .child(div().flex_1().min_w_0().child(div().flex().items_baseline().gap(px(8.)).min_h(px(24.)).child(div().font_weight(FontWeight::MEDIUM).child(by.to_owned())).child(aside(moment(at)))).child(div().mt(px(2.)).child(body)))
            .into_any_element()
    }

    pub(super) fn comments(&mut self, page: &Rc<Page>, number: u64, said: &[Comment], earlier: u64, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        if earlier > 0 {
            rows.push(aside(format!("{} earlier. They are on github.com.", plural(earlier, "comment is", "comments are"))).pl(px(40.)).into_any_element());
        }
        for (at, comment) in said.iter().enumerate() {
            rows.push(self.written(format!("said-{}-{number}-{at}", page.line.repo), &comment.by, *comment.at, &comment.body, cx));
        }
        rows
    }

    /// A reply that waits: an agent wrote it, or the user on the phone.
    fn draft_card(&mut self, page: &Rc<Page>, number: u64, cx: &mut Context<Self>) -> Option<AnyElement> {
        let job = format!("reply-{number}");
        let writer = page.writers.first().map_or("The agent", short_label);
        if page.jobs.contains(&job) {
            return Some(div().flex().gap(px(12.)).child(div().w(px(28.))).child(div().flex_1().child(at_work(format!("{writer} reads the issue and writes a reply…"), self.beat).child(div().absolute().right(px(6.)).top(px(5.)).child(quiet("stop-reply", "Stop").on_click(cx.listener(move |this, _, window, cx| this.on_page(Act::Stop { job: job.clone() }, "", window, cx, |_, _, _, _| {}))))).relative())).into_any_element());
        }
        let Draft { text, by } = page.replies.get(&number)?.clone();
        let key = format!("draft-{}-{number}", page.line.repo);
        let shown = self.answer_text(&key, &text);
        let sending = self.sending(&format!("comment{number}"));
        let tile = div().size(px(28.)).flex_none().flex().items_center().justify_center().rounded(R_PART).bg(c(HOVER)).child(by.as_ref().map_or_else(|| icon(glyph::PENCIL, 14.0, SOFT), |by| mark(by, 16.0)));
        let post = text.clone();
        Some(
            div()
                .flex()
                .items_start()
                .gap(px(12.))
                .child(tile)
                .child(
                    card()
                        .flex_1()
                        .min_w_0()
                        .child(
                            card_head()
                                .pr(px(6.))
                                .child(div().font_weight(FontWeight::MEDIUM).child(by.as_ref().map_or_else(|| "Your reply".to_owned(), |by| format!("{} wrote a reply for you", short_label(by)))))
                                .child(aside("Not sent"))
                                .child(div().flex_1())
                                .child(quiet("drop-reply", "Discard").on_click(cx.listener(move |this, _, window, cx| this.on_page(Act::DropReply { number }, "", window, cx, |_, _, _, _| {}))))
                                .child(quiet("edit-reply", "Edit").on_click(cx.listener(move |this, _, window, cx| this.edit_draft(number, text.clone(), window, cx))))
                                .child(small("post-reply", "Post reply", true).min_h(px(28.)).text_size(SMALL).when(sending, |this| this.opacity(0.5)).child(if sending { "Posting…" } else { "Post reply" }).on_click(cx.listener(move |this, _, window, cx| this.post_reply(number, post.clone(), window, cx)))),
                        )
                        .child(div().px(px(12.)).py(px(12.)).border_t_1().border_color(c(LINE)).child(answer(SharedString::from(key), typed_lines(&shown).into(), 14.5, cx))),
                )
                .into_any_element(),
        )
    }

    /// The draft goes into the box, where the user can change it.
    fn edit_draft(&mut self, number: u64, draft: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = &self.github.open else { return };
        project.fields.reply.update(cx, |state, cx| {
            let typed = state.value().trim().to_owned();
            state.set_value(if typed.is_empty() { draft } else { format!("{typed}\n\n{draft}") }, window, cx);
            state.focus(window, cx);
        });
        self.typed(cx);
        self.on_page(Act::DropReply { number }, "", window, cx, |_, _, _, _| {});
    }

    fn post_reply(&mut self, number: u64, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.on_page(Act::Comment { number, text }, "Reply posted.", window, cx, |this, _, window, cx| this.read_shown(window, cx));
    }

    fn post_typed(&mut self, number: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = &self.github.open else { return };
        let (text, repo) = (project.fields.reply.read(cx).value().trim().to_owned(), project.repo.clone());
        if text.is_empty() {
            return;
        }
        let sent = text.clone();
        self.on_page(Act::Comment { number, text }, "Reply posted.", window, cx, move |this, _, window, cx| {
            this.github.written.remove(&reply_place(&repo, number, false));
            // The user may be somewhere else, or may write the next one already.
            if let Some(project) = this.github.open.as_ref().filter(|project| project.repo == repo && project.number() == Some(number)) {
                project.fields.reply.update(cx, |state, cx| if state.value().trim() == sent { state.set_value("", window, cx) });
            }
            this.typed(cx);
            this.read_shown(window, cx);
        });
    }

    /// Where the user writes. What is typed can also tell an agent what to write.
    pub(super) fn reply_box(&self, page: &Rc<Page>, number: u64, to: &str, helped: bool, cx: &Context<Self>) -> Div {
        let Some(project) = &self.github.open else { return div() };
        let ready = !project.fields.reply.read(cx).value().trim().is_empty();
        let sending = self.sending(&format!("comment{number}"));
        let write = |trigger: Stateful<Div>| -> AnyElement {
            let start = move |this: &mut Self, agent: Option<agent_room_core::model::ProviderId>, window: &mut Window, cx: &mut Context<Self>| {
                let hint = this.github.open.as_ref().map(|project| project.fields.reply.read(cx).value().trim().to_owned()).unwrap_or_default();
                this.on_page(Act::Write { number, hint, agent }, "", window, cx, |_, _, _, _| {});
            };
            if page.writers.len() < 2 {
                return trigger.on_click(cx.listener(move |this, _, window, cx| start(this, None, window, cx))).into_any_element();
            }
            let writers = page.writers.clone();
            self.menu(Menu::GitHub("write"), Anchor::BottomLeft, trigger, move |_, _, cx| {
                sheet(290.)
                    .child(title("Who writes it?"))
                    .children(writers.iter().map(|id| {
                        let agent = id.clone();
                        Item::new(SharedString::from(format!("writer-{id}")), short_label(id).to_owned()).icon(mark(id, 16.0)).on(cx, move |this, window, cx| start(this, Some(agent.clone()), window, cx))
                    }))
                    .child(words("Write a few words first to say what the reply should tell. Nothing is posted."))
                    .into_any_element()
            }, cx).into_any_element()
        };
        let trigger = quiet_with("agent-writes", glyph::SPARKLES, "Let an agent write it").tooltip(tip("It reads the issue and writes a reply for you to look over. Your words in the box tell it what to say."));
        let post = pressable("post", "Post reply").size(px(28.)).flex_none().flex().items_center().justify_center().rounded_full().tooltip(tip("Post reply"));
        div().flex_none().px(px(24.)).pb(px(16.)).child(
            div()
                .border_1()
                .border_color(c(EDGE_STRONG))
                .rounded(R_SHEET)
                .bg(c(RAISED))
                .shadow(glow(false))
                .px(px(12.))
                .pt(px(12.))
                .pb(px(8.))
                .child(div().mx(px(-8.)).child(Textarea::new(&project.fields.reply).appearance(false).bordered(false).p_0().aria_label(format!("Reply to {to}")).text_size(BASE).line_height(px(20.))))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .mt(px(8.))
                        .when(helped, |this| this.child(div().ml(px(-8.)).child(write(trigger))))
                        .child(div().flex_1())
                        .child(aside(if self.fits.main < 700.0 { "Posts as you" } else { "Posts as you on GitHub" }).min_w_0().truncate())
                        .child(if sending {
                            post.child(spinner(16.0, self.beat))
                        } else if ready {
                            post.bg(c(ACCENT)).child(icon(glyph::ARROW_UP, 16.0, ON_ACCENT)).on_click(cx.listener(move |this, _, window, cx| this.post_typed(number, window, cx)))
                        } else {
                            post.bg(c(HOVER)).cursor_default().child(icon(glyph::ARROW_UP, 16.0, MUTED))
                        }),
                ),
        )
    }

    /// The project's labels, to set or take off. Without a number they are for the issue that is being written.
    fn label_menu(&self, page: &Rc<Page>, now: Vec<Label>, number: Option<u64>, cx: &Context<Self>) -> impl IntoElement + use<> {
        let all = page.overview.as_ref().map(|overview| overview.labels.clone()).unwrap_or_default();
        let sending = number.is_some_and(|number| self.sending(&format!("label{number}")));
        let trigger = pressable("labels", "Labels").flex().items_center().gap(px(4.)).h(px(22.)).px(px(8.)).border_1().border_dashed().border_color(c(EDGE_STRONG)).rounded(R_SIGN).text_size(SMALL).text_color(c(MUTED)).cursor_pointer().hover(|s| s.text_color(c(TEXT))).map(|this| if sending { this.child(spinner(11.0, self.beat)) } else { this.child(icon(glyph::PLUS, 12.0, MUTED)) }).child("Label");
        self.menu(Menu::GitHub("labels"), Anchor::TopLeft, trigger, move |_, _, cx| {
            let empty = all.is_empty();
            sheet(250.)
                .children(all.iter().enumerate().map(|(at, label)| {
                    let on = now.iter().any(|one| one.name == label.name);
                    let mut names: Vec<String> = now.iter().map(|one| one.name.clone()).filter(|name| *name != label.name).collect();
                    if !on {
                        names.push(label.name.clone());
                    }
                    Item::new(("label", at), label.name.clone()).icon(div().size(px(9.)).rounded_full().bg(c(hue(label)))).chosen(on).on(cx, move |this, window, cx| {
                        let names = names.clone();
                        match number {
                            Some(number) => {
                                let set = names.clone();
                                this.on_page(Act::Label { number, labels: names }, "", window, cx, move |this, _, window, cx| {
                                    this.labels_set(number, &set);
                                    this.read_shown(window, cx);
                                });
                            }
                            None => if let Some(project) = &mut this.github.open { project.labels = names },
                        }
                    })
                }))
                .when(empty, |this| this.child(words("This project has no labels.")))
                .into_any_element()
        }, cx)
    }

    /// The next change of the labels starts from these, before GitHub was asked again.
    fn labels_set(&mut self, number: u64, names: &[String]) {
        let Some(project) = &mut self.github.open else { return };
        let all = project.page.as_ref().and_then(|page| page.overview.as_ref()).map(|overview| overview.labels.clone()).unwrap_or_default();
        if let Some(issue) = project.issues.get_mut(&number) {
            Rc::make_mut(issue).line.labels = all.into_iter().filter(|label| names.contains(&label.name)).collect();
        }
    }

    fn new_issue_form(&self, page: &Rc<Page>, cx: &Context<Self>) -> Div {
        let Some(project) = &self.github.open else { return div() };
        let ready = !project.fields.title.read(cx).value().trim().is_empty();
        let sending = self.sending("newIssue");
        let chosen: Vec<Label> = page.overview.iter().flat_map(|overview| &overview.labels).filter(|label| project.labels.contains(&label.name)).cloned().collect();
        let post = button("post-issue", "Post issue", true).min_h(px(28.)).when(!ready || sending, |this| this.opacity(0.45)).child(if sending { "Posting…" } else { "Post issue" });
        self.form("New issue", cx)
            .child(div().flex().items_center().gap(px(8.)).mt(px(12.)).children(chosen.iter().map(label_chip)).child(self.label_menu(page, chosen.clone(), None, cx)).child(div().flex_1()).child(aside("Posts as you on GitHub")).child(quiet("drop-form", "Cancel").on_click(cx.listener(|this, _, window, cx| this.drop_form(window, cx)))).child(post.on_click(cx.listener(|this, _, window, cx| this.post_issue(window, cx)))))
    }

    /// A title and a text, for something new.
    pub(super) fn form(&self, heading: &str, _: &Context<Self>) -> Div {
        let Some(project) = &self.github.open else { return div() };
        div()
            .flex_1()
            .min_w_0()
            .px(px(24.))
            .pt(px(20.))
            .child(headline(heading.to_owned(), None))
            .child(div().mt(px(16.)).child(well(Input::new(&project.fields.title).aria_label("Title"))))
            .child(div().mt(px(8.)).border_1().border_color(c(EDGE_STRONG)).rounded(R_PART).bg(c(WELL)).child(Textarea::new(&project.fields.text).appearance(false).bordered(false).aria_label("Text").text_size(BASE).line_height(px(20.))))
    }

    pub(super) fn drop_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // What is written stays for the next time.
        self.keep_typed(window, cx);
        if let Some(project) = &mut self.github.open {
            project.making = None;
        }
        self.fill_reply(window, cx);
        self.pick_first(window, cx);
        cx.notify();
    }

    fn post_issue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = &self.github.open else { return };
        let (title, text) = (project.fields.title.read(cx).value().trim().to_owned(), project.fields.text.read(cx).value().trim().to_owned());
        if title.is_empty() {
            return;
        }
        let (labels, repo) = (project.labels.clone(), project.repo.clone());
        self.on_page(Act::NewIssue { title, text, labels }, "Issue posted.", window, cx, move |this, made, window, cx| this.show_made(&repo, Making::Issue, made, window, cx));
    }

    /// Shows what was just made on GitHub.
    pub(super) fn show_made(&mut self, repo: &str, what: Making, made: Value, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(place) = form_place(repo, what) {
            self.github.written.remove(&place);
            self.typed(cx);
        }
        // The user may be somewhere else by now.
        let Some(project) = self.github.open.as_mut().filter(|project| project.repo == repo && project.making == Some(what)) else { return };
        project.making = None;
        self.fill_reply(window, cx);
        if let Some(number) = made["number"].as_u64() {
            self.choose_number(number, window, cx);
        }
    }

    // --- Agents

    /// Opens the form of a new workstream, filled in for an issue.
    fn give_to_agents(&mut self, number: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(repo) = self.github.open.as_ref().map(|project| project.repo.clone()) else { return };
        self.with_hub(window, cx, move |hub| hub.brief(&repo, number), |this, brief, window, cx| match brief {
            Ok(brief) => this.new_stream_for(brief, window, cx),
            Err(problem) => this.tell(problem.to_string(), cx),
        });
    }

    pub(super) fn open_worker(&mut self, room: &str, window: &mut Window, cx: &mut Context<Self>) {
        match self.place(room) {
            Some(at) => {
                self.show(at, window, cx);
                if window.viewport_size().width > px(1240.) {
                    self.open_beside(window, cx);
                }
            }
            None => self.tell("That room is no longer open. Look for it in the archive beside Rooms.".into(), cx),
        }
    }

    /// The room that works on something, as a card that opens it.
    pub(super) fn worker_card(&self, worker: &Worker, cx: &Context<Self>) -> Div {
        let room = worker.room.clone();
        card().child(
            card_head()
                .pr(px(6.))
                .child(icon(if worker.workstream { glyph::WORKFLOW } else { glyph::MESSAGE_SQUARE }, 14.0, MUTED))
                .child(div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(worker.name.clone()))
                .child(aside(if worker.workstream { "The workstream that made this. The agents can go on there." } else { "The room that made this. The agents can go on there." }).flex_1().min_w_0().truncate())
                .child(quiet("open-room", if worker.workstream { "Open workstream" } else { "Open room" }).on_click(cx.listener(move |this, _, window, cx| this.open_worker(&room, window, cx)))),
        )
    }
}
