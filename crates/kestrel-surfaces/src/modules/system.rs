//! The system monitor: the machine's CPU and memory, always in the bar at one width, and a
//! press opens the Desk's System page (the readings, the disks, the network, the temperatures,
//! the apps using the machine, each with End). It was a chip that came by itself when a process
//! stalled the desktop and showed that process's command line (the user's report 2026-12-23: "it
//! randomly appears, looks random, is useless; I want the normal actual one, I want to click
//! it"); what slows the desktop down is now said at the top of the System page.
//!
//! Each reading is its glyph beside its last half-minute as columns, the newest in ink (Stats'
//! bar chart widget, Windows' Task Manager graphs, in the visualiser's rounded bars and the
//! screen-time chart's two inks: `ui::core::columns`), the user's pick of three looks (2026-12-24, over
//! rings and figures). The columns have a fixed size, so the item never changes width. Ambient,
//! in the bar's secondary ink at every value: a busy CPU is not an alarm (AUDIT 2026-12-15 gap
//! 9: a red 100 % on every build), so nothing turns a colour.

#![deny(clippy::disallowed_methods)]

use super::kit::*;
use crate::theme::{Ink, Role, Space};
use crate::ui;

/// What a press opens: the Desk's System page (`Info::opens`).
pub const OPENS: Route = Route::Desk(desk::DeskPage::System);

/// How many readings the columns show: the last half-minute (one each `system::PERIOD`).
const SLOTS: usize = 10;
/// A column's width (a hair between).
const COLUMN: f32 = tok::XS - tok::HAIR;
/// The columns' height: the glyph's own drawn height (the icon font's cpu and memory marks
/// span 21 units inside Material's 20-unit live area of a 16 px box: 12 px, measured in the
/// rig), so glyph and chart share their top, foot and middle (the user's review 2026-12-24: they sat
/// unaligned).
const CHART_H: f32 = tok::L;

pub fn level(_bar: &Model<'_>, _o: &Screen<'_>) -> Level {
    Level::Ambient
}

/// Each reading's glyph (CPU, memory) beside its last `SLOTS` readings as columns.
pub fn view(bar: &Model<'_>, o: &Screen<'_>, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    let ink = Ink::Secondary;
    let h = &bar.cx.system.history;
    let parts = [(Icon::Cpu, &h.cpu), (Icon::MemoryStick, &h.mem)].map(|(glyph, history)| {
        let skip = history.len().saturating_sub(SLOTS);
        let values = history
            .iter()
            .skip(skip)
            .map(|v| f32::from(*v) / 100.0)
            .collect::<Vec<_>>();
        ui::row(Space::Tight)
            .center_cross()
            .child(ui::icon(s, glyph, Role::Body, ink))
            .child(crate::ui::core::columns(
                s,
                values.into_iter(),
                SLOTS,
                COLUMN,
                CHART_H,
                ink.color(s),
            ))
    });
    let content = ui::row(Space::Inset).center_cross().children(parts);
    let on = super::control_on(bar, open, desk::DeskPage::System);
    vec![chip(s, content, on).on_press(opens(OPENS, o.id))]
}
