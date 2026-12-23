//! Settings › Command (critique A10): the rows the Command surface always offers (`[command]
//! fallbacks`, from the schema), and list editors for its quicklinks and snippets
//! (`[[quicklinks]]`, `[[snippets]]`): each entry changed in place in config.toml
//! (`config::save_named_entry`: a name another has is refused, a rename is one edit), the
//! others and their comments as written.

#![deny(clippy::disallowed_methods)]

use super::*;
use crate::theme::{Height, Ink, Role, Space};
use crate::ui::core::View;

/// A list of tables edited here: its array, the field naming an entry, and each field's key
/// and name.
pub(super) struct Entries {
    pub array: &'static str,
    pub id: &'static str,
    pub fields: &'static [(&'static str, &'static str)],
    pub title: &'static str,
    pub add: &'static str,
    /// An entry by its name, in a sentence ("A snippet named").
    pub named: &'static str,
}

impl Entries {
    /// Why an entry can't take the name `id`: another has it.
    pub(super) fn taken(&self, id: &str) -> String {
        format!("{} \u{201c}{id}\u{201d} already exists", self.named)
    }
}

pub(super) const QUICKLINKS: Entries = Entries {
    array: "quicklinks",
    id: "key",
    fields: &[("key", "Keyword"), ("name", "Name"), ("url", "Address")],
    title: "Quicklinks",
    add: "Add a quicklink",
    named: "A quicklink with the keyword",
};

pub(super) const SNIPPETS: Entries = Entries {
    array: "snippets",
    id: "name",
    fields: &[("name", "Name"), ("text", "Text")],
    title: "Snippets",
    add: "Add a snippet",
    named: "A snippet named",
};

/// The list's entries as config.toml has them in effect: each one's fields' values, in
/// `fields`' order.
pub(super) fn entries(cx: &Cx<'_>, e: &Entries) -> Vec<Vec<String>> {
    if e.array == QUICKLINKS.array {
        cx.config
            .quicklinks
            .iter()
            .map(|q| vec![q.key.clone(), q.name.clone(), q.url.raw().to_string()])
            .collect()
    } else {
        cx.config
            .snippets
            .iter()
            .map(|n| vec![n.name.clone(), n.text.raw().to_string()])
            .collect()
    }
}

/// Which list is being edited (by its array), the entry's id before the edit (None: a new
/// one), and its fields as typed.
pub(super) type Editing = (&'static str, Option<String>, Vec<String>);

/// The room a quicklink's keyword takes at its row's end: a few letters of machine text.
const KEYWORD_ROOM: f32 = 96.0;
/// A quicklink's address: a row's room less its keyword's and its remove button's, cut in the
/// middle so its site and its last part both show.
const URL_W: f32 = super::READING_W
    - 4.0 * crate::theme::Space::Inset.px()
    - crate::theme::Height::Small.px()
    - KEYWORD_ROOM;

/// The page: what Command always offers, then its quicklinks and its snippets.
pub(super) fn command_core(st: &State, cx: &Cx<'_>) -> Vec<View> {
    let mut out: Vec<View> = super::schema::section(st, cx, Some("Search"), super::COMMAND_KEYS)
        .into_iter()
        .collect();
    for e in [&QUICKLINKS, &SNIPPETS] {
        out.extend(list(st, cx, e));
    }
    out
}

/// One list: its entries (a press edits one, × takes it out), then its form or its Add row.
fn list(st: &State, cx: &Cx<'_>, e: &'static Entries) -> Option<View> {
    use super::kit::{add_row, line, pressable_row, remove_button, send};
    use crate::theme::Machine;
    let s = cx.scheme;
    let editing = st.entry_edit().filter(|(a, ..)| *a == e.array);
    let quicklinks = e.array == QUICKLINKS.array;
    let mut rows: Vec<Option<View>> = Vec::new();
    for values in entries(cx, e) {
        let id = values.first().cloned().unwrap_or_default();
        if !super::view::matches(&values.join(" ")) && !super::view::matches(e.title) {
            continue;
        }
        if editing.is_some_and(|(_, was, _)| was.as_deref() == Some(id.as_str())) {
            rows.extend(form(st, cx, e));
            continue;
        }
        // A quicklink: its name over its address (machine text), its keyword at the end; a
        // snippet: its name over its text, on one line.
        let (title, under, keyword) = if quicklinks {
            let name = values.get(1).filter(|n| !n.is_empty()).unwrap_or(&id);
            let url = values.get(2).cloned().unwrap_or_default();
            (
                name.clone(),
                ui::machine_cut(
                    s,
                    ui::fmt::middle_machine(&url, Machine::Caption, URL_W),
                    Machine::Caption,
                    Ink::Secondary,
                ),
                Some(ui::machine(s, id.clone(), Machine::Body, Ink::Secondary)),
            )
        } else {
            let text = values.get(1).cloned().unwrap_or_default();
            let one_line = text.split_whitespace().collect::<Vec<_>>().join(" ");
            (
                id.clone(),
                ui::text_cut(s, one_line, Role::Caption, Ink::Secondary),
                None,
            )
        };
        rows.push(Some(
            pressable_row(
                s,
                line(Height::Row2)
                    .key(format!("{}-{id}", e.array))
                    .child(
                        ui::stack(Space::None)
                            .grow()
                            .child(ui::text_cut(s, title, Role::Body, Ink::Primary))
                            .child(under),
                    )
                    .children(keyword)
                    .child(remove_button(s, Message::EntryRemove(e.array, id.clone()))),
            )
            .on_press(send(Message::EntryOpen(e.array, Some(id)))),
        ));
    }
    if editing.is_some_and(|(_, was, _)| was.is_none()) {
        rows.extend(form(st, cx, e));
    } else if !super::view::searching() {
        rows.push(Some(add_row(
            s,
            Icon::Plus,
            e.add,
            Message::EntryOpen(e.array, None),
        )));
    }
    super::kit::group(s, Some(e.title), rows)
}

/// The form of the entry being edited: a field per value, then Cancel and Save (the dialog
/// foot: Cancel, then the primary, at the end).
fn form(st: &State, cx: &Cx<'_>, e: &'static Entries) -> Vec<Option<View>> {
    use super::kit::{button, button_maybe, field, field_focus, line};
    use crate::ui::control::Kind;
    let s = cx.scheme;
    let Some((_, was, typed)) = st.entry_edit() else {
        return Vec::new();
    };
    let mut rows: Vec<Option<View>> = e
        .fields
        .iter()
        .enumerate()
        .map(|(i, (_, name))| {
            let value = typed.get(i).cloned().unwrap_or_default();
            let change = move |t| Message::EntryField(i, t);
            let f = if i == 0 {
                field_focus(s, name, &value, change, Some(Message::EntrySave), false)
            } else {
                field(s, name, &value, change, Some(Message::EntrySave), false)
            };
            // Not `row_of`: a search shows the form whole (its fields are no settings).
            Some(
                line(Height::Row)
                    .child(kestrel_ui::el().grow().child(ui::text_cut(
                        s,
                        *name,
                        Role::Body,
                        Ink::Primary,
                    )))
                    .child(f),
            )
        })
        .collect();
    let ready = typed.first().is_some_and(|v| !v.trim().is_empty())
        && typed.last().is_some_and(|v| !v.trim().is_empty());
    rows.push(Some(
        line(Height::Row)
            .child(kestrel_ui::el().grow())
            .child(button(s, "Cancel", Kind::Ghost, Message::EntryCancel))
            .child(button_maybe(
                s,
                if was.is_some() { "Save" } else { "Add" },
                Kind::Primary,
                ready.then_some(Message::EntrySave),
            )),
    ));
    rows
}

/// The entry being edited as config.toml's table (its fields, empty ones left out).
pub(super) fn table_of(e: &Entries, values: &[String]) -> toml_edit::Table {
    let mut t = toml_edit::Table::new();
    for ((key, _), v) in e.fields.iter().zip(values) {
        if !v.trim().is_empty() {
            t.insert(key, toml_edit::value(v.trim().to_string()));
        }
    }
    t
}

/// The list `array`'s description.
pub(super) fn entries_of(array: &str) -> &'static Entries {
    if array == QUICKLINKS.array {
        &QUICKLINKS
    } else {
        &SNIPPETS
    }
}
