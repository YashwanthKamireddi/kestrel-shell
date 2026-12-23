//! Power: lock, sleep, hibernate, log out, restart, shut down, and the one-time restarts into
//! Windows or the firmware setup. The ones that end the session ask once more, and say so while
//! packages are being installed (a warning, never a block).

use crate::services::logind;
use crate::ui::Icon;
use kestrel_runtime::Task;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Lock,
    /// The machine's sleep (logind's `Sleep`: suspend, then hibernate where Settings › Power
    /// sets it so).
    Sleep,
    /// Hibernate now (where logind can: `logind::can_hibernate`).
    Hibernate,
    LogOut,
    Restart,
    /// Boot to Windows once (where the boot loader has it): its row has Windows' own mark.
    RestartWindows,
    /// Boot to the BIOS setup once (where the firmware offers it).
    RestartFirmware,
    ShutDown,
}

impl Action {
    const ALL: [Self; 8] = [
        Self::Lock,
        Self::Sleep,
        Self::Hibernate,
        Self::LogOut,
        Self::Restart,
        Self::RestartWindows,
        Self::RestartFirmware,
        Self::ShutDown,
    ];

    /// The rows this machine offers: Hibernate and the one-time restarts only where logind
    /// can do them (`State::hibernate`, `logind::boot_choices`).
    fn shown(hibernate: bool) -> impl Iterator<Item = Self> {
        let (windows, firmware) = crate::services::logind::boot_choices();
        Self::ALL.into_iter().filter(move |a| match a {
            Self::Hibernate => hibernate,
            Self::RestartWindows => windows,
            Self::RestartFirmware => firmware,
            _ => true,
        })
    }
    pub fn icon(self) -> Icon {
        match self {
            Self::Lock => Icon::Lock,
            Self::Sleep => Icon::Moon,
            Self::Hibernate => Icon::HardDrive,
            Self::LogOut => Icon::LogOut,
            Self::Restart => Icon::RotateCcw,
            Self::RestartWindows => Icon::Windows,
            Self::RestartFirmware => Icon::Cpu,
            Self::ShutDown => Icon::Power,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Lock => "Lock",
            Self::Sleep => "Sleep",
            Self::Hibernate => "Hibernate",
            Self::LogOut => "Log out",
            Self::Restart => "Restart",
            Self::RestartWindows => "Boot to Windows",
            Self::RestartFirmware => "Boot to BIOS",
            Self::ShutDown => "Shut down",
        }
    }
    /// What the island says when it did not happen.
    pub fn failed_words(self) -> &'static str {
        match self {
            Self::Lock => "Didn’t lock",
            Self::Sleep => "Didn’t sleep",
            Self::Hibernate => "Didn’t hibernate",
            Self::LogOut => "Didn’t log out",
            Self::Restart | Self::RestartWindows | Self::RestartFirmware => "Didn’t restart",
            Self::ShutDown => "Didn’t shut down",
        }
    }
    /// The armed row asks, in red ("Click again to …" was hint text: the design rules).
    pub fn confirm(self) -> Option<&'static str> {
        match self {
            Self::LogOut => Some("Log out?"),
            Self::Restart => Some("Restart?"),
            Self::RestartWindows => Some("Boot to Windows?"),
            Self::RestartFirmware => Some("Boot to BIOS?"),
            Self::ShutDown => Some("Shut down?"),
            _ => None,
        }
    }
    /// The armed row's question while packages are being installed: it still acts on the
    /// second click (a warning, not a block), and says what it cuts short.
    pub fn confirm_anyway(self) -> Option<&'static str> {
        match self {
            Self::LogOut => Some("Log out anyway?"),
            Self::Restart => Some("Restart anyway?"),
            Self::RestartWindows => Some("Boot to Windows anyway?"),
            Self::RestartFirmware => Some("Boot to BIOS anyway?"),
            Self::ShutDown => Some("Shut down anyway?"),
            _ => None,
        }
    }
}

#[derive(Default)]
pub struct State {
    pub armed: crate::ui::core::Asked<Action>,
    /// A package transaction is running (pacman's lock file: `services::upgrade`), read when
    /// the menu opens and kept current while it is open.
    pub installing: bool,
    /// logind can hibernate: the last answer as the menu opens, then read again
    /// (`read_choices`).
    pub hibernate: bool,
}

impl State {
    /// The menu as it opens: nothing armed, the transaction read now (one look at a file), so
    /// the warning is there on its first frame.
    pub fn opened() -> State {
        State {
            armed: Default::default(),
            installing: crate::services::upgrade::transaction_running(),
            hibernate: logind::can_hibernate(),
        }
    }
}

/// What the menu reads again as it opens, off the UI thread: whether logind can hibernate now
/// (one D-Bus call).
pub fn read_choices() -> Task<Message> {
    Task::perform(logind::hibernate_read(), Message::Hibernate)
}

#[derive(Clone, Debug)]
pub enum Message {
    Press(Action),
    /// A package transaction started or ended (`services::upgrade::transaction`).
    Installing(bool),
    /// Whether logind can hibernate, read as the menu opened.
    Hibernate(bool),
    /// A row armed without a click (the restart notice's "Restart"): it asks, and only a
    /// press of it acts.
    Arm(Action),
}

type Act = super::action::Action<Message>;

pub fn update(st: &mut State, m: Message) -> Act {
    let a = match m {
        Message::Press(a) => a,
        Message::Installing(on) => {
            st.installing = on;
            return Act::None;
        }
        Message::Hibernate(on) => {
            st.hibernate = on;
            return Act::None;
        }
        Message::Arm(a) => {
            if a.confirm().is_some() {
                st.armed.ask(a);
            }
            return Act::None;
        }
    };
    if a.confirm().is_some() && !st.armed.press(a) {
        return Act::None;
    }
    st.armed.clear();
    Act::Close.and(run(a))
}

/// Does a session action (the control centre's lock button and the launcher ask here too);
/// a refusal is said on the island (before, it stayed in the log: Lock pressed, nothing).
pub fn run<M>(a: Action) -> super::action::Action<M> {
    let t = match a {
        Action::Lock => Task::future(logind::run(logind::Action::Lock)),
        Action::Sleep => Task::future(logind::run(logind::Action::Suspend)),
        Action::Hibernate => Task::future(logind::run(logind::Action::Hibernate)),
        Action::Restart => Task::future(logind::run(logind::Action::Reboot)),
        Action::RestartWindows => Task::future(logind::run(logind::Action::RebootToWindows)),
        Action::RestartFirmware => Task::future(logind::run(logind::Action::RebootToFirmware)),
        Action::ShutDown => Task::future(logind::run(logind::Action::PowerOff)),
        Action::LogOut => Task::future(crate::services::compositor::run(
            crate::services::compositor::Action::Exit,
        )),
    };
    super::action::Action::Try(a.failed_words(), t)
}

/// The menu: three groups split by rules, no heading (a power menu needs no name): staying in
/// the session (Lock, Sleep, Hibernate), ending it (Log out, Restart, Shut down), then the rare
/// one-time restarts into Windows or the firmware setup, last so they never sit among the daily
/// ones. Each row is the one action-row style of every menu (`command::act_row`: Command's
/// action menu, the overview's window menu); an armed row asks in its own words ("Restart?")
/// with its glyph in `bad` and ↵ for the second press, as GNOME's and macOS's confirmations ask
/// before ending a session.
pub fn core_view(st: &State, s: crate::theme::Scheme) -> crate::ui::core::View {
    use crate::ui::core::{self as k, Lit, Outbox};
    use crate::ui::core::{act_row, act_row_drawn};
    use crate::ui::{Ink, Kit, Role, Space};
    use kestrel_ui::{col, el};
    let row_of = |a: Action| {
        let armed = st.armed.is(&a);
        let words = match (armed, st.installing) {
            (true, true) => a.confirm_anyway().unwrap_or(a.label()),
            (true, false) => a.confirm().unwrap_or(a.label()),
            (false, _) => a.label(),
        };
        let keys: &[&str] = if armed {
            crate::ui::core::ASKED_KEYS
        } else {
            &[]
        };
        let lit = if armed { Lit::Chosen } else { Lit::Rest };
        // Boot to Windows has Windows' own mark, the words and the mark picked 2026-12-05.
        let row = if a == Action::RestartWindows {
            let ink = if armed {
                crate::ui::Mark::Bad.color(s)
            } else {
                Ink::Secondary.color(s)
            };
            act_row_drawn(s, k::windows_logo(Role::Body.icon(), ink), words, keys, lit)
        } else {
            act_row(s, a.icon(), words, keys, armed, lit)
        };
        row.key(a.label()).on_press(move |o: &mut Outbox| {
            o.messages.push(super::Message::Power(Message::Press(a)));
        })
    };
    let rule = |key: &'static str| {
        crate::ui::row(Space::None)
            .w_full()
            .inset(Space::Related, Space::Tight)
            .child(k::rule(s))
            .key(key)
    };
    let shown: Vec<Action> = Action::shown(st.hibernate).collect();
    let group = |g: Group| shown.iter().copied().filter(move |a| a.group() == g);
    let mut body = col().w_full().children(group(Group::Stay).map(row_of));
    body = body.child(rule("rule-end"));
    // Packages being installed: said once, above the rows that would cut it short.
    if st.installing {
        // In the rows' measure (`act_row`: a body glyph, the inset between), so its words
        // start where theirs do (a caption glyph set them 6 px left: shot sweep 2026-12-17).
        body = body.child(
            crate::ui::row(Space::Inset)
                .w_full()
                .tall(crate::ui::Height::Small)
                .inset(Space::Related, Space::None)
                .center_cross()
                .key("installing")
                .child(k::icon(Icon::PackageUpdate, Role::Body.icon(), s.warn))
                .child(el().grow().child(crate::ui::text_cut(
                    s,
                    INSTALLING,
                    Role::Caption,
                    Ink::Primary,
                ))),
        );
    }
    body = body.children(group(Group::End).map(row_of));
    let once: Vec<Action> = group(Group::Once).collect();
    if !once.is_empty() {
        body = body
            .child(rule("rule-once"))
            .children(once.into_iter().map(row_of));
    }
    k::sheet(body)
}

/// The menu's three groups, in their order.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    Stay,
    End,
    Once,
}

impl Action {
    fn group(self) -> Group {
        match self {
            Self::Lock | Self::Sleep | Self::Hibernate => Group::Stay,
            Self::LogOut | Self::Restart | Self::ShutDown => Group::End,
            Self::RestartWindows | Self::RestartFirmware => Group::Once,
        }
    }
}

/// The warning while a package transaction runs.
const INSTALLING: &str = "Packages are being installed";
