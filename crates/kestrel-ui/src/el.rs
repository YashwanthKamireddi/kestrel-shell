//! The element: plain data a view function returns (rune `el.rs`). A box laid out by taffy,
//! painted as a fill, a border, text or a picture, with children, an optional key that keeps
//! its layer across commits, and what a press does.

use std::sync::Arc;

use kestrel_scene::text::TextRun;
use kestrel_scene::tiny_skia::Pixmap;
use taffy::prelude::*;

/// What a press does: run with the view's state, then the view runs again. A closure, so it can
/// carry what it acts on (which pill, which window).
pub type Handler<S> = std::rc::Rc<dyn Fn(&mut S)>;

/// What following a drag does, with how far along the element the pointer is (0 to 1).
pub type ScrollHandler<S> = std::rc::Rc<dyn Fn(&mut S, f32)>;

/// What carrying an element does (`on_carry`), with where the pointer is from the element's
/// top-left corner, in px.
pub type CarryHandler<S> = std::rc::Rc<dyn Fn(&mut S, f32, f32)>;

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
    /// A window's live picture in GPU memory instead (`frame`).
    pub(crate) frame: Option<Arc<kestrel_scene::LiveFrame>>,
    /// Marks drawn over a picture, scaled to its box (`ink`).
    pub(crate) ink: Option<Arc<kestrel_scene::ink::Ink>>,
    pub(crate) ring: Option<kestrel_scene::Ring>,
    pub(crate) fillet: Option<kestrel_scene::Corner>,
    pub(crate) on_press: Option<Handler<S>>,
    pub(crate) on_right_press: Option<Handler<S>>,
    pub(crate) on_middle_press: Option<Handler<S>>,
    /// Its destructive action, run by Ctrl+D with the keyboard on it (`on_delete`).
    pub(crate) on_delete: Option<Handler<S>>,
    pub(crate) on_scroll: Option<WheelHandler<S>>,
    /// Followed while held: how far along its width the pointer is (`on_drag`), and the end.
    pub(crate) on_drag: Option<ScrollHandler<S>>,
    pub(crate) on_drag_end: Option<Handler<S>>,
    /// Carried while held: where the pointer is from its corner (`on_carry`).
    pub(crate) on_carry: Option<CarryHandler<S>>,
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
    /// Its pointer target runs up to the surface's top edge (`reach_top`).
    pub(crate) reach_top: bool,
    /// Its pointer target runs this far past each side (`reach_sides`).
    pub(crate) reach_x: f32,
    /// At most this tall; its content scrolls inside it (`scroll`).
    pub(crate) scroll: Option<f32>,
    /// Kept inside the scroll box around it (`reveal`).
    pub(crate) reveal: bool,
    /// Tab reads what is in it before what comes after it (`focus_group`).
    pub(crate) focus_group: bool,
    /// What the pointer arriving over it does (`on_hover`).
    pub(crate) on_hover: Option<Handler<S>>,
    /// What the pointer moving onto it does (`on_pointed`).
    pub(crate) on_pointed: Option<Handler<S>>,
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
    /// What is behind it is blurred by the compositor (`blur`).
    pub(crate) blur: bool,
    /// Its fill's second colour and direction (`gradient`, `gradient_across`).
    pub(crate) gradient: Option<kestrel_scene::Gradient>,
    /// Fills while the pointer is over it and while it is held (rune's hover and press
    /// overlays; the kit's state tones): applied by the commit from the input state.
    pub(crate) hover_fill: Option<[f32; 4]>,
    pub(crate) press_fill: Option<[f32; 4]>,
    /// Its opacity while under the pointer, held or the keyboard's (`lit_opacity`).
    pub(crate) lit_opacity: Option<f32>,
    /// A drop shadow: blur, fall, alpha (`shadow`), and how far in from each side (top, right,
    /// bottom, left) it is cast (`shadow_inset`).
    pub(crate) shadow: (f32, f32, f32, [f32; 4]),
    /// Its fill while the keyboard is on it (`focus_fill`).
    pub(crate) focus_fill: Option<[f32; 4]>,
    /// Its edge while the keyboard is on it (`focus_border`).
    pub(crate) focus_border: Option<(f32, [f32; 4])>,
    pub(crate) children: Vec<El<S>>,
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
        frame: None,
        ink: None,
        ring: None,
        fillet: None,
        on_press: None,
        on_right_press: None,
        on_middle_press: None,
        on_delete: None,
        on_scroll: None,
        on_drag: None,
        on_drag_end: None,
        on_carry: None,
        on_adjust: None,
        drag_down: false,
        layer: false,
        beneath: false,
        clip: false,
        reach_top: false,
        reach_x: 0.0,
        scroll: None,
        reveal: false,
        focus_group: false,
        on_hover: None,
        on_pointed: None,
        on_swipe: None,
        on_leave: None,
        input: None,
        mark: None,
        arrive_focused: false,
        arrive_selected: None,
        blur: false,
        gradient: None,
        hover_fill: None,
        press_fill: None,
        lit_opacity: None,
        shadow: (0.0, 0.0, 0.0, [0.0; 4]),
        focus_fill: None,
        focus_border: None,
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

/// A window's live picture in GPU memory (`kestrel_scene::LiveFrame`), at its picture's size
/// until sized: drawn as `image` is, by the GPU, nothing uploaded; each new picture its capture
/// publishes is drawn by the render thread without a commit.
pub fn frame<S>(f: Arc<kestrel_scene::LiveFrame>) -> El<S> {
    let mut e = el();
    if let Some(g) = f.latest() {
        e.style.size = Size {
            width: length(g.width as f32),
            height: length(g.height as f32),
        };
    }
    e.frame = Some(f);
    e
}

/// Marks over a picture (`kestrel_scene::ink`), drawn at the element's size: changed by their
/// owner directly (a point per pointer move), never by a commit, and redrawn by the render
/// thread only where they changed.
pub fn ink<S>(marks: Arc<kestrel_scene::ink::Ink>) -> El<S> {
    let mut e = el();
    e.ink = Some(marks);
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

impl<S> El<S> {
    /// Whether it has a key (`key`).
    #[must_use]
    pub fn has_key(&self) -> bool {
        self.key.is_some()
    }

    /// Keeps this element's layer across commits; unkeyed elements are matched by their place
    /// under their parent.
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

    /// It may shrink below its content's width (what is inside is clipped or cut short), as
    /// CSS's `min-width: 0` on a flex item: by default a flex item is never narrower than its
    /// content, so a row of crumbs pushed its whole row past the panel's edge. Call it after
    /// `w`, `h` and `size`, which turn shrinking off.
    #[must_use]
    pub fn shrinks(mut self) -> Self {
        self.style.min_size.width = length(0.0);
        self.style.flex_shrink = 1.0;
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

    /// Takes the pointer from the surface's top edge down to as far below its box as that
    /// edge is above it, at its own width, whatever box it sits in: a bar button meets the
    /// screen's edge, so the pointer thrown against the top of the screen lands on it (Fitts:
    /// an edge target is infinitely deep; macOS's menu bar and GNOME's top bar take a click
    /// on the screen's top pixel row). Only where it is drawn: an element out of sight
    /// sideways takes nothing.
    #[must_use]
    pub fn reach_top(mut self) -> Self {
        self.reach_top = true;
        self
    }

    /// Takes the pointer `px` past each side of its box too: neighbours `2 × px` apart meet
    /// halfway across the gap between them, so a press between two lands on the nearer and
    /// never on nothing (Fitts; macOS's menu bar items have no dead gap between them).
    #[must_use]
    pub fn reach_sides(mut self, px: f32) -> Self {
        self.reach_x = px;
        self
    }

    /// Shows its content and children only inside its box (CALayer's `masksToBounds`).
    #[must_use]
    pub fn clip(mut self) -> Self {
        self.clip = true;
        self
    }

    /// At most `max_h` tall, its content (one child) scrolling up and down inside it when
    /// taller, clipped to it: the wheel over it and `Ui::scroll_keys` move it, and its position
    /// is kept across commits. Elements scrolled out of it take no pointer.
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

    /// A focus group: Tab goes through everything in it (in reading order) before what comes
    /// after it in the tree, as GTK's containers chain focus (a window's sidebar, then its
    /// page, never across both row by row). Arrows still go by place.
    #[must_use]
    pub fn focus_group(mut self) -> Self {
        self.focus_group = true;
        self
    }

    /// Frosted glass: the compositor blurs what is behind its shape (its box and radius, where
    /// it is on screen).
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

    /// Its key, if it has one.
    pub fn key_name(&self) -> Option<&str> {
        self.key.as_deref()
    }

    #[must_use]
    pub fn on_press(mut self, f: impl Fn(&mut S) + 'static) -> Self {
        self.on_press = Some(std::rc::Rc::new(f));
        self
    }

    /// The pointer is on it: told when its place comes into it, whether the pointer moved or
    /// the element came under it (a panel opened, a card grown under a resting pointer).
    /// Presence: a card held open while the pointer rests on it (`on_leave` its twin). Never a
    /// selection: that is `on_pointed`.
    #[must_use]
    pub fn on_hover(mut self, f: impl Fn(&mut S) + 'static) -> Self {
        self.on_hover = Some(std::rc::Rc::new(f));
        self
    }

    /// The pointer moved onto it: told only for the pointer's own motion, never for a view
    /// drawn again under a resting pointer or a panel opened under it (`Ui::arrived`).
    /// Selection: a list's row, a menu's item, which the keys move in too (row C2).
    #[must_use]
    pub fn on_pointed(mut self, f: impl Fn(&mut S) + 'static) -> Self {
        self.on_pointed = Some(std::rc::Rc::new(f));
        self
    }

    /// Swiped away sideways (a notification card): pressed and moved sideways it follows the
    /// pointer (its tap is off); let go past a third of its width it is off that way and `f`
    /// runs; short of that it is back at its place.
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

    /// Its destructive action (a notification dismissed): Ctrl+D with the keyboard on it, even
    /// from a search field (Raycast's Remove chord), and Delete or Backspace when no field has
    /// the keyboard; inside a field those two edit its text (docs/DESIGN.md principle 12).
    #[must_use]
    pub fn on_delete(mut self, f: impl Fn(&mut S) + 'static) -> Self {
        self.on_delete = Some(std::rc::Rc::new(f));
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

    /// Carried while held (a window taken to another workspace): `f` gets where the pointer is
    /// from this element's top-left corner, in px, as the button goes down on it and as it
    /// moves, out of its box too; `on_drag_end` is told when it is let go (in place of a press:
    /// whether it was a click is the carrier's to say, by how far it went).
    #[must_use]
    pub fn on_carry(mut self, f: impl Fn(&mut S, f32, f32) + 'static) -> Self {
        self.on_carry = Some(std::rc::Rc::new(f));
        self
    }

    /// When a drag (`on_drag`) or a carry (`on_carry`) is let go.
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
    /// keyboard is on it: a button that sits a little dimmed and brightens when aimed at.
    #[must_use]
    pub fn lit_opacity(mut self, o: f32) -> Self {
        self.lit_opacity = Some(o);
        self
    }

    /// A soft drop shadow under it (elevation): blurred by `blur`, falling `fall` pixels down,
    /// black at `alpha`.
    #[must_use]
    pub fn shadow(mut self, blur: f32, fall: f32, alpha: f32) -> Self {
        self.shadow = (blur, fall, alpha, self.shadow.3);
        self
    }

    /// Its shadow cast by its box drawn in from each side (top, right, bottom, left) by these;
    /// the box itself is never shadowed. A side joined to something casts none there, fading
    /// in away from it.
    #[must_use]
    pub fn shadow_inset(mut self, inset: [f32; 4]) -> Self {
        self.shadow.3 = inset;
        self
    }

    /// Its fill while the keyboard is on it (the kit's focus look, one step above hover).
    #[must_use]
    pub fn focus_fill(mut self, rgba: [f32; 4]) -> Self {
        self.focus_fill = Some(rgba);
        self
    }

    /// Its edge while the keyboard is on it, `width` wide (the hairline look's keyboard row:
    /// a strong hairline over its fill, as Raycast marks it).
    #[must_use]
    pub fn focus_border(mut self, width: f32, rgba: [f32; 4]) -> Self {
        self.focus_border = Some((width, rgba));
        self
    }

    /// Whether the pointer can land on it.
    pub(crate) fn interactive(&self) -> bool {
        self.on_press.is_some()
            || self.on_hover.is_some()
            || self.on_pointed.is_some()
            || self.on_swipe.is_some()
            || self.on_leave.is_some()
            || self.input.is_some()
            || self.on_right_press.is_some()
            || self.on_middle_press.is_some()
            || self.on_scroll.is_some()
            || self.on_drag.is_some()
            || self.on_carry.is_some()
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
