//! Stops an agent from another thread.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

type Job = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct Inner {
    set: AtomicBool,
    jobs: Mutex<(u64, Vec<(u64, Job)>)>,
}

impl Inner {
    fn jobs(&self) -> MutexGuard<'_, (u64, Vec<(u64, Job)>)> {
        self.jobs.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Copies share one state, so stopping any of them stops them all.
#[derive(Clone, Default)]
pub struct Cancel(Arc<Inner>);

impl Cancel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_set(&self) -> bool {
        self.0.set.load(Ordering::Acquire)
    }

    pub fn cancel(&self) {
        let jobs = {
            let mut jobs = self.0.jobs();
            self.0.set.store(true, Ordering::Release);
            std::mem::take(&mut jobs.1)
        };
        for (_, job) in jobs {
            job();
        }
    }

    /// Runs the job once when stopped, or right away if that has happened already. Dropping the result forgets the job.
    #[must_use]
    pub fn on_cancel(&self, job: impl FnOnce() + Send + 'static) -> Listening {
        let mut jobs = self.0.jobs();
        if self.is_set() {
            drop(jobs);
            job();
            return Listening(self.clone(), 0);
        }
        jobs.0 += 1;
        let id = jobs.0;
        jobs.1.push((id, Box::new(job)));
        drop(jobs);
        Listening(self.clone(), id)
    }

    /// One that also stops when this one does, but can be stopped alone. It follows for as long as the second part is kept.
    pub fn child(&self) -> (Cancel, Listening) {
        let child = Cancel::new();
        let follow = child.clone();
        (child, self.on_cancel(move || follow.cancel()))
    }

    /// Waits, and says whether the whole time passed. Stopping ends the wait.
    pub fn sleep(&self, time: std::time::Duration) -> bool {
        let (stop, stopped) = std::sync::mpsc::channel::<()>();
        let _listening = self.on_cancel(move || {
            let _ = stop.send(());
        });
        stopped.recv_timeout(time).is_err() && !self.is_set()
    }

    pub(crate) async fn cancelled(&self) {
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        let _listening = self.on_cancel(move || {
            let _ = tx.send(());
        });
        let _ = rx.await;
    }
}

impl std::fmt::Debug for Cancel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Cancel({})", self.is_set())
    }
}

pub struct Listening(Cancel, u64);

impl Drop for Listening {
    fn drop(&mut self) {
        let forgotten = {
            let mut jobs = self.0.0.jobs();
            jobs.1.iter().position(|(id, _)| *id == self.1).map(|at| jobs.1.remove(at))
        };
        // Dropped after the lock is free, because what the job holds could use this Cancel too.
        drop(forgotten);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn runs_each_job_once_unless_it_was_forgotten() {
        let cancel = Cancel::new();
        let count = Arc::new(AtomicUsize::new(0));
        let job = |by: usize| {
            let count = count.clone();
            move || {
                count.fetch_add(by, Ordering::Relaxed);
            }
        };
        let _kept = cancel.on_cancel(job(1));
        drop(cancel.on_cancel(job(10)));
        assert!(!cancel.is_set());
        cancel.clone().cancel();
        cancel.cancel();
        assert_eq!((cancel.is_set(), count.load(Ordering::Relaxed)), (true, 1));
        let _late = cancel.on_cancel(job(100));
        assert_eq!(count.load(Ordering::Relaxed), 101);
    }

    #[test]
    fn a_part_can_be_stopped_alone_or_with_the_whole() {
        let whole = Cancel::new();
        let (one, _one) = whole.child();
        let (two, _two) = whole.child();
        one.cancel();
        assert_eq!((whole.is_set(), one.is_set(), two.is_set()), (false, true, false));
        assert!(whole.sleep(std::time::Duration::from_millis(5)) && !one.sleep(std::time::Duration::from_secs(60)));
        whole.cancel();
        assert!(two.is_set() && whole.child().0.is_set());
    }
}
