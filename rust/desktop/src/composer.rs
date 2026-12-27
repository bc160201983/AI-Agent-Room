//! The message box, its menus and the waiting messages above it. Mirrors `src/components/Composer.tsx`.

use crate::format::grouped;
use crate::glyphs as glyph;
use crate::icons::{Glyph, icon, mark, spinner, tile};
use crate::inspector::Panel;
use crate::live::{Back, REVIEW_FILES};
use crate::menu::{Item, Menu, button, chip, rule, sheet, switch, title, words};
use crate::suggest::{self, Kind, Token};
use crate::theme::*;
use crate::window::{RoomWindow, icon_button, pressable, small_button, tip};
use agent_room_core::autonomy::AUTONOMY_LEVELS;
use agent_room_core::catalog::{PLAYBOOKS, effective_effort, effort_label, effort_levels, short_label, uses_agy};
use agent_room_core::context::context_health;
use agent_room_core::make::StreamPatch;
use agent_room_core::model::*;
use agent_room_core::rules::with_pace;
use agent_room_core::workstream::{effort_name, model_name};
use agent_room_engine::attachments::{self, Attachment, Content, MAX_FILES, Queued};
use agent_room_engine::files;
use gpui_kit::component::input::{Enter, Escape, IndentInline, InputEvent, InputState, MoveDown, MoveUp, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// A message that is not sent yet.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    pub text: String,
    pub files: Vec<Attachment>,
}

impl Draft {
    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty() && self.files.is_empty()
    }
}

/// The boxes the user writes in, and what they suggest.
pub struct Writing {
    pub prompt: Entity<TextareaState>,
    pub side: Entity<TextareaState>,
    /// The message for a room on another PC.
    pub remote: Entity<TextareaState>,
    pub remote_hint: SharedString,
    /// A fact the user wants remembered for the project.
    pub note: Entity<InputState>,
    pub side_drafts: HashMap<String, String>,
    /// What was typed for rooms on other PCs, by the name this window knows them by.
    pub away_drafts: HashMap<String, String>,
    hints: (SharedString, SharedString),
    /// Attached pictures, ready to draw.
    pictures: HashMap<(String, u64), Arc<Image>>,
    /// Files that are still being read.
    pub reading: usize,
    /// How many pictures were pasted into the message that is being written.
    pasted: usize,
    /// How many lines the message box shows at most.
    lines: usize,
    /// Suggestions show while typing, until one is chosen or Escape is pressed.
    suggesting: bool,
    chosen: usize,
    /// The project's files for the last @name, and the one being looked for.
    found: Option<(String, Vec<String>)>,
    looking: Option<String>,
    /// How far back in the earlier messages the user went.
    recalled: Option<usize>,
}

impl Writing {
    /// A long message scrolls in its box instead of pushing the box out of a low window.
    pub fn keep_in_view(&mut self, lines: usize, cx: &mut App) {
        if self.lines != lines {
            self.lines = lines;
            for field in [&self.prompt, &self.remote] {
                field.update(cx, |state, cx| state.set_auto_grow(1, lines, cx));
            }
        }
    }

    pub fn new(window: &mut Window, cx: &mut Context<RoomWindow>) -> Self {
        let prompt = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 15).submit_on_enter(true));
        let side = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 6).submit_on_enter(true));
        cx.subscribe_in(&prompt, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => {
                this.writing.suggesting = true;
                this.writing.chosen = 0;
                this.look_for_files(window, cx);
                this.typed(cx);
                cx.notify();
            }
            InputEvent::Focus | InputEvent::Blur => cx.notify(),
            _ => {}
        })
        .detach();
        cx.subscribe_in(&side, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { shift: false, .. } => this.submit_side(window, cx),
            InputEvent::Change => {
                this.typed(cx);
                cx.notify();
            }
            _ => {}
        })
        .detach();
        let remote = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 15).submit_on_enter(true));
        cx.subscribe_in(&remote, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { shift: false, .. } => this.send_there(window, cx),
            InputEvent::Change => {
                this.typed(cx);
                cx.notify();
            }
            InputEvent::Focus | InputEvent::Blur => cx.notify(),
            _ => {}
        })
        .detach();
        let note = cx.new(|cx| InputState::new(window, cx).placeholder("Remember something, then Enter"));
        cx.subscribe_in(&note, window, |this, state, event: &InputEvent, window, cx| {
            let text = state.read(cx).value().trim().to_owned();
            let folder = this.rooms.get(this.open).and_then(|r| r.workspace_path.clone());
            if let (InputEvent::PressEnter { .. }, false, Some(folder)) = (event, text.is_empty(), folder) {
                state.update(cx, |state, cx| state.set_value("", window, cx));
                this.work(window, cx, move |engine| Ok(engine.store.remember(&folder, &text, None)?), |this, new, _, cx| {
                    this.notes.take();
                    this.tell(if new { "Remembered for every room in this project" } else { "This is already remembered" }.into(), cx);
                });
            }
        })
        .detach();
        Writing {
            prompt,
            side,
            remote,
            remote_hint: SharedString::default(),
            note,
            side_drafts: HashMap::new(),
            away_drafts: HashMap::new(),
            hints: Default::default(),
            pictures: HashMap::new(),
            reading: 0,
            pasted: 0,
            suggesting: false,
            chosen: 0,
            lines: 15,
            found: None,
            looking: None,
            recalled: None,
        }
    }
}

/// Something the user can do by typing its name after a slash.
#[derive(Clone, Debug, PartialEq)]
enum Command {
    Setup,
    Orchestrator,
    Pause,
    Mode(CollaborationMode),
    Agent,
    WarRoom,
    Fresh,
    Attach,
    Folder,
    Compact,
    Lock,
    Checkpoint,
    New,
    Workstream,
    Btw,
    Side,
    Show(Panel),
    Playbook(usize),
    Stop,
}

/// What a suggestion does when it is chosen.
#[derive(Clone, Debug, PartialEq)]
enum Choice {
    Command(Command),
    Agent(ProviderId),
    File(String),
}

struct Suggestion {
    name: String,
    detail: String,
    glyph: Glyph,
    /// Why it can't be used now.
    blocked: &'static str,
    choice: Choice,
}

pub struct ModeInfo {
    pub id: CollaborationMode,
    pub title: &'static str,
    pub glyph: Glyph,
    pub desc: &'static str,
}

pub static MODES: [ModeInfo; 3] = [
    ModeInfo { id: CollaborationMode::Lead, title: "Lead", glyph: glyph::CROWN, desc: "One agent leads and can consult teammates" },
    ModeInfo { id: CollaborationMode::Council, title: "Council", glyph: glyph::USERS, desc: "Every agent answers, then a judge combines them" },
    ModeInfo { id: CollaborationMode::Pipeline, title: "Pipeline", glyph: glyph::GIT_BRANCH, desc: "Plan, build and review in sequence" },
];

const STARTERS: [(&str, &str, Glyph, CollaborationMode, &str); 3] = [
    ("Find a bug", "Trace a problem to its cause", glyph::BUG, CollaborationMode::Lead, "Diagnose this bug, explain its root cause and propose a minimal fix.\n\nWhat I observed: "),
    ("Review code", "Compare agent feedback", glyph::SCAN_SEARCH, CollaborationMode::Council, "Review the following code for correctness, performance and missing tests. Prioritize the most important findings.\n\n"),
    ("Build a feature", "Plan, implement and verify", glyph::CODE_XML, CollaborationMode::Pipeline, "Design, implement and review the following feature. Include verification steps.\n\n"),
];

const EFFORTS: [ReasoningEffort; 6] = [ReasoningEffort::Default, ReasoningEffort::Low, ReasoningEffort::Medium, ReasoningEffort::High, ReasoningEffort::XHigh, ReasoningEffort::Max];
pub const BUSY: &str = "Available when the agents finish";

pub fn autonomy_glyph(level: &Autonomy) -> Glyph {
    match level {
        Autonomy::Medium => glyph::SHIELD_HALF,
        Autonomy::High => glyph::ZAP,
        Autonomy::Full => glyph::SHIELD_OFF,
        _ => glyph::SHIELD,
    }
}

pub fn autonomy_title(level: &Autonomy) -> &'static str {
    AUTONOMY_LEVELS.iter().find(|l| l.id == *level).unwrap_or(&AUTONOMY_LEVELS[0]).title
}

/// The levels of autonomy as the rows of a menu.
pub fn autonomy_rows(value: &Autonomy, choose: fn(&mut RoomWindow, Autonomy, &mut Window, &mut Context<RoomWindow>), cx: &Context<RoomWindow>) -> AnyElement {
    let rows = AUTONOMY_LEVELS.iter().enumerate().map(|(at, level)| {
        Item::new(("autonomy", at), level.title).glyph(autonomy_glyph(&level.id)).detail(level.desc).chosen(level.id == *value).on(cx, move |this, window, cx| choose(this, level.id.clone(), window, cx))
    });
    sheet(320.)
        .child(title("What agents can do without asking"))
        .children(rows)
        .child(rule())
        .child(words("Tests and builds run your project’s own code. The app judges a command by its text, so it can miss a harmful one."))
        .into_any_element()
}

/// How full the context is, as a small ring.
fn context_ring(percent: f64) -> impl IntoElement {
    crate::icons::arc(18.0, 2.2, 0.0, (percent / 100.0) as f32, c(IDLE), c(if percent >= 80.0 { ASK } else { FAINT }))
}

/// Whether Gemini's program is Antigravity, which has effort levels that Gemini CLI lacks.
pub fn has_agy(settings: &AppSettings) -> bool {
    uses_agy(settings.providers.get(&ProviderId::Gemini).and_then(|cfg| cfg.cli_path.as_deref()))
}

/// Two texts in one box, with a line between them.
fn joined(first: &str, then: &str) -> String {
    [first, then].into_iter().filter(|text| !text.trim().is_empty()).collect::<Vec<_>>().join("\n\n")
}

/// The number in the name of a pasted picture.
fn pasted_number(name: &str) -> Option<usize> {
    name.strip_prefix("Pasted picture ")?.split('.').next()?.parse().ok()
}

/// What was typed, without the words that a playbook put before it.
pub fn without_playbook(text: &str) -> &str {
    PLAYBOOKS.iter().find_map(|book| text.strip_prefix(book.prompt)).unwrap_or(text)
}

/// The agent a message starts with, as in "@gemini look at this". It leads that message.
fn mentioned(text: &str, agents: &[&ProviderConfig]) -> Option<ProviderId> {
    let name = text.trim_start().strip_prefix('@')?;
    let end = name.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(name.len());
    agents.iter().map(|a| &a.id).find(|id| id.as_str().eq_ignore_ascii_case(&name[..end])).cloned()
}

impl RoomWindow {
    pub fn prompt_text(&self, cx: &App) -> String {
        self.writing.prompt.read(cx).value().to_string()
    }

    /// Writes into the message box and puts the caret at a place, or at the end.
    pub fn write(&mut self, text: &str, caret: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let caret = caret.unwrap_or(text.len());
        self.writing.prompt.update(cx, |state, cx| {
            state.set_value(text.to_owned(), window, cx);
            state.set_selected_range(caret..caret, cx);
        });
        self.back_to_room();
    }

    pub fn focus_prompt(&self, window: &mut Window, cx: &mut Context<Self>) {
        // A project's page has no message box.
        if self.github.open.is_some() {
            return self.focus.focus(window, cx);
        }
        let field = if self.remote.is_some() { &self.writing.remote } else { &self.writing.prompt };
        field.update(cx, |state, cx| state.focus(window, cx));
    }

    /// The attached files of the open room's message.
    fn files(&mut self) -> &mut Vec<Attachment> {
        let id = self.room().id.clone();
        &mut self.drafts.entry(id).or_default().files
    }

    /// Keeps what is written when another room opens.
    pub fn put_away_draft(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.rooms.get(self.open).map(|r| r.id.clone()) else { return };
        let text = self.prompt_text(cx);
        self.drafts.entry(id.clone()).or_default().text = text;
        self.writing.side_drafts.insert(id, self.writing.side.read(cx).value().to_string());
    }

    pub fn take_out_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.room().id.clone();
        let text = self.drafts.get(&id).map(|d| d.text.clone()).unwrap_or_default();
        self.write(&text, None, window, cx);
        let side = self.writing.side_drafts.get(&id).cloned().unwrap_or_default();
        self.writing.side.update(cx, |state, cx| state.set_value(side, window, cx));
        (self.writing.suggesting, self.writing.recalled, self.writing.found, self.writing.looking) = (false, None, None, None);
    }

    /// A message that could not be sent goes back into the box, before what is written there by now.
    pub fn give_back(&mut self, room: &str, draft: Draft, window: &mut Window, cx: &mut Context<Self>) {
        let here = self.room().id == room;
        if here {
            self.put_away_draft(cx);
        }
        let now = self.drafts.entry(room.to_owned()).or_default();
        now.text = joined(&draft.text, &now.text);
        now.files.retain(|file| draft.files.iter().all(|before| before.name != file.name));
        now.files.splice(0..0, draft.files);
        if here {
            let text = now.text.clone();
            self.write(&text, None, window, cx);
        }
        self.typed(cx);
    }

    /// The same for a question to the side chat.
    pub fn give_back_question(&mut self, room: &str, question: String, window: &mut Window, cx: &mut Context<Self>) {
        let here = self.room().id == room;
        let now = if here { self.writing.side.read(cx).value().to_string() } else { self.writing.side_drafts.remove(room).unwrap_or_default() };
        let text = joined(&question, &now);
        if here {
            self.writing.side.update(cx, |state, cx| state.set_value(text, window, cx));
        } else {
            self.writing.side_drafts.insert(room.to_owned(), text);
        }
    }

    // --- Sending

    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.prompt_text(cx);
        if let Some(question) = suggest::aside(&text).map(str::to_owned) {
            if !question.is_empty() {
                // The question stays in the box until it can be asked.
                if self.live.answering.contains(&self.room().id) {
                    return self.tell(if self.room().workstream.is_some() { "The orchestrator is still answering. Ask this when it is done." } else { "The side chat is still answering. Ask this when it is done." }.into(), cx);
                }
                if self.connected().is_empty() {
                    return self.tell(self.no_agents().into(), cx);
                }
                self.write("", None, window, cx);
                self.typed(cx);
            }
            return self.open_side(question, window, cx);
        }
        let room = self.room();
        if (text.trim().is_empty() && self.files().is_empty()) || self.writing.reading > 0 {
            return;
        }
        if self.connected().is_empty() {
            return self.tell(self.no_agents().into(), cx);
        }
        if self.files().len() > MAX_FILES {
            return self.tell(format!("Remove files to send up to {MAX_FILES} at a time."), cx);
        }
        let files = std::mem::take(self.files());
        self.write("", None, window, cx);
        self.typed(cx);
        self.writing.recalled = None;
        let words = if text.trim().is_empty() { REVIEW_FILES.to_owned() } else { text.trim().to_owned() };
        if self.live.busy(&room.id) {
            self.enqueue(&room.id, words, files, cx);
        } else {
            self.deliver(&room.id, words, files.clone(), Back::Box(Draft { text, files }), window, cx);
        }
    }

    /// Why nothing can be sent.
    pub fn no_agents(&self) -> &'static str {
        if self.team.is_none() { "Still looking for your agents. Try again in a moment." } else { "No agent can work yet. Install or sign in to Claude Code, Codex or Gemini CLI, then open this app again." }
    }

    pub fn submit_side(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.writing.side.read(cx).value().trim().to_owned();
        if text.is_empty() || self.live.answering.contains(&self.room().id) {
            return;
        }
        // The question stays in the box until it can be asked.
        if self.connected().is_empty() {
            return self.tell(self.no_agents().into(), cx);
        }
        self.writing.side.update(cx, |state, cx| state.set_value("", window, cx));
        self.typed(cx);
        self.ask_side(text, window, cx);
    }

    /// Opens the side chat, and asks the question there when there is one.
    pub fn open_side(&mut self, question: String, window: &mut Window, cx: &mut Context<Self>) {
        self.set_panel(Some(Panel::Side), cx);
        if question.is_empty() {
            self.writing.side.update(cx, |state, cx| state.focus(window, cx));
        } else {
            self.ask_side(question, window, cx);
        }
    }

    // --- Files

    pub fn choose_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let asked = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Attach".into()) });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = asked.await {
                this.update_in(cx, |this, window, cx| this.attach(paths, window, cx)).ok();
            }
        })
        .detach();
    }

    /// Reads files beside the window and adds them to the open room's message.
    pub fn attach(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let root = self.room().workspace_path.clone();
        self.add_files(window, cx, move || paths.into_iter().take(MAX_FILES * 2).map(|path| attachments::load(&path, root.as_deref()).map_err(|error| format!("{}: {error}", path.file_name().unwrap_or_default().to_string_lossy()))).collect());
    }

    fn add_files(&mut self, window: &mut Window, cx: &mut Context<Self>, read: impl FnOnce() -> Vec<Result<Attachment, String>> + Send + 'static) {
        let room = self.room().id.clone();
        self.writing.reading += 1;
        let done = cx.background_executor().spawn(async move { read() });
        cx.spawn_in(window, async move |this, cx| {
            let done = done.await;
            this.update(cx, |this, cx| {
                this.writing.reading -= 1;
                for file in done {
                    match file {
                        Ok(file) => {
                            let files = &mut this.drafts.entry(room.clone()).or_default().files;
                            // Attached again, a file replaces its older copy.
                            files.retain(|known| known.name != file.name);
                            files.push(file);
                        }
                        Err(problem) => this.tell(problem, cx),
                    }
                }
                this.typed(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// A number no other pasted picture of this message has. A file with the same name would take its place.
    fn next_pasted(&mut self) -> usize {
        let reading = self.writing.reading > 0;
        let highest = self.files().iter().filter_map(|file| pasted_number(&file.name)).max().unwrap_or(0);
        self.writing.pasted = highest.max(if reading { self.writing.pasted } else { 0 }) + 1;
        self.writing.pasted
    }

    /// Takes pictures and files from the clipboard. Text is left to the box itself.
    fn paste(&mut self, item: &ClipboardItem, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let mut taken = false;
        for entry in item.entries() {
            match entry {
                ClipboardEntry::Image(image) => {
                    let (bytes, number) = (image.bytes().to_vec(), self.next_pasted());
                    self.add_files(window, cx, move || {
                        let kind = if bytes.starts_with(&[255, 216]) { "jpg" } else if bytes.starts_with(b"RIFF") { "webp" } else { "png" };
                        vec![attachments::from_bytes(format!("Pasted picture {number}.{kind}"), bytes).map_err(|error| error.to_string())]
                    });
                    taken = true;
                }
                ClipboardEntry::ExternalPaths(paths) => {
                    self.attach(paths.paths().to_vec(), window, cx);
                    taken = true;
                }
                ClipboardEntry::String(_) => {}
            }
        }
        taken
    }

    /// Lets the user choose the folder the agents work in.
    pub fn choose_folder(&mut self, window: &mut Window, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, String, &mut Window, &mut Context<Self>) + 'static) {
        let asked = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Choose".into()) });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = asked.await
                && let Some(path) = paths.into_iter().next()
            {
                this.update_in(cx, |this, window, cx| then(this, path.display().to_string(), window, cx)).ok();
            }
        })
        .detach();
    }

    pub fn open_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let room = self.room().id.clone();
        if self.live.busy(&room) {
            return self.tell("Wait for the agents to finish, or stop them, before changing the folder.".into(), cx);
        }
        self.choose_folder(window, cx, move |this, folder, window, cx| {
            this.change_room(room, window, cx, move |room| room.move_to(folder), |this, window, cx| {
                this.show_bar(cx);
                this.browse.open = true;
                this.look_at_files(window, cx);
                this.look_for_repo(window, cx);
            });
        });
    }

    /// Locks the project's files, or allows changes again. Locking also stops the work.
    pub fn toggle_lock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let room = self.room();
        let (id, lock) = (room.id.clone(), !room.read_only_workspace);
        self.work(window, cx, move |engine| {
            engine.change_room(&id, |room| Ok(room.read_only_workspace = lock))?;
            if lock {
                engine.stop(&id);
            }
            Ok(())
        }, |_, (), _, _| {});
    }

    /// Switches the room's orchestrator on or off. Everything it planned and proved stays.
    pub fn toggle_orchestrator(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let room = self.room();
        if self.live.busy(&room.id) {
            return self.tell("Wait for the agents to finish, or stop them first.".into(), cx);
        }
        let on = room.workstream.is_none();
        let connected = self.connected();
        // The room's lead becomes the orchestrator, and everyone else can take tasks too.
        let lead = connected.iter().position(|a| a.id == room.lead_provider).unwrap_or(0);
        let choice = |a: &&ProviderConfig| AgentChoice { provider_id: a.id.clone(), model: a.model.clone(), reasoning_effort: a.reasoning_effort.clone(), ..Default::default() };
        let mut team: Vec<AgentChoice> = connected.iter().map(choice).collect();
        if !team.is_empty() {
            team[..=lead].rotate_right(1);
        }
        let id = room.id.clone();
        self.work(window, cx, move |engine| Ok(engine.store.orchestrate(&id, on, &team)?), |this, room, _, cx| this.take_room(room, cx));
    }

    pub fn pause(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.room().id.clone();
        self.work(window, cx, move |engine| Ok(engine.pause(&id)), |this, paused, _, cx| {
            if !paused {
                this.tell("There is nothing to pause right now. Stop ends the work at once.".into(), cx);
            }
        });
    }

    fn set_task_mode(&mut self, mode: Option<TaskMode>, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.room().id.clone();
        self.work(window, cx, move |engine| Ok(engine.store.patch_stream(&id, StreamPatch { task_mode: Some(mode), ..Default::default() })?), |this, room, _, cx| this.take_room(room, cx));
    }

    fn task_mode_rows(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let current = self.room().workstream.as_ref().and_then(|s| s.task_mode.clone());
        let choices: [(Option<TaskMode>, Glyph, &'static str); 4] = [
            (None, glyph::SPARKLES, "The orchestrator picks the right way for each task"),
            (Some(TaskMode::Lead), glyph::CROWN, "One agent investigates and builds"),
            (Some(TaskMode::Council), glyph::USERS, "Every agent answers and a judge compares. Nothing is changed"),
            (Some(TaskMode::Pipeline), glyph::GIT_BRANCH, "One plans, another builds, a third reviews"),
        ];
        sheet(300.)
            .child(title("How agents work on each task"))
            .children(choices.into_iter().map(|(mode, glyph, about)| {
                let name = crate::rules::mode_name(mode.as_ref());
                Item::new(name, name).glyph(glyph).detail(about).chosen(mode == current).on(cx, move |this, window, cx| this.set_task_mode(mode.clone(), window, cx))
            }))
            .into_any_element()
    }

    pub fn compact(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.room().id.clone();
        self.start(&id.clone(), window, cx, move |engine| engine.compact(&id), |_, _, _| {});
    }

    pub fn call_everyone(&mut self, message: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.room().id.clone();
        self.start(&id.clone(), window, cx, move |engine| engine.war_room(&id, message.as_deref(), ""), |_, _, _| {});
    }

    pub fn start_playbook(&mut self, at: usize, rest: &str, window: &mut Window, cx: &mut Context<Self>) {
        let book = &PLAYBOOKS[at];
        self.patch(window, cx, |room| room.mode = book.mode.clone());
        self.write(&format!("{}{rest}", book.prompt), None, window, cx);
        self.writing.suggesting = false;
        self.focus_prompt(window, cx);
    }

    fn set_effort(&mut self, id: ProviderId, effort: ReasoningEffort, window: &mut Window, cx: &mut Context<Self>) {
        self.change_settings(window, cx, move |settings| {
            if let Some(cfg) = settings.providers.get_mut(&id) {
                cfg.reasoning_effort = effort.clone();
            }
        });
    }

    // --- Suggestions

    fn token(&self, cx: &App) -> Option<Token> {
        let state = self.writing.prompt.read(cx);
        self.writing.suggesting.then(|| suggest::token_at(&state.value(), state.cursor()))?
    }

    /// Looks for the project's files while a name after @ is being typed.
    fn look_for_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let room = self.room();
        let (Some(token), Some(root)) = (self.token(cx).filter(|t| t.kind == Kind::Mention), room.workspace_path.clone()) else {
            self.writing.looking = None;
            return;
        };
        if self.writing.looking.as_ref() == Some(&token.query) || self.writing.found.as_ref().is_some_and(|(query, _)| *query == token.query) {
            return;
        }
        self.writing.looking = Some(token.query.clone());
        let query = token.query;
        cx.spawn_in(window, async move |this, cx| {
            // Fast typing asks only once.
            cx.background_executor().timer(Duration::from_millis(80)).await;
            let asked = query.clone();
            let wanted = |this: &Self| this.writing.looking.as_ref() == Some(&asked);
            if !this.update(cx, |this, _| wanted(this)).unwrap_or(false) {
                return;
            }
            let text = query.clone();
            let found = cx.background_executor().spawn(async move { files::find(&root, &text, &Default::default()).unwrap_or_default() }).await;
            this.update(cx, |this, cx| {
                if wanted(this) {
                    (this.writing.looking, this.writing.found) = (None, Some((query, found)));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn commands(&self, room: &Room, health: usize) -> Vec<(String, String, Glyph, &'static str, Command)> {
        let stream = room.workstream.is_some();
        let busy = self.live.busy(&room.id);
        let later = if busy { BUSY } else { "" };
        let or = |first: &'static str, second: &'static str| if first.is_empty() { second } else { first };
        let mut list: Vec<(String, String, Glyph, &'static str, Command)> = Vec::new();
        let mut add = |name: &str, about: &str, glyph, blocked, command| list.push((name.into(), about.into(), glyph, blocked, command));
        if !room.is_workstream() {
            add("orchestrator", if stream { "Switch the orchestrator off. Its tasks and evidence stay" } else { "Let an orchestrator plan, hand out and check the work here" }, glyph::WORKFLOW, later, Command::Orchestrator);
        }
        if stream {
            add("goal", "Change the goal, models or autonomy", glyph::SLIDERS_HORIZONTAL, "", Command::Setup);
        } else {
            for mode in &MODES {
                add(mode.id.as_str(), mode.desc, mode.glyph, later, Command::Mode(mode.id.clone()));
            }
            add("agent", if room.mode == CollaborationMode::Council { "Choose the judge and effort" } else { "Choose the lead agent and effort" }, glyph::SLIDERS_HORIZONTAL, later, Command::Agent);
            let alone = if self.connected().len() < 2 { "Connect a second agent first" } else if room.messages.is_empty() { "Send a message first" } else { "" };
            add("warroom", "Ask every agent to solve this together", glyph::FLAME, or(later, alone), Command::WarRoom);
            add("fresh", "Continue in a new room with this room’s memory", glyph::SPARKLES, "", Command::Fresh);
        }
        add("attach", "Attach files or images", glyph::PAPERCLIP, "", Command::Attach);
        add("folder", "Open a project folder", glyph::FOLDER_OPEN, later, Command::Folder);
        add("compact", "Summarize older messages to free up context", glyph::MINIMIZE_2, or(later, if health <= 4 { "Needs more than 4 messages" } else { "" }), Command::Compact);
        add("readonly", if room.read_only_workspace { "Allow file changes again" } else { "Lock project files and stop active work" }, glyph::LOCK_KEYHOLE, "", Command::Lock);
        add("checkpoint", "Save a copy of this room", glyph::BOOKMARK_PLUS, later, Command::Checkpoint);
        add("new", "Create a room", glyph::PLUS, "", Command::New);
        add("workstream", "Give agents a goal and let an orchestrator run it", glyph::WORKFLOW, "", Command::Workstream);
        if stream {
            add("tasks", "Open the task list", glyph::LIST_TODO, "", Command::Show(Panel::Tasks));
        }
        add("btw", if stream { "Talk to the orchestrator: /btw then your message" } else { "Ask on the side: /btw then your question" }, crate::inspector::side_name(stream).1, "", Command::Btw);
        add("side", if stream { "Talk to the orchestrator, without stopping the work" } else { "Open the side chat" }, crate::inspector::side_name(stream).1, "", Command::Side);
        add("changes", "Review proposed changes", glyph::FILE_DIFF, "", Command::Show(Panel::Changes));
        add("terminal", "Run a build or test command", glyph::SQUARE_TERMINAL, "", Command::Show(Panel::Terminal));
        add("memory", "Open room memory", glyph::BRAIN, "", Command::Show(Panel::Memory));
        add("costs", "Check spending and caps", glyph::COINS, "", Command::Show(Panel::Costs));
        if !stream {
            for (at, book) in PLAYBOOKS.iter().enumerate() {
                add(book.id, &format!("Playbook: {}", book.name), glyph::SPARKLES, later, Command::Playbook(at));
            }
        }
        if busy && stream {
            add("pause", "Let the agents finish their tasks, then stop", glyph::PAUSE, "", Command::Pause);
        }
        if busy {
            add("stop", "Stop the agents", glyph::SQUARE, "", Command::Stop);
        }
        list
    }

    fn suggestions(&self, cx: &App) -> Vec<Suggestion> {
        let Some(token) = self.token(cx) else { return vec![] };
        let room = self.room();
        if token.kind == Kind::Command {
            let active = context_health(&room, *self.settings.context_budget_tokens).active;
            return suggest::match_commands(self.commands(&room, active), &token.query, |(name, about, ..)| (name, about))
                .into_iter()
                .map(|(name, detail, glyph, blocked, command)| Suggestion { name: format!("/{name}"), detail, glyph, blocked, choice: Choice::Command(command) })
                .collect();
        }
        let text = self.prompt_text(cx);
        let leads = room.workstream.is_none() && room.mode == CollaborationMode::Lead && text[..token.start].trim().is_empty();
        let agents = self.connected().into_iter().filter(|a| leads && a.id.as_str().starts_with(&token.query.to_lowercase())).map(|a| Suggestion {
            name: format!("@{}", a.id),
            detail: format!("{} leads this message", short_label(&a.id)),
            glyph: glyph::BOT,
            blocked: "",
            choice: Choice::Agent(a.id.clone()),
        });
        // Earlier results only help while the same name is being typed further.
        let known = self.writing.found.as_ref().filter(|(query, _)| token.query.starts_with(query.as_str())).map(|(_, paths)| paths.as_slice()).unwrap_or_default();
        let files = suggest::match_files(known, &token.query).into_iter().map(|path| {
            let folder = path.ends_with('/');
            let (place, name) = path.trim_end_matches('/').rsplit_once('/').unwrap_or(("", path.trim_end_matches('/')));
            let detail = if !place.is_empty() { place } else if folder { "Folder" } else { "Project root" };
            Suggestion { name: name.into(), detail: detail.into(), glyph: if folder { glyph::FOLDER } else { glyph::FILE_CODE_2 }, blocked: "", choice: Choice::File(path) }
        });
        agents.chain(files).collect()
    }

    /// Takes the typed /command or @mention out, puts the replacement in its place and returns the whole text.
    fn swap(&mut self, replacement: &str, window: &mut Window, cx: &mut Context<Self>) -> String {
        let text = self.prompt_text(cx);
        let Some(token) = self.token(cx) else { return text };
        let after = &text[token.end..];
        let after = if replacement.is_empty() || replacement.ends_with(' ') { after.strip_prefix(' ').unwrap_or(after) } else { after };
        let next = format!("{}{replacement}{after}", &text[..token.start]);
        self.write(&next, Some(token.start + replacement.len()), window, cx);
        next
    }

    fn choose(&mut self, suggestion: Suggestion, window: &mut Window, cx: &mut Context<Self>) {
        if !suggestion.blocked.is_empty() {
            return;
        }
        match suggestion.choice {
            Choice::Command(command) => {
                let rest = self.swap("", window, cx);
                self.writing.suggesting = false;
                self.run_command(command, &rest, window, cx);
            }
            Choice::Agent(id) => {
                self.swap(&format!("@{id} "), window, cx);
            }
            Choice::File(path) => {
                self.swap(&format!("{path} "), window, cx);
                if !path.ends_with('/')
                    && let Some(root) = &self.room().workspace_path
                {
                    self.attach(vec![PathBuf::from(root).join(&path)], window, cx);
                }
            }
        }
        self.writing.suggesting = false;
        cx.notify();
    }

    fn run_command(&mut self, command: Command, rest: &str, window: &mut Window, cx: &mut Context<Self>) {
        let room = self.room().id.clone();
        match command {
            Command::Setup => self.change_stream(window, cx),
            Command::Orchestrator => self.toggle_orchestrator(window, cx),
            Command::Pause => self.pause(window, cx),
            Command::Mode(mode) => self.patch(window, cx, |room| room.mode = mode),
            Command::Agent => self.menu = Some(Menu::Agent),
            Command::WarRoom => self.call_everyone(None, window, cx),
            Command::Fresh => self.fresh(window, cx),
            Command::Attach => self.choose_files(window, cx),
            Command::Folder => self.open_folder(window, cx),
            Command::Compact => self.compact(window, cx),
            Command::Lock => self.toggle_lock(window, cx),
            Command::Checkpoint => self.checkpoint(window, cx),
            Command::New => self.new_room(window, cx),
            Command::Workstream => self.new_stream(window, cx),
            Command::Btw => self.write(&format!("/btw {}", rest.trim_start()), Some(5), window, cx),
            Command::Side => self.open_side(String::new(), window, cx),
            Command::Show(panel) => self.set_panel(Some(panel), cx),
            Command::Playbook(at) => self.start_playbook(at, rest, window, cx),
            Command::Stop => self.stop(&room, window, cx),
        }
    }

    pub fn fresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.room().id.clone();
        self.work(window, cx, move |engine| Ok(engine.store.fresh_sprint(&id, "")?), Self::add_room);
    }

    // --- Keys

    fn enter(&mut self, action: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        if action.shift {
            return;
        }
        cx.stop_propagation();
        if !self.free() {
            return;
        }
        let mut suggestions = self.suggestions(cx);
        if !action.secondary && !suggestions.is_empty() {
            let at = self.writing.chosen.min(suggestions.len() - 1);
            return self.choose(suggestions.swap_remove(at), window, cx);
        }
        // A half-typed file name isn't sent as a message while its files are being looked up.
        if self.writing.looking.is_some() && !action.secondary && self.token(cx).is_some() {
            return;
        }
        self.submit(window, cx);
    }

    fn arrow(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.suggestions(cx).len();
        if count > 0 {
            self.writing.chosen = (self.writing.chosen.min(count - 1) + if back { count - 1 } else { 1 }) % count;
        } else if !self.recall(back, window, cx) {
            return;
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Goes through earlier messages with the arrow keys. In an empty box, the first is the last one that still waits.
    fn recall(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let text = self.prompt_text(cx);
        let room = self.room();
        let past = suggest::past_prompts(&room.messages);
        let browsing = self.writing.recalled.filter(|at| past.get(*at) == Some(&text.as_str()));
        let blank = text.is_empty() && self.files().is_empty();
        let (range, caret) = {
            let state = self.writing.prompt.read(cx);
            (state.selected_range(), state.cursor())
        };
        if !range.is_empty() || !(browsing.is_some() || (blank && back)) {
            return false;
        }
        // Move through the lines of a longer message before leaving it.
        if (if back { &text[..caret] } else { &text[caret..] }).contains('\n') {
            return false;
        }
        if blank && let Some(last) = self.live.queues.get(&room.id).and_then(|q| q.last()).filter(|q| !self.live.passed.contains(&q.id)).cloned() {
            self.edit_waiting(&room.id, &last.id, window, cx);
            return true;
        }
        let next = match (browsing, back) {
            (None, _) => Some(0),
            (Some(at), true) => Some(at + 1),
            (Some(at), false) => at.checked_sub(1),
        };
        match next.map(|at| (at, past.get(at))) {
            // The oldest one stays.
            Some((_, None)) => browsing.is_some(),
            Some((at, Some(words))) => {
                self.writing.recalled = Some(at);
                self.write(words, None, window, cx);
                self.writing.suggesting = false;
                true
            }
            None => {
                self.writing.recalled = None;
                self.write("", None, window, cx);
                true
            }
        }
    }

    fn prompt_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let room = self.room().id.clone();
        if self.writing.suggesting && (self.token(cx).is_some()) {
            self.writing.suggesting = false;
        } else if self.free() && self.picture.is_none() && self.live.busy(&room) {
            self.stop(&room, window, cx);
        } else {
            return;
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Puts a waiting message back in the box so it can be changed.
    fn edit_waiting(&mut self, room: &str, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.drop_waiting(room, id, cx) else { return };
        let text = joined(&item.text, &self.prompt_text(cx));
        self.files().splice(0..0, item.files);
        self.write(&text, None, window, cx);
        self.writing.suggesting = false;
        self.focus_prompt(window, cx);
    }

    // --- Drawing

    fn queue(&self, room: &Room, queue: &[Queued], docked: bool, cx: &Context<Self>) -> Div {
        let paused = self.live.paused.contains(&room.id);
        let busy = self.live.busy(&room.id);
        let id = room.id.clone();
        let rows = queue.iter().map(|item| {
            let (key, files) = (item.id.clone(), item.files.len());
            let act = |act: fn(&mut Self, &str, &str, &mut Window, &mut Context<Self>)| {
                let (room, key) = (id.clone(), key.clone());
                cx.listener(move |this, _, window, cx| act(this, &room, &key, window, cx))
            };
            let line = div()
                .flex()
                .items_center()
                .gap(px(4.))
                .min_h(px(28.))
                .child(div().id(SharedString::from(format!("waiting-{key}"))).flex_1().min_w_0().truncate().tooltip(tip(item.text.chars().take(600).collect::<String>())).child(if item.text.is_empty() { "Attached files".to_owned() } else { item.text.split_whitespace().collect::<Vec<_>>().join(" ") }))
                .when(files > 0, |this| this.child(div().flex().items_center().gap(px(4.)).mr(px(6.)).text_size(SMALL).text_color(c(MUTED)).child(icon(glyph::PAPERCLIP, 12.0, MUTED)).child(files.to_string())));
            if self.live.passed.contains(&key) {
                return line.child(div().flex_none().mr(px(6.)).text_size(SMALL).text_color(c(LIVE)).child("Agent reads this at its next step"));
            }
            line.when(busy && !paused, |this| {
                let send = pressable(SharedString::from(format!("now-{key}")), "Send to the agent now")
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .h(px(24.))
                    .px(px(8.))
                    .border_1()
                    .border_color(c(EDGE_STRONG))
                    .rounded(R_PART)
                    .text_size(SMALL)
                    .font_weight(FontWeight::MEDIUM)
                    .child(icon(glyph::MESSAGE_SQUARE_SHARE, 14.0, MUTED))
                    .child("Send now");
                this.child(if files > 0 {
                    send.opacity(0.4).cursor_default().tooltip(tip("Messages with files send when the agents finish"))
                } else {
                    send.hover(|s| s.bg(c(HOVER))).tooltip(tip("Send now. The agent reads it at its next step, without stopping its work.")).on_click(act(|this, room, id, _, cx| this.send_now(room, id, cx)))
                })
            })
            .child(small_button(SharedString::from(format!("edit-{key}")), glyph::PENCIL, 13.0, "Edit message").on_click(act(Self::edit_waiting)))
            .child(small_button(SharedString::from(format!("drop-{key}")), glyph::X, 14.0, "Remove message").on_click(act(|this, room, id, _, cx| drop(this.drop_waiting(room, id, cx)))))
        });
        let resume = id.clone();
        div()
            .mx(px(12.))
            .pt(px(8.))
            .pr(px(8.))
            .pb(px(6.))
            .pl(px(12.))
            .border_1()
            .border_b_0()
            .border_color(c(EDGE))
            .when(!docked, |this| this.rounded_t(R_CARD))
            .bg(c(CARD))
            .text_size(BASE)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .min_h(px(24.))
                    .child(div().flex_none().font_weight(FontWeight::MEDIUM).child(if paused { "Paused" } else { "Up next" }))
                    .child(div().flex_1().min_w_0().truncate().text_color(c(MUTED)).child(if paused { "These messages won’t send until you resume." } else { "Sends when the agents finish." }))
                    .when(paused, |this| {
                        this.child(button("resume", "Resume", true).min_h(px(24.)).px(px(8.)).rounded(R_PART).child(icon(glyph::PLAY, 14.0, ON_ACCENT)).child("Resume").on_click(cx.listener(move |this, _, window, cx| {
                            this.live.paused.remove(&resume);
                            this.send_waiting(window, cx);
                            cx.notify();
                        })))
                    }),
            )
            .child(div().id("queue").max_h(px(122.)).overflow_y_scroll().children(rows))
    }

    fn attachments(&mut self, room: &str, cx: &Context<Self>) -> Div {
        let files = self.drafts.get(room).map_or(&[][..], |draft| &draft.files);
        let cards: Vec<_> = files
            .iter()
            .map(|file| {
                let key = (file.name.clone(), file.size);
                if !self.writing.pictures.contains_key(&key)
                    && let Some((bytes, mime)) = file.picture()
                    && let Some(format) = ImageFormat::from_mime_type(mime)
                {
                    self.writing.pictures.insert(key.clone(), Arc::new(Image::from_bytes(format, bytes)));
                }
                let short = file.name.rsplit(['/', '\\']).next().unwrap_or(&file.name).to_owned();
                let cut = matches!(file.content, Content::Text { truncated: true, .. });
                let name = file.name.clone();
                div()
                    .id(SharedString::from(format!("file-{}", file.name)))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .max_w(px(235.))
                    .pl(px(8.))
                    .pr(px(4.))
                    .py(px(4.))
                    .border_1()
                    .border_color(c(EDGE_STRONG))
                    .rounded(R_PART)
                    .bg(c(WELL))
                    .tooltip(tip(file.name.clone()))
                    .child(match self.writing.pictures.get(&key) {
                        Some(picture) => img(picture.clone()).size(px(32.)).flex_none().rounded(R_SIGN).object_fit(ObjectFit::Cover).into_any_element(),
                        None => icon(glyph::FILE_TEXT, 16.0, MUTED).into_any_element(),
                    })
                    .child(
                        div()
                            .min_w_0()
                            .child(div().truncate().text_size(SMALL).child(short))
                            .child(div().flex().gap(px(4.)).text_size(SMALL).text_color(c(MUTED)).child(crate::format::file_size(file.size)).when(cut, |this| this.child(div().text_color(c(ASK)).child("· Excerpt")))),
                    )
                    .child(small_button(SharedString::from(format!("remove-{}", file.name)), glyph::X, 14.0, format!("Remove {}", file.name)).on_click(cx.listener(move |this, _, _, cx| {
                        this.files().retain(|f| f.name != name);
                        this.typed(cx);
                        cx.notify();
                    })))
            })
            .collect();
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .mb(px(8.))
            .children(cards)
            .when(self.writing.reading > 0, |this| this.child(div().flex().items_center().gap(px(6.)).text_size(SMALL).text_color(c(LIVE)).child(spinner(13.0, self.beat)).child("Reading files…")))
    }

    fn suggestion_list(&self, suggestions: Vec<Suggestion>, shown: usize, cx: &Context<Self>) -> Stateful<Div> {
        let at = self.writing.chosen.min(suggestions.len() - 1);
        // Only the part around the chosen one is drawn, so the list never has to scroll by itself.
        let from = (at + 1).saturating_sub(shown);
        let rows = suggestions.into_iter().enumerate().skip(from).take(shown).map(|(n, suggestion)| {
            let agent = if let Choice::Agent(id) = &suggestion.choice { Some(mark(id, 17.0)) } else { None };
            let (blocked, detail) = (!suggestion.blocked.is_empty(), if suggestion.blocked.is_empty() { suggestion.detail.clone() } else { suggestion.blocked.to_owned() });
            div()
                .id(("suggestion", n))
                .role(Role::ListBoxOption)
                .aria_label(suggestion.name.clone())
                .flex()
                .items_center()
                .gap(px(8.))
                .min_h(px(28.))
                .px(px(8.))
                .rounded(R_PART)
                .text_size(BASE)
                .when(n == at, |this| this.bg(c(EDGE)))
                .when(blocked, |this| this.opacity(0.5))
                .when(!blocked, |this| this.cursor_pointer())
                .child(agent.unwrap_or_else(|| icon(suggestion.glyph, 16.0, MUTED)))
                .child(div().flex_none().max_w(relative(0.6)).truncate().child(suggestion.name.clone()))
                .child(div().flex_1().min_w_0().truncate().text_size(SMALL).text_color(c(MUTED)).child(detail))
                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                    if this.writing.chosen != n {
                        this.writing.chosen = n;
                        cx.notify();
                    }
                }))
                // Pressing, not clicking: the box must not lose the caret first.
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    let mut suggestions = this.suggestions(cx);
                    if n < suggestions.len() {
                        this.choose(suggestions.swap_remove(n), window, cx);
                    }
                }))
        });
        div()
            .id("suggestions")
            .role(Role::ListBox)
            .occlude()
            .absolute()
            .left(px(-1.))
            .right(px(-1.))
            .bottom(relative(1.))
            .mb(px(8.))
            .p(px(4.))
            .border_1()
            .border_color(c(EDGE_STRONG))
            .rounded(R_CARD)
            .bg(c(RAISED))
            .shadow(float())
            .children(rows)
    }

    pub fn render_composer(&mut self, room: &Arc<Room>, empty: bool, docked: bool, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let id = room.id.clone();
        let busy = self.live.busy(&id);
        let narrow = self.fits.main < 760.0;
        let height = crate::fit::height(f32::from(window.viewport_size().height), empty);
        self.writing.keep_in_view(height.lines, cx);
        let text = self.prompt_text(cx);
        // The files can be large, so they are looked at where they are.
        let files = self.drafts.get(&id).map_or(0, |draft| draft.files.len());
        let stream = room.workstream.as_ref();
        let council = stream.is_none() && room.mode == CollaborationMode::Council;
        let hint: SharedString = if files > 0 {
            "Ask about the attached files…".into()
        } else if busy {
            "Add a message to send when the agents finish…".into()
        } else if empty {
            if room.workspace_path.is_some() { "Describe a task. Type / for commands or @ for files".into() } else { "Describe a task. Type / for commands".into() }
        } else if council {
            "Ask the Council a follow-up…".into()
        } else {
            "Send a follow-up…".into()
        };
        let side: SharedString = if stream.is_some() { "Ask or tell the orchestrator…" } else { "Ask about this conversation…" }.into();
        if self.writing.hints.1 != side {
            self.writing.hints.1 = side.clone();
            self.writing.side.update(cx, |state, cx| state.set_placeholder(side, window, cx));
        }
        if self.writing.hints.0 != hint {
            self.writing.hints.0 = hint.clone();
            self.writing.prompt.update(cx, |state, cx| state.set_placeholder(hint, window, cx));
        }
        let writing = self.writing.prompt.read(cx).focus_handle(cx).is_focused(window);
        let suggestions = if writing { self.suggestions(cx) } else { vec![] };
        let queue = self.live.queues.get(&id).filter(|q| !q.is_empty()).cloned();
        let view = cx.weak_entity();
        let field = Textarea::new(&self.writing.prompt).appearance(false).bordered(false).aria_label("Message").text_size(READ).line_height(px(20.)).p_0().on_paste(move |item, window, cx| view.update(cx, |this, cx| this.paste(item, window, cx)).unwrap_or(false));
        let too_many = files > MAX_FILES;
        let can_send = (!text.trim().is_empty() || files > 0) && self.writing.reading == 0 && !too_many;
        let show_files = files > 0 || self.writing.reading > 0;
        let attached = show_files.then(|| self.attachments(&id, cx));
        let tools = self.tools(room, &text, busy, can_send, narrow, cx);
        let route = self.route(room, &text, busy, cx);
        let box_ = div()
            .id("prompt-box")
            .relative()
            .pt(px(12.))
            .pb(px(8.))
            .px(px(12.))
            .border_1()
            .border_color(c(if writing { FOCUS } else { EDGE_STRONG }))
            .rounded(R_SHEET)
            .bg(c(RAISED))
            .shadow(glow(writing))
            .cursor_text()
            .capture_action(cx.listener(|this, action: &Enter, window, cx| this.enter(action, window, cx)))
            .capture_action(cx.listener(|this, _: &MoveUp, window, cx| this.arrow(true, window, cx)))
            .capture_action(cx.listener(|this, _: &MoveDown, window, cx| this.arrow(false, window, cx)))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| this.prompt_escape(window, cx)))
            .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                let mut suggestions = this.suggestions(cx);
                if !suggestions.is_empty() {
                    cx.stop_propagation();
                    let at = this.writing.chosen.min(suggestions.len() - 1);
                    this.choose(suggestions.swap_remove(at), window, cx);
                }
            }))
            .on_click(cx.listener(|this, _, window, cx| this.focus_prompt(window, cx)))
            .children(attached)
            .when(too_many, |this| this.child(div().mb(px(8.)).text_size(SMALL).text_color(c(ASK)).child(format!("Attach up to {MAX_FILES} files per message. Remove {} to send.", files - MAX_FILES))))
            .child(div().min_h(px(if empty { 48. } else { 22. })).mx(px(-6.)).child(field))
            .child(tools)
            .when(!suggestions.is_empty(), |this| this.child(deferred(self.suggestion_list(suggestions, height.offers, cx)).with_priority(1)));
        let column = div()
            .w_full()
            .max_w(px(COLUMN))
            .when(empty, |this| this.child(self.welcome(height)))
            .children(queue.map(|queue| self.queue(room, &queue, docked, cx)))
            .child(box_)
            .child(route)
            .when(empty && height.starters, |this| this.child(self.starters(cx)));
        div()
            .id("composer")
            .flex()
            .justify_center()
            .px(px(GUTTER))
            .on_drop(cx.listener(|this, file: &crate::browse::Dragged, window, cx| this.attach(vec![file.0.clone()], window, cx)))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| this.attach(paths.paths().to_vec(), window, cx)))
            .when(empty, |this| this.flex_1().min_h_0().items_center().pb(px(if height.marks { 48. } else { 16. })))
            .when(!empty, |this| this.flex_none().pt(px(if docked { 0. } else { 8. })).pb(px(12.)))
            .child(column)
    }

    fn welcome(&self, height: crate::fit::Height) -> Div {
        if !height.starters {
            return div().flex().justify_center().mb(px(12.)).text_size(HEAD).font_weight(FontWeight::MEDIUM).line_height(px(30.)).child("What are we working on?");
        }
        let team = [ProviderId::Claude, ProviderId::ChatGpt, ProviderId::Gemini];
        div()
            .flex()
            .flex_col()
            .items_center()
            .mb(px(24.))
            .when(height.marks, |this| this.child(div().flex().gap(px(16.)).mb(px(16.)).children(team.iter().map(|id| mark(id, 26.0)))))
            .child(div().text_size(HERO).font_weight(FontWeight::MEDIUM).line_height(px(41.)).child("What are we working on?"))
            .child(div().mt(px(8.)).text_size(READ).text_color(c(MUTED)).child("Bring your AI agents together to plan, build, and review code."))
    }

    fn starters(&self, cx: &Context<Self>) -> Div {
        let card = |id: &'static str, glyph: Glyph, hue: Hue, name: &'static str, about: &'static str| {
            pressable(id, name)
                .flex()
                .items_center()
                .gap(px(12.))
                .min_w_0()
                .px(px(12.))
                .py(px(8.))
                .border_1()
                .border_color(c(EDGE))
                .rounded(R_CARD)
                .hover(|s| s.border_color(c(EDGE_STRONG)).bg(c(TINT)))
                .child(tile(glyph, hue, 28.0).rounded(R_PART))
                .child(div().flex_1().min_w_0().line_height(px(18.)).child(div().truncate().text_size(BASE).font_weight(FontWeight::MEDIUM).child(name)).child(div().truncate().text_size(SMALL).text_color(c(MUTED)).child(about)))
        };
        div()
            .mt(px(20.))
            .grid()
            .grid_cols(if self.fits.main < 560.0 { 1 } else { 2 })
            .gap(px(8.))
            .children(STARTERS.into_iter().zip([ORANGE, BLUE, GREEN]).map(|((name, about, glyph, mode, prompt), hue)| {
                card(name, glyph, hue, name, about).on_click(cx.listener(move |this, _, window, cx| {
                    let mode = mode.clone();
                    this.patch(window, cx, |room| room.mode = mode);
                    let text = prompt.to_owned() + &this.prompt_text(cx);
                    this.write(&text, None, window, cx);
                    this.focus_prompt(window, cx);
                }))
            }))
            .child(card("offer", glyph::WORKFLOW, VIOLET, "Have a bigger job?", "An orchestrator plans and checks it").on_click(cx.listener(|this, _, window, cx| this.new_stream(window, cx))))
    }

    /// The agent that leads the next message, or judges it in a Council.
    fn routing(&self, room: &Room, text: &str) -> Option<ProviderId> {
        let agents = self.connected();
        let council = room.mode == CollaborationMode::Council;
        let preferred = if council { &room.judge_provider } else { &room.lead_provider };
        let named = if room.mode == CollaborationMode::Lead { mentioned(text, &agents) } else { None };
        named.or_else(|| agents.iter().find(|a| a.id == *preferred).or(agents.first()).map(|a| a.id.clone()))
    }

    fn tools(&self, room: &Room, text: &str, busy: bool, can_send: bool, narrow: bool, cx: &Context<Self>) -> Div {
        let id = room.id.clone();
        let health = context_health(room, *self.settings.context_budget_tokens);
        let percent = (health.ratio * 100.0).round().min(100.0);
        let arrow = || icon(glyph::CHEVRON_DOWN, 14.0, FAINT);
        let add = icon_button("add", glyph::PLUS, "Add files, mentions and commands");
        // An ordinary room has a switch for its orchestrator. A workstream always has one.
        let on = room.workstream.is_some();
        let orchestrator = (!room.is_workstream()).then(|| {
            let look = chip("orchestrator", "Orchestrator").role(Role::Switch).flex_none().child(icon(glyph::WORKFLOW, 14.0, if on { TEXT } else { MUTED })).when(!narrow, |this| this.child(div().text_color(c(if on { TEXT } else { MUTED })).child("Orchestrator"))).child(switch(on, false));
            if busy {
                look.opacity(0.45).cursor_default().tooltip(tip(BUSY))
            } else {
                look.tooltip(tip(if on { "Switch the orchestrator off. Its tasks and evidence stay." } else { "Let an orchestrator plan the work, hand it out in the right mode, and check it" })).on_click(cx.listener(|this, _, window, cx| {
                    this.toggle_orchestrator(window, cx);
                    this.focus_prompt(window, cx);
                }))
            }
        });
        let way = room.workstream.as_ref().filter(|s| s.rules.is_some()).map(|stream| {
            let mode = stream.task_mode.as_ref();
            let glyph = match mode {
                Some(TaskMode::Lead) => glyph::CROWN,
                Some(TaskMode::Council) => glyph::USERS,
                Some(TaskMode::Pipeline) => glyph::GIT_BRANCH,
                _ => glyph::SPARKLES,
            };
            let name = crate::rules::mode_name(mode);
            let trigger = chip("task-mode", name).child(icon(glyph, 14.0, MUTED)).map(|this| if self.fits.main < 540.0 { this.tooltip(tip(name)) } else { this.child(name) }).child(arrow());
            self.menu(Menu::Mode, Anchor::BottomLeft, trigger, Self::task_mode_rows, cx)
        });
        let mode = match &room.workstream {
            Some(stream) => {
                let level = stream.autonomy.clone();
                let name = autonomy_title(&level);
                let trigger = chip("autonomy", name).child(icon(autonomy_glyph(&level), 15.0, MUTED)).map(|this| if self.fits.main < 640.0 { this.tooltip(tip(name)) } else { this.child(name) }).child(arrow());
                self.menu(Menu::Autonomy, Anchor::BottomLeft, trigger, move |_, _, cx| autonomy_rows(&level, Self::set_autonomy, cx), cx).into_any_element()
            }
            None => {
                let mode = MODES.iter().find(|m| m.id == room.mode).unwrap_or(&MODES[0]);
                let trigger = chip("mode", mode.title).child(icon(mode.glyph, 14.0, MUTED)).child(mode.title).child(arrow());
                if busy { trigger.opacity(0.45).cursor_default().tooltip(tip(BUSY)).into_any_element() } else { self.menu(Menu::Mode, Anchor::BottomLeft, trigger, Self::mode_rows, cx).into_any_element() }
            }
        };
        let send = |id: &'static str, label: &'static str| pressable(id, label).flex().flex_none().items_center().justify_center().size(px(28.)).ml(px(4.)).rounded_full();
        let stop = id.clone();
        div()
            .flex()
            .items_center()
            .gap(px(2.))
            .mt(px(8.))
            .ml(px(-4.))
            .cursor_default()
            // The buttons do their own things. Only the rest of the box puts the caret back.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(self.menu(Menu::Add, Anchor::BottomLeft, add, Self::add_rows, cx))
            .children(orchestrator)
            .children(way)
            .child(mode)
            .child(div().flex_1())
            .children(self.agent_button(room, text, busy, cx))
            .when(health.active > 0, |this| {
                let trigger = pressable("context-ring", format!("{percent}% of context used")).size(px(28.)).flex_none().flex().items_center().justify_center().rounded(R_PART).cursor_pointer().hover(|s| s.bg(c(HOVER))).tooltip(tip(format!("{percent}% of context used"))).child(context_ring(percent));
                this.child(self.menu(Menu::Context, Anchor::BottomRight, trigger, Self::context_rows, cx))
            })
            .when(busy && can_send, |this| this.child(send("queue-send", "Queue message").bg(c(HOVER)).hover(|s| s.bg(c(IDLE))).tooltip(tip("Send when the agents finish · Enter")).child(icon(glyph::LIST_PLUS, 16.0, TEXT)).on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)))))
            .when(busy && on, |this| {
                let pausing = self.engine.as_ref().is_some_and(|e| e.is_pausing(&id));
                let look = send("pause", "Pause").tooltip(tip(if pausing { "Pausing. The agents finish what they are working on" } else { "Pause: the agents finish their tasks, then the run stops" })).child(icon(glyph::PAUSE, 16.0, if pausing { ASK } else { TEXT }));
                this.child(if pausing { look.cursor_default() } else { look.hover(|s| s.bg(c(EDGE))).on_click(cx.listener(|this, _, window, cx| this.pause(window, cx))) })
            })
            .child(if busy {
                send("stop", "Stop run").bg(c(ACCENT)).hover(|s| s.bg(c(ACCENT_HOVER))).tooltip(tip("Stop · Esc")).child(div().size(px(10.)).rounded(R_MARK).bg(c(ON_ACCENT))).on_click(cx.listener(move |this, _, window, cx| {
                    this.stop(&stop, window, cx);
                    this.focus_prompt(window, cx);
                }))
            } else if can_send {
                send("send", "Send").bg(c(ACCENT)).hover(|s| s.bg(c(ACCENT_HOVER))).tooltip(tip("Send · Enter")).child(icon(glyph::ARROW_UP, 16.0, ON_ACCENT)).on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)))
            } else {
                send("send", "Send").bg(c(EDGE)).cursor_default().child(icon(glyph::ARROW_UP, 16.0, OFF))
            })
    }

    fn set_autonomy(&mut self, level: Autonomy, window: &mut Window, cx: &mut Context<Self>) {
        self.patch(window, cx, |room| {
            if let Some(stream) = &mut room.workstream {
                stream.autonomy = level;
            }
        });
    }

    fn mode_rows(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let current = self.room().mode.clone();
        let rows = MODES.iter().map(|mode| Item::new(mode.title, mode.title).glyph(mode.glyph).detail(mode.desc).chosen(mode.id == current).on(cx, |this, window, cx| this.patch(window, cx, |room| room.mode = mode.id.clone())));
        sheet(292.).child(title("How the agents work together")).children(rows).into_any_element()
    }

    fn add_rows(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let room = self.room();
        let (text, busy, root) = (self.prompt_text(cx), self.live.busy(&room.id), room.workspace_path.is_some());
        let written = !text.trim().is_empty();
        let mut sheet = sheet(292.)
            .child(Item::new("add-files", "Add files or photos").glyph(glyph::PAPERCLIP).on(cx, |this, window, cx| this.choose_files(window, cx)))
            .child(Item::new("add-mention", "Mention a project file").glyph(glyph::AT_SIGN).aside("@").blocked(!root).hint(if root { "Type @ and part of a file’s name" } else { "Open a project first" }).on(cx, |this, window, cx| {
                let text = this.prompt_text(cx);
                let gap = if text.is_empty() || text.ends_with(char::is_whitespace) { "" } else { " " };
                this.write(&format!("{text}{gap}@"), None, window, cx);
                this.writing.suggesting = true;
                this.look_for_files(window, cx);
                this.focus_prompt(window, cx);
            }))
            .child(Item::new("add-command", "Commands").glyph(glyph::SLASH).aside("/").blocked(written).hint(if written { "Commands work in an empty message" } else { "Type / to see them all" }).on(cx, |this, window, cx| {
                this.write("/", None, window, cx);
                this.writing.suggesting = true;
                this.focus_prompt(window, cx);
            }))
            .child(Item::new("add-folder", if root { "Change project folder" } else { "Open project folder" }).glyph(glyph::FOLDER_OPEN).blocked(busy).on(cx, |this, window, cx| this.open_folder(window, cx)))
            .when(room.workstream.is_none(), |this| this.child(Item::new("add-stream", "Turn into workstream").glyph(glyph::WORKFLOW).hint("An orchestrator plans the rest of the work. This conversation stays.").blocked(busy).on(cx, |this, window, cx| this.turn_into_stream(window, cx))))
            .child(rule())
            .child(
                div().relative().child(Item::new("add-lock", "Read only").glyph(glyph::LOCK_KEYHOLE).detail("Block file changes and stop active work").on(cx, |this, window, cx| this.toggle_lock(window, cx)).pr(px(48.))).child(div().absolute().right(px(8.)).top(px(12.)).child(switch(room.read_only_workspace, false))),
            );
        if room.workstream.is_none() {
            sheet = sheet.child(rule()).child(title("Playbooks")).children(PLAYBOOKS.iter().enumerate().map(|(at, book)| {
                Item::new(("add-playbook", at), book.name).glyph(glyph::SPARKLES).hint(book.description).blocked(busy).on(cx, move |this, window, cx| {
                    let text = this.prompt_text(cx);
                    this.start_playbook(at, without_playbook(&text), window, cx);
                })
            }));
        }
        sheet.into_any_element()
    }

    fn context_rows(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let room = self.room();
        let health = context_health(&room, *self.settings.context_budget_tokens);
        let percent = (health.ratio * 100.0).round().min(100.0);
        let note = if self.settings.auto_compact_context { "Older messages are summarized automatically before the context is full." } else { "Automatic compacting is off, so older messages stay until you compact them." };
        let few = self.live.busy(&room.id) || health.active <= 4;
        sheet(292.)
            .child(title("Context"))
            .child(words(format!("{} of {} tokens used ({percent}%).", grouped(health.used_tokens), grouped(health.budget_tokens))))
            .child(words(note))
            .child(Item::new("compact", "Compact history").glyph(glyph::MINIMIZE_2).detail("Summarize older messages").blocked(few).on(cx, |this, window, cx| this.compact(window, cx)))
            .when(room.workstream.is_none(), |this| this.child(Item::new("fresh", "Fresh sprint").glyph(glyph::SPARKLES).detail("New room with this memory").on(cx, |this, window, cx| this.fresh(window, cx))))
            .into_any_element()
    }

    /// Who leads, judges or orchestrates, and how hard it thinks.
    fn agent_button(&self, room: &Room, text: &str, busy: bool, cx: &Context<Self>) -> Option<AnyElement> {
        let quiet = |text: String| div().flex_none().text_color(c(MUTED)).child(text);
        if let Some(stream) = &room.workstream {
            let used = with_pace(&self.settings, stream.rules.as_ref(), &stream.orchestrator, false);
            let effort = effort_name(&used, Some(&self.settings), has_agy(&self.settings));
            let about = if used == stream.orchestrator { "Change the goal, models or autonomy".to_owned() } else { format!("Works at {effort} at the most. Change that under Rules, Think only as hard as needed.") };
            return Some(
                chip("stream-setup", "Change the goal, models or autonomy")
                    .max_w(px(330.))
                    .tooltip(tip(about))
                    .child(mark(&stream.orchestrator.provider_id, 16.0))
                    .child(div().min_w_0().truncate().child(if room.is_workstream() { format!("Orchestrator, {}", model_name(&stream.orchestrator)) } else { model_name(&stream.orchestrator) }))
                    .when(!effort.is_empty(), |this| this.child(quiet(effort)))
                    .on_click(cx.listener(|this, _, window, cx| this.change_stream(window, cx)))
                    .into_any_element(),
            );
        }
        let team = self.team.as_ref()?;
        let routing = self.routing(room, text)?;
        let arrow = icon(glyph::CHEVRON_DOWN, 14.0, FAINT);
        let trigger = if room.mode == CollaborationMode::Pipeline {
            chip("agent", "The agents of each stage").child(icon(glyph::GIT_BRANCH, 14.0, MUTED)).child(div().min_w_0().truncate().child(self.stages().iter().map(|(_, id)| short_label(id)).collect::<Vec<_>>().join(" → ")))
        } else {
            let effort = self.effort(team, &routing);
            let label = if room.mode == CollaborationMode::Council { format!("Judge, {}", short_label(&routing)) } else { short_label(&routing).to_owned() };
            chip("agent", label.clone()).child(mark(&routing, 16.0)).child(div().min_w_0().truncate().child(label)).when(effort != ReasoningEffort::Default, |this| this.child(quiet(effort_label(&effort).1.to_owned())))
        }
        .max_w(px(330.))
        .child(arrow);
        Some(if busy { trigger.opacity(0.45).cursor_default().tooltip(tip(BUSY)).into_any_element() } else { self.menu(Menu::Agent, Anchor::BottomRight, trigger, Self::agent_rows, cx).into_any_element() })
    }

    fn effort(&self, team: &AppSettings, id: &ProviderId) -> ReasoningEffort {
        team.providers.get(id).map(|cfg| effective_effort(id, &cfg.mode, &cfg.model, &cfg.reasoning_effort, has_agy(team))).unwrap_or_default()
    }

    /// Who plans, builds and reviews in a Pipeline.
    fn stages(&self) -> Vec<(&'static str, ProviderId)> {
        let agents = self.connected();
        let Some(first) = agents.first() else { return vec![] };
        let with = |roles: &[AgentRole], skip: &[&ProviderId]| agents.iter().find(|a| roles.contains(&a.role) && !skip.contains(&&a.id)).or_else(|| agents.iter().find(|a| !skip.contains(&&a.id))).unwrap_or(first).id.clone();
        let plan = with(&[AgentRole::Architect, AgentRole::Researcher], &[]);
        let build = with(&[AgentRole::Builder, AgentRole::Debugger], &[&plan]);
        let review = with(&[AgentRole::Reviewer], &[&plan, &build]);
        vec![("Plan", plan), ("Build", build), ("Review", review)]
    }

    fn agent_rows(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let room = self.room();
        let text = self.prompt_text(cx);
        let (Some(team), Some(routing)) = (self.team.clone(), self.routing(&room, &text)) else { return div().into_any_element() };
        if room.mode == CollaborationMode::Pipeline {
            let rows = self.stages().into_iter().map(|(stage, id)| div().flex().items_center().gap(px(8.)).min_h(px(28.)).px(px(8.)).text_size(BASE).child(mark(&id, 17.0)).child(div().flex_1().child(short_label(&id).to_owned())).child(div().text_size(SMALL).text_color(c(MUTED)).child(stage)));
            return sheet(292.).child(title("Pipeline")).children(rows).child(rule()).child(words("Each agent’s role comes from its settings.")).into_any_element();
        }
        let council = room.mode == CollaborationMode::Council;
        let agents = self.connected().into_iter().map(|agent| {
            let id = agent.id.clone();
            let model = if agent.model.is_empty() || agent.model == "default" { "Default model".to_owned() } else { agent.model.clone() };
            Item::new(SharedString::from(format!("lead-{id}")), short_label(&id).to_owned()).icon(mark(&id, 17.0)).detail(model).chosen(id == routing).on(cx, move |this, window, cx| {
                let agents = this.connected();
                let text = this.prompt_text(cx);
                // A name at the start would lead anyway, so choosing another agent takes it out.
                if !council && mentioned(&text, &agents).is_some() {
                    let rest = text.trim_start().trim_start_matches('@').trim_start_matches(|c: char| c.is_ascii_alphanumeric()).trim_start_matches([':', ',', ' ']).to_owned();
                    this.write(&rest, None, window, cx);
                }
                let id = id.clone();
                this.patch(window, cx, move |room| if council { room.judge_provider = id } else { room.lead_provider = id });
            })
        });
        let name = short_label(&routing).to_owned();
        let levels = team.providers.get(&routing).map(|cfg| effort_levels(&routing, &cfg.mode, &cfg.model, has_agy(&team))).unwrap_or_default();
        let current = self.effort(&team, &routing);
        let efforts = EFFORTS.iter().filter(|level| levels.contains(level)).enumerate().map(|(at, level)| {
            let (id, level, on) = (routing.clone(), level.clone(), *level == current);
            pressable(("effort", at), effort_label(&level).0.to_owned())
                .flex_1()
                .h(px(26.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(R_PART)
                .text_size(SMALL)
                .text_color(c(if on { TEXT } else { MUTED }))
                .when(on, |this| this.bg(c(EDGE_STRONG)))
                .hover(|s| s.bg(c(EDGE)))
                .child(effort_label(&level).1.to_owned())
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.menu = None;
                    this.set_effort(id.clone(), level.clone(), window, cx);
                }))
        });
        sheet(292.)
            .child(title(if council { "Council judge" } else { "Lead agent" }))
            .children(agents)
            .child(rule())
            .child(title(format!("{name} effort")))
            .child(if levels.len() > 1 { div().flex().gap(px(2.)).px(px(4.)).pt(px(2.)).pb(px(4.)).children(efforts) } else { words(format!("{name} has no effort setting here.")) })
            .into_any_element()
    }

    /// The line under the box: who does the next message, or what is happening now.
    fn route(&self, room: &Room, text: &str, busy: bool, cx: &Context<Self>) -> Div {
        let main = self.fits.main;
        let scope = |id: &'static str, glyph: Glyph, color: u32, words: &'static str| div().id(id).flex().flex_none().items_center().gap(px(6.)).text_color(c(color)).child(icon(glyph, 14.0, color)).child(words);
        let line = || div().flex_1().min_w_0().truncate();
        let words = if busy {
            let status = self.live.runs.get(&room.id).map_or("Starting…", |run| run.status.as_str()).to_owned();
            line().flex().items_center().gap(px(8.)).child(spinner(12.0, self.beat)).child(div().min_w_0().truncate().child(status))
        } else if self.connected().is_empty() {
            line().child(if self.team.is_none() { "Looking for your agents…" } else { "No agent can work yet. Install or sign in to Claude Code, Codex or Gemini CLI" })
        } else if let Some(stream) = &room.workstream {
            line().child(format!("{} plans and checks · {}", model_name(&stream.orchestrator), Self::doers(stream)))
        } else {
            let names = || self.connected().iter().map(|a| short_label(&a.id)).collect::<Vec<_>>().join(", ");
            line().child(match room.mode {
                CollaborationMode::Council => format!("Council · {}", names()),
                CollaborationMode::Pipeline => self.stages().iter().map(|(_, id)| short_label(id)).collect::<Vec<_>>().join(" → "),
                _ => format!("{} leads · Can consult teammates", self.routing(room, text).as_ref().map_or("The lead", short_label)),
            })
        };
        let keys = if busy { "Esc to stop" } else { "Enter to send · Shift + Enter for a new line" };
        div()
            .flex()
            .items_center()
            .gap(px(16.))
            .pt(px(8.))
            .px(px(8.))
            .text_size(SMALL)
            .text_color(c(MUTED))
            .child(words)
            .when(room.workspace_path.is_some() && main >= 700.0, |this| this.child(scope("scope", glyph::FOLDER_OPEN, MUTED, "Project-wide access").tooltip(tip("Agents can search and read files throughout the open project. Attach files to highlight them."))))
            .when(room.workstream.is_none() && room.auto_commands == Some(true), |this| {
                this.child(
                    scope("auto-commands", glyph::SHIELD_OFF, ASK, "Commands run without asking · Ask again")
                        .role(Role::Button)
                        .tab_index(0).focus_visible(ring)
                        .cursor_pointer()
                        .tooltip(tip("Agents in this room run every command without asking. Choose to ask before each command again."))
                        .on_click(cx.listener(|this, _, window, cx| this.patch(window, cx, |room| room.auto_commands = Some(false)))),
                )
            })
            .when(busy || main >= 600.0, |this| this.child(div().flex_none().child(keys)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn keeps_what_is_typed() {
        assert_eq!([joined("one", "two"), joined("one", " "), joined("", "two")], ["one\n\ntwo", "one", "two"]);
        assert_eq!(["Pasted picture 12.png", "Pasted picture x.png", "a.png"].map(pasted_number), [Some(12), None, None]);
        let text = format!("{}why", PLAYBOOKS[1].prompt);
        assert_eq!([without_playbook(&text), without_playbook("why")], ["why", "why"]);
    }

    #[test]
    fn knows_who_a_message_names() {
        let config = |id| ProviderConfig { id, ..Default::default() };
        let (claude, gemini) = (config(ProviderId::Claude), config(ProviderId::Gemini));
        let agents = [&claude, &gemini];
        assert_eq!([" @Gemini look", "@claude: hi", "@claudette", "mail @claude", "@"].map(|text| mentioned(text, &agents)), [Some(ProviderId::Gemini), Some(ProviderId::Claude), None, None, None]);
    }
}
