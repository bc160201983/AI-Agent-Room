//! Commands the user runs in a room themselves. Mirrors `terminal:run` in `electron/registerIpc.ts` and
//! `handleTerminalFailure` in `orchestratorEngine.ts`.

use crate::engine::Engine;
use crate::events::Event;
use crate::lead::backup;
use crate::run::locked;
use crate::terminal::run_command;
use crate::trouble::{Outcome, fail};
use agent_room_agents::Cancel;
use agent_room_core::context::{js_end, js_start};
use agent_room_core::model::*;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;
use uuid::Uuid;

const LIMIT: Duration = Duration::from_secs(900);

impl Engine {
    /// Runs a command in the room's project. Its output comes as events, and the last one is `TerminalDone`.
    pub fn run_terminal(self: &Arc<Self>, room_id: &str, command: &str) -> Outcome<JoinHandle<()>> {
        let room = self.room(room_id)?;
        let command = command.trim().to_owned();
        let Some(folder) = room.workspace_path.clone().filter(|_| !room.read_only_workspace && !command.is_empty()) else { return fail("A writable workspace is required.") };
        let cancel = Cancel::new();
        {
            let mut jobs = locked(&self.jobs);
            if jobs.contains_key(room_id) {
                return fail("There is already a job running in this room.");
            }
            jobs.insert(room_id.into(), cancel.clone());
        }
        let (engine, id) = (self.clone(), room_id.to_owned());
        let started = std::thread::Builder::new().name("terminal".into()).spawn(move || {
            let run_id = Uuid::new_v4().to_string();
            let ran = run_command(&command, &folder, LIMIT, &cancel, &|pipe, text| engine.emit(&id, Event::Terminal { run_id: run_id.clone(), pipe, text }));
            locked(&engine.jobs).remove(&id);
            let mut ran = ran.unwrap_or_default();
            // Stopped before it began, so nothing ran.
            ran.killed |= cancel.is_set();
            (ran.run_id, ran.command) = (run_id, command.clone());
            engine.emit(&id, Event::TerminalDone(Arc::new(ran.clone())));
            if ran.exit_code == Some(0) || !ran.killed {
                engine.count_terminal(&id, &command, ran.exit_code == Some(0), &ran.all());
            }
        });
        started.map_err(|error| {
            locked(&self.jobs).remove(room_id);
            error.into()
        })
    }

    pub fn stop_terminal(&self, room_id: &str) -> bool {
        locked(&self.jobs).get(room_id).inspect(|job| job.cancel()).is_some()
    }

    pub fn in_terminal(&self, room_id: &str) -> bool {
        locked(&self.jobs).contains_key(room_id)
    }

    /// Calls in the team when the same command keeps failing, unless the settings say not to.
    fn count_terminal(self: &Arc<Self>, room_id: &str, command: &str, passed: bool, output: &str) {
        let failures = self.count_failures(&format!("{room_id}:manual:{command}"), passed);
        let settings = self.settings();
        if passed || failures < *settings.stuck_failure_threshold as usize || !settings.auto_escalate_terminal || self.is_running(room_id) {
            return;
        }
        let Ok(room) = self.room(room_id) else { return };
        let Some(helper) = backup(&settings, &room.lead_provider, &[AgentRole::Debugger, AgentRole::Architect]) else { return };
        let last: Vec<&str> = output.lines().rev().take(2).collect();
        let last = last.into_iter().rev().collect::<Vec<_>>().join(" ");
        let (command, evidence, lead) = (command.to_owned(), js_end(output, 3000).to_owned(), room.lead_provider.clone());
        let dead_end = format!("Terminal \"{command}\" failed {failures}x: {}", js_start(&last, 140));
        self.start(room_id, helper.clone(), move |run| {
            run.add_dead_end(&dead_end)?;
            let message = run.begin_message(&settings, &helper)?;
            let problem = format!("Fix failing terminal command: `{command}`");
            let reason = format!("Terminal command \"{command}\" failed {failures} consecutive times");
            run.call_the_team(&message, &lead, &problem, &reason, &[format!("Ran `{command}` {failures} times and failed")], &evidence, &settings, true)
        });
    }
}
