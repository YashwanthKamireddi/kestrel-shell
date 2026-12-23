//! The Lua API as data (EXTENSIBILITY gap 12): every function of the `kestrel` table with the
//! API level it came in, written out as `kestrel.d.lua`, lua-language-server's definition file
//! (`---@meta`, as Neovim types `vim.api` and Noctalia ships `noctalia.d.luau`), and listed in
//! `kestrel --api-info`. The events, reads and verbs in it come from the registry (`api`), so
//! an editor's completion can't drift from the shell; a test holds the list to the functions
//! a script is really given.
//!
//! `kestrel --api-info --lua` prints it; the package installs it as
//! /usr/share/kestrel/lua/kestrel.d.lua, which the `.luarc.json` made beside a new init.lua
//! points lua-language-server at (`made`).

use crate::api::Ty;
use crate::api::event::Kind;
use crate::api::query::{Field, QUERIES};
use serde_json::{Value, json};

/// One name of the `kestrel` table.
pub struct Fun {
    /// As a script writes it after `kestrel.` (`wallpaper.pause`).
    pub name: &'static str,
    /// The API level it came in.
    pub since: u32,
    pub doc: &'static str,
    /// Its lua-language-server annotations (`---@param` …), or `field` for a value.
    pub sig: &'static str,
}

/// The `kestrel` table, in the order the docs give it.
pub const API: &[Fun] = &[
    Fun {
        name: "bar",
        since: 1,
        doc: "The bar's layout: the sections given replace config.toml's.",
        sig: "---@param layout { style?: \"bubbles\"|\"full\", left?: string[], center?: string[], right?: string[] }",
    },
    Fun {
        name: "widget",
        since: 1,
        doc: "A widget: a name the bar layout can list. `update` runs every `interval` seconds (at least 0.5, default 10) and returns its chip; without `update` it shows what `kestrel.widget.set` gives it.",
        sig: "---@param name string\n---@param spec { interval?: number, update?: fun(): (kestrel.chip|string|nil), click?: string|fun() }",
    },
    Fun {
        name: "widget.set",
        since: 3,
        doc: "A widget of this script shows `chip` now (nil hides it).",
        sig: "---@param name string\n---@param chip kestrel.chip|string|nil",
    },
    Fun {
        name: "on",
        since: 1,
        doc: "`fn` runs with the event's fields each time it happens.",
        sig: "---@param event kestrel.event\n---@param fn fun(e: table)",
    },
    Fun {
        name: "query",
        since: 1,
        doc: "A read's rows, as `kestrel q` gives them, each a table by field name.",
        sig: "---@param what kestrel.read\n---@param n? integer\n---@return table[]",
    },
    Fun {
        name: "call",
        since: 3,
        doc: "A kestrel command, as `kestrel <command>` takes it: the whole line, its words one by one, or its verb and a table of its arguments by name. True when the shell has it; nil and why when it is no command.",
        sig: "---@param command kestrel.verb|string\n---@param ... string|number|table\n---@return true|nil ok\n---@return string? why",
    },
    Fun {
        name: "after",
        since: 3,
        doc: "`fn` runs once, `seconds` from now.",
        sig: "---@param seconds number\n---@param fn fun()\n---@return kestrel.timer",
    },
    Fun {
        name: "every",
        since: 3,
        doc: "`fn` runs every `seconds` (at least 0.5) until stopped.",
        sig: "---@param seconds number\n---@param fn fun()\n---@return kestrel.timer",
    },
    Fun {
        name: "watch",
        since: 3,
        doc: "`cmd` runs (with `sh -c`) for as long as the script does; `fn` gets each line it prints. When it ends it is started again, after 1 s, doubling to 30 s while it keeps ending.",
        sig: "---@param cmd string\n---@param fn fun(line: string)\n---@return kestrel.timer",
    },
    Fun {
        name: "state",
        since: 3,
        doc: "A table this script keeps across reloads and restarts: words, numbers, true/false and tables of them.",
        sig: "field",
    },
    Fun {
        name: "island",
        since: 1,
        doc: "A moment in the island.",
        sig: "---@param moment { icon?: string, title?: string, detail?: string }",
    },
    Fun {
        name: "exec",
        since: 1,
        doc: "Starts a program (through Hyprland).",
        sig: "---@param cmd string",
    },
    Fun {
        name: "read",
        since: 1,
        doc: "Runs `cmd` with `sh -c` and returns its output, trimmed (at most 2 s and 1 MiB; empty when it fails).",
        sig: "---@param cmd string\n---@return string",
    },
    Fun {
        name: "notify",
        since: 1,
        doc: "A notification.",
        sig: "---@param title string\n---@param body? string",
    },
    Fun {
        name: "wallpaper.pause",
        since: 1,
        doc: "Holds the live wallpaper (false: plays it again).",
        sig: "---@param on? boolean",
    },
    Fun {
        name: "wallpaper.play",
        since: 1,
        doc: "Plays the live wallpaper.",
        sig: "",
    },
    Fun {
        name: "wallpaper.toggle",
        since: 1,
        doc: "Holds or plays the live wallpaper.",
        sig: "",
    },
    Fun {
        name: "wallpaper.status",
        since: 1,
        doc: "The live wallpaper's state, why, and its file.",
        sig: "---@return { state: \"playing\"|\"paused\"|\"failed\"|\"still\", reason: string, path: string }",
    },
];

/// The functions for `kestrel --api-info`.
pub fn info() -> Value {
    API.iter()
        .map(|f| json!({ "name": f.name, "since": f.since, "doc": f.doc }))
        .collect()
}

fn lua_type(t: Ty, topic: Option<crate::api::Query>) -> String {
    match t {
        Ty::Str => "string".into(),
        Ty::Int => "integer".into(),
        Ty::Num => "number".into(),
        Ty::Bool => "boolean".into(),
        Ty::IntOrStr => "integer|string".into(),
        Ty::IntOrNull => "integer?".into(),
        Ty::Rows => topic.map_or_else(
            || "table[]".into(),
            |q| format!("kestrel.row.{}[]", class(q.name())),
        ),
    }
}

/// A registry name as a class name's part (`windows-rows` `windows_rows`).
fn class(name: &str) -> String {
    name.replace('-', "_")
}

fn quoted<'a>(names: impl Iterator<Item = &'a str>) -> String {
    names
        .map(|n| format!("\"{n}\""))
        .collect::<Vec<_>>()
        .join("|")
}

fn fields(out: &mut String, f: &[Field], topic: Option<crate::api::Query>) {
    for f in f {
        out.push_str(&format!("---@field {} {}\n", f.name, lua_type(f.ty, topic)));
    }
}

/// `kestrel.d.lua`.
pub fn text() -> String {
    let mut s = format!(
        "---@meta kestrel\n-- kestrel's Lua API, level {}: made by `kestrel --api-info --lua` from the shell \
         itself (an edit here is lost on the next update).\n\n",
        crate::api::LEVEL
    );
    s.push_str(&format!(
        "---@alias kestrel.event {}\n",
        quoted(Kind::all().map(Kind::name))
    ));
    s.push_str(&format!(
        "---@alias kestrel.read {}\n",
        quoted(QUERIES.iter().map(|q| q.name()))
    ));
    s.push_str(&format!(
        "---@alias kestrel.verb {}\n\n",
        quoted(crate::api::VERBS.iter().map(|v| v.name))
    ));
    s.push_str(
        "---A widget's look: its words and its icon (a name from kestrel's icon set, an icon \
         theme's name, or a file's path).\n---@class kestrel.chip\n---@field text? string\n\
         ---@field icon? string\n\n---A timer or a watched command; `stop` ends it.\n\
         ---@class kestrel.timer\nlocal timer = {}\nfunction timer:stop() end\n\n",
    );
    for q in QUERIES {
        s.push_str(&format!(
            "---{}\n---@class kestrel.row.{}\n",
            q.doc(),
            class(q.name())
        ));
        fields(&mut s, q.fields(), None);
        s.push('\n');
    }
    for k in Kind::all() {
        s.push_str(&format!(
            "---{}\n---@class kestrel.on.{}\n",
            k.doc(),
            class(k.name())
        ));
        fields(&mut s, k.fields(), Some(k.topic()));
        s.push('\n');
    }
    s.push_str(
        "---@class kestrel.widgets\n---@overload fun(name: string, spec: { interval?: number, \
         update?: fun(): (kestrel.chip|string|nil), click?: string|fun() })\n\
         ---@class kestrel.wallpaper\n\n---@class kestrel\n---@field widget kestrel.widgets\n\
         ---@field wallpaper kestrel.wallpaper\n---@field state table\nkestrel = {}\n\n",
    );
    for f in API {
        // A value, or the table called as a function (`kestrel.widget(name, spec)`, its
        // overload above).
        if f.sig == "field" || f.name == "widget" {
            continue;
        }
        s.push_str(&format!("---{}\n", f.doc));
        if !f.sig.is_empty() {
            s.push_str(f.sig);
            s.push('\n');
        }
        match f.name {
            "on" => {
                for k in Kind::all() {
                    s.push_str(&format!(
                        "---@overload fun(event: \"{}\", fn: fun(e: kestrel.on.{}))\n",
                        k.name(),
                        class(k.name())
                    ));
                }
            }
            "query" => {
                for q in QUERIES {
                    s.push_str(&format!(
                        "---@overload fun(what: \"{}\", n?: integer): kestrel.row.{}[]\n",
                        q.name(),
                        class(q.name())
                    ));
                }
            }
            _ => {}
        }
        let params: Vec<&str> = f
            .sig
            .lines()
            .filter_map(|l| l.strip_prefix("---@param "))
            .filter_map(|l| l.split_whitespace().next())
            .map(|p| p.trim_end_matches('?'))
            .collect();
        s.push_str(&format!(
            "function kestrel.{}({}) end\n\n",
            f.name,
            params.join(", ")
        ));
    }
    s
}

/// `.luarc.json` beside a new init.lua: lua-language-server reads kestrel's definitions, and
/// a plugin's `config` and `plugin_dir` are known names.
pub const LUARC: &str = r#"{
  "runtime.version": "Lua 5.4",
  "workspace.library": ["/usr/share/kestrel/lua"],
  "diagnostics.globals": ["config", "plugin_dir"]
}
"#;
