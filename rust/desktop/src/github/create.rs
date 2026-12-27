//! Making a repository on GitHub for a room whose folder has none yet, or for the app.

use crate::format::file_size;
use super::*;
use crate::menu::tick;
use crate::setup::field;
use crate::window::mono;
use agent_room_engine::github::{Created, First, NewRepo, Why, repo_name};

/// How many files that stay here are named one by one.
const NAMED: usize = 5;
/// The name of this job among the others that are on their way to GitHub.
const JOB: &str = "create";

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
    problem: Option<String>,
}

impl Create {
    /// The folder is being looked through.
    pub(super) fn reads(&self) -> bool {
        self.first.is_none() && self.problem.is_none()
    }
}

/// What goes to GitHub, in the words of the form.
fn what_goes(first: &First) -> String {
    match first {
        First { folder: None, .. } => "It starts with a README. Nothing goes there from this PC.".into(),
        First { commits: 0, files: 0, .. } => "The folder is empty, so it starts with a README.".into(),
        First { commits: 0, files, bytes, .. } => format!("{}, {}, as the first version.", plural(*files, "file", "files"), file_size(*bytes)),
        First { commits, branch, .. } => format!("{} on {branch}.", plural(*commits as u64, "commit", "commits")),
    }
}

fn why_not(why: Why) -> &'static str {
    match why {
        Why::Private => "looks like passwords or keys",
        Why::Large => "over 100 MB",
        Why::OwnProject => "a Git project of its own",
        Why::Packages => "can be made again",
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
        self.open_dialog(Dialog::Create(Create { room, into, name, about, public: false, first: None, problem: None }), window, cx);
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
        if !self.github.sending.insert(JOB.into()) {
            return;
        }
        create.problem = None;
        let (room, into, asked) = (create.room.clone(), create.into.clone(), create.name.clone());
        let new = NewRepo { name: create.name.read(cx).value().to_string(), about: create.about.read(cx).value().to_string(), public: create.public };
        let of = room.clone();
        let sends = into.is_some();
        let job = move |hub: &Hub| match (into, &room) {
            (Some(repo), Some(room)) => hub.send_first(room).map(|()| Created { repo, problem: None }),
            _ => hub.create(room.as_deref(), &new),
        };
        self.with_hub(window, cx, job, move |this, made, window, cx| {
            this.github.sending.remove(JOB);
            // The user may have closed the form meanwhile, and even opened it for something else.
            let open = matches!(&this.dialog, Some(Dialog::Create(create)) if create.name == asked);
            match made {
                Ok(made) => {
                    if open {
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
                    Some(Dialog::Create(create)) if open => create.problem = Some(problem.to_string()),
                    _ => this.tell(problem.to_string(), cx),
                },
            }
            cx.notify();
        });
        self.start_clock(window, cx);
        cx.notify();
    }

    pub fn render_create(&self, create: &Create, window: &Window, cx: &Context<Self>) -> AnyElement {
        let title = if create.into.is_some() { "Send this folder to GitHub" } else { "Create a repository on GitHub" };
        let making = self.sending(JOB);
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
        let ready = !making && (create.into.is_some() || !name.is_empty());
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
            .child(div().text_color(c(SOFT)).child(what_goes(first)))
            .when(first.part, |this| this.child(aside("This room’s folder is only a part of the project. All of the project goes.").mt(px(4.))))
            .when(first.waiting > 0, |this| this.child(aside(format!("{} committed yet, so {} on this PC for now.", plural(first.waiting as u64, "changed file isn’t", "changed files aren’t"), if first.waiting == 1 { "it stays" } else { "they stay" })).mt(px(4.))))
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
        let label = match (create.into.is_some(), making) {
            (true, false) => "Send",
            (true, true) => "Sending…",
            (false, false) => "Create repository",
            (false, true) => "Creating…",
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
                                Some(repo) => div().flex().flex_col().gap(px(16.)).child(aside(format!("{repo} is still empty. This sends the project there, for everyone who can see it."))),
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
                    .child(button("make-repository", label, true).child(label).when(!ready, |this| this.opacity(0.5)).when(ready, |this| this.on_click(cx.listener(|this, _, window, cx| this.make_repository(window, cx))))),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn says_what_goes() {
        let folder = Some("C:\\shop".to_owned());
        let said = |first: First| what_goes(&first);
        assert_eq!(said(First { folder: folder.clone(), files: 1, bytes: 2048, ..Default::default() }), "1 file, 2 KB, as the first version.");
        assert_eq!(said(First { folder: folder.clone(), files: 2140, bytes: 5_000_000, ..Default::default() }), "2,140 files, 4.8 MB, as the first version.");
        assert_eq!(said(First { folder: folder.clone(), commits: 38, branch: "main".into(), ..Default::default() }), "38 commits on main.");
        assert!(said(First { folder, ..Default::default() }).starts_with("The folder is empty"));
        assert!(said(First::default()).starts_with("It starts with a README."));
    }
}
