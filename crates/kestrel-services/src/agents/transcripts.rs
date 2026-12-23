//! Each session's transcript, read from its end: its title, its last tool call and its background agents.

use super::*;

// --- Transcripts ---------------------------------------------------------------------------------

/// The most of a transcript read, from its end: enough for its last few lines whatever a tool
/// returned (a file read can be one line of a few hundred KiB).
const TAIL: u64 = 256 * 1024;

/// A background agent whose transcript has not been written for this long is not shown (its
/// session was stopped under it, and it never wrote its end).
const AGENT_STALE: Duration = Duration::from_secs(30 * 60);

/// Where session `s`'s transcripts are in Claude Code folder `config`: its project's folder of
/// them, and its background agents' folder.
fn transcript_paths(s: &Session, config: &Path) -> Option<(PathBuf, PathBuf)> {
    if s.cwd.as_os_str().is_empty() || s.id.is_empty() {
        return None;
    }
    let project = config.join("projects").join(encoded(&s.cwd));
    let agents = project.join(&s.id).join("subagents");
    Some((project, agents))
}

/// Which of the Claude Code folders `dirs` holds session `s`'s transcript, if one does.
pub(super) fn transcript_home(s: &Session, dirs: &[PathBuf]) -> Option<PathBuf> {
    dirs.iter()
        .find(|d| {
            transcript_paths(s, d).is_some_and(|(p, _)| p.join(format!("{}.jsonl", s.id)).is_file())
        })
        .cloned()
}

/// The folders to watch for session `s`'s transcripts (in Claude Code folder `config`), with
/// what to watch for: its own being written, its agents' folder appearing, and its agents'
/// transcripts being made or written.
pub(super) fn transcript_dirs(s: &Session, config: &Path) -> Vec<(PathBuf, inotify::WatchMask)> {
    use inotify::WatchMask as M;
    let Some((project, agents)) = transcript_paths(s, config) else {
        return Vec::new();
    };
    let own = project.join(&s.id);
    let mut v = vec![(project, M::MODIFY)];
    if agents.is_dir() {
        v.push((agents, M::MODIFY | M::CREATE));
    } else {
        v.push((own, M::CREATE));
    }
    v.retain(|(p, _)| p.is_dir());
    v
}

/// What the transcripts said, kept between snapshots: each session's titles (a transcript's
/// title lines are written once, and scroll out of its tail as the session goes on), and each
/// background agent's transcript as last read (read again only once it changed).
#[derive(Default)]
pub(super) struct Seen {
    titles: HashMap<SessionId, Titles>,
    agents: HashMap<PathBuf, AgentRead>,
    follows: HashMap<PathBuf, Followed>,
}

/// A transcript as read so far: to which byte (the end of its last whole line), and what its
/// end said. A snapshot reads only the lines added since (a working session's transcript grows
/// every second; reading its last `TAIL` each time was a tenth of the shell's samples,
/// measured 2026-12-23 with three sessions).
#[derive(Clone)]
pub(super) struct Followed {
    upto: u64,
    tail: Tail,
}

/// Transcript `path`'s end, read on from where `kept` left it (all of its last `TAIL` the
/// first time, or when it got shorter), and kept in `read` for the next snapshot.
pub(super) fn followed(path: &Path, kept: &mut Seen, read: &mut Seen) -> Tail {
    use std::io::{Read, Seek, SeekFrom};
    let before = kept.follows.remove(path);
    let Ok(mut f) = std::fs::File::open(path) else {
        return Tail::default();
    };
    let len = f.metadata().map_or(0, |m| m.len());
    let before = before.filter(|b| b.upto <= len);
    let from = before
        .as_ref()
        .map_or(0, |b| b.upto)
        .max(len.saturating_sub(TAIL));
    let mut now = before.unwrap_or(Followed {
        upto: from,
        tail: Tail::default(),
    });
    if len > now.upto {
        let mut b = Vec::new();
        let _ = f.seek(SeekFrom::Start(from));
        let _ = f.take(len - from).read_to_end(&mut b);
        // Only whole lines: one still being written is read with the next snapshot.
        if let Some(end) = b.iter().rposition(|&c| c == b'\n') {
            let (newer, message) = scan(&String::from_utf8_lossy(&b[..=end]));
            now.tail.titles.update(newer.titles);
            if newer.activity.is_some() {
                now.tail.activity = newer.activity;
            }
            if message {
                now.tail.ended = newer.ended;
            }
            now.upto = from + end as u64 + 1;
        }
    }
    let t = now.tail.clone();
    read.follows.insert(path.to_path_buf(), now);
    t
}

/// A background agent's transcript as read: its size and time then, and the agent (None:
/// its turn had ended).
pub(super) struct AgentRead {
    len: u64,
    modified: SystemTime,
    agent: Option<SubAgent>,
}

/// Fills in session `s`'s title, last tool call and background agents from its transcripts in
/// Claude Code folder `config`: what `kept` has from before, read again where the files
/// changed, all of it put in `read`. Blocking: reads the ends of a few files (a session's start
/// too, for its titles, the first time it is seen).
pub(super) fn read_transcripts(
    s: &mut Session,
    config: &Path,
    now: SystemTime,
    kept: &mut Seen,
    read: &mut Seen,
) {
    let Some((project, agents)) = transcript_paths(s, config) else {
        return;
    };
    let path = project.join(format!("{}.jsonl", s.id));
    let t = followed(&path, kept, read);
    let mut titles = kept
        .titles
        .remove(&s.id)
        .unwrap_or_else(|| titles_at_ends(&path));
    titles.update(t.titles);
    s.title = titles.newest().unwrap_or_else(|| s.name.clone());
    read.titles.insert(s.id.clone(), titles);
    s.activity = t.activity;
    s.agents = sub_agents(&agents, now, kept, read);
}

/// The background agents in `dir` still at work: those whose transcript has not ended and was
/// written lately, oldest first. A transcript of the same size and time as in `kept` is not
/// read again.
fn sub_agents(dir: &Path, now: SystemTime, kept: &mut Seen, read: &mut Seen) -> Vec<SubAgent> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut v: Vec<SubAgent> = rd
        .flatten()
        .map(|e| e.path())
        .filter_map(|p| {
            let name = p.file_name()?.to_str()?;
            let id = name
                .strip_prefix("agent-")?
                .strip_suffix(".jsonl")?
                .to_string();
            let m = p.metadata().ok()?;
            let (len, written) = (m.len(), m.modified().ok()?);
            if now.duration_since(written).unwrap_or_default() > AGENT_STALE {
                return None;
            }
            let agent = match kept.agents.remove(&p) {
                Some(r) if r.len == len && r.modified == written => {
                    if let Some(f) = kept.follows.remove(&p) {
                        read.follows.insert(p.clone(), f);
                    }
                    r.agent
                }
                _ => sub_agent(dir, &p, id, written, kept, read),
            };
            read.agents.insert(
                p,
                AgentRead {
                    len,
                    modified: written,
                    agent: agent.clone(),
                },
            );
            agent
        })
        .collect();
    v.sort_by(|a, b| a.since.cmp(&b.since).then(a.id.cmp(&b.id)));
    v
}

/// Background agent `id`, from its transcript `path` (written at `written`) and the meta file
/// beside it; None once its turn ended.
fn sub_agent(
    dir: &Path,
    path: &Path,
    id: String,
    written: SystemTime,
    kept: &mut Seen,
    read: &mut Seen,
) -> Option<SubAgent> {
    let t = followed(path, kept, read);
    if t.ended {
        return None;
    }
    let meta_path = dir.join(format!("agent-{id}.meta.json"));
    let meta = std::fs::read_to_string(&meta_path)
        .ok()
        .and_then(|m| serde_json::from_str::<serde_json::Value>(&m).ok());
    let field = |k: &str| {
        meta.as_ref()
            .and_then(|m| m.get(k))
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string()
    };
    let since = meta_path
        .metadata()
        .and_then(|m| m.modified())
        .unwrap_or(written);
    Some(SubAgent {
        description: field("description"),
        kind: field("agentType"),
        id,
        since,
        activity: t.activity,
    })
}

/// A transcript's titles, the newest of each kind: the one the user gave (`customTitle`), the
/// agent's name (`agentName`), the one the model gave (`aiTitle`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Titles([Option<String>; 3]);

impl Titles {
    const KEYS: [&str; 3] = ["customTitle", "agentName", "aiTitle"];

    /// Whether a transcript line may hold a title (only those are parsed).
    fn may_hold(line: &str) -> bool {
        line.contains("Title\"") || line.contains("\"agentName\"")
    }

    /// The titles line `v` holds, each put in if `over` or none of its kind is there yet.
    fn take(&mut self, v: &serde_json::Value, over: bool) {
        for (slot, key) in self.0.iter_mut().zip(Self::KEYS) {
            if (over || slot.is_none())
                && let Some(s) = v.get(key).and_then(|s| s.as_str())
                && !s.trim().is_empty()
            {
                *slot = Some(s.trim().to_string());
            }
        }
    }

    /// Each kind `newer` has replaces this one's.
    pub(super) fn update(&mut self, newer: Titles) {
        for (slot, n) in self.0.iter_mut().zip(newer.0) {
            if n.is_some() {
                *slot = n;
            }
        }
    }

    fn complete(&self) -> bool {
        self.0.iter().all(Option::is_some)
    }

    /// The title shown: the user's, else the agent's name, else the model's.
    pub fn newest(&self) -> Option<String> {
        self.0.iter().flatten().next().cloned()
    }
}

/// A transcript's titles from its last and first `TAIL` bytes only: Claude Code writes its
/// titles again as a session goes on (a renamed one's newest near its end), and the first near
/// its start. Measured 2026-12-16: a 1.5 GB transcript holds its model title 8,516 times, every
/// 0.5 MB or less nine times in ten, the last in its final bytes; a renamed 294 MB one its own
/// title 3,032 times, the last at 99 %. A title not in the end (a gap wider than `TAIL`) comes
/// with the next snapshot that has one (`Titles::update`). `kestrel agent approve` and the
/// shell read the same, so the card and the bar name a session alike. Both read the whole
/// transcript before: the card for each tool call, the shell at each start (1.9 GB read in
/// its first minutes with one long session).
pub(super) fn titles_at_ends(path: &Path) -> Titles {
    use std::io::Read;
    let mut t = read_tail(&tail(path, TAIL)).titles;
    if t.complete() {
        return t;
    }
    let mut head = Vec::new();
    if let Ok(f) = std::fs::File::open(path) {
        let _ = f.take(TAIL).read_to_end(&mut head);
    }
    // The start's are older: they fill only a kind the end has none of (its newest first).
    for line in String::from_utf8_lossy(&head).lines().rev() {
        if Titles::may_hold(line)
            && let Ok(v) = serde_json::from_str::<serde_json::Value>(line)
        {
            t.take(&v, false);
        }
    }
    t
}

/// What the end of a transcript says.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tail {
    /// The titles in it, the newest of each kind.
    pub titles: Titles,
    /// Its last tool call.
    pub activity: Option<Activity>,
    /// Its last turn ended (the model finished and waits; a background agent is done).
    pub ended: bool,
}

/// The end of a transcript read from its last line back: its titles, last tool call and
/// whether its last turn ended. Lines are JSON objects; one cut at the start of the tail, or
/// not JSON, is passed over.
pub fn read_tail(text: &str) -> Tail {
    scan(text).0
}

/// `read_tail`, and whether `text` held a message at all (else what it says of the last turn
/// is nothing).
fn scan(text: &str) -> (Tail, bool) {
    let mut t = Tail::default();
    // Whether the last message (the model's, or a tool's answer to it) has been seen.
    let mut last_seen = false;
    for line in text.lines().rev() {
        // Only lines that can say something are parsed (most of a transcript's bytes are
        // tools' output).
        let titled = Titles::may_hold(line);
        let message = (!last_seen || t.activity.is_none())
            && (line.contains("\"assistant\"") || line.contains("\"user\""));
        if !titled && !message {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        // Read from the end: the first of each kind is the newest.
        t.titles.take(&v, false);
        let kind = v.get("type").and_then(|k| k.as_str()).unwrap_or_default();
        if !last_seen && (kind == "assistant" || kind == "user") {
            last_seen = true;
            t.ended = kind == "assistant"
                && v.pointer("/message/stop_reason").and_then(|r| r.as_str()) == Some("end_turn");
        }
        if t.activity.is_none() && kind == "assistant" {
            let call = v
                .pointer("/message/content")
                .and_then(|c| c.as_array())
                .and_then(|c| {
                    c.iter()
                        .rev()
                        .find(|b| b.get("type").and_then(|t| t.as_str()) == Some("tool_use"))
                });
            if let Some(call) = call {
                let tool = call
                    .get("name")
                    .and_then(|n| n.as_str())
                    .unwrap_or_default()
                    .to_string();
                let input = call.get("input").cloned().unwrap_or_default();
                let at = v
                    .get("timestamp")
                    .and_then(|s| s.as_str())
                    .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                    .map_or(UNIX_EPOCH, SystemTime::from);
                t.activity = Some(Activity {
                    detail: call_detail(&tool, &input),
                    tool,
                    at,
                });
            }
        }
        if t.activity.is_some() && last_seen && t.titles.complete() {
            break;
        }
    }
    (t, last_seen)
}

/// What a tool call was given, in a few words: a command's first line, a file's name, a
/// pattern, an address's host, a task's description.
pub fn call_detail(tool: &str, input: &serde_json::Value) -> String {
    let s = |k: &str| input.get(k).and_then(|v| v.as_str()).unwrap_or_default();
    let file = |k: &str| {
        let p = s(k);
        Path::new(p)
            .file_name()
            .map_or_else(|| p.to_string(), |n| n.to_string_lossy().into_owned())
    };
    let d = match tool {
        "Bash" => s("command").to_string(),
        "Read" | "Edit" | "MultiEdit" | "Write" => file("file_path"),
        "NotebookEdit" => file("notebook_path"),
        "Grep" | "Glob" => s("pattern").to_string(),
        "WebFetch" => {
            let url = s("url");
            url.split("://")
                .nth(1)
                .and_then(|r| r.split('/').next())
                .unwrap_or(url)
                .to_string()
        }
        "WebSearch" => s("query").to_string(),
        "Agent" | "Task" => s("description").to_string(),
        "Skill" => s("skill").to_string(),
        _ => [
            "description",
            "command",
            "file_path",
            "path",
            "query",
            "pattern",
        ]
        .iter()
        .map(|k| s(k))
        .find(|v| !v.is_empty())
        .unwrap_or_default()
        .to_string(),
    };
    // Its first line, its spaces made one.
    d.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
