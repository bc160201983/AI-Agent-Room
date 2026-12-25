//! Several agents answer the same question, and a judge combines what they said: Council and War Room.
//! Mirrors `electron/orchestrator/collaboration.ts`.

use crate::attachments::images_for;
use crate::costs::round6;
use crate::edits::{is_change_tool, prepare};
use crate::events::Event;
use crate::inspect::inspect;
use crate::lead::Place;
use crate::reviews::{put_change, shared};
use crate::router::{Prompt, Route, Seen, enabled, ordered_team};
use crate::run::{Evidence, Live, Run, WorkLog, locked};
use crate::tools::TOOLS;
use crate::trouble::{Outcome, Trouble, fail};
use agent_room_agents::{Tool, ToolCall, Turn, is_file_tool};
use agent_room_core::changes::change_label;
use agent_room_core::context::{js_start, memory_for_prompt};
use agent_room_core::ledger::Purpose;
use agent_room_core::model::*;
use agent_room_core::rooms::now_ms;
use agent_room_core::work::Phase;
use std::collections::HashSet;
use std::time::Instant;
use uuid::Uuid;

/// Every teammate works at the same time, so each one gets a shorter turn than a lead agent.
fn team_steps(settings: &AppSettings) -> usize {
    (*settings.max_tool_steps as usize).clamp(1, 6)
}

pub fn pending(config: &ProviderConfig) -> CouncilEntry {
    CouncilEntry { provider_id: config.id.clone(), model: config.model.clone(), mode: config.mode.clone(), ..Default::default() }
}

fn entries(message: &mut RoomMessage) -> &mut Vec<CouncilEntry> {
    match &mut message.war_room {
        Some(war) => &mut war.entries,
        // Callers check that it is a team message first.
        None => &mut message.council.get_or_insert_default().entries,
    }
}

/// What the team was asked.
fn request_of(room: &Room, message: &RoomMessage) -> String {
    let own = message.war_room.as_ref().and_then(|w| w.request.clone()).or_else(|| message.council.as_ref().and_then(|c| c.request.clone()));
    let before = room.messages.iter().take_while(|m| m.id != message.id).filter(|m| m.role == MessageRole::User).last();
    let filled = |text: Option<String>| text.filter(|t| !t.is_empty());
    filled(own)
        .or_else(|| filled(before.map(|m| m.content.clone())))
        .or_else(|| filled(Some(room.memory.goal.clone())))
        .or_else(|| filled(message.war_room.as_ref().map(|w| w.trigger_reason.clone())))
        .unwrap_or_else(|| "Review this task".into())
}

fn folder_of(message: &RoomMessage) -> Option<Option<String>> {
    message.war_room.as_ref().map(|w| w.workspace_path.clone()).or_else(|| message.council.as_ref().map(|c| c.workspace_path.clone())).flatten()
}

impl Run {
    fn waiting_for(&self, message: &Live, agent: &ProviderId) -> Outcome<Vec<DiffProposal>> {
        let ids = entries(&mut locked(message)).iter().find(|e| e.provider_id == *agent).and_then(|e| e.diff_proposal_ids.clone()).unwrap_or_default();
        Ok(self.room()?.diff_proposals.iter().filter(|p| p.status == ProposalStatus::Pending && ids.contains(&p.id)).cloned().collect())
    }

    /// Council agents may suggest changes. Only the user's Apply can write these to disk.
    fn suggest(&self, place: &Place, message: &Live, agent: &ProviderId, call: &ToolCall, log: &WorkLog) -> Outcome<String> {
        let path = call.arguments.get("path").and_then(|v| v.as_str()).unwrap_or_default();
        let step = log.start(agent, WorkKind::Edit, if path.is_empty() { "File" } else { path });
        let latest = self.room()?;
        let writable = latest.workspace_path.as_deref().filter(|_| !latest.read_only_workspace && latest.workspace_path == place.folder);
        let Some(root) = writable.filter(|_| locked(message).council.is_some()) else {
            step.end("Unavailable in this workspace", StepState::Skipped);
            return Ok("File proposals are unavailable. Explain the suggested changes in the answer.".into());
        };
        let (mut proposal, revised) = match prepare(root, call, agent, &self.room_id, "Council suggestion", &self.waiting_for(message, agent)?) {
            Ok(prepared) => prepared,
            Err(error) => {
                step.failed("Could not prepare change");
                return Ok(error.to_string());
            }
        };
        proposal.review_note = Some("Council suggestion. Review the comparison before applying.".into());
        let add = |list: &mut Option<Vec<String>>| {
            let list = list.get_or_insert_default();
            if !list.contains(&proposal.id) {
                list.push(proposal.id.clone());
            }
        };
        let message_id = {
            let mut message = locked(message);
            add(&mut message.diff_proposal_ids);
            if let Some(entry) = entries(&mut message).iter_mut().find(|e| e.provider_id == *agent) {
                add(&mut entry.diff_proposal_ids);
            }
            message.id.clone()
        };
        self.change(|room| {
            put_change(room, proposal.clone());
            if let Some(saved) = room.messages.iter_mut().find(|m| m.id == message_id) {
                add(&mut saved.diff_proposal_ids);
            }
        })?;
        let withdrawn = proposal.status == ProposalStatus::Withdrawn;
        step.end_with(if withdrawn { "Withdrawn" } else { "Pending review" }, StepState::Done, Evidence { proposal_id: Some(proposal.id.clone()), ..Default::default() });
        self.emit(if revised { Event::ChangeUpdated(shared(&proposal)) } else { Event::ChangeProposed(shared(&proposal)) });
        Ok(if withdrawn {
            format!("Your suggestion for {} was withdrawn, because it no longer changes the file.", proposal.file_path)
        } else {
            format!("{} pending proposal for {}. The file on disk is unchanged. Further edits build on your proposed version.", if revised { "Updated your" } else { "Created a" }, change_label(&proposal))
        })
    }

    /// One agent's turn. Its entry holds the answer afterwards.
    fn respond(&self, place: &Place, message: &Live, agent: &ProviderId, request: &str, settings: &AppSettings, log: &WorkLog) -> Outcome<()> {
        let room = self.room()?;
        let (message_id, war) = { let m = locked(message); (m.id.clone(), m.war_room.is_some()) };
        let writable = !war && !place.read_only;
        let tools: Vec<Tool> = if place.folder.is_none() { vec![] } else { TOOLS.iter().filter(|t| is_file_tool(&t.name) || (writable && is_change_tool(&t.name))).cloned().collect() };
        let most = if tools.is_empty() { 1 } else { team_steps(settings) };
        let system = if war {
            "You are a specialist debugger. Respect the attached evidence and constraints. Give the root cause, a minimal fix and verification steps.".to_owned()
        } else {
            [&self.system_prompt(&room, place, &settings.providers[agent], settings, crate::lead::Rules::None),
                "Respond independently to the Council. Use the available workspace tools when you need evidence. Cite files and lines.",
                "Only suggest a file edit when the user requests an implementation. A suggestion is pending manual approval.",
                "Do not run commands or edit the workspace directly. Finish with a concise answer."].join("\n")
        };
        let images = images_for(&self.engine.store, room.messages.iter().take_while(|m| m.id != message_id))?;
        let route = Route { single: true, message_id: Some(message_id), phase: Some(Phase::Answer), purpose: Purpose::Council, ..Default::default() };
        let seen = Seen { log: Some(log), plans: true, ..Default::default() };
        let mut turns = vec![Turn::user(request)];
        let mut known = HashSet::new();
        let mut used = 0;
        let once = self.once();
        for step in 1..=most {
            let last = step == most;
            let answer = self.call(agent, settings, &route, &seen, &|config| Prompt {
                sealed: None,
                carry: once.carry(config).filter(|_| most > 1),
                system: system.clone(),
                closing: if last { "Answer now using the evidence available. Do not request more tools.".into() } else { String::new() },
                messages: turns.clone(),
                images: images.clone(),
                tools: if last { vec![] } else { tools.clone() },
                closed_tools: tools.clone(),
                folder: place.folder.clone(),
                read_only: true,
            })?;
            self.check()?;
            let reply = answer.reply;
            let finished = last || reply.tool_calls.is_empty();
            {
                let mut message = locked(message);
                message.cost_usd = Some(round6(message.cost_usd.map_or(0.0, |n| *n) + answer.cost_usd).into());
                let Some(entry) = entries(&mut message).iter_mut().find(|e| e.provider_id == *agent) else { return Ok(()) };
                entry.model = answer.model;
                entry.tokens.input += (reply.input_tokens as f64).into();
                entry.tokens.output += (reply.output_tokens as f64).into();
                entry.cost_usd = round6(*entry.cost_usd + answer.cost_usd).into();
                if finished {
                    if reply.text.trim().is_empty() && entry.diff_proposal_ids.as_ref().is_none_or(Vec::is_empty) {
                        return fail("No answer returned. Try again.");
                    }
                    entry.content = if reply.text.is_empty() { "A proposed change is ready for review.".into() } else { reply.text };
                    return Ok(());
                }
            }
            turns.push(Turn::reply(&reply));
            for call in &reply.tool_calls {
                self.check()?;
                let key = call.name.clone() + &serde_json::to_string(&call.arguments).unwrap_or_default();
                let mut shown = None;
                let mut content = "This tool is unavailable in Council. Use the available evidence.".to_owned();
                if let Some(error) = &call.error {
                    content.clone_from(error);
                } else {
                    used += 1;
                    if used > most * 2 {
                        content = "Tool limit reached. Finish the answer.".into();
                    } else if is_file_tool(&call.name) {
                        content = inspect(self, place.folder.as_deref(), agent, call, Some(log), known.contains(&key).then_some(None), &self.waiting_for(message, agent)?, &mut shown)?;
                    } else if is_change_tool(&call.name) {
                        content = self.suggest(place, message, agent, call, log)?;
                        known.clear();
                    }
                }
                known.insert(key);
                turns.push(Turn { image: shown, ..Turn::result(call, content) });
            }
            self.update(message)?;
        }
        Ok(())
    }

    /// Asks everyone in the message at once, or one agent again, and then has the answers combined.
    pub(crate) fn collect(&self, message: &Live, settings: &AppSettings, retry: Option<&ProviderId>) -> Outcome<()> {
        let room = self.room()?;
        let place = Place::of(&room);
        let (request, agents, log) = {
            let mut m = locked(message);
            if !m.is_group() {
                return fail("No team responses for this message.");
            }
            if retry.is_some() && folder_of(&m).is_some_and(|folder| folder != room.workspace_path) {
                return fail("Reopen the original folder before retrying this response.");
            }
            let request = request_of(&room, &m);
            let mut undo: Option<Box<dyn FnOnce(&mut RoomMessage) + Send>> = None;
            if let Some(agent) = retry {
                let (synthesis, content) = (m.war_room.as_ref().map_or_else(|| m.council.as_ref().and_then(|c| c.synthesis.clone()), |w| w.synthesis.clone()), m.content.clone());
                let place = entries(&mut m).iter().position(|e| e.provider_id == *agent).filter(|_| enabled(settings, agent));
                let Some(place) = place else { return fail("Enable this agent before retrying.") };
                let previous = std::mem::replace(&mut entries(&mut m)[place], pending(&settings.providers[agent]));
                set_synthesis(&mut m, None);
                if m.war_room.is_some() {
                    m.content.clear();
                }
                // A cancelled retry hasn't replaced the evidence behind the old comparison.
                undo = Some(Box::new(move |saved| {
                    let Some(entry) = entries(saved).get_mut(place).filter(|e| e.status == EntryStatus::Pending) else { return };
                    *entry = if previous.status == EntryStatus::Done { previous } else { CouncilEntry { status: EntryStatus::Stopped, ..entry.clone() } };
                    set_synthesis(saved, synthesis);
                    saved.content = content;
                }));
            }
            let agents: Vec<ProviderId> = entries(&mut m).iter().map(|e| e.provider_id.clone()).filter(|id| retry.is_none_or(|r| r == id)).collect();
            drop(m);
            let on_stop = undo.unwrap_or_else(|| Box::new(|saved: &mut RoomMessage| {
                for entry in entries(saved).iter_mut().filter(|e| e.status == EntryStatus::Pending) {
                    entry.status = EntryStatus::Stopped;
                }
            }));
            (request, agents, self.track(message, None, Some(on_stop)))
        };
        self.update(message)?;
        let answered = std::thread::scope(|scope| {
            let turns: Vec<_> = agents.iter().map(|agent| {
                let (request, place, log) = (&request, &place, &log);
                scope.spawn(move || -> Outcome<()> {
                    let started = Instant::now();
                    let result = self.respond(place, message, agent, request, settings, log);
                    self.check()?;
                    {
                        let mut m = locked(message);
                        if let Some(entry) = entries(&mut m).iter_mut().find(|e| e.provider_id == *agent) {
                            entry.duration_ms = (started.elapsed().as_millis() as f64).into();
                            match result {
                                Ok(()) => entry.status = EntryStatus::Done,
                                Err(Trouble::Stopped) => return Err(Trouble::Stopped),
                                Err(error) => (entry.status, entry.error) = (EntryStatus::Error, Some(error.to_string())),
                            }
                        }
                    }
                    self.update(message).map(drop)
                })
            }).collect();
            turns.into_iter().map(|turn| turn.join().unwrap_or_else(|_| fail("An agent's turn ended unexpectedly."))).collect::<Outcome<Vec<()>>>()
        });
        answered?;
        self.check()?;
        let (done, war) = { let mut m = locked(message); (entries(&mut m).iter().filter(|e| e.status == EntryStatus::Done).count(), m.war_room.is_some()) };
        if done > 0 && (war || (done > 1 && retry.is_none())) {
            return self.synthesize(message, settings, None);
        }
        Ok(())
    }

    /// Has a judge combine the answers, without knowing who wrote which.
    pub(crate) fn synthesize(&self, message: &Live, settings: &AppSettings, judge: Option<ProviderId>) -> Outcome<()> {
        let room = self.room()?;
        let snapshot = locked(message).clone();
        if !snapshot.is_group() {
            return fail("No team responses to combine.");
        }
        if folder_of(&snapshot).is_some_and(|folder| folder != room.workspace_path) {
            return fail("Reopen the original folder before combining responses.");
        }
        let mut answers: Vec<CouncilEntry> = entries(&mut snapshot.clone()).iter().filter(|e| e.status == EntryStatus::Done).cloned().collect();
        if answers.is_empty() {
            return fail("Retry a response before asking for a synthesis.");
        }
        let wanted = judge.unwrap_or_else(|| room.judge_provider.clone());
        let judge = Some(wanted).filter(|id| enabled(settings, id)).or_else(|| ordered_team(settings).first().map(|p| p.id.clone()));
        let Some(judge) = judge else { return fail("Enable a judge in Settings.") };
        self.status("Combining team responses");
        // In an order nobody can guess. Each identifier is random already.
        answers.sort_by_cached_key(|_| Uuid::new_v4());
        let label = |n: usize| format!("Proposal {}", char::from(b'A' + n as u8));
        let blind_key: Vec<BlindKey> = answers.iter().enumerate().map(|(n, e)| BlindKey { label: label(n), provider_id: e.provider_id.clone(), ..Default::default() }).collect();
        let written = answers.iter().enumerate().map(|(n, entry)| {
            let changes = room.diff_proposals.iter().filter(|p| entry.diff_proposal_ids.as_ref().is_some_and(|ids| ids.contains(&p.id)));
            let parts: Vec<String> = [label(n), entry.content.clone()].into_iter().chain(changes.map(|p| format!("{} ({})\n{}", change_label(p), p.status, p.unified_diff))).collect();
            js_start(&parts.join("\n"), 48_000).to_owned()
        });
        let content = ["Original task and evidence".to_owned(), request_of(&room, &snapshot), memory_for_prompt(&room.memory)].into_iter().chain(written).collect::<Vec<_>>().join("\n\n");
        let war = snapshot.war_room.is_some();
        let system = if war {
            "War Room Coordinator. Compare diagnoses against the task. Provide one justified fix and verification steps."
        } else {
            "Blind Council Judge. Evaluate the anonymous proposals against the original request and constraints. Identify agreement, conflicts, evidence and a prioritized final plan. Refer to proposal letters. Verify claims against project files when needed."
        };
        let log = self.track(message, None, None);
        let images = images_for(&self.engine.store, room.messages.iter().take_while(|m| m.id != snapshot.id))?;
        let route = Route { message_id: Some(snapshot.id.clone()), phase: Some(Phase::Judge), purpose: Purpose::Judge, ..Default::default() };
        let answer = self.inspect(room.workspace_path.as_deref(), &judge, settings, &route, &Seen { log: Some(&log), ..Default::default() }, &|_| Prompt {
            system: system.into(), messages: vec![Turn::user(content.clone())], images: images.clone(), ..Default::default()
        }, None)?;
        {
            let mut m = locked(message);
            m.cost_usd = Some(round6(m.cost_usd.map_or(0.0, |n| *n) + answer.cost_usd).into());
            if war {
                m.content.clone_from(&answer.reply.text);
            }
            set_synthesis(&mut m, Some(Synthesis {
                provider_id: answer.provider,
                model: answer.model,
                content: answer.reply.text,
                cost_usd: answer.cost_usd.into(),
                blind_key: (!war).then_some(blind_key),
                fallback_from: answer.fallback_from.filter(|_| !war),
                ..Default::default()
            }));
        }
        self.update(message).map(drop)
    }

    pub(crate) fn council(&self, prompt: &str, attached: &str, settings: &AppSettings) -> Outcome<()> {
        let room = self.room()?;
        let entries: Vec<_> = ordered_team(settings).into_iter().map(pending).collect();
        let count = entries.len();
        let request = [prompt, attached].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join("\n\n");
        let message = RoomMessage {
            id: Uuid::new_v4().to_string(),
            role: MessageRole::Assistant,
            content: format!("Council · {count} agents"),
            timestamp: now_ms().into(),
            council: Some(Council { entries, workspace_path: Some(room.workspace_path.clone()), request: Some(request), ..Default::default() }),
            cost_usd: Some(0.0.into()),
            ..Default::default()
        };
        self.append(message.clone())?;
        self.status(format!("Asking {count} agents"));
        self.collect(&std::sync::Arc::new(message.into()), settings, None)
    }
}

fn set_synthesis(message: &mut RoomMessage, synthesis: Option<Synthesis>) {
    if let Some(war) = &mut message.war_room {
        war.synthesis = synthesis;
    } else if let Some(council) = &mut message.council {
        council.synthesis = synthesis;
    }
}
