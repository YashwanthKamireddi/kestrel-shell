//! Which keys run what: the user's Hyprland binds with the command each one runs, so the
//! Command surface prints a row's real shortcut beside it (docs/research/POWER-USERS-2026-12-14.md
//! §5.1, U1: the expert path shown on the path the user already takes).
//!
//! Hyprland 0.56's own list (`j/binds`) does not say it: with the Lua config a bind's dispatcher
//! is a Lua value, listed as `HL.Dispatcher(exec_cmd)` with a reference number for its argument.
//! So the config is read the way Hyprland reads it: `~/.config/hypr/hyprland.lua` run in a Lua
//! of its own (Lua 5.4's string, table and math only) where `hl.bind` records the keys and what
//! they dispatch, `hl.dsp.exec_cmd("kestrel-msg toggle clipboard")` is the command line, and
//! every other `hl.*` call does nothing (nothing is started, set or written; `io.open` only
//! says whether a file is there, `require` loads the config's own files). A run is held to
//! a time limit as kestrel's own scripts are. Read off the UI thread when Command opens.

use mlua::{HookTriggers, Lua, Table, Value, VmState};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// One bind: its keys as drawn ("Super", "V") and what it runs.
#[derive(Clone, Debug, PartialEq)]
pub struct Bind {
    pub keys: Vec<String>,
    pub run: Run,
}

/// What a bind dispatches.
#[derive(Clone, Debug, PartialEq)]
pub enum Run {
    /// A command line (`hl.dsp.exec_cmd`).
    Exec(String),
    /// One of Hyprland's dispatchers by its path ("window.close", "window.fullscreen"), and a
    /// workspace number when it names one (`hl.dsp.window.move({ workspace = 2 })`).
    Dispatch(String, Option<i64>),
}

/// The longest the config is run for.
const LIMIT: Duration = Duration::from_millis(500);

/// The stand-in `hl`: binds recorded in `__binds`, dispatchers as tables naming themselves,
/// everything else a no-op that answers anything asked of it.
const PRELUDE: &str = r#"
__binds = {}
local NOOP = {}
local function noop() return setmetatable({}, NOOP) end
NOOP.__index = function() return noop() end
NOOP.__call = function() return noop() end
local function path(p)
  return setmetatable({}, {
    __index = function(_, k) return path(p == "" and k or (p .. "." .. k)) end,
    __call = function(_, ...) local a = { ... }; return { __kestrel = p, arg = a[1] } end,
  })
end
hl = setmetatable({
  dsp = path(""),
  bind = function(keys, d)
    if type(keys) == "string" then __binds[#__binds + 1] = { keys = keys, d = d } end
  end,
}, {
  __index = function(_, k)
    if type(k) == "string" and k:sub(1, 4) == "get_" then return function() return nil end end
    return noop()
  end,
})
"#;

/// The binds in `dir`'s `hyprland.lua` (and what it requires), or why they can't be read.
/// Blocking: for a background thread.
pub fn read() -> Result<Vec<Bind>, String> {
    let home = std::env::var_os("HOME").ok_or("HOME is not set")?;
    read_in(&PathBuf::from(home).join(".config/hypr"))
}

pub fn read_in(dir: &Path) -> Result<Vec<Bind>, String> {
    let main = dir.join("hyprland.lua");
    let text = std::fs::read_to_string(&main)
        .map_err(|e| format!("{} can't be read: {e}", main.display()))?;
    let lua = Lua::new_with(
        mlua::StdLib::STRING | mlua::StdLib::TABLE | mlua::StdLib::MATH,
        mlua::LuaOptions::default(),
    )
    .map_err(|e| e.to_string())?;
    let deadline = Instant::now() + LIMIT;
    lua.set_hook(
        HookTriggers::new().every_nth_instruction(10_000),
        move |_, _| {
            if Instant::now() > deadline {
                Err(mlua::Error::runtime("took too long"))
            } else {
                Ok(VmState::Continue)
            }
        },
    )
    .map_err(|e| e.to_string())?;
    let g = lua.globals();
    let err = |e: mlua::Error| e.to_string();
    // os.getenv only; io.open says whether a file is there (read only) and reads nothing.
    let os = lua.create_table().map_err(err)?;
    os.set(
        "getenv",
        lua.create_function(|_, k: String| Ok(std::env::var(k).ok()))
            .map_err(err)?,
    )
    .map_err(err)?;
    g.set("os", os).map_err(err)?;
    let io = lua.create_table().map_err(err)?;
    io.set(
        "open",
        lua.create_function(|lua, (p, mode): (String, Option<String>)| {
            if mode.is_some_and(|m| m.contains(['w', 'a', '+'])) || !Path::new(&p).is_file() {
                return Ok(Value::Nil);
            }
            let f = lua.create_table()?;
            f.set("close", lua.create_function(|_, _: Value| Ok(()))?)?;
            Ok(Value::Table(f))
        })
        .map_err(err)?,
    )
    .map_err(err)?;
    g.set("io", io).map_err(err)?;
    // `require("conf.keybinds")`: the config's own file, run once.
    let base = dir.to_path_buf();
    let loaded = lua.create_table().map_err(err)?;
    let loaded_key = lua.create_registry_value(loaded).map_err(err)?;
    g.set(
        "require",
        lua.create_function(move |lua, name: String| {
            let loaded: Table = lua.registry_value(&loaded_key)?;
            if let Ok(v) = loaded.get::<Value>(name.as_str())
                && !v.is_nil()
            {
                return Ok(v);
            }
            let file = base.join(format!("{}.lua", name.replace('.', "/")));
            let text = std::fs::read_to_string(&file)
                .map_err(|e| mlua::Error::runtime(format!("{name}: {e}")))?;
            let v: Value = lua.load(text).set_name(name.as_str()).call(())?;
            let v = if v.is_nil() { Value::Boolean(true) } else { v };
            loaded.set(name.as_str(), v.clone())?;
            Ok(v)
        })
        .map_err(err)?,
    )
    .map_err(err)?;
    lua.load(PRELUDE).exec().map_err(err)?;
    // A mistake part way through keeps the binds read before it, as Hyprland does.
    if let Err(e) = lua.load(text).set_name("hyprland.lua").exec() {
        log::warn!("keymap: hyprland.lua stopped early: {e}");
    }
    let list: Table = g.get("__binds").map_err(err)?;
    let mut out = Vec::new();
    for b in list.sequence_values::<Table>().flatten() {
        let Ok(keys) = b.get::<String>("keys") else {
            continue;
        };
        let Ok(d) = b.get::<Table>("d") else { continue };
        let Ok(kind) = d.get::<String>("__kestrel") else {
            continue;
        };
        let run = if kind == "exec_cmd" {
            match d.get::<String>("arg") {
                Ok(cmd) => Run::Exec(cmd),
                Err(_) => continue,
            }
        } else {
            let ws = d
                .get::<Table>("arg")
                .ok()
                .and_then(|a| a.get::<i64>("workspace").ok());
            Run::Dispatch(kind, ws)
        };
        out.push(Bind {
            keys: keys_of(&keys),
            run,
        });
    }
    Ok(out)
}

/// "SUPER + SHIFT + s" as drawn: ["Super", "Shift", "S"]. The one translation of Hyprland's
/// keys for every place that shows a bind (the shortcuts sheet, Settings › Shortcuts): Settings
/// had its own, "Super Enter" beside the sheet's "Super ↵" (CONSISTENCY-2026-12-16 B6).
pub fn keys_of(keys: &str) -> Vec<String> {
    keys.split('+')
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .map(|k| match k.to_uppercase().as_str() {
            "SUPER" | "MOD4" | "WIN" => "Super".into(),
            "SHIFT" => "Shift".into(),
            "CTRL" | "CONTROL" => "Ctrl".into(),
            "ALT" | "MOD1" => "Alt".into(),
            "RETURN" | "ENTER" => "\u{21b5}".into(),
            "PERIOD" => ".".into(),
            "COMMA" => ",".into(),
            "SLASH" => "/".into(),
            "PRINT" => "PrtSc".into(),
            "SPACE" => "Space".into(),
            "TAB" => "Tab".into(),
            "ESCAPE" => "Esc".into(),
            _ if k.chars().count() == 1 => k.to_uppercase(),
            _ => k.to_string(),
        })
        .collect()
}

/// The kestrel command a bind runs (`kestrel-msg <line>` or `kestrel <line>`), read.
pub fn command(run: &Run) -> Option<crate::api::Command> {
    let Run::Exec(line) = run else { return None };
    let rest = line
        .trim()
        .strip_prefix("kestrel-msg ")
        .or_else(|| line.trim().strip_prefix("kestrel "))?;
    match crate::api::parse(rest) {
        Ok(crate::api::Request::Do(c)) => Some(c),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn his_kind_of_config_is_read_without_running_anything() {
        let dir = std::env::temp_dir().join(format!("kestrel-keymap-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("conf")).unwrap();
        std::fs::write(
            dir.join("hyprland.lua"),
            r#"
local function load(m) local ok, e = pcall(require, m); if not ok then hl.exec_cmd("notify-send x") end end
hl.config({ general = { gaps_in = 4 } })
local f = io.open(os.getenv("HOME") .. "/nope.lua", "r")
if f then f:close() end
load("conf.keybinds")
"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("conf/keybinds.lua"),
            r#"
local kestrel = function(args) return hl.dsp.exec_cmd("kestrel-msg " .. args) end
local function in_group(i)
    local ws = hl.get_active_workspace()
    return (ws and ws.id or 1) + i - 1
end
hl.bind("SUPER + V", kestrel("toggle clipboard"), { description = "Shell: Clipboard" })
hl.bind("SUPER + Q", hl.dsp.window.close(), { description = "Window: Close" })
hl.bind("SUPER + W", hl.dsp.exec_cmd("brave"))
for i = 1, 2 do hl.bind("SUPER + SHIFT + " .. i, hl.dsp.window.move({ workspace = in_group(i) })) end
os.execute("touch /tmp/should-not-exist")
"#,
        )
        .unwrap();
        let b = read_in(&dir).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(b[0].keys, ["Super", "V"]);
        assert_eq!(
            command(&b[0].run),
            Some(crate::api::Command::Toggle(crate::api::Route::Command(
                crate::panels::command::Scope::Clipboard
            )))
        );
        assert_eq!(b[1].run, Run::Dispatch("window.close".into(), None));
        assert_eq!(b[2].run, Run::Exec("brave".into()));
        assert_eq!(b[4].run, Run::Dispatch("window.move".into(), Some(2)));
        assert_eq!(b[4].keys, ["Super", "Shift", "2"]);
    }
}
