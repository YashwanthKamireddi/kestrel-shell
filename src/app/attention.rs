//! The one attention source (DESIGN-v2 §3 and §11 rule 3): at most one thing that needs you
//! now, by one stable rule: an agent waiting for you (the one waiting longest), then a timer
//! about to end, then the battery about to run out, then a mistake in Hyprland's
//! configuration (docs/research/COMMUNITY-2026-12-14.md §6.1: "things broke all the time" is
//! the community's first complaint), then a failed check on the user's own branch (`services::ci`,
//! WORLD-UX §1 #14: only a failure, and only the user's; the human chooses when to look, so its one
//! action opens the run, and once opened it leaves), then an agent's finished turn not yet
//! seen. The island
//! draws it (its one level-3 slot, `modules::island`) with how many agents are in the queue,
//! and a press on it, `kestrel attention` and Super+Enter act on it (`App::attend`); nothing
//! else decides what "needs you" means. A waiting agent also gets a banner with its own sound
//! by default (`[agents] waiting`, amended U4): the push tells you, the island keeps it in view
//! until it is answered (Iqbal and Horvitz: a visible reminder is what brings you back).
//!
//! Acting on an agent starts a triage run (docs/research/WORLD-UX-2026-12-15.md §1 #3,
//! Superhuman's "one key per item, the next comes up"): every agent in the queue
//! (`App::agent_queue`), oldest first, is shown in turn, its window in front. An approval takes
//! A or D on its card (the prompt process gives that card the keyboard: `agent answer
//! <session>`), a question 1-4 in its terminal, a finished turn "Seen" (Super+Enter again).
//! Once it is answered the next comes up at once (`App::run_follow`, on the agents' next
//! snapshot); Super+Enter on one still waiting passes it over for this run. After the last,
//! the run takes you back to the window you were on when it began. Moving the focus away from
//! the agent shown ends it where you are.

use super::{App, Message};
use crate::services::agents::{Session, SessionId, Status};
use kestrel_runtime::Task;
use std::time::{Duration, SystemTime};

/// A timer with this little left (ms) is finishing: it takes the slot, so its end is no
/// surprise.
pub(crate) const FINISHING_MS: u64 = 60_000;

pub(crate) use crate::modules::island::moment::Attention;

/// The end of session `s`'s turn as "Seen" keeps it (state.toml's `[agents] seen`): when it
/// entered its status, in ms since 1970.
fn turn_end(s: &Session) -> u64 {
    s.since
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Session `s`'s finished turn seen: kept across restarts, so it leaves the queue for good.
fn see_turn(s: &Session) {
    let (id, end) = (s.id.clone(), turn_end(s));
    crate::state::update(|st| {
        st.agents.seen.insert(id, end);
    });
}

/// An agent triage run under way (the module's rule).
#[derive(Clone, Debug)]
pub(crate) struct Run {
    /// The window in front when it began: where it ends.
    from: String,
    /// The session shown now.
    on: SessionId,
    /// The window in front when that session was shown, and the window the jump landed on:
    /// once the focus leaves where it landed, the user has left the run.
    left: String,
    landed: Option<String>,
    /// Sessions passed over in this run (Super+Enter on one still waiting): not shown again.
    passed: Vec<SessionId>,
}

impl Run {
    /// After every Hyprland state, with window `focused` in front: false once the focus has
    /// left the window the run's jump landed on (as `Back::follow`).
    fn follow(&mut self, focused: &str) -> bool {
        match &self.landed {
            None if !focused.is_empty() && focused != self.left => {
                self.landed = Some(focused.to_string());
                true
            }
            Some(landed) => landed == focused,
            None => true,
        }
    }
}

impl App {
    /// The agents' queue: every agent waiting for you, the one waiting longest first (the order
    /// of `agents::needs_you`), then every finished turn not yet seen, the oldest first.
    pub(crate) fn agent_queue(&self) -> Vec<&Session> {
        let order = |a: &&Session, b: &&Session| a.since.cmp(&b.since).then(a.id.cmp(&b.id));
        let mut queue: Vec<&Session> = self
            .coding
            .sessions
            .iter()
            .filter(|s| s.status == Status::Waiting)
            .collect();
        queue.sort_by(order);
        // A failed session waits until seen (its work stopped: it needs the user), right after those
        // waiting; a finished turn only when `[agents] done` asks for it (silent by default: it
        // needs nothing of the user).
        let told = self.config.agents.done != crate::config::Tell::Silent;
        let unseen = |status: Status| -> Vec<&Session> {
            let mut v: Vec<&Session> = crate::state::get(|st| {
                self.coding
                    .sessions
                    .iter()
                    .filter(|s| {
                        s.status == status && st.agents.seen.get(&s.id) != Some(&turn_end(s))
                    })
                    .collect()
            });
            v.sort_by(order);
            v
        };
        queue.extend(unseen(Status::Failed));
        if told {
            queue.extend(unseen(Status::Done));
        }
        queue
    }

    /// The one thing that needs you now, if any (the module's rule above). In a triage run,
    /// the agent it shows. Otherwise an agent whose own window has the focus is not asked
    /// for: you are with it already, and the island offers the way back instead
    /// (`App::way_back`, app/back.rs).
    pub(crate) fn attention(&self) -> Option<Attention<'_>> {
        let queue = self.agent_queue();
        let passed: &[SessionId] = self.run.as_ref().map_or(&[], |r| r.passed.as_slice());
        let count = queue.iter().filter(|s| !passed.contains(&s.id)).count();
        if let Some(r) = &self.run
            && let Some(s) = queue.iter().find(|s| s.id == r.on)
        {
            return Some(Attention::Agent(s, count));
        }
        let focused = &self.hypr.window_address;
        let in_view = |s: &Session| {
            !focused.is_empty() && self.agent_window(s).is_some_and(|w| &w.address == focused)
        };
        let first = |status: Status| {
            queue
                .iter()
                .copied()
                .find(|s| s.status == status && !in_view(s))
        };
        // A timer or an alarm that rang waits first: it was asked for, at that time.
        if let Some((icon, title, detail)) = self.rung.first() {
            return Some(Attention::Rang(*icon, title, detail, self.rung.len()));
        }
        if let Some(s) = first(Status::Waiting).or_else(|| first(Status::Failed)) {
            return Some(Attention::Agent(s, count));
        }
        if let Some(t) = &self.clocks.timer
            && t.paused.is_none()
        {
            let left = t.left(crate::clocks::now_ms());
            if left > 0 && left <= FINISHING_MS {
                return Some(Attention::Timer(left));
            }
        }
        let p = &self.power;
        if crate::modules::battery::critical(p) {
            return Some(Attention::Battery(p.percent));
        }
        let errors = &self.hypr.config_errors;
        if let Some(e) = errors.first() {
            return Some(Attention::Config(e, errors.len()));
        }
        if let Some((repo, run)) = self.failed_check() {
            return Some(Attention::Ci(repo, run));
        }
        first(Status::Done).map(|s| Attention::Agent(s, count))
    }

    /// The newest failed check on the user's own branch not yet opened from the island.
    fn failed_check(&self) -> Option<(&crate::services::ci::Repo, &crate::services::ci::Run)> {
        let mut failed = self
            .coding
            .ci
            .repos
            .iter()
            .filter_map(|r| Some((r, r.failed.as_ref()?)))
            .peekable();
        failed.peek()?;
        crate::state::get(|st| {
            failed
                .filter(|(repo, run)| st.ci.seen.get(&repo.slug) != Some(&run.id))
                .max_by_key(|(_, run)| run.since)
        })
    }

    /// What the island's level-3 slot does when acted on (a press on it, `kestrel attention`,
    /// Super+Enter on a fresh install), read from what it shows: in a run, the next agent
    /// (`run_next`); an agent, a triage run begun on it; Desk › Now opened on the timer; the
    /// Desk opened on its Power line; the config opened where Hyprland said; else, just after a
    /// jump kestrel made, the way back (`kestrel back`); nothing when it holds none of these (a
    /// key-binding mode is said there, not acted on).
    pub(crate) fn attend(&mut self) -> Task<Message> {
        if self.run.is_some() {
            return self.run_next(true);
        }
        let act = match self.attention() {
            Some(Attention::Agent(s, _)) => {
                let id = s.id.clone();
                self.run = Some(Run {
                    from: self.hypr.window_address.clone(),
                    on: id.clone(),
                    left: String::new(),
                    landed: None,
                    passed: Vec::new(),
                });
                return self.run_show(id);
            }
            // Dismissed: the next one rung, if any, takes its place.
            Some(Attention::Rang(..)) => {
                self.rung.remove(0);
                return Task::none();
            }
            Some(Attention::Timer(_)) => Message::ClockCard(crate::clocks::Which::Timer),
            // Opened, never closed: acting on it twice leaves the Desk there.
            Some(Attention::Battery(_)) => Message::Command(crate::api::Command::Open(
                crate::api::Route::Surface(crate::panels::PanelKind::Desk),
            )),
            // Opened in its editor (the file's default app), where Hyprland said.
            Some(Attention::Config(e, _)) => {
                Message::Dispatch(crate::services::compositor::Action::Open(config_file(e)))
            }
            // Its one action: the run opened in the browser, and it leaves the slot (kept
            // across restarts; a newer failure comes back).
            Some(Attention::Ci(repo, run)) => {
                let (slug, id, url) = (repo.slug.clone(), run.id, run.url.clone());
                crate::state::update(|st| {
                    st.ci.seen.insert(slug, id);
                });
                Message::Dispatch(crate::services::compositor::Action::Open(url))
            }
            None if self.way_back().is_some() => return self.go_back(),
            None => return Task::none(),
        };
        Task::done(act)
    }

    /// The run shows session `id`: its herdr pane or window in front (`focus_agent`, which
    /// closes any panel first), and, while it waits, its approval card given the keyboard in
    /// the prompt process (A or D answers it; without one the agent asks in its terminal,
    /// which now has the keyboard: 1-4 answers a question).
    fn run_show(&mut self, id: SessionId) -> Task<Message> {
        let focused = self.hypr.window_address.clone();
        let session = self.coding.sessions.iter().find(|s| s.id == id);
        let waiting = session.is_some_and(|s| s.status == Status::Waiting);
        // Already in front: the jump has landed where it is.
        let there = session
            .and_then(|s| self.agent_window(s))
            .is_some_and(|w| !focused.is_empty() && w.address == focused);
        let Some(r) = self.run.as_mut() else {
            return Task::none();
        };
        r.on = id.clone();
        r.landed = there.then(|| focused.clone());
        r.left = focused;
        let show = self.focus_agent(&id);
        if !waiting {
            return show;
        }
        let card = Task::perform(crate::ipc::agent_answer_for(id), |_| {
            Message::Batch(Vec::new())
        });
        Task::batch([show, card])
    }

    /// The run moves on to the next agent in the queue not passed over, or ends. `pressed`:
    /// Super+Enter on the one shown, whose finished turn is then seen, or which, still waiting,
    /// is passed over.
    fn run_next(&mut self, pressed: bool) -> Task<Message> {
        let Some(on) = self.run.as_ref().map(|r| r.on.clone()) else {
            return Task::none();
        };
        if pressed && let Some(s) = self.coding.sessions.iter().find(|s| s.id == on) {
            match s.status {
                Status::Done | Status::Failed => see_turn(s),
                Status::Waiting => {
                    if let Some(r) = self.run.as_mut() {
                        r.passed.push(on);
                    }
                }
                Status::Working => {}
            }
        }
        let passed: &[SessionId] = self.run.as_ref().map_or(&[], |r| r.passed.as_slice());
        let next = self
            .agent_queue()
            .into_iter()
            .find(|s| !passed.contains(&s.id))
            .map(|s| s.id.clone());
        match next {
            Some(id) => self.run_show(id),
            None => self.run_end(),
        }
    }

    /// The run is over: back to the window it began on, while it is open and not in front.
    fn run_end(&mut self) -> Task<Message> {
        let Some(r) = self.run.take() else {
            return Task::none();
        };
        let open = self.hypr.windows.iter().any(|w| w.address == r.from);
        if !open || r.from == self.hypr.window_address {
            return Task::none();
        }
        let to = crate::services::compositor::Action::FocusWindow(r.from);
        crate::app::route::close_then(self, Message::Dispatch(to))
    }

    /// After every agents' snapshot: the agent the run shows answered (no longer in the queue:
    /// at work, seen, ended), the next comes up at once.
    pub(crate) fn run_follow(&mut self) -> Task<Message> {
        let Some(on) = self.run.as_ref().map(|r| r.on.clone()) else {
            return Task::none();
        };
        if self.agent_queue().iter().any(|s| s.id == on) {
            Task::none()
        } else {
            self.run_next(false)
        }
    }

    /// After every Hyprland state: the run ends where you are once the focus leaves the agent
    /// it showed (`Run::follow`); with no run, a finished turn whose window is in front is seen
    /// (you are with it).
    pub(crate) fn attention_follows_focus(&mut self) {
        let focused = self.hypr.window_address.clone();
        if let Some(r) = self.run.as_mut() {
            if !r.follow(&focused) {
                self.run = None;
            }
            return;
        }
        self.turns_in_view();
    }

    /// With no run: a finished turn not yet seen whose window is in front is seen (as it is
    /// never told when it ends in front: `agents_changed`).
    pub(crate) fn turns_in_view(&self) {
        let focused = &self.hypr.window_address;
        if self.run.is_some() || focused.is_empty() {
            return;
        }
        let unseen: Vec<&Session> = self
            .agent_queue()
            .into_iter()
            .filter(|s| matches!(s.status, Status::Done | Status::Failed))
            .filter(|s| self.agent_window(s).is_some_and(|w| &w.address == focused))
            .collect();
        for s in unseen {
            see_turn(s);
        }
    }

    /// After every agents' snapshot: what "Seen" kept for sessions that have ended is let go.
    /// An empty snapshot lets nothing go (one taken before the sessions were read would forget
    /// every turn seen; an id kept a little longer costs nothing).
    pub(crate) fn forget_ended_turns(&self) {
        if self.coding.sessions.is_empty() {
            return;
        }
        let gone = crate::state::get(|st| {
            st.agents
                .seen
                .keys()
                .any(|id| !self.coding.sessions.iter().any(|s| &s.id == id))
        });
        if gone {
            crate::state::update(|st| {
                st.agents
                    .seen
                    .retain(|id, _| self.coding.sessions.iter().any(|s| &s.id == id));
            });
        }
    }
}

// --- The return digest -------------------------------------------------------------------------

/// Away this long (idle or locked) and back: what changed meanwhile is said (`return_digest`).
const AWAY_LONG: Duration = Duration::from_secs(10 * 60);
/// The digest is said this long after the user is back, unless pressed first.
const DIGEST_FOR: Duration = Duration::from_secs(3600);

/// Whether the user is away (no input for `services::away::AWAY`, or the session locked), since when,
/// and the last time away long enough to be summed up on the user's return (from, back).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Away {
    idle: bool,
    locked: bool,
    since: Option<SystemTime>,
    digest: Option<(SystemTime, SystemTime)>,
}

impl App {
    /// No input for a while or input again (`idle`), the session locked or unlocked (`locked`):
    /// back from `AWAY_LONG` or more, the time away is kept for the digest (a newer one takes an
    /// older's place). Idle is said `AWAY` after the last input, so it began that long before.
    /// True when a digest begins (the bars are drawn again for it).
    pub(crate) fn away_changed(&mut self, idle: Option<bool>, locked: Option<bool>) -> bool {
        let now = SystemTime::now();
        let a = &mut self.away;
        let began = match (idle, locked) {
            (Some(true), _) => now - crate::services::away::AWAY,
            _ => now,
        };
        a.idle = idle.unwrap_or(a.idle);
        a.locked = locked.unwrap_or(a.locked);
        if a.idle || a.locked {
            a.since = Some(a.since.map_or(began, |s| s.min(began)));
            return false;
        }
        // Back: a banner that waited gets its whole time from now.
        let back = std::time::Instant::now();
        for t in &mut self.toasts {
            t.until = back + t.secs;
        }
        let a = &mut self.away;
        match a.since.take() {
            Some(from) if now.duration_since(from).is_ok_and(|d| d >= AWAY_LONG) => {
                a.digest = Some((from, now));
                true
            }
            _ => false,
        }
    }

    /// The user is away: idle or locked.
    pub(crate) fn is_away(&self) -> bool {
        self.away.idle || self.away.locked
    }

    /// The digest pressed (`modules::island`): read, not said again.
    pub(crate) fn digest_read(&mut self) {
        self.away.digest = None;
    }

    /// The return digest (docs/research/LINUX-SHELLS-DEEP-2026-12-15.md §4.5; resumption needs
    /// a cue to what was left: Altmann and Trafton's memory for goals), in words: what changed
    /// while the user was away that nothing else shows, "2 agents done": the agents whose turn ended
    /// while the user was away, not yet seen. An agent waiting for the user and a check that failed are
    /// the attention slot's, which stays until each is dealt with: the digest said them a second
    /// time beside it (POPUPS-2026-12-16 3.2). Counted from every session, not the slot's queue:
    /// a finished turn is in the queue only when `[agents] done` is told, and silent by default
    /// the digest never said one. Said within `DIGEST_FOR` of the user's return, until pressed; none
    /// when nothing it would say is still so.
    pub(crate) fn return_digest(&self) -> Option<String> {
        let (from, back) = self.away.digest?;
        let now = SystemTime::from(self.now);
        if now.duration_since(back).is_ok_and(|d| d >= DIGEST_FOR) {
            return None;
        }
        let meanwhile = |t: SystemTime| t >= from && t <= back;
        let done = crate::state::get(|st| {
            self.coding
                .sessions
                .iter()
                .filter(|s| {
                    s.status == Status::Done
                        && meanwhile(s.since)
                        && st.agents.seen.get(&s.id) != Some(&turn_end(s))
                })
                .count()
        });
        match done {
            0 => None,
            1 => Some("1 agent done".into()),
            k => Some(format!("{} agents done", crate::ui::fmt::count(k).as_str())),
        }
    }
}

pub(crate) use crate::modules::island::moment::config_file;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::island::moment::config_line;
    use crate::services::agents::Status;
    use std::time::{Duration, UNIX_EPOCH};

    fn sessions() -> Vec<Session> {
        let mut v: Vec<Session> = crate::panels::desk::column::for_shots()
            .into_iter()
            .take(3)
            .collect();
        for (s, (id, status, at)) in v.iter_mut().zip([
            ("a", Status::Working, 1),
            ("b", Status::Waiting, 30),
            ("c", Status::Waiting, 20),
        ]) {
            s.id = id.into();
            s.status = status;
            s.since = UNIX_EPOCH + Duration::from_secs(at);
            s.parents = Vec::new();
            s.herdr_pane = None;
        }
        v
    }

    #[test]
    fn the_agent_waiting_longest_comes_first_then_the_timer_then_the_battery() {
        let mut app = crate::app::tests::app();
        app.coding.sessions = sessions();
        app.clocks.timer = Some(crate::clocks::Timer {
            total: 300_000,
            end: crate::clocks::now_ms() + 30_000,
            paused: None,
        });
        app.power.has_battery = true;
        app.power.percent = 5.0;
        // Critical by UPower (its level 4): the one rule (`modules::battery::critical`).
        app.power.warning = 4;
        app.power.charging = false;
        match app.attention() {
            Some(Attention::Agent(s, n)) => {
                assert_eq!(s.id, "c", "the earliest into its wait");
                assert_eq!(n, 2);
            }
            other => panic!("{other:?}"),
        }
        app.coding.sessions.clear();
        assert!(matches!(app.attention(), Some(Attention::Timer(_))));
        app.clocks.timer = None;
        assert!(matches!(app.attention(), Some(Attention::Battery(_))));
        app.power.charging = true;
        assert!(app.attention().is_none(), "charging: nothing needs you");
    }

    #[test]
    fn a_config_mistake_names_its_file_and_line() {
        let e = "Config error in file /home/u/.config/hypr/conf/keybinds.lua at line 12: bad bind";
        assert_eq!(config_file(e), "/home/u/.config/hypr/conf/keybinds.lua");
        assert_eq!(config_line(e), Some(12));
        assert!(config_file("something odd").ends_with("/.config/hypr"));
        assert_eq!(config_line("something odd"), None);
        let mut app = crate::app::tests::app();
        app.power.has_battery = false;
        assert!(app.attention().is_none());
        app.hypr.config_errors = vec![e.to_string()];
        assert!(matches!(app.attention(), Some(Attention::Config(_, 1))));
    }

    #[test]
    fn a_timer_with_time_to_spare_or_paused_does_not_take_the_slot() {
        let mut app = crate::app::tests::app();
        app.power.has_battery = false;
        app.clocks.timer = Some(crate::clocks::Timer {
            total: 600_000,
            end: crate::clocks::now_ms() + 5 * 60_000,
            paused: None,
        });
        assert!(app.attention().is_none());
        app.clocks.timer = Some(crate::clocks::Timer {
            total: 600_000,
            end: 0,
            paused: Some(10_000),
        });
        assert!(app.attention().is_none());
    }

    #[test]
    fn the_digest_says_what_the_slot_does_not() {
        let mut app = crate::app::tests::app();
        let back = SystemTime::now();
        let from = back - Duration::from_secs(3600);
        let mut v = sessions();
        // Finished while the user was away, with `[agents] done` silent (the default); one waits.
        v[0].status = Status::Done;
        v[0].since = back - Duration::from_secs(600);
        v[1].since = back - Duration::from_secs(300);
        app.coding.sessions = v;
        app.away.digest = Some((from, back));
        app.now = back.into();
        assert_eq!(
            app.return_digest().as_deref(),
            Some("1 agent done"),
            "the waiting one is the slot's, not said again"
        );
        app.coding.sessions[0].status = Status::Waiting;
        assert_eq!(app.return_digest(), None);
    }
}
