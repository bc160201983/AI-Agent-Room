//! New rooms and workstreams, and changes to a workstream's setup. The other half of `electron/services/secretStore.ts`.

use crate::catalog::empty_memory;
use crate::context::js_start;
use crate::model::*;
use crate::rules::usual_rules;
use crate::rooms::{Result, message, now_ms};
use crate::store::Store;
use crate::workstream::{DECIDES, setup_problem};
use std::collections::BTreeSet;
use std::sync::Arc;
use uuid::Uuid;

/// What the user chose for a new workstream.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorkstreamSetup {
    pub name: String,
    pub workspace_path: Option<String>,
    /// Agents may look at the project but not change it, until the user unlocks it.
    pub read_only: bool,
    pub template: WorkstreamTemplate,
    pub goal: String,
    pub orchestrator: AgentChoice,
    /// The first is the main agent.
    pub agents: Vec<AgentChoice>,
    /// How many work at once. With 0, which is the default, the orchestrator decides.
    pub parallel: u32,
    pub check: String,
    pub branch: Option<WorkstreamBranch>,
    pub autonomy: Autonomy,
    pub rules: Option<StreamRules>,
    pub task_mode: Option<TaskMode>,
}

/// Changes to a workstream. What is left out stays as it is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StreamPatch {
    pub goal: Option<String>,
    pub orchestrator: Option<AgentChoice>,
    pub autonomy: Option<Autonomy>,
    pub agents: Option<Vec<AgentChoice>>,
    pub parallel: Option<u32>,
    pub check: Option<String>,
    pub rules: Option<StreamRules>,
    /// The way agents work on every task, or none inside to let the orchestrator choose.
    pub task_mode: Option<Option<TaskMode>>,
    pub branch: Option<WorkstreamBranch>,
}

/// The agents a workstream may use, how many work at once and its check, cleaned up the same way when made or changed.
fn set_team(stream: &mut Workstream, agents: &[AgentChoice], parallel: u32, check: &str) -> Result<()> {
    let mut seen = BTreeSet::new();
    let agents: Vec<AgentChoice> = agents.iter().filter(|a| seen.insert(a.provider_id.clone())).cloned().collect();
    let check = check.trim();
    if let Some(problem) = setup_problem(Some(&agents), (parallel != DECIDES).then(|| parallel.into()), None, Some(check)) {
        return message(problem);
    }
    stream.agent = agents[0].clone();
    stream.agents = Some(agents);
    // Versions before the orchestrator could decide read this as one at a time.
    stream.parallel = Some(f64::from(parallel.max(1)).into());
    stream.fixed = (parallel != DECIDES).then_some(true);
    stream.check = (!check.is_empty()).then(|| check.to_owned());
    Ok(())
}

/// A new workstream from what the user chose, checked the same way whether it starts fresh or from a room.
fn stream_from(setup: &WorkstreamSetup) -> Result<Workstream> {
    let goal = setup.goal.trim();
    if goal.is_empty() {
        return message("Describe the goal first.");
    }
    if setup.workspace_path.as_deref().is_none_or(str::is_empty) {
        return message("Choose the folder to work in first.");
    }
    let mut stream = Workstream {
        template: setup.template.clone(),
        goal: goal.into(),
        orchestrator: setup.orchestrator.clone(),
        autonomy: if setup.autonomy.known() { setup.autonomy.clone() } else { Autonomy::Low },
        rules: setup.rules.clone(),
        task_mode: setup.task_mode.clone(),
        ..Default::default()
    };
    set_team(&mut stream, &setup.agents, setup.parallel, &setup.check)?;
    if let Some(branch) = setup.branch.as_ref().filter(|b| b.mode != BranchMode::Current) {
        if let Some(problem) = setup_problem(None, None, Some(branch), None) {
            return message(problem);
        }
        let name = branch.name.as_deref().unwrap_or_default().trim().to_owned();
        stream.branch = Some(WorkstreamBranch { mode: branch.mode.clone(), name: Some(name), ..Default::default() });
    }
    Ok(stream)
}

impl Store {
    fn new_room(&self) -> Room {
        let settings = self.settings();
        let now = now_ms().into();
        Room {
            id: Uuid::new_v4().to_string(),
            lead_provider: settings.default_lead,
            judge_provider: settings.default_judge,
            memory: empty_memory(),
            test_command: "npm test".into(),
            created_at: now,
            updated_at: now,
            ..Default::default()
        }
    }

    pub fn create_room(&self, name: &str, workspace_path: Option<String>, read_only_workspace: bool) -> Result<Arc<Room>> {
        let name = match name.trim() {
            "" => format!("Room {}", self.rooms.list(false)?.rooms.len() + 1),
            name => name.to_owned(),
        };
        self.rooms.create(Room { name, workspace_path, read_only_workspace, ..self.new_room() }).map(Arc::new)
    }

    /// Makes a room from a past conversation. Its project opens locked, and only when it is still there.
    pub fn import_room(&self, from: ImportSource, messages: Vec<RoomMessage>) -> Result<Arc<Room>> {
        let folder = from.folder.clone().filter(|folder| std::path::Path::new(folder).is_dir());
        let name = format!("Imported: {}", js_start(&from.title, 60));
        let from = ImportSource { message_count: (messages.len() as f64).into(), ..from };
        self.rooms.create(Room { name, workspace_path: folder, read_only_workspace: true, messages, imported_from: Some(from), ..self.new_room() }).map(Arc::new)
    }

    pub fn create_workstream(&self, setup: &WorkstreamSetup) -> Result<Arc<Room>> {
        let stream = stream_from(setup)?;
        let mut room = self.new_room();
        room.name = match setup.name.trim() {
            "" => js_start(stream.goal.lines().next().unwrap_or_default(), 60).to_owned(),
            name => name.to_owned(),
        };
        room.workspace_path.clone_from(&setup.workspace_path);
        room.read_only_workspace = setup.read_only;
        room.lead_provider = setup.orchestrator.provider_id.clone();
        room.memory.goal = js_start(&stream.goal, 2000).into();
        room.workstream = Some(stream);
        self.rooms.create(room).map(Arc::new)
    }

    /// Turns a room into a workstream. Its conversation, changes and memory stay, and the orchestrator reads them as background.
    pub fn to_workstream(&self, id: &str, setup: &WorkstreamSetup) -> Result<Arc<Room>> {
        let mut stream = stream_from(setup)?;
        let (room, ()) = self.change(id, |room| {
            if room.workstream.is_some() {
                return message("This is already a workstream.");
            }
            stream.since = (!room.messages.is_empty()).then(|| now_ms().into());
            // A workstream's autonomy decides about commands from now on.
            room.auto_commands = None;
            // What its orchestrator had planned before goes along.
            if let Some(old) = room.put_away.take() {
                (stream.tasks, stream.benchmarks) = (old.tasks, old.benchmarks);
            }
            if !setup.name.trim().is_empty() {
                room.name = setup.name.trim().into();
            }
            room.workspace_path.clone_from(&setup.workspace_path);
            room.read_only_workspace = setup.read_only;
            room.lead_provider = setup.orchestrator.provider_id.clone();
            room.memory.goal = js_start(&stream.goal, 2000).into();
            room.workstream = Some(stream);
            Ok(())
        })?;
        Ok(room)
    }

    /// Changes a workstream's goal, agents or autonomy. A run in progress follows from its next step.
    pub fn patch_stream(&self, id: &str, patch: StreamPatch) -> Result<Arc<Room>> {
        let (room, ()) = self.change(id, |room| {
            let Some(stream) = &mut room.workstream else { return message("This workstream no longer exists.") };
            if let Some(goal) = patch.goal {
                if goal.trim().is_empty() {
                    return message("Describe the goal first.");
                }
                // Agents read the goal from shared memory too, so both must say the same thing.
                room.memory.goal = js_start(&goal, 2000).into();
                stream.goal = goal;
            }
            if let Some(orchestrator) = patch.orchestrator {
                stream.orchestrator = orchestrator;
            }
            if let Some(rules) = patch.rules {
                stream.rules = Some(rules);
            }
            if let Some(mode) = patch.task_mode {
                stream.task_mode = mode;
            }
            if let Some(branch) = patch.branch {
                let same = stream.branch.as_ref().is_some_and(|b| b.mode == branch.mode && b.name == branch.name);
                if !same {
                    if let Some(problem) = setup_problem(None, None, Some(&branch), None) {
                        return message(problem);
                    }
                    // The branch it works on already can go to GitHub, or stay here from now on.
                    let made = stream.branch.take().filter(|b| b.name == branch.name).unwrap_or_default();
                    stream.branch = (branch.mode != BranchMode::Current).then(|| WorkstreamBranch { created: made.created, base: made.base, pushed: made.pushed, ..branch });
                }
            }
            if let Some(autonomy) = patch.autonomy.filter(Autonomy::known) {
                stream.autonomy = autonomy;
            }
            if patch.agents.is_some() || patch.parallel.is_some() || patch.check.is_some() {
                let agents = patch.agents.unwrap_or_else(|| crate::workstream::stream_agents(stream).into_iter().cloned().collect());
                let parallel = patch.parallel.unwrap_or_else(|| crate::workstream::stream_at_once(stream));
                let check = patch.check.unwrap_or_else(|| stream.check.clone().unwrap_or_default());
                set_team(stream, &agents, parallel, &check)?;
            }
            Ok(())
        })?;
        Ok(room)
    }

    /// Switches a room's orchestrator on or off. The conversation stays, and so do the tasks, the evidence and the setup.
    /// `team` is who works when it is switched on for the first time, the room's lead first.
    pub fn orchestrate(&self, id: &str, on: bool, team: &[AgentChoice]) -> Result<Arc<Room>> {
        let (room, ()) = self.change(id, |room| {
            if room.is_workstream() {
                return message("A workstream always has its orchestrator. Use an ordinary room to switch it off.");
            }
            if on == room.workstream.is_some() {
                return Ok(());
            }
            if !on {
                room.put_away = room.workstream.take();
                return Ok(());
            }
            if room.put_away.is_some() {
                room.workstream = room.put_away.take();
                // Without it, the room's agents worked in the folder itself, and what they left there isn't committed.
                room.workstream.iter_mut().for_each(|stream| stream.apart = None);
                return Ok(());
            }
            let Some(lead) = team.first() else { return message("Connect an agent first.") };
            room.workstream = Some(Workstream {
                orchestrator: lead.clone(),
                agent: lead.clone(),
                agents: Some(team.to_vec()),
                parallel: Some(1.0.into()),
                autonomy: if room.auto_commands == Some(true) { Autonomy::Full } else { Autonomy::Low },
                // With a single agent there is nobody else to review.
                rules: Some(StreamRules { review: team.len() > 1, ..usual_rules() }),
                in_room: Some(true),
                since: (!room.messages.is_empty()).then(|| now_ms().into()),
                ..Default::default()
            });
            Ok(())
        })?;
        Ok(room)
    }

    /// A clean room that keeps the invariants, latest decisions and notes of another.
    pub fn fresh_sprint(&self, source_id: &str, title: &str) -> Result<Arc<Room>> {
        let Some(source) = self.room(source_id)? else { return message("Room no longer exists") };
        crate::catalog::pattern!(SPRINT, r"(?i)\s*·\s*Sprint\s+[0-9]+$");
        let base = SPRINT.replace(&source.name, "").into_owned();
        let number = self.rooms.list(false)?.rooms.iter().filter(|r| r.name.starts_with(&base)).count() + 1;
        let mut room = self.new_room();
        room.name = if title.trim().is_empty() { format!("{base} · Sprint {number}") } else { title.trim().into() };
        let old = &source.memory;
        room.memory.invariants.clone_from(&old.invariants);
        room.memory.decisions = old.decisions[old.decisions.len().saturating_sub(6)..].to_vec();
        room.memory.notes.clone_from(&old.notes);
        self.rooms.create(like(room, &source)).map(Arc::new)
    }

    /// Copies a room up to one reply, so it can go another way. Both rooms keep using the same folder.
    pub fn fork(&self, id: &str, message_id: &str) -> Result<Arc<Room>> {
        let Some(source) = self.room(id)? else { return message("Room no longer exists") };
        if source.workstream.is_some() {
            return message("Workstreams can’t be forked. Start a new workstream instead.");
        }
        let Some(at) = source.messages.iter().position(|m| m.id == message_id) else { return message("That message is no longer in the room.") };
        let base = source.forked_from.as_ref().map_or(&source.name, |from| &from.name).clone();
        let taken: BTreeSet<String> = self.rooms.list(false)?.rooms.into_iter().map(|r| r.name).collect();
        let name = std::iter::once(format!("Fork of {base}")).chain((2..).map(|n| format!("Fork {n} of {base}"))).find(|name| !taken.contains(name));
        let mut room = self.new_room();
        room.name = name.unwrap_or_default();
        room.messages = source.messages[..=at].to_vec();
        room.memory = source.memory.clone();
        room.compacted_before_message_id = source.compacted_before_message_id.clone().filter(|id| room.messages.iter().any(|m| m.id == *id));
        let message_count = (room.messages.len() as f64).into();
        room.forked_from = Some(ForkSource { room_id: source.id.clone(), name: base, message_id: message_id.into(), message_count, ..Default::default() });
        self.rooms.create(like(room, &source)).map(Arc::new)
    }
}

/// The same folder, mode and agents as another room.
fn like(room: Room, source: &Room) -> Room {
    Room {
        workspace_path: source.workspace_path.clone(),
        read_only_workspace: source.read_only_workspace,
        mode: source.mode.clone(),
        lead_provider: source.lead_provider.clone(),
        judge_provider: source.judge_provider.clone(),
        test_command: source.test_command.clone(),
        ..room
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rooms::{Access, StoreError};

    fn choice(id: ProviderId) -> AgentChoice {
        AgentChoice { provider_id: id, model: "default".into(), ..Default::default() }
    }

    fn setup() -> WorkstreamSetup {
        WorkstreamSetup { goal: " Fix the cart\nand more ".into(), workspace_path: Some("C:\\p".into()), orchestrator: choice(ProviderId::Gemini),
            agents: vec![choice(ProviderId::Claude), choice(ProviderId::Claude), choice(ProviderId::ChatGpt)], parallel: 2, check: " npm test ".into(), ..Default::default() }
    }

    #[test]
    fn makes_and_changes_a_workstream() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), Access::ReadWrite);
        for (broken, problem) in [
            (WorkstreamSetup { goal: " ".into(), ..setup() }, "Describe the goal first."),
            (WorkstreamSetup { workspace_path: None, ..setup() }, "Choose the folder to work in first."),
            (WorkstreamSetup { agents: vec![], ..setup() }, "Allow at least one agent to take tasks."),
            (WorkstreamSetup { parallel: 9, ..setup() }, "Choose from 1 to 4 agents at once."),
            (WorkstreamSetup { branch: Some(WorkstreamBranch { mode: BranchMode::Local, name: Some("a b".into()), ..Default::default() }), ..setup() },
                "Branch names can’t have spaces or ~ ^ : ? * [ \\, start with - or ., or end with / or .lock."),
        ] {
            assert_eq!(store.create_workstream(&broken).unwrap_err().to_string(), problem);
        }
        let room = store.create_workstream(&setup()).unwrap();
        let stream = room.workstream.as_ref().unwrap();
        assert_eq!((room.name.as_str(), room.memory.goal.as_str(), &room.lead_provider), ("Fix the cart", "Fix the cart\nand more", &ProviderId::Gemini));
        assert_eq!((stream.agents.as_ref().unwrap().len(), stream.check.as_deref(), &stream.agent.provider_id), (2, Some("npm test"), &ProviderId::Claude));

        let patch = StreamPatch { goal: Some("New goal".into()), agents: Some(vec![choice(ProviderId::ChatGpt)]), check: Some(String::new()), autonomy: Some("odd".into()), ..Default::default() };
        let room = store.patch_stream(&room.id, patch).unwrap();
        let stream = room.workstream.as_ref().unwrap();
        assert_eq!((room.memory.goal.as_str(), &stream.agent.provider_id, stream.check.as_deref(), &stream.autonomy, stream.parallel), ("New goal", &ProviderId::ChatGpt, None, &Autonomy::Low, Some(2.0.into())));
        assert!(store.patch_stream(&room.id, StreamPatch { agents: Some(vec![]), ..Default::default() }).is_err());
        assert!(store.fork(&room.id, "x").is_err());
    }

    #[test]
    fn the_orchestrator_decides_unless_a_number_was_chosen() {
        use crate::workstream::{MAX_PARALLEL, stream_at_once, stream_parallel};
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), Access::ReadWrite);
        let room = store.create_workstream(&WorkstreamSetup { parallel: DECIDES, ..setup() }).unwrap();
        let stream = room.workstream.as_ref().unwrap();
        // An older version of the app reads one at a time.
        assert_eq!((stream.parallel, stream.fixed, stream_at_once(stream)), (Some(1.0.into()), None, DECIDES));
        assert_eq!((stream_parallel(stream, true), stream_parallel(stream, false)), (MAX_PARALLEL, 1));
        for (chosen, at_most) in [(1, 1), (3, 3), (DECIDES, MAX_PARALLEL)] {
            store.patch_stream(&room.id, StreamPatch { parallel: Some(chosen), ..Default::default() }).unwrap();
            // Another change leaves the choice alone.
            let room = store.patch_stream(&room.id, StreamPatch { check: Some("x".into()), ..Default::default() }).unwrap();
            let stream = room.workstream.as_ref().unwrap();
            assert_eq!((stream_at_once(stream), stream_parallel(stream, true)), (chosen, at_most));
        }
        // Workstreams from before: nobody chose the 1, and a higher number was chosen.
        for (saved, choice) in [(None, DECIDES), (Some(1.0), DECIDES), (Some(2.0), 2), (Some(9.0), MAX_PARALLEL)] {
            assert_eq!(stream_at_once(&Workstream { parallel: saved.map(Into::into), ..Default::default() }), choice);
        }
    }

    #[test]
    fn the_branch_it_works_on_can_go_to_github_later() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), Access::ReadWrite);
        let branch = |mode: BranchMode, name: &str| Some(WorkstreamBranch { mode, name: Some(name.into()), ..Default::default() });
        let room = store.create_workstream(&WorkstreamSetup { branch: branch(BranchMode::Local, "agents/shop"), ..setup() }).unwrap();
        store
            .change(&room.id, |room| {
                let made = room.workstream.as_mut().unwrap().branch.as_mut().unwrap();
                (made.created, made.base) = (Some(true), Some("main".into()));
                Ok::<_, StoreError>(())
            })
            .unwrap();
        let change = |branch| {
            let room = store.patch_stream(&room.id, StreamPatch { branch, ..Default::default() }).unwrap();
            room.workstream.as_ref().unwrap().branch.clone().map(|b| (b.mode, b.created, b.base))
        };
        assert_eq!(change(branch(BranchMode::GitHub, "agents/shop")), Some((BranchMode::GitHub, Some(true), Some("main".into()))));
        // Another name is another branch, which isn't made yet.
        assert_eq!(change(branch(BranchMode::GitHub, "agents/cart")), Some((BranchMode::GitHub, None, None)));
    }

    #[test]
    fn a_workstream_can_start_read_only() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), Access::ReadWrite);
        assert!(!store.create_workstream(&setup()).unwrap().read_only_workspace);
        assert!(store.create_workstream(&WorkstreamSetup { read_only: true, ..setup() }).unwrap().read_only_workspace);
        // The form shows a room's lock, so what was chosen there counts.
        for (before, chosen) in [(false, true), (true, false), (true, true)] {
            let room = store.create_room("Cart", Some("C:\\p".into()), before).unwrap();
            let room = store.to_workstream(&room.id, &WorkstreamSetup { read_only: chosen, ..setup() }).unwrap();
            assert_eq!(room.read_only_workspace, chosen);
        }
    }

    #[test]
    fn switches_a_rooms_orchestrator_on_and_off() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), Access::ReadWrite);
        let room = store.create_room("Cart", None, false).unwrap();
        store.change(&room.id, |r| { r.messages.push(RoomMessage { id: "m".into(), ..Default::default() }); Ok::<_, StoreError>(()) }).unwrap();
        assert!(store.orchestrate(&room.id, true, &[]).is_err());
        let team = [choice(ProviderId::Claude), choice(ProviderId::Gemini)];
        let on = store.orchestrate(&room.id, true, &team).unwrap();
        let stream = on.workstream.as_ref().unwrap();
        assert!(!on.is_workstream() && stream.rules.as_ref().unwrap().review && stream.since.is_some() && stream.task_mode.is_none());
        store.change(&room.id, |r| { let stream = r.workstream.as_mut().unwrap(); stream.apart = Some(true); stream.tasks.push(WorkstreamTask { id: "t".into(), proof: Some(vec![Proof::default()]), ..Default::default() }); Ok::<_, StoreError>(()) }).unwrap();
        store.patch_stream(&room.id, StreamPatch { task_mode: Some(Some(TaskMode::Pipeline)), rules: Some(StreamRules::default()), ..Default::default() }).unwrap();
        let off = store.orchestrate(&room.id, false, &[]).unwrap();
        assert!(off.workstream.is_none() && off.board().unwrap().tasks.len() == 1 && off.messages.len() == 1);
        // Read again from disk, as after a restart, and switched on again: everything is still there.
        let again = Store::open(dir.path(), Access::ReadWrite).orchestrate(&room.id, true, &[choice(ProviderId::ChatGpt)]).unwrap_or_else(|e| panic!("{e}"));
        let stream = again.workstream.as_ref().unwrap();
        assert_eq!((stream.tasks[0].proof.as_ref().unwrap().len(), &stream.orchestrator.provider_id, &stream.task_mode, again.put_away.is_none()), (1, &ProviderId::Claude, &Some(TaskMode::Pipeline), true));
        // Meanwhile the agents worked in the folder itself, so what isn't committed there may be theirs.
        assert_eq!(stream.apart, None);
        for (folder, apart) in [("C:/shop", None), ("C:/shop", Some(true)), ("C:/other", None)] {
            store.change(&room.id, |r| { r.move_to(folder.into()); let now = r.workstream.as_mut().unwrap(); assert_eq!(now.apart, apart); now.apart = Some(true); Ok::<_, StoreError>(()) }).unwrap();
        }
        // One agent can't review its own work. A real workstream has no such switch.
        let single = store.create_room("One", None, false).unwrap();
        assert!(!store.orchestrate(&single.id, true, &team[..1]).unwrap().workstream.as_ref().unwrap().rules.as_ref().unwrap().review);
        let own = store.create_workstream(&setup()).unwrap();
        assert!(store.orchestrate(&own.id, false, &[]).is_err() && own.is_workstream());
    }

    #[test]
    fn turns_forks_and_renews_rooms() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path(), Access::ReadWrite);
        let room = store.create_room("", Some("C:\\p".into()), true).unwrap();
        assert_eq!(room.name, "Room 1");
        let (room, ()) = store.change(&room.id, |r| {
            r.name = "Cart".into();
            r.messages = ["a", "b", "c"].map(|id| RoomMessage { id: id.into(), ..Default::default() }).into();
            r.memory.decisions = (0..9).map(|n| n.to_string()).collect();
            r.compacted_before_message_id = Some("c".into());
            r.auto_commands = Some(true);
            Ok::<_, StoreError>(())
        }).unwrap();
        let fork = store.fork(&room.id, "b").unwrap();
        assert_eq!((fork.name.as_str(), fork.messages.len(), fork.compacted_before_message_id.as_deref(), fork.read_only_workspace), ("Fork of Cart", 2, None, true));
        assert_eq!(store.fork(&fork.id, "a").unwrap().name, "Fork 2 of Cart");
        let sprint = store.fresh_sprint(&room.id, "").unwrap();
        assert_eq!((sprint.name.as_str(), sprint.messages.len(), sprint.memory.decisions.len()), ("Cart · Sprint 2", 0, 6));
        let stream = store.to_workstream(&room.id, &setup()).unwrap();
        assert!(stream.workstream.as_ref().unwrap().since.is_some() && stream.auto_commands.is_none() && stream.messages.len() == 3 && stream.name == "Cart");
        assert!(store.to_workstream(&room.id, &setup()).is_err());
    }
}
