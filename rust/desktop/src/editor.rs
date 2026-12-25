//! A project file, to read and to change. Mirrors `src/components/FilePreviewModal.tsx`, and can also save.

use crate::browse::Dragged;
use crate::glyphs as glyph;
use crate::icons::icon;
use crate::menu::small;
use crate::format::file_size;
use crate::pictures::{decoded, drive, is_picture};
use crate::theme::*;
use crate::window::{Dialog, RoomWindow, icon_button, mono, tip};
use agent_room_engine::editors::{inside, open_in_editor};
use agent_room_engine::{Outcome, Trouble, edits, files};
use gpui_kit::component::input::{Editor, EditorState, InputEvent, LineDecoration, LineDecorationProvider, Position};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::ops::Range;
use std::path::Path;
use std::rc::Rc;

/// The largest file that opens here. A bigger one is for a real editor.
const LARGEST: u64 = 4 * 1_048_576;
const LINE_HEIGHT: f32 = 21.0;

pub struct OpenFile {
    root: String,
    path: String,
    /// The lines a link or a search pointed to.
    lines: Option<(usize, usize)>,
    size: u64,
    state: Option<Entity<EditorState>>,
    problem: Option<String>,
    /// What is on the disk, as it was read.
    saved: String,
    editing: bool,
    changed: bool,
    saving: bool,
    /// Asks what to do with the changes before closing.
    leaving: bool,
}

impl OpenFile {
    /// Whether closing has to wait for an answer about the changes. Asking to close again goes back to the file.
    pub fn asks_first(&mut self, _: &App) -> bool {
        if self.changed {
            self.leaving = !self.leaving;
        }
        self.changed
    }

    fn text(&self, cx: &App) -> String {
        self.state.as_ref().map(|state| same_endings(&self.saved, state.read(cx).value().to_string())).unwrap_or_default()
    }
}

/// Keeps the line endings the file has. The editor writes new lines with one sign only.
fn same_endings(before: &str, text: String) -> String {
    let all = before.matches('\n').count();
    if all > 0 && before.matches("\r\n").count() == all { text.replace("\r\n", "\n").replace('\n', "\r\n") } else { text }
}

/// Colours the lines a link pointed to.
struct Cited(Range<usize>);

impl LineDecorationProvider for Cited {
    fn line_decorations(&self, rows: Range<usize>, _: &App) -> Vec<LineDecoration> {
        rows.filter(|row| self.0.contains(row)).map(|row| LineDecoration::new(row).with_background(rgba(0xf5b84f1f).into())).collect()
    }
}

/// The file and lines a link in an answer means. An address on another computer or on the web means none.
pub fn reference(address: &str) -> Option<(String, Option<(usize, usize)>)> {
    let (target, anchor) = address.split_once('#').unwrap_or((address, ""));
    let target = match target.get(..5) {
        Some(scheme) if scheme.eq_ignore_ascii_case("file:") => {
            let rest = target[5..].strip_prefix("//").unwrap_or(&target[5..]);
            rest.starts_with('/').then_some(rest)?
        }
        _ => target,
    };
    let path = decoded(target)?.replace('\\', "/");
    let path = path.strip_prefix('/').filter(|rest| drive(rest).is_some()).unwrap_or(&path);
    if path.is_empty() || path.starts_with("//") || path.contains(char::is_control) || (path.contains(':') && drive(path).is_none_or(|rest| rest.contains(':'))) {
        return None;
    }
    let number = |text: &str| text.trim_start_matches(['L', 'l']).parse::<usize>().ok().filter(|n| *n > 0);
    let lines = anchor.strip_prefix(['L', 'l']).and_then(|range| {
        let (start, end) = range.split_once('-').unwrap_or((range, range));
        let (start, end) = (number(start)?, number(end)?);
        (end >= start).then_some((start, end))
    });
    Some((path.to_owned(), lines))
}

fn read(root: &str, path: &str) -> Outcome<(String, u64)> {
    let no = |text: String| Err(Trouble::Message(text));
    let full = files::project_path(root, path)?;
    let Ok(about) = std::fs::metadata(&full) else { return no(format!("{path} isn’t in this project. It may have been moved or deleted.")) };
    if !about.is_file() {
        return no(format!("{path} is a folder."));
    }
    if about.len() > LARGEST {
        return no(format!("{path} is too large to show here ({}).", file_size(about.len())));
    }
    match String::from_utf8(std::fs::read(&full)?) {
        Ok(text) if !text.contains('\0') => Ok((text, about.len())),
        _ => no(format!("{path} isn’t a text file, so it can’t be shown here.")),
    }
}

impl RoomWindow {
    fn file(&mut self) -> Option<&mut OpenFile> {
        match &mut self.dialog {
            Some(Dialog::File(file)) => Some(file),
            _ => None,
        }
    }

    /// Opens a file of the project over the window, at some lines when they are known.
    pub fn open_file(&mut self, path: &str, lines: Option<(usize, usize)>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.room().workspace_path.clone() else {
            return self.tell("Open the project containing this file to preview it.".into(), cx);
        };
        if !files::inside(&root, path) {
            return self.tell("This file is outside the open project.".into(), cx);
        }
        if is_picture(path) {
            return self.show_picture(Path::new(&root).join(path).components().collect(), cx);
        }
        // Changes that aren't saved are asked about before another file opens.
        if self.file().is_some_and(|file| file.changed) {
            return self.close_dialog(window, cx);
        }
        let path = files::relative_path(&root, path).unwrap_or_else(|_| path.replace('\\', "/"));
        let file = OpenFile { root: root.clone(), path: path.clone(), lines, size: 0, state: None, problem: None, saved: String::new(), editing: false, changed: false, saving: false, leaving: false };
        self.open_dialog(Dialog::File(file), window, cx);
        self.work(window, cx, move |_| {
            let found = read(&root, &path).map_err(|error| error.to_string());
            Ok((path, found))
        }, |this, (path, found), window, cx| {
            if this.file().is_none_or(|file| file.path != path || file.state.is_some()) {
                return;
            }
            let found = found.map(|(text, size)| {
                let state = cx.new(|cx| EditorState::new(window, cx).line_number(true).folding(false).soft_wrap(true).searchable(true).default_value(text.clone()));
                cx.subscribe(&state, |this, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) && let Some(Dialog::File(file)) = &this.dialog {
                        let changed = file.editing && file.text(cx) != file.saved;
                        if let Some(file) = this.file() {
                            file.changed = changed;
                        }
                        cx.notify();
                    }
                })
                .detach();
                (state, text, size)
            });
            let Some(file) = this.file() else { return };
            match found {
                Ok((state, text, size)) => {
                    if let Some((start, end)) = file.lines.filter(|(start, _)| *start <= text.lines().count()) {
                        state.update(cx, |state, cx| {
                            state.create_line_decorations_collection(Rc::new(Cited(start - 1..end)), cx);
                            // Shows them in the middle. Once they are drawn, the cursor moves as usual again.
                            state.set_cursor_surrounding_lines(Some(usize::MAX), window, cx);
                            state.set_cursor_position(Position::new(start as u32 - 1, 0), window, cx);
                        });
                        let state = state.downgrade();
                        window.on_next_frame(move |window, _| {
                            window.on_next_frame(move |window, cx| {
                                state.update(cx, |state, cx| state.set_cursor_surrounding_lines(None, window, cx)).ok();
                            })
                        });
                    }
                    (file.state, file.saved, file.size) = (Some(state), text, size);
                }
                Err(problem) => file.problem = Some(problem),
            }
            cx.notify();
        });
    }

    /// Opens what a link in an answer points to in the project.
    pub fn open_reference(&mut self, address: &str, window: &mut Window, cx: &mut Context<Self>) {
        match reference(address) {
            Some((path, lines)) => self.open_file(&path, lines, window, cx),
            None => self.tell("This link doesn’t point to a file of the project.".into(), cx),
        }
    }

    fn edit_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(file) = self.file() {
            file.editing = true;
            if let Some(state) = file.state.clone() {
                state.update(cx, |state, cx| state.focus(window, cx));
            }
        }
        cx.notify();
    }

    /// Goes back to what is on the disk.
    fn undo_edits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(file) = self.file() {
            (file.editing, file.changed, file.leaving) = (false, false, false);
            if let Some(state) = file.state.clone() {
                let saved = file.saved.clone();
                state.update(cx, |state, cx| state.set_value(saved, window, cx));
            }
        }
        cx.notify();
    }

    pub fn save_open_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::File(file)) = &self.dialog else { return };
        if !file.changed || file.saving {
            return;
        }
        let (root, path, before, after, close) = (file.root.clone(), file.path.clone(), file.saved.clone(), file.text(cx), file.leaving);
        if let Some(file) = self.file() {
            file.saving = true;
        }
        self.work_or(window, cx, move |_| {
            edits::save_file(&root, &path, &before, &after)?;
            Ok((path, after))
        }, move |this, (path, after), window, cx| {
            if let Some(Dialog::File(file)) = &this.dialog && file.path == path {
                // Something may have been typed while it was being saved.
                let changed = file.text(cx) != after;
                if let Some(file) = this.file() {
                    (file.size, file.saved, file.changed, file.saving, file.leaving) = (after.len() as u64, after, changed, false, false);
                    file.editing = changed;
                }
                if close && !changed {
                    this.close_dialog(window, cx);
                }
            }
            this.tell(format!("Saved {path}"), cx);
        }, |this, _, cx| {
            if let Some(file) = this.file() {
                (file.saving, file.leaving) = (false, false);
            }
            cx.notify();
        });
        cx.notify();
    }

    /// The editor that opens projects, by its name.
    pub fn editor_name(&self) -> &'static str {
        self.editors.iter().find(|editor| editor.id == self.settings.editor).or(self.editors.first()).map_or("the file manager", |editor| editor.name)
    }

    /// Opens the project, or a file in it, in the editor chosen in the settings.
    pub fn open_outside(&mut self, file: Option<(String, Option<usize>)>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.room().workspace_path.clone() else { return };
        let preferred = self.settings.editor.clone();
        self.work(window, cx, move |_| {
            let (target, line) = match file {
                Some((path, line)) => (inside(Path::new(&root), &path)?, line),
                None => (root.into(), None),
            };
            open_in_editor(&preferred, &target, line)
        }, |this, editor, _, cx| this.tell(editor.map_or_else(|| "Opened the project folder".into(), |name| format!("Opening in {name}")), cx));
    }

    pub fn show_folder(&mut self, cx: &mut Context<Self>) {
        if let Some(root) = &self.room().workspace_path {
            cx.open_with_system(Path::new(root));
        }
    }

    pub fn render_file(&self, file: &OpenFile, window: &Window, cx: &Context<Self>) -> AnyElement {
        let room = self.room();
        let locked = room.read_only_workspace;
        let view = window.viewport_size();
        let name = file.path.rsplit('/').next().unwrap_or(&file.path).to_owned();
        let count = file.saved.lines().count();
        let mut about = vec![file.path.clone()];
        if file.state.is_some() {
            about.push(file_size(file.size));
        }
        match file.lines {
            Some((start, end)) if start == end => about.push(format!("Line {start}")),
            Some((start, end)) => about.push(format!("Lines {start}–{end}")),
            None => {}
        }
        if file.changed {
            about.push("Not saved yet".into());
        }
        let missing = file.state.is_some() && file.lines.is_some_and(|(start, _)| start > count);
        let (path, line) = (file.path.clone(), file.lines.map(|(start, _)| start));
        let attach = Dragged(Path::new(&file.root).join(&file.path));
        let outside = format!("Open in {}", self.editor_name());
        let buttons = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .when(!file.editing, |this| {
                this.child(small("open-in-editor", outside.clone(), false).child(icon(glyph::EXTERNAL_LINK, 13.0, TEXT)).child(outside).on_click(cx.listener(move |this, _, window, cx| this.open_outside(Some((path.clone(), line)), window, cx))))
                    .when(file.state.is_some(), |this| {
                        let edit = small("edit-file", "Edit", false).child(icon(glyph::PENCIL, 13.0, TEXT)).child("Edit");
                        this.child(if locked { edit.opacity(0.45).tooltip(tip("The project is read only. Allow file changes first.")) } else { edit.on_click(cx.listener(|this, _, window, cx| this.edit_file(window, cx))) })
                            .child(small("attach-file", "Attach to prompt", true).child(icon(glyph::PAPERCLIP, 13.0, INK)).child("Attach to prompt").on_click(cx.listener(move |this, _, window, cx| {
                                this.attach(vec![attach.0.clone()], window, cx);
                                this.close_dialog(window, cx);
                            })))
                    })
            })
            .when(file.editing, |this| {
                let save = small("save-file", "Save", true).child(icon(glyph::SAVE, 13.0, INK)).child(if file.saving { "Saving…" } else { "Save" }).tooltip(tip(crate::keys("S")));
                this.child(small("undo-edits", "Cancel", false).child("Cancel").on_click(cx.listener(|this, _, window, cx| this.undo_edits(window, cx))))
                    .child(if file.changed && !file.saving { save.on_click(cx.listener(|this, _, window, cx| this.save_open_file(window, cx))) } else { save.opacity(0.45) })
            });
        let most = f32::from(view.height) * 0.85 - 62.0;
        let height = if file.editing { most } else { (count as f32 * LINE_HEIGHT + 40.0).clamp(120.0, most) };
        let line = || div().flex_none().px(px(18.)).py(px(9.)).border_b_1().border_color(c(LINE)).text_size(px(13.)).line_height(px(19.));
        div()
            .id("file")
            .role(Role::Dialog)
            .aria_label(name.clone())
            .flex()
            .flex_col()
            .w(px(810.))
            .max_w(relative(0.9))
            .max_h(view.height * 0.85)
            .overflow_hidden()
            .border_1()
            .border_color(c(EDGE_STRONG))
            .rounded(px(14.))
            .bg(c(CARD))
            .shadow_lg()
            .child(
                div().flex().flex_none().items_center().gap(px(12.)).pl(px(18.)).pr(px(14.)).py(px(12.)).border_b_1().border_color(c(LINE))
                    .child(icon(glyph::FILE_CODE_2, 20.0, MUTED))
                    .child(div().flex_1().min_w_0().child(div().truncate().font_weight(FontWeight::MEDIUM).child(name)).child(div().id("file-path").truncate().text_size(px(12.)).text_color(c(if file.changed { ASK } else { MUTED })).tooltip(tip(file.path.clone())).child(about.join(" · "))))
                    .child(buttons)
                    .child(icon_button("close-file", glyph::X, "Close · Esc").on_click(cx.listener(|this, _, window, cx| this.close_dialog(window, cx)))),
            )
            .when(file.leaving, |this| {
                this.child(
                    line().flex().items_center().gap(px(8.)).bg(c(RAISED)).child(div().flex_1().min_w_0().child("Save your changes before closing?"))
                        .child(small("keep-editing", "Keep editing", false).child("Keep editing").on_click(cx.listener(|this, _, _, cx| {
                            if let Some(file) = this.file() {
                                file.leaving = false;
                            }
                            cx.notify();
                        })))
                        .child(small("discard-changes", "Don’t save", false).child("Don’t save").on_click(cx.listener(|this, _, window, cx| {
                            this.undo_edits(window, cx);
                            this.close_dialog(window, cx);
                        })))
                        .child(small("save-and-close", "Save and close", true).child("Save and close").on_click(cx.listener(|this, _, window, cx| this.save_open_file(window, cx)))),
                )
            })
            .when(missing, |this| this.child(line().text_color(c(ASKS)).child("The cited lines are no longer in this file.")))
            .child(match (&file.state, &file.problem) {
                (Some(state), _) => div().flex_none().h(px(height)).py(px(8.)).bg(c(CANVAS)).font_family(mono(cx)).font_weight(CODE).child(Editor::new(state).h(px(height - 16.0)).appearance(false).bordered(false).readonly(!file.editing).aria_label(file.path.clone()).text_size(px(13.)).line_height(px(LINE_HEIGHT))).into_any_element(),
                (None, Some(problem)) => div().p(px(28.)).line_height(px(21.)).text_color(c(MUTED)).child(problem.clone()).into_any_element(),
                (None, None) => div().p(px(28.)).text_color(c(MUTED)).child("Opening the file…").into_any_element(),
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn finds_the_file_and_lines_a_link_means() {
        let some = |path: &str, lines| Some((path.to_owned(), lines));
        assert_eq!(reference("src/a.ts#L12"), some("src/a.ts", Some((12, 12))));
        assert_eq!(reference("src/a%20b.ts#L12-L20"), some("src/a b.ts", Some((12, 20))));
        assert_eq!(reference("src\\a.ts#L3-7"), some("src/a.ts", Some((3, 7))));
        assert_eq!(reference("/C:/work/a.ts"), some("C:/work/a.ts", None));
        assert_eq!(reference("file:///C:/work/a.ts#l2"), some("C:/work/a.ts", Some((2, 2))));
        for anchor in ["#L0", "#L9-L2", "#L", "#top", "#L1x"] {
            assert_eq!(reference(&format!("a.ts{anchor}")), some("a.ts", None), "{anchor}");
        }
        for address in ["", "#L3", "//host/a.ts", "\\\\host\\a.ts", "%5C%5Chost%5Ca.ts", "file://host/a.ts", "https://a.b/c.ts", "javascript:alert(1)", "mailto:a@b.c", "a%00.ts", "C:/a.ts:x"] {
            assert_eq!(reference(address), None, "{address}");
        }
    }

    #[test]
    fn keeps_the_line_endings_of_a_file() {
        assert_eq!(same_endings("a\r\nb\r\n", "a\r\nnew\nb\r\n".into()), "a\r\nnew\r\nb\r\n");
        assert_eq!(same_endings("a\nb", "a\nc\n".into()), "a\nc\n");
        // A file that has both stays as it was written.
        assert_eq!(same_endings("a\r\nb\n", "a\r\nb\nc\n".into()), "a\r\nb\nc\n");
    }

    #[test]
    fn says_why_a_file_does_not_open() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        std::fs::write(dir.path().join("a.txt"), "é\n").unwrap();
        std::fs::write(dir.path().join("a.bin"), [0, 1, 2]).unwrap();
        std::fs::create_dir(dir.path().join("b")).unwrap();
        std::fs::write(dir.path().join(".env"), "KEY=1").unwrap();
        let problem = |path| read(root, path).unwrap_err().to_string();
        assert_eq!(read(root, "a.txt").unwrap(), ("é\n".into(), 3));
        assert!(problem("a.bin").contains("isn’t a text file"));
        assert!(problem("b").contains("is a folder"));
        assert!(problem("c.txt").contains("isn’t in this project"));
        assert!(problem(".env").contains("Private"));
        assert!(problem("../x.txt").contains("escapes"));
    }
}
