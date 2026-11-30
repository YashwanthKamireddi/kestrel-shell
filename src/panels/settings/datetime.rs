//! Settings › datetime: its page.

use super::*;
use crate::theme::tok;
// Explicit: the prelude has a `column!` of its own (the source line).

/// The page on kestrel's own core.
pub(super) fn datetime_core(st: &State, cx: &Cx<'_>) -> Vec<crate::ui::core::View> {
    use super::kit::{
        app, button_ink, dropdown_text, group, pick_row, pick_search, row_of, segments, switch,
    };
    use crate::ui::core::label;
    use kestrel_ui::{col, el};
    let s = cx.scheme;
    let Some(t) = &st.time else {
        return Vec::new();
    };
    let zone_name = t.timezone.replace('_', " ");
    let mut out = Vec::new();
    let mut rows = vec![];
    if t.can_ntp {
        rows.push(row_of(
            s,
            "Set time automatically",
            None,
            switch(s, t.ntp, "ntp", Message::Ntp(!t.ntp)),
        ));
    }
    let sunday = cx.config.clock.week_starts_sunday;
    rows.push(row_of(
        s,
        "Week starts on",
        None,
        segments(
            s,
            &[
                ("Monday", !sunday, Message::WeekStart(false)),
                ("Sunday", sunday, Message::WeekStart(true)),
            ],
        ),
    ));
    rows.push(row_of(
        s,
        "Time zone",
        None,
        button_ink(s, &zone_name, s.ink, Message::ZonesOpen(!st.zones_open)),
    ));
    out.extend(group(s, None, rows));
    if st.zones_open {
        // Every zone, filtered as you type ("paris", "new york", "kolkata"); Enter takes the
        // first match.
        let q = st.zone_query.trim().to_lowercase().replace(' ', "_");
        let first = t
            .zones
            .iter()
            .find(|z| z.to_lowercase().contains(&q))
            .cloned()
            .unwrap_or_else(|| t.timezone.clone());
        let search = crate::ui::core::input(
            s,
            "Search",
            &st.zone_query,
            false,
            |o, v| o.messages.push(app(Message::ZoneQuery(v))),
            Some(app(Message::Zone(first))),
            true,
        );
        let mut list = col().w_full().gap(tok::XXS).child(search);
        for z in t
            .zones
            .iter()
            .filter(|z| q.is_empty() || z.to_lowercase().contains(&q))
            .take(40)
        {
            list = list.child(
                pick_row(
                    s,
                    z.replace('_', " "),
                    *z == t.timezone,
                    Message::Zone(z.clone()),
                )
                .key(z.clone()),
            );
        }
        out.push(list);
    }
    if !st.regions.is_empty() {
        let (lang, formats) = &st.region_now;
        let norm = |l: &str| l.to_lowercase().replace(".utf-8", "").replace(".utf8", "");
        let name_of = |l: &str| {
            st.regions
                .iter()
                .find(|r| norm(&r.locale) == norm(l))
                .map_or_else(|| l.to_string(), |r| r.name.clone())
        };
        let mut rows = vec![row_of(
            s,
            "Formats",
            Some("Dates, numbers and money in apps, from the next login"),
            dropdown_text(
                s,
                name_of(formats),
                st.region_open,
                Message::RegionOpen(!st.region_open),
            ),
        )];
        if st.region_open {
            let q = st.region_query.trim().to_lowercase();
            let mut list = col().w_full().gap(tok::XXS).child(
                el().w_full().padding(tok::NONE, tok::XS).child(pick_search(
                    s,
                    &st.region_query,
                    Message::RegionQuery,
                )),
            );
            if norm(formats) != norm(lang) && q.is_empty() {
                list = list.child(pick_row(
                    s,
                    format!("Same as the language ({})", name_of(lang)),
                    false,
                    Message::RegionReset,
                ));
            }
            for r in st
                .regions
                .iter()
                .filter(|r| {
                    q.is_empty()
                        || r.name.to_lowercase().contains(&q)
                        || r.locale.to_lowercase().contains(&q)
                })
                .take(40)
            {
                list = list.child(
                    pick_row(
                        s,
                        r.name.clone(),
                        norm(&r.locale) == norm(formats),
                        Message::RegionSet(r.clone()),
                    )
                    .key(r.locale.clone()),
                );
            }
            rows.push(Some(el().w_full().padding(tok::L, tok::XS).child(list)));
        }
        out.extend(group(s, Some("Region"), rows));
    }
    if let Some(e) = &st.error {
        out.push(label(e.clone(), text::SMALL, s.bad));
    }
    out
}
