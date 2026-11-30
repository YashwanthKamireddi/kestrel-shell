//! System monitor: each core's load, memory and swap, and the busiest of your processes, each
//! with a way to end it (asked once: "End?"). Live every 1.5 s while open, nothing when closed.
//! Opened from the CPU and memory pill or `kestrel toggle system`: it opens once its first
//! reading is in, so it shows complete on its first frame. The reading starts when the pointer
//! reaches the pill, so a click opens it at once (from a key: 100 ms).

use super::PanelKind;
use super::action::Action;
use crate::services::system::Detail;
use crate::theme::tok;
use crate::theme::{self, text};
use crate::ui::Icon;

pub const WIDTH: f32 = crate::theme::tok::PANEL_M;
/// The process table's columns (header and rows share them, so the names sit over their
/// numbers): CPU, memory, and the end button.
const COL_CPU: f32 = 54.0;
const COL_MEM: f32 = 70.0;
const COL_END: f32 = 46.0;

#[derive(Default)]
pub struct State {
    pub detail: Option<Detail>,
    /// The process whose end button was pressed once.
    armed: Option<u32>,
    /// Asked to open, waiting for the first reading: where it will open.
    waiting: Option<(kestrel_runtime::OutputId, kestrel_runtime::Rectangle)>,
    /// The first reading's starting point, taken when the pointer reached the pill (`Prime`).
    primed: Option<crate::services::system::Sample>,
    /// A starting point is being taken: the pointer crossing the pill again takes no other
    /// (each is a read of every process; a pointer passing over it took 18 in two seconds).
    priming: bool,
}

#[derive(Clone, Debug)]
pub enum Message {
    /// The pointer reached the pill: the first reading starts now, so a click opens at once.
    Prime,
    Primed(crate::services::system::Sample),
    /// The first reading, taken when it was asked to open.
    First(Detail),
    /// One of the readings every 1.5 s while it is open.
    Detail(Detail),
    End(u32),
}

/// Asked to open under `at`: takes the first reading and opens once it is in (`First`). Asked
/// again meanwhile, it opens at the latest place without reading twice.
pub fn prepare(
    st: &mut State,
    output: kestrel_runtime::OutputId,
    at: kestrel_runtime::Rectangle,
) -> Action<Message> {
    let reading = st.waiting.is_none();
    st.waiting = Some((output, at));
    if !reading {
        return Action::None;
    }
    Action::Run(kestrel_runtime::Task::perform(
        crate::services::system::detail_since(st.primed.take()),
        Message::First,
    ))
}

/// Not opening after all (closed, or another panel asked for first): a reading still on its
/// way is dropped when it comes.
pub fn cancel(st: &mut State) {
    st.waiting = None;
}

pub fn update(st: &mut State, m: Message) -> Action<Message> {
    match m {
        Message::Prime => {
            if st.priming || st.primed.as_ref().is_some_and(|p| p.fresh()) {
                return Action::None;
            }
            st.priming = true;
            return Action::Run(kestrel_runtime::Task::perform(
                crate::services::system::sample(),
                Message::Primed,
            ));
        }
        Message::Primed(s) => {
            st.priming = false;
            st.primed = Some(s);
        }
        Message::First(d) => {
            let Some((output, at)) = st.waiting.take() else {
                return Action::None;
            };
            // A reading that found no cores (/proc unreadable) is no reading: "Reading…" until
            // the next one, rather than empty cards.
            st.detail = (!d.cores.is_empty()).then_some(d);
            return Action::Open {
                kind: PanelKind::Monitor,
                output,
                at,
            };
        }
        Message::Detail(d) => st.detail = Some(d),
        Message::End(pid) => {
            if st.armed != Some(pid) {
                st.armed = Some(pid);
                return Action::None;
            }
            st.armed = None;
            // Safety: kill(2) with SIGTERM on one of the user's own processes (only those are
            // listed): asks it to close, as a window's close button does.
            unsafe {
                libc::kill(pid as i32, libc::SIGTERM);
            }
            if let Some(d) = &mut st.detail {
                d.top.retain(|p| p.pid != pid);
            }
        }
    }
    Action::None
}

fn gib(b: u64) -> String {
    format!("{:.1} GB", b as f64 / 1e9)
}

/// The system monitor on kestrel's own core: cores, memory, the busiest processes with their
/// end buttons, the same as `view`, arriving in turn.
pub fn core_view(app: &crate::app::App) -> crate::ui::core::View {
    use crate::app::Message as App;
    use crate::ui::control::Kind;
    use crate::ui::core::{self as k, rgba, section, send};
    use kestrel_ui::{col, el, row};
    let st = &app.panels.monitor;
    let s = app.scheme;
    let msg = |m: Message| App::Panel(super::Message::Monitor(m));
    let title = k::panel_header(s, "System", tok::NONE, []);
    // A thin bar, `v` of 0..1 filled (red past 85 %).
    const BAR: f32 = 6.0;
    let bar = |v: f32| {
        let v = v.clamp(0.0, 1.0);
        let hot = if v > 0.85 { s.bad } else { s.accent };
        row()
            .w_full()
            .h(BAR)
            .child(el().w_frac(v).h(BAR).radius(BAR / 2.0).fill(rgba(hot)))
            .child(
                el().grow()
                    .h(BAR)
                    .radius(BAR / 2.0)
                    .fill(rgba(s.ink.scale_alpha(tok::FILL * s.opacity))),
            )
    };
    let Some(d) = &st.detail else {
        // Only if the first reading failed (it opens with one): the next comes within 1.5 s.
        return col()
            .w_full()
            .padding(tok::PANEL_PAD, tok::PANEL_PAD)
            .gap(tok::L)
            .child(title)
            .child(
                col()
                    .w_full()
                    .padding(tok::NONE, tok::XXL)
                    .gap(tok::M)
                    .center_cross()
                    // No loading words (it opens once its first reading is in; this is only a
                    // reading that found nothing): a faint glyph.
                    .child(k::icon(Icon::Activity, tok::ICON_XL, s.ink_faint)),
            );
    };
    // Cores: one bar each, in two columns.
    let cores = col()
        .w_full()
        .gap(tok::S)
        .children(d.cores.chunks(2).enumerate().map(|(kk, c)| {
            row()
                .w_full()
                .gap(tok::L)
                .children(c.iter().enumerate().map(|(j, v)| {
                    row()
                        .grow()
                        .gap(tok::M)
                        .center_cross()
                        .child(el().w(16.0).child(k::label(
                            format!("{}", kk * 2 + j + 1),
                            text::CAPTION,
                            s.ink_faint,
                        )))
                        .child(el().grow().child(bar(f32::from(*v) / 100.0)))
                        .child(row().w(34.0).end().child(k::figures(
                            format!("{v}%"),
                            text::CAPTION,
                            s.ink_dim,
                            crate::theme::MEDIUM,
                        )))
                }))
        }));
    let memory = |name: &'static str, (used, total): (u64, u64)| {
        col()
            .w_full()
            .gap(tok::S)
            .child(
                row()
                    .w_full()
                    .child(el().grow().child(k::label(name, text::SMALL, s.ink)))
                    .child(k::label(
                        format!("{} of {}", gib(used), gib(total)),
                        text::SMALL,
                        s.ink_dim,
                    )),
            )
            .child(bar(used as f32 / total.max(1) as f32))
    };
    let mut mem = col().w_full().gap(tok::L).child(memory("Memory", d.mem));
    if d.swap.1 > 0 {
        mem = mem.child(memory("Swap", d.swap));
    }
    let cell = |w: f32, e: k::View| row().w(w).end().center_cross().child(e);
    let mut procs = col().w_full().gap(tok::XXS).child(
        row()
            .w_full()
            .padding(tok::L, tok::NONE)
            .child(
                el().grow()
                    .child(k::label("Process", text::CAPTION, s.ink_faint)),
            )
            .child(cell(COL_CPU, k::label("CPU", text::CAPTION, s.ink_faint)))
            .child(cell(
                COL_MEM,
                k::label("Memory", text::CAPTION, s.ink_faint),
            ))
            .child(el().w(COL_END)),
    );
    for p in &d.top {
        let (pid, name, cpu, rss) = (p.pid, &p.name, &p.cpu, &p.rss);
        let armed = st.armed == Some(pid);
        // The session itself has no end button: ending one would end the desktop.
        let vital = matches!(
            name.as_str(),
            "Hyprland"
                | "kestrel"
                | "systemd"
                | "pipewire"
                | "pipewire-pulse"
                | "wireplumber"
                | "dbus-broker"
                | "dbus-daemon"
                | "Xwayland"
                | "xdg-desktop-portal"
                | "xdg-desktop-portal-hyprland"
        );
        let end = if vital || !p.own {
            el().w(26.0)
                .center()
                .child(k::icon(Icon::Lock, tok::ICON_XS, s.ink_faint))
        } else if armed {
            k::kind(
                el().padding(tok::M, tok::XS)
                    .radius(tok::FULL)
                    .child(k::label_w("End?", text::CAPTION, s.base, theme::SEMIBOLD)),
                s,
                Kind::Danger,
            )
            .on_press(send(msg(Message::End(pid))))
        } else {
            k::kind(
                el().padding(tok::XS, tok::XS)
                    .radius(tok::FULL)
                    .child(k::icon(Icon::X, tok::ICON_S, s.ink_dim)),
                s,
                Kind::Ghost,
            )
            .on_press(send(msg(Message::End(pid))))
        };
        procs = procs.child(
            row()
                .key(pid.to_string())
                .w_full()
                .h(tok::H_ROW)
                .padding(tok::L, tok::NONE)
                .center_cross()
                .child(el().grow().child(k::label(
                    crate::ui::ellipsize(name, 28),
                    text::SMALL,
                    s.ink,
                )))
                .child(cell(
                    COL_CPU,
                    k::figures(
                        format!("{cpu:.0}%"),
                        text::SMALL,
                        s.ink_dim,
                        crate::theme::MEDIUM,
                    ),
                ))
                .child(cell(
                    COL_MEM,
                    k::figures(
                        format!("{:.0} MB", *rss as f64 / 1e6),
                        text::SMALL,
                        s.ink_dim,
                        crate::theme::MEDIUM,
                    ),
                ))
                .child(cell(COL_END, end)),
        );
    }
    // The rest of the cores' work, so the list adds up.
    if d.other >= 1.0 {
        procs = procs.child(
            row()
                .key("other")
                .w_full()
                .h(tok::H_ROW)
                .padding(tok::L, tok::NONE)
                .center_cross()
                .child(el().grow().child(k::label(
                    "Other: system and short-lived",
                    text::SMALL,
                    s.ink_dim,
                )))
                .child(cell(
                    COL_CPU,
                    k::figures(
                        format!("{:.0}%", d.other),
                        text::SMALL,
                        s.ink_dim,
                        crate::theme::MEDIUM,
                    ),
                ))
                .child(el().w(COL_MEM))
                .child(el().w(COL_END)),
        );
    }
    let card = |e: k::View| {
        el().w_full()
            .padding(tok::PANEL_PAD, tok::PANEL_PAD)
            .child(el().w_full().padding(tok::XXS, tok::XS).child(e))
    };
    col()
        .w_full()
        .padding(tok::PANEL_PAD, tok::PANEL_PAD)
        .gap(tok::L)
        .children(
            [
                ("title", title),
                ("cores", card(cores)),
                ("memory", card(mem)),
                ("procs", card(procs)),
            ]
            .into_iter()
            .map(|(key, e)| section(e, key)),
        )
}

#[cfg(test)]
mod tests {
    use super::{Action, Detail, Message, PanelKind, State, prepare, update};

    fn output() -> kestrel_runtime::OutputId {
        // Safety: an output id is a plain number (a u32 inside); zero is a valid one. The
        // shell gets real ones only from the compositor, which tests have not got.
        unsafe { std::mem::zeroed() }
    }

    fn reading() -> Detail {
        Detail {
            cores: vec![12, 40],
            ..Detail::default()
        }
    }

    #[test]
    fn the_first_reading_opens_it_with_the_reading_in() {
        let mut st = State::default();
        let at = kestrel_runtime::Rectangle::new(
            kestrel_runtime::Point::new(900.0, 0.0),
            kestrel_runtime::Size::new(80.0, 44.0),
        );
        assert!(matches!(prepare(&mut st, output(), at), Action::Run(_)));
        // Asked again while reading: no second reading.
        assert!(matches!(prepare(&mut st, output(), at), Action::None));
        let a = update(&mut st, Message::First(reading()));
        assert!(matches!(
            a,
            Action::Open { kind: PanelKind::Monitor, output: o, at: r } if o == output() && r == at
        ));
        assert_eq!(st.detail, Some(reading()));
        // The reading came: the next request reads again.
        assert!(matches!(prepare(&mut st, output(), at), Action::Run(_)));
    }

    #[test]
    fn a_reading_for_a_cancelled_open_is_dropped() {
        let mut st = State::default();
        let _ = prepare(&mut st, output(), kestrel_runtime::Rectangle::default());
        super::cancel(&mut st);
        assert!(matches!(
            update(&mut st, Message::First(reading())),
            Action::None
        ));
        assert_eq!(st.detail, None);
    }

    #[test]
    fn a_failed_first_reading_opens_on_reading() {
        let mut st = State::default();
        let _ = prepare(&mut st, output(), kestrel_runtime::Rectangle::default());
        let a = update(&mut st, Message::First(Detail::default()));
        assert!(matches!(a, Action::Open { .. }));
        assert_eq!(st.detail, None);
    }
}
