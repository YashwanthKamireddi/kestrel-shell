//! What can be done to an open window: one list for the launcher (a window row's actions) and
//! the overview (a window's menu). The window menus of GNOME (Alt+Space) and KDE, PowerToys'
//! Always on Top, through Hyprland's own dispatchers (`compositor::WindowOp`): the changes come
//! first, then where it goes, then ending it, Close last as GNOME's and KDE's menus put it.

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
    /// Its app's window rule in Settings.
    Rules,
    /// End its process at once (asked first).
    ForceQuit,
    Close,
}

/// What may be done to `w` now, in the order shown. `workspaces` are the workspaces there are
/// (by id): it can move to each but its own, and to the first free one.
pub fn list(w: &hyprland::Window, workspaces: &[i32]) -> Vec<Do> {
    let mut v = vec![Do::Fullscreen, Do::Float];
    // Hyprland pins only a window that is not fullscreen.
    if w.fullscreen == 0 {
        v.push(Do::Pin);
    }
    v.extend(targets(w, workspaces).into_iter().map(Do::MoveTo));
    if !w.class.is_empty() {
        v.push(Do::Rules);
    }
    v.extend([Do::ForceQuit, Do::Close]);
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
            Do::Rules => Icon::Settings,
            Do::ForceQuit => Icon::Ban,
            Do::Close => Icon::X,
        }
    }

    /// What it asks before it acts ("Force quit Firefox?"): the first press arms it, the
    /// second does it, as ending a process in the launcher asks.
    pub fn confirm(self, w: &hyprland::Window) -> Option<String> {
        match self {
            Do::ForceQuit => Some(format!("Force quit {}?", apps::name_for_class(&w.class))),
            _ => None,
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
            Do::MoveTo(id) => WindowOp::MoveTo(id),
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
        let l = list(&w, &[1]);
        assert_eq!(l.first(), Some(&Do::Fullscreen));
        assert_eq!(l.last(), Some(&Do::Close));
        assert!(l.contains(&Do::Pin) && l.contains(&Do::MoveTo(2)));
        assert_eq!(Do::Float.title(&w), "Float");
        w.floating = true;
        w.pinned = true;
        assert_eq!(Do::Float.title(&w), "Tile");
        assert_eq!(Do::Pin.title(&w), "Unpin");
        // Fullscreen: it cannot be pinned.
        w.fullscreen = 2;
        assert!(!list(&w, &[1]).contains(&Do::Pin));
        assert_eq!(Do::Fullscreen.title(&w), "Leave fullscreen");
        assert!(Do::ForceQuit.confirm(&w).is_some() && Do::Close.confirm(&w).is_none());
    }
}
