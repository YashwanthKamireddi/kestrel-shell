//! Tell me when… (docs/research/WORLD-UX-2026-12-15.md §1 idea 9): a thing's menu (Ctrl+K)
//! offers to say once, on the island, when it ends: a process (`services::system::ended`, its
//! pidfd, nothing polled), a port that frees (`services::ports::freed`) or a herdr pane that
//! prints a text (`services::herdr::printed`: herdr matches and pushes the event; what the pane
//! printed before the ask does not count; LINUX-SHELLS-DEEP §4.2). kitty does this for its own
//! commands (`notify_on_cmd_finish`); kestrel sees what a terminal cannot, a process outside it,
//! a port, and any pane's output. Asked from the system pop-up's rows; Command's port rows ask
//! with `Message::TellWhen(Ask::Frees(port))`, its pane rows with `Ask::Prints`. The list lives
//! while kestrel runs (a restart forgets it: a pid may be another process's by then).

use super::{App, Message, Said};
use crate::ui::Icon;
use kestrel_runtime::Task;

pub use crate::panels::action::Ask;

/// What is watched: an `Ask`, with which process it is (`services::system::started`: a pid is
/// another's once it ends).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum When {
    Ends {
        pid: u32,
        start: u64,
        name: String,
    },
    Frees(u16),
    Prints {
        pane: String,
        label: String,
        text: String,
    },
}

/// A watch that came, or why it never will (its pane closed, herdr stopped).
#[derive(Clone, Debug)]
pub struct Came {
    pub when: When,
    pub never: Option<String>,
}

impl When {
    /// Its words on the island once it came: what happened.
    fn said(&self) -> String {
        match self {
            When::Ends { name, .. } => format!("{name} ended"),
            When::Frees(port) => format!("Port {port} is free"),
            When::Prints { label, text, .. } => {
                format!("{label} printed \u{201c}{text}\u{201d}")
            }
        }
    }
}

/// Done once `w` came (or can't any more).
pub async fn came(w: When) -> Came {
    let never = match &w {
        When::Ends { pid, start, .. } => {
            crate::services::system::ended(*pid, *start).await;
            None
        }
        When::Frees(port) => {
            crate::services::ports::freed(*port).await;
            None
        }
        When::Prints { pane, text, .. } => crate::services::herdr::printed(pane, text).await.err(),
    };
    Came { when: w, never }
}

/// Every watch at once: each one as it comes.
pub fn stream(list: Vec<When>) -> impl futures::Stream<Item = Came> {
    list.into_iter()
        .map(came)
        .collect::<futures::stream::FuturesUnordered<_>>()
}

impl App {
    /// Asked to be told when `ask` comes: watched (once; asked again, nothing more), said on
    /// the island so the ask is seen to be heard. A process already gone is said gone.
    pub(crate) fn tell_when(&mut self, ask: Ask) -> Task<Message> {
        let w = match ask {
            Ask::Ends(pid, name) => match crate::services::system::started(pid) {
                Some(start) => When::Ends { pid, start, name },
                None => {
                    return self.told(Came {
                        when: When::Ends {
                            pid,
                            start: 0,
                            name,
                        },
                        never: None,
                    });
                }
            },
            Ask::Frees(port) => When::Frees(port),
            Ask::Prints { pane, label, text } => When::Prints { pane, label, text },
        };
        let (title, detail) = match &w {
            When::Ends { name, .. } => (name.clone(), "You'll be told when it ends".to_string()),
            When::Frees(port) => (
                format!("Port {port}"),
                "You'll be told when it frees".to_string(),
            ),
            When::Prints { label, text, .. } => (
                label.clone(),
                format!("You'll be told when it prints \u{201c}{text}\u{201d}"),
            ),
        };
        if !self.watches.contains(&w) {
            self.watches.push(w);
        }
        // A reply to what the user asked: a pop-up, as every reply (it was a flash, a second channel
        // for the same kind of answer: POPUPS-2026-12-16 3.2).
        self.say(Said::Reply {
            icon: crate::ui::Icon::Bell,
            title,
            sub: detail,
        });
        Task::none()
    }

    /// `c` came: said once on the island (or why it never will), and no longer watched.
    pub(crate) fn told(&mut self, c: Came) -> Task<Message> {
        self.watches.retain(|x| *x != c.when);
        let (icon, title, detail) = match (&c.never, &c.when) {
            (None, w) => (Icon::BellRing, w.said(), String::new()),
            (Some(why), When::Prints { label, text, .. }) => (
                Icon::BellOff,
                format!("{label} won't print \u{201c}{text}\u{201d}"),
                why.clone(),
            ),
            (Some(why), w) => (Icon::BellOff, w.said(), why.clone()),
        };
        self.say(Said::Watched {
            icon,
            title,
            detail,
        });
        Task::none()
    }
}
