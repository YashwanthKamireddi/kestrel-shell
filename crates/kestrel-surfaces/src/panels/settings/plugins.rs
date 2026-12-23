//! Settings › Plugins: init.lua (opened from here) and each installed plugin on or off
//! (`[plugins.<id>] enabled`), a script that does not run marked as a warning with why (read
//! again whenever the Lua layer turns one off or loads: `lua::Event::Scripts`); each plugin's
//! own settings, as its plugin.toml declares them (`lua::Setting`:
//! Noctalia's and VS Code's way, the plugin declares and kestrel draws its rows); and the folder
//! they are kept in.
//!
//! A setting is written in place as one key of `[plugins.<id>]` (`config::Edit`), its default
//! as no key at all. A key that holds a value its setting can't take (typed by hand) is not
//! written over: its row says what is wrong and opens config.toml, as every Settings write
//! refuses to lose what was meant.

#![deny(clippy::disallowed_methods)]

use super::*;
use crate::lua::{Installed, Setting, SettingKind};
use crate::ui::Kit;
use crate::ui::core::View;

/// More choices than this are a chooser rather than segments (as generated rows have it).
const SEGMENTS_MAX: usize = 6;

/// The page: Installed (a plainly empty list is its faint glyph), each plugin's settings
/// under its name, then Folder.
pub(super) fn plugins_core(st: &State, cx: &Cx<'_>) -> Vec<View> {
    use super::kit::{button, empty, group, row_of, switch};
    use crate::ui::control::Kind;
    let s = cx.scheme;
    let mut rows: Vec<Option<View>> = st
        .plugins
        .iter()
        .map(|p| {
            // A plugin is switched; init.lua is opened.
            let control = if p.plugin {
                switch(s, p.on, &p.id, Message::Plugin(p.id.clone(), !p.on))
            } else {
                button(
                    s,
                    "Open",
                    Kind::Ghost,
                    Message::OpenFile(crate::lua::path()),
                )
            };
            // Every row leads with its well, so the names line up whether a plugin is well
            // (the package's quiet well) or not (the warning's): a well only on the faulty
            // ones set the others' names 36 px left of theirs (shot sweep 2026-12-17).
            match &p.why {
                Some(why) => led(s, &p.name, Some(why), control, Icon::Ban, true),
                None => led(
                    s,
                    &p.name,
                    (!p.description.is_empty()).then_some(p.description.as_str()),
                    control,
                    if p.plugin { Icon::Package } else { Icon::Code },
                    false,
                ),
            }
        })
        .collect();
    if rows.is_empty() && !super::view::searching() {
        rows.push(Some(empty(s, Icon::Package)));
    }
    let mut out = vec![group(s, Some("Installed"), rows)];
    for p in st.plugins.iter().filter(|p| p.on && p.plugin) {
        let rows: Vec<Option<View>> = p
            .settings
            .iter()
            .flat_map(|set| setting_rows(st, cx, p, set))
            .collect();
        out.push(group(s, Some(&p.name), rows));
    }
    let folder = crate::lua::plugins_dir();
    out.push(group(
        s,
        Some("Folder"),
        vec![row_of(
            s,
            "Plugins folder",
            None,
            button(s, "Open", Kind::Ghost, Message::OpenFile(folder)),
        )],
    ));
    out.into_iter().flatten().collect()
}

/// A plugin's row: its well (the warning's when it does not run), its name over its note
/// (why it does not run, else what it is), its control.
fn led(
    s: crate::theme::Scheme,
    name: &str,
    note: Option<&str>,
    control: View,
    icon: Icon,
    warn: bool,
) -> Option<View> {
    use crate::theme::{Height, Mark};
    if !super::view::matches(name) {
        return None;
    }
    Some(
        super::kit::line(if note.is_some() {
            Height::Row2
        } else {
            Height::Row
        })
        .child(crate::ui::mark(
            s,
            icon,
            crate::ui::Well::Small,
            if warn { Mark::Warn } else { Mark::Off },
        ))
        .child(
            kestrel_ui::el()
                .grow()
                .child(super::kit::words(s, name, note)),
        )
        .child(control),
    )
}

/// The headless shots' plugins (`lua::sample_installed`).
#[cfg(any(test, feature = "testing"))]
pub fn shot_plugins(st: &mut State) {
    st.plugins = crate::lua::sample_installed();
}

/// `v` written as plugin `p`'s setting `set` (no key when it is the default).
fn write(p: &Installed, set: &Setting, v: toml::Value) -> Message {
    Message::Change(crate::panels::action::Change::Settings(vec![
        crate::config::Edit::new(&["plugins", &p.id], &set.key, set.item(v)),
    ]))
}

/// One setting's row (and its chooser's list while open): its control by its kind, its value
/// the one in effect (config.toml's, else its default).
fn setting_rows(st: &State, cx: &Cx<'_>, p: &Installed, set: &Setting) -> Vec<Option<View>> {
    use super::kit::{
        button, choice_text, dropdown_text, field, row_of, segments, stepper_by, switch,
    };
    use crate::ui::control::Kind;
    let s = cx.scheme;
    let given = cx
        .config
        .plugins
        .get(&p.id)
        .and_then(|u| u.settings.get(&set.key));
    let value = match given.map(|v| set.check(v)) {
        Some(Err(why)) => {
            return vec![row_of(
                s,
                &set.label,
                Some(&why),
                button(
                    s,
                    "Open config.toml",
                    Kind::Ghost,
                    Message::OpenFile(crate::config::path()),
                ),
            )];
        }
        Some(Ok(v)) => v,
        None => set.default.clone(),
    };
    let path = format!("plugins.{}.{}", p.id, set.key);
    let mut under: Vec<Option<View>> = Vec::new();
    let control = match &set.kind {
        SettingKind::Switch => {
            let on = value.as_bool().unwrap_or(false);
            switch(s, on, &path, write(p, set, toml::Value::Boolean(!on)))
        }
        SettingKind::Choice(cs) => {
            let now = value.as_str().unwrap_or_default();
            let pick = |v: &str| write(p, set, toml::Value::String(v.to_string()));
            if cs.len() <= SEGMENTS_MAX {
                let opts: Vec<(&str, bool, Message)> = cs
                    .iter()
                    .map(|(v, name)| (name.as_str(), v == now, pick(v)))
                    .collect();
                segments(s, &opts)
            } else {
                let open = st.open_key() == Some(path.as_str());
                if open {
                    under = cs
                        .iter()
                        .map(|(v, name)| {
                            Some(choice_text(
                                s,
                                name.clone(),
                                v == now,
                                Message::Batch(vec![pick(v), Message::OpenKey(None)]),
                            ))
                        })
                        .collect();
                }
                let shown = cs
                    .iter()
                    .find(|(v, _)| v == now)
                    .map_or_else(|| now.to_string(), |(_, name)| name.clone());
                dropdown_text(
                    s,
                    shown,
                    open,
                    Message::OpenKey((!open).then(|| path.clone())),
                )
            }
        }
        SettingKind::Number {
            min,
            max,
            step,
            whole,
        } => {
            // Counted in steps from the least (or 0), so any step is a whole move.
            const FAR: i64 = 1_000_000_000;
            let base = min.unwrap_or(0.0);
            let n = value.as_float().or(value.as_integer().map(|i| i as f64));
            let at = ((n.unwrap_or(base) - base) / step).round() as i64;
            let lo = if min.is_some() { 0 } else { -FAR };
            let hi = max.map_or(FAR, |m| ((m - base) / step).floor() as i64);
            let (step, whole, p2, set2) = (*step, *whole, p.clone(), set.clone());
            let of = move |x: i64| {
                let v = ((base + x as f64 * step) * 1e9).round() / 1e9;
                if whole {
                    toml::Value::Integer(v as i64)
                } else {
                    toml::Value::Float(v)
                }
            };
            let shown = match of(at) {
                toml::Value::Integer(i) => i.to_string(),
                v => v.as_float().map(crate::lua::figure).unwrap_or_default(),
            };
            stepper_by(s, at, (lo, hi, 1), shown, move |x| write(&p2, &set2, of(x)))
        }
        SettingKind::Text | SettingKind::Path | SettingKind::Colour => {
            let now = value.as_str().unwrap_or_default();
            let shown = st
                .typed
                .get(&path)
                .cloned()
                .unwrap_or_else(|| now.to_string());
            let typed = shown.trim().to_string();
            let colour = hex(&typed);
            let done = |m: Message| Message::Batch(vec![m, Message::TypedDone(path.clone())]);
            let submit = if typed.is_empty() {
                // Nothing typed: its default (no key).
                done(write(p, set, set.default.clone()))
            } else if set.kind == SettingKind::Colour && !crate::lua::colour(&typed) {
                // Said, and left as typed to be put right.
                Message::Failed("Not kept", format!("“{typed}” is not a colour as #rrggbb"))
            } else {
                done(write(p, set, toml::Value::String(typed)))
            };
            let hint = set.default.as_str().unwrap_or_default().to_string();
            let p2 = path.clone();
            let f = field(
                s,
                &hint,
                &shown,
                move |t| Message::Typed(p2.clone(), t),
                Some(submit),
                false,
            );
            if set.kind == SettingKind::Colour {
                // The colour itself beside its #rrggbb, as a colour picker's well shows it (the
                // text alone read as any string: AUDIT-SURFACES §1 Settings); a hairline edge so
                // a colour like the page's still shows, the quiet well while it is no colour.
                let well = crate::panels::desk::column::square(crate::theme::Height::Small)
                    .shaped(crate::ui::Shape::Sized(crate::theme::Height::Small))
                    .border(
                        crate::theme::tok::HAIR,
                        crate::ui::core::rgba(s.ink.scale_alpha(crate::theme::tok::OUTLINE)),
                    )
                    .fill(crate::ui::core::rgba(
                        colour.unwrap_or(crate::theme::Mark::Off.color(s)),
                    ));
                ui::row(crate::theme::Space::Related)
                    .center_cross()
                    .child(well)
                    .child(f)
            } else {
                f
            }
        }
        // Passed on as written; no control here.
        SettingKind::Other => return Vec::new(),
    };
    let first = row_of(s, &set.label, set.note.as_deref(), control);
    if first.is_none() {
        return Vec::new();
    }
    let mut out = vec![first];
    out.extend(under);
    out
}

/// `#rrggbb` as a colour; None when it is not one (`lua::colour`).
fn hex(s: &str) -> Option<crate::theme::Color> {
    if !crate::lua::colour(s) {
        return None;
    }
    let n = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).ok();
    Some(crate::theme::Color::from_rgb8(n(1)?, n(3)?, n(5)?))
}
