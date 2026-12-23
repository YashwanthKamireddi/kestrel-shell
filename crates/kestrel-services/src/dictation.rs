//! Dictation as voxtype says it (docs/research/DICTATION-2-2026-12-15.md): its state (idle,
//! recording while the key is held, transcribing while the model turns what was said into
//! text and types it), how loud the microphone is while it listens, and how a session ended
//! when that is worth saying. The island shows all three (`modules::island`, the dictation
//! pop-up): one place, nothing sent as a notification.
//!
//! Every source is voxtype's own runtime folder, `$XDG_RUNTIME_DIR/voxtype/` (`state_file =
//! "auto"` in its config), read directly: nothing polled and nothing spawned.
//! - `state`: one word, no newline: `idle`, `recording`, `streaming` (its live engines'
//!   recording) or `transcribing` (voxtype's shipped reader, /usr/share/voxtype/quickshell/
//!   voxtype-shared/StateReader.qml, and its daemon, src/daemon.rs `update_state`). The 1.3.2
//!   source's `write_state_file` writes a sibling (`state.tmp.<pid>`) and renames it over;
//!   older daemons rewrote it in place (truncated, then written), so a read can land between
//!   the two and see nothing: both are watched (written, renamed in), and an empty read keeps
//!   the state it had. Removed when the daemon stops (`cleanup_state_file`): no file is no
//!   dictation. Read at start and again on every change inotify reports.
//! - `outcome.json`: how the last session ended, rewritten (staged, renamed in) as each ends
//!   (src/osd/session.rs: `outcome` one of ok, no_speech, no_input, too_short, empty,
//!   cancelled, error, output_failed; `limit_reached`; `at_ms`, the end's wall time). Only an
//!   end newer than the one there at start is said.
//! - `audio.sock`: while it records, the daemon sends a 16-byte frame per 10 ms of sound to
//!   every reader (src/audio/levels.rs `AudioFrame`: seq u32, min f32, max f32, peak dBFS f32,
//!   native order). It is read only while the state is recording, and its peak over every 40 ms
//!   is one reading, on the Sound page meters' scale (`meters::shown`), 25 a second as theirs.
//!
//! A daemon that dies without removing its state file (killed, crashed) leaves its last word
//! there, so a word other than idle counts only while the daemon runs: its pid in
//! `voxtype.lock` (the lockfile voxtype's own `status` reads, src/daemon_status.rs) is a live
//! `voxtype` process, and its end (its pidfd) is idle at once, whatever the file says.

use futures::{SinkExt, Stream, StreamExt};
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::io::Read;
use std::path::{Path, PathBuf};

/// What dictation is doing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    /// Waiting for the key, or not running at all.
    #[default]
    Idle,
    /// The key is held: it listens.
    Recording,
    /// The key was let go: what was said is being turned into text, then typed.
    Transcribing,
}

/// Dictation's state and the daemon doing it (its pid, while it dictates): the microphone
/// stream that pid holds is dictation's, shown by the island, not the privacy item.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub state: State,
    pub daemon: Option<u32>,
}

/// How a session ended, when that is worth saying: the words were typed in full, or it was
/// let go on purpose (a cancel, a tap too short to be meant), say nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    /// Typed, but cut at voxtype's recording limit (`max_duration_secs`), not by the key.
    Cut,
    /// Listened, and heard no speech (or the model made no words of it).
    NoSpeech,
    /// The microphone gave no sound at all.
    NoInput,
    /// The model failed (or could not be loaded).
    Failed,
    /// The words were made but nothing could type or copy them (voxtype keeps them in
    /// ~/.local/state/voxtype/undelivered).
    NotTyped,
}

/// What dictation's service says.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    /// Its state now.
    State(Status),
    /// While it listens: how loud the microphone is, 0 to 1 (the Sound page meters' scale).
    Level(f32),
    /// A session just ended in a way worth saying.
    Ended(Ended),
}

/// The state voxtype's word says; None for a word it never writes.
pub fn parse(word: &str) -> Option<State> {
    match word.trim() {
        "recording" | "streaming" => Some(State::Recording),
        "transcribing" => Some(State::Transcribing),
        "idle" => Some(State::Idle),
        _ => None,
    }
}

/// How the session in voxtype's `outcome.json` ended, as kestrel says it (None: nothing to
/// say), and when (its `at_ms`). None for a file that is not one.
pub fn outcome(json: &str) -> Option<(Option<Ended>, u64)> {
    #[derive(serde::Deserialize)]
    struct File {
        outcome: String,
        #[serde(default)]
        limit_reached: bool,
        #[serde(default)]
        at_ms: u64,
    }
    let f: File = serde_json::from_str(json).ok()?;
    let ended = match f.outcome.as_str() {
        "ok" if f.limit_reached => Some(Ended::Cut),
        "no_speech" | "empty" => Some(Ended::NoSpeech),
        "no_input" => Some(Ended::NoInput),
        "error" => Some(Ended::Failed),
        "output_failed" => Some(Ended::NotTyped),
        // Typed in full, cancelled, a tap too short to be meant, or a word kestrel does not
        // know: nothing to say.
        _ => None,
    };
    Some((ended, f.at_ms))
}

/// The most of the state file read: its longest word is 12 bytes.
const MOST: u64 = 64;

/// The state file's, the outcome's and the level socket's names in the folder.
const STATE: &str = "state";
const OUTCOME: &str = "outcome.json";
const SOCKET: &str = "audio.sock";

/// voxtype's runtime folder.
fn folder() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|d| !d.is_empty())
        .map(|d| PathBuf::from(d).join("voxtype"))
}

/// The file's word now: None while a rewrite is half done (empty), "" for no file.
fn word(folder: &Path) -> Option<String> {
    let Ok(f) = std::fs::File::open(folder.join(STATE)) else {
        return Some(String::new());
    };
    let mut text = String::new();
    f.take(MOST).read_to_string(&mut text).ok()?;
    let text = text.trim().to_string();
    (!text.is_empty()).then_some(text)
}

/// Cancels the session under way (recording or transcribing): nothing it heard is typed. As
/// voxtype's own `record cancel` does (src/app/record.rs): the `cancel` trigger written in its
/// runtime folder with the time it was asked (nanoseconds since the epoch, as
/// `daemon::trigger_stamp`), which the daemon takes in and removes. Only while a session runs
/// and its daemon lives: a trigger left while idle would be swept at the next start anyway.
/// Ok(false): nothing to cancel.
pub fn cancel() -> Result<bool, String> {
    let Some(dir) = folder() else {
        return Ok(false);
    };
    if daemon(&dir).is_none() {
        return Ok(false);
    }
    cancel_in(&dir)
}

/// `cancel` in voxtype's folder `dir`, its daemon running.
fn cancel_in(dir: &Path) -> Result<bool, String> {
    let w = word(dir).unwrap_or_default();
    if !matches!(w.as_str(), "recording" | "streaming" | "transcribing") {
        return Ok(false);
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::fs::write(dir.join("cancel"), stamp.to_string())
        .map(|()| true)
        .map_err(|e| format!("voxtype's cancel could not be written ({e})"))
}

/// voxtype's own `record start` (true) or `record stop` (false), as its help says them: SIGUSR1
/// to its daemon starts listening, SIGUSR2 stops and types what was heard. Its daemon is its
/// lockfile's pid when that is a live `voxtype` (`daemon`); none running is the reason said
/// (a key that called voxtype directly, which said nothing when it was not running).
pub fn signal(start: bool) -> Result<(), String> {
    let pid = folder()
        .as_deref()
        .and_then(daemon)
        .ok_or_else(|| "voxtype is not running".to_string())?;
    let sig = if start { libc::SIGUSR1 } else { libc::SIGUSR2 };
    // SAFETY: kill(2) on the pid its own lockfile names, checked to be voxtype just above.
    if unsafe { libc::kill(pid as libc::pid_t, sig) } == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error().to_string())
    }
}

/// The running daemon's pid: its lockfile's, when that is a live `voxtype` process.
fn daemon(folder: &Path) -> Option<u32> {
    let pid: u32 = std::fs::read_to_string(folder.join("voxtype.lock"))
        .ok()?
        .trim()
        .parse()
        .ok()
        .filter(|pid| *pid > 1)?;
    let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    (comm.trim() == "voxtype").then_some(pid)
}

/// The state the folder says now, given the one shown before (kept through a half-done
/// rewrite). A word voxtype never writes is idle, said once per word (`unknown`); a word
/// other than idle with no daemon running is a dead daemon's: idle.
fn state(folder: &Path, before: State, unknown: &mut BTreeSet<String>) -> State {
    let Some(w) = word(folder) else {
        return before;
    };
    if w.is_empty() {
        return State::Idle;
    }
    let s = parse(&w).unwrap_or_else(|| {
        if unknown.insert(w.clone()) {
            log::warn!("dictation: voxtype's state {w:?} is not one kestrel knows: idle");
        }
        State::Idle
    });
    if s != State::Idle && daemon(folder).is_none() {
        return State::Idle;
    }
    s
}

/// The last session's end in the folder (None: no file, or not one).
fn last_end(folder: &Path) -> Option<(Option<Ended>, u64)> {
    outcome(&std::fs::read_to_string(folder.join(OUTCOME)).ok()?)
}

/// A frame's bytes (`AudioFrame`, 16 bytes in native order).
const FRAME: usize = 16;

/// Frames (10 ms each) to a level reading: 40 ms, 25 readings a second.
const PER_READING: u32 = 4;

/// The microphone's level as the daemon sends it (`audio.sock`), while it records: the frames
/// read so far, the loudest peak of this reading's.
struct Listening {
    sock: tokio::net::UnixStream,
    buf: Vec<u8>,
    frames: u32,
    peak: f32,
}

impl Listening {
    /// Connected to the daemon's level socket in `folder` (None: it has none, an older or a
    /// stopping daemon; the island then shows the microphone without its level).
    async fn open(folder: &Path) -> Option<Listening> {
        match tokio::net::UnixStream::connect(folder.join(SOCKET)).await {
            Ok(sock) => Some(Listening {
                sock,
                buf: Vec::with_capacity(4 * FRAME),
                frames: 0,
                peak: 0.0,
            }),
            Err(e) => {
                log::warn!("dictation: voxtype's level socket can't be read: {e}");
                None
            }
        }
    }

    /// What has come in since the socket was readable: the readings it completes (the last
    /// one is the newest), and whether the socket is still open.
    fn take(&mut self, readings: &mut Vec<f32>) -> bool {
        let mut chunk = [0u8; 64 * FRAME];
        loop {
            match self.sock.try_read(&mut chunk) {
                Ok(0) => return false,
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => {
                    log::warn!("dictation: voxtype's level socket failed: {e}");
                    return false;
                }
            }
        }
        let (frames, _) = self.buf.as_chunks::<FRAME>();
        let whole = frames.len() * FRAME;
        for f in frames {
            let at = |i: usize| f32::from_ne_bytes([f[i], f[i + 1], f[i + 2], f[i + 3]]);
            let (min, max) = (at(4), at(8));
            self.peak = self.peak.max(min.abs()).max(max.abs());
            self.frames += 1;
            if self.frames == PER_READING {
                readings.push(crate::meters::shown(self.peak.min(1.0)));
                self.frames = 0;
                self.peak = 0.0;
            }
        }
        self.buf.drain(..whole);
        true
    }
}

/// Until the level socket (if open) is readable.
async fn readable(l: &Option<Listening>) -> std::io::Result<()> {
    match l {
        Some(l) => l.sock.readable().await,
        None => std::future::pending().await,
    }
}

/// Dictation's state now, then every change, its level while it listens, and each session's
/// end worth saying.
pub fn stream() -> impl Stream<Item = Event> {
    crate::stream::channel(8, async |mut out| {
        let Some(folder) = folder() else {
            log::error!("dictation: XDG_RUNTIME_DIR is not set; its state can't be read");
            return std::future::pending::<()>().await;
        };
        let Some(runtime) = folder.parent().map(Path::to_path_buf) else {
            return;
        };
        let Ok(ino) = inotify::Inotify::init() else {
            log::error!("dictation: inotify can't be had; its state can't be watched");
            return;
        };
        let mut watches = ino.watches();
        // The folder: the state rewritten in place, renamed in, removed; the outcome renamed
        // in. Until voxtype has made it (never run since boot), the runtime folder, for the
        // folder's making.
        let in_folder = inotify::WatchMask::MODIFY
            | inotify::WatchMask::CLOSE_WRITE
            | inotify::WatchMask::MOVED_TO
            | inotify::WatchMask::DELETE
            | inotify::WatchMask::DELETE_SELF;
        let for_folder = inotify::WatchMask::CREATE | inotify::WatchMask::ONLYDIR;
        let voxtype = OsStr::new("voxtype");
        let mut watched = watches.add(&folder, in_folder).ok();
        let mut made = None;
        if watched.is_none() {
            made = watches.add(&runtime, for_folder).ok();
            // Made between the two: never missed.
            if let Ok(w) = watches.add(&folder, in_folder) {
                watched = Some(w);
                if let Some(m) = made.take() {
                    let _ = watches.remove(m);
                }
            }
        }
        let Ok(mut events) = ino.into_event_stream([0u8; 1024]) else {
            return;
        };
        let mut unknown = BTreeSet::new();
        // Only the state at start is sent: a stale word with its daemon gone is idle already.
        let mut now = state(&folder, State::Idle, &mut unknown);
        let mut shown: Option<State> = None;
        // The end there at start was before kestrel: never said.
        let mut said = last_end(&folder).map_or(0, |(_, at)| at);
        let mut listening: Option<Listening> = None;
        let mut readings = Vec::new();
        loop {
            if shown != Some(now) {
                log::info!("dictation: {now:?}");
                shown = Some(now);
                let pid = (now != State::Idle).then(|| daemon(&folder)).flatten();
                let status = Status {
                    state: now,
                    daemon: pid,
                };
                if out.send(Event::State(status)).await.is_err() {
                    return;
                }
                // It listens: the microphone's level from the daemon's socket, from nothing.
                listening = None;
                if now == State::Recording {
                    listening = Listening::open(&folder).await;
                    if out.send(Event::Level(0.0)).await.is_err() {
                        return;
                    }
                }
            }
            // While it dictates, the daemon's end is watched (gone already: at once).
            let pid = (now != State::Idle).then(|| daemon(&folder)).flatten();
            let exit = async {
                match pid {
                    Some(pid) => crate::hyprland::process_exit_logged(pid, "dictation").await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                () = exit => now = State::Idle,
                r = readable(&listening) => {
                    let open = r.is_ok()
                        && listening.as_mut().is_some_and(|l| l.take(&mut readings));
                    if !open {
                        listening = None;
                    }
                    // The newest reading: one behind is already old.
                    if let Some(v) = readings.pop()
                        && out.send(Event::Level(v)).await.is_err()
                    {
                        return;
                    }
                    readings.clear();
                }
                e = events.next() => {
                    let Some(Ok(e)) = e else { return };
                    let gone = e.mask.contains(inotify::EventMask::IGNORED);
                    if gone && Some(&e.wd) == watched.as_ref() {
                        // The folder went: watch for it again.
                        watched = None;
                        made = watches.add(&runtime, for_folder).ok();
                    }
                    if Some(&e.wd) == made.as_ref() && e.name.as_deref() != Some(voxtype) {
                        // Something else made in the runtime folder.
                        continue;
                    }
                    if watched.is_none() && let Ok(w) = watches.add(&folder, in_folder) {
                        watched = Some(w);
                        if let Some(m) = made.take() {
                            let _ = watches.remove(m);
                        }
                    }
                    let name = e.name.as_deref().filter(|_| Some(&e.wd) == watched.as_ref());
                    // A session's end renamed in: said once, if newer than the last said.
                    if name == Some(OsStr::new(OUTCOME)) {
                        if let Some((ended, at)) = last_end(&folder).filter(|(_, at)| *at > said) {
                            said = at;
                            if let Some(ended) = ended {
                                log::info!("dictation: ended {ended:?}");
                                if out.send(Event::Ended(ended)).await.is_err() {
                                    return;
                                }
                            }
                        }
                        continue;
                    }
                    // The other files' own events (the staged siblings, the socket, the pid)
                    // say nothing.
                    if name.is_some_and(|n| n != OsStr::new(STATE)) {
                        continue;
                    }
                    now = state(&folder, now, &mut unknown);
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    /// A session under way gets voxtype's cancel trigger (a time in nanoseconds, as its own
    /// `record cancel` writes); an idle daemon gets none (it would be swept unread).
    #[test]
    fn a_running_session_gets_voxtypes_cancel() {
        let dir = std::env::temp_dir().join(format!("kestrel-vox-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        std::fs::write(dir.join("state"), "idle").unwrap();
        assert_eq!(super::cancel_in(&dir), Ok(false));
        assert!(!dir.join("cancel").exists());
        std::fs::write(dir.join("state"), "recording").unwrap();
        assert_eq!(super::cancel_in(&dir), Ok(true));
        let stamp = std::fs::read_to_string(dir.join("cancel")).unwrap();
        assert!(stamp.parse::<u128>().is_ok_and(|n| n > 0), "{stamp}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    use super::*;

    /// voxtype's words, as its daemon writes them (no newline), and as a hand-written file
    /// might hold them.
    #[test]
    fn voxtype_s_words() {
        assert_eq!(parse("idle"), Some(State::Idle));
        assert_eq!(parse("recording"), Some(State::Recording));
        assert_eq!(parse("streaming"), Some(State::Recording));
        assert_eq!(parse("transcribing\n"), Some(State::Transcribing));
        assert_eq!(parse("stopped"), None);
    }
}
