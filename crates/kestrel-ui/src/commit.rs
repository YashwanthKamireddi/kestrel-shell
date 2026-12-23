//! Commit: a laid-out view turned into scene operations, differences only (rune
//! `runtime/commit.rs`, simplified). Each element is one scene layer, a child of the layer of
//! the element it sits in and placed relative to it (as CALayer and GPUI nest them), so a box
//! that moves carries what it holds, and a clipping box clips it. An element matched by its
//! identity (`Id`: its parent's, then its key or its place) keeps its layer, and only what
//! changed of it (place, size, colour, opacity, content) is set on the scene, at once.
//! Elements are matched by key (React's and GPUI's reconciliation): one added or gone is
//! created or removed alone, and a parent whose children changed order is restacked, so its
//! siblings keep their layers.

//
// Input is asked here only through its owners' methods (`input/*`): what is held, under the
// pointer, keyed, swiped; where a field's caret goes; who has the keyboard after the commit.

// The compiler's own hasher (see `ui.rs`).
use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};
use std::sync::Arc;

use kestrel_scene::text::TextRun;
use kestrel_scene::tiny_skia::Pixmap;
use kestrel_scene::{Content, LayerId, Op, Prop, Rect, Transaction};

use crate::el::El;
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
    Ink,
}

/// How an element looks: what a commit compares.
#[derive(Clone)]
pub(crate) struct Look {
    kind: Kind,
    clip: bool,
    blur: bool,
    /// Its fill's colour at the bottom (`El::gradient`); set when made, a change remakes it.
    gradient: Option<kestrel_scene::Gradient>,
    /// Relative to the box of the element it sits in.
    pub(crate) rect: Rect,
    fill: [f32; 4],
    radius: [f32; 4],
    /// Its drop shadow: blur, fall, alpha, and its insets (top, right, bottom, left).
    shadow: (f32, f32, f32, [f32; 4]),
    border: (f32, [f32; 4]),
    opacity: f32,
    text: Option<Arc<TextRun>>,
    image: Option<Arc<Pixmap>>,
    frame: Option<Arc<kestrel_scene::LiveFrame>>,
    ink: Option<Arc<kestrel_scene::ink::Ink>>,
    ring: Option<kestrel_scene::Ring>,
    fillet: Option<kestrel_scene::Corner>,
}

impl Look {
    pub(crate) fn text(&self) -> Option<&TextRun> {
        self.text.as_deref()
    }

    /// A box of its own that can be seen at rest: a fill or an edge with colour, a picture.
    pub(crate) fn paints(&self) -> bool {
        let (width, edge) = self.border;
        self.opacity > 0.0
            && (self.fill[3] > 0.0
                || (width > 0.0 && edge[3] > 0.0)
                || self.image.is_some()
                || self.ink.is_some()
                || self.ring.is_some())
    }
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
    } else if e.image.is_some() || e.frame.is_some() {
        Kind::Image
    } else if e.ink.is_some() {
        Kind::Ink
    } else if e.radius.iter().any(|r| *r > 0.0) || e.border.is_some() || e.focus_border.is_some() {
        Kind::Rounded
    } else if e.fill.is_some() || e.hover_fill.is_some() || e.press_fill.is_some() {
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
        // The same, but through a scroll box: what the keyboard can reach includes what a list
        // has scrolled out of view (`Focus::reach`), never what another clip hides.
        let mut reach_box: Vec<Option<Rect>> = Vec::with_capacity(laid.len());
        for l in &laid {
            let around = l.parent.and_then(|p| {
                let outer = reach_box[p];
                if laid[p].el.clip && laid[p].el.scroll.is_none() {
                    Some(outer.map_or(laid[p].rect, |o| meet(o, laid[p].rect)))
                } else {
                    outer
                }
            });
            reach_box.push(around);
        }
        // Each element's focus group (`El::focus_group`): its own index plus one when it is
        // one, else its parent's (0: none).
        let mut group: Vec<usize> = Vec::with_capacity(laid.len());
        for (n, l) in laid.iter().enumerate() {
            let g = if l.el.focus_group {
                n + 1
            } else {
                l.parent.map_or(0, |p| group[p])
            };
            group.push(g);
        }
        // Whether each element is shown at all: an element at no opacity, and everything in it,
        // takes no pointer, as UIKit's hit test passes over a view below 0.01 alpha (pills
        // hidden beside the island took the clicks meant for the pop-up over them). One that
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
        self.focus.reach.clear();
        self.focus.fields.clear();
        let mut seen: HashSet<Id> =
            HashSet::with_capacity_and_hasher(laid.len(), Default::default());
        // Each parent's children as they should stack, bottom to top.
        let mut want_order: HashMap<Option<LayerId>, Vec<LayerId>> = HashMap::default();
        // Only what lies in the keyboard's scope is reached (`Ui::scope_focus`).
        let scope = self.focus.scope;
        let in_scope = |r: Rect| {
            scope.is_none_or(|s| {
                let (x, y) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
                x >= s.x && x <= s.x + s.w && y >= s.y && y <= s.y + s.h
            })
        };
        for (n, l) in laid.iter().enumerate() {
            let e = l.el;
            let visible = seen_box[n].map_or(l.rect, |c| meet(c, l.rect));
            let reached = reach_box[n].map_or(l.rect, |c| meet(c, l.rect));
            if (e.on_press.is_some() || e.on_adjust.is_some())
                && in_scope(l.rect)
                && shown[n]
                && reached.w > 0.0
                && reached.h > 0.0
            {
                self.focus.reach.push((l.id, l.rect, group[n]));
            }
            if e.input.is_some()
                && in_scope(l.rect)
                && shown[n]
                && reached.w > 0.0
                && reached.h > 0.0
            {
                self.focus.fields.push((l.id, l.rect, group[n]));
            }
            if e.interactive() && shown[n] && visible.w > 0.0 && visible.h > 0.0 {
                // To the top edge and as far below it (`El::reach_top`), at its seen width.
                let rect = if e.reach_top {
                    let bottom = (visible.y + visible.h).max(l.rect.y * 2.0 + l.rect.h);
                    Rect::new(visible.x, 0.0, visible.w, bottom)
                } else {
                    visible
                };
                // And past its sides (`El::reach_sides`).
                let rect = Rect::new(rect.x - e.reach_x, rect.y, rect.w + 2.0 * e.reach_x, rect.h);
                self.targets.push(Target {
                    id: l.id,
                    rect,
                    press: e.on_press.clone(),
                    hover: e.on_hover.clone(),
                    pointed: e.on_pointed.clone(),
                    swipe: e.on_swipe.clone(),
                    leave: e.on_leave.clone(),
                    input: e.input.clone(),
                    right: e.on_right_press.clone(),
                    middle: e.on_middle_press.clone(),
                    delete: e.on_delete.clone(),
                    scroll: e.on_scroll.clone(),
                    drag: e.on_drag.clone(),
                    drag_end: e.on_drag_end.clone(),
                    carry: e.on_carry.clone(),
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
            let rect = match parent {
                Some(p) => Rect::new(l.rect.x - p.rect.x, l.rect.y - p.rect.y, l.rect.w, l.rect.h),
                None => l.rect,
            };
            // A field's caret and selection: where the text before them ends, shown while the
            // field has the keyboard.
            let (rect, fill) = match (e.mark, l.parent) {
                (Some(m), Some(p)) => self.place_mark(m, &laid[p], rect, fill),
                // A field's words: scrolled sideways with it (`scroll_field`).
                (None, Some(p)) if e.text.is_some() && laid[p].el.input.is_some() => (
                    Rect::new(
                        rect.x - self.field_scroll(laid[p].id),
                        rect.y,
                        rect.w,
                        rect.h,
                    ),
                    fill,
                ),
                _ => (rect, fill),
            };
            // Being swiped: moved sideways with the pointer, or off its side once let go.
            let rect = match self.swipe_dx(l.id) {
                Some(dx) => Rect::new(rect.x + dx, rect.y, rect.w, rect.h),
                None => rect,
            };
            let parent = parent.map(|p| p.layer).or(self.mount);
            let want = Look {
                kind: kind_of(e),
                clip: e.clip,
                blur: e.blur,
                gradient: e.gradient,
                rect,
                fill: fill.unwrap_or(CLEAR),
                radius: e.radius,
                shadow: e.shadow,
                border: match e.focus_border {
                    Some(b) if keyed => b,
                    _ => e.border.unwrap_or((0.0, CLEAR)),
                },
                opacity: match e.lit_opacity {
                    Some(o) if held || over || keyed => o,
                    _ => e.opacity,
                },
                // A truncating run longer than its box: drawn cut with "…" at the box's width.
                text: e.text.as_ref().map(|r| match r.truncate {
                    true => {
                        kestrel_scene::text::cut(r, l.rect.w).map_or_else(|| r.clone(), Arc::new)
                    }
                    false => r.clone(),
                }),
                image: e.image.clone(),
                frame: e.frame.clone(),
                ink: e.ink.clone(),
                ring: e.ring,
                fillet: e.fillet,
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
                        && had.look.blur == want.blur
                        && had.look.gradient == want.gradient
                        && self.ids.live(had.layer) =>
                {
                    update(&mut tx, had.layer, &had.look, &want);
                    had.layer
                }
                // New here, or another kind of element under the same name.
                had => {
                    if let Some(had) = had {
                        self.unmount(&mut tx, l.id, had.layer);
                    }
                    // A field that takes the keyboard on arrival gets it now.
                    self.arrive_field(l.id, e);
                    self.mount(&mut tx, parent, &want)
                }
            };
            // A field, placed (and given the keyboard if it arrived with it): how far its text
            // scrolls, before its words and caret are placed (they come after it).
            if e.input.is_some() {
                self.scroll_field(l);
            }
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
            match self.mounted.get_mut(&l.id) {
                // Kept: its place in the tree and its name are what they were.
                Some(m) => {
                    m.layer = layer;
                    m.parent = parent;
                    m.look = want;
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
                        },
                    );
                }
            }
        }
        // The keyboard stays on what it can still reach, else goes to a neighbour; the field
        // typing went: the keyboard back to the one before it.
        self.settle_focus(focus_was);
        self.settle_typing();
        // Gone from the view: removed, with everything inside it. Only the outermost of what
        // went is removed: what is inside a removed one goes with its layer.
        let gone: HashSet<Id> = self
            .mounted
            .keys()
            .filter(|id| !seen.contains(*id))
            .copied()
            .collect();
        for id in &gone {
            let m = &self.mounted[id];
            if m.up.is_none_or(|up| !gone.contains(&up)) {
                self.ids.remove(&mut tx, m.layer);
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

    /// A new layer for an element, on top of its parent's children, as it should look.
    fn mount(&mut self, tx: &mut Transaction, parent: Option<LayerId>, want: &Look) -> LayerId {
        let content = match want.kind {
            Kind::Group => Content::Group,
            Kind::Rect => Content::Rect,
            Kind::Rounded => Content::RoundedRect,
            Kind::Text => want.text.clone().map_or(Content::Group, Content::Text),
            Kind::Image => match (&want.image, &want.frame) {
                (_, Some(f)) => Content::Frame(f.clone()),
                (Some(p), None) => Content::Image(p.clone()),
                (None, None) => Content::Group,
            },
            Kind::Ink => match &want.ink {
                Some(i) => Content::Ink(i.clone()),
                None => Content::Group,
            },
            Kind::Ring => want.ring.map_or(Content::Group, Content::Ring),
            Kind::Fillet => want.fillet.map_or(Content::Group, Content::Fillet),
        };
        let id = self.ids.create(tx, parent, content);
        tx.frame(id, want.rect);
        tx.color(id, want.fill);
        tx.radius(id, want.radius);
        if want.shadow.2 > 0.0 {
            shadow(tx, id, want.shadow);
        }
        tx.border(id, want.border.0, want.border.1);
        tx.set(id, Prop::Opacity, want.opacity);
        if want.clip {
            tx.clip(id, own_box(want.rect));
        }
        if want.blur {
            tx.push(Op::Blur(id, true));
        }
        if want.gradient.is_some() {
            tx.push(Op::Gradient(id, want.gradient));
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

/// The operations taking layer `id` from `had` to `want` (same element, same kind): only what
/// changed.
fn update(tx: &mut Transaction, id: LayerId, had: &Look, want: &Look) {
    if had.rect != want.rect {
        tx.frame(id, want.rect);
        if want.clip && (had.rect.w, had.rect.h) != (want.rect.w, want.rect.h) {
            tx.clip(id, own_box(want.rect));
        }
    }
    if had.fill != want.fill {
        tx.color(id, want.fill);
    }
    if had.radius != want.radius {
        tx.radius(id, want.radius);
    }
    if had.shadow != want.shadow {
        shadow(tx, id, want.shadow);
    }
    if had.border != want.border {
        tx.border(id, want.border.0, want.border.1);
    }
    if had.opacity != want.opacity {
        tx.set(id, Prop::Opacity, want.opacity);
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
    // A window's live picture is the same object for as long as it is followed: its new
    // pictures reach the render thread without a commit (`LiveFrame::publish`).
    let frame_changed = match (&had.frame, &want.frame) {
        (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
        (a, b) => a.is_some() != b.is_some(),
    };
    if frame_changed && let Some(f) = &want.frame {
        tx.push(Op::Content(id, Content::Frame(f.clone())));
    }
    let ink_changed = match (&had.ink, &want.ink) {
        (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
        (a, b) => a.is_some() != b.is_some(),
    };
    if ink_changed && let Some(i) = &want.ink {
        tx.push(Op::Content(id, Content::Ink(i.clone())));
    }
    if had.fillet != want.fillet
        && let Some(c) = want.fillet
    {
        tx.push(Op::Content(id, Content::Fillet(c)));
    }
    if had.ring != want.ring
        && let Some(r) = want.ring
    {
        tx.push(Op::Content(id, Content::Ring(r)));
    }
}

/// The shadow's props.
fn shadow(
    tx: &mut Transaction,
    id: LayerId,
    (blur, fall, alpha, [top, right, bottom, left]): (f32, f32, f32, [f32; 4]),
) {
    tx.set(id, Prop::ShadowBlur, blur)
        .set(id, Prop::ShadowY, fall)
        .set(id, Prop::ShadowAlpha, alpha)
        .set(id, Prop::ShadowTop, top)
        .set(id, Prop::ShadowRight, right)
        .set(id, Prop::ShadowBottom, bottom)
        .set(id, Prop::ShadowLeft, left);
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
