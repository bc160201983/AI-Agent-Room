//! The window: what it knows, and how its parts fit together. It has the current app's look and layout.

use crate::archive::Archive;
use crate::browse::Browse;
use crate::composer::{Draft, Writing};
use crate::console::Fields;
use crate::drafts::{Fresh, Keep};
use crate::editor::OpenFile;
use crate::find::Find;
use crate::fit::{Edge, Fits, Widths};
use crate::github::{Create, Follow, GitHub, Ready, Sure};
use crate::glyphs as glyph;
use crate::icons::{Glyph, icon, logo};
use crate::inspector::Panel;
use crate::live::Live;
use crate::settings::{Page, Prefs};
use crate::menu::{Menu, button, small};
use crate::opening::{Opened, keychain_key, open};
use crate::palette::Palette;
use crate::remote::Remote;
use crate::pictures::OpenPicture;
use crate::setup::Setup;
use crate::tasks::View;
use crate::task_view::task_top;
use crate::theme::*;
use crate::tray::{self, Tray};
use crate::usage::Usage;
use crate::{ClosePicture, FindInChat, NewRoom, NewStream, NextRoom, OpenPalette, OpenRoom, OpenSettings, OpenShortcuts, PreviousRoom, QuoteSelection, SaveFile, ToggleInspector, ToggleSidebar};
use agent_room_core::model::{AppSettings, CostSummary, PlanSource, ProviderId, Room};
use agent_room_agents::CliStatus;
use agent_room_agents::release::{AppUpdate, AppUpdates};
use agent_room_agents::updates::{CliUpdate, Updater};
use agent_room_core::project::ProjectNote;
use agent_room_core::store::Claim;
use agent_room_core::work::AtWork;
use agent_room_engine::attachments::{StreamDraft, Unsent};
use agent_room_engine::editors::find_editors;
use agent_room_engine::notify::Alerts;
use agent_room_engine::pcs::{Pc, Pcs};
use agent_room_engine::phones::{Phones, Status};
use agent_room_engine::{Brain, Engine};
use gpui_kit::base::FocusTrapElement;
use gpui_kit::component::ActiveTheme;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::message_scroller::MessageScrollerState;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// How long the agents get to end when the window closes. What they did is saved before that.
const ENDING: Duration = Duration::from_secs(4);

/// What is open over the window, besides the settings and the workstream setup.
pub enum Dialog {
    Palette(Palette),
    Shortcuts,
    Guide,
    Archive(Archive),
    File(OpenFile),
    /// Asks before a room is archived while its agents work.
    PutAway,
    /// Asks before the room with this ID is deleted.
    Delete(String),
    /// Chooses a project on GitHub for the app.
    Follow(Follow),
    /// Makes a repository on GitHub.
    Create(Create),
    /// Asks what stays out of Git in a large folder.
    Ready(Ready),
    /// Asks before something on GitHub that others see.
    Sure(Sure),
    /// The task with this ID, with everything about it.
    Task(String),
    /// Asks whether something that isn't started stays as a draft.
    Keep(Keep),
}

/// Where the keys go while something covers the window. Tab stays inside each of them.
pub struct Layers {
    pub setup: FocusHandle,
    pub prefs: FocusHandle,
    pub dialog: FocusHandle,
    pub leaving: FocusHandle,
}

pub struct RoomWindow {
    pub folder: PathBuf,
    brain: Arc<dyn Brain>,
    /// Runs the rooms. Missing until the folder is open.
    pub engine: Option<Arc<Engine>>,
    pub claim: Option<Claim>,
    /// Rooms can be tens of megabytes, so they are shared and only copied when they change.
    pub rooms: Vec<Arc<Room>>,
    pub settings: Rc<AppSettings>,
    /// The settings without agents that can't work now. Missing while the app looks for them.
    pub team: Option<Rc<AppSettings>>,
    pub costs: Rc<CostSummary>,
    /// What was used, for the Costs panel and beside messages and tasks.
    pub usage: Usage,
    /// Why no room can be shown.
    problem: Option<String>,
    pub notice: Option<String>,
    /// Some rooms could not be read, so their backups are offered beside the notice.
    pub damaged: bool,
    /// Said for a moment, and which one it was.
    toast: Option<(u64, String)>,
    toasts: u64,
    pub open: usize,
    /// The side bar is wanted. It shows when the window is wide enough for it.
    pub sidebar: bool,
    /// The side bar is open over the room, in a window too narrow for both.
    pub drawer: bool,
    pub fits: Fits,
    pub widths: Widths,
    /// Light, dark or like the computer.
    pub look: Look,
    /// The edge that is being dragged.
    pub moving: Option<Edge>,
    pub panel: Option<Panel>,
    /// Where the side chat is scrolled to, and what it showed last.
    pub side_list: ScrollHandle,
    pub side_seen: Option<(String, usize, bool)>,
    pub menu: Option<Menu>,
    pub setup: Option<Setup>,
    pub prefs: Option<Prefs>,
    pub dialog: Option<Dialog>,
    /// The agents' programs on this computer, and their versions.
    pub clis: Vec<CliStatus>,
    pub updater: Option<Arc<Updater>>,
    pub updates: Vec<CliUpdate>,
    pub app_updates: Option<Arc<AppUpdates>>,
    pub update: AppUpdate,
    /// Lets the user's phone and other PCs follow this one, and how that stands.
    pub phones: Option<Arc<Phones>>,
    pub access: Option<Status>,
    /// The user's other PCs, and the room of one that is open instead of a room here.
    pub pcs: Option<Arc<Pcs>>,
    pub others: Vec<Pc>,
    pub remote: Option<Remote>,
    /// The user's projects on GitHub, and the page that is open instead of a room.
    pub github: GitHub,
    pub alerts: Alerts,
    pub alert_saves: Arc<Mutex<()>>,
    /// The icon near the clock, which keeps the app running while its window is closed.
    pub tray: Option<Tray>,
    /// Asks before closing while agents work.
    pub leaving: bool,
    /// The app opens again with its new version once the agents have stopped.
    pub updating: bool,
    pub live: Live,
    /// Workstreams that aren't started yet, by the ID of their draft.
    pub stream_drafts: BTreeMap<String, StreamDraft>,
    /// Rooms that are being deleted, by their IDs. The lists don't show them any more.
    pub dropping: BTreeSet<String>,
    /// Rooms with a change that is still being saved, by their IDs, once for each change.
    pub saving: Vec<String>,
    pub fresh: Option<Fresh>,
    /// Replies being written now, and those whose plan shows under the conversation instead.
    pub working: BTreeSet<String>,
    /// Every agent at work in the room that shows, and what it does.
    pub at_work: Vec<AtWork>,
    pub docked: BTreeSet<String>,
    pub threads: Vec<JoinHandle<()>>,
    pub queue_saves: u64,
    /// The same for what is typed but not sent, with what was saved last.
    pub unsent_saves: u64,
    pub unsent_saved: Arc<Mutex<(u64, Unsent)>>,
    /// Counts the changes to what is typed, so that it is saved once the typing stops.
    pub typed: u64,
    pub latest_save: Arc<Mutex<u64>>,
    /// The turn of the working rings.
    pub beat: usize,
    pub ticking: bool,
    /// The command being asked about, and since when. A click meant for something else must not approve it.
    pub asked: Option<(String, Instant)>,
    pub drafts: HashMap<String, Draft>,
    /// What is remembered for a project, by its folder.
    pub notes: RefCell<Option<(String, Rc<Vec<ProjectNote>>)>>,
    pub writing: Writing,
    /// Parts that were opened or closed by hand, by a name that is unique to each.
    flipped: HashSet<String>,
    /// The one answer shown large, for each message with several.
    pub focused: HashMap<String, ProviderId>,
    /// Answers too long for their card.
    pub tall: HashSet<String>,
    /// What was copied last, and whether that worked.
    pub copied: Option<String>,
    /// Counts what was copied, so that the mark of a newer copy stays its full time.
    copies: u64,
    pub view: View,
    pub task: Option<String>,
    pub picture: Option<OpenPicture>,
    /// The project's files in the side bar, and the fields of the side panel.
    pub browse: Browse,
    pub fields: Fields,
    /// Looking for words in the conversation.
    pub find: Option<Find>,
    /// Text that was just selected in the conversation, and where the pointer was.
    pub selection: Option<(Point<Pixels>, String)>,
    pub editors: Vec<agent_room_engine::editors::Editor>,
    pub search: Entity<InputState>,
    pub scroller: Entity<MessageScrollerState>,
    /// The messages the list knows, in order.
    pub listed: Vec<String>,
    pub diffs: HashMap<String, Rc<Vec<SharedString>>>,
    answers: HashMap<String, (String, SharedString)>,
    pub focus: FocusHandle,
    pub layers: Layers,
    /// The keys went to something that isn't there any more, and it is being put right.
    lost: bool,
}

impl RoomWindow {
    pub fn new(folder: PathBuf, brain: Arc<dyn Brain>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search tasks"));
        cx.subscribe(&search, |_, _, event: &InputEvent, cx| if matches!(event, InputEvent::Change) { cx.notify() }).detach();
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let view = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| view.update(cx, |this, cx| this.closing(window, cx)).unwrap_or(true));
        cx.observe_window_appearance(window, |this, window, cx| paint(this.look, window.appearance(), cx)).detach();
        let mut this = Self {
            look: crate::fit::saved_look(&folder),
            folder,
            brain,
            engine: None,
            claim: None,
            rooms: vec![],
            settings: Rc::default(),
            team: None,
            costs: Rc::default(),
            usage: Usage::default(),
            problem: None,
            notice: None,
            damaged: false,
            toast: None,
            toasts: 0,
            open: 0,
            sidebar: true,
            drawer: false,
            fits: Fits::default(),
            widths: Widths::default(),
            moving: None,
            panel: None,
            side_list: ScrollHandle::new(),
            side_seen: None,
            menu: None,
            setup: None,
            prefs: None,
            dialog: None,
            clis: vec![],
            updater: None,
            updates: vec![],
            app_updates: None,
            update: AppUpdate::default(),
            phones: None,
            access: None,
            pcs: None,
            others: vec![],
            remote: None,
            github: GitHub::default(),
            alerts: Alerts::default(),
            alert_saves: Arc::default(),
            tray: None,
            leaving: false,
            updating: false,
            live: Live::default(),
            stream_drafts: BTreeMap::new(),
            dropping: BTreeSet::new(),
            saving: Vec::new(),
            fresh: None,
            working: BTreeSet::new(),
            at_work: Vec::new(),
            docked: BTreeSet::new(),
            threads: vec![],
            queue_saves: 0,
            unsent_saves: 0,
            unsent_saved: Arc::default(),
            typed: 0,
            latest_save: Arc::default(),
            beat: 0,
            ticking: false,
            asked: None,
            drafts: HashMap::new(),
            notes: RefCell::default(),
            writing: Writing::new(window, cx),
            flipped: HashSet::new(),
            focused: HashMap::new(),
            tall: HashSet::new(),
            copied: None,
            copies: 0,
            view: View::List,
            task: None,
            picture: None,
            browse: Browse::new(window, cx),
            fields: Fields::new(window, cx),
            find: None,
            selection: None,
            editors: vec![],
            search,
            scroller: cx.new(|cx| MessageScrollerState::new(0, cx)),
            listed: vec![],
            diffs: HashMap::new(),
            answers: HashMap::new(),
            focus,
            layers: Layers { setup: cx.focus_handle(), prefs: cx.focus_handle(), dialog: cx.focus_handle(), leaving: cx.focus_handle() },
            lost: false,
        };
        this.load(window, cx);
        this
    }

    /// Opens the folder beside the window, and follows what happens in it from then on.
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.problem = None;
        let (folder, brain) = (self.folder.clone(), self.brain.clone());
        let key = keychain_key(cx);
        cx.spawn_in(window, async move |this, cx| {
            let key = key.await;
            let events = match cx.background_executor().spawn(async move { open(&folder, brain, key) }).await {
                Ok(opened) => {
                    let events = opened.events.clone();
                    if this.update_in(cx, |this, window, cx| this.opened(opened, window, cx)).is_err() {
                        return;
                    }
                    events
                }
                Err(problem) => {
                    this.update(cx, |this, cx| {
                        this.problem = Some(problem);
                        cx.notify();
                    })
                    .ok();
                    return;
                }
            };
            while let Ok(first) = events.recv().await {
                let mut heard = vec![first];
                while let Ok(next) = events.try_recv() {
                    heard.push(next);
                }
                if this.update_in(cx, |this, window, cx| this.hear(heard, window, cx)).is_err() {
                    return;
                }
                // An agent can write faster than anyone reads. What comes meanwhile shows at the next look.
                cx.background_executor().timer(Duration::from_millis(33)).await;
            }
        })
        .detach();
        cx.notify();
    }

    fn opened(&mut self, opened: Opened, window: &mut Window, cx: &mut Context<Self>) {
        // Work from before ended when the app closed, so its waiting messages wait until the user goes on.
        self.live = Live { paused: opened.queues.keys().cloned().collect(), queues: opened.queues, ..Default::default() };
        (self.engine, self.claim, self.rooms) = (Some(opened.engine), Some(opened.claim), opened.rooms);
        self.read_widths();
        (self.settings, self.costs, self.notice) = (opened.settings.into(), opened.costs.into(), opened.notice);
        self.damaged = opened.damaged;
        self.show(0, window, cx);
        self.take_unsent(opened.unsent, window, cx);
        self.look_for_agents(window, cx);
        self.read_usage(window, cx);
        self.follow_news(opened.heard, window, cx);
        if let Some(Ok(hub)) = self.engine.as_ref().map(|engine| engine.hub()) {
            hub.watch();
        }
        self.read_github(window, cx);
    }

    /// Finds out which agents can work now. The first look takes a moment, because it asks each program.
    pub fn look_for_agents(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.work(window, cx, |engine| Ok((engine.brain().detect(&engine.store.settings()), engine.settings(), find_editors())), |this, (found, team, editors), window, cx| {
            this.editors = editors;
            this.team = Some(team.into());
            this.clis = found;
            this.send_waiting(window, cx);
            cx.notify();
        });
    }

    /// The user closes the window. It only hides while the icon near the clock can bring it back. False keeps it.
    fn closing(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.settings.stays_running() && self.tray.as_ref().is_some_and(Tray::is_there) {
            if self.leaving {
                self.stay(window, cx);
            }
            tray::hide(window);
            self.explain_background(cx);
            return false;
        }
        let may = self.may_close(window, cx);
        if may {
            self.tray = None;
        }
        may
    }

    /// Ends the app. Agents at work are stopped first, after asking.
    pub fn quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.leaving && self.may_close(window, cx) {
            self.leave(window);
        } else {
            tray::reveal(window);
        }
    }

    /// Ends the app without asking.
    pub fn end(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leaving = true;
        if self.may_close(window, cx) {
            self.leave(window);
        }
    }

    fn leave(&mut self, window: &mut Window) {
        // The icon would stay near the clock otherwise.
        self.tray = None;
        window.remove_window();
    }

    /// Whether the window can close now. Agents at work are stopped first, after asking.
    pub fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(engine) = self.engine.clone() else { return true };
        if !self.leaving && (!engine.running().is_empty() || self.sends_project()) {
            self.leaving = true;
            // What is typed now must not reach the message box behind the question.
            self.layers.leaving.focus(window, cx);
            cx.notify();
            return false;
        }
        self.keep_unsent_now(cx);
        if let Some(app) = &self.app_updates {
            app.stop();
        }
        if let Some(phones) = &self.phones {
            phones.close();
        }
        if let Some(pcs) = &self.pcs {
            pcs.close();
        }
        engine.stop_all();
        let until = Instant::now() + ENDING;
        // A phone may have started a run too.
        while (self.threads.iter().any(|run| !run.is_finished()) || !engine.running().is_empty()) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        true
    }

    /// Closes the question about closing, and gives the keys back to what is under it.
    fn stay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.leaving, self.updating) = (false, false);
        self.keys_back(window, cx);
        cx.notify();
    }

    /// Something on top was closed, so what is under it gets the keys.
    fn keys_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.free() {
            self.focus_prompt(window, cx);
        } else if self.dialog.is_some() || !self.setup_keys(window, cx) {
            self.top().clone().focus(window, cx);
        }
    }

    /// What has the keys when nothing in it does: the layer on top, or the window itself.
    pub fn top(&self) -> &FocusHandle {
        if self.leaving {
            &self.layers.leaving
        } else if self.dialog.is_some() {
            &self.layers.dialog
        } else if self.prefs.is_some() {
            &self.layers.prefs
        } else if self.setup.is_some() {
            &self.layers.setup
        } else {
            &self.focus
        }
    }

    /// No dialog is open, so the keys for rooms work.
    pub fn free(&self) -> bool {
        self.setup.is_none() && self.prefs.is_none() && self.dialog.is_none() && !self.leaving
    }

    /// Opens a room at its latest message.
    pub fn show(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(room) = self.rooms.get(at).cloned() else { return };
        // A new room in which nothing was done goes away by itself.
        let left = if at != self.open && self.untouched(cx) { self.fresh.take() } else { None };
        // A new name that is being typed belongs to the room that was open until now.
        self.renamed(true, window, cx);
        self.keep_fields(window, cx);
        self.put_away_draft(cx);
        self.put_away_remote(cx);
        self.close_remote();
        self.leave_project(window, cx);
        self.back_to_room();
        self.open = at;
        self.find = None;
        self.selection = None;
        self.task = None;
        self.picture = None;
        self.menu = None;
        self.forget_drawn();
        self.look_at_files(window, cx);
        // Only workstreams have a list of tasks.
        if self.panel == Some(Panel::Tasks) && room.board().is_none() {
            self.panel = None;
        }
        self.scroller = cx.new(|cx| MessageScrollerState::new(room.messages.len(), cx));
        self.listed = room.messages.iter().map(|m| m.id.clone()).collect();
        cx.observe(&self.scroller, |_, _, cx| cx.notify()).detach();
        self.take_out_draft(window, cx);
        self.look_for_repo(window, cx);
        self.focus_prompt(window, cx);
        if let Some(left) = left {
            self.drop_room(left, false, window, cx);
        }
        cx.notify();
    }

    /// A room of this PC is on the screen, not one of another PC and not a project's page.
    pub fn room_shows(&self) -> bool {
        self.remote.is_none() && self.github.open.is_none()
    }

    /// Another conversation shows from now on.
    pub fn forget_drawn(&mut self) {
        self.diffs.clear();
        self.answers.clear();
    }

    /// Phones and other PCs list the rooms too, and no event says that one was made, turned into a workstream or put away.
    pub fn rooms_changed(&self, room: &str) {
        if let Some(phones) = &self.phones {
            phones.rooms_changed(room);
        }
    }

    /// Adds a room that was just made and opens it.
    pub fn add_room(&mut self, room: Arc<Room>, window: &mut Window, cx: &mut Context<Self>) {
        self.rooms_changed(&room.id);
        // It can be here already, see `room_gone`.
        if let Some(at) = self.place(&room.id) {
            self.take_room(room, cx);
            return self.show(at, window, cx);
        }
        self.rooms.insert(0, room);
        // The room that is open now is one place further.
        self.open += 1;
        self.show(0, window, cx);
    }

    /// A phone had a room made. What is open here stays open.
    pub fn room_made(&mut self, room: Arc<Room>, cx: &mut Context<Self>) {
        if self.place(&room.id).is_some() {
            return self.take_room(room, cx);
        }
        self.tell(format!("A phone started {}.", room.name), cx);
        self.rooms.insert(0, room);
        self.open += 1;
        cx.notify();
    }

    pub fn room(&self) -> Arc<Room> {
        self.rooms[self.open].clone()
    }

    pub fn flipped(&self, key: &str) -> bool {
        self.flipped.contains(key)
    }

    /// Opens or closes a part when it is clicked.
    pub fn flip(&self, key: String, cx: &Context<Self>) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        cx.listener(move |this, _, _, cx| {
            this.turn(key.clone());
            cx.notify();
        })
    }

    pub fn turn(&mut self, key: String) {
        if !self.flipped.remove(&key) {
            self.flipped.insert(key);
        }
    }

    /// Tells something in the bar over the conversation, where it stays.
    pub fn say(&mut self, text: String, cx: &mut Context<Self>) {
        self.notice = Some(text);
        cx.notify();
    }

    /// Tells something in the corner for a moment.
    pub fn tell(&mut self, text: String, cx: &mut Context<Self>) {
        self.toasts += 1;
        let this_one = self.toasts;
        // Longer words stay longer.
        let time = Duration::from_millis(5200 + 45 * text.chars().count().min(200) as u64);
        self.toast = Some((this_one, text));
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(time).await;
            this.update(cx, |this, cx| {
                if this.toast.as_ref().is_some_and(|(id, _)| *id == this_one) {
                    this.toast = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub fn set_panel(&mut self, panel: Option<Panel>, cx: &mut Context<Self>) {
        self.panel = panel;
        cx.notify();
    }

    /// An answer's text, ready to draw. It is prepared once for each version of it, because a conversation is drawn
    /// many times.
    pub fn answer_text(&mut self, id: &str, text: &str) -> SharedString {
        if let Some((source, prepared)) = self.answers.get(id)
            && source == text
        {
            return prepared.clone();
        }
        let prepared: SharedString = crate::text::prepared(text).into();
        self.answers.insert(id.to_owned(), (text.to_owned(), prepared.clone()));
        prepared
    }

    /// A small button that copies a text and shows for a moment that it did.
    pub fn copy_button(&self, id: String, label: &str, text: &str, cx: &Context<Self>) -> Stateful<Div> {
        let copied = self.copied.as_ref() == Some(&id);
        let (key, text) = (id.clone(), text.to_owned());
        small_button(id, if copied { glyph::CHECK } else { glyph::COPY }, 14.0, if copied { "Copied" } else { label }).on_click(cx.listener(move |this, _, _, cx| this.copy(key.clone(), &text, cx)))
    }

    /// Copies a text. The button with this key shows for a moment that it did.
    pub fn copy(&mut self, key: String, text: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
        self.copied = Some(key);
        self.copies += 1;
        let this_one = self.copies;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(1800)).await;
            this.update(cx, |this, cx| {
                // Something else may have been copied since.
                if this.copies == this_one {
                    this.copied = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Escape closes what is on top. With nothing open it stops the work, like the button beside the message box.
    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let room = self.shown().id.clone();
        // While a room of another PC opens, nothing on the screen says that the agents of the room behind it would stop.
        let busy = !self.opens_elsewhere() && self.live.busy(&room);
        if self.leaving {
            self.stay(window, cx);
        } else if self.menu.is_some() {
            self.show_menu(None, cx);
        } else if self.picture.is_some() {
            self.picture = None;
        } else if self.dialog.is_some() {
            self.close_dialog(window, cx);
        } else if self.setup.is_some() {
            self.leave_setup(window, cx);
        } else if self.prefs.is_some() {
            self.leave_settings(window, cx);
        } else if self.browse.renaming.is_some() {
            self.renamed(false, window, cx);
            self.focus_prompt(window, cx);
        } else if self.drawer {
            self.hide_bar(cx);
            self.focus_prompt(window, cx);
        } else if self.find.as_ref().is_some_and(|find| find.is_focused(window, cx) || !busy) {
            self.close_find(window, cx);
        } else if busy && self.focus.is_focused(window) && self.github.open.is_none() {
            self.stop(&room, window, cx);
        } else {
            return cx.propagate();
        }
        cx.notify();
    }

    fn startup(&self, cx: &Context<Self>) -> AnyElement {
        let words = self.problem.clone().unwrap_or_else(|| "Opening your rooms…".into());
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(16.))
            .p(px(32.))
            .text_color(c(SOFT))
            .child(logo(25.0))
            .child(div().text_size(TITLE).child("AI Agent Room"))
            .child(div().max_w(px(560.)).text_center().line_height(px(20.)).child(words))
            .when(self.problem.is_some(), |this| this.child(button("try-again", "Try again", true).child("Try again").on_click(cx.listener(|this, _, window, cx| this.load(window, cx)))))
            .into_any_element()
    }

    fn notice(&self, text: String, cx: &Context<Self>) -> Div {
        notice_bar(glyph::CIRCLE_ALERT, ASK)
            .child(div().flex_1().min_w_0().child(text))
            .when(self.damaged, |this| this.child(small("restore-backup", "Restore backup", false).child("Restore backup").on_click(cx.listener(|this, _, window, cx| this.recover(window, cx)))))
            .child(icon_button("dismiss", glyph::X, "Dismiss").on_click(cx.listener(|this, _, _, cx| {
                (this.notice, this.damaged) = (None, false);
                cx.notify();
            })))
    }

    /// Says where a room came from, until something is said in it.
    fn origin(&self, room: &Room, cx: &Context<Self>) -> Option<Div> {
        let key = format!("origin:{}", room.id);
        let new = |count: f64| room.messages.len() as f64 == count && !self.flipped(&key);
        let (glyph, text) = if let Some(from) = room.forked_from.as_ref().filter(|from| new(*from.message_count)) {
            (glyph::GIT_FORK, format!("Forked from {}. {}", from.name, if room.workspace_path.is_some() { "Both rooms work in the same project folder, so applied changes show up in both." } else { "The original room is unchanged." }))
        } else {
            let from = room.imported_from.as_ref().filter(|from| new(*from.message_count))?;
            let left_out = if *from.skipped > 0.0 { " Tool calls, tool output and agent instructions were left out." } else { "" };
            let project = if room.workspace_path.is_some() { " Project files are locked. Allow changes when you want agents to edit them." } else if from.folder.is_some() { " Its project folder was not found, so no project is open." } else { "" };
            (glyph::IMPORT, format!("Imported from {}.{left_out}{project}", if from.source == PlanSource::Claude { "Claude Code" } else { "Codex" }))
        };
        Some(notice_bar(glyph, MUTED).child(div().flex_1().min_w_0().child(text)).child(icon_button("dismiss-origin", glyph::X, "Dismiss").on_click(self.flip(key, cx))))
    }

    /// The rooms in the order of the side bar: rooms first, then workstreams.
    pub fn order(&self) -> Vec<usize> {
        let (rooms, streams) = self.listed_rooms();
        [rooms, streams].concat()
    }

    /// The rooms and the workstreams that the side bar shows.
    pub fn listed_rooms(&self) -> (Vec<usize>, Vec<usize>) {
        (0..self.rooms.len()).filter(|at| !self.dropping.contains(&self.rooms[*at].id)).partition(|at| !self.rooms[*at].is_workstream())
    }

    /// Opens the room before or after this one in the side bar.
    fn step(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let order = self.order();
        if order.is_empty() {
            return;
        }
        let at = order.iter().position(|at| *at == self.open).unwrap_or(0);
        self.visit(order[(at + if on { 1 } else { order.len() - 1 }) % order.len()], window, cx);
    }

    pub fn open_dialog(&mut self, dialog: Dialog, window: &mut Window, cx: &mut Context<Self>) {
        (self.menu, self.picture) = (None, None);
        self.dialog = Some(dialog);
        self.layers.dialog.focus(window, cx);
        settle(window);
        cx.notify();
    }

    /// Closes the dialog. A file with changes that aren't saved asks first.
    pub fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Dialog::File(file)) = &mut self.dialog
            && file.asks_first(cx)
        {
            return cx.notify();
        }
        self.dialog = None;
        self.keys_back(window, cx);
        cx.notify();
    }

    fn render_dialog(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let task = if let Some(Dialog::Task(id)) = &self.dialog { Some(id.clone()) } else { None };
        let task = match task {
            Some(id) => {
                let card = self.render_task(&id, window, cx);
                if card.is_none() {
                    // The task is gone, for example because another room opened. An empty dialog would keep the keys.
                    self.dialog = None;
                    cx.notify();
                }
                Some(card?)
            }
            None => None,
        };
        let dialog = self.dialog.as_ref()?;
        let card = match dialog {
            Dialog::Task(_) => task?,
            Dialog::Keep(keep) => self.render_keep(keep, cx),
            Dialog::Palette(palette) => self.render_palette(palette, window, cx),
            Dialog::Shortcuts => self.render_shortcuts(window, cx),
            Dialog::Guide => self.render_guide(window, cx),
            Dialog::Archive(archive) => self.render_archive(archive, window, cx),
            Dialog::File(file) => self.render_file(file, window, cx),
            Dialog::PutAway => self.put_away_question(cx),
            Dialog::Delete(room) => self.delete_question(room, cx)?,
            Dialog::Follow(follow) => self.render_follow(follow, window, cx),
            Dialog::Create(create) => self.render_create(create, window, cx),
            Dialog::Ready(ready) => self.render_ready(ready, window, cx),
            Dialog::Sure(sure) => self.render_sure(sure, cx),
        };
        let top = matches!(dialog, Dialog::Palette(_));
        // A click beside the card closes it. A file with changes asks first.
        Some(
            backdrop("dialog", &self.layers.dialog)
                .when(top, |this| this.items_start().pt((window.viewport_size().width * 0.07).max(px(OVER))))
                .when(matches!(dialog, Dialog::Task(_)), |this| this.items_start().pt(task_top(window.viewport_size().height)))
                // The second click of a double click is for what opened this.
                .on_click(cx.listener(|this, event: &ClickEvent, window, cx| if event.click_count() < 2 { this.close_dialog(window, cx) }))
                .child(div().id("dialog-card").flex().justify_center().max_w_full().occlude().on_click(|_, _, cx| cx.stop_propagation()).child(card))
                .into_any_element(),
        )
    }

    pub fn toggle_inspector(&mut self, cx: &mut Context<Self>) {
        let first = if self.room().board().is_some() { Panel::Tasks } else { Panel::Memory };
        self.set_panel(if self.panel.is_some() { None } else { Some(first) }, cx);
    }

    /// A few words under the top line, where they cover neither the message box nor a button.
    fn toast(&self, text: String, cx: &Context<Self>) -> Div {
        let shown = pressable("toast", text.clone())
            .role(Role::Status)
            .occlude()
            .min_w_0()
            .max_w(px(420.))
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(8.))
            .border_1()
            .border_color(c(EDGE_STRONG))
            .rounded(R_CARD)
            .bg(c(RAISED))
            .shadow(float())
            .line_height(px(19.))
            .child(icon(glyph::CIRCLE_ALERT, 16.0, FOCUS))
            .child(div().flex_1().min_w_0().child(text))
            .child(icon(glyph::X, 14.0, MUTED))
            .on_click(cx.listener(|this, _, _, cx| {
                this.toast = None;
                cx.notify();
            }));
        div().absolute().top(px(TOP + 8.)).left(px(16.)).right(px(16.)).flex().justify_center().child(shown)
    }

    /// Asks before closing the window while agents work.
    fn leaving(&self, cx: &Context<Self>) -> impl IntoElement {
        let at_work: Vec<_> = self.rooms.iter().filter(|r| self.live.busy(&r.id)).map(|r| r.name.as_str()).collect();
        let (what, label) = if self.updating { ("Updating restarts the app and", "Stop and update") } else { ("Closing", "Stop and close") };
        let sends = "A project is still on its way to GitHub.";
        let (title, words) = match (at_work.is_empty(), self.sends_project()) {
            (true, true) => ("A project is still on its way to GitHub", format!("{what} stops that. You can send the rest later.")),
            // All of it ended while the question was open.
            (true, false) => ("Nothing is at work any more", format!("You can {} the app now.", if self.updating { "update" } else { "close" })),
            (false, sending) => ("Agents are still working", format!("{what} stops the work in {}. What they did so far is saved, and you can continue later.{}", at_work.join(", "), if sending { format!(" {sends} That stops too, and you can send the rest later.") } else { String::new() })),
        };
        let card = question(title, words)
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .mt(px(20.))
                    .child(button("keep-working", "Keep working", false).child("Keep working").on_click(cx.listener(|this, _, window, cx| this.stay(window, cx))))
                    .child(button("stop-and-close", label, true).child(label).on_click(cx.listener(|this, _, window, cx| {
                        if this.updating {
                            this.restart_to_update(window, cx);
                        } else if this.may_close(window, cx) {
                            this.leave(window);
                        }
                    }))),
            );
        backdrop("leaving", &self.layers.leaving).child(card)
    }
}

impl RoomWindow {
    /// A button that goes away when it is clicked takes the keys with it. The window gets them back, or Escape and the
    /// other shortcuts would do nothing.
    fn keep_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.lost || self.top().contains_focused(window, cx) {
            return;
        }
        self.lost = true;
        // Something that was just opened has the keys but wasn't drawn yet, so this looks again after that.
        cx.on_next_frame(window, |_, window, cx| {
            cx.on_next_frame(window, |this, window, cx| {
                this.lost = false;
                if !this.top().contains_focused(window, cx) {
                    this.top().clone().focus(window, cx);
                }
            });
            cx.notify();
        });
        cx.notify();
    }

    /// The reply at work whose plan shows under the conversation instead. The plans of several agents would fill the
    /// window there, so they stay in their replies, and the card of who is at work says how far each one is.
    pub fn with_plan(room: &Room, working: &BTreeSet<String>, at_work: &[AtWork]) -> BTreeSet<String> {
        let has_plan = |id: &String| room.messages.iter().rev().find(|m| m.id == *id).is_some_and(|m| !m.is_group() && m.plans().iter().any(|p| !p.steps.is_empty()));
        let with: BTreeSet<String> = if at_work.is_empty() { BTreeSet::new() } else { working.iter().filter(|id| has_plan(id)).cloned().collect() };
        if with.len() > 1 { BTreeSet::new() } else { with }
    }

    fn render_room(&mut self, room: &Arc<Room>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let empty = room.messages.is_empty();
        self.docked = Self::with_plan(room, &self.working, &self.at_work);
        let above = self.render_above(room, window, cx);
        let docked = above.is_some();
        page()
            .when(room.workstream.as_ref().is_some_and(|s| !s.goal.is_empty()) && self.panel.is_none(), |this| this.child(self.render_goal(room, window, cx)))
            .children(self.origin(room, cx))
            .when_some(self.notice.clone(), |this, text| this.child(self.notice(text, cx)))
            .when(!empty, |this| this.child(self.render_timeline(room, window, cx)))
            .children(above)
            .child(self.render_composer(room, empty, docked, window, cx))
    }
}

impl Render for RoomWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.keep_keys(window, cx);
        let font = cx.theme().font_family.clone();
        let shell = div()
            .id("shell")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .overflow_hidden()
            .bg(c(RAIL))
            .text_color(c(TEXT))
            .text_size(BASE)
            .font_family(font);
        if self.rooms.is_empty() || self.problem.is_some() {
            return shell.child(crate::frame::handle(div().absolute().top_0().left_0().right_0().h(px(TOP)))).child(self.startup(cx)).children(self.window_buttons(window));
        }
        let shell = shell
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<Edge>, _, cx| {
                let edge = *event.drag(cx);
                this.drag_edge(edge, event.event.position.x, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| this.toggle_bar(cx)))
            .on_action(cx.listener(|this, _: &NewRoom, window, cx| if this.free() { this.new_room(window, cx) }))
            .on_action(cx.listener(|this, room: &OpenRoom, window, cx| if this.free() && let Some(at) = this.order().get(room.0) { this.visit(*at, window, cx) }))
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| if this.setup.is_none() && this.dialog.is_none() && !this.leaving { this.open_settings(Page::Agents, window, cx) }))
            .on_action(cx.listener(|this, _: &OpenPalette, window, cx| if matches!(this.dialog, Some(Dialog::Palette(_))) { this.close_dialog(window, cx) } else if this.free() { this.open_palette(window, cx) }))
            .on_action(cx.listener(|this, _: &OpenShortcuts, window, cx| if this.free() { this.open_dialog(Dialog::Shortcuts, window, cx) }))
            .on_action(cx.listener(|this, _: &NewStream, window, cx| if this.free() { this.new_stream(window, cx) }))
            .on_action(cx.listener(|this, _: &FindInChat, window, cx| if this.free() { this.open_find(window, cx) }))
            .on_action(cx.listener(|this, _: &QuoteSelection, window, cx| if this.free() && this.room_shows() { this.quote_selection(window, cx) }))
            .on_action(cx.listener(|this, _: &ToggleInspector, _, cx| if this.free() && this.room_shows() { this.toggle_inspector(cx) }))
            .on_action(cx.listener(|this, _: &PreviousRoom, window, cx| if this.free() { this.step(false, window, cx) }))
            .on_action(cx.listener(|this, _: &NextRoom, window, cx| if this.free() { this.step(true, window, cx) }))
            .on_action(cx.listener(|this, _: &SaveFile, window, cx| this.save_open_file(window, cx)))
            .on_action(cx.listener(|this, _: &ClosePicture, window, cx| this.escape(window, cx)));
        let room = self.room();
        let away = !self.room_shows();
        self.fit(window);
        let shown = self.shown();
        (self.at_work, self.working) = (self.live.work(&shown), self.live.writing(&shown));
        let top = if self.github.open.is_some() { self.project_header(cx).into_any_element() } else if away { self.remote_header(cx).into_any_element() } else { self.render_header(&room, cx).into_any_element() };
        let main = if self.fits.alone { None } else { Some(if self.github.open.is_some() { self.render_github(window, cx) } else if away { self.render_remote(window, cx) } else { self.render_room(&room, window, cx) }) };
        let panel = self.panel.filter(|_| !away).map(|open| self.render_panel(open, &room, window, cx));
        shell
            .when(self.fits.bar, |this| this.child(self.render_sidebar(&room, cx)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(top)
                    .child(div().flex_1().min_h_0().flex().gap(px(GAP)).pr(px(GAP)).pb(px(GAP)).when(!self.fits.bar, |this| this.pl(px(GAP))).children(main).children(panel)),
            )
            .when(self.fits.bar, |this| this.child(self.edge(Edge::Bar, cx)))
            .when(self.fits.panel > 0.0 && !self.fits.alone, |this| this.child(self.edge(Edge::Panel, cx)))
            .when(self.drawer, |this| {
                this.child(div().id("drawer-cover").absolute().inset_0().occlude().bg(c(SHADE)).on_click(cx.listener(|this, _, window, cx| {
                    this.hide_bar(cx);
                    this.focus_prompt(window, cx);
                })))
                .children(crate::frame::grip())
                .child(div().absolute().top_0().left_0().bottom_0().occlude().bg(c(RAIL)).shadow(float()).child(self.render_sidebar(&room, cx)))
                .child(self.edge(Edge::Bar, cx))
            })
            .when(self.setup.is_some(), |this| this.child(self.render_setup(window, cx)))
            .when(self.prefs.is_some(), |this| this.child(self.render_settings(window, cx)))
            .children(self.selection.as_ref().filter(|_| self.free()).map(|(at, _)| self.render_selection(*at, window, cx)))
            .children(self.render_dialog(window, cx))
            .children(self.picture.as_ref().map(|picture| self.render_picture(picture, window, cx)))
            .when(self.leaving, |this| this.child(self.leaving(cx)))
            .children(crate::frame::grip().filter(|_| self.setup.is_some() || self.prefs.is_some() || self.dialog.is_some() || self.picture.is_some() || self.leaving))
            .when_some(self.toast.clone(), |this, (_, text)| this.child(self.toast(text, cx)))
            .children(self.window_buttons(window))
    }
}

/// One of the cards the window is made of: the room, or whatever is in its place.
pub fn page() -> Div {
    div().flex_1().min_w_0().h_full().flex().flex_col().bg(c(CANVAS)).border_1().border_color(c(EDGE)).rounded(R_CARD).shadow(lift()).overflow_hidden()
}

/// A line over the conversation.
pub fn notice_bar(glyph: Glyph, color: u32) -> Div {
    div().flex().items_center().gap(px(8.)).flex_none().min_h(px(36.)).py(px(4.)).pl(px(16.)).pr(px(8.)).border_b_1().border_color(c(LINE)).text_color(c(SOFT)).line_height(px(18.)).child(icon(glyph, 16.0, color))
}

/// The top of the window that a dialog leaves free, because the window's own buttons are there.
pub const OVER: f32 = if crate::frame::OWN { TOP } else { 0.0 };

/// Covers the window behind a dialog.
pub fn backdrop(id: &'static str, keys: &FocusHandle) -> impl IntoElement + ParentElement + Styled + StatefulInteractiveElement + FluentBuilder + use<> {
    div().absolute().inset_0().occlude().flex().items_center().justify_center().pt(px(OVER)).bg(c(SHADE)).focus_trap(id, keys)
}

/// A card that asks something. Its buttons are added below the words.
pub fn question(title: impl Into<SharedString>, words: String) -> Div {
    div()
        .w(px(400.))
        .p(px(20.))
        .border_1()
        .border_color(c(EDGE_STRONG))
        .rounded(R_SHEET)
        .bg(c(RAISED))
        .shadow(float())
        .child(div().text_size(TITLE).font_weight(FontWeight::MEDIUM).child(title.into()))
        .child(div().mt(px(6.)).line_height(px(19.)).text_color(c(MUTED)).child(words))
}

/// Looks again at what is under the pointer once something opened over it. Otherwise the tooltip of the button that
/// opened it shows on top until the mouse moves.
pub fn settle(window: &Window) {
    window.on_next_frame(|window, _| {
        window.on_next_frame(|window, cx| {
            let (position, modifiers) = (window.mouse_position(), window.modifiers());
            window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button: None, modifiers }), cx);
        });
    });
}

/// Something that can be clicked, or reached with Tab and pressed.
pub fn pressable(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    let label = label.into();
    named(div().id(id).role(Role::Button).aria_label(label.clone()).tab_index(0).focus_visible(ring).cursor_pointer(), &label)
}

/// Lets a test find this by its name.
#[cfg(feature = "driver")]
pub fn named(this: Stateful<Div>, label: &SharedString) -> Stateful<Div> {
    use gpui_kit::TestSupportExt;
    this.relative().child(div().id("named").absolute().inset_0().role(Role::Button).aria_label(label.clone()).test_support())
}

#[cfg(not(feature = "driver"))]
pub fn named(this: Stateful<Div>, _: &SharedString) -> Stateful<Div> {
    this
}

pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text: SharedString = text.into();
    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
}

pub fn icon_button(id: impl Into<ElementId>, glyph: Glyph, label: impl Into<SharedString>) -> Stateful<Div> {
    let label = label.into();
    pressable(id, label.clone()).group("icon-button").size(px(28.)).flex_none().flex().items_center().justify_center().rounded(R_PART).hover(|s| s.bg(c(HOVER))).tooltip(tip(label)).child(icon(glyph, 16.0, MUTED).group_hover("icon-button", |s| s.text_color(c(TEXT))))
}

pub fn small_button(id: impl Into<ElementId>, glyph: Glyph, size: f32, label: impl Into<SharedString>) -> Stateful<Div> {
    let label = label.into();
    pressable(id, label.clone()).size(px(24.)).flex_none().flex().items_center().justify_center().rounded(R_SIGN).hover(|s| s.bg(c(HOVER))).tooltip(tip(label)).child(icon(glyph, size, MUTED))
}

/// A heading, small and grey, over a part of a panel.
pub fn heading(text: impl Into<SharedString>) -> Div {
    div().flex().items_baseline().gap(px(8.)).mb(px(4.)).text_size(SMALL).font_weight(FontWeight::MEDIUM).text_color(c(MUTED)).child(text.into())
}

pub fn mono(cx: &App) -> SharedString {
    cx.theme().mono_font_family.clone()
}
