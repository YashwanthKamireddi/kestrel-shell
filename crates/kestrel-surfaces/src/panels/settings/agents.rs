//! Settings › Agents (critique A2, DESIGN-v2 §11 rule 10): each Claude Code folder,
//! connected or not (kestrel's hooks in its settings.json and its status line passed through
//! kestrel, `agent_setup`), one button that connects them all (`kestrel agent setup`'s work),
//! what agents may read and where the projects are, and how each kind of agent news is told
//! (`[agents]`, from the schema: its one home, the subject's page, since 2026-12-15).

#![deny(clippy::disallowed_methods)]

use super::*;
use crate::agent_setup;
use crate::theme::{Height, Ink, Machine, Role, Space};
use crate::ui::core::View;

/// A folder's path: a row's room, cut in the middle (its last folders kept).
const PATH_W: f32 = super::READING_W - 2.0 * Space::Inset.px();

/// The page: Claude Code (its folders, Connect while one is not), what agents may read, and
/// their notifications.
pub(super) fn agents_core(st: &State, cx: &Cx<'_>) -> Vec<View> {
    use super::kit::{button, group, line, row_of, waiting};
    use crate::ui::control::Kind;
    let s = cx.scheme;
    let mut out = Vec::new();
    // Read when the page opens, or none there: said in the group's place, under its name.
    let said = |why: &str| {
        (!super::view::searching())
            .then(|| {
                group(
                    s,
                    Some("Claude Code"),
                    vec![Some(waiting(s, Icon::Claude, why))],
                )
            })
            .flatten()
    };
    match &st.agent_folders {
        None => out.extend(said("Looking for Claude Code…")),
        Some(found) if found.is_empty() => out.extend(said(
            "No Claude Code folder yet: ~/.claude, or one a running session uses",
        )),
        Some(found) => {
            // Each folder: its path (machine text) over how connected it is.
            let mut rows: Vec<Option<View>> = found
                .iter()
                .filter(|f| {
                    super::view::matches(&ui::home_path(&f.dir))
                        || super::view::matches("claude code connected")
                })
                .map(|f| {
                    let state = match (&f.why, f.hooks, f.status) {
                        (Some(why), ..) => why.clone(),
                        (None, true, true) => "Connected".to_string(),
                        (None, false, false) => "Not connected".to_string(),
                        (None, true, false) => {
                            "Not connected: its status line doesn’t pass through kestrel".into()
                        }
                        (None, false, true) => "Not connected: hooks missing".into(),
                    };
                    Some(
                        line(Height::Row2).child(
                            ui::stack(Space::None)
                                .grow()
                                .child(ui::machine_cut(
                                    s,
                                    ui::fmt::middle_machine(
                                        &ui::home_path(&f.dir),
                                        Machine::Body,
                                        PATH_W,
                                    ),
                                    Machine::Body,
                                    Ink::Primary,
                                ))
                                .child(ui::text_cut(s, state, Role::Caption, Ink::Secondary)),
                        ),
                    )
                })
                .collect();
            if !found.iter().all(agent_setup::Folder::connected) {
                // What happens to the user's file, said before the user presses (nothing else changes): a
                // file name, the one line a row keeps under it.
                rows.push(row_of(
                    s,
                    "Connect Claude Code",
                    Some("Your settings.json is kept as settings.json.before-kestrel"),
                    button(s, "Connect", Kind::Primary, Message::AgentSetup),
                ));
            }
            out.extend(group(s, Some("Claude Code"), rows));
        }
    }
    out.extend(super::schema::section(
        st,
        cx,
        Some("What agents may read"),
        super::AGENTS,
    ));
    // How each kind of agent news is told (`[agents] waiting`, `failed`, `done`): its notice
    // is never also an app's row in Notifications.
    out.extend(super::schema::section(
        st,
        cx,
        Some("Notifications"),
        super::AGENT_TELL,
    ));
    out
}
