//! Settings › Date and time: the system's clock (set automatically, the time zone:
//! timedated), the shell's clock (`[clock]`), the region's formats, and the weather's city
//! (looked up before it is kept, the place found said under it) and units. The clock's rows
//! have one home, here (the bar's clock options went, 2026-12-15); what the weather reads now is
//! the Desk's (Today).

#![deny(clippy::disallowed_methods)]

use super::*;
use crate::theme::Space;
use crate::ui::Kit;
use crate::ui::core::View;

/// Time zones listed at once (the search narrows them).
const ZONES_SHOWN: usize = 40;
/// Regions listed at once (the search narrows them).
const REGIONS_SHOWN: usize = 40;

/// The page: Time (set automatically, the time zone), Clock and calendar (`[clock]`, from the
/// schema: 12 or 24 hours, the date, seconds, the week's first day), Region (the formats),
/// Weather. Each chooser's list opens under its row: a search, then its choices.
pub(super) fn datetime_core(st: &State, cx: &Cx<'_>) -> Vec<View> {
    use super::kit::{
        app, dropdown_text, group, input_box, pick_row, pick_search, row_of, switch, waiting,
    };
    let s = cx.scheme;
    let mut out = Vec::new();
    match &st.time {
        Some(t) => {
            let mut rows = vec![];
            if t.can_ntp {
                rows.push(row_of(
                    s,
                    "Set time automatically",
                    None,
                    switch(s, t.ntp, "ntp", Message::Ntp(!t.ntp)),
                ));
            }
            rows.push(row_of(
                s,
                "Time zone",
                None,
                dropdown_text(
                    s,
                    t.timezone.replace('_', " "),
                    st.chosen(&Choice::Zone),
                    Message::ZonesOpen(!st.chosen(&Choice::Zone)),
                ),
            ));
            if st.chosen(&Choice::Zone) && !super::view::searching() {
                // Every zone, filtered as typed ("paris", "new york", "kolkata"); Enter takes
                // the first match.
                let q = st.zone_query.trim().to_lowercase().replace(' ', "_");
                let found: Vec<&String> = t
                    .zones
                    .iter()
                    .filter(|z| q.is_empty() || z.to_lowercase().contains(&q))
                    .collect();
                let first = found
                    .first()
                    .map_or_else(|| t.timezone.clone(), |z| (*z).clone());
                rows.push(Some(
                    kestrel_ui::el()
                        .w_full()
                        .inset(Space::Related, Space::Related)
                        .child(input_box(
                            s,
                            "Search",
                            &st.zone_query,
                            false,
                            |o, v| o.messages.push(app(Message::ZoneQuery(v))),
                            Some(Message::Zone(first)),
                            true,
                        )),
                ));
                for z in found.iter().take(ZONES_SHOWN) {
                    rows.push(Some(
                        pick_row(
                            s,
                            z.replace('_', " "),
                            **z == t.timezone,
                            Message::Zone((*z).clone()),
                        )
                        .key((*z).clone()),
                    ));
                }
                if found.is_empty() {
                    rows.push(Some(super::kit::empty(s, Icon::Search)));
                }
            }
            out.extend(group(s, Some("Time"), rows));
        }
        // timedated not read yet, or not there: said, and the shell's own clock still set.
        None if !super::view::searching() => {
            out.push(waiting(
                s,
                Icon::CalendarClock,
                "Reading the date and time…",
            ));
        }
        None => {}
    }
    out.extend(super::schema::section(
        st,
        cx,
        Some("Clock and calendar"),
        super::CLOCK,
    ));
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
            None,
            dropdown_text(
                s,
                name_of(formats),
                st.chosen(&Choice::Region),
                Message::RegionOpen(!st.chosen(&Choice::Region)),
            ),
        )];
        if st.chosen(&Choice::Region) && !super::view::searching() {
            let q = st.region_query.trim().to_lowercase();
            rows.push(Some(pick_search(s, &st.region_query, Message::RegionQuery)));
            if norm(formats) != norm(lang) && q.is_empty() {
                rows.push(Some(pick_row(
                    s,
                    format!("Same as the language ({})", name_of(lang)),
                    false,
                    Message::RegionReset,
                )));
            }
            let found: Vec<Option<View>> = st
                .regions
                .iter()
                .filter(|r| {
                    q.is_empty()
                        || r.name.to_lowercase().contains(&q)
                        || r.locale.to_lowercase().contains(&q)
                })
                .take(REGIONS_SHOWN)
                .map(|r| {
                    Some(
                        pick_row(
                            s,
                            r.name.clone(),
                            norm(&r.locale) == norm(formats),
                            Message::RegionSet(r.clone()),
                        )
                        .key(r.locale.clone()),
                    )
                })
                .collect();
            if found.is_empty() {
                rows.push(Some(super::kit::empty(s, Icon::Search)));
            } else {
                rows.extend(found);
            }
        }
        out.extend(group(s, Some("Region"), rows));
    }
    out.extend(weather(st, cx));
    out
}

/// Weather: the city, the temperature's units.
fn weather(st: &State, cx: &Cx<'_>) -> Option<View> {
    use super::kit::{field, group, row_of};
    let s = cx.scheme;
    let typed = st.city.trim().to_lowercase();
    let kept = cx
        .config
        .weather_city
        .as_deref()
        .unwrap_or_default()
        .trim()
        .to_lowercase();
    // Under the city: it being looked up, typed but not kept yet (Enter keeps it), or the
    // place the forecast is for (never claimed for a city typed but not kept).
    let note = if st.finding_city {
        Some("Looking it up…")
    } else if typed != kept && !typed.is_empty() {
        Some("Not kept yet")
    } else if kept.is_empty() {
        // No city, no weather: why the bar and the Desk show none (CLAUDE.md rule 4).
        Some("No weather without a city")
    } else {
        cx.weather
            .filter(|_| typed == kept)
            .map(|w| w.place.as_str())
            .filter(|p| !p.is_empty())
    };
    let mut rows = vec![row_of(
        s,
        "City",
        note,
        // Its row says what it is: no words inside it (the placeholder repeated the name).
        field(
            s,
            "",
            &st.city,
            Message::City,
            Some(Message::SubmitCity),
            false,
        ),
    )];
    rows.extend(super::schema::rows(st, cx, super::WEATHER_KEYS));
    group(s, Some("Weather"), rows)
}
