//! systemd's watchdog: each kestrel process says "still alive" every few seconds, and systemd
//! restarts it if it stops (a hang). A crash already restarts it (Restart=); this covers a
//! freeze, which would otherwise leave the desktop without a working shell, lock screen, tray,
//! idle manager or tint (docs/ARCHITECTURE.md, Stability). The ping is sent from the loop that
//! must keep turning, so a stuck loop stops it; the shell and the lock screen also hold it back
//! while one of their render threads is stuck (`alive`), as Android's Watchdog checks every
//! thread that must progress. Nothing at all when not started by systemd with a watchdog.

use std::os::unix::net::UnixDatagram;
use std::time::Duration;

/// systemd's watchdog interval for this process, or None when there is none.
fn period() -> Option<Duration> {
    let usec: u64 = std::env::var("WATCHDOG_USEC").ok()?.parse().ok()?;
    if let Ok(pid) = std::env::var("WATCHDOG_PID")
        && pid.parse::<u32>().ok() != Some(std::process::id())
    {
        return None;
    }
    Some(Duration::from_micros(usec))
}

/// How often a loop that only proves itself pings: half of systemd's watchdog interval, or
/// None when there is no watchdog.
pub fn interval() -> Option<Duration> {
    period().map(|p| p / 2)
}

/// How often a process that also checks its render threads (`alive(true)`) pings: a quarter
/// of the interval. A check that finds a thread stuck holds one ping back; systemd ends the
/// process only once none came for the whole interval, so a thread must stay stuck for about
/// three checks (15 s of a 20 s `WatchdogSec`) before it is restarted. At half, one held-back
/// ping was fatal: the next came just as the interval ran out, and a thread stuck for 6 s
/// under memory pressure would have ended the shell.
pub fn checking_interval() -> Option<Duration> {
    period().map(|p| p / 4)
}

/// The loop is alive: tells systemd, unless `threads` and a render thread owes its surface a
/// frame and has made no progress for `kestrel_scene::STUCK_AFTER` (each named in the journal,
/// with what it was doing). Then the ping is held back, and systemd ends the process once the
/// interval passes with none, to be started again.
pub fn alive(threads: bool) {
    if threads {
        let stuck = kestrel_scene::stuck();
        if !stuck.is_empty() {
            for s in &stuck {
                log::error!(
                    "watchdog: the render thread of the {} has been {} for {:.1} s; \
                     systemd is not told this process is alive",
                    s.surface,
                    s.doing,
                    s.since.as_secs_f64()
                );
            }
            return;
        }
    }
    notify("WATCHDOG=1");
}

/// The next watchdog tick of a tokio loop (`beat`): pending for ever without a watchdog.
pub async fn beat(ticks: &mut Option<tokio::time::Interval>) {
    match ticks {
        Some(t) => {
            t.tick().await;
        }
        None => std::future::pending().await,
    }
}

/// The ticks of a tokio loop that only proves itself (tray, idle, tint): `interval`'s, a late
/// one not made up for in a burst.
pub fn ticks() -> Option<tokio::time::Interval> {
    interval().map(|every| {
        let mut t = tokio::time::interval(every);
        t.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        t
    })
}

/// Sends `state` ("READY=1", "WATCHDOG=1") to systemd's notify socket, if there is one.
pub fn notify(state: &str) {
    let Ok(path) = std::env::var("NOTIFY_SOCKET") else {
        return;
    };
    let Ok(sock) = UnixDatagram::unbound() else {
        return;
    };
    if let Some(abs) = path.strip_prefix('@') {
        use std::os::linux::net::SocketAddrExt;
        if let Ok(addr) = std::os::unix::net::SocketAddr::from_abstract_name(abs.as_bytes()) {
            let _ = sock.send_to_addr(state.as_bytes(), &addr);
        }
    } else {
        let _ = sock.send_to(state.as_bytes(), path);
    }
}

/// This process takes passwords (the lock screen, the system prompts): its memory never goes
/// into a core dump, and no other process of the user's may attach to it and read it
/// (`PR_SET_DUMPABLE` 0, as ssh-agent and gnome-keyring do). Core dumps are kept on disk here
/// (`Storage=external`), and a crash while a password was being typed wrote it there.
pub fn private_memory() {
    // SAFETY: prctl with PR_SET_DUMPABLE takes plain integers and touches no memory of ours.
    let r = unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) };
    if r != 0 {
        log::warn!(
            "memory not made private (no core dumps): {}",
            std::io::Error::last_os_error()
        );
    }
}
