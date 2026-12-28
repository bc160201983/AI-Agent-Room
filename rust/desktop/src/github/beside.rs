//! The GitHub part of a room: the issue it works on, its branch, and its pull request.

use super::pulls::{counts, fits};
use super::*;
use crate::inspector::Panel;
use crate::menu::plain;
use crate::window::{heading, mono, named, small_button, tip};
use agent_room_engine::github::Standing;
use gpui_kit::component::input::Textarea;

/// How many open issues the panel offers at once.
const OFFERED: usize = 12;

impl RoomWindow {
    /// The project on GitHub that the open room belongs to.
    pub fn repo_here(&self) -> Option<String> {
        let (room, repo) = self.github.room.as_ref()?;
        (self.rooms.get(self.open)?.id == *room).then(|| repo.clone())?
    }

    /// The project of the open room, beside its folder in the top bar. It opens the panel, where a room is connected too.
    pub fn connection_mark(&self, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let (_, repo) = self.github.room.as_ref().filter(|(room, _)| *room == self.room().id)?;
        let words = repo.as_ref().map_or_else(|| "Connect this room to GitHub".into(), |repo| format!("{repo} on GitHub"));
        let name = match repo {
            Some(repo) if self.fits.top() >= 900.0 => Some(title_of(repo)),
            None if self.fits.top() >= 1000.0 => Some("Connect to GitHub".into()),
            _ => None,
        };
        Some(
            pressable("header-github", words.clone())
                .group("mark")
                .map(crate::topbar::fact)
                .max_w(relative(0.2))
                .tooltip(tip(words))
                .on_click(cx.listener(|this, _, window, cx| this.open_beside(window, cx)))
                .child(icon(glyph::GITHUB, 14.0, if repo.is_some() { MUTED } else { FAINT }).flex_none().group_hover("mark", |s| s.text_color(c(TEXT))))
                .children(name.map(|name| div().min_w_0().truncate().child(name))),
        )
    }

    /// The same in the side bar, under the room's folder.
    pub fn connection_row(&self, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let (_, repo) = self.github.room.as_ref().filter(|(room, _)| *room == self.room().id)?;
        let words: SharedString = if repo.is_some() { "This room’s project on GitHub" } else { "Connect to GitHub" }.into();
        let name = repo.as_ref().map_or_else(|| words.to_string(), |repo| title_of(repo).to_string());
        let about = repo.clone().map_or_else(|| "See a project’s issues in this room, give one to its agents and make the pull request here".into(), |repo| format!("{repo}. Its issues and pull request open beside the room."));
        Some(
            named(div().id("connection"), &words)
                .role(Role::Button)
                .aria_label(words)
                .tab_index(0).focus_visible(ring)
                .cursor_pointer()
                .flex()
                .items_center()
                .gap(px(8.))
                .w_full()
                .h(px(28.))
                .pl(px(6.))
                .pr(px(8.))
                .rounded(R_PART)
                .text_color(c(SOFT))
                .hover(|s| s.bg(c(TINT)).text_color(c(TEXT)))
                .tooltip(tip(about))
                .on_click(cx.listener(|this, _, window, cx| {
                    if !this.room_shows() {
                        this.show(this.open, window, cx);
                    }
                    this.drawer = false;
                    this.open_beside(window, cx);
                }))
                .child(crate::icons::tile(glyph::GITHUB, GREY, 20.0))
                .child(div().flex_1().min_w_0().truncate().child(name)),
        )
    }

    /// Finds out whether the open room's folder belongs to a project on GitHub. It asks Git on this computer only.
    pub fn look_for_repo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let room = self.room();
        let id = room.id.clone();
        self.with_hub(window, cx, move |hub| Ok(hub.look_again(&room)), move |this, repo, window, cx| {
            let Ok(repo) = repo else { return };
            if this.rooms.get(this.open).is_none_or(|room| room.id != id) {
                return;
            }
            let found = repo.is_some();
            this.github.room = Some((id, repo));
            if found && this.panel == Some(Panel::GitHub) {
                this.read_beside(window, cx);
            }
            cx.notify();
        });
    }

    /// Opens the GitHub panel of the open room.
    pub fn open_beside(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set_panel(Some(Panel::GitHub), cx);
        // The room may just have been opened, and then this is read once its project is known.
        if self.repo_here().is_some() {
            self.read_beside(window, cx);
        }
    }

    /// Asks GitHub for the issue and the pull request of the open room as they are now.
    pub(super) fn read_beside(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.github.looking {
            return;
        }
        self.github.looking = true;
        let id = self.room().id.clone();
        let of = id.clone();
        self.with_hub(window, cx, move |hub| hub.beside(&id), move |this, answer, window, cx| {
            this.github.looking = false;
            match answer {
                Ok(Some(beside)) => this.github.beside = Some((of.clone(), Ok(Rc::new(beside)))),
                Ok(None) => this.github.beside = None,
                Err(problem) => this.github.beside = Some((of.clone(), Err(problem.to_string()))),
            }
            // Another room was opened meanwhile.
            if this.panel == Some(Panel::GitHub) && this.room().id != of && this.repo_here().is_some() {
                this.read_beside(window, cx);
            }
            cx.notify();
        });
        self.start_clock(window, cx);
        cx.notify();
    }

    pub fn github_panel(&mut self, cx: &mut Context<Self>) -> Div {
        let id = self.room().id.clone();
        let looking = || div().flex().items_center().gap(px(8.)).text_color(c(MUTED)).child(spinner(14.0, self.beat)).child("Looking on GitHub…");
        let Some(repo) = self.repo_here() else {
            return if self.github.room.as_ref().is_some_and(|(room, _)| *room == id) { self.connect_panel(cx) } else { looking() };
        };
        let beside = match self.github.beside.as_ref().filter(|(room, _)| *room == id).map(|(_, beside)| beside.clone()) {
            None => return looking(),
            Some(Err(problem)) => return div().child(div().text_size(BASE).line_height(px(20.)).text_color(c(ASKS)).child(problem)).child(div().flex().mt(px(8.)).child(small("beside-again", "Try again", false).child("Try again").on_click(cx.listener(|this, _, window, cx| this.read_beside(window, cx))))),
            Some(Ok(beside)) => beside,
        };
        let by_hand = beside.by_hand;
        if !beside.followed {
            let name = repo.clone();
            return div()
                .child(div().font_weight(FontWeight::MEDIUM).child(repo))
                .child(aside(if by_hand { "You connected this room to this project, which was removed from the app. Add it again to see its issues here." } else { "This room’s folder belongs to this project. Add it to the app to see its issues, pull requests and releases here and on your phone." }).mt(px(4.)))
                .child(div().flex().gap(px(6.)).mt(px(12.)).when(by_hand, |this| this.child(self.disconnect(cx))).child(small("follow-here", "Add the project", false).child("Add the project").on_click(cx.listener(move |this, _, window, cx| {
                    let repo = name.clone();
                    let folder = this.room().workspace_path.clone().filter(|_| !by_hand);
                    this.with_hub(window, cx, move |hub| hub.follow(&repo, folder), |this, added, window, cx| {
                        if let Err(problem) = added {
                            this.tell(problem.to_string(), cx);
                        }
                        this.read_github(window, cx);
                        this.read_beside(window, cx);
                    });
                }))));
        }
        let page = repo.clone();
        let folder = self.has_folder();
        div()
            .flex()
            .flex_col()
            .gap(px(20.))
            .text_size(BASE)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(icon(glyph::GITHUB, 16.0, MUTED))
                    .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(title_of(&repo)))
                    .when(self.github.looking, |this| this.child(spinner(13.0, self.beat)))
                    .when(!self.github.looking, |this| this.child(small_button("beside-refresh", glyph::REFRESH_CW, 14.0, "Look on GitHub again").on_click(cx.listener(|this, _, window, cx| this.read_beside(window, cx)))))
                    .child(quiet("open-page", "Open the page").on_click(cx.listener(move |this, _, window, cx| this.open_project(&page, window, cx)))),
            )
            .when(beside.empty, |this| this.child(self.beside_empty(&beside.repo, beside.begun, cx)))
            .when(!by_hand && !beside.empty, |this| this.child(self.beside_pull(&id, &beside, cx)))
            .child(self.beside_issue(&beside, cx))
            .when(by_hand, |this| {
                this.child(
                    div()
                        .pt(px(12.))
                        .border_t_1()
                        .border_color(c(LINE))
                        .child(aside(if let Some(why) = &beside.silent { format!("No pull request can come from here, because {why}.") } else if folder { "You connected this room yourself. Its folder isn’t a copy of the project, so no pull request can come from here.".into() } else { "You connected this room yourself. It has no folder, so no pull request can come from here.".into() }))
                        .child(div().flex().ml(px(-8.)).mt(px(4.)).child(self.disconnect(cx))),
                )
            })
    }

    /// For a room that belongs to no project yet: the projects in the app, a way to another one, and a new one.
    fn connect_panel(&self, cx: &Context<Self>) -> Div {
        let lines = &self.github.lines;
        let choose = cx.listener(|this: &mut Self, _: &ClickEvent, window, cx| {
            let room = this.room().id.clone();
            this.choose_project(Some(room), window, cx);
        });
        let create = cx.listener(|this: &mut Self, _: &ClickEvent, window, cx| {
            let room = this.room().id.clone();
            this.create_project(Some(room), None, window, cx);
        });
        let part = div()
            .child(div().text_size(READ).font_weight(FontWeight::MEDIUM).child("Connect this room to GitHub"))
            .child(aside("Choose the project this room works on. Its open issues then show here, and you can give one to the agents. Nothing changes on GitHub.").mt(px(2.)).mb(px(12.)))
            .children(lines.iter().enumerate().map(|(at, line)| {
                let repo = line.repo.clone();
                pressable(("connect", at), format!("Connect to {repo}"))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .py(px(8.))
                    .border_t_1()
                    .border_color(c(LINE))
                    .text_color(c(SOFT))
                    .hover(|s| s.text_color(c(TEXT)))
                    .child(icon(glyph::GITHUB, 14.0, MUTED))
                    .child(div().flex_1().min_w_0().truncate().child(repo.clone()))
                    .on_click(cx.listener(move |this, _, window, cx| this.connect_room(Some(repo.clone()), window, cx)))
            }))
            .child(if lines.is_empty() {
                div().flex().child(small("connect-other", "Choose a project", false).child(icon(glyph::GITHUB, 14.0, TEXT)).child("Choose a project").on_click(choose))
            } else {
                div().flex().pt(px(6.)).border_t_1().border_color(c(LINE)).child(quiet("connect-other", "Another project…").ml(px(-8.)).on_click(choose))
            });
        let folder = self.has_folder();
        if let Some(words) = self.sends_here() {
            return part.child(div().mt(px(16.)).flex().items_center().gap(px(8.)).text_color(c(MUTED)).child(spinner(14.0, self.beat)).child(words));
        }
        part.child(
            div()
                .mt(px(16.))
                .child(div().font_weight(FontWeight::MEDIUM).child("Not on GitHub yet?"))
                .child(aside(if folder { "Create a repository for it. You see what goes there first, and choose who can see it." } else { "Create a repository for it, and choose who can see it." }).mt(px(2.)).mb(px(8.)))
                .child(div().flex().child(small("connect-new", "Create a new repository", false).child(icon(glyph::PLUS, 14.0, SOFT)).child("Create a new repository").on_click(create))),
        )
    }

    fn has_folder(&self) -> bool {
        self.room().workspace_path.as_ref().is_some_and(|folder| !folder.is_empty())
    }

    /// For a room whose project on GitHub is still empty, or has only some of the parts it is sent in.
    fn beside_empty(&self, repo: &str, begun: bool, cx: &Context<Self>) -> Div {
        let into = repo.to_owned();
        if let Some(words) = self.sends_here() {
            return div().flex().items_center().gap(px(8.)).text_color(c(MUTED)).child(spinner(14.0, self.beat)).child(words);
        }
        let label = if begun { "Send the rest to GitHub" } else { "Send this folder to GitHub" };
        let why = self.github.unsent.get(&self.room().id).cloned();
        div()
            .children(why.map(|why| div().text_size(SMALL).line_height(px(18.)).text_color(c(ASKS)).mb(px(8.)).child(why)))
            .child(aside(if begun { "Only some parts of this folder are on GitHub." } else { "Nothing from this folder is on GitHub yet." }))
            .child(div().flex().mt(px(8.)).child(small("send-first", label, false).child(label).on_click(cx.listener(move |this, _, window, cx| {
                let room = this.room().id.clone();
                this.create_project(Some(room), Some(into.clone()), window, cx);
            }))))
    }

    fn disconnect(&self, cx: &Context<Self>) -> Stateful<Div> {
        quiet("disconnect-room", "Disconnect this room").tooltip(tip("Nothing changes on GitHub.")).on_click(cx.listener(|this, _, window, cx| this.connect_room(None, window, cx)))
    }

    fn connect_room(&mut self, repo: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.room().id.clone();
        self.with_hub(window, cx, move |hub| hub.connect(&id, repo.as_deref()), |this, done, window, cx| {
            if let Err(problem) = done {
                this.tell(problem.to_string(), cx);
            }
            this.github.beside = None;
            this.look_for_repo(window, cx);
        });
    }

    fn beside_pull(&self, room: &str, beside: &Beside, cx: &Context<Self>) -> Div {
        let part = div().child(heading("Pull request"));
        let branch = beside.branch.clone().unwrap_or_default();
        let code = |text: &str| div().min_w_0().truncate().font_family(mono(cx)).font_weight(CODE).text_size(SMALL).text_color(c(MUTED)).child(text.to_owned());
        let way = div().flex().items_center().gap(px(6.)).mt(px(4.)).child(icon(glyph::GIT_BRANCH, 14.0, FAINT)).child(code(&branch)).child(aside("into")).child(code(&beside.base).flex_none());
        if let Some((_, title, text, new)) = self.github.offer.as_ref().filter(|(of, ..)| of == room) {
            let sending = self.sending("newPull");
            let (repo, new, title_field, text_field) = (beside.repo.clone(), new.clone(), title.clone(), text.clone());
            return part
                .child(way)
                .child(div().mt(px(8.)).child(well(Input::new(title).aria_label("Title of the pull request"))))
                .child(div().mt(px(8.)).border_1().border_color(c(EDGE_STRONG)).rounded(R_PART).bg(c(WELL)).child(Textarea::new(text).appearance(false).bordered(false).aria_label("Text of the pull request").text_size(BASE).line_height(px(19.))))
                .child(aside(match beside.uncommitted {
                    0 => "The branch is sent to GitHub, where everyone who can see the project can read it.".into(),
                    count => format!("{} committed first. Then the branch is sent to GitHub, where everyone who can see the project can read it.", plural(count as u64, "changed file is", "changed files are")),
                }).mt(px(8.)))
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(6.))
                        .mt(px(8.))
                        .child(quiet("drop-offer", "Cancel").on_click(cx.listener(|this, _, _, cx| {
                            this.github.offer = None;
                            cx.notify();
                        })))
                        .child(small("send-offer", "Make pull request", true).min_h(px(28.)).when(sending, |this| this.opacity(0.5)).child(if sending { "Making it…" } else { "Make pull request" }).on_click(cx.listener(move |this, _, window, cx| {
                            let new = agent_room_engine::github::NewPull { title: title_field.read(cx).value().trim().to_owned(), text: text_field.read(cx).value().trim().to_owned(), ..new.clone() };
                            this.on_github(&repo, Act::NewPull(new), "Pull request made.", window, cx, |this, _, window, cx| {
                                this.github.offer = None;
                                this.read_beside(window, cx);
                            });
                        }))),
                );
        }
        let make = beside.can_make.then(|| {
            let room = room.to_owned();
            div().flex().mt(px(8.)).child(small("offer-pull", "Make a pull request", false).min_h(px(28.)).child(icon(glyph::GIT_PULL_REQUEST, 14.0, TEXT)).child("Make a pull request").on_click(cx.listener(move |this, _, window, cx| this.offer_pull(room.clone(), window, cx))))
        });
        let Some(pull) = &beside.pull else {
            return if make.is_some() {
                part.child(way).when(beside.uncommitted > 0, |this| this.child(aside(plural(beside.uncommitted as u64, "changed file isn’t committed yet", "changed files aren’t committed yet")).mt(px(2.)))).children(make)
            } else {
                part.when(!branch.is_empty() && branch != beside.base, |this| this.child(way)).child(aside(if branch == beside.base { format!("The work is on {} itself. A pull request needs a branch of its own, which you choose when you start a workstream.", beside.base) } else if branch.is_empty() { "Nothing to compare yet. It needs the work on a branch of its own, in a folder that is connected to GitHub.".into() } else { format!("Nothing is different from {} yet. When something has changed on this branch, you make the pull request here.", beside.base) }).mt(px(2.)))
            };
        };
        let (number, repo) = (pull.line.number, beside.repo.clone());
        let (state, about, color) = fits(pull);
        let checks = match pull.line.checks {
            Standing::Passed => Some(("Checks passed", LIVE, glyph::CIRCLE_CHECK)),
            Standing::Failed => Some(("A check failed", BAD, glyph::CIRCLE_X)),
            Standing::Running => Some(("Checks are running", ASK, glyph::CIRCLE_DOT)),
            Standing::None => None,
        };
        let fact = |glyph: Glyph, color: u32, text: String| div().flex().items_center().gap(px(8.)).min_h(px(24.)).child(icon(glyph, 14.0, color)).child(div().min_w_0().child(text));
        part.child(
            pressable("beside-pull", format!("Pull request {number}")).flex().flex_wrap().gap_x(px(6.)).line_height(px(19.)).hover(|s| s.text_color(c(BLUE_INK))).child(div().min_w_0().child(pull.line.title.clone())).child(div().text_color(c(FAINT)).child(format!("#{number}"))).on_click(cx.listener(move |this, _, window, cx| this.open_project_at(&repo, Some(number), true, window, cx))),
        )
        .child(way)
        .child(div().mt(px(8.)).child(fact(if pull.line.merged { glyph::GIT_MERGE } else { glyph::GIT_PULL_REQUEST }, color, if about.is_empty() { state.into() } else { format!("{state}. {about}.") })).children(checks.map(|(text, color, glyph)| fact(glyph, color, text.into()))).child(div().flex().items_center().gap(px(8.)).min_h(px(24.)).child(icon(glyph::FILE_DIFF, 14.0, MUTED)).child(plural(pull.count, "changed file", "changed files")).child(counts(pull.added, pull.removed))))
        .when(pull.line.open && !beside.ways.is_empty(), |this| this.child(div().flex().mt(px(8.)).child(self.merge_button(&beside.repo, pull, &beside.ways, cx))))
        .children(make)
    }

    fn beside_issue(&self, beside: &Beside, cx: &Context<Self>) -> Div {
        let room = self.room();
        if let Some(issue) = &beside.issue {
            let (number, repo) = (issue.line.number, beside.repo.clone());
            return div()
                .child(heading("Issue"))
                .child(pressable("beside-issue", format!("Issue {number}")).flex().flex_wrap().gap_x(px(6.)).line_height(px(19.)).hover(|s| s.text_color(c(BLUE_INK))).child(div().min_w_0().child(issue.line.title.clone())).child(div().text_color(c(FAINT)).child(format!("#{number}"))).on_click(cx.listener(move |this, _, window, cx| this.open_project_at(&repo, Some(number), false, window, cx))))
                .child(div().flex().flex_wrap().gap(px(6.)).mt(px(8.)).child(if issue.line.open { chip("Open", GREEN) } else { chip("Closed", VIOLET) }).children(issue.line.labels.iter().map(label_chip)).when(issue.line.comments > 0, |this| this.child(chip(plural(issue.line.comments, "comment", "comments"), GREY))))
                .child(div().flex().gap(px(6.)).mt(px(8.)).child(plain("issue-to-message", "Add to the message").min_h(px(24.)).border_color(c(EDGE_STRONG)).text_color(c(TEXT)).hover(|s| s.bg(c(HOVER))).child("Add to the message").on_click(cx.listener(move |this, _, window, cx| this.issue_to_message(number, false, window, cx)))).child(quiet("other-issue", "Another issue").tooltip(tip("Shows the open issues again. Nothing changes on GitHub.")).on_click(cx.listener(|this, _, window, cx| this.other_issue(window, cx)))));
        }
        let open = &beside.open;
        let all = self.flipped(&format!("issues:{}", room.id));
        let shown = if all { open.len() } else { open.len().min(OFFERED) };
        let more = open.len() - shown;
        div()
            .child(heading("Open issues"))
            .child(aside(if open.is_empty() { "There are none." } else { "Choose one to put it in your message. The room then works on it." }).mb(px(4.)))
            .children(open.iter().take(shown).map(|issue| {
                let number = issue.number;
                pressable(("offered", number as usize), format!("Use issue {number}")).flex().gap(px(8.)).py(px(6.)).border_t_1().border_color(c(LINE)).hover(|s| s.text_color(c(BLUE_INK))).tooltip(tip("Put it in the message")).child(div().w(px(34.)).flex_none().text_color(c(FAINT)).child(format!("#{number}"))).child(div().flex_1().min_w_0().line_height(px(18.)).child(issue.title.clone())).on_click(cx.listener(move |this, _, window, cx| this.issue_to_message(number, true, window, cx)))
            }))
            .when(more > 0, |this| this.child(quiet("more-issues", format!("Show {more} more")).ml(px(-8.)).on_click(self.flip(format!("issues:{}", room.id), cx))))
    }

    /// Puts an issue into the message box, for the user to look over and send.
    fn issue_to_message(&mut self, number: u64, link: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(repo), room) = (self.repo_here(), self.room().id.clone()) else { return };
        // A second click would put it into the message twice.
        let name = format!("brief{number}");
        if !self.github.sending.insert(name.clone()) {
            return;
        }
        let id = room.clone();
        self.with_hub(window, cx, move |hub| {
            let brief = hub.brief(&repo, number)?;
            if link {
                hub.link(&id, &repo, Some(number))?;
            }
            Ok(brief)
        }, move |this, brief, window, cx| {
            this.github.sending.remove(&name);
            match brief {
                Ok(brief) => {
                    if this.room().id != room || this.github.open.is_some() {
                        return;
                    }
                    let typed = this.prompt_text(cx);
                    let text = if typed.trim().is_empty() { brief.goal } else { format!("{}\n\n{}", typed.trim_end(), brief.goal) };
                    this.write(&text, None, window, cx);
                    this.focus_prompt(window, cx);
                    this.read_beside(window, cx);
                }
                Err(problem) => this.tell(problem.to_string(), cx),
            }
        });
    }

    /// The room no longer works on its issue, so another one can be chosen.
    fn other_issue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let room = self.room().id.clone();
        self.with_hub(window, cx, move |hub| hub.choose_issue(&room, None), |this, done, window, cx| match done {
            Ok(_) => this.read_beside(window, cx),
            Err(problem) => this.tell(problem.to_string(), cx),
        });
    }

    fn offer_pull(&mut self, room: String, window: &mut Window, cx: &mut Context<Self>) {
        // What is written in a form that is open already would be gone.
        let name = format!("offer {room}");
        if self.github.offer.as_ref().is_some_and(|(of, ..)| *of == room) || !self.github.sending.insert(name.clone()) {
            return;
        }
        let id = room.clone();
        self.with_hub(window, cx, move |hub| hub.pull_for(&id), move |this, new, window, cx| {
            this.github.sending.remove(&name);
            match new {
                Ok(new) => {
                    let title = cx.new(|cx| InputState::new(window, cx).placeholder("Title").default_value(new.title.clone()));
                    let text = cx.new(|cx| {
                        let mut state = TextareaState::new(window, cx).auto_grow(5, 14).placeholder("What it changes, and why");
                        state.set_value(new.text.clone(), window, cx);
                        state
                    });
                    this.github.offer = Some((room, title, text, new));
                }
                Err(problem) => this.tell(problem.to_string(), cx),
            }
            cx.notify();
        });
    }

}
