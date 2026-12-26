//! What was begun but not started: workstreams whose form was closed, and new rooms that nobody has written in. Closing
//! one of them asks whether it stays as a draft.

use crate::glyphs as glyph;
use crate::icons::{sign, tile};
use crate::menu::button;
use crate::sidebar::row;
use crate::theme::*;
use crate::window::{Dialog, RoomWindow, named, question, small_button, tip};
use agent_room_core::model::*;
use agent_room_engine::attachments::StreamDraft;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::sync::Arc;

/// What the window asks about.
#[derive(Clone, Debug, PartialEq)]
pub enum Keep {
    /// The form of a workstream closes with something written in it.
    Stream,
    /// The draft of a workstream is to be deleted, by its ID.
    Drop(String),
    /// A new room closes, by its ID, and this opens instead.
    Room(String, Then),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Then {
    Room(String),
    New,
}

/// The room that was made last and that nobody has written in yet.
pub struct Fresh {
    /// As it was when it was made.
    made: Arc<Room>,
    /// The room that was open before.
    before: Option<String>,
}

impl Fresh {
    pub fn is(&self, room: &str) -> bool {
        self.made.id == room
    }
}

impl RoomWindow {
    // --- Rooms

    pub fn new_room(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dialog = None;
        // The new room that is open is still as good as new.
        if self.untouched(cx) {
            return if self.room_shows() { self.focus_prompt(window, cx) } else { self.show(self.open, window, cx) };
        }
        self.leave_new(Then::New, window, cx);
    }

    /// Opens a room because the user chose it. A new room that is left behind asks whether it stays, when something was
    /// done in it.
    pub fn visit(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(room) = self.rooms.get(at).map(|room| room.id.clone()) else { return };
        if at == self.open { self.show(at, window, cx) } else { self.leave_new(Then::Room(room), window, cx) }
    }

    /// Closes the open room, in which nobody has written yet, and goes back to where the user was.
    pub fn close_unused(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.room().id.clone();
        let before = self.fresh.as_ref().filter(|fresh| fresh.is(&open)).and_then(|fresh| fresh.before.clone()).filter(|room| self.place(room).is_some() && !self.dropping.contains(room));
        let Some(next) = before.or_else(|| self.order().into_iter().map(|at| self.rooms[at].id.clone()).find(|room| *room != open)) else { return };
        if self.fresh.as_ref().is_some_and(|fresh| fresh.is(&open)) {
            self.leave_new(Then::Room(next), window, cx);
        } else {
            self.open_dialog(Dialog::Keep(Keep::Room(open, Then::Room(next))), window, cx);
        }
    }

    /// Nobody has written in this room yet, and no agent works in it.
    pub fn unused(&self, room: &Room) -> bool {
        room.nobody_wrote() && !self.live.busy(&room.id) && !self.live.answering.contains(&room.id)
    }

    /// The same, and there is another one to go to.
    pub fn can_close_unused(&self, room: &Room) -> bool {
        self.order().len() > 1 && self.unused(room)
    }

    /// The open room is new, and neither its settings were changed nor anything was written in it.
    pub fn untouched(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(fresh) = &self.fresh else { return false };
        let room = self.room();
        if !self.is_fresh(&room) || room.changed_since(&fresh.made) || self.saving.contains(&room.id) {
            return false;
        }
        // A file is still being read, or a name or something in the side panel is being written.
        let renamed = self.browse.renaming.as_ref().is_some_and(|name| {
            let name = name.read(cx).value().trim().to_owned();
            !name.is_empty() && name != room.name
        });
        if self.writing.reading > 0 || renamed || self.fields.written_for(&room.id, cx) {
            return false;
        }
        if self.engine.as_ref().and_then(|engine| engine.hub().ok()).is_some_and(|hub| hub.chosen(&room)) {
            return false;
        }
        self.put_away_draft(cx);
        let waits = self.live.queues.get(&room.id).is_some_and(|queue| !queue.is_empty());
        let side = self.writing.side_drafts.get(&room.id).is_some_and(|text| !text.trim().is_empty());
        let runs = self.engine.as_ref().is_some_and(|engine| engine.in_terminal(&room.id));
        !waits && !side && !runs && self.drafts.get(&room.id).is_none_or(|draft| draft.is_empty())
    }

    /// This room was made a moment ago, and it wasn't asked about yet.
    fn is_fresh(&self, room: &Room) -> bool {
        self.fresh.as_ref().is_some_and(|fresh| fresh.is(&room.id)) && self.unused(room)
    }

    /// Goes somewhere else from the open room. A new one in which nothing was done goes away by itself, see `show`.
    fn leave_new(&mut self, then: Then, window: &mut Window, cx: &mut Context<Self>) {
        let room = self.room();
        if self.is_fresh(&room) && !self.untouched(cx) {
            return self.open_dialog(Dialog::Keep(Keep::Room(room.id.clone(), then)), window, cx);
        }
        self.go_on(then, None, window, cx);
    }

    /// `gone` is the room that the user leaves for good.
    fn go_on(&mut self, then: Then, gone: Option<Fresh>, window: &mut Window, cx: &mut Context<Self>) {
        match then {
            Then::Room(room) => {
                if let Some(at) = self.place(&room) {
                    self.show(at, window, cx);
                }
                if let Some(gone) = gone {
                    self.drop_room(gone, true, window, cx);
                }
            }
            Then::New => self.make_room(gone, window, cx),
        }
    }

    fn make_room(&mut self, gone: Option<Fresh>, window: &mut Window, cx: &mut Context<Self>) {
        let room = self.room();
        let (folder, locked) = (room.workspace_path.clone(), room.read_only_workspace);
        let name = format!("Room {}", self.rooms.len() + 1);
        self.work(window, cx, move |engine| Ok(engine.store.create_room(&name, folder, locked)?), move |this, made, window, cx| {
            let before = gone.as_ref().map_or(Some(room.id.clone()), |gone| gone.before.clone());
            this.fresh = Some(Fresh { made: made.clone(), before });
            this.add_room(made, window, cx);
            if let Some(gone) = gone {
                this.drop_room(gone, true, window, cx);
            }
        });
    }

    /// Deletes a new room that nobody has written in. `asked` means that the user said so. The engine looks once more,
    /// and the room only goes when that says so, see `room_gone`: everything about it is still here if it stays.
    pub fn drop_room(&mut self, gone: Fresh, asked: bool, window: &mut Window, cx: &mut Context<Self>) {
        const STAYS: &str = "That room stays, because something happened in it.";
        let made = gone.made;
        let id = made.id.clone();
        let Some(at) = self.place(&id) else { return };
        // Someone started work in it from a phone while the question stood here.
        if !self.unused(&self.rooms[at]) {
            return self.tell(STAYS.into(), cx);
        }
        // The list doesn't show it from now on, so nobody goes back into it meanwhile.
        self.dropping.insert(id.clone());
        let failed = id.clone();
        self.work_or(window, cx, move |engine| engine.drop_unused(&made.id, (!asked).then_some(&made)), move |this, gone, _, cx| {
            if !gone {
                this.dropping.remove(&id);
                this.tell(STAYS.into(), cx);
            }
        }, move |this, _, cx| {
            this.dropping.remove(&failed);
            cx.notify();
        });
    }

    // --- Workstreams

    /// The drafts of workstreams, the last one first.
    fn drafts_in_order(&self) -> Vec<(&String, &StreamDraft)> {
        let mut all: Vec<_> = self.stream_drafts.iter().collect();
        all.sort_by(|a, b| b.1.saved_at.total_cmp(&a.1.saved_at));
        all
    }

    pub fn draft_rows(&self, cx: &Context<Self>) -> Div {
        div().flex().flex_col().gap(px(1.)).children(self.drafts_in_order().into_iter().enumerate().map(|(at, (id, draft))| {
            let title = draft.title();
            let label = format!("Go on with {title}");
            let (open, gone) = (id.clone(), id.clone());
            named(row().id(("stream-draft", at)), &label.clone().into())
                .group("stream-draft")
                .relative()
                .role(Role::Button)
                .aria_label(label)
                .tab_index(0)
                .focus_visible(ring)
                .cursor_pointer()
                .hover(|s| s.bg(c(TINT)).text_color(c(TEXT)))
                .tooltip(tip("This workstream isn’t started. Click to go on with it."))
                .on_click(cx.listener(move |this, _, window, cx| this.open_draft(&open, window, cx)))
                .child(tile(glyph::WORKFLOW, GREY, 20.0))
                .child(div().flex_1().min_w_0().truncate().child(title.clone()))
                .child(sign("Draft", GREY))
                .child(small_button(("drop-draft", at), glyph::TRASH_2, 13.0, format!("Delete the draft {title}")).absolute().right(px(2.)).bg(c(HOVER)).opacity(0.0).group_hover("stream-draft", |s| s.opacity(1.0)).focus_visible(|s| ring(s).opacity(1.0)).on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.open_dialog(Dialog::Keep(Keep::Drop(gone.clone())), window, cx);
                })))
        }))
    }

    // --- The question

    pub fn render_keep(&self, keep: &Keep, cx: &Context<Self>) -> AnyElement {
        let known = self.setup.as_ref().is_some_and(|setup| setup.draft.is_some());
        let (title, words, no, yes) = match keep {
            Keep::Stream if known => ("Save your changes to this draft?".to_owned(), "The draft stays in the list either way.".to_owned(), "Discard changes", Some("Save draft")),
            Keep::Stream => ("Save this workstream as a draft?".into(), "You find it under Workstreams on the left, with everything you chose and wrote.".into(), "Discard", Some("Save as draft")),
            Keep::Drop(id) => (format!("Delete the draft {}?", self.stream_drafts.get(id).map_or_else(String::new, StreamDraft::title)), "What you chose and wrote for this workstream is lost.".into(), "Delete draft", None),
            Keep::Room(id, _) => (format!("Save {} as a draft?", self.place(id).map_or("this room", |at| &self.rooms[at].name)), "Nothing was sent in it yet. As a draft it stays under Rooms, with what you wrote and chose.".into(), "Discard", Some("Save as draft")),
        };
        let asked = keep.clone();
        question(title, words)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(px(8.))
                    .mt(px(20.))
                    .child(button("drop-it", no, false).child(no).on_click(cx.listener({
                        let asked = asked.clone();
                        move |this, _, window, cx| this.answer_keep(asked.clone(), false, window, cx)
                    })))
                    .child(button("go-on-editing", if yes.is_some() { "Keep editing" } else { "Cancel" }, yes.is_none()).child(if yes.is_some() { "Keep editing" } else { "Cancel" }).on_click(cx.listener(|this, _, window, cx| this.close_dialog(window, cx))))
                    .when_some(yes, |this, yes| this.child(button("save-draft", yes, true).child(yes).on_click(cx.listener(move |this, _, window, cx| this.answer_keep(asked.clone(), true, window, cx))))),
            )
            .into_any_element()
    }

    fn answer_keep(&mut self, keep: Keep, stays: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.dialog = None;
        match keep {
            Keep::Stream => {
                if stays {
                    self.keep_stream(cx);
                }
                self.close_setup(window, cx);
            }
            Keep::Drop(id) => {
                self.stream_drafts.remove(&id);
                self.focus_prompt(window, cx);
            }
            Keep::Room(id, then) => {
                let left = self.fresh.take().filter(|fresh| fresh.is(&id));
                let gone = left.or_else(|| Some(Fresh { made: self.rooms[self.place(&id)?].clone(), before: None })).filter(|_| !stays);
                self.go_on(then, gone, window, cx);
                if stays {
                    self.tell("Saved as a draft under Rooms".into(), cx);
                }
            }
        }
        self.typed(cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn knows_an_unused_room() {
        let made = Room { id: "a".into(), name: "Room 2".into(), updated_at: 5.0.into(), ..Default::default() };
        assert!(made.nobody_wrote() && !Room { updated_at: 9.0.into(), revision: Some(2.0.into()), ..made.clone() }.changed_since(&made));
        assert!(Room { workspace_path: Some("C:/shop".into()), ..made.clone() }.changed_since(&made));
        assert!(!Room { messages: vec![RoomMessage::default()], ..made.clone() }.nobody_wrote());
        assert!(!Room { workstream: Some(Workstream::default()), ..made.clone() }.nobody_wrote());
        // Questions beside the chat count, whoever answers them.
        let asked = || vec![SideMessage::default()];
        assert!(!Room { side: Some(asked()), ..made.clone() }.nobody_wrote() && Room { side: Some(vec![]), ..made.clone() }.nobody_wrote());
        let inside = Workstream { in_room: Some(true), ..Default::default() };
        assert!(Room { workstream: Some(inside.clone()), ..made.clone() }.nobody_wrote());
        assert!(!Room { put_away: Some(Workstream { side: asked(), ..inside }), ..made }.nobody_wrote());
    }
}
