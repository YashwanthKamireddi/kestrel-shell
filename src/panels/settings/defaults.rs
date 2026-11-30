//! Settings › defaults: its page.

use super::*;
use crate::theme::tok;

/// An app's icon and name, small (default apps), on the core.
pub(super) fn app_chip_core(s: Scheme, a: &crate::services::apps::App) -> crate::ui::core::View {
    use crate::ui::core::{icon, label};
    let ic = crate::services::icons::lookup(&a.icon)
        .and_then(|p| crate::ui::sharp_file(&p, APP_CHIP_ICON))
        .map_or_else(
            || icon(Icon::AppWindow, tok::ICON, s.ink_dim),
            |p| {
                kestrel_ui::image(p)
                    .size(APP_CHIP_ICON, APP_CHIP_ICON)
                    .opacity(s.opacity)
            },
        );
    kestrel_ui::row()
        .gap(tok::M)
        .center_cross()
        .child(ic)
        .child(label(a.name.clone(), text::SMALL, s.ink))
}

/// The page on kestrel's own core.
pub(super) fn defaults_core(st: &State, cx: &Cx<'_>) -> Vec<crate::ui::core::View> {
    use super::kit::{choice, dropdown, group, row_of, segments};
    use crate::services::defaults::{KINDS, candidates};
    use crate::ui::core::label;
    let s = cx.scheme;
    if st.apps.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut rows = Vec::new();
    for (k, kind) in KINDS.iter().enumerate() {
        let now = st.defaults.get(k).cloned().flatten();
        let now_app = now
            .as_ref()
            .and_then(|id| st.apps.iter().find(|a| &a.id == id));
        let shown = match now_app {
            Some(a) => app_chip_core(s, a),
            None => label("None", text::SMALL, s.ink_dim),
        };
        let open = st.default_open == Some(k);
        rows.push(row_of(
            s,
            kind.name,
            None,
            dropdown(s, shown, open, Message::DefaultOpen((!open).then_some(k))),
        ));
        if open {
            for a in candidates(&st.apps, kind) {
                let on = now.as_deref() == Some(a.id.as_str());
                rows.push(Some(
                    choice(
                        s,
                        app_chip_core(s, a),
                        on,
                        Message::DefaultSet(k, a.id.clone()),
                    )
                    .key(format!("app-{k}-{}", a.id)),
                ));
            }
        }
    }
    out.extend(group(s, None, rows));
    let mut more = Vec::new();
    if !st.terminals.is_empty() {
        let now = st.terminal.clone().unwrap_or_default();
        let opts: Vec<(&str, bool, Message)> = st
            .terminals
            .iter()
            .map(|(id, name)| (name.as_str(), *id == now, Message::TerminalSet(id.clone())))
            .collect();
        more.push(row_of(s, "Terminal", None, segments(s, &opts)));
    }
    if !st.editors.is_empty() {
        let now = cx.config.editor.clone().unwrap_or_default();
        let opts: Vec<(&str, bool, Message)> = st
            .editors
            .iter()
            .map(|e| (*e, now == *e, Message::EditorSet((*e).to_string())))
            .collect();
        more.push(row_of(
            s,
            "Editor in the terminal",
            None,
            segments(s, &opts),
        ));
    }
    out.extend(group(s, Some("Terminal"), more));
    if let Some(e) = &st.error {
        out.push(label(e.clone(), text::SMALL, s.bad));
    }
    out
}
