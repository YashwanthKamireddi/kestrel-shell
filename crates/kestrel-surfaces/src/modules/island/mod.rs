//! The island: the bar's centre capsule and its one level-3 slot (DESIGN-v2 §3). At rest it
//! shows the time, with what is live beside it (a recording, a timer, music, the
//! notifications' mark, the weather); what needs you comes first (`app::attention`), and what
//! the user's key just made (a flash: a screenshot, something copied) beside it; a pop-up (volume,
//! brightness, a device) takes it for a moment. A press
//! at rest opens each part's own home in the Desk: the time Calendar, the weather Weather,
//! the music Now, the bell Notifications (DESIGN-SYSTEM §10 #3, #4, #7, #14: the island is
//! their pointer, the Desk their home).
//!
//! On the design system (DESIGN-SYSTEM §1.8): the time `BodyStrong`, the bar's words and
//! readings `Body`, the sub-lines `Caption`; icons sized by the text they sit with; every
//! number a `ui::fmt` figure.

#![deny(clippy::disallowed_methods)]

pub mod card;
pub mod moment;

use std::time::Duration;

use super::Part;
use super::kit::*;
use crate::panels::desk::DeskPage;
use crate::theme::{Height, Ink, Machine, Mark, Role, Space};
use crate::ui::{self, Figure, Kit, Shape, fmt};

/// The island's pop-up over a fullscreen window (`App::pop_up_over_fullscreen`) on a strip `w`
/// wide and the bar's height: the island's own pop-up (`pop_up`, laid out in the focused
/// screen's island room, as the island under the window is) at the island's place, in its own
/// material (no band is under it there), as the floating island is. The shell asks for it only
/// while it shows there (`App::chrome_pop_up`).
#[expect(
    clippy::disallowed_methods,
    reason = "the strip is the bar's own height (tok::BAR), the pill's the bar's pills'"
)]
pub fn over_fullscreen_view(bar: &Model<'_>, w: f32) -> Option<View> {
    // A pop-up; else a timer or an alarm ringing, which a click dismisses (as in the island).
    let item = match (bar.osd, &bar.attention) {
        (Some(osd), _) => pop_up(bar, osd, true, bar.island_rest),
        (None, Some(a @ moment::Attention::Rang(..))) => needs_you(bar, bar.cx.scheme, a)
            .on_press(send(Message::Run(crate::api::Command::Attention))),
        _ => return None,
    };
    Some(
        row()
            .key("over-fullscreen")
            .size(w, tok::BAR)
            .center()
            .center_cross()
            .child(item),
    )
}

/// What leads a pop-up, whatever it shows: its mark on the small well, the Desk level row's
/// mark (`ui::mark`; one look for a level and words alike), or an app's own icon (an app
/// muted by its window, `kestrel volume mute-app`) in the well's box. The picture is drawn at
/// the size the sound lists prepared it (Settings' row), so nothing is decoded here.
#[expect(
    clippy::disallowed_methods,
    reason = "an app's icon is drawn at its own pixel size, as the sound lists prepared it"
)]
fn osd_lead(bar: &Model<'_>, osd: &moment::Osd) -> View {
    use moment::{Dictating, Shows};
    const PX: f32 = crate::panels::settings::AUDIO_APP_ICON;
    let s = bar.cx.scheme;
    let (icon, picture) = match &osd.shows {
        Shows::Volume => (desk::level_icon(bar.cx.audio.sink()), None),
        Shows::Mic => (moment::mic_words(bar.cx.audio).0, None),
        Shows::Level(icon, _) => (*icon, None),
        Shows::Words { icon, picture, .. } => (*icon, picture.as_ref()),
        Shows::Dictation(Dictating::Listening) => (Icon::Mic, None),
        Shows::Dictation(Dictating::Writing) => (Icon::Type, None),
    };
    // Listening is the microphone on: its mark in the accent ("on").
    let on = matches!(osd.shows, Shows::Dictation(Dictating::Listening));
    let well = ui::Well::Small;
    match picture.and_then(|p| crate::ui::sharp_file(p, PX)) {
        Some(p) => el()
            .size(well.px(), well.px())
            .center()
            .center_cross()
            .child(kestrel_ui::image(p).size(PX, PX)),
        None => ui::mark(s, icon, well, Mark::on(on)),
    }
}

/// What leads a flash in the pill: a colour picked shows its swatch (a disc a body icon's
/// size, ringed, so a colour like the bar's still shows), anything else its icon.
#[expect(
    clippy::disallowed_methods,
    reason = "a colour's swatch takes the box of the body icon it stands for"
)]
fn flash_lead(s: Scheme, f: &moment::Flash) -> View {
    match f.card {
        Some(moment::FlashCard::Colour { rgb }) => {
            let px = Role::Body.icon();
            el().size(px, px)
                .shaped(Shape::Pill)
                .fill(rgba(crate::panels::picker::colour::color(rgb)))
                .border(tok::HAIR, rgba(s.line))
        }
        _ => ui::icon(s, f.icon, Role::Body, Ink::Primary),
    }
}

/// Always there: the time at rest (ambient), the bar's one level-3 slot when something needs
/// you (`app::attention`).
pub fn level(_bar: &Model<'_>, _o: &Screen<'_>) -> Level {
    Level::Ambient
}

/// What the island opens at rest: the time's home, the Desk's Calendar (`Info::opens`).
pub const OPENS: Route = Route::Desk(DeskPage::Calendar);

/// Its parts that open a page of their own, each the item that page hangs under, from a click
/// or a key (`Info::parts`; a call 2026-12-15: one destination each, never the same page).
pub const PARTS: &[Part] = &[TIME, MUSIC, MARK, WEATHER];
const TIME: Part = Part {
    key: "time",
    opens: OPENS,
};
const MUSIC: Part = Part {
    key: "music",
    opens: Route::Desk(DeskPage::Now),
};
const MARK: Part = Part {
    key: "mark",
    opens: Route::Desk(DeskPage::Notifications),
};
const WEATHER: Part = Part {
    key: "weather",
    opens: Route::Desk(DeskPage::Weather),
};

pub fn view(bar: &Model<'_>, o: &Screen<'_>, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    vec![island(bar, o, s, open)]
}

/// The cover inside the music bubble's pill: a button's size, so the pill's glass shows around
/// it as around every other pill's button (its 2 px inset).
const COVER: f32 = tok::BAR_ITEM;

/// The height of a visualiser bar at level `v`. Whole pixels, even heights: the centred bars
/// stay on whole pixels.
pub fn vis_height(v: f32) -> f32 {
    (2.0 * (2.0 + v.clamp(0.0, 1.0) * 6.5)).round()
}

/// The visualiser's height (its row: bars are centred in it).
pub const VIS_ROW: f32 = 18.0;

/// A visualiser bar's width.
const VIS_BAR: f32 = 4.0;

/// The now-playing bars (`modules::island::visualiser`): four rounded bars in the artwork's
/// colour, growing from their middle with the music.
#[expect(
    clippy::disallowed_methods,
    reason = "the bars follow the sound at the meter's own measure (render::Visualiser moves them)"
)]
pub fn visualiser(bar: &Model<'_>, s: Scheme) -> Option<View> {
    // There while a player is (playing or paused): shown only while playing, the island's
    // width changed with every pause, and seeking (a pause for a moment) made it and every
    // pill beside it jump back and forth (a recording 2026-11-26). Paused, the bars rest
    // flat and dim.
    let p = bar.cx.media.main()?;
    if !bar.cx.config.bar.visualiser || !music_shown(bar, p) {
        return None;
    }
    let tint = crate::panels::media::art_colour(p).map_or(s.accent, |c| {
        let mut k = crate::theme::color::Oklch::from_srgb(c.r, c.g, c.b);
        k.l = k.l.clamp(0.72, 0.86);
        k.c = k.c.max(0.08);
        k.to_color()
    });
    let tint = if p.playing { tint } else { s.ink_faint };
    // At rest as laid out: each bar's render thread moves them with the music
    // (`render::Visualiser`), and lays them flat again when it stops.
    let bars = (0..4).map(|_| {
        el().size(VIS_BAR, vis_height(0.0))
            .shaped(Shape::Pill)
            .fill(rgba(tint))
    });
    Some(
        ui::row(Space::Tight)
            .key("vis")
            .h(VIS_ROW)
            .center_cross()
            .children(bars),
    )
}

/// The music bubble (`modules::island::bubble`): a round bar button filled by the cover,
/// dimmed while paused; opens Desk › Now. The cover is a button's size, so the pill's own rim
/// shows around it as around every other pill's button (filling the circle, the cover lost the
/// rim and read bigger than the pills beside it, 2026-11-23).
pub fn bubble(bar: &Model<'_>, o: &Screen<'_>, s: Scheme) -> Option<View> {
    let p = bar
        .cx
        .media
        .main()
        .filter(|p| !crate::panels::media::is_bare_browser(p))?;
    let dim = if p.playing { 1.0 } else { 0.5 };
    let cover = art(s, p, COVER, COVER / 2.0, dim);
    Some(round(s, cover, false).on_press(opens(MUSIC.opens, o.id)))
}

/// A level's shortest track in the island; it is longer when the island's room at rest is. The
/// island at rest (the time, the date, the weather) is 194 px inside, which leaves a level's
/// track 106 px beside its mark and its percent: the shortest is under that, so a level takes
/// the island's own width (measured in the rig 2026-12-15: a 150 px track made it 261 px wide
/// against 218 at rest).
const OSD_TRACK: f32 = 96.0;

/// A pop-up's level row in the island, in its home's look (the Desk's level rows,
/// `desk::level_row`): its mark on its well, the hairline level with its knob (the fill past
/// 100 % in the bad colour), and its value in the home's format ("62%", `fmt::level`) in the
/// home's slot, so the track never moves as it changes. The volume is read from the sound
/// server's state as it is drawn, a backlight as the kernel read it back
/// (`Message::Backlight`): never the level asked for. Its track takes the island's room at
/// rest (`rest`, its content's width), at least `OSD_TRACK`: the level fills the island as it
/// was, so nothing beside it moves (a fixed 150 px row was wider than the island at rest, and
/// the bubble beside it jumped out and back at every volume key).
///
/// Dictation listening shows the microphone's live level as voxtype hears it
/// (`App::dictation_level`, a reading at a time, never eased): a level heard, not one set, so
/// no knob and no value, its track the whole room beside the mark.
fn level_row(bar: &Model<'_>, osd: &moment::Osd, rest: f32) -> View {
    use moment::Shows;
    let s = bar.cx.scheme;
    let (level, top) = match osd.shows {
        Shows::Volume => {
            let level = bar
                .cx
                .audio
                .sink()
                .map_or(0.0, |d| if d.muted { 0.0 } else { d.volume });
            (level, bar.cx.boost_top())
        }
        Shows::Level(_, v) => (v.clamp(0.0, 1.0), 1.0),
        Shows::Dictation(_) => (bar.dictation_level.clamp(0.0, 1.0), 1.0),
        Shows::Mic | Shows::Words { .. } => (0.0, 1.0),
    };
    let set = !matches!(osd.shows, Shows::Dictation(_));
    let fill = if level > 1.0 { Mark::Bad } else { Mark::On };
    let value_w = crate::panels::desk::column::VALUE_W;
    let gap = Space::Inset.px();
    let value_room = if set { value_w + gap } else { 0.0 };
    let track = (rest - ui::Well::Small.px() - gap - value_room).max(OSD_TRACK);
    ui::row(Space::Inset)
        .center_cross()
        .child(osd_lead(bar, osd))
        .child(crate::ui::core::level_line(
            s,
            level / top,
            track,
            fill.color(s),
            set,
        ))
        .children(set.then(|| {
            crate::panels::desk::column::end_slot(
                value_w,
                ui::figures(s, &fmt::level(level), Role::Body, Ink::Primary),
            )
        }))
}

/// How many of dictation's levels the island's waveform holds: the last moments of the voice,
/// as Voice Memos and the Dynamic Island's recording draw it.
pub const DICTATION_WAVE: usize = 32;
/// A waveform bar's width and the room between two (the visualiser's measure, thinner).
const WAVE_BAR: f32 = 3.0;
const WAVE_GAP: f32 = 2.0;
/// The recording dot (a recording's mark: red, as every recorder's).
const REC_DOT: f32 = 8.0;

/// Dictation in the island (asked 2026-12-15: more than a microphone and a bar): while the
/// key is held, the recording dot, the voice as a waveform of its last levels (live data, not
/// motion: each bar a level heard, never eased) and the time it has listened; let go, the same
/// waveform held still and dim and "Writing" where the time was, so nothing moves aside until
/// the words are typed. In the island's room at rest (`rest`), as every pop-up.
#[expect(
    clippy::disallowed_methods,
    reason = "the waveform's bars are the visualiser's measure (`vis_height`), the dot a recorder's"
)]
fn dictation_row(bar: &Model<'_>, osd: &moment::Osd, rest: f32) -> View {
    use moment::{Dictating, Shows};
    let s = bar.cx.scheme;
    let listening = matches!(osd.shows, Shows::Dictation(Dictating::Listening));
    let (lead, end) = if listening {
        let secs = bar.dictation_since.map_or(0, |t| t.elapsed().as_secs());
        (
            el().size(REC_DOT, REC_DOT)
                .shaped(Shape::Pill)
                .fill(rgba(s.bad)),
            ui::figures(
                s,
                &fmt::running(Duration::from_secs(secs)),
                Role::Body,
                Ink::Secondary,
            ),
        )
    } else {
        (
            ui::icon(s, Icon::Type, Role::Body, Ink::Secondary),
            ui::text(s, WRITING, Role::Body, Ink::Secondary),
        )
    };
    let ink = if listening { s.ink } else { s.ink_faint };
    // The end holds the widest of what it says (the time up to the 120 s limit, "Writing"), so
    // listening and writing are one width and nothing beside the island moves.
    let end_w = ui::width_of(WRITING, Role::Body).max(ui::width_of(
        fmt::running(Duration::from_secs(599)).as_str(),
        Role::Body,
    ));
    let room = (rest - 2.0 * Space::Inset.px() - Role::Body.icon() - end_w).max(OSD_TRACK);
    let n = ((room + WAVE_GAP) / (WAVE_BAR + WAVE_GAP))
        .floor()
        .clamp(8.0, DICTATION_WAVE as f32) as usize;
    // The newest at the right end; before the first levels, the bars rest flat.
    let wave = &bar.dictation_wave;
    let bars = (0..n).map(|i| {
        let back = n - 1 - i;
        let v = wave
            .len()
            .checked_sub(1 + back)
            .and_then(|j| wave.get(j))
            .copied()
            .unwrap_or(0.0);
        el().size(WAVE_BAR, vis_height(v))
            .shaped(Shape::Pill)
            .fill(rgba(ink))
    });
    ui::row(Space::Inset)
        .center_cross()
        .child(
            el().size(Role::Body.icon(), Role::Body.icon())
                .center()
                .child(lead),
        )
        .child(
            ui::row(Space::None)
                .key("wave")
                .h(VIS_ROW)
                .center_cross()
                .gap(WAVE_GAP)
                .children(bars),
        )
        .child(el().w(end_w).child(end))
}

/// What dictation's end says once the key is let go.
const WRITING: &str = "Writing";

/// Room for a pop-up's or a flash's title, and for its second line.
const WORDS_MAX: f32 = 320.0;
const SUB_MAX: f32 = 240.0;

/// `words` cut between words with "…" to `max` px at `role`'s size (`ui::cut_words`, as the
/// island's song), drawn in `role` and `ink`: the island is as wide as what it shows, so its
/// words are cut to a room of their own.
fn cut(s: Scheme, words: &str, role: Role, ink: Ink, max: f32) -> View {
    ui::text(s, ui::cut_words(words, role, max), role, ink)
}

/// The island's capsule round `content`: a pill's height, as every pill beside it, a button's
/// height inside, clipped to its shape.
#[expect(
    clippy::disallowed_methods,
    reason = "the bar's pill and button heights (modules::kit::PILL_H, tok::BAR_ITEM), shared \
              with every pill beside the island"
)]
fn capsule_box(content: View) -> View {
    ui::row(Space::None)
        .key(crate::shell::core_bar::ISLAND)
        .h(PILL_H)
        .inset(Space::Inset, Space::None)
        .center_cross()
        .shaped(Shape::Pill)
        .clip()
        .child(
            ui::row(Space::None)
                .key("in")
                .h(tok::BAR_ITEM)
                .center_cross()
                .child(content),
        )
}

/// The island's capsule (`capsule_box`) round `content` as it is used, wherever it shows:
/// `glass`, in its own material (the floating styles; over a fullscreen window, where no band
/// is under it); `active`, its home open; a press does `press`, and the pointer moved onto it
/// holds its pop-up or flash (`App::hold_island`: by the pointer's own motion only, never by
/// the island growing under a resting pointer).
fn dressed(
    bar: &Model<'_>,
    content: View,
    glass: bool,
    active: bool,
    press: Box<dyn Fn(&mut Outbox)>,
) -> View {
    let e = capsule_box(content);
    let e = if glass {
        frost(bar.cx.scheme, e, PILL_H / 2.0)
    } else {
        e
    };
    states(bar.cx.scheme, e, active)
        .on_press(move |b| press(b))
        .on_pointed(|b| b.messages.push(Message::IslandHover(true)))
        .on_leave(|b| b.messages.push(Message::IslandHover(false)))
}

/// A pop-up as one of the island's parts (a pick 2026-12-17, docs/design/popups/sheet.png):
/// the slot's capsule (`capsule`, one shape for everything in the island) at the front, its
/// glyph and a level (the track a fixed length without a knob, its value in a fixed slot, so
/// nothing moves from one key to the next) or its words; the time, the date and the island's
/// other parts stay where they are. It took the whole island before, and the time went for
/// every volume key. A click does what it says (`Osd::action`); the wheel on the volume steps
/// it (`Message::VolumeStep`).
fn pop_up_part(bar: &Model<'_>, osd: &moment::Osd) -> View {
    use moment::Shows;
    let s = bar.cx.scheme;
    let lead = osd_glyph(bar, osd);
    let content = match osd.words(bar.cx.audio) {
        Some(title) => {
            let sub = match &osd.shows {
                Shows::Words { sub, .. } => sub.as_deref(),
                _ => None,
            };
            capsule(s, "osd")
                .child(lead)
                .child(cut(s, &title, Role::Body, Ink::Primary, WORDS_MAX))
                .children(sub.map(|t| cut(s, t, Role::Caption, Ink::Secondary, SUB_MAX)))
        }
        None => {
            let (level, top) = match osd.shows {
                Shows::Volume => (
                    bar.cx
                        .audio
                        .sink()
                        .map_or(0.0, |d| if d.muted { 0.0 } else { d.volume }),
                    bar.cx.boost_top(),
                ),
                Shows::Level(_, v) => (v.clamp(0.0, 1.0), 1.0),
                _ => (0.0, 1.0),
            };
            let fill = if level > 1.0 { Mark::Bad } else { Mark::On };
            capsule(s, "osd")
                .child(lead)
                .child(crate::ui::core::level_line(
                    s,
                    level / top,
                    OSD_TRACK,
                    fill.color(s),
                    false,
                ))
                .child(crate::panels::desk::column::end_slot(
                    OSD_VALUE,
                    ui::figures(s, &fmt::level(level), Role::Body, Ink::Primary),
                ))
        }
    };
    let part = content
        .key(osd.key())
        .reach_top()
        .reach_sides(PART_REACH)
        .on_press({
            let open = press(osd.action.clone());
            move |b| open(b)
        });
    if !matches!(osd.shows, Shows::Volume) {
        return part;
    }
    part.on_scroll(|b, w| {
        let l = crate::modules::kit::lines(w);
        if l != 0.0 {
            b.messages.push(Message::VolumeStep(l));
        }
    })
}

/// A pop-up level's value slot: "100%" at the body's figures (the track never moves as it
/// changes).
const OSD_VALUE: f32 = 40.0;

/// A pop-up's glyph in its capsule, as the slot's items draw theirs (a body glyph in ink; the
/// accent while dictation listens); an app's own icon (an app muted by its window) at that size.
#[expect(
    clippy::disallowed_methods,
    reason = "an app's icon is drawn at a body glyph's size"
)]
fn osd_glyph(bar: &Model<'_>, osd: &moment::Osd) -> View {
    use moment::{Dictating, Shows};
    let s = bar.cx.scheme;
    let (i, picture) = match &osd.shows {
        Shows::Volume => (desk::level_icon(bar.cx.audio.sink()), None),
        Shows::Mic => (moment::mic_words(bar.cx.audio).0, None),
        Shows::Level(icon, _) => (*icon, None),
        Shows::Words { icon, picture, .. } => (*icon, picture.as_ref()),
        Shows::Dictation(Dictating::Listening) => (Icon::Mic, None),
        Shows::Dictation(Dictating::Writing) => (Icon::Type, None),
    };
    let px = Role::Body.icon();
    match picture.and_then(|p| crate::ui::sharp_file(p, px)) {
        Some(p) => kestrel_ui::image(p).size(px, px),
        None => ui::icon(s, i, Role::Body, Ink::Primary),
    }
}

/// A press that sends `m` (none: does nothing).
fn press(m: Option<Message>) -> Box<dyn Fn(&mut Outbox)> {
    Box::new(move |b: &mut Outbox| b.messages.extend(m.clone()))
}

/// The island's pop-up, its one look wherever it shows (the island in the bar; over a
/// fullscreen window, `over_fullscreen_view`), the Desk level row's: its mark, then a level
/// (`level_row`, in the island's room at rest `rest`) or its words, `Inset` apart, in the
/// capsule (`glass`: in its own material). A click does what it says (`Osd::action`: a level
/// opens its home; words do nothing); the wheel on the volume steps it as the bar's volume
/// does (`Message::VolumeStep`, the one wheel path).
fn pop_up(bar: &Model<'_>, osd: &moment::Osd, glass: bool, rest: f32) -> View {
    use moment::Shows;
    let s = bar.cx.scheme;
    let content = match osd.words(bar.cx.audio) {
        Some(title) => {
            let sub = match &osd.shows {
                Shows::Words { sub, .. } => sub.as_deref(),
                _ => None,
            };
            ui::row(Space::Inset)
                .center_cross()
                .child(osd_lead(bar, osd))
                .child(
                    ui::row(Space::Related)
                        .center_cross()
                        .child(cut(s, &title, Role::BodyStrong, Ink::Primary, WORDS_MAX))
                        .children(sub.map(|t| cut(s, t, Role::Caption, Ink::Secondary, SUB_MAX))),
                )
        }
        None if matches!(osd.shows, Shows::Dictation(_)) => dictation_row(bar, osd, rest),
        None => level_row(bar, osd, rest),
    };
    let pill = dressed(
        bar,
        content.key(osd.key()),
        glass,
        false,
        press(osd.action.clone()),
    );
    if !matches!(osd.shows, Shows::Volume) {
        return pill;
    }
    pill.on_scroll(|b, w| {
        let l = crate::modules::kit::lines(w);
        if l != 0.0 {
            b.messages.push(Message::VolumeStep(l));
        }
    })
}

/// The island (`modules::island::bar`): the time pill, which a pop-up (volume, brightness, a
/// device) takes over for a moment, and which carries what the user's key just made (a flash), the music
/// (without a bubble of its own), the visualiser, the notifications mark and the weather. Its
/// shape fits what it shows, clipped. In the pill styles it is a pill itself (frosted).
fn island(bar: &Model<'_>, o: &Screen<'_>, s: Scheme, open: Option<PanelKind>) -> View {
    let pills = bar.cx.config.bar.style.floating();
    // What hangs from it (its card, a banner) hangs under it (`shell::hang::from_island`): the
    // island stays as it is meanwhile.
    // A pop-up takes the island while it lasts (under a fullscreen window too, where the same
    // pop-up also shows over the window: `over_fullscreen`).
    // Dictation takes the island while it lasts (its waveform is the voice heard); every other
    // pop-up is a capsule among the island's parts (`pop_up_part`).
    if let Some(osd) = bar
        .osd
        .filter(|o| matches!(o.shows, moment::Shows::Dictation(_)))
    {
        return pop_up(bar, osd, pills, o.island_rest);
    }
    // At rest: the time's home, open or not (its parts open their own: `at_rest`).
    let active = super::control_on(bar, open, DeskPage::Calendar);
    let calendar = Box::new(opens(OPENS, o.id));
    dressed(bar, at_rest(bar, o, s), pills, active, calendar)
}

/// What the user's key just made (a flash: a screenshot, a colour, a QR code, text read off the
/// screen), said beside the island's parts while it lasts (DESIGN-v2 §3, level 2: its icon
/// appears, in ink): its lead and its words, a press doing what it says. It took the whole
/// island before, and the time and every part beside it vanished for two seconds at each
/// screenshot (a report 2026-12-15); the time never leaves the bar for a result.
fn flash_part(s: Scheme, f: &moment::Flash) -> View {
    let open = press(f.action.clone());
    part(
        ui::row(Space::Related)
            .key(f.key())
            .center_cross()
            .child(flash_lead(s, f))
            .child(cut(s, &f.title, Role::Body, Ink::Primary, WORDS_MAX))
            .children(
                (!f.detail.is_empty())
                    .then(|| cut(s, &f.detail, Role::Caption, Ink::Secondary, SUB_MAX)),
            )
            .on_press(move |b| open(b)),
    )
}

/// How long after waking a heavy sleep's drain is said in the island (unless pressed first).
const SLEPT_SAID_FOR: Duration = Duration::from_secs(3600);

/// The last sleep in words, as the island and the Desk's Power line say it: "Lost 9% in
/// 6 h asleep".
pub fn slept_words(s: &crate::services::power::Slept) -> String {
    format!(
        "Lost {} in {} asleep",
        fmt::percent(s.lost).as_str(),
        fmt::span(s.asleep).as_str()
    )
}

/// A sleep that drained the battery fast (`Slept::heavy`, SleepStudy's red line), said at
/// attention level 2 (DESIGN-v2 §3: ink, its glyph; never a banner) for `SLEPT_SAID_FOR` after
/// waking, until pressed: a press opens its home, the Desk's Power line, which keeps saying it
/// (and Ctrl+K there gives what woke the machine).
fn slept(bar: &Model<'_>, o: &Screen<'_>, s: Scheme) -> Option<View> {
    let sl = bar.cx.power.slept.as_ref().filter(|sl| sl.heavy())?;
    let now = std::time::SystemTime::from(bar.now);
    let fresh = now
        .duration_since(sl.woke)
        .is_ok_and(|d| d < SLEPT_SAID_FOR);
    if !fresh || bar.sleep_told == Some(sl.woke) {
        return None;
    }
    let out = o.id;
    Some(part(
        ui::row(Space::Tight)
            .key("slept")
            .center_cross()
            .child(ui::icon(s, Icon::Moon, Role::Body, Ink::Primary))
            .child(cut(
                s,
                &slept_words(sl),
                Role::Body,
                Ink::Primary,
                WORDS_MAX,
            ))
            .on_press(move |b| {
                b.messages.push(Message::SleepTold);
                b.messages
                    .push(Message::Open(Route::Desk(DeskPage::Main), out, b.at));
            }),
    ))
}

/// The return digest (`App::return_digest`: back after a while away, what changed meanwhile),
/// said at attention level 2 as the sleep's drain is (ink, its glyph; never a banner) until
/// pressed or an hour after the return: a press opens its home, the Desk's Agents page (the
/// turns that ended are there), and it is read.
fn digest(bar: &Model<'_>, o: &Screen<'_>, s: Scheme) -> Option<View> {
    let words = bar.digest.clone()?;
    let out = o.id;
    Some(part(
        ui::row(Space::Tight)
            .key("digest")
            .center_cross()
            // Its home's glyph (the Agents page it opens), not the unseen bell's.
            .child(ui::icon(
                s,
                DeskPage::Agents.icon(),
                Role::Body,
                Ink::Primary,
            ))
            .child(cut(s, &words, Role::Body, Ink::Primary, WORDS_MAX))
            .on_press(move |b| {
                b.messages.push(Message::DigestRead);
                b.messages
                    .push(Message::Open(Route::Desk(DeskPage::Agents), out, b.at));
            }),
    ))
}

/// The island at rest: what needs you, a heavy sleep's drain, what the user's key just made (a
/// flash), a recording, the clocks, the music, the time, the visualiser, the notifications'
/// mark and the weather. One spacing rule (DESIGN-SYSTEM §2.1):
/// the parts `PART_GAP` apart; inside a part a glyph and its own figure `Tight` (the weather
/// and its temperature, the bell and its count), its words `Related` (the cover and the title,
/// the time and the date), so the space between parts is twice the most inside one. Every
/// lead (a glyph, a ring, the cover) is the body's icon box, the line of the words beside it.
fn at_rest(bar: &Model<'_>, o: &Screen<'_>, s: Scheme) -> View {
    let mut content = ui::row(PART_GAP)
        .key("main")
        .center_cross()
        .children(bar.osd.map(|osd| pop_up_part(bar, osd)))
        .children(level_three(bar, s))
        .children(slept(bar, o, s))
        .children(digest(bar, o, s))
        .children(bar.flash.map(|f| flash_part(s, f)));
    // A recording under way, where no privacy indicator shows it: the privacy item's own
    // recording (its stop mark and its time, a click stops it), as iOS keeps a recording in its
    // status bar. One look: the island drew its own copy.
    if !bar.cx.config.bar.contains("privacy") {
        content =
            content.children(super::privacy::recording(bar, s).map(|r| r.reach_sides(PART_REACH)));
    }
    // A timer, stopwatch, alarm or focus session: a quiet live element (its glyph and time), as
    // the recording sits here and as a phone's island shows a timer (its glyph, its time left);
    // a click opens Desk › Now. A timer about to end is the attention item already: not twice.
    // Each its own glyph (`desk::clock_icon`): a bare ring of what is left drew the timer and
    // a focus session alike (CONSISTENCY-2026-12-16 A3).
    let timer_called = matches!(bar.attention, Some(moment::Attention::Timer(_)));
    for (w, glyph, time, on) in clock_items(bar) {
        if timer_called && w == crate::clocks::Which::Timer {
            continue;
        }
        let ink = if on { Ink::Primary } else { Ink::Secondary };
        let lead = ui::icon(s, glyph, Role::Body, ink);
        content = content.child(
            ui::row(Space::Tight)
                .key(clock_key(w))
                .center_cross()
                .child(lead)
                .children(time.map(|t| ui::figures(s, &t, Role::Body, ink)))
                .reach_top()
                .reach_sides(PART_REACH)
                // Desk › Now hung under the island, as the music's part opens it
                // (DESIGN-v2 §12 rule 2: attached to what opened it; `ClockCard`, a key's
                // path, opened it at the Desk's key place, the bar's right end).
                .on_press(opens(MUSIC.opens, o.id)),
        );
    }
    // Music without a bubble of its own: the cover at a keycap's height (`Height::Key`, 20:
    // a picture, read as one, between the 16 px line it sits on and the 30 px the island holds;
    // the body's 16 px icon box made it a smudge, a 24 px round one outweighed the time:
    // reports 2026-12-15) and a few whole words for it (`music_words`), before the time; a
    // press opens its home, Desk › Now. Its words dim with it while paused. Too long to say
    // in a few words, the cover alone, the visualiser beside the time saying it plays (as the
    // iPhone's Dynamic Island shows a song: its cover and its bars).
    if !bar.cx.config.bar.stands_alone("media")
        && let Some(p) = bar.cx.media.main().filter(|p| music_shown(bar, p))
    {
        let ink = if p.playing {
            Ink::Primary
        } else {
            Ink::Secondary
        };
        content = content.child(
            ui::row(Space::Related)
                .key(MUSIC.key)
                .center_cross()
                .child(art(
                    s,
                    p,
                    Height::Key.px(),
                    Height::Key.radius(),
                    if p.playing { 1.0 } else { 0.5 },
                ))
                .children(music_words(p).map(|w| ui::text(s, w, Role::Body, ink)))
                .reach_top()
                .reach_sides(PART_REACH)
                .on_press(opens(MUSIC.opens, o.id)),
        );
    }
    // The bar's clock (`BodyStrong`, tabular, the user's 12 or 24 h) and the short date (B11).
    let clock = bar.cx.config.clock.format;
    let time = if bar.cx.config.clock.seconds {
        fmt::time_seconds(&bar.now, clock)
    } else {
        fmt::time(&bar.now, clock)
    };
    // Each part opens its own home, the island's whole height and halfway across the gaps
    // between parts (`part`): the time Calendar, the music Now, the bell Notifications, the
    // weather Weather (a call 2026-12-15: one destination each, never the same page).
    content = content.child(part(
        ui::row(Space::Related)
            .key(TIME.key)
            .center_cross()
            .child(ui::figures_held(
                s,
                &time,
                &fmt::time_widest(clock, bar.cx.config.clock.seconds),
                Role::BodyStrong,
                Ink::Primary,
            ))
            .children(
                bar.cx
                    .config
                    .clock
                    .date
                    .then(|| ui::text(s, fmt::date_short(&bar.now), Role::Body, Ink::Primary)),
            )
            .on_press(opens(TIME.opens, o.id)),
    ));
    if let Some(v) = visualiser(bar, s) {
        content = content.child(v);
    }
    if let Some(m) = notes_mark(bar, o, s) {
        content = content.child(m);
    }
    if !bar.cx.config.bar.stands_alone("weather")
        && let Some(w) = &bar.cx.weather
    {
        content = content.child(part(
            ui::row(Space::Tight)
                .key(WEATHER.key)
                .center_cross()
                // The icon font's glyph at the bar's one icon size, like every other bar item (the
                // illustrated Meteocons, drawn smaller than their box, sat small and unlike the rest:
                // a report 2026-12-15); the Desk's Today keeps the illustrations, large.
                .child(weather_glyph(w, s))
                .child(ui::figures(
                    s,
                    &fmt::temperature(w.temp, bar.cx.config.weather_units),
                    Role::Body,
                    Ink::Primary,
                ))
                .on_press(opens(WEATHER.opens, o.id)),
        ));
    }
    content
}

/// Whether the island shows the music: while it plays, and for `tok::HOLD_PAUSED` after it
/// pauses (a seek's moment of pause never moves the island); then it goes, Desk › Now keeping
/// it (a report 2026-12-15: a paused song's cover, words and four flat dots sat in the island
/// for hours, among too many parts).
pub fn music_shown(bar: &Model<'_>, p: &crate::services::mpris::Player) -> bool {
    p.playing
        || bar
            .paused_since
            .is_none_or(|t| t.elapsed() < tok::HOLD_PAUSED)
}

/// The room between the island's parts: `Group`, twice the `Related` that is the most inside
/// one (the space between unrelated things is at least twice the space between related ones,
/// DESIGN-SYSTEM §2.1; at `Inset` the time and its date, `Related` apart, and the parts beside
/// them read as one run).
const PART_GAP: Space = Space::Group;

/// How far an island part's target runs past its sides: half the gap between parts, so
/// neighbours meet halfway and a press between two lands on the nearer.
const PART_REACH: f32 = PART_GAP.px() / 2.0;

/// One of the island's parts at rest as a target of its own: up to the screen's top edge, the
/// bar's whole height and halfway across the gaps beside it.
fn part(e: View) -> View {
    e.reach_top().reach_sides(PART_REACH)
}

/// What the island says of the music in a bar name's room (`tok::BAR_NAME`), never a phrase
/// cut where it stops making sense ("Who can build a…", a report 2026-12-15): the title, its
/// trailing tags left out ("(Official Video)", "[4K]", "| Channel"), whole; else the artist,
/// whole (a long video's channel says more than its title's first words); else the title's
/// first words that read as a phrase, at least two, never ending on a small word ("a", "the",
/// "of"…); else nothing (the cover alone).
fn music_words(p: &crate::services::mpris::Player) -> Option<String> {
    let size = Role::Body.size();
    let fits = |w: &str| ui::fit(w, size, tok::BAR_NAME) == w;
    let title = bare_title(&p.title);
    if !title.is_empty() && fits(title) {
        return Some(title.to_string());
    }
    let artist = p.artist.trim();
    if !artist.is_empty() && fits(artist) {
        return Some(artist.to_string());
    }
    let words: Vec<&str> = title.split_whitespace().collect();
    (2..words.len())
        .rev()
        .filter(|&n| {
            let last = words[n - 1]
                .trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase();
            !last.is_empty() && !SMALL_WORDS.contains(&last.as_str())
        })
        .map(|n| {
            let kept = words[..n].join(" ");
            format!(
                "{}\u{2026}",
                kept.trim_end_matches(|c: char| !c.is_alphanumeric())
            )
        })
        .find(|c| fits(c))
}

/// The words a phrase never ends on before "…" (they promise more than they say), nor on a
/// sign alone ("&", "-").
const SMALL_WORDS: [&str; 20] = [
    "a", "an", "the", "of", "to", "in", "on", "at", "for", "and", "or", "but", "with", "by",
    "from", "as", "is", "vs", "my", "your",
];

/// `title` without the tags players append: trailing groups in brackets ("(Official Video)",
/// "[4K]", "(feat. X)") and what follows a " | " (a channel's or a site's name).
fn bare_title(title: &str) -> &str {
    let mut t = title.split(" | ").next().unwrap_or(title).trim();
    while let Some(open) = t
        .strip_suffix(')')
        .and_then(|r| r.rfind('('))
        .or_else(|| t.strip_suffix(']').and_then(|r| r.rfind('[')))
        .filter(|&i| i > 0)
    {
        t = t[..open].trim_end();
    }
    t
}

/// The notifications' mark (one "unseen" look, the bell's: its glyph and the count in ink):
/// the bell with its dot and the unseen count while some are unseen, a quiet bell once seen,
/// a crossed bell in Do not disturb and in a focus session (which holds them and hides the
/// count). A click opens Desk › Notifications under it, a right click turns Do not
/// disturb on or off. None while there is nothing to show.
fn notes_mark(bar: &Model<'_>, o: &Screen<'_>, s: Scheme) -> Option<View> {
    // Only what is news: something unseen, or the notifications held back (Do not disturb, a
    // focus session). A grey bell for notifications already seen was one more part saying
    // nothing new (a report 2026-12-15); they are a press away in the Desk (Super+N).
    let (glyph, count, news) = super::notifications::bell(bar);
    if !news {
        return None;
    }
    // Held, quiet; unseen, ink (not the accent: the accent means "on", DESIGN-v2 §11, B1).
    let ink = if count.is_some() {
        Ink::Primary
    } else {
        Ink::Secondary
    };
    // Part of the island, not a pill on it: no fill of its own.
    Some(
        ui::row(Space::Tight)
            .key(MARK.key)
            .center_cross()
            .child(ui::icon(s, glyph, Role::Body, ink))
            .children(count.map(|c| ui::figures(s, &c, Role::Body, ink).key("count")))
            .reach_top()
            .reach_sides(PART_REACH)
            // Under the bell (in the floating styles, under the island's bubble).
            .on_press(opens(MARK.opens, o.id))
            // Its right click opens the bell's menu (`modules::actions_of`).
            .on_right_press(opens(Route::Menu("notifications"), o.id)),
    )
}

/// The level-3 slot's items, first in the island (or in the clock, with no island in the
/// bar): a key-binding mode in force (a virtual machine taking every key), said in words with
/// the keys that leave it for as long as it lasts (ROADMAP-v4 U7: a mode you cannot see is the
/// slip it causes); then what needs you (the one attention source, `App::attention`), or, just
/// after a jump kestrel made (a press on it that took you to an agent, a Command result), the
/// way back (`kestrel back`, app/back.rs). A press on it does what `kestrel attention` does
/// (`App::attend`, the one rule).
pub fn level_three(bar: &Model<'_>, s: Scheme) -> Vec<View> {
    let mut v: Vec<View> = mode(bar, s).into_iter().collect();
    let item = match bar.attention {
        Some(a) => Some(needs_you(bar, s, &a)),
        None => bar.way_back.map(|_| back(s)),
    };
    // The press sends `kestrel attention`, decided against the state when it runs: a frame
    // drawn before the item changed never acts on what it showed.
    if let Some(item) = item {
        v.push(
            item.reach_top()
                .reach_sides(PART_REACH)
                .on_press(send(Message::Run(crate::api::Command::Attention))),
        );
    }
    v
}

/// The slot's capsule (its items' one shape): a small button's height, outlined in a hairline
/// of ink (never the accent: it means "on" only, DESIGN-v2 §11 B1).
fn capsule(s: Scheme, key: &'static str) -> View {
    ui::row(Space::Related)
        .key(key)
        .tall(Height::Small)
        .inset(Space::Related, Space::None)
        .center_cross()
        .shaped(Shape::Pill)
        .border(tok::HAIR, rgba(s.ink.scale_alpha(tok::OUTLINE)))
}

/// The island's level-3 item (`App::attention`): what needs you, its glyph with how many wait
/// when more than one (for an agent, the queue a triage run walks), its name and what it waits
/// for.
fn needs_you(bar: &Model<'_>, s: Scheme, a: &moment::Attention<'_>) -> View {
    use moment::Attention;
    let glyph = |i: Icon| ui::icon(s, i, Role::Body, Ink::Primary);
    // A state's glyph in its colour (a mark: its words stay in ink, DESIGN-SYSTEM §3.4).
    let marked = |i: Icon, m: Mark| icon(i, Role::Body.icon(), m.color(s));
    let name = |t: &str| cut(s, t, Role::BodyStrong, Ink::Primary, NEEDS_TITLE);
    let said = |t: &str| cut(s, t, Role::Caption, Ink::Secondary, NEEDS_SUB);
    let (lead, title, sub, count): (View, View, Option<View>, usize) = match *a {
        Attention::Agent(session, n) => {
            // A finished turn waits only to be seen; a failure says so, as the Desk does.
            use crate::services::agents::Status;
            let what = if session.status == Status::Done {
                "done".to_string()
            } else if session.status == Status::Failed && session.message.is_empty() {
                "failed".to_string()
            } else if !session.message.is_empty() {
                session.message.clone()
            } else if !session.tool.is_empty() {
                format!("wants to use {}", session.tool)
            } else {
                "waiting for you".to_string()
            };
            // Claude's mark as the bar and the Desk draw this state (`agents::look`).
            (
                icon(
                    Icon::Claude,
                    Role::Body.icon(),
                    super::agents::tint(s, session.status),
                ),
                name(&session.project()),
                Some(said(&what)),
                n,
            )
        }
        Attention::Rang(icon, title, what, n) => (glyph(icon), name(title), Some(said(what)), n),
        Attention::Timer(left_ms) => (
            glyph(desk::clock_icon(crate::clocks::Which::Timer)),
            name("Timer"),
            Some(ui::figures(
                s,
                &left(left_ms),
                Role::Caption,
                Ink::Secondary,
            )),
            1,
        ),
        // The charge and the time left as the Desk's Power line says them.
        Attention::Battery(p) => {
            let power = &bar.cx.power;
            let time = (power.time_left > 0).then(|| {
                let span = fmt::span(Duration::from_secs(power.time_left as u64));
                said(&format!("{} left", span.as_str()))
            });
            (
                marked(desk::battery_icon(power), Mark::Bad),
                name(&format!("Battery {}", fmt::percent(p).as_str())),
                time,
                1,
            )
        }
        // Which file and line (machine text), and what Hyprland said (its own words after the
        // place).
        Attention::Config(e, n) => {
            let file = moment::config_file(e);
            let file_name = std::path::Path::new(&file)
                .file_name()
                .map_or_else(|| file.clone(), |f| f.to_string_lossy().into_owned());
            let place = match moment::config_line(e) {
                Some(l) => format!("{file_name}:{l}"),
                None => file_name,
            };
            let why = e.rsplit_once(": ").map_or(e, |(_, m)| m);
            (
                marked(Icon::Code, Mark::Warn),
                ui::machine(s, place, Machine::Body, Ink::Primary),
                Some(said(why)),
                n,
            )
        }
        // A check failed on the user's branch: the repository, and which workflow on which branch.
        Attention::Ci(repo, run) => (
            marked(Icon::GitBranch, Mark::Bad),
            name(&repo.name),
            Some(said(&crate::panels::desk::column::ci_failed(run))),
            1,
        ),
    };
    capsule(s, "attention")
        .child(
            ui::row(Space::Tight)
                .center_cross()
                .child(lead)
                .children((count > 1).then(|| {
                    ui::figures(s, &fmt::count(count), Role::Body, Ink::Primary).key("count")
                })),
        )
        .child(title)
        .children(sub)
}

/// Room for the attention item's words: its name, and what it waits for.
const NEEDS_TITLE: f32 = 160.0;
const NEEDS_SUB: f32 = 220.0;

/// The way back after the island took you to an agent: Back, in the slot's capsule.
fn back(s: Scheme) -> View {
    capsule(s, "back")
        .child(ui::icon(s, Icon::ArrowLeft, Role::Body, Ink::Primary))
        .child(ui::text(s, "Back", Role::BodyStrong, Ink::Primary))
}

/// The key-binding mode in force, if any (`hyprland::State::submap`): its name in words and
/// the keys that leave it, as keycaps.
fn mode(bar: &Model<'_>, s: Scheme) -> Option<View> {
    let name = bar.cx.hypr.submap.as_str();
    if name.is_empty() {
        return None;
    }
    let mut words = name.replace(['-', '_'], " ");
    if let Some(first) = words.get(..1) {
        words = first.to_uppercase() + &words[1..];
    }
    let keys: Vec<&str> = bar.cx.hypr.submap_exit.iter().map(String::as_str).collect();
    Some(
        capsule(s, "mode")
            .child(ui::icon(s, Icon::Keyboard, Role::Body, Ink::Primary))
            .child(cut(
                s,
                &format!("{words} mode"),
                Role::BodyStrong,
                Ink::Primary,
                NEEDS_TITLE,
            ))
            .children((!keys.is_empty()).then(|| crate::ui::core::keycaps(s, &keys))),
    )
}

/// What is left on a countdown as the island shows it (`clocks::left_shown`: 0:00 only at its
/// end).
fn left(ms: u64) -> Figure {
    fmt::running(crate::clocks::left_shown(ms))
}

/// The clocks as the island shows them at rest: one reading, the one that ends first (a timer
/// or a focus session, the nearer of the two), else a stopwatch running, else the alarms'
/// glyph (as a phone's status bar shows a set alarm): which, its glyph, its time, and whether
/// it runs (paused, it is dimmed). Every clock is in Desk › Now, a click away. With a timer,
/// a stopwatch, an alarm and a focus session the island held four clocks beside the time and
/// the music (AUDIT-SURFACES §1: one level-2 reading, "next to end").
pub fn clock_items(bar: &Model<'_>) -> Vec<(crate::clocks::Which, Icon, Option<Figure>, bool)> {
    use crate::clocks::{Which, now_ms};
    let now = now_ms();
    let c = &bar.clocks;
    // The countdowns, by how long they have left (a paused one never ends first).
    let mut ending: Vec<(u64, Which, u64, bool)> = Vec::new();
    if let Some(t) = &c.timer {
        let runs = t.paused.is_none();
        ending.push((
            if runs { t.left(now) } else { u64::MAX },
            Which::Timer,
            t.left(now),
            runs,
        ));
    }
    if let Some(f) = &c.focus {
        ending.push((f.left(now), Which::Focus, f.left(now), true));
    }
    ending.sort_by_key(|e| e.0);
    if let Some(&(_, w, left_ms, runs)) = ending.first() {
        return vec![(w, desk::clock_icon(w), Some(left(left_ms)), runs)];
    }
    if let Some(w) = &c.stopwatch {
        return vec![(
            Which::Stopwatch,
            desk::clock_icon(Which::Stopwatch),
            Some(fmt::running(Duration::from_millis(w.elapsed(now)))),
            w.paused.is_none(),
        )];
    }
    if !c.alarms.is_empty() {
        return vec![(Which::Alarm, desk::clock_icon(Which::Alarm), None, false)];
    }
    Vec::new()
}

fn clock_key(w: crate::clocks::Which) -> &'static str {
    match w {
        crate::clocks::Which::Timer => "timer",
        crate::clocks::Which::Stopwatch => "stopwatch",
        crate::clocks::Which::Alarm => "alarm",
        crate::clocks::Which::Focus => "focus",
    }
}
