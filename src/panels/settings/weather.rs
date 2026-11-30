//! Settings › weather: its page.

use super::*;

/// The page on kestrel's own core.
pub(super) fn time_core(st: &State, cx: &Cx<'_>) -> Vec<crate::ui::core::View> {
    use super::kit::{field, group, row_of, segments, value_row};
    let s = cx.scheme;
    let mut rows = vec![row_of(
        s,
        "City",
        None,
        field(
            s,
            "City",
            &st.city,
            Message::City,
            Some(Message::SubmitCity),
            false,
        ),
    )];
    if let Some(w) = &cx.weather {
        let typed = st.city.trim().to_lowercase();
        if !w.place.to_lowercase().starts_with(&typed) || typed.is_empty() {
            rows.push(value_row(s, "Place", w.place.clone()));
        }
        rows.push(value_row(
            s,
            "Now",
            format!("{} · {}", cx.temp(w.temp), w.describe()),
        ));
    }
    let units = cx.config.weather_units;
    rows.push(row_of(
        s,
        "Temperature",
        None,
        segments(
            s,
            &[
                (
                    "°C",
                    units == crate::config::Units::Celsius,
                    Message::Units("celsius"),
                ),
                (
                    "°F",
                    units == crate::config::Units::Fahrenheit,
                    Message::Units("fahrenheit"),
                ),
            ],
        ),
    ));
    group(s, None, rows).into_iter().collect()
}
