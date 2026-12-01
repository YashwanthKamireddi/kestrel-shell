//! `kestrel <command>` talks to the running shell over `$XDG_RUNTIME_DIR/kestrel.sock`.
//! Commands are single lines: `toggle <panel>`, `close`, `reload`, `health` (answered with the
//! services' health table instead of "ok"), `share-pick <json>` (answered with the choice once
//! it is made: `share_pick`), `wallpaper play|pause|toggle|status` (answered by the app).

use futures::{SinkExt, Stream};
use kestrel_runtime::Subscription;
use std::path::PathBuf;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};

pub fn socket() -> PathBuf {
    if let Some(p) = std::env::var_os("KESTREL_SOCKET") {
        return PathBuf::from(p);
    }
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
    dir.join("kestrel.sock")
}

/// Questions waiting for the shell's answer (`share-pick`), by number: whoever asked is
/// answered through its sender.
type Waiting =
    std::sync::Mutex<std::collections::HashMap<u64, tokio::sync::oneshot::Sender<String>>>;
static WAITING: std::sync::LazyLock<Waiting> = std::sync::LazyLock::new(Default::default);
static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// The answer to question `id` (`share-pick`): sent to whoever asked, once; later answers to
/// the same question are dropped.
pub fn answer(id: u64, text: String) {
    let tx = WAITING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(&id);
    if let Some(tx) = tx {
        let _ = tx.send(text);
    }
}

/// How long a question waits for its answer before it is answered "cancelled".
const ANSWER_WITHIN: std::time::Duration = std::time::Duration::from_secs(300);

/// Asks a running kestrel a question and returns its answer (none if it is not running).
pub fn ask(cmd: &str) -> Option<String> {
    use std::io::{Read, Write};
    let mut s = std::os::unix::net::UnixStream::connect(socket()).ok()?;
    let _ = s.set_read_timeout(Some(ANSWER_WITHIN + std::time::Duration::from_secs(5)));
    let _ = s.write_all(format!("{cmd}\n").as_bytes());
    let _ = s.shutdown(std::net::Shutdown::Write);
    let mut reply = String::new();
    let _ = s.read_to_string(&mut reply);
    Some(reply)
}

/// Asks a running kestrel a question and waits at most `within` for its answer (none: not
/// running, or no answer in time). For a caller that must not wait on the shell (the lock
/// screen).
pub fn ask_within(cmd: &str, within: std::time::Duration) -> Option<String> {
    use std::io::{Read, Write};
    let mut s = std::os::unix::net::UnixStream::connect(socket()).ok()?;
    s.set_read_timeout(Some(within)).ok()?;
    s.set_write_timeout(Some(within)).ok()?;
    s.write_all(format!("{cmd}\n").as_bytes()).ok()?;
    let _ = s.shutdown(std::net::Shutdown::Write);
    let mut reply = String::new();
    s.read_to_string(&mut reply).ok()?;
    Some(reply.trim().to_string())
}

/// Sends a command to a running kestrel; returns false if none is running.
pub fn send(cmd: &str) -> bool {
    use std::io::{Read, Write};
    let Ok(mut s) = std::os::unix::net::UnixStream::connect(socket()) else {
        return false;
    };
    let _ = s.set_read_timeout(Some(ANSWER_WITHIN + std::time::Duration::from_secs(5)));
    let _ = s.write_all(format!("{cmd}\n").as_bytes());
    let _ = s.shutdown(std::net::Shutdown::Write);
    let mut reply = String::new();
    let _ = s.read_to_string(&mut reply);
    if !reply.trim().is_empty() && reply.trim() != "ok" {
        println!("{}", reply.trim_end());
    }
    true
}

fn listen() -> impl Stream<Item = String> {
    kestrel_runtime::stream::channel(8, async |mut out| {
        let path = socket();
        // A stale socket from a crashed run is removed; a live one means another instance.
        if UnixStream::connect(&path).await.is_ok() {
            log::error!("another kestrel is running; IPC disabled for this one");
            std::future::pending::<()>().await;
        }
        let _ = std::fs::remove_file(&path);
        let listener = match UnixListener::bind(&path) {
            Ok(l) => l,
            Err(e) => {
                log::error!("ipc {}: {e}", path.display());
                std::future::pending::<()>().await;
                return;
            }
        };
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                continue;
            };
            let (r, mut w) = stream.into_split();
            let mut line = String::new();
            let mut reply = String::from("ok\n");
            if BufReader::new(r).read_line(&mut line).await.is_ok() {
                let cmd = line.trim().to_string();
                // `health` is answered here, on the socket, from the services' own registry:
                // it changes nothing in the app and must answer even while the app is busy.
                if cmd == "health" {
                    reply = crate::services::health::table();
                } else if let Some((verb, ask)) = ["share-pick", "dmenu", "wallpaper"]
                    .iter()
                    .find_map(|v| cmd.strip_prefix(&format!("{v} ")).map(|a| (*v, a)))
                {
                    // A question: numbered, handed to the app, and answered on this socket
                    // when the choice is made (`answer`), without holding up other commands.
                    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let (tx, rx) = tokio::sync::oneshot::channel();
                    WAITING
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .insert(id, tx);
                    let _ = out.send(format!("{verb} {id} {ask}")).await;
                    tokio::spawn(async move {
                        let text = tokio::time::timeout(ANSWER_WITHIN, rx)
                            .await
                            .ok()
                            .and_then(Result::ok)
                            .unwrap_or_default();
                        WAITING
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .remove(&id);
                        let _ = w.write_all(format!("{text}\n").as_bytes()).await;
                    });
                    continue;
                } else if !cmd.is_empty() {
                    let _ = out.send(cmd).await;
                }
            }
            let _ = w.write_all(reply.as_bytes()).await;
        }
    })
}

pub fn subscription() -> Subscription<String> {
    Subscription::run(listen)
}
