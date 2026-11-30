//! The element: plain data a view function returns (rune `el.rs`). A box laid out by taffy,
//! painted as a fill, a border, text or a picture, with children, an optional key that keeps
//! its layer across commits, the motion its changes play with, and what a press does.

use std::sync::Arc;

use kestrel_scene::Motion;
use kestrel_scene::text::TextRun;
use kestrel_scene::tiny_skia::Pixmap;
use taffy::prelude::*;

/// What a press does: run with the view's state, then the view runs again. A closure, so it can
/// carry what it acts on (which pill, which window).
pub type Handler<S> = std::rc::Rc<dyn Fn(&mut S)>;

/// What following a drag does, with how far along the element the pointer is (0 to 1).
pub type ScrollHandler<S> = std::rc::Rc<dyn Fn(&mut S, f32)>;

/// A scroll: a mouse wheel's notches, or a touchpad's pixels (up / away: positive). Kept
/// apart, as iced's `ScrollDelta`: a touchpad sends many small steps, a wheel few big ones.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Wheel {
    Lines(f32),
    Pixels(f32),
}

/// What scrolling over an element does (`on_scroll`).
pub type WheelHandler<S> = std::rc::Rc<dyn Fn(&mut S, Wheel)>;

/// One element of a view.
pub struct El<S> {
    pub(crate) key: Option<String>,
    pub(crate) style: Style,
    pub(crate) fill: Option<[f32; 4]>,
    /// Corner radii, clockwise from the top left.
    pub(crate) radius: [f32; 4],
    pub(crate) border: Option<(f32, [f32; 4])>,
    pub(crate) opacity: f32,
    pub(crate) text: Option<Arc<TextRun>>,
    pub(crate) image: Option<Arc<Pixmap>>,
    pub(crate) ring: Option<kestrel_scene::Ring>,
    pub(crate) fillet: Option<kestrel_scene::Corner>,
    /// A Material shape filling its box, how it is turned (degrees clockwise), and how a
    /// change of either plays (`shape`, `rotation`, `shape_motion`).
    pub(crate) shape: Option<kestrel_scene::Shape>,
    pub(crate) rotation: f32,
    pub(crate) shape_motion: Option<Motion>,
    /// A one-off nudge it springs back from (`kick`).
    pub(crate) kick: Option<Kick>,
    /// How a change of its place and size plays (and its tones' too, without `tones`).
    pub(crate) motion: Option<Motion>,
    /// How a change of its tones plays: colour, opacity, corners, shadow, scale (`tones`).
    pub(crate) tones: Option<Motion>,
    /// Its place follows a scroll: how a wheel notch or a key moves it (`glide`).
    pub(crate) glide: Option<Motion>,
    /// How a let-go swipe flies it out or brings it back (`swipe_motion`).
    pub(crate) swipe_motion: Option<Motion>,
    pub(crate) snap_box: bool,
    pub(crate) on_press: Option<Handler<S>>,
    pub(crate) on_right_press: Option<Handler<S>>,
    pub(crate) on_middle_press: Option<Handler<S>>,
    pub(crate) on_scroll: Option<WheelHandler<S>>,
    /// Followed while held: how far along its width the pointer is (`on_drag`), and the end.
    pub(crate) on_drag: Option<ScrollHandler<S>>,
    pub(crate) on_drag_end: Option<Handler<S>>,
    /// Stepped from the keyboard while it is on it (`on_adjust`).
    pub(crate) on_adjust: Option<ScrollHandler<S>>,
    /// Its drag follows the pointer down its height, not across its width (`drag_down`).
    pub(crate) drag_down: bool,
    /// Laid out on its own over its parent's box (`layer`), out of the flow.
    pub(crate) layer: bool,
    /// That layer lies under its parent's other children, not over them (`beneath`).
    pub(crate) beneath: bool,
    /// Its children show only inside its box (`clip`).
    pub(crate) clip: bool,
    /// At most this tall; its content scrolls inside it (`scroll`).
    pub(crate) scroll: Option<f32>,
    /// Kept inside the scroll box around it (`reveal`).
    pub(crate) reveal: bool,
    /// What the pointer arriving over it does (`on_hover`).
    pub(crate) on_hover: Option<Handler<S>>,
    /// What swiping it away sideways does (`on_swipe`).
    pub(crate) on_swipe: Option<Handler<S>>,
    /// What the pointer leaving it does (`on_leave`).
    pub(crate) on_leave: Option<Handler<S>>,
    /// A text field's text and handlers (`field`).
    pub(crate) input: Option<crate::field::Input<S>>,
    /// The part of its field the commit places (caret, selection).
    pub(crate) mark: Option<crate::field::Mark>,
    /// A field that takes the keyboard when it appears (`focus_on_arrival`).
    pub(crate) arrive_focused: bool,
    /// The part of its text selected as it arrives (`select_on_arrival`), in characters.
    pub(crate) arrive_selected: Option<(usize, usize)>,
    /// Its children are placed from its centre, so they stay centred while it resizes (`morph`).
    pub(crate) centred: bool,
    /// What is behind it is blurred by the compositor (`blur`).
    pub(crate) blur: bool,
    /// Its fill's second colour and direction (`gradient`, `gradient_across`).
    pub(crate) gradient: Option<kestrel_scene::Gradient>,
    /// Its opacity breathes while set (`breathe`).
    pub(crate) pulse: Option<Motion>,
    /// Its edges move on springs of their own: the leading one and the trailing one (`stretch`).
    pub(crate) stretch: Option<(Motion, Motion)>,
    /// How it looks while not there: it plays from this when it appears and to it when it
    /// leaves (`away`).
    pub(crate) away: Option<Away>,
    /// How its appearance plays, if not with its motion (`enter`).
    pub(crate) enter: Option<Motion>,
    /// How it leaves, if not with its motion (`El::leave`).
    pub(crate) leave: Option<Motion>,
    /// What it leaves to, if not its `away` look (`El::exit`).
    pub(crate) exit: Option<Away>,
    /// Fills while the pointer is over it and while it is held (rune's hover and press
    /// overlays; the kit's state tones): applied by the commit from the input state, so the
    /// change animates on the render thread with the element's motion.
    pub(crate) hover_fill: Option<[f32; 4]>,
    pub(crate) press_fill: Option<[f32; 4]>,
    /// Its opacity while under the pointer, held or the keyboard's (`lit_opacity`).
    pub(crate) lit_opacity: Option<f32>,
    /// Its size while held and while the pointer is over it, and how that change plays
    /// (`press_scale`).
    pub(crate) press_scale: Option<PressScale>,
    /// Its corners while held (`press_radius`).
    pub(crate) press_radius: Option<f32>,
    /// A ripple from where it is pressed (`ripple`).
    pub(crate) ripple: Option<Ripple>,
    /// A drop shadow: blur, fall, alpha (`shadow`).
    pub(crate) shadow: (f32, f32, f32),
    /// Its fill while the keyboard is on it (`focus_fill`).
    pub(crate) focus_fill: Option<[f32; 4]>,
    pub(crate) children: Vec<El<S>>,
}

/// An element's size while held and while hovered ([`El::press_scale`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PressScale {
    pub pressed: f32,
    pub hovered: f32,
    pub motion: Option<Motion>,
}

/// A press ripple ([`El::ripple`]): its colour, how it spreads and how it fades.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ripple {
    pub color: [f32; 4],
    pub spread: Motion,
    pub fade: Motion,
}

/// A one-off nudge (`El::kick`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Kick {
    /// Changes each time it is to play.
    pub round: u64,
    /// Degrees it is turned to at once.
    pub turn: f32,
    /// What it is scaled to at once (1: not).
    pub scale: f32,
    /// How it goes back to rest.
    pub motion: Motion,
}

/// How an element looks while not there ([`El::away`]): its opacity, and a width or height it
/// narrows or flattens to (from its leading edge; a clipping box hides what it holds as it does).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Away {
    pub opacity: f32,
    pub width: Option<f32>,
    pub height: Option<f32>,
    /// How far below its place it is (it rises in, sinks out).
    pub rise: f32,
    /// Its size about its own centre (1: as it is): it grows in from small and shrinks out,
    /// unclipped (iOS's status indicators).
    pub scale: f32,
    /// How far right of its place it is (left if negative): it drifts in from, or out to, a
    /// side.
    pub slide: f32,
}

impl Away {
    /// Faded out.
    pub const FADE: Away = Away {
        opacity: 0.0,
        width: None,
        height: None,
        rise: 0.0,
        scale: 1.0,
        slide: 0.0,
    };

    /// Also `by` pixels below its place: it rises into place as it appears.
    #[must_use]
    pub fn rise(self, by: f32) -> Away {
        Away { rise: by, ..self }
    }

    /// Also `k` times its size, about its centre.
    #[must_use]
    pub fn scale(self, k: f32) -> Away {
        Away { scale: k, ..self }
    }

    /// Also `dx` pixels right of its place (left if negative).
    #[must_use]
    pub fn slide(self, dx: f32) -> Away {
        Away { slide: dx, ..self }
    }

    /// Also no width.
    #[must_use]
    pub fn narrow(self) -> Away {
        Away {
            width: Some(0.0),
            ..self
        }
    }
}

/// A box (no layout direction of its own: a column, as CSS's block).
pub fn el<S>() -> El<S> {
    El {
        key: None,
        style: Style {
            flex_direction: FlexDirection::Column,
            ..Style::default()
        },
        fill: None,
        radius: [0.0; 4],
        border: None,
        opacity: 1.0,
        text: None,
        image: None,
        ring: None,
        fillet: None,
        shape: None,
        rotation: 0.0,
        kick: None,
        shape_motion: None,
        motion: None,
        tones: None,
        glide: None,
        swipe_motion: None,
        snap_box: false,
        on_press: None,
        on_right_press: None,
        on_middle_press: None,
        on_scroll: None,
        on_drag: None,
        on_drag_end: None,
        on_adjust: None,
        drag_down: false,
        layer: false,
        beneath: false,
        clip: false,
        scroll: None,
        reveal: false,
        on_hover: None,
        on_swipe: None,
        on_leave: None,
        input: None,
        mark: None,
        arrive_focused: false,
        arrive_selected: None,
        centred: false,
        blur: false,
        gradient: None,
        pulse: None,
        stretch: None,
        away: None,
        enter: None,
        leave: None,
        exit: None,
        hover_fill: None,
        press_fill: None,
        lit_opacity: None,
        press_scale: None,
        press_radius: None,
        ripple: None,
        shadow: (0.0, 0.0, 0.0),
        focus_fill: None,
        children: Vec::new(),
    }
}

/// Children side by side.
pub fn row<S>() -> El<S> {
    let mut e = el();
    e.style.flex_direction = FlexDirection::Row;
    e
}

/// Children one under another.
pub fn col<S>() -> El<S> {
    el()
}

/// A line of text in `color` (straight RGBA), sized by its run.
pub fn text<S>(run: TextRun, color: [f32; 4]) -> El<S> {
    let mut e = el();
    e.text = Some(Arc::new(run));
    e.fill = Some(color);
    e
}

/// A picture, drawn at the element's size.
pub fn image<S>(picture: Arc<Pixmap>) -> El<S> {
    let mut e = el();
    e.style.size = Size {
        width: length(picture.width() as f32),
        height: length(picture.height() as f32),
    };
    e.image = Some(picture);
    e
}

/// A ring gauge `size` across: a `track` circle (straight RGBA) and an arc in `color` filled to
/// `value` (0..1) from the top, clockwise, `width` pixels thick, with round ends.
pub fn ring<S>(value: f32, size: f32, width: f32, color: [f32; 4], track: [f32; 4]) -> El<S> {
    let mut e = el().size(size, size).fill(color);
    e.ring = Some(kestrel_scene::Ring {
        value,
        width,
        track,
        dial: None,
    });
    e
}

/// A dial `size` across (`kestrel_scene::Dial`: a car's instrument): its reading `value`
/// (0..1) as an arc in `color` over a `track` of `width` pixels, ticks, a redline and a needle.
/// A new reading swings the needle to it on the element's motion.
pub fn dial<S>(
    value: f32,
    size: f32,
    width: f32,
    color: [f32; 4],
    track: [f32; 4],
    dial: kestrel_scene::Dial,
) -> El<S> {
    let mut e = el().size(size, size).fill(color);
    e.ring = Some(kestrel_scene::Ring {
        value,
        width,
        track,
        dial: Some(dial),
    });
    e
}

/// A concave corner `size` across in `color`: filled at `corner`, cut by a quarter circle of
/// its size (where a bar hanging from the screen edge meets that edge).
pub fn fillet<S>(corner: kestrel_scene::Corner, size: f32, color: [f32; 4]) -> El<S> {
    let mut e = el().size(size, size).fill(color);
    e.fillet = Some(corner);
    e
}

/// A Material shape (cookie, clover, flower ...) `size` across in `color`. Given another shape
/// later, it morphs into it with its `shape_motion`.
pub fn shape<S>(s: kestrel_scene::Shape, size: f32, color: [f32; 4]) -> El<S> {
    let mut e = el().size(size, size).fill(color);
    e.shape = Some(s);
    e
}

impl<S> El<S> {
    /// Turns its shape `degrees` clockwise about the shape's own centre (a change plays with
    /// its `shape_motion`).
    #[must_use]
    pub fn rotation(mut self, degrees: f32) -> Self {
        self.rotation = degrees;
        self
    }

    /// How a change of its shape or its turn plays (none: at once).
    #[must_use]
    pub fn shape_motion(mut self, m: Motion) -> Self {
        self.shape_motion = Some(m);
        self
    }

    /// Nudged when `k.round` changes (not when it first appears): turned by `k.turn` degrees and
    /// scaled by `k.scale` at once, then springing back to rest with `k.motion` (an
    /// underdamped spring makes it wiggle or bounce: SF Symbols' wiggle and bounce effects).
    /// Turning shows on text and shapes.
    #[must_use]
    pub fn kick(mut self, k: Kick) -> Self {
        self.kick = Some(k);
        self
    }

    /// Whether it has a key (`key`).
    #[must_use]
    pub fn has_key(&self) -> bool {
        self.key.is_some()
    }

    /// How its tones change now: its `tones`, else its `motion` (none: at once). For a parent
    /// that gives it a new `motion` and keeps its hover fades.
    #[must_use]
    pub fn tone_motion(&self) -> Option<Motion> {
        self.tones.or(self.motion)
    }

    /// Whether it says how it comes and goes (`away`).
    #[must_use]
    pub fn has_away(&self) -> bool {
        self.away.is_some()
    }

    /// Keeps this element's layer (and so its animations) across commits; unkeyed elements are
    /// matched by their place under their parent.
    #[must_use]
    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    #[must_use]
    pub fn size(mut self, w: f32, h: f32) -> Self {
        self.style.size = Size {
            width: length(w),
            height: length(h),
        };
        // A size given is the size: never shrunk to fit a full row or column (taffy's and
        // CSS's default `flex-shrink: 1` squeezed fixed columns by different amounts per row,
        // so a list's columns did not line up: the weather's days, 2026-11-22). What should
        // give way says so with `grow` or a `fit`ted text.
        self.style.flex_shrink = 0.0;
        self
    }

    /// At least `w` wide, wider if what it holds needs it (CSS's `min-width`), never shrunk
    /// below it.
    #[must_use]
    pub fn min_w(mut self, w: f32) -> Self {
        self.style.min_size.width = length(w);
        self.style.flex_shrink = 0.0;
        self
    }

    #[must_use]
    pub fn w(mut self, w: f32) -> Self {
        self.style.size.width = length(w);
        // A size given is the size: never shrunk to fit a full row or column (taffy's and
        // CSS's default `flex-shrink: 1` squeezed fixed columns by different amounts per row,
        // so a list's columns did not line up: the weather's days, 2026-11-22). What should
        // give way says so with `grow` or a `fit`ted text.
        self.style.flex_shrink = 0.0;
        self
    }

    #[must_use]
    pub fn h(mut self, h: f32) -> Self {
        self.style.size.height = length(h);
        // As `w`.
        self.style.flex_shrink = 0.0;
        self
    }

    #[must_use]
    pub fn w_full(mut self) -> Self {
        self.style.size.width = percent(1.0);
        self
    }

    /// `f` (0..1) of its parent's width.
    #[must_use]
    pub fn w_frac(mut self, f: f32) -> Self {
        self.style.size.width = percent(f.clamp(0.0, 1.0));
        self
    }

    #[must_use]
    pub fn h_full(mut self) -> Self {
        self.style.size.height = percent(1.0);
        self
    }

    /// Takes an equal share of the room in its parent's direction, whatever its content (flex
    /// 1 1 0): two growing lanes stay the same width, so what sits between them is centred.
    #[must_use]
    pub fn grow(mut self) -> Self {
        self.style.flex_grow = 1.0;
        self.style.flex_shrink = 1.0;
        self.style.flex_basis = length(0.0);
        self
    }

    /// Lies over its parent's whole box, above its parent's other children (an overlay layer,
    /// as iced's `stack`): out of the flow, laid out on its own in exactly its parent's box.
    #[must_use]
    pub fn layer(mut self) -> Self {
        self.layer = true;
        self
    }

    /// `layer`, but beneath its parent's other children (CSS's negative `z-index`, the first
    /// child of iced's `stack`): a text field's selection, under the words it marks.
    #[must_use]
    pub fn beneath(mut self) -> Self {
        self.layer = true;
        self.beneath = true;
        self
    }

    /// Shows its content and children only inside its box, the clip following the box as it
    /// animates (a capsule that grows reveals what it holds; CALayer's `masksToBounds`).
    #[must_use]
    pub fn clip(mut self) -> Self {
        self.clip = true;
        self
    }

    /// At most `max_h` tall, its content (one child, which should carry the motion a scroll
    /// plays with) scrolling up and down inside it when taller, clipped to it: the wheel over
    /// it and `Ui::scroll_keys` move it, and its position is kept across commits. Elements
    /// scrolled out of it take no pointer.
    #[must_use]
    pub fn scroll(mut self, max_h: f32) -> Self {
        self.scroll = Some(max_h);
        self.clip = true;
        self.style.max_size.height = length(max_h);
        self.style.overflow.y = taffy::style::Overflow::Scroll;
        self
    }

    /// Kept in view inside the scroll box around it: when a commit finds it partly out, the
    /// box scrolls just enough to show it whole (the keyboard's place in a grid).
    #[must_use]
    pub fn reveal(mut self) -> Self {
        self.reveal = true;
        self
    }

    /// Its children are placed from its centre (Core Animation's anchor point), without
    /// clipping them: what it holds stays centred while it resizes, and may show past its edges.
    #[must_use]
    pub fn centred(mut self) -> Self {
        self.centred = true;
        self
    }

    /// A box that resizes to what it holds with its motion, showing it centred and clipped as
    /// it does (the island; the kit's `ui::morph`): its children are placed from its centre
    /// (Core Animation's anchor point), so they stay put while its edges spring.
    #[must_use]
    pub fn morph(mut self) -> Self {
        self.clip = true;
        self.centred = true;
        self
    }

    /// Moving sideways, its edge facing the move goes with `lead` and the other follows with
    /// `trail`, so it reaches out and gathers itself (ii's workspace stretch). Its other changes
    /// play with its motion.
    #[must_use]
    pub fn stretch(mut self, lead: Motion, trail: Motion) -> Self {
        self.stretch = Some((lead, trail));
        self
    }

    /// Breathes (its opacity pulsing, with `Motion::Pulse`) on the render thread, for as long
    /// as the view asks: something in progress (charging, connecting).
    #[must_use]
    pub fn breathe(mut self, pulse: Motion) -> Self {
        self.pulse = Some(pulse);
        self
    }

    /// Frosted glass: the compositor blurs what is behind its shape (its box and radius, where
    /// it is on screen each frame, mid-motion included).
    #[must_use]
    pub fn blur(mut self) -> Self {
        self.blur = true;
        self
    }

    /// Its fill runs from its fill colour at the top to `bottom` (straight RGBA) at the bottom.
    #[must_use]
    pub fn gradient(mut self, bottom: [f32; 4]) -> Self {
        self.gradient = Some(kestrel_scene::Gradient {
            to: bottom,
            across: false,
        });
        self
    }

    /// Its fill runs from its fill colour on the left to `right` (straight RGBA) on the right.
    #[must_use]
    pub fn gradient_across(mut self, right: [f32; 4]) -> Self {
        self.gradient = Some(kestrel_scene::Gradient {
            to: right,
            across: true,
        });
        self
    }

    #[must_use]
    pub fn gap(mut self, g: f32) -> Self {
        self.style.gap = Size {
            width: length(g),
            height: length(g),
        };
        self
    }

    /// Inside space: horizontal and vertical.
    #[must_use]
    pub fn padding(mut self, x: f32, y: f32) -> Self {
        self.style.padding = Rect {
            left: length(x),
            right: length(x),
            top: length(y),
            bottom: length(y),
        };
        self
    }

    /// Inside space on each side: left, top, right, bottom.
    #[must_use]
    pub fn pad(mut self, left: f32, top: f32, right: f32, bottom: f32) -> Self {
        self.style.padding = Rect {
            left: length(left),
            right: length(right),
            top: length(top),
            bottom: length(bottom),
        };
        self
    }

    /// Placed `x`, `y` from where the flow would put it (its leading margins): with a layer,
    /// an element at a point of its parent's box.
    #[must_use]
    pub fn at(mut self, x: f32, y: f32) -> Self {
        self.style.margin.left = length(x);
        self.style.margin.top = length(y);
        self
    }

    /// Children centred both ways.
    #[must_use]
    pub fn center(mut self) -> Self {
        self.style.justify_content = JustifyContent::CENTER;
        self.style.align_items = AlignItems::CENTER;
        self
    }

    /// Children centred across the direction (a row: vertically).
    #[must_use]
    pub fn center_cross(mut self) -> Self {
        self.style.align_items = AlignItems::CENTER;
        self
    }

    /// Children at the start across the direction, each its own size (a row: top-aligned, not
    /// stretched to the tallest).
    #[must_use]
    pub fn start_cross(mut self) -> Self {
        self.style.align_items = AlignItems::START;
        self
    }

    /// Children at the end across the direction (a column: on the right).
    #[must_use]
    pub fn end_cross(mut self) -> Self {
        self.style.align_items = AlignItems::END;
        self
    }

    /// Children pushed to the end of the direction.
    #[must_use]
    pub fn end(mut self) -> Self {
        self.style.justify_content = JustifyContent::END;
        self
    }

    /// Fill colour, straight RGBA (for text: its colour).
    #[must_use]
    pub fn fill(mut self, rgba: [f32; 4]) -> Self {
        self.fill = Some(rgba);
        self
    }

    #[must_use]
    pub fn radius(mut self, r: f32) -> Self {
        self.radius = [r; 4];
        self
    }

    /// Each corner's radius, clockwise from the top left (CSS's order): a bar hanging from the
    /// screen edge is square at the top; a run of connected buttons is round only at its ends.
    /// Corners that would overlap are scaled down together, so a pill stays a pill.
    #[must_use]
    pub fn corners(
        mut self,
        top_left: f32,
        top_right: f32,
        bottom_right: f32,
        bottom_left: f32,
    ) -> Self {
        self.radius = [top_left, top_right, bottom_right, bottom_left];
        self
    }

    /// A border inside the edge.
    #[must_use]
    pub fn border(mut self, width: f32, rgba: [f32; 4]) -> Self {
        self.border = Some((width, rgba));
        self
    }

    #[must_use]
    pub fn opacity(mut self, o: f32) -> Self {
        self.opacity = o;
        self
    }

    /// Its place and size change at once, whatever its motion: its colour and opacity still
    /// play (Core Animation animates each property on its own). A pill whose width follows
    /// its content, without sliding what is beside it.
    #[must_use]
    pub fn snap_box(mut self) -> Self {
        self.snap_box = true;
        self
    }

    /// How a change of this element's place, size, colour or opacity plays (on the render
    /// thread); without one it changes at once. Its tones play with `tones` instead when it
    /// has one.
    #[must_use]
    pub fn motion(mut self, m: Motion) -> Self {
        self.motion = Some(m);
        self
    }

    /// How a change of its tones plays (its colour, opacity, corners, shadow and scale: a
    /// hover fading in), its place and size keeping its `motion` (none: at once). Two tracks,
    /// as Material's effects and spatial springs and Core Animation's per-property animations:
    /// a control's hover fade never slides it when its list reflows, so a reflow moves every
    /// row and every label together (the kit's rows slid for 70 ms while the labels and
    /// dividers beside them jumped, 2026-11-25).
    #[must_use]
    pub fn tones(mut self, m: Motion) -> Self {
        self.tones = Some(m);
        self
    }

    /// Its place follows a scroll: a wheel notch or a key glides it there with `m`; a
    /// touchpad's fingers and a dragged scrollbar move it with the hand, at once (the scroll
    /// that last moved, `Ui::set_direct`). Its tones keep their own motion. The content of a
    /// scroll box (`scroll`) and rows a panel places by its own scroll position carry it.
    #[must_use]
    pub fn glide(mut self, m: Motion) -> Self {
        self.glide = Some(m);
        self
    }

    /// How a swipe let go plays (`on_swipe`): flying out, or back to its place. A gesture
    /// with momentum, so it may settle with a little overshoot where nothing else does; its
    /// other changes of place keep its `motion` (none: at once).
    #[must_use]
    pub fn swipe_motion(mut self, m: Motion) -> Self {
        self.swipe_motion = Some(m);
        self
    }

    /// Its key, if it has one.
    pub fn key_name(&self) -> Option<&str> {
        self.key.as_deref()
    }

    /// How it comes and goes ([`El::away`]) and its motion, if it plays that.
    pub fn presence(&self) -> Option<(Away, Motion)> {
        self.away.zip(self.motion)
    }

    /// Appears from `a` and leaves to it, with its motion (SwiftUI's transitions, Core
    /// Animation's removal animations): a leaving element stays drawn, under what is there,
    /// taking no pointer, until it has played out. Without a motion it comes and goes at once.
    #[must_use]
    pub fn away(mut self, a: Away) -> Self {
        self.away = Some(a);
        self
    }

    /// Its appearance (from its `away` look) plays with `m` instead of its motion: parts of
    /// one view arriving one after another (`Motion::after`), while its other changes (hover,
    /// press) keep their own motion.
    #[must_use]
    pub fn enter(mut self, m: Motion) -> Self {
        self.enter = Some(m);
        self
    }

    /// It leaves to `a` instead of its `away` look (which it still appears from): a way out
    /// unlike its way in (SwiftUI's asymmetric transition).
    #[must_use]
    pub fn exit(mut self, a: Away) -> Self {
        self.exit = Some(a);
        self
    }

    /// Its departure (to its `away` look) plays with `m` instead of its motion: what it shows
    /// gone quickly while its place keeps a slower motion (the island's old content fades out
    /// before its shrinking edge would cut it).
    #[must_use]
    pub fn leave(mut self, m: Motion) -> Self {
        self.leave = Some(m);
        self
    }

    #[must_use]
    pub fn on_press(mut self, f: impl Fn(&mut S) + 'static) -> Self {
        self.on_press = Some(std::rc::Rc::new(f));
        self
    }

    /// What the pointer arriving over it does (marking the tile under it).
    #[must_use]
    pub fn on_hover(mut self, f: impl Fn(&mut S) + 'static) -> Self {
        self.on_hover = Some(std::rc::Rc::new(f));
        self
    }

    /// Swiped away sideways (a notification card): pressed and moved sideways it follows the
    /// pointer (its tap is off); let go past a third of its width it flies out that way on
    /// its `swipe_motion` (or its motion) and `f` runs; short of that it springs back.
    #[must_use]
    pub fn on_swipe(mut self, f: impl Fn(&mut S) + 'static) -> Self {
        self.on_swipe = Some(std::rc::Rc::new(f));
        self
    }

    /// What the pointer leaving its box does (a list going back to its resting look).
    #[must_use]
    pub fn on_leave(mut self, f: impl Fn(&mut S) + 'static) -> Self {
        self.on_leave = Some(std::rc::Rc::new(f));
        self
    }

    /// What a right click does.
    #[must_use]
    pub fn on_right_press(mut self, f: impl Fn(&mut S) + 'static) -> Self {
        self.on_right_press = Some(std::rc::Rc::new(f));
        self
    }

    /// What a middle click does.
    #[must_use]
    pub fn on_middle_press(mut self, f: impl Fn(&mut S) + 'static) -> Self {
        self.on_middle_press = Some(std::rc::Rc::new(f));
        self
    }

    /// What scrolling over it does (with the lines scrolled; positive: up).
    #[must_use]
    pub fn on_scroll(mut self, f: impl Fn(&mut S, Wheel) + 'static) -> Self {
        self.on_scroll = Some(std::rc::Rc::new(f));
        self
    }

    /// Stepped from the keyboard while it is on it (a slider, WAI-ARIA's and GTK's keys): `f`
    /// gets the step, a share of the whole: ±0.05 for an arrow, ±0.1 for Page Up/Down, ±1 for
    /// Home/End. The keyboard can reach it (Tab) as it reaches what can be pressed.
    #[must_use]
    pub fn on_adjust(mut self, f: impl Fn(&mut S, f32) + 'static) -> Self {
        self.on_adjust = Some(std::rc::Rc::new(f));
        self
    }

    /// Follows the pointer while held (a slider): `f` gets how far along this element's width
    /// the pointer is, 0 to 1, as it goes down and as it moves.
    #[must_use]
    pub fn on_drag(mut self, f: impl Fn(&mut S, f32) + 'static) -> Self {
        self.on_drag = Some(std::rc::Rc::new(f));
        self
    }

    /// Its drag (`on_drag`) follows the pointer down its height: `f` gets how far down it is,
    /// 0 to 1 (a scrollbar).
    #[must_use]
    pub fn drag_down(mut self) -> Self {
        self.drag_down = true;
        self
    }

    /// When a drag (`on_drag`) is let go.
    #[must_use]
    pub fn on_drag_end(mut self, f: impl Fn(&mut S) + 'static) -> Self {
        self.on_drag_end = Some(std::rc::Rc::new(f));
        self
    }

    /// The fill while the pointer is over it.
    #[must_use]
    pub fn hover_fill(mut self, rgba: [f32; 4]) -> Self {
        self.hover_fill = Some(rgba);
        self
    }

    /// The fill while it is held down.
    #[must_use]
    pub fn press_fill(mut self, rgba: [f32; 4]) -> Self {
        self.press_fill = Some(rgba);
        self
    }

    /// Its opacity (it and what it holds) while the pointer is over it, it is held or the
    /// keyboard is on it, played with its motion: a button that sits a little dimmed and
    /// brightens when aimed at (the bar's buttons on black).
    #[must_use]
    pub fn lit_opacity(mut self, o: f32) -> Self {
        self.lit_opacity = Some(o);
        self
    }

    /// A soft drop shadow under it (elevation): blurred by `blur`, falling `fall` pixels down,
    /// black at `alpha`.
    #[must_use]
    pub fn shadow(mut self, blur: f32, fall: f32, alpha: f32) -> Self {
        self.shadow = (blur, fall, alpha);
        self
    }

    /// A ripple spreads from where it is pressed, inside its shape and under what it holds,
    /// towards its farthest corner with `spread`; let go, it fades with `fade`.
    #[must_use]
    pub fn ripple(mut self, color: [f32; 4], spread: Motion, fade: Motion) -> Self {
        self.ripple = Some(Ripple {
            color,
            spread,
            fade,
        });
        self
    }

    /// Its corners become `r` while held (M3 Expressive's press feedback: a pill tightens into a
    /// rounded square), playing with its motion.
    #[must_use]
    pub fn press_radius(mut self, r: f32) -> Self {
        self.press_radius = Some(r);
        self
    }

    /// Pressed in to `pressed` while held and lifted to `hovered` under the pointer (the kit's
    /// buttons: 0.96 and 1.01), about its centre, with everything inside it, playing with
    /// `motion` (its own: a press is quicker than the element's other changes).
    #[must_use]
    pub fn press_scale(mut self, pressed: f32, hovered: f32, motion: Option<Motion>) -> Self {
        self.press_scale = Some(PressScale {
            pressed,
            hovered,
            motion,
        });
        self
    }

    /// Its fill while the keyboard is on it, shown at once (keyboard moves never animate: the
    /// kit's focus look, one step above hover).
    #[must_use]
    pub fn focus_fill(mut self, rgba: [f32; 4]) -> Self {
        self.focus_fill = Some(rgba);
        self
    }

    /// Whether the pointer can land on it.
    pub(crate) fn interactive(&self) -> bool {
        self.on_press.is_some()
            || self.on_hover.is_some()
            || self.on_swipe.is_some()
            || self.on_leave.is_some()
            || self.input.is_some()
            || self.on_right_press.is_some()
            || self.on_middle_press.is_some()
            || self.on_scroll.is_some()
            || self.on_drag.is_some()
            || self.on_adjust.is_some()
            || self.hover_fill.is_some()
            || self.press_fill.is_some()
    }

    #[must_use]
    pub fn child(mut self, c: El<S>) -> Self {
        self.children.push(c);
        self
    }

    #[must_use]
    pub fn children(mut self, cs: impl IntoIterator<Item = El<S>>) -> Self {
        self.children.extend(cs);
        self
    }
}
