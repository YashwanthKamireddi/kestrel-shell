//! What every supervised service is doing right now: one row per running `stream::forever`,
//! added when it starts and removed when its subscription is dropped (a switched-off module
//! leaves no row). `kestrel health` prints it.
//!
//! One short lock per state change; nothing here waits, polls or runs on its own.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Instant, SystemTime};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Its stream is up.
    Running,
    /// Its stream is up but the service it follows did not answer its last read: what the
    /// shell shows is from before (`dbus::follow` keeps it, and asks again).
    NotAnswering,
    /// It ended or panicked and is made again after a short wait.
    Restarting,
    /// It failed more often than its policy allows; it is tried again only after a long wait.
    Failed,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            State::Running => "running",
            State::NotAnswering => "not answering",
            State::Restarting => "restarting",
            State::Failed => "failed",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    /// The stable name the service was started under ("network", "audio", …).
    pub name: &'static str,
    pub state: State,
    /// Times it was made again since it started.
    pub restarts: u32,
    /// Why it last stopped (a panic's message, or that it ended without a reading), and when.
    pub error: Option<(String, SystemTime)>,
    /// Times it was woken (its own waker fired) since it started, and when that was: what
    /// keeps the shell awake on a quiet desktop, by service (`kestrel health`'s wakes/min).
    pub wakes: Arc<AtomicU64>,
    pub since: Instant,
}

static TABLE: Mutex<Vec<(u64, Entry)>> = Mutex::new(Vec::new());
static NEXT: AtomicU64 = AtomicU64::new(0);

fn table_lock() -> std::sync::MutexGuard<'static, Vec<(u64, Entry)>> {
    // A panic never happens while the lock is held (only plain field writes), but a poisoned
    // lock must not take the health table down with it.
    TABLE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One service's row; the row goes when this is dropped.
pub(crate) struct Handle(u64);

impl Handle {
    pub(crate) fn new(name: &'static str) -> Self {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        table_lock().push((
            id,
            Entry {
                name,
                state: State::Running,
                restarts: 0,
                error: None,
                wakes: Arc::default(),
                since: Instant::now(),
            },
        ));
        Handle(id)
    }

    /// Its wake count, added to without the table's lock.
    pub(crate) fn wakes(&self) -> Arc<AtomicU64> {
        table_lock()
            .iter()
            .find(|(id, _)| *id == self.0)
            .map(|(_, e)| e.wakes.clone())
            .unwrap_or_default()
    }

    pub(crate) fn update(&self, f: impl FnOnce(&mut Entry)) {
        if let Some((_, e)) = table_lock().iter_mut().find(|(id, _)| *id == self.0) {
            f(e);
        }
    }
}

tokio::task_local! {
    /// The row of the service whose stream is being polled (set by `stream::supervise`), so
    /// code deep inside it (`dbus::follow`) can say how its service answers.
    static CURRENT: u64;
}

impl Handle {
    /// Runs `f` with this row as the current one (`answering`).
    pub(crate) async fn scope<F: std::future::Future>(&self, f: F) -> F::Output {
        CURRENT.scope(self.0, f).await
    }
}

/// Says on the current service's row whether its service answered its last read: an error
/// marks it not answering, with the reason, until a read answers again. Before, a wedged
/// daemon (NetworkManager) left the last state on screen and health said running. Outside a
/// supervised stream (a test) it does nothing.
pub(crate) fn answering(r: Result<(), String>) {
    let Ok(id) = CURRENT.try_with(|id| *id) else {
        return;
    };
    if let Some((_, e)) = table_lock().iter_mut().find(|(i, _)| *i == id) {
        match r {
            Ok(()) => {
                if e.state == State::NotAnswering {
                    e.state = State::Running;
                }
            }
            Err(why) => {
                e.state = State::NotAnswering;
                e.error = Some((why, SystemTime::now()));
            }
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        table_lock().retain(|(id, _)| *id != self.0);
    }
}

/// Every supervised service now, by name.
pub fn snapshot() -> Vec<Entry> {
    let mut v: Vec<Entry> = table_lock().iter().map(|(_, e)| e.clone()).collect();
    v.sort_by_key(|e| e.name);
    v
}

/// The shell process's own load: its open files against its limit, its threads and its memory.
/// A slow descriptor leak killed Noctalia v4 after about 26 h (LINUX-SHELLS-DEEP §8): the count
/// is here so a leak shows long before the limit, and above 80 % of it the line says so.
pub fn process_table() -> String {
    let fds = std::fs::read_dir("/proc/self/fd").map_or(0, |d| d.count());
    let limit = std::fs::read_to_string("/proc/self/limits")
        .ok()
        .and_then(|l| {
            l.lines()
                .find(|x| x.starts_with("Max open files"))
                .and_then(|x| x.split_whitespace().nth(3).map(str::to_string))
        })
        .and_then(|v| v.parse::<usize>().ok());
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let field = |k: &str| {
        status
            .lines()
            .find(|x| x.starts_with(k))
            .and_then(|x| x.split_whitespace().nth(1).map(str::to_string))
            .unwrap_or_default()
    };
    let warn = limit.is_some_and(|l| fds * 5 > l * 4);
    format!(
        "process  open files {fds}{}{}  threads {}  memory {} kB\n",
        limit.map_or_else(String::new, |l| format!(" of {l}")),
        if warn {
            " (near the limit: a leak?)"
        } else {
            ""
        },
        field("Threads:"),
        field("VmRSS:"),
    )
}

/// The table `kestrel health` prints: name, state, restarts, wakeups a minute since it
/// started, last error and its time.
pub fn table() -> String {
    let rows = snapshot();
    let width = rows.iter().map(|e| e.name.len()).max().unwrap_or(0).max(7);
    let mut s = format!(
        "{:width$}  {:10}  {:>8}  {:>9}  last error\n",
        "service", "state", "restarts", "wakes/min"
    );
    for e in &rows {
        let error = e.error.as_ref().map_or_else(String::new, |(why, at)| {
            let at: chrono::DateTime<chrono::Local> = (*at).into();
            format!("{} {why}", at.format("%H:%M:%S"))
        });
        let minutes = e.since.elapsed().as_secs_f64() / 60.0;
        #[allow(clippy::cast_precision_loss)]
        let per_min = e.wakes.load(Ordering::Relaxed) as f64 / minutes.max(1.0 / 60.0);
        let line = format!(
            "{:width$}  {:10}  {:>8}  {:>9.1}  {error}",
            e.name,
            e.state.label(),
            e.restarts,
            per_min
        );
        s.push_str(line.trim_end());
        s.push('\n');
    }
    if rows.is_empty() {
        s.push_str("no services running\n");
    }
    if let Some(line) = crate::hyprland::version::line() {
        s.push_str(&format!("\ncompositor: {line}\n"));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_lives_as_long_as_its_handle() {
        let h = Handle::new("test-row");
        h.update(|e| {
            e.state = State::Restarting;
            e.restarts = 2;
            e.error = Some(("gone".into(), SystemTime::now()));
        });
        let e = snapshot().into_iter().find(|e| e.name == "test-row");
        let e = e.expect("the row is there");
        assert_eq!((e.state, e.restarts), (State::Restarting, 2));
        assert!(
            table().lines().any(|l| l.starts_with("test-row")
                && l.contains("restarting")
                && l.ends_with("gone"))
        );
        drop(h);
        assert!(!snapshot().iter().any(|e| e.name == "test-row"));
    }
}
