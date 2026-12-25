//! A second agent reads each change before it is applied, and a test command checks applied ones.
//! Mirrors `electron/orchestrator/reviewService.ts` and `verification.ts`.

use crate::edits::matches_applied;
use crate::events::Event;
use crate::lead::Place;
use crate::router::{Prompt, Route, Seen};
use crate::run::{Run, WorkLog};
use crate::trouble::{Outcome, Trouble, fail};
use agent_room_agents::Turn;
use agent_room_core::context::js_end;
use agent_room_core::ledger::Purpose;
use agent_room_core::model::*;
use agent_room_core::rooms::now_ms;
use std::sync::Arc;
use std::time::Duration;

fn noted(proposal: DiffProposal, note: impl Into<String>) -> DiffProposal {
    DiffProposal { review_note: Some(note.into()), ..proposal }
}

impl Run {
    /// Has a change reviewed. The second part says that it may be applied: the review approved it and the settings allow it.
    pub(crate) fn review(&self, place: &Place, proposal: DiffProposal, reviewer: Option<ProviderId>, settings: &AppSettings, log: &WorkLog) -> Outcome<(DiffProposal, bool)> {
        let Some(reviewer) = reviewer.filter(|_| settings.auto_review_edits) else {
            let note = if settings.auto_review_edits { "Waiting for a separate reviewer. You can review manually." } else { "Manual review required." };
            return Ok((noted(proposal, note), false));
        };
        self.status(format!("Reviewing {}", proposal.file_path));
        let step = log.start(&reviewer, WorkKind::Review, &proposal.file_path);
        let goal = self.room()?.memory.goal.clone();
        let question = [goal.as_str(), &proposal.explanation, &proposal.unified_diff].join("\n\n");
        let route = Route { exclude: Some(proposal.proposed_by.clone()), purpose: Purpose::Review, ..Default::default() };
        let asked = self.inspect(place.folder.as_deref(), &reviewer, settings, &route, &Seen { log: Some(log), ..Default::default() }, &|_| Prompt {
            system: "Review this diff for correctness and missing tests. First line must be exactly VERDICT: APPROVED or VERDICT: CHANGES_REQUESTED. Then explain briefly.".into(),
            messages: vec![Turn::user(question.clone())],
            ..Default::default()
        }, None);
        let answer = match asked {
            Ok(answer) => answer,
            Err(Trouble::Stopped) => return Err(Trouble::Stopped),
            Err(error) => {
                step.failed("Review unavailable");
                return Ok((noted(proposal, format!("Review incomplete. {error}")), false));
            }
        };
        let first_line = answer.reply.text.trim().lines().next().unwrap_or_default().trim();
        // An incomplete review may be missing the problems it was about to list.
        let verdict = match first_line {
            "VERDICT: APPROVED" if !answer.reply.truncated => Verdict::Approved,
            "VERDICT: CHANGES_REQUESTED" => Verdict::ChangesRequested,
            _ => Verdict::Comment,
        };
        step.done(match verdict {
            Verdict::Approved => "Approved",
            Verdict::Comment => "Needs review",
            _ => "Changes requested",
        });
        let approved = verdict == Verdict::Approved;
        let review = DiffReview { verdict, reviewer_provider: answer.provider, reviewer_model: answer.model, timestamp: now_ms().into(), comments: answer.reply.text, ..Default::default() };
        let proposal = DiffProposal { review: Some(review), ..proposal };
        if !approved {
            return Ok((noted(proposal, "No explicit approval. Review this change manually."), false));
        }
        let latest = self.room()?;
        if latest.workspace_path != place.folder || latest.read_only_workspace {
            return fail("The workspace changed during review.");
        }
        // The user may have answered an earlier version of this change during the review.
        if latest.diff_proposals.iter().any(|p| p.id == proposal.id && p.status != ProposalStatus::Pending) {
            return Ok((proposal, false));
        }
        if settings.auto_apply_edits && proposal.new_content.is_none() {
            return Ok((noted(proposal, "Deleting a file always waits for your approval."), false));
        }
        // The setting as it is now, so that turning it off takes effect during a run.
        let now = self.engine.store.settings();
        let may = settings.auto_apply_edits && now.auto_apply_edits && now.auto_review_edits && latest.workspace_path.is_some();
        Ok((proposal, may))
    }

    /// Runs the room's test command for applied changes. What it checked must be the same before and after.
    pub(crate) fn verify(&self, selected: &[DiffProposal], by_hand: bool) -> Outcome<String> {
        let before = self.room()?;
        let command = before.test_command.trim().to_owned();
        let ready = still_applied(&before, selected);
        if by_hand && command.is_empty() {
            return fail("Enter a test command in Terminal first.");
        }
        if by_hand && !ready {
            return fail("Check the workspace and applied file version before testing.");
        }
        if !ready || command.is_empty() {
            return Ok("Untested. Changes are pending or unavailable for verification.".into());
        }
        let ran = self.run_command(&Place::of(&before), &command, Duration::from_secs(900), None)?;
        let ((room, reason), status) = {
            let mut status = CheckStatus::Untested;
            let changed = self.change(|room| {
                let unchanged = room.workspace_path == before.workspace_path && still_applied(room, selected);
                let reason = if !unchanged { Some("The file changed during verification.") } else if ran.killed { Some("The command stopped early.") } else { None };
                status = if reason.is_some() { CheckStatus::Untested } else if ran.passed() { CheckStatus::Passed } else { CheckStatus::Failed };
                let verification = Verification { status: status.clone(), command: Some(command.clone()), timestamp: now_ms().into(), reason: reason.map(str::to_owned), ..Default::default() };
                for proposal in room.diff_proposals.iter_mut().filter(|p| p.status == ProposalStatus::Applied && selected.iter().any(|s| s.id == p.id)) {
                    proposal.verification = Some(verification.clone());
                }
                reason
            })?;
            (changed, status)
        };
        self.emit(Event::RoomUpdated(room));
        Ok(match reason {
            Some(reason) => format!("Untested. {reason}"),
            None => format!("Verification {status}\n{command}\n{}", js_end(&format!("{}\n{}", ran.output, ran.errors), 3500)),
        })
    }
}

fn still_applied(room: &Room, selected: &[DiffProposal]) -> bool {
    let Some(root) = room.workspace_path.as_deref().filter(|_| !room.read_only_workspace && !selected.is_empty()) else { return false };
    selected.iter().all(|original| {
        let current = room.diff_proposals.iter().find(|p| p.id == original.id);
        current.is_some_and(|c| c.status == ProposalStatus::Applied && c.applied_at == original.applied_at && c.new_content == original.new_content) && matches_applied(root, original)
    })
}

/// Keeps one version of a change in the room, the newest first.
pub(crate) fn put_change(room: &mut Room, proposal: DiffProposal) {
    room.diff_proposals.retain(|p| p.id != proposal.id);
    room.diff_proposals.insert(0, proposal);
}

pub(crate) fn shared(proposal: &DiffProposal) -> Arc<DiffProposal> {
    Arc::new(proposal.clone())
}
