//! Asking Hyprland over its socket: requests and dispatches, Lua evaluated in its config, the
//! cursor, reloading, game mode, and the keyboard's lock keys.

use super::*;

pub(crate) fn socket_dir() -> Option<PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
    let sig = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
    Some(PathBuf::from(runtime).join("hypr").join(sig))
}

/// `request`, for code that is not async (it blocks: call it off the UI thread).
pub fn request_blocking(cmd: &str) -> anyhow::Result<String> {
    use std::io::{Read, Write};
    let dir = socket_dir().ok_or_else(|| anyhow::anyhow!("not running under Hyprland"))?;
    let mut s = std::os::unix::net::UnixStream::connect(dir.join(".socket.sock"))?;
    s.set_read_timeout(Some(ANSWER_WAIT))?;
    s.set_write_timeout(Some(ANSWER_WAIT))?;
    s.write_all(cmd.as_bytes())?;
    let mut out = String::new();
    s.read_to_string(&mut out)?;
    Ok(out)
}

/// How long Hyprland has to answer a request (it answers in milliseconds). Without a limit a
/// compositor stuck on one frame held the workspaces' stream, and anything else asking, for
/// as long as it was stuck; the request itself is still carried out when Hyprland gets to it.
const ANSWER_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

pub(crate) async fn request(cmd: &str) -> anyhow::Result<String> {
    let dir = socket_dir().ok_or_else(|| anyhow::anyhow!("not running under Hyprland"))?;
    let ask = async {
        let mut s = connect(&dir.join(".socket.sock")).await?;
        s.write_all(cmd.as_bytes()).await?;
        let mut out = String::new();
        s.read_to_string(&mut out).await?;
        anyhow::Ok(out)
    };
    tokio::time::timeout(ANSWER_WAIT, ask)
        .await
        .map_err(|_| anyhow::anyhow!("Hyprland did not answer within {ANSWER_WAIT:?}"))?
}

/// A connection to Hyprland's request socket, waited for while its queue of connections not
/// yet taken is full: a blocking connect (hyprctl's) waits there, a non-blocking one (tokio's)
/// fails at once with EAGAIN, which failed the whole state read and held the bar's state back
/// 1 s, then 2, 4, 8 (rig, outputs added and removed in bursts, 2026-12-16). Bounded by the
/// caller's `ANSWER_WAIT`.
async fn connect(path: &std::path::Path) -> std::io::Result<UnixStream> {
    loop {
        match UnixStream::connect(path).await {
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
            r => return r,
        }
    }
}

/// Hyprland's answer to a dispatch or an eval: Ok on "ok", else its words (or why it did not
/// answer) as the error, logged with what was asked. Before, both returned nothing and a
/// refusal stayed in the log.
fn answered(what: &str, lua: &str, r: anyhow::Result<String>) -> Result<(), String> {
    let why = match r {
        Ok(r) if r.trim() == "ok" => return Ok(()),
        Ok(r) => r.trim().to_string(),
        Err(e) => e.to_string(),
    };
    log::error!("hyprland {what} {lua}: {why}");
    Err(format!("Hyprland: {why}"))
}

/// Runs a Hyprland Lua dispatch, e.g. `hl.dsp.focus({ workspace = "3" })`.
pub async fn dispatch(lua: String) -> Result<(), String> {
    answered("dispatch", &lua, request(&format!("dispatch {lua}")).await)
}

/// An option's current value as Hyprland reports it (`{"int": 35, "set": true}` and so on).
pub async fn option(name: &str) -> Option<serde_json::Value> {
    let r = request(&format!("j/getoption {name}")).await.ok()?;
    serde_json::from_str(&r).ok()
}

/// Sets the cursor theme and size for Hyprland and the apps it draws for (`setcursor`).
pub async fn set_cursor(theme: &str, size: u32) {
    if let Err(e) = request(&format!("setcursor {theme} {size}")).await {
        log::warn!("hyprland setcursor: {e}");
    }
}

/// Where the pointer is, in the layout's coordinates (`cursorpos`): what a surface opening
/// under it does not know until the pointer moves.
pub async fn cursor() -> Option<(f32, f32)> {
    cursor_of(&request("j/cursorpos").await.ok()?)
}

/// `j/cursorpos`'s answer read (`{"x": 731, "y": 570}`).
fn cursor_of(raw: &str) -> Option<(f32, f32)> {
    let v: serde_json::Value = serde_json::from_str(raw).ok()?;
    Some((v["x"].as_f64()? as f32, v["y"].as_f64()? as f32))
}

/// Reloads the config files.
pub async fn reload() {
    if let Err(e) = request("reload").await {
        log::warn!("hyprland reload: {e}");
    }
}

/// Environment variables set for the apps Hyprland starts from now on, this session only (the
/// config's own lines set them at the next start).
pub async fn set_env(vars: &[(&str, &str)]) -> Result<(), String> {
    let q = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let lua = vars
        .iter()
        .map(|(k, v)| format!("hl.env(\"{}\", \"{}\")", q(k), q(v)))
        .collect::<Vec<_>>()
        .join(" ");
    eval(lua).await
}

/// Runs Hyprland Lua at runtime (not saved to the config).
pub async fn eval(lua: String) -> Result<(), String> {
    answered("eval", &lua, request(&format!("eval {lua}")).await)
}

/// The layer namespace of what never goes into a screen share or another app's capture: Command
/// (and its clipboard history), the password prompts and the approval card, the Desk while it
/// shows a network's password; the user's own screenshots show it as the user sees it
/// (`private_shown_while`). kestrel's other surfaces are on namespaces of their own kinds
/// ("kestrel-panel"…), so these can be singled out.
pub const PRIVATE_LAYER: &str = "kestrel-private";

/// `PRIVATE_LAYER` kept out of every capture: Hyprland 0.57's `no_screen_share` layer rule
/// (src/desktop/rule/layerRule/LayerRuleEffectContainer.cpp) draws a black box in its place
/// in a shared or recorded screen and leaves it out of a shared window or workspace
/// (src/managers/screenshare/ScreenshareFrame.cpp), as macOS's `NSWindow.sharingType = .none`
/// and niri's `block-out-from "screencast"` do. Not animated by the compositor: kestrel draws
/// every change at once, and the user's own `no_anim` rule names kestrel's other namespaces only.
/// `kept_out` false: shown to captures, for the user's own screenshot (`private_shown_while`).
fn private_rule(kept_out: bool) -> String {
    format!(
        "hl.layer_rule({{ name = \"{PRIVATE_LAYER}\", match = {{ namespace = \"^{PRIVATE_LAYER}$\" }}, \
         no_screen_share = {kept_out}, no_anim = true }})"
    )
}

/// `take` (a blocking copy of the screen, run off the async threads) with `PRIVATE_LAYER` in
/// the picture as the user sees it, then kept out of captures again at once, whatever came of it: for
/// the user's own screenshot, taken only while nothing else copies the screen (the caller knows). The
/// rule holds for every client that copies the screen, kestrel's own too: Command was a black
/// box the height of the screen in screenshots, and the region picker's picture of the
/// screen turned it black the moment the key was pressed (rig, 2026-12-15). The named rule
/// replaces itself on the mapped layers at once, and nothing on screen changes: Hyprland reads
/// it only when it renders a copy (ScreenshareFrame.cpp; rig, the Desk open through six
/// changes: 154 frames recorded, none differed).
pub async fn private_shown_while<T: Send + 'static>(
    take: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    // Refused (logged by `answered`): taken as it is, the layer black.
    let lifted = eval(private_rule(false)).await.is_ok();
    let taken = tokio::task::spawn_blocking(take)
        .await
        .map_err(|e| e.to_string());
    if lifted {
        let _ = eval(private_rule(true)).await;
    }
    taken
}

/// Sets kestrel's runtime layer rule (`private_rule`): when Hyprland starts being followed and
/// after every config reload (a reload drops the rules set at runtime). kestrel's glass, every
/// surface of it, blurs what is really behind it (rules.lua `xray = false` for every
/// layer, a call 2026-12-15 "all the panels have fake blur"): a rule of kestrel's that blurred
/// the wallpaper alone, for one tone across the bar and a sheet joined to it, read as fake.
pub async fn keep_layer_rules() {
    // A refusal is logged by `answered`.
    let _ = eval(private_rule(true)).await;
}

/// Game mode: window animations, blur, shadows and rounding off and the gaps cut to a sliver,
/// so a game gets the GPU and the screen. The settings it changes are saved first and put back
/// exactly when it ends (a config reload would re-apply monitors too and flash the screen).
/// Ok, or why not, for the shell to say. It is never turned on without the whole look read and
/// saved: before, a failed read or write turned it on anyway, made-up values (blur on, gaps 5)
/// stood in for options that did not answer, and turning it off reloaded the config.
pub async fn game_mode(on: bool) -> Result<(), String> {
    let r = game_mode_inner(on).await;
    if let Err(e) = &r {
        log::error!("game mode {}: {e}", if on { "on" } else { "off" });
    }
    r
}

async fn game_mode_inner(on: bool) -> Result<(), String> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR is not set")?;
    // Per Hyprland session: game mode is that session's (a nested one, the test rig, has its
    // own; one file for both let either restore the other's look).
    let saved = std::path::PathBuf::from(runtime).join(format!(
        "kestrel-game-restore-{}.lua",
        std::env::var("HYPRLAND_INSTANCE_SIGNATURE").unwrap_or_default()
    ));
    let cmd = if on {
        if !saved.is_file() {
            let restore = current_look().await?;
            // Whole: a cut file would be evaluated as Lua when game mode ends.
            crate::files::write_atomic(&saved, restore.as_bytes())
                .map_err(|e| format!("the look could not be saved ({e})"))?;
        }
        "eval hl.config({ animations = { enabled = false }, decoration = { rounding = 0, \
         blur = { enabled = false }, shadow = { enabled = false } }, \
         general = { gaps_in = 0, gaps_out = 0 } })"
            .to_string()
    } else {
        let restore = std::fs::read_to_string(&saved)
            .map_err(|e| format!("the saved look could not be read ({e})"))?;
        format!("eval {restore}")
    };
    match request(&cmd).await {
        Ok(r) if r.trim() == "ok" => {}
        Ok(r) => return Err(format!("Hyprland: {}", r.trim())),
        Err(e) => return Err(e.to_string()),
    }
    // Gone only once it was put back: a refused restore keeps it for the next try.
    if !on && let Err(e) = std::fs::remove_file(&saved) {
        log::error!("game mode: {} not removed ({e})", saved.display());
    }
    Ok(())
}

/// The current values of what game mode changes, as a Lua call that restores them: an error
/// when any option did not answer as expected (nothing is made up).
pub(super) async fn current_look() -> Result<String, String> {
    #[derive(Deserialize)]
    struct Opt {
        #[serde(default)]
        bool: Option<bool>,
        #[serde(default)]
        int: Option<i64>,
        #[serde(default)]
        css: Option<String>,
    }
    async fn get(key: &str) -> Result<Opt, String> {
        let r = request(&format!("j/getoption {key}"))
            .await
            .map_err(|e| format!("{key}: {e}"))?;
        serde_json::from_str(&r).map_err(|e| format!("{key}: {e} ({})", r.trim()))
    }
    async fn flag(key: &str) -> Result<bool, String> {
        get(key)
            .await?
            .bool
            .ok_or_else(|| format!("{key} is not a flag"))
    }
    // A gap as Lua: all four sides, in CSS order (top right bottom left), as Hyprland's
    // `css_gap` takes them; only the first was kept before, so "10 20 10 20" came back as 10.
    async fn gap(key: &str) -> Result<String, String> {
        let css = get(key)
            .await?
            .css
            .ok_or_else(|| format!("{key} is not a gap"))?;
        let sides: Vec<i64> = css
            .split_whitespace()
            .map(str::parse)
            .collect::<Result<_, _>>()
            .map_err(|e| format!("{key} {css:?}: {e}"))?;
        let [t, r, b, l] = sides[..] else {
            return Err(format!("{key} {css:?} is not four sides"));
        };
        Ok(format!(
            "{{ top = {t}, right = {r}, bottom = {b}, left = {l} }}"
        ))
    }
    let anim = flag("animations:enabled").await?;
    let blur = flag("decoration:blur:enabled").await?;
    let shadow = flag("decoration:shadow:enabled").await?;
    let rounding = get("decoration:rounding")
        .await?
        .int
        .ok_or("decoration:rounding is not a number")?;
    let gaps_in = gap("general:gaps_in").await?;
    let gaps_out = gap("general:gaps_out").await?;
    Ok(format!(
        "hl.config({{ animations = {{ enabled = {anim} }}, decoration = {{ rounding = {rounding}, \
         blur = {{ enabled = {blur} }}, shadow = {{ enabled = {shadow} }} }}, \
         general = {{ gaps_in = {gaps_in}, gaps_out = {gaps_out} }} }})"
    ))
}

/// Caps Lock and Num Lock as the keyboard Hyprland types with has them; None (logged) when
/// Hyprland did not say: a failed read is not "off" (it showed "Caps Lock off" with the lock on).
pub async fn locks() -> Option<(bool, bool)> {
    let read = match request("j/devices").await {
        Ok(raw) => locks_of(&raw),
        Err(e) => Err(e.to_string()),
    };
    read.map_err(|e| log::warn!("lock keys: Hyprland's keyboards not read ({e})"))
        .ok()
}

/// `j/devices`'s answer read: Caps Lock and Num Lock of the keyboard Hyprland types with ("main":
/// keyd's virtual one here). The others keep their own lock state (a lid's buttons, a mouse's
/// keys report Num Lock on forever), so "any of them" said on when it was turned off.
fn locks_of(raw: &str) -> Result<(bool, bool), String> {
    #[derive(Deserialize)]
    struct Kb {
        #[serde(rename = "capsLock", default)]
        caps: bool,
        #[serde(rename = "numLock", default)]
        num: bool,
        #[serde(default)]
        main: bool,
    }
    #[derive(Deserialize)]
    struct Devices {
        keyboards: Vec<Kb>,
    }
    let d: Devices = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    let k = d
        .keyboards
        .iter()
        .find(|k| k.main)
        .or_else(|| d.keyboards.first())
        .ok_or("no keyboard")?;
    Ok((k.caps, k.num))
}

/// What kestrel reads from Hyprland, pinned on its 0.57 answers (STRUCTURE-AUDIT 2026-12-17 B3:
/// these had no tests, so a changed shape after an upgrade showed as wrong data).
#[cfg(test)]
mod answers {
    use super::{answered, cursor_of, locks_of};

    #[test]
    fn the_main_keyboards_locks() {
        let raw = r#"{"keyboards": [
            {"name": "dell-kb216-wired-keyboard-system-control", "capsLock": true,
             "numLock": true, "main": false},
            {"name": "dell-kb216-wired-keyboard", "capsLock": false, "numLock": true,
             "main": true}]}"#;
        assert_eq!(locks_of(raw), Ok((false, true)));
        assert!(locks_of(r#"{"keyboards": []}"#).is_err());
        assert!(locks_of("unknown request").is_err());
    }

    #[test]
    fn the_pointer() {
        assert_eq!(cursor_of(r#"{"x": 731, "y": 570}"#), Some((731.0, 570.0)));
        assert_eq!(cursor_of("{}"), None);
    }

    #[test]
    fn a_dispatch_is_done_on_ok_and_said_otherwise() {
        assert_eq!(answered("dispatch", "x", Ok("ok\n".into())), Ok(()));
        assert_eq!(
            answered("dispatch", "x", Ok("Invalid dispatcher".into())),
            Err("Hyprland: Invalid dispatcher".into())
        );
    }
}
