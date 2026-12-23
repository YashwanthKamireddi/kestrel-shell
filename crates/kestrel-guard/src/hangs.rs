//! The UI thread's hangs, counted in Apple's tiers (`timed` counts every update here), read by
//! `kestrel health`. The frames' latency to light is the shell's own (`src/latency.rs`: it reads
//! the render threads), so this crate needs no renderer.

use std::time::Duration;

/// The UI thread's updates in Apple's hang tiers (WWDC23 10248, `services::system::TIERS`: over
/// 100 ms a hitch, 250 a microhang, 500 a hang), each counted in its highest, with the last
/// message that took that long and when: "slow somewhere" becomes a number per day, and names
/// its cause.
struct Hangs {
    counts: [u32; 3],
    last: [Option<(String, std::time::SystemTime)>; 3],
}

static HANGS: std::sync::Mutex<Hangs> = std::sync::Mutex::new(Hangs {
    counts: [0; 3],
    last: [None, None, None],
});

/// An update of message `kind` kept the UI thread `took` (`guard::timed`): counted in its tier,
/// if it reached one.
pub fn hung(took: Duration, kind: &str) {
    let ms = took.as_millis().min(u128::from(u32::MAX)) as u32;
    let Some(t) = kestrel_services::system::tier(ms) else {
        return;
    };
    if let Ok(mut h) = HANGS.lock() {
        h.counts[t] += 1;
        h.last[t] = Some((kind.to_string(), std::time::SystemTime::now()));
    }
}

/// `kestrel health`'s hang rows: the UI thread's updates and the desktop's waits for a CPU,
/// memory or the disk (`services::system::waits`, per 3 s) in each tier since kestrel started,
/// and the last update in the worst tier reached, with its time.
pub fn hangs_table() -> String {
    let tiers = kestrel_services::system::TIERS;
    let mut s = format!("{:16}", "hangs");
    for (ms, name) in tiers {
        s.push_str(&format!("  {:>14}", format!("{name} {ms}+")));
    }
    s.push_str("  last\n");
    let (counts, last) = HANGS
        .lock()
        .map(|h| (h.counts, h.last.iter().rev().flatten().next().cloned()))
        .unwrap_or_default();
    s.push_str(&format!("{:16}", "UI updates"));
    for c in counts {
        s.push_str(&format!("  {c:>14}"));
    }
    if let Some((kind, at)) = last {
        let at: chrono::DateTime<chrono::Local> = at.into();
        s.push_str(&format!("  {kind} at {}", at.format("%H:%M:%S")));
    }
    s.push('\n');
    s.push_str(&format!("{:16}", "desktop waits"));
    for c in kestrel_services::system::waits() {
        s.push_str(&format!("  {c:>14}"));
    }
    s.push('\n');
    s
}
