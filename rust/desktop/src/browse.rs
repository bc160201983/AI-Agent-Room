//! The project's files in the side bar, and renaming a room there. Mirrors `src/components/Sidebar.tsx`.

use crate::format::folder_name;
use crate::glyphs as glyph;
use crate::icons::{icon, tile};
use crate::menu::small;
use crate::setup::well;
use crate::theme::*;
use crate::window::{RoomWindow, named, pressable, small_button, tip};
use agent_room_agents::Cancel;
use agent_room_engine::files::{self, Match, SearchOptions, SearchResult};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How many entries of one folder are drawn. The search finds the rest.
const MOST: usize = 400;

/// A project file that is dragged to the message box.
#[derive(Clone)]
pub struct Dragged(pub PathBuf);

impl Render for Dragged {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().px(px(8.)).py(px(4.)).border_1().border_color(c(EDGE_STRONG)).rounded(R_PART).bg(c(RAISED)).text_size(SMALL).text_color(c(TEXT)).child(self.0.file_name().unwrap_or_default().to_string_lossy().into_owned())
    }
}

pub struct Browse {
    /// The files show under the project's name.
    pub open: bool,
    /// The name of the open room, while it is being changed.
    pub renaming: Option<Entity<InputState>>,
    /// The project whose files these are.
    root: String,
    /// What is in each folder that was opened. The project itself is "".
    lists: BTreeMap<String, Vec<String>>,
    unfolded: BTreeSet<String>,
    problem: Option<String>,
    query: Entity<InputState>,
    found: Option<SearchResult>,
    /// Stops the search that is running.
    searching: Option<Cancel>,
}

impl Browse {
    pub fn new(window: &mut Window, cx: &mut Context<RoomWindow>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Search files"));
        cx.subscribe_in(&query, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => this.search_files(false, window, cx),
            InputEvent::Change => this.forget_search(cx),
            _ => {}
        })
        .detach();
        Browse { open: false, renaming: None, root: String::new(), lists: BTreeMap::new(), unfolded: BTreeSet::new(), problem: None, query, found: None, searching: None }
    }
}

/// What the tree shows, from top to bottom: each path, and how deep it is.
fn rows(lists: &BTreeMap<String, Vec<String>>, unfolded: &BTreeSet<String>) -> Vec<Row> {
    fn add(folder: &str, depth: usize, lists: &BTreeMap<String, Vec<String>>, unfolded: &BTreeSet<String>, out: &mut Vec<Row>) {
        let Some(list) = lists.get(folder) else { return };
        for path in list.iter().take(MOST) {
            out.push(Row::Entry { path: path.clone(), depth });
            if unfolded.contains(path) {
                add(path, depth + 1, lists, unfolded, out);
            }
        }
        if list.len() > MOST {
            out.push(Row::More { count: list.len() - MOST, depth });
        }
    }
    let mut out = Vec::new();
    add("", 0, lists, unfolded, &mut out);
    out
}

#[derive(Debug, PartialEq)]
enum Row {
    /// A folder ends in a slash.
    Entry { path: String, depth: usize },
    More { count: usize, depth: usize },
}

impl RoomWindow {
    /// Reads the folders that are open in the side bar again.
    pub fn look_at_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.room().workspace_path.clone().unwrap_or_default();
        let browse = &mut self.browse;
        if browse.root != root {
            browse.root.clone_from(&root);
            browse.lists.clear();
            browse.unfolded.clear();
            browse.problem = None;
            browse.query.update(cx, |state, cx| state.set_value("", window, cx));
            self.forget_search(cx);
        }
        if root.is_empty() || !self.browse.open {
            return;
        }
        let folders: Vec<String> = self.browse.unfolded.iter().cloned().collect();
        self.work(window, cx, move |_| {
            let top = files::list(&root, "").map_err(|error| error.to_string());
            // A folder that is gone by now just isn't there any more.
            let lists = folders.into_iter().filter_map(|folder| Some((folder.clone(), files::list(&root, folder.trim_end_matches('/')).ok()?))).collect::<Vec<_>>();
            Ok((root, top, lists))
        }, |this, (root, top, lists), _, cx| {
            let browse = &mut this.browse;
            if browse.root != root {
                return;
            }
            browse.lists = lists.into_iter().collect();
            match top {
                Ok(top) => {
                    browse.lists.insert(String::new(), top);
                    browse.problem = None;
                }
                Err(problem) => browse.problem = Some(problem),
            }
            cx.notify();
        });
    }

    fn unfold(&mut self, folder: String, window: &mut Window, cx: &mut Context<Self>) {
        if !self.browse.unfolded.remove(&folder) {
            self.browse.unfolded.insert(folder);
            self.look_at_files(window, cx);
        }
        cx.notify();
    }

    fn forget_search(&mut self, cx: &mut Context<Self>) {
        self.browse.found = None;
        if let Some(running) = self.browse.searching.take() {
            running.cancel();
        }
        cx.notify();
    }

    /// Looks for words in the project's files, or goes on where the last look stopped.
    fn search_files(&mut self, more: bool, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.browse.query.read(cx).value().trim().to_owned();
        let root = self.browse.root.clone();
        if query.is_empty() || root.is_empty() || self.browse.searching.is_some() {
            return;
        }
        let before = if more { self.browse.found.take() } else { None };
        let options = SearchOptions {
            limit: 60,
            offset: before.as_ref().and_then(|b| b.next_offset).unwrap_or(0),
            cursor: before.as_ref().and_then(|b| b.next_cursor.clone()),
            time_limit: Some(Duration::from_secs(6)),
            ..Default::default()
        };
        let cancel = Cancel::new();
        self.browse.searching = Some(cancel.clone());
        let (stop, kept) = (cancel.clone(), cancel.clone());
        self.browse.found.clone_from(&before);
        self.work_or(window, cx, move |_| files::search(&root, &query, &options, &stop, |_, _| {}), move |this, mut found, _, cx| {
            // A later search took its place.
            if kept.is_set() {
                return;
            }
            if let Some(before) = before {
                found.matches.splice(0..0, before.matches);
            }
            this.browse.found = Some(found);
            this.browse.searching = None;
            cx.notify();
        }, move |this, _, cx| {
            if !cancel.is_set() {
                this.browse.searching = None;
            }
            cx.notify();
        });
        cx.notify();
    }

    fn attach_from_project(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.attach(vec![Path::new(&self.browse.root).join(path)], window, cx);
        self.focus_prompt(window, cx);
    }

    fn add_button(&self, id: String, path: &str, cx: &Context<Self>) -> Stateful<Div> {
        let path = path.to_owned();
        small_button(SharedString::from(id), glyph::PLUS, 14.0, format!("Attach {path}")).on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            this.attach_from_project(&path, window, cx);
        }))
    }

    fn found(&self, found: &SearchResult, cx: &Context<Self>) -> Div {
        let count = found.matches.len();
        let more = found.next_cursor.is_some() || found.next_offset.is_some();
        let busy = self.browse.searching.is_some();
        let row = |(at, hit): (usize, &Match)| {
            let (path, line) = (hit.path.clone(), hit.line);
            div()
                .py(px(4.))
                .child(
                    div().flex().items_center().gap(px(4.))
                        .child(pressable(("match", at), format!("{path}, line {line}")).flex_1().min_w_0().truncate().text_color(c(SOFT)).hover(|s| s.text_color(c(TEXT))).tooltip(tip(path.clone())).child(format!("{path} · {line}")).on_click(cx.listener(move |this, _, window, cx| this.open_file(&path, Some((line, line)), window, cx))))
                        .child(self.add_button(format!("add-match-{at}"), &hit.path, cx)),
                )
                .child(div().truncate().text_size(SMALL).text_color(c(FAINT)).child(hit.preview.trim().to_owned()))
        };
        div()
            .child(div().py(px(2.)).text_size(SMALL).text_color(c(MUTED)).child(format!("{count} {}{}", if count == 1 { "match" } else { "matches" }, if found.truncated { " · Partial results" } else { "" })))
            .children(found.matches.iter().enumerate().map(row))
            .when(more, |this| {
                let button = small("more-matches", "Continue search", false).mt(px(4.)).child(if busy { "Searching…" } else { "Continue search" });
                this.child(if busy { button.opacity(0.45) } else { button.on_click(cx.listener(|this, _, window, cx| this.search_files(true, window, cx))) })
            })
    }

    fn entry(&self, path: String, depth: usize, cx: &Context<Self>) -> Stateful<Div> {
        let folder = path.ends_with('/');
        let open = self.browse.unfolded.contains(&path);
        let name = folder_name(path.trim_end_matches('/')).to_owned();
        let row = pressable(SharedString::from(format!("file-{path}")), path.clone())
            .group("file")
            .flex()
            .items_center()
            .gap(px(6.))
            .min_h(px(24.))
            .pl(px(depth as f32 * 10. + 4.))
            .pr(px(2.))
            .rounded(R_SIGN)
            .text_color(c(SOFT))
            .hover(|s| s.bg(c(TINT)).text_color(c(TEXT)));
        if folder {
            return row
                .aria_expanded(open)
                .child(icon(if open { glyph::CHEVRON_DOWN } else { glyph::CHEVRON_RIGHT }, 14.0, FAINT))
                .child(icon(if open { glyph::FOLDER_OPEN } else { glyph::FOLDER }, 14.0, FAINT))
                .child(div().flex_1().min_w_0().truncate().child(name))
                .on_click(cx.listener(move |this, _, window, cx| this.unfold(path.clone(), window, cx)));
        }
        let dragged = Dragged(Path::new(&self.browse.root).join(&path));
        row.child(div().w(px(13.)).flex_none())
            .child(icon(glyph::FILE_CODE_2, 14.0, FAINT))
            .child(div().flex_1().min_w_0().truncate().child(name))
            .child(self.add_button(format!("add-{path}"), &path, cx).opacity(0.0).group_hover("file", |s| s.opacity(1.0)).focus_visible(|s| ring(s).opacity(1.0)))
            .on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
            .on_click(cx.listener(move |this, _, window, cx| this.open_file(&path, None, window, cx)))
    }

    /// The files under the project's name.
    pub fn render_files(&self, cx: &Context<Self>) -> Div {
        let browse = &self.browse;
        let typed = !browse.query.read(cx).value().is_empty();
        let faint = |text: String| div().py(px(4.)).text_size(SMALL).line_height(px(17.)).text_color(c(MUTED)).child(text);
        let search = well(Input::new(&browse.query).aria_label("Search files").prefix(icon(glyph::SEARCH, 14.0, MUTED))).h(px(28.)).mb(px(4.)).when(typed, |this| {
            this.child(small_button("clear-search", glyph::X, 14.0, "Clear search").on_click(cx.listener(|this, _, window, cx| {
                this.browse.query.update(cx, |state, cx| state.set_value("", window, cx));
                this.forget_search(cx);
            })))
        });
        let body = if let Some(found) = &browse.found {
            self.found(found, cx)
        } else if browse.searching.is_some() {
            faint("Searching…".into())
        } else if let Some(problem) = &browse.problem {
            faint(problem.clone())
        } else if !browse.lists.contains_key("") {
            faint("Reading the folder…".into())
        } else {
            let rows = rows(&browse.lists, &browse.unfolded);
            div().when(rows.is_empty(), |this| this.child(faint("No files to show yet.".into()))).children(rows.into_iter().map(|row| match row {
                Row::Entry { path, depth } => self.entry(path, depth, cx).into_any_element(),
                Row::More { count, depth } => faint(format!("{count} more. Search to find them.")).pl(px(depth as f32 * 10. + 24.)).into_any_element(),
            }))
        };
        div().pl(px(8.)).pr(px(4.)).pt(px(4.)).pb(px(6.)).text_size(SMALL).child(search).child(body)
    }

    // --- The room's name

    pub fn rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.room().name.clone();
        let state = cx.new(|cx| InputState::new(window, cx).default_value(name));
        cx.subscribe_in(&state, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => {
                this.renamed(true, window, cx);
                // Its field is gone, and shortcuts only work when something has the keyboard.
                this.focus_prompt(window, cx);
            }
            InputEvent::Blur => this.renamed(true, window, cx),
            _ => {}
        })
        .detach();
        state.update(cx, |state, cx| state.focus(window, cx));
        self.browse.renaming = Some(state);
        self.show_bar(cx);
    }

    /// Ends the renaming. The new name is saved unless it was given up.
    pub fn renamed(&mut self, save: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.browse.renaming.take() else { return };
        let name = state.read(cx).value().trim().to_owned();
        if save && !name.is_empty() && name != self.room().name {
            self.patch(window, cx, move |room| room.name = name);
        }
        cx.notify();
    }

    pub fn render_renaming(&self, state: &Entity<InputState>, cx: &Context<Self>) -> Div {
        div().flex().items_center().gap(px(4.)).h(px(28.)).child(div().flex_1().min_w_0().child(well(Input::new(state).aria_label("Name")).h(px(28.)))).child(small_button("save-name", glyph::CHECK, 14.0, "Save name").on_click(cx.listener(|this, _, window, cx| this.renamed(true, window, cx))))
    }

    /// The project's row in the side bar. It opens the files, or the folder chooser without a project.
    pub fn render_project(&self, folder: Option<&str>, cx: &Context<Self>) -> Stateful<Div> {
        let open = self.browse.open;
        let label = if folder.is_some() { "Project files" } else { "Open project" };
        let row = named(div().id("folder"), &label.into()).role(Role::Button).aria_label(label).tab_index(0).focus_visible(ring).cursor_pointer().flex().items_center().gap(px(8.)).w_full().h(px(28.)).pl(px(6.)).pr(px(8.)).rounded(R_PART).text_color(c(SOFT)).hover(|s| s.bg(c(TINT)).text_color(c(TEXT)));
        let Some(path) = folder else {
            return row.tooltip(tip("Choose the folder the agents work in")).on_click(cx.listener(|this, _, window, cx| this.open_folder(window, cx))).child(tile(glyph::FOLDER_PLUS, ORANGE, 20.0)).child("Open project");
        };
        row.aria_expanded(open)
            .tooltip(tip(path.to_owned()))
            .on_click(cx.listener(|this, _, window, cx| {
                this.browse.open ^= true;
                this.look_at_files(window, cx);
                cx.notify();
            }))
            .child(tile(glyph::FOLDER_OPEN, ORANGE, 20.0))
            .child(div().flex_1().min_w_0().truncate().child(folder_name(path).to_owned()))
            .child(icon(if open { glyph::CHEVRON_DOWN } else { glyph::CHEVRON_RIGHT }, 14.0, FAINT))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn lists_open_folders_under_their_name() {
        let list = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
        let lists = BTreeMap::from([(String::new(), list(&["src/", "a.md"])), ("src/".into(), list(&["src/x/", "src/b.rs"])), ("src/x/".into(), list(&["src/x/c.rs"]))]);
        let shown = |unfolded: &[&str]| {
            rows(&lists, &unfolded.iter().map(|n| (*n).to_owned()).collect()).into_iter().map(|row| match row {
                Row::Entry { path, depth } => format!("{depth} {path}"),
                Row::More { count, .. } => format!("+{count}"),
            }).collect::<Vec<_>>()
        };
        assert_eq!(shown(&[]), ["0 src/", "0 a.md"]);
        // A folder inside a closed one stays hidden.
        assert_eq!(shown(&["src/x/"]), ["0 src/", "0 a.md"]);
        assert_eq!(shown(&["src/", "src/x/"]), ["0 src/", "1 src/x/", "2 src/x/c.rs", "1 src/b.rs", "0 a.md"]);
        let many = BTreeMap::from([(String::new(), (0..MOST + 3).map(|n| n.to_string()).collect())]);
        assert_eq!(rows(&many, &BTreeSet::new()).last(), Some(&Row::More { count: 3, depth: 0 }));
    }
}
