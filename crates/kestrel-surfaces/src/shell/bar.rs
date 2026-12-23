//! The bar's shared geometry (pills, workspaces); the island's card is the island's
//! (`modules::island::card`). The bar itself is on kestrel's own core (`shell::core_bar`), as
//! are panels, banners and the island's card (`render::Panels`); where they hang is
//! `shell::hang`'s.

use crate::services::hyprland;
use crate::theme::tok;

/// Workspace slot size and spacing in the bar.
pub const SLOT: f32 = 28.0;

/// Where the floating pills end (they are `BAR - 6` tall, centred in the bar).
pub const PILL_BOTTOM: f32 = tok::BAR - 3.0;
/// The floating pills' distance from the screen's sides.
pub const PILL_MARGIN: f32 = 8.0;
pub const SLOT_GAP: f32 = 2.0;

/// The workspaces the bar shows: the group of `n` holding `active` (1–5, 6–10, …), as ii does.
/// It used to show every number up to the highest workspace, so one stray workspace 28 put 28
/// slots in the bar.
pub fn group(active: i32, n: u32) -> (i32, usize) {
    let n = n.max(1) as i32;
    (((active.max(1) - 1) / n) * n + 1, n as usize)
}

/// Where scrolling over the workspaces goes from `active` (`step` ±1): through the workspaces
/// with windows and the shown group's slots, wrapping. Never past them: scrolling used to walk on
/// into new empty workspaces without end.
pub fn scroll_target(h: &hyprland::State, active: i32, n: u32, step: i32) -> i32 {
    let (first, count) = group(active, n);
    let mut ids: Vec<i32> = h
        .workspaces
        .iter()
        .filter(|w| w.id > 0 && w.windows > 0)
        .map(|w| w.id)
        .chain(first..first + count as i32)
        .collect();
    ids.sort_unstable();
    ids.dedup();
    let at = ids.iter().position(|&i| i == active).unwrap_or(0) as i32;
    let len = ids.len() as i32;
    ids[(at + step).rem_euclid(len) as usize]
}
