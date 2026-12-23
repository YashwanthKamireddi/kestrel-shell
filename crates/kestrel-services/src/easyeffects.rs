//! EasyEffects (the microphone's noise removal and the output's sound presets), driven over its
//! own control socket: EasyEffects 8's `LocalServer` listens on `$XDG_RUNTIME_DIR/
//! EasyEffectsServer` and takes newline-ended commands (`get_global_bypass` answered "1" or
//! "2", `get_last_loaded_preset:input` answered with the name and a newline,
//! `load_preset:input:NAME`, `global_bypass:0|1`, `show_window`, `quit_app`; upstream
//! src/local_server.cpp), what its own `easyeffects -l`, `-b` and `-q` send. Started by hand
//! (a choice: never at login), in its service mode, with its last presets loaded.
//!
//! Whether it runs is the socket being there (inotify on the runtime folder): Qt's server
//! removes it on quitting and a stale one from a crash is removed when EasyEffects starts
//! again; one that answers nothing counts as not running.

use futures::{SinkExt, Stream, StreamExt};
use std::path::PathBuf;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// The socket's file name in the runtime folder (`tags::local_server::server_name`).
const SOCKET: &str = "EasyEffectsServer";
/// How long an answer may take: a local socket, answered at once.
const ANSWER: Duration = Duration::from_millis(400);

/// EasyEffects running: its effects on (not bypassed) and the presets last loaded.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub bypassed: bool,
    pub input: String,
    pub output: String,
}

/// Which side a preset is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// The microphone.
    Input,
    /// What plays.
    Output,
}

impl Side {
    fn word(self) -> &'static str {
        match self {
            Side::Input => "input",
            Side::Output => "output",
        }
    }
}

fn runtime() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from)
}

fn socket() -> Option<PathBuf> {
    Some(runtime()?.join(SOCKET))
}

/// Whether EasyEffects is installed (on the PATH).
pub fn installed() -> bool {
    crate::apps::programs().contains("easyeffects")
}

/// Sends `cmd` (one line); the first answer when `answer`, read until `ANSWER` passes; or why
/// it could not.
async fn ask(cmd: &str, answer: bool) -> Result<String, String> {
    let path = socket().ok_or("no XDG_RUNTIME_DIR")?;
    let mut s = tokio::time::timeout(ANSWER, tokio::net::UnixStream::connect(path))
        .await
        .map_err(|_| "EasyEffects did not answer".to_string())?
        .map_err(|e| format!("EasyEffects is not reachable: {e}"))?;
    s.write_all(format!("{cmd}\n").as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    if !answer {
        return Ok(String::new());
    }
    let mut buf = [0u8; 256];
    let n = tokio::time::timeout(ANSWER, s.read(&mut buf))
        .await
        .map_err(|_| "EasyEffects did not answer".to_string())?
        .map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&buf[..n]).trim().to_string())
}

/// What a look at EasyEffects found.
enum Seen {
    /// Its socket is not there: not running.
    Off,
    /// Running, as it says.
    On(State),
    /// Its socket is there and it did not answer (busy loading a model): looked at again.
    Silent(String),
}

async fn look() -> Seen {
    if !socket().is_some_and(|p| p.exists()) {
        return Seen::Off;
    }
    let read = async {
        let bypass = ask("get_global_bypass", true).await?;
        Ok::<_, String>(State {
            bypassed: bypass == "1",
            input: ask("get_last_loaded_preset:input", true).await?,
            output: ask("get_last_loaded_preset:output", true).await?,
        })
    };
    match read.await {
        Ok(s) => Seen::On(s),
        Err(e) => Seen::Silent(e),
    }
}

/// When it was last asked to start, until it answers (`starting`).
static STARTED: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
/// How long a start is shown as under way before it counts as failed.
const STARTING: Duration = Duration::from_secs(8);

/// Asked to start and not answering yet (its tile shows it coming at once: DeepFilterNet's
/// model takes a second or two to load).
pub fn starting() -> bool {
    STARTED
        .lock()
        .ok()
        .and_then(|s| *s)
        .is_some_and(|t| t.elapsed() < STARTING)
}

/// Marks a start under way (`starting`), before `start` runs: the tile turns on in the
/// frame of the press.
pub fn mark_starting() {
    if let Ok(mut s) = STARTED.lock() {
        *s = Some(std::time::Instant::now());
    }
}

/// Starts EasyEffects in its service mode (no window), as a program of its own (not the
/// shell's child): it loads its last presets by itself. Ok, or why it was not started.
pub async fn start() -> Result<(), String> {
    crate::compositor::run(crate::compositor::Action::Exec(
        "easyeffects --service-mode --hide-window".into(),
    ))
    .await
}

/// Quits it: the microphone goes back to the plain one (EasyEffects' virtual source goes).
pub async fn quit() -> Result<(), String> {
    ask("quit_app", false).await.map(drop)
}

/// A change made here: `stream` reads EasyEffects again at once (its socket says nothing of
/// changes; before, the page showed the old preset and switch until the next ten-second look).
static CHANGED: tokio::sync::Notify = tokio::sync::Notify::const_new();

/// Sends a change, then has `stream` read what it did.
async fn change(cmd: &str) -> Result<(), String> {
    let r = ask(cmd, false).await.map(drop);
    CHANGED.notify_one();
    r
}

/// Loads `name` for `side`.
pub async fn load(side: Side, name: String) -> Result<(), String> {
    change(&format!("load_preset:{}:{name}", side.word())).await
}

/// Its effects on or bypassed.
pub async fn set_bypass(on: bool) -> Result<(), String> {
    change(&format!("global_bypass:{}", u8::from(on))).await
}

/// Its window.
pub async fn show() -> Result<(), String> {
    ask("show_window", false).await.map(drop)
}

/// The presets kept for `side` (`~/.local/share/easyeffects/{input,output}/*.json`), by
/// name, sorted.
pub fn presets(side: Side) -> Vec<String> {
    let dir = crate::xdg::data_home()
        .join("easyeffects")
        .join(side.word());
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.strip_suffix(".json").map(str::to_string)
        })
        .collect();
    v.sort_by_key(|n| n.to_lowercase());
    v
}

/// EasyEffects' state: now, whenever its socket comes or goes, after each change made here
/// (`change`), and every `RECHECK` while it runs (a preset picked in its own window); None
/// while it does not run. Nothing at all where
/// it is not installed (looked up here, off the UI thread).
pub fn stream() -> impl Stream<Item = Option<State>> {
    const RECHECK: Duration = Duration::from_secs(10);
    crate::stream::channel(2, async |mut out| {
        if !tokio::task::spawn_blocking(installed)
            .await
            .unwrap_or(false)
        {
            return std::future::pending().await;
        }
        let Some(dir) = runtime() else {
            return;
        };
        let Ok(ino) = inotify::Inotify::init() else {
            return;
        };
        // Qt may make the socket under another name and move it into place.
        let mask = inotify::WatchMask::CREATE
            | inotify::WatchMask::DELETE
            | inotify::WatchMask::MOVED_TO
            | inotify::WatchMask::MOVED_FROM;
        if ino.watches().add(&dir, mask).is_err() {
            return;
        }
        let Ok(mut events) = ino.into_event_stream([0u8; 1024]) else {
            return;
        };
        let mut last = None;
        loop {
            let (now, wait) = match look().await {
                Seen::Off => (None, Duration::from_secs(86_400)),
                Seen::On(s) => (Some(s), RECHECK),
                // Silent while busy: said, and looked at again in a second (it read as not
                // running, the page gone, until it quit: QA 2026-12-05).
                Seen::Silent(why) => {
                    log::warn!("easyeffects: {why}; looking again");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    continue;
                }
            };
            if now.is_some()
                && let Ok(mut s) = STARTED.lock()
            {
                *s = None;
            }
            if Some(&now) != last.as_ref() {
                if last.as_ref().is_none_or(|l| l.is_some() != now.is_some()) {
                    log::info!(
                        "easyeffects: {}",
                        if now.is_some() {
                            "running"
                        } else {
                            "not running"
                        }
                    );
                }
                if out.send(now.clone()).await.is_err() {
                    return;
                }
                last = Some(now.clone());
            }
            // Its socket coming or going, a change made here, else a look again while it runs.
            let until = tokio::time::Instant::now() + wait;
            loop {
                tokio::select! {
                    e = events.next() => match e {
                        Some(Ok(e)) if e.name.as_deref().is_some_and(|n| n == SOCKET) => {
                            // The server listens just after the file is made.
                            tokio::time::sleep(Duration::from_millis(150)).await;
                            break;
                        }
                        Some(_) => {}
                        None => return,
                    },
                    () = CHANGED.notified() => break,
                    () = tokio::time::sleep_until(until) => break,
                }
            }
        }
    })
}
