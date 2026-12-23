//! The coding agents' sessions (`services::agents`): "needs you" notifications reconciled with
//! each snapshot, and going to a session's terminal window.

use super::*;
use crate::config::Tell;
use services::agents::{Session, Status};

/// Whether a window titled `title` shows session `s`: its title is the session's title or
/// name, both taken without any mark before them (a spinner's glyph, "✳ ", which the agent
/// puts before the terminal's title and a title may itself begin with).
pub(crate) fn titled_as(title: &str, s: &Session) -> bool {
    let bare = |t: &str| {
        t.trim_start_matches(|c: char| !c.is_alphanumeric())
            .trim()
            .to_string()
    };
    let window = bare(title);
    !window.is_empty() && [&s.title, &s.name].into_iter().any(|t| bare(t) == window)
}

impl App {
    /// The window session `s` runs in. Every window of a terminal like kitty is one process,
    /// so its process alone cannot tell them apart: the one titled as the session (Claude Code
    /// sets its terminal's title to the session's title) among the windows of the session's
    /// parents' processes, else any window so titled, else the window of its nearest parent
    /// (the terminal it was started in).
    pub(crate) fn agent_window(&self, s: &Session) -> Option<&hyprland::Window> {
        let windows = &self.hypr.windows;
        let mine = |w: &&hyprland::Window| w.pid != 0 && s.parents.contains(&w.pid);
        let titled = |w: &&hyprland::Window| titled_as(&w.title, s);
        windows
            .iter()
            .filter(mine)
            .find(titled)
            .or_else(|| windows.iter().find(titled))
            .or_else(|| {
                s.parents
                    .iter()
                    .find_map(|p| windows.iter().find(|w| w.pid != 0 && w.pid == *p))
            })
    }

    /// After every snapshot: a session that waits for you, failed or finished its turn is told
    /// once per entry into that state, as `[agents]` says for it (`waiting` and `failed` a
    /// banner by default, `done` the island: COMMUNITY §6.1), each kind with its own sound:
    /// a banner is one notification per session (replaced when its state changes, never
    /// stacked, gone when the session leaves that state or ends); the island: a wait is its
    /// attention slot already, a failure or a finished turn a flash there (a press goes to the
    /// session), each with its sound; silent nothing. Not told when that session's terminal is
    /// the focused window (it is in view). Its notice is never also a row in the Desk's
    /// Notifications (`notifications::groups`).
    pub(crate) fn agents_changed(&mut self) {
        // Notices whose session left the status they are about, or ended.
        let stale: Vec<String> = self
            .coding
            .notes
            .iter()
            .filter(|(id, (status, _))| {
                !self
                    .coding
                    .sessions
                    .iter()
                    .any(|s| s.id == **id && s.status == *status)
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in stale {
            if let Some((_, note)) = self.coding.notes.remove(&id) {
                self.notify(notifications::Event::Closed(note));
            }
        }
        self.coding
            .told
            .retain(|id, _| self.coding.sessions.iter().any(|s| s.id == *id));
        let focused = self.hypr.window_address.clone();
        let due: Vec<Session> = self
            .coding
            .sessions
            .iter()
            .filter(|s| {
                super::say::agent_tell(s.status, &self.config.agents)
                    .is_some_and(|(how, _)| how != Tell::Silent)
            })
            .filter(|s| self.coding.told.get(&s.id) != Some(&(s.status, s.since)))
            .cloned()
            .collect();
        for s in due {
            self.coding.told.insert(s.id.clone(), (s.status, s.since));
            if !focused.is_empty() && self.agent_window(&s).is_some_and(|w| w.address == focused) {
                continue;
            }
            let project = s.project();
            let summary = match s.status {
                Status::Failed => format!("{project}: the agent failed"),
                Status::Done => format!("{project}: done"),
                _ => format!("{project} needs you"),
            };
            let said = self
                .coding
                .details
                .get(&s.id)
                .map(|d| d.summary.clone())
                .filter(|t| !t.is_empty());
            let body = if !s.message.is_empty() {
                s.message.clone()
            } else if s.status == Status::Done {
                said.unwrap_or_else(|| "Its turn is done.".to_string())
            } else if !s.tool.is_empty() {
                format!("Waiting to use {}.", s.tool)
            } else if !s.name.is_empty() {
                format!("{} is waiting for you.", s.name)
            } else {
                "The session is waiting for you.".to_string()
            };
            // How is its row's in `say::rule`, from `[agents]`: on the island a wait and a
            // finished turn are its attention slot already (`App::attention`: a finished turn
            // stays there until seen) and only sound, and a failure waits there too until seen (a
            // flash for a finished turn said it twice, side by side: a report 2026-12-15);
            // a banner is one notice per session, replacing the last.
            let notice = Notice {
                icon: Some(crate::ui::Icon::Claude),
                actions: vec![(format!("kestrel-agent:{}", s.id), "Show".into())],
                replaces: self.coding.notes.get(&s.id).map(|(_, note)| *note),
                ..Notice::new(summary, body)
            };
            let said = Said::Agent {
                status: s.status,
                notice,
            };
            if let Some(id) = self.say(said) {
                self.coding.notes.insert(s.id.clone(), (s.status, id));
            }
        }
        // The triage queue's "Seen" (app/attention.rs): let go for sessions that ended, and
        // given to a turn that finished in front of you.
        self.forget_ended_turns();
        self.turns_in_view();
    }

    /// After every snapshot: one notification when an account's 5-hour plan limit reaches 80 %
    /// and one at 95 % (`agents::notice_due`), each saying when the window resets; the second
    /// replaces the first. Told once per window, from the statuslines Claude Code pushes
    /// (`kestrel agent status`), and what was told is kept in state.toml, so a restart (every
    /// install) does not tell it again; Do not disturb keeps it in the list (`App::news`).
    pub(crate) fn limits_changed(&mut self) {
        let now = std::time::SystemTime::now();
        let mut limits: Vec<services::agents::Limits> = Vec::new();
        for l in self
            .coding
            .details
            .values()
            .filter_map(|d| d.limits.as_ref())
        {
            if !limits.iter().any(|k| k.account == l.account) {
                limits.push(l.clone());
            }
        }
        for l in limits {
            let Some(w) = l.five_hour else { continue };
            let secs = |t: std::time::SystemTime| {
                t.duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs())
            };
            let told = crate::state::get(|s| s.agents.limits_told.get(&l.account).copied()).map(
                |(n, at)| {
                    (
                        n,
                        std::time::UNIX_EPOCH + std::time::Duration::from_secs(at),
                    )
                },
            );
            let Some(n) = services::agents::notice_due(w, told, now) else {
                continue;
            };
            // Kept for the window it is about; windows that have reset are let go.
            crate::state::update(|s| {
                let told = &mut s.agents.limits_told;
                told.retain(|_, (_, at)| *at > secs(now));
                told.insert(l.account.clone(), (n, secs(w.resets_at)));
            });
            let reset: chrono::DateTime<chrono::Local> = w.resets_at.into();
            // Claude Code's own folder needs no name; another login's says which.
            let whose = match l.account.as_str() {
                ".claude" => String::new(),
                a => format!(" ({})", a.trim_start_matches('.')),
            };
            // The percent and the time as every other place writes them (`ui::fmt`: "80%",
            // the user's 12 or 24 h clock).
            let notice = Notice {
                icon: Some(crate::ui::Icon::Claude),
                replaces: self.coding.limit_notes.remove(&l.account),
                ..Notice::new(
                    format!(
                        "{} of the 5-hour limit used{whose}",
                        crate::ui::fmt::percent(f32::from(n)).as_str()
                    ),
                    format!(
                        "It resets at {}.",
                        crate::ui::fmt::time(&reset, self.config.clock.format).as_str()
                    ),
                )
            };
            if let Some(id) = self.say(Said::Limit(n, notice)) {
                self.coding.limit_notes.insert(l.account.clone(), id);
            }
        }
    }

    /// Goes to the window session `id` runs in (its workspace too), once any panel is closed.
    /// A session inside herdr: its pane through herdr's API, then herdr's window. The window
    /// it leaves is kept for `kestrel back`, the Desk's and Command's "Back to" rows and `agent
    /// next` (`App::jumped`: a window focus keeps it as it is dispatched; a herdr jump moves
    /// no window through the compositor, so it is kept here).
    pub(crate) fn focus_agent(&mut self, id: &str) -> Task<Message> {
        let Some(s) = self.coding.sessions.iter().find(|s| s.id == id) else {
            return Task::none();
        };
        if let Some(pane) = s.herdr_pane.clone() {
            self.jumped();
            let go = Task::perform(services::agents::focus_herdr(pane), |r| {
                crate::app::route::failed("Session not shown", r)
            });
            return Task::batch([go, crate::app::route::close_then(self, Message::Tick)]);
        }
        let Some(address) = self.agent_window(s).map(|w| w.address.clone()) else {
            return Task::done(Message::Failed(
                "Session not shown".into(),
                "No window shows it.".into(),
            ));
        };
        let focus = Message::Dispatch(services::compositor::Action::FocusWindow(address));
        crate::app::route::close_then(self, focus)
    }

    /// `kestrel agent next`: the session that needs the user (`agents::needs_you`, the one
    /// waiting longest), shown as its bar item shows it (`focus_agent`: its herdr pane, or its
    /// terminal window). Pressed again while still on the window that jump landed on: back to
    /// the window focused before it (`App::go_back`, by address). Nothing waiting: said why.
    pub(crate) fn agent_next(&mut self) -> Task<Message> {
        let focused = self.hypr.window_address.clone();
        if self
            .back
            .as_ref()
            .is_some_and(|b| b.went_back_from(&focused))
        {
            return self.go_back();
        }
        let Some(id) = services::agents::needs_you(&self.coding.sessions).map(|s| s.id.clone())
        else {
            return Task::done(Message::Failed(
                "No agent waits".into(),
                "No coding agent is waiting for you.".into(),
            ));
        };
        self.focus_agent(&id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_is_matched_by_its_title_without_marks() {
        let s = Session {
            id: "s".into(),
            pid: 0,
            cwd: Default::default(),
            name: "kestrel-2e".into(),
            status: Status::Working,
            since: std::time::UNIX_EPOCH,
            message: String::new(),
            tool: String::new(),
            parents: Vec::new(),
            herdr_pane: None,
            title: "✳ Fix the bar".into(),
            activity: None,
            agents: Vec::new(),
        };
        assert!(titled_as("⠂ Fix the bar", &s));
        assert!(titled_as("Fix the bar", &s));
        assert!(titled_as("✳ kestrel-2e", &s));
        assert!(!titled_as("✳ ", &s));
        assert!(!titled_as("Fix the bars", &s));
    }

    /// Critique A11: one rule for the agent that needs you (`agents::needs_you`), the one
    /// waiting longest, whatever order the list is in.
    #[test]
    fn next_is_the_session_waiting_longest() {
        let t = |s| std::time::UNIX_EPOCH + std::time::Duration::from_secs(s);
        let base = crate::panels::desk::column::for_shots();
        let mut v: Vec<Session> = base.into_iter().take(3).collect();
        assert!(v.len() == 3);
        for (s, (id, status, since)) in v.iter_mut().zip([
            ("a", Status::Working, t(1)),
            ("b", Status::Waiting, t(30)),
            ("c", Status::Waiting, t(20)),
        ]) {
            s.id = id.into();
            s.status = status;
            s.since = since;
        }
        let next = |v: &[Session]| services::agents::needs_you(v).map(|s| s.id.clone());
        assert_eq!(next(&v).as_deref(), Some("c"));
        v[2].status = Status::Failed;
        assert_eq!(next(&v).as_deref(), Some("b"));
        v[1].status = Status::Done;
        assert_eq!(next(&v), None);
    }
}
