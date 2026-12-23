//! Battery: its charge, with the percentage if chosen; a press opens its home, the Desk's
//! Power line (DESIGN-SYSTEM §10 #6). Ambient; low by UPower and running down it is notable,
//! its glyph in the bad colour (the figure stays ink: a state colours marks, never words);
//! critical by UPower it needs you, and the island says so too (`app::attention`).

#![deny(clippy::disallowed_methods)]

use super::kit::*;
use crate::theme::{Role, Space};
use crate::ui::{self, fmt};

/// What a click opens: the Desk, its Power line at its foot (`Info::opens`).
pub const OPENS: Route = Route::Desk(desk::DeskPage::Main);

/// Whether the battery is low: running down, and low by UPower's own levels (its warning
/// level, from the thresholds the system sets: on the development machine, 20 %). One rule for every place that
/// marks it (the bar's glyph, the Desk's Power line, the lock, the banner): kestrel had its own
/// 15, 10, 8 and 5 % beside UPower's 20, five thresholds for one battery (CONSISTENCY
/// 2026-12-16 A1).
pub fn low(p: &crate::services::power::State) -> bool {
    p.has_battery && !p.charging && !p.held && p.warning >= 3
}

/// A device's battery (AirPods, a mouse) is low at this charge, and about to run out at this:
/// its banner (`App::device_battery`) and its colour on the Desk (`desk::pods::tint`) alike.
pub const DEVICE_LOW: u8 = 20;
pub const DEVICE_CRITICAL: u8 = 10;

/// Whether the battery is about to run out: running down, and critical by UPower (level 4 and
/// up). It asks for the charger (DESIGN-v2 §3, level 3).
pub fn critical(p: &crate::services::power::State) -> bool {
    low(p) && p.warning >= 4
}

pub fn level(bar: &Model<'_>, _o: &Screen<'_>) -> Level {
    let p = &bar.cx.power;
    if !p.has_battery {
        return Level::Hidden;
    }
    // Nearly empty, the island's slot says it (with the charge): not a second red battery
    // beside it (AUDIT-SURFACES §1: the bad-red battery appeared twice).
    if bar.cx.config.bar.contains("island")
        && matches!(
            bar.attention,
            Some(super::island::moment::Attention::Battery(_))
        )
    {
        return Level::Hidden;
    }
    if critical(p) {
        Level::NeedsYou
    } else if low(p) {
        Level::Notable
    } else {
        Level::Ambient
    }
}

pub fn view(bar: &Model<'_>, o: &Screen<'_>, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    // The Power line is on the Desk's main view, at its foot.
    let active = super::control_on(bar, open, desk::DeskPage::Main);
    let p = &bar.cx.power;
    let level = level(bar, o);
    let glyph = if level >= Level::Notable {
        tinted(desk::battery_icon(p), s.bad)
    } else {
        ui::icon(s, desk::battery_icon(p), Role::Body, level.text())
    };
    let press = opens(OPENS, o.id);
    if !bar.cx.config.bar.battery_percent {
        return vec![round(s, glyph, active).on_press(press)];
    }
    let content = ui::row(Space::Tight)
        .center_cross()
        .child(glyph)
        .child(ui::figures_held(
            s,
            &fmt::percent(p.percent),
            &fmt::percent(100.0),
            Role::Body,
            level.text(),
        ));
    vec![chip(s, content, active).on_press(press)]
}
