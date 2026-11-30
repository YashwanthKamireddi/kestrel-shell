//! "Open with…": which app opens a file or link, when an app asks (the portal's AppChooser,
//! crate::services::appchooser). The apps offered, each with its icon and name, the one used
//! last time first; a click (or Enter) opens with it, Cancel or closing the panel says no.
//! Shown only while something asks, like the file picker.

use super::action::Action;
use crate::services::appchooser::{self, Ask};
use crate::theme::{self, text, tok};
use crate::ui::{self, Icon};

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

/// "Open with" on kestrel's own core: the same title, Cancel and apps, arriving in turn; the
/// keyboard starts on the first app (`panels::core_starts_focused`).
pub fn core_view(app: &crate::app::App) -> crate::ui::core::View {
    use crate::app::Message as App;
    use crate::ui::control::Kind;
    use crate::ui::core::{self as k, section, send};
    use kestrel_ui::{col, el, row};
    let st = &app.panels.open_with;
    let s = app.scheme;
    let msg = |m: Message| App::Panel(super::Message::OpenWith(m));
    let Some(a) = &st.ask else {
        return el();
    };
    let title = if a.what.is_empty() {
        "Open with".to_string()
    } else {
        format!("Open “{}” with", ui::ellipsize(&a.what, 32))
    };
    let head = row()
        .w_full()
        .gap(tok::M)
        .center_cross()
        .child(
            el().grow()
                .child(k::label_w(title, text::BODY, s.ink, theme::SEMIBOLD)),
        )
        .child(
            k::pill(s, k::label("Cancel", text::SMALL, s.ink), Kind::Tonal)
                .on_press(send(msg(Message::Cancel))),
        );
    let mut parts = vec![("head".to_string(), head)];
    if a.choices.is_empty() {
        parts.push((
            "none".into(),
            col()
                .w_full()
                .h(tok::H_ROW2)
                .center_cross()
                .child(el().h(2.0 * tok::XXXL))
                .child(k::label("No app here opens this", text::BODY, s.ink_dim)),
        ));
    }
    for (i, id) in ordered(a).into_iter().enumerate() {
        let name = crate::services::apps::name_for_class(id);
        let mut words = col().child(k::label_w(name, text::BODY, s.ink, theme::MEDIUM));
        if i == 0 && a.last.as_deref() == Some(id) {
            words = words.child(k::label("Used last time", text::CAPTION, s.ink_dim));
        }
        let r = k::kind(
            row()
                .w_full()
                .padding(tok::L, tok::S)
                .gap(tok::L)
                .center_cross()
                .radius(tok::R_ROW())
                .child(k::app_icon(s, id, tok::ICON_XXL, Icon::AppWindow))
                .child(words),
            s,
            Kind::Ghost,
        )
        .on_press(send(msg(Message::Choose(id.to_string()))));
        parts.push((id.to_string(), r));
    }
    col()
        .w_full()
        .padding(tok::PANEL_PAD, tok::PANEL_PAD)
        .gap(tok::XXS)
        .children(parts.into_iter().enumerate().map(|(i, (key, e))| {
            // The title a little further from the list than its rows are apart.
            let e = if i == 0 {
                col().w_full().child(e).child(el().h(tok::L - tok::XXS))
            } else {
                e
            };
            section(e, &key)
        }))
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
