//! Tray icons: a click activates, right click opens the app's menu (with "Keep in the bar").
//! Apps not kept in the bar hide behind the arrow, which slides them out inline.

use super::kit::*;
use crate::services::{icons, tray as tray_service};

pub fn view(app: &App, o: &Output, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    tray(app, o, s, open)
}

/// Where a tray app's icon comes from. Apps that send a picture instead of an icon name
/// (Electron apps: Vesktop, ZapFast) usually send a plain white silhouette, which read as a
/// generic window; their own app icon (as in the launcher) is used when one is found.
pub enum TrayPicture<'a> {
    /// An icon file (from the app's desktop entry or the icon name it sent).
    File(std::path::PathBuf),
    /// The pixels it sent.
    Pixels(&'a crate::services::notifications::Pixels),
    /// Nothing usable: a generic window glyph.
    None,
}

/// A tray app's icon source (`TrayPicture`): one rule for the bar, the panel and the core.
pub fn tray_picture(item: &tray_service::Item) -> TrayPicture<'_> {
    if matches!(item.icon, Some(tray_service::TrayIcon::Rgba(_)) | None) {
        let id = item.id.to_lowercase();
        let found = [
            id.clone(),
            id.split(['_', '-']).next().unwrap_or_default().to_string(),
            item.title.to_lowercase(),
        ]
        .into_iter()
        .filter(|c| !c.is_empty())
        .find_map(|c| icons::lookup(&crate::services::apps::icon_for_class(&c)));
        if let Some(p) = found {
            return TrayPicture::File(p);
        }
    }
    match &item.icon {
        Some(tray_service::TrayIcon::Name(n)) => {
            icons::lookup(n).map_or(TrayPicture::None, TrayPicture::File)
        }
        Some(tray_service::TrayIcon::Rgba(p)) => TrayPicture::Pixels(p),
        None => TrayPicture::None,
    }
}

/// Prepares `item`'s picture at the sizes it is drawn at (looked up and decoded), so drawing it only
/// finds it kept. Blocking: for a background thread.
pub fn warm(item: &tray_service::Item) {
    // Every size a tray item is drawn at: the bar's and the tray panel's (only the bar's was
    // prepared: the other read the file while drawing, the journal's UI-thread warning).
    for px in [tok::ICON, tok::ICON_XL] {
        match tray_picture(item) {
            TrayPicture::File(p) => crate::ui::warm_picture(&p, px),
            TrayPicture::Pixels(p) => {
                let _ = crate::ui::pixels_at(p, px);
            }
            TrayPicture::None => {}
        }
    }
}

/// Tray icons (`modules::tray`): a click activates, right click opens the app's menu; apps not
/// kept in the bar hide behind the arrow, which slides them out inline.
fn tray(app: &App, o: &Output, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    let out = o.id;
    let tray_open = open == Some(PanelKind::Tray);
    let pins = &app.panels.tray.pins;
    let mut its = Vec::new();
    let mut hidden = 0;
    for item in &app.tray.items {
        if !pins.contains(&crate::panels::tray::pin_key(item)) {
            hidden += 1;
            if !app.tray_expanded {
                continue;
            }
        }
        let active = tray_open && crate::panels::tray::showing(&app.panels.tray, Some(item));
        let menu = item.clone();
        let mut b = round(s, crate::ui::core::tray_icon(s, item, tok::ICON), active)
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
            b.on_press(send(Message::Panel(crate::panels::Message::TrayActivate(
                item.clone(),
            ))))
        };
        its.push(b);
    }
    if hidden > 0 {
        its.push(
            icon_chip(
                s,
                if app.tray_expanded {
                    Icon::ChevronRight
                } else {
                    Icon::ChevronLeft
                },
                s.ink,
                false,
            )
            .key("tray-arrow")
            .on_press(send(Message::TrayExpand)),
        );
    }
    its
}
