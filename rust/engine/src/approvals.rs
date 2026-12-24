//! Holds each agent command until the user answers. There is no time limit and no "always allow".
//! Mirrors `electron/orchestrator/commandApprovals.ts`.

use crate::events::CommandRequest;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, MutexGuard, PoisonError};

#[derive(Default)]
pub struct Approvals(Mutex<Vec<(CommandRequest, Sender<bool>)>>);

impl Approvals {
    fn waiting(&self) -> MutexGuard<'_, Vec<(CommandRequest, Sender<bool>)>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn list(&self) -> Vec<CommandRequest> {
        self.waiting().iter().map(|(request, _)| request.clone()).collect()
    }

    /// The answer arrives in the channel. It closes without one when the room is stopped.
    pub(crate) fn hold(&self, request: CommandRequest) -> Receiver<bool> {
        let (answer, answered) = channel();
        self.waiting().push((request, answer));
        answered
    }

    /// Each request can be answered once.
    pub(crate) fn take(&self, id: &str) -> Option<(CommandRequest, Sender<bool>)> {
        let mut waiting = self.waiting();
        let at = waiting.iter().position(|(request, _)| request.id == id)?;
        Some(waiting.remove(at))
    }

    /// Takes back everything a room still asks.
    pub(crate) fn drop_room(&self, room_id: &str) -> Vec<String> {
        let mut dropped = Vec::new();
        self.waiting().retain(|(request, _)| {
            let stays = request.room_id != room_id;
            if !stays {
                dropped.push(request.id.clone());
            }
            stays
        });
        dropped
    }
}
