//! How fast the network moves now (`services::netspeed`): upload over download in two short
//! rows (as macOS's menu-bar network meters stack them), each rate written one way
//! (`ui::fmt::byte_rate`: "820 kB/s"), tabular and right-aligned in a column of one width, so
//! the bubble never changes size as the figures change every second. A direction with nothing
//! moving (under 1 kB/s) is faint, so a glance says which way traffic goes. Off unless added to
//! the bar; read only while it is. At nothing moving it stays drawn: a meter the user added
//! (B14).
//!
//! It was one long row of two arrows and two figures, which read as a strip of numbers rather
//! than one reading (a report 2026-11-28).

#![deny(clippy::disallowed_methods)]

use super::kit::*;
use crate::theme::{Ink, Role, Space};
use crate::ui::{self, fmt};

/// The rates' column: room for the widest ("999 kB/s", "1.0 MB/s": ~45 px at a caption's size).
const COLUMN: f32 = 48.0;
/// Under this many bytes a second, a direction counts as still.
const STILL: u64 = 1000;

pub fn view(bar: &Model<'_>, _o: &Screen<'_>, s: Scheme, _open: Option<PanelKind>) -> Vec<View> {
    let (down, up) = bar.net_rate;
    let line = |glyph: Icon, bytes: u64| {
        let ink = if bytes >= STILL {
            Ink::Primary
        } else {
            Ink::Tertiary
        };
        ui::row(Space::Tight)
            .center_cross()
            .child(ui::icon(s, glyph, Role::Caption, ink))
            .child(column(ui::figures(
                s,
                &fmt::byte_rate(bytes as f64),
                Role::Caption,
                ink,
            )))
    };
    let content = ui::stack(Space::None)
        .center()
        .child(line(Icon::Upload, up))
        .child(line(Icon::Download, down));
    vec![chip(s, content, false)]
}

#[expect(
    clippy::disallowed_methods,
    reason = "a table's column: the two rates line up and the bubble keeps its size"
)]
fn column(figure: View) -> View {
    ui::row(Space::None).w(COLUMN).end().child(figure)
}
