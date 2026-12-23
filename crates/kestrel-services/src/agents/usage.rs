//! Plan limits and context, from Claude Code's statusline (`push_usage`, `details`).

use super::*;

// --- Plan limits and context, from Claude Code's statusline ---------------------------------------

/// A plan limit's window as Claude Code's statusline reports it (`rate_limits.five_hour`,
/// `.seven_day`): how much of it is used, in percent, and when it resets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Window {
    pub used: f32,
    pub resets_at: SystemTime,
}

/// What a session's statusline said last (`kestrel agent status`): its context used, and its
/// account's plan limits (Pro, Max and Ultra plans, after the session's first answer).
#[derive(Clone, Debug, PartialEq)]
pub struct Usage {
    pub session: SessionId,
    /// The account: the name of the Claude Code folder the session runs with
    /// (`CLAUDE_CONFIG_DIR`, else `.claude`), so two logins' limits are never mixed.
    pub account: String,
    /// Its context window used, in percent.
    pub context: Option<f32>,
    pub five_hour: Option<Window>,
    pub seven_day: Option<Window>,
}

/// An account's plan limits, from the newest statusline of any of its sessions.
#[derive(Clone, Debug, PartialEq)]
pub struct Limits {
    pub account: String,
    pub five_hour: Option<Window>,
    pub seven_day: Option<Window>,
}

/// What is known of a session beyond its state, by its id (`Snapshot::details`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Detail {
    /// Which agent it is: "claude" for Claude Code's own sessions, else what its hook or herdr
    /// said ("codex", "opencode"…); empty when nothing said.
    pub agent: String,
    /// The account it runs under (`Usage::account`); empty until its statusline came.
    pub account: String,
    /// Its context window used, in percent (its statusline).
    pub context: Option<f32>,
    /// Its account's plan limits, windows not yet reset.
    pub limits: Option<Limits>,
    /// What its last finished turn said (the Stop hook's last message, its first
    /// `SUMMARY_CHARS`), while it does not work again; empty when none came.
    pub summary: String,
}

/// The sessions, and what else is known of each.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub sessions: Vec<Session>,
    pub details: HashMap<SessionId, Detail>,
    /// The Claude Code folders the running Claude Code sessions use (each one's
    /// `CLAUDE_CONFIG_DIR`, else `~/.claude`, from its own environment), sorted, each once:
    /// the folders `kestrel agent setup` connects are those seen here, never a `~/.claude*`
    /// folder by its name alone (a backup is one).
    pub config_dirs: Vec<PathBuf>,
}

/// The Claude Code folder process `pid` uses: its `CLAUDE_CONFIG_DIR`, else `.claude` in its
/// home folder. Blocking: reads /proc.
pub(super) fn config_dir_of(pid: u32) -> Option<PathBuf> {
    let env = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
    let var = |name: &[u8]| {
        env.split(|b| *b == 0)
            .find_map(|kv| kv.strip_prefix(name))
            .filter(|v| !v.is_empty())
            .map(|v| PathBuf::from(String::from_utf8_lossy(v).into_owned()))
    };
    var(b"CLAUDE_CONFIG_DIR=").or_else(|| var(b"HOME=").map(|h| h.join(".claude")))
}

/// The session that needs the user: of those waiting for them, the one waiting longest (the
/// earliest into its wait, then by id), if any. The one rule for "the agent that needs you":
/// `kestrel agent next`, the Desk's Agents and the island all go to this one (DESIGN-v2 §11
/// rule 3).
pub fn needs_you(sessions: &[Session]) -> Option<&Session> {
    sessions
        .iter()
        .filter(|s| s.status == Status::Waiting)
        .min_by(|a, b| a.since.cmp(&b.since).then(a.id.cmp(&b.id)))
}

/// The account name of a Claude Code folder (`claude_dir`): its last part.
pub fn account_of(dir: &Path) -> String {
    dir.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The account this process runs under (a statusline command runs under its session's).
pub fn account() -> String {
    account_of(&claude_dir())
}

/// Claude Code's statusline JSON (its standard input to `statusLine.command`, schema in
/// code.claude.com/docs/en/statusline) read into a session's usage under `account`. Fields that
/// are absent (limits before the first answer, or on an API key) or null (context early on) are
/// None.
pub fn usage_from_statusline(json: &str, account: &str) -> Result<Usage, String> {
    let v: serde_json::Value = serde_json::from_str(json.trim()).map_err(|e| e.to_string())?;
    let session = v
        .get("session_id")
        .and_then(|s| s.as_str())
        .filter(|s| !s.trim().is_empty())
        .ok_or("no session_id")?
        .to_string();
    let window = |k: &str| {
        let w = v.pointer(&format!("/rate_limits/{k}"))?;
        Some(Window {
            used: w.get("used_percentage")?.as_f64()? as f32,
            resets_at: UNIX_EPOCH + Duration::from_secs(w.get("resets_at")?.as_u64()?),
        })
    };
    Ok(Usage {
        session,
        account: account.to_string(),
        context: v
            .pointer("/context_window/used_percentage")
            .and_then(serde_json::Value::as_f64)
            .map(|p| p as f32),
        five_hour: window("five_hour"),
        seven_day: window("seven_day"),
    })
}

/// The statusline's own line (Claude Code shows nothing for an empty one): its model and
/// effort, context, 5-hour limit with its reset time, 7-day limit, and folder, as far as the
/// JSON has them.
pub fn statusline_text(json: &str) -> String {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json.trim()) else {
        return String::new();
    };
    let s = |p: &str| v.pointer(p).and_then(|x| x.as_str()).unwrap_or_default();
    let n = |p: &str| v.pointer(p).and_then(serde_json::Value::as_f64);
    let mut parts: Vec<String> = Vec::new();
    for p in ["/model/display_name", "/effort/level"] {
        if !s(p).is_empty() {
            parts.push(s(p).to_string());
        }
    }
    if let Some(c) = n("/context_window/used_percentage") {
        parts.push(format!("ctx {}%", c.floor()));
    }
    if let Some(u) = n("/rate_limits/five_hour/used_percentage") {
        let reset = n("/rate_limits/five_hour/resets_at")
            .and_then(|t| chrono::DateTime::from_timestamp(t as i64, 0))
            .map(|t| format!(" → {}", t.with_timezone(&chrono::Local).format("%H:%M")))
            .unwrap_or_default();
        parts.push(format!("5h {}%{reset}", u.floor()));
    }
    if let Some(u) = n("/rate_limits/seven_day/used_percentage") {
        parts.push(format!("week {}%", u.floor()));
    }
    let dir = s("/workspace/current_dir");
    if let Some(name) = Path::new(dir).file_name() {
        parts.push(name.to_string_lossy().into_owned());
    }
    parts.join("  ·  ")
}

impl Usage {
    /// As one line of JSON (what `parse_usage` reads back): `kestrel agent status` sends it.
    pub fn to_json(&self) -> String {
        let w = |w: &Option<Window>| {
            w.map(|w| {
                serde_json::json!({
                    "used": w.used,
                    "resets_at": w.resets_at.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()),
                })
            })
        };
        serde_json::json!({
            "session": self.session,
            "account": self.account,
            "context": self.context,
            "five_hour": w(&self.five_hour),
            "seven_day": w(&self.seven_day),
        })
        .to_string()
    }
}

/// A usage line as the socket reads it (`agent status <json>`).
pub fn parse_usage(json: &str) -> Result<Usage, String> {
    #[derive(Deserialize)]
    struct W {
        used: f32,
        resets_at: u64,
    }
    #[derive(Deserialize)]
    struct U {
        session: String,
        #[serde(default)]
        account: String,
        #[serde(default)]
        context: Option<f32>,
        #[serde(default)]
        five_hour: Option<W>,
        #[serde(default)]
        seven_day: Option<W>,
    }
    let u: U = serde_json::from_str(json.trim()).map_err(|e| e.to_string())?;
    if u.session.trim().is_empty() {
        return Err("no session id".into());
    }
    let w = |w: Option<W>| {
        w.map(|w| Window {
            used: w.used,
            resets_at: UNIX_EPOCH + Duration::from_secs(w.resets_at),
        })
    };
    Ok(Usage {
        session: u.session,
        account: u.account,
        context: u.context,
        five_hour: w(u.five_hour),
        seven_day: w(u.seven_day),
    })
}

/// The last usage per session (at most `KEEP`, the oldest dropped first), with when it came. An
/// ended session's stays until then: its account's limits still hold for its other sessions.
static USAGE: std::sync::Mutex<Vec<(Usage, SystemTime)>> = std::sync::Mutex::new(Vec::new());

/// A session's statusline, from `kestrel agent status`: kept, and the stream reads again.
pub fn push_usage(u: Usage) {
    {
        let mut v = USAGE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        v.retain(|(k, _)| k.session != u.session);
        v.push((u, SystemTime::now()));
        let over = v.len().saturating_sub(KEEP);
        v.drain(..over);
    }
    WAKE.notify_one();
}

pub(super) fn usages() -> Vec<(Usage, SystemTime)> {
    USAGE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

/// Each session's detail at `now`: which agent it is (`agents`, by session), its own context,
/// and its account's limits from the newest statusline of that account that has any (a window
/// past its reset is gone, as Claude Code drops it).
pub fn details(
    sessions: &[Session],
    agents: &HashMap<SessionId, String>,
    summaries: &HashMap<SessionId, String>,
    usage: &[(Usage, SystemTime)],
    now: SystemTime,
) -> HashMap<SessionId, Detail> {
    let live = |w: Option<Window>| w.filter(|w| w.resets_at > now);
    let limits = |account: &str| {
        usage
            .iter()
            .filter(|(u, _)| u.account == account)
            .filter(|(u, _)| live(u.five_hour).is_some() || live(u.seven_day).is_some())
            .max_by_key(|(_, at)| *at)
            .map(|(u, _)| Limits {
                account: account.to_string(),
                five_hour: live(u.five_hour),
                seven_day: live(u.seven_day),
            })
    };
    sessions
        .iter()
        .map(|s| {
            let u = usage
                .iter()
                .find(|(u, _)| u.session == s.id)
                .map(|(u, _)| u);
            let account = u.map(|u| u.account.clone()).unwrap_or_default();
            let detail = Detail {
                agent: agents.get(&s.id).cloned().unwrap_or_default(),
                context: u.and_then(|u| u.context),
                limits: u.and_then(|u| limits(&u.account)),
                account,
                summary: summaries
                    .get(&s.id)
                    .filter(|_| s.status != Status::Working)
                    .cloned()
                    .unwrap_or_default(),
            };
            (s.id.clone(), detail)
        })
        .collect()
}

/// How long after `now` the next kept limit window resets (it then leaves the snapshot).
pub(super) fn next_reset(usage: &[(Usage, SystemTime)], now: SystemTime) -> Option<Duration> {
    usage
        .iter()
        .flat_map(|(u, _)| [u.five_hour, u.seven_day])
        .flatten()
        .filter_map(|w| w.resets_at.duration_since(now).ok())
        .filter(|d| !d.is_zero())
        .min()
}

/// The 5-hour window's notices: at 80 % and at 95 % used, each once per window.
pub const NOTICES: [u8; 2] = [80, 95];

/// The notice due for `w` (the highest of `NOTICES` it reached), when not told yet: `told` is
/// the notice last given for the account and the reset time of its window, and a window that
/// has reset since starts afresh.
pub fn notice_due(w: Window, told: Option<(u8, SystemTime)>, now: SystemTime) -> Option<u8> {
    let reached = NOTICES.iter().rev().find(|n| w.used >= f32::from(**n))?;
    match told {
        Some((n, resets_at)) if resets_at > now && n >= *reached => None,
        _ => Some(*reached),
    }
}
