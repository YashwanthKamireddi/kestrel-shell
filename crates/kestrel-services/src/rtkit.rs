//! Scheduling priority for the shell's own threads through rtkit (org.freedesktop.RealtimeKit1
//! on the system bus), as PipeWire and GNOME's mutter get theirs: the UI thread and every render
//! thread run at a raised priority, so a build using every core does not hold up the shell's
//! frames (measured 2026-11-22: 1 ms updates took 15-35 ms under such a load).
//!
//! High priority (a nice level), not realtime: realtime needs RLIMIT_RTTIME, and a thread that
//! runs past it is killed (a long first frame would take the shell down). PipeWire's own
//! fallback level is the one used.

use tokio::sync::mpsc;

/// PipeWire's `nice.level` for its threads (module-rt), within rtkit's MinNiceLevel (-15).
const NICE: i32 = -11;

type Queue = (
    mpsc::UnboundedSender<u64>,
    std::sync::Mutex<Option<mpsc::UnboundedReceiver<u64>>>,
);

/// Threads waiting to be raised: queued from any thread at any time, taken by `serve`.
static QUEUE: std::sync::LazyLock<Queue> = std::sync::LazyLock::new(|| {
    let (tx, rx) = mpsc::unbounded_channel();
    (tx, std::sync::Mutex::new(Some(rx)))
});

/// Raises the calling thread (any thread; the request is made in the background): a short
/// time slice at once (`short_slice`), then the priority through rtkit.
pub fn raise_this_thread() {
    short_slice();
    // SAFETY: gettid has no preconditions.
    let tid = unsafe { libc::gettid() };
    let _ = QUEUE.0.send(tid as u64);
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
/// priority.
pub async fn serve() {
    let Some(mut rx) = QUEUE.1.lock().ok().and_then(|mut r| r.take()) else {
        return;
    };
    let Ok(bus) = zbus::Connection::system().await else {
        log::warn!("rtkit: no system bus; threads keep their priority");
        return;
    };
    let mut told = false;
    while let Some(tid) = rx.recv().await {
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
}
