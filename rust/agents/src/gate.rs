//! Agent runs and updates of their command-line programs take turns. An update waits for runs of that program to end,
//! and a run that starts during an update waits for the update. Mirrors `electron/providers/cliGate.ts`.

use crate::cancel::Cancel;
use crate::types::AgentError;
use agent_room_core::model::ProviderId;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

#[derive(Default)]
struct State {
    running: HashMap<ProviderId, usize>,
    held: HashSet<ProviderId>,
}

/// Copies share one state.
#[derive(Clone, Default)]
pub struct Gate(Arc<(Mutex<State>, Condvar)>);

/// A run in progress. It ends when dropped.
pub struct Run(Gate, ProviderId);
/// New runs wait until this is dropped.
pub struct Hold(Gate, ProviderId);

impl Gate {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits while the condition holds. Fails when stopped meanwhile.
    fn wait<'a>(&'a self, state: MutexGuard<'a, State>, cancel: &Cancel, busy: impl Fn(&State) -> bool) -> Result<MutexGuard<'a, State>, AgentError> {
        if !busy(&state) {
            return Ok(state);
        }
        drop(state);
        let shared = self.0.clone();
        // Taking the lock first means the signal can't fall between the check and the wait below.
        let _listening = cancel.on_cancel(move || {
            drop(shared.0.lock());
            shared.1.notify_all();
        });
        let state = self.0.1.wait_while(self.state(), |state| !cancel.is_set() && busy(state)).unwrap_or_else(PoisonError::into_inner);
        if cancel.is_set() { Err(AgentError::stopped()) } else { Ok(state) }
    }

    pub fn running(&self, id: &ProviderId) -> usize {
        self.state().running.get(id).copied().unwrap_or(0)
    }

    pub fn updating(&self, id: &ProviderId) -> bool {
        self.state().held.contains(id)
    }

    /// Starts a run, after any update has finished.
    pub fn enter(&self, id: &ProviderId, cancel: &Cancel, on_wait: impl FnOnce()) -> Result<Run, AgentError> {
        if self.updating(id) {
            on_wait();
        }
        let mut state = self.wait(self.state(), cancel, |state| state.held.contains(id))?;
        *state.running.entry(id.clone()).or_default() += 1;
        Ok(Run(self.clone(), id.clone()))
    }

    /// Keeps new runs from starting. None when an update holds it already.
    pub fn hold(&self, id: &ProviderId) -> Option<Hold> {
        self.state().held.insert(id.clone()).then(|| Hold(self.clone(), id.clone()))
    }

    pub fn wait_until_idle(&self, id: &ProviderId, cancel: &Cancel) -> Result<(), AgentError> {
        self.wait(self.state(), cancel, |state| state.running.contains_key(id)).map(drop)
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        let mut state = self.0.state();
        if let Some(count) = state.running.get_mut(&self.1) {
            *count -= 1;
            if *count == 0 {
                state.running.remove(&self.1);
            }
        }
        drop(state);
        self.0.0.1.notify_all();
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        self.0.state().held.remove(&self.1);
        self.0.0.1.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    const CLAUDE: ProviderId = ProviderId::Claude;
    const SOON: Duration = Duration::from_secs(5);
    const BRIEFLY: Duration = Duration::from_millis(60);

    #[test]
    fn an_update_and_runs_take_turns() {
        let (gate, go) = (Gate::default(), Cancel::new());
        let (one, two) = (gate.enter(&CLAUDE, &go, || panic!("nothing to wait for")).unwrap(), gate.enter(&CLAUDE, &go, || ()).unwrap());
        assert_eq!((gate.running(&CLAUDE), gate.running(&ProviderId::Gemini)), (2, 0));
        let hold = gate.hold(&CLAUDE).unwrap();
        assert!(gate.updating(&CLAUDE) && gate.hold(&CLAUDE).is_none());

        let (told, events) = mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                gate.wait_until_idle(&CLAUDE, &go).unwrap();
                told.send("idle").unwrap();
            });
            drop(one);
            assert!(events.recv_timeout(BRIEFLY).is_err());
            drop(two);
            assert_eq!(events.recv_timeout(SOON), Ok("idle"));
            scope.spawn(|| {
                let run = gate.enter(&CLAUDE, &go, || told.send("waiting").unwrap()).unwrap();
                told.send("running").unwrap();
                drop(run);
            });
            assert_eq!(events.recv_timeout(SOON), Ok("waiting"));
            assert!(events.recv_timeout(BRIEFLY).is_err());
            // Another agent's program isn't held up.
            drop(gate.enter(&ProviderId::Gemini, &go, || panic!("not held")).unwrap());
            drop(hold);
            assert_eq!(events.recv_timeout(SOON), Ok("running"));
        });
        assert!(!gate.updating(&CLAUDE) && gate.running(&CLAUDE) == 0);
    }

    #[test]
    fn stopping_ends_the_wait() {
        let (gate, stop) = (Gate::default(), Cancel::new());
        let _hold = gate.hold(&CLAUDE).unwrap();
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| gate.enter(&CLAUDE, &stop, || ()).map(drop));
            std::thread::sleep(BRIEFLY);
            stop.cancel();
            assert!(waiting.join().unwrap().unwrap_err().stopped);
        });
        assert_eq!(gate.running(&CLAUDE), 0);
    }
}
