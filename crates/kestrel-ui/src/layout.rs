//! Layout: the element tree as taffy trees, laid out at its target size; every element's box in
//! the surface's coordinates, in paint order (a parent before its children, layers above the
//! flow), with the identity that names it across commits (`Id`) and the element it sits in.
//!
//! A layer (`El::layer`) is laid out on its own in exactly its parent's box, after the flow
//! (as iced's `stack`): taffy sizes absolutely placed children by the room offered rather than
//! by their parent, so overlays are not left to its absolute rules.

use std::sync::Arc;

use kestrel_scene::Rect;
use kestrel_scene::text::{TextRun, measure as text_size};
use taffy::prelude::*;

use crate::el::El;
use crate::id::{Id, key_hash};

/// One element where it lands.
pub(crate) struct Laid<'a, S> {
    /// Its identity across commits: its parent's, then its key or its place (`Id::child`).
    pub id: Id,
    /// Its place among its parent's children (its name when it has no key).
    pub slot: u32,
    pub el: &'a El<S>,
    /// Its box in the surface's coordinates.
    pub rect: Rect,
    /// The element it sits in (its index in the list), whose layer is its layer's parent.
    pub parent: Option<usize>,
}

type Tree = TaffyTree<Option<Arc<TextRun>>>;

fn add<S>(tree: &mut Tree, e: &El<S>) -> Option<NodeId> {
    add_as(tree, e, e.style.clone())
}

fn add_as<S>(tree: &mut Tree, e: &El<S>, style: Style) -> Option<NodeId> {
    if let Some(run) = &e.text {
        return tree.new_leaf_with_context(style, Some(run.clone())).ok();
    }
    // Layers are not in the flow.
    let children: Vec<NodeId> = e
        .children
        .iter()
        .filter(|c| !c.layer)
        .filter_map(|c| add(tree, c))
        .collect();
    tree.new_with_children(style, &children).ok()
}

/// A text leaf's size offered `room` wide: its measured line, except that a truncating run
/// (`TextRun::truncate`) asks for no more than the room and for nothing at its smallest, so a
/// row shrinks it (and `commit` cuts it with "…") instead of being pushed past its edge.
fn leaf_size(run: &TextRun, room: AvailableSpace) -> (f32, f32) {
    let (w, h) = text_size(run);
    if !run.truncate {
        return (w, h);
    }
    match room {
        AvailableSpace::MinContent => (0.0, h),
        AvailableSpace::Definite(r) => (w.min(r.max(0.0)), h),
        AvailableSpace::MaxContent => (w, h),
    }
}

/// A child's identity: its parent's, then its key, or its place (`Id::child`). A key and a
/// place are hashed with seeds of their own, so a key that is a number (a notification's id
/// `1`) never names the parent's second child (the two were once mounted as one, the card
/// under a stacked group drawn empty, 2026-11-23); and a key is hashed whole, so a row keyed
/// `/a/b` is never taken for something inside the row keyed `/a` (a ghost row, 2026-11-29).
fn child_id<S>(id: Id, i: usize, c: &El<S>) -> Id {
    id.child(i, c.key.as_deref())
}

/// How far each scroll box's content is scrolled (by the box's identity).
pub(crate) type Offsets = rustc_hash::FxHashMap<Id, f32>;

/// `root` laid out in `width` × `height`, each scroll box's content moved up by its offset.
pub(crate) fn lay_out<'a, S>(
    root: &'a El<S>,
    width: f32,
    height: f32,
    offsets: &Offsets,
) -> Vec<Laid<'a, S>> {
    let mut out = Vec::new();
    place(
        root,
        Rect::new(0.0, 0.0, width, height),
        (Id::ROOT, 0),
        offsets,
        None,
        &mut out,
    );
    out
}

/// What decides an element's layout, as last laid out: its style, its text's measured size,
/// whether it is a layer, its key and how many children it has. Two views whose bones are
/// equal lay out the same, so the boxes of the last layout stand (React's and Flutter's
/// bail-out: no relayout when nothing that sizes anything changed).
#[derive(PartialEq)]
struct Bone {
    style: Style,
    /// Its measured size, and whether it may be cut short (`TextRun::truncate`).
    text: Option<(f32, f32, bool)>,
    layer: bool,
    /// Its key's hash (`id::key_hash`: what its identity is made from).
    key: Option<u64>,
    /// Its place among its parent's children: an unkeyed element's identity is made from it,
    /// and the listing here (flow before layers) does not show it (a layer swapped with a flow
    /// sibling of the same style kept the old identities).
    slot: usize,
    kids: usize,
}

/// `e`'s bones and elements, in the order `lay_out` lists them (an element, its layers
/// beneath, its flow, then its layers over it).
fn bones<'a, S>(e: &'a El<S>, slot: usize, out: &mut Vec<Bone>, els: &mut Vec<&'a El<S>>) {
    out.push(Bone {
        slot,
        style: e.style.clone(),
        text: e.text.as_deref().map(|r| {
            let (w, h) = text_size(r);
            (w, h, r.truncate)
        }),
        layer: e.layer,
        key: e.key.as_deref().map(key_hash),
        kids: e.children.len(),
    });
    els.push(e);
    if e.text.is_some() {
        return;
    }
    // Paint order: layers beneath, the flow, layers over it.
    let kids = || e.children.iter().enumerate();
    for (i, c) in kids().filter(|(_, c)| c.beneath) {
        bones(c, i, out, els);
    }
    for (i, c) in kids().filter(|(_, c)| !c.layer) {
        bones(c, i, out, els);
    }
    for (i, c) in kids().filter(|(_, c)| c.layer && !c.beneath) {
        bones(c, i, out, els);
    }
}

/// The last layout of a surface's view: what decided it and where everything landed.
#[derive(Default)]
pub(crate) struct Memo {
    bones: Vec<Bone>,
    room: (f32, f32),
    offsets: Offsets,
    laid: Vec<(Id, u32, Rect, Option<usize>)>,
}

/// `lay_out`, reusing the last layout when nothing that decides it changed (most updates: a
/// colour, a hover, a value whose text keeps its size). Measured 2026-11-22: taffy was ~40 % of
/// committing the bar unchanged.
pub(crate) fn lay_out_kept<'a, S>(
    root: &'a El<S>,
    width: f32,
    height: f32,
    offsets: &Offsets,
    memo: &mut Memo,
) -> Vec<Laid<'a, S>> {
    let mut b = Vec::new();
    let mut els = Vec::new();
    bones(root, 0, &mut b, &mut els);
    if memo.room == (width, height)
        && memo.laid.len() == els.len()
        && memo.offsets == *offsets
        && memo.bones == b
    {
        return memo
            .laid
            .iter()
            .zip(els)
            .map(|(&(id, slot, rect, parent), el)| Laid {
                id,
                slot,
                el,
                rect,
                parent,
            })
            .collect();
    }
    let laid = lay_out(root, width, height, offsets);
    // Kept only when every element was laid out (a node taffy refused leaves a gap).
    *memo = if laid.len() == els.len() {
        Memo {
            bones: b,
            room: (width, height),
            offsets: offsets.clone(),
            laid: laid
                .iter()
                .map(|l| (l.id, l.slot, l.rect, l.parent))
                .collect(),
        }
    } else {
        Memo::default()
    };
    laid
}

/// How tall `root` is laid out `width` wide: its content's height (a surface sized to what it
/// shows, as iced's `on_measure` reported a panel's natural size).
pub fn measure<S>(root: &El<S>, width: f32) -> f32 {
    let mut tree: Tree = TaffyTree::new();
    // Not stretched to a room: as tall as what it holds.
    let style = Style {
        align_self: Some(AlignSelf::FLEX_START),
        ..root.style.clone()
    };
    let Some(node) = add_as(&mut tree, root, style) else {
        return 0.0;
    };
    let Ok(viewport) = tree.new_with_children(
        Style {
            size: Size {
                width: length(width),
                height: auto(),
            },
            ..Style::default()
        },
        &[node],
    ) else {
        return 0.0;
    };
    let available = Size {
        width: AvailableSpace::Definite(width),
        height: AvailableSpace::MaxContent,
    };
    let measured =
        tree.compute_layout_with_measure(viewport, available, |input, _node, ctx, _style| {
            let (w, h) = match ctx {
                Some(Some(run)) => leaf_size(run, input.available_space.width),
                _ => (0.0, 0.0),
            };
            taffy::LayoutOutput::from_outer_size(Size {
                width: input.known_dimensions.width.unwrap_or(w),
                height: input.known_dimensions.height.unwrap_or(h),
            })
        });
    match (measured, tree.layout(node)) {
        (Ok(()), Ok(l)) => l.size.height,
        _ => 0.0,
    }
}

/// `measure` with a memory: the last height stands while nothing that decides it changed
/// (the same bones at the same width). A surface sized to its content measures its view at
/// every update; most updates change nothing that sizes it.
#[derive(Default)]
pub struct Measurer {
    bones: Vec<Bone>,
    width: f32,
    height: f32,
}

impl Measurer {
    pub fn measure<S>(&mut self, root: &El<S>, width: f32) -> f32 {
        let mut b = Vec::new();
        let mut els = Vec::new();
        bones(root, 0, &mut b, &mut els);
        if self.width != width || self.bones != b {
            self.height = measure(root, width);
            self.width = width;
            self.bones = b;
        }
        self.height
    }
}

/// `e` (and its subtree) laid out in the box `room`: a surface, or a layer's parent.
fn place<'a, S>(
    e: &'a El<S>,
    room: Rect,
    (id, slot): (Id, u32),
    offsets: &Offsets,
    parent: Option<usize>,
    out: &mut Vec<Laid<'a, S>>,
) {
    let mut tree: Tree = TaffyTree::new();
    // A layer fills the room (its parent's box) where it has no size of its own; one given a
    // size keeps it (a row placed at a point of a list).
    let style = if e.layer {
        let or_room = |d: Dimension| {
            if d == Dimension::auto() {
                percent(1.0)
            } else {
                d
            }
        };
        Style {
            size: Size {
                width: or_room(e.style.size.width),
                height: or_room(e.style.size.height),
            },
            ..e.style.clone()
        }
    } else {
        e.style.clone()
    };
    let Some(node) = add_as(&mut tree, e, style) else {
        return;
    };
    // The subtree's root sits in a box the size of the room (CSS's initial containing block).
    let Ok(viewport) = tree.new_with_children(
        Style {
            size: Size {
                width: length(room.w),
                height: length(room.h),
            },
            ..Style::default()
        },
        &[node],
    ) else {
        return;
    };
    let available = Size {
        width: AvailableSpace::Definite(room.w),
        height: AvailableSpace::Definite(room.h),
    };
    let measured =
        tree.compute_layout_with_measure(viewport, available, |input, _node, ctx, _style| {
            // Called for every leaf, not only text: sizes taffy already knows (a box's own
            // fixed size) stand; text fills in the rest from its measured line.
            let (w, h) = match ctx {
                Some(Some(run)) => leaf_size(run, input.available_space.width),
                _ => (0.0, 0.0),
            };
            let size = Size {
                width: input.known_dimensions.width.unwrap_or(w),
                height: input.known_dimensions.height.unwrap_or(h),
            };
            taffy::LayoutOutput::from_outer_size(size)
        });
    if measured.is_ok() {
        walk(
            &tree,
            node,
            e,
            (id, slot),
            (room.x, room.y),
            parent,
            offsets,
            out,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn walk<'a, S>(
    tree: &Tree,
    node: NodeId,
    e: &'a El<S>,
    (id, slot): (Id, u32),
    origin: (f32, f32),
    parent: Option<usize>,
    offsets: &Offsets,
    out: &mut Vec<Laid<'a, S>>,
) {
    let Ok(l) = tree.layout(node) else {
        return;
    };
    let (x, y) = (origin.0 + l.location.x, origin.1 + l.location.y);
    let rect = Rect::new(x, y, l.size.width, l.size.height);
    let me = out.len();
    out.push(Laid {
        id,
        slot,
        el: e,
        rect,
        parent,
    });
    if e.text.is_some() {
        return;
    }
    let Ok(kids) = tree.children(node) else {
        return;
    };
    // A scroll box's content sits up by how far it is scrolled.
    let inner = if e.scroll.is_some() {
        (x, y - offsets.get(&id).copied().unwrap_or(0.0))
    } else {
        (x, y)
    };
    // Layers beneath first (painted under the flow), each in exactly this element's box.
    for (i, c) in e.children.iter().enumerate() {
        if c.beneath {
            place(
                c,
                rect,
                (child_id(id, i, c), i as u32),
                offsets,
                Some(me),
                out,
            );
        }
    }
    let mut nodes = kids.iter();
    for (i, c) in e.children.iter().enumerate() {
        if c.layer {
            continue;
        }
        if let Some(child) = nodes.next() {
            walk(
                tree,
                *child,
                c,
                (child_id(id, i, c), i as u32),
                inner,
                Some(me),
                offsets,
                out,
            );
        }
    }
    // Layers last, above the flow, each in exactly this element's box.
    for (i, c) in e.children.iter().enumerate() {
        if c.layer && !c.beneath {
            place(
                c,
                rect,
                (child_id(id, i, c), i as u32),
                offsets,
                Some(me),
                out,
            );
        }
    }
}

#[cfg(test)]
mod measure_tests {
    use crate::{col, el};

    #[test]
    fn a_view_measures_its_content_not_its_room() {
        let v: crate::El<()> = col()
            .w_full()
            .padding(8.0, 8.0)
            .gap(2.0)
            .child(el().h(40.0).w_full())
            .child(el().h(40.0).w_full());
        assert_eq!(super::measure(&v, 300.0), 98.0);
    }
}
