//! Containers (p3dro's Docker panel, through the engine's own API: `services::containers`):
//! every container with its image and state; start or stop it, restart a running one, open a
//! port it publishes. Read ahead, so the panel is whole on its first frame: once at start and
//! whenever the number running changes (the module's count, from the process table), then
//! again when it opens and after each action.

use crate::services::containers::Container;
use crate::theme::{self, text, tok};
use crate::ui::Icon;
use kestrel_runtime::Task;

#[derive(Default)]
pub struct State {
    /// What the engine said last (none while reading the first time).
    list: Option<Result<Vec<Container>, String>>,
    /// The container an action is under way for.
    busy: Option<String>,
}

#[derive(Clone, Debug)]
pub enum Message {
    Loaded(Result<Vec<Container>, String>),
    Do(String, &'static str),
    Done(Result<(), String>),
    Open(u16),
}

type Act = super::action::Action<Message>;

fn load() -> Act {
    Act::Run(Task::perform(
        crate::services::containers::list(),
        Message::Loaded,
    ))
}

/// The list read again in the background (a container started or stopped, or none read yet).
pub fn refresh() -> Act {
    load()
}

/// Whether it has a list to show yet.
pub fn read(st: &State) -> bool {
    st.list.is_some()
}

/// Opened: read again.
pub fn open(st: &mut State) -> Act {
    st.busy = None;
    load()
}

pub fn update(st: &mut State, m: Message) -> Act {
    match m {
        Message::Loaded(r) => {
            st.list = Some(r);
            Act::None
        }
        Message::Do(id, what) => {
            st.busy = Some(id.clone());
            Act::Run(Task::perform(
                crate::services::containers::act(id, what),
                Message::Done,
            ))
        }
        Message::Done(r) => {
            st.busy = None;
            if let Err(e) = r {
                log::warn!("containers: {e}");
            }
            load()
        }
        Message::Open(port) => Act::Dispatch(crate::services::compositor::Action::Open(format!(
            "http://localhost:{port}"
        )))
        .and(Act::Close),
    }
}

pub fn core_view(app: &crate::app::App) -> crate::ui::core::View {
    use crate::ui::control::Kind;
    use crate::ui::core::{self as k, rgba, send};
    use kestrel_ui::{col, el, row};
    let s = app.scheme;
    let st = &app.panels.containers;
    let msg = |m: Message| crate::app::Message::Panel(super::Message::Containers(m));
    let header = k::panel_header(s, "Containers", tok::NONE, std::iter::empty());
    let quiet = |words: String| {
        row()
            .w_full()
            .padding(tok::L, tok::L)
            .center()
            .child(k::label(words, text::SMALL, s.ink_dim))
    };
    let body = match &st.list {
        // Read ahead (`refresh`): only a first opening faster than the engine answers.
        None => el(),
        Some(Err(e)) => quiet(e.clone()),
        // Plainly empty: only a faint glyph (DESIGN rule 4).
        Some(Ok(v)) if v.is_empty() => row()
            .w_full()
            .padding(tok::L, tok::L)
            .center()
            .child(k::icon(Icon::Container, tok::ICON_HERO, s.ink_faint)),
        Some(Ok(v)) => col().w_full().gap(tok::S).children(v.iter().map(|c| {
            let running = c.state == "running";
            let busy = st.busy.as_deref() == Some(c.id.as_str());
            let dot = el().size(8.0, 8.0).radius(tok::FULL).fill(rgba(if running {
                s.fade(theme::in_use::CAMERA)
            } else {
                s.ink_faint
            }));
            let pill = |words: &'static str, m: Message| {
                k::pill(
                    s,
                    k::label_w(words, text::SMALL, s.ink, theme::MEDIUM),
                    Kind::Tonal,
                )
                .on_press(send(msg(m)))
            };
            let mut trail = row().gap(tok::XS).center_cross();
            if busy {
                trail = trail.child(k::label("…", text::SMALL, s.ink_dim));
            } else if running {
                for p in c.ports.iter().take(1) {
                    trail = trail.child(
                        k::kind(
                            el().padding(tok::XS + tok::XXS, tok::XS + tok::XXS)
                                .radius(tok::FULL)
                                .child(k::icon(Icon::Globe, tok::ICON_S, s.ink)),
                            s,
                            Kind::Tonal,
                        )
                        .on_press(send(msg(Message::Open(*p)))),
                    );
                }
                trail = trail
                    .child(pill("Restart", Message::Do(c.id.clone(), "restart")))
                    .child(pill("Stop", Message::Do(c.id.clone(), "stop")));
            } else {
                trail = trail.child(pill("Start", Message::Do(c.id.clone(), "start")));
            }
            let image = c.image.rsplit('/').next().unwrap_or(&c.image).to_string();
            k::kind(
                row()
                    .key(c.id.clone())
                    .w_full()
                    .padding(tok::L, tok::M)
                    .gap(tok::L)
                    .center_cross()
                    .radius(tok::R_ROW())
                    .child(dot)
                    .child(
                        col()
                            .grow()
                            .gap(tok::XXS)
                            .child(k::label_w(c.name.clone(), text::BODY, s.ink, theme::MEDIUM))
                            .child(k::label(
                                format!("{image} · {}", c.status),
                                text::SMALL,
                                s.ink_dim,
                            )),
                    )
                    .child(trail),
                s,
                Kind::Tonal,
            )
        })),
    };
    col()
        .w_full()
        .padding(tok::PANEL_PAD, tok::PANEL_PAD)
        .gap(tok::S)
        .child(header)
        .child(body)
}
