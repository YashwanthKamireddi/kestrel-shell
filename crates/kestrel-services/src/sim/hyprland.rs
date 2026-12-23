//! The Hyprland tracker against a simulated compositor: one or two monitors, workspaces made,
//! switched to, moved and destroyed, focus moving between monitors, windows opening and
//! closing, keyboards (the main one, and virtual ones typing an emoji) changing layout, screen
//! captures flickering on and off, recorders starting and ending, all on a simulated clock.
//! The world moves on while a state is being read (the driver reads while events queue).
//!
//! Invariants, after every step:
//! - every state sent carries what only the events know (the layout, the recording);
//! - no monitor is shown on a workspace that the same state says lives on another monitor
//!   (the bar would highlight a workspace that is not on its screen);
//!   and once the world is quiet (every event handled, every timer run):
//! - the last state sent equals a fresh read of the compositor;
//! - the layout is the main keyboard's, the recording indicator is on exactly while a
//!   recorder runs or a capture is on;
//! - no timer is left armed (an idle shell does not wake).

use super::{Digest, Rng};
use crate::hyprland::{Do, State, Tracker, Workspace};
use std::collections::{BTreeMap, VecDeque};
use std::time::{Duration, Instant, SystemTime};

const MONITORS: [&str; 2] = ["eDP-1", "HDMI-A-1"];
const LAYOUTS: [&str; 3] = ["English (US)", "German", "French"];

struct World {
    rng: Rng,
    /// The monitors connected.
    monitors: Vec<&'static str>,
    /// Each workspace's monitor and window count.
    workspaces: BTreeMap<i32, (&'static str, u32)>,
    /// Each monitor's active workspace.
    active: BTreeMap<&'static str, i32>,
    focused: &'static str,
    layout: &'static str,
    /// A capture of the screen is going on (a share or a recorder).
    capturing: bool,
    /// A recorder process runs (its pid).
    recorder: Option<u32>,
    next_pid: u32,
    /// Lines on the event socket not yet read.
    events: VecDeque<String>,
    /// Recorders that have ended (the driver hears of a recorder's end by its own process,
    /// as the real one watches that process's pidfd).
    ended: Vec<u32>,
    now: Instant,
    wall: SystemTime,
}

impl World {
    fn new(seed: u64) -> World {
        let mut rng = Rng::new(seed);
        let two = rng.chance(50);
        let monitors: Vec<&'static str> = if two {
            MONITORS.to_vec()
        } else {
            vec![MONITORS[0]]
        };
        let mut workspaces = BTreeMap::new();
        let mut active = BTreeMap::new();
        for (i, m) in monitors.iter().enumerate() {
            let id = i as i32 + 1;
            workspaces.insert(id, (*m, 0));
            active.insert(*m, id);
        }
        World {
            focused: monitors[0],
            monitors,
            workspaces,
            active,
            layout: LAYOUTS[0],
            capturing: false,
            recorder: None,
            next_pid: 1000,
            events: VecDeque::new(),
            ended: Vec::new(),
            now: Instant::now(),
            wall: SystemTime::UNIX_EPOCH,
            rng,
        }
    }

    fn emit(&mut self, s: String) {
        self.events.push_back(s);
    }

    /// What a read of the compositor returns now.
    fn truth(&self) -> State {
        State {
            workspaces: self
                .workspaces
                .iter()
                .map(|(id, (m, w))| Workspace {
                    id: *id,
                    monitor: (*m).to_string(),
                    windows: *w,
                    app: String::new(),
                })
                .collect(),
            active: self
                .monitors
                .iter()
                .map(|m| ((*m).to_string(), self.active[m]))
                .collect(),
            focused_monitor: self.focused.to_string(),
            ..State::default()
        }
    }

    /// Leaves workspace `old` (as Hyprland does): an empty workspace nobody shows goes.
    fn left(&mut self, old: i32) {
        let shown = self.active.values().any(|a| *a == old);
        if !shown && self.workspaces.get(&old).is_some_and(|w| w.1 == 0) {
            self.workspaces.remove(&old);
            self.emit(format!("destroyworkspacev2>>{old},{old}"));
        }
    }

    /// Shows workspace `id` (made if new, on the focused monitor), focus following it to its
    /// monitor; the two events in either order (the driver must not care).
    fn switch(&mut self, id: i32) {
        if !self.workspaces.contains_key(&id) {
            self.workspaces.insert(id, (self.focused, 0));
            self.emit(format!("createworkspacev2>>{id},{id}"));
        }
        let mon = self.workspaces[&id].0;
        let old = self.active[mon];
        let focus_moves = mon != self.focused;
        self.active.insert(mon, id);
        self.focused = mon;
        let ws = format!("workspacev2>>{id},{id}");
        let fm = format!("focusedmonv2>>{mon},{id}");
        if focus_moves && self.rng.chance(50) {
            self.emit(fm);
            self.emit(ws);
        } else {
            self.emit(ws);
            if focus_moves {
                self.emit(fm);
            }
        }
        if old != id {
            self.left(old);
        }
    }

    /// One random thing happens.
    fn step(&mut self) {
        match self.rng.below(12) {
            0..=3 => {
                let id = 1 + self.rng.below(6) as i32;
                self.switch(id);
            }
            4 if self.monitors.len() > 1 => {
                // The pointer crosses to the other monitor.
                let other = *self
                    .monitors
                    .iter()
                    .find(|m| **m != self.focused)
                    .unwrap_or(&self.focused);
                self.focused = other;
                let id = self.active[other];
                self.emit(format!("focusedmonv2>>{other},{id}"));
            }
            5 => {
                let id = self.active[self.focused];
                if let Some(w) = self.workspaces.get_mut(&id) {
                    w.1 += 1;
                }
                self.emit("openwindow>>a1b2,1,kitty,kitty".into());
            }
            6 => {
                let id = self.active[self.focused];
                if let Some(w) = self.workspaces.get_mut(&id).filter(|w| w.1 > 0) {
                    w.1 -= 1;
                    self.emit("closewindow>>a1b2".into());
                }
            }
            7 => {
                // The main keyboard changes layout; or a virtual keyboard comes and goes
                // with no keymap name ("error"), then its own.
                if self.rng.chance(60) {
                    self.layout = self.rng.pick(&LAYOUTS);
                    let l = self.layout;
                    self.emit(format!("activelayout>>at-translated-set-2-keyboard,{l}"));
                } else {
                    self.emit("activelayout>>hl-virtual-keyboard,error".into());
                    self.emit("activelayout>>hl-virtual-keyboard,English (US)".into());
                }
            }
            8 if self.recorder.is_none() => {
                // A capture flips (a share, or a screenshot's instant); a running recorder
                // keeps its own capture on.
                super::trace(|| "world: capture flips".into());
                self.capturing = !self.capturing;
                let on = u8::from(self.capturing);
                self.emit(format!("screencast>>{on},0"));
            }
            9 => {
                // A recorder starts (its process first, then its capture) or ends.
                match self.recorder.take() {
                    None => {
                        super::trace(|| "world: recorder starts".into());
                        self.next_pid += 1;
                        self.recorder = Some(self.next_pid);
                        self.capturing = true;
                        self.emit("screencast>>1,0".into());
                    }
                    Some(pid) => {
                        super::trace(|| "world: recorder ends".into());
                        self.ended.push(pid);
                        self.capturing = false;
                        self.emit("screencast>>0,0".into());
                    }
                }
            }
            10 if self.monitors.len() > 1 => {
                // A workspace moves to the other monitor (if it is not the last there).
                let id = self.active[self.focused];
                let from = self.focused;
                let Some(to) = self.monitors.iter().copied().find(|m| *m != from) else {
                    return;
                };
                let others = self
                    .workspaces
                    .iter()
                    .filter(|(i, w)| w.0 == from && **i != id)
                    .map(|(i, _)| *i)
                    .next();
                let Some(stays) = others else {
                    return;
                };
                if let Some(w) = self.workspaces.get_mut(&id) {
                    w.0 = to;
                }
                let replaced = self.active[to];
                self.active.insert(to, id);
                self.active.insert(from, stays);
                self.focused = to;
                self.emit(format!("moveworkspacev2>>{id},{id},{to}"));
                self.left(replaced);
            }
            _ => {
                // Time passes.
                let ms = self.rng.below(40) as u64;
                self.now += Duration::from_millis(ms);
                self.wall += Duration::from_millis(ms);
            }
        }
    }
}

/// The driver: does what the tracker asks in the world, checking every state sent.
struct Run {
    w: World,
    t: Tracker,
    sent: Vec<State>,
}

impl Run {
    fn perform(&mut self, mut todo: Vec<Do>) -> Result<(), String> {
        while !todo.is_empty() {
            let mut next = Vec::new();
            for d in todo {
                match d {
                    Do::Send(s) => {
                        always(&s, &self.t)?;
                        self.sent.push(*s);
                    }
                    Do::Read => {
                        // The world may move on while the read is in flight.
                        if self.w.rng.chance(25) {
                            self.w.step();
                        }
                        let truth = self.w.truth();
                        next.extend(self.t.read(truth));
                    }
                    Do::FindRecorder => {
                        let r = self.w.recorder.map(|p| (p, "/tmp/r.mp4".to_string(), None));
                        next.extend(self.t.recorder_found(r));
                    }
                    Do::FindLayout => {
                        let l = Some(self.w.layout.to_string());
                        next.extend(self.t.layout_found(l));
                    }
                    // The world has no key-binding modes, configuration or layers.
                    Do::FindSubmapExit(_) | Do::FindConfigErrors | Do::KeepLayerRules => {}
                }
            }
            todo = next;
        }
        Ok(())
    }

    /// The driver's next move: a line, the recorder's end, or a due timer.
    fn deliver(&mut self) -> Result<bool, String> {
        if let Some(pid) = self.t.recorder()
            && let Some(i) = self.w.ended.iter().position(|p| *p == pid)
        {
            self.w.ended.remove(i);
            let d = self.t.recorder_ended();
            return self.perform(d).map(|()| true);
        }
        if let Some(due) = self.t.deadline()
            && due <= self.w.now
        {
            let d = self.t.tick(self.w.now);
            return self.perform(d).map(|()| true);
        }
        let Some(line) = self.w.events.pop_front() else {
            return Ok(false);
        };
        super::trace(|| format!("line {line}"));
        let d = self.t.line(&line, self.w.now, self.w.wall, false);
        self.perform(d).map(|()| true)
    }

    /// The world goes quiet: every event handled, time run past every timer.
    fn quiet(&mut self) -> Result<(), String> {
        loop {
            while self.deliver()? {}
            match self.t.deadline() {
                Some(d) => {
                    self.w.now = self.w.now.max(d);
                }
                None => break,
            }
        }
        Ok(())
    }
}

/// Checked on every state sent.
fn always(s: &State, t: &Tracker) -> Result<(), String> {
    if s.layout != t.extra.layout {
        return Err(format!(
            "a state went out without the layout: {:?} (known {:?})",
            s.layout, t.extra.layout
        ));
    }
    if s.screencast != t.extra.casting {
        return Err("a state went out without the recording indicator".into());
    }
    for (m, id) in &s.active {
        if let Some(ws) = s.workspaces.iter().find(|w| w.id == *id)
            && ws.monitor != *m
        {
            return Err(format!(
                "{m} is shown on workspace {id}, which the same state puts on {}: {:?}",
                ws.monitor, s.active
            ));
        }
    }
    Ok(())
}

/// Checked when the world is quiet.
fn settled(r: &Run) -> Result<(), String> {
    let Some(last) = r.sent.last() else {
        return Err("nothing was ever sent".into());
    };
    let truth = r.w.truth();
    if last.workspaces != truth.workspaces
        || last.active != truth.active
        || last.focused_monitor != truth.focused_monitor
    {
        return Err(format!(
            "quiet, the bar shows\n  {:?} on {:?}\nbut Hyprland has\n  {:?} on {:?}",
            last.active, last.focused_monitor, truth.active, truth.focused_monitor
        ));
    }
    if last.layout != r.w.layout {
        return Err(format!(
            "quiet, the layout shown is {:?}, the keyboard's {:?}",
            last.layout, r.w.layout
        ));
    }
    let want = r.w.recorder.is_some() || r.w.capturing;
    if last.screencast != want {
        return Err(format!(
            "quiet, the recording indicator is {} while {} (recorder {:?})",
            last.screencast,
            if r.w.capturing {
                "capturing"
            } else {
                "not capturing"
            },
            r.w.recorder
        ));
    }
    if r.t.deadline().is_some() {
        return Err("quiet, a timer is still armed".into());
    }
    Ok(())
}

const STEPS: usize = 400;

fn run(seed: u64) -> Result<u64, String> {
    let w = World::new(seed);
    let t = Tracker::new(None, w.layout.to_string());
    let mut r = Run {
        w,
        t,
        sent: Vec::new(),
    };
    let mut digest = Digest::new();
    r.perform(vec![Do::Read])?;
    for step in 0..STEPS {
        let res = match r.w.rng.below(10) {
            0..=4 => {
                r.w.step();
                Ok(())
            }
            _ => r.deliver().map(|_| ()),
        };
        res.map_err(|e| format!("step {step}: {e}"))?;
        if step % 40 == 39 || step == STEPS - 1 {
            r.quiet().map_err(|e| format!("step {step}: {e}"))?;
            settled(&r).map_err(|e| format!("step {step}: {e}"))?;
            if let Some(s) = r.sent.last() {
                digest.add(&format!("{:?}{:?}{}", s.active, s.workspaces, s.layout));
            }
        }
    }
    Ok(digest.value())
}

#[test]
fn seeds() {
    super::seeds("hyprland", 300, run);
}
