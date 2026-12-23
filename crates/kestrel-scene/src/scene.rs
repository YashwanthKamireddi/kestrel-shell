//! The retained scene: a tree of layers and their properties, changed only by transactions the
//! logic side commits (and by drivers, for values that follow a live source).

use std::sync::Arc;

use tiny_skia::Pixmap;

use crate::compositor::DrawCmd;
use crate::geom::{Px, Rect};

/// A layer's name. The index is reused after removal; the generation tells the old layer
/// from the new one, so a late reference to a removed layer never touches its successor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LayerId {
    pub(crate) index: u32,
    pub(crate) gen_: u32,
}

/// A layer's numbers: none of them needs the layer's content made again by the logic side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prop {
    /// Position relative to the parent's origin.
    X,
    Y,
    Width,
    Height,
    /// Multiplies down the tree.
    Opacity,
    /// The four corner radii, clockwise from the top left (CSS's order). Corners that would
    /// overlap on a side are all scaled down together, as CSS does.
    RadiusTopLeft,
    RadiusTopRight,
    RadiusBottomRight,
    RadiusBottomLeft,
    /// Fill colour, straight (not premultiplied) 0..1.
    Red,
    Green,
    Blue,
    Alpha,
    /// Clip rectangle in the layer's own coordinates; used once [`Op::Clip`] turns clipping on.
    /// It clips the layer's content and all its children.
    ClipX,
    ClipY,
    ClipWidth,
    ClipHeight,
    /// A border inside a rect's or rounded rect's edge (as CSS draws one): its width in pixels
    /// (0: none) and its colour, straight 0..1.
    BorderWidth,
    BorderRed,
    BorderGreen,
    BorderBlue,
    BorderAlpha,
    /// Size about the layer's centre, for the layer and everything inside it (1 = as laid
    /// out: a picture of a view made larger). Its box, corners, borders and text all scale.
    Scale,
    /// A soft drop shadow under a rect, rounded rect or picture (elevation): how blurred, how
    /// far it falls (down, in pixels), and how dark (black at this alpha; 0: none).
    ShadowBlur,
    ShadowY,
    ShadowAlpha,
    /// The shadow cast by the box drawn in from its sides by these (the box itself still never
    /// shadowed): a sheet joined to the bar or the frame on a side casts no shadow there,
    /// fading in from it instead of being cut by a straight line.
    ShadowTop,
    ShadowRight,
    ShadowBottom,
    ShadowLeft,
}

pub(crate) const PROPS: usize = 30;

/// What a layer shows inside its box.
#[derive(Clone, Debug)]
pub enum Content {
    /// Nothing of its own: places, dims and clips its children.
    Group,
    /// A filled rectangle (corner radius ignored).
    Rect,
    /// A filled rectangle with rounded corners (the `Radius*` props).
    RoundedRect,
    /// A line of text in the layer's fill colour, its line's top-left at the layer's position
    /// (shaped once, drawn from a glyph cache: [`crate::text`]).
    Text(Arc<crate::text::TextRun>),
    /// A picture, scaled to the layer's box, its corners rounded (the `Radius*` props).
    Image(Arc<Pixmap>),
    /// A window's newest picture in GPU memory (the compositor copied it into a DMA-BUF), drawn
    /// as `Image` is, each picture imported once as a texture, nothing uploaded. Its capture
    /// publishes a new one without a transaction and wakes the render thread (as `Ink`), which
    /// draws this layer again (docs/research/OVERVIEW-GPU-2026-12-19.md). The CPU painter (the
    /// screen tests) draws nothing for one.
    Frame(Arc<kestrel_services::gpu_frame::LiveFrame>),
    /// A ring gauge inside the layer's box: a quiet track all round and an arc from the top,
    /// clockwise, for its value, with round ends, in the layer's fill colour.
    Ring(Ring),
    /// A concave corner: the layer's box filled at `corner` and cut away by a quarter circle
    /// as big as the box, centred on the opposite corner, in the layer's fill colour. Where a
    /// bar hanging from the screen edge meets that edge, one on each side makes the bar flow
    /// into it.
    Fillet(Corner),
    /// Marks drawn over a picture ([`crate::ink`]), its pixels scaled to the layer's box. Its
    /// owner changes it without a transaction (a point per pointer move) and the render thread
    /// redraws only what changed (`Ink::changed_since`).
    Ink(Arc<crate::ink::Ink>),
}

/// A corner of a box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomRight,
    BottomLeft,
}

impl Corner {
    /// Which way the corner lies from the box's centre: (-1 left / 1 right, -1 up / 1 down).
    pub fn signs(self) -> (f32, f32) {
        match self {
            Corner::TopLeft => (-1.0, -1.0),
            Corner::TopRight => (1.0, -1.0),
            Corner::BottomRight => (1.0, 1.0),
            Corner::BottomLeft => (-1.0, 1.0),
        }
    }
}

/// A ring gauge ([`Content::Ring`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ring {
    /// How full, 0..1.
    pub value: f32,
    /// The stroke's width in pixels.
    pub width: f32,
    /// The track's colour, straight RGBA 0..1.
    pub track: [f32; 4],
}

/// A fill's second colour ([`Op::Gradient`]): where the layer's own colour runs to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gradient {
    /// Straight RGBA at the far end.
    pub to: [f32; 4],
    /// Left to right; otherwise top to bottom.
    pub across: bool,
}

/// Properties the render thread sets itself, every frame, from a live source (a meter following
/// a reading): the logic thread hands the source over once and never ticks it, as Qt Quick's
/// `Animator` types run on the render thread and Chromium's compositor-driven animations run
/// on its compositor thread.
pub trait Driver: Send + Sync + 'static {
    /// The frame shown at `now`: sets the properties it drives (`set(prop, value)`) and says
    /// whether it is still on its way somewhere (false: at rest; the render thread may park,
    /// and the source wakes it when it has news: [`crate::Client::waker`]). A driver at rest
    /// must not report moving, or the thread draws frames for nothing.
    fn step(&self, now: std::time::Instant, set: &mut dyn FnMut(Prop, f32)) -> bool;
}

/// A [`Driver`] in a transaction.
#[derive(Clone)]
pub struct Driven(pub std::sync::Arc<dyn Driver>);

impl std::fmt::Debug for Driven {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Driven")
    }
}

/// One change. A [`Transaction`] is a list of them, applied together before a frame.
#[derive(Clone, Debug)]
pub enum Op {
    /// The layer's properties driven by `driver` from now on, every frame (`None`: no longer;
    /// they keep the last values it set until set otherwise).
    Drive(LayerId, Option<Driven>),
    /// A new layer on top of its parent's children (or of the roots).
    Create {
        id: LayerId,
        parent: Option<LayerId>,
        content: Content,
    },
    /// Removes the layer and everything under it.
    Remove(LayerId),
    Content(LayerId, Content),
    Clip(LayerId, bool),
    /// The compositor blurs what is behind the layer's shape (frosted glass,
    /// `ext-background-effect-v1`), where it is presented each frame.
    Blur(LayerId, bool),
    /// Its fill runs from its colour to this one (straight RGBA): top to bottom (a sky behind
    /// the weather) or, `across`, left to right (a day's temperature range); `None`: one colour.
    Gradient(LayerId, Option<Gradient>),
    /// Restacks the children of `parent` (the roots when `None`): any not listed at the bottom
    /// in the order they had, then those listed, bottom to top. A keyed commit adds or removes
    /// one element and moves it into place instead of rebuilding its siblings.
    Order {
        parent: Option<LayerId>,
        children: Vec<LayerId>,
    },
    /// Sets a property.
    Set {
        id: LayerId,
        prop: Prop,
        to: f32,
    },
}

/// Changes the logic thread commits as one: the render thread never shows half of one.
#[derive(Clone, Debug, Default)]
pub struct Transaction {
    pub(crate) ops: Vec<Op>,
    /// Where the surface goes with it ([`Place`]).
    pub(crate) place: Option<Place>,
}

/// Where a surface stands on its screen (a layer surface's size, and its margins: top, right,
/// bottom, left): set by the render thread just before the commit of the frame that shows the
/// transaction carrying it, and drawn at that size from that frame, so the place and the
/// picture made for it reach the screen in one commit (`Sink::place`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub size: (u32, u32),
    pub margin: (i32, i32, i32, i32),
}

impl Transaction {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.ops.is_empty() && self.place.is_none()
    }

    /// The surface goes to `p` with this transaction's frame ([`Place`]).
    pub fn place(&mut self, p: Place) -> &mut Self {
        self.place = Some(p);
        self
    }

    pub fn into_ops(self) -> Vec<Op> {
        self.ops
    }

    /// The layer's properties driven by `driver` every frame (`Op::Drive`).
    pub fn drive(&mut self, id: LayerId, driver: std::sync::Arc<dyn Driver>) -> &mut Self {
        self.push(Op::Drive(id, Some(Driven(driver))))
    }

    pub fn push(&mut self, op: Op) -> &mut Self {
        self.ops.push(op);
        self
    }

    pub fn set(&mut self, id: LayerId, prop: Prop, to: f32) -> &mut Self {
        self.push(Op::Set { id, prop, to })
    }

    /// Position and size together.
    pub fn frame(&mut self, id: LayerId, r: Rect) -> &mut Self {
        self.set(id, Prop::X, r.x)
            .set(id, Prop::Y, r.y)
            .set(id, Prop::Width, r.w)
            .set(id, Prop::Height, r.h)
    }

    /// The corner radii, clockwise from the top left.
    pub fn radius(&mut self, id: LayerId, r: [f32; 4]) -> &mut Self {
        self.set(id, Prop::RadiusTopLeft, r[0])
            .set(id, Prop::RadiusTopRight, r[1])
            .set(id, Prop::RadiusBottomRight, r[2])
            .set(id, Prop::RadiusBottomLeft, r[3])
    }

    /// Fill colour as straight RGBA, 0..1.
    pub fn color(&mut self, id: LayerId, rgba: [f32; 4]) -> &mut Self {
        self.set(id, Prop::Red, rgba[0])
            .set(id, Prop::Green, rgba[1])
            .set(id, Prop::Blue, rgba[2])
            .set(id, Prop::Alpha, rgba[3])
    }

    /// A border inside the layer's edge: `width` pixels of straight RGBA `rgba` (0 width: none).
    pub fn border(&mut self, id: LayerId, width: f32, rgba: [f32; 4]) -> &mut Self {
        self.set(id, Prop::BorderWidth, width)
            .set(id, Prop::BorderRed, rgba[0])
            .set(id, Prop::BorderGreen, rgba[1])
            .set(id, Prop::BorderBlue, rgba[2])
            .set(id, Prop::BorderAlpha, rgba[3])
    }

    /// Restacks `parent`'s children (the roots when `None`), bottom to top: [`Op::Order`].
    pub fn order(&mut self, parent: Option<LayerId>, children: Vec<LayerId>) -> &mut Self {
        self.push(Op::Order { parent, children })
    }

    /// Clips the layer (content and children) to `r`, in its own coordinates.
    pub fn clip(&mut self, id: LayerId, r: Rect) -> &mut Self {
        self.push(Op::Clip(id, true));
        self.set(id, Prop::ClipX, r.x)
            .set(id, Prop::ClipY, r.y)
            .set(id, Prop::ClipWidth, r.w)
            .set(id, Prop::ClipHeight, r.h)
    }
}

/// Hands out layer ids on the logic side, so a transaction can create a layer and refer to it
/// before the render thread has seen either. Removal frees the whole subtree's ids.
#[derive(Debug, Default)]
pub struct Ids {
    slots: Vec<IdSlot>,
    free: Vec<u32>,
}

#[derive(Clone, Copy, Debug)]
struct IdSlot {
    gen_: u32,
    parent: Option<u32>,
    live: bool,
}

impl Ids {
    pub fn new() -> Self {
        Self::default()
    }

    /// A new layer in `tx`.
    pub fn create(
        &mut self,
        tx: &mut Transaction,
        parent: Option<LayerId>,
        content: Content,
    ) -> LayerId {
        let parent_index = parent.filter(|p| self.live(*p)).map(|p| p.index);
        let id = match self.free.pop() {
            Some(index) => {
                let slot = &mut self.slots[index as usize];
                slot.gen_ = slot.gen_.wrapping_add(1);
                slot.parent = parent_index;
                slot.live = true;
                LayerId {
                    index,
                    gen_: slot.gen_,
                }
            }
            None => {
                self.slots.push(IdSlot {
                    gen_: 0,
                    parent: parent_index,
                    live: true,
                });
                LayerId {
                    index: self.slots.len() as u32 - 1,
                    gen_: 0,
                }
            }
        };
        tx.push(Op::Create {
            id,
            parent,
            content,
        });
        id
    }

    /// Removes `id` and its subtree in `tx`.
    pub fn remove(&mut self, tx: &mut Transaction, id: LayerId) {
        if !self.live(id) {
            return;
        }
        tx.push(Op::Remove(id));
        for i in self.subtree(id) {
            self.slots[i as usize].live = false;
            self.free.push(i);
        }
    }

    /// The live slots under `id`, itself included.
    fn subtree(&self, id: LayerId) -> Vec<u32> {
        // A slot is in the subtree if `id` is on its way to the root.
        (0..self.slots.len() as u32)
            .filter(|&i| {
                let mut at = Some(i);
                while let Some(a) = at {
                    let s = self.slots[a as usize];
                    if !s.live {
                        return false;
                    }
                    if a == id.index {
                        return true;
                    }
                    at = s.parent;
                }
                false
            })
            .collect()
    }

    pub fn live(&self, id: LayerId) -> bool {
        self.slots
            .get(id.index as usize)
            .is_some_and(|s| s.live && s.gen_ == id.gen_)
    }
}

pub(crate) struct Layer {
    pub gen_: u32,
    pub parent: Option<u32>,
    pub children: Vec<u32>,
    pub content: Content,
    pub props: [f32; PROPS],
    pub clip: bool,
    /// What is behind its shape is blurred ([`Op::Blur`]).
    pub blur: bool,
    /// Its fill's second colour and direction ([`Op::Gradient`]).
    pub gradient: Option<Gradient>,
    /// What the last presented frame drew for it, if anything.
    pub last: Option<DrawCmd>,
    /// Changed in a way its draw command does not show (content, stacking): redraw it.
    pub dirty: bool,
    /// The frame number that last visited it.
    pub seen: u64,
    /// What drives some of its properties ([`Op::Drive`]), and whether it moved last frame.
    pub driver: Option<(Driven, bool)>,
}

impl Layer {
    fn new(gen_: u32, parent: Option<u32>, content: Content) -> Self {
        let mut props = [0.0; PROPS];
        props[Prop::Opacity as usize] = 1.0;
        props[Prop::Alpha as usize] = 1.0;
        props[Prop::Scale as usize] = 1.0;
        Self {
            gen_,
            parent,
            children: Vec::new(),
            content,
            props,
            clip: false,
            gradient: None,
            blur: false,
            last: None,
            dirty: true,
            seen: 0,
            driver: None,
        }
    }

    pub fn get(&self, p: Prop) -> f32 {
        self.props[p as usize]
    }
}

/// The render side's copy of the tree, as of the last applied transaction and its drivers.
#[derive(Default)]
pub(crate) struct Scene {
    pub slots: Vec<Option<Layer>>,
    pub roots: Vec<u32>,
    /// Areas uncovered by removals since the last frame.
    pub uncovered: Vec<Px>,
}

impl Scene {
    pub fn layer(&self, id: LayerId) -> Option<&Layer> {
        self.slots
            .get(id.index as usize)
            .and_then(Option::as_ref)
            .filter(|l| l.gen_ == id.gen_)
    }

    fn layer_mut(&mut self, id: LayerId) -> Option<&mut Layer> {
        self.slots
            .get_mut(id.index as usize)
            .and_then(Option::as_mut)
            .filter(|l| l.gen_ == id.gen_)
    }

    pub fn apply(&mut self, op: Op) {
        match op {
            Op::Create {
                id,
                parent,
                content,
            } => {
                let i = id.index as usize;
                if self.slots.len() <= i {
                    self.slots.resize_with(i + 1, || None);
                }
                if self.slots[i].is_some() {
                    // The logic side reused an index it had freed: the old one is gone.
                    let old = self.slots[i].as_ref().map(|l| LayerId {
                        index: id.index,
                        gen_: l.gen_,
                    });
                    if let Some(old) = old {
                        self.remove(old);
                    }
                }
                // Under a parent this side no longer has: a logic-side bug (a layer mounted
                // under one removed), said and not made. Made a root, it was drawn at the
                // surface's corner with no clip and hid the bug (QA 2026-12-05).
                if let Some(p) = parent
                    && self.layer(p).is_none()
                {
                    log::error!("scene: layer {id:?} not made: its parent {p:?} is gone");
                    return;
                }
                let parent = parent.map(|p| p.index);
                self.slots[i] = Some(Layer::new(id.gen_, parent, content));
                match parent {
                    Some(p) => {
                        if let Some(l) = self.slots[p as usize].as_mut() {
                            l.children.push(id.index);
                        }
                    }
                    None => self.roots.push(id.index),
                }
            }
            Op::Remove(id) => self.remove(id),
            Op::Drive(id, driver) => {
                if let Some(l) = self.layer_mut(id) {
                    // Moving until its first step says otherwise.
                    l.driver = driver.map(|d| (d, true));
                }
            }
            Op::Order { parent, children } => self.order(parent, &children),
            Op::Content(id, content) => {
                if let Some(l) = self.layer_mut(id) {
                    l.content = content;
                    l.dirty = true;
                }
            }
            Op::Clip(id, on) => {
                if let Some(l) = self.layer_mut(id) {
                    l.clip = on;
                }
            }
            Op::Gradient(id, to) => {
                if let Some(l) = self.layer_mut(id) {
                    l.gradient = to;
                    l.dirty = true;
                }
            }
            Op::Blur(id, on) => {
                if let Some(l) = self.layer_mut(id) {
                    l.blur = on;
                    l.dirty = true;
                }
            }
            Op::Set { id, prop, to } => {
                if let Some(l) = self.layer_mut(id) {
                    l.props[prop as usize] = to;
                }
            }
        }
    }

    fn remove(&mut self, id: LayerId) {
        let Some(layer) = self.layer(id) else {
            return;
        };
        match layer.parent {
            Some(p) => {
                if let Some(l) = self.slots[p as usize].as_mut() {
                    l.children.retain(|&c| c != id.index);
                }
            }
            None => self.roots.retain(|&c| c != id.index),
        }
        let mut stack = vec![id.index];
        while let Some(i) = stack.pop() {
            if let Some(l) = self.slots[i as usize].take() {
                if let Some(last) = l.last {
                    self.uncovered.push(last.bounds);
                }
                stack.extend_from_slice(&l.children);
            }
        }
    }

    fn order(&mut self, parent: Option<LayerId>, children: &[LayerId]) {
        let list = match parent {
            Some(p) => match self.layer(p) {
                Some(l) => l.children.clone(),
                None => return,
            },
            None => self.roots.clone(),
        };
        let mut now: Vec<u32> = children
            .iter()
            .filter(|c| self.layer(**c).is_some() && list.contains(&c.index))
            .map(|c| c.index)
            .collect();
        now.dedup();
        let mut rest: Vec<u32> = list.iter().copied().filter(|i| !now.contains(i)).collect();
        rest.append(&mut now);
        let now = rest;
        if now == list {
            return;
        }
        // What changed place is drawn again, with everything inside it: its stacking against
        // its new neighbours is not in any draw command.
        let mut stack: Vec<u32> = list
            .iter()
            .zip(&now)
            .filter(|(a, b)| a != b)
            .map(|(a, _)| *a)
            .collect();
        while let Some(i) = stack.pop() {
            if let Some(l) = self.slots[i as usize].as_mut() {
                l.dirty = true;
                stack.extend_from_slice(&l.children);
            }
        }
        match parent {
            Some(p) => {
                if let Some(l) = self.layer_mut(p) {
                    l.children = now;
                }
            }
            None => self.roots = now,
        }
    }

    /// Every driven layer set to the frame shown at `now` ([`Op::Drive`]). Returns whether any
    /// driver is still on its way somewhere.
    pub fn drive(&mut self, now: std::time::Instant) -> bool {
        let mut any = false;
        for l in self.slots.iter_mut().flatten() {
            if let Some((d, moving)) = &mut l.driver {
                let props = &mut l.props;
                *moving = d.0.step(now, &mut |p, v| props[p as usize] = v);
                any |= *moving;
            }
        }
        any
    }

    /// A driver is on its way somewhere: frames keep coming until it rests.
    pub fn driven(&self) -> bool {
        self.slots
            .iter()
            .flatten()
            .any(|l| l.driver.as_ref().is_some_and(|(_, m)| *m))
    }
}
