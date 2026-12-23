//! `kestrel <command>` talks to the running shell over `$XDG_RUNTIME_DIR/kestrel.sock`, one
//! line a connection. Each line is read here, on the socket's task, by `api::parse`, the one
//! place a command is read: a line that is none is answered `error: <why> (one of …)` and goes
//! no further. Otherwise:
//! - a command (`toggle <panel>`, `volume up`, …) is handed to the shell and answered `ok`
//!   (a key binding's command never waits on the UI thread);
//! - a question is numbered, handed to the shell and answered on this connection once the
//!   shell has the answer (`answer`): `share-pick <json>` (the choice, when it is made),
//!   `dmenu <json>`, `wallpaper …`, `q <what>` (desktop state for agents) and
//!   `mcp <tool> <json>` (an agent's tool call, from `kestrel mcp`, `app::query`);
//! - `health` is answered here with the services' health table, `agent event <json>` (an
//!   agent's hook) handed to `services::agents`, and `agent answer` passed on to the prompt
//!   process (below);
//! - `subscribe <topic…> [--json]` keeps the connection: the shell sends each topic's rows,
//!   then a line for every change (`api::event`), written here by a task of its own
//!   (`stream_out`), coalescing bursts and letting go of a client that stops reading.
//!
//! The prompt process has a socket of its own, `$XDG_RUNTIME_DIR/kestrel-prompt.sock`, for
//! the one question only it may answer: `agent approve <seconds> <hook json>` (an AI agent's
//! tool call, panels::approve), answered with Claude Code's decision JSON or nothing; and
//! `agent answer` (the card given the keyboard, or no longer), answered `ok` or `error: <why>`.
//! A question for the prompt never goes through the shell (docs/ARCHITECTURE.md, Stability):
//! `agent answer` sent to the shell's socket is only passed on to the prompt's.

use crate::api::Request;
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

/// The questions whose asker is watched while they wait (an agent's tool call, `mcp …`, which
/// keeps its connection open until answered), each told when its asker goes (`asker_gone`).
type Askers = std::sync::Mutex<std::collections::HashMap<u64, std::sync::Arc<tokio::sync::Notify>>>;
static ASKERS: std::sync::LazyLock<Askers> = std::sync::LazyLock::new(Default::default);

/// Whether question `id` still waits for its answer (its asker is there to read it).
pub fn waiting(id: u64) -> bool {
    WAITING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .contains_key(&id)
}

/// Done when watched question `id`'s asker has gone (closed its connection, or the wait for the
/// answer ended); at once for a question not watched or already gone.
pub async fn asker_gone(id: u64) {
    let told = ASKERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&id)
        .cloned();
    if let Some(n) = told {
        n.notified().await;
    }
}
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

/// Exit statuses of a command sent (as `kestrel q` and `kestrel-msg` have them).
pub const EXIT_ERROR: i32 = 1;
pub const EXIT_NOT_RUNNING: i32 = 2;

/// Sends a command to a running kestrel and prints its answer: nothing for `ok`, an
/// `error: …` on standard error, anything else (a table, a choice) on standard output. The
/// exit status that says how it went: 0, `EXIT_ERROR`, or `EXIT_NOT_RUNNING`.
pub fn send(cmd: &str) -> i32 {
    let Some(reply) = ask(cmd) else {
        return EXIT_NOT_RUNNING;
    };
    let reply = reply.trim_end();
    if reply.starts_with("error: ") {
        eprintln!("{reply}");
        return EXIT_ERROR;
    }
    if !reply.is_empty() && reply != "ok" {
        println!("{reply}");
    }
    0
}

/// The socket at `path`, bound: a socket file nobody answers on (left by a run that crashed)
/// is taken over; one a live process holds, or one that can't be told either way, never is.
async fn claim(path: &std::path::Path) -> Result<UnixListener, String> {
    match UnixStream::connect(path).await {
        Ok(_) => {
            return Err(format!(
                "{} is held by another live process",
                path.display()
            ));
        }
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::NotFound
            ) => {}
        Err(e) => {
            return Err(format!(
                "{} can't be told stale or held ({e}), so it is not taken",
                path.display()
            ));
        }
    }
    let _ = std::fs::remove_file(path);
    UnixListener::bind(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// An agent's call (`mcp …`) named by the process that sent it, `@<pid> …` from the kernel's
/// word (`peer`), whatever it wrote first; with no pid known, named by no one.
fn caller_named(r: Request, peer: Option<i32>) -> Request {
    let Request::Ask(crate::api::Question::Mcp(line)) = r else {
        return r;
    };
    let line = line.trim();
    let call = match line.strip_prefix('@') {
        Some(rest) => rest
            .split_once(' ')
            .map_or("", |(_, call)| call.trim_start()),
        None => line,
    };
    let named = match peer.filter(|p| *p > 0) {
        Some(pid) => format!("@{pid} {call}"),
        None => call.to_string(),
    };
    Request::Ask(crate::api::Question::Mcp(named))
}

/// What the socket hands the shell: a command, a question by its number (`answer`), or a
/// subscriber.
#[derive(Clone, Debug)]
pub enum Incoming {
    /// A command, and when its sender started (`api::stamp`), if it said.
    Do(crate::api::Command, Option<std::time::Instant>),
    Ask(u64, crate::api::Question),
    Subscribe(crate::api::event::Subscriber),
}

fn listen() -> impl Stream<Item = Incoming> {
    kestrel_runtime::stream::channel(8, async |mut out| {
        let path = socket();
        let listener = match claim(&path).await {
            Ok(l) => l,
            Err(why) => {
                log::error!("ipc: {why}; IPC disabled for this kestrel");
                std::future::pending::<()>().await;
                return;
            }
        };
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                continue;
            };
            // Who asks, from the kernel (SO_PEERCRED), never from what it writes: an agent's
            // call is named by it (`app::query::Agent`).
            let peer = stream.peer_cred().ok().and_then(|c| c.pid());
            let (r, mut w) = stream.into_split();
            let mut line = String::new();
            let mut r = BufReader::new(r);
            if r.read_line(&mut line).await.is_err() {
                continue;
            }
            // When its sender started (kestrel-msg's stamp), for the key's time to light.
            let (sent, cmd) = crate::api::stamp(line.trim());
            // KESTREL_TRACE: the read, with the wall clock (a sender's own time lines up).
            // Its first two words only: an agent's JSON or a query never reaches a log.
            if kestrel_scene::tracing() {
                let wall = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default();
                log::info!(
                    "{:.1} ipc read at {:.3}{}: {}",
                    kestrel_scene::trace_ms(),
                    wall.as_secs_f64(),
                    sent.map_or_else(String::new, |s| format!(
                        ", {:.2} ms after its sender started",
                        s.elapsed().as_secs_f64() * 1e3
                    )),
                    verb(cmd)
                );
            }
            let reply = match crate::api::parse(cmd).map(|r| caller_named(r, peer)) {
                Err(why) => format!("error: {why}\n"),
                Ok(Request::Do(c)) => {
                    let _ = out.send(Incoming::Do(c, sent)).await;
                    "ok\n".into()
                }
                // Answered here, from the services' own registry and the time-to-light
                // histogram (`latency`): it changes nothing in the app and must answer even
                // while the app is busy.
                Ok(Request::Health) => format!(
                    "{}{}\n{}{}\n{}",
                    crate::services::health::process_table(),
                    crate::services::health::table(),
                    crate::lua::health(),
                    crate::latency::table(),
                    crate::latency::hangs_table()
                ),
                // An agent's hook: kept by the agents service, which reads again
                // (`services::agents::push`); the app hears of it through that stream only.
                Ok(Request::AgentEvent(json)) => {
                    match crate::services::agents::parse_event(&json) {
                        Ok(e) => {
                            crate::services::agents::push(e);
                            "ok\n".into()
                        }
                        Err(e) => format!("error: agent event: {e}\n"),
                    }
                }
                // A session's statusline: kept by the agents service, which reads again.
                Ok(Request::AgentStatus(json)) => {
                    match crate::services::agents::parse_usage(&json) {
                        Ok(u) => {
                            crate::services::agents::push_usage(u);
                            "ok\n".into()
                        }
                        Err(e) => format!("error: agent status: {e}\n"),
                    }
                }
                // The approval card is the prompt process's: passed on to its socket here, on
                // this task, and its reply passed back (`kestrel agent answer` itself goes
                // there directly).
                Ok(Request::AgentAnswer) => format!("{}\n", agent_answer().await),
                // Kept open: the shell sends this subscriber's lines into its queue (its first
                // ones, the snapshots, before anything else can happen), and a task of its own
                // writes them.
                Ok(Request::Subscribe {
                    topics,
                    json,
                    agent,
                }) => {
                    let (tx, rx) = tokio::sync::mpsc::channel(crate::api::event::QUEUE);
                    let overflow = std::sync::Arc::new(tokio::sync::Notify::new());
                    let sub = crate::api::event::Subscriber {
                        topics,
                        agent,
                        tx,
                        overflow: overflow.clone(),
                    };
                    let _ = out.send(Incoming::Subscribe(sub)).await;
                    tokio::spawn(stream_out(r.into_inner(), w, rx, overflow, json));
                    continue;
                }
                Ok(Request::Ask(q)) => {
                    // Numbered, handed to the app, and answered on this connection when the
                    // answer is there (`answer`), without holding up other commands.
                    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let (tx, rx) = tokio::sync::oneshot::channel();
                    WAITING
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .insert(id, tx);
                    // An agent's tool call keeps its connection open while it waits: its asker
                    // going (the agent cancelled it, or ended) is watched, so a card the shell
                    // shows for it goes too (`app::query`). Other askers close their writing
                    // side at once, so theirs is not.
                    let watched = matches!(q, crate::api::Question::Mcp(_));
                    let gone = std::sync::Arc::new(tokio::sync::Notify::new());
                    if watched {
                        ASKERS
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .insert(id, gone.clone());
                    }
                    let _ = out.send(Incoming::Ask(id, q)).await;
                    tokio::spawn(async move {
                        use tokio::io::AsyncReadExt;
                        let answer = async {
                            tokio::time::timeout(ANSWER_WITHIN, rx)
                                .await
                                .ok()
                                .and_then(Result::ok)
                        };
                        let mut rest = [0u8; 64];
                        let text = if watched {
                            tokio::select! {
                                a = answer => a,
                                // Anything read is its asker closing: it sends nothing more.
                                _ = r.read(&mut rest) => None,
                            }
                        } else {
                            answer.await
                        };
                        WAITING
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .remove(&id);
                        if ASKERS
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .remove(&id)
                            .is_some()
                        {
                            gone.notify_one();
                        }
                        let _ = w
                            .write_all(format!("{}\n", text.unwrap_or_default()).as_bytes())
                            .await;
                    });
                    continue;
                }
            };
            let _ = w.write_all(reply.as_bytes()).await;
        }
    })
}

/// How long a client that stopped reading gets to take its last lines.
const LAST_LINES_WITHIN: std::time::Duration = std::time::Duration::from_secs(1);

/// Why a subscriber's lines stopped.
enum Stop {
    /// The client went.
    Gone,
    /// Its queue filled: what was left of the line being written.
    Overflow(Vec<u8>),
}

/// `line` written, or why not: the client went, or fell so far behind that its queue filled
/// while this waited for it to read.
async fn put(
    w: &mut tokio::net::unix::OwnedWriteHalf,
    line: &[u8],
    overflow: &tokio::sync::Notify,
) -> Result<(), Stop> {
    let mut at = 0;
    while at < line.len() {
        tokio::select! {
            biased;
            () = overflow.notified() => return Err(Stop::Overflow(line[at..].to_vec())),
            n = w.write(&line[at..]) => match n {
                Ok(0) | Err(_) => return Err(Stop::Gone),
                Ok(n) => at += n,
            },
        }
    }
    Ok(())
}

/// Resolves when the client has closed its connection. Anything it sends is ignored; a client
/// that only closed its writing side keeps its subscription.
async fn closed(r: &tokio::net::unix::OwnedReadHalf) {
    use tokio::io::Interest;
    let mut buf = [0u8; 256];
    loop {
        if r.ready(Interest::READABLE).await.is_err() {
            return;
        }
        match r.try_read(&mut buf) {
            Ok(0) => {
                // Its writing side closed: gone altogether, or still reading.
                let gone = r
                    .ready(Interest::WRITABLE)
                    .await
                    .map_or(true, |w| w.is_write_closed());
                if gone {
                    return;
                }
                std::future::pending::<()>().await;
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(_) => return,
        }
    }
}

/// A subscriber's lines, written as they come from the shell: a line of a coalesced kind (a
/// read's rows, the focused window's title) at most once per `COALESCE`, the newest held
/// until then; when its queue fills it is sent `overflow` (after the line being written) and
/// let go; it ends when the client goes.
async fn stream_out(
    r: tokio::net::unix::OwnedReadHalf,
    mut w: tokio::net::unix::OwnedWriteHalf,
    mut rx: tokio::sync::mpsc::Receiver<crate::api::event::Out>,
    overflow: std::sync::Arc<tokio::sync::Notify>,
    json: bool,
) {
    use crate::api::event::{COALESCE, Out, overflow_line};
    use tokio::time::Instant;
    let mut sent: std::collections::HashMap<&'static str, Instant> = Default::default();
    // Lines held back by `COALESCE`: their key, when they are due, the line.
    let mut held: Vec<(&'static str, Instant, Out)> = Vec::new();
    let gone = closed(&r);
    tokio::pin!(gone);
    let stop = 'lines: loop {
        let due = held.iter().map(|h| h.1).min();
        let ready: Vec<Out> = tokio::select! {
            biased;
            () = overflow.notified() => break Stop::Overflow(Vec::new()),
            () = &mut gone => break Stop::Gone,
            () = tokio::time::sleep_until(due.unwrap_or_else(Instant::now)), if due.is_some() => {
                let now = Instant::now();
                let (now_due, later): (Vec<_>, Vec<_>) =
                    held.drain(..).partition(|h| h.1 <= now);
                held = later;
                now_due
                    .into_iter()
                    .map(|(key, _, out)| {
                        sent.insert(key, now);
                        out
                    })
                    .collect()
            }
            next = rx.recv() => {
                let Some(next) = next else { break Stop::Gone };
                // A paused topic: nothing of it held back goes out after the pause.
                if let Out::Paused(q, _) = &next {
                    let q = *q;
                    held.retain(|h| h.2.topic() != q);
                }
                if let Some(key) = next.key() {
                    let now = Instant::now();
                    if let Some(h) = held.iter_mut().find(|h| h.0 == key) {
                        h.2 = next;
                        continue;
                    }
                    if let Some(at) = sent.get(key).copied()
                        && now < at + COALESCE
                    {
                        held.push((key, at + COALESCE, next));
                        continue;
                    }
                    sent.insert(key, now);
                }
                vec![next]
            }
        };
        for out in ready {
            if let Err(stop) = put(&mut w, out.line(json).as_bytes(), &overflow).await {
                break 'lines stop;
            }
        }
    };
    if let Stop::Overflow(rest) = stop {
        // What the client can still take within a second: the end of the line it was given,
        // and why nothing more comes. Then it is let go (the shell's side already was).
        let _ = tokio::time::timeout(LAST_LINES_WITHIN, async {
            w.write_all(&rest).await?;
            w.write_all(overflow_line(json).as_bytes()).await
        })
        .await;
    }
}

/// A command's first two words ("toggle launcher"), what the trace says of it.
pub fn verb(cmd: &str) -> String {
    cmd.split_whitespace().take(2).collect::<Vec<_>>().join(" ")
}

pub fn subscription() -> Subscription<Incoming> {
    Subscription::run(listen)
}

/// The prompt process's socket (`KESTREL_PROMPT_SOCKET` overrides it).
pub fn prompt_socket() -> PathBuf {
    if let Some(p) = std::env::var_os("KESTREL_PROMPT_SOCKET") {
        return PathBuf::from(p);
    }
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
    dir.join("kestrel-prompt.sock")
}

/// The longest wait an approval may ask for, and the default.
pub const APPROVE_MAX: std::time::Duration = std::time::Duration::from_secs(3600);
pub const APPROVE_DEFAULT: std::time::Duration = std::time::Duration::from_secs(120);

/// The largest question the prompt socket reads (a Write's whole content comes with it).
const QUESTION_MAX: u64 = 8 << 20;

/// Asks the prompt process to approve an agent's tool call (`hook`: the hook's JSON, on one
/// line) and waits up to `within` for the answer: Claude Code's decision JSON, or none (no
/// prompt process, no answer in time, dismissed).
pub fn approve(hook: &str, within: std::time::Duration) -> Option<String> {
    use std::io::{Read, Write};
    let mut s = std::os::unix::net::UnixStream::connect(prompt_socket()).ok()?;
    s.set_read_timeout(Some(within + std::time::Duration::from_secs(5)))
        .ok()?;
    s.write_all(format!("agent approve {} {hook}\n", within.as_secs()).as_bytes())
        .ok()?;
    // The write side stays open: the prompt process takes it closing as this asker gone (the
    // agent stopped waiting), and drops the card.
    let mut reply = String::new();
    s.read_to_string(&mut reply).ok()?;
    let reply = reply.trim();
    (!reply.is_empty()).then(|| reply.to_string())
}

/// The line that gives the approval card the keyboard, or takes it back, on the prompt socket.
const ANSWER_LINE: &str = "agent answer";

/// How long `agent answer` waits for the prompt process's reply.
const ANSWER_REPLY_WITHIN: std::time::Duration = std::time::Duration::from_secs(2);

/// `kestrel agent answer`: the prompt process gives the approval card the keyboard, or takes it
/// back. Its reply: `ok`, or `error: <why>` (no tool call waits, the prompt process is not
/// running or did not answer). Blocking (the command line's, and the shell's socket task through
/// `spawn_blocking`).
pub fn agent_answer_now() -> String {
    answer_line(ANSWER_LINE)
}

/// `line` (`agent answer`, with or without a session) sent on the prompt socket, and its reply.
/// Blocking.
fn answer_line(line: &str) -> String {
    use std::io::{Read, Write};
    let reply = (|| {
        let mut s = std::os::unix::net::UnixStream::connect(prompt_socket())
            .map_err(|_| "the prompt process (kestrel prompt) is not running".to_string())?;
        s.set_read_timeout(Some(ANSWER_REPLY_WITHIN))
            .and_then(|()| s.set_write_timeout(Some(ANSWER_REPLY_WITHIN)))
            .and_then(|()| s.write_all(format!("{line}\n").as_bytes()))
            .map_err(|e| e.to_string())?;
        let mut reply = String::new();
        s.read_to_string(&mut reply)
            .map_err(|_| "the prompt process did not answer".to_string())?;
        Ok::<_, String>(reply.trim().to_string())
    })();
    reply.unwrap_or_else(|e| format!("error: {e}"))
}

/// The agent triage run come to session `session` (`app::attention::Run`): the prompt process
/// shows the newest tool call it asks and gives that card the keyboard (A allows, D denies),
/// never taking it back. Its reply: `ok`, or `error: <why>` (none from that session waits: the
/// agent asks in its terminal). Off the async task that asks.
pub async fn agent_answer_for(session: String) -> String {
    // One word on one line: a session id never holds a space (a UUID, `herdr:<pane>`).
    if session.is_empty() || session.contains(char::is_whitespace) {
        return "error: no such session".into();
    }
    tokio::task::spawn_blocking(move || answer_line(&format!("{ANSWER_LINE} {session}")))
        .await
        .unwrap_or_else(|e| format!("error: {e}"))
}

/// `agent_answer_now`, off the async task that asks.
async fn agent_answer() -> String {
    tokio::task::spawn_blocking(agent_answer_now)
        .await
        .unwrap_or_else(|e| format!("error: {e}"))
}

/// What the prompt socket hands the prompt process.
#[derive(Clone, Debug)]
pub enum Approval {
    /// A tool call to approve: its number (`answer`) and the hook's JSON.
    Ask { id: u64, hook: String },
    /// The question ended unanswered: the wait ran out or the asker went.
    Gone(u64),
    /// `agent answer`: the card's keyboard granted or taken back; with a session (the triage
    /// run's `agent answer <session>`), that session's card shown and given it. Replied to by
    /// its number (`answer`) with `ok` or `error: <why>`.
    Answer(u64, Option<String>),
}

fn listen_approvals() -> impl Stream<Item = Approval> {
    kestrel_runtime::stream::channel(8, async |out| {
        let path = prompt_socket();
        let listener = match claim(&path).await {
            Ok(l) => l,
            Err(why) => {
                log::error!("ipc: {why}; agent approvals are not taken by this prompt process");
                std::future::pending::<()>().await;
                return;
            }
        };
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                continue;
            };
            tokio::spawn(approval(stream, out.clone()));
        }
    })
}

/// One asker on the prompt socket: its question handed on, then the answer, the wait running
/// out or the asker going, whichever is first.
async fn approval(stream: UnixStream, mut out: futures::channel::mpsc::Sender<Approval>) {
    use tokio::io::AsyncReadExt;
    let (r, mut w) = stream.into_split();
    let mut r = BufReader::new(r.take(QUESTION_MAX));
    let mut line = String::new();
    if r.read_line(&mut line).await.is_err() {
        return;
    }
    // `agent answer`, or `agent answer <session>` (the triage run's).
    let asked = line.trim();
    let answer = if asked == ANSWER_LINE {
        Some(None)
    } else {
        asked
            .strip_prefix(ANSWER_LINE)
            .and_then(|rest| rest.strip_prefix(' '))
            .map(|session| Some(session.trim().to_string()))
    };
    if let Some(session) = answer {
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let (tx, rx) = tokio::sync::oneshot::channel();
        WAITING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(id, tx);
        let _ = out.send(Approval::Answer(id, session)).await;
        let reply = tokio::time::timeout(ANSWER_REPLY_WITHIN, rx).await;
        WAITING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&id);
        let reply = match reply {
            Ok(Ok(r)) => r,
            _ => "error: the prompt process did not answer".to_string(),
        };
        let _ = w.write_all(format!("{reply}\n").as_bytes()).await;
        return;
    }
    let Some((secs, hook)) = line
        .trim()
        .strip_prefix("agent approve ")
        .and_then(|a| a.split_once(' '))
    else {
        let _ = w.write_all(b"unknown command\n").await;
        return;
    };
    let within = secs
        .parse::<u64>()
        .map_or(APPROVE_DEFAULT, std::time::Duration::from_secs)
        .min(APPROVE_MAX);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let (tx, rx) = tokio::sync::oneshot::channel();
    WAITING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(id, tx);
    let _ = out
        .send(Approval::Ask {
            id,
            hook: hook.to_string(),
        })
        .await;
    // The asker sends nothing more: anything read here is it closing.
    let mut rest = [0u8; 64];
    let text = tokio::select! {
        a = rx => a.ok(),
        () = tokio::time::sleep(within) => None,
        _ = r.read(&mut rest) => None,
    };
    WAITING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(&id);
    match text {
        Some(t) => {
            let _ = w.write_all(format!("{t}\n").as_bytes()).await;
        }
        None => {
            let _ = out.send(Approval::Gone(id)).await;
        }
    }
}

/// Agent approvals asked on the prompt socket (the prompt process only).
pub fn approvals() -> Subscription<Approval> {
    Subscription::run(listen_approvals)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An agent's call is named by the kernel's word only: what it wrote first is replaced.
    #[test]
    fn a_call_is_named_by_its_sender_never_by_its_words() {
        let mcp = |l: &str| Request::Ask(crate::api::Question::Mcp(l.into()));
        assert_eq!(
            caller_named(mcp("@1 open {}"), Some(42)),
            mcp("@42 open {}")
        );
        assert_eq!(caller_named(mcp("open {}"), Some(42)), mcp("@42 open {}"));
        assert_eq!(caller_named(mcp("@1 open {}"), None), mcp("open {}"));
        assert_eq!(caller_named(Request::Health, Some(42)), Request::Health);
    }
    use crate::api::Query;
    use crate::api::event::{Event, Hub, Kind, Subscriber};
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::io::AsyncBufReadExt;

    fn rt() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    /// A subscriber on one end of a socket pair, its lines written by `stream_out`; the other
    /// end is the client's.
    fn subscriber(
        hub: &Hub,
        topics: &[Query],
        queue: usize,
    ) -> (UnixStream, tokio::task::JoinHandle<()>) {
        let (shell, client) = UnixStream::pair().unwrap();
        let (r, w) = shell.into_split();
        let (tx, rx) = tokio::sync::mpsc::channel(queue);
        let overflow = Arc::new(tokio::sync::Notify::new());
        hub.subscribe(
            Subscriber {
                topics: topics.to_vec(),
                agent: false,
                tx,
                overflow: overflow.clone(),
            },
            |_| Ok(Vec::new()),
        );
        (client, tokio::spawn(stream_out(r, w, rx, overflow, true)))
    }

    fn window(title: &str) -> Event {
        Event::Window {
            class: "kitty".into(),
            title: title.into(),
        }
    }

    async fn next_line(r: &mut BufReader<UnixStream>) -> serde_json::Value {
        let mut line = String::new();
        tokio::time::timeout(Duration::from_secs(2), r.read_line(&mut line))
            .await
            .expect("a line in time")
            .unwrap();
        serde_json::from_str(&line).unwrap()
    }

    #[test]
    fn a_title_storm_reaches_a_subscriber_as_its_first_and_newest_lines() {
        rt().block_on(async {
            let hub = Hub::new();
            let (client, _task) = subscriber(&hub, &[Query::Windows], 256);
            let mut client = BufReader::new(client);
            assert_eq!(next_line(&mut client).await["snapshot"], true);
            for i in 0..50 {
                hub.emit(Kind::Window, || window(&format!("t{i}")));
            }
            let first = next_line(&mut client).await;
            assert_eq!(first["title"], "t0");
            let newest = next_line(&mut client).await;
            assert_eq!(newest["title"], "t49", "the rest held and replaced");
            // Nothing else came.
            let mut line = String::new();
            let more =
                tokio::time::timeout(Duration::from_millis(300), client.read_line(&mut line)).await;
            assert!(more.is_err(), "{line}");
        });
    }

    #[test]
    fn one_that_stops_reading_gets_overflow_and_is_let_go() {
        rt().block_on(async {
            let hub = Hub::new();
            let (client, task) = subscriber(&hub, &[Query::Power], 4);
            // The writer has not run: its queue (the snapshot and three more) fills.
            for p in 0..10 {
                hub.emit(Kind::Battery, || Event::Battery { percent: p });
            }
            assert_eq!(hub.subscribers(), 0);
            let mut all = String::new();
            let mut client = BufReader::new(client);
            tokio::time::timeout(Duration::from_secs(3), async {
                while client.read_line(&mut all).await.unwrap() > 0 {}
            })
            .await
            .expect("let go");
            assert_eq!(all.lines().last(), Some("{\"event\":\"overflow\"}"));
            task.await.unwrap();
        });
    }

    #[test]
    fn a_client_that_closes_is_let_go_and_one_that_only_stops_writing_is_not() {
        rt().block_on(async {
            let hub = Hub::new();
            let (client, task) = subscriber(&hub, &[Query::Power], 256);
            drop(client);
            tokio::time::timeout(Duration::from_secs(2), task)
                .await
                .expect("ended")
                .unwrap();
            hub.sweep();
            assert_eq!(hub.subscribers(), 0);

            let (client, task) = subscriber(&hub, &[Query::Power], 256);
            let (r, mut w) = client.into_split();
            w.shutdown().await.unwrap();
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert!(!task.is_finished());
            hub.emit(Kind::Battery, || Event::Battery { percent: 7 });
            let mut r = BufReader::new(r);
            let mut line = String::new();
            r.read_line(&mut line).await.unwrap();
            assert!(line.contains("\"snapshot\":true"), "{line}");
            line.clear();
            r.read_line(&mut line).await.unwrap();
            assert!(line.contains("\"percent\":7"), "{line}");
        });
    }
}
