//! A render thread's GL drawing: its frame's draw list as instances of the one program
//! (`shader.rs`), in draw order, batched while they share a picture; glyphs from two atlases
//! (coverage, colour) filled from the same rasteriser the CPU path uses; pictures as textures
//! kept while a layer holds them.

use std::collections::HashMap;
use std::num::NonZeroU32;
use std::sync::Arc;

use glow::HasContext;
use tiny_skia::Pixmap;

use super::shader::kind;
use crate::compositor::{DrawCmd, Kind, fit_radii};
use crate::geom::{Px, Rect};
use crate::scene::{Content, LayerId};
use crate::thread::Frame;

/// The program: compiled once on the root context, used by every thread's (they share it).
/// Nothing a thread draws with is kept in it: a program's uniform values are shared by every
/// context, so its samplers are set once here and the surface's size comes from a buffer each
/// context binds itself (`FRAME_BINDING`).
#[derive(Clone, Copy)]
pub(crate) struct Program {
    id: NonZeroU32,
}

/// The uniform-buffer binding point the `Frame` block reads (each context binds its own buffer
/// there: binding points are context state).
const FRAME_BINDING: u32 = 0;

impl Program {
    /// Compiles and links the program in `gl` (the root's context, current).
    pub(crate) fn compile(gl: &glow::Context) -> Result<Program, String> {
        // SAFETY: plain GL calls on a current context; every object made is checked.
        unsafe {
            let program = gl.create_program()?;
            let mut shaders = Vec::new();
            for (ty, src) in [
                (glow::VERTEX_SHADER, super::shader::VERTEX),
                (glow::FRAGMENT_SHADER, super::shader::FRAGMENT),
            ] {
                let s = gl.create_shader(ty)?;
                gl.shader_source(s, src);
                gl.compile_shader(s);
                if !gl.get_shader_compile_status(s) {
                    return Err(format!("shader: {}", gl.get_shader_info_log(s)));
                }
                gl.attach_shader(program, s);
                shaders.push(s);
            }
            gl.link_program(program);
            for s in shaders {
                gl.detach_shader(program, s);
                gl.delete_shader(s);
            }
            if !gl.get_program_link_status(program) {
                return Err(format!("program: {}", gl.get_program_info_log(program)));
            }
            // The samplers' texture units, for good: 0 coverage atlas, 1 colour atlas, 2 picture.
            gl.use_program(Some(program));
            for (name, unit) in [("u_mask", 0), ("u_glyphs", 1), ("u_image", 2)] {
                let l = gl
                    .get_uniform_location(program, name)
                    .ok_or_else(|| format!("no uniform {name}"))?;
                gl.uniform_1_i32(Some(&l), unit);
            }
            let block = gl
                .get_uniform_block_index(program, "Frame")
                .ok_or("no uniform block Frame")?;
            gl.uniform_block_binding(program, block, FRAME_BINDING);
            gl.use_program(None);
            let p = Program { id: program.0 };
            // Complete before another context uses it.
            gl.finish();
            Ok(p)
        }
    }
}

/// One instance: everything the fragment shader needs for one command (or one glyph).
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Inst {
    /// The pixels it may touch: x0, y0, x1, y1.
    bounds: [f32; 4],
    /// Its box: x, y, w, h.
    rect: [f32; 4],
    /// Corner radii, fitted to the box.
    radii: [f32; 4],
    color: [f32; 4],
    /// Gradient's far colour, or a ring's track; for a glyph, its colour's coverage correction
    /// (`text::Gamma::packed`).
    color2: [f32; 4],
    border: [f32; 4],
    /// Kind, then per kind (border width, ring width, shadow sigma; gradient across, ring
    /// value, fillet corner).
    params: [f32; 4],
    /// Where a glyph's pixels start in its atlas; where a CPU-drawn picture starts on screen.
    uv: [f32; 4],
}

const ATTRIBS: u32 = 8;
const STRIDE: i32 = std::mem::size_of::<Inst>() as i32;

/// Instances drawn together: their range, and the picture they show (one per batch).
struct Batch {
    start: usize,
    count: usize,
    image: Option<glow::NativeTexture>,
}

/// Rows of glyph slots in a square `size` px across (a shelf packer: glyph heights vary
/// little): where the next glyph goes.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Shelf {
    size: u32,
    x: u32,
    y: u32,
    row: u32,
}

impl Shelf {
    fn new(size: u32) -> Shelf {
        Shelf {
            size,
            x: 0,
            y: 0,
            row: 0,
        }
    }

    /// Room for a `w` × `h` glyph (with a pixel between glyphs), or `None` when full.
    fn place(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        if w + 1 > self.size || h + 1 > self.size {
            return None;
        }
        if self.x + w + 1 > self.size {
            self.x = 0;
            self.y += self.row;
            self.row = 0;
        }
        if self.y + h + 1 > self.size {
            return None;
        }
        let at = (self.x, self.y);
        self.x += w + 1;
        self.row = self.row.max(h + 1);
        Some(at)
    }
}

/// A glyph texture and the shelves its slots are placed on.
struct Atlas {
    texture: glow::NativeTexture,
    shelf: Shelf,
    /// Bytes per pixel: 1 (coverage) or 4 (colour, premultiplied).
    bpp: u32,
}

impl Atlas {
    fn new(gl: &glow::Context, size: u32, bpp: u32) -> Result<Atlas, String> {
        // SAFETY: a new texture on the current context.
        unsafe {
            let texture = gl.create_texture()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            let (internal, format) = if bpp == 1 {
                (glow::R8, glow::RED)
            } else {
                (glow::RGBA8, glow::RGBA)
            };
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                internal as i32,
                size as i32,
                size as i32,
                0,
                format,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(None),
            );
            nearest(gl);
            Ok(Atlas {
                texture,
                shelf: Shelf::new(size),
                bpp,
            })
        }
    }

    fn place(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        self.shelf.place(w, h)
    }

    fn upload(&self, gl: &glow::Context, (x, y): (u32, u32), w: u32, h: u32, data: &[u8]) {
        let format = if self.bpp == 1 { glow::RED } else { glow::RGBA };
        // SAFETY: `data` holds `w * h * bpp` bytes; the slot is inside the texture.
        unsafe {
            gl.bind_texture(glow::TEXTURE_2D, Some(self.texture));
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
            gl.tex_sub_image_2d(
                glow::TEXTURE_2D,
                0,
                x as i32,
                y as i32,
                w as i32,
                h as i32,
                format,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(data)),
            );
        }
    }

    /// Starts over, as big again if it filled within one frame (`grow`).
    fn reset(&mut self, gl: &glow::Context, grow: bool) -> Result<(), String> {
        if grow && self.shelf.size < MAX_ATLAS {
            let bigger = Atlas::new(gl, self.shelf.size * 2, self.bpp)?;
            // SAFETY: the old texture is this context's and no longer used.
            unsafe { gl.delete_texture(self.texture) };
            *self = bigger;
        } else {
            self.shelf = Shelf::new(self.shelf.size);
        }
        Ok(())
    }
}

fn nearest(gl: &glow::Context) {
    // SAFETY: parameters of the bound texture.
    unsafe {
        for (p, v) in [
            (glow::TEXTURE_MIN_FILTER, glow::NEAREST),
            (glow::TEXTURE_MAG_FILTER, glow::NEAREST),
            (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
            (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
        ] {
            gl.tex_parameter_i32(glow::TEXTURE_2D, p, v as i32);
        }
    }
}

/// The most an atlas grows to, each way.
const MAX_ATLAS: u32 = 4096;

/// Whether an atlas that filled while a frame was built grows (twice as big, for good) or only
/// starts over: it grows only if the atlases already started over in this frame, so this
/// frame's own glyphs filled one from empty. The first fill of a frame is mostly earlier
/// frames' glyphs (every new string, title and scale step of a long session adds some), and
/// starting over makes room for them; growing at every fill doubled the atlases to 4096 px
/// (16 MB of coverage, 64 MB of colour) per context over days of new text.
fn grows(started_over: bool) -> bool {
    started_over
}

/// A glyph in an atlas: where, how big, where it sits from its pen position, which atlas.
#[derive(Clone, Copy)]
struct Slot {
    at: (u32, u32),
    w: u32,
    h: u32,
    left: i32,
    top: i32,
    color: bool,
}

/// The atlas filled up while building a frame: it starts over and the frame is built again.
struct Full {
    color: bool,
}

/// Marks (`Content::Ink`) the CPU drew for a layer: kept, and only what changed drawn again and
/// uploaded (a stroke's tip each frame, not the picture).
struct InkTex {
    texture: glow::NativeTexture,
    pixmap: Pixmap,
    mask: tiny_skia::Mask,
    /// The command it was drawn for (its marks' revision included).
    cmd: DrawCmd,
    painter: crate::text::Painter,
}

pub(crate) struct Renderer {
    gl: glow::Context,
    program: Program,
    vao: glow::NativeVertexArray,
    vbo: glow::NativeBuffer,
    /// This context's `Frame` block: the surface's size.
    ubo: glow::NativeBuffer,
    /// A transparent pixel, bound where an instance shows no picture.
    blank: glow::NativeTexture,
    masks: Atlas,
    colors: Atlas,
    glyphs: HashMap<cosmic_text::CacheKey, Option<Slot>>,
    /// The font set the glyphs are from (`text::font_set`).
    fonts: u64,
    shaper: crate::text::Shaper,
    images: HashMap<usize, (Arc<Pixmap>, glow::NativeTexture)>,
    /// Pictures in GPU memory (`Content::Frame`), each imported once while the shell holds it.
    frames: HashMap<
        usize,
        (
            Arc<kestrel_services::gpu_frame::GpuFrame>,
            super::dmabuf::Image,
        ),
    >,
    /// The EGL instance and display the root context is on: what a frame is imported through.
    egl: (&'static super::dmabuf::Egl, khronos_egl::Display),
    inks: HashMap<LayerId, InkTex>,
    insts: Vec<Inst>,
    batches: Vec<Batch>,
    /// The path builder for shapes drawn on the CPU, kept to reuse its allocation.
    path: Option<tiny_skia::PathBuilder>,
}

impl Renderer {
    /// Made on the render thread with its context current.
    pub(crate) fn new(
        gl: glow::Context,
        program: Program,
        egl: (&'static super::dmabuf::Egl, khronos_egl::Display),
    ) -> Result<Renderer, String> {
        // SAFETY: GL calls on this thread's current context.
        unsafe {
            let vao = gl.create_vertex_array()?;
            let vbo = gl.create_buffer()?;
            let ubo = gl.create_buffer()?;
            gl.bind_vertex_array(Some(vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            for i in 0..ATTRIBS {
                gl.enable_vertex_attrib_array(i);
                gl.vertex_attrib_divisor(i, 1);
            }
            let blank = gl.create_texture()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(blank));
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                1,
                1,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(&[0, 0, 0, 0])),
            );
            nearest(&gl);
            let masks = Atlas::new(&gl, 1024, 1)?;
            let colors = Atlas::new(&gl, 256, 4)?;
            Ok(Renderer {
                gl,
                program,
                vao,
                vbo,
                ubo,
                blank,
                masks,
                colors,
                glyphs: HashMap::new(),
                fonts: crate::text::font_set(),
                shaper: crate::text::Shaper::default(),
                images: HashMap::new(),
                frames: HashMap::new(),
                egl,
                inks: HashMap::new(),
                insts: Vec::new(),
                batches: Vec::new(),
                path: Some(tiny_skia::PathBuilder::new()),
            })
        }
    }

    /// Draws `frame` into the current surface, `w` × `h`, inside `repaint` (whole pixels,
    /// top-left origin): everything there is cleared and drawn again. Err: its glyphs do not
    /// fit even the largest atlas, or an atlas could not be made (nothing is drawn).
    pub(crate) fn draw(
        &mut self,
        frame: &Frame<'_>,
        (w, h): (u32, u32),
        repaint: &[Px],
    ) -> Result<(), String> {
        let set = crate::text::font_set();
        if self.fonts != set {
            self.fonts = set;
            self.glyphs.clear();
            let _ = self.masks.reset(&self.gl, false);
            let _ = self.colors.reset(&self.gl, false);
        }
        // An atlas that fills mid-frame starts over and the frame is built again, growing
        // when this frame alone filled it (`grows`), until it fits; one that fills from empty
        // at the largest size is an error. A half-built frame is never drawn (after four tries
        // it drew the partial list, glyphs pointing into a texture just deleted: QA 2026-12-05).
        let mut started_over = false;
        loop {
            match self.build(frame) {
                Ok(()) => break,
                Err(Full { color }) => {
                    self.glyphs.clear();
                    let grow = grows(started_over);
                    let atlas = if color {
                        &mut self.colors
                    } else {
                        &mut self.masks
                    };
                    if started_over && atlas.shelf.size >= MAX_ATLAS {
                        self.end_frame(frame);
                        return Err(format!(
                            "this frame's glyphs do not fit a {MAX_ATLAS}px atlas"
                        ));
                    }
                    started_over = true;
                    if let Err(e) = atlas.reset(&self.gl, grow) {
                        self.end_frame(frame);
                        return Err(format!("glyph atlas: {e}"));
                    }
                    // The other atlas's slots were forgotten too.
                    let other = if color {
                        &mut self.masks
                    } else {
                        &mut self.colors
                    };
                    other.reset(&self.gl, false)?;
                }
            }
        }
        self.submit((w, h), repaint);
        self.end_frame(frame);
        Ok(())
    }

    /// The frame's instances and batches, in draw order.
    fn build(&mut self, frame: &Frame<'_>) -> Result<(), Full> {
        self.insts.clear();
        self.batches.clear();
        for cmd in frame.draw_list {
            self.command(frame, cmd)?;
        }
        Ok(())
    }

    /// Adds `inst`, showing `image` if any, to the last batch if it can join it.
    fn push(&mut self, inst: Inst, image: Option<glow::NativeTexture>) {
        let i = self.insts.len();
        self.insts.push(inst);
        match self.batches.last_mut() {
            Some(b) if image.is_none() || b.image.is_none() || b.image == image => {
                b.count += 1;
                if b.image.is_none() {
                    b.image = image;
                }
            }
            _ => self.batches.push(Batch {
                start: i,
                count: 1,
                image,
            }),
        }
    }

    fn command(&mut self, frame: &Frame<'_>, cmd: &DrawCmd) -> Result<(), Full> {
        // As the CPU: nothing with no area (text measures its own).
        if cmd.kind != Kind::Text && (cmd.rect.w <= 0.0 || cmd.rect.h <= 0.0) {
            return Ok(());
        }
        let bounds = px4(cmd.bounds);
        if let Some((blur, y, alpha, [top, right, bottom, left])) = cmd.shadow {
            // The CPU's three box blurs of radius blur/2 are a Gaussian of this sigma.
            let b = (blur.max(0.0) / 2.0).round();
            // Its own corners, each (the shader blurs with the largest and leaves out the box
            // in its true shape: square corners square).
            let radii =
                crate::compositor::fit_radii(cmd.radius, cmd.rect.w, cmd.rect.h).map(f32::round);
            self.push(
                Inst {
                    bounds,
                    rect: [
                        cmd.rect.x + left,
                        cmd.rect.y + y + top,
                        (cmd.rect.w - left - right).max(0.0),
                        (cmd.rect.h - top - bottom).max(0.0),
                    ],
                    radii,
                    color: [0.0, 0.0, 0.0, alpha.min(1.0)],
                    // The box it leaves out is the whole one: its insets (`shader.rs`).
                    color2: [top, right, bottom, left],
                    // Its fall: the shader leaves out the box itself (`shader.rs`, kind 7).
                    params: [kind::SHADOW, (b * (b + 1.0)).sqrt(), y, 0.0],
                    ..Inst::default()
                },
                None,
            );
        }
        let content = frame.content(cmd.layer);
        // The box and a pixel of anti-aliasing, inside what it may touch.
        let near = px4(Px::around(cmd.rect, 1).intersect(&cmd.bounds));
        let rect = [cmd.rect.x, cmd.rect.y, cmd.rect.w, cmd.rect.h];
        match cmd.kind {
            Kind::Rect | Kind::RoundedRect => {
                let radii = if cmd.kind == Kind::Rect {
                    [0.0; 4]
                } else {
                    fit_radii(cmd.radius, cmd.rect.w, cmd.rect.h)
                };
                let (to, across, graded) = match cmd.gradient {
                    Some(g) => (g.to, g.across, true),
                    None => ([0.0; 4], false, false),
                };
                self.push(
                    Inst {
                        bounds: near,
                        rect,
                        radii,
                        color: cmd.color,
                        color2: to,
                        border: cmd.border_color,
                        params: [
                            kind::FILL,
                            cmd.border,
                            f32::from(u8::from(across)),
                            f32::from(u8::from(graded)),
                        ],
                        ..Inst::default()
                    },
                    None,
                );
            }
            Kind::Image => {
                // A picture, or one in GPU memory (a window the compositor copied: imported
                // once, scaled and rounded here as any picture).
                let (texture, size) = match content {
                    Some(Content::Image(p)) => (self.image(p), (p.width(), p.height())),
                    Some(Content::Frame(live)) => match live.latest() {
                        Some(f) => (self.frame(&f), (f.width, f.height)),
                        None => return Ok(()),
                    },
                    _ => return Ok(()),
                };
                // A picture at its own size lands on whole pixels, as on the CPU.
                let r = if (cmd.rect.w - size.0 as f32).abs() < 0.01
                    && (cmd.rect.h - size.1 as f32).abs() < 0.01
                {
                    Rect::new(
                        cmd.rect.x.round(),
                        cmd.rect.y.round(),
                        cmd.rect.w,
                        cmd.rect.h,
                    )
                } else {
                    cmd.rect
                };
                let Some(texture) = texture else {
                    return Ok(());
                };
                self.push(
                    Inst {
                        bounds: px4(Px::around(r, 1).intersect(&cmd.bounds)),
                        rect: [r.x, r.y, r.w, r.h],
                        radii: fit_radii(cmd.radius, r.w, r.h),
                        color: [1.0, 1.0, 1.0, cmd.opacity],
                        params: [kind::IMAGE, 0.0, 0.0, 0.0],
                        ..Inst::default()
                    },
                    Some(texture),
                );
            }
            Kind::Text => {
                let Some(Content::Text(run)) = content else {
                    return Ok(());
                };
                self.text(run, cmd)?;
            }
            Kind::Ring => {
                let Some(Content::Ring(ring)) = content else {
                    return Ok(());
                };
                let width = ring.width * cmd.scale;
                let pie = 2.0 * width >= cmd.rect.w.min(cmd.rect.h);
                let [tr, tg, tb, ta] = ring.track;
                self.push(
                    Inst {
                        bounds,
                        rect,
                        color: cmd.color,
                        color2: [tr, tg, tb, ta * cmd.opacity],
                        params: [
                            if pie { kind::PIE } else { kind::RING },
                            width,
                            cmd.fraction.clamp(0.0, 1.0),
                            0.0,
                        ],
                        ..Inst::default()
                    },
                    None,
                );
            }
            Kind::Fillet => {
                let Some(corner) = cmd.corner else {
                    return Ok(());
                };
                let (sx, sy) = corner.signs();
                self.push(
                    Inst {
                        bounds,
                        rect,
                        color: cmd.color,
                        params: [kind::FILLET, 0.0, sx, sy],
                        ..Inst::default()
                    },
                    None,
                );
            }
            Kind::Ink => {
                let Some(Content::Ink(ink)) = content else {
                    return Ok(());
                };
                if let Some(texture) = self.ink(cmd, ink) {
                    self.push(
                        Inst {
                            bounds,
                            rect,
                            params: [kind::TEXTURE, 0.0, 0.0, 0.0],
                            uv: [cmd.bounds.x0 as f32, cmd.bounds.y0 as f32, 0.0, 0.0],
                            ..Inst::default()
                        },
                        Some(texture),
                    );
                }
            }
        }
        Ok(())
    }

    /// The glyphs of a text command, each an instance clipped to the command's bounds.
    fn text(&mut self, run: &Arc<crate::text::TextRun>, cmd: &DrawCmd) -> Result<(), Full> {
        let Self {
            shaper,
            glyphs,
            masks,
            colors,
            gl,
            ..
        } = self;
        let mut placed: Vec<(Slot, i32, i32)> = Vec::new();
        let mut full = None;
        shaper.glyphs(
            run,
            (cmd.rect.x, cmd.rect.y),
            cmd.scale,
            |fs, swash, key, x, y| {
                if full.is_some() {
                    return;
                }
                let slot = match glyphs.get(&key) {
                    Some(s) => *s,
                    None => {
                        let s = swash.get_image_uncached(fs, key).and_then(|image| {
                            let (w, h) = (image.placement.width, image.placement.height);
                            if w == 0 || h == 0 {
                                return None;
                            }
                            let color = match image.content {
                                cosmic_text::SwashContent::Mask => false,
                                cosmic_text::SwashContent::Color => true,
                                cosmic_text::SwashContent::SubpixelMask => return None,
                            };
                            let atlas = if color { &mut *colors } else { &mut *masks };
                            let Some(at) = atlas.place(w, h) else {
                                full = Some(Full { color });
                                return None;
                            };
                            let n = (w * h) as usize;
                            if color {
                                let data: Vec<u8> = image
                                    .data
                                    .as_chunks::<4>()
                                    .0
                                    .iter()
                                    .take(n)
                                    .flat_map(|p| {
                                        let c =
                                            tiny_skia::ColorU8::from_rgba(p[0], p[1], p[2], p[3])
                                                .premultiply();
                                        [c.red(), c.green(), c.blue(), c.alpha()]
                                    })
                                    .collect();
                                atlas.upload(gl, at, w, h, &data);
                            } else {
                                atlas.upload(gl, at, w, h, &image.data[..n.min(image.data.len())]);
                            }
                            Some(Slot {
                                at,
                                w,
                                h,
                                left: image.placement.left,
                                top: image.placement.top,
                                color,
                            })
                        });
                        if full.is_some() {
                            return;
                        }
                        glyphs.insert(key, s);
                        s
                    }
                };
                if let Some(s) = slot {
                    placed.push((s, x, y));
                }
            },
        );
        if let Some(f) = full {
            return Err(f);
        }
        // The coverage correction for this colour (`text::Gamma`), applied per pixel by the
        // shader (`text_cover`) as the CPU applies it to its glyph images.
        let gamma = crate::text::Gamma::of(cmd.color).packed();
        for (s, x, y) in placed {
            let (gx, gy) = (x + s.left, y - s.top);
            let glyph = Px::new(gx, gy, gx + s.w as i32, gy + s.h as i32);
            let clip = glyph.intersect(&cmd.bounds);
            if clip.is_empty() {
                continue;
            }
            self.push(
                Inst {
                    bounds: px4(clip),
                    rect: [gx as f32, gy as f32, s.w as f32, s.h as f32],
                    color: cmd.color,
                    color2: gamma,
                    params: [
                        if s.color { kind::COLOR } else { kind::MASK },
                        0.0,
                        0.0,
                        0.0,
                    ],
                    uv: [s.at.0 as f32, s.at.1 as f32, 0.0, 0.0],
                    ..Inst::default()
                },
                None,
            );
        }
        Ok(())
    }

    /// The texture of picture `p` (uploaded once, kept while a layer holds the picture).
    fn image(&mut self, p: &Arc<Pixmap>) -> Option<glow::NativeTexture> {
        let key = Arc::as_ptr(p) as usize;
        if let Some((_, t)) = self.images.get(&key) {
            return Some(*t);
        }
        let gl = &self.gl;
        // SAFETY: a new texture on the current context, filled from the picture's own bytes
        // (premultiplied RGBA, as GL blends them).
        let t = unsafe {
            let t = gl.create_texture().ok()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(t));
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                p.width() as i32,
                p.height() as i32,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(p.data())),
            );
            for (k, v) in [
                (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            ] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, k, v as i32);
            }
            t
        };
        self.images.insert(key, (p.clone(), t));
        Some(t)
    }

    /// The texture of frame `f` (imported once, kept while a layer holds the frame): the
    /// buffer itself, so the compositor's next copy into it is what the next draw samples.
    fn frame(
        &mut self,
        f: &Arc<kestrel_services::gpu_frame::GpuFrame>,
    ) -> Option<glow::NativeTexture> {
        let key = Arc::as_ptr(f) as usize;
        if let Some((_, img)) = self.frames.get(&key) {
            return Some(img.texture);
        }
        let (egl, display) = self.egl;
        match super::dmabuf::import_rgb(egl, display, &self.gl, f) {
            Ok(img) => {
                let t = img.texture;
                self.frames.insert(key, (f.clone(), img));
                Some(t)
            }
            Err(e) => {
                log::warn!("gpu: a window's picture can't be imported ({e})");
                None
            }
        }
    }

    /// Marks drawn by the CPU (`compositor::draw_ink`) into a texture the size of what they may
    /// touch: again whole only when the layer moved or its texture is new; when only the marks
    /// changed, just what they changed (`Ink::changed_since`) is drawn and uploaded.
    fn ink(&mut self, cmd: &DrawCmd, ink: &Arc<crate::ink::Ink>) -> Option<glow::NativeTexture> {
        let b = cmd.bounds;
        let (w, h) = (b.width() as u32, b.height() as u32);
        let local = |c: &DrawCmd| DrawCmd {
            rect: Rect::new(
                c.rect.x - b.x0 as f32,
                c.rect.y - b.y0 as f32,
                c.rect.w,
                c.rect.h,
            ),
            ..*c
        };
        let whole = Px::new(0, 0, w as i32, h as i32);
        // What to draw again, in the texture's pixels: none, part or all of it.
        let (fresh, area) = match self.inks.get(&cmd.layer) {
            Some(t) if t.cmd == *cmd => return Some(t.texture),
            Some(t)
                if DrawCmd {
                    ink: t.cmd.ink,
                    ..*cmd
                } == t.cmd =>
            {
                let part = ink.changed_since(t.cmd.ink).map(|a| {
                    let l = local(cmd);
                    crate::compositor::ink_area(l.rect, ink.size(), a).intersect(&whole)
                });
                (false, part.unwrap_or(whole))
            }
            _ => (true, whole),
        };
        let gl = &self.gl;
        if fresh {
            if let Some(old) = self.inks.remove(&cmd.layer) {
                // SAFETY: this context's texture, used by no batch any more.
                unsafe { gl.delete_texture(old.texture) };
            }
            let mut mask = tiny_skia::Mask::new(w, h)?;
            mask.set_rect_hint(tiny_skia::IntRect::from_xywh(0, 0, w, h));
            // SAFETY: a new texture of this context, the size of the pixmap uploaded below.
            let texture = unsafe {
                let t = gl.create_texture().ok()?;
                gl.bind_texture(glow::TEXTURE_2D, Some(t));
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    glow::RGBA8 as i32,
                    w as i32,
                    h as i32,
                    0,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(None),
                );
                nearest(gl);
                t
            };
            self.inks.insert(
                cmd.layer,
                InkTex {
                    texture,
                    pixmap: Pixmap::new(w, h)?,
                    mask,
                    cmd: *cmd,
                    painter: crate::text::Painter::default(),
                },
            );
        }
        let t = self.inks.get_mut(&cmd.layer)?;
        t.cmd = *cmd;
        let Some(hint) = area.to_int_rect() else {
            return Some(t.texture);
        };
        t.mask.set_rect_hint(Some(hint));
        if let Some(r) = tiny_skia::Rect::from_xywh(
            area.x0 as f32,
            area.y0 as f32,
            area.width() as f32,
            area.height() as f32,
        ) {
            let clear = tiny_skia::Paint {
                shader: tiny_skia::Shader::SolidColor(tiny_skia::Color::TRANSPARENT),
                blend_mode: tiny_skia::BlendMode::Source,
                anti_alias: false,
                force_hq_pipeline: false,
            };
            t.pixmap
                .fill_rect(r, &clear, tiny_skia::Transform::identity(), Some(&t.mask));
        }
        crate::compositor::draw_ink(
            &mut t.pixmap,
            Some(&t.mask),
            &mut self.path,
            &mut t.painter,
            &local(cmd),
            ink,
            area,
        );
        // SAFETY: the bound texture is `w` × `h`; the rows read are the pixmap's own (its row
        // length given, so only the part changed is sent).
        unsafe {
            gl.bind_texture(glow::TEXTURE_2D, Some(t.texture));
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
            gl.pixel_store_i32(glow::UNPACK_ROW_LENGTH, w as i32);
            gl.pixel_store_i32(glow::UNPACK_SKIP_PIXELS, area.x0);
            gl.pixel_store_i32(glow::UNPACK_SKIP_ROWS, area.y0);
            gl.tex_sub_image_2d(
                glow::TEXTURE_2D,
                0,
                area.x0,
                area.y0,
                area.width(),
                area.height(),
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(t.pixmap.data())),
            );
            gl.pixel_store_i32(glow::UNPACK_ROW_LENGTH, 0);
            gl.pixel_store_i32(glow::UNPACK_SKIP_PIXELS, 0);
            gl.pixel_store_i32(glow::UNPACK_SKIP_ROWS, 0);
        }
        Some(t.texture)
    }

    /// Uploads the instances and draws every batch inside each repainted rectangle.
    fn submit(&mut self, (w, h): (u32, u32), repaint: &[Px]) {
        let gl = &self.gl;
        let p = self.program;
        // SAFETY: GL calls on this thread's current context; the instance bytes are `Inst`s
        // (`repr(C)`, plain floats).
        unsafe {
            gl.viewport(0, 0, w as i32, h as i32);
            gl.bind_vertex_array(Some(self.vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));
            let bytes = std::slice::from_raw_parts(
                self.insts.as_ptr().cast::<u8>(),
                self.insts.len() * std::mem::size_of::<Inst>(),
            );
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes, glow::STREAM_DRAW);
            gl.use_program(Some(glow::NativeProgram(p.id)));
            // std140: a vec2, padded to 16 bytes.
            let size = [w as f32, h as f32, 0.0, 0.0];
            gl.bind_buffer(glow::UNIFORM_BUFFER, Some(self.ubo));
            gl.buffer_data_u8_slice(
                glow::UNIFORM_BUFFER,
                std::slice::from_raw_parts(size.as_ptr().cast::<u8>(), 16),
                glow::STREAM_DRAW,
            );
            gl.bind_buffer_base(glow::UNIFORM_BUFFER, FRAME_BINDING, Some(self.ubo));
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.masks.texture));
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.colors.texture));
            gl.enable(glow::BLEND);
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
            gl.enable(glow::SCISSOR_TEST);
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            for r in repaint {
                let r = r.intersect(&Px::new(0, 0, w as i32, h as i32));
                if r.is_empty() {
                    continue;
                }
                // GL counts rows from the bottom.
                gl.scissor(r.x0, h as i32 - r.y1, r.width(), r.height());
                gl.clear(glow::COLOR_BUFFER_BIT);
                for b in &self.batches {
                    gl.active_texture(glow::TEXTURE2);
                    gl.bind_texture(glow::TEXTURE_2D, Some(b.image.unwrap_or(self.blank)));
                    for a in 0..ATTRIBS {
                        gl.vertex_attrib_pointer_f32(
                            a,
                            4,
                            glow::FLOAT,
                            false,
                            STRIDE,
                            (b.start as i32) * STRIDE + (a as i32) * 16,
                        );
                    }
                    gl.draw_arrays_instanced(glow::TRIANGLE_STRIP, 0, 4, b.count as i32);
                }
            }
            gl.disable(glow::SCISSOR_TEST);
        }
    }

    /// Reads the frame back and compares it with the CPU's drawing of it (`gpu::checking`).
    pub(crate) fn check(&self, frame: &Frame<'_>, (w, h): (u32, u32), age: i32, repaint: &[Px]) {
        let cpu = frame.pixmap();
        if (cpu.width(), cpu.height()) != (w, h) {
            return;
        }
        let mut got = vec![0u8; (w * h * 4) as usize];
        // SAFETY: reads this context's framebuffer into a buffer of exactly its size.
        unsafe {
            self.gl.pixel_store_i32(glow::PACK_ALIGNMENT, 4);
            self.gl.read_pixels(
                0,
                0,
                w as i32,
                h as i32,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(Some(&mut got)),
            );
        }
        let want = cpu.data();
        static CHECKED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = CHECKED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if n.is_multiple_of(1000) {
            log::info!("gpu check: {n} frames compared so far");
        }
        let (mut bad, mut bx) = (0u64, Px::EMPTY);
        for y in 0..h {
            // GL's rows run from the bottom.
            let g = ((h - 1 - y) * w * 4) as usize;
            let c = (y * w * 4) as usize;
            for x in 0..w as usize {
                let (a, b) = (
                    &got[g + x * 4..g + x * 4 + 4],
                    &want[c + x * 4..c + x * 4 + 4],
                );
                if a.iter().zip(b).any(|(p, q)| p.abs_diff(*q) > 64) {
                    bad += 1;
                    bx = bx.union(&Px::new(x as i32, y as i32, x as i32 + 1, y as i32 + 1));
                }
            }
        }
        // A large difference: both pictures of it kept for a look (the first few only).
        static DUMPED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        if bad > 500 && DUMPED.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 6 {
            let n = DUMPED.load(std::sync::atomic::Ordering::Relaxed);
            let b = bx.intersect(&Px::new(0, 0, w as i32, h as i32));
            let dir = std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_else(|| "/tmp".into());
            for (name, gl_rows) in [("gpu", true), ("cpu", false)] {
                let Some(mut pm) = Pixmap::new(b.width() as u32, b.height() as u32) else {
                    continue;
                };
                for y in 0..b.height() {
                    for x in 0..b.width() {
                        let (sx, sy) = ((b.x0 + x) as u32, (b.y0 + y) as u32);
                        let i = if gl_rows {
                            (((h - 1 - sy) * w + sx) * 4) as usize
                        } else {
                            ((sy * w + sx) * 4) as usize
                        };
                        let src = if gl_rows { &got } else { want };
                        let o = ((y as u32 * b.width() as u32 + x as u32) * 4) as usize;
                        pm.data_mut()[o..o + 4].copy_from_slice(&src[i..i + 4]);
                    }
                }
                let path =
                    std::path::Path::new(&dir).join(format!("kestrel-gpu-check-{n}-{name}.png"));
                let _ = pm.save_png(&path);
            }
        }
        if bad > 16 {
            log::warn!(
                "gpu check: {bad} px differ from the CPU in {bx:?} ({w}x{h}, buffer age {age}, repainted {repaint:?}, damage {:?})",
                frame.damage
            );
        }
    }

    /// After a frame: pictures, marks and shaped runs no layer holds any more are let go.
    fn end_frame(&mut self, frame: &Frame<'_>) {
        self.shaper.end_frame();
        self.let_go_of_pictures();
        let gl = &self.gl;
        self.inks.retain(|id, t| {
            let keep = frame
                .draw_list
                .iter()
                .any(|c| c.layer == *id && c.kind == Kind::Ink);
            if !keep {
                // SAFETY: as above.
                unsafe { gl.delete_texture(t.texture) };
            }
            keep
        });
        // Glyph slots are kept up to a bound, then the atlases start over.
        if self.glyphs.len() > 4096 {
            self.glyphs.clear();
            let _ = self.masks.reset(&self.gl, false);
            let _ = self.colors.reset(&self.gl, false);
        }
    }

    /// Pictures only this cache still holds (the shell let go of them) are deleted, texture
    /// and pixels.
    fn let_go_of_pictures(&mut self) {
        let gl = &self.gl;
        self.images.retain(|_, (p, t)| {
            let keep = Arc::strong_count(p) > 1;
            if !keep {
                // SAFETY: this context's texture, used by no batch any more.
                unsafe { gl.delete_texture(*t) };
            }
            keep
        });
        // A frame the shell let go of (the overview closed): its texture and image go, and
        // with the last holder its buffer.
        let (egl, display) = self.egl;
        let gone: Vec<usize> = self
            .frames
            .iter()
            .filter(|(_, (f, _))| Arc::strong_count(f) == 1)
            .map(|(k, _)| *k)
            .collect();
        for k in gone {
            if let Some((_, img)) = self.frames.remove(&k) {
                img.destroy(egl, display, gl);
            }
        }
    }

    /// Lets go of what the last surface showed (its marks and shaped runs: their keys are its
    /// layers'), keeping the glyph atlases and pictures for the next surface (context current).
    pub(crate) fn forget_scene(&mut self) {
        // Pictures the shell still holds stay: the next surface (the same panel opened again)
        // shows the same ones, and uploading them again was most of the launcher's first
        // frame. One it let go of goes now, not at this context's next frame, which may be
        // long after (the screen picker's frozen screen: 8 MB, and its texture, kept until
        // the next panel opened).
        self.let_go_of_pictures();
        let gl = &self.gl;
        // SAFETY: this context's textures, used by nothing after this.
        unsafe {
            for (_, t) in self.inks.drain() {
                gl.delete_texture(t.texture);
            }
        }
        self.shaper = crate::text::Shaper::default();
        self.insts.clear();
        self.batches.clear();
    }

    /// Lets go of everything this context made (its context current).
    pub(crate) fn destroy(&mut self) {
        let gl = &self.gl;
        // SAFETY: this context's objects, used by nothing after this.
        unsafe {
            for (_, t) in self.images.drain() {
                gl.delete_texture(t.1);
            }
            for (_, t) in self.inks.drain() {
                gl.delete_texture(t.texture);
            }
            gl.delete_texture(self.masks.texture);
            gl.delete_texture(self.colors.texture);
            gl.delete_texture(self.blank);
            gl.delete_buffer(self.vbo);
            gl.delete_buffer(self.ubo);
            gl.delete_vertex_array(self.vao);
        }
    }
}

fn px4(p: Px) -> [f32; 4] {
    [p.x0 as f32, p.y0 as f32, p.x1 as f32, p.y1 as f32]
}

#[cfg(test)]
mod tests {
    use super::{MAX_ATLAS, Shelf, grows};

    /// One frame's `n` glyphs (`w` × `h`) placed as `Renderer::draw` places them: a fill
    /// starts the atlas over, grown when `grows` says, and the frame is placed again.
    fn frame(shelf: &mut Shelf, n: usize, (w, h): (u32, u32)) {
        let mut started_over = false;
        for _ in 0..4 {
            if (0..n).all(|_| shelf.place(w, h).is_some()) {
                return;
            }
            let size = if grows(started_over) {
                (shelf.size * 2).min(MAX_ATLAS)
            } else {
                shelf.size
            };
            started_over = true;
            *shelf = Shelf::new(size);
        }
    }

    /// Days of new text (every frame a few glyphs never drawn before) keep the atlas its size:
    /// it fills now and then and starts over. It grew at every fill, to 4096 px per context.
    #[test]
    fn many_frames_of_new_glyphs_start_the_atlas_over_without_growing_it() {
        let mut shelf = Shelf::new(1024);
        for _ in 0..100_000 {
            frame(&mut shelf, 40, (12, 16));
        }
        assert_eq!(shelf.size, 1024);
    }

    /// A frame whose own glyphs do not fit an empty atlas still gets a bigger one.
    #[test]
    fn a_frame_that_fills_the_atlas_alone_grows_it() {
        let mut shelf = Shelf::new(256);
        // 285 slots of 13 × 17 px in 256, 1,170 in 512, 4,680 in 1024.
        frame(&mut shelf, 3000, (12, 16));
        assert_eq!(shelf.size, 1024);
    }
}
