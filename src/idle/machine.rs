//! What the idle manager decides, with no Wayland, D-Bus or clock in it: inputs in (a timer
//! ran out, input came back, an inhibitor came or went, the charger, the lock, sleep), actions
//! out (arm or end a timer, dim, lock, screen off, suspend, hold sleep). The process
//! (`super`) feeds it and carries the actions out; everything here is unit tested.
//!
//! The design is cosmic-idle's (`src/main.rs`, `recreate_notifications`): one compositor idle
//! timer per step, made again whenever its time changes (power source, config) and none at all
//! while something inhibits idle, so no wakeup happens while a video plays; when a timer is
//! made again, what its step did (dim, screen off) is undone, as the compositor sends no
//! `resumed` for a timer that is gone. Separate plugged-in and battery times, and a dim to 30 %
//! before the lock, as KDE's PowerDevil does (`daemon/actions/bundled/dimdisplay.cpp`).
//! Lock before sleep is hypridle's `inhibit_sleep = 3` (`src/core/Hypridle.cpp`): a sleep delay
//! lock is held while unlocked and let go once the compositor says the session is locked.

use std::collections::{BTreeMap, BTreeSet};

/// What happens after a while without input.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Step {
    Dim,
    Lock,
    ScreenOff,
    Suspend,
}

impl Step {
    pub const ALL: [Step; 4] = [Step::Dim, Step::Lock, Step::ScreenOff, Step::Suspend];

    pub fn name(self) -> &'static str {
        match self {
            Step::Dim => "dim",
            Step::Lock => "lock",
            Step::ScreenOff => "screen off",
            Step::Suspend => "suspend",
        }
    }
}

/// Seconds without input before each step (None: never); `dim` is seconds before the lock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Times {
    pub lock: Option<u32>,
    pub screen_off: Option<u32>,
    pub suspend: Option<u32>,
    pub dim: Option<u32>,
}

impl Times {
    /// The step's timer in milliseconds, if it has one. The dim comes `dim` seconds before
    /// the lock, at least a second after the last input; no lock, no dim.
    pub fn ms(&self, step: Step) -> Option<u32> {
        let secs = match step {
            Step::Lock => self.lock,
            Step::ScreenOff => self.screen_off,
            Step::Suspend => self.suspend,
            Step::Dim => {
                let lock = self.lock?;
                let dim = self.dim.filter(|d| *d > 0)?;
                Some(lock.saturating_sub(dim).max(1))
            }
        }?;
        (secs > 0).then(|| secs.saturating_mul(1000))
    }
}

/// The settings the decisions follow.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Policy {
    pub plugged_in: Times,
    pub on_battery: Times,
    pub lock_before_sleep: bool,
}

/// Who may hold idle off.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Source {
    /// An app through org.freedesktop.ScreenSaver.
    ScreenSaver,
    /// A logind idle block inhibitor (`systemd-inhibit --what=idle`).
    Logind,
    /// kestrel's own Caffeine.
    Caffeine,
}

/// What happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Policy(Policy),
    OnBattery(bool),
    Inhibited(Source, bool),
    /// The compositor's timer with this id ran out without input.
    Idled(u64),
    /// Input came after that timer's `Idled`.
    Resumed(u64),
    /// The compositor says the session is locked (true) or unlocked.
    Locked(bool),
    /// Someone asked to lock (logind's `Lock`, ScreenSaver's `Lock`).
    LockAsked,
    /// The computer is about to sleep (true) or woke (false).
    Sleep(bool),
    /// Count from now, as if input had come (ScreenSaver's `SimulateUserActivity`).
    Activity,
}

/// What to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// A compositor idle timer of `ms`, counted from now, for `step`.
    Arm {
        step: Step,
        id: u64,
        ms: u32,
    },
    /// End the timer `id`.
    Disarm {
        step: Step,
        id: u64,
    },
    Dim,
    Undim,
    ScreenOff,
    ScreenOn,
    /// Ask logind to lock the session (its `Lock` signal then starts the lock screen, the one
    /// path every lock takes).
    AskLock,
    /// Start the lock screen.
    StartLock,
    Suspend,
    /// Take logind's sleep delay lock.
    HoldSleep,
    /// Let it go.
    ReleaseSleep,
    /// Tell logind (`LockedHint`) and apps (ScreenSaver `ActiveChanged`) the session is locked.
    Locked(bool),
}

/// The idle manager's state.
#[derive(Debug)]
pub struct Machine {
    policy: Policy,
    on_battery: bool,
    inhibited: BTreeSet<Source>,
    /// Each armed step: its timer's id and length.
    armed: BTreeMap<Step, (u64, u32)>,
    next_id: u64,
    dimmed: bool,
    screen_off: bool,
    locked: bool,
    sleep_held: bool,
}

impl Machine {
    pub fn new(policy: Policy, on_battery: bool, locked: bool) -> Self {
        Self {
            policy,
            on_battery,
            inhibited: BTreeSet::new(),
            armed: BTreeMap::new(),
            next_id: 0,
            dimmed: false,
            screen_off: false,
            locked,
            sleep_held: false,
        }
    }

    /// What to do first: the timers, the sleep lock, the lock state told.
    pub fn start(&mut self) -> Vec<Action> {
        let mut out = Vec::new();
        self.reconcile(&mut out);
        self.sync_sleep(&mut out);
        out.push(Action::Locked(self.locked));
        out
    }

    pub fn handle(&mut self, input: Input) -> Vec<Action> {
        let mut out = Vec::new();
        match input {
            Input::Policy(p) => {
                self.policy = p;
                self.reconcile(&mut out);
                self.sync_sleep(&mut out);
            }
            Input::OnBattery(b) => {
                if b != self.on_battery {
                    self.on_battery = b;
                    self.reconcile(&mut out);
                }
            }
            Input::Inhibited(s, on) => {
                let changed = if on {
                    self.inhibited.insert(s)
                } else {
                    self.inhibited.remove(&s)
                };
                if changed {
                    self.reconcile(&mut out);
                }
            }
            Input::Idled(id) => {
                if let Some(step) = self.step_of(id) {
                    self.fire(step, &mut out);
                }
            }
            Input::Resumed(id) => {
                if let Some(step) = self.step_of(id) {
                    self.undo(step, &mut out);
                }
            }
            Input::Locked(l) => {
                if l != self.locked {
                    self.locked = l;
                    // The sleep lock first: a sleep waiting on it goes on at once.
                    self.sync_sleep(&mut out);
                    out.push(Action::Locked(l));
                }
            }
            Input::LockAsked => {
                if !self.locked {
                    out.push(Action::StartLock);
                }
            }
            Input::Sleep(true) => {
                // Locked straight away (logind is busy putting the machine to sleep); the
                // held sleep lock goes once the compositor says the lock shows.
                if self.policy.lock_before_sleep && !self.locked {
                    out.push(Action::StartLock);
                }
            }
            Input::Sleep(false) => {
                // Woken: screens on (hypridle's `after_sleep_cmd`), every timer counted again
                // from now (a timer that ran out before the sleep would never run out again
                // on a machine woken with no input, which then never slept again), and the
                // sleep lock taken again for the next sleep.
                self.rearm(&mut out);
                if !out.contains(&Action::ScreenOn) {
                    out.push(Action::ScreenOn);
                }
                self.sync_sleep(&mut out);
            }
            Input::Activity => self.rearm(&mut out),
        }
        out
    }

    fn step_of(&self, id: u64) -> Option<Step> {
        self.armed
            .iter()
            .find(|(_, (i, _))| *i == id)
            .map(|(s, _)| *s)
    }

    /// The times for the power source in use.
    fn times(&self) -> Times {
        if self.on_battery {
            self.policy.on_battery
        } else {
            self.policy.plugged_in
        }
    }

    /// Each step's timer as it should be: none while inhibited, else its time for the power
    /// source in use. A timer whose time changed is made again (its step undone).
    fn reconcile(&mut self, out: &mut Vec<Action>) {
        let times = self.times();
        let inhibited = !self.inhibited.is_empty();
        for step in Step::ALL {
            let want = if inhibited { None } else { times.ms(step) };
            let have = self.armed.get(&step).copied();
            if have.map(|(_, ms)| ms) == want {
                continue;
            }
            if let Some((id, _)) = have {
                self.armed.remove(&step);
                out.push(Action::Disarm { step, id });
                self.undo(step, out);
            }
            if let Some(ms) = want {
                self.next_id += 1;
                let id = self.next_id;
                self.armed.insert(step, (id, ms));
                out.push(Action::Arm { step, id, ms });
            }
        }
    }

    /// Every timer made again, counting from now.
    fn rearm(&mut self, out: &mut Vec<Action>) {
        let armed = std::mem::take(&mut self.armed);
        for (step, (id, _)) in armed {
            out.push(Action::Disarm { step, id });
            self.undo(step, out);
        }
        self.reconcile(out);
    }

    /// A step's time came.
    fn fire(&mut self, step: Step, out: &mut Vec<Action>) {
        match step {
            Step::Dim if !self.dimmed => {
                self.dimmed = true;
                out.push(Action::Dim);
            }
            Step::Lock if !self.locked => out.push(Action::AskLock),
            Step::ScreenOff if !self.screen_off => {
                self.screen_off = true;
                out.push(Action::ScreenOff);
            }
            Step::Suspend => out.push(Action::Suspend),
            _ => {}
        }
    }

    /// What a step did, undone (input came back, or its timer is gone).
    fn undo(&mut self, step: Step, out: &mut Vec<Action>) {
        match step {
            Step::Dim if self.dimmed => {
                self.dimmed = false;
                out.push(Action::Undim);
            }
            Step::ScreenOff if self.screen_off => {
                self.screen_off = false;
                out.push(Action::ScreenOn);
            }
            _ => {}
        }
    }

    /// The sleep lock held exactly while the session is unlocked and should lock before sleep.
    fn sync_sleep(&mut self, out: &mut Vec<Action>) {
        let want = self.policy.lock_before_sleep && !self.locked;
        if want != self.sleep_held {
            self.sleep_held = want;
            out.push(if want {
                Action::HoldSleep
            } else {
                Action::ReleaseSleep
            });
        }
    }

    // --- What `kestrel idle status` shows ---------------------------------------------------

    pub fn locked(&self) -> bool {
        self.locked
    }
    pub fn on_battery(&self) -> bool {
        self.on_battery
    }
    pub fn inhibited(&self) -> impl Iterator<Item = Source> + '_ {
        self.inhibited.iter().copied()
    }
    /// The armed steps and their times in seconds.
    pub fn armed(&self) -> impl Iterator<Item = (Step, u32)> + '_ {
        self.armed.iter().map(|(s, (_, ms))| (*s, ms / 1000))
    }
    pub fn dimmed(&self) -> bool {
        self.dimmed
    }
    pub fn screen_off(&self) -> bool {
        self.screen_off
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A typical hypridle.conf: lock at 30 min, screen off at 45, suspend at 90; lock before sleep.
    fn policy() -> Policy {
        let t = Times {
            lock: Some(1800),
            screen_off: Some(2700),
            suspend: Some(5400),
            dim: None,
        };
        Policy {
            plugged_in: t,
            on_battery: t,
            lock_before_sleep: true,
        }
    }

    fn id_of(out: &[Action], step: Step) -> u64 {
        out.iter()
            .find_map(|a| match a {
                Action::Arm { step: s, id, .. } if *s == step => Some(*id),
                _ => None,
            })
            .unwrap()
    }

    fn arms(out: &[Action]) -> Vec<(Step, u32)> {
        out.iter()
            .filter_map(|a| match a {
                Action::Arm { step, ms, .. } => Some((*step, *ms)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn starts_with_the_three_timers_and_the_sleep_lock() {
        let mut m = Machine::new(policy(), false, false);
        let out = m.start();
        assert_eq!(
            arms(&out),
            [
                (Step::Lock, 1_800_000),
                (Step::ScreenOff, 2_700_000),
                (Step::Suspend, 5_400_000)
            ]
        );
        assert!(out.contains(&Action::HoldSleep));
        assert!(out.contains(&Action::Locked(false)));
    }

    #[test]
    fn started_while_locked_holds_no_sleep_lock() {
        let mut m = Machine::new(policy(), false, true);
        let out = m.start();
        assert!(!out.contains(&Action::HoldSleep));
        assert!(out.contains(&Action::Locked(true)));
    }

    #[test]
    fn lock_timer_asks_logind_and_the_lock_signal_starts_the_lock() {
        let mut m = Machine::new(policy(), false, false);
        let out = m.start();
        let lock = id_of(&out, Step::Lock);
        assert_eq!(m.handle(Input::Idled(lock)), [Action::AskLock]);
        assert_eq!(m.handle(Input::LockAsked), [Action::StartLock]);
        assert_eq!(
            m.handle(Input::Locked(true)),
            [Action::ReleaseSleep, Action::Locked(true)]
        );
        // Already locked: neither the timer nor another request starts a second lock.
        assert_eq!(m.handle(Input::Idled(lock)), []);
        assert_eq!(m.handle(Input::LockAsked), []);
        assert_eq!(
            m.handle(Input::Locked(false)),
            [Action::HoldSleep, Action::Locked(false)]
        );
        assert_eq!(m.handle(Input::Locked(false)), []);
    }

    #[test]
    fn screen_goes_off_and_back_on_with_input() {
        let mut m = Machine::new(policy(), false, false);
        let out = m.start();
        let off = id_of(&out, Step::ScreenOff);
        assert_eq!(m.handle(Input::Idled(off)), [Action::ScreenOff]);
        assert!(m.screen_off());
        assert_eq!(m.handle(Input::Resumed(off)), [Action::ScreenOn]);
        assert_eq!(m.handle(Input::Resumed(off)), []);
    }

    #[test]
    fn suspend_timer_suspends() {
        let mut m = Machine::new(policy(), false, false);
        let out = m.start();
        let s = id_of(&out, Step::Suspend);
        assert_eq!(m.handle(Input::Idled(s)), [Action::Suspend]);
    }

    #[test]
    fn an_inhibitor_ends_every_timer_and_undoes_what_they_did() {
        let mut m = Machine::new(policy(), false, false);
        let out = m.start();
        let off = id_of(&out, Step::ScreenOff);
        m.handle(Input::Idled(off));
        let out = m.handle(Input::Inhibited(Source::ScreenSaver, true));
        assert!(arms(&out).is_empty());
        assert_eq!(
            out.iter()
                .filter(|a| matches!(a, Action::Disarm { .. }))
                .count(),
            3
        );
        assert!(out.contains(&Action::ScreenOn));
        assert_eq!(m.armed().count(), 0);
        // A second source changes nothing; the timers come back only when both are gone.
        assert_eq!(m.handle(Input::Inhibited(Source::Caffeine, true)), []);
        assert_eq!(m.handle(Input::Inhibited(Source::ScreenSaver, false)), []);
        let out = m.handle(Input::Inhibited(Source::Caffeine, false));
        assert_eq!(arms(&out).len(), 3);
        // A late event from a timer that is gone does nothing.
        assert_eq!(m.handle(Input::Idled(off)), []);
    }

    #[test]
    fn the_same_inhibitor_twice_is_one_change() {
        let mut m = Machine::new(policy(), false, false);
        m.start();
        assert!(!m.handle(Input::Inhibited(Source::Logind, true)).is_empty());
        assert_eq!(m.handle(Input::Inhibited(Source::Logind, true)), []);
    }

    #[test]
    fn battery_times_remake_only_the_timers_that_change() {
        let mut p = policy();
        p.on_battery.lock = Some(600);
        let mut m = Machine::new(p, false, false);
        let out = m.start();
        let old_lock = id_of(&out, Step::Lock);
        let out = m.handle(Input::OnBattery(true));
        assert_eq!(
            out,
            [
                Action::Disarm {
                    step: Step::Lock,
                    id: old_lock
                },
                Action::Arm {
                    step: Step::Lock,
                    id: old_lock + 3,
                    ms: 600_000
                }
            ]
        );
        assert_eq!(m.handle(Input::OnBattery(true)), []);
        assert_eq!(
            arms(&m.handle(Input::OnBattery(false))),
            [(Step::Lock, 1_800_000)]
        );
    }

    #[test]
    fn dim_comes_before_the_lock_and_goes_with_input() {
        let mut p = policy();
        p.plugged_in.dim = Some(30);
        let mut m = Machine::new(p, false, false);
        let out = m.start();
        assert!(arms(&out).contains(&(Step::Dim, 1_770_000)));
        let dim = id_of(&out, Step::Dim);
        assert_eq!(m.handle(Input::Idled(dim)), [Action::Dim]);
        assert_eq!(m.handle(Input::Idled(dim)), []);
        assert_eq!(m.handle(Input::Resumed(dim)), [Action::Undim]);
    }

    #[test]
    fn a_dim_longer_than_the_lock_starts_a_second_in() {
        let t = Times {
            lock: Some(20),
            dim: Some(30),
            ..Times::default()
        };
        assert_eq!(t.ms(Step::Dim), Some(1000));
        let no_lock = Times {
            dim: Some(30),
            ..Times::default()
        };
        assert_eq!(no_lock.ms(Step::Dim), None);
        let zero = Times {
            lock: Some(0),
            ..Times::default()
        };
        assert_eq!(zero.ms(Step::Lock), None);
    }

    #[test]
    fn sleep_locks_first_and_lets_sleep_go_once_locked() {
        let mut m = Machine::new(policy(), false, false);
        m.start();
        assert_eq!(m.handle(Input::Sleep(true)), [Action::StartLock]);
        assert_eq!(
            m.handle(Input::Locked(true)),
            [Action::ReleaseSleep, Action::Locked(true)]
        );
        // Woken, still locked: screens on, timers counted again, no sleep lock while locked.
        let out = m.handle(Input::Sleep(false));
        assert!(out.contains(&Action::ScreenOn));
        assert_eq!(arms(&out).len(), 3);
        assert!(!out.contains(&Action::HoldSleep));
        // Unlocked: held again for the next sleep.
        assert!(m.handle(Input::Locked(false)).contains(&Action::HoldSleep));
    }

    #[test]
    fn woken_unlocked_takes_the_sleep_lock_again() {
        // The lock never came (it failed): logind slept after its delay; on waking the sleep
        // lock is still wanted and still held, so nothing is taken twice.
        let mut m = Machine::new(policy(), false, false);
        m.start();
        m.handle(Input::Sleep(true));
        let out = m.handle(Input::Sleep(false));
        assert!(!out.contains(&Action::HoldSleep));
        assert!(!out.contains(&Action::ReleaseSleep));
    }

    #[test]
    fn without_lock_before_sleep_nothing_holds_or_locks_sleep() {
        let mut p = policy();
        p.lock_before_sleep = false;
        let mut m = Machine::new(p, false, false);
        let out = m.start();
        assert!(!out.contains(&Action::HoldSleep));
        assert_eq!(m.handle(Input::Sleep(true)), []);
        // Switched on in the config: held from then on; off again: let go.
        let mut on = p;
        on.lock_before_sleep = true;
        assert_eq!(m.handle(Input::Policy(on)), [Action::HoldSleep]);
        assert_eq!(m.handle(Input::Policy(p)), [Action::ReleaseSleep]);
    }

    #[test]
    fn activity_counts_every_timer_from_now_and_undims() {
        let mut p = policy();
        p.plugged_in.dim = Some(60);
        let mut m = Machine::new(p, false, false);
        let out = m.start();
        let dim = id_of(&out, Step::Dim);
        m.handle(Input::Idled(dim));
        let out = m.handle(Input::Activity);
        assert!(out.contains(&Action::Undim));
        assert_eq!(arms(&out).len(), 4);
        // The old timers' events are stale now.
        assert_eq!(m.handle(Input::Idled(dim)), []);
    }

    #[test]
    fn a_changed_time_in_the_config_remakes_that_timer() {
        let mut m = Machine::new(policy(), false, false);
        m.start();
        let mut p = policy();
        p.plugged_in.suspend = None;
        p.on_battery.suspend = None;
        let out = m.handle(Input::Policy(p));
        assert_eq!(out.len(), 1);
        assert!(matches!(
            out[0],
            Action::Disarm {
                step: Step::Suspend,
                ..
            }
        ));
    }
}
