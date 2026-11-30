//! What an app may share of the screen, asked by the screen-share portal
//! (`kestrel-share-picker`, `App::share_pick`). As every full desktop asks it (GNOME's Screen
//! Share dialog, KDE's, macOS's sharing picker): a dialog with a picture of each thing that can
//! be shared, the whole screen first, then part of it, then each window wherever it is; one
//! press (or the arrows and Enter) shares it, Esc cancels. The pictures are taken before it
//! opens, so it is whole on its first frame.
//!
//! An earlier picker asked over the live screen ("click the desktop for the whole screen"):
//! on a tiled desktop no desktop shows, so the whole screen could not be chosen, and a
//! crosshair said nothing about what was being asked (a report 2026-11-27).

use crate::theme::{self, text, tok};
use crate::ui::{Icon, Picture};

/// A thing's picture: 16:9, the room every picture is fitted into.
pub const THUMB_W: f32 = 248.0;
pub const THUMB_H: f32 = 140.0;
/// Windows per row.
const COLUMNS: usize = 3;

/// A window that can be shared.
pub struct Win {
    /// The portal's handle for it (what the answer names).
    pub handle: u32,
    pub class: String,
    pub title: String,
    /// Its picture, fitted into the thumbnail's room; none when it did not come in time.
    pub picture: Option<Picture>,
}

/// A question being asked.
pub struct Asking {
    /// The portal's question (`ipc::answer`).
    pub id: u64,
    /// The app may share it again without asking (the portal's `--allow-token`).
    pub token: bool,
    /// The screen it is asked on ("eDP-1").
    pub monitor: String,
    /// The screen's picture.
    pub screen: Option<Picture>,
    pub windows: Vec<Win>,
}

#[derive(Default)]
pub struct State {
    pub asking: Option<Asking>,
}

/// What is chosen.
#[derive(Clone, Debug)]
pub enum Choice {
    Screen,
    /// Part of the screen: drawn next, over the live screen.
    Region,
    /// A window, by its portal handle.
    Window(u32),
}

#[derive(Clone, Debug)]
pub enum Message {
    Choose(Choice),
}

/// The answer the portal reads for `choice`, none for a region (drawn next).
pub fn answer(a: &Asking, choice: &Choice) -> Option<String> {
    let flags = if a.token { "r" } else { "" };
    match choice {
        Choice::Screen => Some(format!("[SELECTION]{flags}/screen:{}", a.monitor)),
        Choice::Window(h) => Some(format!("[SELECTION]{flags}/window:{h}")),
        Choice::Region => None,
    }
}

/// The dialog: a title, the screen and part of it, then the windows.
pub fn core_view(app: &crate::app::App) -> crate::ui::core::View {
    use crate::ui::core::{label, label_w};
    use kestrel_ui::{col, el, row};
    let s = app.scheme;
    let Some(a) = &app.panels.share.asking else {
        return el();
    };
    let heading = |t: &str| {
        el().padding(tok::XS, tok::NONE)
            .child(label_w(t, text::SMALL, s.ink_dim, theme::MEDIUM))
    };
    let mut view = col()
        .w_full()
        .padding(tok::PANEL_PAD, tok::PANEL_PAD)
        .gap(tok::L)
        .child(
            col()
                .padding(tok::XS, tok::XS)
                .gap(tok::XXS)
                .child(label_w(
                    "Share your screen",
                    text::HEADING,
                    s.ink,
                    theme::SEMIBOLD,
                ))
                .child(label(
                    "Choose what the app will see.".to_string(),
                    text::SMALL,
                    s.ink_dim,
                )),
        )
        .child(heading("Screen"))
        .child(
            row()
                .gap(tok::M)
                .child(card(
                    app,
                    "screen",
                    a.screen.clone(),
                    Icon::Monitor,
                    "Entire screen",
                    Choice::Screen,
                ))
                .child(card(
                    app,
                    "region",
                    None,
                    Icon::Crop,
                    "Part of the screen",
                    Choice::Region,
                )),
        );
    if !a.windows.is_empty() {
        view = view.child(heading("Windows"));
        for (i, chunk) in a.windows.chunks(COLUMNS).enumerate() {
            view = view.child(
                row()
                    .key(format!("windows-{i}"))
                    .gap(tok::M)
                    .children(chunk.iter().map(|w| window_card(app, w))),
            );
        }
    }
    view
}

/// One thing that can be shared: its picture (or its glyph), its name under it; a press
/// shares it.
fn card(
    app: &crate::app::App,
    key: &str,
    picture: Option<Picture>,
    glyph: Icon,
    name: &str,
    choice: Choice,
) -> crate::ui::core::View {
    use crate::ui::core::{self as k};
    use kestrel_ui::row;
    let s = app.scheme;
    let name_row = row()
        .gap(tok::S)
        .center_cross()
        .padding(tok::XS, tok::NONE)
        .child(k::icon(glyph, tok::ICON, s.ink_dim))
        .child(k::label(name.to_string(), text::SMALL, s.ink));
    frame(app, key, picture, glyph, name_row, choice)
}

/// A window's card: its picture, its app's icon and its title.
fn window_card(app: &crate::app::App, w: &Win) -> crate::ui::core::View {
    use crate::ui::core::{self as k};
    use kestrel_ui::row;
    let s = app.scheme;
    let title = if w.title.trim().is_empty() {
        crate::services::apps::name_for_class(&w.class)
    } else {
        w.title.clone()
    };
    let name_row = row()
        .gap(tok::S)
        .center_cross()
        .padding(tok::XS, tok::NONE)
        .child(k::app_icon(s, &w.class, tok::ICON, Icon::AppWindow))
        .child(k::label(
            crate::ui::ellipsize(&title, 30),
            text::SMALL,
            s.ink,
        ));
    frame(
        app,
        &format!("window-{}", w.handle),
        w.picture.clone(),
        Icon::AppWindow,
        name_row,
        Choice::Window(w.handle),
    )
}

/// The shared look of a card: a quiet plate holding the picture in its room and the name row.
fn frame(
    app: &crate::app::App,
    key: &str,
    picture: Option<Picture>,
    glyph: Icon,
    name_row: crate::ui::core::View,
    choice: Choice,
) -> crate::ui::core::View {
    use crate::ui::control::Kind;
    use crate::ui::core::{self as k, rgba};
    use kestrel_ui::{col, el};
    let s = app.scheme;
    let room = el()
        .size(THUMB_W, THUMB_H)
        .center()
        .radius(tok::R_CONTROL())
        .fill(rgba(s.ink.scale_alpha(tok::FILL * s.opacity)))
        .child(match picture {
            Some(p) => {
                let (w, h) = (p.width() as f32 / 2.0, p.height() as f32 / 2.0);
                kestrel_ui::image(p)
                    .size(w, h)
                    .radius(tok::R_CONTROL())
                    .opacity(s.opacity)
            }
            None => k::icon(glyph, tok::ICON_L, s.ink_dim),
        });
    k::kind(
        col()
            .key(key.to_string())
            .padding(tok::S, tok::S)
            .gap(tok::S)
            .radius(tok::R_CARD())
            .child(room)
            .child(name_row),
        s,
        Kind::Tonal,
    )
    .on_press(move |o: &mut crate::ui::core::Outbox| {
        o.messages
            .push(crate::app::Message::Panel(super::Message::Share(
                Message::Choose(choice.clone()),
            )));
    })
}

/// The panel's width for `n` cards a row and the padding around them.
fn width_of(n: usize) -> f32 {
    let card = THUMB_W + 2.0 * tok::S;
    n as f32 * card + (n.max(1) - 1) as f32 * tok::M + 2.0 * tok::PANEL_PAD
}

/// The widest it gets: three windows a row.
pub fn width() -> f32 {
    width_of(COLUMNS)
}

/// As wide as its widest row (the screen's two cards, or up to three windows), so it never
/// shows empty room beside its cards.
pub fn width_for(st: &State) -> f32 {
    let windows = st.asking.as_ref().map_or(0, |a| a.windows.len());
    width_of(windows.clamp(2, COLUMNS))
}
