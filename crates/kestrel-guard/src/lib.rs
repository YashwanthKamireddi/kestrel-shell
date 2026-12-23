//! Fault isolation: a module or panel that panics while drawing is switched off for the rest of
//! the session (it then draws nothing), the failure is logged, and the shell says so once in a
//! notification. Everything else keeps working. Release builds unwind for this (Cargo.toml).
//! An event that panics is dropped (`isolate`); a surface whose view or commit panics keeps what
//! it showed for that update (`surface`); a render thread that panics is started again by its
//! host (`render::revive`).

pub mod hangs;

use std::collections::BTreeSet;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;

/// Parts switched off (`run`): one per module or panel, so bounded by what kestrel has.
static BROKEN: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
/// Failures already told (`isolate`, `surface`), kept apart from the parts switched off: one
/// cap over both meant past 64 failures a part could not even be switched off.
static KNOWN: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
#[cfg(not(test))]
static UNREPORTED: Mutex<Vec<Failure>> = Mutex::new(Vec::new());
// Per test thread: every app update takes the reports (`take_unreported`), so app tests
// running beside the guard's own took its "boom" before it looked (a flaky failure).
#[cfg(test)]
thread_local! {
    static UNREPORTED: std::cell::RefCell<Vec<Failure>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// What a failure did, which decides what the user is told: only a part switched off needs a
/// restart. A banner view that panicked once was told as "part of kestrel stopped… restart
/// kestrel", though nothing had stopped (QA 2026-12-05).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The part is off until kestrel restarts (`run`).
    SwitchedOff,
    /// One event was dropped; everything keeps running (`isolate`).
    EventDropped,
    /// A surface kept its last picture for one update (`surface`).
    SurfaceKept,
    /// A surface could not be taken over or its render thread started (`not_started`).
    NotStarted,
}

/// A failure to tell the user about: which part and why, and what it did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub fault: Fault,
    pub what: String,
}

/// A failure the shell has not told the user about yet.
fn unreported(fault: Fault, what: String) {
    let what = Failure { fault, what };
    #[cfg(not(test))]
    if let Ok(mut u) = UNREPORTED.lock() {
        u.push(what);
    }
    #[cfg(test)]
    UNREPORTED.with(|u| u.borrow_mut().push(what));
}

/// Runs `f` for the part `name`; a panic switches the part off and gives `fallback()` instead.
pub fn run<T>(name: &str, f: impl FnOnce() -> T, fallback: impl FnOnce() -> T) -> T {
    if BROKEN.lock().is_ok_and(|b| b.contains(name)) {
        return fallback();
    }
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(v) => v,
        Err(e) => {
            let why = why(&*e);
            log::error!("{name} failed and is switched off until kestrel restarts: {why}");
            if let Ok(mut b) = BROKEN.lock() {
                b.insert(name.to_string());
            }
            unreported(Fault::SwitchedOff, format!("{name}: {why}"));
            fallback()
        }
    }
}

/// Runs `f` (one update: an event being handled); a panic drops just that update and keeps the
/// shell up, reporting each distinct failure once. Nothing is switched off: a part of the state
/// that stopped updating would be worse than one missed event. Before this, a panic in an
/// update ended kestrel, and systemd restarted it into the same panic while its cause lasted
/// (76 times in a minute on 2026-11-15).
pub fn isolate<T>(name: &str, f: impl FnOnce() -> T, fallback: impl FnOnce() -> T) -> T {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(v) => v,
        Err(e) => {
            let why = why(&*e);
            log::error!("{name} failed (that one event was dropped): {why}");
            report_once(Fault::EventDropped, format!("{name}: {why}"));
            fallback()
        }
    }
}

/// Runs `f`, one surface's part of an update: building its view, measuring it or committing
/// it. A panic drops just that part for this update (the surface keeps what it last showed;
/// nothing is switched off, as the next update's state may well draw) and is logged and
/// reported once per distinct failure, not at every update that meets it again. Before,
/// only the event handler and the bar's modules were guarded: a panel's, a banner's (other
/// apps' notification text), the pop-up's or Settings' view that panicked ended kestrel.
pub fn surface<T>(name: impl std::fmt::Display, f: impl FnOnce() -> T) -> Option<T> {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(v) => Some(v),
        Err(e) => {
            let key = format!("{name}: {}", why(&*e));
            if report_once(Fault::SurfaceKept, key.clone()) {
                log::error!("{key} (it keeps what it showed; reported once)");
            }
            None
        }
    }
}

/// A surface that could not start (`what`: which and why; not a panic): logged, and told once
/// per distinct failure. Its host tries it again within its restart limit.
pub fn not_started(what: String) {
    if report_once(Fault::NotStarted, what.clone()) {
        log::error!("{what}");
    }
}

/// The most distinct failures remembered: a panic whose message changes every time (it
/// carries a number) would otherwise grow the set for the session. Past it, each failure is
/// still logged, only no longer told in a notification.
const KNOWN_MAX: usize = 64;

/// Notes failure `key` to be told once; false if it was already told. Past `KNOWN_MAX` it
/// answers true (to be logged: the 65th distinct failure left no trace at all) but tells no
/// more.
fn report_once(fault: Fault, key: String) -> bool {
    let Ok(mut known) = KNOWN.lock() else {
        return true;
    };
    if known.contains(&key) {
        return false;
    }
    if known.len() < KNOWN_MAX {
        known.insert(key.clone());
        unreported(fault, key);
    }
    true
}

/// A panic's message.
fn why(e: &(dyn std::any::Any + Send)) -> String {
    e.downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| e.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown error".into())
}

/// Failures not yet shown to the user (each once).
pub fn take_unreported() -> Vec<Failure> {
    #[cfg(not(test))]
    return UNREPORTED
        .lock()
        .map(|mut u| std::mem::take(&mut *u))
        .unwrap_or_default();
    #[cfg(test)]
    UNREPORTED.with(|u| std::mem::take(&mut *u.borrow_mut()))
}

/// An update slower than this delays the frame after it (8 ms is half a frame at 60 Hz).
pub const SLOW_UPDATE: std::time::Duration = std::time::Duration::from_millis(8);

/// A message's name as its `Debug` form starts: its variant and the variants it wraps
/// ("Panel(Files(Listed"). Formatting stops at the first character that is not part of a
/// name, so a message carrying a long list costs no more than one carrying nothing, and
/// nothing is allocated.
pub struct Kind {
    buf: [u8; 48],
    len: usize,
}

impl Kind {
    pub fn of(msg: &impl std::fmt::Debug) -> Self {
        use std::fmt::Write;
        let mut k = Self {
            buf: [0; 48],
            len: 0,
        };
        // The writer refuses (an error) where the name ends, which ends the formatting too.
        let _ = write!(k, "{msg:?}");
        while k.len > 0 && k.buf[k.len - 1] == b'(' {
            k.len -= 1;
        }
        k
    }

    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.buf[..self.len]).unwrap_or("")
    }
}

impl std::fmt::Write for Kind {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        for b in s.bytes() {
            let name = b.is_ascii_alphanumeric() || b == b'_' || b == b'(';
            if !name || self.len == self.buf.len() {
                return Err(std::fmt::Error);
            }
            self.buf[self.len] = b;
            self.len += 1;
        }
        Ok(())
    }
}

/// When each kind of message was last reported slow: a handler that is slow every time is
/// reported once a minute, not on every event.
#[derive(Default)]
pub struct SlowLog {
    last: std::collections::HashMap<String, std::time::Instant>,
}

impl SlowLog {
    const EVERY: std::time::Duration = std::time::Duration::from_secs(60);

    /// Whether an update of `kind` that took `took` is reported now.
    pub fn report(
        &mut self,
        kind: &str,
        took: std::time::Duration,
        now: std::time::Instant,
    ) -> bool {
        if took <= SLOW_UPDATE {
            return false;
        }
        if self
            .last
            .get(kind)
            .is_some_and(|t| now.saturating_duration_since(*t) < Self::EVERY)
        {
            return false;
        }
        self.last.insert(kind.to_string(), now);
        true
    }
}

thread_local! {
    /// The parts of the update being measured (`phase`): each part's name and when it ended.
    static PHASES: std::cell::RefCell<Vec<(&'static str, std::time::Instant)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Marks the end of one part of the update `timed` is measuring (its handler, building and
/// committing the panels, the bars): a slow update's log line says which part took the time.
pub fn phase(name: &'static str) {
    PHASES.with(|p| p.borrow_mut().push((name, std::time::Instant::now())));
}

/// Where this thread's time went, read at both ends of an update: its CPU time
/// (`CLOCK_THREAD_CPUTIME_ID`), the time it was ready to run but waited for a CPU (the
/// scheduler's run delay, `/proc/thread-self/schedstat`), how many times it went to sleep
/// (voluntary context switches: a lock, a read, a futex) and how many pages it had to have
/// read in (major faults: code or data evicted under memory pressure, swap). Wall time minus
/// CPU time minus the wait for a CPU is time asleep. With these a slow update says which it
/// was, instead of only "off the CPU" (the 2026-11-30 audit's finding 2 could not tell a lock
/// from a busy machine from a page-in; docs/research/STALL-2026-12-02.md).
#[derive(Clone, Copy)]
struct Spent {
    cpu: std::time::Duration,
    /// Run delay so far; None where the kernel does not keep it.
    queued: Option<std::time::Duration>,
    sleeps: i64,
    faults: i64,
}

impl Spent {
    fn now() -> Spent {
        let mut t = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: clock_gettime writes the timespec it is given.
        unsafe {
            libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &raw mut t);
        }
        let cpu = std::time::Duration::new(
            t.tv_sec.max(0) as u64,
            t.tv_nsec.clamp(0, 999_999_999) as u32,
        );
        // SAFETY: an all-zero rusage is a valid value; getrusage fills it in.
        let mut u: libc::rusage = unsafe { std::mem::zeroed() };
        // SAFETY: getrusage writes the rusage it is given.
        unsafe {
            libc::getrusage(libc::RUSAGE_THREAD, &raw mut u);
        }
        Spent {
            cpu,
            queued: run_delay(),
            sleeps: u.ru_nvcsw,
            faults: u.ru_majflt,
        }
    }
}

/// This thread's run delay so far (the second field of `/proc/thread-self/schedstat`, in
/// nanoseconds). The file is opened once per thread and read again in place: one `pread`,
/// no disk (procfs makes the line when it is read).
fn run_delay() -> Option<std::time::Duration> {
    use std::os::unix::fs::FileExt;
    thread_local! {
        static FILE: Option<std::fs::File> =
            std::fs::File::open("/proc/thread-self/schedstat").ok();
    }
    FILE.with(|f| {
        let mut buf = [0u8; 96];
        let n = f.as_ref()?.read_at(&mut buf, 0).ok()?;
        let line = std::str::from_utf8(&buf[..n]).ok()?;
        let ns = line.split_ascii_whitespace().nth(1)?.parse().ok()?;
        Some(std::time::Duration::from_nanos(ns))
    })
}

/// Runs one update and measures it: one that kept the UI thread longer than `SLOW_UPDATE` is
/// logged with its message's kind (at most once a minute per kind), how long each part took
/// (`phase`) and where the time went (`Spent`: on a CPU, waiting for one, asleep, pages read
/// in), so slow updates explain themselves in the journal. Costs two clock reads, a
/// `getrusage` and a procfs `pread`; the log is only touched by a slow update.
pub fn timed<T>(kind: &Kind, f: impl FnOnce() -> T) -> T {
    static LOG: Mutex<Option<SlowLog>> = Mutex::new(None);
    PHASES.with(|p| p.borrow_mut().clear());
    let start = std::time::Instant::now();
    let before = Spent::now();
    let v = f();
    let took = start.elapsed();
    crate::hangs::hung(took, kind.as_str());
    if took > SLOW_UPDATE
        && let Ok(mut log) = LOG.lock()
        && log.get_or_insert_with(SlowLog::default).report(
            kind.as_str(),
            took,
            std::time::Instant::now(),
        )
    {
        let after = Spent::now();
        let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
        let parts = PHASES.with(|p| {
            let mut from = start;
            p.borrow()
                .iter()
                .map(|&(name, at)| {
                    let part = format!("{name} {:.1}", ms(at.saturating_duration_since(from)));
                    from = at;
                    part
                })
                .collect::<Vec<_>>()
                .join(", ")
        });
        let cpu = after.cpu.saturating_sub(before.cpu);
        let off = match after.queued.zip(before.queued) {
            Some((a, b)) => {
                let queued = a.saturating_sub(b);
                format!(
                    "waiting for a CPU {:.1} ms, asleep {:.1} ms",
                    ms(queued),
                    ms(took.saturating_sub(cpu).saturating_sub(queued))
                )
            }
            None => format!("off it {:.1} ms", ms(took.saturating_sub(cpu))),
        };
        log::warn!(
            "slow update: {} kept the UI thread {:.1} ms (on a CPU {:.1} ms, {off}, {} sleeps, {} pages read in; {parts})",
            kind.as_str(),
            ms(took),
            ms(cpu),
            after.sleeps - before.sleeps,
            after.faults - before.faults,
        );
    }
    v
}

#[cfg(test)]
mod tests {
    #[derive(Debug)]
    #[allow(dead_code)]
    enum Inner {
        Listed(Vec<String>),
        Plain,
    }

    #[derive(Debug)]
    #[allow(dead_code)]
    enum Outer {
        Panel(Inner),
        Minute,
        Moved { x: i32 },
        Text(String),
    }

    #[test]
    fn a_message_kind_is_its_variants() {
        use super::Kind;
        let big = Outer::Panel(Inner::Listed(vec!["x".repeat(10_000); 100]));
        assert_eq!(Kind::of(&big).as_str(), "Panel(Listed");
        assert_eq!(
            Kind::of(&Outer::Panel(Inner::Plain)).as_str(),
            "Panel(Plain"
        );
        assert_eq!(Kind::of(&Outer::Minute).as_str(), "Minute");
        assert_eq!(Kind::of(&Outer::Moved { x: 3 }).as_str(), "Moved");
        assert_eq!(Kind::of(&Outer::Text("hi".into())).as_str(), "Text");
    }

    #[test]
    fn a_slow_kind_is_reported_once_a_minute() {
        use std::time::{Duration, Instant};
        let mut log = super::SlowLog::default();
        let t0 = Instant::now();
        let slow = Duration::from_millis(20);
        // Fast updates never are.
        assert!(!log.report("Hypr", Duration::from_millis(3), t0));
        assert!(!log.report("Hypr", super::SLOW_UPDATE, t0));
        assert!(log.report("Hypr", slow, t0));
        // The same kind within the minute: quiet; another kind: reported.
        assert!(!log.report("Hypr", slow, t0 + Duration::from_secs(30)));
        assert!(log.report("Media", slow, t0 + Duration::from_secs(30)));
        // A minute on: reported again.
        assert!(log.report("Hypr", slow, t0 + Duration::from_secs(61)));
    }

    #[test]
    fn a_panicking_part_is_switched_off() {
        let hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let v = super::run("test-part", || -> i32 { panic!("boom") }, || 7);
        std::panic::set_hook(hook);
        assert_eq!(v, 7);
        // Switched off: not even called again.
        assert_eq!(super::run("test-part", || 1, || 8), 8);
        assert!(
            super::take_unreported()
                .iter()
                .any(|m| m.fault == super::Fault::SwitchedOff && m.what.contains("boom"))
        );

        // An update: dropped, reported once, not switched off. (One test: both share the
        // report list, and parallel tests would take each other's reports.)
        let hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let a = super::isolate("test-update", || -> i32 { panic!("bad event") }, || 0);
        let b = super::isolate("test-update", || -> i32 { panic!("bad event") }, || 0);
        std::panic::set_hook(hook);
        assert_eq!((a, b), (0, 0));
        // Not switched off: the next one runs.
        assert_eq!(super::isolate("test-update", || 5, || 0), 5);
        let r = super::take_unreported();
        assert_eq!(r.iter().filter(|m| m.what.contains("bad event")).count(), 1);

        // A surface's view: that update's part dropped (None), reported once however often it
        // fails again, never switched off.
        let hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let a = super::surface("The test panel", || -> i32 { panic!("bad text") });
        let b = super::surface(format_args!("The {} panel", "test"), || -> i32 {
            panic!("bad text")
        });
        std::panic::set_hook(hook);
        assert_eq!((a, b), (None, None));
        assert_eq!(super::surface("The test panel", || 3), Some(3));
        let r = super::take_unreported();
        assert_eq!(
            r,
            vec![super::Failure {
                fault: super::Fault::SurfaceKept,
                what: "The test panel: bad text".to_string()
            }]
        );
    }
}
