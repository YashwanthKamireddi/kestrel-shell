//! A Lua widget (`kestrel.widget` in init.lua): an optional icon and a label; a click runs its
//! `click`.

#![deny(clippy::disallowed_methods)]

use super::kit::*;
use crate::theme::{Ink, Role, Space};
use crate::ui;

/// A widget's words' room in the bar: cut there with an ellipsis, by measured width.
const TEXT_MAX: f32 = 220.0;

pub fn chip(name: &str, c: &crate::lua::Chip, s: Scheme) -> View {
    let mut r = ui::row(Space::Tight).center_cross();
    // A name from kestrel's icon set, else an icon theme name or a path, sized as the bar's
    // body text's glyphs.
    if let Some(n) = c.icon.as_deref() {
        if let Some(i) = Icon::named(n) {
            r = r.child(ui::icon(s, i, Role::Body, Ink::Primary));
        } else if let Some(p) = crate::services::icons::lookup(n)
            .and_then(|p| crate::ui::sharp_file(&p, Role::Body.icon()))
        {
            r = r.child(picture(p));
        }
    }
    if !c.text.is_empty() {
        r = r.child(ui::text(
            s,
            ui::fit(&c.text, Role::Body.size(), TEXT_MAX),
            Role::Body,
            Ink::Primary,
        ));
    }
    super::kit::chip(s, r, false).on_press(send(Message::LuaClick(name.to_string())))
}

#[expect(
    clippy::disallowed_methods,
    reason = "an icon theme's picture in a glyph's box (Role::Body's icon)"
)]
fn picture(p: crate::ui::Picture) -> View {
    let px = Role::Body.icon();
    kestrel_ui::image(p).size(px, px)
}
