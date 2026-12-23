//! The timer, stopwatch, alarms and focus session in the shell (`crate::clocks` is their
//! arithmetic): asked for from the launcher, `kestrel timer …`, `kestrel focus 50m` or their
//! rows' buttons in Desk › Now; kept in state.toml by the disk writer; rung when due
//! (`Said::Rang`; a focus session's end alone, `Said::Break`).
//! While a focus session runs, the notifications are held as in Do not disturb, an agent's
//! "needs you" aside (`App::news`), and the bar's badges are hidden (`App::focusing`).

use super::*;
use crate::clocks::{Ask, Which};
use crate::panels::desk::clock_icon;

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
    }

    /// The island's attention on a finishing timer (`kestrel attention`, a key): its home
    /// opens, Desk › Now, where each clock is one row with its buttons (the island's own
    /// card for them went at parity: DESIGN-SYSTEM §10 #11).
    pub(crate) fn clock_card_open(&mut self, w: Which) -> Task<Message> {
        if !self.clocks.has(w) {
            return Task::none();
        }
        Task::done(Message::Command(crate::api::Command::Open(
            crate::api::Route::Desk(panels::desk::DeskPage::Now),
        )))
    }

    /// What is due now rings: once each, then gone.
    pub(crate) fn clocks_due(&mut self) {
        let now = crate::clocks::now_ms();
        let due = self.clocks.take_due(now);
        if due.is_empty() {
            return;
        }
        let (timer, alarms) = (due.timer, due.alarms);
        let kept = self.clocks.clone();
        crate::state::update(|s| s.clocks = kept);
        // In the shell's one form for a length and a time of day (`ui::fmt`): the cards had
        // their own ("1 h 5 min 3 s", "9:00 AM" with a plain space: CONSISTENCY-2026-12-16 A12).
        let span = |ms: u64| {
            crate::ui::fmt::span(std::time::Duration::from_millis(ms))
                .as_str()
                .to_string()
        };
        let format = self.config.clock.format;
        let at_time = |ms: u64| {
            use chrono::TimeZone;
            chrono::Local
                .timestamp_millis_opt(ms as i64)
                .single()
                .map(|t| crate::ui::fmt::time(&t, format).as_str().to_string())
                .unwrap_or_default()
        };
        // Every one that fell due: each waits in the island's slot until dismissed (a timer and
        // an alarm due together, or alarms on waking, rang as one, the rest lost: QA
        // 2026-12-05).
        let mut rang: Vec<Ring> = Vec::new();
        let ring = |icon, title: &str, detail| Ring {
            icon,
            title: title.into(),
            detail,
        };
        if let Some(total) = timer {
            rang.push(ring(clock_icon(Which::Timer), "Timer", span(total)));
        }
        // A focus session's end: the break card, a nudge with no sound and no entry. Ending
        // with a timer or an alarm, it is named with them instead (the island holds one card).
        if let Some(total) = due.focus {
            log::info!("clocks: a focus session of {} ended", span(total));
            if timer.is_none() && alarms.is_empty() {
                self.say(Said::Break(format!("{} of focus", span(total))));
                return;
            }
            rang.push(ring(
                clock_icon(Which::Focus),
                "Focus",
                format!("{} ended", span(total)),
            ));
        }
        for at in &alarms {
            rang.push(ring(clock_icon(Which::Alarm), "Alarm", at_time(*at)));
        }
        for r in &rang {
            log::info!("clocks: {} {} rang", r.title, r.detail);
        }
        // Heard, in the list, and on the island for longer than a flash (it has to be noticed):
        // `rule`'s row for `Said::Rang`.
        self.say(Said::Rang(rang));
    }

    /// A focus session is under way: the notifications are held (an agent's "needs you"
    /// aside) and the bar's badges hidden, whatever Do not disturb is set to.
    pub(crate) fn focusing(&self) -> bool {
        self.clocks.focusing()
    }

    /// Whether the Desk is open on `page` (the notifications list, what plays…).
    pub(crate) fn desk_on(&self, page: panels::desk::DeskPage) -> bool {
        self.panel
            .as_ref()
            .is_some_and(|p| p.open && p.kind == PanelKind::Desk)
            && self.panels.desk.page() == page
    }

    /// Whether the island shows a running timer, stopwatch or focus session to anyone now: on
    /// a screen with no fullscreen window, the island at rest (no pop-up has it).
    pub(crate) fn clocks_shown(&self) -> bool {
        if !self.config.bar.contains("island") || self.clocks.ticking().is_empty() {
            return false;
        }
        let at_rest = !self.island_taken();
        let seen = self
            .outputs
            .iter()
            .any(|o| !self.hypr.fullscreen.contains(&o.name));
        seen && at_rest
    }
}
