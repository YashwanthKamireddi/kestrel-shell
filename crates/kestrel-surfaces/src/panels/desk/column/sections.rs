//! The Desk's column after Quick (DESIGN-SYSTEM §13): the levels (the volume with its output
//! under it, the microphone, the brightness; no heading, as Windows 11 sets its sliders under
//! the tiles), Now (the player, a timer, the stopwatch, an alarm, a focus session), Agents
//! (`services::agents`, the one waiting first), Notifications (the newest groups, each the one
//! notification card), Today (the date and the weather) and the foot: the Power line ("82% ·
//! 3 h 10 min left", the mode as its door), Settings and Lock. Each named section is
//! `ui::section`, its page's door at its heading's end. A section with nothing to show is None:
//! hidden, never "nothing here". Capture and Wallpaper are not here (an action and a
//! preference: their homes are Command and Settings › Appearance, decision D3).

#![deny(clippy::disallowed_methods)]

use super::agents::call;
use super::*;
use crate::clocks::{Ask, Which};
use crate::panels::Message as Msg;
use crate::panels::desk::clock_icon;
use crate::panels::{media, notifications as notes};
use crate::services::agents::Status;
use crate::theme::{Height, Ink, Mark, Role, Space};
use crate::ui::control::Kind;
use crate::ui::core::{Lit, View, send};
use crate::ui::{Kit, Shape, Well, fmt};
use std::time::Duration;

/// How many groups of notifications the section shows (the whole list is its page).
pub(super) const NOTES_SHOWN: usize = 2;
/// A row's sides inside the column (`Inset`, DESIGN-SYSTEM §2.1), as in Settings' tables.
pub const SIDE: f32 = Space::Inset.px();
/// A level's figure ("100%") and the room it keeps, so the track never moves as it changes.
pub const VALUE_W: f32 = 40.0;
/// A page's door at a row's end: a body chevron and `Tight` round it.
const DOOR_W: f32 = 24.0;
/// A level's track: the row less its sides, the mark, the figure, the door and the gaps.
pub const LEVEL_W: f32 =
    INNER - 2.0 * SIDE - Height::Control.px() - VALUE_W - DOOR_W - 3.0 * Space::Inset.px();
/// A progress line's times ("1:02:33 / 1:05:00" in a caption's figures).
const TIMES_W: f32 = 96.0;
/// A progress line's track: under the words, the times' room at its end.
const PROGRESS_W: f32 =
    INNER - 2.0 * SIDE - Height::Control.px() - TIMES_W - 2.0 * Space::Inset.px();

fn panel(m: crate::panels::Message) -> Msg {
    m
}

/// A row of the Desk's column, `h` tall (`ui::Column::line`: its content at the column's
/// edge, its words after its mark at the lead).
pub fn line(h: Height) -> View {
    ui::Column::DESK.line(h)
}

/// A row's title over its line, both cut to the room they get.
pub fn words(s: Scheme, title: impl Into<String>, sub: impl Into<String>, sub_ink: Ink) -> View {
    ui::stack(Space::None)
        .grow()
        .child(ui::text_cut(s, title, Role::Body, Ink::Primary))
        .child(ui::text_cut(s, sub, Role::Caption, sub_ink))
}

/// A square box `h` across, its content centred (a button's, a cover's).
#[expect(
    clippy::disallowed_methods,
    reason = "a square button or picture is its height across"
)]
pub fn square(h: Height) -> View {
    kestrel_ui::el().size(h.px(), h.px()).center()
}

/// The room a row's mark takes, left empty: what sits under a row's words starts at their x.
pub fn lead_slot() -> View {
    ui::Column::DESK.slot(None)
}

/// A glyph in a row's mark's place (`lead_slot`), so the words after it start where every
/// row's words do.
pub fn lead_glyph(s: Scheme, i: Icon, ink: Ink) -> View {
    ui::Column::DESK.slot(Some(ui::icon(s, i, Role::Body, ink)))
}

/// `e` in a slot `w` wide, at its end: a figure whose width changes keeps what is beside it
/// still.
#[expect(
    clippy::disallowed_methods,
    reason = "a figure's slot is as wide as its widest value"
)]
pub fn end_slot(w: f32, e: View) -> View {
    ui::row(Space::None).w(w).end().center_cross().child(e)
}

/// One of a set (an output, a microphone, a length, a power mode, a VPN mode): its glyph in
/// the mark's place, its name (over its line), chosen as a neutral fill with a check (never the
/// accent, DESIGN.md principle 2); without a press, drawn disabled. The one chosen row of the
/// Desk's pages: Sound, Do not disturb and Caffeine, the Power page and the VPNs each wrote it
/// (CONSISTENCY-2026-12-16 C1).
pub fn choice(
    s: Scheme,
    i: Icon,
    name: String,
    note: Option<String>,
    on: bool,
    m: Option<Msg>,
) -> View {
    let key = name.clone();
    let ink = match (&m, on) {
        (None, _) => Ink::Disabled,
        (_, true) => Ink::Primary,
        _ => Ink::Secondary,
    };
    let row = line(if note.is_some() {
        Height::Row2
    } else {
        Height::Row
    })
    .child(lead_glyph(s, i, ink));
    let row = match note {
        Some(n) => row.child(words(s, name, n, Ink::Secondary)),
        None => row.child(ui::row(Space::None).grow().child(ui::text_cut(
            s,
            name,
            Role::Body,
            Ink::Primary,
        ))),
    }
    .children(on.then(|| ui::icon(s, Icon::Check, Role::Body, Ink::Primary)));
    let row = k::hairline(s, row, if on { Lit::Chosen } else { Lit::Rest });
    match m {
        Some(m) => row.key(key).on_press(send(m)),
        None => row.key(key),
    }
}

/// A quiet square button with one glyph (`Control` across): a transport's, a timer's; None:
/// drawn disabled, pressing nothing. The kit's (`ui::glyph_button`): the Desk, Settings and the
/// kit drew it three ways (C1).
pub fn button(s: Scheme, i: Icon, press: Option<Msg>) -> View {
    ui::glyph_button(s, i, Height::Control, press)
}

/// The page's door at a row's end: its chevron, opening the page in the column's place.
pub fn door(s: Scheme, page: DeskPage) -> View {
    k::kind(
        ui::row(Space::None)
            .tall(Height::Control)
            .inset(Space::Tight, Space::None)
            .center()
            .shaped(Shape::Sized(Height::Control))
            .child(ui::icon(s, Icon::ChevronRight, Role::Body, Ink::Tertiary)),
        s,
        Kind::Ghost,
    )
    .key("door")
    .on_press(send(wrap(Message::Page(page))))
}

/// What stands at a section's heading's end: its words (a count, a source) and the door to
/// its page, one button: the heading's end is the page's door.
pub fn page_link(s: Scheme, aside: Option<String>, page: DeskPage) -> View {
    k::kind(
        ui::row(Space::Tight)
            .tall(Height::Small)
            .inset(Space::Tight, Space::None)
            .center_cross()
            .shaped(Shape::Sized(Height::Small))
            .children(aside.map(|a| ui::text(s, a, Role::Caption, Ink::Secondary)))
            .child(ui::icon(
                s,
                Icon::ChevronRight,
                Role::Caption,
                Ink::Tertiary,
            )),
        s,
        Kind::Ghost,
    )
    .key("page")
    .on_press(send(wrap(Message::Page(page))))
}

/// A named section with its page's door (`page_link`), keyed by `key`; None with no rows.
pub(super) fn named(
    s: Scheme,
    key: &str,
    name: &str,
    aside: Option<String>,
    page: DeskPage,
    rows: Vec<View>,
) -> Option<View> {
    ui::section(s, name, Some(page_link(s, aside, page)), rows).map(|v| v.key(key.to_string()))
}

/// A level dragged: the message for how far along it is (0 to 1).
type Seek = std::rc::Rc<dyn Fn(f32) -> Msg>;

/// A progress line under a row's words: its track (`fill` to `share`, dragged when `seek` is
/// given) and what it says at its end (its times, when it ends).
pub(super) fn progress(
    s: Scheme,
    share: f32,
    fill: crate::theme::Color,
    end: View,
    seek: Option<(Seek, Msg)>,
) -> View {
    let mut track = k::level_line(s, share, PROGRESS_W, fill, false);
    // Dragged: `to` while it moves, `done` once let go (the song's place: shown as it moves,
    // the player told once, `media::Message::SeekDone`).
    if let Some((to, done)) = seek {
        track = track
            .on_drag(move |o: &mut k::Outbox, f| o.messages.push(to(f)))
            .on_drag_end(move |o: &mut k::Outbox| o.messages.push(done.clone()));
    }
    line(Height::Small)
        .child(lead_slot())
        .child(track)
        .child(end_slot(TIMES_W, end))
}

/// A playing song's place: where it is and how long it is, in a caption's figures.
pub(super) fn times(s: Scheme, at_us: i64, length_us: i64) -> View {
    let t = |us: i64| fmt::running(Duration::from_micros(us.max(0) as u64));
    ui::row(Space::Tight)
        .center_cross()
        .child(ui::figures(s, &t(at_us), Role::Caption, Ink::Secondary))
        .child(ui::text(s, "/", Role::Caption, Ink::Tertiary))
        .child(ui::figures(s, &t(length_us), Role::Caption, Ink::Tertiary))
}

/// A wall-clock time (ms since 1970) as the user's clock reads it.
pub(super) fn at(ms: u64, format: crate::ui::fmt::ClockFormat) -> String {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_millis_opt(ms as i64)
        .single()
        .map(|t| fmt::time(&t, format).as_str().to_string())
        .unwrap_or_default()
}

// --- The levels ---------------------------------------------------------------------------

/// A level's mark: pressed, it mutes (a tonal square, as a button); else the quiet well.
pub fn level_mark(s: Scheme, i: Icon, press: Option<Msg>) -> View {
    match press {
        Some(m) => k::kind(
            square(Height::Control)
                .shaped(Shape::Sized(Height::Control))
                .child(ui::icon(s, i, Role::Body, Ink::Secondary)),
            s,
            Kind::Tonal,
        )
        .key("mark")
        .on_press(send(m)),
        None => ui::mark(s, i, Well::Medium, Mark::Off),
    }
}

/// A level's row: its mark, the hairline level (dragged, stepped by the keys) with its source
/// under it when it has one (the output a volume plays on), its percent, and its page's door
/// (or the door's room). With a source it is two lines tall.
#[allow(clippy::too_many_arguments)]
pub fn level_row(
    s: Scheme,
    key: &str,
    mark: View,
    value: f32,
    top: f32,
    set: fn(f32) -> Message,
    source: Option<String>,
    page: Option<DeskPage>,
) -> View {
    let v = value.clamp(0.0, top);
    // Past 100 % (a boost) the fill says so in the bad colour, as the Sound page's.
    let fill = if v > 1.0 {
        Mark::Bad.color(s)
    } else {
        Mark::On.color(s)
    };
    let level = k::slider(s, v, top, LEVEL_W, fill, move |x| wrap(set(x)), None).key("level");
    let (h, middle) = match source {
        Some(name) => (
            Height::Row2,
            ui::stack(Space::None).child(level).child(ui::text_cut(
                s,
                name,
                Role::Caption,
                Ink::Secondary,
            )),
        ),
        None => (Height::Row, level),
    };
    let end = match page {
        Some(p) => door(s, p),
        None => end_slot(DOOR_W, kestrel_ui::el()),
    };
    line(h)
        .key(key.to_string())
        .child(mark)
        .child(middle)
        .child(end_slot(
            VALUE_W,
            ui::figures(s, &fmt::level(v), Role::Body, Ink::Primary),
        ))
        .child(end)
}

/// The levels, with no heading (each is its own name): the output's volume (its mark mutes,
/// its output's name under it, the door to the Sound page), the microphone (the control most
/// used in a call, CRITIQUE A14) and the screen's brightness (the backlight, the monitor's own
/// over DDC/CI, or the dimming).
pub(super) fn levels(model: &Model<'_>) -> View {
    let cx = &model.cx;
    let s = cx.scheme;
    let mut rows = Vec::new();
    if let Some(d) = cx.audio.sink() {
        let top = cx.boost_top();
        let r = level_row(
            s,
            "volume",
            level_mark(s, level_icon(Some(d)), Some(wrap(Message::SinkMute))),
            if d.muted { 0.0 } else { d.volume.min(top) },
            top,
            Message::SinkVolume,
            Some(device_name(&d.description).to_string()),
            Some(DeskPage::Sound),
        );
        let muted = d.muted;
        rows.push(super::with_menu(model.desk, s, "volume", r, || {
            vec![
                super::Act::new(
                    if muted { Icon::Volume2 } else { Icon::VolumeX },
                    if muted { "Unmute" } else { "Mute" },
                    wrap(Message::SinkMute),
                ),
                super::Act::page(DeskPage::Sound),
            ]
        }));
    }
    if let Some(m) = cx.audio.source() {
        let r = level_row(
            s,
            "microphone",
            level_mark(
                s,
                if m.muted { Icon::MicOff } else { Icon::Mic },
                Some(wrap(Message::SourceMute)),
            ),
            if m.muted { 0.0 } else { m.volume.min(1.0) },
            1.0,
            Message::SourceVolume,
            None,
            Some(DeskPage::Sound),
        );
        let muted = m.muted;
        rows.push(super::with_menu(model.desk, s, "microphone", r, || {
            vec![
                super::Act::new(
                    if muted { Icon::Mic } else { Icon::MicOff },
                    if muted {
                        "Unmute the microphone"
                    } else {
                        "Mute the microphone"
                    },
                    wrap(Message::SourceMute),
                ),
                super::Act::page(DeskPage::Sound),
            ]
        }));
    }
    let (level, set): (f32, fn(f32) -> Message) = match cx.light {
        Light::Backlight(v) => (v, Message::Brightness),
        Light::Monitor(v) => (v, Message::DdcBrightness),
        Light::Dim(v) => (v, Message::Dim),
    };
    rows.push(level_row(
        s,
        "brightness",
        level_mark(s, Icon::Sun, None),
        level,
        1.0,
        set,
        None,
        None,
    ));
    ui::stack(Space::None)
        .w_full()
        .inset(Space::None, Space::Tight)
        .key("levels")
        .children(rows)
}

// --- Now ----------------------------------------------------------------------------------

/// What plays (the player: cover, title, artist, transport, its place in the song), then,
/// under a rule, the timer, the stopwatch, the next alarm and a focus session, each one row;
/// and, while no focus session runs, the row that starts one (P10: Desk › Now). So Now always
/// shows. The rule keeps the clocks from reading as part of the player (a report
/// 2026-12-15: Focus sat inside the player's block).
pub(super) fn now(model: &Model<'_>) -> Option<View> {
    let cx = &model.cx;
    let s = cx.scheme;
    let mut rows = Vec::new();
    let mut aside = None;
    if let Some(p) = media::current(model.player, cx.media) {
        aside = (!p.identity.is_empty()).then(|| p.identity.clone());
        rows.extend(player(model, model.player, p));
    }
    let mut clocks = clocks(model, s, false);
    if model.clocks.focus.is_none() {
        clocks.push(focus_start(s));
    }
    if !rows.is_empty() {
        rows.push(k::rule(s));
    }
    rows.extend(clocks);
    named(s, "now", DeskPage::Now.name(), aside, DeskPage::Now, rows)
}

/// Whether Now has nothing but the focus session's start to show: no player, no clock.
pub(super) fn now_is_bare(model: &Model<'_>) -> bool {
    let cx = &model.cx;
    let c = &model.clocks;
    media::current(model.player, cx.media).is_none()
        && c.timer.is_none()
        && c.stopwatch.is_none()
        && c.alarms.is_empty()
        && c.focus.is_none()
}

/// A text field in a row, `w` wide, its words a body's (`Height::Small`, a tonal box).
#[expect(
    clippy::disallowed_methods,
    reason = "a field in a row is as wide as the longest typical entry"
)]
pub fn field(s: Scheme, w: f32, f: View) -> View {
    ui::row(Space::None)
        .w(w)
        .tall(Height::Small)
        .inset(Space::Related, Space::None)
        .center_cross()
        .shaped(Shape::Sized(Height::Small))
        .fill(rgba(s.ink.scale_alpha(tok::TONAL)))
        .border(tok::HAIR, rgba(s.ink.scale_alpha(tok::OUTLINE)))
        .child(f.grow())
}

/// A text field's look: ink, a faint placeholder, the selection a veil of the accent.
pub fn field_look(s: Scheme) -> kestrel_ui::FieldLook {
    kestrel_ui::FieldLook {
        text: rgba(Ink::Primary.color(s)),
        placeholder: rgba(Ink::Tertiary.color(s)),
        caret: rgba(Ink::Primary.color(s)),
        selection: rgba(s.accent.scale_alpha(tok::SELECTION)),
    }
}

/// The row that starts a focus session: its mark, its name, and its lengths (25, 50 and 90
/// minutes) as the kit's segmented choice, none chosen, each press starting one (another
/// length is typed in Command: "focus 40m"). Boxed chips each with its own outline read as
/// three loose buttons out of scale with the row (a report 2026-12-15).
pub(super) fn focus_start(s: Scheme) -> View {
    let lengths = [25, 50, 90]
        .into_iter()
        .map(|m: u64| {
            (
                ui::Seg::Words(fmt::span(Duration::from_secs(m * 60)).as_str().to_string()),
                false,
                Msg::Clock(Ask::Focus(m * 60_000)),
            )
        })
        .collect();
    line(Height::Row)
        .key("focus-start")
        .child(ui::mark(
            s,
            clock_icon(Which::Focus),
            Well::Medium,
            Mark::Off,
        ))
        .child(
            ui::row(Space::None)
                .grow()
                .child(ui::text(s, "Focus", Role::Body, Ink::Primary)),
        )
        .child(ui::segments(s, Height::Small, lengths).key("focus-lengths"))
}

/// A cover `h` across: the player's artwork, else the music glyph on a quiet well.
pub fn cover(s: Scheme, p: &crate::services::mpris::Player, h: Height) -> View {
    let r = Shape::Sized(h).radius();
    ui::cover(s, media::art_pixmap(p, h.px(), r), h.px(), r)
}

/// The transport: previous, play or pause, next, one control each and all alike (a call
/// 2026-12-15: a boxed pause beside two small dim glyphs read as three different things): the
/// same quiet square a `Control` across, its glyph a title's size in ink, touching; one a
/// player cannot do drawn disabled.
pub fn transport(s: Scheme, p: &crate::services::mpris::Player, playing: bool) -> View {
    let bus = p.bus.clone();
    transport_of(s, p, playing, move |t| {
        panel(crate::panels::Message::Media(match t {
            Transport::Previous => media::Message::Previous(bus.clone()),
            Transport::PlayPause => media::Message::PlayPause(bus.clone()),
            Transport::Next => media::Message::Next(bus.clone()),
        }))
    })
}

/// A transport's buttons.
#[derive(Clone, Copy, Debug)]
pub enum Transport {
    Previous,
    PlayPause,
    Next,
}

/// The transport (previous, play or pause, next), each pressed as `press` says: the Desk's
/// player sends the panel's media messages, the lock its `media` commands. One look for both:
/// the lock drew its own, its glyphs a size smaller (CONSISTENCY-2026-12-16 A11).
pub fn transport_of(
    s: Scheme,
    p: &crate::services::mpris::Player,
    playing: bool,
    press: impl Fn(Transport) -> Msg,
) -> View {
    let one = |i: Icon, press: Option<Msg>| {
        let b = square(Height::Control).shaped(Shape::Sized(Height::Control));
        match press {
            Some(m) => k::kind(
                b.child(ui::icon(s, i, Role::Title, Ink::Primary)),
                s,
                Kind::Ghost,
            )
            .on_press(send(m)),
            None => b.child(ui::icon(s, i, Role::Title, Ink::Disabled)),
        }
    };
    ui::row(Space::None)
        .key("transport")
        .center_cross()
        .child(
            one(
                Icon::SkipBack,
                p.can_prev.then(|| press(Transport::Previous)),
            )
            .key("previous"),
        )
        .child(
            one(
                if playing { Icon::Pause } else { Icon::Play },
                Some(press(Transport::PlayPause)),
            )
            .key("play"),
        )
        .child(
            one(
                Icon::SkipForward,
                p.can_next.then(|| press(Transport::Next)),
            )
            .key("next"),
        )
}

fn player(model: &Model<'_>, st: &media::State, p: &crate::services::mpris::Player) -> Vec<View> {
    let cx = &model.cx;
    let s = cx.scheme;
    let msg = |m: media::Message| panel(crate::panels::Message::Media(m));
    let bus = p.bus.clone();
    let by: Vec<&str> = [p.artist.as_str(), p.album.as_str()]
        .into_iter()
        .filter(|t| !t.is_empty())
        .collect();
    let playing = media::playing(st, p);
    let top = line(Height::Row2)
        .key("player")
        .child(cover(s, p, Height::Control))
        .child(words(s, p.title.clone(), by.join(" · "), Ink::Secondary))
        .child(transport(s, p, playing));
    // The row opens the Now page; its menu has the transport with its keys.
    let top = k::hairline(s, top, Lit::Rest).on_press(send(wrap(Message::Page(DeskPage::Now))));
    let (b2, can_prev, can_next) = (bus.clone(), p.can_prev, p.can_next);
    let top = super::with_menu(model.desk, s, "player", top, move || {
        let mut v = vec![
            super::Act::new(
                if playing { Icon::Pause } else { Icon::Play },
                if playing { "Pause" } else { "Play" },
                msg(media::Message::PlayPause(b2.clone())),
            )
            .keys(&["Space"]),
        ];
        if can_next {
            v.push(super::Act::new(
                Icon::SkipForward,
                "Next",
                msg(media::Message::Next(b2.clone())),
            ));
        }
        if can_prev {
            v.push(super::Act::new(
                Icon::SkipBack,
                "Previous",
                msg(media::Message::Previous(b2.clone())),
            ));
        }
        v.push(super::Act::page(DeskPage::Now));
        v
    });
    let mut out = vec![top];
    if p.length > 0 && !cx.length_unreliable.contains(&p.bus) {
        let pos = media::position(st, p).min(p.length);
        let done = msg(media::Message::SeekDone(bus.clone()));
        let seek: Seek = std::rc::Rc::new(move |f| msg(media::Message::Seek(bus.clone(), f)));
        out.push(
            progress(
                s,
                pos as f32 / p.length as f32,
                s.ink,
                times(s, pos, p.length),
                Some((seek, done)),
            )
            .key("player-progress"),
        );
    }
    out
}

/// A clock's row: its mark (on while it runs), its name over its time (the section's subject
/// reading, `TitleL`), and its buttons.
fn clock_row(s: Scheme, i: Icon, name: &str, time: &crate::ui::Figure, running: bool) -> View {
    line(Height::Row2)
        .child(ui::mark(s, i, Well::Medium, Mark::on(running)))
        .child(
            ui::stack(Space::None)
                .grow()
                .child(ui::text(s, name, Role::Label, Ink::Secondary))
                .child(ui::figures(
                    s,
                    time,
                    Role::TitleL,
                    if running {
                        Ink::Primary
                    } else {
                        Ink::Secondary
                    },
                )),
        )
}

/// What is left of a countdown, whole seconds rounded up (0:00 only at its end).
fn left(ms: u64) -> crate::ui::Figure {
    fmt::running(crate::clocks::left_shown(ms))
}

/// A focus session, the timer, the stopwatch and the next alarm (`all`: every alarm, and the
/// stopwatch's laps), each a reading with its buttons in one order: Pause (or Resume), Lap,
/// End (DESIGN-SYSTEM §10 #11).
pub(super) fn clocks(model: &Model<'_>, s: Scheme, all: bool) -> Vec<View> {
    let c = &model.clocks;
    let now = crate::clocks::now_ms();
    let format = model.cx.config.clock.format;
    let clock = |ask: Ask| Some(Msg::Clock(ask));
    let pause = |w: Which, running: bool| {
        if running {
            button(s, Icon::Pause, clock(Ask::Pause(w))).key("pause")
        } else {
            button(s, Icon::Play, clock(Ask::Resume(w))).key("resume")
        }
    };
    let end = |ask: Ask| button(s, Icon::Square, clock(ask)).key("end");
    let said = |words: String| ui::text_cut(s, words, Role::Caption, Ink::Secondary);
    let mut out = Vec::new();
    // A focus session (`kestrel focus 50m`, P10): its countdown, what it holds, and its end.
    if let Some(f) = &c.focus {
        let running = f.paused.is_none();
        let name = if running {
            "Focus · notifications held"
        } else {
            "Focus · a break"
        };
        out.push(
            clock_row(
                s,
                clock_icon(Which::Focus),
                name,
                &left(f.left(now)),
                running,
            )
            .key("focus")
            .child(pause(Which::Focus, running))
            .child(end(Ask::Cancel(Which::Focus))),
        );
        let done = 1.0 - f.left(now) as f32 / f.total.max(1) as f32;
        let when = if running {
            format!("Until {}", at(f.end, format))
        } else {
            "Paused".to_string()
        };
        out.push(progress(s, done, Mark::On.color(s), said(when), None).key("focus-progress"));
    }
    if let Some(t) = &c.timer {
        let running = t.paused.is_none();
        out.push(
            clock_row(
                s,
                clock_icon(Which::Timer),
                "Timer",
                &left(t.left(now)),
                running,
            )
            .key("timer")
            .child(pause(Which::Timer, running))
            .child(end(Ask::Cancel(Which::Timer))),
        );
        let done = 1.0 - t.left(now) as f32 / t.total.max(1) as f32;
        let when = if running {
            format!("Ends {}", at(t.end, format))
        } else {
            "Paused".to_string()
        };
        out.push(progress(s, done, Mark::On.color(s), said(when), None).key("timer-progress"));
    }
    if let Some(w) = &c.stopwatch {
        let running = w.paused.is_none();
        let mut r = clock_row(
            s,
            clock_icon(Which::Stopwatch),
            "Stopwatch",
            &fmt::running(Duration::from_millis(w.elapsed(now))),
            running,
        )
        .key("stopwatch")
        .child(pause(Which::Stopwatch, running));
        if running {
            r = r.child(button(s, Icon::Flag, clock(Ask::Lap)).key("lap"));
        }
        out.push(r.child(end(Ask::Cancel(Which::Stopwatch))));
        // Its laps, the latest first, each with its split (the page only).
        if all {
            let mut before = 0;
            let splits: Vec<(usize, u64, u64)> = w
                .laps
                .iter()
                .enumerate()
                .map(|(i, at)| {
                    let split = at.saturating_sub(before);
                    before = *at;
                    (i + 1, *at, split)
                })
                .collect();
            for (n, at, split) in splits.into_iter().rev() {
                out.push(
                    line(Height::Control)
                        .key(format!("lap-{n}"))
                        .child(lead_slot())
                        .child(ui::row(Space::None).grow().child(ui::text(
                            s,
                            format!("Lap {n}"),
                            Role::Body,
                            Ink::Secondary,
                        )))
                        .child(ui::figures(
                            s,
                            &fmt::running(Duration::from_millis(split)),
                            Role::Caption,
                            Ink::Tertiary,
                        ))
                        .child(ui::figures(
                            s,
                            &fmt::running(Duration::from_millis(at)),
                            Role::Body,
                            Ink::Primary,
                        )),
                );
            }
        }
    }
    // Every alarm on the page, each ended by its own button; the section shows the next and
    // how many follow.
    let shown: Vec<&crate::clocks::Alarm> = if all {
        c.alarms.iter().collect()
    } else {
        c.alarms.iter().take(1).collect()
    };
    for (i, a) in shown.into_iter().enumerate() {
        let time = at(a.at, format);
        let mut r = line(Height::Row2)
            .key(format!("alarm-{}", a.at))
            .child(ui::mark(
                s,
                clock_icon(Which::Alarm),
                Well::Medium,
                Mark::On,
            ))
            .child(
                ui::stack(Space::None)
                    .grow()
                    .child(ui::text(s, "Alarm", Role::Label, Ink::Secondary))
                    .child(ui::text(s, time, Role::TitleL, Ink::Primary)),
            );
        let more = c.alarms.len() - 1;
        if !all && i == 0 && more > 0 {
            r = r.child(ui::figures(
                s,
                &fmt::more(more),
                Role::Caption,
                Ink::Tertiary,
            ));
        }
        out.push(r.child(end(Ask::CancelAlarm(a.at))));
    }
    out
}

// --- Agents -------------------------------------------------------------------------------

/// The coding agents' sessions as the Agents page lists them, the one waiting longest first
/// (`agents::in_order`); a press goes to its session. Enter does what it does on any row: no
/// second meaning with the keyboard on nothing (WORLD-UX §3 rule 6; Super+Enter is the island's
/// attention item, `kestrel attention`).
pub(super) fn agents(model: &Model<'_>, most: usize) -> Option<View> {
    let cx = &model.cx;
    let s = cx.scheme;
    let now = std::time::SystemTime::now();
    let rows = super::agents::in_order(model.cx.agents)
        .into_iter()
        .take(most)
        .map(|a| {
            let doing = a.activity.as_ref().map(call);
            // Its mark and words' ink, as every place draws it (`modules::agents::look`).
            let (mark, sub_ink) = crate::modules::agents::look(a.status);
            let sub = match a.status {
                Status::Waiting if a.message.is_empty() => {
                    doing.unwrap_or_else(|| a.status.label().to_string())
                }
                Status::Waiting => a.message.clone(),
                Status::Working => match doing {
                    Some(d) => format!("Working · {d}"),
                    None => "Working".to_string(),
                },
                Status::Done if a.label() == a.project() => "Done".to_string(),
                Status::Done => format!("Done · {}", a.project()),
                Status::Failed if a.message.is_empty() => "Failed".to_string(),
                Status::Failed => format!("Failed · {}", a.message),
            };
            let glyph = Icon::Claude;
            let end = ui::figures(
                s,
                &super::agents::elapsed(now, a.since),
                Role::Caption,
                Ink::Tertiary,
            );
            let r = line(Height::Row2)
                .child(ui::mark(s, glyph, Well::Medium, mark))
                .child(words(s, a.label(), sub, sub_ink))
                .child(end);
            let key = format!("agent-{}", a.id);
            let row = k::hairline(s, r, Lit::Rest)
                .key(key.clone())
                .on_press(send(Msg::FocusAgent(a.id.clone())));
            super::with_menu(model.desk, s, &key, row, || agent_acts(model, a))
        });
    let rows: Vec<View> = way_back(model, s).into_iter().chain(rows).collect();
    let n = model.cx.agents.len();
    let aside = (n > 0).then(|| format!("{n} session{}", if n == 1 { "" } else { "s" }));
    named(
        s,
        "agents",
        DeskPage::Agents.name(),
        aside,
        DeskPage::Agents,
        rows,
    )
}

/// A session's actions: go to it (Enter), back to where the last jump came from, its page.
pub(super) fn agent_acts(
    model: &Model<'_>,
    a: &crate::services::agents::Session,
) -> Vec<super::Act> {
    let mut v = vec![
        super::Act::new(
            Icon::ArrowOutward,
            "Go to the session",
            Msg::FocusAgent(a.id.clone()),
        )
        .keys(&["\u{21b5}"]),
    ];
    if let Some(w) = model.way_back {
        v.push(super::Act::new(
            Icon::ArrowLeft,
            format!(
                "Back to {}",
                crate::services::apps::name_for_class(&w.class)
            ),
            Msg::Run(crate::api::Command::Back),
        ));
    }
    v.push(super::Act::new(
        Icon::List,
        "Every session",
        wrap(Message::Page(DeskPage::Agents)),
    ));
    // How each state is told (COMMUNITY §6.1): a press goes to the next of banner, island,
    // silent.
    use crate::config::Tell;
    let c = &model.cx.config.agents;
    for (kind, said, now) in [
        ("waiting", "When one waits", c.waiting),
        ("failed", "When one fails", c.failed),
        ("done", "When one is done", c.done),
    ] {
        let at = Tell::ALL.iter().position(|t| *t == now).unwrap_or(0);
        let next = Tell::ALL[(at + 1) % Tell::ALL.len()];
        v.push(super::Act::new(
            match now {
                Tell::Banner => Icon::Bell,
                Tell::Island => Icon::CircleDot,
                Tell::Silent => Icon::BellOff,
            },
            format!("{said}: {}", now.word()),
            wrap(Message::Tell(kind, next)),
        ));
    }
    v
}

/// After a jump to a session (from here, a notification or `agent next`), while its window is
/// in front: the way back to the window it left, named.
pub(super) fn way_back(model: &Model<'_>, s: Scheme) -> Option<View> {
    let w = model.way_back?;
    let name = if w.title.is_empty() {
        crate::services::apps::name_for_class(&w.class)
    } else {
        w.title.clone()
    };
    let r = line(Height::Control)
        .child(lead_glyph(s, Icon::ArrowLeft, Ink::Secondary))
        .child(ui::row(Space::None).grow().child(ui::text_cut(
            s,
            format!("Back to {name}"),
            Role::Body,
            Ink::Primary,
        )));
    Some(
        k::hairline(s, r, Lit::Rest)
            .key("agent-back")
            .on_press(send(Msg::Run(crate::api::Command::Back))),
    )
}

// --- Notifications ------------------------------------------------------------------------

/// A row of the column that leads somewhere (All notifications, Restore): its glyph in the
/// mark's place, its words, and what stands at its end.
fn link_row(s: Scheme, i: Icon, words: String, end: View) -> View {
    line(Height::Control)
        .child(lead_glyph(s, i, Ink::Secondary))
        .child(
            ui::row(Space::None)
                .grow()
                .child(ui::text_cut(s, words, Role::Body, Ink::Primary)),
        )
        .child(end)
}

/// The newest few, one card per group as the list groups them (the one notification card,
/// `notifications::card`): a press does what the list's does, ✕, a swipe and Ctrl+D dismiss
/// it, Ctrl+K its menu; then the row to the page. None with none: the section hides (the
/// last dismissal's Restore is the page's, and Ctrl+Z's, not a row of the column).
pub(super) fn notifications(model: &Model<'_>, most: usize) -> Option<View> {
    let cx = &model.cx;
    let s = cx.scheme;
    // The newest first, whatever their kind (the page groups them by kind).
    let mut groups = notes::groups(cx.notifications, "", None);
    groups.sort_by_key(|g| std::cmp::Reverse(g[0].time));
    let rows: Vec<View> = groups
        .iter()
        .take(most.min(NOTES_SHOWN))
        .map(|g| {
            let n = g[0];
            let key = format!("note-{}", n.id);
            let card = notes::card(
                s,
                g,
                notes::Look {
                    more: model.notes.more(n.id),
                    ..notes::Look::default()
                },
            );
            // A group opens on the page.
            let card = if g.len() > 1 {
                let open = [
                    panel(crate::panels::Message::Notifications(notes::Message::Open(
                        notes::source(n),
                        true,
                    ))),
                    wrap(Message::Page(DeskPage::Notifications)),
                ];
                card.on_press(move |o: &mut k::Outbox| o.messages.extend(open.iter().cloned()))
            } else {
                card
            };
            super::with_menu(model.desk, s, &key, card.key(key.clone()), || {
                super::notes::acts(model, g)
            })
        })
        .collect();
    // Every notification is a press on the heading's door (its count beside it): an "All
    // notifications" row under the cards was that door twice.
    let aside = if cx.dnd {
        "Do not disturb".to_string()
    } else {
        notes::listed_count(cx.notifications).to_string()
    };
    named(
        s,
        "notifications",
        "Notifications",
        Some(aside),
        DeskPage::Notifications,
        rows,
    )
}

/// The last dismissal undone (Ctrl+Z), while there is one: its row, with its keys.
pub(super) fn restore(model: &Model<'_>, s: Scheme) -> Option<View> {
    let last = model.dismissal?;
    let what = match last {
        [one] => format!("Restore \u{201c}{}\u{201d}", notes::title_of(one)),
        many => format!("Restore {} notifications", many.len()),
    };
    Some(
        k::hairline(
            s,
            link_row(s, Icon::Undo, what, k::keycaps(s, &["Ctrl", "Z"])),
            Lit::Rest,
        )
        .key("notes-restore")
        .on_press(send(panel(crate::panels::Message::Notifications(
            notes::Message::Restore,
        )))),
    )
}

// --- Today --------------------------------------------------------------------------------

/// A labelled reading: its name (`Label`) over its value.
pub(super) fn reading(s: Scheme, name: &str, value: View) -> View {
    ui::stack(Space::None)
        .child(ui::text(s, name, Role::Label, Ink::Secondary))
        .child(value)
}

/// The day and the weather as labelled readings: the date; the sky and its temperature; the
/// day's high and low; the humidity. The week's number beside the heading. Each part is the
/// door to its own page, all of it pressable (no dead space): the date to Calendar (as the
/// heading's door is), the weather to Weather. With no city set there is no weather to read,
/// and the reading says so, pressed it opens Settings › Weather.
pub(super) fn today(model: &Model<'_>) -> Option<View> {
    let cx = &model.cx;
    use chrono::Datelike;
    let s = cx.scheme;
    let now = model.now;
    let units = cx.config.weather_units;
    let temp = |c: f32| ui::figures(s, &fmt::temperature(c, units), Role::Body, Ink::Primary);
    // One part of the line: its readings `Group` apart, pressed it does `press`.
    let part = |key: &'static str, readings: Vec<View>, press: Message| {
        k::kind(
            ui::row(Space::Group)
                .tall(Height::Row2)
                .inset(Space::Inset, Space::None)
                .center_cross()
                .shaped(Shape::On(Surface::Sheet))
                .children(readings),
            s,
            Kind::Ghost,
        )
        .key(key)
        .on_press(send(wrap(press)))
    };
    // The date in the shell's short form, as the island writes it ("Wed 16 Dec"), labelled as
    // the other readings are: "Wednesday" over "16 Dec" was a third form of the date
    // (CONSISTENCY-2026-12-16 A9).
    let date = reading(
        s,
        "Date",
        ui::text(s, fmt::date_short(&now), Role::Body, Ink::Primary),
    );
    let mut r = ui::row(Space::None).w_full().center_cross().child(part(
        "today-date",
        vec![date],
        Message::Page(DeskPage::Calendar),
    ));
    if let Some(w) = cx.weather {
        let sky = match w.describe() {
            "" => "Weather",
            d => d,
        };
        let readings = vec![
            reading(s, sky, temp(w.temp)),
            reading(
                s,
                "High · Low",
                ui::row(Space::Tight).child(temp(w.high)).child(ui::figures(
                    s,
                    &fmt::temperature(w.low, units),
                    Role::Body,
                    Ink::Secondary,
                )),
            ),
            reading(
                s,
                "Humidity",
                ui::figures(s, &fmt::percent(w.humidity), Role::Body, Ink::Primary),
            ),
        ];
        r = r.child(part("today-weather", readings, Message::Page(DeskPage::Weather)).grow());
    } else if cx.config.weather_city.is_none() && cx.config.weather_latitude.is_none() {
        // No place set: the weather has nothing to read, said as its value (CRITIQUE Part D),
        // in the Weather page's words: why, not what to do (no hint text).
        let set = reading(
            s,
            "Weather",
            ui::text(s, super::today::NO_PLACE, Role::Body, Ink::Primary),
        );
        let settings = Message::Open(crate::api::Command::Settings(Some(
            crate::panels::settings::Page::DateTime,
        )));
        r = r.child(part("set-city", vec![set], settings).grow());
    }
    let week = format!("Week {}", now.iso_week().week());
    named(s, "today", "Today", Some(week), DeskPage::Calendar, vec![r])
}

// --- The foot -----------------------------------------------------------------------------

/// The Power line, then Settings and Lock: the battery's charge and what it will do (bad when
/// low and draining, on its mark), and the power mode as the door to its page (a choice of three
/// is no switch, so it is not a tile: DESIGN-SYSTEM §10 #6). No heading. The last sleep on
/// battery is said after what the battery will do ("Lost 2% in 7 h asleep", `Slept`), and
/// Ctrl+K or a right click on the line lists what woke the machine meanwhile, where the kernel
/// says.
pub(super) fn foot(model: &Model<'_>) -> View {
    let cx = &model.cx;
    let s = cx.scheme;
    let p = &cx.power;
    let mut r = line(if p.has_battery {
        Height::Row2
    } else {
        Height::Row
    })
    .key("foot");
    if p.has_battery {
        let will = if p.full {
            "Full".to_string()
        } else if p.time_left > 0 {
            let span = fmt::span(Duration::from_secs(p.time_left as u64));
            if p.charging {
                format!("Full in {}", span.as_str())
            } else {
                format!("{} left", span.as_str())
            }
        } else if p.charging {
            "Charging".to_string()
        } else if p.held {
            "On hold".to_string()
        } else {
            String::new()
        };
        let detail = [
            will,
            p.slept
                .as_ref()
                .map(crate::modules::island::slept_words)
                .unwrap_or_default(),
        ]
        .into_iter()
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
        let low = crate::modules::battery::low(p);
        r = r
            .child(ui::mark(
                s,
                battery_icon(p),
                Well::Medium,
                if low { Mark::Bad } else { Mark::Off },
            ))
            .child(
                ui::stack(Space::None)
                    .grow()
                    .key("battery")
                    .child(ui::figures(
                        s,
                        &fmt::percent(p.percent),
                        Role::Body,
                        Ink::Primary,
                    ))
                    .children(
                        (!detail.is_empty())
                            .then(|| ui::text_cut(s, detail, Role::Caption, Ink::Secondary)),
                    ),
            );
    } else {
        r = r.child(ui::row(Space::None).grow());
    }
    if let Some(mode) = cx.power.profile {
        r = r.child(
            k::kind(
                ui::row(Space::Tight)
                    .tall(Height::Small)
                    .inset(Space::Related, Space::None)
                    .center_cross()
                    .shaped(Shape::Sized(Height::Small))
                    .child(ui::text(s, mode.label(), Role::Body, Ink::Primary))
                    .child(ui::icon(
                        s,
                        Icon::ChevronRight,
                        Role::Caption,
                        Ink::Tertiary,
                    )),
                s,
                Kind::Ghost,
            )
            .key("mode")
            .on_press(send(wrap(Message::Page(DeskPage::Battery)))),
        );
    }
    let r = r.child(
        ui::row(Space::Tight)
            .center_cross()
            .child(
                button(
                    s,
                    Icon::Settings,
                    Some(wrap(Message::Open(crate::api::Command::Settings(None)))),
                )
                .key("settings"),
            )
            .child(button(s, Icon::Lock, Some(wrap(Message::Lock))).key("lock")),
    );
    // What woke the machine in its last sleep, the most first: its menu, while there is any.
    let wakes = p
        .slept
        .as_ref()
        .and_then(|sl| sl.wakes.as_ref())
        .filter(|w| !w.is_empty());
    match wakes {
        Some(w) => super::with_menu(model.desk, s, "foot", r, || {
            w.iter()
                .map(|(name, n)| {
                    let times = if *n == 1 {
                        "1 wake-up".to_string()
                    } else {
                        format!("{n} wake-ups")
                    };
                    super::Act::new(
                        Icon::Zap,
                        format!("{name} · {times}"),
                        crate::panels::Message::Batch(Vec::new()),
                    )
                })
                .collect()
        }),
        None => r,
    }
}
