//! The kit's typed API (DESIGN-SYSTEM §16): text takes a role, colour an ink, room a step of
//! the space scale, a height one of five, a radius its surface or its height, so a wrong value
//! cannot be written. Nothing here takes a px size. The older calls in `ui::core` stay beside
//! it while surfaces move onto it (docs/DESIGN.md, "The kit").

// The types land before the surfaces that use them (wave 1B); each surface's move uses them.
#![allow(dead_code)]
// The kit is where the core's own measures and runs are made (clippy.toml).
#![allow(clippy::disallowed_methods)]

use kestrel_ui::{El, TextRun};

use crate::theme::text::Face;
use crate::theme::{Height, Ink, Machine, Mark, Role, Scheme, Space, Surface, Width};
use crate::ui::Icon;
use crate::ui::core::{View, rgba};

/// A run of `words` as `role` sets them: its size, weight, tracking, line box, face and
/// figures. The one place the shell's own text is made.
pub(in crate::ui) fn run(words: impl Into<String>, role: Role, face: Face) -> TextRun {
    let mut r = TextRun::new(words, role.size(), role.weight()).tracked(role.tracking());
    r.leading = Some(role.line() / role.size());
    r.family = face.family();
    if role.tabular() { r.tabular() } else { r }
}

pub(in crate::ui) fn machine_run(words: impl Into<String>, m: Machine) -> TextRun {
    let role = m.role();
    let mut r = TextRun::new(words, role.size(), crate::theme::W1).tabular();
    r.leading = Some(role.line() / role.size());
    r.family = Face::Mono.family();
    r
}

/// One line of `words` in `role`, in `ink`.
pub fn text<M: 'static>(s: Scheme, words: impl Into<String>, role: Role, ink: Ink) -> View<M> {
    kestrel_ui::text(run(words, role, role.face()), rgba(ink.color(s)))
}

/// `text`, cut with "…" at the width it is laid out at (a row's title; never a section's or a
/// tile's name, whose container is sized for it).
pub fn text_cut<M: 'static>(s: Scheme, words: impl Into<String>, role: Role, ink: Ink) -> View<M> {
    kestrel_ui::text(
        run(words, role, role.face()).truncated(),
        rgba(ink.color(s)),
    )
}

/// `words` wrapped at `width` (between words, or inside one too long for a line) at the role's
/// one wrapped leading (`Role::para`).
pub fn paragraph<M: 'static>(
    s: Scheme,
    words: impl Into<String>,
    role: Role,
    ink: Ink,
    width: f32,
) -> View<M> {
    kestrel_ui::text(
        run(words, role, role.face()).wrapped(width, role.para() / role.size()),
        rgba(ink.color(s)),
    )
}

/// A number made by `ui::fmt` (its units, its narrow space, the 12/24 h choice): only that
/// module makes one, so a figure is always written the one way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Figure(String);

impl Figure {
    pub(in crate::ui) fn new(s: impl Into<String>) -> Figure {
        Figure(s.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A figure in `role`, always tabular: a changing value keeps its width, a column lines up
/// (§1.6), in the role's own face (never a change of face for numbers).
pub fn figures<M: 'static>(s: Scheme, f: &Figure, role: Role, ink: Ink) -> View<M> {
    kestrel_ui::text(
        run(f.as_str(), role, role.face()).tabular(),
        rgba(ink.color(s)),
    )
}

/// How wide `words` are at `role` (tabular: figures and words alike), so a slot can hold the
/// widest of what it will show. 0 before the fonts are read.
pub fn width_of(words: &str, role: Role) -> f32 {
    kestrel_scene::text::measure(&run(words, role, role.face()).tabular())
        .0
        .ceil()
}

/// `figures` held at the width of `widest` (the widest its format gives: `fmt::time_widest`,
/// "100%"), so a reading that changes never moves what is beside it (WORLD-UX #16). Before the
/// fonts are read the width is 0 and the figures take their own.
pub fn figures_held<M: 'static>(
    s: Scheme,
    f: &Figure,
    widest: &Figure,
    role: Role,
    ink: Ink,
) -> View<M> {
    let w = kestrel_scene::text::measure(&run(widest.as_str(), role, role.face()).tabular()).0;
    kestrel_ui::el()
        .min_w(w.ceil())
        .child(figures(s, f, role, ink))
}

/// Machine text (a hash, a path, a command, a key, an address) in `[look] mono`: the only way
/// to the monospace face.
pub fn machine<M: 'static>(s: Scheme, words: impl Into<String>, m: Machine, ink: Ink) -> View<M> {
    kestrel_ui::text(machine_run(words, m), rgba(ink.color(s)))
}

/// `machine`, cut with "…" at its width.
pub fn machine_cut<M: 'static>(
    s: Scheme,
    words: impl Into<String>,
    m: Machine,
    ink: Ink,
) -> View<M> {
    kestrel_ui::text(machine_run(words, m).truncated(), rgba(ink.color(s)))
}

/// `machine` wrapped at `width`, as written (a snippet, a command's output: its columns kept).
pub fn machine_paragraph<M: 'static>(
    s: Scheme,
    words: impl Into<String>,
    m: Machine,
    ink: Ink,
    width: f32,
) -> View<M> {
    let role = m.role();
    kestrel_ui::text(
        machine_run(words, m).wrapped(width, role.para() / role.size()),
        rgba(ink.color(s)),
    )
}

/// An icon sized by the text it sits with (§5: the box is that text's line, 14, 16, 20, 24, or
/// 40 for a surface's one glyph), centred in a square of its size. No accent: an "on" glyph is
/// a `mark`.
pub fn icon<M: 'static>(s: Scheme, i: Icon, role: Role, ink: Ink) -> View<M> {
    let px = role.icon();
    kestrel_ui::el()
        .size(px, px)
        .center()
        .child(kestrel_ui::text(glyph(i, px), rgba(ink.color(s))))
}

/// `i`'s glyph `px` tall, its line its em square (Material Symbols' 24 grid: the box's middle
/// is the icon's).
fn glyph(i: Icon, px: f32) -> TextRun {
    let mut r = TextRun::new(i.glyph().to_string(), px, 400);
    r.family = Some(crate::ui::icon::FAMILY.into());
    r.leading = Some(1.0);
    r
}

/// A mark's well: the icon's box plus room on each side (§5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Well {
    /// 24: a body icon and `Tight` round it (a result's mark).
    Small,
    /// 32: a body icon and `Related` round it (a Desk row's mark).
    Medium,
    /// 40: a `TitleL` icon and `Related` round it (a detail's head).
    Large,
}

impl Well {
    fn parts(self) -> (Role, Space) {
        match self {
            Well::Small => (Role::Body, Space::Tight),
            Well::Medium => (Role::Body, Space::Related),
            Well::Large => (Role::TitleL, Space::Related),
        }
    }

    pub fn px(self) -> f32 {
        let (role, room) = self.parts();
        role.icon() + 2.0 * room.px()
    }

    /// A standalone shape's radius by its height (§4): 24 → 6, 32 and 40 → 8.
    fn radius(self) -> f32 {
        match self {
            Well::Small => Height::Small.radius(),
            Well::Medium | Well::Large => Height::Control.radius(),
        }
    }
}

/// A thing's mark: its icon on a well. `On` is the accent's fill with its glyph on it; a state
/// colours the glyph on the quiet well; `Off` the quiet well with a secondary glyph.
pub fn mark<M: 'static>(s: Scheme, i: Icon, well: Well, m: Mark) -> View<M> {
    let (fill, glyph) = match m {
        Mark::On => (s.accent, Ink::OnAccent.color(s)),
        Mark::Off => (Mark::Off.color(s), Ink::Secondary.color(s)),
        state => (Mark::Off.color(s), state.color(s)),
    };
    let (role, _) = well.parts();
    kestrel_ui::el()
        .size(well.px(), well.px())
        .center()
        .radius(well.radius())
        .fill(rgba(fill))
        .child(kestrel_ui::text(self::glyph(i, role.icon()), rgba(glyph)))
}

/// A song's cover `size` across with corners `radius`: its picture, else the music note on
/// the quiet well, half the box across (a title's glyph at most) in secondary ink (as `mark`
/// draws an `Off` well). The
/// one fallback for every place a cover is shown (the bar, the island, the Desk's player, the
/// Now page, the lock): there were four, a raised square with a faint note, the quiet well
/// with the note at three sizes in three inks (CONSISTENCY-2026-12-16 A11).
pub fn cover<M: 'static>(
    s: Scheme,
    picture: Option<crate::ui::Picture>,
    size: f32,
    radius: f32,
) -> View<M> {
    match picture {
        Some(pic) => kestrel_ui::image(pic).size(size, size).radius(radius),
        None => kestrel_ui::el()
            .size(size, size)
            .center()
            .radius(radius)
            .fill(rgba(Mark::Off.color(s)))
            .child(kestrel_ui::text(
                self::glyph(
                    Icon::Music,
                    (size / 2.0).clamp(crate::theme::tok::ICON_XS, Role::TitleL.icon()),
                ),
                rgba(Ink::Secondary.color(s)),
            )),
    }
}

/// A recording's stop mark: a square (macOS's menu-bar stop; a dot read as status only, a
/// report 2026-11-28) in the recording colour, a little smaller than the glyphs beside it. The
/// one stop mark (the bar's privacy item, the island, the privacy panel's Stop): there were
/// three, at two corners and in two reds (CONSISTENCY-2026-12-16 B7).
pub fn stop_mark<M: 'static>() -> View<M> {
    const SIDE: f32 = 9.0;
    kestrel_ui::el()
        .size(SIDE, SIDE)
        .radius(crate::theme::tok::XXS)
        .fill(rgba(crate::theme::in_use::RECORDING))
}

/// A state too small for a glyph, as a dot after the words it marks (the workspace you are on,
/// in the overview's heading): `Related` across, round, in the mark's colour.
pub fn dot<M: 'static>(s: Scheme, m: Mark) -> View<M> {
    let d = Space::Related.px();
    kestrel_ui::el()
        .size(d, d)
        .radius(Shape::Pill.radius())
        .fill(rgba(m.color(s)))
}

/// A surface's column (DESIGN-SYSTEM §2.3): the one owner of where its content starts, so
/// every block of a surface starts at one edge. A row's fill spans the column from the
/// surface's inset (`side`); what a block shows (a mark, a label, a chip, a field, words
/// without a mark) starts at `edge` (the side and a row's sides); a row's words after its mark
/// start one indent in, at `lead` (the edge, the mark, `Inset`). Nothing in the column sets its
/// own sides: `column` places the blocks, and the kit's blocks (`line`, `heading`, `search`,
/// `chips`) carry the row's sides. The screen checks hold every surface to these x's
/// (`screens.rs`, `every_block_starts_on_its_columns_edges…`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Column {
    pub surface: Surface,
    /// A row's sides: `Inset` for regular rows, `Related` for a menu's dense ones (§2.2).
    pub sides: Space,
    /// What its rows lead with.
    pub mark: Lead,
}

/// What a column's rows lead with: a mark's well, or a bare glyph (a menu's).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lead {
    Well(Well),
    Glyph,
}

impl Lead {
    pub fn px(self) -> f32 {
        match self {
            Lead::Well(w) => w.px(),
            Lead::Glyph => Role::Body.icon(),
        }
    }
}

impl Column {
    /// The Desk and its pages: a sheet, regular rows led by a `Medium` well (a `Control` slot).
    pub const DESK: Column = Column {
        surface: Surface::Sheet,
        sides: Space::Inset,
        mark: Lead::Well(Well::Medium),
    };
    /// Command's results: a sheet, regular rows led by a `Small` well.
    pub const LIST: Column = Column {
        surface: Surface::Sheet,
        sides: Space::Inset,
        mark: Lead::Well(Well::Small),
    };
    /// A menu (power, tray, a row's actions): a sheet, dense rows led by a glyph.
    pub const MENU: Column = Column {
        surface: Surface::Sheet,
        sides: Space::Related,
        mark: Lead::Glyph,
    };

    /// Where a row's fill starts (the surface's inset).
    pub fn side(self) -> f32 {
        self.surface.inset().px()
    }

    /// Where every block's content starts.
    pub fn edge(self) -> f32 {
        self.side() + self.sides.px()
    }

    /// Where a row's words start after its mark.
    pub fn lead(self) -> f32 {
        self.edge() + self.mark.px() + Space::Inset.px()
    }

    /// The room a row's mark takes, holding `e` centred (a glyph in a mark's place), or empty:
    /// what follows starts at `lead`, so words under a row's words line up with them.
    pub fn slot<M: 'static>(self, e: Option<View<M>>) -> View<M> {
        kestrel_ui::el().w(self.mark.px()).center().children(e)
    }

    /// The column: its blocks one under another, the surface's inset on every side, so a row's
    /// fill (a hovered row, the keyboard's place) is concentric with the surface at its top and
    /// bottom as at its sides, and a list's last row never sits on the surface's edge (a
    /// report 2026-12-15: the Desk's Wi-Fi list ran to the sheet's bottom edge).
    pub fn of<M: 'static>(self, blocks: impl IntoIterator<Item = View<M>>) -> View<M> {
        stack(Space::None)
            .w_full()
            .inset(self.surface.inset(), self.surface.inset())
            .children(blocks)
    }

    /// The room its blocks have in a surface `h` tall: less its inset above and below (what
    /// scrolls in it scrolls inside the inset, its end on the surface's inset).
    pub fn room(self, h: f32) -> f32 {
        (h - 2.0 * self.side()).max(0.0)
    }

    /// A row of the column, `h` tall: across it, its sides the column's (so what it shows
    /// starts at `edge`), its mark and words `Inset` apart (so the words start at `lead`).
    pub fn line<M: 'static>(self, h: Height) -> View<M> {
        row(Space::Inset)
            .w_full()
            .tall(h)
            .inset(self.sides, Space::None)
            .center_cross()
    }

    /// A heading in the column: its name (`Label`) at the edge, what stands beside it at the
    /// end, `Control` tall. The one way a list's part is named (a section, "Saved", a kind).
    pub fn heading<M: 'static>(self, s: Scheme, name: &str, aside: Option<View<M>>) -> View<M> {
        self.line(Height::Control)
            .child(
                kestrel_ui::el()
                    .grow()
                    .child(text_cut(s, name, Role::Label, Ink::Secondary)),
            )
            .children(aside)
    }

    /// The search field as a block: the kit's field (a `Control` box with its outline and a
    /// quiet fill, the glyph inside it) across the column at its edge. `field` is the text
    /// field itself (`kestrel_ui::field`).
    pub fn search<M: 'static>(self, s: Scheme, field: View<M>) -> View<M> {
        self.line(Height::Row)
            .child(field_box(s, Icon::Search, field))
    }

    /// Chips (scopes, lengths, players) at the edge, `Related` apart, `Row` tall.
    pub fn chips<M: 'static>(self, chips: impl IntoIterator<Item = View<M>>) -> View<M> {
        row(Space::Related)
            .w_full()
            .tall(Height::Row)
            .inset(self.sides, Space::None)
            .center_cross()
            .children(chips)
    }
}

/// A text field's box (§4, §6): `Control` tall, its corners by its height, a quiet fill and
/// the outline a quiet control has, its glyph and the field inside, the field taking the rest.
pub fn field_box<M: 'static>(s: Scheme, i: Icon, field: View<M>) -> View<M> {
    use crate::theme::tok;
    row(Space::Related)
        .grow()
        .tall(Height::Control)
        .inset(Space::Related, Space::None)
        .center_cross()
        .shaped(Shape::Sized(Height::Control))
        .fill(rgba(s.ink.scale_alpha(tok::TONAL)))
        .border(tok::HAIR, rgba(s.ink.scale_alpha(tok::OUTLINE)))
        .child(icon(s, i, Role::Body, Ink::Tertiary))
        .child(field.grow())
}

/// A scope's chip (§13): its name, the character that picks it drawn faint after it (Command's
/// prefixes), how many it holds; `Small` tall, its corners by its height. The chosen one
/// `Chosen`'s neutral fill (never the accent), the others the outline a quiet control has, so
/// every chip starts where its box is drawn.
pub fn chip<M: 'static>(
    s: Scheme,
    name: &str,
    mark: Option<char>,
    count: Option<usize>,
    chosen: bool,
) -> View<M> {
    use crate::theme::tok;
    use crate::ui::control::Kind;
    let ink = if chosen { Ink::Primary } else { Ink::Secondary };
    let c = row(Space::Tight)
        .tall(Height::Small)
        .inset(Space::Related, Space::None)
        .center_cross()
        .shaped(Shape::Sized(Height::Small))
        .child(text(s, name, Role::Body, ink))
        .children(mark.map(|m| machine(s, m.to_string(), Machine::Caption, Ink::Tertiary)))
        .children(
            count.map(|n| figures(s, &crate::ui::fmt::count(n), Role::Caption, Ink::Tertiary)),
        );
    if chosen {
        crate::ui::core::kind(c, s, Kind::Chosen)
    } else {
        crate::ui::core::kind(c, s, Kind::Ghost)
            .border(tok::HAIR, rgba(s.ink.scale_alpha(tok::OUTLINE)))
    }
}

/// Children side by side, `gap` apart.
pub fn row<M: 'static>(gap: Space) -> View<M> {
    kestrel_ui::row().gap(gap.px())
}

/// Children one under another, `gap` apart.
pub fn stack<M: 'static>(gap: Space) -> View<M> {
    kestrel_ui::col().gap(gap.px())
}

/// Where a box's corners come from (§4): its surface, the surface it sits on, its own height,
/// or a capsule by meaning.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// The surface itself (a panel, a sheet, a card).
    Of(Surface),
    /// A row or card on that surface's inset: concentric with it.
    On(Surface),
    /// A standalone control this tall.
    Sized(Height),
    /// A capsule by meaning: a switch's or a level's track, the island.
    Pill,
}

impl Shape {
    pub fn radius(self) -> f32 {
        match self {
            Shape::Of(s) => s.radius(),
            Shape::On(s) => s.inner(),
            Shape::Sized(h) => h.radius(),
            Shape::Pill => crate::theme::tok::FULL,
        }
    }
}

/// The kit's measures on any box: the space scale, the heights, the widths and the shapes, in
/// place of the core's numbers (`El::{h, w, padding, radius}`).
pub trait Kit: Sized {
    /// `h` tall.
    fn tall(self, h: Height) -> Self;
    /// A surface's width.
    fn wide(self, w: Width) -> Self;
    /// Room inside, at its sides (`x`) and above and below (`y`).
    fn inset(self, x: Space, y: Space) -> Self;
    /// Its corners.
    fn shaped(self, shape: Shape) -> Self;
}

impl<S> Kit for El<S> {
    fn tall(self, h: Height) -> Self {
        self.h(h.px())
    }

    fn wide(self, w: Width) -> Self {
        self.w(w.px())
    }

    fn inset(self, x: Space, y: Space) -> Self {
        self.padding(x.px(), y.px())
    }

    fn shaped(self, shape: Shape) -> Self {
        self.radius(shape.radius())
    }
}

/// A section: its name (`Role::Label`, sentence case) and what stands beside it (a count, a
/// source, a button) on a `Control` heading, then its rows, a `Related` room under them.
/// Nothing when it has no rows: an empty section is not drawn (DESIGN-v2 §3, level 0).
/// Sections are parted by `sections`' rules; a panel never draws a heading by hand.
pub fn section<M: 'static>(
    s: Scheme,
    name: &str,
    aside: Option<View<M>>,
    rows: Vec<View<M>>,
) -> Option<View<M>> {
    if rows.is_empty() {
        return None;
    }
    let head = Column::DESK.heading(s, name, aside);
    Some(
        stack(Space::None)
            .w_full()
            .pad(0.0, 0.0, 0.0, Space::Related.px())
            .child(head)
            .children(rows),
    )
}

/// The sections that have something to show, one under another, a rule between each two.
pub fn sections<M: 'static>(
    s: Scheme,
    parts: impl IntoIterator<Item = Option<View<M>>>,
) -> View<M> {
    let mut out = stack(Space::None).w_full();
    for (i, part) in parts.into_iter().flatten().enumerate() {
        if i > 0 {
            out = out.child(crate::ui::core::rule(s));
        }
        out = out.child(part);
    }
    out
}

/// A plainly empty list: a faint glyph and no words (DESIGN.md principle 9), a section's room
/// above and below it. The one empty state: each surface once built its own, in three sizes.
pub fn empty<M: 'static>(s: Scheme, i: Icon) -> View<M> {
    stack(Space::Related)
        .w_full()
        .inset(Space::None, Space::Section)
        .center_cross()
        .child(icon(s, i, Role::TitleL, Ink::Tertiary))
}

/// A list that can't be had, or a wait of seconds the user would otherwise wonder about (checking
/// for updates, measuring a folder, scanning for networks): `empty`'s glyph, in the same place,
/// and why under it, so nothing moves when what was being read turns out empty. A read that
/// comes in a moment (the apps, the account, Hyprland's options) shows `empty`'s glyph alone,
/// as the system monitor does: words for a moment were a flash of text (a rule: no loading
/// words or sweeps; CONSISTENCY-2026-12-16 C3).
pub fn waiting<M: 'static>(s: Scheme, i: Icon, why: impl Into<String>) -> View<M> {
    empty(s, i).child(text(s, why, Role::Body, Ink::Secondary))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roles_set_the_system_s_ramp() {
        // Sizes 11/13/17/22/28/48 (ratio 1.3 above the body), Apple's line boxes, one leading
        // per role, two weights.
        let all = [
            Role::Caption,
            Role::Label,
            Role::Body,
            Role::BodyStrong,
            Role::Title,
            Role::TitleL,
            Role::Display,
            Role::DisplayL,
        ];
        let sizes: Vec<f32> = all.iter().map(|r| r.size()).collect();
        assert_eq!(
            sizes,
            [11.0, 11.0, 13.0, 13.0, 17.0, 22.0, 28.0, 48.0].to_vec()
        );
        for r in all {
            assert!(r.line() >= r.size() && r.para() >= r.line(), "{r:?}");
            assert!(
                [crate::theme::W1, crate::theme::W2].contains(&r.weight()),
                "{r:?}"
            );
            let t = run("12:30", r, r.face());
            assert_eq!(t.line_height(), r.line(), "{r:?}");
        }
        assert_eq!(Role::Body.para(), 20.0);
        assert_eq!(Role::Hero { screen: 1080 }.size(), 167.0);
        assert_eq!(Role::Hero { screen: 1080 }.line(), 167.0);
        // Tracking: the text curve to 22 px, the label opened, the display cut its own.
        assert!((Role::Caption.tracking() - 0.005).abs() < 0.001);
        assert!((Role::Title.tracking() + 0.013).abs() < 0.001);
        assert!((Role::TitleL.tracking() + 0.018).abs() < 0.001);
        assert_eq!(Role::Label.tracking(), 0.02);
        assert_eq!(Role::Display.tracking(), -0.01);
    }

    #[test]
    fn machine_text_is_untracked_and_tabular() {
        let r = machine_run("a1b2c3", Machine::Caption);
        assert_eq!((r.size, r.tracking, r.tabular), (11.0, 0.0, true));
        assert_eq!(r.family, Some(crate::theme::mono()));
    }

    #[test]
    fn wells_and_icons_come_from_the_text_they_sit_with() {
        assert_eq!(
            [Well::Small.px(), Well::Medium.px(), Well::Large.px()],
            [24.0, 32.0, 40.0]
        );
        let icons: Vec<f32> = [Role::Caption, Role::Body, Role::Title, Role::TitleL]
            .iter()
            .map(|r| r.icon())
            .collect();
        assert_eq!(icons, [14.0, 16.0, 20.0, 24.0].to_vec());
    }

    #[test]
    fn a_section_without_rows_is_not_drawn() {
        let s = Scheme::default();
        assert!(section::<()>(s, "Network", None, Vec::new()).is_none());
        assert!(section::<()>(s, "Network", None, vec![kestrel_ui::el()]).is_some());
    }
}
