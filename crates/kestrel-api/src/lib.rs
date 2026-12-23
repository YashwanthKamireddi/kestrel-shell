//! The contract every door into kestrel goes through (docs/research/EXTENSIBILITY-2026-12-14.md,
//! gaps 1, 2 and 6): the commands, the reads and the events, each with the API level it came in
//! and what it does.
//!
//! - Commands: a line from the socket (`kestrel <command>`, `kestrel-msg`, keybinds), a
//!   `kestrel:` mouse action in config.toml and the shell's own buttons are read here, at one
//!   place, into a typed [`Request`]. A line that is none is refused with why and what it could
//!   be (`error: unknown panel "x" (one of …)`) before anything acts on it, and the dispatch
//!   over [`Command`] has no wildcard, so a command added here and not handled does not build.
//!   Read on the socket's own task (`ipc`): a few string comparisons, so a key binding's command
//!   reaches the shell no later than before, and the reply never waits on the UI thread.
//! - Reads ([`Query`]): `kestrel q`, MCP's `query`, Lua's `kestrel.query` and the snapshots of
//!   `kestrel subscribe`, each with its fields in a fixed order.
//! - Events ([`Event`]): everything Lua's `kestrel.on` and `kestrel subscribe` hear, sent at one
//!   place ([`emit`]), and built only when someone listens.
//!
//! `kestrel --api-info` prints all of it ([`info`]); each released level is saved in
//! `tests/api/level_N.json`, and `make check` fails if anything a saved level has goes or
//! changes type.

use kestrel_config::clocks;
#[cfg(test)]
use kestrel_config::{config, hypr_settings};

mod command;
pub mod event;
pub mod info;
pub mod names;
pub mod paste;
pub mod query;

pub use command::{
    Area, Command, Dictation, Live, LockKey, Media, Notify, Paste, Pick, PowerMode, Question,
    Request, Route, SessionAct, SystemSwitch, Turn, VERBS, Volume, Wallpaper, WindowSwitch,
    check_action, parse,
};
pub use event::{Event, Kind, emit};
pub use query::{Query, Row};

/// The API level: raised when something is added; what a level has is never taken away
/// (`tests/api/level_N.json`).
pub const LEVEL: u32 = 5;

/// A line's sender's start (`t=<ns> …`: CLOCK_MONOTONIC in nanoseconds, put before the line
/// by `kestrel-msg`) as an `Instant` of this process, and the line without it. `parse` reads
/// the line without it too, so a stamped line means what it says unstamped. None: no stamp,
/// or one that is not a time of the last minute on this clock.
pub fn stamp(line: &str) -> (Option<std::time::Instant>, &str) {
    let line = line.trim_start();
    let Some((ns, rest)) = line
        .strip_prefix("t=")
        .and_then(|r| r.split_once(char::is_whitespace))
    else {
        return (None, line);
    };
    let Ok(ns) = ns.parse::<u64>() else {
        return (None, line);
    };
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: a valid clock id and a timespec to write into.
    let now = if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &raw mut ts) } == 0 {
        ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64
    } else {
        0
    };
    let ago = std::time::Duration::from_nanos(now.saturating_sub(ns));
    let at = (now >= ns && ago < std::time::Duration::from_secs(60))
        .then(|| std::time::Instant::now().checked_sub(ago))
        .flatten();
    (at, rest.trim_start())
}

#[cfg(test)]
mod stamp_tests {
    /// kestrel-msg's stamp is stripped and read as a time of this clock; a line without one,
    /// or a word that only looks like one, is the line itself.
    #[test]
    fn a_senders_stamp_is_its_start() {
        let mut ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: a valid clock id and a timespec to write into.
        unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &raw mut ts) };
        let ns = ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64 - 2_000_000;
        let line = format!("t={ns} toggle launcher");
        let (at, rest) = super::stamp(&line);
        assert_eq!(rest, "toggle launcher");
        let ago = at.expect("a time").elapsed();
        assert!(ago.as_millis() >= 2 && ago.as_millis() < 1000, "{ago:?}");
        assert_eq!(super::stamp("toggle launcher"), (None, "toggle launcher"));
        assert_eq!(super::stamp("t=x toggle").1, "t=x toggle");
        assert!(super::parse(&line).is_ok());
    }
}

/// What a command or read does, as an agent's grants and the docs say it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Changes nothing, reads nothing private.
    Read,
    /// Reads or shows something private (notifications, the clipboard, the screen).
    Private,
    /// Changes something the user can change back at once.
    Reversible,
    /// Changes something that stays (a file written, a program started).
    Consequential,
}

impl Effect {
    pub fn name(self) -> &'static str {
        match self {
            Effect::Read => "read",
            Effect::Private => "private",
            Effect::Reversible => "reversible",
            Effect::Consequential => "consequential",
        }
    }
}

/// A value's type, as the registry says it (a saved level holds these names).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ty {
    Str,
    Int,
    Num,
    Bool,
    /// A number, or a name (a special workspace).
    IntOrStr,
    /// A number, or nothing.
    IntOrNull,
    /// The rows of the read the event is named after.
    Rows,
}

impl Ty {
    pub fn name(self) -> &'static str {
        match self {
            Ty::Str => "string",
            Ty::Int => "integer",
            Ty::Num => "number",
            Ty::Bool => "boolean",
            Ty::IntOrStr => "integer|string",
            Ty::IntOrNull => "integer|null",
            Ty::Rows => "rows",
        }
    }

    /// `v` is of this type (what the tests hold every row and payload to).
    #[cfg(any(test, feature = "testing"))]
    pub fn holds(self, v: &serde_json::Value) -> bool {
        use serde_json::Value as V;
        match (self, v) {
            (Ty::Str, V::String(_)) | (Ty::Bool, V::Bool(_)) | (Ty::Rows, V::Array(_)) => true,
            (Ty::Int, V::Number(n)) => n.is_i64() || n.is_u64(),
            (Ty::Num, V::Number(_)) => true,
            (Ty::IntOrStr, V::String(_)) | (Ty::IntOrNull, V::Null) => true,
            (Ty::IntOrStr | Ty::IntOrNull, V::Number(n)) => n.is_i64() || n.is_u64(),
            _ => false,
        }
    }
}
