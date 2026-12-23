//! Settings › Privacy: the recent files apps keep and clearing them, and Screen time (a page
//! under it). What uses the camera or the microphone is live state: its home is the bar's
//! privacy item (DESIGN-SYSTEM §9 rule 7); the lock before sleep is Power's, the clipboard's
//! history Command's (the QA audit of 2026-12-15).

#![deny(clippy::disallowed_methods)]

use super::*;
use crate::ui::control::Kind;
use crate::ui::core::View;
use crate::ui::fmt;

pub(super) async fn gsettings_privacy(
    key: &'static str,
    value: crate::services::gsettings::Set,
) -> Result<(), String> {
    crate::services::gsettings::set("org.gnome.desktop.privacy", key, value)
        .await
        .map_err(|e| e.to_string())
}

/// How long recent files are kept (days, -1 always): GNOME's own choices.
const KEPT_DAYS: [i32; 4] = [7, 30, 365, -1];

/// The page: Recent files, then Screen time's › row.
pub(super) fn privacy_core(st: &State, cx: &Cx<'_>) -> Vec<View> {
    use super::kit::{button, group, page_link, row_of, segments, switch};
    let s = cx.scheme;
    let mut out = Vec::new();
    match st.privacy {
        Some((remember, days)) => {
            let mut recent = vec![row_of(
                s,
                "Remember files used",
                None,
                switch(s, remember, "remember", Message::RememberRecent(!remember)),
            )];
            if remember {
                let opts: Vec<(&str, bool, Message)> = KEPT_DAYS
                    .into_iter()
                    .map(|d| {
                        let name = match d {
                            -1 => "Always",
                            365 => "A year",
                            d => kept(
                                fmt::span(std::time::Duration::from_secs(
                                    u64::from(d.unsigned_abs()) * 86_400,
                                ))
                                .as_str()
                                .to_string(),
                            ),
                        };
                        (name, days == d, Message::RecentDays(d))
                    })
                    .collect();
                recent.push(row_of(s, "Keep them for", None, segments(s, &opts)));
            }
            // At once, never asked: undone by Ctrl+Z or the island's Undo (`app::undo`).
            let clear = button(s, "Clear", Kind::Ghost, Message::Clear);
            recent.push(row_of(s, "Files used", None, clear));
            out.extend(group(s, Some("Recent files"), recent));
        }
        // Being read (said, never a blank page); a search leaves it out.
        None if !super::view::searching() => out.push(super::kit::empty(s, Icon::Shield)),
        None => {}
    }
    out.extend(group(s, None, vec![page_link(s, Page::ScreenTime)]));
    out
}
