//! "Back": the way to where you were is one key (docs/research/POWER-USERS-2026-12-14.md §5.3,
//! Iqbal and Horvitz on the cost of the way back). Every jump kestrel makes from the window in
//! front to another (a Command result, `kestrel app`, `agent next`, a notification acted on,
//! the Desk's agents, the overview: each a window focused through the compositor,
//! `Message::Dispatch`, or a herdr pane) keeps the window it left. An app started or a link
//! opened is no jump and leaves the way back as it was, and so is Alt+Tab (`Message::Switched`):
//! it is its own way back, one key away. A jump takes the place of the way back shown only once
//! it has landed (`App::jump`): replaced as it was made, the island's Back went at the moment
//! of the jump and came back a frame later, moving the island's middle each time. `kestrel back`, `agent next`
//! pressed again, and the Command surface's and the Desk's "Back to" rows return there; again,
//! back the other way (as Alt+Tab between two, and Hyprland's workspace back-and-forth). The
//! jump is kept only while the window it landed on keeps the focus (critique A20: an hour later
//! a stale way back must not win); with none kept, or its window gone, Hyprland's own focus
//! history says where you were.

use super::*;
pub use crate::panels::cx::{Back, after_jump};

impl App {
    /// Kestrel is about to move the keyboard to another window (or start one): the window in
    /// front now is where "back" goes.
    pub(crate) fn jumped(&mut self) {
        self.jump = Back::jumped(&self.hypr.window_address);
    }

    /// After every Hyprland state: a jump made lands (it becomes the way back), else the way
    /// back follows the focus (`Back::follow`); the agent triage run follows it too
    /// (`App::attention_follows_focus`).
    pub(crate) fn landed(&mut self) {
        let focused = &self.hypr.window_address;
        Back::follow(&mut self.jump, focused);
        if self.jump.as_ref().is_some_and(|j| j.landed.is_some()) {
            self.back = self.jump.take();
        } else {
            Back::follow(&mut self.back, focused);
        }
        self.attention_follows_focus();
        self.note_focus();
    }

    /// The recent-use order follows the focus, a window counting only once it kept the focus
    /// `DWELL`: when the focus moves on, the window it left goes first if it was held that long
    /// (a pointer passing over it with `follow_mouse` doesn't count). A window chosen (Alt+Tab
    /// let go on it, a click in the overview, a Command result: `focus_chosen`) counts from the
    /// moment it has the focus, as niri commits a window at once on a deliberate act: Alt+Tab,
    /// Alt+Tab again within the dwell left the window just switched to out of the order, and a
    /// third Alt+Tab went to another window than the one before. Closed windows drop out.
    /// Handed to the switcher and the overview as `hypr.recent`, with the focused window first.
    pub(crate) fn note_focus(&mut self) {
        const DWELL: std::time::Duration = std::time::Duration::from_millis(750);
        let now = std::time::Instant::now();
        let current = self.hypr.window_address.clone();
        // Since when the window focused now counts as held: a chosen one, already.
        let held_from = |chosen: &mut Option<String>| {
            if chosen.as_deref() == Some(current.as_str()) {
                *chosen = None;
                now.checked_sub(DWELL).unwrap_or(now)
            } else {
                now
            }
        };
        match &self.focus_since {
            Some((left, since)) if *left != current => {
                if now.duration_since(*since) >= DWELL {
                    let left = left.clone();
                    self.mru.retain(|a| *a != left);
                    self.mru.insert(0, left);
                }
                self.focus_since = (!current.is_empty())
                    .then(|| (current.clone(), held_from(&mut self.focus_chosen)));
            }
            None if !current.is_empty() => {
                self.focus_since = Some((current.clone(), held_from(&mut self.focus_chosen)));
            }
            _ => {}
        }
        let open: std::collections::HashSet<&str> = self
            .hypr
            .windows
            .iter()
            .map(|w| w.address.as_str())
            .collect();
        self.mru.retain(|a| open.contains(a.as_str()));
        let mut recent = Vec::with_capacity(self.mru.len() + 1);
        if !current.is_empty() {
            recent.push(current.clone());
        }
        recent.extend(self.mru.iter().filter(|a| **a != current).cloned());
        self.hypr.recent = recent;
    }

    /// The window the "Back to" rows offer (`after_jump`).
    pub(crate) fn way_back(&self) -> Option<&services::hyprland::Window> {
        after_jump(self.back.as_ref(), &self.hypr)
    }

    /// `kestrel back`: to the window the last jump left (the jump back is a jump too, so again
    /// goes the other way); with none kept or it closed, the window focused before this one.
    pub(crate) fn go_back(&mut self) -> Task<Message> {
        match back_target(self.back.as_ref(), &self.hypr) {
            Some(w) => {
                let to = services::compositor::Action::FocusWindow(w.address.clone());
                crate::app::route::close_then(self, Message::Dispatch(to))
            }
            None => Task::done(Message::Failed(
                "Not gone back".into(),
                "No other window to go back to.".into(),
            )),
        }
    }
}

/// Where "back" goes: the window the last jump left, while it is open and not the one in
/// front; else the most recently focused other window (Hyprland's focus history).
pub fn back_target<'a>(
    back: Option<&Back>,
    hypr: &'a services::hyprland::State,
) -> Option<&'a services::hyprland::Window> {
    let now = hypr.window_address.as_str();
    if let Some(w) = back.and_then(|b| {
        hypr.windows
            .iter()
            .find(|w| w.address == b.before && w.address != now)
    }) {
        return Some(w);
    }
    hypr.windows
        .iter()
        .filter(|w| w.address != now && w.special.is_empty())
        .min_by_key(|w| w.focus)
}

#[cfg(test)]
mod tests {
    use super::*;
    use services::hyprland::{State, Window};

    fn win(address: &str, focus: i32) -> Window {
        Window {
            address: address.into(),
            focus,
            ..Default::default()
        }
    }

    #[test]
    fn back_goes_to_where_the_jump_left_else_the_focus_history() {
        let hypr = State {
            windows: vec![win("a", 0), win("b", 2), win("c", 1)],
            window_address: "a".into(),
            ..Default::default()
        };
        let kept = Back {
            before: "b".into(),
            landed: Some("a".into()),
        };
        assert_eq!(
            back_target(Some(&kept), &hypr).map(|w| w.address.as_str()),
            Some("b")
        );
        assert_eq!(
            after_jump(Some(&kept), &hypr).map(|w| w.address.as_str()),
            Some("b")
        );
        // No jump kept: the window focused before this one.
        assert_eq!(
            back_target(None, &hypr).map(|w| w.address.as_str()),
            Some("c")
        );
        assert!(after_jump(None, &hypr).is_none());
        // Its window closed: the focus history.
        let gone = Back {
            before: "z".into(),
            landed: None,
        };
        assert_eq!(
            back_target(Some(&gone), &hypr).map(|w| w.address.as_str()),
            Some("c")
        );
        assert!(after_jump(Some(&gone), &hypr).is_none());
    }

    /// Critique A20: `agent next`'s way back, step by step. It goes back only from the window
    /// the jump landed on, and is forgotten once the focus leaves that window (before, it
    /// stayed until the next press, an hour later sending "next" back to a stale window ahead
    /// of a newly waiting agent).
    #[test]
    fn the_way_back_is_forgotten_once_the_focus_leaves_where_it_landed() {
        // Jumped from A; Hyprland still says A, then the agent's window B.
        let mut back = Back::jumped("A");
        Back::follow(&mut back, "A");
        assert_eq!(back.as_ref().and_then(|b| b.landed.clone()), None);
        Back::follow(&mut back, "B");
        assert_eq!(back.as_ref().and_then(|b| b.landed.as_deref()), Some("B"));
        // Still on B: next goes back to A.
        Back::follow(&mut back, "B");
        assert!(back.as_ref().is_some_and(|b| b.went_back_from("B")));
        // The focus moved on to C: forgotten, and a later press on B is a new jump.
        Back::follow(&mut back, "C");
        assert_eq!(back, None);
        Back::follow(&mut back, "B");
        assert_eq!(back, None);
        // No window focused at all counts as leaving too.
        let mut back = Back::jumped("A");
        Back::follow(&mut back, "B");
        Back::follow(&mut back, "");
        assert_eq!(back, None);
        // Pressed from somewhere else than where it landed: no way back.
        let mut back = Back::jumped("A");
        Back::follow(&mut back, "B");
        assert!(back.as_ref().is_some_and(|b| !b.went_back_from("D")));
        // A jump made with no window focused keeps no way back.
        assert_eq!(Back::jumped(""), None);
    }
}
