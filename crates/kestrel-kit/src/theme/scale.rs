//! The space, height, width and shape scales as types (DESIGN-SYSTEM §2, §4, §16): the kit's
//! builders take these, so a step off the scale cannot be written.

/// The room between things, on a 4 px grid (§2.1). The space between unrelated things is at
/// least twice the space between related ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Space {
    None,
    /// 4: an icon and its own number; keycaps of one chord; a title and its own line.
    Tight,
    /// 8: items of one group (chips, a set's buttons, a table's cells); a dense row's inset.
    Related,
    /// 12: a surface's padding; a row's sides; an icon and its row's words.
    Inset,
    /// 16: two groups inside one section.
    Group,
    /// 24: two sections with no rule between them; the room above a page's first section.
    Section,
}

impl Space {
    pub const fn px(self) -> f32 {
        match self {
            Space::None => 0.0,
            Space::Tight => 4.0,
            Space::Related => 8.0,
            Space::Inset => 12.0,
            Space::Group => 16.0,
            Space::Section => 24.0,
        }
    }
}

/// A control's or row's height: a line box plus equal padding (§2.2). Five, and the keycap.
/// Two densities per surface, never mixed in one list: dense (`Control`) and regular (`Row`,
/// `Row2`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Height {
    /// 20: a keycap (a caption's 14 + 3 + 3).
    Key,
    /// 24: a small button, a pill button, a chip in a dense bar.
    Small,
    /// 32: a button, a field, a chip, a dense row (menus, action lists), a section's heading.
    Control,
    /// 40: a list row; the bar.
    Row,
    /// 48: a two-line row (a body over a caption, 2 between, 8 above and below).
    Row2,
    /// 56: the Command query; a sheet's head.
    Header,
}

impl Height {
    pub const fn px(self) -> f32 {
        match self {
            Height::Key => 20.0,
            Height::Small => 24.0,
            Height::Control => 32.0,
            Height::Row => 40.0,
            Height::Row2 => 48.0,
            Height::Header => 56.0,
        }
    }

    /// The radius of a standalone shape this tall (§4): up to 20 → 4, 24 → 6, from 32 → 8.
    /// A row on a surface takes the surface's inner radius instead (`Surface::inner`).
    pub fn radius(self) -> f32 {
        super::rounded(match self {
            Height::Key => 4.0,
            Height::Small => 6.0,
            Height::Control | Height::Row | Height::Row2 | Height::Header => 8.0,
        })
    }
}

/// A surface's width: a few fixed steps (Apple-style), each surface's content fitted to one
/// without cutting a name (§2.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Width {
    /// 320: a small menu (power, tray, privacy), an action menu.
    Menu,
    /// 400: a panel (the Desk).
    Panel,
    /// 560.
    Large,
    /// 860: Command, the wide ones.
    Wide,
    /// 1160: the file dialog (places, list, preview).
    Dialog,
}

impl Width {
    pub fn px(self) -> f32 {
        match self {
            Width::Menu => super::tok::PANEL_S,
            Width::Panel => super::tok::PANEL_M,
            Width::Large => super::tok::PANEL_L,
            Width::Wide => super::tok::PANEL_XL,
            Width::Dialog => super::tok::PANEL_DIALOG,
        }
    }
}

/// A surface that holds rows and cards. Its radius and inset make the radius of what sits on
/// it (§4, concentric: inner = outer − inset), never a hand-picked number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    /// 24 round, 12 in: a panel under the bar.
    Panel,
    /// 16 round, 8 in: a centred sheet (Command, the floating Desk, a menu).
    Sheet,
    /// 12 round, 8 in: a card on a panel.
    Card,
    /// 24 round, 16 in: a widget card standing alone (the lock's cards; iOS's widgets are
    /// about 22 round with 16 in).
    Widget,
}

impl Surface {
    /// Its padding.
    pub fn inset(self) -> Space {
        match self {
            Surface::Panel => Space::Inset,
            Surface::Widget => Space::Group,
            Surface::Sheet | Surface::Card => Space::Related,
        }
    }

    /// Its own radius, as drawn (`[look] radius` scales every radius alike).
    pub fn radius(self) -> f32 {
        super::rounded(self.design_radius())
    }

    /// The radius of a row or card on its inset: concentric with it (24 − 12 = 12 on a panel,
    /// 16 − 8 = 8 on a sheet, 12 − 8 = 4 on a card).
    pub fn inner(self) -> f32 {
        super::rounded(self.design_radius() - self.inset().px())
    }

    fn design_radius(self) -> f32 {
        match self {
            Surface::Panel | Surface::Widget => 24.0,
            Surface::Sheet => 16.0,
            Surface::Card => 12.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_radii_are_concentric_and_match_the_old_tokens() {
        use super::super::tok;
        assert_eq!(Surface::Panel.radius(), tok::R_PANEL());
        assert_eq!(Surface::Panel.inner(), tok::R_CARD());
        assert_eq!(Surface::Card.radius(), tok::R_CARD());
        assert_eq!(Surface::Card.inner(), tok::R_JOIN());
        assert_eq!(Surface::Sheet.radius(), tok::R_SHEET());
        assert_eq!(Surface::Sheet.inner(), tok::R_CONTROL());
        assert_eq!(Height::Key.radius(), 4.0);
        assert_eq!(Height::Small.radius(), tok::R_WELL());
        assert_eq!(Height::Row.radius(), tok::R_CONTROL());
    }

    #[test]
    fn heights_are_line_boxes_on_the_grid() {
        use super::super::text::Role;
        // A row's height is its text's line box plus equal padding from the space scale.
        assert_eq!(
            Height::Control.px(),
            Role::Body.line() + 2.0 * Space::Related.px()
        );
        assert_eq!(
            Height::Row.px(),
            Role::Body.line() + 2.0 * Space::Inset.px()
        );
        assert_eq!(
            Height::Row2.px(),
            Role::Body.line() + Role::Caption.line() + 2.0 + 2.0 * Space::Related.px()
        );
        for h in [
            Height::Key,
            Height::Small,
            Height::Control,
            Height::Row,
            Height::Row2,
            Height::Header,
        ] {
            assert_eq!(h.px() % 4.0, 0.0, "{h:?}");
        }
    }
}
