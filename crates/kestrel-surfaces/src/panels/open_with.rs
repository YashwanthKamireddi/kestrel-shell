//! "Open with…": which app opens a file or link, when an app asks (the portal's AppChooser,
//! crate::services::appchooser). The apps offered, each with its icon and name, the one used
//! last time first; a click (or Enter) opens with it, Cancel or closing the panel says no.
//! Shown only while something asks, like the file picker.
#![deny(clippy::disallowed_methods)]

use super::action::Action;
use crate::services::appchooser::{self, Ask};
use crate::theme::tok;
use crate::ui::Icon;

pub const WIDTH: f32 = tok::PANEL_S;

type Act = Action<Message>;

#[derive(Default)]
pub struct State {
    /// The question being shown.
    pub ask: Option<Ask>,
}

#[derive(Clone, Debug)]
pub enum Message {
    Choose(String),
    Cancel,
}

/// A question arrived: an earlier one still shown is answered "cancelled" (one at a time).
pub fn begin(st: &mut State, ask: Ask) {
    if let Some(old) = st.ask.replace(ask) {
        appchooser::answer(old.id, None);
    }
}

/// The app offers other choices for the question shown.
pub fn update_choices(st: &mut State, id: u64, choices: Vec<String>) {
    if let Some(a) = st.ask.as_mut().filter(|a| a.id == id) {
        a.choices = choices;
    }
}

/// The panel closed without a choice: the app hears "cancelled".
pub fn closed(st: &mut State) {
    if let Some(a) = st.ask.take() {
        appchooser::answer(a.id, None);
    }
}

pub fn update(st: &mut State, m: Message) -> Act {
    let Some(a) = st.ask.take() else {
        return Act::Close;
    };
    appchooser::answer(
        a.id,
        match m {
            Message::Choose(c) => Some(c),
            Message::Cancel => None,
        },
    );
    Act::Close
}

/// The choices in the order shown: the last one used first, then as the app gave them.
fn ordered(a: &Ask) -> Vec<&str> {
    let mut v: Vec<&str> = a.choices.iter().map(String::as_str).collect();
    if let Some(last) = a.last.as_deref()
        && let Some(i) = v.iter().position(|c| *c == last)
    {
        let c = v.remove(i);
        v.insert(0, c);
    }
    v
}

/// "Open with" in kestrel 2's hairline look: its name on the sheet's heading, what is opened
/// under it (machine text, cut in the middle so a path keeps its file's name); a row per app
/// that opens it (its icon, its name, "Used last time" under the first when it was), the
/// keyboard on the first (`registry::Keyboard::starts_focused`): ↑↓ move, Enter opens; then the one
/// dialog foot, Cancel at its trailing end (a row is the choice, so there is no primary).
pub fn core_view(
    p: &crate::panels::State,
    cx: &crate::panels::cx::Cx<'_>,
) -> crate::ui::core::View {
    use crate::theme::{Height, Ink, Machine, Role, Space};
    use crate::ui::core::{self as k, Lit, send};
    use crate::ui::{self as kit, Kit, Well};
    use kestrel_ui::el;
    let st = &p.open_with;
    let s = cx.scheme;
    let msg = super::Message::OpenWith;
    let Some(a) = &st.ask else {
        return el();
    };
    let mut body = kit::stack(Space::None)
        .w_full()
        .child(k::sheet_head(s, "Open with", None).key("head"));
    // The room a line's words get: the sheet's and the row's insets, the glyph and its gap.
    let room = WIDTH
        - 2.0 * Space::Related.px()
        - 2.0 * Space::Related.px()
        - Role::Body.icon()
        - Space::Inset.px();
    if !a.what.is_empty() {
        body = body.child(
            kit::row(Space::Inset)
                .w_full()
                .tall(Height::Row)
                .inset(Space::Related, Space::None)
                .center_cross()
                .child(kit::icon(s, Icon::File, Role::Body, Ink::Secondary))
                .child(el().grow().child(kit::machine(
                    s,
                    kit::fmt::middle_machine(&a.what, Machine::Body, room),
                    Machine::Body,
                    Ink::Primary,
                )))
                .key("what"),
        );
    }
    if a.choices.is_empty() {
        // Why there is nothing to choose: said (rule 4).
        body = body.child(
            kit::row(Space::None)
                .w_full()
                .tall(Height::Row)
                .inset(Space::Related, Space::None)
                .center_cross()
                .child(kit::text(
                    s,
                    "No installed app opens this",
                    Role::Body,
                    Ink::Secondary,
                ))
                .key("none"),
        );
    }
    for (i, id) in ordered(a).into_iter().enumerate() {
        let name = crate::services::apps::name_for_class(id);
        let mut words =
            kit::stack(Space::None)
                .grow()
                .child(kit::text_cut(s, name, Role::Body, Ink::Primary));
        if i == 0 && a.last.as_deref() == Some(id) {
            words = words.child(kit::text_cut(
                s,
                "Used last time",
                Role::Caption,
                Ink::Secondary,
            ));
        }
        body = body.child(
            k::hairline(
                s,
                kit::row(Space::Inset)
                    .w_full()
                    .tall(Height::Row2)
                    .inset(Space::Related, Space::None)
                    .center_cross()
                    .child(k::app_icon(s, id, Well::Medium.px(), Icon::AppWindow))
                    .child(words),
                Lit::Rest,
            )
            .key(id.to_string())
            .on_press(send(msg(Message::Choose(id.to_string())))),
        );
    }
    body = body.child(
        el().w_full()
            .inset(Space::Related, Space::Related)
            .child(kit::foot(
                Vec::new(),
                Some(kit::cancel(s, "Cancel", msg(Message::Cancel))),
                None,
            )),
    );
    k::sheet(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_choice_comes_first() {
        let a = Ask {
            choices: vec!["org.a".into(), "org.b".into(), "org.c".into()],
            last: Some("org.c".into()),
            ..Default::default()
        };
        assert_eq!(ordered(&a), ["org.c", "org.a", "org.b"]);
        let none = Ask {
            choices: vec!["org.a".into()],
            last: Some("gone".into()),
            ..Default::default()
        };
        assert_eq!(ordered(&none), ["org.a"]);
    }
}
