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
#![deny(clippy::disallowed_methods)]

use crate::theme::{Height, Ink, Role, Space, Surface, tok};
use crate::ui::{self, Icon, Kit, Picture, Shape};

/// A thing's picture: 16:9, the room every picture is fitted into.
pub const THUMB_W: f32 = 248.0;
pub const THUMB_H: f32 = 140.0;
/// Windows per row.
const COLUMNS: usize = 3;
/// Between two cards: two things of one kind.
const GAP: Space = Space::Related;
/// A card's padding round its picture and name.
const CARD_IN: Space = Space::Tight;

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

/// The dialog in kestrel 2's hairline look: its name over a rule; the screen and part of it
/// under their section's name; then the windows under theirs, scrolling when more than fit on
/// the screen; then the one dialog foot, Cancel at its trailing end (a card is the choice, so
/// there is no primary). No words saying what to do (no hint text): the cards are the question.
pub fn core_view(
    p: &crate::panels::State,
    cx: &crate::panels::cx::Cx<'_>,
) -> crate::ui::core::View {
    use crate::ui::core::{self as k};
    use kestrel_ui::el;
    let s = cx.scheme;
    let Some(a) = &p.share.asking else {
        return el();
    };
    let screen = ui::row(GAP)
        .key("screen")
        .inset(Space::Related, Space::None)
        .child(card(
            cx,
            "screen",
            a.screen.clone(),
            Icon::Monitor,
            "Entire screen",
            Choice::Screen,
        ))
        .child(card(
            cx,
            "region",
            None,
            Icon::Crop,
            "Part of the screen",
            Choice::Region,
        ));
    let windows = (!a.windows.is_empty()).then(|| {
        let rows = ui::stack(GAP)
            .w_full()
            .inset(Space::Related, Space::None)
            .children(a.windows.chunks(COLUMNS).enumerate().map(|(i, chunk)| {
                ui::row(GAP)
                    .key(format!("windows-{i}"))
                    .children(chunk.iter().map(|w| window_card(cx, w)))
            }));
        // As tall as the screen allows (the bar, the head, the screen's row, the headings, the
        // foot and the margins); many windows scroll (they ran off the screen's bottom).
        let room = cx.screen.map_or(f32::INFINITY, |o| {
            o.height
                - 2.0 * Height::Row.px()
                - 2.0 * THUMB_H
                - 5.0 * Height::Control.px()
                - 4.0 * Space::Related.px()
        });
        el().w_full()
            .scroll(room.max(THUMB_H))
            .child(rows)
            .key("windows")
    });
    let body = ui::stack(Space::None)
        .w_full()
        .child(k::sheet_head(s, "Share your screen", None).key("head"))
        .children(ui::section(s, "Screen", None, vec![screen]).map(|v| v.key("screen-part")))
        .children(
            ui::section(s, "Windows", None, windows.into_iter().collect())
                .map(|v| v.key("windows-part")),
        )
        .child(
            el().w_full()
                .inset(Space::Related, Space::None)
                .child(ui::foot(
                    Vec::new(),
                    Some(ui::cancel(s, "Cancel", crate::panels::Message::Close)),
                    None,
                )),
        );
    k::sheet(body)
}

/// One thing that can be shared: its picture (or its glyph), its name under it; a press
/// shares it.
fn card(
    cx: &crate::panels::cx::Cx<'_>,
    key: &str,
    picture: Option<Picture>,
    glyph: Icon,
    name: &str,
    choice: Choice,
) -> crate::ui::core::View {
    let s = cx.scheme;
    let name_row = ui::row(Space::Related)
        .w_full()
        .center_cross()
        .inset(Space::Tight, Space::None)
        .child(ui::icon(s, glyph, Role::Body, Ink::Secondary))
        .child(
            kestrel_ui::el()
                .grow()
                .child(ui::text_cut(s, name, Role::Body, Ink::Primary)),
        );
    frame(cx, key, picture, glyph, name_row, choice)
}

/// A window's card: its picture, its app's icon and its title, cut to the card.
fn window_card(cx: &crate::panels::cx::Cx<'_>, w: &Win) -> crate::ui::core::View {
    use crate::ui::core::{self as k};
    let s = cx.scheme;
    let title = if w.title.trim().is_empty() {
        crate::services::apps::name_for_class(&w.class)
    } else {
        w.title.clone()
    };
    let name_row = ui::row(Space::Related)
        .w_full()
        .center_cross()
        .inset(Space::Tight, Space::None)
        .child(k::app_icon(s, &w.class, Role::Body.icon(), Icon::AppWindow))
        .child(
            kestrel_ui::el()
                .grow()
                .child(ui::text_cut(s, title, Role::Body, Ink::Primary)),
        );
    frame(
        cx,
        &format!("window-{}", w.handle),
        w.picture.clone(),
        Icon::AppWindow,
        name_row,
        Choice::Window(w.handle),
    )
}

/// The shared look of a card: a quiet plate (concentric on the sheet) holding the picture in
/// its room (concentric in the card) and the name row.
#[expect(
    clippy::disallowed_methods,
    reason = "a picture's room is the thumbnail's size, its corner concentric in the card"
)]
fn frame(
    cx: &crate::panels::cx::Cx<'_>,
    key: &str,
    picture: Option<Picture>,
    glyph: Icon,
    name_row: crate::ui::core::View,
    choice: Choice,
) -> crate::ui::core::View {
    use crate::ui::control::Kind;
    use crate::ui::core::{self as k, rgba};
    use kestrel_ui::el;
    let s = cx.scheme;
    let inner = picture_radius();
    let room = el()
        .size(THUMB_W, THUMB_H)
        .center()
        .radius(inner)
        .fill(rgba(s.ink.scale_alpha(tok::FILL)))
        .child(match picture {
            Some(p) => {
                let (w, h) = (p.width() as f32 / 2.0, p.height() as f32 / 2.0);
                kestrel_ui::image(p).size(w, h).radius(inner)
            }
            None => ui::icon(s, glyph, Role::Title, Ink::Secondary),
        });
    k::kind(
        ui::stack(CARD_IN)
            .key(key.to_string())
            .w(THUMB_W + 2.0 * CARD_IN.px())
            .inset(CARD_IN, CARD_IN)
            .shaped(Shape::On(Surface::Sheet))
            .border(tok::HAIR, rgba(s.ink.scale_alpha(tok::RULE)))
            .child(room)
            .child(name_row),
        s,
        Kind::Ghost,
    )
    .on_press(move |o: &mut crate::ui::core::Outbox| {
        o.messages
            .push(super::Message::Share(Message::Choose(choice.clone())));
    })
}

/// A picture's corner: concentric in its card, which is concentric on the sheet (its pictures
/// are made rounded to it: `App::share_pick`).
pub fn picture_radius() -> f32 {
    Shape::On(Surface::Sheet).radius() - CARD_IN.px()
}

/// The panel's width for `n` cards a row and the room around them (the sheet's padding and
/// edge, the rows' own).
fn width_of(n: usize) -> f32 {
    let card = THUMB_W + 2.0 * CARD_IN.px() + 2.0 * tok::HAIR;
    n as f32 * card + (n.max(1) - 1) as f32 * GAP.px() + 4.0 * Space::Related.px() + 2.0 * tok::HAIR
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
