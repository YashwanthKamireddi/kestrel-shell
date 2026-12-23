//! Projects and their past sessions (the launcher), the processes above a session, and starting and focusing one.

use super::*;

// --- Projects and their past sessions (the launcher) --------------------------------------------

/// A project folder, with its recent Claude Code sessions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Project {
    pub name: String,
    pub dir: PathBuf,
    /// Recent sessions, newest first: (session id, title).
    pub recent: Vec<(SessionId, String)>,
}

/// Recent sessions listed per project at most.
const RECENT: usize = 3;

/// The folder Claude Code keeps a project's transcripts in: its path with every character
/// other than a letter or digit as '-'.
pub fn encoded(dir: &Path) -> String {
    dir.to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// A transcript's title from its last part (the newest of its `custom-title`, `agent-name` or
/// `ai-title` lines), else None.
pub fn title_in(tail: &str) -> Option<String> {
    for line in tail.lines().rev() {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        for key in ["customTitle", "agentName", "aiTitle"] {
            if let Some(t) = v.get(key).and_then(|t| t.as_str())
                && !t.trim().is_empty()
            {
                return Some(t.trim().to_string());
            }
        }
    }
    None
}

/// The last `most` bytes of a file, as text.
pub(super) fn tail(path: &Path, most: u64) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(path) else {
        return String::new();
    };
    let len = f.metadata().map_or(0, |m| m.len());
    let _ = f.seek(SeekFrom::Start(len.saturating_sub(most)));
    let mut b = Vec::new();
    let _ = f.read_to_end(&mut b);
    String::from_utf8_lossy(&b).into_owned()
}

/// The folders under `root` that hold a `.git`, with their recent sessions. Blocking: for a
/// background thread (a stat per folder, the tails of a few transcripts).
pub fn projects(root: &Path) -> Vec<Project> {
    let Ok(rd) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let transcripts = claude_dir().join("projects");
    let mut v: Vec<Project> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join(".git").exists())
        .map(|dir| {
            let mut files: Vec<(SystemTime, PathBuf)> =
                std::fs::read_dir(transcripts.join(encoded(&dir)))
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
                    .filter_map(|p| Some((p.metadata().ok()?.modified().ok()?, p)))
                    .collect();
            files.sort_by_key(|f| std::cmp::Reverse(f.0));
            let recent = files
                .into_iter()
                .take(RECENT)
                .filter_map(|(_, p)| {
                    let id = p.file_stem()?.to_string_lossy().into_owned();
                    let title = title_in(&tail(&p, 64 * 1024))
                        .unwrap_or_else(|| id.chars().take(8).collect());
                    Some((id, title))
                })
                .collect();
            Project {
                name: dir
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                dir,
                recent,
            }
        })
        .collect();
    v.sort_by_key(|p| p.name.to_lowercase());
    v
}

/// The process ids from `pid` up to the first one, `pid` first (its parents in order).
/// Blocking: reads /proc.
pub fn ancestry(pid: u32) -> Vec<u32> {
    let mut v = Vec::new();
    let mut p = pid;
    while p > 1 && v.len() < 64 {
        v.push(p);
        p = parent(p).unwrap_or(0);
    }
    v
}

/// A process's parent, from /proc/PID/stat (the field after the parenthesised name).
pub fn parent(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    stat.rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()
}

/// What a session is called, as `Session::label` names it before its project: the title in its
/// transcript `transcript`, else the name in its session file (that of process `pid`, under
/// this process's Claude Code folder: a hook runs under its session's); empty when neither
/// says. Blocking, but bounded: the transcript's end and start only (`titles_at_ends`).
pub fn label_of(transcript: Option<&Path>, pid: Option<u32>) -> String {
    transcript
        .and_then(|p| titles_at_ends(p).newest())
        .or_else(|| {
            let text = std::fs::read_to_string(sessions_dir().join(format!("{}.json", pid?)));
            parse_file(&text.ok()?)
                .map(|f| f.name)
                .filter(|n| !n.is_empty())
        })
        .unwrap_or_default()
}

/// The session file's pid among `pid`'s ancestors (a hook runs under its agent's process).
pub fn session_pid_above(pid: u32) -> Option<u32> {
    let dir = sessions_dir();
    ancestry(pid)
        .into_iter()
        .find(|p| dir.join(format!("{p}.json")).exists())
}

/// Starts `claude` (or `claude --resume <id>`) in `dir`: in herdr when its server runs (a tab
/// in the project's workspace, then the terminal showing herdr focused), else in the default
/// terminal. Ok, or why it was not started.
pub async fn start(dir: PathBuf, resume: Option<SessionId>) -> Result<(), String> {
    let mut command = vec!["claude".to_string()];
    if let Some(id) = &resume {
        command.extend(["--resume".to_string(), id.clone()]);
    }
    if crate::herdr::running() {
        // One path: herdr refusing is said, not answered by a terminal opened instead.
        crate::herdr::open(&dir, command.clone())
            .await
            .map_err(|e| {
                log::error!("agents: herdr: {e}");
                format!("herdr: {e}")
            })?;
        return focus_herdr_window().await;
    }
    let quote = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    let line: Vec<String> = command.iter().map(|a| quote(a)).collect();
    let cmd = format!(
        "cd {} && {}",
        quote(&dir.to_string_lossy()),
        crate::defaults::in_terminal(&line.join(" "), None)?
    );
    crate::compositor::run(crate::compositor::Action::Exec(cmd)).await
}

/// Goes to herdr pane `pane`, then to the terminal window showing herdr: Ok, or why not.
pub async fn focus_herdr(pane: String) -> Result<(), String> {
    crate::herdr::focus_pane(&pane).await.map_err(|e| {
        log::error!("agents: herdr pane {pane}: {e}");
        e
    })?;
    focus_herdr_window().await
}

/// Goes to herdr workspace `id`, then to the terminal window showing herdr: Ok, or why not.
pub async fn focus_herdr_workspace(id: String) -> Result<(), String> {
    crate::herdr::focus_workspace(&id).await.map_err(|e| {
        log::error!("agents: herdr workspace {id}: {e}");
        e
    })?;
    focus_herdr_window().await
}

/// Focuses the terminal window a herdr client runs in: an error when Hyprland did not answer
/// or no window shows herdr (before, both did nothing, unsaid).
async fn focus_herdr_window() -> Result<(), String> {
    let parents = tokio::task::spawn_blocking(crate::herdr::client_parents)
        .await
        .map_err(|e| format!("herdr's clients could not be read ({e})"))?;
    let state = crate::hyprland::snapshot()
        .await
        .ok_or("Hyprland did not answer")?;
    let w = state
        .windows
        .iter()
        .find(|w| w.pid != 0 && parents.contains(&w.pid))
        .ok_or("No window shows herdr")?;
    crate::compositor::run(crate::compositor::Action::FocusWindow(w.address.clone())).await
}
