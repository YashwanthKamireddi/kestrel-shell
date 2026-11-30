//! Settings › appearance: its page.

use super::*;
use crate::theme::tok;
// Explicit: the prelude has a `column!` of its own (the source line).

/// Accent colours to choose from (Material builds the shades from each), after "from the
/// wallpaper".
pub(super) const ACCENTS: [&str; 8] = [
    "#4c8df6", "#2bb3a3", "#5bb55b", "#e6b422", "#f08a3c", "#e5534b", "#e064a8", "#9b6bf2",
];

/// The page on kestrel's own core.
pub(super) fn appearance_core(st: &State, cx: &Cx<'_>) -> Vec<crate::ui::core::View> {
    use super::kit::{button_ink, group, row_of, segments, switch};
    use crate::config::Material;
    let s = cx.scheme;
    let c = &cx.config;
    let m = c.material;
    group(
        s,
        None,
        vec![
            row_of(
                s,
                "Look",
                None,
                segments(
                    s,
                    &[
                        (
                            "Black",
                            m == Material::Black,
                            Message::Material(Material::Black),
                        ),
                        (
                            "Frosted",
                            m == Material::Frosted,
                            Message::Material(Material::Frosted),
                        ),
                    ],
                ),
            ),
            row_of(s, "Accent colour", None, accent_core(cx)),
            row_of(
                s,
                "Wallpaper",
                None,
                button_ink(s, "Choose…", s.ink, Message::OpenWallpaper),
            ),
            row_of(
                s,
                "Theme apps",
                None,
                switch(
                    s,
                    c.theme_apps,
                    "theme-apps",
                    Message::ThemeApps(!c.theme_apps),
                ),
            ),
        ],
    )
    .into_iter()
    .chain(group(s, Some("Apps"), look_core(st, cx)))
    .collect()
}

/// Apps' fonts, icon theme and pointer on the core (`look_rows`).
fn look_core(st: &State, cx: &Cx<'_>) -> Vec<Option<crate::ui::core::View>> {
    use super::kit::{dropdown_text, pick_row, pick_search, row_of, segments};
    use kestrel_ui::{col, el};
    let s = cx.scheme;
    let Some(l) = &st.look else {
        return Vec::new();
    };
    let look = &cx.config.look;
    let (font, font_size) = match (&look.font, &l.font_now) {
        (None, Some(now)) => (now.0.clone(), look.font_size.unwrap_or(now.1)),
        _ => look.font(),
    };
    let (mono, mono_size) = match (&look.mono, &l.mono_now) {
        (None, Some(now)) => (now.0.clone(), look.mono_size.unwrap_or(now.1)),
        _ => look.mono(),
    };
    let now: [String; 4] = [
        font,
        mono,
        look.icons.clone().unwrap_or_else(|| l.icons_now.clone()),
        look.cursor.clone().unwrap_or_else(|| l.cursor_now.clone()),
    ];
    let names = ["Font", "Monospace font", "Icons", "Pointer"];
    let lists: [&Vec<String>; 4] = [&l.fonts, &l.monos, &l.icons, &l.cursors];
    let mut rows = Vec::new();
    for i in 0..4u8 {
        let open = st.look_open == Some(i);
        rows.push(row_of(
            s,
            names[usize::from(i)],
            None,
            dropdown_text(
                s,
                now[usize::from(i)].clone(),
                open,
                Message::LookOpen((!open).then_some(i)),
            ),
        ));
        if i < 2 {
            let size_now = if i == 0 { font_size } else { mono_size };
            let opts: Vec<(&str, bool, Message)> = [9u32, 10, 11, 12, 13, 14]
                .into_iter()
                .map(|n| (kept(n.to_string()), size_now == n, Message::LookSize(i, n)))
                .collect();
            rows.push(row_of(
                s,
                if i == 0 { "Size" } else { "Monospace size" },
                None,
                segments(s, &opts),
            ));
        }
        if open {
            let q = st.look_query.trim().to_lowercase();
            let mut list = col().w_full().gap(tok::XXS).child(
                el().w_full().padding(tok::NONE, tok::XS).child(pick_search(
                    s,
                    &st.look_query,
                    Message::LookQuery,
                )),
            );
            for name in lists[usize::from(i)]
                .iter()
                .filter(|n| q.is_empty() || n.to_lowercase().contains(&q))
                .take(40)
            {
                list = list.child(
                    pick_row(
                        s,
                        name.clone(),
                        *name == now[usize::from(i)],
                        Message::LookSet(i, name.clone()),
                    )
                    .key(name.clone()),
                );
            }
            rows.push(Some(el().w_full().padding(tok::L, tok::XS).child(list)));
        }
    }
    rows
}

/// The accent swatches on the core (`accent_swatches`): the wallpaper's or one of a few
/// colours, the chosen one ringed.
fn accent_core(cx: &Cx<'_>) -> crate::ui::core::View {
    use super::kit::send;
    use crate::ui::core::{icon, kind, rgba};
    use kestrel_ui::{el, row};
    let s = cx.scheme;
    let now = cx.config.accent.clone();
    let ringed = |on: bool, inner: crate::ui::core::View, m: Message, key: &str| {
        el().key(key)
            .padding(tok::HAIR, tok::HAIR)
            .radius(tok::FULL)
            .border(2.0, rgba(if on { s.ink } else { Color::TRANSPARENT }))
            .child(
                kind(
                    el().padding(tok::XXS, tok::XXS)
                        .radius(tok::FULL)
                        .child(inner),
                    s,
                    crate::ui::control::Kind::Ghost,
                )
                .on_press(send(m)),
            )
    };
    let mut out = row().gap(tok::XS).center_cross().child(ringed(
        now.is_none(),
        el().size(18.0, 18.0)
            .center()
            .radius(tok::FULL)
            .fill(rgba(s.ink.scale_alpha(tok::SELECTED * s.opacity)))
            .child(icon(Icon::Image, tok::ICON_XS, s.ink)),
        Message::Accent(None),
        "wallpaper",
    ));
    for hex in ACCENTS {
        let rgb = u32::from_str_radix(&hex[1..], 16).unwrap_or(0);
        let col = Color::from_rgb8((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8);
        out = out.child(ringed(
            now.as_deref() == Some(hex),
            el().size(18.0, 18.0).radius(tok::FULL).fill(rgba(col)),
            Message::Accent(Some(hex)),
            hex,
        ));
    }
    out
}
