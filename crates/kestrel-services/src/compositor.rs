//! What the shell asks of the compositor, in the shell's own words: focus a workspace or a
//! window, step through workspaces, start a program. The compositor in use carries it out;
//! Hyprland today (its IPC), and the place a Niri or Sway backend goes. Programs are started by
//! the compositor (or, without one kestrel knows, in their own systemd scope) so they never
//! belong to kestrel's service and survive its restarts.

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    FocusWorkspace(i32),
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

/// Carries out `a`.
pub async fn run(a: Action) {
    // What opens it is worked out now (the file may not have existed when the action was made).
    let a = match a {
        Action::Open(target) => {
            match tokio::task::spawn_blocking(move || super::open::command(&target)).await {
                Ok(Ok(cmd)) => Action::Exec(cmd),
                Ok(Err(why)) => {
                    log::warn!("open: {why}");
                    return;
                }
                Err(_) => return,
            }
        }
        a => a,
    };
    match detect() {
        Kind::Hyprland => {
            // In order, each once the last is done (pinning floats the window first).
            for lua in hyprland_lua(&a) {
                super::hyprland::dispatch(lua).await;
            }
        }
        Kind::Other => {
            if let Action::Exec(cmd) = a {
                let _ = tokio::process::Command::new("systemd-run")
                    .args(["--user", "--scope", "--quiet", "--", "sh", "-c", &cmd])
                    .spawn();
            } else {
                log::warn!("compositor: {a:?} is not supported here");
            }
        }
    }
}

/// The action as Hyprland Lua dispatchers, run in order.
fn hyprland_lua(a: &Action) -> Vec<String> {
    let quote = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let one = match a {
        Action::FocusWorkspace(id) => format!("hl.dsp.focus({{ workspace = \"{id}\" }})"),
        Action::FocusWindow(addr) => {
            format!("hl.dsp.focus({{ window = \"address:{}\" }})", quote(addr))
        }
        Action::Exec(cmd) => format!("hl.dsp.exec_cmd(\"{}\")", quote(cmd)),
        // Resolved to an Exec in run().
        Action::Open(_) => unreachable!("Open is resolved to an Exec in run()"),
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
        // Hyprland 0.56's window dispatchers each take the window as `window`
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

    #[test]
    fn hyprland_dispatchers() {
        assert_eq!(
            hyprland_lua(&Action::FocusWorkspace(3)),
            ["hl.dsp.focus({ workspace = \"3\" })"]
        );
        assert_eq!(
            hyprland_lua(&Action::Exec("kitty --title \"x\"".into())),
            ["hl.dsp.exec_cmd(\"kitty --title \\\"x\\\"\")"]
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
