//! The control centre's power page.

use super::*;
use crate::theme::tok;
// Explicit: the prelude has a `column!` of its own (the source line).

/// `power_page` on the core.
pub(super) fn power_core(cx: &Cx<'_>) -> Vec<(String, crate::ui::core::View)> {
    use crate::ui::core as k;
    let s = cx.scheme;
    let to_app = |m: Message| crate::app::Message::Panel(crate::panels::Message::Control(m));
    let header = k::subpage_header(
        s,
        "Power mode",
        to_app(Message::Page(Page::Main)),
        kestrel_ui::el(),
    );
    let current = cx.power.profile;
    let list = kestrel_ui::col().w_full().gap(tok::XXS).children(
        [
            (
                power::Profile::PowerSaver,
                Icon::Leaf,
                "Longest battery, slower",
            ),
            (power::Profile::Balanced, Icon::Gauge, "Speed when needed"),
            (
                power::Profile::Performance,
                Icon::Rocket,
                "Fastest, uses more power",
            ),
        ]
        .map(|(p, i, note)| {
            let active = current == Some(p);
            k::list_row(
                s,
                k::icon(i, tok::ICON, if active { s.accent } else { s.ink }),
                p.label(),
                Some(note.to_string()),
                if active {
                    k::icon(Icon::Check, tok::ICON, s.accent)
                } else {
                    kestrel_ui::el()
                },
                active,
                Some(to_app(Message::SetProfile(p))),
            )
        }),
    );
    vec![("header".into(), header), ("list".into(), list)]
}
