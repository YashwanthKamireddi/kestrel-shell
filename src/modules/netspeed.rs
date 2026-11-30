//! How fast the network moves now (`services::netspeed`): upload over download in two short
//! rows (as macOS's menu-bar network meters stack them), each figure bold with its unit dim
//! beside it, right-aligned at a fixed width so the bubble never changes size as the figures
//! change every second. A direction with nothing moving (under 1 KB/s) is faint, so a glance
//! says which way traffic goes. Off unless added to the bar; read only while it is.
//!
//! It was one long row of two arrows and two figures, which read as a strip of numbers rather
//! than one reading (a report 2026-11-28).

use super::kit::*;

/// Room for "999" or "9.9" in the figures, and for "KB/s" in the units.
const FIGURE_W: f32 = 26.0;
const UNIT_W: f32 = 28.0;
/// Under this many bytes a second, a direction counts as still.
const STILL: u64 = 1000;

pub fn view(app: &App, _o: &Output, s: Scheme, _open: Option<PanelKind>) -> Vec<View> {
    let (down, up) = app.net_rate;
    let line = |glyph: Icon, bytes: u64| {
        let rate = crate::services::netspeed::rate(bytes);
        let (figure, unit) = rate.split_once(' ').unwrap_or((rate.as_str(), ""));
        let busy = bytes >= STILL;
        let (ink, dim) = if busy {
            (s.ink, s.ink_dim)
        } else {
            (s.ink_faint, s.ink_faint)
        };
        row()
            .h(tok::BAR_ITEM / 2.0)
            .gap(tok::XXS)
            .center_cross()
            .child(icon(glyph, tok::ICON_XS, dim))
            .child(row().w(FIGURE_W).end().child(figures(
                figure.to_string(),
                text::CAPTION,
                ink,
                theme::SEMIBOLD,
            )))
            .child(row().w(UNIT_W).child(label_w(
                unit.to_string(),
                text::CAPTION,
                dim,
                theme::MEDIUM,
            )))
    };
    let content = kestrel_ui::col()
        .center()
        .child(line(Icon::Upload, up))
        .child(line(Icon::Download, down));
    vec![chip(s, content, false)]
}
