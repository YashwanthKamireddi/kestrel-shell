//! The reads: what `kestrel q`, MCP's `query`, Lua's `kestrel.query` and `kestrel subscribe`'s
//! snapshots answer, each with its fields in a fixed order. A tab-separated line has its fields
//! in this order, and a new field is only ever added at the end (`api::info`'s saved levels
//! fail `make check` if one moves, goes or changes type), so a script's `cut -f3` keeps working.

use super::{Effect, Ty};
use serde_json::Value;

/// One field of a read's rows or an event's payload: its name and type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Field {
    pub name: &'static str,
    pub ty: Ty,
}

const fn f(name: &'static str, ty: Ty) -> Field {
    Field { name, ty }
}

/// One item of an answer: its fields in order (the order of a tab-separated line).
pub type Row = Vec<(&'static str, Value)>;

/// A read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Query {
    Windows,
    Workspaces,
    Monitors,
    Media,
    Health,
    Theme,
    Notifications,
    Clipboard,
    Devices,
    Power,
    Wallpaper,
    Agents,
    Network,
    Audio,
    Switches,
}

/// Every read, in the order they are listed.
pub const QUERIES: [Query; 15] = [
    Query::Windows,
    Query::Workspaces,
    Query::Monitors,
    Query::Media,
    Query::Health,
    Query::Theme,
    Query::Notifications,
    Query::Clipboard,
    Query::Devices,
    Query::Power,
    Query::Wallpaper,
    Query::Agents,
    Query::Network,
    Query::Audio,
    Query::Switches,
];

use Ty::{Bool, Int, IntOrNull, IntOrStr, Num, Str};

const WINDOWS: [Field; 6] = [
    f("address", Str),
    f("class", Str),
    f("title", Str),
    f("workspace", IntOrStr),
    f("focused", Bool),
    f("pid", Int),
];
const WORKSPACES: [Field; 5] = [
    f("id", Int),
    f("monitor", Str),
    f("windows", Int),
    f("active", Bool),
    f("app", Str),
];
const MONITORS: [Field; 6] = [
    f("name", Str),
    f("width", Int),
    f("height", Int),
    f("scale", Num),
    f("workspace", IntOrNull),
    f("focused", Bool),
];
const MEDIA: [Field; 4] = [
    f("player", Str),
    f("status", Str),
    f("title", Str),
    f("artist", Str),
];
const HEALTH: [Field; 4] = [
    f("service", Str),
    f("state", Str),
    f("restarts", Int),
    f("error", Str),
];
const THEME: [Field; 11] = [
    f("wallpaper", Str),
    f("accent", Str),
    f("on_accent", Str),
    f("base", Str),
    f("raised", Str),
    f("ink", Str),
    f("ink_dim", Str),
    f("good", Str),
    f("warn", Str),
    f("bad", Str),
    f("info", Str),
];
const NOTIFICATIONS: [Field; 3] = [f("time", Str), f("app", Str), f("summary", Str)];
const CLIPBOARD: [Field; 2] = [f("time", Str), f("text", Str)];
const DEVICES: [Field; 4] = [
    f("name", Str),
    f("kind", Str),
    f("connected", Bool),
    f("battery", IntOrNull),
];
const POWER: [Field; 4] = [
    f("battery", Bool),
    f("percent", Int),
    f("charging", Bool),
    f("mode", Str),
];
const NETWORK: [Field; 5] = [
    f("link", Str),
    f("name", Str),
    f("strength", IntOrNull),
    f("wifi", Bool),
    f("online", Bool),
];
const AUDIO: [Field; 4] = [
    f("kind", Str),
    f("name", Str),
    f("volume", Int),
    f("muted", Bool),
];
const SWITCHES: [Field; 3] = [f("name", Str), f("on", Bool), f("until", IntOrNull)];
const WALLPAPER: [Field; 3] = [f("state", Str), f("reason", Str), f("path", Str)];
const AGENTS: [Field; 18] = [
    f("id", Str),
    f("project", Str),
    f("cwd", Str),
    f("title", Str),
    f("status", Str),
    f("since", Int),
    f("message", Str),
    f("tool", Str),
    f("pid", Int),
    f("pane", Str),
    f("context", IntOrNull),
    f("account", Str),
    f("five_hour", IntOrNull),
    f("five_hour_resets", IntOrNull),
    f("seven_day", IntOrNull),
    f("seven_day_resets", IntOrNull),
    f("agent", Str),
    f("summary", Str),
];

impl Query {
    /// Its name, as `kestrel q <name>` and the topics of `kestrel subscribe` take it.
    pub fn name(self) -> &'static str {
        match self {
            Query::Windows => "windows",
            Query::Workspaces => "workspaces",
            Query::Monitors => "monitors",
            Query::Media => "media",
            Query::Health => "health",
            Query::Theme => "theme",
            Query::Notifications => "notifications",
            Query::Clipboard => "clipboard",
            Query::Devices => "devices",
            Query::Power => "power",
            Query::Wallpaper => "wallpaper",
            Query::Agents => "agents",
            Query::Network => "network",
            Query::Audio => "audio",
            Query::Switches => "switches",
        }
    }

    /// The event its rows go out as (`api::event::Kind::Rows`): its name with `-rows` (Lua's
    /// `media`, `power` and `wallpaper` events were there first).
    pub fn rows_event(self) -> &'static str {
        match self {
            Query::Windows => "windows-rows",
            Query::Workspaces => "workspaces-rows",
            Query::Monitors => "monitors-rows",
            Query::Media => "media-rows",
            Query::Health => "health-rows",
            Query::Theme => "theme-rows",
            Query::Notifications => "notifications-rows",
            Query::Clipboard => "clipboard-rows",
            Query::Devices => "devices-rows",
            Query::Power => "power-rows",
            Query::Wallpaper => "wallpaper-rows",
            Query::Agents => "agents-rows",
            Query::Network => "network-rows",
            Query::Audio => "audio-rows",
            Query::Switches => "switches-rows",
        }
    }

    pub fn named(name: &str) -> Option<Query> {
        QUERIES.into_iter().find(|q| q.name() == name)
    }

    /// Its fields, in the order of a tab-separated line.
    pub fn fields(self) -> &'static [Field] {
        match self {
            Query::Windows => &WINDOWS,
            Query::Workspaces => &WORKSPACES,
            Query::Monitors => &MONITORS,
            Query::Media => &MEDIA,
            Query::Health => &HEALTH,
            Query::Theme => &THEME,
            Query::Notifications => &NOTIFICATIONS,
            Query::Clipboard => &CLIPBOARD,
            Query::Devices => &DEVICES,
            Query::Power => &POWER,
            Query::Wallpaper => &WALLPAPER,
            Query::Agents => &AGENTS,
            Query::Network => &NETWORK,
            Query::Audio => &AUDIO,
            Query::Switches => &SWITCHES,
        }
    }

    /// The API level it came in.
    pub fn since(self) -> u32 {
        match self {
            // The coding agents' sessions came with level 2 (agent next/answer/status).
            Query::Agents => 2,
            // The system's state as the Desk shows it (STRUCTURE-AUDIT 2026-12-17 #4: a Lua
            // widget or a script could change it but not read it).
            Query::Network | Query::Audio | Query::Switches => 3,
            _ => 1,
        }
    }

    /// Private reads are given only as config.toml's `[agents]` allows, and pause for
    /// subscribers while the session is locked or the screen shared.
    pub fn effect(self) -> Effect {
        match self {
            Query::Notifications | Query::Clipboard => Effect::Private,
            _ => Effect::Read,
        }
    }

    pub fn private(self) -> bool {
        self.effect() == Effect::Private
    }

    pub fn doc(self) -> &'static str {
        match self {
            Query::Windows => {
                "the open windows; workspace is a number, or the special workspace's name"
            }
            Query::Workspaces => {
                "workspaces with windows; active: shown on its monitor; app: its last focused \
                 window's class"
            }
            Query::Monitors => "the screens: logical size, scale, the workspace shown",
            Query::Media => "the media players: status playing or paused",
            Query::Health => "each service's state, restarts and last error (kestrel health)",
            Query::Theme => "the wallpaper and the colours taken from it, as #rrggbb",
            Query::Notifications => {
                "the newest notifications first, n of them (default 10, at most 50); needs \
                 [agents] allow_notifications"
            }
            Query::Clipboard => {
                "the newest copied text, at most 4 KiB; needs [agents] allow_clipboard"
            }
            Query::Devices => "paired Bluetooth devices: kind (BlueZ's icon name), battery in %",
            Query::Power => {
                "the battery: whether there is one, its charge in %, charging; the power mode \
                 (power-saver, balanced or performance; empty without power-profiles-daemon)"
            }
            Query::Network => {
                "the connection: link wifi, wired or none, the network's name, Wi-Fi's strength \
                 in %, whether the Wi-Fi radio is on, whether the internet is reached"
            }
            Query::Audio => {
                "the default output and microphone: kind output or input, name, volume in %, \
                 muted"
            }
            Query::Switches => {
                "the system's switches (the verbs of the same names): wifi, bluetooth, airplane, \
                 dnd, night-light, caffeine, game-mode, present, and warp and tailscale where they run; \
                 until: when dnd or caffeine ends by itself (Unix seconds)"
            }
            Query::Wallpaper => {
                "the live wallpaper: state playing, paused, failed or still (a picture), why, and \
                 its file"
            }
            Query::Agents => {
                "the coding agents' sessions (whatever the bar shows): status working, \
                 waiting, done or failed, since when (Unix seconds), what it last said, its herdr \
                 pane; context and its account's 5-hour and 7-day plan limits used in % with \
                 their resets (Unix seconds), from its statusline (kestrel agent status); which agent \
                 it is (claude, codex…: every agent herdr runs is a session too); what its last \
                 finished turn said (the Stop hook's last message, its first 200 characters)"
            }
        }
    }

    /// Takes `n` (how many)?
    pub fn takes_n(self) -> bool {
        self == Query::Notifications
    }

    /// A row of this read: `values` in the order of its fields.
    pub fn row<const N: usize>(self, values: [Value; N]) -> Row {
        let fields = self.fields();
        debug_assert_eq!(fields.len(), N, "{}: a value for every field", self.name());
        fields.iter().map(|f| f.name).zip(values).collect()
    }
}

/// The names of every read, for an answer that lists them.
pub fn names() -> String {
    QUERIES.map(Query::name).join(", ")
}

/// `q <what> [n] [--json] [--head]`, read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ask {
    pub query: Query,
    pub n: Option<usize>,
    pub json: bool,
    pub head: bool,
}

/// `q`'s words read as a read, or why they are none.
pub fn parse(rest: &str) -> Result<Ask, String> {
    let mut json = false;
    let mut head = false;
    let mut plain = Vec::new();
    for w in rest.split_whitespace() {
        match w {
            "--json" => json = true,
            "--head" => head = true,
            w if w.starts_with("--") => {
                return Err(format!(
                    "unknown option \"{w}\" for q (one of --json, --head)"
                ));
            }
            w => plain.push(w),
        }
    }
    let Some(what) = plain.first() else {
        return Err(format!("q: which read (one of {})", names()));
    };
    let Some(query) = Query::named(what) else {
        return Err(format!("unknown query \"{what}\" (one of {})", names()));
    };
    let n = match plain.get(1..).unwrap_or_default() {
        [] => None,
        [n] if query.takes_n() => match n.parse::<usize>() {
            Ok(n) if n > 0 => Some(n),
            _ => return Err(format!("q {what} takes a number, not \"{n}\"")),
        },
        more => {
            return Err(format!(
                "q {what} takes {}, not \"{}\"",
                if query.takes_n() {
                    "a number"
                } else {
                    "nothing more"
                },
                more.join(" ")
            ));
        }
    };
    Ok(Ask {
        query,
        n,
        json,
        head,
    })
}

/// One field of a tab-separated line: tabs and line breaks become spaces, so an item stays
/// one line whatever a window's title holds.
pub fn cell(v: &Value) -> String {
    match v {
        Value::String(s) => s
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// The items as tab-separated lines; `head`: the field names first.
pub fn rows_text(rows: &[Row], head: bool) -> String {
    let mut out = String::new();
    if head && let Some(first) = rows.first() {
        let names: Vec<&str> = first.iter().map(|(k, _)| *k).collect();
        out.push_str(&names.join("\t"));
        out.push('\n');
    }
    for r in rows {
        let cells: Vec<String> = r.iter().map(|(_, v)| cell(v)).collect();
        out.push_str(&cells.join("\t"));
        out.push('\n');
    }
    out.truncate(out.trim_end_matches('\n').len());
    out
}

/// The items as a JSON array of objects.
pub fn rows_json(rows: &[Row]) -> String {
    rows_value(rows).to_string()
}

/// One item as a JSON object, each field by its name.
pub fn row_value(r: &Row) -> Value {
    Value::Object(
        r.iter()
            .map(|(k, v)| ((*k).to_string(), v.clone()))
            .collect(),
    )
}

/// The items as JSON objects.
pub fn rows_value(rows: &[Row]) -> Value {
    Value::Array(rows.iter().map(row_value).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rows_are_one_line_each_and_json_keeps_types() {
        let rows: Vec<Row> = vec![
            vec![
                ("class", json!("kitty")),
                ("title", json!("a\tb\nc")),
                ("pid", json!(7)),
            ],
            vec![
                ("class", json!("firefox")),
                ("title", json!("x")),
                ("pid", json!(0)),
            ],
        ];
        assert_eq!(rows_text(&rows, false), "kitty\ta b c\t7\nfirefox\tx\t0");
        assert_eq!(
            rows_text(&rows, true).lines().next(),
            Some("class\ttitle\tpid")
        );
        assert_eq!(rows_text(&[], true), "");
        let v: Value = serde_json::from_str(&rows_json(&rows)).unwrap();
        assert_eq!(v[0]["pid"], 7);
        assert_eq!(v[1]["class"], "firefox");
    }

    #[test]
    fn a_read_is_parsed_once_and_a_wrong_one_says_why() {
        assert_eq!(
            parse("windows --json"),
            Ok(Ask {
                query: Query::Windows,
                n: None,
                json: true,
                head: false
            })
        );
        assert_eq!(parse("notifications 5 --head").unwrap().n, Some(5));
        assert!(
            parse("")
                .unwrap_err()
                .starts_with("q: which read (one of windows, ")
        );
        assert!(
            parse("passwords")
                .unwrap_err()
                .starts_with("unknown query \"passwords\"")
        );
        assert!(parse("windows 5").unwrap_err().contains("nothing more"));
        assert!(
            parse("notifications lots")
                .unwrap_err()
                .contains("a number")
        );
        assert!(parse("windows --yaml").unwrap_err().contains("--json"));
        for q in QUERIES {
            assert_eq!(Query::named(q.name()), Some(q));
        }
    }

    /// The table in docs/CUSTOMIZE.md is the registry's: every read, its fields in order.
    #[test]
    fn the_documented_fields_are_the_registrys() {
        let doc = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/CUSTOMIZE.md"),
        )
        .unwrap();
        for q in QUERIES {
            let fields: Vec<&str> = q.fields().iter().map(|f| f.name).collect();
            let line = format!("| `{}` | {} |", q.name(), fields.join(", "));
            assert!(doc.contains(&line), "CUSTOMIZE.md lacks: {line}");
        }
    }
}
