//! The island: the bar's centre pill. It always shows the time; when something is live it grows
//! to show that too (a game in progress, music playing), springing to its new width. A click
//! opens the dashboard: today, weather, what's playing, games, system, and the month.

use super::kit::*;

/// Whether volume, brightness and other pop-ups show inside the island (pill style with the
/// island in the bar) rather than as a separate drop.
pub fn hosts_osd(app: &App) -> bool {
    app.config.bar.style.floating() && app.config.bar.contains("island")
}

/// Whether a pop-up or a flash has the island now, or it is grown into a card (it is not at
/// rest).
pub fn taken(app: &App) -> bool {
    app.config.bar.contains("island")
        && (app.flash.is_some()
            || (hosts_osd(app) && app.live_osd().is_some())
            || (app.osd_expanded && app.expandable()))
}

/// What leads a flash, in the pill and on its card's top row alike: a colour picked shows its
/// swatch (ringed, so a colour like the bar's still shows), anything else its icon.
pub(crate) fn flash_lead(s: Scheme, f: &crate::app::Flash) -> View {
    match f.card {
        Some(crate::app::FlashCard::Colour { rgb }) => el()
            .size(tok::ICON_S, tok::ICON_S)
            .radius(tok::FULL)
            .fill(rgba(crate::panels::picker::colour::color(rgb)))
            .border(tok::HAIR, rgba(s.line)),
        _ => icon(f.icon, tok::ICON_S, s.accent),
    }
}

/// The island's shape spring, which what lies beside it in the bar rides too (none with
/// motion off: at once).
pub(crate) fn morph() -> Option<Motion> {
    spring(tok::SPRING_MORPH)
}

/// One part of what the island shows: placed with the island's shape (one spring for the
/// shape and every part, so nothing inside slides against its edge), fading out quickly when it
/// goes and in once the shape is under way when it comes (the Dynamic Island's two tracks: the
/// shape springs, its content cross-fades). Its tones change at once, as before.
fn part(e: View) -> View {
    let Some(m) = morph() else {
        return e;
    };
    let secs = |t: f32| std::time::Duration::from_secs_f32(crate::motion::secs(t));
    e.motion(m)
        .tones(Motion::EaseOut(std::time::Duration::ZERO))
        .away(kestrel_ui::Away::FADE)
        .enter(Motion::EaseOut(secs(tok::MORPH_IN)).after(secs(tok::MORPH_WAIT)))
        .leave(Motion::EaseOut(secs(tok::MORPH_OUT)))
}

pub fn view(app: &App, o: &Output, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    vec![island(app, o, s, open)]
}

/// The cover inside the music bubble's pill: a button's size, so the pill's glass shows around
/// it as around every other pill's button (its 2 px inset).
const COVER: f32 = tok::BAR_ITEM;

/// Diameter of the music bubble: the same height as the pills, so they line up.
pub const BUBBLE: f32 = tok::BAR - 6.0;

/// The height of a visualiser bar at level `v`. Whole pixels, even heights: the centred bars
/// stay on whole pixels.
pub fn vis_height(v: f32) -> f32 {
    (2.0 * (2.0 + v.clamp(0.0, 1.0) * 6.5)).round()
}

/// The visualiser's height (its row: bars are centred in it).
pub const VIS_ROW: f32 = 18.0;

/// The now-playing bars (`modules::island::visualiser`): four rounded bars in the artwork's
/// colour, growing from their middle with the music.
pub fn visualiser(app: &App, s: Scheme) -> Option<View> {
    // There while a player is (playing or paused): shown only while playing, the island's
    // width changed with every pause, and seeking (a pause for a moment) made it and every
    // pill beside it jump back and forth (a recording 2026-11-26). Paused, the bars rest
    // flat and dim.
    let p = app.media.main()?;
    if crate::motion::still() || !app.config.bar.visualiser {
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
        el().size(4.0, vis_height(0.0))
            .radius(tok::FULL)
            .fill(rgba(tint))
    });
    Some(
        row()
            .key("vis")
            .h(VIS_ROW)
            .gap(tok::XS)
            .center_cross()
            .children(bars),
    )
}

/// The music bubble (`modules::island::bubble`): a pill-sized circle filled by the cover, with a
/// hairline edge, dimmed while paused; opens the media panel. The button is a button's size,
/// so its pill is a circle the size of every other one (asked for the pill's size, the pill's
/// padding made it a 38 x 34 egg, its rim thicker at the sides); the cover spills past the
/// button to the pill's edge, and one stroke on that edge keeps it round (iOS and macOS edge
/// pictures in circles the same way).
pub fn bubble(app: &App, o: &Output, s: Scheme) -> Option<View> {
    let p = app
        .media
        .main()
        .filter(|p| !crate::panels::media::is_bare_browser(p))?;
    let dim = if p.playing { 1.0 } else { 0.5 };
    // A button inside the pill's glass, as every other pill holds its button: the pill's own
    // rim shows around it (filling the circle, the cover lost the rim and read bigger than the
    // pills beside it, 2026-11-23).
    let cover = art(s, p, COVER, COVER / 2.0, dim);
    Some(
        states(
            s,
            el().size(tok::BAR_ITEM, tok::BAR_ITEM)
                .center()
                .child(cover),
            false,
        )
        .on_press(toggle(PanelKind::Media, o.id)),
    )
}

/// A pop-up's level row: its icon, the level, its value. The one row, in the island's pill and
/// atop its card (`shell::bar::expanded_core`), where it is `live` (the bar dragged, the icon
/// muting): growing into the card changes nothing in it. A volume is read from the sound
/// server as it is now, so the two cannot disagree.
pub(crate) fn level_row(app: &App, osd: &crate::app::Osd, live: bool) -> View {
    let s = app.scheme;
    let volume = osd.volume;
    let top = if volume {
        (app.config.sound.max as f32 / 100.0).max(1.0)
    } else {
        1.0
    };
    let level = match app.audio.sink().filter(|_| volume) {
        Some(d) if d.muted => 0.0,
        Some(d) => d.volume,
        None => osd.value.max(0.0),
    };
    // On the icon scale, as every glyph in the bar (a literal 15 was off it).
    let glyph = icon(
        osd.icon,
        tok::ICON,
        if level > 0.0 { s.accent } else { s.ink_dim },
    );
    let (glyph, bar) = if live && volume {
        (
            el().center()
                .child(glyph)
                .on_press(send(Message::Change(crate::app::Change::SinkMute))),
            level_slider(s, level, top, 150.0, 16.0, |b, v| {
                b.messages
                    .push(Message::Change(crate::app::Change::SinkVolume(v)));
            }),
        )
    } else {
        (glyph, level_bar(s, level, top, 150.0, 16.0))
    };
    row()
        .key("osd-level")
        .gap(tok::L)
        .center_cross()
        .child(glyph)
        .child(bar)
        // Medium: one emphasised thing per pill (the time at rest, a pop-up's title).
        .child(row().w(26.0).end().child(label_w(
            format!("{:.0}", level * 100.0),
            text::SMALL,
            s.ink,
            theme::MEDIUM,
        )))
}

/// The island (`modules::island::bar`): the time pill, which a pop-up (volume, brightness, a
/// device) or a flash (something copied) takes over for a moment, and which carries the music
/// (without a bubble of its own), the visualiser, the notifications mark and the weather. Its
/// shape springs to fit what it shows (`SPRING_MORPH`), centred and clipped, while what it
/// showed fades out and what it shows fades in (`part`). In the pill styles it is a pill itself
/// (frosted).
#[allow(clippy::too_many_lines)]
fn island(app: &App, o: &Output, s: Scheme, open: Option<PanelKind>) -> View {
    let pills = app.config.bar.style.floating();
    let out = o.id;
    let active = open == Some(PanelKind::Island);
    // A card grown out of the island lies over it (its pop-up's card, a banner) from the moment
    // it starts until its surface is gone, landed back on the island: the island shows nothing
    // meanwhile, so the two never draw at once (shown under the landing card, the two glasses
    // made a darker pill for a moment: a recording 2026-11-25).
    let under_card = (hosts_osd(app) && app.osd_card.is_some()) || app.banner.is_some();
    let shell = |content: View, press: Box<dyn Fn(&mut Outbox)>| -> View {
        let e = row()
            .key(crate::shell::core_bar::ISLAND)
            .h(PILL_H)
            .padding(tok::L, 0.0)
            .center_cross()
            .radius(PILL_H / 2.0)
            .morph()
            .child(with_motion(
                row()
                    .key("in")
                    .h(tok::BAR_ITEM)
                    .center_cross()
                    .child(part(content)),
                morph(),
            ));
        let e = if pills {
            frost(app, e, PILL_H / 2.0)
        } else {
            e
        };
        // Its shape springs; its hover and press tones fade as every bar button's (none on
        // glass, whose blur cannot fade). With motion off, its width follows at once.
        let e = states(s, e, active);
        let e = match morph() {
            Some(m) => {
                let fade = if theme::glass() || active {
                    0.0
                } else {
                    crate::motion::secs(tok::HOVER_IN)
                };
                e.motion(m)
                    .tones(Motion::EaseOut(std::time::Duration::from_secs_f32(fade)))
            }
            None => e.snap_box(),
        };
        e.opacity(if under_card { 0.0 } else { 1.0 })
            .on_press(move |b| press(b))
            // Under the pointer its pop-up or flash stays (`App::hold_island`).
            .on_hover(|b| b.messages.push(Message::IslandHover(true)))
            .on_leave(|b| b.messages.push(Message::IslandHover(false)))
    };
    let send_or_open = |m: Option<Message>| -> Box<dyn Fn(&mut Outbox)> {
        match m {
            Some(m) => Box::new(move |b: &mut Outbox| b.messages.push(m.clone())),
            None => Box::new(toggle(PanelKind::Island, out)),
        }
    };
    // A pop-up takes the island while it lasts.
    if crate::modules::island::hosts_osd(app)
        && let Some(osd) = app.live_osd()
    {
        let content = if let Some(title) = &osd.text {
            let mut r = row()
                .key("osd-text")
                .gap(tok::M)
                .center_cross()
                .child(icon(osd.icon, tok::ICON, s.accent))
                .child(line(title, text::SMALL, theme::SEMIBOLD, s.ink, 320.0));
            if let Some(sub) = &osd.sub {
                r = r.child(line(sub, text::SMALL, theme::MEDIUM, s.ink_dim, 240.0));
            }
            r
        } else {
            level_row(app, osd, false)
        };
        // A pop-up with a card (the volume) grows into it on a click; the wheel on a level
        // changes it, as the keys do.
        let press = if app.expandable() {
            send_or_open(Some(Message::ExpandOsd))
        } else {
            send_or_open(osd.action.clone())
        };
        let pill = shell(content, press);
        return if osd.volume {
            pill.on_scroll(|b, w| {
                let up = crate::modules::kit::lines(w) > 0.0;
                b.messages.push(Message::Ipc(
                    if up { "volume up" } else { "volume down" }.into(),
                ));
            })
        } else {
            pill
        };
    }
    // A flash (something copied) takes the whole island for a moment.
    if let Some(f) = &app.flash {
        let lead = flash_lead(s, f);
        let mut words = row().gap(tok::M).center_cross().child(line(
            &f.title,
            text::SMALL,
            theme::SEMIBOLD,
            s.ink,
            320.0,
        ));
        if !f.detail.is_empty() {
            words = words.child(line(
                &f.detail,
                text::SMALL,
                theme::MEDIUM,
                s.ink_dim,
                320.0,
            ));
        }
        let content = row()
            .key("flash")
            .gap(tok::M)
            .center_cross()
            .child(lead)
            .child(words);
        return shell(content, send_or_open(f.action.clone()));
    }
    let mut content = row().key("main").gap(tok::L).center_cross();
    // A recording under way, where no privacy indicator shows it: a red dot and its time, a
    // click stops it (as iOS keeps a recording in its status bar).
    if !app.config.bar.contains("privacy")
        && app.hypr.screencast
        && app.hypr.recording_pid.is_some()
        && app.hypr.recording.is_some()
    {
        let secs = app
            .hypr
            .recording_since
            .and_then(|t| t.elapsed().ok())
            .map_or(0, |d| d.as_secs());
        let time = format!("{}:{:02}", secs / 60, secs % 60);
        let red = s.fade(theme::in_use::RECORDING);
        content = content.child(part(
            row()
                .key("recording")
                .gap(tok::S)
                .center_cross()
                .child(el().size(8.0, 8.0).radius(tok::FULL).fill(rgba(red)))
                .child(figures(time, text::SMALL, s.ink, theme::MEDIUM))
                .on_press(send(Message::StopRecording)),
        ));
    }
    // A timer, stopwatch or alarm: a quiet live element (its glyph and time), as the recording
    // sits here; the pointer on it, or a click, grows its card out of the island.
    for (w, glyph, time, on) in clock_items(app) {
        let colour = if on { s.ink } else { s.ink_dim };
        // The timer: a small ring of what is left, as the system's rings; the others their glyph.
        let lead = match (w, app.clocks.timer.as_ref()) {
            (crate::clocks::Which::Timer, Some(t)) => el().size(16.0, 16.0).child(
                kestrel_ui::ring(
                    (t.left(crate::clocks::now_ms()) as f32 / t.total.max(1) as f32)
                        .clamp(0.0, 1.0),
                    16.0,
                    2.5,
                    rgba(colour),
                    rgba(s.ink.scale_alpha(tok::TRACK * s.opacity)),
                )
                .key("ring")
                .tones(kestrel_ui::Motion::EaseOut(
                    std::time::Duration::from_secs_f32(crate::motion::secs(tok::COUNTDOWN)),
                )),
            ),
            _ => icon(glyph, tok::ICON_S, colour),
        };
        let mut r = row()
            .key(clock_key(w))
            .gap(tok::S)
            .center_cross()
            .child(lead);
        if let Some(t) = time {
            // Medium beside the time, the one semibold thing at rest.
            r = r.child(figures(
                t,
                text::SMALL,
                if on { s.ink } else { s.ink_dim },
                theme::MEDIUM,
            ));
        }
        content = content.child(part(
            r.on_hover(move |b| b.messages.push(Message::ClockCard(w)))
                .on_press(move |b| b.messages.push(Message::ClockCard(w))),
        ));
    }
    // Music without a bubble of its own: a small round cover and the title, before the time.
    if !app.config.bar.stands_alone("media")
        && let Some(p) = app.media.main()
    {
        content = content.child(part(
            row()
                .key("music")
                .gap(tok::M)
                .center_cross()
                .child(art(s, p, 22.0, 11.0, if p.playing { 1.0 } else { 0.5 }))
                .child(line(
                    &p.title,
                    text::SMALL,
                    theme::MEDIUM,
                    if p.playing { s.ink } else { s.ink_dim },
                    170.0,
                )),
        ));
    }
    let mut time = row().key("time").gap(tok::M).center_cross().child(figures(
        app.time_text(),
        text::BODY,
        s.ink,
        theme::SEMIBOLD,
    ));
    if app.config.clock.date {
        time = time.child(label(
            app.now.format("%a %-d").to_string(),
            text::SMALL,
            s.ink,
        ));
    }
    content = content.child(part(time));
    if let Some(v) = visualiser(app, s) {
        content = content.child(part(v));
    }
    // Notifications live in the island: one glyph (design pick "1a"): the bell-with-a-dot in the
    // accent while unread, a quiet grey bell once seen, a crossed bell in Do not disturb; a
    // click opens them under the island, a right click turns Do not disturb on or off.
    if !app.notifications.is_empty() || app.dnd {
        let (glyph, colour) = if app.dnd {
            (Icon::BellOff, s.ink_dim)
        } else if app.unseen > 0 {
            (Icon::BellDot, s.accent)
        } else {
            (Icon::Bell, s.ink_dim)
        };
        let r = at_island(o);
        // Part of the island, not a pill on it: no fill of its own.
        content = content.child(part(
            el().key("mark")
                .center()
                .radius(tok::FULL)
                .child(icon(glyph, tok::ICON, colour))
                .on_press(send(Message::Toggle(PanelKind::Notifications, out, r)))
                .on_right_press(send(Message::Change(crate::app::Change::Dnd))),
        ));
    }
    if !app.config.bar.stands_alone("weather")
        && let Some(w) = &app.weather
    {
        content = content.child(part(
            row()
                .key("weather")
                .gap(tok::XS)
                .center_cross()
                // The illustrated icon (design pick, 2026-11-22: Meteocons fill in the bar too).
                .child(weather_glyph(w, s))
                .child(label_w(app.temp(w.temp), text::SMALL, s.ink, theme::MEDIUM)),
        ));
    }
    // Grown into a clock's card, the island is its top row: hidden while the card lies over it.
    shell(content, send_or_open(None))
}

/// The timer, stopwatch and alarms as the island shows them at rest: which, its glyph, its
/// time (none for the alarms: their glyph alone, as a phone's status bar shows a set alarm),
/// and whether it runs (paused, it is dimmed).
pub(crate) fn clock_items(app: &App) -> Vec<(crate::clocks::Which, Icon, Option<String>, bool)> {
    use crate::clocks::{Which, left_text, now_ms, span};
    let now = now_ms();
    let c = &app.clocks;
    let mut v = Vec::new();
    if let Some(t) = &c.timer {
        v.push((
            Which::Timer,
            Icon::Hourglass,
            Some(left_text(t.left(now))),
            t.paused.is_none(),
        ));
    }
    if let Some(w) = &c.stopwatch {
        v.push((
            Which::Stopwatch,
            Icon::Timer,
            Some(span(w.elapsed(now))),
            w.paused.is_none(),
        ));
    }
    if !c.alarms.is_empty() {
        v.push((Which::Alarm, Icon::Alarm, None, false));
    }
    v
}

fn clock_key(w: crate::clocks::Which) -> &'static str {
    match w {
        crate::clocks::Which::Timer => "timer",
        crate::clocks::Which::Stopwatch => "stopwatch",
        crate::clocks::Which::Alarm => "alarm",
    }
}
