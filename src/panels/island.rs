//! The dashboard the island and the clock open (one panel, not two: design call 2026-11-16): the
//! day, the weather and music when they have no pill of their own, and the month. Each section appears only when it has something to say.

use super::{calendar, media};
use crate::theme::tok;
use crate::theme::{self, Scheme, text};
use crate::ui::{self, Icon};

/// The dashboard on kestrel's own core: the same sections, each arriving in turn as the panel
/// opens (weather, what's playing, the month).
pub fn core_view(app: &crate::app::App) -> crate::ui::core::View {
    use crate::ui::core::section;
    use kestrel_ui::col;
    let s = app.scheme;
    let mut parts = Vec::new();
    if !app.config.bar.stands_alone("weather")
        && let Some(w) = &app.weather
    {
        parts.push(("weather", super::weather::now_core(app, w, s)));
    }
    if !app.config.bar.stands_alone("media")
        && let Some(p) = media::current(&app.panels.media, &app.media)
    {
        parts.push((
            "playing",
            playing_core(s, p, media::playing(&app.panels.media, p)),
        ));
    }
    parts.push((
        "month",
        kestrel_ui::el()
            .w_full()
            .padding(tok::PANEL_PAD, tok::PANEL_PAD)
            .child(calendar::month_core(&app.panels.calendar, app)),
    ));
    col()
        .w_full()
        .padding(tok::L, tok::L)
        .gap(tok::L)
        .children(parts.into_iter().map(|(key, e)| section(e, key)))
}

/// `playing` on the core.
fn playing_core(s: Scheme, p: &crate::services::mpris::Player, on: bool) -> crate::ui::core::View {
    use crate::app::Message as App;
    use crate::ui::control::Kind;
    use crate::ui::core::{self as k, send};
    use kestrel_ui::{col, el, row};
    let media = |m: media::Message| App::Panel(super::Message::Media(m));
    let bus = p.bus.clone();
    let button = |i: Icon, m: Option<App>, primary: bool| {
        let fg = if primary {
            s.on_accent
        } else if m.is_some() {
            s.ink
        } else {
            s.ink_faint
        };
        let b = k::kind(
            el().size(BUTTON, BUTTON)
                .center()
                .radius(tok::FULL)
                .child(k::icon(i, tok::ICON, fg)),
            s,
            if primary { Kind::Primary } else { Kind::Ghost },
        );
        match m {
            Some(m) => b.on_press(send(m)),
            None => b,
        }
    };
    // The cover, 48 px with 10 px corners; a quiet square if none.
    const ART: f32 = 48.0;
    const ART_ROUND: f32 = 10.0;
    const BUTTON: f32 = 32.0;
    // The words' room, as laid out below: the dashboard less its padding and this row's, the
    // cover, the three buttons and the gaps between them. It was 210, 30 px more than the
    // room, so a long title or artist ran under the previous button.
    let meta_w = super::PanelKind::Island.width()
        - 2.0 * tok::L
        - 2.0 * tok::PANEL_PAD
        - ART
        - 2.0 * tok::L
        - (3.0 * BUTTON + 2.0 * tok::XXS);
    // The title on up to two lines (the core draws one line per run).
    let title = ui::two_lines(&p.title, text::BODY, meta_w);
    let mut meta = col().grow().gap(tok::XXS).children(
        title
            .lines()
            .map(|l| k::label_w(l.to_string(), text::BODY, s.ink, theme::MEDIUM)),
    );
    if !p.artist.is_empty() {
        meta = meta.child(k::label(
            ui::fit(&p.artist, text::SMALL, meta_w),
            text::SMALL,
            s.ink_dim,
        ));
    }
    let art = media::art_pixmap(p, ART, ART_ROUND).map_or_else(
        || {
            // No cover: the music glyph on a quiet square, as the media panel.
            el().size(ART, ART)
                .radius(ART_ROUND)
                .fill(k::rgba(s.ink.scale_alpha(tok::FILL)))
                .center()
                .child(k::icon(Icon::Music, tok::ICON_M, s.ink_faint))
        },
        kestrel_ui::image,
    );
    el().w_full().padding(tok::PANEL_PAD, tok::PANEL_PAD).child(
        row()
            .w_full()
            .gap(tok::L)
            .center_cross()
            .child(art)
            .child(meta)
            .child(
                row()
                    .gap(tok::XXS)
                    .center_cross()
                    .child(button(
                        Icon::SkipBack,
                        p.can_prev
                            .then(|| media(media::Message::Previous(bus.clone()))),
                        false,
                    ))
                    .child(button(
                        if on { Icon::Pause } else { Icon::Play },
                        Some(media(media::Message::PlayPause(bus.clone()))),
                        true,
                    ))
                    .child(button(
                        Icon::SkipForward,
                        p.can_next.then(|| media(media::Message::Next(bus.clone()))),
                        false,
                    )),
            ),
    )
}
