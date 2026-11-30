//! The pieces every Settings page is built from, on kestrel's own core (`kestrel_ui`): a
//! setting's row, a group's card, segments, a field, a chooser and its choices, a Hyprland
//! option's row.

use super::{Message, State};
use crate::panels::cx::Cx;
use crate::theme::{self, Scheme, text, tok};
use crate::ui::Icon;
use crate::ui::control::Kind;
use crate::ui::core::{self as k, Outbox, View, icon, label, label_w, rgba};
use kestrel_ui::{col, el, row};

/// A Settings message as the shell takes it.
pub(super) fn app(m: Message) -> crate::app::Message {
    crate::app::Message::Panel(crate::panels::Message::Settings(m))
}

/// Sends `m` when pressed.
pub(super) fn send(m: Message) -> impl Fn(&mut Outbox) + 'static {
    k::send(app(m))
}

/// A setting: its name (and a line under it) on the left, its control on the right. None
/// while searching for something else (`view::matches`).
pub(super) fn row_of(s: Scheme, name: &str, note: Option<&str>, control: View) -> Option<View> {
    if !super::view::matches(name) {
        return None;
    }
    let mut words = col().gap(tok::XXS).child(label(name, text::BODY, s.ink));
    if let Some(n) = note {
        words = words.child(label(n, text::CAPTION, s.ink_dim));
    }
    Some(
        row()
            .w_full()
            .h(if note.is_some() { 56.0 } else { 46.0 })
            .padding(tok::XL, tok::NONE)
            .gap(tok::L)
            .center_cross()
            .child(el().grow().child(words))
            .child(control),
    )
}

/// Rows grouped on one rounded card, a hairline between them, a heading above if given. None
/// when no row is shown.
pub(super) fn group(s: Scheme, title: Option<&str>, rows: Vec<Option<View>>) -> Option<View> {
    let rows: Vec<View> = rows.into_iter().flatten().collect();
    if rows.is_empty() {
        return None;
    }
    let n = rows.len();
    let mut card = col()
        .w_full()
        .radius(tok::R_CARD())
        .fill(rgba(s.ink.scale_alpha(tok::TONAL * s.opacity)));
    for (i, r) in rows.into_iter().enumerate() {
        card = card.child(r);
        if i + 1 < n {
            card = card.child(
                el().w_full().padding(tok::XL, tok::NONE).child(
                    el().w_full()
                        .h(1.0)
                        .fill(rgba(s.ink.scale_alpha(tok::TONAL * s.opacity))),
                ),
            );
        }
    }
    Some(match title {
        Some(t) => col().w_full().gap(tok::M).child(section(s, t)).child(card),
        None => card,
    })
}

/// A group's heading (`ui::section`).
pub(super) fn section(s: Scheme, t: &str) -> View {
    el().padding(tok::XS, tok::NONE)
        .child(label_w(t, text::SMALL, s.ink_dim, theme::SEMIBOLD))
}

/// Two or more choices, one of them chosen.
pub(super) fn segments(s: Scheme, options: &[(&str, bool, Message)]) -> View {
    row()
        .padding(tok::XXS, tok::XXS)
        .gap(tok::XXS)
        .radius(tok::FULL)
        .fill(rgba(s.ink.scale_alpha(tok::TONAL * s.opacity)))
        .children(options.iter().map(|(name, on, m)| {
            k::kind(
                el().padding(tok::L, tok::S).radius(tok::FULL).child(label(
                    *name,
                    text::SMALL,
                    s.ink,
                )),
                s,
                if *on { Kind::Chosen } else { Kind::Ghost },
            )
            .on_press(send(m.clone()))
        }))
}

/// The on/off switch.
pub(super) fn switch(s: Scheme, on: bool, key: &str, m: Message) -> View {
    k::switch(s, on, key, send(m))
}

/// A button in a row: words on the kit's small pill.
pub(super) fn button(s: Scheme, words: &str, k: Kind, m: Message) -> View {
    k::pill(
        s,
        label(
            words,
            text::SMALL,
            if k == Kind::Primary {
                s.on_accent
            } else {
                s.ink
            },
        ),
        k,
    )
    .on_press(send(m))
}

/// A button whose words are `ink` (a red "Restart?" once armed).
pub(super) fn button_ink(s: Scheme, words: &str, ink: crate::theme::Color, m: Message) -> View {
    k::pill(s, label(words, text::SMALL, ink), Kind::Tonal).on_press(send(m))
}

/// `field` that takes the keyboard as it appears (a name being renamed, a form just opened).
pub(super) fn field_focus(
    s: Scheme,
    placeholder: &str,
    value: &str,
    change: impl Fn(String) -> Message + 'static,
    submit: Option<Message>,
    secret: bool,
) -> View {
    el().w(240.0).child(k::input(
        s,
        placeholder,
        value,
        secret,
        move |o, v| o.messages.push(app(change(v))),
        submit.map(app),
        true,
    ))
}

/// A text field in a row: the quiet capsule, 240 px wide.
pub(super) fn field(
    s: Scheme,
    placeholder: &str,
    value: &str,
    change: impl Fn(String) -> Message + 'static,
    submit: Option<Message>,
    secret: bool,
) -> View {
    el().w(240.0).child(k::input(
        s,
        placeholder,
        value,
        secret,
        move |o, v| o.messages.push(app(change(v))),
        submit.map(app),
        false,
    ))
}

/// A value that copies itself when clicked (addresses, passwords).
pub(super) fn copy_row(s: Scheme, name: &str, value: String) -> Option<View> {
    row_of(
        s,
        name,
        None,
        k::kind(
            el().padding(tok::L, tok::XS).radius(tok::FULL).child(label(
                value.clone(),
                text::BODY,
                s.ink_dim,
            )),
            s,
            Kind::Ghost,
        )
        .on_press(send(Message::Copy(value))),
    )
}

/// A connection's addresses (Wi-Fi or Ethernet), each copied by a click.
pub(super) fn detail_rows(s: Scheme, d: &crate::services::network::Details) -> Vec<Option<View>> {
    let mut rows = Vec::new();
    if let Some(ip) = &d.ipv4 {
        rows.push(copy_row(s, "IP address", ip.clone()));
    }
    if let Some(ip) = &d.ipv6 {
        rows.push(copy_row(s, "IPv6 address", ip.clone()));
    }
    if let Some(g) = &d.gateway {
        rows.push(copy_row(s, "Router", g.clone()));
    }
    if !d.dns.is_empty() {
        rows.push(copy_row(s, "DNS", d.dns.join(", ")));
    }
    rows
}

/// A setting that only shows a value (About): its name and the value, right-aligned.
pub(super) fn value_row(s: Scheme, name: &str, value: String) -> Option<View> {
    row_of(s, name, None, label(value, text::BODY, s.ink_dim))
}

/// The number of workspaces, one less or one more with the arrows.
pub(super) fn stepper(s: Scheme, n: i64) -> View {
    let arrow = |i: Icon, m: Message| {
        k::kind(
            el().size(28.0, 28.0)
                .center()
                .radius(tok::FULL)
                .child(icon(i, tok::ICON, s.ink)),
            s,
            Kind::Ghost,
        )
        .on_press(send(m))
    };
    row()
        .center_cross()
        .child(arrow(Icon::ChevronLeft, Message::Workspaces(n - 1)))
        .child(el().w(28.0).center().child(label_w(
            n.to_string(),
            text::BODY,
            s.ink,
            theme::SEMIBOLD,
        )))
        .child(arrow(Icon::ChevronRight, Message::Workspaces(n + 1)))
}

/// A list's row height: a chooser's choices and a pick list's entries.
const CHOICE_H: f32 = 36.0;

/// A chooser in a row: what is chosen now and an arrow (up while its list is open); a click
/// opens or closes the list of `choice`s under its row.
pub(super) fn dropdown(s: Scheme, shown: View, open: bool, m: Message) -> View {
    k::kind(
        row()
            .padding(tok::L, tok::XS)
            .gap(tok::S)
            .center_cross()
            .radius(tok::FULL)
            .child(shown)
            .child(icon(
                if open {
                    Icon::ChevronUp
                } else {
                    Icon::ChevronDown
                },
                tok::ICON_S,
                s.ink_dim,
            )),
        s,
        Kind::Ghost,
    )
    .on_press(send(m))
}

/// A chooser's words: what is chosen now.
pub(super) fn dropdown_text(s: Scheme, now: impl Into<String>, open: bool, m: Message) -> View {
    dropdown(s, label(now, text::SMALL, s.ink), open, m)
}

/// One choice in an open chooser, indented under its row, a check on the one in use.
pub(super) fn choice(s: Scheme, content: View, on: bool, m: Message) -> View {
    let mut r = row()
        .w_full()
        .h(CHOICE_H)
        .padding(tok::INDENT, tok::NONE)
        .center_cross()
        .child(el().grow().child(content));
    if on {
        r = r.child(icon(Icon::Check, tok::ICON, s.accent));
    }
    k::kind(r, s, Kind::Ghost).on_press(send(m))
}

/// A choice that is words (the chosen one in the accent).
pub(super) fn choice_text(s: Scheme, name: impl Into<String>, on: bool, m: Message) -> View {
    choice(
        s,
        label(name, text::BODY, if on { s.accent } else { s.ink }),
        on,
        m,
    )
}

/// A search field for a pick list (time zones, layouts): it takes the keyboard as its list
/// opens.
pub(super) fn pick_search(s: Scheme, value: &str, on: fn(String) -> Message) -> View {
    k::input(
        s,
        "Search",
        value,
        false,
        move |o, v| o.messages.push(app(on(v))),
        None,
        true,
    )
}

/// One entry of a pick list.
pub(super) fn pick_row(s: Scheme, name: String, on: bool, m: Message) -> View {
    k::kind(
        row()
            .w_full()
            .h(CHOICE_H)
            .padding(tok::L, tok::NONE)
            .center_cross()
            .radius(tok::R_ROW())
            .child(label(name, text::BODY, if on { s.accent } else { s.ink })),
        s,
        Kind::Ghost,
    )
    .on_press(send(m))
}

/// A slider 200 px wide with its value beside it; dragging sends `change` with 0..1, letting
/// go `release`.
pub(super) fn slider_row(
    s: Scheme,
    value: f32,
    shown: String,
    change: impl Fn(f32) -> Message + 'static,
    release: Option<Message>,
) -> View {
    let mut bar = k::slider(
        value,
        200.0,
        22.0,
        (s.ink.scale_alpha(tok::FILL * s.opacity), s.accent),
        move |o, t| o.messages.push(app(change(t))),
    );
    if let Some(m) = release {
        bar = bar.on_drag_end(send(m));
    }
    row()
        .gap(tok::L)
        .center_cross()
        .child(bar)
        .child(
            el().w(56.0)
                .end()
                .child(k::figures(shown, text::SMALL, s.ink_dim, theme::MEDIUM)),
        )
}

/// A row for one Hyprland input option: a switch, a choice, or a slider with its value.
pub(super) fn hypr_row(st: &State, cx: &Cx<'_>, o: crate::hypr_settings::Opt) -> Option<View> {
    use crate::hypr_settings::{Kind as H, Value};
    let s = cx.scheme;
    let v = st.hypr.get(o.option)?;
    let control = match o.kind {
        H::Switch => {
            let on = v.as_bool();
            switch(s, on, o.option, Message::HyprSet(o, Value::Bool(!on), true))
        }
        H::Choice(choices) => {
            let now = v.as_str();
            let opts: Vec<(&str, bool, Message)> = choices
                .iter()
                .map(|(val, name)| {
                    (
                        *name,
                        *val == now,
                        Message::HyprSet(o, Value::Str((*val).to_string()), true),
                    )
                })
                .collect();
            segments(s, &opts)
        }
        H::Numbers(choices) => {
            let now = v.as_num().round() as i64;
            let opts: Vec<(&str, bool, Message)> = choices
                .iter()
                .map(|(val, name)| {
                    (
                        *name,
                        *val == now,
                        Message::HyprSet(o, Value::Num(*val as f32), true),
                    )
                })
                .collect();
            segments(s, &opts)
        }
        H::Range {
            min,
            max,
            step,
            unit,
        } => {
            let n = v.as_num();
            let shown = if step >= 1.0 {
                format!("{n:.0}{unit}")
            } else if unit.is_empty() {
                format!("{n:+.2}")
            } else {
                format!("{n:.2}{unit}")
            };
            slider_row(
                s,
                ((n - min) / (max - min)).clamp(0.0, 1.0),
                shown,
                move |t| {
                    let raw = min + t * (max - min);
                    let v = ((raw / step).round() * step).clamp(min, max);
                    Message::HyprSet(o, Value::Num(v), false)
                },
                Some(Message::HyprKeep(o)),
            )
        }
    };
    row_of(s, o.label, None, control)
}

/// The × that removes a row (`ui::remove_button`): a 28 px ghost circle.
pub(super) fn remove_button(s: Scheme, m: Message) -> View {
    k::kind(
        el().padding(tok::S, tok::S)
            .radius(tok::FULL)
            .child(icon(Icon::X, tok::ICON, s.ink_dim)),
        s,
        Kind::Ghost,
    )
    .on_press(send(m))
}

/// Something being read (`ui::waiting`): a faint icon and what it waits for, centred.
pub(super) fn waiting(s: Scheme, i: Icon, words: &str) -> View {
    col()
        .w_full()
        .padding(tok::NONE, tok::XXXL)
        .gap(tok::M)
        .center_cross()
        .child(icon(i, tok::ICON_XL, s.ink_faint))
        .child(label(words, text::SMALL, s.ink_dim))
}

/// A row of its own content (not a name and a control): `h` tall, the rows' side padding.
pub(super) fn plain_row(content: View, h: f32) -> View {
    row()
        .w_full()
        .h(h)
        .padding(tok::XL, tok::NONE)
        .gap(tok::L)
        .center_cross()
        .child(content)
}

/// A whole-width row that is a button (Add an app): its icon and words, a soft fill under the
/// pointer.
pub(super) fn add_row(s: Scheme, i: Icon, words: &str, m: Message) -> View {
    k::kind(
        row()
            .w_full()
            .h(42.0)
            .padding(tok::XL, tok::NONE)
            .gap(tok::L)
            .center_cross()
            .radius(tok::R_ROW())
            .child(icon(i, tok::ICON, s.ink_dim))
            .child(label(words, text::BODY, s.ink_dim)),
        s,
        Kind::Ghost,
    )
    .on_press(send(m))
}

/// A picture file at `w` × `h`, corners rounded (`ui::rounded_file`), as a scene picture.
pub(super) fn rounded_picture(path: &std::path::Path, w: f32, h: f32, r: f32) -> Option<View> {
    crate::ui::rounded_file(path, w, h, r).map(|p| kestrel_ui::image(p).size(w, h))
}

/// A button that may be unavailable (`ui::button` with no message): greyed, it does nothing.
pub(super) fn button_maybe(s: Scheme, words: &str, k: Kind, m: Option<Message>) -> View {
    match m {
        Some(m) => button(s, words, k, m),
        None => k::pill(s, label(words, text::SMALL, s.ink_faint), Kind::Tonal),
    }
}

/// A share of a whole as a thin bar: `share` of it filled in `fill`, the rest `track`.
pub(super) fn share_bar(
    share: f32,
    h: f32,
    fill: crate::theme::Color,
    track: crate::theme::Color,
) -> View {
    let share = share.clamp(0.0, 1.0);
    row()
        .w_full()
        .h(h)
        .radius(tok::FULL)
        .fill(rgba(track))
        .child(el().w_frac(share).h(h).radius(tok::FULL).fill(rgba(fill)))
}

/// Keys ("SUPER + SHIFT + T") as small caps.
pub(super) fn key_chips(s: Scheme, keys: &str) -> View {
    row()
        .gap(tok::XS)
        .center_cross()
        .children(keys.split('+').map(str::trim).map(|k| {
            k::keycap(
                s,
                match k {
                    "SUPER" => "Super".to_string(),
                    "CTRL" => "Ctrl".to_string(),
                    "ALT" => "Alt".to_string(),
                    "SHIFT" => "Shift".to_string(),
                    k => k.to_string(),
                },
            )
        }))
}
