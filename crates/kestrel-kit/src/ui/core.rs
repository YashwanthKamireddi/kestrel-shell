//! The kit on kestrel's own core (`kestrel_ui`, docs/design/CORE.md): what every view is built
//! from. One set of tokens, state tones (`control::Kind::tones`) and type.

// The kit is where the core's own measures and runs are made (clippy.toml).
#![allow(clippy::disallowed_methods)]

use kestrel_ui::{El, TextRun, text};

use crate::theme::Scheme;
use crate::ui::Icon;
use crate::ui::control::Kind;

/// What a press asks for: the messages its handlers sent, of the type the surfaces send (`M`;
/// the kit is generic over it as iced's widgets are over their `Message`).
pub struct Outbox<M> {
    pub messages: Vec<M>,
    /// The box of the element whose handler runs, in its surface's coordinates (a bar button:
    /// the panel it opens hangs under it). Set by the bar's host.
    pub at: kestrel_runtime::Rectangle,
}

impl<M> Default for Outbox<M> {
    fn default() -> Self {
        Self {
            messages: Vec::new(),
            at: kestrel_runtime::Rectangle::default(),
        }
    }
}

/// A view on the core, sending `M`.
pub type View<M> = El<Outbox<M>>;

/// A colour as the core takes it (straight RGBA).
pub fn rgba(c: crate::theme::Color) -> [f32; 4] {
    [c.r, c.g, c.b, c.a]
}

/// An icon from the shell's icon font, in a box its size square: the glyphs are drawn centred
/// on their em square (Material Symbols' 24 grid), so the box's middle is the icon's. Laid out
/// as a line of text (1.3 × its size, a 21 px box for 16 px) its middle fell on a half pixel
/// and its baseline was rounded down: every bar icon sat a pixel low in its button.
pub fn icon<M: 'static>(i: Icon, px: f32, color: crate::theme::Color) -> View<M> {
    let mut run = TextRun::new(i.glyph().to_string(), px, 400);
    run.family = Some(crate::ui::icon::FAMILY.into());
    run.leading = Some(1.0);
    text(run, rgba(color))
}

/// Windows' own mark, `px` across, in `color`: its four squares in a 2 × 2 grid (Windows 11's
/// logo), drawn, as the icon font has no brand marks; sized to sit beside the font's glyphs
/// (theirs fill about three quarters of their box).
pub fn windows_logo<M: 'static>(px: f32, color: crate::theme::Color) -> View<M> {
    use kestrel_ui::{col, el, row};
    let side = (px * 0.75).round();
    let gap = (side * 0.08).max(1.0);
    let sq = (side - gap) / 2.0;
    let square = || el().size(sq, sq).fill(rgba(color));
    let line = || row().gap(gap).child(square()).child(square());
    // Left on the row's icon edge (every glyph's box starts there), centred down its line.
    row()
        .size(px, px)
        .center_cross()
        .child(col().gap(gap).child(line()).child(line()))
}

/// A line of text in the shell's face, at its default weight.
pub fn label<M: 'static>(s: impl Into<String>, px: f32, color: crate::theme::Color) -> View<M> {
    label_w(s, px, color, crate::theme::MEDIUM)
}

/// A number that changes in place (the time) at `weight`, with tabular digits: it keeps its
/// width, so nothing beside it moves as it changes.
pub fn figures<M: 'static>(
    s: impl Into<String>,
    px: f32,
    color: crate::theme::Color,
    weight: crate::theme::Weight,
) -> View<M> {
    text(
        crate::theme::text::run(s, px, weight).tabular(),
        rgba(color),
    )
}

/// A line of text at `weight`.
pub fn label_w<M: 'static>(
    s: impl Into<String>,
    px: f32,
    color: crate::theme::Color,
    weight: crate::theme::Weight,
) -> View<M> {
    text(crate::theme::text::run(s, px, weight), rgba(color))
}

/// One line of text with every place `needle` shows in it (case aside, `ui::find_folded`)
/// marked: the part that matched in the strong weight (DESIGN-SYSTEM §1.3: `body-strong` is "the
/// part of a result that matched", as Spotlight's and Raycast's results draw it); in a line
/// already that weight, the selection's tint behind it, as it can't be bolder. The accent's
/// tint behind every match spent the accent, which means "on", on words (AUDIT-SURFACES §1).
/// Plain `label_w` when it is not there.
pub fn marked<M: 'static>(
    s: Scheme,
    line: &str,
    needle: &str,
    px: f32,
    color: crate::theme::Color,
    weight: crate::theme::Weight,
) -> View<M> {
    let mut parts: Vec<(&str, bool)> = Vec::new();
    let mut at = 0;
    while let Some(r) = crate::ui::find_folded(line, needle, at) {
        if r.start > at {
            parts.push((&line[at..r.start], false));
        }
        parts.push((&line[r.clone()], true));
        at = r.end;
    }
    if parts.is_empty() {
        return label_w(line.to_string(), px, color, weight);
    }
    if at < line.len() {
        parts.push((&line[at..], false));
    }
    let strong = crate::theme::SEMIBOLD;
    let tint = rgba(s.ink.scale_alpha(crate::theme::tok::SELECTION));
    kestrel_ui::row()
        .center_cross()
        .children(parts.into_iter().map(|(t, hit)| {
            match (hit, weight == strong) {
                (true, false) => label_w(t.to_string(), px, color, strong),
                (true, true) => kestrel_ui::el()
                    .radius(crate::theme::tok::R_JOIN())
                    .fill(tint)
                    .child(label_w(t.to_string(), px, color, weight)),
                (false, _) => label_w(t.to_string(), px, color, weight),
            }
        }))
}

/// Pushes `m` to the shell when pressed.
pub fn send<M: Clone + 'static>(m: M) -> impl Fn(&mut Outbox<M>) + 'static {
    move |o: &mut Outbox<M>| o.messages.push(m.clone())
}

/// `e` drawn in one of the kit's styles (DESIGN-SYSTEM §6): its fill at rest, under the
/// pointer and held; the keyboard's place the hover fill plus the `KEY_EDGE` edge, for every
/// kind with states of its own, so it never looks like a press or a chosen one (DESIGN-v2 §11
/// B2).
pub fn kind<M: 'static>(e: View<M>, s: Scheme, k: Kind) -> View<M> {
    let t = k.states(s);
    let e = e
        .fill(rgba(t.rest))
        .hover_fill(rgba(t.hover))
        .press_fill(rgba(t.press))
        .focus_fill(rgba(t.key));
    match t.edge {
        Some(edge) => e.focus_border(crate::theme::tok::HAIR, rgba(edge)),
        None => e,
    }
}

/// Prepares `class`'s icon at `px` (looked up in the icon theme and decoded), so `app_icon`
/// later only finds it kept. Blocking: for a background thread.
pub fn warm_app_icon(class: &str, px: f32) {
    use crate::services::{apps, icons};
    if let Some(p) = apps::icon_for_class(class).and_then(|i| icons::lookup(&i)) {
        crate::ui::warm_picture(&p, px);
    }
}

/// An app's icon from its desktop entry, `px` across; `fallback` from the
/// icon font if it has none.
pub fn app_icon<M: 'static>(s: Scheme, class: &str, px: f32, fallback: Icon) -> View<M> {
    app_picture(s, app_icon_picture(class, px), px, fallback)
}

/// `class`'s icon at `px`, looked up and decoded (kept after the first time). Blocking: for
/// a background thread, or a view whose icon was prepared (`warm_app_icon`).
pub fn app_icon_picture(class: &str, px: f32) -> Option<crate::ui::Picture> {
    use crate::services::{apps, icons};
    apps::icon_for_class(class)
        .and_then(|i| icons::lookup(&i))
        .and_then(|p| crate::ui::sharp_file(&p, px))
}

/// An app's icon already prepared, drawn as `app_icon` draws it; without one, `fallback` on
/// the quiet well (half the box, secondary ink), as a mark's `Off` well and a song with no
/// cover (`ui::cover`). One look for an app with no icon in every list: the kit drew a bare
/// glyph, Command a well, the notifications a rounder well, the Sound page a bare title glyph
/// (CONSISTENCY-2026-12-16 B3).
pub fn app_picture<M: 'static>(
    s: Scheme,
    pic: Option<crate::ui::Picture>,
    px: f32,
    fallback: Icon,
) -> View<M> {
    use crate::theme::{Ink, Mark};
    match pic {
        Some(p) => kestrel_ui::image(p).size(px, px),
        None => kestrel_ui::el()
            .size(px, px)
            .center()
            .radius(crate::theme::Height::Control.radius())
            .fill(rgba(Mark::Off.color(s)))
            .child(icon(
                fallback,
                (px / 2.0).max(crate::theme::tok::ICON_XS),
                Ink::Secondary.color(s),
            )),
    }
}

/// The small pill button (`Control::pill`): `content` on the kit's pill, `k` its style.
pub fn pill<M: 'static>(s: Scheme, content: View<M>, k: Kind) -> View<M> {
    use crate::ui::control::{PILL_H, PILL_PAD_X, PILL_ROUND};
    kind(
        kestrel_ui::row()
            .h(PILL_H)
            .padding(PILL_PAD_X, 0.0)
            .center_cross()
            .radius(PILL_ROUND)
            .child(content),
        s,
        k,
    )
}

/// Where a tray app's icon comes from. Apps that send a picture instead of an icon name
/// (Electron apps: Vesktop, ZapFast) usually send a plain white silhouette, which read as a
/// generic window; their own app icon (as in the launcher) is used when one is found.
pub enum TrayPicture<'a> {
    /// An icon file (from the app's desktop entry or the icon name it sent).
    File(std::path::PathBuf),
    /// The pixels it sent.
    Pixels(&'a crate::services::notifications::Pixels),
    /// Nothing usable: a generic window glyph.
    None,
}

/// A tray app's icon source (`TrayPicture`): one rule for the bar, the panel and the core.
pub fn tray_picture(item: &crate::services::tray::Item) -> TrayPicture<'_> {
    if matches!(
        item.icon,
        Some(crate::services::tray::TrayIcon::Rgba(_)) | None
    ) {
        let id = item.id.to_lowercase();
        let found = [
            id.clone(),
            id.split(['_', '-']).next().unwrap_or_default().to_string(),
            item.title.to_lowercase(),
        ]
        .into_iter()
        .filter(|c| !c.is_empty())
        .filter_map(|c| crate::services::apps::icon_for_class(&c))
        .find_map(|i| crate::services::icons::lookup(&i));
        if let Some(p) = found {
            return TrayPicture::File(p);
        }
    }
    match &item.icon {
        Some(crate::services::tray::TrayIcon::Name(n)) => {
            crate::services::icons::lookup(n).map_or(TrayPicture::None, TrayPicture::File)
        }
        Some(crate::services::tray::TrayIcon::Rgba(p)) => TrayPicture::Pixels(p),
        None => TrayPicture::None,
    }
}

/// Prepares `item`'s picture at the sizes it is drawn at (looked up and decoded), so drawing it only
/// finds it kept. Blocking: for a background thread.
pub fn warm_tray_icon(item: &crate::services::tray::Item) {
    // Every size a tray item is drawn at: the bar's and the tray panel's (only the bar's was
    // prepared: the other read the file while drawing, the journal's UI-thread warning).
    for px in [
        crate::theme::Role::Body.icon(),
        crate::theme::Role::Title.icon(),
    ] {
        match tray_picture(item) {
            TrayPicture::File(p) => crate::ui::warm_picture(&p, px),
            TrayPicture::Pixels(p) => {
                let _ = crate::ui::pixels_at(p, px);
            }
            TrayPicture::None => {}
        }
    }
}

/// A tray app's icon at `px` (`tray_picture`, as the bar draws it).
pub fn tray_icon<M: 'static>(s: Scheme, item: &crate::services::tray::Item, px: f32) -> View<M> {
    let pic = match tray_picture(item) {
        TrayPicture::File(p) => crate::ui::sharp_file(&p, px),
        TrayPicture::Pixels(p) => crate::ui::pixels_at(p, px),
        TrayPicture::None => None,
    };
    match pic {
        Some(p) => kestrel_ui::image(p).size(px, px),
        None => icon(Icon::AppWindow, px, s.ink_dim),
    }
}

/// The on/off switch: a track with its knob at the end it is switched to, and the keyboard's
/// edge round it when the keyboard is on it (a switch has no state layer of its own). Two
/// wrappers drew the edge and four switches had none, the keyboard's place on them invisible
/// (the tray's, the capture strip's, the password prompt's, the Power page's top-up:
/// CONSISTENCY-2026-12-16 C1).
pub fn switch<M: 'static>(
    s: Scheme,
    on: bool,
    key: &str,
    press: impl Fn(&mut Outbox<M>) + 'static,
) -> View<M> {
    // Off: a hover step under a gauge's track, reaching it under the pointer.
    let (off, off_hover) = {
        use crate::theme::tok::{HOVER, TRACK};
        (s.ink.scale_alpha(TRACK - HOVER), s.ink.scale_alpha(TRACK))
    };
    // A capsule by meaning (DESIGN-SYSTEM §4): `FULL`, a keycap's height, its knob inset by
    // the kit's optical step.
    const KNOB_IN: f32 = 3.0;
    let h = crate::theme::Height::Key.px();
    let knob = h - 2.0 * KNOB_IN;
    let mut track = kestrel_ui::row()
        .key(key)
        .size(36.0, h)
        .padding(KNOB_IN, KNOB_IN)
        .center_cross()
        .radius(crate::theme::tok::FULL)
        .fill(rgba(if on { s.accent } else { off }))
        .hover_fill(rgba(if on { s.accent } else { off_hover }))
        .press_fill(rgba(if on { s.accent } else { off_hover }));
    if on {
        track = track.end();
    }
    track
        .child(
            kestrel_ui::el()
                .key("knob")
                .size(knob, knob)
                .radius(crate::theme::tok::FULL)
                .fill(rgba(if on { s.on_accent } else { s.ink_dim })),
        )
        .focus_border(
            crate::theme::tok::HAIR,
            rgba(s.ink.scale_alpha(crate::theme::tok::KEY_EDGE)),
        )
        .on_press(press)
}

/// The kit's plain text field: a quiet tonal box, a control's radius (8); `secret` shows dots;
/// `submit` is Enter; `focus` takes the keyboard on arrival.
pub fn input<M: Clone + 'static>(
    s: Scheme,
    hint: &str,
    value: &str,
    secret: bool,
    change: impl Fn(&mut Outbox<M>, String) + 'static,
    submit: Option<M>,
    focus: bool,
) -> View<M> {
    use crate::theme::{text as type_, tok};
    let look = kestrel_ui::FieldLook {
        text: rgba(s.ink),
        placeholder: rgba(s.ink_faint),
        caret: rgba(s.ink),
        selection: rgba(s.accent.scale_alpha(tok::SELECTION)),
    };
    let run = type_::run("", type_::BODY, crate::theme::MEDIUM);
    let mut f = if secret {
        kestrel_ui::secret_field(value, run, hint, look, change)
    } else {
        kestrel_ui::field(value, run, hint, look, change)
    }
    .grow();
    if let Some(m) = submit {
        f = f.on_submit(send(m));
    }
    if focus {
        f = f.focus_on_arrival();
    }
    kestrel_ui::row()
        .w_full()
        .padding(tok::L, tok::M)
        .center_cross()
        .radius(crate::theme::Height::Control.radius())
        .fill(quiet(s))
        .border(1.0, quiet(s))
        .child(f)
}

/// A field's fill and its edge: the state layer's tonal ink.
fn quiet(s: Scheme) -> [f32; 4] {
    rgba(s.ink.scale_alpha(crate::theme::tok::TONAL))
}

// --- The hairline look (docs/DESIGN.md principle 6): the Command surface --------------------

/// A line of the monospace face (`theme::mono`) with tabular figures: a hash, a path, a key, a
/// count, so a column of them lines up and a changing one keeps its width.
pub fn mono<M: 'static>(
    s: impl Into<String>,
    px: f32,
    color: crate::theme::Color,
    weight: crate::theme::Weight,
) -> View<M> {
    let mut run = crate::theme::text::run(s, px, weight).tabular();
    run.family = Some(crate::theme::mono());
    text(run, rgba(color))
}

/// `paragraph` in the monospace face: text as it was written (a copied snippet, a command's
/// output), its columns kept.
pub fn mono_paragraph<M: 'static>(
    s: impl Into<String>,
    px: f32,
    color: crate::theme::Color,
    width: f32,
) -> View<M> {
    let mut run = crate::theme::text::run(s, px, crate::theme::MEDIUM).wrapped(width, 1.45);
    run.family = Some(crate::theme::mono());
    text(run, rgba(color))
}

/// The small name over what it names (a group of results, a reading's label, a menu's
/// heading): `Role::Label` in `Ink::Secondary`, as written (sentence case), cut to its room.
/// It was a 10 px mono upper-case kicker at Lc 44, the least legible text in the shell
/// (decision D2, DESIGN-SYSTEM §1.3). Old name: `ui::section` owns a section's heading.
pub fn kicker<M: 'static>(s: Scheme, t: &str) -> View<M> {
    crate::ui::text_cut(
        s,
        t,
        crate::theme::Role::Label,
        crate::theme::Ink::Secondary,
    )
}

/// A 1 px rule inside a surface, across it (`tok::RULE`: felt, not seen).
pub fn rule<M: 'static>(s: Scheme) -> View<M> {
    kestrel_ui::el()
        .w_full()
        .h(crate::theme::tok::HAIR)
        .fill(rgba(s.ink.scale_alpha(crate::theme::tok::RULE)))
}

/// `rule`, standing: between two columns, their height.
pub fn rule_down<M: 'static>(s: Scheme) -> View<M> {
    kestrel_ui::el()
        .w(crate::theme::tok::HAIR)
        .h_full()
        .fill(rgba(s.ink.scale_alpha(crate::theme::tok::RULE)))
}

/// Keys pressed together, each a small cap (`H_KEY` tall, the monospace face, a faint fill
/// and a rule's edge): what a row's shortcut is, shown beside it.
pub fn keycaps<M: 'static>(s: Scheme, keys: &[&str]) -> View<M> {
    use crate::theme::{text as type_, tok};
    kestrel_ui::row()
        .gap(tok::XXS)
        .center_cross()
        .children(keys.iter().map(|k| {
            kestrel_ui::el()
                .h(tok::H_KEY)
                .min_w(tok::H_KEY)
                .padding(tok::XS, tok::NONE)
                .center()
                .radius(tok::R_JOIN())
                .fill(rgba(s.ink.scale_alpha(tok::TONAL)))
                .border(tok::HAIR, rgba(s.ink.scale_alpha(tok::RULE)))
                .child(mono(*k, type_::CAPTION, s.ink_dim, crate::theme::MEDIUM))
        }))
}

/// How a hairline row is lit (`hairline`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lit {
    Rest,
    /// Chosen, the keyboard elsewhere (a list's row while its action menu is open): the fill.
    Chosen,
    /// The keyboard's place: the fill and the strong hairline's edge.
    Keyboard,
}

/// A row in the hairline look, `R_CONTROL` round: `Kind::Ghost`'s tones, lit as `lit`: chosen
/// `Kind::Chosen`'s fill, the keyboard's place its hover fill and edge (`Kind::states`).
pub fn hairline<M: 'static>(s: Scheme, e: View<M>, lit: Lit) -> View<M> {
    use crate::theme::tok;
    let e = e.radius(tok::R_CONTROL());
    match lit {
        Lit::Rest => kind(e, s, Kind::Ghost),
        Lit::Chosen => kind(e, s, Kind::Chosen),
        Lit::Keyboard => {
            let t = Kind::Ghost.states(s);
            let e = kind(e, s, Kind::Ghost).fill(rgba(t.key));
            match t.edge {
                Some(edge) => e.border(tok::HAIR, rgba(edge)),
                None => e,
            }
        }
    }
}

/// A scope's chip: its name and how many it holds (none: nothing to count): the kit's one
/// chip (`ui::chip`).
pub fn chip<M: 'static>(s: Scheme, name: &str, count: Option<usize>, chosen: bool) -> View<M> {
    crate::ui::chip(s, name, None, count, chosen)
}

/// One line of text with where `needle` shows in it (case aside) set a weight heavier: what a
/// search matched, read at a glance (Raycast's and Linear's results). `line` should fit its
/// place (`ui::fit`): its parts are separate runs, so it is not cut here.
pub fn emphasised<M: 'static>(
    line: &str,
    needle: &str,
    px: f32,
    color: crate::theme::Color,
) -> View<M> {
    use crate::theme::{MEDIUM, SEMIBOLD};
    let mut parts: Vec<(&str, bool)> = Vec::new();
    let mut at = 0;
    while let Some(r) = crate::ui::find_folded(line, needle, at) {
        if r.start > at {
            parts.push((&line[at..r.start], false));
        }
        parts.push((&line[r.clone()], true));
        at = r.end;
    }
    if parts.is_empty() {
        return label_w(line.to_string(), px, color, MEDIUM);
    }
    if at < line.len() {
        parts.push((&line[at..], false));
    }
    kestrel_ui::row()
        .center_cross()
        .children(parts.into_iter().map(|(t, hit)| {
            label_w(
                t.to_string(),
                px,
                color,
                if hit { SEMIBOLD } else { MEDIUM },
            )
        }))
}

/// The search line a surface opens on (the Command surface's top): the glyph and the field,
/// no capsule (the surface is its box); `change` gets each new text, `submit` is Enter.
pub fn search_line<M: Clone + 'static>(
    s: Scheme,
    hint: &str,
    value: &str,
    change: impl Fn(&mut Outbox<M>, String) + 'static,
    submit: Option<M>,
) -> View<M> {
    use crate::theme::{text as type_, tok};
    let mut field = kestrel_ui::field(
        value,
        type_::run("", type_::HEADING, crate::theme::MEDIUM),
        hint,
        kestrel_ui::FieldLook {
            text: rgba(s.ink),
            placeholder: rgba(s.ink_faint),
            caret: rgba(s.ink),
            selection: rgba(s.accent.scale_alpha(tok::SELECTION)),
        },
        change,
    );
    if let Some(m) = submit {
        field = field.on_submit(send(m));
    }
    kestrel_ui::row()
        .w_full()
        .gap(tok::L)
        .center_cross()
        .child(icon(Icon::Search, tok::ICON_L, s.ink_faint))
        .child(kestrel_ui::el().grow().child(field))
}

// --- The hairline sheet: a small surface in kestrel 2's look (DESIGN-v2 §8) ----------------

/// A hung panel's content in the hairline look: `body` on an `M` padding (its rows are
/// `R_CONTROL`, concentric with the sheet's `R_SHEET`). Its shape, edge and material are
/// where it hangs (`shell::hang`: joined to the bar, or a floating sheet with its edge).
pub fn sheet<M: 'static>(body: View<M>) -> View<M> {
    use crate::theme::tok;
    kestrel_ui::col()
        .w_full()
        .padding(tok::M, tok::M)
        .child(body)
}

/// A sheet's heading: its name as a kicker on the left and what stands beside it (a count, a
/// source, a button) on the right, `H_CONTROL` tall over a rule (the Desk's section heading).
pub fn sheet_head<M: 'static>(s: Scheme, name: &str, aside: Option<View<M>>) -> View<M> {
    use crate::theme::tok;
    kestrel_ui::col()
        .w_full()
        .child(
            kestrel_ui::row()
                .w_full()
                .h(tok::H_CONTROL)
                .padding(tok::M, tok::NONE)
                .gap(tok::M)
                .center_cross()
                .child(kestrel_ui::el().grow().child(kicker(s, name)))
                .children(aside),
        )
        .child(rule(s))
}

// --- The Desk (kestrel 2, DESIGN-v2 §2.2): readings and levels in the hairline look ---------

/// A reading's recent history as columns, oldest at the left (`values`, 0 to 1, at most
/// `slots`, the newest last): `slots` columns `col` wide a hair apart and `h` tall, each a faint
/// full-height track (the meter's shape, steady at any load, as a level's track) filled from
/// its foot as high as its reading, rounded ends; the newest in `now` ink and the rest dimmer
/// (`tok::CHART`, the screen-time chart's two inks); a slot not read yet its track alone. Live
/// data, never moved: each new reading is drawn at once. The bar's system monitor and the
/// System page draw it (Stats' bar chart widget, Windows' Task Manager graphs, in the hours
/// chart's look).
pub fn columns<M: 'static>(
    s: Scheme,
    values: impl ExactSizeIterator<Item = f32>,
    slots: usize,
    col: f32,
    h: f32,
    now: crate::theme::Color,
) -> View<M> {
    use crate::theme::tok;
    let empty = slots.saturating_sub(values.len());
    let n = values.len();
    let track = |i: usize| {
        kestrel_ui::el()
            .key(format!("c{i}"))
            .size(col, h)
            .end()
            .radius(tok::FULL)
            .fill(rgba(s.ink.scale_alpha(tok::FILL_STRONG)))
    };
    let drawn = values.enumerate().map(|(i, v)| {
        let v = v.clamp(0.0, 1.0);
        let ink = if i + 1 == n {
            now
        } else {
            s.ink_dim.scale_alpha(tok::CHART)
        };
        track(empty + i).child(
            kestrel_ui::el()
                .size(col, (h * v).round().max(col.min(h)))
                .radius(tok::FULL)
                .fill(rgba(ink)),
        )
    });
    kestrel_ui::row()
        .size(slots as f32 * (col + tok::HAIR) - tok::HAIR, h)
        .gap(tok::HAIR)
        .end_cross()
        .children((0..empty).map(track))
        .children(drawn.take(slots))
}

/// A level in the hairline look, `width` wide and a row's `H_SMALL` tall (the room the
/// pointer takes it in): a `TRACK_H` track filled to `share` (0 to 1) in `fill`, with a
/// standing ink knob at the fill's end when `knob` (a level that is set, not a progress).
/// Its caller adds the drag, the keys' steps and the keyboard's look (`El::on_drag`,
/// `on_adjust`, `focus_fill`) to the box this returns, so the whole row's height takes them.
pub fn level_line<M: 'static>(
    s: Scheme,
    share: f32,
    width: f32,
    fill: crate::theme::Color,
    knob: bool,
) -> View<M> {
    use crate::theme::tok;
    let v = share.clamp(0.0, 1.0);
    let at = (width * v).round();
    let track = kestrel_ui::el()
        .size(width, tok::TRACK_H)
        .radius(tok::FULL)
        .fill(rgba(s.ink.scale_alpha(tok::FILL_STRONG)))
        .child(
            kestrel_ui::el()
                .size(at.max(tok::TRACK_H), tok::TRACK_H)
                .radius(tok::FULL)
                .fill(rgba(fill)),
        );
    // Its look with the keyboard on it (a level it can step: `on_adjust`, or a place it can
    // seek): the kit's focus fill and key edge, one look for every level (each of its users
    // added these two by hand).
    let mut e = kestrel_ui::el()
        .size(width, tok::H_SMALL)
        .radius(tok::R_JOIN())
        .center_cross()
        .center()
        .focus_fill(rgba(s.ink.scale_alpha(tok::TONAL)))
        .focus_border(tok::HAIR, rgba(s.ink.scale_alpha(tok::KEY_EDGE)))
        .child(track);
    if knob {
        let x = (at - tok::XXS).clamp(0.0, width - tok::TRACK_H);
        e = e.child(
            kestrel_ui::el().layer().child(
                kestrel_ui::el()
                    .size(tok::TRACK_H, tok::XL)
                    .radius(tok::FULL)
                    .fill(rgba(s.ink))
                    .at(x, (tok::H_SMALL - tok::XL) / 2.0),
            ),
        );
    }
    e
}

/// A level that is set (a slider), the one way every surface builds one: `level_line` with its
/// knob, `value` of `top` (a volume's boost goes past 1), the pointer's drag and the keys' steps
/// both sent as `set(value)`, clamped to 0..=top; and `done` once a drag ends and after each
/// key's step (a level kept only when let go: night light's warmth, a Settings value). Every
/// level built by hand once wired its drag and keys itself, and the Sound page's app volumes
/// had the drag without the keys.
pub fn slider<M: Clone + 'static>(
    s: Scheme,
    value: f32,
    top: f32,
    width: f32,
    fill: crate::theme::Color,
    set: impl Fn(f32) -> M + 'static,
    done: Option<M>,
) -> View<M> {
    let v = value.clamp(0.0, top);
    let set = std::rc::Rc::new(set);
    let mut e = level_line(s, v / top, width, fill, true)
        .on_drag({
            let set = set.clone();
            move |o: &mut Outbox<M>, f| o.messages.push(set(f.clamp(0.0, 1.0) * top))
        })
        .on_adjust({
            let done = done.clone();
            move |o: &mut Outbox<M>, step| {
                o.messages.push(set((v + step).clamp(0.0, top)));
                o.messages.extend(done.clone());
            }
        });
    if let Some(m) = done {
        e = e.on_drag_end(move |o: &mut Outbox<M>| o.messages.push(m.clone()));
    }
    e
}

// --- Asked once: the one confirmation -----------------------------------------------------

/// What can't be undone, asked once before it acts ("Restart?", "End firefox?"): the one
/// confirmation of every surface (WORLD-UX §3 rule 4). `K` says what was asked and where (an
/// action; a row's menu key and its words; Command's action and its place), so a press anywhere
/// else asks again. Command, the Desk and the power menu each kept their own (STRUCTURE-AUDIT
/// 2026-12-17 A4: "seven confirm states").
#[derive(Clone, Debug, PartialEq)]
pub struct Asked<K>(Option<K>);

impl<K> Default for Asked<K> {
    fn default() -> Self {
        Asked(None)
    }
}

impl<K: PartialEq> Asked<K> {
    /// `k` pressed: true when it acts now (it was asked, in this same place, by the press
    /// before; the question goes), false when this press only asks.
    pub fn press(&mut self, k: K) -> bool {
        if self.0.as_ref() == Some(&k) {
            self.0 = None;
            true
        } else {
            self.0 = Some(k);
            false
        }
    }

    /// `k` asked without a press (a notice's own button arms its row).
    pub fn ask(&mut self, k: K) {
        self.0 = Some(k);
    }

    /// Whether `k` is the one asked now (its row shows its question).
    pub fn is(&self, k: &K) -> bool {
        self.0.as_ref() == Some(k)
    }

    /// What is asked now, if anything.
    pub fn now(&self) -> Option<&K> {
        self.0.as_ref()
    }

    /// Nothing asked any more (the keys moved, the menu closed, the list changed under it).
    pub fn clear(&mut self) {
        self.0 = None;
    }
}

// --- Menus: the one action row of every menu -------------------------------------------------

/// One action in a menu, `Control` tall: its glyph (`Secondary`; the bad colour once asked or
/// when `danger`: closing, force-quitting, ending, deleting, so it is told before the press, as
/// Raycast's destructive actions and Apple's menus mark theirs), its words, and its keys as
/// keycaps (↵ once asked: `ASKED_KEYS`). Command's action menu, the Desk's row menus, the
/// overview's window menu and the power menu are all made of it; it lived in Command's view
/// file and the others reached into Command for it (STRUCTURE-AUDIT 2026-12-17 A2).
pub fn act_row<M: 'static>(
    s: Scheme,
    i: Icon,
    words: &str,
    keys: &[&str],
    asked: bool,
    lit: Lit,
) -> View<M> {
    act_row_with(s, i, words, keys, asked, false, lit)
}

/// `act_row` that may be destructive (`danger`: its glyph in the bad colour at rest).
pub fn act_row_with<M: 'static>(
    s: Scheme,
    i: Icon,
    words: &str,
    keys: &[&str],
    asked: bool,
    danger: bool,
    lit: Lit,
) -> View<M> {
    use crate::theme::{Ink, Mark, Role};
    let glyph = if asked || danger {
        icon(i, Role::Body.icon(), Mark::Bad.color(s))
    } else {
        crate::ui::icon(s, i, Role::Body, Ink::Secondary)
    };
    act_row_drawn(s, glyph, words, if asked { ASKED_KEYS } else { keys }, lit)
}

/// The keys an asked row shows (`act_row`): ↵, its second press, the same on every surface
/// (WORLD-UX §3 rule 4: one way to confirm).
pub const ASKED_KEYS: &[&str] = &["\u{21b5}"];

/// `act_row` with its mark drawn by the caller (a brand mark the icon font has no glyph for:
/// Windows' own, in the power menu's Boot to Windows).
pub fn act_row_drawn<M: 'static>(
    s: Scheme,
    glyph: View<M>,
    words: &str,
    keys: &[&str],
    lit: Lit,
) -> View<M> {
    menu_row(
        s,
        Some(glyph),
        words,
        crate::theme::Ink::Primary,
        (!keys.is_empty()).then(|| keycaps(s, keys)),
        Some(lit),
    )
}

/// The one row of every menu, `Control` tall: what leads it (a glyph, a check or a radio, an
/// app's own icon; none), its words in `ink` (`Disabled` for an item that can't be chosen), what
/// ends it (keycaps, the chosen one's check, a sub-menu's chevron), lit under the pointer or
/// the keys (`lit`; None: a row that can't be chosen takes no light). The action rows
/// (`act_row`), an app's tray menu and the file dialog's menus each built it themselves.
pub fn menu_row<M: 'static>(
    s: Scheme,
    lead: Option<View<M>>,
    words: impl Into<String>,
    ink: crate::theme::Ink,
    end: Option<View<M>>,
    lit: Option<Lit>,
) -> View<M> {
    use crate::theme::{Height, Role, Space};
    use crate::ui::Kit;
    let row = crate::ui::row(Space::Inset)
        .w_full()
        .tall(Height::Control)
        .inset(Space::Related, Space::None)
        .center_cross()
        .children(lead)
        .child(
            kestrel_ui::el()
                .grow()
                .child(crate::ui::text_cut(s, words, Role::Body, ink)),
        )
        .children(end);
    match lit {
        Some(l) => hairline(s, row, l),
        None => row,
    }
}
