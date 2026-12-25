//! A project's page: its header, its tabs, and what opens when.

use super::*;
use crate::format::{folder_name, grouped};
use crate::menu::{Item, Menu, rule, sheet};
use crate::sidebar::{row, section};
use crate::window::{icon_button, named, notice_bar, small_button, tip};

impl RoomWindow {
    /// Shows a project's page instead of the open room.
    pub fn open_project(&mut self, repo: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        if self.github.open.as_ref().is_some_and(|project| project.repo == repo) {
            return cx.notify();
        }
        self.renamed(true, window, cx);
        self.keep_fields(window, cx);
        self.put_away_draft(cx);
        self.put_away_remote(cx);
        self.close_remote();
        self.leave_project(window, cx);
        (self.find, self.selection, self.picture) = (None, None, None);
        self.forget_drawn();
        self.github.open = Some(Project {
            repo: repo.into(),
            page: None,
            tab: Tab::Issues,
            which: Which::Open,
            order: Order::Newest,
            found: None,
            looking: None,
            issue: None,
            pull: None,
            release: None,
            issues: HashMap::new(),
            pulls: HashMap::new(),
            patches: HashMap::new(),
            unread: HashMap::new(),
            reading: BTreeSet::new(),
            trouble: HashMap::new(),
            making: None,
            labels: vec![],
            from: String::new(),
            into: String::new(),
            asking: false,
            sorting: false,
            kind: Kind::All,
            wording: None,
            filled: None,
            typed: false,
            writing: false,
            fields: Fields::new(window, cx),
        });
        self.focus.focus(window, cx);
        self.read_github(window, cx);
        // What is new counts as seen from now on, and GitHub is asked once for what is there now.
        let name = repo.to_owned();
        self.with_hub(window, cx, move |hub| {
            hub.refresh_soon(&name);
            hub.act(&name, Act::Seen)
        }, |this, _, window, cx| this.read_github(window, cx));
        self.start_clock(window, cx);
        cx.notify();
    }

    /// Opens a project at one of its issues or pull requests.
    pub fn open_project_at(&mut self, repo: &str, number: Option<u64>, pull: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.open_project(repo, window, cx);
        self.leave_sorting(window, cx);
        let Some(number) = number else { return };
        self.go_to(if pull { Tab::Pulls } else { Tab::Issues }, window, cx);
        self.choose_number(number, window, cx);
    }

    /// Forgets the page. What was typed stays for the next time.
    pub fn leave_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.keep_typed(window, cx);
        self.github.open = None;
    }

    pub(super) fn close_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_project(window, cx);
        self.show(self.open, window, cx);
    }

    /// Keeps what is written but not sent, and changes to a release.
    pub(super) fn keep_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.keep_release(window, cx);
        self.keep_wording(window, cx);
        self.put_away_written(cx);
    }

    /// Keeps what is written in the fields of the page until it is opened again.
    pub fn put_away_written(&mut self, cx: &App) {
        // While suggestions show, the box holds one of them, and the reply is kept already.
        let Some(project) = self.github.open.as_ref().filter(|project| !project.sorting) else { return };
        let Some(place) = project.place() else { return };
        let fields = &project.fields;
        let written = match project.making {
            Some(_) => Written { title: fields.title.read(cx).value().to_string(), text: fields.text.read(cx).value().to_string(), labels: project.labels.clone(), from: project.from.clone(), into: project.into.clone() },
            None => Written { text: fields.reply.read(cx).value().to_string(), ..Default::default() },
        };
        if written.is_empty() { self.github.written.remove(&place) } else { self.github.written.insert(place, written) };
    }

    pub(super) fn go_to(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.keep_typed(window, cx);
        let Some(project) = &mut self.github.open else { return };
        if project.tab != tab {
            (project.tab, project.which, project.found, project.looking, project.making, project.asking) = (tab, Which::Open, None, None, None, false);
            project.fields.search.update(cx, |state, cx| {
                state.set_value("", window, cx);
                state.set_placeholder(if tab == Tab::Pulls { "Search pull requests" } else { "Search issues" }, window, cx);
            });
        }
        self.pick_first(window, cx);
        self.fill_reply(window, cx);
        cx.notify();
    }

    /// Something shows on the right from the start.
    pub(super) fn pick_first(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = &mut self.github.open else { return };
        let Some(overview) = project.page.as_ref().and_then(|page| page.overview.clone()) else { return };
        match project.tab {
            Tab::Issues if project.issue.is_none() => project.issue = overview.issues.first().map(|line| line.number),
            Tab::Pulls if project.pull.is_none() => project.pull = overview.pulls.first().map(|line| line.number),
            Tab::Releases if project.release.is_none() => {
                if project.page.as_ref().is_some_and(|page| page.release.is_some()) {
                    project.making = Some(Making::Release);
                }
                project.release = overview.releases.first().map(|release| release.tag.clone());
            }
            _ => {}
        }
        self.read_shown(window, cx);
    }

    /// Shows an issue or a pull request of the list.
    pub(super) fn choose_number(&mut self, number: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.keep_typed(window, cx);
        let Some(project) = &mut self.github.open else { return };
        match project.tab {
            Tab::Pulls => project.pull = Some(number),
            _ => project.issue = Some(number),
        }
        (project.making, project.asking) = (None, false);
        self.fill_reply(window, cx);
        self.read_shown(window, cx);
        cx.notify();
    }

    pub(super) fn fill_reply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = &self.github.open else { return };
        let text = project.number().and_then(|number| self.github.written.get(&reply_place(&project.repo, number, project.asking))).map(|written| written.text.clone()).unwrap_or_default();
        let to = project.number().and_then(|number| {
            let overview = project.page.as_ref()?.overview.as_ref()?;
            let issue = overview.issues.iter().find(|line| line.number == number).map(|line| &line.by);
            issue.or(overview.pulls.iter().find(|line| line.number == number).map(|line| &line.by)).filter(|by| **by != overview.me).cloned()
        });
        let hint = if project.asking { "Describe the change…".into() } else { to.map_or_else(|| "Write a reply…".into(), |to| format!("Write a reply to {to}…")) };
        project.fields.reply.update(cx, |state, cx| {
            state.set_placeholder(hint, window, cx);
            state.set_value(text, window, cx);
        });
    }

    /// Asks GitHub for the issue or the pull request on the right as it is now.
    pub(super) fn read_shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = &self.github.open else { return };
        let (Some(number), repo) = (project.number(), project.repo.clone()) else { return };
        let of = repo.clone();
        if project.tab == Tab::Pulls {
            self.with_hub(window, cx, move |hub| hub.pull(&repo, number), move |this, answer, window, cx| {
                this.take_shown(&of, number, answer, |project, pull| {
                    // Other changes belong to an older state of it.
                    if project.pulls.get(&number).is_some_and(|old| old.head != pull.head) {
                        project.patches.remove(&number);
                    }
                    project.pulls.insert(number, Rc::new(pull));
                }, cx);
                this.read_patches(number, window, cx);
            });
        } else {
            self.with_hub(window, cx, move |hub| hub.issue(&repo, number), move |this, answer, _, cx| this.take_shown(&of, number, answer, |project, issue| drop(project.issues.insert(number, Rc::new(issue))), cx));
        }
    }

    fn take_shown<T>(&mut self, repo: &str, number: u64, answer: Outcome<T>, take: impl FnOnce(&mut Project, T), cx: &mut Context<Self>) {
        let Some(project) = self.github.open.as_mut().filter(|project| project.repo == repo) else { return };
        match answer {
            Ok(value) => {
                project.trouble.remove(&number);
                take(project, value);
            }
            Err(problem) => drop(project.trouble.insert(number, problem.to_string())),
        }
        cx.notify();
    }

    /// Looks on GitHub itself: for closed ones, or for words in what was written.
    pub(super) fn look_on_github(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = &mut self.github.open else { return };
        let words = project.fields.search.read(cx).value().trim().to_owned();
        if words.is_empty() && project.which == Which::Open {
            (project.found, project.looking) = (None, None);
            return cx.notify();
        }
        self.github.searches += 1;
        let turn = self.github.searches;
        project.looking = Some(turn);
        let (repo, which, tab) = (project.repo.clone(), project.which, project.tab);
        let of = repo.clone();
        self.with_hub(window, cx, move |hub| Ok(if tab == Tab::Pulls { Found::Pulls(hub.find_pulls(&repo, &words, which)?) } else { Found::Issues(hub.find_issues(&repo, &words, which)?) }), move |this, found, _, cx| {
            if let Some(project) = this.github.open.as_mut().filter(|project| project.repo == of && project.looking == Some(turn)) {
                project.looking = None;
                match found {
                    Ok(found) => project.found = Some(found),
                    Err(problem) => this.tell(problem.to_string(), cx),
                }
            }
            cx.notify();
        });
        self.start_clock(window, cx);
        cx.notify();
    }

    pub(super) fn choose_project_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.choose_folder(window, cx, |this, folder, window, cx| {
            this.on_page(Act::Folder { path: Some(folder) }, "", window, cx, |this, _, window, cx| this.look_for_repo(window, cx));
        });
    }

    // --- Drawing

    pub fn projects_heading(&self, cx: &Context<Self>) -> Div {
        section("GitHub").child(div().flex_1()).child(small_button("add-project", glyph::PLUS, 17.0, "Add a GitHub project").on_click(cx.listener(|this, _, window, cx| this.follow_project(window, cx))))
    }

    /// The projects in the side bar, with their open issues.
    pub fn project_rows(&self, cx: &Context<Self>) -> Div {
        let github = &self.github;
        let look = |id: SharedString, label: String| named(row().id(id), &label.clone().into()).role(Role::Button).aria_label(label).tab_index(0).focus_visible(ring).cursor_pointer().hover(|s| s.bg(rgba(0xffffff08)).text_color(c(TEXT)));
        div()
            .flex()
            .flex_col()
            .gap(px(1.))
            .when(github.lines.is_empty(), |this| {
                this.child(look("first-project".into(), "Add a project".into()).tooltip(tip("See and answer issues, merge pull requests and publish releases here")).on_click(cx.listener(|this, _, window, cx| this.follow_project(window, cx))).child(icon(glyph::GITHUB, 15.0, FAINT)).child("Add a project"))
            })
            .children(github.lines.iter().map(|line| {
                let current = github.open.as_ref().is_some_and(|project| project.repo == line.repo);
                let repo = line.repo.clone();
                let words = match (&line.problem, line.news) {
                    (Some(problem), _) => format!("{} · {problem}", line.repo),
                    (None, 0) => line.repo.clone(),
                    (None, news) => format!("{} · {news} new", line.repo),
                };
                look(format!("project-{}", line.repo).into(), line.name.clone())
                    .when(current, |this| this.bg(c(HOVER)).text_color(c(TEXT)))
                    .tooltip(tip(words))
                    .on_click(cx.listener(move |this, _, window, cx| this.open_project(&repo, window, cx)))
                    .child(if line.problem.is_some() { icon(glyph::CIRCLE_ALERT, 15.0, ASK) } else { icon(glyph::GITHUB, 15.0, FAINT) })
                    .child(div().flex_1().min_w_0().truncate().child(line.name.clone()))
                    .when(line.news > 0 && !current, |this| this.child(div().size(px(6.)).flex_none().rounded_full().bg(c(PAPER))))
                    .map(|this| if line.loading && line.issues.is_none() { this.child(spinner(13.0, self.beat)) } else { this.children(line.issues.map(|count| div().flex_none().text_size(px(12.5)).text_color(c(MUTED)).child(count.to_string()))) })
            }))
    }

    pub fn render_github(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let Some(project) = &self.github.open else { return div() };
        let (tab, page) = (project.tab, project.page.clone());
        let main = div().flex_1().min_w_0().h_full().flex().flex_col().child(self.project_header(cx)).child(self.project_tabs(cx));
        let Some(page) = page else { return main.child(waiting("Opening the project…", self.beat)) };
        let main = main.children(page.line.problem.clone().map(|problem| notice_bar(glyph::CIRCLE_ALERT, ASK).child(div().flex_1().min_w_0().child(if page.overview.is_some() { format!("{problem} What you see may be out of date.") } else { problem }))));
        if page.overview.is_none() {
            return main.child(if page.line.loading { waiting("Reading the project on GitHub…", self.beat) } else { middle("GitHub could not be read. Press the round arrow above to try again.") });
        }
        main.child(match tab {
            Tab::Issues => self.render_issues(&page, window, cx),
            Tab::Pulls => self.render_pulls(&page, window, cx),
            Tab::Releases => self.render_releases(&page, window, cx),
        })
    }

    fn project_header(&self, cx: &Context<Self>) -> Div {
        let Some(project) = &self.github.open else { return div() };
        let page = project.page.as_deref();
        let overview = page.and_then(|page| page.overview.clone());
        let folder = page.and_then(|page| page.line.folder.clone());
        let loading = page.is_some_and(|page| page.line.loading);
        let url = overview.as_ref().map_or_else(|| format!("https://github.com/{}", project.repo), |overview| overview.url.clone());
        let refresh = if loading { div().size(px(32.)).flex_none().flex().items_center().justify_center().child(spinner(15.0, self.beat)).into_any_element() } else {
            icon_button("refresh-project", glyph::REFRESH_CW, "Look on GitHub again").on_click(cx.listener(|this, _, window, cx| {
                this.on_page(Act::Refresh, "", window, cx, |_, _, _, _| {});
                this.read_shown(window, cx);
            })).into_any_element()
        };
        div()
            .flex()
            .items_center()
            .gap(px(14.))
            .flex_none()
            .h(px(52.))
            .pl(px(if self.fits.bar { 24. } else { 12. }))
            .pr(px(14.))
            .border_b_1()
            .border_color(c(LINE))
            .text_color(c(MUTED))
            .when(!self.fits.bar, |this| this.child(icon_button("show-sidebar", glyph::PANEL_LEFT, crate::here("Show the sidebar · Ctrl B")).on_click(cx.listener(|this, _, _, cx| this.show_bar(cx)))))
            .child(div().id("project-name").min_w_0().truncate().text_size(px(14.5)).font_weight(FontWeight::MEDIUM).text_color(c(TEXT)).tooltip(tip(project.repo.clone())).child(title_of(&project.repo)))
            .child(
                pressable("project-folder", "Folder of this project")
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .min_w_0()
                    .max_w(relative(0.3))
                    .text_size(px(13.5))
                    .hover(|s| s.text_color(c(TEXT)))
                    .tooltip(tip(folder.clone().unwrap_or_else(|| "Choose the folder on this computer where agents work on this project".into())))
                    .on_click(cx.listener(|this, _, window, cx| this.choose_project_folder(window, cx)))
                    .child(icon(glyph::FOLDER_OPEN, 15.0, MUTED))
                    .child(div().min_w_0().truncate().child(folder.as_deref().map_or("Choose its folder", folder_name).to_owned())),
            )
            .child(div().flex_1())
            .children(overview.filter(|_| self.fits.main >= 640.0).map(|overview| aside(format!("{} stars, {} forks", grouped(overview.stars as f64), grouped(overview.forks as f64))).flex_none()))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(px(2.))
                    .child(refresh)
                    .child(icon_button("project-on-github", glyph::EXTERNAL_LINK, "Open on github.com").on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url))))
                    .child(self.menu(Menu::GitHub("project"), Anchor::TopRight, icon_button("project-actions", glyph::ELLIPSIS, "Project actions"), |_, _, cx| {
                        sheet(286.)
                            .child(Item::new("folder", "Choose its folder…").glyph(glyph::FOLDER_OPEN).detail("Where agents work on this project").on(cx, |this, window, cx| this.choose_project_folder(window, cx)))
                            .child(rule())
                            .child(Item::new("unfollow", "Remove from this app").glyph(glyph::X).detail("Nothing changes on GitHub").on(cx, |this, window, cx| this.on_page(Act::Unfollow, "Removed. Nothing changed on GitHub.", window, cx, |this, _, window, cx| this.close_project(window, cx))))
                            .into_any_element()
                    }, cx)),
            )
    }

    fn project_tabs(&self, cx: &Context<Self>) -> Div {
        let Some(project) = &self.github.open else { return div() };
        let overview = project.page.as_ref().and_then(|page| page.overview.clone());
        let tabs = [
            (Tab::Issues, "Issues", glyph::CIRCLE_DOT, overview.as_ref().map(|overview| overview.issue_count)),
            (Tab::Pulls, "Pull requests", glyph::GIT_PULL_REQUEST, overview.as_ref().map(|overview| overview.pull_count)),
            (Tab::Releases, "Releases", glyph::TAG, None),
        ]
        .map(|(tab, label, glyph, count)| {
            let on = project.tab == tab;
            pressable(label, label)
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(31.))
                .px(px(11.))
                .rounded(px(7.))
                .text_color(c(if on { TEXT } else { MUTED }))
                .when(on, |this| this.bg(c(HOVER)).font_weight(FontWeight::MEDIUM))
                .hover(|s| s.text_color(c(TEXT)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.leave_sorting(window, cx);
                    this.go_to(tab, window, cx);
                }))
                .child(icon(glyph, 15.0, if on { TEXT } else { FAINT }))
                .child(label)
                .children(count.map(|count| div().text_size(px(12.5)).font_weight(FontWeight::NORMAL).text_color(c(MUTED)).child(count.to_string())))
        });
        let (ready, may) = (overview.is_some(), overview.as_ref().is_some_and(|overview| overview.may_write));
        let make = |label: &'static str, what: Making| {
            small(label, label, false).min_h(px(30.)).text_size(px(13.)).child(icon(glyph::PLUS, 14.0, TEXT)).child(label).on_click(cx.listener(move |this, _, window, cx| this.start_making(what, window, cx)))
        };
        div().flex().items_center().flex_wrap().gap(px(4.)).flex_none().min_h(px(46.)).py(px(7.)).pl(px(16.)).pr(px(18.)).border_b_1().border_color(c(LINE)).text_size(px(14.)).children(tabs).child(div().flex_1()).when(ready, |this| match project.tab {
            Tab::Issues if project.sorting => this.child(aside("The agent only reads here. It can’t change GitHub or run commands.").min_w_0()),
            Tab::Issues => this.when(may, |this| this.child(self.sort_button(cx)).child(div().w(px(4.)))).child(make("New issue", Making::Issue)),
            Tab::Pulls => this.child(make("New pull request", Making::Pull)),
            Tab::Releases if may => this.child(make("New release", Making::Release)),
            Tab::Releases => this,
        })
    }

    fn start_making(&mut self, what: Making, window: &mut Window, cx: &mut Context<Self>) {
        if what != Making::Release && self.github.open.as_ref().is_some_and(|project| project.making == Some(what)) {
            return;
        }
        self.keep_typed(window, cx);
        let Some(project) = &mut self.github.open else { return };
        let branch = project.page.as_ref().and_then(|page| page.overview.as_ref()).map(|overview| overview.branch.clone()).unwrap_or_default();
        project.making = Some(what);
        if what == Making::Release {
            // It is the one that waits already, or a new one after the last release.
            return self.on_page(Act::KeepRelease { release: None }, "", window, cx, |_, _, _, _| {});
        }
        // What was written before and not sent is still there.
        let kept = form_place(&project.repo, what).and_then(|place| self.github.written.get(&place).cloned()).unwrap_or_default();
        (project.labels, project.from, project.into) = (kept.labels, kept.from, if kept.into.is_empty() { branch } else { kept.into });
        project.fields.text.update(cx, |state, cx| state.set_value(kept.text, window, cx));
        project.fields.title.update(cx, |state, cx| {
            state.set_value(kept.title, window, cx);
            state.focus(window, cx);
        });
        cx.notify();
    }

    /// The left side with the search field, and what is in the list.
    pub(super) fn listing(&self, rows: Vec<AnyElement>, cx: &Context<Self>) -> Div {
        let Some(project) = &self.github.open else { return div() };
        let (which, order) = (project.which, project.order);
        let word = |which: Which| match which {
            Which::Open => "Open",
            Which::Closed => "Closed",
            Which::All => "All",
        };
        let empty = rows.is_empty();
        let typed = !project.fields.search.read(cx).value().trim().is_empty();
        let looking = project.looking.is_some();
        let more = typed && project.found.is_none() && !looking;
        let none = none_words(project.tab == Tab::Pulls, which);
        div()
            .w(relative(0.36))
            .min_w(px(270.))
            .max_w(px(400.))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(c(LINE))
            .child(
                div().flex().flex_none().flex_wrap().items_center().gap(px(8.)).px(px(14.)).pt(px(12.)).pb(px(8.))
                    .child(div().flex_1().min_w(px(if self.fits.main < 900.0 { 240. } else { 150. })).child(well(Input::new(&project.fields.search).aria_label("Search").prefix(icon(glyph::SEARCH, 14.0, FAINT))).h(px(34.)).border_color(c(EDGE))))
                    .child(self.menu(Menu::GitHub("which"), Anchor::TopRight, picker("which", word(which)), move |_, _, cx| {
                        sheet(180.).children([Which::Open, Which::Closed, Which::All].map(|one| Item::new(word(one), word(one)).chosen(one == which).on(cx, move |this, window, cx| {
                            if let Some(project) = &mut this.github.open {
                                (project.which, project.found, project.looking) = (one, None, None);
                            }
                            this.look_on_github(window, cx);
                        }))).into_any_element()
                    }, cx))
                    .child(self.menu(Menu::GitHub("order"), Anchor::TopRight, picker("order", order.words()), move |_, _, cx| {
                        sheet(190.).children(Order::ALL.map(|one| Item::new(one.words(), one.words()).chosen(one == order).on(cx, move |this, _, _| {
                            if let Some(project) = &mut this.github.open {
                                project.order = one;
                            }
                        }))).into_any_element()
                    }, cx)),
            )
            .child(
                div().flex_1().min_h_0().child(
                    div().size_full().overflow_y_scrollbar().id(SharedString::from(format!("list-{}-{:?}", project.repo, project.tab))).child(
                        div().pb(px(12.)).children(rows)
                            .when(looking, |this| this.child(waiting("Searching on GitHub…", self.beat).h(px(60.))))
                            .when(empty && !looking, |this| this.child(aside(if typed { "Nothing here has these words.".into() } else { none }).px(px(22.)).py(px(12.))))
                            .when(more, |this| this.child(quiet("search-github", "Search all of GitHub’s text for this").mx(px(12.)).mt(px(4.)).on_click(cx.listener(|this, _, window, cx| this.look_on_github(window, cx))))),
                    ),
                ),
            )
    }
}

/// Said in an empty list.
fn none_words(pulls: bool, which: Which) -> String {
    let which = match which {
        Which::Open => "open ",
        Which::Closed => "closed ",
        Which::All => "",
    };
    format!("No {which}{}.", if pulls { "pull requests" } else { "issues" })
}

impl Project {
    /// The issue or the pull request on the right.
    pub(super) fn number(&self) -> Option<u64> {
        match self.tab {
            Tab::Issues => self.issue,
            Tab::Pulls => self.pull,
            Tab::Releases => None,
        }
    }

    /// Where what is typed now is kept.
    pub(super) fn place(&self) -> Option<String> {
        match self.making {
            Some(making) => form_place(&self.repo, making),
            None => Some(reply_place(&self.repo, self.number()?, self.asking)),
        }
    }

    /// The words in the search field, for the list that is here already.
    pub(super) fn has(&self, title: &str, by: &str, number: u64, cx: &App) -> bool {
        let words = self.fields.search.read(cx).value().trim().to_lowercase();
        let text = format!("#{number} {title} {by}").to_lowercase();
        words.split_whitespace().all(|word| text.contains(word))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn says_what_is_missing() {
        assert_eq!([none_words(false, Which::Open), none_words(true, Which::Closed), none_words(false, Which::All)], ["No open issues.", "No closed pull requests.", "No issues."]);
    }

    #[test]
    fn keeps_each_text_in_its_own_place() {
        let places = [Some(reply_place("a/b", 7, false)), Some(reply_place("a/b", 7, true)), form_place("a/b", Making::Issue), form_place("a/b", Making::Pull)];
        assert_eq!(places.iter().flatten().collect::<BTreeSet<_>>().len(), 4);
        assert_eq!(form_place("a/b", Making::Release), None);
    }
}
