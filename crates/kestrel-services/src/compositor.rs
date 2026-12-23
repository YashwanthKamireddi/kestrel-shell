//! What the shell asks of the compositor, in the shell's own words: focus a workspace or a
//! window, step through workspaces, start a program. The compositor in use carries it out;
//! Hyprland today (its IPC), and the place a Niri or Sway backend goes. Programs are started by
//! the compositor (or, without one kestrel knows, in their own systemd scope) so they never
//! belong to kestrel's service and survive its restarts.

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    FocusWorkspace(i32),
    /// A special workspace (by its name after "special:"; the scratchpad is "special") shown
    /// over the monitor in focus, or hidden again.
    ToggleSpecial(String),
    /// A window by its compositor address.
    FocusWindow(String),
    /// A command line, run by the user's shell.
    Exec(String),
    /// A file, folder or link, opened with its default app (crate::open).
    Open(String),
    /// A key with modifiers ("CTRL SHIFT", "V") sent straight to the focused window by the
    /// compositor (no virtual keyboard: wtype's own keymap put "v" on the keycode that is
    /// Escape in the real layout, so Ctrl+Shift+V reached Hyprland as Ctrl+Shift+Escape).
    /// The window it goes to (by address); None: the focused one.
    Shortcut(String, String, Option<String>),
    /// Something done to a window (by its compositor address).
    Window(String, WindowOp),
    /// The window of an app (by its class) focused: its workspace shown.
    FocusApp(String),
    /// The screens' power: on, or off (DPMS) until something wakes them.
    Screens(bool),
    /// The session ended: the compositor exits, and the login screen comes.
    Exit,
}

/// What can be done to a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowOp {
    /// Asked to close, as its own close button does (it may ask to save).
    Close,
    /// Its process ended at once (SIGKILL), for an app that no longer answers.
    Kill,
    /// Floating or tiled, whichever it is not.
    Float,
    /// Shown on every workspace over the others, or no longer; a tiled window floats first
    /// (only a floating window can be pinned).
    Pin,
    /// Fullscreen, or back from it.
    Fullscreen,
    /// Moved to a workspace, staying where you are.
    MoveTo(i32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Hyprland,
    Other,
}

/// The compositor kestrel runs under.
pub fn detect() -> Kind {
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
        Kind::Hyprland
    } else {
        Kind::Other
    }
}

/// Carries out `a`: Ok, or why not, in words for the island (logged here with the detail).
/// Before, every failure stayed in the log: a tap that started nothing said nothing.
pub async fn run(a: Action) -> Result<(), String> {
    // What opens it is worked out now (the file may not have existed when the action was made).
    let a = match a {
        Action::Open(target) => {
            match tokio::task::spawn_blocking(move || super::open::command(&target)).await {
                Ok(Ok(cmd)) => Action::Exec(cmd),
                Ok(Err(why)) => {
                    log::error!("open: {why}");
                    return Err(why);
                }
                Err(e) => {
                    log::error!("open: the lookup ended ({e})");
                    return Err("Its app could not be found".into());
                }
            }
        }
        a => a,
    };
    // An app or command: a unit of its own in app.slice (`systemd::launch`), on any
    // compositor. One path: a refusal is an error to fix, not a reason to start it another way.
    if let Action::Exec(cmd) = &a {
        return match super::systemd::launch(cmd).await {
            Ok(unit) => {
                log::info!("started {unit}");
                Ok(())
            }
            Err(e) => {
                log::error!("could not start {cmd:?}: systemd refused its app unit: {e}");
                Err(format!("systemd refused it: {e}"))
            }
        };
    }
    match detect() {
        Kind::Hyprland => {
            // In order, each once the last is done (pinning floats the window first); the
            // first refusal ends it.
            for lua in hyprland_lua(&a) {
                super::hyprland::dispatch(lua).await?;
            }
            Ok(())
        }
        Kind::Other => {
            log::error!("compositor: {a:?} needs Hyprland");
            Err("Needs Hyprland".into())
        }
    }
}

impl Action {
    /// What the island says when it fails ("Not opened: ...").
    pub fn failed_words(&self) -> &'static str {
        match self {
            Action::Exec(_) => "Not started",
            Action::Open(_) => "Not opened",
            Action::FocusWorkspace(_) => "Workspace not changed",
            Action::ToggleSpecial(_) => "Not shown",
            Action::FocusWindow(_) => "Window not focused",
            Action::Shortcut(..) => "Not pasted",
            Action::Window(..) => "Window not changed",
            Action::FocusApp(_) => "Not shown",
            Action::Screens(_) => "Screens not changed",
            Action::Exit => "Not logged out",
        }
    }
}

/// A class matched as itself in Hyprland's regex ("org.gnome.Calculator": its dots literal).
fn regex_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if "\\.+*?()|[]{}^$".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// The action as Hyprland Lua dispatchers, run in order.
fn hyprland_lua(a: &Action) -> Vec<String> {
    let quote = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let one = match a {
        Action::FocusWorkspace(id) => format!("hl.dsp.focus({{ workspace = \"{id}\" }})"),
        Action::ToggleSpecial(name) => {
            format!("hl.dsp.workspace.toggle_special(\"{}\")", quote(name))
        }
        Action::FocusWindow(addr) => {
            format!("hl.dsp.focus({{ window = \"address:{}\" }})", quote(addr))
        }
        Action::FocusApp(class) => format!(
            "hl.dsp.focus({{ window = \"class:^({})$\" }})",
            quote(&regex_escape(class))
        ),
        Action::Screens(on) => format!(
            "hl.dsp.dpms({{ action = \"{}\" }})",
            if *on { "enable" } else { "disable" }
        ),
        Action::Exit => "hl.dsp.exit()".into(),
        // Started as app units in run(), never through the compositor.
        Action::Exec(_) | Action::Open(_) => {
            unreachable!("Open and Exec are started as app units in run()")
        }
        Action::Shortcut(mods, key, window) => {
            // Sent to that window by Hyprland, which gives it the keyboard for the shortcut
            // (whatever has it now, a panel included) and gives it back.
            let to = window
                .as_ref()
                .map(|w| format!(", window = \"address:{}\"", quote(w)))
                .unwrap_or_default();
            format!(
                "hl.dsp.send_shortcut({{ mods = \"{}\", key = \"{}\"{to} }})",
                quote(mods),
                quote(key)
            )
        }
        // Hyprland 0.57's window dispatchers each take the window as `window`
        // (src/config/lua/bindings/LuaBindingsDispatchers.cpp: `pushWindowUpval`).
        Action::Window(addr, op) => {
            let w = format!("window = \"address:{}\"", quote(addr));
            match op {
                WindowOp::Close => format!("hl.dsp.window.close({{ {w} }})"),
                WindowOp::Kill => format!("hl.dsp.window.kill({{ {w} }})"),
                WindowOp::Float => {
                    format!("hl.dsp.window.float({{ action = \"toggle\", {w} }})")
                }
                WindowOp::Pin => {
                    return vec![
                        format!("hl.dsp.window.float({{ action = \"enable\", {w} }})"),
                        format!("hl.dsp.window.pin({{ action = \"toggle\", {w} }})"),
                    ];
                }
                WindowOp::Fullscreen => format!(
                    "hl.dsp.window.fullscreen({{ mode = \"fullscreen\", action = \"toggle\", {w} }})"
                ),
                WindowOp::MoveTo(id) => {
                    format!("hl.dsp.window.move({{ workspace = \"{id}\", follow = false, {w} }})")
                }
            }
        }
    };
    vec![one]
}

#[cfg(test)]
mod tests {
    use super::{Action, WindowOp, hyprland_lua};

    /// The session's, the screens' and an app's window as Hyprland's dispatchers, in one place
    /// (they were Lua strings written in four other files: STRUCTURE-AUDIT 2026-12-17 #5).
    #[test]
    fn the_session_screens_and_an_apps_window() {
        assert_eq!(hyprland_lua(&Action::Exit), ["hl.dsp.exit()"]);
        assert_eq!(
            hyprland_lua(&Action::Screens(false)),
            ["hl.dsp.dpms({ action = \"disable\" })"]
        );
        assert_eq!(
            hyprland_lua(&Action::FocusApp("org.gnome.Calculator".into())),
            ["hl.dsp.focus({ window = \"class:^(org\\\\.gnome\\\\.Calculator)$\" })"]
        );
    }

    #[test]
    fn hyprland_dispatchers() {
        assert_eq!(
            hyprland_lua(&Action::FocusWorkspace(3)),
            ["hl.dsp.focus({ workspace = \"3\" })"]
        );
        assert_eq!(
            hyprland_lua(&Action::ToggleSpecial("special".into())),
            ["hl.dsp.workspace.toggle_special(\"special\")"]
        );
        let w = |op| hyprland_lua(&Action::Window("0x5a".into(), op));
        assert_eq!(
            w(WindowOp::MoveTo(4)),
            [
                "hl.dsp.window.move({ workspace = \"4\", follow = false, window = \"address:0x5a\" })"
            ]
        );
        assert_eq!(
            w(WindowOp::Pin),
            [
                "hl.dsp.window.float({ action = \"enable\", window = \"address:0x5a\" })",
                "hl.dsp.window.pin({ action = \"toggle\", window = \"address:0x5a\" })"
            ]
        );
        assert_eq!(
            w(WindowOp::Kill),
            ["hl.dsp.window.kill({ window = \"address:0x5a\" })"]
        );
    }
}
