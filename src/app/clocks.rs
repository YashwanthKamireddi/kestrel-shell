//! The timer, stopwatch and alarms in the shell (`crate::clocks` is their arithmetic): asked
//! for from the launcher, `kestrel timer …` or their card's buttons; kept in state.toml by the
//! disk writer; rung when due (a pop-up in the island, the alarm sound, an entry in the list).

use super::*;
use crate::clocks::{Ask, Which};

impl App {
    /// Does `ask` and keeps the result. A card about something now gone closes.
    pub(crate) fn clock(&mut self, ask: &Ask) {
        let now = crate::clocks::now_ms();
        let local = |h, m| crate::clocks::next_at(h, m, now);
        if !self.clocks.apply(ask, now, local) {
            return;
        }
        let kept = self.clocks.clone();
        crate::state::update(|s| s.clocks = kept);
        if self.clock_card.is_some_and(|w| !self.clocks.has(w)) {
            self.clock_card = None;
            self.osd_expanded = false;
            self.expand_grace = None;
        }
    }

    /// The pointer on (or a click on) one of them in the island: its card grows out of the
    /// island, as a pop-up's does.
    pub(crate) fn clock_card_open(&mut self, w: Which) {
        if !self.clocks.has(w) {
            return;
        }
        self.clock_card = Some(w);
        if self.expandable() {
            self.osd_expanded = true;
            self.expand_grace = None;
        }
    }

    /// What is due now rings: once each, then gone.
    pub(crate) fn clocks_due(&mut self) {
        let now = crate::clocks::now_ms();
        let (timer, alarms) = self.clocks.take_due(now);
        if timer.is_none() && alarms.is_empty() {
            return;
        }
        let kept = self.clocks.clone();
        crate::state::update(|s| s.clocks = kept);
        if self.clock_card.is_some_and(|w| !self.clocks.has(w)) {
            self.clock_card = None;
        }
        let twelve = self.config.clock.format == config::ClockFormat::H12;
        let (icon, name, title, detail) = match (timer, alarms.last()) {
            (Some(total), _) => (
                Icon::Hourglass,
                "hourglass",
                "Timer".to_string(),
                crate::clocks::words(total),
            ),
            (None, Some(at)) => (
                Icon::Alarm,
                "alarm",
                "Alarm".to_string(),
                crate::clocks::clock_text(*at, twelve),
            ),
            (None, None) => return,
        };
        log::info!("clocks: {title} {detail} rang");
        // Heard whatever else is set (do not disturb, a fullscreen app): it was asked for.
        services::sounds::play(
            &services::sounds::Sound::Named("alarm-clock-elapsed".into()),
            self.config.sound.alert_volume(),
        );
        // In the list, to be found if it rang unseen; the bell says something came.
        self.remember(name, title.clone(), detail.clone(), None, Vec::new());
        let centre_open = self
            .panel
            .as_ref()
            .is_some_and(|p| p.open && p.kind == PanelKind::Notifications);
        if !centre_open {
            self.unread = true;
            self.unseen += 1;
        }
        // The island says it, for longer than a flash (it has to be noticed).
        self.new_moment();
        self.flash = Some(Flash {
            icon,
            title,
            detail,
            until: Instant::now() + tok::HOLD_FLASH_LONG,
            action: None,
            card: None,
        });
    }

    /// Whether the island shows a running timer or stopwatch to anyone now: on a screen with
    /// no fullscreen window, the island at rest (no pop-up has it) or its card open.
    pub(crate) fn clocks_shown(&self) -> bool {
        if !self.config.bar.contains("island") || self.clocks.ticking().is_none() {
            return false;
        }
        let card = self.osd_expanded && self.clock_card.is_some() && self.expandable();
        let at_rest = !crate::modules::island::taken(self);
        let seen = self
            .outputs
            .iter()
            .any(|o| !self.hypr.fullscreen.contains(&o.name));
        seen && (card || at_rest)
    }
}
