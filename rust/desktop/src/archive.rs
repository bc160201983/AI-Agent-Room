//! Rooms that were put away, and copies of rooms. Mirrors the archive dialog in `src/App.tsx`.

use crate::drafts::Keep;
use crate::format::{date_time, plural};
use crate::glyphs as glyph;
use crate::icons::icon;
use crate::menu::{button, plain, small};
use crate::setup::well;
use crate::theme::*;
use crate::window::{Dialog, RoomWindow, icon_button, pressable, question, small_button};
use agent_room_core::model::Room;
use agent_room_core::rooms::{RoomList, RoomRecovery};
use agent_room_core::store::Store;
use agent_room_engine::{Engine, Outcome};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::sync::Arc;

/// A room in the archive. Its messages stay on the disk.
struct Kept {
    id: String,
    name: String,
    at: f64,
}

/// The rooms in the archive, and how many could not be read.
type Found = (Vec<Kept>, usize);

pub struct Archive {
    /// Missing while the app looks.
    rooms: Option<Vec<Kept>>,
    damaged: usize,
    query: Entity<InputState>,
    /// The room that is about to be deleted for good.
    purging: Option<String>,
}

fn rooms(count: usize) -> String {
    plural(count, "room", "rooms")
}

fn delete_words(name: &str, stream: bool, busy: bool) -> String {
    let what = if stream { "its chat, board and history" } else { "its chat and history" };
    let first = if busy { "Agents are working there, and they are stopped first. " } else { "" };
    format!("{first}{name} is deleted for good, with {what}. Your project files stay. If you may need it again, archive it instead.")
}

pub fn damaged(count: usize) -> String {
    format!("{} could not be read. Everything else is available.", rooms(count))
}

fn recovered(result: &RoomRecovery) -> String {
    let mut words = Vec::new();
    if result.restored > 0 {
        words.push(format!("Restored {} from backup. The most recent changes may be missing.", rooms(result.restored)));
    }
    if result.set_aside > 0 {
        words.push(format!("Could not recover {} because the backup was damaged too. The damaged files are kept in {}.", rooms(result.set_aside), result.folder.display()));
    }
    if result.failed > 0 {
        words.push(format!("Could not open the files of {}. Close other programs that may be using them, then try again.", rooms(result.failed)));
    }
    if words.is_empty() { "No damaged rooms were found.".into() } else { words.join(" ") }
}

fn look(store: &Store) -> Outcome<Found> {
    let RoomList { rooms, damaged, .. } = store.rooms.list(true)?;
    let mut kept: Vec<Kept> = rooms.into_iter().map(|room| Kept { id: room.id, name: room.name, at: *room.updated_at }).collect();
    kept.sort_by(|a, b| b.at.total_cmp(&a.at));
    Ok((kept, damaged))
}

impl RoomWindow {
    fn archive(&mut self) -> Option<&mut Archive> {
        match &mut self.dialog {
            Some(Dialog::Archive(archive)) => Some(archive),
            _ => None,
        }
    }

    pub fn open_archive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Search the archive"));
        cx.subscribe(&query, |_, _, event: &InputEvent, cx| if matches!(event, InputEvent::Change) { cx.notify() }).detach();
        self.open_dialog(Dialog::Archive(Archive { rooms: None, damaged: 0, query, purging: None }), window, cx);
        self.look_in_archive(window, cx, |engine| look(&engine.store), None);
    }

    /// Reads the archive again after a job, and says `done` when the job went well.
    fn look_in_archive(&mut self, window: &mut Window, cx: &mut Context<Self>, job: impl FnOnce(&Arc<Engine>) -> Outcome<Found> + Send + 'static, done: Option<String>) {
        self.work_or(window, cx, job, |this, (rooms, damaged), _, cx| {
            if let Some(done) = done {
                this.tell(done, cx);
            }
            if let Some(archive) = this.archive() {
                (archive.rooms, archive.damaged, archive.purging) = (Some(rooms), damaged, None);
            }
            cx.notify();
        }, |this, _, cx| {
            if let Some(archive) = this.archive() {
                archive.rooms.get_or_insert_default();
            }
            cx.notify();
        });
    }

    /// Keeps a copy of the open room in the archive.
    pub fn checkpoint(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.room().id.clone();
        self.work(window, cx, move |engine| Ok(engine.store.rooms.checkpoint(&*engine.room(&id)?)?), |this, _, _, cx| this.tell("Checkpoint saved. Find it in the archive beside Rooms.".into(), cx));
    }

    /// Puts the open room away. While agents work there, it asks first.
    pub fn put_away_room(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.live.busy(&self.room().id) { self.open_dialog(Dialog::PutAway, window, cx) } else { self.archive_room(window, cx) }
    }

    pub fn put_away_question(&self, cx: &Context<Self>) -> AnyElement {
        question("Agents are still working", format!("Archiving stops the work in {}. What they did so far is saved, and the archive beside Rooms can bring it back.", self.room().name))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .mt(px(20.))
                    .child(button("keep-room", "Keep it open", false).child("Keep it open").on_click(cx.listener(|this, _, window, cx| this.close_dialog(window, cx))))
                    .child(button("stop-and-archive", "Stop and archive", true).child("Stop and archive").on_click(cx.listener(|this, _, window, cx| {
                        this.close_dialog(window, cx);
                        this.archive_room(window, cx);
                    }))),
            )
            .into_any_element()
    }

    fn archive_room(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.keep_fields(window, cx);
        let room = self.room();
        self.take_away(room.id.clone(), room.is_workstream(), false, window, cx);
    }

    /// Agents at work in the room are stopped first. The list follows when the engine says that the room is gone.
    fn take_away(&mut self, id: String, stream: bool, for_good: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.work(window, cx, move |engine| engine.take_away(&id, for_good), move |this, (), _, cx| {
            let kind = if stream { "Workstream" } else { "Room" };
            this.tell(if for_good { format!("{kind} deleted.") } else { format!("{kind} archived. Restore it from the archive beside Rooms.") }, cx);
        });
    }

    /// Asks before the open room is deleted. The question stays about this room, whatever opens meanwhile.
    pub fn delete_room(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_dialog(Dialog::Delete(self.room().id.clone()), window, cx);
    }

    pub fn delete_question(&self, id: &str, cx: &Context<Self>) -> Option<AnyElement> {
        let room = &self.rooms[self.place(id)?];
        let stream = room.is_workstream();
        let answer = |for_good: bool| {
            let id = id.to_owned();
            cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.close_dialog(window, cx);
                this.take_away(id.clone(), stream, for_good, window, cx);
            })
        };
        let title = if stream { "Delete this workstream?" } else { "Delete this room?" };
        let words = delete_words(&room.name, stream, self.live.busy(id));
        Some(
            question(title, words)
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.))
                        .mt(px(20.))
                        .child(button("keep-it", "Cancel", false).child("Cancel").on_click(cx.listener(|this, _, window, cx| this.close_dialog(window, cx))))
                        .child(button("archive-instead", "Archive instead", false).child("Archive instead").on_click(answer(false)))
                        .child(plain("delete-for-good", "Delete for good").border_color(c(BAD_FILL)).bg(c(BAD_FILL)).text_color(c(ON_ACCENT)).child("Delete").on_click(answer(true))),
                )
                .into_any_element(),
        )
    }

    /// A room was archived or deleted, here or from a phone. `next` is a new room, when that was the last one.
    pub fn room_gone(&mut self, id: &str, next: Option<Arc<Room>>, window: &mut Window, cx: &mut Context<Self>) {
        self.dropping.remove(id);
        let mut next: Vec<Arc<Room>> = next.into_iter().collect();
        // There is always a room on the screen. The store can have one that this window hasn't heard of, or that it could
        // not read when it opened. Only when there is none at all, and no new one could be made, this one stays.
        if next.is_empty() && self.rooms.len() == 1 && self.place(id).is_some() {
            next = self.engine.as_ref().and_then(|engine| engine.store.each_room().ok()).into_iter().flatten().filter(|room| room.id != id).collect();
            if next.is_empty() {
                return;
            }
        }
        self.live.forget(id);
        self.drafts.remove(id);
        self.writing.side_drafts.remove(id);
        self.typed(cx);
        self.keep_queues(cx);
        if self.fresh.as_ref().is_some_and(|fresh| fresh.is(id)) {
            self.fresh = None;
        }
        let Some(at) = self.place(id) else { return self.rooms.extend(next) };
        let was_open = self.open == at;
        if was_open {
            // A new name for it that is being typed has no room any more.
            self.browse.renaming = None;
        }
        self.rooms.remove(at);
        self.rooms.extend(next);
        // A question about this room has no answer any more.
        if matches!(&self.dialog, Some(Dialog::Delete(about) | Dialog::Keep(Keep::Room(about, _))) if about == id) || was_open && matches!(self.dialog, Some(Dialog::PutAway)) {
            self.close_dialog(window, cx);
        }
        if at < self.open {
            self.open -= 1;
        } else if was_open {
            let next = self.order().first().copied().unwrap_or(0);
            let away = self.remote.as_ref().map(|remote| (remote.pc.clone(), remote.room.clone()));
            // The draft of the room that is gone must not go to another one, and what was written in its fields has no place.
            self.fields.drop_written(cx);
            self.open = next;
            self.take_out_draft(window, cx);
            self.show(next, window, cx);
            // The user was looking at a room on another PC.
            if let Some((pc, room)) = away {
                self.open_remote(&pc, &room, window, cx);
            }
            if !self.free() {
                self.top().focus(window, cx);
            }
        }
        cx.notify();
    }

    fn restore(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.work(window, cx, move |engine| {
            let id = engine.store.rooms.restore(&id)?.id;
            engine.room(&id)
        }, |this, room, window, cx| {
            this.dialog = None;
            this.add_room(room, window, cx);
        });
    }

    fn purge(&mut self, id: String, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.look_in_archive(window, cx, move |engine| {
            engine.purge(&id)?;
            look(&engine.store)
        }, Some(format!("Deleted {name} permanently.")));
    }

    /// Restores rooms that can't be read from their backups.
    pub fn recover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.work(window, cx, |engine| {
            let result = engine.store.rooms.recover()?;
            Ok((recovered(&result), result.failed > 0, engine.store.list_rooms()?.rooms))
        }, |this, (words, failed, rooms), window, cx| {
            (this.notice, this.damaged) = (Some(words), failed);
            // What is on the screen stays for rooms that were fine. Their agents may be working.
            for room in rooms {
                if this.place(&room.id).is_none() {
                    this.rooms.push(room.into());
                }
            }
            if this.archive().is_some() {
                this.look_in_archive(window, cx, |engine| look(&engine.store), None);
            }
            cx.notify();
        });
    }

    pub fn render_archive(&self, archive: &Archive, window: &Window, cx: &Context<Self>) -> AnyElement {
        let words = |text: &'static str| div().text_size(BASE).line_height(px(20.)).text_color(c(MUTED)).child(text);
        let all = archive.rooms.as_deref().unwrap_or_default();
        let query = archive.query.read(cx).value().trim().to_lowercase();
        let searching = all.len() > 4;
        let shown: Vec<&Kept> = all.iter().filter(|room| !searching || room.name.to_lowercase().contains(&query)).collect();
        let none = searching && shown.is_empty();
        let list = shown.into_iter().map(|room| {
            let line = div().flex().items_center().gap(px(2.)).border_t_1().border_color(c(LINE));
            if archive.purging.as_ref() == Some(&room.id) {
                let (id, name) = (room.id.clone(), room.name.clone());
                return line
                    .gap(px(8.))
                    .px(px(8.))
                    .py(px(8.))
                    .text_size(BASE)
                    .line_height(px(19.))
                    .child(div().flex_1().min_w_0().child(format!("Delete {} permanently? It can’t be restored afterwards. Project files are not touched.", room.name)))
                    .child(plain("delete-room", "Delete for good").min_h(px(28.)).px(px(12.)).border_color(c(BAD_FILL)).bg(c(BAD_FILL)).text_color(c(ON_ACCENT)).child("Delete").on_click(cx.listener(move |this, _, window, cx| this.purge(id.clone(), name.clone(), window, cx))))
                    .child(small("keep-room", "Keep the room", false).min_h(px(28.)).child("Cancel").on_click(cx.listener(|this, _, _, cx| {
                        if let Some(archive) = this.archive() {
                            archive.purging = None;
                        }
                        cx.notify();
                    })));
            }
            let (id, gone) = (room.id.clone(), room.id.clone());
            line.child(
                pressable(SharedString::from(format!("restore-{}", room.id)), format!("Restore {}", room.name))
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(12.))
                    .px(px(8.))
                    .py(px(8.))
                    .rounded(R_PART)
                    .hover(|s| s.bg(c(TINT)))
                    .on_click(cx.listener(move |this, _, window, cx| this.restore(id.clone(), window, cx)))
                    .child(icon(glyph::ARCHIVE_RESTORE, 16.0, MUTED))
                    .child(div().flex_1().min_w_0().child(room.name.clone()).child(div().mt(px(2.)).text_size(SMALL).text_color(c(MUTED)).child(date_time(room.at))))
                    .child(div().flex_none().text_size(SMALL).text_color(c(MUTED)).child("Restore")),
            )
            .child(small_button(SharedString::from(format!("purge-{}", room.id)), glyph::TRASH_2, 16.0, format!("Delete {} permanently", room.name)).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(archive) = this.archive() {
                    archive.purging = Some(gone.clone());
                }
                cx.notify();
            })))
        });
        dialog(460., "Archive & checkpoints", cx)
            .when(archive.damaged > 0, |this| {
                this.child(
                    div().flex().items_center().justify_between().gap(px(12.)).mb(px(12.)).px(px(12.)).py(px(8.)).border_1().border_color(c(ASK_SOFT)).rounded(R_PART).text_size(BASE).line_height(px(19.))
                        .child(div().flex_1().min_w_0().child(damaged(archive.damaged)))
                        .child(small("restore-archive-backup", "Restore backup", false).child("Restore backup").on_click(cx.listener(|this, _, window, cx| this.recover(window, cx)))),
                )
            })
            .child(words(if archive.rooms.is_none() { "Looking in the archive…" } else if all.is_empty() { "Use Room actions to archive a room or save a checkpoint." } else { "Restoring opens the saved room. Your project files stay unchanged." }).mb(px(12.)))
            .when(searching, |this| this.child(well(Input::new(&archive.query).aria_label("Search the archive").prefix(icon(glyph::SEARCH, 14.0, MUTED))).h(px(30.)).mb(px(8.))))
            .child(div().id("archive-list").max_h(window.viewport_size().height * 0.8 - px(150.)).overflow_y_scrollbar().children(list))
            .when(none, |this| this.child(words("No archived room matches.")))
            .into_any_element()
    }
}

/// A dialog's card with its heading.
pub fn dialog(width: f32, title: &'static str, cx: &Context<RoomWindow>) -> Stateful<Div> {
    div()
        .id(title)
        .role(Role::Dialog)
        .aria_label(title)
        .w(px(width))
        .max_w(relative(0.94))
        .p(px(20.))
        .border_1()
        .border_color(c(EDGE_STRONG))
        .rounded(R_SHEET)
        .bg(c(CARD))
        .shadow(float())
        .child(div().flex().items_center().justify_between().mb(px(12.)).text_size(TITLE).font_weight(FontWeight::MEDIUM).child(title).child(icon_button("close-dialog", glyph::X, "Close").on_click(cx.listener(|this, _, window, cx| this.close_dialog(window, cx)))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn says_what_is_deleted() {
        assert_eq!(delete_words("Shop", false, false), "Shop is deleted for good, with its chat and history. Your project files stay. If you may need it again, archive it instead.");
        assert!(delete_words("Shop", true, true).starts_with("Agents are working there, and they are stopped first. Shop is deleted for good, with its chat, board and history."));
    }

    #[test]
    fn says_what_was_recovered() {
        assert_eq!(recovered(&RoomRecovery::default()), "No damaged rooms were found.");
        let result = RoomRecovery { restored: 1, set_aside: 2, failed: 0, folder: "rooms".into() };
        assert_eq!(recovered(&result), "Restored 1 room from backup. The most recent changes may be missing. Could not recover 2 rooms because the backup was damaged too. The damaged files are kept in rooms.");
    }
}
