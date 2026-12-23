//! What slows the desktop down, named (WORLD-UX §1 idea 5, stall blame instead of red numbers):
//! nothing at all while nothing stalls (level 0: a busy CPU, a build on every core, a warm
//! package are not reasons, Apple WWDC23 10248), and while the desktop waits for a CPU, for
//! memory or the disk, or one app keeps a whole core busy on its own for long
//! (`services::system::Stall`), that app's name at level 2: a mark in the warning colour (what
//! it waits on) and the name in ink, so the colour is never the only carrier (DESIGN-SYSTEM
//! §3.4). Its one action, a click: Show, Command's Running scope opened on that app's row (its
//! share, its memory, End and Tell me when it ends; the machine beside it). The CPU %, memory % and ° it showed whenever a reading was
//! high were an alarm with nothing to do (AUDIT 2026-12-15 gap 9: 100 % in red and 92° in amber
//! on every build).

#![deny(clippy::disallowed_methods)]

use super::kit::*;
use crate::services::system::Why;
use crate::theme::{Ink, Role, Space};
use crate::ui;

/// What a click opens: what runs, on the process slowing things down (`Info::opens`).
pub const OPENS: Route = Route::Command(crate::panels::command::Scope::Running);

/// Hidden while nothing stalls; notable while something does.
pub fn level(bar: &Model<'_>, _o: &Screen<'_>) -> Level {
    if bar.cx.system.stall.is_some() {
        Level::Notable
    } else {
        Level::Hidden
    }
}

pub fn view(bar: &Model<'_>, o: &Screen<'_>, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    let Some(stall) = &bar.cx.system.stall else {
        return Vec::new();
    };
    let glyph = match stall.why {
        Why::Memory(_) => Icon::MemoryStick,
        Why::Cpu(_) | Why::Holds(_) => Icon::Cpu,
    };
    let content = ui::row(Space::Tight)
        .center_cross()
        .child(tinted(glyph, s.warn))
        .child(ui::text(s, stall.name.clone(), Role::Body, Ink::Primary));
    let show = crate::panels::Message::Command(crate::panels::command::Message::Show(stall.pid));
    let at = opens(OPENS, o.id);
    let on = open == Some(PanelKind::Command)
        && crate::panels::command::scope_now(bar.command) == crate::panels::command::Scope::Running;
    vec![chip(s, content, on).on_press(move |b: &mut Outbox| {
        b.messages.push(show.clone());
        at(b);
    })]
}
