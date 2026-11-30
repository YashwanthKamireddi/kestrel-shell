//! The ports your programs listen on (p3dro's port watcher, on kestrel's own services): each
//! port with its program, whether the network can reach it or only this computer, its
//! connections, and what can be done: open it in the browser, copy its address, stop its
//! program (asked once, then forced if asked again).

use crate::theme::{self, text, tok};
use crate::ui::{self, Icon};

#[derive(Default)]
pub struct State {
    /// The program asked to stop once (pid): the next press stops it.
    armed: Option<u32>,
}

#[derive(Clone, Debug)]
pub enum Message {
    Open(u16),
    Copy(u16),
    Stop(u32),
}

type Act = super::action::Action<Message>;

pub fn update(st: &mut State, m: Message) -> Act {
    match m {
        Message::Open(port) => {
            st.armed = None;
            Act::Dispatch(crate::services::compositor::Action::Open(format!(
                "http://localhost:{port}"
            )))
            .and(Act::Close)
        }
        Message::Copy(port) => {
            st.armed = None;
            Act::Run(
                kestrel_runtime::Task::future(crate::panels::clipboard::copy_text(format!(
                    "localhost:{port}"
                )))
                .discard(),
            )
        }
        Message::Stop(pid) => {
            if st.armed == Some(pid) {
                st.armed = None;
                if let Err(e) = crate::services::ports::stop(pid, false) {
                    log::warn!("ports: stop {pid}: {e}");
                }
            } else {
                st.armed = Some(pid);
            }
            Act::None
        }
    }
}

/// Opened again: nothing asked.
pub fn opened(st: &mut State) {
    st.armed = None;
}

/// The list.
pub fn core_view(app: &crate::app::App) -> crate::ui::core::View {
    use crate::ui::control::Kind;
    use crate::ui::core::{self as k, send};
    use kestrel_ui::{col, el, row};
    let s = app.scheme;
    let st = &app.panels.ports;
    let msg = |m: Message| crate::app::Message::Panel(super::Message::Ports(m));
    let header = k::panel_header(s, "Ports", tok::NONE, std::iter::empty());
    if app.ports.is_empty() {
        return col()
            .w_full()
            .padding(tok::PANEL_PAD, tok::PANEL_PAD)
            .child(header)
            .child(
                row()
                    .w_full()
                    .padding(tok::L, tok::L)
                    .center()
                    // Plainly empty: only a faint glyph (DESIGN rule 4).
                    .child(k::icon(Icon::Server, tok::ICON_HERO, s.ink_faint)),
            );
    }
    // The words' room in a row: the panel less its padding, the row's, the port's column, the
    // gaps and the buttons (two round ones and Stop): cut to it, a long line pushed the buttons
    // past the card's edge.
    const PORT_W: f32 = 64.0;
    const TRAIL_W: f32 = 116.0;
    let room = tok::PANEL_M - 2.0 * tok::PANEL_PAD - 2.0 * tok::L - PORT_W - 2.0 * tok::L - TRAIL_W;
    let rows = app.ports.iter().map(|p| {
        let reach = if p.exposed { "Network" } else { "Local" };
        let mut detail = reach.to_string();
        if p.connections > 0 {
            detail.push_str(&format!(" · {} connected", p.connections));
        }
        let button = |glyph: Icon, m: Message| {
            k::kind(
                el().padding(tok::XS + tok::XXS, tok::XS + tok::XXS)
                    .radius(tok::FULL)
                    .child(k::icon(glyph, tok::ICON_S, s.ink)),
                s,
                Kind::Tonal,
            )
            .on_press(send(msg(m)))
        };
        let mut trail = row()
            .gap(tok::XS)
            .center_cross()
            .child(button(Icon::Globe, Message::Open(p.port)))
            .child(button(Icon::Clipboard, Message::Copy(p.port)));
        if let Some(pid) = p.pid {
            let armed = st.armed == Some(pid);
            trail = trail.child(
                k::pill(
                    s,
                    k::label_w(
                        if armed { "Stop?" } else { "Stop" },
                        text::SMALL,
                        if armed { s.on_accent } else { s.ink },
                        theme::MEDIUM,
                    ),
                    if armed { Kind::Danger } else { Kind::Tonal },
                )
                .on_press(send(msg(Message::Stop(pid)))),
            );
        }
        let program = if p.program.is_empty() {
            "Unknown program".to_string()
        } else {
            p.program.clone()
        };
        k::kind(
            row()
                .key(format!("{}-{:?}", p.port, p.pid))
                .w_full()
                .padding(tok::L, tok::M)
                .gap(tok::L)
                .center_cross()
                .radius(tok::R_ROW())
                .child(el().w(PORT_W).child(k::figures(
                    format!(":{}", p.port),
                    text::BODY,
                    s.ink,
                    theme::SEMIBOLD,
                )))
                .child(
                    col()
                        .grow()
                        .gap(tok::XXS)
                        .child(k::label_w(
                            ui::fit(&program, text::BODY, room),
                            text::BODY,
                            s.ink,
                            theme::MEDIUM,
                        ))
                        .child(k::label(
                            ui::fit(&detail, text::SMALL, room),
                            text::SMALL,
                            if p.exposed {
                                s.fade(theme::in_use::MIC)
                            } else {
                                s.ink_dim
                            },
                        )),
                )
                .child(trail),
            s,
            Kind::Tonal,
        )
    });
    col()
        .w_full()
        .padding(tok::PANEL_PAD, tok::PANEL_PAD)
        .gap(tok::S)
        .child(header)
        .children(rows)
}
