//! The Desk's Now page (what the media panel was, at parity: docs/qa/B-panels.md): every
//! player as a chip when more than one plays, the song's cover, title, artist and album, its
//! place (dragged to seek) with its times, the transport (previous, play or pause, next, alike), the synced
//! lyrics (the line sung and the next) with their switch; then a focus session, the timer, the
//! stopwatch with its laps and every alarm, each ended by its own button. Space plays or
//! pauses, Right goes to the next track (`panels::update`).

#![deny(clippy::disallowed_methods)]

use super::sections::{clocks, end_slot, line, times};
use super::*;
use crate::panels::Message as Msg;
use crate::panels::media;
use crate::services::mpris::Player;
use crate::theme::{Height, Ink, Role, Space};
use crate::ui::Kit;
use crate::ui::core::{View, send};

/// The cover: a sheet's head and a row tall (96), beside the words.
const COVER: f32 = Height::Header.px() + Height::Row.px();
/// The words beside the cover.
const WORDS_W: f32 = INNER - 2.0 * super::sections::SIDE - COVER - Space::Inset.px();
/// The song's place: the times' room at its end.
const TIMES_W: f32 = 96.0;
const PLACE_W: f32 = INNER - 2.0 * super::sections::SIDE - TIMES_W - Space::Inset.px();
/// The lyrics' room.
const LYRICS_W: f32 = INNER - 2.0 * super::sections::SIDE;

fn msg(m: media::Message) -> Msg {
    crate::panels::Message::Media(m)
}

pub(in crate::panels::desk) fn page(model: &Model<'_>) -> (String, Option<View>, View) {
    let cx = &model.cx;
    let s = cx.scheme;
    let st = &model.player;
    let mut body = ui::stack(Space::None).w_full();
    let mut aside = None;
    if let Some(p) = media::current(st, cx.media) {
        aside = (!p.identity.is_empty())
            .then(|| ui::text_cut(s, p.identity.clone(), Role::Caption, Ink::Secondary));
        if cx.media.players.len() > 1 {
            body = body.child(players(s, cx, p).key("players"));
        }
        body = body.child(song(s, cx, st, p).key("song"));
        if let Some(l) = lyrics(s, st, p) {
            body = body.child(k::rule(s)).child(l.key("lyrics"));
        }
    }
    let mut clocks = clocks(model, s, true);
    // A focus session started from here too (as the section's row).
    if model.clocks.focus.is_none() {
        clocks.push(super::sections::focus_start(s));
    }
    if !clocks.is_empty() {
        if media::current(st, cx.media).is_some() {
            body = body.child(k::rule(s));
        }
        body = body.child(
            ui::stack(Space::None)
                .w_full()
                .children(clocks)
                .key("clocks"),
        );
    }
    (DeskPage::Now.name().to_string(), aside, body)
}

/// One chip per player, named by its app, unless two come from the same app: then by what
/// they play. The one shown is chosen (a neutral well, never the accent).
fn players(s: Scheme, cx: &Cx<'_>, p: &Player) -> View {
    let same_app = |q: &Player| {
        cx.media
            .players
            .iter()
            .filter(|o| o.identity == q.identity)
            .count()
            > 1
    };
    ui::row(Space::Tight)
        .w_full()
        .tall(Height::Row)
        .inset(Space::Inset, Space::None)
        .center_cross()
        .children(cx.media.players.iter().map(|q| {
            let name = if q.identity.is_empty() || same_app(q) {
                &q.title
            } else {
                &q.identity
            };
            k::chip(
                s,
                &crate::ui::fit(name, Role::Body.size(), INNER / 3.0),
                None,
                q.bus == p.bus,
            )
            .key(q.bus.clone())
            .on_press(send(msg(media::Message::Select(q.bus.clone()))))
        }))
}

/// The cover, `COVER` across: the artwork, else the music glyph on a quiet square (an empty
/// one read as a picture that failed to load).
fn cover(s: Scheme, p: &Player) -> View {
    let r = crate::ui::Shape::Sized(Height::Row).radius();
    crate::ui::cover(s, media::art_pixmap(p, COVER, r), COVER, r)
}

/// The cover and the words beside it, the song's place, the transport and the lyrics' switch.
fn song(s: Scheme, cx: &Cx<'_>, st: &media::State, p: &Player) -> View {
    let bus = p.bus.clone();
    let mut words = ui::stack(Space::Tight).grow().children(
        crate::ui::two_lines(&p.title, Role::Title.size(), WORDS_W)
            .lines()
            .map(|l| ui::text(s, l.to_string(), Role::Title, Ink::Primary))
            .collect::<Vec<_>>(),
    );
    if !p.artist.is_empty() {
        words = words.child(ui::text_cut(
            s,
            p.artist.clone(),
            Role::Body,
            Ink::Secondary,
        ));
    }
    if !p.album.is_empty() {
        words = words.child(ui::text_cut(
            s,
            p.album.clone(),
            Role::Caption,
            Ink::Tertiary,
        ));
    }
    let top = ui::row(Space::Inset)
        .w_full()
        .inset(Space::Inset, Space::Related)
        .center_cross()
        .child(cover(s, p))
        .child(words);
    let mut out = ui::stack(Space::None).w_full().child(top);
    if p.length > 0 && !cx.length_unreliable.contains(&p.bus) {
        let pos = media::position(st, p).min(p.length);
        let b2 = bus.clone();
        let place = k::level_line(s, pos as f32 / p.length as f32, PLACE_W, s.ink, false)
            .on_drag(move |o: &mut k::Outbox, f| {
                o.messages.push(msg(media::Message::Seek(b2.clone(), f)));
            })
            .on_drag_end({
                let b = bus.clone();
                move |o: &mut k::Outbox| o.messages.push(msg(media::Message::SeekDone(b.clone())))
            });
        out = out.child(
            line(Height::Control)
                .key("place")
                .child(place)
                .child(end_slot(TIMES_W, times(s, pos, p.length))),
        );
    }
    let playing = media::playing(st, p);
    let lyrics_on = media::lyrics_on();
    let has_lyrics = media::lyrics_room(st, p);
    let mut transport = line(Height::Row)
        .key("transport-line")
        .child(super::sections::transport(s, p, playing))
        .child(ui::row(Space::None).grow());
    // The lyrics' switch: while they are off (to turn them on) or when this song has some
    // (as Apple Music's lyrics button).
    if !lyrics_on || has_lyrics {
        transport = transport.child(
            k::chip(s, "Lyrics", None, lyrics_on)
                .key("lyrics-switch")
                .on_press(send(msg(media::Message::ShowLyrics(!lyrics_on)))),
        );
    }
    out.child(transport)
}

/// The synced lyrics (Apple Music's and Spotify's): the line being sung, bright, on up to two
/// lines, and the next one, faint; when a line ends the next takes its place (each row keyed by
/// its line). Their room is kept, empty, while they come or the song's place is read
/// (`media::lyrics_room`), so nothing under them moves.
fn lyrics(s: Scheme, st: &media::State, p: &Player) -> Option<View> {
    if !media::lyrics_room(st, p) {
        return None;
    }
    let empty = |key: &str, h: Height| ui::stack(Space::None).key(key).w_full().tall(h);
    let Some(lines) = media::lyrics(st, p) else {
        return Some(
            ui::stack(Space::Tight)
                .w_full()
                .inset(Space::None, Space::Related)
                .child(empty("before", Height::Row))
                .child(empty("next", Height::Small)),
        );
    };
    let ms = (media::position(st, p) / 1000).max(0) as u64;
    let now = crate::services::lyrics::at(lines, ms);
    let size = Role::BodyStrong.size();
    let row_of = |i: usize, current: bool| {
        // A pause in the song shows as a quiet dot, not an empty row; after the last, nothing.
        let words = lines.get(i).map_or(
            "",
            |(_, w)| {
                if w.is_empty() { "\u{2022}" } else { w.as_str() }
            },
        );
        let shown: Vec<String> = if current {
            crate::ui::two_lines(words, size, LYRICS_W)
                .lines()
                .map(str::to_string)
                .collect()
        } else {
            vec![crate::ui::fit(words, size, LYRICS_W)]
        };
        ui::stack(Space::None)
            .key(format!("line-{i}"))
            .w_full()
            .tall(if current { Height::Row } else { Height::Small })
            .inset(Space::Inset, Space::None)
            .children(shown.into_iter().map(|t| {
                ui::text(
                    s,
                    t,
                    Role::BodyStrong,
                    if current { Ink::Primary } else { Ink::Tertiary },
                )
            }))
    };
    let rows = match now {
        Some(i) => vec![row_of(i, true), row_of(i + 1, false)],
        // Before the first line, the first waits in the second row.
        None => vec![empty("before", Height::Row), row_of(0, false)],
    };
    Some(
        ui::stack(Space::Tight)
            .w_full()
            .inset(Space::None, Space::Related)
            .children(rows),
    )
}
