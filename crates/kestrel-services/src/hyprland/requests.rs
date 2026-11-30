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
        let mut s = UnixStream::connect(dir.join(".socket.sock")).await?;
        s.write_all(cmd.as_bytes()).await?;
        let mut out = String::new();
        s.read_to_string(&mut out).await?;
        anyhow::Ok(out)
    };
    tokio::time::timeout(ANSWER_WAIT, ask)
        .await
        .map_err(|_| anyhow::anyhow!("Hyprland did not answer within {ANSWER_WAIT:?}"))?
}

/// Runs a Hyprland Lua dispatch, e.g. `hl.dsp.focus({ workspace = "3" })`.
pub async fn dispatch(lua: String) {
    match request(&format!("dispatch {lua}")).await {
        Ok(r) if r.trim() == "ok" => {}
        Ok(r) => log::warn!("hyprland dispatch {lua}: {r}"),
        Err(e) => log::warn!("hyprland dispatch {lua}: {e}"),
    }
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
    let r = request("j/cursorpos").await.ok()?;
    let v: serde_json::Value = serde_json::from_str(&r).ok()?;
    Some((v["x"].as_f64()? as f32, v["y"].as_f64()? as f32))
}

/// Reloads the config files.
pub async fn reload() {
    if let Err(e) = request("reload").await {
        log::warn!("hyprland reload: {e}");
    }
}

/// Runs Hyprland Lua at runtime (not saved to the config).
pub async fn eval(lua: String) {
    match request(&format!("eval {lua}")).await {
        Ok(r) if r.trim() == "ok" => {}
        Ok(r) => log::warn!("hyprland eval: {r}"),
        Err(e) => log::warn!("hyprland eval: {e}"),
    }
}

/// Game mode: animations, blur and shadows off. Turning it off reloads the config, which
/// restores whatever the user configured.
/// Game mode: window animations, blur, shadows and rounding off and the gaps cut to a sliver,
/// so a game gets the GPU and the screen. The settings it changes are saved first and put back
/// exactly when it ends (a config reload would re-apply monitors too and flash the screen).
pub async fn game_mode(on: bool) {
    let saved = std::env::var_os("XDG_RUNTIME_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        // Per Hyprland session: game mode is that session's (a nested one, the test rig, has
        // its own; one file for both let either restore the other's look).
        .join(format!(
            "kestrel-game-restore-{}.lua",
            std::env::var("HYPRLAND_INSTANCE_SIGNATURE").unwrap_or_default()
        ));
    let cmd = if on {
        if !saved.is_file()
            && let Some(restore) = current_look().await
        {
            // Whole: a cut file would be evaluated as Lua when game mode ends.
            let _ = crate::files::write_atomic(&saved, restore.as_bytes());
        }
        "eval hl.config({ animations = { enabled = false }, decoration = { rounding = 0, \
         blur = { enabled = false }, shadow = { enabled = false } }, \
         general = { gaps_in = 0, gaps_out = 0 } })"
            .to_string()
    } else {
        match std::fs::read_to_string(&saved) {
            Ok(restore) => {
                let _ = std::fs::remove_file(&saved);
                format!("eval {restore}")
            }
            // Nothing saved (it was turned on by an older build): the config has the values.
            Err(_) => "reload".to_string(),
        }
    };
    match request(&cmd).await {
        Ok(r) if r.trim() == "ok" => {}
        Ok(r) => log::warn!("game mode: {r}"),
        Err(e) => log::warn!("game mode: {e}"),
    }
}

/// The current values of what game mode changes, as a Lua call that restores them.
pub(super) async fn current_look() -> Option<String> {
    #[derive(Deserialize)]
    struct Opt {
        #[serde(default)]
        bool: Option<bool>,
        #[serde(default)]
        int: Option<i64>,
        #[serde(default)]
        css: Option<String>,
    }
    async fn get(key: &str) -> Option<Opt> {
        serde_json::from_str(&request(&format!("j/getoption {key}")).await.ok()?).ok()
    }
    let flag = |o: Option<Opt>| o.and_then(|o| o.bool).unwrap_or(true);
    let gap = |o: Option<Opt>, d: i64| {
        o.and_then(|o| o.css)
            .and_then(|c| c.split_whitespace().next()?.parse().ok())
            .unwrap_or(d)
    };
    let anim = flag(get("animations:enabled").await);
    let blur = flag(get("decoration:blur:enabled").await);
    let shadow = flag(get("decoration:shadow:enabled").await);
    let rounding = get("decoration:rounding").await?.int.unwrap_or(0);
    let gaps_in = gap(get("general:gaps_in").await, 5);
    let gaps_out = gap(get("general:gaps_out").await, 8);
    Some(format!(
        "hl.config({{ animations = {{ enabled = {anim} }}, decoration = {{ rounding = {rounding}, \
         blur = {{ enabled = {blur} }}, shadow = {{ enabled = {shadow} }} }}, \
         general = {{ gaps_in = {gaps_in}, gaps_out = {gaps_out} }} }})"
    ))
}

/// Caps Lock and Num Lock as the keyboard Hyprland types with has them.
pub async fn locks() -> (bool, bool) {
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
    let Ok(raw) = request("j/devices").await else {
        return (false, false);
    };
    let Ok(d) = serde_json::from_str::<Devices>(&raw) else {
        return (false, false);
    };
    // The keyboard Hyprland types with ("main": keyd's virtual one here): the others keep
    // their own lock state (a lid's buttons, a mouse's keys report Num Lock on forever), so
    // "any of them" said on when it was turned off.
    let Some(k) = d
        .keyboards
        .iter()
        .find(|k| k.main)
        .or_else(|| d.keyboards.first())
    else {
        return (false, false);
    };
    (k.caps, k.num)
}
