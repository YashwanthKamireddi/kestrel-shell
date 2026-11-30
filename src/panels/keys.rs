//! Keybind cheatsheet, read live from Hyprland: every bind that has a description, grouped by
//! the text before the first ":" in it.

use crate::services::hyprland;
use crate::theme::tok;
use crate::theme::{self, text};
use kestrel_runtime::Task;

pub use crate::services::hyprland::Bind;

#[derive(Default)]
pub struct State {
    groups: Option<Vec<(String, Vec<Bind>)>>,
}

#[derive(Clone, Debug)]
pub enum Message {
    Loaded(Vec<(String, Vec<Bind>)>),
}

type Act = super::action::Action<Message>;

pub fn open() -> Act {
    Act::Run(Task::perform(hyprland::binds(), Message::Loaded))
}

pub fn update(st: &mut State, m: Message) -> Act {
    let Message::Loaded(g) = m;
    st.groups = Some(g);
    Act::None
}

/// The list's most height before it scrolls (a 1080 p screen less the bar and margins).
const MAX_LIST_H: f32 = 900.0;

/// The shortcuts sheet on kestrel's own core: the header, then the groups in two balanced
/// columns in a list that scrolls (wheel, arrows, Page Up/Down, Home/End) when taller than the
/// screen allows.
pub fn core_view(app: &crate::app::App) -> crate::ui::core::View {
    use crate::ui::core::{self as k, section};
    use kestrel_ui::{col, el, row};
    let st = &app.panels.keys;
    let s = app.scheme;
    let header = k::panel_header(s, "Keyboard shortcuts", tok::NONE, []);
    let body = match st.groups.as_ref().filter(|g| !g.is_empty()) {
        // Not read yet, or none found: says which.
        // Read at start (`app::boot`), so not read yet is only a first moment: nothing shown
        // then (no loading words); none found says why.
        None if st.groups.is_none() => el().w_full().h(80.0),
        None => col()
            .w_full()
            .h(80.0)
            .center_cross()
            .child(el().h(2.0 * tok::XXXL))
            .child(k::label(
                "No shortcuts found in the Hyprland configuration.",
                text::BODY,
                s.ink_dim,
            )),
        Some(groups) => {
            // Two columns, filled group by group, balancing by row count.
            let mut cols: [Vec<k::View>; 2] = [Vec::new(), Vec::new()];
            let mut heights = [0usize; 2];
            for (name, binds) in groups {
                let c = usize::from(heights[1] < heights[0]);
                heights[c] += binds.len() + 2;
                let g = col()
                    .w_full()
                    .gap(tok::S)
                    .child(k::label_w(
                        name.clone(),
                        text::SMALL,
                        s.accent,
                        theme::MEDIUM,
                    ))
                    .children(binds.iter().map(|b| {
                        row()
                            .w_full()
                            .gap(tok::M)
                            .center_cross()
                            .child(el().grow().child(k::label(
                                crate::ui::ellipsize(&b.what, 44),
                                text::SMALL,
                                s.ink_dim,
                            )))
                            .child(
                                row()
                                    .gap(tok::XS)
                                    .children(b.keys.iter().map(|key| k::keycap(s, key.clone()))),
                            )
                    }));
                cols[c].push(g);
            }
            let [a, b] = cols;
            // The whole sheet's height, scrolling only when it doesn't fit on the screen.
            el().w_full().scroll(MAX_LIST_H).child(
                row()
                    .key("sheet")
                    .w_full()
                    .gap(tok::XXXL)
                    .glide(crate::ui::core::scroll_motion())
                    .child(col().grow().gap(tok::XL).children(a))
                    .child(col().grow().gap(tok::XL).children(b)),
            )
        }
    };
    col()
        .w_full()
        .padding(tok::PANEL_PAD, tok::PANEL_PAD)
        .gap(tok::L)
        .child(section(header, "header"))
        .child(section(body, "body"))
}
