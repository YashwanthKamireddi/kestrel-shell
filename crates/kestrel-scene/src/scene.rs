//! The retained scene: a tree of layers with animatable properties, changed only by
//! transactions the logic side commits.

use std::sync::Arc;

use tiny_skia::Pixmap;

use crate::anim::{Channel, Motion};
use crate::compositor::DrawCmd;
use crate::geom::{Px, Rect};

/// A layer's name. The index is reused after removal; the generation tells the old layer
/// from the new one, so a late reference to a removed layer never touches its successor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LayerId {
    pub(crate) index: u32,
    pub(crate) gen_: u32,
}

/// The properties that animate cheaply: none of them needs the layer's content redrawn by the
/// logic side.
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
    /// It clips the layer's content and all its children (panels grow by clip, not by scale).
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
    /// The right edge, relative to the parent: the layer's width while [`Op::Edges`] is on, so
    /// its two edges can move on springs of their own (a circle that reaches out and gathers
    /// itself).
    Right,
    /// Size about the layer's centre, for the layer and everything inside it (1 = as laid
    /// out): a button pressed in (0.96) or lifted under the pointer (1.01). Its box, corners,
    /// borders and text all scale; hit testing follows what is drawn.
    Scale,
    /// A press ripple inside a rect or rounded rect, drawn with its fill and inside its shape:
    /// its centre (in the layer's own coordinates), its radius, and how strong it is (0: none).
    /// A soft spot, solid to 0.3 of the radius and gone by 0.5, in the colour set by
    /// [`Op::RippleColor`].
    RippleX,
    RippleY,
    RippleRadius,
    RippleAlpha,
    /// A soft drop shadow under a rect, rounded rect or picture (elevation): how blurred, how
    /// far it falls (down, in pixels), and how dark (black at this alpha; 0: none).
    ShadowBlur,
    ShadowY,
    ShadowAlpha,
    /// How far a shape's morph has got (0: its first shape, 1: its second; a spring's overshoot
    /// goes past 1). Starts at 1, so a still shape shows at once.
    Morph,
    /// A shape's turn, in degrees clockwise, about the shape's own centre.
    Rotation,
    /// How full a ring gauge is (`Content::Ring`), 0..1: a prop, so a new reading sweeps to its
    /// place on the layer's motion instead of jumping (a ring's own `value` is its first).
    Fraction,
}

impl Prop {
    /// Whether it is measured in pixels (a place, a size, a clip, a corner, an edge): such a
    /// value comes to rest within a fraction of a pixel (`Channel::animate_px`).
    pub fn in_pixels(self) -> bool {
        use Prop::*;
        matches!(
            self,
            X | Y
                | Width
                | Height
                | RadiusTopLeft
                | RadiusTopRight
                | RadiusBottomRight
                | RadiusBottomLeft
                | ClipX
                | ClipY
                | ClipWidth
                | ClipHeight
                | BorderWidth
                | Right
                | RippleX
                | RippleY
                | RippleRadius
                | ShadowBlur
                | ShadowY
        )
    }
}

pub(crate) const PROPS: usize = 34;

/// What a layer shows inside its box.
#[derive(Clone, Debug)]
pub enum Content {
    /// Nothing of its own: positions, fades and clips its children.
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
    /// A ring gauge inside the layer's box: a quiet track all round and an arc from the top,
    /// clockwise, for its value, with round ends, in the layer's fill colour.
    Ring(Ring),
    /// A concave corner: the layer's box filled at `corner` and cut away by a quarter circle
    /// as big as the box, centred on the opposite corner, in the layer's fill colour. Where a
    /// bar hanging from the screen edge meets that edge, one on each side makes the bar flow
    /// into it.
    Fillet(Corner),
    /// A Material shape (cookie, clover, flower ...) fitted into the layer's box (the largest
    /// centred square), in the layer's fill colour: the morph between two shapes, drawn at the
    /// `Morph` prop's progress and turned by the `Rotation` prop ([`crate::shape`]). A shape
    /// standing still is the morph from itself to itself.
    Shape(Arc<crate::shape::ShapeMorph>),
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
    /// Drawn as a dial instead: an open sweep with ticks, a redline and a needle (a car's
    /// instrument cluster), its reading the same value.
    pub dial: Option<Dial>,
}

/// A dial ([`Ring::dial`]): the track and the reading's arc over `sweep` of a turn, open at
/// the bottom and centred on it; `major` long ticks with `minor` - 1 short ones between each
/// pair inside the track (none at the sweep's two ends, which stay clear); from `redline` (0..1 of the sweep) to its end, the track and ticks
/// in `redline_color`; a needle from the centre to the reading, with a hub. Colours straight
/// RGBA 0..1; the reading's arc is the layer's fill colour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dial {
    pub sweep: f32,
    pub major: u8,
    pub minor: u8,
    pub tick: [f32; 4],
    pub minor_tick: [f32; 4],
    pub redline: Option<f32>,
    pub redline_color: [f32; 4],
    pub needle: [f32; 4],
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
    /// Removes the layer and everything under it once their motion has played out (Core
    /// Animation's removal animation, SwiftUI's exit transition): until then it is drawn but
    /// takes no pointer, and its id is no longer the logic side's.
    Retire(LayerId),
    Content(LayerId, Content),
    Clip(LayerId, bool),
    /// The colour of the layer's press ripple (straight RGBA, 0..1).
    RippleColor(LayerId, [f32; 4]),
    /// The layer's width is its right edge ([`Prop::Right`]) less its left ([`Prop::X`]).
    Edges(LayerId, bool),
    /// The compositor blurs what is behind the layer's shape (frosted glass,
    /// `ext-background-effect-v1`), where it is presented each frame.
    Blur(LayerId, bool),
    /// Its fill runs from its colour to this one (straight RGBA): top to bottom (a sky behind
    /// the weather) or, `across`, left to right (a day's temperature range); `None`: one colour.
    Gradient(LayerId, Option<Gradient>),
    /// Places the layer's children from its centre instead of its top-left corner (Core
    /// Animation's anchor point at the middle): while its box springs wider or narrower, what
    /// it holds stays centred in it, as a morphing island's content does.
    Centred(LayerId, bool),
    /// Restacks the children of `parent` (the roots when `None`): any not listed (leaving ones)
    /// at the bottom in the order they had, then those listed, bottom to top. A keyed commit adds or removes one element
    /// and moves it into place instead of rebuilding its siblings.
    Order {
        parent: Option<LayerId>,
        children: Vec<LayerId>,
    },
    /// Sets a property: at once (`motion: None`) or animated from where it is now, with its
    /// current velocity.
    Set {
        id: LayerId,
        prop: Prop,
        to: f32,
        motion: Option<Motion>,
    },
}

/// Changes the logic thread commits as one: the render thread never shows half of one.
#[derive(Clone, Debug, Default)]
pub struct Transaction {
    pub(crate) ops: Vec<Op>,
}

impl Transaction {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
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
        self.push(Op::Set {
            id,
            prop,
            to,
            motion: None,
        })
    }

    pub fn animate(&mut self, id: LayerId, prop: Prop, to: f32, motion: Motion) -> &mut Self {
        self.push(Op::Set {
            id,
            prop,
            to,
            motion: Some(motion),
        })
    }

    /// Position and size together.
    pub fn frame(&mut self, id: LayerId, r: Rect, motion: Option<Motion>) -> &mut Self {
        for (prop, to) in [
            (Prop::X, r.x),
            (Prop::Y, r.y),
            (Prop::Width, r.w),
            (Prop::Height, r.h),
        ] {
            self.push(Op::Set {
                id,
                prop,
                to,
                motion,
            });
        }
        self
    }

    /// The corner radii, clockwise from the top left.
    pub fn radius(&mut self, id: LayerId, r: [f32; 4], motion: Option<Motion>) -> &mut Self {
        for (prop, to) in [
            Prop::RadiusTopLeft,
            Prop::RadiusTopRight,
            Prop::RadiusBottomRight,
            Prop::RadiusBottomLeft,
        ]
        .into_iter()
        .zip(r)
        {
            self.push(Op::Set {
                id,
                prop,
                to,
                motion,
            });
        }
        self
    }

    /// Fill colour as straight RGBA, 0..1.
    pub fn color(&mut self, id: LayerId, rgba: [f32; 4], motion: Option<Motion>) -> &mut Self {
        for (prop, to) in [Prop::Red, Prop::Green, Prop::Blue, Prop::Alpha]
            .into_iter()
            .zip(rgba)
        {
            self.push(Op::Set {
                id,
                prop,
                to,
                motion,
            });
        }
        self
    }

    /// A border inside the layer's edge: `width` pixels of straight RGBA `rgba` (0 width: none).
    pub fn border(&mut self, id: LayerId, width: f32, rgba: [f32; 4]) -> &mut Self {
        for (prop, to) in [
            (Prop::BorderWidth, width),
            (Prop::BorderRed, rgba[0]),
            (Prop::BorderGreen, rgba[1]),
            (Prop::BorderBlue, rgba[2]),
            (Prop::BorderAlpha, rgba[3]),
        ] {
            self.push(Op::Set {
                id,
                prop,
                to,
                motion: None,
            });
        }
        self
    }

    /// Restacks `parent`'s children (the roots when `None`), bottom to top: [`Op::Order`].
    pub fn order(&mut self, parent: Option<LayerId>, children: Vec<LayerId>) -> &mut Self {
        self.push(Op::Order { parent, children })
    }

    /// Clips the layer (content and children) to `r`, in its own coordinates.
    pub fn clip(&mut self, id: LayerId, r: Rect, motion: Option<Motion>) -> &mut Self {
        self.push(Op::Clip(id, true));
        for (prop, to) in [
            (Prop::ClipX, r.x),
            (Prop::ClipY, r.y),
            (Prop::ClipWidth, r.w),
            (Prop::ClipHeight, r.h),
        ] {
            self.push(Op::Set {
                id,
                prop,
                to,
                motion,
            });
        }
        self
    }
}

/// Hands out layer ids on the logic side, so a transaction can create a layer and refer to it
/// before the render thread has seen either. Removal frees the whole subtree's ids.
#[derive(Debug, Default)]
pub struct Ids {
    slots: Vec<IdSlot>,
    free: Vec<u32>,
    /// Retired layers' slots, with when they were retired: given out again only after
    /// [`RETIRE_HOLD`], when the render thread has long removed them (a reused index would cut
    /// a leaving layer short).
    retired: Vec<(u32, std::time::Instant)>,
}

/// Longer than any exit motion plays (the shell's slowest spring settles within a second).
pub const RETIRE_HOLD: std::time::Duration = std::time::Duration::from_secs(3);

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
        let now = std::time::Instant::now();
        while let Some(&(i, at)) = self.retired.first() {
            if now.duration_since(at) < RETIRE_HOLD {
                break;
            }
            self.retired.remove(0);
            self.free.push(i);
        }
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

    /// Retires `id` and its subtree in `tx` ([`Op::Retire`]): theirs no longer, their slots
    /// held until the exit has played.
    pub fn retire(&mut self, tx: &mut Transaction, id: LayerId) {
        if !self.live(id) {
            return;
        }
        tx.push(Op::Retire(id));
        let now = std::time::Instant::now();
        for i in self.subtree(id) {
            self.slots[i as usize].live = false;
            self.retired.push((i, now));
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
    pub ch: [Channel; PROPS],
    pub clip: bool,
    /// Its children are placed from its centre ([`Op::Centred`]).
    pub centred: bool,
    /// What is behind its shape is blurred ([`Op::Blur`]).
    pub blur: bool,
    /// Its fill's second colour and direction ([`Op::Gradient`]).
    pub gradient: Option<Gradient>,
    /// Its width is its right edge less its left ([`Op::Edges`]).
    pub edges: bool,
    /// Its press ripple's colour ([`Op::RippleColor`]).
    pub ripple_color: [f32; 4],
    /// Leaving: removed when it and everything inside it stop moving ([`Op::Retire`]).
    pub retired: bool,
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
        let mut ch = [Channel::new(0.0); PROPS];
        ch[Prop::Opacity as usize] = Channel::new(1.0);
        ch[Prop::Alpha as usize] = Channel::new(1.0);
        ch[Prop::Scale as usize] = Channel::new(1.0);
        ch[Prop::Morph as usize] = Channel::new(1.0);
        Self {
            gen_,
            parent,
            children: Vec::new(),
            content,
            ch,
            clip: false,
            centred: false,
            gradient: None,
            blur: false,
            edges: false,
            ripple_color: [0.0; 4],
            retired: false,
            last: None,
            dirty: true,
            seen: 0,
            driver: None,
        }
    }

    pub fn get(&self, p: Prop) -> f32 {
        self.ch[p as usize].value()
    }
}

/// The render side's copy of the tree, as of the last applied transaction plus animation.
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
                let parent = parent.filter(|p| self.layer(*p).is_some()).map(|p| p.index);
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
            Op::Retire(id) => {
                if let Some(l) = self.layer_mut(id) {
                    l.retired = true;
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
            Op::Edges(id, on) => {
                if let Some(l) = self.layer_mut(id) {
                    l.edges = on;
                }
            }
            Op::RippleColor(id, c) => {
                if let Some(l) = self.layer_mut(id) {
                    l.ripple_color = c;
                    l.dirty = true;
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
            Op::Centred(id, on) => {
                if let Some(l) = self.layer_mut(id) {
                    l.centred = on;
                    l.dirty = true;
                }
            }
            Op::Set {
                id,
                prop,
                to,
                motion,
            } => {
                if let Some(l) = self.layer_mut(id) {
                    let c = &mut l.ch[prop as usize];
                    match motion {
                        Some(m) if prop.in_pixels() => c.animate_px(to, m),
                        Some(m) => c.animate(to, m),
                        None => c.set(to),
                    }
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

    /// Steps every running animation by `dt` seconds, and every driven layer to the frame shown
    /// at `now` ([`Op::Drive`]). Returns whether any is still running.
    pub fn advance(&mut self, dt: f32, now: std::time::Instant) -> bool {
        let mut any = false;
        for l in self.slots.iter_mut().flatten() {
            for c in &mut l.ch {
                any |= c.step(dt);
            }
            if let Some((d, moving)) = &mut l.driver {
                let ch = &mut l.ch;
                *moving = d.0.step(now, &mut |p, v| ch[p as usize].set(v));
                any |= *moving;
            }
        }
        any
    }

    /// Removes the retired layers whose motion (their own and their subtree's) has played out.
    pub fn reap(&mut self) {
        let done: Vec<LayerId> = self
            .slots
            .iter()
            .enumerate()
            .filter_map(|(i, l)| {
                let l = l.as_ref()?;
                (l.retired && !self.moving(i as u32)).then_some(LayerId {
                    index: i as u32,
                    gen_: l.gen_,
                })
            })
            .collect();
        for id in done {
            self.remove(id);
        }
    }

    fn moving(&self, index: u32) -> bool {
        let mut stack = vec![index];
        while let Some(i) = stack.pop() {
            if let Some(l) = self.slots[i as usize].as_ref() {
                // A breathing layer is not on its way anywhere: it leaves when the rest has.
                if l.ch.iter().any(Channel::arriving) {
                    return true;
                }
                stack.extend_from_slice(&l.children);
            }
        }
        false
    }

    pub fn animating(&self) -> bool {
        self.slots.iter().flatten().any(|l| {
            l.ch.iter().any(Channel::animating) || l.driver.as_ref().is_some_and(|(_, m)| *m)
        })
    }
}
