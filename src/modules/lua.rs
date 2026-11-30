//! A Lua widget (`kestrel.widget` in init.lua): an optional icon and a label; a click runs its
//! `click`.

use super::kit::*;

pub fn chip(name: &str, c: &crate::lua::Chip, s: Scheme) -> View {
    let mut r = row().gap(tok::S).center_cross();
    // A name from kestrel's icon set, else an icon theme name or a path.
    if let Some(n) = c.icon.as_deref() {
        if let Some(i) = Icon::named(n) {
            r = r.child(icon(i, tok::ICON, s.ink));
        } else if let Some(p) =
            crate::services::icons::lookup(n).and_then(|p| crate::ui::sharp_file(&p, tok::ICON))
        {
            r = r.child(kestrel_ui::image(p).size(tok::ICON, tok::ICON));
        }
    }
    if !c.text.is_empty() {
        r = r.child(line(&c.text, text::SMALL, theme::MEDIUM, s.ink, 220.0));
    }
    super::kit::chip(s, r, false).on_press(send(Message::LuaClick(name.to_string())))
}
