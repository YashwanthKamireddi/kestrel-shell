//! Notifications: a bell, with the count of unseen ones (in the accent) or crossed out in Do
//! not disturb; opens the notifications at the island. Right click: Do not disturb on
//! or off.

use super::kit::*;

pub fn view(app: &App, o: &Output, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    bell(app, o, s, open).into_iter().collect()
}

/// The notifications bell (`modules::notifications`), without the island: a bell with the
/// count of unseen ones in the accent, crossed out in Do not disturb.
fn bell(app: &App, o: &Output, s: Scheme, open: Option<PanelKind>) -> Option<View> {
    if app.config.bar.contains("island") {
        return None;
    }
    let out = o.id;
    let r = at_island(o);
    let active = open == Some(PanelKind::Notifications);
    // A new notification: the bell wiggles (SF Symbols' wiggle, the pick 2026-11-27).
    let wiggle = |e: View| match spring(tok::SPRING_WIGGLE) {
        Some(m) => e.kick(kestrel_ui::Kick {
            round: app.rang,
            turn: tok::WIGGLE_TURN,
            scale: 1.0,
            motion: m,
        }),
        None => e,
    };
    // One button in every state, so the bell is the same element throughout: it swaps glyph
    // (`symbol`) and wiggles in place, and the button widens for the count on the bubble's
    // spring. A circle alone, a capsule with the count.
    let (state, glyph, color) = if app.dnd {
        ("quiet", Icon::BellOff, s.ink_dim)
    } else if app.unseen == 0 {
        ("bell", Icon::Bell, s.ink)
    } else {
        ("bell", Icon::BellDot, s.accent)
    };
    let count = (!app.dnd && app.unseen > 0).then(|| {
        if app.unseen > 9 {
            "9+".to_string()
        } else {
            app.unseen.to_string()
        }
    });
    let b = states(
        s,
        row()
            .h(tok::BAR_ITEM)
            .min_w(tok::BAR_ITEM)
            .padding(if count.is_some() { tok::L } else { 0.0 }, 0.0)
            .gap(tok::XS)
            .center()
            .radius(tok::BAR_ITEM / 2.0)
            .child(wiggle(symbol(app, state, glyph, color)))
            .children(
                count.map(|c| label_w(c, text::SMALL, s.accent, theme::SEMIBOLD).key("count")),
            ),
        active,
    );
    Some(
        b.on_press(send(Message::Toggle(PanelKind::Notifications, out, r)))
            .on_right_press(send(Message::Change(crate::app::Change::Dnd))),
    )
}
