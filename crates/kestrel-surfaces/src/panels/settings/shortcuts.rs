//! Settings › Shortcuts (the one editor of shortcuts; the read-only sheet points here), in
//! named groups: New shortcut (record the keys, name it, say what it runs), Your shortcuts, and
//! Hyprland's own binds by kind, each rebound by pressing its keys.

#![deny(clippy::disallowed_methods)]

use super::*;
use crate::theme::{Height, Ink, Machine, Role, Space};
use crate::ui::control::Kind;
use crate::ui::core::View;
use crate::ui::{Kit, Shape};

/// The bind using these keys already, if any ("Window: Close").
pub(super) fn taken_by<'a>(st: &'a State, keys: &str) -> Option<&'a str> {
    // Both sides lowercased, the cheatsheet's friendly names turned back into key names.
    let norm = |k: &str| -> String {
        match k.trim().to_lowercase().as_str() {
            "/" => "slash".into(),
            "enter" => "return".into(),
            "prtsc" => "print".into(),
            o => o.into(),
        }
    };
    let mut want: Vec<String> = keys.split('+').map(norm).collect();
    want.sort();
    st.binds.iter().flat_map(|(_, v)| v).find_map(|b| {
        let mut have: Vec<String> = b.keys.iter().map(|k| norm(k)).collect();
        have.sort();
        (have == want).then_some(b.what.as_str())
    })
}

/// Keys as keycaps in a quiet box the pointer and the keyboard light; pressed: `m`.
fn keys_box(s: Scheme, keys: &str, m: Message) -> View {
    crate::ui::core::kind(
        ui::row(Space::None)
            .tall(Height::Small)
            .inset(Space::Tight, Space::None)
            .center_cross()
            .shaped(Shape::Sized(Height::Small))
            .child(super::kit::key_chips(s, keys)),
        s,
        Kind::Ghost,
    )
    .on_press(super::kit::send(m))
}

/// The page.
pub(super) fn shortcuts_core(st: &State, cx: &Cx<'_>) -> Vec<View> {
    use super::kit::{button, button_maybe, field, group, key_chips, line, remove_button, row_of};
    let s = cx.scheme;
    // One recording at a time: the new shortcut's keys, or a bind's new keys (`rebinding`).
    let new_recording = st.recording && st.rebinding.is_none();
    let rec = if new_recording {
        button(s, "Press the keys…", Kind::Primary, Message::Record(false))
    } else {
        match &st.new_keys {
            Some(k) => keys_box(s, k, Message::Record(true)),
            None => button(s, "Record keys", Kind::Ghost, Message::Record(true)),
        }
    };
    let conflict = st.new_keys.as_deref().and_then(|k| taken_by(st, k));
    let can_add = st.new_keys.is_some() && !st.new_command.trim().is_empty() && conflict.is_none();
    let used = conflict.map(|c| format!("Already used by {c}"));
    let make = vec![
        row_of(s, "Keys", used.as_deref(), rec),
        row_of(
            s,
            "Name",
            None,
            field(
                s,
                "Name",
                &st.new_name,
                Message::NewName,
                Some(Message::AddShortcut),
                false,
            ),
        ),
        row_of(
            s,
            "Command",
            None,
            field(
                s,
                "Command",
                &st.new_command,
                Message::NewCommand,
                Some(Message::AddShortcut),
                false,
            ),
        ),
        // The form's own button, at its foot (not a setting: no name, never searched away);
        // the view's one primary unless keys are being recorded.
        Some(
            line(Height::Row)
                .child(kestrel_ui::el().grow())
                .child(button_maybe(
                    s,
                    "Add",
                    if st.recording {
                        Kind::Ghost
                    } else {
                        Kind::Primary
                    },
                    can_add.then_some(Message::AddShortcut),
                )),
        ),
    ];
    let mine = st
        .custom
        .iter()
        .filter(|c| matches(&c.name) || matches(&c.command) || matches("shortcuts"))
        .map(|c| {
            Some(
                line(Height::Row2)
                    .key(c.keys.clone())
                    .child(
                        kestrel_ui::el().grow().child(
                            ui::stack(Space::None)
                                .child(ui::text_cut(s, c.name.clone(), Role::Body, Ink::Primary))
                                .child(ui::machine_cut(
                                    s,
                                    c.command.clone(),
                                    Machine::Caption,
                                    Ink::Secondary,
                                )),
                        ),
                    )
                    .child(key_chips(s, &c.keys))
                    .child(remove_button(s, Message::RemoveShortcut(c.keys.clone()))),
            )
        })
        .collect();
    // kestrel's suggested shortcuts (Super+Enter acts on the island), each added with one press,
    // shown while it is not one of the user's and its keys are free: a key already bound keeps
    // its one action.
    let suggested = crate::hypr_settings::SUGGESTED
        .iter()
        .enumerate()
        .filter(|(_, (keys, name, command))| {
            (matches(name) || matches("shortcuts"))
                && taken_by(st, keys).is_none()
                && !st
                    .custom
                    .iter()
                    .any(|c| c.keys == *keys || c.command == *command)
        })
        .map(|(n, (keys, name, command))| {
            Some(
                line(Height::Row2)
                    .key(format!("suggested-{keys}"))
                    .child(
                        kestrel_ui::el().grow().child(
                            ui::stack(Space::None)
                                .child(ui::text_cut(s, *name, Role::Body, Ink::Primary))
                                .child(ui::machine_cut(
                                    s,
                                    *command,
                                    Machine::Caption,
                                    Ink::Secondary,
                                )),
                        ),
                    )
                    .child(key_chips(s, keys))
                    .child(button(s, "Add", Kind::Tonal, Message::AddSuggested(n))),
            )
        })
        .collect();
    let mut out = vec![
        group(s, Some("New shortcut"), make),
        group(s, Some("Your shortcuts"), mine),
        group(s, Some("Suggested"), suggested),
    ];
    for (cat, binds) in &st.binds {
        if cat == "Custom" {
            continue;
        }
        let rows = binds
            .iter()
            .filter(|b| matches(&b.what) || matches(cat))
            .map(|b| {
                let keys = b.keys.join(" + ");
                let waiting = st.recording && st.rebinding.as_deref() == Some(keys.as_str());
                let keys_el = if waiting {
                    button(
                        s,
                        "Press the new keys…",
                        Kind::Primary,
                        Message::Record(false),
                    )
                } else {
                    keys_box(s, &keys, Message::Rebind(keys.clone()))
                };
                Some(
                    line(Height::Row)
                        .key(format!("{cat}-{keys}"))
                        .child(kestrel_ui::el().grow().child(ui::text_cut(
                            s,
                            b.what.clone(),
                            Role::Body,
                            Ink::Primary,
                        )))
                        .child(keys_el),
                )
            })
            .collect();
        out.push(group(s, Some(cat.as_str()), rows));
    }
    out.into_iter().flatten().collect()
}
