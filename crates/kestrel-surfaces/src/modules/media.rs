//! Now playing: cover and title (in the pill styles, a round bubble); opens the Desk's Now, its
//! home. Notable while a player is there (something you started is playing); none, hidden.

#![deny(clippy::disallowed_methods)]

use super::kit::*;
use crate::theme::{Height, Ink, Role, Space};
use crate::ui::{self, Shape};

/// What a click opens: the Desk's Now (`Info::opens`).
pub const OPENS: Route = Route::Desk(desk::DeskPage::Now);

/// The title's room in the bar: cut there with an ellipsis, by its measured width.
const TITLE_MAX: f32 = 200.0;

pub fn level(bar: &Model<'_>, _o: &Screen<'_>) -> Level {
    // In the island instead (`BarConfig::stands_alone`), or nothing playing.
    if !bar.cx.config.bar.stands_alone("media") {
        return Level::Hidden;
    }
    let shown = if bar.cx.config.bar.style.floating() {
        bar.cx
            .media
            .main()
            .is_some_and(|p| !crate::panels::media::is_bare_browser(p))
    } else {
        bar.cx.media.main().is_some()
    };
    if shown { Level::Notable } else { Level::Hidden }
}

pub fn view(bar: &Model<'_>, o: &Screen<'_>, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    // Pill styles: the music is a round bubble (one thing, one circle).
    if bar.cx.config.bar.style.floating() {
        return super::island::bubble(bar, o, s).into_iter().collect();
    }
    let Some(p) = bar.cx.media.main() else {
        return Vec::new();
    };
    let active = super::control_on(bar, open, crate::panels::desk::DeskPage::Now);
    let ink = if p.playing {
        Ink::Primary
    } else {
        Ink::Secondary
    };
    // The cover as the glyph beside the title is (a body text's icon), its corners those of a
    // standalone shape that size.
    let cover = Role::Body.icon();
    let content = ui::row(Space::Related)
        .center_cross()
        .child(art(s, p, cover, Shape::Sized(Height::Key).radius(), 1.0))
        .child(ui::text(
            s,
            ui::fit(&p.title, Role::Body.size(), TITLE_MAX),
            Role::Body,
            ink,
        ));
    vec![chip(s, content, active).on_press(opens(OPENS, o.id))]
}
