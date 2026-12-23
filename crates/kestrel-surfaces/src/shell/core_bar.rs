//! The bar on kestrel's own core (`kestrel_ui`, docs/design/CORE.md): the bar surface's view,
//! its lanes, styles and sections; each module draws its own items (`modules`, from the bar's
//! design language in `modules::kit`). Drawn on the bar's render thread (`render::Bars`). A
//! module that panics is switched off (`modules::items`); the rest keeps drawing. Its room comes
//! from the kit's scale (`Space`, `Height`); the few measures that are the bar's own geometry
//! (the surface, the lanes' margins, the island's room, a floating pill) are named where used.

#![deny(clippy::disallowed_methods)]

use crate::modules::Screen;
use crate::modules::items;
use crate::modules::kit::{Message, Outbox, PILL_H, PanelKind, Scheme, View, el, frost, row, tok};
use crate::shell::bar::PILL_MARGIN;
use crate::theme::{Height, Space};
use crate::ui::{self, Kit, Shape};

/// The island's key: its box is what it measures for what hangs from it (banners).
pub const ISLAND: &str = "island";

/// What this sync built already for what hangs from the bar (measured there, `app::sync_pass`):
/// taken by the bar that draws it, else built here.
#[derive(Default)]
pub struct Built {
    pub panel: Option<View>,
    pub banner: Option<View>,
    pub card: Option<View>,
}

/// What the bar's surface shows on one screen, as the shell decided it (`App::bar_view`): what
/// its modules see, the screen, what hangs from the bar (the panel, the island's banner and
/// card, already on their sheets: `shell::hang::on_bar`), and what the bar's own drawing needs
/// of the shell. The bar's view lays these out; it decides none of them.
pub struct Chrome<'a> {
    pub bar: crate::modules::Model<'a>,
    pub screen: Screen<'a>,
    /// The panel hung from the bar on this screen.
    pub hung: Option<View>,
    /// What hangs from the island (the banner, the island's card).
    pub sheets: Vec<View>,
    /// A fullscreen window is over this screen's bar.
    pub fullscreen: bool,
    /// The island's pop-up shows over that window (`App::chrome_pop_up`).
    pub pop_up: bool,
    /// The panel open on this screen.
    pub open: Option<PanelKind>,
    /// The frame's corners what hangs lies over (`App::covers`).
    pub covers: crate::shell::hang::Covers,
    /// A pop-up has the island (`App::island_taken`).
    pub taken: bool,
}

/// The bar surface's view, `w` × `h` (`shell::bar::view`).
#[expect(
    clippy::disallowed_methods,
    reason = "the bar's own geometry: the surface's size, the lanes' margins from the screen \
              frame, the island's resting room"
)]
pub fn view(c: Chrome<'_>, w: f32, h: f32) -> View {
    let Chrome {
        bar,
        screen: o,
        hung,
        sheets,
        fullscreen,
        pop_up,
        open,
        covers,
        taken,
    } = c;
    let s = bar.cx.scheme;
    let config = bar.cx.config;
    // Over a fullscreen window the bar is not there (it was under the window); a panel hung
    // from it still shows, at its place.
    if fullscreen {
        // The island's pop-up over the window, at the island's place (`App::chrome_pop_up`).
        let over = pop_up
            .then(|| crate::modules::island::over_fullscreen_view(&bar, w))
            .flatten();
        return el().size(w, h).children(over).children(hung);
    }
    let t = bar.cx.frame.thickness;
    let pills = config.bar.style.floating();
    let mut root = el().size(w, h);
    // While a panel or menu is open, a click on the bar anywhere but a button closes it.
    let mut ground = el().layer();
    if open.is_some() {
        ground = ground
            .on_press(crate::ui::core::send(Message::Close))
            .on_right_press(crate::ui::core::send(Message::Close));
    }
    // The full style's band and the frame's inner corners under it, in the one material of the
    // frame and what hangs from it (`App::card_look`): black, or the glass tint with the
    // compositor's blur behind exactly its shapes. A corner a hung panel lies over is its
    // (`shell::hang`): drawn twice, the glass would be a darker corner.
    if !pills {
        let g = crate::theme::material::shell(s);
        let (fill, frosted) = ([g.fill.r, g.fill.g, g.fill.b, g.fill.a], g.blur);
        let glass = |e: View| if frosted { e.blur() } else { e };
        ground = ground.child(glass(el().layer().key("band").tall(Height::Row).fill(fill)));
        let r = bar.cx.frame.radius;
        if r > 0.0 {
            ground = ground
                .children((!covers.top_left).then(|| {
                    glass(
                        kestrel_ui::fillet(kestrel_scene::Corner::TopLeft, r, fill)
                            .layer()
                            .key("corner-l")
                            .at(t, tok::BAR),
                    )
                }))
                .children((!covers.top_right).then(|| {
                    glass(
                        kestrel_ui::fillet(kestrel_scene::Corner::TopRight, r, fill)
                            .layer()
                            .key("corner-r")
                            .at(w - t - r, tok::BAR),
                    )
                }));
        }
    }
    // The bar's empty left half turns the wheel into brightness, as ii's and p3dro's bars do:
    // brightness has no item in the bar, so this is its one wheel there. The volume has one
    // wheel path, its own item's (`modules::volume`): the empty right half was a second one,
    // stepping by another rule (DESIGN-SYSTEM §10 #2, §13).
    let brightness =
        el().key("brightness")
            .grow()
            .tall(Height::Row)
            .on_scroll(move |b: &mut Outbox, wheel| {
                let l = crate::modules::kit::lines(wheel);
                if l != 0.0 {
                    b.messages
                        .push(Message::Run(crate::api::Command::Brightness(if l > 0.0 {
                            5.0
                        } else {
                            -5.0
                        })));
                }
            });
    ground = ground.child(
        row()
            .key("wheel")
            .w_full()
            .child(brightness)
            .child(el().key("rest").grow().tall(Height::Row)),
    );
    root = root.child(ground.key("ground"));
    // The time sits at the exact centre of the screen, always: the centre items listed before
    // it line up to its left, the ones after to its right (the island, else a clock).
    // This screen's own sections where `[bar.screens]` names it.
    let [left, center, right] = config.bar.sections(o.name);
    let anchor = center
        .iter()
        .position(|m| m == "island")
        .or_else(|| center.iter().position(|m| m == "clock"));
    // The full style's items stand a related step in from the screen frame's edge.
    let margin = if pills {
        PILL_MARGIN
    } else {
        t + Space::Related.px()
    };
    let lane = |e: View, key: &str| {
        row()
            .layer()
            .key(key)
            .tall(Height::Row)
            .padding(margin, 0.0)
            .center_cross()
            .child(e)
    };
    let sides = row()
        .w_full()
        .center_cross()
        .child(
            row()
                .grow()
                .center_cross()
                .child(section(left, &bar, &o, s, open, pills, "l")),
        )
        .child(
            row()
                .grow()
                .center_cross()
                .end()
                .child(section(right, &bar, &o, s, open, pills, "r")),
        );
    // While a pop-up has the island it keeps at least its resting room, centred in it, so a
    // moment that fits (most do: a device, Caps Lock) moves nothing beside it; one wider (the
    // volume) widens the room and what is beside it moves outward, and back after: as the
    // iPhone's status bar, whose icons stay put unless the Dynamic Island grows over them.
    let slot = |e: View| {
        let r = row().key("slot").center().center_cross().child(e);
        if taken && o.island_rest > 0.0 {
            r.min_w(o.island_rest + 2.0 * Space::Inset.px())
        } else {
            r
        }
    };
    // What hangs from the island (its card, a banner) hangs under the bar in every style
    // (`shell::hang::from_island`): nothing beside the island leaves or moves for it.
    let middle = match anchor {
        Some(i) => ui::row(Space::Related)
            .w_full()
            .center_cross()
            .child(
                row()
                    .key("before")
                    .grow()
                    .center_cross()
                    .end()
                    .child(section(&center[..i], &bar, &o, s, open, pills, "cb")),
            )
            .child(slot(section(
                &center[i..=i],
                &bar,
                &o,
                s,
                open,
                pills,
                "ca",
            )))
            .child(row().key("after").grow().center_cross().child(section(
                &center[i + 1..],
                &bar,
                &o,
                s,
                open,
                pills,
                "cf",
            ))),
        None => row()
            .w_full()
            .center()
            .child(section(center, &bar, &o, s, open, pills, "c")),
    };
    root.child(lane(sides, "sides"))
        .child(lane(middle, "middle"))
        .children(sheets)
        .children(hung)
}

/// One bar section (`shell::bar::section`): its modules' items in order. Full style: a plain
/// row. Bubbles: a bubble per module, neighbours of one `[bar] groups` entry sharing one. The
/// island is always its own bubble.
fn section(
    ids: &[String],
    bar: &crate::modules::Model<'_>,
    o: &Screen<'_>,
    s: Scheme,
    open: Option<PanelKind>,
    pills: bool,
    key: &str,
) -> View {
    let screen = *o;
    if !pills {
        return ui::row(Space::Tight).key(key).center_cross().children(
            ids.iter()
                .flat_map(|id| with_actions(id, bar, o, items(id, bar, &screen, s, open))),
        );
    }
    // Each shape's modules: one per module, or per `[bar] groups` entry.
    let mut shapes: Vec<(String, bool, Vec<View>)> = Vec::new();
    let mut last: Option<usize> = None;
    for id in ids {
        let island = id == "island";
        let its = with_actions(id, bar, o, items(id, bar, &screen, s, open));
        // Each button keyed by its module and place, so one coming or going beside it (a tray
        // icon) never makes another take over its neighbour's layer: unkeyed, they were
        // matched by position and took each other's glyphs.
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
        let group = bar.cx.config.bar.group_of(id);
        let joins = !island
            && shapes.last().is_some_and(|(_, i, _)| !i)
            && group.is_some()
            && group == last;
        match shapes.last_mut() {
            Some((_, _, g)) if joins => g.extend(its),
            _ => shapes.push((id.clone(), island, its)),
        }
        last = if island { None } else { group };
    }
    ui::row(Space::Related)
        .key(key)
        .center_cross()
        .children(shapes.into_iter().map(|(id, island, its)| {
            // The island is that pill itself, edge to edge, and frosts itself.
            if island {
                return its.into_iter().next().unwrap_or_else(el);
            }
            frost(
                bar.cx.scheme,
                pill(ui::row(Space::Tight).key(format!("pill-{id}")), its),
                Shape::Pill.radius(),
            )
        }))
}

/// A pill's inset around its buttons: the same on every side.
const PILL_INSET: f32 = (PILL_H - tok::BAR_ITEM) / 2.0;

/// A floating pill holding `its` buttons: the pill's height, its buttons the same distance from
/// its edge on all sides, so one button alone is a circle, never an egg; what it holds never
/// shows past its edge.
#[expect(
    clippy::disallowed_methods,
    reason = "a floating pill (modules::kit::PILL_H, one measure with the island's and the keys' \
              pills) and its inset round the bar's buttons"
)]
fn pill(r: View, its: Vec<View>) -> View {
    r.h(PILL_H)
        .padding(PILL_INSET, 0.0)
        .center_cross()
        .clip()
        .children(its)
}

/// A module's items with its mouse actions around them: its menu on a right click
/// (`modules::actions_of`: the item's own actions, never acted on by the click itself), or what
/// `[modules.<id>]` configures (a right or middle click, the wheel) where its buttons do not
/// take them.
fn with_actions(
    id: &str,
    bar: &crate::modules::Model<'_>,
    o: &Screen<'_>,
    items: Vec<View>,
) -> Vec<View> {
    let m = bar.cx.config.modules.get(id);
    let configured = m.is_some_and(|m| {
        m.right.is_some() || m.middle.is_some() || m.scroll_up.is_some() || m.scroll_down.is_some()
    });
    // The item's own id, for its menu's route.
    let menu = crate::modules::MODULES
        .iter()
        .find(|i| i.id == id)
        .map(|i| i.id)
        .filter(|id| !crate::modules::actions_of(id, &bar.cx).is_empty());
    if items.is_empty() || (!configured && menu.is_none()) {
        return items;
    }
    let mut area = ui::row(Space::Tight)
        .key(format!("actions-{id}"))
        .center_cross()
        .children(items);
    match m.and_then(|m| m.right.clone()) {
        Some(c) => area = area.on_right_press(move |b: &mut Outbox| b.messages.push(action(&c))),
        None => {
            if let Some(menu) = menu {
                area = area.on_right_press(crate::modules::kit::opens(
                    crate::panels::registry::Route::Menu(menu),
                    o.id,
                ));
            }
        }
    }
    if let Some(c) = m.and_then(|m| m.middle.clone()) {
        area = area.on_middle_press(move |b: &mut Outbox| b.messages.push(action(&c)));
    }
    if let Some(m) = m.filter(|m| m.scroll_up.is_some() || m.scroll_down.is_some()) {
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
