//! What the user did last (U8, docs/research/POWER-USERS-2026-12-14.md §5.8): with nothing typed,
//! the Command surface lists the last few things acted on from it (a window, a project, a
//! command, a clip), newest first, before the apps by use: returning or repeating, the
//! commonest act, is Super then Enter (or Alt+N). VS Code's recently used commands, JetBrains'
//! recent files and Firefox's adaptive history do the same. Each is kept by what finds it
//! again (`state::Recent`): one gone since (a window closed, a clip deleted) is not shown.

use super::*;
use crate::state::Recent;

/// The most kept, and shown.
const KEPT: usize = 8;
const SHOWN: usize = 5;

/// What row `e` is kept as, if it is one worth repeating.
pub(super) fn of(e: &Entry<'_>) -> Option<Recent> {
    Some(match e {
        Entry::Window(w) => Recent::Window {
            address: w.address.clone(),
            class: w.class.clone(),
        },
        Entry::Dev(dev::Row::Project(p)) => Recent::Project {
            dir: p.dir.clone(),
            name: p.name.clone(),
        },
        Entry::Verb(v) => Recent::Verb {
            title: v.title.into(),
        },
        Entry::Setting(p) => Recent::Setting { page: p.slug() },
        Entry::Command(c @ Command::Open(_)) => Recent::Panel {
            name: c.panel()?.into(),
        },
        Entry::Switch(w) => Recent::Switch {
            name: w.name().into(),
        },
        Entry::Clock(a) => Recent::Clock {
            line: crate::clocks::line(a)?,
        },
        Entry::Run(line) => Recent::Run { line: line.clone() },
        Entry::Quicklink(l, args) => Recent::Link {
            name: l.name.clone(),
            args: (*args).to_string(),
        },
        Entry::Clip(c) => Recent::Clip { id: c.entry.id },
        _ => return None,
    })
}

/// `r` acted on: first, kept.
pub(super) fn push(st: &mut State, r: Recent) {
    st.recents.retain(|x| *x != r);
    st.recents.insert(0, r);
    st.recents.truncate(KEPT);
    let kept = st.recents.clone();
    crate::state::update(|s| s.command.recent = kept);
    st.recent_projects = projects(&st.recents);
}

/// The kept ones as read at an opening, and the projects among them (a project's row needs one
/// to point at before the projects are read).
pub(super) fn load(st: &mut State) {
    st.recents = crate::state::get(|s| s.command.recent.clone());
    st.recent_projects = projects(&st.recents);
}

fn projects(list: &[Recent]) -> Vec<crate::services::agents::Project> {
    list.iter()
        .filter_map(|r| match r {
            Recent::Project { dir, name } => Some(crate::services::agents::Project {
                name: name.clone(),
                dir: dir.clone(),
                recent: Vec::new(),
            }),
            _ => None,
        })
        .collect()
}

/// The rows for the kept ones still there, newest first, a few at most.
pub(super) fn rows<'a>(st: &'a State, live: &'a Live) -> Vec<Entry<'a>> {
    st.recents
        .iter()
        .filter_map(|r| row(r, st, live))
        .take(SHOWN)
        .collect()
}

fn row<'a>(r: &'a Recent, st: &'a State, live: &'a Live) -> Option<Entry<'a>> {
    Some(match r {
        Recent::Window { address, class } => Entry::Window(
            live.windows
                .iter()
                .find(|w| w.address == *address)
                .or_else(|| {
                    live.windows
                        .iter()
                        .filter(|w| w.class == *class)
                        .min_by_key(|w| w.focus)
                })?,
        ),
        Recent::Project { dir, .. } => Entry::Dev(dev::Row::Project(
            st.recent_projects.iter().find(|p| p.dir == *dir)?,
        )),
        Recent::Verb { title } => {
            Entry::Verb(super::verbs::VERBS.iter().find(|v| v.title == title)?)
        }
        Recent::Setting { page } => Entry::Setting(crate::panels::settings::Page::from_slug(page)?),
        Recent::Panel { name } => {
            Entry::Command(Command::Open(PANELS.iter().position(|p| p.0 == name)?))
        }
        Recent::Switch { name } => Entry::Switch(*Switch::ALL.iter().find(|w| w.name() == name)?),
        Recent::Clock { line } => Entry::Clock(crate::clocks::parse(line)?),
        Recent::Run { line } => Entry::Run(line.clone()),
        Recent::Link { name, args } => {
            Entry::Quicklink(live.quicklinks.iter().find(|l| l.name == *name)?, args)
        }
        Recent::Clip { id } => Entry::Clip(st.clips.iter().flatten().find(|c| c.entry.id == *id)?),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_things_done_come_back_newest_first_once_each() {
        let mut st = State {
            clips: Some(crate::panels::clipboard::sample_clips(3)),
            ..State::default()
        };
        let live = Live::default();
        push(
            &mut st,
            Recent::Run {
                line: "make check".into(),
            },
        );
        push(&mut st, Recent::Clip { id: 2 });
        push(&mut st, Recent::Clip { id: 99 });
        push(
            &mut st,
            Recent::Run {
                line: "make check".into(),
            },
        );
        let n: Vec<String> = rows(&st, &live)
            .iter()
            .map(|e| match e {
                Entry::Run(l) => format!("run:{l}"),
                Entry::Clip(c) => format!("clip:{}", c.entry.id),
                _ => "other".into(),
            })
            .collect();
        // The clip deleted since (99) is not shown; repeating moves it first.
        assert_eq!(n, ["run:make check", "clip:2"]);
    }
}
