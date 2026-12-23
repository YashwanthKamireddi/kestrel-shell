//! The shell's own files are written off the UI thread, by one thread, in the order the
//! changes were made: config.toml, state.toml, the notification history, the game-mode flag,
//! the clipboard history's pins, the weather kept for the next start, settings.lua, the app
//! files the shell edits in place (GTK's settings.ini, kdeglobals, the default cursor,
//! hyprmon.lua, mimeapps.list, xdg-terminals.list, autostart entries, binds in
//! the Hyprland config) and the apps' theme (`apptheme`). One writer, not a thread per write:
//! two quick changes to the same file (a slider dragged, a switch flicked twice) must land in
//! order, and two threads writing one file could leave the older change on disk. Each file is
//! written whole (`services::files`), so no reader and no crash sees half of one.
//!
//! Reads that must see every earlier write (config.toml read back after a change) go through
//! `run`, which answers once the job has run in that same order.

use std::sync::mpsc::{Sender, channel};
use std::sync::{LazyLock, Mutex};

type Job = Box<dyn FnOnce() + Send>;

/// The writer thread's name.
const WRITER: &str = "kestrel-disk";

static QUEUE: LazyLock<Mutex<Sender<Job>>> = LazyLock::new(|| {
    let (tx, rx) = channel::<Job>();
    let started = std::thread::Builder::new()
        .name(WRITER.into())
        .spawn(move || {
            for job in rx {
                // A failing job is that job's loss only; the writer goes on.
                crate::guard::isolate("Writing a file", job, || ());
            }
        });
    if let Err(e) = started {
        log::error!("disk writer: {e}; files are written in place");
    }
    Mutex::new(tx)
});

/// Does `job` on the writer thread, after everything queued before it.
pub fn write(job: impl FnOnce() + Send + 'static) {
    let job: Job = Box::new(job);
    let refused = match QUEUE.lock() {
        Ok(q) => q.send(job).err().map(|e| e.0),
        Err(_) => Some(job),
    };
    // No writer thread (it could not start): written here rather than lost.
    if let Some(job) = refused {
        job();
    }
}

/// Does `job` on the writer thread, after everything queued before it, and answers with its
/// result (None if it did not run to its end).
pub async fn run<T: Send + 'static>(job: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    write(move || {
        let _ = tx.send(job());
    });
    rx.await.ok()
}

/// `run` for a change that answers with a failure's reason (Settings shows it).
pub async fn change<T: Send + 'static>(
    job: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    run(job)
        .await
        .unwrap_or_else(|| Err("the change could not be written".into()))
}

/// `change`, queued now (in the order called, not when its answer is first awaited): an edit
/// whose answer comes later, as Settings' list edits are.
pub fn change_queued(
    job: impl FnOnce() -> Result<(), String> + Send + 'static,
) -> impl std::future::Future<Output = Result<(), String>> + Send + 'static {
    let (tx, rx) = tokio::sync::oneshot::channel();
    write(move || {
        let _ = tx.send(job());
    });
    async move {
        rx.await
            .unwrap_or_else(|_| Err("the change could not be written".into()))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn writes_land_in_the_order_they_were_made() {
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        for i in 0..100 {
            let s = seen.clone();
            super::write(move || s.lock().unwrap().push(i));
        }
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        // `run` answers after everything queued before it.
        let n = rt.block_on(super::run({
            let s = seen.clone();
            move || s.lock().unwrap().len()
        }));
        assert_eq!(n, Some(100));
        assert_eq!(*seen.lock().unwrap(), (0..100).collect::<Vec<_>>());
    }
}
