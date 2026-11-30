//! Capture: a screenshot or a recording of a region, a window or the whole screen, or the text
//! in a part of the screen (Windows' Snipping Tool's text actions), now or after a few seconds.
//! A recording can show the shortcuts pressed on screen (as macOS's screenshot options show
//! mouse clicks: `shell::keys`). Opened with `kestrel toggle capture` (and the camera in the control
//! centre). The panel closes first, so it is never in the picture; the captures are the same
//! as the keyboard shortcuts' (`kestrel screenshot …`, `kestrel record …`), so kestrel's own
//! "Screenshot copied" and recording pill follow as usual. A timer counts down where you can see it (the pop-up
//! under the bar: 3, 2, 1, gone before the capture). Recordings take sound from nothing, the
//! computer (what is playing) or the microphone, the same for a region, a window or the screen.

use crate::theme::tok;
use crate::theme::{self, text};
use crate::ui::Icon;
use kestrel_runtime::Task;

pub const WIDTH: f32 = crate::theme::tok::PANEL_M;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum What {
    #[default]
    Region,
    Window,
    Screen,
}

/// Where a recording's sound comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sound {
    #[default]
    None,
    /// What the computer plays (the default output's monitor).
    Computer,
    Microphone,
}

/// What it takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Screenshot,
    Record,
    /// The text in a part of the screen, read and copied (`kestrel pick text`).
    Text,
}

#[derive(Default)]
pub struct State {
    pub what: What,
    pub mode: Mode,
    /// Seconds to wait first.
    pub delay: u32,
    pub sound: Sound,
    /// Seconds left of a countdown under way.
    left: u32,
    /// Which countdown is the current one: Go again (from the panel reopened meanwhile)
    /// starts a new one, and the old one's seconds stop counting (two ran side by side,
    /// twice as fast, and both ended in a capture).
    countdown: u32,
}

#[derive(Clone, Debug)]
pub enum Message {
    What(What),
    Mode(Mode),
    Delay(u32),
    Sound(Sound),
    Go,
    /// A second of countdown `n` has passed.
    Tick(u32),
}

type Act = super::action::Action<Message>;

/// Takes the capture once Hyprland shows no kestrel panel any more (`Act::CloseThenCommand`:
/// the capture panel, or the countdown's card where the bar has no island), so it is never in
/// the picture. Kestrel's own (app/capture.rs): the whole screen at once, a region or a window
/// chosen on the screen's frozen picture (`panels::picker`).
fn run(st: &State) -> Act {
    let what = match st.what {
        What::Region => "region",
        What::Window => "window",
        What::Screen => "screen",
    };
    let cmd = match st.mode {
        Mode::Record => {
            let sound = match st.sound {
                Sound::None => "",
                Sound::Computer => " sound",
                Sound::Microphone => " mic",
            };
            format!("record {what}{sound}")
        }
        Mode::Screenshot => format!("screenshot {what}"),
        Mode::Text => "pick text".to_string(),
    };
    Act::CloseThenCommand(cmd)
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
    };
    Act::Notice(Icon::Timer, format!("{what} in {}", st.left))
}

pub fn update(st: &mut State, m: Message) -> Act {
    match m {
        Message::What(w) => st.what = w,
        Message::Mode(m) => st.mode = m,
        Message::Delay(d) => st.delay = d,
        Message::Sound(v) => st.sound = v,
        Message::Go => {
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
    }
    Act::None
}

/// The capture panel on kestrel's own core: the same kind, what, delay, sound and go, arriving
/// in turn; Enter takes it (`key`, as the core passes on keys it does not use).
pub fn core_view(app: &crate::app::App) -> crate::ui::core::View {
    use crate::app::Message as App;
    use crate::ui::control::Kind;
    use crate::ui::core::{self as k, rgba, section, send};
    use kestrel_ui::{col, el, row};
    let st = &app.panels.capture;
    let s = app.scheme;
    let msg = |m: Message| App::Panel(super::Message::Capture(m));
    let chip = |name: String, on: bool, m: Message| {
        k::kind(
            row()
                .key(name.clone())
                .grow()
                .padding(tok::NONE, tok::S)
                .center()
                .radius(tok::FULL)
                .child(k::label(name, text::SMALL, s.ink)),
            s,
            if on { Kind::Chosen } else { Kind::Ghost },
        )
        .on_press(send(msg(m)))
    };
    let choice = |i: Icon, name: &str, on: bool, m: Message| {
        k::kind(
            col()
                .key(name)
                .grow()
                .padding(tok::NONE, tok::L)
                .gap(tok::S)
                .center()
                .radius(tok::R_CARD())
                .child(k::icon(i, tok::ICON_XL, s.ink))
                .child(k::label(name.to_string(), text::SMALL, s.ink)),
            s,
            if on { Kind::Chosen } else { Kind::Tonal },
        )
        .on_press(send(msg(m)))
    };
    let kind = row()
        .w_full()
        .padding(tok::XXS, tok::XXS)
        .gap(tok::XXS)
        .radius(tok::FULL)
        .fill(rgba(s.ink.scale_alpha(tok::TONAL * s.opacity)))
        .children(
            [
                (Mode::Screenshot, "Screenshot"),
                (Mode::Record, "Record"),
                (Mode::Text, "Text"),
            ]
            .map(|(m, name)| chip(name.into(), st.mode == m, Message::Mode(m))),
        );
    let what = row()
        .w_full()
        .gap(tok::M)
        .child(choice(
            Icon::Crop,
            "Region",
            st.what == What::Region,
            Message::What(What::Region),
        ))
        .child(choice(
            Icon::AppWindow,
            "Window",
            st.what == What::Window,
            Message::What(What::Window),
        ))
        .child(choice(
            Icon::Monitor,
            "Screen",
            st.what == What::Screen,
            Message::What(What::Screen),
        ));
    let lead = |i: Icon| {
        row()
            .gap(tok::XXS)
            .center_cross()
            .child(k::icon(i, tok::ICON, s.ink_dim))
            .child(el().w(tok::XS))
    };
    let delays = row()
        .w_full()
        .gap(tok::XXS)
        .center_cross()
        .child(lead(Icon::Timer))
        .children([0u32, 3, 5, 10].map(|d| {
            chip(
                if d == 0 {
                    "Now".into()
                } else {
                    format!("{d} s")
                },
                st.delay == d,
                Message::Delay(d),
            )
        }));
    // Text is read from a part of the screen, drawn over it next: no choice of what.
    let mut parts = vec![("kind", kind)];
    if st.mode != Mode::Text {
        parts.push(("what", what));
    }
    parts.push(("delay", delays));
    if st.mode == Mode::Record {
        parts.push((
            "sound",
            row()
                .w_full()
                .gap(tok::XXS)
                .center_cross()
                .child(lead(Icon::Volume2))
                .children(
                    [
                        (Sound::None, "No sound"),
                        (Sound::Computer, "Computer"),
                        (Sound::Microphone, "Microphone"),
                    ]
                    .map(|(v, name)| chip(name.into(), st.sound == v, Message::Sound(v))),
                ),
        ));
    }
    // A recording can show the shortcuts pressed (`shell::keys`), as macOS's screenshot
    // options show mouse clicks; on until turned off here (or `kestrel keys`).
    if st.mode == Mode::Record {
        let on = app.keys_on;
        parts.push((
            "keys",
            row()
                .w_full()
                .gap(tok::S)
                .center_cross()
                .child(lead(Icon::Keyboard))
                .child(k::label(
                    "Show shortcuts pressed".to_string(),
                    text::SMALL,
                    s.ink,
                ))
                .child(el().grow())
                .child(k::switch(
                    s,
                    on,
                    "keys-switch",
                    send(App::Ipc("keys".into())),
                )),
        ));
    }
    let go = k::pill(
        s,
        row().grow().center().child(k::label_w(
            match st.mode {
                Mode::Record => "Start recording",
                Mode::Screenshot => "Take screenshot",
                Mode::Text => "Copy text",
            },
            text::BODY,
            s.on_accent,
            theme::SEMIBOLD,
        )),
        Kind::Primary,
    )
    .w_full()
    .on_press(send(msg(Message::Go)));
    parts.push(("go", go));
    col()
        .w_full()
        .padding(tok::PANEL_PAD, tok::PANEL_PAD)
        .gap(tok::L)
        .children(parts.into_iter().map(|(key, e)| section(e, key)))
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
            Act::Dispatch(_) | Act::CloseThen(_) | Act::CloseThenCommand(_) => (1, false),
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
