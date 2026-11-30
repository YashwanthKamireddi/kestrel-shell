//! Power: lock, suspend, log out, restart, shut down. The last three ask once more.

use crate::services::{hyprland, logind};
use crate::theme::text;
use crate::theme::tok;
use crate::ui::Icon;
use kestrel_runtime::Task;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Lock,
    Suspend,
    LogOut,
    Restart,
    ShutDown,
}

impl Action {
    const ALL: [Self; 5] = [
        Self::Lock,
        Self::Suspend,
        Self::LogOut,
        Self::Restart,
        Self::ShutDown,
    ];
    pub(crate) fn icon(self) -> Icon {
        match self {
            Self::Lock => Icon::Lock,
            Self::Suspend => Icon::Moon,
            Self::LogOut => Icon::LogOut,
            Self::Restart => Icon::RotateCcw,
            Self::ShutDown => Icon::Power,
        }
    }
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Lock => "Lock",
            Self::Suspend => "Suspend",
            Self::LogOut => "Log out",
            Self::Restart => "Restart",
            Self::ShutDown => "Shut down",
        }
    }
    /// The armed row asks, in red ("Click again to …" was hint text: the design rules).
    pub(crate) fn confirm(self) -> Option<&'static str> {
        match self {
            Self::LogOut => Some("Log out?"),
            Self::Restart => Some("Restart?"),
            Self::ShutDown => Some("Shut down?"),
            _ => None,
        }
    }
}

#[derive(Default)]
pub struct State {
    armed: Option<Action>,
}

#[derive(Clone, Debug)]
pub enum Message {
    Press(Action),
}

type Act = super::action::Action<Message>;

pub fn update(st: &mut State, m: Message) -> Act {
    let Message::Press(a) = m;
    if a.confirm().is_some() && st.armed != Some(a) {
        st.armed = Some(a);
        return Act::None;
    }
    st.armed = None;
    Act::Close.and(Act::Run(run(a).discard()))
}

/// Does a session action (the control centre's lock button asks here too).
pub fn run(a: Action) -> Task<()> {
    match a {
        Action::Lock => Task::future(logind::run(logind::Action::Lock)),
        Action::Suspend => Task::future(logind::run(logind::Action::Suspend)),
        Action::Restart => Task::future(logind::run(logind::Action::Reboot)),
        Action::ShutDown => Task::future(logind::run(logind::Action::PowerOff)),
        Action::LogOut => Task::future(hyprland::dispatch("hl.dsp.exit()".into())),
    }
}

/// One row's height.
const ROW: f32 = 40.0;

/// The panel on kestrel's own core: the same rows as `view`, the armed one red and asking.
pub fn core_view(st: &State, s: crate::theme::Scheme) -> crate::ui::core::View {
    use crate::ui::core::{self as k, Outbox};
    use kestrel_ui::{col, row};
    let rows = Action::ALL.into_iter().map(|a| {
        let is_armed = st.armed == Some(a);
        let fg = if is_armed { s.base } else { s.ink };
        let kind = if is_armed {
            crate::ui::control::Kind::Danger
        } else {
            crate::ui::control::Kind::Ghost
        };
        let words = if is_armed {
            a.confirm().unwrap_or(a.label())
        } else {
            a.label()
        };
        k::kind(
            row()
                .key(a.label())
                .w_full()
                .h(ROW)
                .padding(tok::L, tok::NONE)
                .gap(tok::L)
                .center_cross()
                .radius(tok::R_ROW())
                .child(k::icon(a.icon(), tok::ICON, fg))
                .child(k::label(words, text::BODY, fg)),
            s,
            kind,
        )
        .away(kestrel_ui::Away::FADE)
        .on_press(move |o: &mut Outbox| {
            o.messages
                .push(crate::app::Message::Panel(super::Message::Power(
                    Message::Press(a),
                )));
        })
    });
    col()
        .w_full()
        .padding(tok::PANEL_PAD, tok::PANEL_PAD)
        .gap(tok::XXS)
        .children(rows)
}
