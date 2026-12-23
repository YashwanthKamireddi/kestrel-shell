//! Capture: a screenshot or a recording of a region, a window or the whole screen, or the text
//! or QR code in a part of the screen (Windows' Snipping Tool's text actions), now or after a
//! few seconds. A mode, not a panel (DESIGN-v2 §2.2, decision D7): one strip, as macOS's
//! screenshot toolbar (Cmd+Shift+5) and CleanShot's, in the kit's controls: what it takes, of
//! what, its options, and the one primary that takes it. The options (the timer; a recording's
//! sound and its shortcuts shown on screen, as macOS's Options menu holds its timer and its
//! microphone) open under the strip; one that is not its default (a timer, a recording's
//! sound, the microphone above all) shows as a chip on the strip, never applied unseen. A
//! recording can show the shortcuts pressed on screen (as
//! macOS's screenshot options show mouse clicks: `shell::keys`). Opened with `kestrel toggle
//! capture` (and Command's Screenshot rows). The panel closes first, so it is never in the
//! picture; the captures are the same as the keyboard shortcuts' (`kestrel screenshot …`,
//! `kestrel record …`), so kestrel's own "Screenshot copied" and recording pill follow as
//! usual. A timer counts down where you can see it (the pop-up under the bar: 3, 2, 1, gone
//! before the capture). Recordings take sound from nothing, the computer (what is playing) or
//! the microphone, the same for a region, a window or the screen. A scrolling capture
//! (CleanShot's, DMS's) takes a region chosen next while the user scrolls it, joined into one tall
//! picture (`app::floating`, `services::screenshot::scrolling`); a picture can be pinned on
//! top from its card. Those, and its own surfaces, are the app's (`App::capture_message`).
#![deny(clippy::disallowed_methods)]

pub use crate::api::names::Sound;
use crate::theme::{Height, Ink, Role, Space, Surface};
use crate::ui::{self, Icon, Kit, Seg, Shape};
use kestrel_runtime::Task;

/// One strip: what it takes, of what, its options and the primary side by side, with room.
pub const WIDTH: f32 = crate::theme::tok::PANEL_XL;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum What {
    #[default]
    Region,
    Window,
    Screen,
}

/// What it takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Screenshot,
    Record,
    /// The text in a part of the screen, read and copied (`kestrel pick text`).
    Text,
    /// The QR code in a part of the screen, read and copied (`kestrel pick qr`).
    Qr,
    /// A region followed while the user scrolls it, joined into one tall screenshot.
    Scroll,
}

#[derive(Default)]
pub struct State {
    pub what: What,
    pub mode: Mode,
    /// Seconds to wait first.
    pub delay: u32,
    pub sound: Sound,
    /// The options shown under the strip.
    options: bool,
    /// Seconds left of a countdown under way.
    left: u32,
    /// Which countdown is the current one: Go again (from the panel reopened meanwhile)
    /// starts a new one, and the old one's seconds stop counting (two ran side by side,
    /// twice as fast, and both ended in a capture).
    countdown: u32,
    /// The text last read off the screen (`kestrel pick text`) and when: its copied card
    /// carries it whole, for Send (`App::read_for_card`).
    pub read: Option<(std::time::Instant, std::sync::Arc<str>)>,
    /// The screenshot card whose More is open (its notification's id).
    pub more: Option<u32>,
}

#[derive(Clone, Debug)]
pub enum Message {
    What(What),
    Mode(Mode),
    Delay(u32),
    Sound(Sound),
    /// The options shown or put away.
    Options,
    Go,
    /// A second of countdown `n` has passed.
    Tick(u32),
    // What the app does itself (`App::capture_message`): its surfaces, files and threads.
    /// The region to follow is to be chosen (the strip's Go in Scroll).
    ScrollPick,
    /// The region chosen on a screen (its name, the part, the screen's logical size): the
    /// scrolling capture starts.
    ScrollStart(String, crate::panels::picker::Area, (f32, f32)),
    /// How scrolling capture `n` goes.
    Scrolled(u64, crate::services::screenshot::Scrolled),
    /// The scrolling capture's Save and Cancel.
    ScrollSave,
    ScrollCancel,
    /// A picture file pinned on top (the screenshot card's Pin).
    Pin(String),
    /// Its picture read, or why not.
    Pinned(Read),
    /// Pin `n`: closed; its pointer passing through to what is under it, switched.
    Unpin(u64),
    PassThrough(u64),
    /// Text a card carries (the text read off the screen, a screenshot's path) to an agent:
    /// Command opened with it, a row for each agent's pane; refused while the session is
    /// locked or the screen shared.
    Send(std::sync::Arc<str>),
    /// The screenshot card `n`'s other actions (More), shown or put away.
    More(u32),
}

/// A picture file read for a pin: the file, and its picture or why not.
#[derive(Clone)]
pub struct Read(pub String, pub Result<crate::ui::Picture, String>);

impl std::fmt::Debug for Read {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let got = self
            .1
            .as_ref()
            .map(|p| (p.width(), p.height()))
            .map_err(String::as_str);
        write!(f, "Read({}, {got:?})", self.0)
    }
}

type Act = super::action::Action<Message>;

/// Takes the capture once Hyprland shows no kestrel panel any more (`Act::CloseThenDo`:
/// the capture panel, or the countdown's card where the bar has no island), so it is never in
/// the picture. Kestrel's own (app/capture.rs): the whole screen at once, a region or a window
/// chosen on the screen's frozen picture (`panels::picker`).
fn run(st: &State) -> Act {
    use crate::api::{Area, Command, Pick};
    let area = match st.what {
        What::Region => Area::Region,
        What::Window => Area::Window,
        What::Screen => Area::Screen,
    };
    Act::CloseThenDo(match st.mode {
        Mode::Record => Command::Record {
            area,
            sound: st.sound,
        },
        Mode::Screenshot => Command::Screenshot { area, copy: false },
        Mode::Text => Command::Pick(Pick::Text),
        Mode::Qr => Command::Pick(Pick::Qr),
        // The app's own: it closes the panel before the picker opens (`App::pick`).
        Mode::Scroll => return Act::Run(Task::done(Message::ScrollPick)),
    })
}

fn second(n: u32) -> Act {
    Act::Run(Task::perform(
        tokio::time::sleep(std::time::Duration::from_secs(1)),
        move |()| Message::Tick(n),
    ))
}

/// The countdown's number, where the OSD shows.
fn show_left(st: &State) -> Act {
    let what = match st.mode {
        Mode::Record => "Recording",
        Mode::Screenshot => "Screenshot",
        Mode::Text => "Text",
        Mode::Qr => "QR code",
        Mode::Scroll => "Scrolling capture",
    };
    Act::Notice(Icon::Timer, format!("{what} in {}", st.left))
}

pub fn update(st: &mut State, m: Message) -> Act {
    match m {
        Message::What(w) => st.what = w,
        Message::Mode(m) => st.mode = m,
        Message::Delay(d) => st.delay = d,
        Message::Sound(v) => st.sound = v,
        Message::Options => st.options = !st.options,
        Message::Go => {
            // The next opening starts as a strip again.
            st.options = false;
            st.countdown = st.countdown.wrapping_add(1);
            if st.delay == 0 {
                return run(st);
            }
            st.left = st.delay;
            // The panel goes first (its closing must not hide the first number).
            return Act::Close.and(Act::Run(Task::done(Message::Tick(st.countdown))));
        }
        Message::Tick(n) if n != st.countdown => {}
        Message::Tick(n) => {
            // After "1" has had its second: the number goes, then the capture.
            if st.left == 0 {
                return Act::HideNotice.and(run(st));
            }
            let shown = show_left(st);
            st.left -= 1;
            return shown.and(second(n));
        }
        // The app's own (`App::capture_message` takes them first).
        Message::ScrollPick
        | Message::ScrollStart(..)
        | Message::Scrolled(..)
        | Message::ScrollSave
        | Message::ScrollCancel
        | Message::Pin(_)
        | Message::Pinned(_)
        | Message::Unpin(_)
        | Message::PassThrough(_)
        | Message::Send(_)
        | Message::More(_) => {}
    }
    Act::None
}

/// The strip: what it takes and of what (the kit's segmented controls), its options, then the
/// primary at the trailing end; the options under it when shown. Enter takes it (`key`, as the
/// core passes on keys it does not use).
pub fn core_view(
    p: &crate::panels::State,
    cx: &crate::panels::cx::Cx<'_>,
) -> crate::ui::core::View {
    use crate::ui::control::Kind;
    use crate::ui::core::{self as k, rgba};
    use kestrel_ui::el;
    let st = &p.capture;
    let s = cx.scheme;
    let msg = super::Message::Capture;
    let modes = [
        (Mode::Screenshot, "Screenshot"),
        (Mode::Record, "Record"),
        (Mode::Text, "Text"),
        (Mode::Qr, "QR code"),
        (Mode::Scroll, "Scroll"),
    ];
    let whats = [
        (What::Region, Icon::Crop, "Region"),
        (What::Window, Icon::AppWindow, "Window"),
        (What::Screen, Icon::Monitor, "Screen"),
    ];
    // Text and codes are read from a part of the screen, and a scrolling capture follows one,
    // drawn over it next: no choice of what.
    let has_what = !matches!(st.mode, Mode::Text | Mode::Qr | Mode::Scroll);
    // macOS's screenshot toolbar's own words for its one button ("Capture", "Record").
    let verb = match st.mode {
        Mode::Record => "Record",
        Mode::Screenshot | Mode::Scroll => "Capture",
        Mode::Text => "Copy text",
        Mode::Qr => "Read QR code",
    };
    // What the options hold that is not the default is on the strip itself, so a timer or a
    // recording's sound (the microphone above all) is never applied unseen.
    let chips = set_options(st);
    // The strip is measured, never guessed: the chips stand on their own while they fit, else
    // they go into the Options button's words ("Options · 10 s · Mic"), else into its glyphs;
    // the microphone is always there in one of them.
    let room = WIDTH - 2.0 * Surface::Panel.inset().px();
    let what_w = if has_what {
        whats
            .iter()
            .map(|(_, _, w)| seg_width(true, w))
            .sum::<f32>()
            + Space::Group.px()
    } else {
        0.0
    };
    let fixed = modes.iter().map(|(_, w)| seg_width(false, w)).sum::<f32>()
        + what_w
        + primary_width(verb)
        + 3.0 * Space::Group.px();
    let fit = [Fold::Apart, Fold::Words, Fold::Glyphs]
        .into_iter()
        .find(|f| fixed + options_width(&chips, *f) <= room)
        .unwrap_or(Fold::Glyphs);
    let mode = ui::segments(
        s,
        Height::Control,
        modes
            .into_iter()
            .map(|(m, name)| {
                (
                    Seg::Words(name.to_string()),
                    st.mode == m,
                    msg(Message::Mode(m)),
                )
            })
            .collect(),
    )
    .key("mode");
    let what = has_what.then(|| {
        ui::segments(
            s,
            Height::Control,
            whats
                .into_iter()
                .map(|(w, i, name)| {
                    (
                        Seg::Both(i, name.to_string()),
                        st.what == w,
                        msg(Message::What(w)),
                    )
                })
                .collect(),
        )
        .key("what")
    });
    let chevron = ui::icon(
        s,
        if st.options {
            Icon::ChevronUp
        } else {
            Icon::ChevronDown
        },
        Role::Body,
        Ink::Secondary,
    );
    let mut label = ui::row(Space::Tight)
        .key("options")
        .tall(Height::Control)
        .inset(Space::Inset, Space::None)
        .center_cross()
        .shaped(Shape::Sized(Height::Control));
    match fit {
        Fold::Apart => label = label.child(ui::text(s, "Options", Role::Body, Ink::Primary)),
        Fold::Words => {
            let words = std::iter::once("Options")
                .chain(chips.iter().map(|c| c.short.as_str()))
                .collect::<Vec<_>>()
                .join(" · ");
            label = label.child(ui::text(s, words, Role::Body, Ink::Primary));
        }
        Fold::Glyphs => {
            for c in &chips {
                for &i in &c.glyphs {
                    label = label.child(ui::icon(s, i, Role::Body, Ink::Primary));
                }
                if let Some(v) = &c.value {
                    label = label.child(ui::text(s, v.clone(), Role::Body, Ink::Primary));
                }
            }
        }
    }
    // Chosen while it holds a choice that is not its default, as the chips are.
    let folded = fit != Fold::Apart && !chips.is_empty();
    let options = k::kind(
        label.child(chevron),
        s,
        if st.options || folded {
            Kind::Chosen
        } else {
            Kind::Ghost
        },
    )
    .border(
        crate::theme::tok::HAIR,
        rgba(s.ink.scale_alpha(crate::theme::tok::OUTLINE)),
    )
    .on_press(k::send(msg(Message::Options)));
    let apart: Vec<crate::ui::core::View> = if fit == Fold::Apart {
        chips
            .iter()
            .map(|c| {
                k::kind(
                    ui::row(Space::Tight)
                        .key(c.key)
                        .tall(Height::Control)
                        .inset(Space::Inset, Space::None)
                        .center_cross()
                        .shaped(Shape::Sized(Height::Control))
                        .child(ui::icon(s, c.glyphs[0], Role::Body, Ink::Primary))
                        .child(ui::text(s, c.long.clone(), Role::Body, Ink::Primary)),
                    s,
                    Kind::Chosen,
                )
                .on_press(k::send(msg(Message::Options)))
            })
            .collect()
    } else {
        Vec::new()
    };
    let strip = ui::row(Space::Group)
        .key("strip")
        .w_full()
        .center_cross()
        .child(mode)
        .children(what)
        .child(
            ui::row(Space::Related)
                .center_cross()
                .children(apart)
                .child(options),
        )
        .child(el().grow())
        .child(ui::primary(s, verb, true, true, msg(Message::Go)));
    let pad = Surface::Panel.inset();
    let mut view = ui::stack(Space::None)
        .w_full()
        .child(el().w_full().inset(pad, pad).child(strip));
    if st.options {
        view = view
            .child(k::rule(s).key("options-rule"))
            .child(options_view(p, cx).key("options-body"));
    }
    view
}

/// One option set away from its default, as the strip shows it.
struct SetOption {
    key: &'static str,
    /// Its glyphs (the computer's sound with the microphone has both).
    glyphs: Vec<Icon>,
    /// Its words standing alone, and within the Options button's words.
    long: String,
    short: String,
    /// What follows its glyphs when they stand for it (a timer's time).
    value: Option<String>,
}

/// The options that are not their default: the timer, and a recording's sound.
fn set_options(st: &State) -> Vec<SetOption> {
    let mut v = Vec::new();
    if st.delay > 0 {
        let span = ui::fmt::span(std::time::Duration::from_secs(u64::from(st.delay)))
            .as_str()
            .to_string();
        v.push(SetOption {
            key: "timer-chip",
            glyphs: vec![Icon::Timer],
            long: span.clone(),
            short: span.clone(),
            value: Some(span),
        });
    }
    let sound = match (st.mode, st.sound) {
        (Mode::Record, Sound::Microphone) => Some((vec![Icon::Mic], "Microphone", "Mic")),
        (Mode::Record, Sound::Both) => Some((
            vec![Icon::Mic, Icon::Volume2],
            "Computer and microphone",
            "Computer and mic",
        )),
        (Mode::Record, Sound::Computer) => {
            Some((vec![Icon::Volume2], "Computer sound", "Computer"))
        }
        _ => None,
    };
    if let Some((glyphs, long, short)) = sound {
        v.push(SetOption {
            key: "sound-chip",
            glyphs,
            long: long.into(),
            short: short.into(),
            value: None,
        });
    }
    v
}

/// How the set options stand on the strip: as chips of their own, in the Options button's
/// words, or in its glyphs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fold {
    Apart,
    Words,
    Glyphs,
}

/// How wide `words` are set in `role`: measured with the shell's fonts, as they are drawn;
/// before the fonts are read, an estimate (0.56 em a character, as `ui::fit`'s).
pub fn words_width(words: &str, role: Role) -> f32 {
    let run = crate::theme::text::run(words, role.size(), role.weight());
    let w = kestrel_scene::text::measure(&run).0;
    if w <= 0.0 && !words.is_empty() {
        return words.chars().count() as f32 * role.size() * 0.56;
    }
    w.ceil()
}

/// A segment's width (`ui::segments`): its words, with its glyph when `glyph`, `Related` in.
fn seg_width(glyph: bool, words: &str) -> f32 {
    let g = if glyph {
        Role::Body.icon() + Space::Tight.px()
    } else {
        0.0
    };
    2.0 * Space::Related.px() + g + words_width(words, Role::Body)
}

/// The primary button's width (`ui::primary`): its words and its ↵, `Inset` in.
fn primary_width(verb: &str) -> f32 {
    2.0 * Space::Inset.px()
        + words_width(verb, Role::BodyStrong)
        + Space::Related.px()
        + words_width("\u{21b5}", Role::Caption)
}

/// The Options button with the chips beside it, as `fold` sets them.
fn options_width(chips: &[SetOption], fold: Fold) -> f32 {
    let tight = Space::Tight.px();
    let button = |content: f32| 2.0 * Space::Inset.px() + content + tight + Role::Body.icon();
    match fold {
        Fold::Apart => {
            chips
                .iter()
                .map(|c| {
                    2.0 * Space::Inset.px()
                        + Role::Body.icon()
                        + tight
                        + words_width(&c.long, Role::Body)
                        + Space::Related.px()
                })
                .sum::<f32>()
                + button(words_width("Options", Role::Body))
        }
        Fold::Words => {
            let words = std::iter::once("Options")
                .chain(chips.iter().map(|c| c.short.as_str()))
                .collect::<Vec<_>>()
                .join(" · ");
            button(words_width(&words, Role::Body))
        }
        Fold::Glyphs => {
            let parts: Vec<f32> = chips
                .iter()
                .flat_map(|c| {
                    c.glyphs
                        .iter()
                        .map(|_| Role::Body.icon())
                        .chain(c.value.as_deref().map(|v| words_width(v, Role::Body)))
                        .collect::<Vec<_>>()
                })
                .collect();
            let gaps = (parts.len() as f32 - 1.0).max(0.0) * tight;
            button(parts.iter().sum::<f32>() + gaps)
        }
    }
}

/// The options, one row each: its name, and its control at the end.
fn options_view(p: &crate::panels::State, cx: &crate::panels::cx::Cx<'_>) -> crate::ui::core::View {
    use crate::panels::Message as Msg;
    use crate::ui::core as k;
    use kestrel_ui::el;
    let st = &p.capture;
    let s = cx.scheme;
    let msg = super::Message::Capture;
    let line = |key: &str, name: &str, control: crate::ui::core::View| {
        ui::row(Space::Inset)
            .key(key)
            .w_full()
            .tall(Height::Row)
            .center_cross()
            .child(
                el().grow()
                    .child(ui::text_cut(s, name, Role::Body, Ink::Primary)),
            )
            .child(control)
    };
    let delay = |d: u32| {
        if d == 0 {
            "Now".to_string()
        } else {
            ui::fmt::span(std::time::Duration::from_secs(u64::from(d)))
                .as_str()
                .to_string()
        }
    };
    let mut rows = vec![line(
        "timer",
        "Timer",
        ui::segments(
            s,
            Height::Small,
            [0u32, 3, 5, 10]
                .into_iter()
                .map(|d| (Seg::Words(delay(d)), st.delay == d, msg(Message::Delay(d))))
                .collect(),
        ),
    )];
    if st.mode == Mode::Record {
        rows.push(line(
            "sound",
            "Sound",
            ui::segments(
                s,
                Height::Small,
                [
                    (Sound::None, "No sound"),
                    (Sound::Computer, "Computer"),
                    (Sound::Microphone, "Microphone"),
                    (Sound::Both, "Both"),
                ]
                .into_iter()
                .map(|(v, name)| {
                    (
                        Seg::Words(name.to_string()),
                        st.sound == v,
                        msg(Message::Sound(v)),
                    )
                })
                .collect(),
            ),
        ));
        // A recording can show the shortcuts pressed (`shell::keys`), as macOS's screenshot
        // options show mouse clicks; on until turned off here (or `kestrel keys`).
        rows.push(line(
            "keys",
            "Show shortcuts pressed",
            k::switch(
                s,
                cx.keys_on,
                "keys-switch",
                k::send(Msg::Run(crate::api::Command::Keys)),
            ),
        ));
    }
    let pad = Surface::Panel.inset();
    ui::stack(Space::None)
        .w_full()
        .inset(pad, Space::Tight)
        .children(rows)
}

/// Enter takes it; the rest is by pointer.
pub fn key(st: &mut State, k: super::Key) -> Act {
    if k == super::Key::Enter {
        return update(st, Message::Go);
    }
    Act::None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many captures an action starts, and whether it waits for another second.
    fn outcome(a: &Act) -> (usize, bool) {
        match a {
            Act::Dispatch(_) | Act::CloseThen(_) | Act::CloseThenDo(_) => (1, false),
            Act::Run(_) => (0, true),
            Act::Many(v) => v
                .iter()
                .map(outcome)
                .fold((0, false), |(n, w), (m, x)| (n + m, w || x)),
            _ => (0, false),
        }
    }

    #[test]
    fn go_again_during_a_countdown_takes_one_capture() {
        // A second's wait is a tokio timer, made (not awaited) in `update`.
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        let _rt = rt.enter();
        let mut st = State {
            delay: 3,
            ..State::default()
        };
        // The seconds waiting to come (each countdown's next one), as the runtime would send.
        let mut due = Vec::new();
        let _ = update(&mut st, Message::Go);
        due.push(st.countdown);
        let mut taken = 0;
        let step = |st: &mut State, due: &mut Vec<u32>| {
            let n = due.remove(0);
            let (shots, again) = outcome(&update(st, Message::Tick(n)));
            if again {
                due.push(n);
            }
            shots
        };
        // A second in, the panel is opened again and Go pressed: a new countdown.
        taken += step(&mut st, &mut due);
        let _ = update(&mut st, Message::Go);
        due.push(st.countdown);
        while !due.is_empty() {
            taken += step(&mut st, &mut due);
        }
        assert_eq!(taken, 1);
    }
}
