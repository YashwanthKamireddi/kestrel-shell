//! Memory pressure, as systemd hands it to its services (<https://systemd.io/PRESSURE/>): the
//! service manager sets `$MEMORY_PRESSURE_WATCH` (the unit's cgroup `memory.pressure`, a
//! kernel PSI file) and `$MEMORY_PRESSURE_WRITE` (the trigger to arm, base64; by default "some
//! 200000 2000000": 200 ms stalled in any 2 s). Opened, armed and polled for `POLLPRI`, it
//! wakes each time the system runs short; the answer the protocol asks for is what systemd's
//! own daemons do (`sd_event_trim_memory`): let go of caches, then `malloc_trim`.
//!
//! Only the PSI file is followed (what systemd gives a service); `/dev/null`, a missing
//! variable or another kind of file means there is nothing to follow, and the stream stays
//! silent.

use futures::SinkExt;
use futures::Stream;
use tokio::io::Interest;
use tokio::io::unix::AsyncFd;

/// Fires once each time memory runs short (at most once per `QUIET`).
pub fn stream() -> impl Stream<Item = ()> {
    crate::stream::channel(1, async |mut out| {
        let Some(file) = open() else {
            // Nothing to follow: silent for good (not ended, so it is not made again).
            std::future::pending::<()>().await;
            return;
        };
        // Safety: an owned File, held by the AsyncFd for its whole life (the descriptor stays
        // open and the same).
        let Ok(fd) = (unsafe { AsyncFd::register_with_interest(file, Interest::PRIORITY) }) else {
            log::warn!("memory pressure: cannot watch the PSI file");
            std::future::pending::<()>().await;
            return;
        };
        log::info!("memory pressure: watching");
        loop {
            let Ok(mut ready) = fd.ready(Interest::PRIORITY).await else {
                return;
            };
            // PSI's trigger stays raised until the next window: it is cleared here, and the
            // next event is waited for (never read: the protocol says so).
            ready.clear_ready();
            log::info!("memory pressure: letting go of caches");
            if out.send(()).await.is_err() {
                return;
            }
            tokio::time::sleep(QUIET).await;
        }
    })
}

/// The least time between two answers: an answer is a full trim, and pressure that lasts
/// fires every window (2 s by default).
const QUIET: std::time::Duration = std::time::Duration::from_secs(10);

/// The PSI file, armed with the trigger systemd asked for.
fn open() -> Option<std::fs::File> {
    use base64::Engine;
    use std::io::Write;
    let path = std::env::var_os("MEMORY_PRESSURE_WATCH")?;
    if path == "/dev/null" || path.is_empty() {
        return None;
    }
    // Only a regular file (PSI); a FIFO or socket would need reading, which nothing here sets.
    if !std::fs::metadata(&path).ok()?.file_type().is_file() {
        log::info!("memory pressure: {path:?} is not a PSI file; not followed");
        return None;
    }
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .map_err(|e| log::warn!("memory pressure: cannot open {path:?}: {e}"))
        .ok()?;
    if let Some(w) = std::env::var("MEMORY_PRESSURE_WRITE")
        .ok()
        .filter(|w| !w.is_empty())
    {
        let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(w.trim()) else {
            log::warn!("memory pressure: MEMORY_PRESSURE_WRITE is not base64");
            return None;
        };
        // The trigger is written as one write, without its NUL (the kernel takes the text).
        let text: Vec<u8> = bytes.into_iter().take_while(|b| *b != 0).collect();
        if let Err(e) = file.write_all(&text) {
            log::warn!("memory pressure: cannot arm the trigger: {e}");
            return None;
        }
    }
    Some(file)
}
