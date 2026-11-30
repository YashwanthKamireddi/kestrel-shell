//! Commit: a laid-out view turned into scene operations, differences only (rune
//! `runtime/commit.rs`, simplified). Each element is one scene layer, a child of the layer of
//! the element it sits in and placed relative to it (as CALayer and GPUI nest them), so a box
//! that moves or fades carries what it holds, and a clipping box clips it. An element matched
//! by its identity (`Id`: its parent's, then its key or its place) keeps its layer, and a changed place, size, colour or opacity is sent as a
//! target with the element's motion, so it animates on the render thread. Elements are matched
//! by key (React's and GPUI's reconciliation): one added or gone is created or removed alone,
//! and a parent whose children changed order is restacked, so its siblings keep their layers
//! and whatever motion they are in.

//
// Input is asked here only through its owners' methods (`input/*`): what is held, under the
// pointer, keyed, swiped; where a field's caret goes; who has the keyboard after the commit.

// The compiler's own hasher (see `ui.rs`).
use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};
use std::sync::Arc;

use kestrel_scene::text::TextRun;
use kestrel_scene::tiny_skia::Pixmap;
use kestrel_scene::{Content, LayerId, Motion, Op, Prop, Rect, Transaction};

use crate::el::{Away, El, Ripple};
use crate::id::{Id, Name};
use crate::ui::{Placed, Target, Ui};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Group,
    Rect,
    Rounded,
    Text,
    Image,
    Ring,
    Fillet,
    Shape,
}

/// How an element looks: what a commit compares.
#[derive(Clone)]
pub(crate) struct Look {
    kind: Kind,
    clip: bool,
    centred: bool,
    blur: bool,
    /// Its fill's colour at the bottom (`El::gradient`); set when made, a change remakes it.
    gradient: Option<kestrel_scene::Gradient>,
    /// Relative to the box of the element it sits in.
    pub(crate) rect: Rect,
    fill: [f32; 4],
    radius: [f32; 4],
    /// Its size about its centre (pressed in, lifted, or 1).
    scale: f32,
    /// Its drop shadow: blur, fall, alpha.
    shadow: (f32, f32, f32),
    /// While held, the press its ripple spreads from: (serial, where in its own coordinates,
    /// how far to its farthest corner).
    press: Option<(u64, f32, f32, f32)>,
    border: (f32, [f32; 4]),
    opacity: f32,
    /// Breathing at `opacity`, if so.
    pulse: Option<Motion>,
    /// The keyboard is on it.
    keyed: bool,
    /// It is held down.
    held: bool,
    /// Its edges spring on their own (lead, trail), if so.
    stretch: Option<(Motion, Motion)>,
    /// Its box changes at once, whatever its motion (`El::snap_box`).
    snap_box: bool,
    /// Moved by a swipe: following the pointer, or let go flying out.
    swiped: bool,
    text: Option<Arc<TextRun>>,
    image: Option<Arc<Pixmap>>,
    ring: Option<kestrel_scene::Ring>,
    fillet: Option<kestrel_scene::Corner>,
    shape: Option<kestrel_scene::Shape>,
    rotation: f32,
    shape_motion: Option<Motion>,
    kick: Option<crate::el::Kick>,
}

/// An element as last committed: its layer and its look, and where it is in the tree (for its
/// readable path and for what is inside it).
pub(crate) struct Mounted {
    /// The element it sits in (none: the view's root).
    pub(crate) up: Option<Id>,
    /// Its name under it (`Ui::path`).
    pub(crate) name: Name,
    pub(crate) layer: LayerId,
    /// The layer it is inside (none: a root of the surface).
    parent: Option<LayerId>,
    pub(crate) look: Look,
    /// How it leaves, if it plays out leaving.
    away: Option<(Away, Motion)>,
}

const CLEAR: [f32; 4] = [0.0; 4];

/// Where `a` and `b` overlap (an empty box when they do not).
fn meet(a: Rect, b: Rect) -> Rect {
    let (x0, y0) = (a.x.max(b.x), a.y.max(b.y));
    let (x1, y1) = ((a.x + a.w).min(b.x + b.w), (a.y + a.h).min(b.y + b.h));
    Rect::new(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0))
}

fn kind_of<S>(e: &El<S>) -> Kind {
    if e.text.is_some() {
        Kind::Text
    } else if e.ring.is_some() {
        Kind::Ring
    } else if e.fillet.is_some() {
        Kind::Fillet
    } else if e.shape.is_some() {
        Kind::Shape
    } else if e.image.is_some() {
        Kind::Image
    } else if e.radius.iter().any(|r| *r > 0.0) || e.border.is_some() {
        Kind::Rounded
    } else if e.fill.is_some()
        || e.hover_fill.is_some()
        || e.press_fill.is_some()
        || e.ripple.is_some()
    {
        Kind::Rect
    } else {
        Kind::Group
    }
}

impl<S> Ui<S> {
    /// `root` laid out in `width` × `height` and turned into the operations that bring the
    /// scene from the last commit to it.
    pub fn commit(&mut self, root: &El<S>, width: f32, height: f32) -> Transaction {
        let laid = self.lay_out_scrolled(root, width, height);
        // What of each element can be seen: inside every clipping box around it (a row scrolled
        // out of its list takes no pointer).
        let mut seen_box: Vec<Option<Rect>> = Vec::with_capacity(laid.len());
        for l in &laid {
            let around = l.parent.and_then(|p| {
                let outer = seen_box[p];
                if laid[p].el.clip {
                    Some(outer.map_or(laid[p].rect, |o| meet(o, laid[p].rect)))
                } else {
                    outer
                }
            });
            seen_box.push(around);
        }
        // Whether each element is shown at all: an element at no opacity, and everything in it,
        // takes no pointer, as UIKit's hit test passes over a view below 0.01 alpha (pills
        // faded out beside the island took the clicks meant for the pop-up over them). One that
        // lights up under the pointer (`lit_opacity`) still takes it.
        let mut shown: Vec<bool> = Vec::with_capacity(laid.len());
        for l in &laid {
            let own = l.el.opacity > 0.0 || l.el.lit_opacity.is_some_and(|o| o > 0.0);
            shown.push(own && l.parent.is_none_or(|p| shown[p]));
        }
        self.catch_up_fields(&laid);
        self.end_gone_swipe(&laid);
        let mut tx = Transaction::new();
        self.placed.clear();
        // Where the keyboard was, for `keep_focus` once the new targets are in.
        let focus_was = self.focus_rect();
        self.targets.clear();
        let mut seen: HashSet<Id> =
            HashSet::with_capacity_and_hasher(laid.len(), Default::default());
        // Each parent's children as they should stack, bottom to top.
        let mut want_order: HashMap<Option<LayerId>, Vec<LayerId>> = HashMap::default();
        // Elements moved at once in their parent this commit, by how much: what leaves inside
        // one keeps its place on the screen (`gone` below).
        let mut moved: HashMap<Id, (f32, f32)> = HashMap::default();
        // Elements gliding to a new place in their parent this commit (with their motion), by
        // how much: what arrives inside one counter-glides, so it appears where it will stay.
        let mut glided: HashMap<Id, (f32, f32, Motion)> = HashMap::default();
        // Elements mounted in this commit: what arrives inside one rides it (only the
        // outermost arriving element counter-glides).
        let mut arrived: HashSet<Id> = HashSet::default();
        for (n, l) in laid.iter().enumerate() {
            let e = l.el;
            let visible = seen_box[n].map_or(l.rect, |c| meet(c, l.rect));
            if e.interactive() && shown[n] && visible.w > 0.0 && visible.h > 0.0 {
                self.targets.push(Target {
                    id: l.id,
                    rect: visible,
                    press: e.on_press.clone(),
                    hover: e.on_hover.clone(),
                    swipe: e.on_swipe.clone(),
                    leave: e.on_leave.clone(),
                    input: e.input.clone(),
                    right: e.on_right_press.clone(),
                    middle: e.on_middle_press.clone(),
                    scroll: e.on_scroll.clone(),
                    drag: e.on_drag.clone(),
                    drag_end: e.on_drag_end.clone(),
                    drag_down: e.drag_down,
                    adjust: e.on_adjust.clone(),
                });
            }
            let held = self.is_held(l.id);
            // Under the pointer: the element the pointer is on, or one it sits in (CSS's
            // :hover, `Ui::is_over`).
            let over = self.is_over(l.id);
            let keyed = self.is_keyed(l.id);
            let fill = match (held, over) {
                // The keyboard's place, shown above hover (the kit's focus look).
                _ if keyed && e.focus_fill.is_some() => e.focus_fill,
                (true, _) if e.press_fill.is_some() => e.press_fill,
                (_, true) | (true, _) if e.hover_fill.is_some() => e.hover_fill,
                _ => e.fill,
            };
            // Placed is in laid order, so the element it sits in is already there.
            let parent = l.parent.and_then(|p| self.placed.get(p));
            let from_centre = l.parent.is_some_and(|p| laid[p].el.centred);
            let rect = match parent {
                Some(p) if from_centre => Rect::new(
                    l.rect.x - (p.rect.x + p.rect.w / 2.0),
                    l.rect.y - (p.rect.y + p.rect.h / 2.0),
                    l.rect.w,
                    l.rect.h,
                ),
                Some(p) => Rect::new(l.rect.x - p.rect.x, l.rect.y - p.rect.y, l.rect.w, l.rect.h),
                None => l.rect,
            };
            // A field's caret and selection: where the text before them ends, shown while the
            // field has the keyboard.
            let (rect, fill) = match (e.mark, l.parent) {
                (Some(m), Some(p)) => self.place_mark(m, &laid[p], rect, fill),
                _ => (rect, fill),
            };
            // Being swiped: moved sideways with the pointer, or out once let go.
            let swiped = self.swiped(l.id);
            let rect = match swiped.as_ref().and_then(|s| s.dx) {
                Some(dx) => Rect::new(rect.x + dx, rect.y, rect.w, rect.h),
                None => rect,
            };
            let follows = swiped.as_ref().is_some_and(|s| s.follows);
            let parent = parent.map(|p| p.layer).or(self.mount);
            let want = Look {
                kind: kind_of(e),
                clip: e.clip,
                centred: e.centred,
                blur: e.blur,
                gradient: e.gradient,
                rect,
                fill: fill.unwrap_or(CLEAR),
                radius: match e.press_radius {
                    Some(r) if held => [r; 4],
                    _ => e.radius,
                },
                shadow: e.shadow,
                press: (held && e.ripple.is_some()).then(|| {
                    let (px, py) = (
                        self.pointer.pressed_at.0 - l.rect.x,
                        self.pointer.pressed_at.1 - l.rect.y,
                    );
                    let far = [
                        (0.0, 0.0),
                        (l.rect.w, 0.0),
                        (0.0, l.rect.h),
                        (l.rect.w, l.rect.h),
                    ]
                    .iter()
                    .map(|(cx, cy)| (cx - px).hypot(cy - py))
                    .fold(0.0, f32::max);
                    (self.pointer.press_serial, px, py, far)
                }),
                scale: match e.press_scale {
                    Some(p) if held => p.pressed,
                    Some(p) if over => p.hovered,
                    _ => 1.0,
                },
                border: e.border.unwrap_or((0.0, CLEAR)),
                opacity: match e.lit_opacity {
                    Some(o) if held || over || keyed => o,
                    _ => e.opacity,
                },
                pulse: e.pulse,
                keyed,
                held,
                stretch: e.stretch,
                snap_box: e.snap_box,
                swiped: swiped.is_some_and(|s| s.moved),
                text: e.text.clone(),
                image: e.image.clone(),
                ring: e.ring,
                fillet: e.fillet,
                shape: e.shape,
                rotation: e.rotation,
                shape_motion: e.shape_motion,
                kick: e.kick,
            };
            // What it was (its look copied: what it holds is shared, nothing is allocated).
            let had = self.mounted.get(&l.id).map(|m| Had {
                layer: m.layer,
                parent: m.parent,
                look: m.look.clone(),
            });
            let layer = match had {
                // The same element, in the same place in the tree: only what changed.
                Some(had)
                    if had.parent == parent
                        && had.look.kind == want.kind
                        && had.look.clip == want.clip
                        && had.look.centred == want.centred
                        && had.look.blur == want.blur
                        && had.look.gradient == want.gradient
                        && had.look.stretch.is_some() == want.stretch.is_some()
                        && self.ids.live(had.layer) =>
                {
                    // Place and size play with the element's motion, tones with their own
                    // (`El::tones`). A press going down and the keyboard arriving or leaving
                    // show at once (docs/DESIGN.md: pressed is at once; keyboard moves never
                    // animate), as does a swipe following the pointer; a release eases back.
                    let at_once =
                        had.look.keyed != want.keyed || (want.held && !had.look.held) || follows;
                    let boxed = if follows {
                        None
                    } else if had.look.swiped || want.swiped {
                        // Let go: flying out, or back to its place.
                        e.swipe_motion.or(e.motion)
                    } else if let Some(g) = e.glide {
                        // A touchpad or a dragged bar: with the hand; a notch or a key glides.
                        (!self.scroll.direct).then_some(g)
                    } else {
                        e.motion
                    };
                    let toned = if at_once { None } else { e.tones.or(e.motion) };
                    let (dx, dy) = (want.rect.x - had.look.rect.x, want.rect.y - had.look.rect.y);
                    if dx != 0.0 || dy != 0.0 {
                        match boxed {
                            Some(m) if !want.snap_box => {
                                glided.insert(l.id, (dx, dy, m));
                            }
                            _ => {
                                moved.insert(l.id, (dx, dy));
                            }
                        }
                    }
                    update(&mut tx, had.layer, &had.look, &want, boxed, toned);
                    if let Some(r) = e.ripple {
                        ripple(&mut tx, had.layer, had.look.press, want.press, r);
                    }
                    // A new kick: nudged at once, springing back to where it rests.
                    if let Some(k) = want.kick
                        && had.look.kick.is_some_and(|h| h.round != k.round)
                    {
                        if k.turn != 0.0 {
                            tx.set(had.layer, Prop::Rotation, want.rotation + k.turn);
                            tx.push(Op::Set {
                                id: had.layer,
                                prop: Prop::Rotation,
                                to: want.rotation,
                                motion: Some(k.motion),
                            });
                        }
                        if k.scale != 1.0 {
                            tx.set(had.layer, Prop::Scale, want.scale * k.scale);
                            tx.push(Op::Set {
                                id: had.layer,
                                prop: Prop::Scale,
                                to: want.scale,
                                motion: Some(k.motion),
                            });
                        }
                    }
                    if had.look.scale != want.scale {
                        tx.push(Op::Set {
                            id: had.layer,
                            prop: Prop::Scale,
                            to: want.scale,
                            motion: e.press_scale.and_then(|p| p.motion).or(toned),
                        });
                    }
                    had.layer
                }
                // New here, or another kind of element under the same name.
                had => {
                    if let Some(had) = had {
                        self.unmount(&mut tx, l.id, had.layer);
                    }
                    // Its appearance plays with its entry motion if it has one (a stagger).
                    // A field that takes the keyboard on arrival gets it now.
                    self.arrive_field(l.id, e);
                    let away = e.away.zip(e.enter.or(e.motion));
                    // Arriving inside parents that glide this commit: it starts where their
                    // glide leaves them now and glides back with them, so on the screen it
                    // stands at its place from its first frame (a bubble added to the bar's
                    // side, whose row glided left to make room, appeared under its neighbour
                    // and slid out, 2026-11-27).
                    let (mut gx, mut gy, mut gm) = (0.0, 0.0, None);
                    let mut up = l.parent;
                    while let Some(p) = up {
                        let id = laid[p].id;
                        if arrived.contains(&id) {
                            gm = None;
                            break;
                        }
                        if let Some((x, y, m)) = glided.get(&id) {
                            gx += x;
                            gy += y;
                            gm = gm.or(Some(*m));
                        }
                        up = laid[p].parent;
                    }
                    arrived.insert(l.id);
                    let glide = gm.map(|m| (gx, gy, m));
                    self.mount(&mut tx, parent, &want, away, e.ripple, glide)
                }
            };
            want_order.entry(parent).or_default().push(layer);
            // Two elements with one name are mounted as one and one of them is lost: said, once
            // per name, so a view that does this shows in the journal (two keys that are the
            // same, under one parent).
            if !seen.insert(l.id) {
                warn_twice_named(&self.path(l.id));
            }
            self.placed.push(Placed {
                id: l.id,
                rect: l.rect,
                layer,
            });
            let away = e.exit.or(e.away).zip(e.leave.or(e.motion));
            match self.mounted.get_mut(&l.id) {
                // Kept: its place in the tree and its name are what they were.
                Some(m) => {
                    m.layer = layer;
                    m.parent = parent;
                    m.look = want;
                    m.away = away;
                }
                None => {
                    let up = l.parent.map(|p| laid[p].id);
                    let name = match (up, &e.key) {
                        (None, _) => Name::Root,
                        (Some(_), Some(k)) => Name::Key(k.as_str().into()),
                        (Some(_), None) => Name::Place(l.slot),
                    };
                    self.mounted.insert(
                        l.id,
                        Mounted {
                            up,
                            name,
                            layer,
                            parent,
                            look: want,
                            away,
                        },
                    );
                }
            }
        }
        // The keyboard stays on what it can still reach, else goes to a neighbour; the field
        // typing went: the keyboard back to the one before it.
        self.settle_focus(focus_was);
        self.settle_typing();
        // Gone from the view: removed, or leaving as it says (everything inside goes with it).
        // Only the outermost of what went is played out or removed: what is inside a leaving
        // element leaves as part of it, and what is inside a removed one goes with its layer.
        let gone: HashSet<Id> = self
            .mounted
            .keys()
            .filter(|id| !seen.contains(*id))
            .copied()
            .collect();
        let outermost: Vec<Id> = gone
            .iter()
            .copied()
            .filter(|id| self.mounted[id].up.is_none_or(|up| !gone.contains(&up)))
            .collect();
        for id in outermost {
            let m = &self.mounted[&id];
            let (layer, look, away, up) = (m.layer, m.look.clone(), m.away, m.up);
            match away {
                Some((away, motion)) => {
                    self.ids.retire(&mut tx, layer);
                    // Its parents moved at once (a row that lost it re-laid out): it stays
                    // where it was on the screen as it leaves, not carried over its
                    // neighbours (the bar's leaving privacy bubble slid over the next one).
                    // Parents gliding to a new place: it glides the other way on their motion,
                    // so it leaves from where it stood (it drifted over its neighbour).
                    let (mut dx, mut dy) = (0.0, 0.0);
                    let (mut gx, mut gy, mut gm) = (0.0, 0.0, None);
                    let mut at = up;
                    while let Some(a) = at {
                        if let Some((x, y)) = moved.get(&a) {
                            dx += x;
                            dy += y;
                        }
                        if let Some((x, y, gmo)) = glided.get(&a) {
                            gx += x;
                            gy += y;
                            gm = gm.or(Some(*gmo));
                        }
                        at = self.mounted.get(&a).and_then(|m| m.up);
                    }
                    let mut from = look.clone();
                    if dx != 0.0 || dy != 0.0 {
                        from.rect.x -= dx;
                        from.rect.y -= dy;
                        tx.frame(layer, from.rect, None);
                    }
                    let to = away_look(&from, away);
                    update(&mut tx, layer, &from, &to, Some(motion), Some(motion));
                    if let Some(gmo) = gm {
                        let mut r = to.rect;
                        r.x -= gx;
                        r.y -= gy;
                        tx.frame(layer, r, Some(gmo));
                    }
                    if to.scale != look.scale {
                        tx.push(Op::Set {
                            id: layer,
                            prop: Prop::Scale,
                            to: to.scale,
                            motion: Some(motion),
                        });
                    }
                }
                None => self.ids.remove(&mut tx, layer),
            }
        }
        // Forgotten, with everything inside them (all of it went too).
        self.mounted.retain(|id, _| !gone.contains(id));
        // Stacking: only a parent whose children are not already in order is restacked.
        self.stacks
            .retain(|parent, _| parent.is_none_or(|p| self.ids.live(p)));
        for (parent, order) in want_order {
            let now = self.stacks.entry(parent).or_default();
            now.retain(|l| self.ids.live(*l));
            if *now != order {
                tx.order(parent, order.clone());
                *now = order;
            }
        }
        tx
    }

    /// A new layer for an element, on top of its parent's children; one with an `away` look
    /// starts from it and plays to how it should be.
    fn mount(
        &mut self,
        tx: &mut Transaction,
        parent: Option<LayerId>,
        want: &Look,
        away: Option<(Away, Motion)>,
        ripple: Option<Ripple>,
        glide: Option<(f32, f32, Motion)>,
    ) -> LayerId {
        let content = match want.kind {
            Kind::Group => Content::Group,
            Kind::Rect => Content::Rect,
            Kind::Rounded => Content::RoundedRect,
            Kind::Text => want.text.clone().map_or(Content::Group, Content::Text),
            Kind::Image => match &want.image {
                Some(p) => Content::Image(p.clone()),
                None => Content::Group,
            },
            Kind::Ring => want.ring.map_or(Content::Group, Content::Ring),
            Kind::Fillet => want.fillet.map_or(Content::Group, Content::Fillet),
            Kind::Shape => want.shape.map_or(Content::Group, |s| {
                Content::Shape(kestrel_scene::shape::morph(s, s))
            }),
        };
        let id = self.ids.create(tx, parent, content);
        if want.rotation != 0.0 {
            tx.set(id, Prop::Rotation, want.rotation);
        }
        if let Some(r) = want.ring {
            tx.set(id, Prop::Fraction, r.value);
        }
        let mut start = away.map_or_else(|| want.clone(), |(a, _)| away_look(want, a));
        // Its parents glide by (dx, dy) to their new place: it starts as far the other way and
        // glides back with them (`glide`), standing still on the screen.
        if let Some((dx, dy, _)) = glide {
            start.rect.x += dx;
            start.rect.y += dy;
        }
        tx.frame(id, start.rect, None);
        tx.color(id, start.fill, None);
        tx.radius(id, start.radius, None);
        if start.scale != 1.0 {
            tx.set(id, Prop::Scale, start.scale);
        }
        if let Some(r) = ripple {
            tx.push(Op::RippleColor(id, r.color));
        }
        if start.shadow.2 > 0.0 {
            shadow(tx, id, start.shadow, None);
        }
        tx.border(id, start.border.0, start.border.1);
        tx.set(id, Prop::Opacity, start.opacity);
        if let (Some(p), None) = (want.pulse, away) {
            tx.animate(id, Prop::Opacity, want.opacity, p);
        }
        if start.clip {
            tx.clip(id, own_box(start.rect), None);
        }
        if start.centred {
            tx.push(Op::Centred(id, true));
        }
        if start.blur {
            tx.push(Op::Blur(id, true));
        }
        if start.gradient.is_some() {
            tx.push(Op::Gradient(id, start.gradient));
        }
        if start.stretch.is_some() {
            tx.push(Op::Edges(id, true));
            tx.set(id, Prop::Right, start.rect.x + start.rect.w);
        }
        if let Some((_, motion)) = away {
            update(tx, id, &start, want, Some(motion), Some(motion));
            if start.scale != want.scale {
                tx.push(Op::Set {
                    id,
                    prop: Prop::Scale,
                    to: want.scale,
                    motion: Some(motion),
                });
            }
        }
        // Back to its place on its parents' own motion, so the two cancel exactly.
        if let Some((_, _, m)) = glide {
            tx.frame(id, want.rect, Some(m));
        }
        self.stacks.entry(parent).or_default().push(id);
        id
    }

    /// Removes an element's layer and forgets it and everything inside it (another kind of
    /// element came under its name: what was inside is made again with the new one).
    fn unmount(&mut self, tx: &mut Transaction, id: Id, layer: LayerId) {
        self.ids.remove(tx, layer);
        let mounted = &self.mounted;
        let inside = |mut at: Option<Id>| {
            while let Some(a) = at {
                if a == id {
                    return true;
                }
                at = mounted.get(&a).and_then(|m| m.up);
            }
            false
        };
        let forget: Vec<Id> = mounted
            .keys()
            .copied()
            .filter(|k| inside(Some(*k)))
            .collect();
        for k in forget {
            self.mounted.remove(&k);
        }
    }
}

/// What a mounted element was, for the diff.
struct Had {
    layer: LayerId,
    parent: Option<LayerId>,
    look: Look,
}

/// `look` as its element's `away` says it looks while not there.
fn away_look(look: &Look, a: Away) -> Look {
    let mut l = look.clone();
    l.opacity = a.opacity;
    if let Some(w) = a.width {
        l.rect.w = w;
    }
    if let Some(h) = a.height {
        l.rect.h = h;
    }
    l.rect.y += a.rise;
    l.rect.x += a.slide;
    l.scale *= a.scale;
    l
}

/// The operations taking layer `id` from `had` to `want` (same element, same kind): only what
/// changed, its place and size with `boxed`, its tones with `motion`.
fn update(
    tx: &mut Transaction,
    id: LayerId,
    had: &Look,
    want: &Look,
    boxed: Option<Motion>,
    motion: Option<Motion>,
) {
    if let Some((lead, trail)) = want.stretch
        && had.rect != want.rect
    {
        // The edge facing the move leads; the other trails.
        let (left, right) = if want.rect.x > had.rect.x {
            (trail, lead)
        } else {
            (lead, trail)
        };
        tx.animate(id, Prop::X, want.rect.x, left);
        tx.animate(id, Prop::Right, want.rect.x + want.rect.w, right);
        for (prop, to) in [(Prop::Y, want.rect.y), (Prop::Height, want.rect.h)] {
            tx.push(Op::Set {
                id,
                prop,
                to,
                motion: boxed,
            });
        }
    } else if had.rect != want.rect {
        let boxed = if want.snap_box { None } else { boxed };
        tx.frame(id, want.rect, boxed);
        if want.clip && (had.rect.w, had.rect.h) != (want.rect.w, want.rect.h) {
            tx.clip(id, own_box(want.rect), boxed);
        }
    }
    if had.fill != want.fill {
        tx.color(id, want.fill, motion);
    }
    if had.radius != want.radius {
        tx.radius(id, want.radius, motion);
    }
    if had.shadow != want.shadow {
        shadow(tx, id, want.shadow, motion);
    }
    if had.border != want.border {
        tx.border(id, want.border.0, want.border.1);
    }
    if had.opacity != want.opacity || had.pulse != want.pulse {
        tx.push(Op::Set {
            id,
            prop: Prop::Opacity,
            to: want.opacity,
            // Breathing while asked; when it stops, back to its opacity as its motion plays.
            motion: want.pulse.or(motion),
        });
    }
    let text_changed = match (&had.text, &want.text) {
        (Some(a), Some(b)) => a != b,
        (a, b) => a.is_some() != b.is_some(),
    };
    if text_changed && let Some(run) = &want.text {
        tx.push(Op::Content(id, Content::Text(run.clone())));
    }
    let image_changed = match (&had.image, &want.image) {
        (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
        (a, b) => a.is_some() != b.is_some(),
    };
    if image_changed && let Some(p) = &want.image {
        tx.push(Op::Content(id, Content::Image(p.clone())));
    }
    if had.fillet != want.fillet
        && let Some(c) = want.fillet
    {
        tx.push(Op::Content(id, Content::Fillet(c)));
    }
    if let (Some(h), Some(r)) = (had.ring, want.ring) {
        // A new reading sweeps to its place on the element's motion (`Prop::Fraction`).
        if h.value != r.value {
            tx.push(Op::Set {
                id,
                prop: Prop::Fraction,
                to: r.value,
                motion,
            });
        }
        if (h.width, h.track, h.dial) != (r.width, r.track, r.dial) {
            tx.push(Op::Content(id, Content::Ring(r)));
        }
    } else if had.ring != want.ring
        && let Some(r) = want.ring
    {
        tx.push(Op::Content(id, Content::Ring(r)));
        tx.set(id, Prop::Fraction, r.value);
    }
    // A new shape morphs from the one it was heading to: an interrupted morph restarts from its
    // target, never from a blend.
    if had.shape != want.shape
        && let Some(to) = want.shape
    {
        let from = had.shape.unwrap_or(to);
        tx.push(Op::Content(
            id,
            Content::Shape(kestrel_scene::shape::morph(from, to)),
        ));
        tx.set(id, Prop::Morph, 0.0);
        tx.push(Op::Set {
            id,
            prop: Prop::Morph,
            to: 1.0,
            motion: want.shape_motion,
        });
    }
    if had.rotation != want.rotation {
        tx.push(Op::Set {
            id,
            prop: Prop::Rotation,
            to: want.rotation,
            motion: want.shape_motion,
        });
    }
}

/// The shadow's three props, with the element's motion.
fn shadow(
    tx: &mut Transaction,
    id: LayerId,
    (blur, fall, alpha): (f32, f32, f32),
    motion: Option<Motion>,
) {
    for (prop, to) in [
        (Prop::ShadowBlur, blur),
        (Prop::ShadowY, fall),
        (Prop::ShadowAlpha, alpha),
    ] {
        tx.push(Op::Set {
            id,
            prop,
            to,
            motion,
        });
    }
}

/// A ripple from a new press (spread from where it landed), or fading once let go.
fn ripple(
    tx: &mut Transaction,
    id: LayerId,
    had: Option<(u64, f32, f32, f32)>,
    want: Option<(u64, f32, f32, f32)>,
    r: Ripple,
) {
    match (had, want) {
        (_, Some((serial, x, y, far))) if had.is_none_or(|h| h.0 != serial) => {
            tx.push(Op::RippleColor(id, r.color));
            tx.set(id, Prop::RippleX, x)
                .set(id, Prop::RippleY, y)
                .set(id, Prop::RippleRadius, 0.0)
                .set(id, Prop::RippleAlpha, 1.0)
                .animate(id, Prop::RippleRadius, far, r.spread);
        }
        (Some(_), None) => {
            tx.animate(id, Prop::RippleAlpha, 0.0, r.fade);
        }
        _ => {}
    }
}

/// A box in its own coordinates: where a clip to it lies.
fn own_box(r: Rect) -> Rect {
    Rect::new(0.0, 0.0, r.w, r.h)
}

/// Logs (once per name) a view that named two elements alike (`Ui::commit`).
fn warn_twice_named(path: &str) {
    use std::sync::{LazyLock, Mutex};
    static TOLD: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);
    if let Ok(mut told) = TOLD.lock()
        && told.insert(path.to_string())
    {
        log::warn!("two elements named {path}: one is not drawn (give them different keys)");
    }
}

#[cfg(test)]
mod path_tests {
    use super::Ui;
    use crate::{col, el};

    /// A child keyed with a number and its parent's child at that place are two elements: the
    /// card of notification 1 and the stack edge beside it were once mounted as one (the card
    /// drew empty, 2026-11-23).
    #[test]
    fn a_numeric_key_and_a_place_never_share_a_name() {
        let mut ui: Ui<u32> = Ui::new();
        let v = col().child(
            col()
                .key("stack")
                .child(el().key("1").h(10.0).fill([1.0; 4]))
                .child(el().h(4.0).fill([1.0; 4])),
        );
        let _ = ui.commit(&v, 100.0, 40.0);
        let mut paths: Vec<_> = ui.placed().iter().map(|p| ui.path(p.id)).collect();
        let all = paths.len();
        paths.sort();
        paths.dedup();
        assert_eq!(
            paths.len(),
            all,
            "every element has its own name: {paths:?}"
        );
        let layers: std::collections::HashSet<_> = ui.placed().iter().map(|p| p.layer).collect();
        assert_eq!(layers.len(), all, "every element has its own layer");
    }
}

#[cfg(test)]
mod key_tests {
    use super::Ui;
    use crate::{col, el};

    /// Keys that are paths (the file picker keys its rows by file): a row keyed `/a` leaving
    /// in the commit where `/a/b` arrives must not take `/a/b` with it as if it were inside
    /// it. It did: `/a/b` stayed drawn with nothing tracking it, a ghost row over the list
    /// (2026-11-29).
    #[test]
    fn a_key_with_slashes_is_one_name() {
        let view = |key: &str| {
            col()
                .size(100.0, 100.0)
                .child(el().key(key).size(10.0, 10.0))
        };
        let mut ui: Ui<u32> = Ui::new();
        let _ = ui.commit(&view("at-/a"), 100.0, 100.0);
        let _ = ui.commit(&view("at-/a/b"), 100.0, 100.0);
        assert!(
            ui.mounted.keys().any(|id| ui.path(*id).ends_with('b')),
            "the new row is still tracked: {:?}",
            ui.mounted.keys().map(|id| ui.path(*id)).collect::<Vec<_>>()
        );
        let _ = ui.commit(&col().size(100.0, 100.0), 100.0, 100.0);
        assert_eq!(ui.mounted.len(), 1, "only the column is left");
    }
}

#[cfg(test)]
mod motion_tests {
    use super::Ui;
    use crate::{col, el};
    use kestrel_scene::{Motion, Op, Prop};
    use std::time::Duration;

    const FADE: Motion = Motion::EaseOut(Duration::from_millis(70));
    const GLIDE: Motion = Motion::Spring {
        omega: 30.0,
        zeta: 1.0,
    };

    /// The motion each change of `prop` in `ops` plays with.
    fn motions(ops: Vec<Op>, prop: Prop) -> Vec<Option<Motion>> {
        ops.into_iter()
            .filter_map(|op| match op {
                Op::Set {
                    prop: p, motion, ..
                } if p == prop => Some(motion),
                _ => None,
            })
            .collect()
    }

    /// A row that fades its hover, under a spacer `top` tall.
    fn list(top: f32) -> crate::El<u32> {
        col().w_full().child(el().w_full().h(top)).child(
            el().key("row")
                .w_full()
                .h(40.0)
                .fill([0.0; 4])
                .hover_fill([1.0; 4])
                .tones(FADE)
                .on_press(|s: &mut u32| *s = 1),
        )
    }

    #[test]
    fn a_hover_fades_but_a_reflow_moves_the_row_at_once() {
        let mut ui: Ui<u32> = Ui::new();
        let _ = ui.commit(&list(0.0), 200.0, 200.0);
        // The list reflows: the row moves with everything else (the spacer), at once.
        let tx = ui.commit(&list(20.0), 200.0, 200.0);
        assert_eq!(motions(tx.into_ops(), Prop::Y), vec![None, None]);
        // The pointer over it: its tone fades in.
        ui.pointer_move(10.0, 30.0);
        let tx = ui.commit(&list(20.0), 200.0, 200.0);
        assert_eq!(motions(tx.into_ops(), Prop::Alpha), vec![Some(FADE)]);
    }

    fn scrolled() -> crate::El<u32> {
        el().w_full().scroll(100.0).child(
            col()
                .key("list")
                .w_full()
                .glide(GLIDE)
                .children((0..6).map(|_| el().w_full().h(50.0))),
        )
    }

    #[test]
    fn a_wheel_notch_glides_and_a_touchpad_follows_the_fingers() {
        let mut ui: Ui<u32> = Ui::new();
        let _ = ui.commit(&scrolled(), 200.0, 400.0);
        assert!(ui.scroll_view(10.0, 10.0, 40.0, false));
        let tx = ui.commit(&scrolled(), 200.0, 400.0);
        assert_eq!(motions(tx.into_ops(), Prop::Y), vec![Some(GLIDE)]);
        assert!(ui.scroll_view(10.0, 10.0, 7.0, true));
        let tx = ui.commit(&scrolled(), 200.0, 400.0);
        assert_eq!(motions(tx.into_ops(), Prop::Y), vec![None]);
        // The keys glide again.
        assert!(ui.scroll_keys(40.0, None));
        let tx = ui.commit(&scrolled(), 200.0, 400.0);
        assert_eq!(motions(tx.into_ops(), Prop::Y), vec![Some(GLIDE)]);
    }
}
