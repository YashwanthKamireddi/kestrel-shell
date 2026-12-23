//! Settings › Appearance: how the shell and the apps look, in three named groups: Style (the
//! material, the accent, the apps taking its colours), Wallpaper (its home, DESIGN-SYSTEM §10
//! #18), and Fonts and pointer (the session's, not "Apps'": §12 #9). The corners' scale and a
//! live wallpaper's pauses and rate are config.toml's only; the icon theme has no row, as
//! kestrel's own surfaces never followed it (the QA audit of 2026-12-15, complaint 5).

#![deny(clippy::disallowed_methods)]

use super::*;
use crate::theme::{Height, Ink, Role, Space};
use crate::ui::Kit;
use crate::ui::core::View;

/// The page.
pub(super) fn appearance_core(st: &State, cx: &Cx<'_>) -> Vec<View> {
    use super::kit::{button, group, row_of};
    use crate::ui::control::Kind;
    let s = cx.scheme;
    let mut style = super::schema::rows(st, cx, (super::LOOK_KEYS.0, &["material"]));
    style.push(row_of(s, "Accent colour", None, accent_core(st, cx)));
    style.push(custom_accent(st, cx).and_then(|c| row_of(s, "Custom colour", None, c)));
    style.extend(super::schema::rows(
        st,
        cx,
        (super::LOOK_KEYS.0, &["theme_apps"]),
    ));
    let mut wall = vec![row_of(
        s,
        "Wallpaper",
        cx.config
            .wallpaper
            .as_deref()
            .and_then(|w| std::path::Path::new(w).file_name())
            .and_then(|n| n.to_str()),
        button(s, "Choose…", Kind::Ghost, Message::OpenWallpaper),
    )];
    wall.extend(super::schema::rows(
        st,
        cx,
        (super::LOOK_KEYS.0, &["wallpaper_every"]),
    ));
    [
        group(s, Some("Style"), style),
        group(s, Some("Wallpaper"), wall),
        group(s, Some("Fonts and pointer"), look_core(st, cx)),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// How many of a long list (fonts, pointers) are drawn at once; the search narrows them.
const LIST_MAX: usize = 40;

/// The choosers (0 the font, 1 the monospace font, 2 the pointer), each with its list under it
/// while open, and after the fonts their one size.
fn look_core(st: &State, cx: &Cx<'_>) -> Vec<Option<View>> {
    use super::kit::{dropdown_text, line, pick_row, pick_search, row_of, segments};
    let s = cx.scheme;
    let Some(l) = &st.look else {
        // Being read (the first open's preload is still on it): said once, never an empty
        // table.
        return if super::view::searching() {
            Vec::new()
        } else {
            vec![Some(super::kit::empty(s, Icon::Image))]
        };
    };
    let look = &cx.config.look;
    let (font, font_size) = match (&look.font, &l.font_now) {
        (None, Some(now)) => (now.0.clone(), look.font_size.unwrap_or(now.1)),
        _ => look.font(),
    };
    let mono = match (&look.mono, &l.mono_now) {
        (None, Some(now)) => now.0.clone(),
        _ => look.mono().0,
    };
    let now: [String; 3] = [
        font,
        mono,
        look.cursor.clone().unwrap_or_else(|| l.cursor_now.clone()),
    ];
    let names = ["Font", "Monospace font", "Pointer"];
    let lists: [&Vec<String>; 3] = [&l.fonts, &l.monos, &l.cursors];
    let mut rows = Vec::new();
    for i in 0..3u8 {
        let at = usize::from(i);
        let open = st.chosen(&Choice::Look(i));
        rows.push(row_of(
            s,
            names[at],
            None,
            dropdown_text(
                s,
                now[at].clone(),
                open,
                Message::LookOpen((!open).then_some(i)),
            ),
        ));
        // Fonts fontconfig could not list: why, in the picker's place (never an empty list).
        let why = l.fonts_why.get(at).and_then(Option::as_deref);
        if let (true, Some(why)) = (open, why) {
            rows.push(Some(
                kestrel_ui::el()
                    .w_full()
                    .inset(Space::Inset, Space::Inset)
                    .child(ui::paragraph(
                        s,
                        why,
                        Role::Body,
                        Ink::Primary,
                        super::READING_W - 2.0 * Space::Inset.px(),
                    )),
            ));
        } else if open {
            let q = st.look_query.trim().to_lowercase();
            let found: Vec<&String> = lists[at]
                .iter()
                .filter(|n| q.is_empty() || n.to_lowercase().contains(&q))
                .collect();
            let mut list = ui::stack(Space::None)
                .w_full()
                .inset(Space::None, Space::Tight)
                .child(pick_search(s, &st.look_query, Message::LookQuery));
            for name in found.iter().take(LIST_MAX) {
                list = list.child(
                    pick_row(
                        s,
                        (*name).clone(),
                        **name == now[at],
                        Message::LookSet(i, (*name).clone()),
                    )
                    .key((*name).clone()),
                );
            }
            // More than are listed: how many, so a missing one is searched for.
            if found.len() > LIST_MAX {
                list = list.child(line(Height::Control).child(ui::text(
                    s,
                    format!("{} more", found.len() - LIST_MAX),
                    Role::Caption,
                    Ink::Tertiary,
                )));
            } else if found.is_empty() {
                list = list.child(super::kit::empty(s, Icon::Search));
            }
            rows.push(Some(list));
        }
        // One size for both faces, after them.
        if i == 1 {
            let opts: Vec<(&str, bool, Message)> = [9u32, 10, 11, 12, 13, 14]
                .into_iter()
                .map(|n| (kept(n.to_string()), font_size == n, Message::LookSize(n)))
                .collect();
            rows.push(row_of(s, "Size", None, segments(s, &opts)));
        }
    }
    rows
}

/// An accent swatch: a key's height, a picture of the colour it makes.
const SWATCH: f32 = Height::Key.px();
/// The chosen swatch's ring, and the room inside it: two hairlines.
const RING: f32 = 2.0 * tok::HAIR;

/// The accent swatches: the wallpaper's own (it follows the wallpaper), its other colours as
/// Android's wallpaper colours offer them, and any colour (a call 2026-12-03); the chosen one
/// ringed in ink (chosen is never the accent's mark). A custom colour opens its hue and its
/// "#rrggbb" in the row under them.
#[expect(
    clippy::disallowed_methods,
    reason = "a swatch is a picture of a colour (SWATCH), ringed with the kit's hairlines"
)]
fn accent_core(st: &State, cx: &Cx<'_>) -> View {
    use super::kit::send;
    use crate::ui::core::{kind, rgba};
    use crate::ui::{Shape, icon};
    use kestrel_ui::el;
    let s = cx.scheme;
    let now = cx.config.accent.clone();
    let ringed = |on: bool, inner: View, m: Message, key: &str| {
        el().key(key)
            .padding(tok::HAIR, tok::HAIR)
            .shaped(Shape::Pill)
            .border(RING, rgba(if on { s.ink } else { Color::TRANSPARENT }))
            .child(
                kind(
                    el().padding(RING, RING).shaped(Shape::Pill).child(inner),
                    s,
                    crate::ui::control::Kind::Ghost,
                )
                .on_press(send(m)),
            )
    };
    // Each as the accent it makes (`accent_preview`).
    let rgb = crate::theme::accent_preview;
    let dot = |c: Color| el().size(SWATCH, SWATCH).shaped(Shape::Pill).fill(rgba(c));
    let choices = cx.seed.choices();
    // The wallpaper's own: its first colour, marked as the picture's.
    let mut out = ui::row(Space::Tight).center_cross().child(ringed(
        now.is_none(),
        // No colours read from the wallpaper (none set, not read yet): the accent in use, the
        // one that choice gives now (a faint fill read as an empty ring: AUDIT-SURFACES §1).
        dot(choices.first().map_or(s.accent, |&c| rgb(c)))
            .center()
            .child(icon(s, Icon::Image, Role::Caption, Ink::OnAccent)),
        Message::Accent(None),
        "wallpaper",
    ));
    for (i, &c) in choices.iter().enumerate().skip(1) {
        let v = format!("wallpaper:{i}");
        out = out.child(ringed(
            now.as_deref() == Some(v.as_str()),
            dot(rgb(c)),
            Message::Accent(Some(v.clone())),
            &v,
        ));
    }
    // Any colour: the custom one now (or a plus to start from).
    let custom = now
        .as_deref()
        .and_then(crate::theme::parse_hex)
        .filter(|_| !now.as_deref().is_some_and(|a| a.starts_with("wallpaper:")));
    let hue = st
        .accent_hue
        .or_else(|| custom.as_deref().and_then(crate::theme::hue_of_hex))
        .unwrap_or(250.0);
    let shown = st
        .accent_hue
        .map(crate::theme::vivid_hex)
        .or_else(|| custom.clone());
    let shown_rgb = shown
        .as_deref()
        .and_then(|h| u32::from_str_radix(h.trim_start_matches('#'), 16).ok());
    out.child(ringed(
        custom.is_some(),
        match shown_rgb {
            Some(v) => dot(rgb(v)),
            None => dot(s.ink.scale_alpha(tok::CHOSEN)).center().child(icon(
                s,
                Icon::Plus,
                Role::Caption,
                Ink::Primary,
            )),
        },
        Message::Accent(Some(
            custom
                .clone()
                .unwrap_or_else(|| crate::theme::vivid_hex(hue)),
        )),
        "custom",
    ))
}

/// The "#rrggbb" field's width: seven figures at a body's size.
const HEX_W: f32 = 96.0;

/// The custom accent's own row: its hue and its "#rrggbb", while a custom colour is chosen
/// (under the swatches, as macOS's colour well opens its picker).
#[expect(
    clippy::disallowed_methods,
    reason = "the hex field is HEX_W, the room seven figures take"
)]
fn custom_accent(st: &State, cx: &Cx<'_>) -> Option<View> {
    let s = cx.scheme;
    let now = cx.config.accent.as_deref();
    let custom = now
        .filter(|a| !a.starts_with("wallpaper:"))
        .and_then(crate::theme::parse_hex);
    if custom.is_none() && st.accent_hue.is_none() {
        return None;
    }
    let hue = st
        .accent_hue
        .or_else(|| custom.as_deref().and_then(crate::theme::hue_of_hex))
        .unwrap_or(250.0);
    let typed = st
        .accent_typed
        .clone()
        .or_else(|| st.accent_hue.map(crate::theme::vivid_hex))
        .or(custom)
        .unwrap_or_default();
    Some(
        ui::row(Space::Inset)
            .center_cross()
            .child(super::kit::slider_row(
                s,
                hue / 360.0,
                format!("{}°", hue.round() as i32),
                |t| Message::AccentHue(t * 360.0),
                Some(Message::AccentHueDone),
            ))
            .child(kestrel_ui::el().w(HEX_W).child(super::kit::input_box(
                s,
                "#rrggbb",
                &typed,
                false,
                move |o, v| o.messages.push(super::kit::app(Message::AccentHex(v))),
                None,
                false,
            ))),
    )
}
