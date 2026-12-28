//! Setting up a workstream, and changing one while it runs. Mirrors `src/components/WorkstreamDialog.tsx`.

use crate::composer::{autonomy_glyph, autonomy_rows, autonomy_title, has_agy};
use crate::glyphs as glyph;
use crate::icons::{Glyph, icon, mark, spinner, tile};
use crate::inspector::Panel;
use crate::live::{Back, new_id};
use crate::composer::Draft;
use crate::drafts::Keep;
use crate::menu::{Item, Menu, button, sheet, small, switch, tab, tick, title};
use crate::rules::{Page, RuleFields};
use crate::theme::*;
use crate::window::{Dialog, OVER, RoomWindow, backdrop, icon_button, pressable, tip};
use agent_room_core::autonomy::AUTONOMY_LEVELS;
use agent_room_core::catalog::{effective_effort, effort_label, effort_levels, offered_models, short_label};
use agent_room_core::make::{StreamPatch, WorkstreamSetup};
use agent_room_core::model::*;
use agent_room_core::workstream::{DECIDES, MAX_PARALLEL, TEMPLATES, at_once, model_name, setup_problem, stream_agents, stream_at_once, suggested_branch, template_info};
use agent_room_core::rooms::now_ms;
use agent_room_engine::Outcome;
use agent_room_engine::attachments::{Given, StreamDraft};
use agent_room_engine::github::{Act, Brief, Readied, save_all};
use agent_room_engine::terminal::{GitInfo, Needs, git_info};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// What the choices are for.
#[derive(Clone, Debug, PartialEq)]
enum Purpose {
    New,
    /// A room that becomes a workstream. Its conversation stays.
    From(String),
    /// A workstream that already exists, by its room's ID.
    Change(String),
}

/// Said beside choices that do nothing while the project is read only.
const LATER: &str = "What you choose here applies once you allow changes.";

/// Everything chosen so far.
pub struct Setup {
    purpose: Purpose,
    choosing: bool,
    template: WorkstreamTemplate,
    name: Entity<InputState>,
    goal: Entity<TextareaState>,
    folder: Option<String>,
    /// Agents only look at the project. A workstream that exists is locked at the top of the window instead.
    read_only: bool,
    orchestrator: AgentChoice,
    agent: AgentChoice,
    /// The agent uses the orchestrator's model.
    same: bool,
    /// Other agents that may take tasks. The main agent is always one of them.
    helpers: Vec<AgentChoice>,
    /// How many agents work at once, or `DECIDES`.
    parallel: u32,
    check: Entity<InputState>,
    branch: BranchMode,
    branch_name: Entity<InputState>,
    /// What Git says about the folder. Missing while the app looks.
    git: Option<GitInfo>,
    /// What agents made so far is in the project's commits, because they worked in copies.
    apart: bool,
    /// The folder is being made ready for copies.
    readying: bool,
    autonomy: Autonomy,
    page: Page,
    pub rules: RuleFields,
    /// This belongs to a room whose orchestrator can be switched off.
    in_room: bool,
    /// The issue on GitHub that this workstream solves, and its project.
    issue: Option<(String, u64)>,
    error: Option<String>,
    saving: bool,
    /// Everything that was chosen and written when the form opened, or when the app itself filled it in, and whether it
    /// had rules.
    before: (StreamDraft, bool),
    /// What the room gave to the form.
    given: Option<Given>,
    /// What had the keys when the user was asked whether this stays as a draft.
    back: Option<FocusHandle>,
    /// The user wants to close it, and is asked about what they changed.
    leaving: bool,
    /// The draft that this goes on with.
    pub draft: Option<String>,
    /// When the form opened, and what its draft is called if the app closes meanwhile.
    opened: (f64, String),
}

/// Whether someone would miss what is `now` in the form. In a new form the kind of work alone isn't worth a question,
/// because choosing one again takes a click. A `known` draft has it saved.
fn differs(before: &(StreamDraft, bool), now: &(StreamDraft, bool), known: bool) -> bool {
    let (was, is) = (&before.0, &now.0);
    let template = if known { &is.template } else { &was.template };
    before.1 != now.1 || *was != StreamDraft { choosing: was.choosing, template: template.clone(), ..is.clone() }
}

/// A draft of a room that was changed since: what the user chose for the workstream counts, and the rest is as the room
/// is `now`. Nothing lifts a lock that came later.
fn caught_up(draft: StreamDraft, now: &Given) -> StreamDraft {
    let Some(was) = draft.given.clone() else { return StreamDraft { read_only: draft.read_only || now.read_only, ..draft } };
    fn newer<T: PartialEq>(chosen: T, was: &T, now: T) -> T {
        if chosen == *was { now } else { chosen }
    }
    let fields = draft.fields.into_iter().map(|(name, text)| {
        let room = |all: &Given| all.fields.get(&name).cloned().unwrap_or_default();
        let text = newer(text, &room(&was), room(now));
        (name, text)
    }).collect();
    StreamDraft {
        name: newer(draft.name, &was.name, now.name.clone()),
        goal: newer(draft.goal, &was.goal, now.goal.clone()),
        folder: newer(draft.folder, &was.folder, now.folder.clone()),
        read_only: newer(draft.read_only, &was.read_only, now.read_only),
        autonomy: newer(draft.autonomy, &was.autonomy, now.autonomy.clone()),
        fields,
        ..draft
    }
}

impl Setup {
    /// Everything the user can choose and write here, to see whether something is different.
    fn written(&self, cx: &App) -> (StreamDraft, bool) {
        (self.to_draft(cx), self.rules.on)
    }

    fn changed(&self, cx: &App) -> bool {
        differs(&self.before, &self.written(cx), self.draft.is_some())
    }

    /// What the fields hold that a room fills in.
    fn given(&self, cx: &App) -> Given {
        let draft = self.to_draft(cx);
        Given { name: draft.name, goal: draft.goal, folder: draft.folder, read_only: draft.read_only, autonomy: draft.autonomy, fields: draft.fields }
    }

    /// Everything here, to go on with later.
    fn to_draft(&self, cx: &App) -> StreamDraft {
        let line = |state: &Entity<InputState>| state.read(cx).value().to_string();
        StreamDraft {
            saved_at: self.opened.0,
            room: if let Purpose::From(id) = &self.purpose { Some(id.clone()) } else { None },
            template: self.template.clone(),
            choosing: self.choosing,
            name: line(&self.name),
            goal: self.goal.read(cx).value().to_string(),
            folder: self.folder.clone(),
            read_only: self.read_only,
            orchestrator: self.orchestrator.clone(),
            agent: self.main_agent().clone(),
            helpers: self.helpers.clone(),
            parallel: self.parallel.max(1),
            fixed: self.parallel != DECIDES,
            check: line(&self.check),
            branch: self.branch.clone(),
            branch_name: line(&self.branch_name),
            autonomy: self.autonomy.clone(),
            rules: self.rules.rules.clone(),
            measures: self.rules.measures,
            fields: self.rules.typed(cx),
            same: Some(self.same),
            given: self.given.clone(),
            issue: self.issue.clone(),
        }
    }

    fn main_agent(&self) -> &AgentChoice {
        if self.same { &self.orchestrator } else { &self.agent }
    }

    /// An agent of the team. The main one is chosen above the list.
    fn member(&mut self, id: &ProviderId) -> Option<&mut AgentChoice> {
        let main = if self.same { &mut self.orchestrator } else { &mut self.agent };
        if main.provider_id == *id { Some(main) } else { self.helpers.iter_mut().find(|h| h.provider_id == *id) }
    }

    pub fn orchestrator(&self) -> &AgentChoice {
        &self.orchestrator
    }

    /// A workstream from before the rules may go on without them.
    pub fn may_skip_rules(&self) -> bool {
        matches!(self.purpose, Purpose::Change(_)) && !self.in_room
    }

    pub fn agents(&self) -> Vec<AgentChoice> {
        let first = self.main_agent();
        std::iter::once(first).chain(self.helpers.iter().filter(|h| h.provider_id != first.provider_id)).cloned().collect()
    }

    fn committed(&self) -> bool {
        self.git.as_ref().is_some_and(GitInfo::committed)
    }

    fn together(&self) -> bool {
        self.git.as_ref().is_some_and(|git| git.together(&self.branch))
    }

    /// What the folder needs before the orchestrator can let agents work side by side.
    fn needs(&self, cx: &App) -> Option<Needs> {
        self.git.as_ref()?.needs(&self.branch, self.checked(cx), self.apart)
    }

    fn checked(&self, cx: &App) -> bool {
        !self.check.read(cx).value().trim().is_empty()
    }

    /// What is in the way of what was chosen for agents at once.
    fn in_the_way(&self, cx: &App) -> Option<Needs> {
        match self.parallel {
            DECIDES => self.needs(cx),
            1 => None,
            // The user chose copies, whatever they are without.
            _ => self.git.as_ref()?.needs(&self.branch, true, true),
        }
    }

    /// Whether tasks work in copies that are without what changed in the folder since the last commit.
    fn leaves_changes(&self, cx: &App) -> bool {
        self.in_copies(cx) && !self.apart && self.git.as_ref().is_some_and(|git| git.dirty)
    }

    /// What a button takes care of, right below the choice.
    fn made_ready(&self, cx: &App) -> Option<Needs> {
        self.folder.as_ref().filter(|_| !self.read_only)?;
        self.in_the_way(cx).or_else(|| self.leaves_changes(cx).then_some(Needs::Saving))
    }

    /// The button for that. Without a branch, there is nothing to commit to.
    fn ready_button(&self, cx: &App) -> Option<&'static str> {
        let on_branch = self.git.as_ref().is_some_and(|git| git.branch.is_some());
        self.made_ready(cx).filter(|needs| *needs != Needs::Saving || on_branch)?.button()
    }

    /// Whether tasks work in copies of the project instead of in the folder itself.
    fn in_copies(&self, cx: &App) -> bool {
        match self.parallel {
            DECIDES => self.git.is_some() && self.needs(cx).is_none(),
            1 => self.together() && self.checked(cx),
            _ => self.together(),
        }
    }

    /// What the choice of how many agents work at once means for this folder.
    fn at_once_hint(&self, cx: &App) -> String {
        if self.read_only {
            return format!("Agents work one at a time while the project is read only. {LATER}");
        }
        let Some(git) = self.git.as_ref().filter(|_| self.folder.is_some()) else {
            return if self.folder.is_some() { "Looking at the folder…" } else { "Choose the folder first." }.into();
        };
        let branch = match self.branch {
            BranchMode::Current => git.branch.clone().unwrap_or_default(),
            _ => self.branch_name.read(cx).value().trim().to_owned(),
        };
        let place = if branch.is_empty() { "the branch".to_owned() } else { branch };
        let then = self.made_ready(cx).map_or(String::new(), |needs| match (needs, &git.branch, &self.branch) {
            (Needs::Program, ..) => " Get it from git-scm.com, then open these settings again.".into(),
            (Needs::Access, ..) => " Run git status in the folder. Git says there what to do.".into(),
            (Needs::Git | Needs::Commit, ..) => " The button puts the project’s files into a first commit. This needs no GitHub, and nothing leaves this PC.".into(),
            (Needs::Saving, None, _) => " Switch to a branch and commit them first.".into(),
            (Needs::Saving, Some(here), BranchMode::GitHub) => format!(" The button commits them to {here}. They go to GitHub with the new branch when the work starts."),
            (Needs::Saving, Some(here), BranchMode::Local) => format!(" The button commits them to {here} first. They stay on this PC."),
            (Needs::Saving, ..) => " The button commits them. They stay on this PC.".into(),
            (Needs::Branch, ..) => " Switch to a branch first.".into(),
            (Needs::Modules, ..) => " Choose a number if that doesn’t matter here.".into(),
        });
        // The user may think of this folder alone.
        let all = if git.part && self.ready_button(cx).is_some() { " This folder is only a part of its repository, and the button commits everything in that." } else { "" };
        if let Some(needs) = self.in_the_way(cx) {
            return format!("For now agents work one at a time, because {}.{then}{all}", needs.why());
        }
        let mut words = match self.parallel {
            DECIDES => format!("Up to {MAX_PARALLEL} agents work side by side when tasks don’t need each other. Each has its own copy of the project, and finished work is committed to {place}."),
            1 if self.in_copies(cx) => format!("One task after the other, each in its own copy of the project. Finished work is committed to {place}."),
            1 => "One task after the other.".into(),
            _ => format!("Each one works in its own copy of the project, and finished work is committed to {place}. One agent can also take several tasks at once."),
        };
        if git.modules && self.in_copies(cx) {
            words += " The project’s Git submodules are empty in the copies.";
        }
        if self.leaves_changes(cx) { format!("{words} The folder has changes that aren’t committed, and the copies are without them.{then}{all}") } else { words }
    }

    fn branch_hint(&self) -> String {
        let Some(git) = self.git.as_ref().filter(|_| self.folder.is_some()) else { return if self.folder.is_some() { "Looking at the folder…" } else { "Choose the folder first." }.into() };
        let here = git.branch.as_deref().unwrap_or("the current commit");
        if let Some(needs) = git.silent {
            format!("The work goes straight into the folder, because {}. Branches, and agents working at once, need Git.", needs.short())
        } else if !git.repo {
            "This folder isn’t in Git yet, so the work goes straight into it. Local branches, and agents working at once, need Git on this PC, but no GitHub.".into()
        } else if !git.commits {
            "This repository has no commits yet. Commit once to use branches, or agents working at once.".into()
        } else if self.read_only && self.branch != BranchMode::Current {
            format!("The branch isn’t made while the project is read only. {LATER}")
        } else if self.read_only {
            format!("Nothing is changed while the project is read only. After that, the work goes onto {here} directly.")
        } else {
            match self.branch {
                BranchMode::Local => format!("Makes the branch from {here} and works there. {} stays as it is until you merge it.", git.branch.as_deref().unwrap_or("Your branch")),
                BranchMode::GitHub => format!("Makes the branch, pushes it to GitHub ({}) and pushes each task’s work there once it goes in.", git.origin.as_deref().unwrap_or_default()),
                _ => format!("The work goes onto {here} directly."),
            }
        }
    }
}

/// The menus for how hard each agent on the team thinks, in the order of the list.
const TEAM_EFFORT: [&str; 5] = ["team-effort-0", "team-effort-1", "team-effort-2", "team-effort-3", "team-effort-4"];

/// How wide those menus are.
const TEAM_LEVEL: f32 = 124.0;

fn effort_words(level: &ReasoningEffort) -> String {
    if *level == ReasoningEffort::Default { "Auto effort".into() } else { format!("{} effort", effort_label(level).0.split(" (").next().unwrap_or_default()) }
}

fn template_hue(id: &WorkstreamTemplate) -> Hue {
    match id {
        WorkstreamTemplate::Quality => GREEN,
        WorkstreamTemplate::Project => VIOLET,
        WorkstreamTemplate::Research => ORANGE,
        WorkstreamTemplate::Custom => GREY,
        _ => BLUE,
    }
}

fn template_glyph(id: &WorkstreamTemplate) -> Glyph {
    match id {
        WorkstreamTemplate::Quality => glyph::SHIELD_CHECK,
        WorkstreamTemplate::Project => glyph::BLOCKS,
        WorkstreamTemplate::Research => glyph::TELESCOPE,
        WorkstreamTemplate::Custom => glyph::SLIDERS_HORIZONTAL,
        _ => glyph::LAYERS,
    }
}

pub fn hint(text: impl Into<SharedString>) -> Div {
    div().mt(px(6.)).text_size(SMALL).line_height(px(18.)).text_color(c(MUTED)).child(text.into())
}

pub fn field(label: &'static str) -> Div {
    div().min_w_0().text_size(BASE).child(div().mb(px(6.)).child(label))
}

/// A box that looks like a text field and opens something.
pub fn select(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    div().id(id).role(Role::Button).aria_label(label.into()).tab_index(0).focus_visible(ring).w_full().flex().items_center().gap(px(8.)).h(px(32.)).px(px(8.)).border_1().border_color(c(EDGE_STRONG)).rounded(R_PART).bg(c(WELL)).text_size(BASE).cursor_pointer().hover(|s| s.border_color(c(FOCUS)))
}

pub fn well(input: Input) -> Div {
    div().h(px(32.)).flex().items_center().border_1().border_color(c(EDGE_STRONG)).rounded(R_PART).bg(c(WELL)).child(input.appearance(false).bordered(false).text_size(BASE))
}

/// Asks at the foot of a form whether to close it without what was written in it.
pub fn leave_row(words: &'static str, stay: fn(&mut RoomWindow, &mut Window, &mut Context<RoomWindow>), leave: fn(&mut RoomWindow, &mut Window, &mut Context<RoomWindow>), cx: &Context<RoomWindow>) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .min_h(px(44.))
        .pl(px(24.))
        .pr(px(16.))
        .border_t_1()
        .border_color(c(LINE))
        .text_size(BASE)
        .text_color(c(ASKS))
        .child(div().flex_1().min_w_0().child(words))
        .child(small("keep-editing", "Keep editing", false).child("Keep editing").on_click(cx.listener(move |this, _, window, cx| stay(this, window, cx))))
        .child(small("discard", "Discard", false).child("Discard").on_click(cx.listener(move |this, _, window, cx| leave(this, window, cx))))
}

impl RoomWindow {
    pub fn new_stream(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_setup(Purpose::New, window, cx);
    }

    /// A new workstream for an issue on GitHub. The user looks over the form before anything starts.
    pub fn new_stream_for(&mut self, brief: Brief, window: &mut Window, cx: &mut Context<Self>) {
        self.open_setup(Purpose::New, window, cx);
        let Some(setup) = &mut self.setup else { return };
        (setup.choosing, setup.folder, setup.branch, setup.issue) = (false, brief.folder, BranchMode::Local, Some((brief.repo, brief.number)));
        setup.name.update(cx, |state, cx| state.set_value(brief.name, window, cx));
        setup.branch_name.update(cx, |state, cx| state.set_value(brief.branch, window, cx));
        setup.goal.update(cx, |state, cx| {
            state.set_value(brief.goal, window, cx);
            state.focus(window, cx);
        });
        setup.before = setup.written(cx);
        self.look_at_folder(window, cx);
    }

    pub fn turn_into_stream(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.room().id.clone();
        self.open_setup(Purpose::From(id), window, cx);
    }

    /// Goes on with a workstream that was put aside.
    pub fn open_draft(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = self.stream_drafts.get(id).cloned() else { return };
        // Its room may be gone, or a workstream by now.
        let room = draft.room.as_ref().and_then(|id| self.place(id)).filter(|at| self.rooms[*at].workstream.is_none());
        let purpose = match room {
            Some(at) if self.live.busy(&self.rooms[at].id) => return self.tell(format!("The agents in {} are still working. Go on with this draft when they are done.", self.rooms[at].name), cx),
            Some(at) => {
                let room = self.rooms[at].id.clone();
                self.show(at, window, cx);
                Purpose::From(room)
            }
            None => Purpose::New,
        };
        self.open_setup(purpose, window, cx);
        let Some(setup) = &mut self.setup else { return };
        let draft = if let Some(given) = &setup.given { caught_up(draft, given) } else { draft };
        setup.same = draft.same.unwrap_or(draft.agent == draft.orchestrator);
        (setup.choosing, setup.template, setup.folder, setup.read_only) = (draft.choosing, draft.template, draft.folder, draft.read_only);
        (setup.orchestrator, setup.agent, setup.helpers, setup.parallel) = (draft.orchestrator, draft.agent, draft.helpers, at_once(draft.parallel.into(), draft.fixed));
        (setup.branch, setup.autonomy, setup.issue) = (draft.branch, draft.autonomy, draft.issue);
        (setup.rules.rules, setup.rules.measures) = (draft.rules, draft.measures);
        setup.rules.write(&draft.fields, window, cx);
        for (field, text) in [(&setup.name, draft.name), (&setup.check, draft.check), (&setup.branch_name, draft.branch_name)] {
            field.update(cx, |state, cx| state.set_value(text, window, cx));
        }
        setup.goal.update(cx, |state, cx| {
            state.set_value(draft.goal, window, cx);
            if !draft.choosing {
                state.focus(window, cx);
            }
        });
        (setup.draft, setup.opened) = (Some(id.to_owned()), (draft.saved_at, id.to_owned()));
        setup.before = setup.written(cx);
        self.look_at_folder(window, cx);
    }

    /// Puts what is in the form aside as a draft.
    pub fn keep_stream(&mut self, cx: &mut Context<Self>) {
        let Some(setup) = &self.setup else { return };
        let draft = StreamDraft { saved_at: now_ms(), ..setup.to_draft(cx) };
        let known = setup.draft.is_some();
        self.stream_drafts.insert(setup.opened.1.clone(), draft);
        self.tell(if known { "Draft saved" } else { "Saved as a draft under Workstreams" }.into(), cx);
    }

    /// The form that is open, when closing the app now would lose something. It is there as a draft the next time.
    pub fn open_form(&self, cx: &App) -> Option<(String, StreamDraft)> {
        let setup = self.setup.as_ref().filter(|setup| !matches!(setup.purpose, Purpose::Change(_)) && !setup.saving && setup.changed(cx))?;
        Some((setup.opened.1.clone(), setup.to_draft(cx)))
    }

    pub fn change_stream(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.room().id.clone();
        self.open_setup(Purpose::Change(id), window, cx);
    }

    fn open_setup(&mut self, purpose: Purpose, window: &mut Window, cx: &mut Context<Self>) {
        let room = self.room();
        let current = room.workstream.as_ref().filter(|_| matches!(purpose, Purpose::Change(_)));
        let from = matches!(purpose, Purpose::From(_));
        let connected = self.connected();
        // A room's lead keeps leading.
        let lead = if from { &room.lead_provider } else { &self.settings.default_lead };
        let first = connected.iter().find(|a| a.id == *lead).or(connected.first()).map(|a| AgentChoice { provider_id: a.id.clone(), model: a.model.clone(), reasoning_effort: a.reasoning_effort.clone(), ..Default::default() });
        let Some(orchestrator) = current.map(|s| s.orchestrator.clone()).or(first) else {
            return self.tell("Connect an agent first.".into(), cx);
        };
        let agent = current.map_or_else(|| orchestrator.clone(), |s| s.agent.clone());
        let goal = current.map(|s| s.goal.clone()).unwrap_or_else(|| if from { room.memory.goal.clone() } else { String::new() });
        let line = |text: String, hint: &'static str, window: &mut Window, cx: &mut Context<Self>| cx.new(|cx| InputState::new(window, cx).placeholder(hint).default_value(text));
        let name = line(if from { room.name.clone() } else { String::new() }, "Optional", window, cx);
        let check = line(current.and_then(|s| s.check.clone()).unwrap_or_default(), "For example npm test (optional)", window, cx);
        let branch_name = line(current.and_then(|s| s.branch.as_ref()?.name.clone()).unwrap_or_default(), "", window, cx);
        let goal = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx).auto_grow(4, 8).placeholder("What should be finished, and how will you know it works?");
            state.set_value(goal, window, cx);
            state
        });
        if current.is_some() {
            goal.update(cx, |state, cx| state.focus(window, cx));
        } else {
            self.layers.setup.focus(window, cx);
        }
        let rules = RuleFields::new(current, room.command_rules.as_ref().filter(|_| !matches!(purpose, Purpose::New)), self.connected().len() > 1, window, cx);
        self.setup = Some(Setup {
            page: Page::Team,
            in_room: current.is_some_and(|s| s.in_room == Some(true)),
            rules,
            choosing: current.is_none(),
            template: current.map(|s| s.template.clone()).unwrap_or_default(),
            name,
            goal,
            folder: room.workspace_path.clone(),
            read_only: room.read_only_workspace && !matches!(purpose, Purpose::New),
            same: agent == orchestrator,
            orchestrator,
            agent,
            helpers: current.map(|s| stream_agents(s).into_iter().skip(1).cloned().collect()).unwrap_or_default(),
            parallel: current.map_or(DECIDES, stream_at_once),
            check,
            branch: current.and_then(|s| Some(s.branch.as_ref()?.mode.clone())).unwrap_or_default(),
            branch_name,
            git: None,
            apart: current.is_some_and(|s| s.apart == Some(true)),
            readying: false,
            // A room that runs commands without asking keeps doing so.
            autonomy: current.map(|s| s.autonomy.clone()).unwrap_or(if from && room.auto_commands == Some(true) { Autonomy::Full } else { Autonomy::Low }),
            issue: None,
            error: None,
            saving: false,
            before: Default::default(),
            given: None,
            back: None,
            leaving: false,
            draft: None,
            opened: (now_ms(), new_id()),
            purpose,
        });
        if let Some(setup) = &mut self.setup {
            setup.given = from.then(|| setup.given(cx));
            setup.before = setup.written(cx);
            // A long goal must not be lost when the app ends without closing.
            cx.subscribe(&setup.goal, |this, _, event: &InputEvent, cx| if matches!(event, InputEvent::Change) { this.typed(cx) }).detach();
        }
        self.menu = None;
        self.look_at_folder(window, cx);
        cx.notify();
    }

    /// Asks Git about the chosen folder, beside the window.
    fn look_at_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(setup) = &mut self.setup else { return };
        setup.git = None;
        let Some(folder) = setup.folder.clone() else { return };
        let path = folder.clone();
        self.work(window, cx, move |_| Ok(git_info(&path)), move |this, git, _, cx| {
            if let Some(setup) = this.setup.as_mut().filter(|s| s.folder.as_ref() == Some(&folder)) {
                setup.git = Some(git);
                cx.notify();
            }
        });
    }

    /// Puts what is in the folder into a commit, so that agents can have copies of the project. `chosen` is what the user
    /// leaves out of a large one, once they were asked.
    pub fn ready_folder(&mut self, chosen: Option<Vec<String>>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(setup) = self.setup.as_mut().filter(|setup| !setup.readying) else { return };
        let Some(folder) = setup.folder.clone() else { return };
        let form = setup.opened.1.clone();
        (setup.readying, setup.error) = (true, None);
        cx.notify();
        let (path, before) = (folder.clone(), chosen.clone().unwrap_or_default());
        self.work(window, cx, move |engine| Ok(save_all(engine, &path, chosen.as_deref()).map_err(|problem| problem.to_string())), move |this, saved, window, cx| {
            let saved = match saved {
                Ok(Readied::Large { first, most }) => {
                    if let Some(setup) = this.setup.as_mut().filter(|setup| setup.opened.1 == form) {
                        setup.readying = false;
                        // The user may have gone on to something else meanwhile. Then the button is still there.
                        if setup.folder.as_ref() == Some(&folder) && this.dialog.is_none() {
                            let goes = setup.branch == BranchMode::GitHub;
                            this.ask_what_stays(first, most, before, goes, window, cx);
                        }
                    }
                    return cx.notify();
                }
                Ok(Readied::Done(left_out)) => Ok(left_out),
                Err(problem) => Err(problem),
            };
            let words = match &saved {
                Ok(left_out) if left_out.is_empty() => "Everything in the folder is committed".to_owned(),
                Ok(left_out) => {
                    let names = left_out.iter().take(3).map(|one| one.name.as_str()).collect::<Vec<_>>().join(", ");
                    format!("Committed, without {names}{}", if left_out.len() > 3 { format!(" and {} more", left_out.len() - 3) } else { String::new() })
                }
                Err(_) => String::new(),
            };
            if !words.is_empty() {
                this.tell(words, cx);
            }
            // By now the user may have closed the form, opened another one or chosen another folder.
            let mut problem = saved.err();
            if let Some(setup) = &mut this.setup {
                let here = setup.folder.as_ref() == Some(&folder);
                if setup.opened.1 == form {
                    setup.readying = false;
                    if here {
                        setup.error = problem.take();
                    }
                }
                if here {
                    this.look_at_folder(window, cx);
                }
            }
            if let Some(problem) = problem {
                let name = folder.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or_default();
                this.tell(format!("Nothing was committed in {name}. {problem}"), cx);
            }
            cx.notify();
        });
    }

    /// Closes the form. What the user wrote in it asks first.
    pub fn leave_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(setup) = self.setup.as_mut().filter(|setup| !setup.saving && setup.changed(cx)) {
            if !matches!(setup.purpose, Purpose::Change(_)) {
                setup.back = window.focused(cx);
                return self.open_dialog(Dialog::Keep(Keep::Stream), window, cx);
            }
            setup.leaving = !setup.leaving;
            return cx.notify();
        }
        self.close_setup(window, cx);
    }

    /// Gives the keys back to the form after a question over it. Says whether there is a form.
    pub fn setup_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(setup) = &mut self.setup else { return false };
        match setup.back.take() {
            Some(before) => before.focus(window, cx),
            None if setup.choosing => return false,
            None => setup.goal.update(cx, |goal, cx| goal.focus(window, cx)),
        }
        true
    }

    pub fn close_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.setup = None;
        self.menu = None;
        self.focus_prompt(window, cx);
        cx.notify();
    }

    /// Changes a choice from a button in the dialog.
    pub fn pick(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Setup)) {
        if let Some(setup) = &mut self.setup {
            (setup.error, setup.leaving) = (None, false);
            change(setup);
            cx.notify();
        }
    }

    /// Goes on from the kind of work to its details.
    fn next_step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(setup) = &mut self.setup else { return };
        let changed = setup.changed(cx);
        (setup.choosing, setup.leaving) = (false, false);
        setup.goal.update(cx, |goal, cx| {
            // A goal the user wrote stays. Only a suggestion they left as it was is swapped.
            let written = goal.value();
            if written.trim().is_empty() || TEMPLATES.iter().any(|t| t.goal == written.as_ref()) {
                goal.set_value(template_info(&setup.template).goal, window, cx);
            }
            goal.focus(window, cx);
        });
        // A goal that the app filled in is nothing the user would miss.
        if !changed {
            setup.before = setup.written(cx);
        }
        cx.notify();
    }

    fn save_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(setup) = &mut self.setup else { return };
        if setup.saving {
            return;
        }
        if setup.readying {
            setup.error = Some("The folder’s files are being committed. Try again in a moment.".into());
            return cx.notify();
        }
        let text = |state: &Entity<InputState>, cx: &App| state.read(cx).value().trim().to_owned();
        let goal = setup.goal.read(cx).value().trim().to_owned();
        let (name, check) = (text(&setup.name, cx), text(&setup.check, cx));
        let changing = matches!(setup.purpose, Purpose::Change(_));
        let (rules, commands) = (setup.rules.read(cx), setup.rules.commands(cx));
        let branch = (!changing || setup.in_room).then(|| WorkstreamBranch { mode: setup.branch.clone(), name: (setup.branch != BranchMode::Current).then(|| text(&setup.branch_name, cx)), ..Default::default() });
        let agents = setup.agents();
        let problem = if let Err(problem) = &rules {
            Some(problem.clone())
        } else if goal.is_empty() && !setup.in_room {
            Some("Describe the goal first.".to_owned())
        } else if setup.folder.is_none() {
            // A room can be set up before its folder is chosen.
            (!setup.in_room).then(|| "Choose the folder to work in first.".into())
        } else {
            setup_problem(Some(&agents), (setup.parallel != DECIDES).then(|| setup.parallel.into()), branch.as_ref(), Some(&check))
        };
        if problem.is_some() {
            setup.error = problem;
            return cx.notify();
        }
        let rules = rules.unwrap_or_default().map(|r| StreamRules { review: r.review && (agents.len() > 1 || agents[0].provider_id != setup.orchestrator.provider_id), ..r });
        setup.error = None;
        setup.saving = true;
        // A number stays as it was chosen. Where copies aren't possible yet, agents work one at a time until they are.
        let parallel = setup.parallel;
        let failed = |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| this.pick(cx, |setup| setup.saving = false);
        if let Purpose::Change(id) = setup.purpose.clone() {
            let patch = StreamPatch { goal: (!goal.is_empty()).then_some(goal), rules, task_mode: None, branch: branch.filter(|b| setup.in_room && (b.mode != BranchMode::Current || setup.git.is_some())), orchestrator: Some(setup.orchestrator.clone()), autonomy: Some(setup.autonomy.clone()), agents: Some(agents), parallel: Some(parallel), check: Some(check) };
            return self.work_or(window, cx, move |engine| {
                engine.store.patch_stream(&id, patch)?;
                Ok(engine.change_room(&id, |room| Ok(room.command_rules = commands))?.0)
            }, |this, room, window, cx| {
                this.take_room(room, cx);
                this.close_setup(window, cx);
                this.tell("Settings saved".into(), cx);
            }, failed);
        }
        let from = if let Purpose::From(id) = &setup.purpose { Some(id.clone()) } else { None };
        let choices = WorkstreamSetup {
            name,
            workspace_path: setup.folder.clone(),
            read_only: setup.read_only,
            template: setup.template.clone(),
            goal: goal.clone(),
            orchestrator: setup.orchestrator.clone(),
            agents,
            parallel,
            check,
            branch,
            autonomy: setup.autonomy.clone(),
            rules,
            task_mode: None,
        };
        let fresh = from.is_none();
        let draft = setup.draft.clone();
        let issue = setup.issue.clone().zip(setup.folder.clone());
        self.work_or(window, cx, move |engine| {
            let room = match from {
                Some(id) => engine.store.to_workstream(&id, &choices)?,
                None => engine.store.create_workstream(&choices)?,
            };
            if let (Some(((repo, number), folder)), Ok(hub)) = (issue, engine.hub()) {
                // The workstream is there either way. Without this it only isn't listed beside its issue.
                let _ = hub.link(&room.id, &repo, Some(number));
                if hub.page(&repo).is_ok_and(|page| page.line.folder.is_none()) {
                    let _ = hub.act(&repo, Act::Folder { path: Some(folder) });
                }
            }
            Ok(if commands.is_some() { engine.store.change(&room.id, |room| -> Outcome<()> { room.command_rules = commands; Ok(()) })?.0 } else { room })
        }, move |this, room, window, cx| {
            let id = room.id.clone();
            if fresh { this.add_room(room, window, cx) } else { this.take_room(room, cx) }
            this.rooms_changed(&id);
            if let Some(draft) = &draft {
                this.stream_drafts.remove(draft);
            }
            this.close_setup(window, cx);
            this.typed(cx);
            if window.viewport_size().width > px(1240.) {
                this.set_panel(Some(Panel::Tasks), cx);
            }
            // The goal starts the work.
            this.deliver(&id, goal.clone(), vec![], Back::Box(Draft { text: goal, files: vec![] }), window, cx);
        }, failed);
        cx.notify();
    }

    // --- Drawing

    pub fn render_setup(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(setup) = &self.setup else { return div().into_any_element() };
        let view = window.viewport_size();
        let changing = matches!(setup.purpose, Purpose::Change(_));
        let from = matches!(setup.purpose, Purpose::From(_));
        let (heading, action) = if setup.in_room { ("Orchestrator settings", "Save changes") } else if changing { ("Workstream settings", "Save changes") } else if from { ("Turn into workstream", "Turn into workstream") } else { ("New workstream", "Start workstream") };
        let choosing = setup.choosing;
        let action = if choosing { "Continue" } else { action };
        let width = px(if choosing { 600. } else { 900. }).min(view.width * 0.94);
        let body = if choosing { self.templates(setup, from, cx).into_any_element() } else {
            let tabs = [(Page::Team, "Team"), (Page::Rules, "Rules"), (Page::Checks, "Benchmark and commands")].map(|(page, name)| {
                let on = setup.page == page;
                tab(name, name, on).on_click(cx.listener(move |this, _, _, cx| this.pick(cx, |setup| setup.page = page))).child(name)
            });
            let page = match setup.page {
                Page::Team => self.details(setup, changing, cx),
                Page::Rules => self.rules_page(setup, cx),
                Page::Checks => self.checks_page(setup, cx),
            };
            div().child(div().flex().gap(px(20.)).mx(px(24.)).mb(px(12.)).border_b_1().border_color(c(LINE)).children(tabs)).child(page).into_any_element()
        };
        let busy = changing && self.live.busy(&self.room().id);
        let foot = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .min_h(px(52.))
            .pl(px(24.))
            .pr(px(16.))
            .border_t_1()
            .border_color(c(LINE))
            .when(!choosing && !changing, |this| {
                this.child(button("setup-back", "Back", false).ml(px(-12.)).min_h(px(32.)).border_color(transparent_black()).text_size(BASE).text_color(c(SOFT)).child(icon(glyph::ARROW_LEFT, 14.0, SOFT)).child("Back").on_click(cx.listener(|this, _, _, cx| this.pick(cx, |setup| setup.choosing = true))))
            })
            .when(busy, |this| this.child(div().flex_1().min_w_0().text_size(BASE).text_color(c(MUTED)).child("Changes apply from the next step. A task already underway finishes with its agent.")))
            .when(!busy, |this| this.child(div().flex_1()))
            .when(changing, |this| this.child(button("setup-cancel", "Cancel", false).min_h(px(32.)).px(px(12.)).text_size(BASE).child("Cancel").on_click(cx.listener(|this, _, window, cx| this.close_setup(window, cx)))))
            .child(
                button("setup-go", action, true)
                    .min_h(px(32.))
                    .px(px(12.))
                    .text_size(BASE)
                    .when(setup.saving, |this| this.child(spinner(15.0, self.beat)))
                    .when(!setup.saving && !choosing && !changing, |this| this.child(icon(glyph::PLAY, 14.0, ON_ACCENT)))
                    .child(action)
                    .on_click(cx.listener(move |this, _, window, cx| if choosing { this.next_step(window, cx) } else { this.save_setup(window, cx) })),
            );
        let card = div()
            .id("setup")
            .role(Role::Dialog)
            .aria_label(heading)
            .occlude()
            .flex()
            .flex_col()
            .w(width)
            .max_h((view.height * 0.92).min(view.height - px(OVER)))
            .border_1()
            .border_color(c(EDGE_STRONG))
            .rounded(R_SHEET)
            .bg(c(CARD))
            .shadow(float())
            .child(
                div().flex().flex_none().items_center().justify_between().pt(px(16.)).pr(px(16.)).pb(px(8.)).pl(px(24.)).child(div().text_size(TITLE).font_weight(FontWeight::MEDIUM).child(heading)).child(icon_button("close-setup", glyph::X, "Close").on_click(cx.listener(|this, _, window, cx| this.leave_setup(window, cx)))),
            )
            .child(div().flex_1().min_h_0().overflow_y_scrollbar().id(SharedString::from(format!("setup-body-{choosing}-{:?}", setup.page))).child(body))
            .children(setup.error.clone().map(|error| div().flex_none().px(px(24.)).pb(px(12.)).text_size(BASE).text_color(c(PROBLEM)).child(error)))
            .when(setup.leaving, |this| {
                this.child(leave_row("Your changes are not saved.", |this, _, cx| this.pick(cx, |_| {}), Self::close_setup, cx))
            })
            .child(foot);
        backdrop("setup-layer", &self.layers.setup).child(card).into_any_element()
    }

    fn templates(&self, setup: &Setup, from: bool, cx: &Context<Self>) -> Div {
        let more = if from { " This room’s conversation stays, and the orchestrator reads it as background." } else { "" };
        div()
            .child(div().px(px(24.)).text_size(BASE).line_height(px(20.)).text_color(c(MUTED)).child(format!("Give a goal to an orchestrator. It plans the tasks, hands them to the agents you allow and checks each result.{more}")))
            .child(div().flex().flex_col().mt(px(12.)).px(px(12.)).pt(px(2.)).pb(px(12.)).children(TEMPLATES.iter().map(|t| {
                let on = t.id == setup.template;
                pressable(t.title, t.title)
                    .role(Role::RadioButton)
                    .flex()
                    .gap(px(12.))
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(R_PART)
                    .when(on, |this| this.bg(c(HOVER)))
                    .when(!on, |this| this.hover(|s| s.bg(c(TINT))))
                    .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                        this.pick(cx, |setup| setup.template = t.id.clone());
                        if event.click_count() > 1 {
                            this.next_step(window, cx);
                        }
                    }))
                    .child(tile(template_glyph(&t.id), template_hue(&t.id), 28.0).rounded(R_PART).mt(px(4.)))
                    .child(div().flex_1().min_w_0().child(div().text_size(BASE).font_weight(FontWeight::MEDIUM).child(t.title)).child(div().mt(px(1.)).text_size(BASE).line_height(px(19.)).text_color(c(MUTED)).child(t.desc)))
            })))
    }

    fn details(&self, setup: &Setup, changing: bool, cx: &Context<Self>) -> Div {
        let (committed, locked) = (setup.committed(), setup.read_only);
        // Side by side, or under each other in a small window.
        let small = self.fits.window < 760.0;
        let column = || div().map(|this| if small { this.w_full().flex_none() } else { this.flex_1().min_w_0() }).flex().flex_col().gap(px(16.));
        let goal = field("Goal").child(div().border_1().border_color(c(EDGE_STRONG)).rounded(R_PART).bg(c(WELL)).child(Textarea::new(&setup.goal).appearance(false).bordered(false).aria_label("Goal").text_size(BASE).line_height(px(20.))));
        let folder = field("Where it runs")
            .child(
                select("setup-folder", setup.folder.as_ref().map_or_else(|| "Choose the folder".to_owned(), |folder| format!("Folder, {folder}")))
                    .child(icon(glyph::FOLDER_OPEN, 16.0, MUTED))
                    .child(div().flex_1().min_w_0().truncate().child(setup.folder.clone().unwrap_or_else(|| "Choose a folder on this computer".into())))
                    .child(div().flex_none().underline().child(if setup.folder.is_some() { "Change" } else { "Choose" }))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.choose_folder(window, cx, |this, folder, window, cx| {
                            this.pick(cx, |setup| setup.folder = Some(folder));
                            this.look_at_folder(window, cx);
                        });
                    })),
            )
            .child(
                pressable("setup-read-only", "Read only")
                    .role(Role::Switch)
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .min_h(px(32.))
                    .mt(px(6.))
                    .px(px(2.))
                    .child(icon(if locked { glyph::LOCK_KEYHOLE } else { glyph::LOCK_KEYHOLE_OPEN }, 16.0, if locked { ASK } else { MUTED }))
                    .child(div().flex_1().child("Read only"))
                    .child(switch(locked, false))
                    .on_click(cx.listener(|this, _, _, cx| this.pick(cx, |setup| setup.read_only = !setup.read_only))),
            )
            .child(hint(if locked {
                "Agents read and search the project, and write what they would change in their replies. They can’t change files or run commands. You can allow it later at the top of the workstream."
            } else if setup.in_copies(cx) {
                "Each task works in a copy of its own, and finished work goes into this folder. You can revert each change from Changes."
            } else {
                "Changes are written straight to this folder. You can revert each one from Changes."
            }));
        let check = field("Check before work goes in").child(well(Input::new(&setup.check).aria_label("Check command"))).child(hint(if locked {
            format!("The check doesn’t run while the project is read only. {LATER}")
        } else {
            format!(
                "{} It runs without asking, like a command you type.",
                if committed { "Runs in each task’s copy, after the latest work is brought in. The work goes in only if it passes." } else { "Runs in the folder after each task. Without Git, work that fails is already in the folder." }
            )
        }));
        let level = setup.autonomy.clone();
        let trigger = select("setup-autonomy", format!("Autonomy, {}", autonomy_title(&level))).child(icon(autonomy_glyph(&level), 16.0, MUTED)).child(div().flex_1().child(autonomy_title(&level))).child(icon(glyph::CHEVRON_DOWN, 14.0, FAINT));
        let about = AUTONOMY_LEVELS.iter().find(|l| l.id == level).map_or("", |l| l.desc);
        let autonomy = field("Autonomy").child(self.menu(Menu::Setup("autonomy"), Anchor::TopLeft, trigger, move |_, _, cx| autonomy_rows(&level, |this, level, _, cx| this.pick(cx, |setup| setup.autonomy = level), cx), cx).trigger_style(StyleRefinement::default().w_full())).child(hint(if locked { format!("No commands run while the project is read only. {LATER}") } else { about.into() }));
        let same = setup.same;
        let left = column()
            .when(!changing, |this| this.child(field("Name").child(well(Input::new(&setup.name).aria_label("Workstream name")))))
            .child(goal)
            .when(!changing, |this| this.child(folder))
            .child(check)
            .when(!changing || setup.in_room, |this| this.child(self.branches(setup, cx)))
            .child(autonomy);
        let right = column()
            .child(self.model_field("Orchestrator", "Plans the work and checks the results.", &setup.orchestrator, |setup| &mut setup.orchestrator, cx))
            .child(
                pressable("same-model", "Use the same model for the agent").role(Role::CheckBox).flex().items_center().gap(px(8.)).mt(px(-6.)).text_size(BASE).text_color(c(SOFT)).child(tick(same, false)).child("Use the same model for the agent").on_click(cx.listener(|this, _, _, cx| {
                    this.pick(cx, |setup| {
                        setup.same = !setup.same;
                        setup.agent = setup.orchestrator.clone();
                    });
                })),
            )
            .when(!same, |this| this.child(self.model_field("Agent", "Does the tasks.", &setup.agent, |setup| &mut setup.agent, cx)))
            .child(self.helpers(setup, cx))
            .child(self.at_once(setup, cx));
        div().flex().when(small, |this| this.flex_col()).gap(px(if small { 19. } else { 34. })).px(px(24.)).pt(px(6.)).pb(px(20.)).child(left).child(right)
    }

    fn branches(&self, setup: &Setup, cx: &Context<Self>) -> Div {
        let git = setup.git.clone().unwrap_or_default();
        let committed = setup.committed();
        let current = git.branch.as_ref().map_or_else(|| "Current branch".to_owned(), |name| format!("Current branch ({name})"));
        let rows = [(BranchMode::Current, current), (BranchMode::Local, "New local branch".into()), (BranchMode::GitHub, "New branch on GitHub".into())].map(|(mode, label)| {
            let on = setup.branch == mode;
            let possible = mode == BranchMode::Current || (committed && (mode != BranchMode::GitHub || git.origin.is_some()));
            let row = pressable(SharedString::from(format!("branch-{mode}")), label.clone()).role(Role::RadioButton).flex().items_center().gap(px(8.)).min_h(px(24.)).text_color(c(if possible { SOFT } else { FAINT })).child(tick(on, true)).child(label);
            if possible {
                row.on_click(cx.listener(move |this, _, window, cx| {
                    let mode = mode.clone();
                    this.pick(cx, |setup| setup.branch = mode);
                    let Some(setup) = this.setup.as_ref().filter(|s| s.branch != BranchMode::Current) else { return };
                    if setup.branch_name.read(cx).value().is_empty() {
                        let (name, goal) = (setup.name.read(cx).value(), setup.goal.read(cx).value());
                        let from = if name.trim().is_empty() { goal.lines().next().unwrap_or_default().to_owned() } else { name.to_string() };
                        setup.branch_name.update(cx, |state, cx| state.set_value(suggested_branch(&from), window, cx));
                    }
                }))
            } else if committed && mode == BranchMode::GitHub {
                row.cursor_default().tooltip(tip("This repository has no origin on GitHub."))
            } else {
                row.cursor_default()
            }
        });
        field("Where the work goes").children(rows).when(setup.branch != BranchMode::Current, |this| this.child(div().mt(px(6.)).child(well(Input::new(&setup.branch_name).aria_label("Branch name"))))).child(hint(setup.branch_hint()))
    }

    fn helpers(&self, setup: &Setup, cx: &Context<Self>) -> Div {
        let chosen = setup.agents();
        let main = setup.main_agent().provider_id.clone();
        let rows = self.connected().into_iter().enumerate().map(|(at, agent)| {
            let first = agent.id == main;
            let own = chosen.iter().find(|a| a.provider_id == agent.id);
            let on = own.is_some();
            let fallback = AgentChoice { provider_id: agent.id.clone(), model: agent.model.clone(), reasoning_effort: agent.reasoning_effort.clone(), ..Default::default() };
            let model = model_name(own.unwrap_or(&fallback));
            let name = short_label(&agent.id).to_owned();
            // Levels are only for an agent that is on the team, and not every model has them.
            let effort = own.filter(|_| at < TEAM_EFFORT.len()).and_then(|own| {
                let id = own.provider_id.clone();
                self.effort_menu(TEAM_EFFORT[at], &name, own, move |setup| setup.member(&id), cx)
            });
            let whole = || div().flex().items_center().gap(px(8.)).pr(px(8.)).when(at > 0, |this| this.border_t_1().border_color(c(EDGE)));
            let row = pressable(SharedString::from(format!("allow-{}", agent.id)), format!("Allow {name}"))
                .role(Role::Switch)
                .flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap(px(8.))
                .min_h(px(36.))
                .pl(px(8.))
                .child(mark(&agent.id, 17.0).when(!on, |this| this.opacity(0.45)))
                .child(div().flex_none().child(name))
                .child(div().flex_1().min_w_0().flex().justify_end().text_size(SMALL).text_color(c(MUTED)).child(div().truncate().child(if first { format!("Main agent, {model}") } else { model })));
            let level = effort.map(|menu| div().flex_none().w(px(TEAM_LEVEL)).child(menu));
            if first {
                return whole().child(row.cursor_default()).children(level).child(switch(on, first));
            }
            // The menu stands between the name and the switch, and both of those do the same.
            let flip = move |this: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| {
                let choice = fallback.clone();
                this.pick(cx, |setup| if on { setup.helpers.retain(|h| h.provider_id != choice.provider_id) } else { setup.helpers.push(choice) });
            };
            let knob = div().id(SharedString::from(format!("knob-{}", agent.id))).flex_none().cursor_pointer().on_click(cx.listener(flip.clone())).child(switch(on, first));
            whole().child(row.on_click(cx.listener(flip))).children(level).child(knob)
        });
        field("Agents that can take tasks").child(div().border_1().border_color(c(EDGE)).rounded(R_PART).children(rows)).child(hint("The orchestrator picks an agent for each task. The others use the model set for them in Settings."))
    }

    fn at_once(&self, setup: &Setup, cx: &Context<Self>) -> Div {
        // Numbers above one need a copy of the project for each agent. One that was chosen before is still there.
        let count = setup.parallel;
        let most = if setup.together() { MAX_PARALLEL } else { count.max(1) };
        let words = |n: u32| match n {
            DECIDES => "The orchestrator decides".to_owned(),
            1 => "One at a time".to_owned(),
            n => format!("{n} at once"),
        };
        let trigger = select("setup-parallel", format!("Agents at once, {}", words(count))).child(div().flex_1().child(words(count))).child(icon(glyph::CHEVRON_DOWN, 14.0, FAINT));
        let choice = self
            .menu(Menu::Setup("parallel"), Anchor::TopLeft, trigger, move |_, _, cx| {
                sheet(292.).children((DECIDES..=most).map(|n| Item::new(("at-once", n as usize), words(n)).chosen(n == count).on(cx, move |this, _, cx| this.pick(cx, |setup| setup.parallel = n)))).into_any_element()
            }, cx)
            .trigger_style(StyleRefinement::default().w_full());
        let ready = setup.ready_button(cx).map(|label| {
            let key = small("ready-folder", label, false).when(setup.readying, |this| this.child(spinner(13.0, self.beat))).child(if setup.readying { "Working…" } else { label });
            div().flex().mt(px(8.)).child(key.on_click(cx.listener(|this, _, window, cx| this.ready_folder(None, window, cx))))
        });
        field("Agents at once").child(choice).child(hint(setup.at_once_hint(cx))).children(ready)
    }

    /// How hard an agent thinks, or nothing when its model has no levels.
    fn effort_menu(&self, id: &'static str, label: &str, value: &AgentChoice, place: impl Fn(&mut Setup) -> Option<&mut AgentChoice> + Clone + 'static, cx: &Context<Self>) -> Option<AnyElement> {
        let team = self.team.clone().unwrap_or_default();
        let agy = has_agy(&team);
        let mode = team.providers.get(&value.provider_id).map(|agent| agent.mode.clone()).unwrap_or_default();
        let levels = effort_levels(&value.provider_id, &mode, &value.model, agy);
        let effort = effective_effort(&value.provider_id, &mode, &value.model, &value.reasoning_effort, agy);
        let small = TEAM_EFFORT.contains(&id);
        let trigger = select(id, format!("{label}, {}", effort_words(&effort))).when(small, |this| this.h(px(26.)).min_h(px(26.)).text_size(SMALL)).child(div().flex_1().min_w_0().truncate().child(effort_words(&effort))).child(icon(glyph::CHEVRON_DOWN, 14.0, FAINT));
        (levels.len() > 1).then(|| {
            self.menu(Menu::Setup(id), Anchor::TopRight, trigger, move |_, _, cx| {
                sheet(200.)
                    .children(levels.iter().enumerate().map(|(at, level)| {
                        let (chosen, place) = (level.clone(), place.clone());
                        Item::new((id, at), effort_words(level)).chosen(*level == effort).on(cx, move |this, _, cx| {
                            let level = chosen.clone();
                            this.pick(cx, |setup| if let Some(choice) = place(setup) { choice.reasoning_effort = level });
                        })
                    }))
                    .into_any_element()
            }, cx)
            .trigger_style(StyleRefinement::default().w_full())
            .into_any_element()
        })
    }

    fn model_field(&self, label: &'static str, about: &'static str, value: &AgentChoice, place: fn(&mut Setup) -> &mut AgentChoice, cx: &Context<Self>) -> Div {
        let team = self.team.clone().unwrap_or_default();
        let agy = has_agy(&team);
        let agent = team.providers.get(&value.provider_id).cloned().unwrap_or_default();
        let effort = effective_effort(&value.provider_id, &agent.mode, &value.model, &value.reasoning_effort, agy);
        let connected = self.connected().iter().any(|a| a.id == value.provider_id);
        let name = if connected { model_name(value) } else { format!("{} (not connected)", short_label(&value.provider_id)) };
        let (menu, effort_menu) = if label == "Agent" { ("agent", "agent-effort") } else { ("orchestrator", "orchestrator-effort") };
        let trigger = select(menu, format!("{label}, {name}")).child(mark(&value.provider_id, 16.0)).child(div().flex_1().min_w_0().truncate().child(name)).child(icon(glyph::CHEVRON_DOWN, 14.0, FAINT));
        let current = value.clone();
        let model = self.menu(Menu::Setup(menu), Anchor::TopLeft, trigger, move |this, _, cx| {
            let Some(team) = this.team.clone() else { return div().into_any_element() };
            let mut list = sheet(340.);
            for agent in this.connected() {
                list = list.child(title(format!("{} · {}", short_label(&agent.id), agent.mode.as_str().to_uppercase())));
                for model in offered_models(&team, agent, (current.provider_id == agent.id).then_some(&*current.model)) {
                    let on = agent.id == current.provider_id && model == current.model;
                    let (id, chosen) = (agent.id.clone(), model.clone());
                    let words = if model == "default" { "Default model".to_owned() } else { model.clone() };
                    list = list.child(Item::new(SharedString::from(format!("model-{id}-{model}")), words).icon(mark(&id, 16.0)).chosen(on).on(cx, move |this, _, cx| {
                        let (id, model) = (id.clone(), chosen.clone());
                        this.pick(cx, |setup| {
                            let choice = place(setup);
                            (choice.provider_id, choice.model) = (id, model);
                        });
                    }));
                }
            }
            list.into_any_element()
        }, cx)
        .trigger_style(StyleRefinement::default().w_full());
        let effort = self.effort_menu(effort_menu, label, value, move |setup| Some(place(setup)), cx).unwrap_or_else(|| {
            select(effort_menu, format!("{label}, {}", effort_words(&effort)))
                .child(div().flex_1().min_w_0().truncate().child(effort_words(&effort)))
                .child(icon(glyph::CHEVRON_DOWN, 14.0, FAINT))
                .opacity(0.45)
                .cursor_default()
                .tooltip(tip(format!("{} has no effort setting here.", short_label(&value.provider_id))))
                .into_any_element()
        });
        field(label).child(div().flex().gap(px(8.)).child(div().flex_1().min_w_0().child(model)).child(div().w(px(140.)).flex_none().child(effort))).child(hint(about))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::prelude::v1::test;

    #[test]
    fn notices_every_change_in_the_form() {
        let fields = |minutes: &str| BTreeMap::from([("minutes".to_owned(), minutes.to_owned())]);
        let before = (StreamDraft { saved_at: 5.0, choosing: true, fields: fields("ten"), same: Some(true), ..Default::default() }, true);
        let with = |change: fn(&mut StreamDraft)| { let mut draft = before.0.clone(); change(&mut draft); (draft, true) };
        assert!(!differs(&before, &before, false) && !differs(&before, &with(|d| d.choosing = false), true));
        // Also a number that isn't one yet, and the switch for the model.
        assert!(differs(&before, &(StreamDraft { fields: fields("eleven"), ..before.0.clone() }, true), false));
        assert!(differs(&before, &with(|d| d.same = Some(false)), false) && differs(&before, &with(|d| d.measures = true), false) && differs(&before, &(before.0.clone(), false), false));
        // The kind of work counts in a draft that is saved already.
        let kind = with(|d| d.template = WorkstreamTemplate::Quality);
        assert!(!differs(&before, &kind, false) && differs(&before, &kind, true));
    }

    #[test]
    fn a_draft_does_not_undo_what_changed_in_its_room() {
        let given = |name: &str, run: &str, read_only| Given { name: name.into(), folder: Some("C:/shop".into()), read_only, fields: BTreeMap::from([("run".to_owned(), run.to_owned())]), ..Default::default() };
        let was = given("Room 2", "npm test", false);
        let draft = StreamDraft { name: was.name.clone(), goal: "Export".into(), folder: was.folder.clone(), fields: BTreeMap::from([("run".to_owned(), "npm test".to_owned()), ("minutes".to_owned(), "30".to_owned())]), given: Some(was.clone()), ..Default::default() };
        let now = Given { folder: Some("C:/shop2".into()), autonomy: Autonomy::Full, ..given("Orders", "cargo test", true) };
        let next = caught_up(draft.clone(), &now);
        assert_eq!((next.name.as_str(), next.goal.as_str(), next.folder.as_deref(), next.read_only, &next.autonomy), ("Orders", "Export", Some("C:/shop2"), true, &Autonomy::Full));
        assert_eq!((next.fields["run"].as_str(), next.fields["minutes"].as_str()), ("cargo test", "30"));
        // What was chosen for the workstream stays, also when it lifts a lock that was there already.
        let chosen = StreamDraft { name: "Export".into(), given: Some(Given { read_only: true, ..was }), ..draft.clone() };
        let next = caught_up(chosen, &now);
        assert_eq!((next.name.as_str(), next.read_only), ("Export", false));
        assert!(caught_up(StreamDraft { given: None, ..draft }, &now).read_only);
    }
}
