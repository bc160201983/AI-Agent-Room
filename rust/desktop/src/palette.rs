//! Jumps to rooms, runs actions and opens files from the keyboard. Mirrors `src/components/CommandPalette.tsx`.

use crate::archive::dialog;
use crate::format::{folder_name, plural};
use crate::glyphs as glyph;
use crate::guide::key;
use crate::icons::{Glyph, icon, tile};
use crate::inspector::Panel;
use crate::menu::{Item, sheet, title};
use crate::settings::Page;
use crate::theme::*;
use crate::window::{Dialog, RoomWindow, named};
use agent_room_agents::Cancel;
use agent_room_core::model::*;
use agent_room_engine::files;
use gpui_kit::component::input::{Input, InputEvent, InputState, MoveDown, MoveUp};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::rc::Rc;
use std::time::Duration;

/// How many files are offered, and how many rooms before anything is typed.
const FEW: usize = 8;
const WAIT: &str = "Wait for the agents to finish";
const NO_FOLDER: &str = "Open a project folder first";

type Act = Rc<dyn Fn(&mut RoomWindow, &mut Window, &mut Context<RoomWindow>)>;

pub struct Palette {
    query: Entity<InputState>,
    active: usize,
    /// The files that were found, and for which words.
    files: (String, Vec<String>),
    looking: Option<Cancel>,
    list: ScrollHandle,
}

struct Entry {
    id: String,
    group: &'static str,
    title: String,
    detail: String,
    glyph: Glyph,
    keys: String,
    /// Why it can't be used right now.
    blocked: &'static str,
    act: Act,
}

impl Entry {
    fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = detail.into();
        self
    }

    fn keys(mut self, keys: impl Into<String>) -> Self {
        self.keys = keys.into();
        self
    }

    fn blocked(mut self, when: bool, why: &'static str) -> Self {
        if when && self.blocked.is_empty() {
            self.blocked = why;
        }
        self
    }
}

/// Rooms, workstreams, files and what waits for the user each have their colour. The rest stays quiet.
fn hue(group: &str, glyph: Glyph) -> Hue {
    match group {
        "Needs you" => AMBER,
        "Rooms" if glyph == glyph::WORKFLOW => VIOLET,
        "Rooms" => BLUE,
        "Files" => ORANGE,
        _ => GREY,
    }
}

fn entry(group: &'static str, id: impl Into<String>, glyph: Glyph, title: impl Into<String>, act: impl Fn(&mut RoomWindow, &mut Window, &mut Context<RoomWindow>) + 'static) -> Entry {
    Entry { id: id.into(), group, title: title.into(), detail: String::new(), glyph, keys: String::new(), blocked: "", act: Rc::new(act) }
}

/// How well something matches what was typed. Lower is better.
fn rank(title: &str, detail: &str, group: &str, query: &str) -> Option<u8> {
    let title = title.to_lowercase();
    let all = format!("{title} {detail} {group}").to_lowercase();
    let words: Vec<&str> = all.split(|c: char| !c.is_alphanumeric()).collect();
    let mut parts = query.split_whitespace();
    if query.is_empty() || title.starts_with(query) {
        Some(0)
    } else if parts.clone().all(|part| words.iter().any(|word| word.starts_with(part))) {
        Some(1)
    } else {
        parts.all(|part| title.contains(part)).then_some(2)
    }
}

fn shown(entries: Vec<Entry>, query: &str) -> Vec<Entry> {
    let mut found: Vec<(u8, Entry)> = entries.into_iter().filter_map(|entry| Some((rank(&entry.title, &entry.detail, entry.group, query)?, entry))).collect();
    let order = |group: &str| ["Needs you", "Rooms", "Actions", "Files"].iter().position(|g| *g == group);
    found.sort_by_key(|(rank, entry)| (order(entry.group), *rank));
    let mut rooms = 0;
    found.into_iter().map(|(_, entry)| entry).filter(|entry| {
        rooms += usize::from(entry.group == "Rooms");
        entry.group != "Rooms" || !query.is_empty() || rooms <= FEW
    }).collect()
}

/// The latest answer in a room, which a copy of the room ends with.
pub fn fork_at(room: &Room) -> Option<String> {
    room.messages.iter().rev().find(|m| m.role == MessageRole::Assistant && !m.content.trim().is_empty()).map(|m| m.id.clone())
}

impl RoomWindow {
    pub fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hint = if self.room().workspace_path.is_some() { "Search rooms, actions and files…" } else { "Search rooms, actions…" };
        let query = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        cx.subscribe_in(&query, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => this.palette_changed(window, cx),
            InputEvent::PressEnter { .. } => this.palette_choose(None, window, cx),
            _ => {}
        })
        .detach();
        self.open_dialog(Dialog::Palette(Palette { query: query.clone(), active: 0, files: Default::default(), looking: None, list: ScrollHandle::new() }), window, cx);
        query.update(cx, |state, cx| state.focus(window, cx));
    }

    fn palette(&mut self) -> Option<&mut Palette> {
        match &mut self.dialog {
            Some(Dialog::Palette(palette)) => Some(palette),
            _ => None,
        }
    }

    fn palette_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.room().workspace_path.clone();
        let Some(palette) = self.palette() else { return };
        palette.active = 0;
        palette.list.set_offset(point(px(0.), px(0.)));
        if let Some(before) = palette.looking.take() {
            before.cancel();
        }
        cx.notify();
        let typed = palette.query.read(cx).value().trim().to_owned();
        let Some(root) = root.filter(|_| typed.chars().count() >= 2) else { return };
        let cancel = Cancel::new();
        palette.looking = Some(cancel.clone());
        cx.spawn_in(window, async move |this, cx| {
            // Not while someone is still typing.
            cx.background_executor().timer(Duration::from_millis(120)).await;
            if cancel.is_set() {
                return;
            }
            let (stop, words) = (cancel.clone(), typed.clone());
            let found = cx.background_executor().spawn(async move { files::find(&root, &words, &stop) }).await.unwrap_or_default();
            this.update(cx, |this, cx| {
                if let Some(palette) = this.palette().filter(|_| !cancel.is_set()) {
                    let found: Vec<String> = found.into_iter().filter(|path| !path.ends_with('/')).collect();
                    palette.files = (typed.to_lowercase(), crate::suggest::match_files(&found, &typed));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn entries(&self) -> Vec<Entry> {
        // With another PC's room or a project on the screen, nothing here may change the room of this PC behind it.
        let away = !self.room_shows();
        let room = self.shown();
        let (stream, busy, folder) = (room.is_workstream(), !self.opens_elsewhere() && self.live.busy(&room.id), room.workspace_path.is_some());
        let order = self.order();
        let asks = |room: &Room| self.live.asks.iter().any(|ask| ask.room_id == room.id);
        let mut all = Vec::new();
        let rooms = || order.iter().map(|at| (*at, &self.rooms[*at]));
        for (at, room) in rooms().filter(|(_, room)| asks(room)) {
            all.push(entry("Needs you", format!("need-{}", room.id), glyph::CIRCLE_ALERT, room.name.clone(), move |this, window, cx| this.visit(at, window, cx)).detail("Waiting for your approval"));
        }
        for (at, room) in rooms().filter(|(_, room)| !asks(room)) {
            let count = room.diff_proposals.iter().filter(|p| p.status == ProposalStatus::Pending).count();
            if count > 0 {
                all.push(entry("Needs you", format!("changes-{}", room.id), glyph::FILE_DIFF, room.name.clone(), move |this, window, cx| {
                    this.visit(at, window, cx);
                    this.set_panel(Some(Panel::Changes), cx);
                }).detail(format!("{count} {} to review", if count == 1 { "change" } else { "changes" })));
            }
        }
        for (place, (at, other)) in rooms().enumerate() {
            let kind = if other.id == room.id && !away { "Open now" } else if other.is_workstream() { "Workstream" } else { "Room" };
            let detail = [Some(kind.to_owned()), self.live.busy(&other.id).then(|| "Working".to_owned()), other.workspace_path.as_deref().map(|path| folder_name(path).to_owned())];
            let row = entry("Rooms", format!("room-{}", other.id), if other.is_workstream() { glyph::WORKFLOW } else { glyph::MESSAGE_SQUARE }, other.name.clone(), move |this, window, cx| this.visit(at, window, cx)).detail(detail.into_iter().flatten().collect::<Vec<_>>().join(" · "));
            all.push(if place < 9 { row.keys(crate::keys(&(place + 1).to_string())) } else { row });
        }
        for line in &self.github.lines {
            let repo = line.repo.clone();
            let detail = line.issues.map_or_else(|| line.repo.clone(), |count| plural(count, "open issue", "open issues"));
            all.push(entry("GitHub", format!("github-{repo}"), glyph::GITHUB, line.name.clone(), move |this, window, cx| this.open_project(&repo, window, cx)).detail(detail));
        }
        let act = |id: &'static str, glyph: Glyph, title: String, run: fn(&mut RoomWindow, &mut Window, &mut Context<RoomWindow>)| entry("Actions", id, glyph, title, run);
        let kind = if stream { "workstream" } else { "room" };
        all.extend([
            act("new", glyph::PLUS, "New room".into(), |this, window, cx| this.new_room(window, cx)).keys(crate::keys("N")),
            act("new-workstream", glyph::WORKFLOW, "New workstream".into(), |this, window, cx| this.new_stream(window, cx)).keys(crate::keys("Shift N")),
            act("add-project", glyph::GITHUB, "Add a GitHub project…".into(), |this, window, cx| this.follow_project(window, cx)),
            act("find", glyph::SEARCH, "Find in chat".into(), |this, window, cx| this.open_find(window, cx)).keys(crate::keys("F")).blocked(room.messages.is_empty(), "Nothing to find yet"),
            act("side", crate::inspector::side_name(room.workstream.is_some()).1, if room.workstream.is_some() { "Talk to the orchestrator" } else { "Open the side chat" }.into(), |this, window, cx| this.open_side(String::new(), window, cx)).detail(if room.workstream.is_some() { "Without stopping the work. Or type /btw in the message box." } else { "Ask without interrupting. Or type /btw in the message box." }),
        ]);
        if room.board().is_some() {
            all.push(act("tasks", glyph::LIST_TODO, "Open tasks".into(), |this, _, cx| this.set_panel(Some(Panel::Tasks), cx)));
        }
        all.extend([
            act("changes", glyph::FILE_DIFF, "Review changes".into(), |this, _, cx| this.set_panel(Some(Panel::Changes), cx)),
            act("terminal", glyph::SQUARE_TERMINAL, "Open the terminal".into(), |this, _, cx| this.set_panel(Some(Panel::Terminal), cx)),
            act("memory", glyph::BRAIN, "Open room memory".into(), |this, _, cx| this.set_panel(Some(Panel::Memory), cx)),
            act("costs", glyph::COINS, "Check costs".into(), |this, _, cx| this.set_panel(Some(Panel::Costs), cx)),
        ]);
        if !stream {
            all.push(act("fork", glyph::GIT_FORK, "Fork room".into(), |this, window, cx| this.fork(None, window, cx)).detail("Copy this room up to its latest reply").blocked(busy, WAIT).blocked(fork_at(&room).is_none(), "Needs a reply first"));
            all.push(act("to-workstream", glyph::WORKFLOW, "Turn into workstream".into(), |this, window, cx| this.turn_into_stream(window, cx)).detail("Keep this conversation and let an orchestrator plan the rest").blocked(busy, WAIT));
        }
        let locked = room.read_only_workspace;
        all.extend([
            act("editor", glyph::CODE_XML, format!("Open in {}", self.editor_name()), |this, window, cx| this.open_outside(None, window, cx)).blocked(!folder, NO_FOLDER),
            act("reveal", glyph::FOLDER_SEARCH, "Show project folder".into(), |this, _, cx| this.show_folder(cx)).blocked(!folder, NO_FOLDER),
            act("folder", glyph::FOLDER_OPEN, "Open project folder…".into(), |this, window, cx| this.open_folder(window, cx)).blocked(busy, WAIT),
            act("lock", if locked { glyph::LOCK_KEYHOLE_OPEN } else { glyph::LOCK_KEYHOLE }, if locked { "Allow file changes" } else { "Lock project files" }.into(), |this, window, cx| this.toggle_lock(window, cx)),
            act("rename", glyph::PENCIL, format!("Rename {kind}"), |this, window, cx| this.rename(window, cx)),
            act("checkpoint", glyph::BOOKMARK_PLUS, "Save checkpoint".into(), |this, window, cx| this.checkpoint(window, cx)).blocked(busy, WAIT),
            act("archive", glyph::ARCHIVE, format!("Archive {kind}"), |this, window, cx| this.put_away_room(window, cx)),
            act("delete", glyph::TRASH_2, format!("Delete {kind}…"), |this, window, cx| this.delete_room(window, cx)),
            act("archived", glyph::ARCHIVE_RESTORE, "Archived rooms".into(), |this, window, cx| this.open_archive(window, cx)),
            act("settings", glyph::SETTINGS_2, "Settings".into(), |this, window, cx| this.open_settings(Page::Agents, window, cx)).keys(crate::keys(",")),
        ]);
        let newer: Vec<String> = self.updates.iter().filter(|cli| cli.ready()).map(|cli| format!("{} {}", cli.name, cli.latest.as_deref().unwrap_or_default())).collect();
        all.extend([
            act("clis", glyph::CIRCLE_ARROW_UP, "Agent CLIs".into(), |this, window, cx| this.open_settings(Page::Manage, window, cx)).detail(if newer.is_empty() { "Versions and updates".into() } else { format!("{} available", newer.join(", ")) }),
            act("check", glyph::REFRESH_CW, "Check for agent CLI updates".into(), |this, window, cx| {
                this.open_settings(Page::Manage, window, cx);
                this.check_updates(window, cx);
            }),
            act("sidebar", glyph::PANEL_LEFT, format!("{} the sidebar", if self.fits.bar { "Hide" } else { "Show" }), |this, _, cx| {
                this.toggle_bar(cx);
                cx.notify();
            }).keys(crate::keys("B")),
            act("inspector", glyph::PANEL_RIGHT, format!("{} the side panel", if self.panel.is_some() { "Hide" } else { "Show" }), |this, _, cx| this.toggle_inspector(cx)).keys(crate::keys("J")),
            act("shortcuts", glyph::KEYBOARD, "Keyboard shortcuts".into(), |this, window, cx| this.open_dialog(Dialog::Shortcuts, window, cx)).keys(crate::keys("/")),
            act("help", glyph::CIRCLE_HELP, "Quick guide".into(), |this, window, cx| this.open_dialog(Dialog::Guide, window, cx)),
            act("quit", glyph::X, "Quit AI Agent Room".into(), |this, window, cx| this.quit(window, cx)),
        ]);
        if busy {
            all.push(act("stop", glyph::SQUARE, "Stop the agents".into(), |this, window, cx| {
                let id = this.shown().id.clone();
                this.stop(&id, window, cx);
            }).keys("Esc"));
        }
        if away {
            const ANYWHERE: [&str; 13] = ["new", "new-workstream", "add-project", "find", "archived", "settings", "clis", "check", "sidebar", "shortcuts", "help", "quit", "stop"];
            all.retain(|entry| entry.group != "Actions" || ANYWHERE.contains(&entry.id.as_str()));
        }
        all
    }

    fn palette_rows(&self, palette: &Palette, cx: &App) -> Vec<Entry> {
        let query = palette.query.read(cx).value().trim().to_lowercase();
        let mut rows = shown(self.entries(), &query);
        if query.chars().count() >= 2 && palette.files.0 == query {
            rows.extend(palette.files.1.iter().take(FEW).cloned().map(|path| {
                let name = path.rsplit('/').next().unwrap_or(&path).to_owned();
                entry("Files", format!("file-{path}"), glyph::FILE_CODE_2, name, {
                    let path = path.clone();
                    move |this, window, cx| this.open_file(&path, None, window, cx)
                }).detail(path)
            }));
        }
        rows
    }

    fn palette_step(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some(Dialog::Palette(palette)) = &self.dialog else { return };
        let rows = self.palette_rows(palette, cx);
        let count = rows.len();
        if count == 0 {
            return;
        }
        let Some(palette) = self.palette() else { return };
        palette.active = (palette.active + if down { 1 } else { count - 1 }) % count;
        // The words over each group are rows of the list too.
        let headings = (0..=palette.active).filter(|at| *at == 0 || rows[*at].group != rows[*at - 1].group).count();
        palette.list.scroll_to_item(if palette.active == 0 { 0 } else { palette.active + headings });
        cx.stop_propagation();
        cx.notify();
    }

    fn palette_choose(&mut self, at: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Palette(palette)) = &self.dialog else { return };
        let at = at.unwrap_or(palette.active);
        let Some(chosen) = self.palette_rows(palette, cx).into_iter().nth(at).filter(|entry| entry.blocked.is_empty()) else { return };
        self.close_dialog(window, cx);
        (chosen.act)(self, window, cx);
    }

    pub fn render_palette(&self, palette: &Palette, window: &Window, cx: &Context<Self>) -> AnyElement {
        let rows = self.palette_rows(palette, cx);
        let typed = palette.query.read(cx).value().trim().to_lowercase();
        let waiting = typed.chars().count() >= 2 && palette.files.0 != typed && self.room().workspace_path.is_some();
        let mut list = Vec::new();
        let mut group = "";
        let none = rows.is_empty();
        for (at, row) in rows.into_iter().enumerate() {
            if row.group != group {
                group = row.group;
                list.push(div().px(px(8.)).pt(px(8.)).pb(px(4.)).text_size(SMALL).text_color(c(MUTED)).child(group).into_any_element());
            }
            let words = if row.blocked.is_empty() { row.detail.clone() } else { row.blocked.to_owned() };
            list.push(
                named(div().id(SharedString::from(row.id)), &row.title.clone().into())
                    .role(Role::ListBoxOption)
                    .aria_label(row.title.clone())
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .min_h(px(32.))
                    .px(px(8.))
                    .py(px(4.))
                    .rounded(R_PART)
                    .text_size(BASE)
                    .when(at == palette.active, |this| this.bg(c(HOVER)))
                    .when(!row.blocked.is_empty(), |this| this.opacity(0.5))
                    .when(row.blocked.is_empty(), |this| this.cursor_pointer())
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if let Some(palette) = this.palette().filter(|palette| palette.active != at) {
                            palette.active = at;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| this.palette_choose(Some(at), window, cx)))
                    .child(tile(row.glyph, hue(row.group, row.glyph), 24.0).rounded(R_PART))
                    .child(div().flex_1().min_w_0().child(div().truncate().child(row.title)).when(!words.is_empty(), |this| this.child(div().truncate().text_size(SMALL).text_color(c(MUTED)).child(words))))
                    .when(!row.keys.is_empty(), |this| this.child(key(row.keys)))
                    .into_any_element(),
            );
        }
        let height = (f32::from(window.viewport_size().height) * 0.6).min(460.0);
        div()
            .id("palette")
            .role(Role::Dialog)
            .aria_label("Command palette")
            .w(px(620.))
            .max_w(relative(0.92))
            .overflow_hidden()
            .border_1()
            .border_color(c(EDGE_STRONG))
            .rounded(R_SHEET)
            .bg(c(CARD))
            .shadow(float())
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| this.palette_step(false, cx)))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| this.palette_step(true, cx)))
            .child(
                div().flex().items_center().gap(px(12.)).px(px(16.)).py(px(8.)).border_b_1().border_color(c(LINE)).child(icon(glyph::SEARCH, 16.0, MUTED))
                    .child(div().flex_1().min_w_0().child(Input::new(&palette.query).appearance(false).bordered(false).aria_label("Search rooms, actions and files").text_size(READ)))
                    .child(key("Esc")),
            )
            .child(div().id("palette-list").role(Role::ListBox).max_h(px(height)).overflow_y_scroll().track_scroll(&palette.list).p(px(6.)).children(list).when(none, |this| this.child(div().px(px(8.)).py(px(12.)).text_size(BASE).text_color(c(MUTED)).child(if waiting { "Searching…" } else { "No matches" }))))
            .into_any_element()
    }

    pub fn render_shortcuts(&self, window: &Window, cx: &Context<Self>) -> AnyElement {
        let ctrl = |name: &str| crate::keys(name);
        let all = [
            (ctrl("K"), "Search rooms, actions and files"),
            (ctrl("/"), "Show keyboard shortcuts"),
            (ctrl("N"), "New room"),
            (ctrl("Shift N"), "New workstream"),
            (ctrl("F"), "Find in this chat"),
            (ctrl("L"), "Quote the selected text in your message"),
            (ctrl(","), "Settings"),
            (ctrl("B"), "Show or hide the sidebar"),
            (ctrl("J"), "Show or hide the side panel"),
            (ctrl("S"), "Save the open file"),
            (ctrl("PageUp / PageDown"), "Previous or next room"),
            (ctrl("1 – 9"), "Go to a room in sidebar order"),
            ("Enter".into(), "Send, or queue while agents work"),
            ("Shift Enter".into(), "New line"),
            ("↑".into(), "Edit your last message or a queued one"),
            ("/".into(), "Commands, such as /btw to ask on the side"),
            ("@".into(), "Choose a lead agent or mention a file"),
            ("Esc".into(), "Stop the agents, or close a window"),
        ];
        dialog(540., "Keyboard shortcuts", cx)
            .child(div().id("shortcut-list").max_h(window.viewport_size().height * 0.9 - px(90.)).overflow_y_scrollbar().children(all.into_iter().enumerate().map(|(at, (keys, does))| {
                div().flex().items_center().gap(px(12.)).py(px(6.)).when(at > 0, |this| this.border_t_1().border_color(c(LINE))).text_size(BASE).child(div().w(px(170.)).flex_none().flex().child(key(keys))).child(div().flex_1().min_w_0().text_color(c(MUTED)).child(does))
            })))
            .into_any_element()
    }

    /// Copies the open room up to an answer, or up to the latest one.
    pub fn fork(&mut self, message: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let room = self.room();
        let Some(message) = message.or_else(|| fork_at(&room)) else { return };
        if self.live.busy(&room.id) {
            return self.tell("Wait for the agents to finish, then fork.".into(), cx);
        }
        let id = room.id.clone();
        self.work(window, cx, move |engine| Ok(engine.store.fork(&id, &message)?), |this, room, window, cx| {
            let name = room.name.clone();
            this.add_room(room, window, cx);
            this.tell(format!("Forked into {name}. The original room is unchanged."), cx);
        });
    }

    /// Everything that can be done with the open room, in one menu.
    pub fn room_actions(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let room = self.room();
        let (busy, stream, folder) = (self.live.busy(&room.id), room.is_workstream(), room.workspace_path.is_some());
        let health = agent_room_core::context::context_health(&room, *self.settings.context_budget_tokens);
        let kind = if stream { "workstream" } else { "room" };
        let few = self.connected().len() < 2;
        let empty = room.messages.is_empty();
        let hint = |blocked: bool, why: &'static str| if blocked { why } else { "" };
        let item = |id: &'static str, glyph: Glyph, label: String, why: &'static str| {
            let item = Item::new(id, label).glyph(glyph).blocked(!why.is_empty());
            if why.is_empty() { item } else { item.hint(why) }
        };
        sheet(262.)
            .child(title("Room actions"))
            .when(!stream, |this| {
                this.child(item("war-room", glyph::FLAME, "War Room".into(), if busy { WAIT } else if few { "Connect another agent first" } else { hint(empty, "Say what is wrong first") }).on(cx, |this, window, cx| this.call_everyone(None, window, cx)))
            })
            .when(room.workstream.is_some(), |this| this.child(item("stream-settings", glyph::SLIDERS_HORIZONTAL, "Workstream settings".into(), "").on(cx, |this, window, cx| this.change_stream(window, cx))))
            .child(item("compact-room", glyph::MINIMIZE_2, "Compact history".into(), if busy { WAIT } else { hint(health.active <= 4, "Nothing to summarize yet") }).aside(format!("{}% used", (health.ratio * 100.0).round().min(100.0))).on(cx, |this, window, cx| this.compact(window, cx)))
            .child(item("fresh-room", glyph::ROTATE_CCW, "Fresh sprint".into(), "").on(cx, |this, window, cx| this.fresh(window, cx)))
            .when(!stream, |this| {
                this.child(item("fork-room", glyph::GIT_FORK, "Fork room".into(), if busy { WAIT } else { hint(fork_at(&room).is_none(), "Needs a reply first") }).on(cx, |this, window, cx| this.fork(None, window, cx)))
                    .child(item("into-stream", glyph::WORKFLOW, "Turn into workstream".into(), hint(busy, WAIT)).on(cx, |this, window, cx| this.turn_into_stream(window, cx)))
            })
            .child(item("rename-room", glyph::PENCIL, format!("Rename {kind}"), "").on(cx, |this, window, cx| this.rename(window, cx)))
            .child(item("save-checkpoint", glyph::BOOKMARK_PLUS, "Save checkpoint".into(), hint(busy, WAIT)).on(cx, |this, window, cx| this.checkpoint(window, cx)))
            .child(item("archive-room", glyph::ARCHIVE, format!("Archive {kind}"), "").on(cx, |this, window, cx| this.put_away_room(window, cx)))
            .child(item("delete-this-room", glyph::TRASH_2, format!("Delete {kind}…"), "").on(cx, |this, window, cx| this.delete_room(window, cx)))
            .child(crate::menu::rule())
            .child(item("find-in-chat", glyph::SEARCH, "Find in chat".into(), hint(empty, "Nothing to find yet")).aside(crate::keys("F")).on(cx, |this, window, cx| this.open_find(window, cx)))
            .child(item("open-in", glyph::CODE_XML, format!("Open in {}", self.editor_name()), hint(!folder, NO_FOLDER)).on(cx, |this, window, cx| this.open_outside(None, window, cx)))
            .child(item("show-folder", glyph::FOLDER_SEARCH, "Show project folder".into(), hint(!folder, NO_FOLDER)).on(cx, |this, _, cx| this.show_folder(cx)))
            .child(item("quick-guide", glyph::CIRCLE_HELP, "Quick guide".into(), "").on(cx, |this, window, cx| this.open_dialog(Dialog::Guide, window, cx)))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn ranks_what_was_typed() {
        assert_eq!(rank("New room", "", "Actions", ""), Some(0));
        assert_eq!(rank("New room", "", "Actions", "new r"), Some(0));
        assert_eq!(rank("New room", "", "Actions", "room new"), Some(1));
        assert_eq!(rank("Agent CLIs", "Versions and updates", "Actions", "upd"), Some(1));
        assert_eq!(rank("Checkpoint", "", "Actions", "point"), Some(2));
        assert_eq!(rank("New room", "", "Actions", "xyz"), None);
    }

    #[test]
    fn shows_few_rooms_until_something_is_typed() {
        let all = || (0..12).map(|n| entry("Rooms", n.to_string(), glyph::PLUS, format!("Room {n}"), |_, _, _| {})).chain([entry("Actions", "new", glyph::PLUS, "New room", |_, _, _| {}), entry("Needs you", "need", glyph::PLUS, "Room 3", |_, _, _| {})]).collect::<Vec<_>>();
        let found = shown(all(), "");
        assert_eq!((found.len(), found[0].group, found[9].group), (10, "Needs you", "Actions"));
        assert_eq!(shown(all(), "room 1").iter().filter(|e| e.group == "Rooms").count(), 3);
        // What was typed ends the group of rooms first, then the actions.
        assert_eq!(shown(all(), "new").iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["new"]);
    }

    #[test]
    fn copies_a_room_up_to_its_latest_answer() {
        let message = |id: &str, role, content: &str| RoomMessage { id: id.into(), role, content: content.into(), ..Default::default() };
        let mut room = Room { messages: vec![message("a", MessageRole::Assistant, "Yes"), message("b", MessageRole::Assistant, " "), message("c", MessageRole::User, "Thanks")], ..Default::default() };
        assert_eq!(fork_at(&room).as_deref(), Some("a"));
        room.messages.remove(0);
        assert_eq!(fork_at(&room), None);
    }
}
