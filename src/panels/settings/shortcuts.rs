//! Settings › shortcuts: its page.

use super::*;
use crate::theme::tok;
// Explicit: the prelude has a `column!` of its own (the source line).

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

/// The page on kestrel's own core.
pub(super) fn shortcuts_core(st: &State, cx: &Cx<'_>) -> Vec<crate::ui::core::View> {
    use super::kit::{
        app, button, button_ink, button_maybe, group, key_chips, plain_row, remove_button, row_of,
        send,
    };
    use crate::ui::control::Kind;
    use crate::ui::core::{kind, label};
    use kestrel_ui::{col, el, row};
    let s = cx.scheme;
    let mut out = Vec::new();
    // Making one: record the keys, name it, say what it runs.
    let rec = if st.recording {
        button(s, "Press the keys…", Kind::Primary, Message::Record(false))
    } else {
        match &st.new_keys {
            Some(k) => kind(
                el().padding(tok::M, tok::XS)
                    .radius(tok::FULL)
                    .child(key_chips(s, k)),
                s,
                Kind::Ghost,
            )
            .on_press(send(Message::Record(true))),
            None => button_ink(s, "Record keys", s.ink, Message::Record(true)),
        }
    };
    let field = |ph: &'static str, v: &str, on: fn(String) -> Message| {
        el().w(320.0).child(crate::ui::core::input(
            s,
            ph,
            v,
            false,
            move |o, t| o.messages.push(app(on(t))),
            Some(app(Message::AddShortcut)),
            false,
        ))
    };
    let conflict = st.new_keys.as_deref().and_then(|k| taken_by(st, k));
    let can_add = st.new_keys.is_some() && !st.new_command.trim().is_empty() && conflict.is_none();
    let mut make = vec![
        row_of(s, "Keys", conflict.map(|_| "Already used"), rec),
        row_of(
            s,
            "Name",
            None,
            field("Name", &st.new_name, Message::NewName),
        ),
        row_of(
            s,
            "Command",
            None,
            field("Command", &st.new_command, Message::NewCommand),
        ),
    ];
    if let Some(c) = conflict {
        make.push(Some(el().padding(tok::XL, tok::NONE).child(label(
            format!("Used by {c}"),
            text::SMALL,
            s.bad,
        ))));
    }
    make.push(row_of(
        s,
        "",
        None,
        button_maybe(
            s,
            "Add",
            Kind::Primary,
            can_add.then_some(Message::AddShortcut),
        ),
    ));
    out.extend(group(s, Some("New shortcut"), make));
    let mine = st
        .custom
        .iter()
        .map(|c| {
            Some(
                row()
                    .key(c.keys.clone())
                    .w_full()
                    .padding(tok::XL, tok::M)
                    .gap(tok::L)
                    .center_cross()
                    .child(
                        col()
                            .grow()
                            .gap(tok::HAIR)
                            .child(label(c.name.clone(), text::BODY, s.ink))
                            .child(label(c.command.clone(), text::CAPTION, s.ink_dim)),
                    )
                    .child(key_chips(s, &c.keys))
                    .child(remove_button(s, Message::RemoveShortcut(c.keys.clone()))),
            )
        })
        .collect();
    out.extend(group(s, Some("Yours"), mine));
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
                    kind(
                        el().padding(tok::S, tok::XXS)
                            .radius(tok::FULL)
                            .child(key_chips(s, &keys)),
                        s,
                        Kind::Ghost,
                    )
                    .on_press(send(Message::Rebind(keys.clone())))
                };
                Some(
                    plain_row(
                        row()
                            .w_full()
                            .center_cross()
                            .child(el().grow().child(label(b.what.clone(), text::BODY, s.ink)))
                            .child(keys_el),
                        40.0,
                    )
                    .key(format!("{cat}-{keys}")),
                )
            })
            .collect();
        out.extend(group(s, Some(cat.as_str()), rows));
    }
    out
}
