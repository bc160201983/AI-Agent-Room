//! Making a repository on GitHub for a room whose folder has none yet, or for the app.

use crate::format::file_size;
use super::*;
use crate::menu::tick;
use crate::setup::field;
use crate::window::{mono, small_button};
use agent_room_engine::github::{ADVISED, Created, First, Heavy, MOST, NewRepo, PART, Why, repo_name};
use std::collections::BTreeSet;

/// How many files that stay here are named one by one.
const NAMED: usize = 5;
/// How many large folders and files are shown beside each other.
const SHOWN: usize = 8;
/// The name of this job for a room among the others that are on their way to GitHub.
fn job_of(room: Option<&str>) -> String {
    format!("{JOB} {}", room.unwrap_or_default())
}

const JOB: &str = "create project";

/// What the user chose in the list of large folders and files.
#[derive(Default)]
struct Ticks {
    /// These stay out.
    without: BTreeSet<String>,
    /// These folders are open in the list.
    opened: BTreeSet<String>,
}

/// The question what stays out of Git when a large folder is made ready for agents side by side.
pub struct Ready {
    first: First,
    /// Up to so many bytes can go.
    most: u64,
    /// What the user left out when they were asked before. It isn't in the list any more.
    before: Vec<String>,
    /// What is committed goes to GitHub later, with the branch of the workstream.
    goes: bool,
    ticks: Ticks,
}

/// The form of a new repository.
pub struct Create {
    /// The room that is connected to it, and whose folder goes there.
    room: Option<String>,
    /// The empty repository that the folder belongs to already. Then only the folder goes there.
    into: Option<String>,
    name: Entity<InputState>,
    about: Entity<InputState>,
    public: bool,
    /// What would go there. None while the folder is read.
    first: Option<First>,
    /// The large folders and files that the user leaves on this PC.
    ticks: Ticks,
    problem: Option<String>,
}

impl Create {
    /// The folder is being looked through.
    pub(super) fn reads(&self) -> bool {
        self.first.is_none() && self.problem.is_none()
    }
}

/// The folder that something is in.
fn above(name: &str) -> Option<&str> {
    name.rsplit_once('/').map(|(folder, _)| folder)
}

/// Whether the user leaves out one of the folders that something is in.
fn goes_with(name: &str, without: &BTreeSet<String>) -> bool {
    std::iter::successors(above(name), |name| above(name)).any(|folder| without.contains(folder))
}

/// How many files and bytes go to GitHub without what the user leaves out.
fn what_is_left(first: &First, without: &BTreeSet<String>) -> (usize, u64) {
    let out = first.heavy.iter().filter(|one| without.contains(&one.name) && !goes_with(&one.name, without));
    out.fold((first.files, first.bytes), |(files, bytes), one| (files.saturating_sub(one.files), bytes.saturating_sub(one.bytes)))
}

/// How much of a folder the user leaves out without leaving out the folder itself.
fn less(name: &str, heavy: &[Heavy], without: &BTreeSet<String>) -> u64 {
    let inside = format!("{name}/");
    heavy.iter().filter(|one| one.name.starts_with(&inside) && without.contains(&one.name) && !goes_with(&one.name, without)).map(|one| one.bytes).sum()
}

/// Where the list notes that all of what is in a folder is shown. No name ends like this.
fn all_of(inside: Option<&str>) -> String {
    format!("{}/", inside.unwrap_or_default())
}

/// A row in the list of large things.
#[derive(Debug, PartialEq)]
enum Row<'a> {
    One(&'a Heavy),
    /// So many more are in the same folder. A click shows them.
    More(usize, String),
}

/// What the list of large things shows, each with how deep it is.
fn listed<'a>(heavy: &'a [Heavy], opened: &BTreeSet<String>) -> Vec<(usize, Row<'a>)> {
    fn add<'a>(heavy: &'a [Heavy], inside: Option<&str>, depth: usize, opened: &BTreeSet<String>, rows: &mut Vec<(usize, Row<'a>)>) {
        let here: Vec<&Heavy> = heavy.iter().filter(|one| above(&one.name) == inside).collect();
        let shown = if opened.contains(&all_of(inside)) { here.len() } else { SHOWN };
        for one in here.iter().take(shown) {
            rows.push((depth, Row::One(one)));
            if opened.contains(&one.name) {
                add(heavy, Some(&one.name), depth + 1, opened, rows);
            }
        }
        if here.len() > shown {
            rows.push((depth, Row::More(here.len() - shown, all_of(inside))));
        }
    }
    let mut rows = vec![];
    add(heavy, None, 0, opened, &mut rows);
    rows
}

/// Whether a folder has more than `most` also without everything in the list.
fn out_of_reach(first: &First, most: u64) -> bool {
    what_is_left(first, &first.heavy.iter().map(|one| one.name.clone()).collect()).1 > most
}

/// What helps when the list alone doesn't.
fn unlisted(first: &First, most: u64) -> &'static str {
    match first.heavy.is_empty() {
        true => " Nothing in it is large by itself. Name what should stay on this PC in .gitignore, such as *.mp4, then open this form again.",
        false if out_of_reach(first, most) => " The list has only what is large by itself. Name the rest in .gitignore, such as *.mp4, then open this form again.",
        false => "",
    }
}

/// The tick of a folder that goes only in part.
fn partly() -> Div {
    tick(false, false).border_color(c(ACCENT)).child(div().w(px(7.)).h(px(2.)).bg(c(ACCENT)))
}

/// What goes to GitHub, in the words of the form.
fn what_goes(first: &First) -> String {
    match first {
        First { folder: None, .. } => "It starts with a README. Nothing goes there from this PC.".into(),
        First { commits: 0, files: 0, heavy, .. } if !heavy.is_empty() => "You leave out everything, so it starts with a README.".into(),
        First { commits: 0, files: 0, .. } => "The folder is empty, so it starts with a README.".into(),
        First { commits: 0, files, bytes, .. } => format!("{}, {}, as the first version.", plural(*files, "file", "files"), file_size(*bytes)),
        First { commits, branch, bytes, .. } => format!("{} on {branch}{}.", plural(*commits as u64, "commit", "commits"), if *bytes > 0 { format!(", {}", file_size(*bytes)) } else { String::new() }),
    }
}

fn why_not(why: Why) -> &'static str {
    match why {
        Why::Private => "looks like passwords or keys",
        Why::Large => "over 100 MB",
        Why::OwnProject => "a Git project of its own",
        Why::Packages => "can be made again",
        Why::Chosen => "you leave it out",
    }
}

impl RoomWindow {
    /// Opens the form for a new repository.
    pub(super) fn create_project(&mut self, room: Option<String>, into: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.github.there {
            return self.with_hub(window, cx, |hub| Ok(hub.there()), move |this, there, window, cx| {
                this.github.there = there.unwrap_or_default();
                // The user may have gone on to something else meanwhile.
                if !matches!(this.dialog, None | Some(Dialog::Follow(_))) {
                    return cx.notify();
                }
                // Without it, that dialog says how to get GitHub's program.
                if this.github.there { this.create_project(room, into, window, cx) } else { this.choose_project(room, window, cx) }
            });
        }
        let line = |hint: &'static str, window: &mut Window, cx: &mut Context<Self>| cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        let (name, about) = (line("Name", window, cx), line("What it is, in a few words", window, cx));
        cx.subscribe(&name, |_, _, event: &InputEvent, cx| if matches!(event, InputEvent::Change) { cx.notify() }).detach();
        self.open_dialog(Dialog::Create(Create { room, into, name, about, public: false, first: None, ticks: Ticks::default(), problem: None }), window, cx);
        self.read_first(window, cx);
    }

    /// Finds out what would go to GitHub from the room.
    fn read_first(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Create(create)) = &mut self.dialog else { return };
        (create.first, create.problem) = (None, None);
        let (room, asked) = (create.room.clone(), create.name.clone());
        self.with_hub(window, cx, move |hub| hub.first(room.as_deref()), move |this, first, window, cx| {
            let Some(Dialog::Create(create)) = this.dialog.as_mut().filter(|dialog| matches!(dialog, Dialog::Create(create) if create.name == asked)) else { return };
            match first {
                Ok(first) => {
                    if create.name.read(cx).value().is_empty() {
                        create.name.update(cx, |state, cx| state.set_value(first.name.clone(), window, cx));
                    }
                    if create.into.is_none() {
                        create.name.update(cx, |state, cx| state.focus(window, cx));
                    }
                    // The folder may have changed since it was last looked through.
                    create.ticks.without.retain(|name| first.heavy.iter().any(|one| one.name == *name));
                    create.first = Some(first);
                }
                Err(problem) => create.problem = Some(problem.to_string()),
            }
            cx.notify();
        });
        self.start_clock(window, cx);
        cx.notify();
    }

    fn make_repository(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Create(create)) = &mut self.dialog else { return };
        let name = job_of(create.room.as_deref());
        if !self.github.sending.insert(name.clone()) {
            return;
        }
        create.room.as_ref().and_then(|room| self.github.unsent.remove(room));
        create.problem = None;
        let (room, into, asked) = (create.room.clone(), create.into.clone(), create.name.clone());
        let new = NewRepo { name: create.name.read(cx).value().to_string(), about: create.about.read(cx).value().to_string(), public: create.public, without: create.ticks.without.iter().cloned().collect() };
        let of = room.clone();
        let sends = into.is_some();
        let job = move |hub: &Hub| match (into, &room) {
            (Some(repo), Some(room)) => hub.send_first(room, &new.without).map(|()| Created { repo, problem: None }),
            _ => hub.create(room.as_deref(), &new),
        };
        self.with_hub(window, cx, job, move |this, made, window, cx| {
            this.github.sending.remove(&name);
            // Nobody may be looking when it ends, so the room's panel says it too.
            let problem = match &made {
                Ok(made) => made.problem.clone(),
                Err(problem) => Some(problem.to_string()),
            };
            this.github.unsent.extend(of.clone().zip(problem));
            // The user may have closed the form meanwhile, and even opened it for something else.
            let open = matches!(&this.dialog, Some(Dialog::Create(create)) if create.name == asked);
            match made {
                Ok(made) => {
                    // The user may have opened the form for the same room again.
                    if open || of.is_some() && matches!(&this.dialog, Some(Dialog::Create(create)) if create.room == of) {
                        this.close_dialog(window, cx);
                    }
                    this.tell(match &made.problem {
                        Some(problem) => format!("{} is on GitHub, but not everything worked. {problem}", made.repo),
                        None if sends => format!("Sent to {}.", made.repo),
                        None => format!("Made {} on GitHub.", made.repo),
                    }, cx);
                    this.github.beside = None;
                    this.look_for_repo(window, cx);
                    if of.is_some() { this.read_github(window, cx) } else { this.open_project(&made.repo, window, cx) }
                }
                Err(problem) => match &mut this.dialog {
                    Some(Dialog::Create(create)) if open => {
                        create.problem = Some(problem.to_string());
                        if sends {
                            // The files may be committed by now, and then nothing can be left out any more. So it looks again.
                            create.first = None;
                        }
                    }
                    _ => this.tell(problem.to_string(), cx),
                },
            }
            if sends {
                // Some of it may have arrived.
                this.read_beside(window, cx);
            }
            cx.notify();
        });
        self.start_clock(window, cx);
        cx.notify();
    }

    /// Which part of a folder is on its way to GitHub, and how many there are.
    fn part_of(&self, folder: Option<&str>) -> Option<(usize, usize)> {
        self.engine.as_ref()?.hub().ok()?.part(folder?)
    }

    /// What the open room is sending to GitHub now, in words.
    pub(super) fn sends_here(&self) -> Option<String> {
        let room = self.room();
        self.sending(&job_of(Some(&room.id))).then(|| match self.part_of(room.workspace_path.as_deref()) {
            Some((part, of)) => format!("Sending part {part} of {of} to GitHub…"),
            None => "Sending to GitHub…".into(),
        })
    }

    /// Whether a project is on its way to GitHub, from any room.
    pub fn sends_project(&self) -> bool {
        self.github.sending.iter().any(|one| one.starts_with(JOB))
    }

    /// The list of large things that is open now.
    fn ticks(&mut self) -> Option<&mut Ticks> {
        match &mut self.dialog {
            Some(Dialog::Create(create)) => Some(&mut create.ticks),
            Some(Dialog::Ready(ready)) => Some(&mut ready.ticks),
            _ => None,
        }
    }

    /// What is large in the folder. The user can leave it on this PC. `goes` says what a tick means.
    fn large_things(&self, ticks: &Ticks, first: &First, goes: &str, making: bool, cx: &Context<Self>) -> Div {
        let place = goes;
        let rows = listed(&first.heavy, &ticks.opened).into_iter().enumerate().map(|(at, (depth, row))| {
            let line = div().flex().items_center().gap(px(8.)).min_h(px(32.)).pl(px(12. + 20. * depth as f32)).pr(px(12.)).when(at > 0, |this| this.border_t_1().border_color(c(LINE)));
            let one = match row {
                Row::One(one) => one,
                Row::More(more, all) => {
                    let label = format!("Show {more} more");
                    return line.child(quiet(SharedString::from(format!("more-{all}")), label).ml(px(-8.)).on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(ticks) = this.ticks() {
                            ticks.opened.insert(all.clone());
                        }
                        cx.notify();
                    })));
                }
            };
            let name = one.name.clone();
            let short = name.rsplit('/').next().unwrap_or_default().to_owned();
            let along = goes_with(&name, &ticks.without);
            let goes = !along && !ticks.without.contains(&name);
            let inside = one.folder && first.heavy.iter().any(|other| above(&other.name) == Some(name.as_str()));
            let open = ticks.opened.contains(&name);
            let less = if goes { less(&name, &first.heavy, &ticks.without) } else { 0 };
            let size = if less > 0 { format!("{} of {}", file_size(one.bytes.saturating_sub(less)), file_size(one.bytes)) } else { file_size(one.bytes) };
            let (chosen, opened) = (name.clone(), name.clone());
            line.child(
                pressable(SharedString::from(format!("large-{name}")), SharedString::from(format!("{name}, {size}, {place}")))
                    .role(Role::CheckBox)
                    .aria_toggled(if less > 0 { Toggled::Mixed } else if goes { Toggled::True } else { Toggled::False })
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(if less > 0 { partly() } else { tick(goes, false) })
                    .child(div().min_w_0().truncate().font_family(mono(cx)).font_weight(CODE).text_size(SMALL).text_color(c(if goes { SOFT } else { MUTED })).child(if one.folder { format!("{short}/") } else { short }))
                    .when(along, |this| this.opacity(0.5))
                    .when(!along && !making, |this| {
                        this.on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(ticks) = this.ticks() {
                                let inside = format!("{chosen}/");
                                let before = ticks.without.len();
                                // A full tick means all of it, so what was left out inside comes back too.
                                ticks.without.retain(|name| *name != chosen && !name.starts_with(&inside));
                                if ticks.without.len() == before {
                                    ticks.without.insert(chosen.clone());
                                }
                            }
                            cx.notify();
                        }))
                    }),
            )
            .child(div().flex_none().text_size(SMALL).text_color(c(MUTED)).child(size))
            .child(div().w(px(24.)).flex_none().when(inside, |this| {
                this.child(small_button(SharedString::from(format!("inside-{name}")), if open { glyph::CHEVRON_DOWN } else { glyph::CHEVRON_RIGHT }, 14.0, format!("{} what is in {name}", if open { "Hide" } else { "Show" })).on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(ticks) = this.ticks()
                        && !ticks.opened.remove(&opened)
                    {
                        ticks.opened.insert(opened.clone());
                    }
                    cx.notify();
                })))
            }))
        });
        card().children(rows)
    }

    /// Asks what stays out of Git, because the folder is large and each agent gets a copy of it.
    pub fn ask_what_stays(&mut self, first: First, most: u64, before: Vec<String>, goes: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.open_dialog(Dialog::Ready(Ready { first, most, before, goes, ticks: Ticks::default() }), window, cx);
    }

    pub fn render_ready(&self, ready: &Ready, window: &Window, cx: &Context<Self>) -> AnyElement {
        let Ready { first, most, before, goes, ticks } = ready;
        let (files, bytes) = what_is_left(first, &ticks.without);
        let over = bytes > *most;
        let chosen: Vec<String> = before.iter().chain(&ticks.without).cloned().collect();
        dialog(500., "This folder is large", cx)
            .child(aside(format!("Each agent gets its own copy of what is in Git. Take the tick away from what agents don’t need, such as downloads, builds and the files of a game. It stays where it is, and the app adds it to .gitignore. {}", if *goes { "What you commit goes to GitHub with the new branch when the work starts." } else { "This needs no GitHub, and nothing leaves this PC." })))
            .child(
                div().mt(px(12.)).child(
                    div()
                        .id("ready-form")
                        // The heading and the buttons stay in the window, however low it is.
                        .max_h((window.viewport_size().height - px(290.)).max(px(120.)))
                        .overflow_y_scrollbar()
                        .when(!first.heavy.is_empty(), |this| this.child(self.large_things(ticks, first, "goes into Git", false, cx))),
                ),
            )
            .child(div().mt(px(12.)).text_color(c(SOFT)).child(format!("{}, {}, for each agent.", plural(files, "file", "files"), file_size(bytes))))
            .when(over, |this| this.child(div().mt(px(8.)).text_size(SMALL).line_height(px(18.)).text_color(c(ASKS)).child(format!("The app commits at most {} at once. Leave out at least {} more.{}", file_size(*most), file_size(bytes - most), unlisted(first, *most)))))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .mt(px(16.))
                    .child(button("not-ready", "Cancel", false).child("Cancel").on_click(cx.listener(|this, _, window, cx| this.close_dialog(window, cx))))
                    .child(button("make-ready", "Commit", true).child("Commit").when(over, |this| this.opacity(0.5)).when(!over, |this| {
                        this.on_click(cx.listener(move |this, _, window, cx| {
                            this.close_dialog(window, cx);
                            this.ready_folder(Some(chosen.clone()), window, cx);
                        }))
                    })),
            )
            .into_any_element()
    }

    pub fn render_create(&self, create: &Create, window: &Window, cx: &Context<Self>) -> AnyElement {
        let title = if create.into.is_some() { "Send this folder to GitHub" } else { "Create a repository on GitHub" };
        let making = self.sending(&job_of(create.room.as_deref()));
        let told = |problem: String| div().text_size(BASE).line_height(px(19.)).text_color(c(ASKS)).child(problem);
        let Some(first) = &create.first else {
            return dialog(500., title, cx)
                .child(match create.problem.clone() {
                    Some(problem) => div().child(told(problem)).child(div().flex().justify_end().mt(px(16.)).child(button("look-again", "Try again", false).child("Try again").on_click(cx.listener(|this, _, window, cx| this.read_first(window, cx))))),
                    None => waiting(if create.room.is_some() { "Looking through the folder…" } else { "Asking GitHub…" }, self.beat).h(px(90.)),
                })
                .into_any_element();
        };
        let typed = create.name.read(cx).value();
        let name = repo_name(&typed);
        let (files, bytes) = what_is_left(first, &create.ticks.without);
        let over = bytes > MOST;
        let ready = !making && !over && (create.into.is_some() || !name.is_empty());
        let form = |this: Div| {
            let sees = |public: bool, label: &'static str, about: &'static str| {
                pressable(label, label)
                    .role(Role::RadioButton)
                    .flex()
                    .gap(px(8.))
                    .py(px(4.))
                    .child(div().pt(px(2.)).child(tick(create.public == public, true)))
                    .child(div().flex_1().min_w_0().text_color(c(SOFT)).child(label).child(aside(about)))
                    .when(!making, |this| this.on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(Dialog::Create(create)) = &mut this.dialog {
                            create.public = public;
                        }
                        cx.notify();
                    })))
            };
            this.child(
                field("Name")
                    .child(well(Input::new(&create.name).aria_label("Name").disabled(making).prefix(div().flex_none().text_color(c(MUTED)).child(format!("{} /", first.me)))))
                    // GitHub changes what it doesn't take in a name.
                    .when(!name.is_empty() && name != typed.trim(), |this| this.child(aside(format!("It becomes {}/{name}.", first.me)).mt(px(6.)))),
            )
            .child(field("Description").child(well(Input::new(&create.about).aria_label("Description").disabled(making))))
            .child(
                field("Who can see it")
                    .child(sees(false, "Private", "Only you, and the people you invite."))
                    .child(sees(true, "Public", if first.folder.is_some() { "Everyone can read it, also the name and email address in its commits." } else { "Everyone can read it." })),
            )
        };
        let more = first.left_out.len().saturating_sub(NAMED);
        let goes = field("What goes there")
            .children(first.folder.clone().map(|folder| div().truncate().font_family(mono(cx)).font_weight(CODE).text_size(SMALL).text_color(c(MUTED)).mb(px(4.)).child(folder)))
            .child(div().text_color(c(SOFT)).child(what_goes(&First { files, bytes, ..first.clone() })))
            .when(first.part, |this| this.child(aside("This room’s folder is only a part of the project. All of the project goes.").mt(px(4.))))
            .when(first.waiting > 0, |this| this.child(aside(format!("{} committed yet, so {} on this PC for now.", plural(first.waiting as u64, "changed file isn’t", "changed files aren’t"), if first.waiting == 1 { "it stays" } else { "they stay" })).mt(px(4.))))
            .when(!first.heavy.is_empty(), |this| {
                this.child(aside("This is large for GitHub, which works best below 1 GB. Take the tick away from what should stay on this PC, such as downloads, builds and the files of a game. The app adds it to .gitignore.").mt(px(8.)).mb(px(4.)))
                    .child(self.large_things(&create.ticks, first, "goes to GitHub", making, cx))
            })
            .when(over, |this| this.child(div().mt(px(8.)).text_size(SMALL).line_height(px(18.)).text_color(c(ASKS)).child(format!("GitHub asks for less than 10 GB in a repository. Leave out at least {} more.{}", file_size(bytes - MOST), unlisted(first, MOST)))))
            .when(create.into.is_some() && first.commits > 0 && bytes > ADVISED, |this| this.child(aside("These files are committed already, so nothing can be left out here.").mt(px(8.))))
            .when(!over && bytes > PART, |this| this.child(aside("It goes up in parts, one after the other. That can take a while. You can close this form meanwhile, but leave the app running.").mt(px(8.))))
            .when(!first.left_out.is_empty(), |this| {
                this.child(aside("These stay on this PC. The app adds them to .gitignore.").mt(px(8.)).mb(px(4.)))
                    .child(card().children(first.left_out.iter().take(NAMED).enumerate().map(|(at, one)| {
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .min_h(px(28.))
                            .px(px(12.))
                            .when(at > 0, |this| this.border_t_1().border_color(c(LINE)))
                            .child(div().flex_1().min_w_0().truncate().font_family(mono(cx)).font_weight(CODE).text_size(SMALL).text_color(c(SOFT)).child(one.name.clone()))
                            .child(div().flex_none().text_size(SMALL).text_color(c(MUTED)).child(why_not(one.why)))
                    })))
                    .when(more > 0, |this| this.child(aside(format!("And {}.", plural(more as u64, "more", "more"))).mt(px(4.))))
            })
            .when(create.public && first.folder.is_some(), |this| this.child(aside("The app knows files with passwords by their names. It doesn’t look for passwords inside other files.").mt(px(8.))));
        let part = self.part_of(first.folder.as_deref().filter(|_| making));
        let label: SharedString = match (create.into.is_some(), making, part) {
            (_, true, Some((part, of))) => format!("Sending part {part} of {of}…").into(),
            (true, false, _) => "Send".into(),
            (true, true, _) => "Sending…".into(),
            (false, false, _) => "Create repository".into(),
            (false, true, _) => "Creating…".into(),
        };
        dialog(500., title, cx)
            .child(
                // The scrolling part gets as high as the box around it, so it has one of its own.
                div().child(
                    div()
                        .id("create-form")
                        // The heading and the buttons stay in the window, however low it is.
                        .max_h((window.viewport_size().height - px(190.)).max(px(120.)))
                        .overflow_y_scrollbar()
                        .child(
                            match &create.into {
                                Some(repo) => div().flex().flex_col().gap(px(16.)).child(aside(if first.begun {
                                    format!("{repo} has only some parts of this project. This sends the rest, for everyone who can see it.")
                                } else {
                                    format!("{repo} is still empty. This sends the project there, for everyone who can see it.")
                                })),
                                None => form(div().flex().flex_col().gap(px(16.))),
                            }
                            .child(goes),
                        ),
                ),
            )
            .children(create.problem.clone().map(|problem| told(problem).mt(px(12.))))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .mt(px(16.))
                    .child(button("no-repository", "Cancel", false).child(if making { "Close" } else { "Cancel" }).on_click(cx.listener(|this, _, window, cx| this.close_dialog(window, cx))))
                    .child(button("make-repository", label.clone(), true).child(label).when(!ready, |this| this.opacity(0.5)).when(ready, |this| this.on_click(cx.listener(|this, _, window, cx| this.make_repository(window, cx))))),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn counts_what_is_left_out_once() {
        let one = |name: &str, bytes: u64, files: usize| Heavy { name: name.into(), bytes, files, folder: files > 1 };
        let heavy = vec![one("game", 900, 90), one("game/data", 800, 80), one("game/data/a.pak", 500, 1), one("art", 60, 6), one("film.mkv", 30, 1)];
        let first = First { files: 100, bytes: 1000, heavy, ..Default::default() };
        let names = |all: &[&str]| all.iter().map(|name| (*name).to_owned()).collect::<BTreeSet<_>>();
        let left = |without: &[&str]| what_is_left(&first, &names(without));
        assert_eq!((left(&[]), left(&["game/data", "film.mkv"])), ((100, 1000), (19, 170)));
        // What is in a folder that stays isn't counted again.
        assert_eq!(left(&["game", "game/data", "game/data/a.pak"]), (10, 100));

        let rows = |opened: &[&str]| listed(&first.heavy, &names(opened)).into_iter().map(|(depth, row)| match row { Row::One(one) => format!("{depth} {}", one.name), Row::More(more, _) => format!("{depth} +{more}") }).collect::<Vec<_>>();
        assert_eq!(rows(&["game/data"]), ["0 game", "0 art", "0 film.mkv"]);
        assert_eq!(rows(&["game", "game/data"]), ["0 game", "1 game/data", "2 game/data/a.pak", "0 art", "0 film.mkv"]);
        let many: Vec<Heavy> = (0..11).map(|n| one(&format!("f{n}"), 10, 1)).collect();
        assert_eq!(listed(&many, &names(&[])).last(), Some(&(0, Row::More(3, "/".into()))));
        // Every one of them can be reached.
        assert_eq!(listed(&many, &names(&["/"])).len(), 11);
        // A folder of which only a part goes.
        assert_eq!([less("game", &first.heavy, &names(&["game/data", "game/data/a.pak"])), less("game", &first.heavy, &names(&["art"]))], [800, 0]);
        let clips = First { files: 300, bytes: 300 * (40 << 20), ..Default::default() };
        assert!(out_of_reach(&clips, MOST) && !out_of_reach(&first, MOST));
        // Without a list nothing speaks of one.
        assert!(unlisted(&clips, MOST).starts_with(" Nothing in it is large by itself.") && unlisted(&first, MOST).is_empty());
    }

    #[test]
    fn says_what_goes() {
        let folder = Some("C:\\shop".to_owned());
        let said = |first: First| what_goes(&first);
        assert_eq!(said(First { folder: folder.clone(), files: 1, bytes: 2048, ..Default::default() }), "1 file, 2 KB, as the first version.");
        assert_eq!(said(First { folder: folder.clone(), files: 2140, bytes: 5_000_000, ..Default::default() }), "2,140 files, 4.8 MB, as the first version.");
        assert_eq!(said(First { folder: folder.clone(), commits: 38, branch: "main".into(), ..Default::default() }), "38 commits on main.");
        assert_eq!(said(First { folder: folder.clone(), commits: 17, branch: "main".into(), bytes: 3 << 30, ..Default::default() }), "17 commits on main, 3.0 GB.");
        let all = vec![Heavy { name: "film".into(), bytes: 3 << 30, files: 9, folder: true }];
        assert_eq!(said(First { folder: folder.clone(), heavy: all, ..Default::default() }), "You leave out everything, so it starts with a README.");
        assert!(said(First { folder, ..Default::default() }).starts_with("The folder is empty"));
        assert!(said(First::default()).starts_with("It starts with a README."));
    }
}
