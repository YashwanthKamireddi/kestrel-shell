//! Tray icons: a click activates, right click opens the app's menu (with "Keep in the bar").
//! Apps not kept in the bar hide behind the chevron, which opens the tray's list of every app
//! (`panels::tray`: one way to them all, B12).

#![deny(clippy::disallowed_methods)]

use super::kit::*;
use crate::theme::Role;

/// Where the tray's list hangs from a key, under its first icon (its icons' presses open their own menus, `Message::TrayMenu`) (`Info::opens`).
pub const OPENS: Route = Route::Surface(PanelKind::Tray);

/// Ambient while an app has an icon there; none, hidden.
pub fn level(bar: &Model<'_>, _o: &Screen<'_>) -> Level {
    if bar.cx.tray.items.is_empty() {
        Level::Hidden
    } else {
        Level::Ambient
    }
}

pub fn view(bar: &Model<'_>, o: &Screen<'_>, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    tray(bar, o, s, open)
}

/// Tray icons (`modules::tray`): a click activates, right click opens the app's menu; apps not
/// kept in the bar hide behind the chevron, which opens the tray's list (under it).
fn tray(bar: &Model<'_>, o: &Screen<'_>, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    let out = o.id;
    let tray_open = open == Some(PanelKind::Tray);
    let pins = &bar.tray.pins;
    let mut its = Vec::new();
    let mut hidden = 0;
    for item in &bar.cx.tray.items {
        if !pins.contains(&crate::panels::tray::pin_key(item)) {
            hidden += 1;
            continue;
        }
        let active = tray_open && crate::panels::tray::showing(bar.tray, Some(item));
        let menu = item.clone();
        let mut b = round(
            s,
            crate::ui::core::tray_icon(s, item, Role::Body.icon()),
            active,
        )
        .key(format!("tray-{}", item.id))
        .on_right_press(move |x: &mut Outbox| {
            x.messages
                .push(Message::TrayMenu(Some(menu.clone()), out, None));
        });
        let it = item.clone();
        b = if item.item_is_menu {
            b.on_press(move |x: &mut Outbox| {
                x.messages
                    .push(Message::TrayMenu(Some(it.clone()), out, Some(x.at)));
            })
        } else {
            b.on_press(send(crate::panels::Message::TrayActivate(item.clone())))
        };
        its.push(b);
    }
    if hidden > 0 {
        let list_open = tray_open && crate::panels::tray::showing(bar.tray, None);
        its.push(
            glyph_chip(s, Icon::ChevronDown, Level::Ambient.text(), list_open)
                .key("tray-arrow")
                .on_press(move |x: &mut Outbox| {
                    x.messages.push(Message::TrayMenu(None, out, Some(x.at)));
                }),
        );
    }
    its
}
