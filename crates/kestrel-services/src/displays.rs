//! Displays: each screen's mode (resolution and refresh), scale, rotation, place and whether
//! it is on, read from Hyprland, changed live (`hl.monitor`) and kept in
//! ~/.config/hypr/hyprmon.lua, the layout file hyprland.lua loads after conf/monitors.lua
//! (whose failover stays as it is).
//!
//! **Display sets** (P17): a layout kept in Settings is also remembered for its set of
//! screens, each screen by what its EDID names it (make, model and serial: Hyprland's
//! description), never by its connector, whose name changes with the port or the dock (kanshi
//! keys its profiles the same way, kanshi(5); GNOME's monitors.xml and KDE's kscreen keep one
//! layout per set of monitors). They are kept in `$XDG_STATE_HOME/kestrel/displays.json`. When
//! the screens plugged in change, the layout kept for the new set is applied and written to
//! hyprmon.lua, so a reload and the next login start with it (`follow`).
//!
//! **Workspaces come home** (L3): a workspace remembers the screen it was on (by its EDID, as
//! above); when that screen comes back, under any connector, the workspace goes back to it.
//! Hyprland does the same by connector name only (src/state/workspace/LifecyclePolicy.cpp at
//! v0.57.2, `m_returnMonitors`), so a screen back on another port lost its workspaces.
//!
//! **Present** (P17): every other screen shows the built-in one's picture, and back
//! (`present`).

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

/// One screen.
#[derive(Clone, Debug, PartialEq)]
pub struct Display {
    /// Connector ("HDMI-A-1", "eDP-1").
    pub name: String,
    /// What people call it ("LG 27UL850", "Built-in display").
    pub label: String,
    pub enabled: bool,
    pub width: u32,
    pub height: u32,
    /// Hz.
    pub refresh: f32,
    pub x: i32,
    pub y: i32,
    pub scale: f32,
    /// 0 normal, 1 90°, 2 180°, 3 270°.
    pub transform: u8,
    /// Modes it offers: (width, height, Hz), best first.
    pub modes: Vec<(u32, u32, f32)>,
    /// Shows the same picture as this screen (its connector) instead of its own space.
    pub mirror: Option<String>,
    /// The screen itself, as its EDID names it ("Dell Inc. DELL E2216HV 0A1B2C3D4E5F": make,
    /// model and serial); its connector when Hyprland gives none. What a layout is kept by.
    pub desc: String,
}

impl Display {
    /// Its sizes, each once, best first.
    pub fn sizes(&self) -> Vec<(u32, u32)> {
        let mut v: Vec<(u32, u32)> = Vec::new();
        for (w, h, _) in &self.modes {
            if !v.contains(&(*w, *h)) {
                v.push((*w, *h));
            }
        }
        v
    }

    /// The refresh rates it offers at a size, highest first.
    pub fn rates(&self, w: u32, h: u32) -> Vec<f32> {
        let mut v: Vec<f32> = self
            .modes
            .iter()
            .filter(|m| m.0 == w && m.1 == h)
            .map(|m| m.2)
            .collect();
        v.sort_by(|a, b| b.total_cmp(a));
        v.dedup_by(|a, b| (*a - *b).abs() < 0.5);
        v
    }
}

#[derive(Deserialize)]
struct Raw {
    #[serde(default)]
    id: i64,
    name: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    width: u32,
    #[serde(default)]
    height: u32,
    #[serde(default, rename = "refreshRate")]
    refresh_rate: f32,
    #[serde(default)]
    x: i32,
    #[serde(default)]
    y: i32,
    #[serde(default = "one")]
    scale: f32,
    #[serde(default)]
    transform: u8,
    #[serde(default)]
    disabled: bool,
    #[serde(default, rename = "availableModes")]
    available_modes: Vec<String>,
    #[serde(default, rename = "mirrorOf")]
    mirror_of: String,
}

fn one() -> f32 {
    1.0
}

/// "1920x1080@60.00Hz" as (1920, 1080, 60.0).
fn mode(s: &str) -> Option<(u32, u32, f32)> {
    let (size, hz) = s.trim_end_matches("Hz").split_once('@')?;
    let (w, h) = size.split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?, hz.parse().ok()?))
}

/// Whether a connector is a laptop's own panel.
fn built_in(name: &str) -> bool {
    name.starts_with("eDP") || name.starts_with("LVDS") || name.starts_with("DSI")
}

/// Every screen, on or off (none when Hyprland did not answer).
/// Every screen plugged in, on or off, or why they could not be read (Settings › Displays says
/// it: an empty page said nothing when Hyprland did not answer).
pub async fn read() -> Result<Vec<Display>, String> {
    let text = crate::hyprland::request("j/monitors all")
        .await
        .map_err(|e| format!("Hyprland did not say which screens there are ({e})"))?;
    let raw: Vec<Raw> = serde_json::from_str(&text)
        .map_err(|e| format!("Hyprland’s list of screens could not be read ({e})"))?;
    // Hyprland names the mirrored screen by its id; kept by connector (ids change).
    let names: Vec<(i64, String)> = raw.iter().map(|r| (r.id, r.name.clone())).collect();
    let mirror_name = |of: &str| -> Option<String> {
        if of.is_empty() || of == "none" {
            return None;
        }
        match of.parse::<i64>() {
            Ok(id) => names.iter().find(|(i, _)| *i == id).map(|(_, n)| n.clone()),
            Err(_) => Some(of.to_string()),
        }
    };
    Ok(raw
        .into_iter()
        .map(|r| {
            let mut modes: Vec<(u32, u32, f32)> =
                r.available_modes.iter().filter_map(|m| mode(m)).collect();
            modes.dedup();
            // An off screen reports 0x0: its best mode stands in.
            let (width, height, refresh) = if r.width == 0 {
                modes.first().copied().unwrap_or((1920, 1080, 60.0))
            } else {
                (r.width, r.height, r.refresh_rate)
            };
            Display {
                label: if built_in(&r.name) {
                    "Built-in display".into()
                } else if r.model.is_empty() {
                    r.name.clone()
                } else {
                    r.model.clone()
                },
                enabled: !r.disabled,
                width,
                height,
                refresh,
                x: r.x.max(0),
                y: r.y.max(0),
                scale: r.scale,
                transform: r.transform,
                modes,
                mirror: mirror_name(&r.mirror_of),
                desc: if r.description.is_empty() {
                    r.name.clone()
                } else {
                    r.description
                },
                name: r.name,
            }
        })
        .collect())
}

/// The `hl.monitor` call for a screen as it should be.
pub fn line(d: &Display) -> String {
    if !d.enabled {
        return format!("hl.monitor({{ output = \"{}\", disabled = true }})", d.name);
    }
    let mut s = format!(
        "hl.monitor({{ output = \"{}\", mode = \"{}x{}@{:.2}\", position = \"{}x{}\", scale = {:.2}",
        d.name, d.width, d.height, d.refresh, d.x, d.y, d.scale
    );
    if d.transform != 0 {
        s += &format!(", transform = {}", d.transform);
    }
    if let Some(m) = &d.mirror {
        s += &format!(", mirror = \"{m}\"");
    }
    s += " })";
    s
}

/// The line applied live: a screen leaving a mirror needs `mirror = ""` said (a rule without
/// it keeps the running mirror; checked 2026-11-14). The saved file has no need: at start an
/// absent mirror is none.
fn live_line(d: &Display) -> String {
    let l = line(d);
    if d.enabled && d.mirror.is_none() {
        format!("{}, mirror = \"\" }})", l.trim_end_matches(" })"))
    } else {
        l
    }
}

/// Applies every screen's line at once (live, not saved). Screens with a picture of their own
/// go first, then the ones copying them, then the ones turned off, so there is never a moment
/// with none and a copy never waits on the screen it copies. The first screen Hyprland refuses
/// ends it, with why.
pub async fn apply(all: &[Display]) -> Result<(), String> {
    let mut order: Vec<&Display> = all.iter().collect();
    order.sort_by_key(|d| (!d.enabled, d.mirror.is_some()));
    for d in order {
        crate::hyprland::eval(live_line(d)).await?;
    }
    Ok(())
}

/// hyprmon.lua, the layout file Hyprland loads.
fn hyprmon_path() -> Result<PathBuf, String> {
    let home = std::env::var_os("HOME").ok_or("no home folder")?;
    Ok(PathBuf::from(home).join(".config/hypr/hyprmon.lua"))
}

/// hyprmon.lua's words for a layout.
fn hyprmon_text(all: &[Display]) -> String {
    let mut text = String::from(
        "-- Generated by HyprMon or kestrel (Settings > Displays). Manual changes may be overwritten.\n\n",
    );
    for d in all {
        text += &line(d);
        text.push('\n');
    }
    text
}

/// Keeps the layout in hyprmon.lua, whole (Hyprland reads it), and remembers it for this set
/// of screens (`follow` applies it when they are plugged in again). Blocking: the shell runs
/// it on its disk writer.
pub fn save(all: &[Display]) -> Result<(), String> {
    let text = hyprmon_text(all);
    crate::files::write_atomic(&hyprmon_path()?, text.as_bytes()).map_err(|e| e.to_string())?;
    remember(all, text)
}

// --- Display sets ------------------------------------------------------------------------------

/// What each screen is kept by: its description, with its connector added when two plugged in
/// share one (two of the same monitor without a serial), in the order given.
fn ids(all: &[Display]) -> Vec<String> {
    all.iter()
        .map(|d| {
            if all.iter().filter(|o| o.desc == d.desc).count() > 1 {
                format!("{} on {}", d.desc, d.name)
            } else {
                d.desc.clone()
            }
        })
        .collect()
}

/// A set of screens: their ids, sorted.
fn set_of(all: &[Display]) -> Vec<String> {
    let mut k = ids(all);
    k.sort();
    k
}

/// One screen of a kept layout, by its id (`ids`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Kept {
    id: String,
    enabled: bool,
    width: u32,
    height: u32,
    refresh: f32,
    x: i32,
    y: i32,
    scale: f32,
    transform: u8,
    /// The id of the screen it shows a copy of.
    mirror: Option<String>,
}

/// Every layout kept, one per set of screens (`$XDG_STATE_HOME/kestrel/displays.json`).
#[derive(Debug, Default, Serialize, Deserialize)]
struct Sets {
    sets: Vec<Vec<Kept>>,
    /// hyprmon.lua as kestrel last wrote it (a keep, or a kept layout applied). Another
    /// layout found there was made after it (by hand, by another tool): it stands, and no
    /// kept layout is applied over it.
    #[serde(default)]
    hyprmon: String,
}

fn sets_path() -> Result<PathBuf, String> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .ok_or("no home folder")?;
    Ok(base.join("kestrel/displays.json"))
}

/// The layouts kept (none yet: an empty list), or why the file can't be read; then nothing is
/// written over it either.
fn load() -> Result<Sets, String> {
    let path = sets_path()?;
    match std::fs::read(&path) {
        Ok(b) => serde_json::from_slice(&b)
            .map_err(|e| format!("{} can’t be read ({e})", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Sets::default()),
        Err(e) => Err(format!("{} can’t be read ({e})", path.display())),
    }
}

/// A layout as it is kept.
fn kept(all: &[Display]) -> Vec<Kept> {
    let ids = ids(all);
    all.iter()
        .zip(&ids)
        .map(|(d, id)| Kept {
            id: id.clone(),
            enabled: d.enabled,
            width: d.width,
            height: d.height,
            refresh: d.refresh,
            x: d.x,
            y: d.y,
            scale: d.scale,
            transform: d.transform,
            mirror: d.mirror.as_ref().and_then(|m| {
                all.iter()
                    .position(|o| &o.name == m)
                    .map(|i| ids[i].clone())
            }),
        })
        .collect()
}

/// The ids of a kept layout's screens, sorted (`set_of`'s).
fn set_of_kept(set: &[Kept]) -> Vec<String> {
    let mut k: Vec<String> = set.iter().map(|e| e.id.clone()).collect();
    k.sort();
    k
}

/// Remembers `all` as the layout of its set of screens, in place of the one kept before, and
/// `hyprmon` as hyprmon.lua's words written with it.
fn remember(all: &[Display], hyprmon: String) -> Result<(), String> {
    if all.is_empty() {
        return Ok(());
    }
    let mut sets = load()?;
    let set = set_of(all);
    sets.sets.retain(|s| set_of_kept(s) != set);
    sets.sets.push(kept(all));
    sets.hyprmon = hyprmon;
    store(&sets).map_err(|e| format!("the layout was not remembered for these screens ({e})"))
}

fn store(sets: &Sets) -> Result<(), String> {
    let text = serde_json::to_vec_pretty(sets).map_err(|e| e.to_string())?;
    crate::files::write_atomic(&sets_path()?, &text).map_err(|e| e.to_string())
}

/// The screens as `set` lays them out, each by its id; None when `set` is not for exactly
/// these screens.
fn laid_out(all: &[Display], set: &[Kept]) -> Option<Vec<Display>> {
    if set_of_kept(set) != set_of(all) {
        return None;
    }
    let ids = ids(all);
    all.iter()
        .zip(&ids)
        .map(|(d, id)| {
            let k = set.iter().find(|k| &k.id == id)?;
            let mut d = d.clone();
            d.enabled = k.enabled;
            if k.enabled {
                d.width = k.width;
                d.height = k.height;
                d.refresh = k.refresh;
                d.x = k.x;
                d.y = k.y;
                d.scale = k.scale;
                d.transform = k.transform;
            }
            d.mirror = k
                .mirror
                .as_ref()
                .and_then(|m| ids.iter().position(|i| i == m).map(|i| all[i].name.clone()));
            Some(d)
        })
        .collect()
}

/// Why a kept layout can't be applied, if it can't: every entry is checked as it is read, so
/// a file edited by hand or half written never reaches Hyprland. Each screen once; at least one
/// on with a picture of its own; sizes, rates, scales and turns a screen can have; a copy only
/// of a screen that is on with its own picture.
fn check(set: &[Kept]) -> Result<(), String> {
    let mut ids: Vec<&str> = set.iter().map(|k| k.id.as_str()).collect();
    ids.sort_unstable();
    if ids.iter().any(|i| i.is_empty()) || ids.windows(2).any(|w| w[0] == w[1]) {
        return Err("a screen in it is unnamed or named twice".into());
    }
    if !set.iter().any(|k| k.enabled && k.mirror.is_none()) {
        return Err("it turns every screen off".into());
    }
    for k in set.iter().filter(|k| k.enabled) {
        let sane = (1..=16384).contains(&k.width)
            && (1..=16384).contains(&k.height)
            && k.refresh > 0.0
            && k.refresh <= 1000.0
            && (0.25..=4.0).contains(&k.scale)
            && k.transform <= 7;
        if !sane {
            return Err(format!("{} has a mode, scale or turn no screen has", k.id));
        }
        if let Some(m) = &k.mirror
            && !set
                .iter()
                .any(|o| &o.id == m && o.enabled && o.mirror.is_none())
        {
            return Err(format!(
                "{} copies a screen that is off or itself a copy",
                k.id
            ));
        }
    }
    Ok(())
}

/// The layout kept in `sets` for the screens plugged in now, checked (`check`).
fn layout_in(sets: &Sets, all: &[Display]) -> Result<Option<Vec<Display>>, String> {
    let set = set_of(all);
    let Some(k) = sets.sets.iter().find(|s| set_of_kept(s) == set) else {
        return Ok(None);
    };
    check(k).map_err(|why| format!("the layout kept for these screens is refused: {why}"))?;
    Ok(laid_out(all, k))
}

/// The layout kept for the screens plugged in now, if there is one. Blocking.
fn kept_layout(all: &[Display]) -> Result<Option<Vec<Display>>, String> {
    layout_in(&load()?, all)
}

/// `kept_layout`, only while hyprmon.lua still holds what kestrel last wrote there: a layout
/// written since (by hand, by another tool) is newer than any kept one and stands. Blocking.
fn kept_layout_standing(all: &[Display]) -> Result<Option<Vec<Display>>, String> {
    let sets = load()?;
    let now = std::fs::read_to_string(hyprmon_path()?).unwrap_or_default();
    if sets.hyprmon.is_empty() || now != sets.hyprmon {
        log::info!("displays: hyprmon.lua was changed after kestrel wrote it; its layout stands");
        return Ok(None);
    }
    layout_in(&sets, all)
}

/// Whether a screen is as `want` has it (refresh rates within half a hertz: Hyprland reports
/// 59.95 for a 60 Hz mode).
fn same(now: &Display, want: &Display) -> bool {
    if !now.enabled || !want.enabled {
        return now.enabled == want.enabled;
    }
    now.width == want.width
        && now.height == want.height
        && (now.refresh - want.refresh).abs() < 0.5
        && now.x == want.x
        && now.y == want.y
        && (now.scale - want.scale).abs() < 0.01
        && now.transform == want.transform
        && now.mirror == want.mirror
}

/// The layout to apply to the screens as they are now: the one kept for them, unless they are
/// already so, or a screen copies another where the kept layout has it not (Present, or a copy
/// made elsewhere, holds until it is ended).
fn to_restore(all: &[Display], want: Option<Vec<Display>>) -> Option<Vec<Display>> {
    let want = want.filter(|w| usable(w))?;
    let copy_held = all
        .iter()
        .zip(&want)
        .any(|(n, w)| n.enabled && n.mirror.is_some() && w.mirror.is_none());
    let done = all.iter().zip(&want).all(|(n, w)| same(n, w));
    (!copy_held && !done).then_some(want)
}

/// Whether a layout leaves a picture to look at: a screen on, copying none.
fn usable(all: &[Display]) -> bool {
    all.iter().any(|d| d.enabled && d.mirror.is_none())
}

/// Applies `want`, never half: when Hyprland refuses a screen's line, the layout read just
/// before (`before`) is put back whole, and both are said.
async fn apply_or_back(want: &[Display], before: &[Display]) -> Result<(), String> {
    let Err(why) = apply(want).await else {
        return Ok(());
    };
    match apply(before).await {
        Ok(()) => Err(format!("{why}; the screens were put back as they were")),
        Err(back) => Err(format!(
            "{why}; and the screens could not be put back as they were ({back})"
        )),
    }
}

/// hyprmon.lua made to hold `all`, only when it holds something else (Hyprland reloads its
/// configuration when the file changes), and noted as kestrel's last words there. Blocking.
fn keep_in_hyprmon(all: &[Display]) -> Result<(), String> {
    let path = hyprmon_path()?;
    let text = hyprmon_text(all);
    if !std::fs::read_to_string(&path).is_ok_and(|t| t == text) {
        crate::files::write_atomic(&path, text.as_bytes()).map_err(|e| e.to_string())?;
    }
    let mut sets = load()?;
    if sets.hyprmon != text {
        sets.hyprmon = text;
        store(&sets)?;
    }
    Ok(())
}

// --- Following the screens: kept layouts applied, workspaces brought home ----------------------

/// A workspace and the screen it is on, as Hyprland lists them.
#[derive(Deserialize)]
struct RawWorkspace {
    #[serde(default)]
    id: i32,
    #[serde(default)]
    monitor: String,
}

/// The numbered workspaces and the connector each is on.
async fn workspaces() -> Result<Vec<(i32, String)>, String> {
    let text = crate::hyprland::request("j/workspaces")
        .await
        .map_err(|e| format!("Hyprland did not list its workspaces ({e})"))?;
    let raw: Vec<RawWorkspace> = serde_json::from_str(&text)
        .map_err(|e| format!("Hyprland’s workspaces could not be read ({e})"))?;
    // Named workspaces have ids of their own below 1, special ones none to keep.
    Ok(raw
        .into_iter()
        .filter(|w| w.id > 0)
        .map(|w| (w.id, w.monitor))
        .collect())
}

/// What `follow` remembers between looks.
#[derive(Default)]
struct Follow {
    /// The set of screens plugged in at the last look: a kept layout is applied only when it
    /// changes while the shell runs (a screen plugged in or out), never at the start, so a
    /// layout changed since (in Settings, by Present, by hand) is never fought.
    set: Option<Vec<String>>,
    /// At the last look the screens were not as kept for them: a layout made after the keep
    /// (live, not kept), which a kept one is never applied over at the next plug.
    drifted: bool,
    /// The screens with a picture of their own at the last look (their ids); None before the
    /// first.
    own: Option<Vec<String>>,
    /// Each workspace's home: the screen (its id) it was last on while that screen had a
    /// picture of its own; kept while that screen is gone or off, as Hyprland keeps its own.
    homes: HashMap<i32, String>,
}

impl Follow {
    /// One look at the screens and workspaces: the layout kept for a new set of screens
    /// applied, workspaces whose screen came back moved to it, the homes brought up to date.
    async fn look(&mut self) -> Result<(), String> {
        let mut all = read().await?;
        let mut why = None;
        let set = set_of(&all);
        // At the start (the shell's, or this follower's after Hyprland restarted) the screens
        // are taken as they are; only a plug while it runs applies a kept layout.
        let plugged = self.set.as_ref().is_some_and(|s| *s != set);
        log::debug!("displays: {} screens (plugged: {plugged})", all.len());
        self.set = Some(set);
        if plugged && !self.drifted {
            match self.restore(&all).await {
                Ok(Some(now)) => all = now,
                Ok(None) => {}
                Err(e) => why = Some(e),
            }
        }
        let now = all.clone();
        let kept_now = tokio::task::spawn_blocking(move || kept_layout(&now))
            .await
            .ok()
            .and_then(Result::ok)
            .flatten();
        self.drifted = kept_now.is_some_and(|k| !all.iter().zip(&k).all(|(n, w)| same(n, w)));
        // The workspaces' homes are kept whatever happened to the layout above: a kept layout
        // that could not be read or applied never leaves a returning screen without its
        // workspaces, nor the homes out of date.
        match workspaces().await {
            Ok(ws) => {
                if let Err(e) = self.bring_home(&all, &ws).await {
                    why.get_or_insert(e);
                }
            }
            Err(e) => {
                why.get_or_insert(e);
            }
        }
        why.map_or(Ok(()), Err)
    }

    /// The layout kept for the screens plugged in now, applied (and written to hyprmon.lua)
    /// when they are not so already: the screens as they are afterwards, None when nothing was
    /// applied, or why not.
    async fn restore(&mut self, all: &[Display]) -> Result<Option<Vec<Display>>, String> {
        let now = all.to_vec();
        let want = tokio::task::spawn_blocking(move || kept_layout_standing(&now))
            .await
            .map_err(|e| e.to_string())??;
        let Some(want) = to_restore(all, want) else {
            return Ok(None);
        };
        apply_or_back(&want, all).await?;
        let kept = want.clone();
        let written = tokio::task::spawn_blocking(move || keep_in_hyprmon(&kept))
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r);
        let now = read().await.unwrap_or(want);
        written
            .map(|()| Some(now))
            .map_err(|e| format!("hyprmon.lua was not written ({e})"))
    }

    /// Workspaces whose home just got its picture back, moved to it; then every workspace's
    /// home as it stands.
    async fn bring_home(&mut self, all: &[Display], ws: &[(i32, String)]) -> Result<(), String> {
        // (id, connector) of the screens with a picture of their own.
        let own: Vec<(String, String)> = all
            .iter()
            .zip(ids(all))
            .filter(|(d, _)| d.enabled && d.mirror.is_none())
            .map(|(d, id)| (id, d.name.clone()))
            .collect();
        let back: Vec<&(String, String)> = match &self.own {
            Some(before) => own.iter().filter(|(id, _)| !before.contains(id)).collect(),
            None => Vec::new(),
        };
        let mut why = None;
        let mut on: Vec<(i32, String)> = ws.to_vec();
        for (w, monitor) in &mut on {
            let Some((_, home)) = self
                .homes
                .get(w)
                .and_then(|h| back.iter().find(|(id, _)| id == h))
            else {
                continue;
            };
            if monitor == home {
                continue;
            }
            let moved = crate::hyprland::dispatch(format!(
                "hl.dsp.workspace.move({{ workspace = \"{w}\", monitor = \"{home}\" }})"
            ))
            .await;
            match moved {
                Ok(()) => monitor.clone_from(home),
                Err(e) => {
                    why.get_or_insert(format!("workspace {w} did not go back to its screen ({e})"));
                }
            }
        }
        self.homes = homes(&self.homes, &own, &on);
        self.own = Some(own.into_iter().map(|(id, _)| id).collect());
        why.map_or(Ok(()), Err)
    }
}

/// Each workspace's home after a look: the screen it is on, when that has a picture of its own
/// and its home before is not away (a workspace moved off a screen that left keeps that screen
/// as its home); workspaces that are gone are forgotten.
fn homes(
    before: &HashMap<i32, String>,
    own: &[(String, String)],
    on: &[(i32, String)],
) -> HashMap<i32, String> {
    on.iter()
        .filter_map(|(w, monitor)| match before.get(w) {
            Some(h) if !own.iter().any(|(id, _)| id == h) => Some((*w, h.clone())),
            _ => own
                .iter()
                .find(|(_, n)| n == monitor)
                .map(|(id, _)| (*w, id.clone())),
        })
        .collect()
}

/// Whether an event line changes the screens or the workspaces; a workspace's new number
/// (Hyprland 0.57's `changeworkspaceid>>OLD,NEW`) noted in `renames`.
fn note(line: &str, renames: &mut Vec<(i32, i32)>) -> bool {
    let (event, data) = line.split_once(">>").unwrap_or((line, ""));
    if event == "changeworkspaceid"
        && let Some((a, b)) = data.split_once(',')
        && let (Ok(a), Ok(b)) = (a.trim().parse(), b.trim().parse())
    {
        renames.push((a, b));
    }
    matches!(
        event,
        "monitoraddedv2"
            | "monitorremovedv2"
            | "createworkspacev2"
            | "moveworkspacev2"
            | "destroyworkspacev2"
            | "changeworkspaceid"
    )
}

/// How long a burst of such events (a screen plugged in moves several workspaces) is let
/// settle before the look (at most `stream::BURST_MOST` in all).
const SETTLE: std::time::Duration = std::time::Duration::from_millis(100);

/// Follows the screens on Hyprland's events (`hyprland::events`, no polling): at the start and
/// whenever the screens or workspaces change, the layout kept for a new set of screens is
/// applied and workspaces go back to their screen as it returns. It yields only what went
/// wrong, in plain words, for the shell to say.
pub fn follow() -> impl futures::Stream<Item = String> {
    use futures::SinkExt;
    use tokio::sync::broadcast::error::RecvError;
    crate::stream::channel(4, async |mut out| {
        if crate::hyprland::socket_dir().is_none() {
            std::future::pending::<()>().await;
            return;
        }
        // The Hyprland service's event lines (`hyprland::events`: one reader of its socket).
        let mut lines = crate::hyprland::events();
        let mut f = Follow::default();
        loop {
            if let Err(why) = f.look().await {
                log::error!("displays: {why}");
                if out.send(why).await.is_err() {
                    return;
                }
            }
            // The next change, then the rest of its burst. Lines missed in a burst (a slow
            // look) are a change too: the look reads the screens whole.
            let mut renames: Vec<(i32, i32)> = Vec::new();
            loop {
                match lines.recv().await {
                    Ok(l) if note(&l, &mut renames) => break,
                    Ok(_) => {}
                    Err(RecvError::Lagged(_)) => break,
                    Err(RecvError::Closed) => return,
                }
            }
            let until = tokio::time::Instant::now() + crate::stream::BURST_MOST;
            loop {
                let quiet = (tokio::time::Instant::now() + SETTLE).min(until);
                match tokio::time::timeout_at(quiet, lines.recv()).await {
                    Ok(Ok(l)) => {
                        note(&l, &mut renames);
                    }
                    Ok(Err(RecvError::Lagged(_))) => {}
                    Ok(Err(RecvError::Closed)) => return,
                    Err(_) => break,
                }
            }
            // A workspace's new number keeps its home.
            for (old, new) in renames {
                if let Some(h) = f.homes.remove(&old) {
                    f.homes.insert(new, h);
                }
            }
        }
    })
}

// --- Present -----------------------------------------------------------------------------------

/// A layout as it was, each screen by its EDID (`ids`), never by its connector: what Present
/// goes back to, kept by the shell on disk (state.toml) so it outlives a restart.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Layout(Vec<Kept>);

/// Present (P17): every other screen shows the built-in one's picture (the first screen's on a
/// computer without one), the built-in turned on if it was off, as Windows' Duplicate does.
/// Applied live, never kept; a refused line puts the screens back as they were. The layout
/// from before, for `present_end`.
pub async fn present() -> Result<Layout, String> {
    let all = read().await?;
    if all.len() < 2 {
        return Err("only one display is connected".into());
    }
    apply_or_back(&mirrored(&all), &all).await?;
    Ok(Layout(kept(&all)))
}

/// Present over: the screens back to `before` (the layout from before it, while it is for these
/// screens and passes `check`), else to the one kept for them, else side by side.
pub async fn present_end(before: Option<Layout>) -> Result<(), String> {
    let all = read().await?;
    let before = before
        .filter(|l| check(&l.0).is_ok())
        .and_then(|l| laid_out(&all, &l.0));
    let want = match before {
        Some(b) => b,
        None => {
            let now = all.clone();
            tokio::task::spawn_blocking(move || kept_layout(&now))
                .await
                .map_err(|e| e.to_string())??
                .unwrap_or_else(|| side_by_side(&all))
        }
    };
    if !usable(&want) {
        return Err("the layout to go back to leaves no screen on".into());
    }
    apply_or_back(&want, &all).await
}

/// Every screen on, the built-in one (else the first) with its own picture and the others
/// copying it.
fn mirrored(all: &[Display]) -> Vec<Display> {
    let source = all.iter().position(|d| built_in(&d.name)).unwrap_or(0);
    let name = all[source].name.clone();
    all.iter()
        .enumerate()
        .map(|(i, d)| Display {
            enabled: true,
            mirror: (i != source).then(|| name.clone()),
            ..d.clone()
        })
        .collect()
}

/// The screens that are on side by side, left to right in their order, none copying another.
fn side_by_side(all: &[Display]) -> Vec<Display> {
    let mut x = 0;
    all.iter()
        .map(|d| {
            let mut d = d.clone();
            d.mirror = None;
            if d.enabled {
                d.x = x;
                d.y = 0;
                let (w, h) = (
                    (d.width as f32 / d.scale).round() as i32,
                    (d.height as f32 / d.scale).round() as i32,
                );
                x += if d.transform % 2 == 1 { h } else { w };
            }
            d
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hdmi() -> Display {
        Display {
            name: "HDMI-A-1".into(),
            label: "LG".into(),
            enabled: true,
            width: 1920,
            height: 1080,
            refresh: 60.0,
            x: 0,
            y: 14,
            scale: 1.0,
            transform: 0,
            modes: vec![],
            mirror: None,
            desc: "LG 27UL850 0001".into(),
        }
    }

    #[test]
    fn writes_hyprmon_lines() {
        assert_eq!(
            line(&hdmi()),
            "hl.monitor({ output = \"HDMI-A-1\", mode = \"1920x1080@60.00\", position = \"0x14\", scale = 1.00 })"
        );
        let off = Display {
            enabled: false,
            name: "eDP-1".into(),
            ..hdmi()
        };
        assert_eq!(
            line(&off),
            "hl.monitor({ output = \"eDP-1\", disabled = true })"
        );
    }

    #[test]
    fn writes_a_mirror() {
        let m = Display {
            name: "eDP-1".into(),
            mirror: Some("HDMI-A-1".into()),
            ..hdmi()
        };
        assert!(line(&m).ends_with(", mirror = \"HDMI-A-1\" })"));
    }

    #[test]
    fn leaves_a_mirror_live() {
        assert!(live_line(&hdmi()).ends_with("scale = 1.00, mirror = \"\" })"));
    }

    #[test]
    fn sizes_and_rates() {
        let d = Display {
            modes: vec![
                (1920, 1080, 60.0),
                (1920, 1080, 48.0),
                (1280, 1024, 75.03),
                (1280, 1024, 60.02),
                (1920, 1080, 59.94),
            ],
            ..hdmi()
        };
        assert_eq!(d.sizes(), vec![(1920, 1080), (1280, 1024)]);
        assert_eq!(d.rates(1920, 1080), vec![60.0, 48.0]);
    }

    #[test]
    fn reads_modes() {
        assert_eq!(mode("1280x1024@75.03Hz"), Some((1280, 1024, 75.03)));
    }

    /// A kept layout comes back by the screens' EDIDs, whatever connectors they are on now,
    /// and only for exactly the screens it was kept for.
    #[test]
    fn a_kept_layout_follows_the_screens_not_the_ports() {
        let laptop = Display {
            name: "eDP-1".into(),
            desc: "BOE 0x0AFC".into(),
            x: 1920,
            y: 0,
            ..hdmi()
        };
        let kept_set = kept(&[hdmi(), laptop.clone()]);
        // The monitor back on a dock's port, the laptop moved.
        let docked = Display {
            name: "DP-3".into(),
            x: 0,
            y: 0,
            ..hdmi()
        };
        let now = [
            Display {
                x: 0,
                ..laptop.clone()
            },
            docked,
        ];
        let back = laid_out(&now, &kept_set).expect("the same screens");
        assert_eq!(
            (back[0].x, back[1].name.as_str(), back[1].y),
            (1920, "DP-3", 14)
        );
        assert!(laid_out(&[laptop], &kept_set).is_none());
    }
}
