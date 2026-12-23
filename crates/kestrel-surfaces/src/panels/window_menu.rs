//! What can be done to an open window: one list for the launcher (a window row's actions) and
//! the overview (a window's menu). The window menus of GNOME (Alt+Space: Always on Top, Move to
//! Monitor) and KDE, PowerToys' Always on Top, through Hyprland's own dispatchers
//! (`compositor::WindowOp`): the changes come first, then where it goes, then Close, its window
//! rules, and Force quit last, apart from Close (DESIGN-SYSTEM §12 #6: the destructive action
//! at the far end, never beside the frequent one). Close and Force quit each ask once.
#![deny(clippy::disallowed_methods)]

use crate::keymap::{Bind, Run};
use crate::services::compositor::{self, WindowOp};
use crate::services::{apps, hyprland};
use crate::ui::Icon;

/// One thing to do to a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Do {
    Fullscreen,
    Float,
    Pin,
    MoveTo(i32),
    /// To another monitor: onto the workspace it shows (what Hyprland's own move to a monitor
    /// does, `hl.dsp.window.move({ monitor })`: `CA::moveToWorkspace(m_activeWorkspace)`), the
    /// monitor named by where it sits.
    ToMonitor(i32, Side),
    /// Its app's window rule in Settings.
    Rules,
    /// End its process at once (asked first).
    ForceQuit,
    /// Asked to close (asked first, as it ends what the window shows).
    Close,
}

/// Where another monitor sits from the window's own (GNOME's "Move to Monitor Left").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// The only other one.
    Other,
    Left,
    Right,
    Above,
    Below,
}

/// Where a window can go: the workspaces there are, and each monitor with a picture of its own
/// (its name, the workspace it shows and its top-left corner), read from Hyprland's state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Places {
    pub workspaces: Vec<i32>,
    monitors: Vec<(String, i32, (f32, f32))>,
    /// Each workspace's monitor.
    homes: Vec<(i32, String)>,
}

impl Places {
    pub fn of(h: &hyprland::State) -> Places {
        let at = |name: &str| {
            h.origins
                .iter()
                .find(|(m, _)| m == name)
                .map_or((0.0, 0.0), |(_, p)| *p)
        };
        Places {
            workspaces: h.workspaces.iter().map(|w| w.id).collect(),
            monitors: h
                .active
                .iter()
                .map(|(m, ws)| (m.clone(), *ws, at(m)))
                .collect(),
            homes: h
                .workspaces
                .iter()
                .map(|w| (w.id, w.monitor.clone()))
                .collect(),
        }
    }

    /// The other monitors `w` can go to, each by the workspace it shows and its side: "the
    /// other monitor" when there is one other, else by where each sits (the nearest on each
    /// side; a further one is reached through its workspace's row).
    fn monitors_for(&self, w: &hyprland::Window) -> Vec<(i32, Side)> {
        let Some((_, home)) = self.homes.iter().find(|(id, _)| *id == w.workspace) else {
            return Vec::new();
        };
        let Some(&(_, _, (hx, hy))) = self.monitors.iter().find(|(m, ..)| m == home) else {
            return Vec::new();
        };
        let others: Vec<(i32, (f32, f32))> = self
            .monitors
            .iter()
            .filter(|(m, ws, _)| m != home && *ws > 0)
            .map(|(_, ws, p)| (*ws, *p))
            .collect();
        if let [(ws, _)] = others[..] {
            return vec![(ws, Side::Other)];
        }
        let mut out: Vec<(i32, Side, f32)> = Vec::new();
        for (ws, (x, y)) in others {
            let (dx, dy) = (x - hx, y - hy);
            let side = if dx.abs() >= dy.abs() {
                if dx < 0.0 { Side::Left } else { Side::Right }
            } else if dy < 0.0 {
                Side::Above
            } else {
                Side::Below
            };
            let far = dx.abs() + dy.abs();
            match out.iter_mut().find(|(_, s, _)| *s == side) {
                Some(near) if far < near.2 => *near = (ws, side, far),
                Some(_) => {}
                None => out.push((ws, side, far)),
            }
        }
        out.into_iter().map(|(ws, side, _)| (ws, side)).collect()
    }
}

/// What may be done to `w` now, in the order shown: it can move to each workspace but its own,
/// to the first free one, and to each other monitor.
pub fn list(w: &hyprland::Window, places: &Places) -> Vec<Do> {
    let mut v = vec![Do::Fullscreen, Do::Float];
    // Hyprland pins only a window that is not fullscreen.
    if w.fullscreen == 0 {
        v.push(Do::Pin);
    }
    v.extend(targets(w, &places.workspaces).into_iter().map(Do::MoveTo));
    v.extend(
        places
            .monitors_for(w)
            .into_iter()
            .map(|(ws, side)| Do::ToMonitor(ws, side)),
    );
    v.push(Do::Close);
    if !w.class.is_empty() {
        v.push(Do::Rules);
    }
    v.push(Do::ForceQuit);
    v
}

/// The workspaces a window can move to: every one there is but its own, and the first free
/// number (a new workspace).
fn targets(w: &hyprland::Window, workspaces: &[i32]) -> Vec<i32> {
    let mut ids: Vec<i32> = workspaces.iter().copied().filter(|id| *id > 0).collect();
    ids.sort_unstable();
    ids.dedup();
    let free = (1..).find(|id| !ids.contains(id)).unwrap_or(1);
    // (A window on the scratchpad has workspace 0: it can go to any of them.)
    ids.retain(|id| *id != w.workspace);
    ids.push(free);
    ids
}

impl Do {
    /// Its row's words, as it would change `w` ("Float" or "Tile").
    pub fn title(self, w: &hyprland::Window) -> String {
        match self {
            Do::Fullscreen if w.fullscreen == 2 => "Leave fullscreen".into(),
            Do::Fullscreen => "Fullscreen".into(),
            Do::Float if w.floating => "Tile".into(),
            Do::Float => "Float".into(),
            Do::Pin if w.pinned => "Unpin".into(),
            Do::Pin => "Pin".into(),
            Do::MoveTo(id) => format!("Move to workspace {id}"),
            Do::ToMonitor(_, Side::Other) => "Move to the other monitor".into(),
            Do::ToMonitor(_, Side::Left) => "Move to the monitor on the left".into(),
            Do::ToMonitor(_, Side::Right) => "Move to the monitor on the right".into(),
            Do::ToMonitor(_, Side::Above) => "Move to the monitor above".into(),
            Do::ToMonitor(_, Side::Below) => "Move to the monitor below".into(),
            Do::Rules => "Window rules".into(),
            Do::ForceQuit => "Force quit".into(),
            Do::Close => "Close".into(),
        }
    }

    /// The line under its words: what it does when that is not plain from them.
    pub fn note(self, w: &hyprland::Window, workspaces: &[i32]) -> String {
        match self {
            Do::Pin if !w.pinned => "On top, on every workspace".into(),
            Do::MoveTo(id) if !workspaces.contains(&id) => "A new workspace".into(),
            Do::ToMonitor(id, _) => format!("Onto workspace {id}"),
            Do::Rules => format!("{} in Settings", apps::name_for_class(&w.class)),
            Do::ForceQuit => "Unsaved work is lost".into(),
            _ => String::new(),
        }
    }

    pub fn icon(self, w: &hyprland::Window) -> Icon {
        match self {
            Do::Fullscreen if w.fullscreen == 2 => Icon::FullscreenExit,
            Do::Fullscreen => Icon::Fullscreen,
            Do::Float if w.floating => Icon::LayoutGrid,
            Do::Float => Icon::PictureInPicture,
            Do::Pin if w.pinned => Icon::PinOff,
            Do::Pin => Icon::Pin,
            Do::MoveTo(_) => Icon::Move,
            Do::ToMonitor(..) => Icon::Monitor,
            Do::Rules => Icon::Settings,
            Do::ForceQuit => Icon::Ban,
            Do::Close => Icon::X,
        }
    }

    /// What it asks before it acts ("Close Firefox?"): the first press arms it, the second
    /// does it, as ending a process in the launcher asks.
    pub fn confirm(self, w: &hyprland::Window) -> Option<String> {
        let name = || apps::name_for_class(&w.class);
        match self {
            Do::ForceQuit => Some(format!("Force quit {}?", name())),
            Do::Close => Some(format!("Close {}?", name())),
            _ => None,
        }
    }

    /// The keys of the user's own Hyprland bind that does it (U1: `keymap`), if the user has one: the
    /// dispatcher it runs (Super+Q for `window.close`), and for a move, the workspace it names.
    pub fn keys(self, binds: &[Bind]) -> Option<&[String]> {
        let dispatch = |name: &str, ws: Option<i64>| {
            binds
                .iter()
                .find(|b| b.run == Run::Dispatch(name.into(), ws))
                .map(|b| b.keys.as_slice())
        };
        match self {
            Do::Close => dispatch("window.close", None),
            Do::Fullscreen => dispatch("window.fullscreen", None),
            Do::Float => dispatch("window.float", None),
            Do::Pin => dispatch("window.pin", None),
            Do::MoveTo(n) => dispatch("window.move", Some(i64::from(n))),
            // The user's binds move to a monitor by direction, relative to the focused window, not to
            // this one: none is this action.
            Do::ToMonitor(..) | Do::Rules | Do::ForceQuit => None,
        }
    }

    /// It done to `w`, as a panel asks the shell.
    pub fn act<M>(self, w: &hyprland::Window) -> super::action::Action<M> {
        use super::action::Action as Act;
        let op = match self {
            Do::Rules => return Act::WindowRule(w.class.clone()),
            Do::Fullscreen => WindowOp::Fullscreen,
            Do::Float => WindowOp::Float,
            Do::Pin => WindowOp::Pin,
            Do::MoveTo(id) | Do::ToMonitor(id, _) => WindowOp::MoveTo(id),
            Do::ForceQuit => WindowOp::Kill,
            Do::Close => WindowOp::Close,
        };
        Act::Dispatch(compositor::Action::Window(w.address.clone(), op))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(workspace: i32) -> hyprland::Window {
        hyprland::Window {
            address: "0x1".into(),
            class: "firefox".into(),
            workspace,
            ..Default::default()
        }
    }

    fn places(workspaces: &[i32]) -> Places {
        Places {
            workspaces: workspaces.to_vec(),
            ..Default::default()
        }
    }

    #[test]
    fn a_window_moves_to_every_other_workspace_and_a_new_one() {
        assert_eq!(targets(&win(2), &[1, 2, 4]), [1, 4, 3]);
        assert_eq!(targets(&win(1), &[1]), [2]);
        // On the scratchpad: back to any of them.
        let mut w = win(0);
        w.special = "special:special".into();
        assert_eq!(targets(&w, &[1, 2]), [1, 2, 3]);
    }

    #[test]
    fn the_list_follows_the_window() {
        let mut w = win(1);
        let l = list(&w, &places(&[1]));
        assert_eq!(l.first(), Some(&Do::Fullscreen));
        // Force quit at the far end, apart from Close.
        assert_eq!(l.last(), Some(&Do::ForceQuit));
        let close = l.iter().position(|d| *d == Do::Close).unwrap();
        assert!(close + 1 < l.len() - 1);
        assert!(l.contains(&Do::Pin) && l.contains(&Do::MoveTo(2)));
        assert_eq!(Do::Float.title(&w), "Float");
        w.floating = true;
        w.pinned = true;
        assert_eq!(Do::Float.title(&w), "Tile");
        assert_eq!(Do::Pin.title(&w), "Unpin");
        // Fullscreen: it cannot be pinned.
        w.fullscreen = 2;
        assert!(!list(&w, &places(&[1])).contains(&Do::Pin));
        assert_eq!(Do::Fullscreen.title(&w), "Leave fullscreen");
        assert!(Do::ForceQuit.confirm(&w).is_some() && Do::Close.confirm(&w).is_some());
        assert!(Do::Float.confirm(&w).is_none());
    }

    /// A window goes to the workspace another monitor shows, named by where that monitor sits,
    /// never to its own monitor.
    #[test]
    fn a_window_moves_to_the_other_monitors() {
        let h = hyprland::State {
            workspaces: [(1, "eDP-1"), (2, "HDMI-A-1"), (3, "DP-1")]
                .map(|(id, m)| hyprland::Workspace {
                    id,
                    monitor: m.into(),
                    ..Default::default()
                })
                .to_vec(),
            active: vec![("eDP-1".into(), 1), ("HDMI-A-1".into(), 2)],
            origins: vec![
                ("eDP-1".into(), (0.0, 0.0)),
                ("HDMI-A-1".into(), (1920.0, 0.0)),
            ],
            ..Default::default()
        };
        let p = Places::of(&h);
        assert_eq!(p.monitors_for(&win(1)), [(2, Side::Other)]);
        assert_eq!(p.monitors_for(&win(2)), [(1, Side::Other)]);
        let mut three = h.clone();
        three.active.push(("DP-1".into(), 3));
        three.origins.push(("DP-1".into(), (-1920.0, 0.0)));
        let p = Places::of(&three);
        assert_eq!(p.monitors_for(&win(1)), [(2, Side::Right), (3, Side::Left)]);
        assert_eq!(
            Do::ToMonitor(2, Side::Other).title(&win(1)),
            "Move to the other monitor"
        );
    }
}
