//! The bar on kestrel's own core (`kestrel_ui`, docs/design/CORE.md): the bar surface's view,
//! its lanes, styles and sections; each module draws its own items (`modules`, from the bar's
//! design language in `modules::kit`). Drawn and animated on the bar's render thread
//! (`render::Bars`): the island's growth and the workspace circle's stretch are springs there,
//! not steps of the UI thread. A module that panics is switched off (`modules::items`); the rest
//! keeps drawing.

use crate::modules::items;
use crate::modules::kit::{
    App, Message, Outbox, Output, PILL_H, PanelKind, Scheme, View, el, frost, rgba, row, spring,
    tok, with_motion,
};
use crate::shell::bar::PILL_MARGIN;

/// The island's key: its box is what it measures for what grows out of it (banners).
pub const ISLAND: &str = "island";

/// The bar surface's view on output `o`, `w` × `h` (`shell::bar::view`).
pub fn view(app: &App, o: &Output, w: f32, h: f32) -> View {
    let s = app.scheme;
    let t = app.frame().thickness;
    let pills = app.config.bar.style.floating();
    let panel = app.panel.as_ref().filter(|p| p.output == o.id);
    let open = panel.filter(|p| p.open).map(|p| p.kind);
    let mut root = el().size(w, h);
    // While a panel or menu is open, a click on the bar anywhere but a button closes it.
    let mut ground = el().layer();
    if panel.is_some_and(|p| p.open) {
        ground = ground
            .on_press(crate::ui::core::send(Message::Close))
            .on_right_press(crate::ui::core::send(Message::Close));
    }
    // The full style's band: frosted, the compositor's blur and its tint under it (no fill of
    // its own); on black, the band and the frame's inner corners under it.
    if !pills {
        let band = el().layer().key("band").h(tok::BAR);
        if app.config.material == crate::config::Material::Frosted {
            ground = ground.child(
                band.blur()
                    .fill(rgba(s.base.scale_alpha(tok::GLASS * s.opacity))),
            );
        } else {
            let fill = rgba(s.base);
            ground = ground.child(band.fill(fill));
            let r = app.frame().radius;
            if r > 0.0 {
                ground = ground
                    .child(
                        kestrel_ui::fillet(kestrel_scene::Corner::TopLeft, r, fill)
                            .layer()
                            .key("corner-l")
                            .at(t, tok::BAR),
                    )
                    .child(
                        kestrel_ui::fillet(kestrel_scene::Corner::TopRight, r, fill)
                            .layer()
                            .key("corner-r")
                            .at(w - t - r, tok::BAR),
                    );
            }
        }
    }
    // The bar's empty halves turn the wheel into brightness (left) and volume (right), as ii's
    // and p3dro's bars do: the whole bar is a place to adjust without aiming at a button.
    let half = |key: &str, cmd: [&'static str; 2]| {
        el().key(key.to_string())
            .grow()
            .h(tok::BAR)
            .on_scroll(move |b: &mut Outbox, wheel| {
                let l = crate::modules::kit::lines(wheel);
                if l != 0.0 {
                    b.messages.push(Message::Ipc(
                        (if l > 0.0 { cmd[0] } else { cmd[1] }).to_string(),
                    ));
                }
            })
    };
    ground = ground.child(
        row()
            .key("wheel")
            .w_full()
            .child(half("brightness", ["brightness +5", "brightness -5"]))
            .child(half("volume", ["volume up", "volume down"])),
    );
    root = root.child(ground.key("ground"));
    // The time sits at the exact centre of the screen, always: the centre items listed before
    // it line up to its left, the ones after to its right (the island, else a clock).
    let center = &app.config.bar.center;
    let anchor = center
        .iter()
        .position(|m| m == "island")
        .or_else(|| center.iter().position(|m| m == "clock"));
    let margin = if pills { PILL_MARGIN } else { t + 6.0 };
    let lane = |e: View, key: &str| {
        row()
            .layer()
            .key(key)
            .h(tok::BAR)
            .padding(margin, 0.0)
            .center_cross()
            .child(e)
    };
    let sides = row()
        .w_full()
        .center_cross()
        .child(row().grow().center_cross().child(section(
            &app.config.bar.left,
            app,
            o,
            s,
            open,
            pills,
            "l",
        )))
        .child(row().grow().center_cross().end().child(section(
            &app.config.bar.right,
            app,
            o,
            s,
            open,
            pills,
            "r",
        )));
    // While a pop-up or a flash has the island it keeps at least its resting room, centred in
    // it, so a moment that fits (most do: a recording, a screenshot, something copied, Caps
    // Lock) moves nothing beside it; one wider (the volume) widens the room and what is beside
    // it glides outward with the island's edge on the island's own spring, whole and frosted,
    // and back with it after: as the iPhone's status bar, whose icons stay put unless the
    // Dynamic Island grows over them. Neighbours that faded out for every moment lost their
    // frost while fading (a compositor blurs a region wholly or not at all) and washed the
    // centre of the bar out for a few frames (recordings 2026-11-26); jumping, they moved
    // against the island (2026-11-24).
    let taken = crate::modules::island::taken(app);
    // Stepped back only while the island's card lies over the bar (it grows down and out over
    // its neighbours; half covered, they showed cut off at its edge: 2026-11-24), not for a
    // moment in the island itself.
    // A notification's banner grows out of the island too, wider than it, over its neighbours:
    // they step back for it as for the island's own card (left in place, they showed around
    // its edges: a report 2026-11-28).
    let card = (app.osd_expanded && app.expandable())
        || (crate::modules::island::hosts_osd(app) && app.osd_card.is_some())
        || (app.banner.is_some() && app.config.bar.contains("island"));
    let covered = card && app.panel.as_ref().is_none_or(|p| !p.open);
    // The island's shape springs (`modules::island::morph`), and what is placed by it rides
    // the same spring, all of it: its room, the rows beside it and what they hold, so its
    // edges and its neighbours move as one and nothing jumps while an edge glides (a parent
    // placed at once under a child that springs moved the island's edge in a jump, then a
    // glide). With motion off, all of it at once.
    let morph = crate::modules::island::morph();
    let slot = |e: View| {
        let r = row()
            .key("slot")
            .center()
            .center_cross()
            .child(with_motion(e, morph));
        let r = with_motion(r, morph);
        if taken && o.island_rest > 0.0 {
            r.min_w(o.island_rest + 2.0 * tok::L)
        } else {
            r
        }
    };
    // Under the island's card, what is beside it leaves the view (shrinking and fading as the
    // card grows, back the same way once it has landed), drifting away from the island as it
    // goes (`side`: -1 before it, 1 after).
    let follow = |e: View, side: f32| -> Option<View> {
        if covered {
            return None;
        }
        Some(match morph {
            Some(m) => {
                let secs = |t: f32| std::time::Duration::from_secs_f32(crate::motion::secs(t));
                e.motion(m)
                    .away(kestrel_ui::Away::FADE.scale(0.85))
                    .exit(kestrel_ui::Away::FADE.scale(0.85).slide(side * tok::L))
                    .leave(kestrel_ui::Motion::EaseOut(secs(tok::MORPH_IN)))
                    .enter(
                        kestrel_ui::Motion::EaseOut(secs(tok::MORPH_IN))
                            .after(secs(tok::MORPH_BACK)),
                    )
            }
            None => e.snap_box(),
        })
    };
    let beside = |e: View| with_motion(e, morph);
    let middle = match anchor {
        Some(i) => row()
            .w_full()
            .gap(tok::S)
            .center_cross()
            .child(beside(
                row()
                    .key("before")
                    .grow()
                    .center_cross()
                    .end()
                    .children(follow(
                        section(&center[..i], app, o, s, open, pills, "cb"),
                        -1.0,
                    )),
            ))
            .child(slot(section(&center[i..=i], app, o, s, open, pills, "ca")))
            .child(beside(row().key("after").grow().center_cross().children(
                follow(section(&center[i + 1..], app, o, s, open, pills, "cf"), 1.0),
            ))),
        None => row()
            .w_full()
            .center()
            .child(section(center, app, o, s, open, pills, "c")),
    };
    root.child(lane(sides, "sides"))
        .child(lane(middle, "middle"))
}

/// One bar section (`shell::bar::section`): its modules' items in order. Full style: a plain
/// row. Pills: the section is one floating pill. Bubbles: a bubble per module, neighbours of one
/// `[bar] groups` entry sharing one. The island is always its own pill. The centre's pills spring
/// to their places as the island beside them grows, so they move together.
fn section(
    ids: &[String],
    app: &App,
    o: &Output,
    s: Scheme,
    open: Option<PanelKind>,
    pills: bool,
    key: &str,
) -> View {
    // The bar's sides ride the island's spring: a bubble growing or shrinking (the privacy
    // indicator gaining a glyph, a bubble coming) moves the section and every bubble in it on
    // the same spring, so the section's place and each bubble's place in it cancel out and
    // the bubbles that did not change stand perfectly still while the one that did changes
    // smoothly. Placed at once, a bubble's edge jumped while its width sprang. The centre
    // has its own (`core_bar::view`).
    let row_motion: Option<kestrel_ui::Motion> = if key == "l" || key == "r" {
        crate::modules::island::morph()
    } else {
        None
    };
    if !pills {
        return with_motion(
            row().key(key).gap(tok::XS).center_cross().children(
                ids.iter()
                    .flat_map(|id| with_actions(id, app, items(id, app, o, s, open))),
            ),
            row_motion,
        );
    }
    let bubbles = app.config.bar.style == crate::config::BarStyle::Bubbles;
    // Each shape's modules: one for the whole section (pills), or per module and group.
    let mut shapes: Vec<(String, bool, Vec<View>)> = Vec::new();
    let mut last: Option<usize> = None;
    for id in ids {
        let island = id == "island";
        let its = with_actions(id, app, items(id, app, o, s, open));
        // Each button keyed by its module and place, so one coming or going beside it (a tray
        // icon sliding out) never makes another take over its neighbour's layer: unkeyed,
        // they were matched by position and morphed into each other's glyphs.
        let its: Vec<View> = its
            .into_iter()
            .enumerate()
            .map(|(n, e)| {
                if e.has_key() || island {
                    e
                } else {
                    e.key(format!("{id}-{n}"))
                }
            })
            .collect();
        if its.is_empty() {
            continue;
        }
        let group = app.config.bar.group_of(id);
        let joins = !island
            && shapes.last().is_some_and(|(_, i, _)| !i)
            && (!bubbles || (group.is_some() && group == last));
        match shapes.last_mut() {
            Some((_, _, g)) if joins => g.extend(its),
            _ => shapes.push((id.clone(), island, its)),
        }
        last = if island { None } else { group };
    }
    let shaped = row()
        .key(key)
        .gap(tok::S)
        .center_cross()
        .children(shapes.into_iter().map(|(id, island, its)| {
            // The island is that pill itself, edge to edge, and frosts itself (it springs to
            // its width, and its frost with it).
            if island {
                return its.into_iter().next().unwrap_or_else(el);
            }
            // Every other shape keeps its buttons the same distance from its edge on all
            // sides, so one button alone is a circle, never an egg.
            sided(
                row_motion,
                appears(
                    app,
                    frost(
                        app,
                        row()
                            .key(format!("pill-{id}"))
                            .h(PILL_H)
                            .padding(PILL_INSET, 0.0)
                            .gap(tok::XS)
                            .center_cross()
                            // What it holds never shows past its edge while it springs
                            // (the island's rule: the shape reveals its content).
                            .clip()
                            .children(its.into_iter().map(|e| inside(row_motion, e))),
                        PILL_H / 2.0,
                    ),
                ),
            )
        }));
    with_motion(shaped, row_motion)
}

/// A button inside a side bubble: on the bubble's own spring, so as the bubble grows or
/// shrinks every button in it moves with its edge and the ones that did not change stand still
/// (placed at once, they sat at their new places while the bubble was still growing, past its
/// edges and over the next bubble); one coming fades in once the bubble is opening and one going
/// fades out quickly, as the island's content does (`island::part`). Its tones (a hover) keep
/// the motion they had.
fn inside(m: Option<kestrel_ui::Motion>, e: View) -> View {
    let Some(m) = m else {
        return e;
    };
    let tones = e
        .tone_motion()
        .unwrap_or(kestrel_ui::Motion::EaseOut(std::time::Duration::ZERO));
    let e = e.motion(m).tones(tones);
    if e.has_away() {
        return e;
    }
    let secs = |t: f32| std::time::Duration::from_secs_f32(crate::motion::secs(t));
    e.away(kestrel_ui::Away::FADE)
        .enter(kestrel_ui::Motion::EaseOut(secs(tok::MORPH_IN)).after(secs(tok::MORPH_WAIT)))
        .leave(kestrel_ui::Motion::EaseOut(secs(tok::MORPH_OUT)))
}

/// A side bubble on its section's spring (`section`); its tones still change at once.
fn sided(m: Option<kestrel_ui::Motion>, e: View) -> View {
    match m {
        Some(m) => e
            .motion(m)
            .tones(kestrel_ui::Motion::EaseOut(std::time::Duration::ZERO)),
        None => e,
    }
}

/// How a bubble on the bar comes and goes (the privacy indicator, the music, the AirPods, a
/// tray that fills): it grows in from its centre, whole and frosted, and shrinks back out
/// faster, as iOS's status indicators and Android's privacy chip do; what is on the bar at
/// start is there at once. Something appearing in the bar at once read as a pop; one shape
/// growing inside another (the old privacy capsule) as two.
pub(crate) fn appears(app: &App, e: View) -> View {
    if app.born.elapsed() < std::time::Duration::from_millis(1500) {
        return e;
    }
    let Some(grow) = spring(tok::SPRING_MORPH) else {
        return e;
    };
    // Out on the short fade, as `symbol` goes: exits run faster than entries.
    let out = std::time::Duration::from_secs_f32(crate::motion::secs(tok::MORPH_OUT));
    e.away(kestrel_ui::Away {
        opacity: 1.0,
        ..kestrel_ui::Away::FADE.scale(0.4)
    })
    .exit(kestrel_ui::Away::FADE.scale(0.6))
    .enter(grow)
    .leave(kestrel_ui::Motion::EaseOut(out))
}

/// A pill's inset around its buttons: the same on every side.
const PILL_INSET: f32 = (tok::BAR - 6.0 - tok::BAR_ITEM) / 2.0;

/// A module's items with its configured mouse actions (`[modules.<id>]`) around them: a right
/// or middle click or the wheel its buttons do not take reaches these.
fn with_actions(id: &str, app: &App, items: Vec<View>) -> Vec<View> {
    let Some(m) = app.config.modules.get(id) else {
        return items;
    };
    if items.is_empty()
        || (m.right.is_none() && m.middle.is_none() && m.scroll_up.is_none())
            && m.scroll_down.is_none()
    {
        return items;
    }
    let mut area = row()
        .key(format!("actions-{id}"))
        .gap(tok::XS)
        .center_cross()
        .children(items);
    if let Some(c) = m.right.clone() {
        area = area.on_right_press(move |b: &mut Outbox| b.messages.push(action(&c)));
    }
    if let Some(c) = m.middle.clone() {
        area = area.on_middle_press(move |b: &mut Outbox| b.messages.push(action(&c)));
    }
    if m.scroll_up.is_some() || m.scroll_down.is_some() {
        let (up, down) = (m.scroll_up.clone(), m.scroll_down.clone());
        area = area.on_scroll(move |b: &mut Outbox, w| {
            let y = match w {
                kestrel_ui::Wheel::Lines(y) | kestrel_ui::Wheel::Pixels(y) => y,
            };
            let c = if y > 0.0 {
                up.as_ref()
            } else if y < 0.0 {
                down.as_ref()
            } else {
                None
            };
            if let Some(c) = c {
                b.messages.push(action(c));
            }
        });
    }
    vec![area]
}

/// The message for a configured action: kestrel's own command, or a program to run.
fn action(cmd: &str) -> Message {
    match cmd.strip_prefix("kestrel:") {
        Some(c) => Message::Ipc(c.trim().to_string()),
        None => Message::Dispatch(crate::services::compositor::Action::Exec(String::from(cmd))),
    }
}
