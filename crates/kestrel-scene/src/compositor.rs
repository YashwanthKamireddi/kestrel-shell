//! The render side's work for one frame: step the drivers to the frame's time, flatten the
//! tree into a draw list, find what changed since the last frame (damage), and draw only that.
//!
//! Single-threaded and clock-agnostic: the render thread ([`crate::thread`]) drives it with a
//! real frame clock, the tests with a simulated one. After the first frames nothing here
//! allocates (the lists keep their capacity, the path builder is reused).

use std::time::Instant;

use tiny_skia::{
    BlendMode, Color, FillRule, FilterQuality, GradientStop, LinearGradient, Mask, Paint,
    PathBuilder, Pattern, Pixmap, Point, Shader, SpreadMode, Transform,
};

use crate::geom::{Px, Rect, add_damage};
use crate::scene::{Content, LayerId, Op, Prop, Scene};

/// Damage areas kept apart before they collapse into one.
const DAMAGE_CAP: usize = 8;
/// Anti-aliased edges reach one pixel past a shape's box.
const AA_MARGIN: i32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Rect,
    RoundedRect,
    Text,
    Image,
    Ring,
    Fillet,
    Ink,
}

/// One layer as drawn in a frame, everything resolved to screen space. Two frames with equal
/// commands for a layer show the same pixels for it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrawCmd {
    pub layer: LayerId,
    pub kind: Kind,
    pub rect: Rect,
    /// Corner radii, clockwise from the top left, as set (fitted to the box when drawn).
    pub radius: [f32; 4],
    /// Straight RGBA with the layer's (inherited) opacity already in alpha.
    pub color: [f32; 4],
    /// Border width (0: none) and straight RGBA, opacity in alpha (rects and rounded rects).
    pub border: f32,
    pub border_color: [f32; 4],
    pub opacity: f32,
    /// The ancestors' and its own clip, in screen pixels.
    pub clip: Px,
    /// The pixels it can touch: its box (plus anti-aliasing) inside `clip`.
    pub bounds: Px,
    /// What is behind its shape is blurred (`Op::Blur`).
    pub blur: bool,
    /// Its fill's second colour (opacity applied) and direction (`Op::Gradient`).
    pub gradient: Option<crate::scene::Gradient>,
    /// The total scale it is drawn at (its own and everything above it), for text and strokes.
    pub scale: f32,
    /// A drop shadow drawn under it: blur, fall (down) and black's alpha (opacity in it).
    /// Its shadow: blur, fall, alpha, and the casting box's insets (top, right, bottom, left:
    /// `Prop::ShadowTop`…).
    pub shadow: Option<(f32, f32, f32, [f32; 4])>,
    /// A concave corner's filled corner (`Content::Fillet`).
    pub corner: Option<crate::scene::Corner>,
    /// How full a ring is (`Content::Ring`), its arc from the top.
    pub fraction: f32,
    /// The revision of the marks it draws (`Content::Ink`): what changed since another is
    /// that one's damage, not its box.
    pub ink: u64,
}

#[derive(Clone, Copy)]
struct Visit {
    index: u32,
    x: f32,
    y: f32,
    /// The scale everything above it applies (positions and sizes inside it are multiplied).
    k: f32,
    opacity: f32,
    clip: Px,
}

pub struct Compositor {
    scene: Scene,
    /// The target's size: frames are built for it whether or not the CPU draws them.
    width: u32,
    height: u32,
    /// What the CPU draws into ([`Compositor::raster`]); one pixel while a GPU target draws the
    /// frames instead (`release_pixels`), so it costs nothing then.
    pixmap: Pixmap,
    /// Full-size, never written: only its rectangle hint (vendored tiny-skia patch) is used, so
    /// a clip is a scan clip with no per-pixel mask stage.
    mask: Mask,
    frame_no: u64,
    /// A transaction was applied since the last frame.
    changed: bool,
    cmds: Vec<DrawCmd>,
    damage: Vec<Px>,
    stack: Vec<Visit>,
    path: Option<PathBuilder>,
    text: crate::text::Painter,
    shadows: crate::shadow::Shadows,
}

impl Compositor {
    /// Whether `new` takes a `width` × `height` target (not zero, not too large for a pixmap),
    /// without making one.
    pub fn fits(width: u32, height: u32) -> bool {
        width > 0
            && height > 0
            && i32::try_from(width)
                .ok()
                .and_then(|w| w.checked_mul(4))
                .and_then(|row| (row as usize).checked_mul(height as usize))
                .is_some()
    }

    /// A transparent `width` × `height` target. `None` for a zero or huge size.
    pub fn new(width: u32, height: u32) -> Option<Self> {
        Some(Self {
            scene: Scene::default(),
            width,
            height,
            pixmap: Pixmap::new(width, height)?,
            mask: Mask::new(width, height)?,
            frame_no: 0,
            changed: false,
            cmds: Vec::new(),
            damage: Vec::new(),
            stack: Vec::new(),
            path: Some(PathBuilder::new()),
            text: crate::text::Painter::default(),
            shadows: crate::shadow::Shadows::default(),
        })
    }

    /// The target is now `width` × `height` (a window the compositor resized): the next frame
    /// draws all of it. False for a zero or huge size (the old size stays).
    pub fn resize(&mut self, width: u32, height: u32) -> bool {
        let (Some(pixmap), Some(mask)) = (Pixmap::new(width, height), Mask::new(width, height))
        else {
            return false;
        };
        self.pixmap = pixmap;
        self.mask = mask;
        self.width = width;
        self.height = height;
        self.scene
            .uncovered
            .push(Px::new(0, 0, width as i32, height as i32));
        self.changed = true;
        true
    }

    /// The next frame draws all of it again (the fonts changed: text that had no glyph gets
    /// one).
    pub fn redraw_all(&mut self) {
        let (w, h) = (self.width as i32, self.height as i32);
        self.scene.uncovered.push(Px::new(0, 0, w, h));
        self.changed = true;
    }

    pub fn apply(&mut self, ops: impl IntoIterator<Item = Op>) {
        for op in ops {
            self.scene.apply(op);
            self.changed = true;
        }
    }

    /// Something to draw on the next frame: a change not yet shown, or a driver on its way
    /// (`Op::Drive`).
    pub fn busy(&self) -> bool {
        self.changed || !self.scene.uncovered.is_empty() || self.scene.driven()
    }

    /// Draws the frame shown at `now`. Returns whether anything changed (damage is non-empty).
    pub fn frame(&mut self, now: Instant) -> bool {
        self.frame_for(now, true)
    }

    /// The frame shown at `now`: drivers stepped to it, its draw list and damage worked out,
    /// and, when `pixels`, drawn on the CPU into [`Compositor::pixmap`]. Without (a GPU target
    /// draws the draw list itself) nothing is rasterised. Returns whether anything changed.
    pub fn frame_for(&mut self, now: Instant, pixels: bool) -> bool {
        self.scene.drive(now);
        self.frame_no += 1;
        self.changed = false;
        // Pixels given up for a GPU target: back at full size, and all of them drawn again.
        let fresh =
            pixels && (self.pixmap.width(), self.pixmap.height()) != (self.width, self.height);
        if fresh {
            if let (Some(p), Some(m)) = (
                Pixmap::new(self.width, self.height),
                Mask::new(self.width, self.height),
            ) {
                self.pixmap = p;
                self.mask = m;
            }
            self.scene
                .uncovered
                .push(Px::new(0, 0, self.width as i32, self.height as i32));
        }
        self.build();
        if pixels {
            self.raster();
            self.text.end_frame();
        }
        !self.damage.is_empty()
    }

    /// A GPU target draws the frames from now on: the CPU's full-size pixels are let go (a
    /// panel's are megabytes). The next frame drawn on the CPU makes them again, whole.
    pub fn release_pixels(&mut self) {
        if let (Some(p), Some(m)) = (Pixmap::new(1, 1), Mask::new(1, 1)) {
            self.pixmap = p;
            self.mask = m;
        }
        self.text = crate::text::Painter::default();
        self.shadows = crate::shadow::Shadows::default();
    }

    /// What a layer shows, for a target that draws the draw list itself.
    pub fn content(&self, id: LayerId) -> Option<&Content> {
        self.scene.layer(id).map(|l| &l.content)
    }

    /// The target's size, in pixels.
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Flattens the tree into this frame's draw list and finds the damage against the last.
    fn build(&mut self) {
        let frame = self.frame_no;
        let screen = Px::new(0, 0, self.width as i32, self.height as i32);
        self.cmds.clear();
        self.damage.clear();
        for d in self.scene.uncovered.drain(..) {
            add_damage(&mut self.damage, d.intersect(&screen), DAMAGE_CAP);
        }
        self.stack.clear();
        for &r in self.scene.roots.iter().rev() {
            self.stack.push(Visit {
                index: r,
                x: 0.0,
                y: 0.0,
                k: 1.0,
                opacity: 1.0,
                clip: screen,
            });
        }
        while let Some(v) = self.stack.pop() {
            let Some(l) = self.scene.slots[v.index as usize].as_mut() else {
                continue;
            };
            l.seen = frame;
            let opacity = v.opacity * l.get(Prop::Opacity).clamp(0.0, 1.0);
            // Laid out in its parent's (scaled) space, then scaled about its own centre.
            let laid = Rect::new(
                v.x + l.get(Prop::X) * v.k,
                v.y + l.get(Prop::Y) * v.k,
                l.get(Prop::Width).max(0.0) * v.k,
                l.get(Prop::Height).max(0.0) * v.k,
            );
            let own = l.get(Prop::Scale).max(0.0);
            let k = v.k * own;
            let rect = if own == 1.0 {
                laid
            } else {
                let (w, h) = (laid.w * own, laid.h * own);
                Rect::new(
                    laid.x + (laid.w - w) / 2.0,
                    laid.y + (laid.h - h) / 2.0,
                    w,
                    h,
                )
            };
            let clip = if l.clip {
                let c = Rect::new(
                    rect.x + l.get(Prop::ClipX) * k,
                    rect.y + l.get(Prop::ClipY) * k,
                    l.get(Prop::ClipWidth).max(0.0) * k,
                    l.get(Prop::ClipHeight).max(0.0) * k,
                );
                v.clip.intersect(&Px::rounded(c))
            } else {
                v.clip
            };
            let kind = match l.content {
                Content::Group => None,
                Content::Rect => Some(Kind::Rect),
                Content::RoundedRect => Some(Kind::RoundedRect),
                Content::Text(_) => Some(Kind::Text),
                Content::Image(_) | Content::Frame(_) => Some(Kind::Image),
                Content::Ring(_) => Some(Kind::Ring),
                Content::Fillet(_) => Some(Kind::Fillet),
                Content::Ink(_) => Some(Kind::Ink),
            };
            let cmd = kind.and_then(|kind| {
                let color = [
                    l.get(Prop::Red).clamp(0.0, 1.0),
                    l.get(Prop::Green).clamp(0.0, 1.0),
                    l.get(Prop::Blue).clamp(0.0, 1.0),
                    l.get(Prop::Alpha).clamp(0.0, 1.0) * opacity,
                ];
                // A shadow reaches past the box (by its blur, and down by its fall).
                let shadow = {
                    let a = l.get(Prop::ShadowAlpha) * opacity;
                    (a > 0.0 && matches!(kind, Kind::Rect | Kind::RoundedRect | Kind::Image)).then(
                        || {
                            (
                                l.get(Prop::ShadowBlur).max(0.0) * k,
                                l.get(Prop::ShadowY) * k,
                                a,
                                [
                                    Prop::ShadowTop,
                                    Prop::ShadowRight,
                                    Prop::ShadowBottom,
                                    Prop::ShadowLeft,
                                ]
                                .map(|p| l.get(p).max(0.0) * k),
                            )
                        },
                    )
                };
                let reach = match shadow {
                    Some((blur, y, _, _)) => {
                        let r = crate::shadow::reach(blur);
                        Rect::new(
                            rect.x - r,
                            rect.y - r + y.min(0.0),
                            rect.w + 2.0 * r,
                            rect.h + 2.0 * r + y.abs(),
                        )
                    }
                    None => rect,
                };
                let bounds = Px::around(reach, AA_MARGIN).intersect(&clip);
                // A clear box with a border is still seen: its border (a selection ring); so is
                // one with a shadow: its shadow (a see-through card's, cast by a clear box under
                // it, never under itself).
                let bordered = l.get(Prop::BorderWidth) > 0.0 && l.get(Prop::BorderAlpha) > 0.0;
                let visible = !bounds.is_empty()
                    && opacity > 0.0
                    // A ring shows its track whatever its reading's colour.
                    && (matches!(kind, Kind::Image | Kind::Ring | Kind::Ink)
                        || color[3] > 0.0
                        || bordered
                        || shadow.is_some());
                visible.then_some(DrawCmd {
                    layer: LayerId {
                        index: v.index,
                        gen_: l.gen_,
                    },
                    kind,
                    rect,
                    radius: {
                        // Square corners everywhere while `square` is asked (game mode).
                        let k = if square() { 0.0 } else { k };
                        [
                            l.get(Prop::RadiusTopLeft).max(0.0) * k,
                            l.get(Prop::RadiusTopRight).max(0.0) * k,
                            l.get(Prop::RadiusBottomRight).max(0.0) * k,
                            l.get(Prop::RadiusBottomLeft).max(0.0) * k,
                        ]
                    },
                    border: l.get(Prop::BorderWidth).max(0.0) * k,
                    scale: k,
                    shadow,
                    border_color: [
                        l.get(Prop::BorderRed).clamp(0.0, 1.0),
                        l.get(Prop::BorderGreen).clamp(0.0, 1.0),
                        l.get(Prop::BorderBlue).clamp(0.0, 1.0),
                        l.get(Prop::BorderAlpha).clamp(0.0, 1.0) * opacity,
                    ],
                    color,
                    opacity,
                    clip,
                    bounds,
                    blur: l.blur,
                    gradient: l.gradient.map(|g| {
                        let [r, gr, b, a] = g.to;
                        crate::scene::Gradient {
                            to: [r, gr, b, a * opacity],
                            ..g
                        }
                    }),
                    corner: match l.content {
                        Content::Fillet(c) => Some(c),
                        _ => None,
                    },
                    fraction: match &l.content {
                        Content::Ring(r) => r.value,
                        _ => 0.0,
                    },
                    ink: match &l.content {
                        Content::Ink(i) => i.revision(),
                        // A new picture published: this layer drawn again.
                        Content::Frame(f) => f.revision(),
                        _ => 0,
                    },
                })
            });
            if cmd != l.last || l.dirty {
                // Only its marks changed: what they changed is the damage (a stroke's tip),
                // not its whole box.
                let marks = match (&l.content, cmd, l.last) {
                    (Content::Ink(ink), Some(new), Some(old))
                        if !l.dirty
                            && DrawCmd {
                                ink: old.ink,
                                ..new
                            } == old =>
                    {
                        ink.changed_since(old.ink)
                            .map(|a| ink_area(new.rect, ink.size(), a).intersect(&new.bounds))
                    }
                    _ => None,
                };
                match marks {
                    Some(d) => add_damage(&mut self.damage, d, DAMAGE_CAP),
                    None => {
                        if let Some(old) = l.last {
                            add_damage(&mut self.damage, old.bounds, DAMAGE_CAP);
                        }
                        if let Some(new) = cmd {
                            add_damage(&mut self.damage, new.bounds, DAMAGE_CAP);
                        }
                    }
                }
            }
            l.last = cmd;
            l.dirty = false;
            if let Some(c) = cmd {
                self.cmds.push(c);
            }
            // Children inside a fully transparent or clipped-away layer are not visited; the
            // sweep below takes back what they showed.
            if opacity > 0.0 && !clip.is_empty() {
                for &c in l.children.iter().rev() {
                    self.stack.push(Visit {
                        index: c,
                        x: rect.x,
                        y: rect.y,
                        k,
                        opacity,
                        clip,
                    });
                }
            }
        }
        for l in self.scene.slots.iter_mut().flatten() {
            if l.seen != frame {
                if let Some(old) = l.last.take() {
                    add_damage(&mut self.damage, old.bounds, DAMAGE_CAP);
                }
                l.dirty = false;
            }
        }
    }

    fn raster(&mut self) {
        let screen = Px::new(
            0,
            0,
            self.pixmap.width() as i32,
            self.pixmap.height() as i32,
        );
        let clear = Paint {
            shader: Shader::SolidColor(Color::TRANSPARENT),
            blend_mode: BlendMode::Source,
            anti_alias: false,
            force_hq_pipeline: false,
        };
        for di in 0..self.damage.len() {
            let d = self.damage[di].intersect(&screen);
            let Some(hint) = d.to_int_rect() else {
                continue;
            };
            self.mask.set_rect_hint(Some(hint));
            if let Some(r) = to_skia(d.to_rect()) {
                self.pixmap
                    .fill_rect(r, &clear, Transform::identity(), Some(&self.mask));
            }
            for ci in 0..self.cmds.len() {
                let cmd = self.cmds[ci];
                let Some(hint) = cmd.bounds.intersect(&d).to_int_rect() else {
                    continue;
                };
                self.mask.set_rect_hint(Some(hint));
                draw(
                    &mut self.pixmap,
                    &self.mask,
                    &mut self.path,
                    &mut self.text,
                    &mut self.shadows,
                    &self.scene,
                    &cmd,
                    cmd.bounds.intersect(&d),
                );
            }
        }
    }

    pub fn pixmap(&self) -> &Pixmap {
        &self.pixmap
    }

    /// What the last frame changed, in pixels, non-overlapping.
    pub fn damage(&self) -> &[Px] {
        &self.damage
    }

    /// The last frame's layers, bottom to top.
    pub fn draw_list(&self) -> &[DrawCmd] {
        &self.cmds
    }

    /// A property as last drawn.
    pub fn value(&self, id: LayerId, prop: Prop) -> Option<f32> {
        self.scene.layer(id).map(|l| l.get(prop))
    }

    /// Redraws everything on the next frame (a new buffer with unknown contents).
    pub fn invalidate(&mut self) {
        for l in self.scene.slots.iter_mut().flatten() {
            l.dirty = true;
        }
        let screen = Px::new(0, 0, self.width as i32, self.height as i32);
        self.scene.uncovered.push(screen);
    }
}

/// Where marks' area `a` (their picture's pixels, the picture `size` big) lands on a layer
/// drawn at `rect`, in whole pixels with a pixel of anti-aliasing.
pub(crate) fn ink_area(rect: Rect, size: (u32, u32), a: crate::ink::Area) -> Px {
    if a[2] <= a[0] || a[3] <= a[1] {
        return Px::EMPTY;
    }
    let (sx, sy) = (rect.w / size.0 as f32, rect.h / size.1 as f32);
    Px::around(
        Rect::new(
            rect.x + a[0] * sx,
            rect.y + a[1] * sy,
            (a[2] - a[0]) * sx,
            (a[3] - a[1]) * sy,
        ),
        AA_MARGIN,
    )
}

/// Marks (`Content::Ink`) drawn over the layer's box, their picture's pixels scaled to it,
/// only those reaching into `area`.
pub(crate) fn draw_ink(
    pixmap: &mut Pixmap,
    mask: Option<&Mask>,
    path_builder: &mut Option<PathBuilder>,
    text: &mut crate::text::Painter,
    cmd: &DrawCmd,
    ink: &crate::ink::Ink,
    area: Px,
) {
    let (w, h) = ink.size();
    let tf = Transform::from_row(
        cmd.rect.w / w as f32,
        0.0,
        0.0,
        cmd.rect.h / h as f32,
        cmd.rect.x,
        cmd.rect.y,
    );
    let visible = [
        area.x0 as f32,
        area.y0 as f32,
        area.x1 as f32,
        area.y1 as f32,
    ];
    ink.paint(pixmap, mask, tf, cmd.opacity, visible, text, path_builder);
}

/// Draws one command inside the mask's rectangle (`area`).
#[allow(clippy::too_many_arguments)]
fn draw(
    pixmap: &mut Pixmap,
    mask: &Mask,
    path_builder: &mut Option<PathBuilder>,
    text: &mut crate::text::Painter,
    shadows: &mut crate::shadow::Shadows,
    scene: &Scene,
    cmd: &DrawCmd,
    area: Px,
) {
    // Nothing with no area to draw (a meter's fill at 0, a layer shrunk to nothing): tiny-skia
    // only warns about an empty path, hundreds of times a day in the journal.
    if cmd.kind != Kind::Text && (cmd.rect.w <= 0.0 || cmd.rect.h <= 0.0) {
        return;
    }
    if let Some((blur, y, alpha, [top, right, bottom, left])) = cmd.shadow {
        let r = cmd.radius.iter().copied().fold(0.0, f32::max);
        let below = Rect::new(
            cmd.rect.x + left,
            cmd.rect.y + y + top,
            (cmd.rect.w - left - right).max(0.0),
            (cmd.rect.h - top - bottom).max(0.0),
        );
        // Never under its own box, as CSS's box-shadow: seen through a see-through box (frosted
        // glass), the shadow under it darkened the glass, most near its edges.
        let size = (pixmap.width(), pixmap.height());
        let outside = outside_of(size, area, cmd.rect, cmd.radius);
        shadows.draw(
            pixmap,
            outside.as_ref().unwrap_or(mask),
            below,
            r,
            blur,
            alpha,
        );
    }
    if cmd.kind == Kind::Text {
        if let Some(Content::Text(run)) = scene.layer(cmd.layer).map(|l| &l.content) {
            text.draw(
                run,
                (cmd.rect.x, cmd.rect.y),
                cmd.scale,
                cmd.color,
                pixmap,
                Some(mask),
            );
        }
        return;
    }
    if cmd.kind == Kind::Fillet {
        if let Some(Content::Fillet(corner)) = scene.layer(cmd.layer).map(|l| &l.content) {
            draw_fillet(pixmap, mask, path_builder, cmd, *corner);
        }
        return;
    }
    if cmd.kind == Kind::Ring {
        if let Some(Content::Ring(ring)) = scene.layer(cmd.layer).map(|l| &l.content) {
            draw_ring(pixmap, mask, path_builder, cmd, ring);
        }
        return;
    }
    if cmd.kind == Kind::Ink {
        if let Some(Content::Ink(ink)) = scene.layer(cmd.layer).map(|l| &l.content) {
            draw_ink(pixmap, Some(mask), path_builder, text, cmd, ink, area);
        }
        return;
    }
    let image = match (&cmd.kind, scene.layer(cmd.layer).map(|l| &l.content)) {
        (Kind::Image, Some(Content::Image(p))) => Some(p),
        (Kind::Image, _) => return,
        _ => None,
    };
    // A picture shown at its own size lands on whole pixels: copied one to one, not resampled
    // half a pixel over (a cover centred in the island sat at x.5, soft at every edge).
    let rect = match &image {
        Some(p)
            if (cmd.rect.w - p.width() as f32).abs() < 0.01
                && (cmd.rect.h - p.height() as f32).abs() < 0.01 =>
        {
            Rect::new(
                cmd.rect.x.round(),
                cmd.rect.y.round(),
                cmd.rect.w,
                cmd.rect.h,
            )
        }
        _ => cmd.rect,
    };
    let Some(r) = to_skia(rect) else {
        return;
    };
    let [red, green, blue, alpha] = cmd.color;
    let shader = match &image {
        Some(p) => Pattern::new(
            p.as_ref().as_ref(),
            SpreadMode::Pad,
            FilterQuality::Bilinear,
            cmd.opacity,
            Transform::from_row(
                rect.w / p.width() as f32,
                0.0,
                0.0,
                rect.h / p.height() as f32,
                rect.x,
                rect.y,
            ),
        ),
        None => match Color::from_rgba(red, green, blue, alpha) {
            // From its colour to its gradient's, down or across (`Op::Gradient`).
            Some(top) => match cmd.gradient.and_then(|g| {
                let [r, gr, b, a] = g.to;
                Color::from_rgba(r, gr, b, a).map(|c| (c, g.across))
            }) {
                Some((bottom, across)) => LinearGradient::new(
                    Point::from_xy(cmd.rect.x, cmd.rect.y),
                    if across {
                        Point::from_xy(cmd.rect.x + cmd.rect.w, cmd.rect.y)
                    } else {
                        Point::from_xy(cmd.rect.x, cmd.rect.y + cmd.rect.h)
                    },
                    vec![GradientStop::new(0.0, top), GradientStop::new(1.0, bottom)],
                    SpreadMode::Pad,
                    Transform::identity(),
                )
                .unwrap_or(Shader::SolidColor(top)),
                None => Shader::SolidColor(top),
            },
            None => return,
        },
    };
    let paint = Paint {
        shader,
        blend_mode: BlendMode::SourceOver,
        anti_alias: true,
        force_hq_pipeline: false,
    };
    let radius = match cmd.kind {
        Kind::Rect => [0.0; 4],
        Kind::RoundedRect | Kind::Image => cmd.radius,
        // Drawn above, from its glyphs or as strokes.
        Kind::Text | Kind::Ring | Kind::Fillet | Kind::Ink => return,
    };
    if radius.iter().all(|r| *r <= 0.0) && cmd.border <= 0.0 {
        pixmap.fill_rect(r, &paint, Transform::identity(), Some(mask));
        return;
    }
    let mut pb = path_builder.take().unwrap_or_default();
    rounded_rect(&mut pb, rect, radius);
    match pb.finish() {
        Some(path) => {
            pixmap.fill_path(
                &path,
                &paint,
                FillRule::Winding,
                Transform::identity(),
                Some(mask),
            );
            *path_builder = Some(path.clear());
            if cmd.border > 0.0 && cmd.kind != Kind::Image {
                stroke_border(pixmap, mask, path_builder, cmd, radius);
            }
        }
        None => *path_builder = Some(PathBuilder::new()),
    }
}

/// The handle length of a cubic through a superellipse quarter of exponent `n`'s ends and its
/// diagonal point, 2^(-1/n), as a share of the radius (0.5523 for a circle).
pub(crate) fn corner_handle(n: f32) -> f32 {
    (8.0 * 2f32.powf(-1.0 / n) - 4.0) / 3.0
}

/// A concave corner in `cmd`'s box: filled at `corner`, cut by a quarter of the continuous
/// corner (`CONTINUOUS`, the superellipse every rounded box and the compositor's windows use:
/// Hyprland's `rounding_power` 4) of the box's size centred on the opposite corner, so a join
/// turns as the corners beside it do (a circle there met squircles: a report 2026-12-16).
fn draw_fillet(
    pixmap: &mut Pixmap,
    mask: &Mask,
    path_builder: &mut Option<PathBuilder>,
    cmd: &DrawCmd,
    corner: crate::scene::Corner,
) {
    let k = corner_handle(CONTINUOUS);
    let [r, g, b, a] = cmd.color;
    let Some(color) = Color::from_rgba(r, g, b, a) else {
        return;
    };
    let s = cmd.rect.w.min(cmd.rect.h);
    if s <= 0.0 {
        return;
    }
    // Work as if filling the top-left corner, then mirror into the box's real corner.
    let (sx, sy) = corner.signs();
    let (cx, cy) = (cmd.rect.x + cmd.rect.w / 2.0, cmd.rect.y + cmd.rect.h / 2.0);
    let at = |x: f32, y: f32| (cx + sx * (s / 2.0 - x), cy + sy * (s / 2.0 - y));
    let mut pb = path_builder.take().unwrap_or_default();
    let p = at(0.0, 0.0);
    pb.move_to(p.0, p.1);
    let p = at(s, 0.0);
    pb.line_to(p.0, p.1);
    // The quarter centred on (s, s), from (s, 0) round to (0, s).
    let (c1, c2, e) = (at(s - s * k, 0.0), at(0.0, s - s * k), at(0.0, s));
    pb.cubic_to(c1.0, c1.1, c2.0, c2.1, e.0, e.1);
    pb.close();
    if let Some(path) = pb.finish() {
        let paint = Paint {
            shader: Shader::SolidColor(color),
            anti_alias: true,
            ..Paint::default()
        };
        pixmap.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            Some(mask),
        );
        *path_builder = Some(path.clear());
    } else {
        *path_builder = Some(PathBuilder::new());
    }
}

/// A ring gauge in `cmd`'s box (as the shell's `ui::ring`): the track all round, then the arc
/// from the top, clockwise, with round ends, in many short straight steps (one nearly full arc
/// showed a glitch where it met its own start).
fn draw_ring(
    pixmap: &mut Pixmap,
    mask: &Mask,
    path_builder: &mut Option<PathBuilder>,
    cmd: &DrawCmd,
    ring: &crate::scene::Ring,
) {
    let (cx, cy) = (cmd.rect.x + cmd.rect.w / 2.0, cmd.rect.y + cmd.rect.h / 2.0);
    let width = ring.width * cmd.scale;
    // A ring as thick as its radius is a pie: filled wedges, no round ends.
    if 2.0 * width >= cmd.rect.w.min(cmd.rect.h) {
        draw_pie(pixmap, mask, path_builder, cmd, ring);
        return;
    }
    let r = cmd.rect.w.min(cmd.rect.h) / 2.0 - width / 2.0 - 0.5;
    if r <= 0.0 {
        return;
    }
    let paint = |c: [f32; 4]| {
        Color::from_rgba(c[0], c[1], c[2], c[3]).map(|c| Paint {
            shader: Shader::SolidColor(c),
            anti_alias: true,
            ..Paint::default()
        })
    };
    let mut stroke = tiny_skia::Stroke {
        width,
        ..tiny_skia::Stroke::default()
    };
    let [tr, tg, tb, ta] = ring.track;
    let track = [tr, tg, tb, ta * cmd.opacity];
    let mut pb = path_builder.take().unwrap_or_default();
    pb.push_circle(cx, cy, r);
    if let Some(path) = pb.finish() {
        if let Some(p) = paint(track) {
            pixmap.stroke_path(&path, &p, &stroke, Transform::identity(), Some(mask));
        }
        pb = path.clear();
    } else {
        pb = PathBuilder::new();
    }
    let v = cmd.fraction.clamp(0.0, 1.0);
    if v > 0.002 {
        let start = -std::f32::consts::FRAC_PI_2;
        let sweep = v.min(0.995) * std::f32::consts::TAU;
        let steps = ((sweep / std::f32::consts::TAU) * 120.0).ceil().max(2.0) as usize;
        for i in 0..=steps {
            let a = start + sweep * i as f32 / steps as f32;
            let (x, y) = (cx + r * a.cos(), cy + r * a.sin());
            if i == 0 {
                pb.move_to(x, y);
            } else {
                pb.line_to(x, y);
            }
        }
        stroke.line_cap = tiny_skia::LineCap::Round;
        if let Some(path) = pb.finish() {
            if let Some(p) = paint(cmd.color) {
                pixmap.stroke_path(&path, &p, &stroke, Transform::identity(), Some(mask));
            }
            pb = path.clear();
        } else {
            pb = PathBuilder::new();
        }
    }
    *path_builder = Some(pb);
}

/// A pie inside the box: the track as a disc and the value as a wedge from the top, clockwise.
fn draw_pie(
    pixmap: &mut Pixmap,
    mask: &Mask,
    path_builder: &mut Option<PathBuilder>,
    cmd: &DrawCmd,
    ring: &crate::scene::Ring,
) {
    let (cx, cy) = (cmd.rect.x + cmd.rect.w / 2.0, cmd.rect.y + cmd.rect.h / 2.0);
    let r = cmd.rect.w.min(cmd.rect.h) / 2.0;
    let fill = |pixmap: &mut Pixmap, path: &tiny_skia::Path, c: [f32; 4]| {
        if let Some(color) = Color::from_rgba(c[0], c[1], c[2], c[3]) {
            let paint = Paint {
                shader: Shader::SolidColor(color),
                anti_alias: true,
                ..Paint::default()
            };
            pixmap.fill_path(
                path,
                &paint,
                FillRule::Winding,
                Transform::identity(),
                Some(mask),
            );
        }
    };
    let mut pb = path_builder.take().unwrap_or_default();
    if ring.track[3] > 0.0 {
        pb.push_circle(cx, cy, r);
        if let Some(path) = pb.finish() {
            let [tr, tg, tb, ta] = ring.track;
            fill(pixmap, &path, [tr, tg, tb, ta * cmd.opacity]);
            pb = path.clear();
        } else {
            pb = PathBuilder::new();
        }
    }
    let v = cmd.fraction.clamp(0.0, 1.0);
    if v > 0.002 {
        let start = -std::f32::consts::FRAC_PI_2;
        let sweep = v * std::f32::consts::TAU;
        let steps = (v * 120.0).ceil().max(2.0) as usize;
        pb.move_to(cx, cy);
        for i in 0..=steps {
            let a = start + sweep * i as f32 / steps as f32;
            pb.line_to(cx + r * a.cos(), cy + r * a.sin());
        }
        pb.close();
        if let Some(path) = pb.finish() {
            fill(pixmap, &path, cmd.color);
            pb = path.clear();
        } else {
            pb = PathBuilder::new();
        }
    }
    *path_builder = Some(pb);
}

/// A border inside the shape's edge: the path inset by half the width, stroked at that width,
/// so the border's outer edge is the shape's.
fn stroke_border(
    pixmap: &mut Pixmap,
    mask: &Mask,
    path_builder: &mut Option<PathBuilder>,
    cmd: &DrawCmd,
    radius: [f32; 4],
) {
    let [r, g, b, a] = cmd.border_color;
    let Some(color) = Color::from_rgba(r, g, b, a) else {
        return;
    };
    let half = cmd.border / 2.0;
    let inset = Rect::new(
        cmd.rect.x + half,
        cmd.rect.y + half,
        (cmd.rect.w - cmd.border).max(0.0),
        (cmd.rect.h - cmd.border).max(0.0),
    );
    let mut pb = path_builder.take().unwrap_or_default();
    rounded_rect(&mut pb, inset, radius.map(|r| (r - half).max(0.0)));
    let Some(path) = pb.finish() else {
        *path_builder = Some(PathBuilder::new());
        return;
    };
    let paint = Paint {
        shader: Shader::SolidColor(color),
        anti_alias: true,
        ..Paint::default()
    };
    let stroke = tiny_skia::Stroke {
        width: cmd.border,
        ..tiny_skia::Stroke::default()
    };
    pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), Some(mask));
    *path_builder = Some(path.clear());
}

fn to_skia(r: Rect) -> Option<tiny_skia::Rect> {
    tiny_skia::Rect::from_xywh(r.x, r.y, r.w, r.h)
}

/// Corner radii (clockwise from the top left) fitted to a `w` x `h` box: where two corners on
/// one side would overlap, every radius is scaled down by the same factor (CSS's rule, so a
/// pill's ends stay round as it shrinks).
pub fn fit_radii(r: [f32; 4], w: f32, h: f32) -> [f32; 4] {
    let r = r.map(|x| x.max(0.0));
    let side = |len: f32, a: f32, b: f32| if a + b > len { len / (a + b) } else { 1.0 };
    let k = side(w, r[0], r[1])
        .min(side(w, r[3], r[2]))
        .min(side(h, r[0], r[3]))
        .min(side(h, r[1], r[2]))
        .max(0.0);
    r.map(|x| x * k)
}

/// How round a corner is: the exponent `n` of the superellipse `|x|^n + |y|^n = r^n` its
/// curve follows inside its `r` x `r` square. Corners are continuous, as Apple's shapes and
/// Hyprland's windows (`rounding_power = 4`, the user's config) are, so the shell's cards and the user's
/// windows are one family: `CONTINUOUS` (4). A capsule's ends stay half circles (2), as
/// Apple's capsules do: the exponent eases to 2 as the radius nears half the box's short side,
/// so a box growing into a pill changes smoothly. The GPU program uses the same rule
/// (`gpu::shader`, `sd_box`); the blur region follows it (`blur::rounded`).
pub fn corner_power(r: f32, w: f32, h: f32) -> f32 {
    let half = 0.5 * w.min(h);
    if half <= 0.0 || r <= 0.0 {
        return 2.0;
    }
    let t = ((r / half - 0.75) * 4.0).clamp(0.0, 1.0);
    CONTINUOUS + (2.0 - CONTINUOUS) * t
}

/// The exponent of a corner that is not a capsule's end (`corner_power`).
pub const CONTINUOUS: f32 = 4.0;

/// How far a corner of radius `r` and exponent `n` (`corner_power`) is inset from its side at
/// `d` from the corner square's inner edge (0 at the start of the curve, `r` at the box's edge).
pub fn corner_inset(r: f32, n: f32, d: f32) -> f32 {
    if r <= 0.0 {
        return 0.0;
    }
    let u = (d / r).clamp(0.0, 1.0);
    r - r * (1.0 - u.powf(n)).max(0.0).powf(1.0 / n)
}

/// The area `area` of a `size` surface with the rounded box `rect` taken out of it, as a mask
/// (what a box's shadow may cover: the compositor's own mask is only a rectangle hint, its
/// data never written).
fn outside_of(size: (u32, u32), area: Px, rect: Rect, radius: [f32; 4]) -> Option<Mask> {
    let mut pb = PathBuilder::new();
    rounded_rect(&mut pb, rect, radius);
    let path = pb.finish()?;
    // Drawn as every shape is (a pixmap's anti-aliased fill), its coverage the alpha.
    let mut inside = Pixmap::new(size.0, size.1)?;
    let paint = Paint {
        shader: Shader::SolidColor(Color::BLACK),
        anti_alias: true,
        ..Paint::default()
    };
    inside.fill_path(
        &path,
        &paint,
        FillRule::Winding,
        Transform::identity(),
        None,
    );
    let mut out = Mask::new(size.0, size.1)?;
    let w = size.0 as usize;
    let (x0, x1) = (area.x0.max(0) as usize, (area.x1.max(0) as usize).min(w));
    let (y0, y1) = (
        area.y0.max(0) as usize,
        (area.y1.max(0) as usize).min(size.1 as usize),
    );
    let cover = inside.pixels();
    let data = out.data_mut();
    for y in y0..y1 {
        for x in x0..x1 {
            data[y * w + x] = 255 - cover[y * w + x].alpha();
        }
    }
    Some(out)
}

/// A rounded rectangle into `pb`: each corner a cubic through the superellipse's ends and its
/// middle (`corner_power`; for a circle, the usual 0.5523 handle length).
fn rounded_rect(pb: &mut PathBuilder, r: Rect, radius: [f32; 4]) {
    let (w, h) = (r.w.max(0.0), r.h.max(0.0));
    let [tl, tr, br, bl] = fit_radii(radius, w, h);
    // The handle that puts the cubic's middle on the curve's diagonal point, 2^(-1/n).
    let k = |c: f32| corner_handle(corner_power(c, w, h));
    let (ktl, ktr, kbr, kbl) = (k(tl), k(tr), k(br), k(bl));
    let (x0, y0, x1, y1) = (r.x, r.y, r.x + r.w, r.y + r.h);
    pb.move_to(x0 + tl, y0);
    pb.line_to(x1 - tr, y0);
    pb.cubic_to(x1 - tr + tr * ktr, y0, x1, y0 + tr - tr * ktr, x1, y0 + tr);
    pb.line_to(x1, y1 - br);
    pb.cubic_to(x1, y1 - br + br * kbr, x1 - br + br * kbr, y1, x1 - br, y1);
    pb.line_to(x0 + bl, y1);
    pb.cubic_to(x0 + bl - bl * kbl, y1, x0, y1 - bl + bl * kbl, x0, y1 - bl);
    pb.line_to(x0, y0 + tl);
    pb.cubic_to(x0, y0 + tl - tl * ktl, x0 + tl - tl * ktl, y0, x0 + tl, y0);
    pb.close();
}

/// Every rounded corner drawn square (game mode: nothing but what is needed, drawn plainly).
static SQUARE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Draws every corner square (true) or as each layer asks (false). Surfaces show it at their
/// next frame: redraw them.
pub fn set_square(on: bool) {
    SQUARE.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Whether corners are drawn square (`set_square`).
pub fn square() -> bool {
    SQUARE.load(std::sync::atomic::Ordering::Relaxed)
}
