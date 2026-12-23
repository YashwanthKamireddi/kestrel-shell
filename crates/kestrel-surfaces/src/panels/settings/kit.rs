//! The page kit: what every Settings page is built from, on the design system (docs/DESIGN.md;
//! DESIGN-SYSTEM §2, §6, §13-§14). A page is a list of **groups** (`group`); a group is its
//! `Label` name over a table of **rows**, rules between them; a row is its name (and a
//! `Caption` line under it) and one **control** at its trailing end. Nothing here takes a size
//! or a colour: text takes a role and an ink, room a `Space`, heights a `Height`.
//!
//! The page's rules, which the kit carries:
//! - **Every page's first group is named** (S8): `group(s, Some(name), …)`; `None` only for a
//!   group that goes on from the one above it, or for a page's › rows to the pages under it, at
//!   its end (`page_link`). A page over ~15 rows is split into named groups.
//! - **Heights.** A row is `Height::Row` (40), `Height::Row2` (48) with its line under it; an
//!   open list's choices are dense (`Height::Control`, 32). A control inside a row is
//!   `Height::Small` (24): a button, a field, segments, a chooser, chips, a stepper.
//! - **Inks.** A row's name is `Primary`, its line and its value `Secondary`, a count or a unit
//!   `Tertiary`. No words in the accent: the accent is a switch's, a level's fill, the one
//!   `Primary` button's (one per view). An armed destructive button is `Kind::Danger`.
//! - **States** come from `ui::control::Kind` (`ui::core::kind`): chosen is a fill, the
//!   keyboard's place a fill and an edge, so keyboard ≠ pressed ≠ chosen.
//! - **Empty and failed.** A plainly empty list is `empty` (a faint glyph, no words); a list
//!   being read or that can't be had is `waiting` (a faint glyph and why). A change that did not
//!   happen is said once, under the page's title (`State::error`, drawn by the frame).
//! - **Search.** `row_of` hides a row whose name does not match the search being typed
//!   (`view::matches`); a hand-made row checks `matches` itself.

#![deny(clippy::disallowed_methods)]

use super::{Message, State};
use crate::panels::cx::Cx;
use crate::theme::{Height, Ink, Mark, Role, Scheme, Space, tok};
use crate::ui::control::Kind;
use crate::ui::core::{self as k, Lit, Outbox, View, rgba};
use crate::ui::{self, Icon, Kit, Shape};

/// A text field's width in a row.
pub(super) const FIELD_W: f32 = 240.0;
/// A level's track in a row, and the room for its value beside it (`slider_row`).
pub(super) const SLIDER_W: f32 = 200.0;
pub(super) const VALUE_W: f32 = 52.0;
/// A stepper's value: the room its longest figure takes ("90 min"), so the arrows beside it
/// stay where they are as it changes.
const STEPPER_VALUE: f32 = 48.0;

/// A Settings message as the shell takes it.
pub(super) fn app(m: Message) -> crate::panels::Message {
    crate::panels::Message::Settings(m)
}

/// Sends `m` when pressed.
pub(super) fn send(m: Message) -> impl Fn(&mut Outbox) + 'static {
    k::send(app(m))
}

// --- Words -------------------------------------------------------------------------------

/// A figure that changes in place or stands in a column (a level's value, a stepper's, a
/// reading): tabular, in `role` and `ink`. Until `ui::fmt` makes the system's `Figure` for each
/// kind of number (wave 1C), the words as given, tabular: this is the one place that moves
/// onto `ui::figures`.
pub(super) fn number(s: Scheme, words: impl Into<String>, role: Role, ink: Ink) -> View {
    k::figures(words, role.size(), ink.color(s), role.weight())
}

/// A row's words: its name (`Body`, `Primary`) and, under it, what it says about itself
/// (`Caption`, `Secondary`), each cut to its room.
pub(super) fn words(s: Scheme, name: &str, note: Option<&str>) -> View {
    ui::stack(Space::None)
        .child(ui::text_cut(s, name, Role::Body, Ink::Primary))
        .children(note.map(|n| ui::text_cut(s, n, Role::Caption, Ink::Secondary)))
}

// --- Structure ---------------------------------------------------------------------------

/// A setting: its name (and a line under it) at the start, its control at the end, a `Row`
/// tall (`Row2` with the line). None while searching for something else (`view::matches`).
pub(super) fn row_of(s: Scheme, name: &str, note: Option<&str>, control: View) -> Option<View> {
    if !super::view::matches(name) {
        return None;
    }
    let h = if note.is_some() {
        Height::Row2
    } else {
        Height::Row
    };
    Some(
        line(h)
            .child(kestrel_ui::el().grow().child(words(s, name, note)))
            .child(control),
    )
}

/// A table's row box, `h` tall: a row's sides (`Inset`) and the room between its parts.
pub(super) fn line(h: Height) -> View {
    ui::row(Space::Inset)
        .w_full()
        .tall(h)
        .inset(Space::Inset, Space::None)
        .center_cross()
}

/// A group: its name (`Label`, in line with its rows' names) over its rows as one table, a
/// rule's edge round it and a rule between each two rows (tables rather than cards). None when
/// no row is shown. A page's first group is always named (see the module docs).
pub(super) fn group(s: Scheme, name: Option<&str>, rows: Vec<Option<View>>) -> Option<View> {
    let rows: Vec<View> = rows.into_iter().flatten().collect();
    if rows.is_empty() {
        return None;
    }
    let mut table = ui::stack(Space::None).w_full();
    for (i, r) in rows.into_iter().enumerate() {
        if i > 0 {
            table = table.child(k::rule(s));
        }
        table = table.child(r);
    }
    Some(match name {
        Some(t) => ui::stack(Space::None)
            .w_full()
            .child(ui::Column::DESK.heading(s, t, None))
            .child(table),
        None => table,
    })
}

/// A table's row that is pressed whole (a network, a rule, a quicklink): the hairline row's
/// tones, the keyboard's edge.
pub(super) fn pressable_row(s: Scheme, e: View) -> View {
    k::hairline(s, e, Lit::Rest)
}

/// A whole-width row that is a button (Add a quicklink): its glyph and its words.
pub(super) fn add_row(s: Scheme, i: Icon, words: &str, m: Message) -> View {
    pressable_row(
        s,
        line(Height::Row)
            .child(ui::icon(s, i, Role::Body, Ink::Secondary))
            .child(ui::text_cut(s, words, Role::Body, Ink::Primary)),
    )
    .on_press(send(m))
}

/// A row pointing somewhere else (a page under this one, the Desk's page of a thing): its
/// name and a › at its end, pressed whole. Not a setting: a search leaves it out (the pages it
/// opens are found by their names).
pub(super) fn link_row(s: Scheme, name: &str, m: Message) -> Option<View> {
    if super::view::searching() {
        return None;
    }
    Some(
        pressable_row(
            s,
            line(Height::Row)
                .key(format!("link-{name}"))
                .child(kestrel_ui::el().grow().child(ui::text_cut(
                    s,
                    name,
                    Role::Body,
                    Ink::Primary,
                )))
                .child(ui::icon(
                    s,
                    Icon::ChevronRight,
                    Role::Caption,
                    Ink::Tertiary,
                )),
        )
        .on_press(send(m)),
    )
}

/// A page under this one (its › row: Keyboard's Shortcuts, System's About).
pub(super) fn page_link(s: Scheme, p: super::Page) -> Option<View> {
    link_row(s, p.name(), Message::Page(p))
}

/// A setting that only shows a value (About): its name, and the value at the end, tabular.
pub(super) fn value_row(s: Scheme, name: &str, value: String) -> Option<View> {
    row_of(s, name, None, number(s, value, Role::Body, Ink::Secondary))
}

/// A value that copies itself when pressed (an address, a command, a link speed): quiet until
/// the pointer or the keyboard is on it.
pub(super) fn copy_row(s: Scheme, name: &str, value: String, kind: Copied) -> Option<View> {
    let shown = match kind {
        Copied::Words => ui::text(s, value.clone(), Role::Body, Ink::Secondary),
        Copied::Machine => ui::machine(
            s,
            value.clone(),
            crate::theme::Machine::Body,
            Ink::Secondary,
        ),
    };
    row_of(
        s,
        name,
        None,
        k::kind(
            ui::row(Space::None)
                .tall(Height::Small)
                .inset(Space::Related, Space::None)
                .center_cross()
                .shaped(Shape::Sized(Height::Small))
                .child(shown),
            s,
            Kind::Ghost,
        )
        .on_press(send(Message::Copy(value))),
    )
}

/// What a copied value is, so it is set in the right face: words in Inter, machine text (an
/// address, a command, a password) in mono.
#[derive(Clone, Copy)]
pub(super) enum Copied {
    Words,
    Machine,
}

/// The kit's empty and waiting states, as the pages name them.
pub(super) use crate::ui::{empty, waiting};

// --- Controls (each `Height::Small`, in a row) -------------------------------------------

/// A control's box: `Small` tall, its words `Inset` from its sides, a small control's corners.
fn control_box() -> View {
    ui::row(Space::Related)
        .tall(Height::Small)
        .inset(Space::Inset, Space::None)
        .center_cross()
        .shaped(Shape::Sized(Height::Small))
}

/// The on/off switch (`ui::core::switch`, which draws the keyboard's edge itself).
pub(super) fn switch(s: Scheme, on: bool, key: &str, m: Message) -> View {
    k::switch(s, on, key, send(m))
}

/// A button, `Small` beside a row's words: the kit's (`ui::button_at`). `Ghost` (an outline)
/// for most; `Primary` (the accent) for the one action a view leads with; `Danger` once a
/// destructive button is armed ("Restart?").
pub(super) fn button(s: Scheme, words: &str, kind: Kind, m: Message) -> View {
    ui::button_at(s, Height::Small, words, kind, None, Some(app(m)))
}

/// A button that may be unavailable (no message): drawn disabled, pressing nothing.
pub(super) fn button_maybe(s: Scheme, words: &str, kind: Kind, m: Option<Message>) -> View {
    ui::button_at(s, Height::Small, words, kind, None, m.map(app))
}

/// `e` in `kind`'s states; the quiet kinds with an outline, so a control reads as one at rest.
fn styled(e: View, s: Scheme, kind: Kind) -> View {
    match kind {
        Kind::Primary | Kind::Danger | Kind::Tonal | Kind::Chosen => k::kind(e, s, kind),
        _ => k::kind(e, s, Kind::Ghost).border(tok::HAIR, rgba(s.ink.scale_alpha(tok::OUTLINE))),
    }
}

/// Something under way in a button's place ("Playing…"): its words in a tonal box, nothing to
/// press.
pub(super) fn under_way(s: Scheme, words: &str) -> View {
    control_box()
        .fill(rgba(s.ink.scale_alpha(tok::TONAL)))
        .child(ui::text(s, words, Role::Body, Ink::Secondary))
}

/// Two to six choices, one chosen: the kit's segmented control (`ui::segments`), `Small` tall
/// beside a row's words (Settings built the same picture a second time: C1).
pub(super) fn segments(s: Scheme, options: &[(&str, bool, Message)]) -> View {
    ui::segments(
        s,
        Height::Small,
        options
            .iter()
            .map(|(name, on, m)| (ui::Seg::Words((*name).to_string()), *on, app(m.clone())))
            .collect(),
    )
}

/// Choices that are each on or off (a list of an enum: Command's fallbacks): chips, the ones
/// on chosen's fill and a check, the others an outline and a plus.
pub(super) fn chips(s: Scheme, items: Vec<(String, bool, Message)>) -> View {
    ui::row(Space::Related)
        .center_cross()
        .children(items.into_iter().map(|(name, on, m)| {
            let chip = ui::row(Space::Tight)
                .key(name.clone())
                .tall(Height::Small)
                .inset(Space::Related, Space::None)
                .center_cross()
                .shaped(Shape::Sized(Height::Small))
                .child(ui::icon(
                    s,
                    if on { Icon::Check } else { Icon::Plus },
                    Role::Caption,
                    if on { Ink::Primary } else { Ink::Tertiary },
                ))
                .child(ui::text(
                    s,
                    name,
                    Role::Body,
                    if on { Ink::Primary } else { Ink::Secondary },
                ));
            styled(chip, s, if on { Kind::Chosen } else { Kind::Ghost }).on_press(send(m))
        }))
}

/// A chooser in a row: what is chosen now and its chevron (up while its list is open); a press
/// opens or closes the list of `choice`s under its row.
pub(super) fn dropdown(s: Scheme, shown: View, open: bool, m: Message) -> View {
    styled(control_box(), s, Kind::Ghost)
        .child(shown)
        .child(ui::icon(
            s,
            if open {
                Icon::ChevronUp
            } else {
                Icon::ChevronDown
            },
            Role::Caption,
            Ink::Tertiary,
        ))
        .on_press(send(m))
}

/// A chooser whose choice is words.
pub(super) fn dropdown_text(s: Scheme, now: impl Into<String>, open: bool, m: Message) -> View {
    dropdown(s, ui::text_cut(s, now, Role::Body, Ink::Primary), open, m)
}

/// One choice in an open chooser, under its row: a check before the one in use (ink, not the
/// accent: which of a set is chosen is not "on"), a dense hairline row.
#[expect(
    clippy::disallowed_methods,
    reason = "the check's slot is a body icon's box, so unchecked choices' words stay in line"
)]
pub(super) fn choice(s: Scheme, content: View, on: bool, m: Message) -> View {
    let slot = Role::Body.icon();
    let check = kestrel_ui::el()
        .size(slot, slot)
        .center()
        .children(on.then(|| ui::icon(s, Icon::Check, Role::Body, Ink::Primary)));
    k::hairline(
        s,
        ui::row(Space::Related)
            .w_full()
            .tall(Height::Control)
            .inset(Space::Inset, Space::None)
            .center_cross()
            .child(check)
            .child(kestrel_ui::el().grow().child(content)),
        if on { Lit::Chosen } else { Lit::Rest },
    )
    .on_press(send(m))
}

/// A choice that is words.
pub(super) fn choice_text(s: Scheme, name: impl Into<String>, on: bool, m: Message) -> View {
    choice(s, ui::text_cut(s, name, Role::Body, Ink::Primary), on, m)
}

/// A search over an open pick list (time zones, layouts, fonts): it takes the keyboard as the
/// list opens.
pub(super) fn pick_search(s: Scheme, value: &str, on: fn(String) -> Message) -> View {
    kestrel_ui::el()
        .w_full()
        .inset(Space::Related, Space::Related)
        .child(input_box(
            s,
            "Search",
            value,
            false,
            move |o, v| o.messages.push(app(on(v))),
            None,
            true,
        ))
}

/// One entry of a pick list.
pub(super) fn pick_row(s: Scheme, name: String, on: bool, m: Message) -> View {
    choice_text(s, name, on, m)
}

/// The text field: a tonal box with an outline, `Small` tall, its words `Body`; `secret`
/// shows dots; `submit` is Enter; `focus` takes the keyboard as it appears. Its placeholder
/// names what goes in it (never an instruction).
pub(super) fn input_box(
    s: Scheme,
    placeholder: &str,
    value: &str,
    secret: bool,
    change: impl Fn(&mut Outbox, String) + 'static,
    submit: Option<Message>,
    focus: bool,
) -> View {
    let look = kestrel_ui::FieldLook {
        text: rgba(Ink::Primary.color(s)),
        placeholder: rgba(Ink::Tertiary.color(s)),
        caret: rgba(Ink::Primary.color(s)),
        selection: rgba(s.accent.scale_alpha(tok::SELECTION)),
    };
    let run = crate::theme::text::run("", Role::Body.size(), Role::Body.weight());
    let mut f = if secret {
        kestrel_ui::secret_field(value, run, placeholder, look, change)
    } else {
        kestrel_ui::field(value, run, placeholder, look, change)
    }
    .grow();
    if let Some(m) = submit {
        f = f.on_submit(send(m));
    }
    if focus {
        f = f.focus_on_arrival();
    }
    ui::row(Space::None)
        .w_full()
        .tall(Height::Small)
        .inset(Space::Related, Space::None)
        .center_cross()
        .shaped(Shape::Sized(Height::Small))
        .fill(rgba(s.ink.scale_alpha(tok::TONAL)))
        .border(tok::HAIR, rgba(s.ink.scale_alpha(tok::OUTLINE)))
        .child(f)
}

/// A text field in a row, `FIELD_W` wide; `focus`: it takes the keyboard as it appears (a name
/// being renamed, a form just opened).
#[expect(
    clippy::disallowed_methods,
    reason = "a field in a row is FIELD_W wide, the room the longest typical entry takes"
)]
fn field_in_row(
    s: Scheme,
    placeholder: &str,
    value: &str,
    change: impl Fn(String) -> Message + 'static,
    submit: Option<Message>,
    secret: bool,
    focus: bool,
) -> View {
    kestrel_ui::el().w(FIELD_W).child(input_box(
        s,
        placeholder,
        value,
        secret,
        move |o, v| o.messages.push(app(change(v))),
        submit,
        focus,
    ))
}

/// A text field in a row.
pub(super) fn field(
    s: Scheme,
    placeholder: &str,
    value: &str,
    change: impl Fn(String) -> Message + 'static,
    submit: Option<Message>,
    secret: bool,
) -> View {
    field_in_row(s, placeholder, value, change, submit, secret, false)
}

/// `field` that takes the keyboard as it appears.
pub(super) fn field_focus(
    s: Scheme,
    placeholder: &str,
    value: &str,
    change: impl Fn(String) -> Message + 'static,
    submit: Option<Message>,
    secret: bool,
) -> View {
    field_in_row(s, placeholder, value, change, submit, secret, true)
}

/// A square button with one glyph, `Small` across: the kit's (`ui::glyph_button`); None:
/// drawn disabled, pressing nothing (a move that can go no further).
pub(super) fn glyph_button(s: Scheme, i: Icon, m: Option<Message>) -> View {
    ui::glyph_button(s, i, Height::Small, m.map(app))
}

/// The × that takes a row out.
pub(super) fn remove_button(s: Scheme, m: Message) -> View {
    glyph_button(s, Icon::X, Some(m))
}

/// A number stepped by `step` between `lo` and `hi`, shown as `shown` (its unit with it).
#[expect(
    clippy::disallowed_methods,
    reason = "the value keeps STEPPER_VALUE, so the arrows stay where they are as it changes"
)]
pub(super) fn stepper_by(
    s: Scheme,
    n: i64,
    (lo, hi, step): (i64, i64, i64),
    shown: String,
    to: impl Fn(i64) -> Message,
) -> View {
    ui::row(Space::Tight)
        .center_cross()
        .child(glyph_button(
            s,
            Icon::ChevronLeft,
            (n > lo).then(|| to((n - step).max(lo))),
        ))
        .child(kestrel_ui::el().min_w(STEPPER_VALUE).center().child(number(
            s,
            shown,
            Role::Body,
            Ink::Primary,
        )))
        .child(glyph_button(
            s,
            Icon::ChevronRight,
            (n < hi).then(|| to((n + step).min(hi))),
        ))
}

/// A level in a row: the hairline track (`ui::core::level_line`, `SLIDER_W` wide) with its
/// knob, filled in the accent, and its value (`shown`, tabular) beside it. Dragging sends
/// `change` with 0..1 and letting go `release`; the arrow keys step it (each step kept).
pub(super) fn slider_row(
    s: Scheme,
    value: f32,
    shown: String,
    change: impl Fn(f32) -> Message + 'static,
    release: Option<Message>,
) -> View {
    level_row(s, value, Mark::On.color(s), shown, change, release)
}

/// `slider_row` with its fill in `fill` (night light's warmth: a picture of the colour).
#[expect(
    clippy::disallowed_methods,
    reason = "the value's room is VALUE_W, so the track stays where it is as the value changes"
)]
pub(super) fn level_row(
    s: Scheme,
    value: f32,
    fill: crate::theme::Color,
    shown: String,
    change: impl Fn(f32) -> Message + 'static,
    release: Option<Message>,
) -> View {
    let bar = k::slider(
        s,
        value,
        1.0,
        SLIDER_W,
        fill,
        move |f| app(change(f)),
        release.map(app),
    );
    ui::row(Space::Inset).center_cross().child(bar).child(
        ui::row(Space::None)
            .w(VALUE_W)
            .end()
            .child(number(s, shown, Role::Body, Ink::Secondary)),
    )
}

/// A row for one Hyprland input option: a switch, a choice, or a level with its value.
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
                crate::ui::fmt::amount(n, 0, unit)
            } else if unit.is_empty() {
                crate::ui::fmt::signed(n, 2)
            } else {
                crate::ui::fmt::amount(n, 2, unit)
            }
            .as_str()
            .to_string();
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

/// Hyprland's options not there to show: being read, or Hyprland did not answer (said, never
/// a blank page).
pub(super) fn hypr_absent(st: &State, s: Scheme) -> Option<View> {
    if !st.hypr.is_empty() || super::view::searching() {
        return None;
    }
    // The page's own glyph (Keyboard's, Mouse's, Windows'): a monitor stood for all three.
    let glyph = st.page().icon();
    Some(if st.hypr_read {
        waiting(
            s,
            glyph,
            "Hyprland’s options can’t be read: hyprctl did not answer",
        )
    } else {
        empty(s, glyph)
    })
}

/// Keys as Hyprland writes them ("SUPER + SHIFT + T"), each a keycap (`ui::core::keycaps`).
pub(super) fn key_chips(s: Scheme, keys: &str) -> View {
    let names = crate::keymap::keys_of(keys);
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    k::keycaps(s, &refs)
}

// --- Pictures and shares -----------------------------------------------------------------

/// A picture file at `w` × `h`, corners rounded (`ui::rounded_file`), as a scene picture.
#[expect(
    clippy::disallowed_methods,
    reason = "a picture is sized as a picture, at the pixels it was decoded at"
)]
pub(super) fn rounded_picture(path: &std::path::Path, w: f32, h: f32, r: f32) -> Option<View> {
    crate::ui::rounded_file(path, w, h, r).map(|p| kestrel_ui::image(p).size(w, h))
}

/// A share as a hairline track across the row (a disk's use), filled in `fill` (its mark).
#[expect(
    clippy::disallowed_methods,
    reason = "a level's track is the kit's TRACK_H, a capsule by meaning"
)]
pub(super) fn share_bar(s: Scheme, share: f32, fill: crate::theme::Color) -> View {
    let share = share.clamp(0.0, 1.0);
    ui::row(Space::None)
        .w_full()
        .h(tok::TRACK_H)
        .shaped(Shape::Pill)
        .fill(rgba(s.ink.scale_alpha(tok::FILL_STRONG)))
        .child(
            kestrel_ui::el()
                .w_frac(share)
                .h(tok::TRACK_H)
                .shaped(Shape::Pill)
                .fill(rgba(fill)),
        )
}
