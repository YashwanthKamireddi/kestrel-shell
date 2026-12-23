//! Scheduling priority for the shell's own threads through rtkit (org.freedesktop.RealtimeKit1
//! on the system bus), as PipeWire and GNOME's mutter get theirs: the UI thread and every render
//! thread run at a raised priority, so a build using every core does not hold up the shell's
//! frames (measured 2026-11-22: 1 ms updates took 15-35 ms under such a load).
//!
//! High priority (a nice level), not realtime: realtime needs RLIMIT_RTTIME, and a thread that
//! runs past it is killed (a long first frame would take the shell down). PipeWire's own
//! fallback level is the one used.
//!
//! Linux copies a thread's nice level into the threads it creates, so a thread raised before it
//! creates others raises them too: the GL contexts are made on raised threads, after their
//! raise is answered (`wait_this_thread_raised`), and Mesa's driver threads made with each
//! context (iris's threaded context, `gdrv0`, which runs the GL calls the render threads
//! queue) start at the same level.

use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use tokio::sync::mpsc;

/// PipeWire's `nice.level` for its threads (module-rt), within rtkit's MinNiceLevel (-15).
const NICE: i32 = -11;

/// A thread's raise, answered (raised or refused) once rtkit replied.
#[derive(Default)]
struct Ticket {
    answered: Mutex<bool>,
    came: Condvar,
}

impl Ticket {
    fn answer(&self) {
        *self.answered.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.came.notify_all();
    }
}

type Queue = (
    mpsc::UnboundedSender<(u64, Arc<Ticket>)>,
    Mutex<Option<mpsc::UnboundedReceiver<(u64, Arc<Ticket>)>>>,
);

/// Threads waiting to be raised: queued from any thread at any time, taken by `serve`.
static QUEUE: std::sync::LazyLock<Queue> = std::sync::LazyLock::new(|| {
    let (tx, rx) = mpsc::unbounded_channel();
    (tx, Mutex::new(Some(rx)))
});

thread_local! {
    /// This thread's raise, once asked (`raise_this_thread`).
    static ASKED: std::cell::RefCell<Option<Arc<Ticket>>> = const { std::cell::RefCell::new(None) };
}

/// Raises the calling thread (any thread; the request is made in the background): a short
/// time slice at once (`short_slice`), then the priority through rtkit. Once per thread.
pub fn raise_this_thread() {
    ASKED.with(|a| {
        let mut a = a.borrow_mut();
        if a.is_some() {
            return;
        }
        short_slice();
        let ticket = Arc::new(Ticket::default());
        // SAFETY: gettid has no preconditions.
        let tid = unsafe { libc::gettid() };
        if QUEUE.0.send((tid as u64, ticket.clone())).is_err() {
            ticket.answer();
        }
        *a = Some(ticket);
    });
}

/// How long a thread waits for its raise to be answered before it goes on at its own level:
/// rtkit answers in about a millisecond; the system bus may still be connecting at start.
const ANSWER_WITHIN: Duration = Duration::from_millis(250);

/// Raises the calling thread (`raise_this_thread`, if it has not asked yet) and waits until
/// rtkit answered, at most `ANSWER_WITHIN`: for a thread about to create others that must run
/// at its level (a GL context's driver thread). A refusal answers at once; the thread then
/// goes on at its own level, as every thread does when rtkit says no.
pub fn wait_this_thread_raised() {
    raise_this_thread();
    let Some(ticket) = ASKED.with(|a| a.borrow().clone()) else {
        return;
    };
    let answered = ticket
        .answered
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let (answered, waited) = ticket
        .came
        .wait_timeout_while(answered, ANSWER_WITHIN, |a| !*a)
        .unwrap_or_else(PoisonError::into_inner);
    if !*answered && waited.timed_out() {
        log::warn!(
            "rtkit: no answer in {} ms; a thread made at its own priority",
            ANSWER_WITHIN.as_millis()
        );
    }
}

/// The slice the shell's threads ask the scheduler for: they wake, do a frame's work in a
/// millisecond or two, and sleep.
const SLICE_NS: u64 = 300_000;

/// Asks Linux's EEVDF scheduler (6.12+) for a short time slice for the calling thread: a
/// thread with a shorter slice gets an earlier deadline when it wakes, so it runs before
/// threads that asked for long ones (a build on every core) and is not kept waiting for its
/// turn, without realtime scheduling and its risks. Measured 2026-11-30: the UI thread spent
/// most of its slow updates waiting for a CPU held by compilers (nice -4, below its -11),
/// switched out to `cc1` and `rustc`, not on a lock. No privilege is needed; an older kernel
/// (or a refusal) leaves the thread as it was. Set before rtkit raises the nice level, which
/// leaves the slice as it is.
fn short_slice() {
    /// `struct sched_attr` (include/uapi/linux/sched/types.h), its first version.
    #[repr(C)]
    struct SchedAttr {
        size: u32,
        policy: u32,
        flags: u64,
        nice: i32,
        priority: u32,
        runtime: u64,
        deadline: u64,
        period: u64,
    }
    // SAFETY: getpriority has no preconditions; the thread's own nice level is kept.
    let nice = unsafe { libc::getpriority(libc::PRIO_PROCESS, 0) };
    let attr = SchedAttr {
        size: std::mem::size_of::<SchedAttr>() as u32,
        policy: libc::SCHED_OTHER as u32,
        flags: 0,
        nice,
        priority: 0,
        runtime: SLICE_NS,
        deadline: 0,
        period: 0,
    };
    // SAFETY: a valid, fully initialised sched_attr for the calling thread (pid 0), flags 0.
    let r = unsafe { libc::syscall(libc::SYS_sched_setattr, 0, &attr as *const SchedAttr, 0) };
    if r != 0 {
        log::debug!(
            "scheduler: short slice not set ({})",
            std::io::Error::last_os_error()
        );
    }
}

/// Asks rtkit for every thread queued by `raise_this_thread`, on the runtime it is spawned on.
/// A refusal (no rtkit, a policy that says no) is logged once and the thread keeps its normal
/// priority. Every request is answered (`wait_this_thread_raised`), raised or not.
pub async fn serve() {
    let Some(mut rx) = QUEUE.1.lock().ok().and_then(|mut r| r.take()) else {
        return;
    };
    // Calls give up after `dbus::CALL_TIMEOUT`: a wedged rtkit no longer holds every queued
    // thread's request forever.
    let bus = match crate::dbus::connect(crate::dbus::Bus::System).await {
        Ok(bus) => Some(bus),
        Err(e) => {
            log::warn!("rtkit: no system bus ({e}); threads keep their priority");
            None
        }
    };
    let mut told = false;
    while let Some((tid, ticket)) = rx.recv().await {
        if let Some(bus) = &bus {
            let r = bus
                .call_method(
                    Some("org.freedesktop.RealtimeKit1"),
                    "/org/freedesktop/RealtimeKit1",
                    Some("org.freedesktop.RealtimeKit1"),
                    "MakeThreadHighPriority",
                    &(tid, NICE),
                )
                .await;
            if let Err(e) = r
                && !told
            {
                told = true;
                log::warn!("rtkit: thread priority not raised ({e})");
            }
        }
        ticket.answer();
    }
}
