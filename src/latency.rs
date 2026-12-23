//! From an input to light on the screen (moved here from kestrel-guard 2026-12-17: it reads the
//! render threads, and the guard sits under them; the hang tiers stay there: `guard::hangs`) (docs/research/BACKEND-2026-12-14.md, gaps 4 and 10).
//!
//! An input's start is its own time: `kestrel-msg`'s start (`t=<ns>` before its line, stripped
//! by `api::parse_stamped`), or the compositor's time on a key or a button inside kestrel's
//! surfaces (`kestrel_runtime::input_time`). The frame that carries the input's change is marked
//! (`kestrel_scene::Mark`), and its render thread asks the compositor when it reached the
//! screen (`wp_presentation`). That answer comes back here (`lit`, on the render thread): it
//! counts in a small fixed histogram per kind, read by `kestrel health` as p50 and p99 to light,
//! and with KESTREL_TRACE each step is logged (`input → update → commit → swap → presented`).
//! The bars' first frames say when the shell first lit every screen: systemd hears READY=1
//! then (`Type=notify`), and the journal `first light +N ms`.
//!
//! One input is one count, on the surface it changed (`count`): a click on the bar or a key in
//! a panel that opened a panel is counted as that panel's open, not again when its own surface
//! next changes (QA D 1.14: a bar click's p99 read "≤ 500 ms" when the panel it opened had
//! shown long before). A mark carried by a commit made past `MARK_WITHIN` after its input is
//! counted past the last bound, never dropped: a slow open (a panel's may wait up to 1 s for
//! its first frame) fails the gate rather than vanishing from it. `kestrel health` says per
//! kind whether its p99 is within the 50 ms gate (`GATE_MS`).
//!
//! Cost with tracing off: one feedback object per marked frame (frames that carry an input, and
//! each bar's first), and the histogram's atomics. Nothing per ordinary frame.

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use kestrel_scene::Lit;

pub use kestrel_guard::hangs::hangs_table;

/// The kinds measured, as their marks name them (`Mark::what`).
pub const PANEL_OPEN: &str = "panel open";
pub const BAR_CLICK: &str = "bar click";
pub const PANEL_KEY: &str = "key in a panel";
/// A bar's first frame on its output (READY=1 once every output's bar lit).
pub const BAR_FIRST: &str = "bar first frame";

const KINDS: [&str; 3] = [PANEL_OPEN, BAR_CLICK, PANEL_KEY];
/// `PANEL_OPEN`'s place in `KINDS`.
const OPEN: usize = 0;

/// Every open and every keystroke draws within this (docs/DESIGN.md, Command; COMMUNITY §6.1
/// #1): a kind whose p99 is past it fails the gate.
const GATE_MS: u32 = 50;

/// How long a click's or a key's mark waits for its surface's next commit that changes
/// something: its change may come a turn later (a workspace switched by Hyprland's event, a
/// launcher's results read off the UI thread). A later change of something else within this
/// is counted as the input's.
pub const MARK_WITHIN: Duration = Duration::from_millis(500);

/// The buckets' upper bounds, ms (and one more for anything slower): fine where the budget is
/// (one refresh, 16.7 ms at 60 Hz; 33 ms for a panel), coarse past it.
const BOUNDS: [u32; 20] = [
    2, 4, 6, 8, 10, 12, 14, 16, 18, 20, 25, 33, 40, 50, 66, 83, 100, 250, 500, 1000,
];

type Row = [AtomicU32; BOUNDS.len() + 1];

#[allow(clippy::declare_interior_mutable_const)]
const ZERO: AtomicU32 = AtomicU32::new(0);
#[allow(clippy::declare_interior_mutable_const)]
const ROW: Row = [ZERO; BOUNDS.len() + 1];
static HISTOGRAM: [Row; KINDS.len()] = [ROW; KINDS.len()];

/// The inputs counted lately, by their own time (`Mark::input`: the key's or button's, the
/// same on every mark the input made), with the kind and bucket each was counted in.
struct Counted {
    input: Instant,
    kind: usize,
    bucket: usize,
}

/// How long a counted input is remembered, from its own time: by age, not by number (32
/// remembered let a fast typist's input fall out before its other mark lit, and be counted
/// twice). An input's marks light well within this in practice: a panel's first frame within
/// 1 s, the compositor's answer within 2 s; a click's or key's mark is let go at its surface's
/// next update past `MARK_WITHIN`, which is not bounded by a clock (a surface nothing updates
/// keeps it), so a mark lit past this could still be counted a second time. At human rates
/// this is a few hundred entries at most.
const RECALL: Duration = Duration::from_secs(60);

static COUNTED: std::sync::Mutex<std::collections::VecDeque<Counted>> =
    std::sync::Mutex::new(std::collections::VecDeque::new());

/// Counts `input` as `kind` in `bucket`, once: an input counted already is not counted again,
/// unless this is the panel it opened, which takes its count over (its click or key was
/// counted first because its own surface happened to change first). False when not counted.
fn count(input: Instant, kind: usize, bucket: usize) -> bool {
    let Ok(mut recent) = COUNTED.lock() else {
        return false;
    };
    let now = Instant::now();
    recent.retain(|c| now.saturating_duration_since(c.input) <= RECALL);
    if let Some(c) = recent.iter_mut().find(|c| c.input == input) {
        if kind != OPEN || c.kind == OPEN {
            return false;
        }
        HISTOGRAM[c.kind][c.bucket].fetch_sub(1, Ordering::Relaxed);
        HISTOGRAM[kind][bucket].fetch_add(1, Ordering::Relaxed);
        c.kind = kind;
        c.bucket = bucket;
        return true;
    }
    recent.push_back(Counted {
        input,
        kind,
        bucket,
    });
    HISTOGRAM[kind][bucket].fetch_add(1, Ordering::Relaxed);
    true
}

/// When this process started (`start`, the first thing `main` does).
static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

/// Notes the process's start (first light is counted from it).
pub fn start() {
    let _ = START.set(Instant::now());
}

/// The bars' first frames lit, for the app (`first_lit`), sent from the render threads: made
/// at once, so one that lights before the app listens is kept for it.
type Lights = futures::channel::mpsc::UnboundedReceiver<(u64, Instant)>;
type First = (
    futures::channel::mpsc::UnboundedSender<(u64, Instant)>,
    std::sync::Mutex<Option<Lights>>,
);
static FIRST: std::sync::LazyLock<First> = std::sync::LazyLock::new(|| {
    let (tx, rx) = futures::channel::mpsc::unbounded();
    (tx, std::sync::Mutex::new(Some(rx)))
});

/// The bars whose first frame lit, as a stream (the app listens until it told systemd): each
/// one's output (`tag`) and when it lit.
pub fn first_lit() -> impl futures::Stream<Item = (u64, Instant)> {
    use futures::StreamExt;
    let rx = FIRST.1.lock().ok().and_then(|mut r| r.take());
    match rx {
        Some(rx) => rx.left_stream(),
        None => futures::stream::pending().right_stream(),
    }
}

fn first_light(tag: u64, at: Instant) {
    let _ = FIRST.0.unbounded_send((tag, at));
}

/// An output as a mark's tag (`Mark::tag`).
pub fn tag(output: kestrel_runtime::OutputId) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    output.hash(&mut h);
    h.finish()
}

/// How long since the process started.
pub fn since_start(at: Instant) -> Duration {
    START
        .get()
        .map_or(Duration::ZERO, |s| at.saturating_duration_since(*s))
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

/// A marked frame's answer (`kestrel_scene::on_lit`, on its render thread).
pub fn lit(l: &Lit) {
    // A bar's first frame discarded with no newer frame of its own after it (a commit that
    // changed only its input region superseded it): the bar is up all the same, and the
    // compositor's answer is the nearest time there is.
    if l.mark.what == BAR_FIRST && l.presented.is_none() {
        first_light(l.mark.tag, Instant::now());
    }
    let Some(shown) = l.presented else {
        if kestrel_scene::tracing() {
            log::info!(
                "{:.1} lit {}: {} never shown (the compositor discarded it)",
                kestrel_scene::trace_ms(),
                l.surface,
                l.mark.what
            );
        }
        return;
    };
    let mut counted = true;
    if l.mark.what == BAR_FIRST {
        first_light(l.mark.tag, shown);
    } else if let Some(k) = KINDS.iter().position(|k| *k == l.mark.what) {
        // Carried by a commit made long after its input (a slow change, or some later one
        // that took it to the screen): past the last bound, so it fails the gate.
        let late = l.commit.saturating_duration_since(l.mark.update) > MARK_WITHIN;
        let t = ms(shown.saturating_duration_since(l.mark.input));
        let b = if late {
            BOUNDS.len()
        } else {
            BOUNDS
                .iter()
                .position(|&b| t <= f64::from(b))
                .unwrap_or(BOUNDS.len())
        };
        counted = count(l.mark.input, k, b);
    }
    if kestrel_scene::tracing() && !counted {
        log::info!(
            "{:.1} lit {}: {} not counted (its input was counted already)",
            kestrel_scene::trace_ms(),
            l.surface,
            l.mark.what
        );
    } else if kestrel_scene::tracing() {
        let step = |a: Instant, b: Instant| ms(b.saturating_duration_since(a));
        let m = &l.mark;
        log::info!(
            "{:.1} lit {}: {} in {:.1} ms: input → update {:.1} → commit {:.1} → swap {:.1} → presented {:.1}",
            kestrel_scene::trace_ms(),
            l.surface,
            m.what,
            step(m.input, shown),
            step(m.input, m.update),
            step(m.update, l.commit),
            step(l.commit, l.swap),
            step(l.swap, shown),
        );
    }
}

/// The percentile `p` (0-1) of a row: the upper bound of the bucket it falls in (None: past the
/// last bound), and how many were counted.
fn percentile(row: &[u32], p: f64) -> (Option<u32>, u32) {
    let n: u32 = row.iter().sum();
    if n == 0 {
        return (None, 0);
    }
    let want = (f64::from(n) * p).ceil().max(1.0) as u32;
    let mut seen = 0;
    for (i, c) in row.iter().enumerate() {
        seen += c;
        if seen >= want {
            return (BOUNDS.get(i).copied(), n);
        }
    }
    (None, n)
}

/// `kestrel health`'s rows: p50 and p99 to light per kind (bucket bounds: "≤ 16 ms"), and
/// whether the p99 is within the 50 ms gate.
pub fn table() -> String {
    let mut s = format!(
        "{:16}  {:>9}  {:>9}  {:>6}  {}\n",
        "to light", "p50", "p99", "count", "gate"
    );
    for (k, name) in KINDS.iter().enumerate() {
        let row: Vec<u32> = HISTOGRAM[k]
            .iter()
            .map(|c| c.load(Ordering::Relaxed))
            .collect();
        let say = |b: Option<u32>| match b {
            Some(b) => format!("≤ {b} ms"),
            None => "> 1 s".into(),
        };
        let (p50, n) = percentile(&row, 0.5);
        let (p99, _) = percentile(&row, 0.99);
        if n == 0 {
            s.push_str(&format!("{name:16}  {:>9}  {:>9}  {n:>6}  -\n", "-", "-"));
        } else {
            let gate = if within_gate(p99) {
                "passes"
            } else {
                "over 50 ms"
            };
            s.push_str(&format!(
                "{name:16}  {:>9}  {:>9}  {n:>6}  {gate}\n",
                say(p50),
                say(p99)
            ));
        }
    }
    s
}

/// A p99 bucket's bound within `GATE_MS` (None: past the last bound).
fn within_gate(p99: Option<u32>) -> bool {
    p99.is_some_and(|b| b <= GATE_MS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentiles_are_the_bucket_bounds() {
        let mut row = vec![0u32; BOUNDS.len() + 1];
        // 98 frames within 16 ms, two at 30 ms.
        row[7] = 98;
        row[11] = 2;
        assert_eq!(percentile(&row, 0.5), (Some(16), 100));
        assert_eq!(percentile(&row, 0.99), (Some(33), 100));
        row[BOUNDS.len()] = 50;
        assert_eq!(percentile(&row, 0.99).0, None);
        assert_eq!(percentile(&[0; 3], 0.5), (None, 0));
    }
}
