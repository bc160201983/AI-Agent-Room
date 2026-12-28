//! The user's projects on GitHub: a page for each, and a part of the rooms that work on one.
//!
//! The engine asks GitHub, beside the window. Nothing is posted, merged or published before the user presses a button
//! that says so.

mod beside;
mod create;
mod issues;
mod page;
mod pulls;
mod releases;
mod sorting;

pub use create::{Create, Ready};

use crate::archive::dialog;
use crate::format::{ago, plural, short_date};
use crate::glyphs as glyph;
use crate::icons::{Glyph, icon, picture_sign as signed_chip, sign as chip, spinner};
use crate::menu::{button, small};
use crate::setup::well;
use crate::theme::*;
use crate::window::{Dialog, RoomWindow, pressable, question};
use agent_room_core::rooms::now_ms;
use agent_room_engine::Outcome;
use agent_room_engine::attachments::Written;
use agent_room_engine::github::{Act, Beside, Choice, Hub, Issue, IssueLine, Label, NewRelease, Page, Patch, ProjectLine, Pull, PullLine, Release, Which, short};
use gpui_kit::component::input::{Input, InputEvent, InputState, TextareaState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;
use std::time::Duration;

/// Changes to a release are kept once the user stops typing for a moment.
const SETTLE: Duration = Duration::from_millis(700);

/// The parts of a project's page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Issues,
    Pulls,
    Releases,
}

/// What the page is about to make.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Making {
    Issue,
    Pull,
    Release,
}

/// Which suggestions show after sorting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    All,
    Labels,
    Duplicates,
    Replies,
}

/// How a list is ordered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Order {
    Newest,
    Oldest,
    Active,
    Discussed,
}

impl Order {
    const ALL: [Order; 4] = [Order::Newest, Order::Oldest, Order::Active, Order::Discussed];

    fn words(self) -> &'static str {
        match self {
            Order::Newest => "Newest",
            Order::Oldest => "Oldest",
            Order::Active => "Last active",
            Order::Discussed => "Most comments",
        }
    }

    /// Puts a list in this order, by when each was made, when something was last said in it, and how much was said.
    fn put<T>(self, lines: &mut [&T], of: impl Fn(&T) -> (f64, f64, u64)) {
        lines.sort_by(|a, b| {
            let (a, b) = (of(a), of(b));
            match self {
                Order::Newest => b.0.total_cmp(&a.0),
                Order::Oldest => a.0.total_cmp(&b.0),
                Order::Active => b.1.total_cmp(&a.1),
                Order::Discussed => b.2.cmp(&a.2).then(b.1.total_cmp(&a.1)),
            }
        });
    }
}

/// The fields the page writes in.
struct Fields {
    search: Entity<InputState>,
    reply: Entity<TextareaState>,
    title: Entity<InputState>,
    text: Entity<TextareaState>,
    tag: Entity<InputState>,
    name: Entity<InputState>,
    notes: Entity<TextareaState>,
}

impl Fields {
    fn new(window: &mut Window, cx: &mut Context<RoomWindow>) -> Self {
        let line = |hint: &'static str, window: &mut Window, cx: &mut Context<RoomWindow>| cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        let area = |from: usize, to: usize, hint: &'static str, window: &mut Window, cx: &mut Context<RoomWindow>| cx.new(|cx| TextareaState::new(window, cx).auto_grow(from, to).placeholder(hint));
        let fields = Self {
            search: line("Search issues", window, cx),
            reply: area(1, 10, "Write a reply…", window, cx),
            title: line("Title", window, cx),
            text: area(7, 18, "What is it about?", window, cx),
            tag: line("v1.0.0", window, cx),
            name: line("What is new, in a few words", window, cx),
            notes: area(8, 26, "What changed, for the people who use it", window, cx),
        };
        cx.subscribe_in(&fields.search, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => this.look_on_github(window, cx),
            InputEvent::Change => {
                if let Some(project) = &mut this.github.open {
                    (project.found, project.looking) = (None, None);
                }
                cx.notify();
            }
            _ => {}
        })
        .detach();
        for field in [&fields.reply, &fields.text] {
            cx.subscribe(field, |this, _, event: &InputEvent, cx| if matches!(event, InputEvent::Change) {
                this.typed(cx);
                cx.notify();
            }).detach();
        }
        cx.subscribe(&fields.title, |this, _, event: &InputEvent, cx| if matches!(event, InputEvent::Change) {
            this.typed(cx);
            cx.notify();
        }).detach();
        for field in [&fields.tag, &fields.name] {
            cx.subscribe_in(field, window, |this, _, event: &InputEvent, window, cx| if matches!(event, InputEvent::Change) { this.release_typed(window, cx) }).detach();
        }
        cx.subscribe_in(&fields.notes, window, |this, _, event: &InputEvent, window, cx| if matches!(event, InputEvent::Change) { this.release_typed(window, cx) }).detach();
        fields
    }
}

/// What GitHub found for the words in the search field.
enum Found {
    Issues(Vec<IssueLine>),
    Pulls(Vec<PullLine>),
}

/// The page that is open.
pub struct Project {
    pub repo: String,
    /// Missing until the app has read it.
    page: Option<Rc<Page>>,
    pub tab: Tab,
    which: Which,
    order: Order,
    found: Option<Found>,
    /// The search that GitHub works on now.
    looking: Option<u64>,
    issue: Option<u64>,
    pull: Option<u64>,
    release: Option<String>,
    issues: HashMap<u64, Rc<Issue>>,
    pulls: HashMap<u64, Rc<Pull>>,
    patches: HashMap<u64, Rc<Vec<(Patch, Rc<Vec<SharedString>>)>>>,
    /// Why the changes of a pull request could not be read, by its number.
    unread: HashMap<u64, String>,
    /// The pull requests whose changes are being read now.
    reading: BTreeSet<u64>,
    /// Why something could not be read, by its number.
    trouble: HashMap<u64, String>,
    making: Option<Making>,
    labels: Vec<String>,
    /// The branches of a new pull request.
    from: String,
    into: String,
    /// The user writes what the agents should change in the pull request.
    asking: bool,
    /// The suggestions show instead of the list.
    sorting: bool,
    kind: Kind,
    /// The suggested reply that is being changed.
    wording: Option<u64>,
    /// The release as it was when its fields were filled, and whether they were changed since.
    filled: Option<NewRelease>,
    typed: bool,
    /// The notes show as text to change instead of how they will look.
    writing: bool,
    fields: Fields,
}

/// What the window knows about GitHub.
#[derive(Default)]
pub struct GitHub {
    /// GitHub's own program is on this computer.
    there: bool,
    pub lines: Vec<ProjectLine>,
    pub open: Option<Project>,
    /// The project that the folder of the open room belongs to, and the room it was looked up for.
    room: Option<(String, Option<String>)>,
    /// What the panel shows for a room, or why it can't.
    beside: Option<(String, Result<Rc<Beside>, String>)>,
    looking: bool,
    /// A pull request that is being written in the panel, for a room.
    offer: Option<(String, Entity<InputState>, Entity<TextareaState>, agent_room_engine::github::NewPull)>,
    /// What is on its way to GitHub now, by its name.
    sending: BTreeSet<String>,
    /// Why the folder of a room didn't get to GitHub, or not all of it.
    unsent: BTreeMap<String, String>,
    /// What is being written but not sent, by the project and what it is for.
    pub written: BTreeMap<String, Written>,
    /// Counts the searches, so that the answer to an older one is not shown.
    searches: u64,
    /// Counts the times the lists were asked for, so that an old answer never replaces a newer one.
    asked: u64,
    /// Projects with something new to read.
    stale: BTreeSet<String>,
}

/// Something that asks first.
pub struct Sure {
    title: SharedString,
    words: String,
    button: SharedString,
    repo: String,
    act: Act,
    said: &'static str,
}

/// Choosing a project for the app.
pub struct Follow {
    query: Entity<InputState>,
    /// GitHub's program wasn't found, so the dialog says how to get it.
    missing: bool,
    choices: Option<Vec<Choice>>,
    /// The list could not be read, such as before the user has signed in.
    unread: bool,
    problem: Option<String>,
    adding: bool,
    /// The room that is connected to the project. Without one its page opens.
    room: Option<String>,
}

/// A name for something on its way to GitHub, so that its button can't be pressed twice.
fn name_of(act: &Act) -> String {
    let act = json!(act);
    format!("{}{}", act["do"].as_str().unwrap_or_default(), act["number"].as_u64().map(|number| number.to_string()).unwrap_or_default())
}

/// Where a reply is kept while it is being written. What the agents should change in a pull request has its own place.
fn reply_place(repo: &str, number: u64, asking: bool) -> String {
    format!("{repo}#{number}{}", if asking { " for the agents" } else { "" })
}

/// Where a new issue or a new pull request is kept while it is being written. The engine keeps a release itself.
fn form_place(repo: &str, making: Making) -> Option<String> {
    match making {
        Making::Issue => Some(format!("{repo} new issue")),
        Making::Pull => Some(format!("{repo} new pull request")),
        Making::Release => None,
    }
}

/// How long ago, for lists: hours, then days, then the date.
fn when(at: f64) -> String {
    let now = now_ms();
    match ((now - at) / 86_400_000.0) as i64 {
        ..1 => ago(at, now),
        1 => "yesterday".into(),
        days @ 2..=60 => format!("{days} days ago"),
        _ => short_date(at),
    }
}

/// The colour of a label, as the project chose it.
fn hue(label: &Label) -> u32 {
    u32::from_str_radix(&label.color, 16).unwrap_or(FAINT)
}


fn label_chip(label: &Label) -> Div {
    div().flex().flex_none().items_center().gap(px(6.)).h(px(20.)).px(px(6.)).rounded(R_SIGN).bg(c(hue(label)).opacity(0.14)).text_size(SMALL).text_color(c(BODY)).whitespace_nowrap().child(div().size(px(7.)).rounded_full().bg(c(hue(label)))).child(label.name.clone())
}

fn card() -> Div {
    div().border_1().border_color(c(EDGE)).rounded(R_PART).bg(c(CARD)).overflow_hidden()
}

fn card_head() -> Div {
    div().flex().items_center().gap(px(8.)).min_h(px(36.)).px(px(12.))
}

/// A line in a card, under a hairline.
fn card_line() -> Div {
    div().flex().items_center().gap(px(8.)).min_h(px(36.)).px(px(12.)).border_t_1().border_color(c(LINE))
}

fn aside(text: impl Into<SharedString>) -> Div {
    div().text_size(SMALL).line_height(px(18.)).text_color(c(MUTED)).child(text.into())
}

/// A button without an edge, for what is done less often.
fn quiet(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    let label = label.into();
    pressable(id, label.clone()).flex().flex_none().items_center().gap(px(6.)).h(px(28.)).px(px(8.)).rounded(R_PART).text_size(SMALL).text_color(c(SOFT)).hover(|s| s.bg(c(HOVER)).text_color(c(TEXT))).child(label)
}

/// A quiet button with a sign in front of its words.
fn quiet_with(id: &'static str, glyph: Glyph, label: &'static str) -> Stateful<Div> {
    pressable(id, label).flex().flex_none().items_center().gap(px(6.)).h(px(28.)).px(px(8.)).rounded(R_PART).text_size(SMALL).text_color(c(SOFT)).hover(|s| s.bg(c(HOVER)).text_color(c(TEXT))).child(icon(glyph, 14.0, MUTED)).child(label)
}

/// Text the way GitHub shows it: there every line that was typed stays a line of its own.
fn typed_lines(text: &str) -> String {
    let (mut out, mut fence) = (String::with_capacity(text.len() + 32), "");
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        out.push_str(line);
        let start = line.trim_start();
        let mark = ["```", "~~~"].into_iter().find(|mark| start.starts_with(mark)).unwrap_or_default();
        if fence.is_empty() && !mark.is_empty() {
            fence = mark;
        } else if !fence.is_empty() {
            if mark == fence {
                fence = "";
            }
        } else if !start.is_empty() && lines.peek().is_some_and(|next| !next.trim().is_empty()) {
            out.push_str("  ");
        }
        if lines.peek().is_some() {
            out.push('\n');
        }
    }
    out
}

/// What is said where nothing can show yet.
fn middle(text: impl Into<SharedString>) -> Div {
    div().flex_1().min_w_0().flex().items_center().justify_center().p(px(40.)).text_center().line_height(px(20.)).text_color(c(MUTED)).child(div().max_w(px(460.)).child(text.into()))
}

fn waiting(text: impl Into<SharedString>, beat: usize) -> Div {
    div().flex_1().min_w_0().flex().items_center().justify_center().gap(px(8.)).text_color(c(MUTED)).child(spinner(16.0, beat)).child(text.into())
}

/// One entry of a list on the left.
fn entry(id: impl Into<ElementId>, label: SharedString, on: bool) -> Stateful<Div> {
    pressable(id, label).flex().gap(px(8.)).mx(px(8.)).px(px(12.)).py(px(8.)).rounded(R_PART).when(on, |this| this.bg(c(HOVER))).when(!on, |this| this.hover(|s| s.bg(c(TINT))))
}

fn entry_words(title: String, about: String, on: bool) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .child(div().truncate().text_size(BASE).line_height(px(20.)).text_color(c(if on { TEXT } else { BODY })).when(on, |this| this.font_weight(FontWeight::MEDIUM)).child(title))
        .child(div().truncate().text_size(SMALL).line_height(px(18.)).text_color(c(MUTED)).child(about))
}

/// The heading of what shows on the right.
fn headline(title: String, number: Option<u64>) -> Div {
    div().flex().flex_wrap().gap_x(px(8.)).text_size(HEAD).line_height(px(28.)).font_weight(FontWeight::MEDIUM).child(div().min_w_0().child(title)).children(number.map(|number| div().font_weight(FontWeight::NORMAL).text_color(c(FAINT)).child(format!("#{number}"))))
}

/// The buttons beside the facts. When there is no room for all of them, they go to the next line together.
fn actions() -> Div {
    div().flex().flex_wrap().flex_auto().min_w_0().items_center().justify_end().gap(px(8.))
}

/// Who wrote something: the first letter of their name on a tile.
fn face(name: &str) -> Div {
    div().size(px(28.)).flex_none().flex().items_center().justify_center().rounded(R_PART).bg(c(HOVER)).text_size(SMALL).font_weight(FontWeight::MEDIUM).text_color(c(SOFT)).child(name.chars().next().unwrap_or('?').to_uppercase().to_string())
}

impl RoomWindow {
    /// Asks the engine something about GitHub without holding up the window.
    fn with_hub<T: Send + 'static>(&self, window: &Window, cx: &mut Context<Self>, job: impl FnOnce(&Hub) -> Outcome<T> + Send + 'static, then: impl FnOnce(&mut Self, Outcome<T>, &mut Window, &mut Context<Self>) + 'static) {
        self.work(window, cx, move |engine| Ok(engine.hub().and_then(|hub| job(hub))), then);
    }

    // --- Following what happens

    /// Reads the list of projects, and the page that is open, as the app knows them now. This doesn't ask GitHub.
    pub fn read_github(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.github.asked += 1;
        let turn = self.github.asked;
        let repo = self.github.open.as_ref().map(|project| project.repo.clone());
        self.with_hub(window, cx, move |hub| Ok((hub.there(), hub.projects(), repo.map(|repo| (hub.page(&repo).ok(), repo)))), move |this, answer, window, cx| {
            let Ok((there, lines, page)) = answer else { return };
            if this.github.asked != turn {
                return;
            }
            (this.github.there, this.github.lines) = (there, lines);
            match page {
                Some((Some(page), repo)) if this.github.open.as_ref().is_some_and(|project| project.repo == repo) => this.take_page(page, window, cx),
                // It was removed, here or from a phone.
                Some((None, repo)) if this.github.open.as_ref().is_some_and(|project| project.repo == repo) => this.close_project(window, cx),
                _ => {}
            }
            this.start_clock(window, cx);
            cx.notify();
        });
    }

    fn take_page(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        let Some(project) = &mut self.github.open else { return };
        let at = |page: Option<&Page>| page.and_then(|page| page.overview.as_ref()).map(|overview| *overview.at);
        let newer = project.page.is_some() && at(project.page.as_deref()) != at(Some(&page));
        let first = project.page.is_none();
        let sorted = page.sort.is_some() || ["sort", "apply"].iter().any(|job| self.github.sending.contains(*job) || page.jobs.iter().any(|one| one == job) || page.failed.contains_key(*job));
        let (release, news) = (page.release.clone(), page.line.news);
        project.page = Some(Rc::new(page));
        if !sorted {
            self.leave_sorting(window, cx);
        }
        if news > 0 && window.is_window_active() {
            self.on_page(Act::Seen, "", window, cx, |_, _, _, _| {});
        }
        let Some(project) = &mut self.github.open else { return };
        if release.is_none() {
            // It was published or dropped, here or on the phone. What it became shows from now on.
            if let Some(gone) = project.filled.take() {
                (project.release, project.typed) = (Some(gone.tag), false);
                if project.making == Some(Making::Release) {
                    project.making = None;
                }
            }
        } else if !project.typed && release != project.filled {
            self.fill_release(release, window, cx);
        }
        if first {
            self.pick_first(window, cx);
        } else if newer {
            self.read_shown(window, cx);
        }
    }

    /// Shows the issues instead of the suggestions, with the reply that was being written before.
    fn leave_sorting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.keep_wording(window, cx);
        if let Some(project) = self.github.open.as_mut().filter(|project| project.sorting) {
            (project.sorting, project.wording) = (false, None);
            self.fill_reply(window, cx);
        }
    }

    /// The window heard that something about a project is different.
    pub fn github_changed(&mut self, repo: String) {
        self.github.stale.insert(repo);
    }

    /// Reads what is different, once for many changes together.
    pub fn follow_github(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let stale = std::mem::take(&mut self.github.stale);
        if stale.is_empty() {
            return;
        }
        self.read_github(window, cx);
        let here = self.repo_here().is_some_and(|repo| stale.contains(&repo));
        if here && self.panel == Some(crate::inspector::Panel::GitHub) && self.github.open.is_none() {
            self.read_beside(window, cx);
        }
    }

    pub fn github_moves(&self) -> bool {
        let github = &self.github;
        github.looking && self.panel == Some(crate::inspector::Panel::GitHub)
            || !github.sending.is_empty()
            || github.lines.iter().any(|line| line.loading && line.issues.is_none())
            || github.open.as_ref().is_some_and(|project| project.looking.is_some() || !project.reading.is_empty() || project.page.as_ref().is_none_or(|page| !page.jobs.is_empty()))
            || matches!(&self.dialog, Some(Dialog::Follow(follow)) if follow.choices.is_none() || follow.adding)
            || matches!(&self.dialog, Some(Dialog::Create(create)) if create.reads())
    }

    fn job_runs(&self, job: &str) -> bool {
        self.github.open.as_ref().and_then(|project| project.page.as_ref()).is_some_and(|page| page.jobs.iter().any(|one| one == job))
    }

    fn sending(&self, name: &str) -> bool {
        self.github.sending.contains(name)
    }

    // --- Doing

    /// Does something for the user, and says so. While it is on its way it can't be asked for again.
    fn on_github(&mut self, repo: &str, act: Act, said: &'static str, window: &mut Window, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, Value, &mut Window, &mut Context<Self>) + 'static) {
        let name = name_of(&act);
        if !self.github.sending.insert(name.clone()) {
            return;
        }
        let repo = repo.to_owned();
        self.with_hub(window, cx, move |hub| hub.act(&repo, act), move |this, answer, window, cx| {
            this.github.sending.remove(&name);
            match answer {
                Ok(value) => {
                    if !said.is_empty() {
                        this.tell(said.into(), cx);
                    }
                    then(this, value, window, cx);
                }
                Err(problem) => this.tell(problem.to_string(), cx),
            }
            this.read_github(window, cx);
            cx.notify();
        });
        self.start_clock(window, cx);
        cx.notify();
    }

    /// The same, for the project on the page.
    fn on_page(&mut self, act: Act, said: &'static str, window: &mut Window, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, Value, &mut Window, &mut Context<Self>) + 'static) {
        if let Some(repo) = self.github.open.as_ref().map(|project| project.repo.clone()) {
            self.on_github(&repo, act, said, window, cx, then);
        }
    }

    /// Asks before something that others see and that can't be taken back.
    fn be_sure(&mut self, title: impl Into<SharedString>, words: String, button: impl Into<SharedString>, repo: &str, act: Act, said: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_dialog(Dialog::Sure(Sure { title: title.into(), words, button: button.into(), repo: repo.into(), act, said }), window, cx);
    }

    pub fn render_sure(&self, sure: &Sure, cx: &Context<Self>) -> AnyElement {
        question(sure.title.clone(), sure.words.clone())
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .mt(px(20.))
                    .child(button("not-now", "Cancel", false).child("Cancel").on_click(cx.listener(|this, _, window, cx| this.close_dialog(window, cx))))
                    .child(button("sure", sure.button.clone(), true).child(sure.button.clone()).on_click(cx.listener(|this, _, window, cx| {
                        let Some(Dialog::Sure(sure)) = this.dialog.take() else { return };
                        this.close_dialog(window, cx);
                        if matches!(sure.act, Act::DropRelease)
                            && let Some(project) = &mut this.github.open
                        {
                            (project.typed, project.making) = (false, None);
                        }
                        this.on_github(&sure.repo, sure.act, sure.said, window, cx, |this, _, window, cx| {
                            this.read_shown(window, cx);
                            if this.panel == Some(crate::inspector::Panel::GitHub) {
                                this.read_beside(window, cx);
                            }
                        });
                    }))),
            )
            .into_any_element()
    }

    // --- Adding a project

    pub fn follow_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.choose_project(None, window, cx);
    }

    /// Asks for a project, for the app or for a room.
    fn choose_project(&mut self, room: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        // Looking again keeps what is typed.
        let typed = if let Some(Dialog::Follow(follow)) = &self.dialog { follow.query.read(cx).value() } else { SharedString::default() };
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Search your projects, or paste an address from github.com").default_value(typed));
        cx.subscribe_in(&query, window, |this, state, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => {
                let text = state.read(cx).value().to_string();
                this.add_project(text, window, cx);
            }
            InputEvent::Change => cx.notify(),
            _ => {}
        })
        .detach();
        let there = self.github.there;
        self.open_dialog(Dialog::Follow(Follow { query: query.clone(), missing: !there, choices: (!there).then(Vec::new), unread: false, problem: None, adding: false, room }), window, cx);
        if !there {
            // It may have been installed a moment ago.
            return self.look_for_gh(false, window, cx);
        }
        query.update(cx, |state, cx| state.focus(window, cx));
        self.with_hub(window, cx, |hub| hub.choices(), |this, choices, _, cx| {
            if let Some(Dialog::Follow(follow)) = &mut this.dialog {
                match choices {
                    Ok(choices) => follow.choices = Some(choices),
                    Err(problem) => (follow.choices, follow.unread, follow.problem) = (Some(vec![]), true, Some(problem.to_string())),
                }
            }
            cx.notify();
        });
        self.start_clock(window, cx);
    }

    /// Looks for GitHub's program again, and goes on with the dialog when it is there now.
    fn look_for_gh(&mut self, asked: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.with_hub(window, cx, |hub| Ok(hub.there()), move |this, there, window, cx| {
            let there = there.unwrap_or_default();
            this.github.there = there;
            let Some(Dialog::Follow(follow)) = this.dialog.as_mut().filter(|dialog| matches!(dialog, Dialog::Follow(follow) if follow.missing)) else { return cx.notify() };
            if there {
                let room = follow.room.clone();
                this.choose_project(room, window, cx);
            } else if asked {
                let how = if cfg!(windows) { "type where.exe gh there to see which folder it is in, and add that folder to PATH in Windows" } else { "quit this app completely and open it again" };
                follow.problem = Some(format!("The app still can’t find it. If gh works in a terminal, {how}."));
            }
            cx.notify();
        });
    }

    fn add_project(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Follow(follow)) = &mut self.dialog else { return };
        if text.trim().is_empty() || follow.adding {
            return;
        }
        (follow.adding, follow.problem) = (true, None);
        let room = follow.room.clone();
        let connecting = room.is_some();
        // The open room's folder is the project's own when it belongs to it.
        let folder = self.room().workspace_path.clone();
        self.with_hub(window, cx, move |hub| {
            let own = folder.filter(|folder| hub.repo_of(folder).zip(agent_room_engine::github::repo_in(&text)).is_some_and(|(here, asked)| here.eq_ignore_ascii_case(&asked)));
            let repo = hub.follow(&text, own)?;
            if let Some(room) = room {
                hub.connect(&room, Some(&repo))?;
            }
            Ok(repo)
        }, move |this, added, window, cx| {
            match added {
                Ok(repo) => {
                    if matches!(this.dialog, Some(Dialog::Follow(_))) {
                        this.dialog = None;
                    }
                    this.look_for_repo(window, cx);
                    if connecting { this.read_github(window, cx) } else { this.open_project(&repo, window, cx) }
                }
                Err(problem) => {
                    if let Some(Dialog::Follow(follow)) = &mut this.dialog {
                        (follow.adding, follow.problem) = (false, Some(problem.to_string()));
                    }
                }
            }
            cx.notify();
        });
        self.start_clock(window, cx);
        cx.notify();
    }

    pub fn render_follow(&self, follow: &Follow, window: &Window, cx: &Context<Self>) -> AnyElement {
        let title = if follow.room.is_some() { "Connect this room to GitHub" } else { "Add a GitHub project" };
        if follow.missing {
            return dialog(480., title, cx)
                .child(aside("The app uses GitHub’s own program, gh, so it never sees your password. The app can’t find it on this computer. Install it from cli.github.com, sign in with gh auth login, and look again.").text_size(BASE).line_height(px(20.)))
                .children(follow.problem.clone().map(|problem| div().mt(px(8.)).text_size(BASE).line_height(px(20.)).text_color(c(ASKS)).child(problem)))
                .child(div().flex().gap(px(8.)).mt(px(12.)).child(small("look-for-gh", "Look again", true).child("Look again").on_click(cx.listener(|this, _, window, cx| this.look_for_gh(true, window, cx)))).child(small("get-gh", "Open cli.github.com", false).child("Open cli.github.com").on_click(cx.listener(|_, _, _, cx| cx.open_url("https://cli.github.com")))))
                .into_any_element();
        }
        let words = follow.query.read(cx).value().trim().to_lowercase();
        let known = |repo: &str| follow.room.is_none() && self.github.lines.iter().any(|line| line.repo.eq_ignore_ascii_case(repo));
        let here = self.repo_here().filter(|repo| !known(repo));
        let own = follow.choices.iter().flatten().filter(|choice| !known(&choice.repo) && here.as_deref() != Some(&choice.repo) && (words.is_empty() || choice.repo.to_lowercase().contains(&words) || choice.about.to_lowercase().contains(&words)));
        let row = |at: usize, repo: &str, about: String| {
            let name = repo.to_owned();
            pressable(("choice", at), repo.to_owned()).flex().items_center().gap(px(12.)).px(px(8.)).py(px(8.)).border_t_1().border_color(c(LINE)).hover(|s| s.bg(c(TINT))).child(icon(glyph::GITHUB, 16.0, MUTED)).child(div().flex_1().min_w_0().child(div().truncate().child(repo.to_owned())).when(!about.is_empty(), |this| this.child(div().truncate().text_size(SMALL).text_color(c(MUTED)).child(about)))).on_click(cx.listener(move |this, _, window, cx| this.add_project(name.clone(), window, cx)))
        };
        let typed = agent_room_engine::github::repo_in(&words).is_some();
        let unread = follow.unread && !follow.adding;
        let again = follow.room.clone();
        let mut rows: Vec<Stateful<Div>> = here.iter().map(|repo| row(0, repo, "The project in this room’s folder".into())).collect();
        rows.extend(own.enumerate().map(|(at, choice)| row(at + 1, &choice.repo, if choice.private { format!("Private. {}", choice.about) } else { choice.about.clone() })));
        dialog(520., title, cx)
            .child(well(Input::new(&follow.query).aria_label("Project").prefix(icon(glyph::SEARCH, 14.0, MUTED))).mb(px(8.)))
            .children(follow.problem.clone().map(|problem| div().py(px(6.)).text_size(BASE).line_height(px(19.)).text_color(c(ASKS)).child(problem)))
            .when(unread, |this| this.child(div().flex().pt(px(2.)).pb(px(8.)).child(small("read-again", "Look again", true).child("Look again").on_click(cx.listener(move |this, _, window, cx| this.choose_project(again.clone(), window, cx))))))
            .child(if follow.adding {
                waiting("Reading the project…", self.beat).h(px(90.)).into_any_element()
            } else if follow.choices.is_none() && rows.is_empty() {
                waiting("Looking for your projects…", self.beat).h(px(90.)).into_any_element()
            } else if rows.is_empty() && unread && !typed {
                div().into_any_element()
            } else if rows.is_empty() {
                aside(if typed { "Press Enter to add it." } else { "None of your projects matches. Another one can be added by its address." }).py(px(12.)).into_any_element()
            } else {
                div().child(div().id("choices").max_h((window.viewport_size().height - px(230.)).max(px(100.)).min(window.viewport_size().height * 0.6)).overflow_y_scrollbar().children(rows)).into_any_element()
            })
            .when(!follow.adding, |this| {
                this.child(div().flex().pt(px(8.)).border_t_1().border_color(c(LINE)).child(quiet_with("new-repository", glyph::PLUS, "Create a new repository").on_click(cx.listener(|this, _, window, cx| {
                    let Some(Dialog::Follow(follow)) = &this.dialog else { return };
                    this.create_project(follow.room.clone(), None, window, cx);
                }))))
            })
            .into_any_element()
    }
}

/// A small choice that opens a menu, such as Open or Newest.
fn picker(id: &'static str, label: impl Into<SharedString>) -> Stateful<Div> {
    let label = label.into();
    pressable(id, label.clone()).flex().flex_none().items_center().gap(px(8.)).h(px(30.)).px(px(8.)).border_1().border_color(c(EDGE)).rounded(R_PART).text_size(BASE).text_color(c(SOFT)).hover(|s| s.border_color(c(EDGE_STRONG))).child(label).child(icon(glyph::CHEVRON_DOWN, 14.0, FAINT))
}

/// A line that says what an agent does now, with a way to stop it.
fn at_work(text: impl Into<SharedString>, beat: usize) -> Div {
    card().child(card_head().child(spinner(14.0, beat)).child(div().flex_1().min_w_0().child(text.into())))
}

fn sign(glyph: Glyph, color: u32) -> Div {
    div().flex_none().pt(px(2.)).child(icon(glyph, 14.0, color))
}

fn release_kind(release: &Release) -> Option<(&'static str, Hue)> {
    if release.draft {
        Some(("Draft", AMBER))
    } else if release.latest {
        Some(("Latest", GREEN))
    } else {
        release.pre.then_some(("Pre-release", GREY))
    }
}

fn title_of(repo: &str) -> String {
    short(repo).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn keeps_the_lines_that_were_typed() {
        assert_eq!(typed_lines("One\nTwo\n\nThree\n```\na\nb\n```\nFour"), "One  \nTwo\n\nThree  \n```\na\nb\n```\nFour");
        assert_eq!(typed_lines(""), "");
    }

    #[test]
    fn names_what_is_on_its_way() {
        assert_eq!(name_of(&Act::Comment { number: 12, text: "x".into() }), "comment12");
        assert_eq!(name_of(&Act::Apply), "apply");
    }

    #[test]
    fn orders_a_list() {
        let lines = [(3.0, 9.0, 0), (5.0, 5.0, 2), (4.0, 8.0, 2)];
        let order = |order: Order| {
            let mut list: Vec<&(f64, f64, u64)> = lines.iter().collect();
            order.put(&mut list, |line| *line);
            list.iter().map(|line| line.0 as u8).collect::<Vec<_>>()
        };
        assert_eq!(Order::ALL.map(order), [[5, 4, 3], [3, 4, 5], [3, 4, 5], [4, 5, 3]].map(|list| list.to_vec()));
    }

    #[test]
    fn says_when_in_few_words() {
        let day = 86_400_000.0;
        assert_eq!(when(now_ms() - 30.0 * 3_600_000.0), "yesterday");
        assert_eq!(when(now_ms() - 10.2 * day), "10 days ago");
        assert_eq!((plural(1, "comment", "comments"), plural(3725, "download", "downloads")), ("1 comment".into(), "3,725 downloads".into()));
    }

    #[test]
    fn reads_the_colour_of_a_label() {
        assert_eq!(hue(&Label { name: "bug".into(), color: "d73a4a".into() }), 0xd73a4a);
        assert_eq!(hue(&Label { name: "x".into(), color: "?".into() }), FAINT);
    }
}
