//! The bar's shared geometry (lanes, pills, workspaces, where panels and banners go) and the
//! overlay surface: the click catcher outside an open panel and the drop-down pop-up when the
//! island does not host it. The bar itself is on kestrel's own core (`shell::core_bar`), as are
//! panels and banners (`render::Panels`).

use crate::app::{App, OSD_WIDTH, TOAST_WIDTH};
use crate::services::hyprland;
use crate::theme::text;
use crate::theme::tok;
use crate::ui::{self};

/// Workspace slot size and spacing in the bar.
pub const SLOT: f32 = 28.0;
/// The pills' top edge: where what grows out of the island (banners, the notifications) starts.
const GROWN_TOP: f32 = 3.0;
/// A colour card's format names' column (`expanded_core`), so the values line up.
const FORMAT_W: f32 = 44.0;

/// Where the island's notification card is on an output `screen_w` wide, as (x, y, width,
/// height): its one source, used to draw it and for its click area (app.rs `sync_surfaces`),
/// so the two can never be in different places again (they were: clicks fell through).
/// `natural` is the card's measured height (app.toast_sheet.natural).
pub fn card_rect(natural: f32, screen_w: f32) -> (f32, f32, f32, f32) {
    (
        ((screen_w - TOAST_WIDTH) / 2.0).round(),
        GROWN_TOP,
        TOAST_WIDTH,
        natural.max(tok::BAR),
    )
}

/// Where the floating pills end (they are `BAR - 6` tall, centred in the bar).
pub const PILL_BOTTOM: f32 = tok::BAR - 3.0;
/// The floating pills' distance from the screen's sides.
pub const PILL_MARGIN: f32 = 8.0;
pub const SLOT_GAP: f32 = 2.0;

/// The workspaces the bar shows: the group of `n` holding `active` (1–5, 6–10, …), as ii does.
/// It used to show every number up to the highest workspace, so one stray workspace 28 put 28
/// slots in the bar.
pub fn group(active: i32, n: u32) -> (i32, usize) {
    let n = n.max(1) as i32;
    (((active.max(1) - 1) / n) * n + 1, n as usize)
}

/// Where scrolling over the workspaces goes from `active` (`step` ±1): through the workspaces
/// with windows and the shown group's slots, wrapping. Never past them: scrolling used to walk on
/// into new empty workspaces without end.
pub fn scroll_target(h: &hyprland::State, active: i32, n: u32, step: i32) -> i32 {
    let (first, count) = group(active, n);
    let mut ids: Vec<i32> = h
        .workspaces
        .iter()
        .filter(|w| w.id > 0 && w.windows > 0)
        .map(|w| w.id)
        .chain(first..first + count as i32)
        .collect();
    ids.sort_unstable();
    ids.dedup();
    let at = ids.iter().position(|&i| i == active).unwrap_or(0) as i32;
    let len = ids.len() as i32;
    ids[(at + step).rem_euclid(len) as usize]
}

/// Where an open panel stands and how wide it is now: its content's current width, centred on
/// where it opened, never past the screen's edges.
pub(crate) fn panel_span(app: &App, p: &crate::app::Panel, screen_w: f32, edge: f32) -> (f32, f32) {
    let w = p.kind.width_for(app).min(screen_w - 2.0 * edge);
    let centre = p.x + p.w / 2.0;
    let x = (centre - w / 2.0).clamp(edge, (screen_w - edge - w).max(edge));
    (x.round(), w)
}

/// The drop-down pop-up on kestrel's own core (its card is `App::sync_osd_surface`'s): a level
/// (icon, bar, value) or an event (icon, title, a line under it). None when there is none to
/// show here (the island hosts it, or none is up).
/// The island's pop-up grown into its card, as one object: its top row is the pill itself (the
/// same icon, the one level, its value; a screenshot's picture and words), the rest below it
/// (the outputs the volume can play on; a screenshot large with what can be done with it,
/// through its entry in the notification list). The pill hides while its card shows
/// (`modules::island`), and the card grows out of it and back (`App::sync_expanded_surface`).
/// The pointer on it holds it (`App::hold_card`).
pub(crate) fn expanded_core(app: &App) -> Option<crate::ui::core::View> {
    use crate::app::{FlashCard, Message};
    use crate::modules::kit::{PILL_H, figures, icon, line};
    use crate::theme;
    use crate::ui::control::Kind;
    use crate::ui::core::{label, pill, rgba, send};
    use kestrel_ui::{col, row};
    let s = app.scheme;
    let width = app.card_width();
    let inner = width - 2.0 * tok::L;
    let button = |name: &str, m: Message, k: Kind| {
        let ink = if k == Kind::Danger {
            s.on_accent
        } else {
            s.ink
        };
        pill(s, label(name.to_string(), text::SMALL, ink), k).on_press(send(m))
    };
    // Buttons centred under what the card shows.
    let centred = || row().w_full().center().gap(tok::S);
    let volume = app.live_osd().filter(|o| o.volume);
    let (head, body) = if let Some(o) = volume {
        // The pill's own row, live (dragged, the icon muting), then the outputs.
        let head = row()
            .key("head")
            .w_full()
            .h(PILL_H)
            .center()
            .child(crate::modules::island::level_row(app, o, true));
        let (_, cx) = crate::panels::cx::of(app);
        let body = crate::panels::control::sound::output_core(&cx, inner, false, false);
        (head, body)
    } else if let Some((f, card)) = app
        .flash
        .as_ref()
        .and_then(|f| f.card.as_ref().map(|c| (f, c)))
    {
        // The pill's own row on top, as the island shows it.
        let lead = crate::modules::island::flash_lead(s, f);
        let mut words = row().gap(tok::M).center_cross().child(line(
            &f.title,
            text::SMALL,
            theme::SEMIBOLD,
            s.ink,
            inner,
        ));
        if !f.detail.is_empty() {
            words = words.child(line(
                &f.detail,
                text::SMALL,
                theme::MEDIUM,
                s.ink_dim,
                inner,
            ));
        }
        let head = row()
            .key("head")
            .w_full()
            .h(PILL_H)
            .gap(tok::M)
            .center()
            .child(lead)
            .child(words);
        let body = match card {
            FlashCard::Shot {
                note,
                file,
                saved,
                preview,
            } => {
                let mut c = col().w_full().gap(tok::M);
                if let Some(p) = preview {
                    let h = inner * p.height() as f32 / p.width().max(1) as f32;
                    c = c.child(
                        kestrel_ui::image(p.clone())
                            .size(inner, h)
                            .radius(tok::R_ROW())
                            .opacity(s.opacity),
                    );
                }
                let act = |key: String, name: &str| {
                    let m = Message::Panel(crate::panels::Message::Notifications(
                        crate::panels::notifications::Message::Action(*note, key),
                    ));
                    button(name, m, Kind::Tonal)
                };
                let mut buttons = centred()
                    .child(act(format!("kestrel-open:{file}"), "Open"))
                    .child(act(format!("kestrel-copy:{file}"), "Copy"));
                if !saved {
                    buttons = buttons.child(act(format!("kestrel-save:{file}"), "Save"));
                }
                c.child(buttons)
            }
            FlashCard::Copied { text: t } => {
                let first: Vec<&str> = t.lines().filter(|l| !l.trim().is_empty()).take(3).collect();
                // What was copied, as a block of its own (the screenshot's picture's place):
                // loose lines under a centred title read as part of the card's chrome.
                let mut c = col()
                    .w_full()
                    .padding(tok::M, tok::M)
                    .gap(tok::XS)
                    .radius(tok::R_ROW())
                    .fill(rgba(s.ink.scale_alpha(tok::FILL)));
                for l in first {
                    c = c.child(line(
                        l.trim(),
                        text::SMALL,
                        theme::MEDIUM,
                        s.ink,
                        inner - 2.0 * tok::M,
                    ));
                }
                col()
                    .w_full()
                    .gap(tok::M)
                    .child(c)
                    .child(centred().child(button(
                        "Clipboard history",
                        Message::Ipc("toggle clipboard".into()),
                        Kind::Tonal,
                    )))
            }
            FlashCard::Colour { rgb } => {
                // The colour large (the screenshot's picture's place), then each format a row:
                // a click copies it, the one copied last ticked.
                let swatch = kestrel_ui::el()
                    .w_full()
                    .h(tok::H_ROW2)
                    .radius(tok::R_ROW())
                    .fill(rgba(crate::panels::picker::colour::color(*rgb)))
                    .border(tok::HAIR, rgba(s.line));
                let mut rows = col().w_full();
                for (name, value) in crate::panels::picker::colour::formats(*rgb) {
                    let copied = value == f.detail;
                    let r = row()
                        .key(name)
                        .w_full()
                        .h(tok::H_SMALL)
                        .padding(tok::M, tok::NONE)
                        .gap(tok::M)
                        .center_cross()
                        .radius(tok::R_CONTROL())
                        .child(kestrel_ui::el().w(FORMAT_W).child(label(
                            name.to_string(),
                            text::CAPTION,
                            s.ink_dim,
                        )))
                        .child(kestrel_ui::el().grow().child(figures(
                            value.clone(),
                            text::SMALL,
                            s.ink,
                            theme::MEDIUM,
                        )))
                        .child(icon(
                            if copied {
                                crate::ui::Icon::Check
                            } else {
                                crate::ui::Icon::Clipboard
                            },
                            tok::ICON_S,
                            if copied { s.accent } else { s.ink_dim },
                        ));
                    rows = rows.child(
                        crate::ui::core::kind(r, s, Kind::Ghost)
                            .on_press(send(Message::CopyColour(*rgb, value))),
                    );
                }
                col().w_full().gap(tok::M).child(swatch).child(rows)
            }
            FlashCard::Recording => {
                let secs = app
                    .hypr
                    .recording_since
                    .and_then(|t| t.elapsed().ok())
                    .map_or(0, |d| d.as_secs());
                col()
                    .w_full()
                    .gap(tok::M)
                    .child(centred().child(figures(
                        format!("{}:{:02}", secs / 60, secs % 60),
                        text::HEADING,
                        s.ink,
                        theme::SEMIBOLD,
                    )))
                    .child(centred().child(button("Stop", Message::StopRecording, Kind::Danger)))
            }
        };
        (head, body)
    } else {
        // At rest: the timer, stopwatch or alarms the pointer went on.
        clock_card(app, app.clock_card.filter(|_| app.expandable())?, inner)?
    };
    Some(
        col()
            .key("expanded")
            .w(width)
            .pad(tok::L, tok::NONE, tok::L, tok::L)
            .gap(tok::S)
            .child(head)
            .child({
                // It waits for the card to be over half open, then fades in settling 4 px down
                // into its place (the content of a shape that grows moves as a second track,
                // after the shape: the Dynamic Island's, macOS popovers').
                let secs = |t: f32| std::time::Duration::from_secs_f32(crate::motion::secs(t));
                body.key(crate::render::CARD_BODY)
                    .away(kestrel_ui::Away::FADE.rise(-tok::XS))
                    .enter(
                        kestrel_scene::Motion::EaseOut(secs(tok::CARD_BODY_IN))
                            .after(secs(tok::CARD_BODY_WAIT)),
                    )
            })
            .on_hover(|b| b.messages.push(Message::CardHover(true)))
            .on_leave(|b| b.messages.push(Message::CardHover(false))),
    )
}

/// The timer's ring in its card, and the card's round buttons.
const CLOCK_RING: f32 = 132.0;
const CLOCK_BUTTON: f32 = 40.0;

/// A timer's, the stopwatch's or the alarms' card (`expanded_core`): its row from the island on
/// top (its glyph and name), its time large, and what can be done with it (Pause or Resume,
/// Lap, Cancel) centred under it, as the recording's card shows its time and Stop.
fn clock_card(
    app: &App,
    w: crate::clocks::Which,
    inner: f32,
) -> Option<(crate::ui::core::View, crate::ui::core::View)> {
    use crate::app::Message;
    use crate::clocks::{Ask, Which, clock_text, left_text, now_ms, span, words};
    use crate::modules::kit::{PILL_H, figures, icon, line};
    use crate::theme;
    use crate::ui::Icon;
    use crate::ui::control::Kind;
    use crate::ui::core::send;
    use kestrel_ui::{col, row};
    let s = app.scheme;
    let now = now_ms();
    let c = &app.clocks;
    let twelve = app.config.clock.format == crate::config::ClockFormat::H12;
    // Round icon buttons, as a phone's timer has them: the main one (pause, resume) in the
    // ink, the others quiet.
    let button = |name: &str, ask: Ask, k: Kind| {
        let i = match name {
            "Pause" => Icon::Pause,
            "Resume" => Icon::Play,
            "Lap" => Icon::Timer,
            _ => Icon::X,
        };
        let (fill, ink) = if k == Kind::Primary {
            (s.ink, s.base)
        } else {
            (s.ink.scale_alpha(tok::FILL_STRONG * s.opacity), s.ink)
        };
        kestrel_ui::el()
            .size(CLOCK_BUTTON, CLOCK_BUTTON)
            .center()
            .radius(tok::FULL)
            .fill(crate::ui::core::rgba(fill))
            .child(icon(i, tok::ICON, ink))
            .on_press(send(Message::Clock(ask)))
    };
    let pause = |running: bool| {
        if running {
            button("Pause", Ask::Pause(w), Kind::Primary)
        } else {
            button("Resume", Ask::Resume(w), Kind::Primary)
        }
    };
    // How much of a timer is left, for its ring (the stopwatch and alarms have none).
    let fraction = match w {
        Which::Timer => c
            .timer
            .as_ref()
            .map(|t| t.left(now) as f32 / t.total.max(1) as f32),
        _ => None,
    };
    // (glyph, name, what it was set for, its time, whether it runs, its buttons, lines under)
    let (glyph, name, sub, time, on, buttons, below): (Icon, &str, String, String, bool, _, _) =
        match w {
            Which::Timer => {
                let t = c.timer.as_ref()?;
                let on = t.paused.is_none();
                (
                    Icon::Hourglass,
                    "Timer",
                    words(t.total),
                    left_text(t.left(now)),
                    on,
                    vec![pause(on), button("Cancel", Ask::Cancel(w), Kind::Tonal)],
                    Vec::new(),
                )
            }
            Which::Stopwatch => {
                let sw = c.stopwatch.as_ref()?;
                let on = sw.paused.is_none();
                let mut b = Vec::new();
                if on {
                    b.push(button("Lap", Ask::Lap, Kind::Tonal));
                }
                b.push(pause(on));
                b.push(button("Cancel", Ask::Cancel(w), Kind::Tonal));
                // The last laps, newest first: each lap's own time.
                let laps: Vec<String> = sw
                    .laps
                    .iter()
                    .enumerate()
                    .rev()
                    .take(3)
                    .map(|(i, at)| {
                        let from = if i == 0 { 0 } else { sw.laps[i - 1] };
                        format!("Lap {}  {}", i + 1, span(at - from))
                    })
                    .collect();
                (
                    Icon::Timer,
                    "Stopwatch",
                    String::new(),
                    span(sw.elapsed(now)),
                    on,
                    b,
                    laps,
                )
            }
            Which::Alarm => {
                let first = c.alarms.first()?;
                let then: Vec<String> = c
                    .alarms
                    .iter()
                    .skip(1)
                    .map(|a| clock_text(a.at, twelve))
                    .collect();
                (
                    Icon::Alarm,
                    "Alarm",
                    String::new(),
                    clock_text(first.at, twelve),
                    true,
                    vec![button("Cancel", Ask::Cancel(w), Kind::Tonal)],
                    if then.is_empty() {
                        Vec::new()
                    } else {
                        vec![format!("Then {}", then.join(" \u{b7} "))]
                    },
                )
            }
        };
    let mut words_row = row().gap(tok::M).center_cross().child(line(
        name,
        text::SMALL,
        theme::SEMIBOLD,
        s.ink,
        inner,
    ));
    if !sub.is_empty() {
        words_row = words_row.child(line(&sub, text::SMALL, theme::MEDIUM, s.ink_dim, inner));
    }
    let head = row()
        .key("head")
        .w_full()
        .h(PILL_H)
        .gap(tok::M)
        .center()
        .child(icon(glyph, tok::ICON_S, s.ink_dim))
        .child(words_row);
    let digits = figures(
        time,
        text::DISPLAY,
        if on { s.ink } else { s.ink_dim },
        theme::SEMIBOLD,
    );
    let big = match fraction {
        Some(f) => kestrel_ui::el()
            .size(CLOCK_RING, CLOCK_RING)
            .center()
            .child(
                kestrel_ui::ring(
                    f.clamp(0.0, 1.0),
                    CLOCK_RING,
                    4.0,
                    crate::ui::core::rgba(if on { s.ink } else { s.ink_dim }),
                    crate::ui::core::rgba(s.ink.scale_alpha(tok::TRACK * s.opacity)),
                )
                .key("ring")
                .tones(kestrel_ui::Motion::EaseOut(
                    std::time::Duration::from_secs_f32(crate::motion::secs(tok::COUNTDOWN)),
                )),
            )
            .child(kestrel_ui::el().layer().center().child(digits)),
        None => digits,
    };
    let mut body = col()
        .w_full()
        .gap(tok::L)
        .child(row().w_full().center().child(big));
    // The lines under the time (laps, later alarms) read as one block.
    if !below.is_empty() {
        body = body.child(
            col()
                .w_full()
                .gap(tok::XS)
                .children(below.into_iter().map(|l| {
                    row()
                        .w_full()
                        .center()
                        .child(figures(l, text::SMALL, s.ink_dim, theme::MEDIUM))
                })),
        );
    }
    let body = body.child(row().w_full().center().gap(tok::XL).children(buttons));
    Some((head, body))
}

pub fn osd_core(app: &App) -> Option<crate::ui::core::View> {
    use crate::modules::kit::{icon, label, label_w, level_bar};
    use kestrel_ui::{col, el, row};
    const PAD: f32 = tok::XL;
    if crate::modules::island::hosts_osd(app) {
        return app.osd_expanded.then(|| expanded_core(app)).flatten();
    }
    let osd = app.osd.as_ref()?;
    let s = app.scheme;
    let body = if let Some(t) = &osd.text {
        // Beside the icon and its gap; the line under the title too (an error said there,
        // a screenshot's, ran out of the card uncut).
        let words_w = OSD_WIDTH - 2.0 * PAD - tok::ICON_M - tok::L;
        let mut words = col().gap(tok::XXS).child(label_w(
            ui::fit(t, text::BODY, words_w),
            text::BODY,
            s.ink,
            crate::theme::MEDIUM,
        ));
        if let Some(sub) = &osd.sub {
            words = words.child(label(
                ui::fit(sub, text::SMALL, words_w),
                text::SMALL,
                s.ink_dim,
            ));
        }
        row()
            .key("event")
            .w_full()
            .gap(tok::L)
            .center()
            .child(icon(osd.icon, tok::ICON_M, s.ink))
            .child(words)
    } else {
        const VALUE_W: f32 = 30.0;
        let track_w = OSD_WIDTH - 2.0 * PAD - tok::ICON_M - VALUE_W - 2.0 * tok::L;
        // The number says the real level (a boosted volume reads 120); a volume that may go
        // past 100 % runs the track to the maximum, the part past 100 % red.
        let top = if osd.volume {
            (app.config.sound.max as f32 / 100.0).max(1.0)
        } else {
            1.0
        };
        let level = row()
            .key("level")
            .w_full()
            .gap(tok::L)
            .center_cross()
            .child(icon(osd.icon, tok::ICON_M, s.ink))
            .child(level_bar(s, osd.value, top, track_w, 22.0))
            .child(el().w(VALUE_W).end().child(crate::ui::core::figures(
                format!("{:.0}", osd.value * 100.0),
                text::SMALL,
                s.ink,
                crate::theme::MEDIUM,
            )));
        // What the level is of (the output a volume plays on), above it.
        match &osd.sub {
            Some(of) => col()
                .gap(tok::S)
                .child(label(
                    ui::fit(of, text::SMALL, OSD_WIDTH - 2.0 * PAD),
                    text::SMALL,
                    s.ink_dim,
                ))
                .child(level),
            None => level,
        }
    };
    Some(el().w(OSD_WIDTH).padding(PAD, tok::L).child(body))
}
