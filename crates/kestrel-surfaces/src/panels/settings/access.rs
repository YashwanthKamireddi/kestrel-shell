//! Settings › Accessibility, in named groups as macOS's: Vision (text and pointer sizes, zoom,
//! colour filters) and Hearing (mono audio). Window animations are not offered: kestrel keeps
//! them off.

#![deny(clippy::disallowed_methods)]

use super::*;

/// The page.
pub(super) fn access_core(st: &State, cx: &Cx<'_>) -> Vec<crate::ui::core::View> {
    use super::kit::{group, hypr_row, row_of, segments, switch};
    let s = cx.scheme;
    let ts = st.text_scale.unwrap_or(1.0);
    const SIZES: [(&str, f32); 3] = [("Default", 1.0), ("Large", 1.25), ("Larger", 1.5)];
    let mut sizes: Vec<(&str, bool, Message)> = SIZES
        .into_iter()
        .map(|(n, f)| (n, (ts - f).abs() < 0.01, Message::TextScale(f)))
        .collect();
    // A size set elsewhere (gsettings, another desktop's settings): shown as itself, chosen,
    // never a row with nothing chosen.
    if !SIZES.iter().any(|(_, f)| (ts - f).abs() < 0.01) {
        let name = super::view::kept(crate::ui::fmt::amount(ts, 2, "×").as_str().to_string());
        sizes.push((name, true, Message::TextScale(ts)));
    }
    let cur = cx.config.cursor_size.unwrap_or(24);
    let cursors: Vec<(&str, bool, Message)> = [("Default", 24u32), ("Large", 32), ("Larger", 48)]
        .into_iter()
        .map(|(n, v)| (n, cur == v, Message::CursorSize(v)))
        .collect();
    let mut vision = vec![
        row_of(s, "Text size in apps", None, segments(s, &sizes)),
        row_of(s, "Pointer size", None, segments(s, &cursors)),
    ];
    vision.extend(
        crate::hypr_settings::ACCESS
            .iter()
            .map(|o| hypr_row(st, cx, *o)),
    );
    // Mono audio while WirePlumber says how it is (hidden when it did not).
    let hearing = st.mono.map(|on| {
        row_of(
            s,
            "Mono audio",
            None,
            switch(s, on, "mono", Message::MonoSet(!on)),
        )
    });
    [
        group(s, Some("Vision"), vision),
        group(s, Some("Hearing"), vec![hearing.flatten()]),
    ]
    .into_iter()
    .flatten()
    .collect()
}
