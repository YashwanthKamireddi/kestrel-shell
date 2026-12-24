//! The lock's face (the user's pick B1, 2026-12-24, from pictures of three faces and three clocks):
//! the date over one line of figures a quarter of the screen tall, SemiBold, set tight, white
//! (iOS's and macOS Tahoe's lock clock; the most-kept hyprlock faces set SF Pro Display Bold at
//! 90-180), no AM or PM; under it a row of widget cards on one grid (iOS's widgets; caelestia's
//! and noctalia's lock cards): the music, the weather, the battery; at a key or a click the user's
//! name and the field under the cards, in a place kept for them. Only the face is here: the
//! picture, its veil, the field, PAM and every state are the lock's own (`super`).

#![deny(clippy::disallowed_methods)]

use super::{App, field, status_line};
use crate::theme::{Height, Ink, Mark, Role, Space, Surface, tok};
use crate::ui::core::View;
use crate::ui::{self, Kit, Shape, fmt};
use kestrel_ui::el;

/// The cards' grid: four units across the wide sheets' width, `GAP` apart; the music card two
/// units and a gap wide, the others one, every card one unit tall (iOS's small widget is
/// square, its medium one two smalls and a gap wide).
const GAP: Space = Space::Group;
const UNIT: f32 = (tok::PANEL_XL - 3.0 * GAP.px()) / 4.0;
/// Where the face at rest centres, as a part of the screen's height: a little above the middle,
/// the eye's centre (the field comes under it at a key, in a place kept for it).
const CENTRE: f32 = 0.45;

/// The face on one screen, `w` × `h`; `first`: the screen that takes the prompt.
pub fn face(app: &App, w: f32, h: f32, first: bool) -> View {
    let s = app.scheme;
    let role = super::fit(
        Role::Clock {
            screen: h.max(0.0).round() as u32,
        },
        w,
    );
    // The digits alone: iOS, macOS and Pixel set their lock clock without its AM or PM, the
    // hour being plain from the day.
    let (digits, _) = fmt::time_parts(&app.now, app.clock);
    let clock = ui::figures(s, &digits, role, Ink::Primary);
    let date = ui::text(s, fmt::date_long(&app.now), Role::Display, Ink::Primary);
    // The face at rest, its height known (the date's line, the clock's, the room, the cards),
    // centred at `CENTRE`; the notes and the prompt under it change nothing above.
    let rest = Role::Display.line() + role.line() + Space::Section.px() + UNIT;
    let top = (h * CENTRE - rest / 2.0).max(Space::Section.px());
    let asked = if first && super::prompting(app) {
        let (said, said_ink) = status_line(app);
        ui::stack(Space::Related)
            .center_cross()
            .child(ui::text(s, app.name.as_str(), Role::Title, Ink::Primary).key("name"))
            .child(field(app))
            .child(
                el().tall(Height::Small)
                    .center()
                    .child(ui::text(s, said, Role::Body, said_ink)),
            )
            .key("prompt")
    } else {
        el().key("rest")
    };
    let column = ui::stack(Space::None)
        .center_cross()
        .child(date.key("date"))
        .child(clock.key("clock"))
        .child(el().at(0.0, Space::Section.px()).child(cards(app)))
        // How many notifications came, in the room between the cards and the prompt.
        .child(el().tall(Height::Row2).center().children(super::notes(app)))
        .child(asked)
        .key("glance");
    at_top(top, column)
}

/// A block whose top is `top` down the screen, centred across it.
#[expect(
    clippy::disallowed_methods,
    reason = "a share of the screen's height places the lock's face"
)]
fn at_top(top: f32, block: View) -> View {
    el().layer()
        .center_cross()
        .child(el().h(top.round()))
        .child(block)
}

/// The cards, one row on the grid: the music, the weather, the battery, as each is there.
fn cards(app: &App) -> View {
    ui::row(GAP)
        .children(media_card(app))
        .children(weather_card(app))
        .children(battery_card(app))
        .key("cards")
}

/// A widget card `units` wide on the grid and one tall: the lock's glass in a widget's shape,
/// its inset round `body`.
#[expect(
    clippy::disallowed_methods,
    reason = "the cards' grid unit (`UNIT`) sizes each card"
)]
fn card(app: &App, units: f32, body: View) -> View {
    let inset = Surface::Widget.inset();
    let w = units * UNIT + (units - 1.0) * GAP.px();
    super::glass(
        app.scheme,
        el().size(w, UNIT).child(body.grow().inset(inset, inset)),
        Shape::Of(Surface::Widget),
    )
}

/// The width inside a card `units` wide.
fn inside(units: f32) -> f32 {
    units * UNIT + (units - 1.0) * GAP.px() - 2.0 * Surface::Widget.inset().px()
}

/// A card's label: its name in the label role, quiet.
fn label(app: &App, name: &str) -> View {
    ui::text(app.scheme, name, Role::Label, Ink::Secondary)
}

/// The music's card, two units wide: the cover with the title over the artist; the line being
/// sung (or the album); the song's place as a thin line, with how far in and how long left
/// either side of the buttons.
fn media_card(app: &App) -> Option<View> {
    use crate::panels::desk::column::{Transport, transport_of};
    let s = app.scheme;
    let p = app.media.main().filter(|p| !p.title.is_empty())?;
    let corner = Shape::On(Surface::Widget).radius();
    let art = ui::cover(
        s,
        crate::panels::media::art_pixmap(p, tok::WIDGET_ART, corner),
        tok::WIDGET_ART,
        corner,
    );
    let words = ui::stack(Space::Tight)
        .grow()
        .child(ui::text_cut(
            s,
            p.title.as_str(),
            Role::BodyStrong,
            Ink::Primary,
        ))
        .children(
            (!p.artist.is_empty())
                .then(|| ui::text_cut(s, p.artist.as_str(), Role::Body, Ink::Secondary)),
        );
    let head = ui::row(Space::Group).center_cross().child(art).child(words);
    // The line being sung, the card's live subject in the title's role; without lyrics the
    // album, quieter.
    let sung = match app.song.line() {
        Some(line) => ui::text_cut(s, line, Role::Title, Ink::Primary),
        None => ui::text_cut(s, p.album.as_str(), Role::Body, Ink::Tertiary),
    };
    // Until the player has said where the song is, the line is empty and no times are shown
    // (a "0:00" there read as the song starting over).
    let length = p.length.max(0);
    let known = app.song.now().filter(|_| length > 0);
    let at = known.unwrap_or(0).clamp(0, length);
    let share = if length > 0 {
        at as f32 / length as f32
    } else {
        0.0
    };
    let us = |v: i64| std::time::Duration::from_micros(v.max(0).unsigned_abs());
    let place = ui::core::level_line(s, share, inside(2.0), s.ink, false);
    let buttons = transport_of(s, p, p.playing, |t| {
        crate::panels::Message::Ipc(
            match t {
                Transport::Previous => "media previous",
                Transport::PlayPause => "media play-pause",
                Transport::Next => "media next",
            }
            .into(),
        )
    });
    let time = |f: ui::Figure| ui::figures(s, &f, Role::Caption, Ink::Secondary);
    let times = ui::row(Space::None)
        .center_cross()
        .child(
            el().grow()
                .children(known.map(|_| time(fmt::running(us(at))))),
        )
        .child(buttons)
        .child(
            el().grow()
                .end_cross()
                .children(known.map(|_| time(fmt::remaining(us(length - at))))),
        );
    let body = ui::stack(Space::None)
        .child(head)
        .child(el().grow())
        .child(sung)
        .child(el().grow())
        .child(place)
        .child(times);
    Some(card(app, 2.0, body).key("media-card"))
}

/// The weather's card: its label and the sky's glyph, the temperature as its subject, what the
/// sky does with the day's high and low, and the next hours (never the place: anyone at the
/// screen sees it).
fn weather_card(app: &App) -> Option<View> {
    let s = app.scheme;
    let wx = app.weather.as_ref()?;
    let head = ui::row(Space::None)
        .center_cross()
        .child(el().grow().child(label(app, "Weather")))
        .child(ui::icon(s, ui::weather_icon(wx), Role::Title, Ink::Primary));
    let range = format!(
        "{}  H {}  L {}",
        wx.describe(),
        fmt::temperature(wx.high, app.units).as_str(),
        fmt::temperature(wx.low, app.units).as_str()
    );
    let twelve = app.clock == fmt::ClockFormat::H12;
    let hours = ui::row(Space::None).children(
        wx.hours_ahead(app.now.timestamp())
            .iter()
            .skip(1)
            .take(4)
            .map(|&(h, t, code, day)| {
                ui::stack(Space::Tight)
                    .grow()
                    .center_cross()
                    .child(ui::figures(
                        s,
                        &fmt::hour(h, twelve),
                        Role::Caption,
                        Ink::Secondary,
                    ))
                    .child(ui::icon(
                        s,
                        ui::weather_icon_for(code, day),
                        Role::Body,
                        Ink::Primary,
                    ))
                    .child(ui::figures(
                        s,
                        &fmt::temperature(t, app.units),
                        Role::Caption,
                        Ink::Primary,
                    ))
            }),
    );
    let body = ui::stack(Space::None)
        .child(head)
        .child(ui::figures(
            s,
            &fmt::temperature(wx.temp, app.units),
            Role::DisplayL,
            Ink::Primary,
        ))
        .child(ui::text_cut(s, range, Role::Body, Ink::Secondary))
        .child(el().grow())
        .child(hours);
    Some(card(app, 1.0, body).key("weather-card"))
}

/// The charge as a capsule across the card (the battery widget's bar, iOS's Batteries): a
/// small control's height, its track the quiet fill, filled to `share` in `fill`.
#[expect(
    clippy::disallowed_methods,
    reason = "the capsule spans the card's inside and fills to the charge"
)]
fn charge_bar(app: &App, share: f32, fill: crate::theme::Color) -> View {
    let w = inside(1.0);
    let h = Height::Small.px();
    let filled = (w * share.clamp(0.0, 1.0)).round().max(h);
    el().size(w, h)
        .shaped(Shape::Pill)
        .fill(crate::ui::core::rgba(Mark::Off.color(app.scheme)))
        .child(
            el().size(filled, h)
                .shaped(Shape::Pill)
                .fill(crate::ui::core::rgba(fill)),
        )
}

/// The battery's card: its label and glyph, the charge as its subject, what it is doing, and
/// the charge as a line (in the good colour while it charges, the bad one when low) with how
/// long it lasts or how long to full.
fn battery_card(app: &App) -> Option<View> {
    let s = app.scheme;
    let p = app.power.as_ref().filter(|p| p.has_battery)?;
    let low = crate::modules::battery::low(p);
    let glyph = crate::panels::desk::battery_icon(p);
    let mark = if low {
        crate::ui::core::icon(glyph, Role::Title.icon(), Mark::Bad.color(s))
    } else {
        ui::icon(s, glyph, Role::Title, Ink::Primary)
    };
    let head = ui::row(Space::None)
        .center_cross()
        .child(el().grow().child(label(app, "Battery")))
        .child(mark);
    let state = if p.full {
        "Charged"
    } else if p.charging {
        "Charging"
    } else if p.held {
        "Not charging"
    } else {
        "On battery"
    };
    let span = || fmt::span(std::time::Duration::from_secs(p.time_left.unsigned_abs()));
    let lasts = match (p.time_left > 0 && !p.full && !p.held, p.charging) {
        (true, true) => format!("{state}, {} to full", span().as_str()),
        (true, false) => format!("{} left", span().as_str()),
        (false, _) => state.to_string(),
    };
    let fill = if low {
        Mark::Bad.color(s)
    } else if p.charging {
        Mark::Good.color(s)
    } else {
        s.ink
    };
    let body = ui::stack(Space::None)
        .child(head)
        .child(ui::figures(
            s,
            &fmt::percent(p.percent),
            Role::DisplayL,
            Ink::Primary,
        ))
        .child(ui::text_cut(s, lasts, Role::Body, Ink::Secondary))
        .child(el().grow())
        .child(charge_bar(app, p.percent / 100.0, fill));
    Some(card(app, 1.0, body).key("battery-card"))
}
