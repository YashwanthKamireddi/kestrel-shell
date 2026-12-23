//! Threads started by a thread of their own: whoever asks (the UI thread) hands the work over and
//! goes on, and never waits for a thread to be created.
//!
//! Creating a thread takes glibc's `dl_load_tls_lock` (`pthread_create` sets up the new
//! thread's TLS under it: `_dl_allocate_tls_init`), and `dlopen` holds that lock while it maps
//! and relocates a library and everything it needs (`dl_open_worker`). The GPU's root loads
//! Mesa's driver (libgallium and LLVM) at start, the video decoder VA-API's: a bar's render
//! thread or a live wallpaper's thread created on the UI thread meanwhile waited for the whole
//! load (the journal's `Configured` at every start: 74-207 ms asleep in the bars or surfaces
//! phase, finished just before "gpu: ready"; measured off the shell: a thread created during
//! Mesa's `eglInitialize` waits 9-11 ms of its 17-24 ms with every file in memory).
//!
//! The starter is made at start ([`prepare`], before the GPU starts), and creates each thread
//! asked for; the caller gets a [`Started`] at once. A thread that could not be created is
//! never run: its work is dropped (on the starter), so whatever it owns lets go as it would
//! have at its end.

use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread::JoinHandle;

type Work = Box<dyn FnOnce() + Send + 'static>;

/// One thread asked for: its name, its work and where its handle goes.
struct Job {
    name: &'static str,
    work: Work,
    slot: Arc<Slot>,
}

enum State {
    /// Not created yet.
    Asked,
    Running(JoinHandle<()>),
    /// Could not be created, or already joined.
    Over,
}

struct Slot {
    state: Mutex<State>,
    settled: Condvar,
}

impl Slot {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

static STARTER: OnceLock<Sender<Job>> = OnceLock::new();

/// Makes the starter (once; later calls do nothing). Called at start, before anything loads a
/// library: made later, the first caller would create it itself, and could wait as above.
pub fn prepare() {
    let _ = starter();
}

/// The starter, made the first time. One that can't be made ends the process with the error
/// (systemd starts it again): every thread was created by its caller instead, the UI thread
/// among them, the very wait the starter exists to remove (QA 2026-12-05).
fn starter() -> &'static Sender<Job> {
    STARTER.get_or_init(|| {
        let (tx, rx) = channel::<Job>();
        let made = std::thread::Builder::new()
            .name("kestrel-starter".into())
            .spawn(move || {
                // Raised as the threads it makes are: a render thread asked for on a busy
                // machine is not held up behind the build.
                crate::thread::thread_started();
                for job in rx {
                    create(job);
                }
            });
        match made {
            Ok(_) => tx,
            Err(e) => {
                log::error!("thread starter: not created: {e}; ending, to be started again");
                std::process::exit(1)
            }
        }
    })
}

/// Creates `job`'s thread and settles its slot.
fn create(job: Job) {
    let Job { name, work, slot } = job;
    let made = std::thread::Builder::new().name(name.into()).spawn(work);
    let mut state = slot.lock();
    *state = match made {
        Ok(handle) => State::Running(handle),
        Err(e) => {
            log::error!("{name}: thread not created: {e}");
            State::Over
        }
    };
    drop(state);
    slot.settled.notify_all();
}

/// A thread asked of the starter: created soon, by it. Dropped, the thread runs on detached.
pub struct Started {
    slot: Arc<Slot>,
}

/// Runs `work` on a new thread named `name`, created by the starter: returns at once.
pub fn start(name: &'static str, work: impl FnOnce() + Send + 'static) -> Started {
    let slot = Arc::new(Slot {
        state: Mutex::new(State::Asked),
        settled: Condvar::new(),
    });
    let job = Job {
        name,
        work: Box::new(work),
        slot: slot.clone(),
    };
    // The starter never ends on its own: one that did (a panic in `create`) is an error said,
    // and its job is not made (made here, on the asking thread, it was the wait the starter
    // removes, unsaid).
    if let Err(e) = starter().send(job) {
        log::error!("{name}: thread not created: the thread starter has ended");
        let slot = e.0.slot;
        *slot.lock() = State::Over;
        slot.settled.notify_all();
    }
    Started { slot }
}

impl Started {
    /// Waits for the thread to end (for its creation first). Blocking: for a host whose surface
    /// is taken over next, or a helper thread.
    pub fn join(self) {
        let mut state = self.slot.lock();
        while matches!(*state, State::Asked) {
            state = self
                .slot
                .settled
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        if let State::Running(handle) = std::mem::replace(&mut *state, State::Over) {
            drop(state);
            let _ = handle.join();
        }
    }

    /// Waits for the thread to end on a helper thread (made by the starter too), then runs
    /// `then` there: nothing waits here.
    pub fn join_then(self, then: impl FnOnce() + Send + 'static) {
        drop(start("kestrel-reap", move || {
            self.join();
            then();
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn a_started_thread_runs_and_is_joined() {
        let ran = Arc::new(AtomicBool::new(false));
        let r = ran.clone();
        start("kestrel-test", move || r.store(true, Ordering::Release)).join();
        assert!(ran.load(Ordering::Acquire));
    }

    #[test]
    fn join_then_runs_after_the_thread_ended() {
        let (tx, rx) = channel();
        let ran = Arc::new(AtomicBool::new(false));
        let r = ran.clone();
        start("kestrel-test", move || r.store(true, Ordering::Release)).join_then(move || {
            let _ = tx.send(ran.load(Ordering::Acquire));
        });
        assert_eq!(rx.recv().ok(), Some(true));
    }
}
