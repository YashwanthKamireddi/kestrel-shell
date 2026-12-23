//! A destructive action that can't be undone, asked once before it acts ("End Firefox?",
//! "Restart?"): one armed state for the whole surface, held only where it was asked. What can
//! be undone is never asked (`app::undo`).
//!
//! Five separate flags did this before (a process, a command, a window action, a port, the
//! clipboard's Delete all), each cleared by its own list of paths; "Delete all but the pinned"
//! stayed armed after Esc closed its menu, so the next opening of the menu deleted the history
//! on one press (critique of 2026-12-14). Now an arm carries its place (the opening, the menu
//! by its number, the row and the query) and `asks` acts only when the second press comes in
//! that same place: closing the menu or the surface, typing, or another row ends it by
//! construction, whatever path got there. Moving the keys away also ends it (`disarm`), so
//! coming back to the row asks again.

use super::*;

/// What is asked.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Arm {
    /// A process ended (`!`), by its pid.
    Process(u32),
    /// A command that asks ("Restart?").
    Command(Command),
    /// A window action that asks, on the window by its address.
    Window(String, crate::panels::window_menu::Do),
    /// A port's program stopped, by its pid.
    Port(u32),
    /// A container stopped, by its id.
    Container(String),
    /// Every marked row closed or ended (`many`): asked once for all of them.
    Many(super::many::Bulk),
}

/// Where it was asked: the opening, the menu (its number: a menu opened again is another),
/// the row pressed and the query.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Place {
    opening: u64,
    menu: u64,
    row: usize,
    query: String,
}

/// The armed action and where it was asked.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Armed {
    what: Arm,
    at: Place,
}

fn place(st: &State, row: usize) -> Place {
    Place {
        opening: st.opening,
        menu: st.menus,
        row,
        query: st.query.clone(),
    }
}

/// What row `e` asks before it acts, if it does: what can't be undone, each destructive action
/// on a live thing (a window closed or force-quit, a process ended, a port's program or a
/// container stopped: its chord is one key, Ctrl+D) and the commands that end the session
/// ("Restart?"). What can be undone acts at once (`app::undo`): the clipboard's Delete all.
pub(super) fn arm_of(e: &Entry<'_>) -> Option<Arm> {
    use crate::panels::window_menu::Do;
    match e {
        Entry::Process(p) if super::running::endable(p) => Some(Arm::Process(p.pid)),
        Entry::Command(c) if c.confirm().is_some() => Some(Arm::Command(c.clone())),
        Entry::WindowDo(w, d) if *d == Do::Close || d.confirm(w).is_some() => {
            Some(Arm::Window(w.address.clone(), *d))
        }
        Entry::PortDo(p, PortDo::Stop) => p.pid.map(Arm::Port),
        Entry::ContainerDo(c, ContainerDo::Stop) => Some(Arm::Container(c.id.clone())),
        Entry::Container(c) if super::running::container_default(c) == ContainerDo::Stop => {
            Some(Arm::Container(c.id.clone()))
        }
        Entry::Many(b) if b.asks() => Some(Arm::Many(b.clone())),
        _ => None,
    }
}

/// What a window action or a container's stop asks once armed ("Close Firefox?", "Stop
/// db?"); None for the rest (their own titles say it).
pub(super) fn question(e: &Entry<'_>) -> Option<String> {
    use crate::panels::window_menu::Do;
    match e {
        Entry::WindowDo(w, Do::Close) => Some(format!(
            "Close {}?",
            crate::services::apps::name_for_class(&w.class)
        )),
        Entry::WindowDo(w, d) => d.confirm(w),
        Entry::ContainerDo(c, ContainerDo::Stop) | Entry::Container(c) => {
            Some(format!("Stop {}?", c.name))
        }
        _ => None,
    }
}

/// Whether row `e` is asked now (its question shown): armed, in this opening, menu and query.
pub(super) fn asked(st: &State, e: &Entry<'_>) -> bool {
    let Some(a) = st.armed.now() else {
        return false;
    };
    let here = place(st, a.at.row);
    arm_of(e).is_some_and(|what| a.what == what && a.at == here)
}

/// Row `row` pressed, which asks `what` first (`arm_of`): true when it only asks now (armed
/// here; the press does nothing more), false when it acts (it asks nothing, or it was asked
/// here already: the arm goes).
pub(super) fn asks(st: &mut State, what: Option<Arm>, row: usize) -> bool {
    let Some(what) = what else {
        return false;
    };
    let at = place(st, row);
    !st.armed.press(Armed { what, at })
}

/// Nothing asked any more (the keys moved, the list changed under it).
pub(super) fn disarm(st: &mut State) {
    st.armed.clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn port(pid: u32) -> crate::services::ports::Port {
        crate::services::ports::Port {
            port: 8000,
            exposed: false,
            pid: Some(pid),
            program: "python".into(),
            connections: 0,
        }
    }

    /// Armed in one menu, the press acts only in that menu: Esc and the menu opened again, the
    /// surface opened again, another row or a typed letter each ask again (critique of
    /// 2026-12-14: "Delete all but the pinned" stayed armed after Esc).
    #[test]
    fn an_arm_holds_only_where_it_was_asked() {
        let mut st = State::default();
        let p = port(42);
        let stop = Entry::PortDo(&p, PortDo::Stop);
        let copy = Entry::PortDo(&p, PortDo::Copy);
        assert!(
            !asks(&mut st, arm_of(&copy), 0),
            "a row that never asks acts"
        );
        assert!(asks(&mut st, arm_of(&stop), 2), "asked first");
        assert!(asked(&st, &stop));
        assert!(!asks(&mut st, arm_of(&stop), 2), "the second press acts");
        assert!(!asked(&st, &stop));
        // The menu closed and opened again.
        assert!(asks(&mut st, arm_of(&stop), 2));
        st.menus += 1;
        assert!(!asked(&st, &stop));
        assert!(asks(&mut st, arm_of(&stop), 2), "asks again");
        // The surface opened again.
        st.opening += 1;
        assert!(asks(&mut st, arm_of(&stop), 2), "asks again");
        // Another row, a letter typed.
        assert!(asks(&mut st, arm_of(&stop), 3), "another row asks again");
        st.query.push('x');
        assert!(
            asks(&mut st, arm_of(&stop), 3),
            "a letter typed: asks again"
        );
        assert!(!asks(&mut st, arm_of(&stop), 3));
    }
}
