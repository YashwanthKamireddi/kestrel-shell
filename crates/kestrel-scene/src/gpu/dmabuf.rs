//! Video pictures on the GPU without a copy: a decoded NV12 DMA-BUF (kestrel-video's frames)
//! made an `EGLImage` (EGL_EXT_image_dma_buf_import, with its modifier:
//! EGL_EXT_image_dma_buf_import_modifiers) and bound as an external texture
//! (GL_OES_EGL_image_external_essl3), which the driver samples as RGB: the YUV conversion
//! happens in the texture unit (Mesa's iris lowers it to two plane reads and a matrix), so the
//! picture is never touched by the CPU or copied by the GPU. What mpv's `--hwdec=vaapi` and
//! Chromium's VA-API path do.
//!
//! Imports are made once per decode buffer and kept (`Images`): the decoder cycles through a
//! fixed pool, so after the first loop no frame imports anything.

use std::ffi::c_void;
use std::os::fd::{AsRawFd, BorrowedFd};

use glow::HasContext;
use khronos_egl as k;

/// The EGL the renderer loads (the same type as `egl::Root`'s), named here so the import can
/// be used from a display of the caller's (the test's surfaceless one).
pub type Egl = k::DynamicInstance<k::EGL1_5>;

const LINUX_DMA_BUF: k::Enum = 0x3270;
const LINUX_DRM_FOURCC: k::Attrib = 0x3271;
const PLANE_FD: [k::Attrib; 2] = [0x3272, 0x3275];
const PLANE_OFFSET: [k::Attrib; 2] = [0x3273, 0x3276];
const PLANE_PITCH: [k::Attrib; 2] = [0x3274, 0x3277];
const PLANE_MODIFIER_LO: [k::Attrib; 2] = [0x3443, 0x3445];
const PLANE_MODIFIER_HI: [k::Attrib; 2] = [0x3444, 0x3446];
const YUV_COLOR_SPACE_HINT: k::Attrib = 0x327B;
const SAMPLE_RANGE_HINT: k::Attrib = 0x327C;
const CHROMA_HORIZONTAL_SITING: k::Attrib = 0x327D;
const CHROMA_VERTICAL_SITING: k::Attrib = 0x327E;
const ITU_REC601: k::Attrib = 0x327F;
const ITU_REC709: k::Attrib = 0x3280;
const RANGE_FULL: k::Attrib = 0x3282;
const RANGE_NARROW: k::Attrib = 0x3283;
const SITING_0: k::Attrib = 0x3284;
const SITING_HALF: k::Attrib = 0x3285;
/// `GL_TEXTURE_EXTERNAL_OES`.
const TEXTURE_EXTERNAL: u32 = 0x8D65;

/// The colours a picture's numbers stand for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Matrix {
    /// SD (BT.601).
    Rec601,
    /// HD (BT.709).
    Rec709,
}

impl Matrix {
    /// What a clip that does not say is taken to be, by its height (mpv's and Chromium's
    /// rule: HD sizes are BT.709).
    pub fn guess(height: u32) -> Matrix {
        if height >= 720 {
            Matrix::Rec709
        } else {
            Matrix::Rec601
        }
    }
}

/// One DMA-BUF picture: its descriptor and layout, as kestrel-video's `Frame` gives them.
#[derive(Debug, Clone, Copy)]
pub struct Dmabuf<'a> {
    pub fd: BorrowedFd<'a>,
    /// DRM fourcc (NV12).
    pub fourcc: u32,
    pub modifier: u64,
    /// The visible picture (the buffer may be larger).
    pub size: (u32, u32),
    /// `(offset, stride)` of each plane, in bytes, all in this one buffer.
    pub planes: [(u32, u32); 2],
    pub matrix: Matrix,
    /// Studio range (16-235), as nearly every clip is.
    pub narrow: bool,
}

/// `glEGLImageTargetTexture2DOES`.
type ImageTargetTexture = unsafe extern "system" fn(target: u32, image: *mut c_void);

/// A DMA-BUF picture as a texture (an external one: sample it with `samplerExternalOES`).
pub struct Image {
    image: k::Image,
    pub texture: glow::Texture,
    pub size: (u32, u32),
}

/// Makes `buf` a texture of the context current on this thread (on `display`): the whole
/// NV12 picture as one external texture, converted to RGB by the driver.
pub fn import(
    egl: &Egl,
    display: k::Display,
    gl: &glow::Context,
    buf: &Dmabuf<'_>,
) -> Result<Image, String> {
    let fd = buf.fd.as_raw_fd() as k::Attrib;
    let mut attrs: Vec<k::Attrib> = vec![
        k::WIDTH as k::Attrib,
        buf.size.0 as k::Attrib,
        k::HEIGHT as k::Attrib,
        buf.size.1 as k::Attrib,
        LINUX_DRM_FOURCC,
        buf.fourcc as k::Attrib,
        YUV_COLOR_SPACE_HINT,
        match buf.matrix {
            Matrix::Rec601 => ITU_REC601,
            Matrix::Rec709 => ITU_REC709,
        },
        SAMPLE_RANGE_HINT,
        if buf.narrow { RANGE_NARROW } else { RANGE_FULL },
        // MPEG chroma siting (H.264, HEVC, VP9 and AV1 default): left, between the rows.
        CHROMA_HORIZONTAL_SITING,
        SITING_0,
        CHROMA_VERTICAL_SITING,
        SITING_HALF,
    ];
    for (i, &(offset, pitch)) in buf.planes.iter().enumerate() {
        attrs.extend_from_slice(&[
            PLANE_FD[i],
            fd,
            PLANE_OFFSET[i],
            offset as k::Attrib,
            PLANE_PITCH[i],
            pitch as k::Attrib,
            PLANE_MODIFIER_LO[i],
            (buf.modifier & 0xffff_ffff) as k::Attrib,
            PLANE_MODIFIER_HI[i],
            (buf.modifier >> 32) as k::Attrib,
        ]);
    }
    attrs.push(k::ATTRIB_NONE);
    image(
        egl,
        display,
        gl,
        &attrs,
        TEXTURE_EXTERNAL,
        buf.size,
        buf.modifier,
    )
}

/// Makes `f` (one RGB plane: a window's picture, services::gpu_frame) a plain texture of the
/// context current on this thread, sampled as any picture (`sampler2D`). The image aliases the
/// buffer: what is copied into it later shows at the next draw.
pub fn import_rgb(
    egl: &Egl,
    display: k::Display,
    gl: &glow::Context,
    f: &kestrel_services::gpu_frame::GpuFrame,
) -> Result<Image, String> {
    let mut attrs: Vec<k::Attrib> = vec![
        k::WIDTH as k::Attrib,
        f.width as k::Attrib,
        k::HEIGHT as k::Attrib,
        f.height as k::Attrib,
        LINUX_DRM_FOURCC,
        f.fourcc as k::Attrib,
        PLANE_FD[0],
        f.fd.as_raw_fd() as k::Attrib,
        PLANE_OFFSET[0],
        f.offset as k::Attrib,
        PLANE_PITCH[0],
        f.stride as k::Attrib,
    ];
    // DRM_FORMAT_MOD_INVALID: no modifier given (the driver's implied layout).
    if f.modifier != 0x00ff_ffff_ffff_ffff {
        attrs.extend_from_slice(&[
            PLANE_MODIFIER_LO[0],
            (f.modifier & 0xffff_ffff) as k::Attrib,
            PLANE_MODIFIER_HI[0],
            (f.modifier >> 32) as k::Attrib,
        ]);
    }
    attrs.push(k::ATTRIB_NONE);
    image(
        egl,
        display,
        gl,
        &attrs,
        glow::TEXTURE_2D,
        (f.width, f.height),
        f.modifier,
    )
}

/// Makes `buf` (a kestrel-video decode buffer, `kestrel_video::Format`) plain textures of the
/// context current on this thread, sampled at their full precision by kestrel's own conversion
/// (`gpu::colour`), as libplacebo samples the planes of a hardware-decoded picture:
/// - two planes (NV12, P010, P012): its luma (one channel: `DRM_FORMAT_R8`, or `R16`) and its
///   interleaved chroma at half size (two channels: `GR88`, or `GR1616`; red is Cb, green Cr);
/// - packed 4:2:2 (YUYV, Y210, Y212): one texture half as wide, a texel a pixel pair's
///   Y0 Cb Y1 Cr (`ABGR8888`, or `ABGR16161616`: red Y0, green Cb, blue Y1, alpha Cr);
/// - packed 4:4:4: one texture, a texel a pixel (XYUV as `ABGR8888`: red Cr, green Cb, blue Y;
///   Y410 as `ABGR2101010` and Y412 as `ABGR16161616`: red Cb, green Y, blue Cr).
///
/// Returns (luma or the packed picture, the chroma of two planes).
pub fn import_planes(
    egl: &Egl,
    display: k::Display,
    gl: &glow::Context,
    buf: &Dmabuf<'_>,
) -> Result<(Image, Option<Image>), String> {
    use kestrel_video::Layout;
    let format = kestrel_video::Format::of(buf.fourcc).ok_or("not a decode buffer")?;
    let (w, h) = buf.size;
    let wide = format.bits > 8;
    // (fourcc, size) of each texture.
    let textures: Vec<([u8; 4], (u32, u32))> = match format.layout {
        Layout::TwoPlanes => vec![
            (if wide { *b"R16 " } else { *b"R8  " }, (w, h)),
            (
                if wide { *b"GR32" } else { *b"GR88" },
                (w.div_ceil(2), h.div_ceil(2)),
            ),
        ],
        Layout::Packed422 => vec![(if wide { *b"AB48" } else { *b"AB24" }, (w.div_ceil(2), h))],
        Layout::Packed444 => vec![(
            match format.bits {
                8 => *b"AB24",
                10 => *b"AB30",
                _ => *b"AB48",
            },
            (w, h),
        )],
    };
    let fd = buf.fd.as_raw_fd() as k::Attrib;
    let mut made = Vec::with_capacity(2);
    for (i, &(fourcc, size)) in textures.iter().enumerate() {
        let (offset, pitch) = buf.planes[i];
        let attrs: Vec<k::Attrib> = vec![
            k::WIDTH as k::Attrib,
            size.0 as k::Attrib,
            k::HEIGHT as k::Attrib,
            size.1 as k::Attrib,
            LINUX_DRM_FOURCC,
            u32::from_le_bytes(fourcc) as k::Attrib,
            PLANE_FD[0],
            fd,
            PLANE_OFFSET[0],
            offset as k::Attrib,
            PLANE_PITCH[0],
            pitch as k::Attrib,
            PLANE_MODIFIER_LO[0],
            (buf.modifier & 0xffff_ffff) as k::Attrib,
            PLANE_MODIFIER_HI[0],
            (buf.modifier >> 32) as k::Attrib,
            k::ATTRIB_NONE,
        ];
        match image(
            egl,
            display,
            gl,
            &attrs,
            glow::TEXTURE_2D,
            size,
            buf.modifier,
        ) {
            Ok(img) => made.push(img),
            Err(e) => {
                for img in made {
                    img.destroy(egl, display, gl);
                }
                return Err(e);
            }
        }
    }
    let mut made = made.into_iter();
    let y = made.next().ok_or("no picture texture")?;
    Ok((y, made.next()))
}

/// An EGLImage made from `attrs` (a DMA-BUF import), bound to a new texture of `target`.
fn image(
    egl: &Egl,
    display: k::Display,
    gl: &glow::Context,
    attrs: &[k::Attrib],
    target: u32,
    size: (u32, u32),
    modifier: u64,
) -> Result<Image, String> {
    let bind: ImageTargetTexture = egl
        .get_proc_address("glEGLImageTargetTexture2DOES")
        // SAFETY: the extension's documented signature.
        .map(|f| unsafe { std::mem::transmute::<extern "system" fn(), ImageTargetTexture>(f) })
        .ok_or("no glEGLImageTargetTexture2DOES")?;
    // SAFETY: a DMA-BUF import takes no context and no client buffer (EGL dups the fds).
    let image = egl
        .create_image(
            display,
            unsafe { k::Context::from_ptr(k::NO_CONTEXT) },
            LINUX_DMA_BUF,
            unsafe { k::ClientBuffer::from_ptr(std::ptr::null_mut()) },
            attrs,
        )
        .map_err(|e| format!("eglCreateImage (dma-buf, modifier {modifier:#x}): {e}"))?;
    // SAFETY: GL calls on the current context; the image is live.
    unsafe {
        let texture = match gl.create_texture() {
            Ok(t) => t,
            Err(e) => {
                let _ = egl.destroy_image(display, image);
                return Err(format!("texture: {e}"));
            }
        };
        gl.bind_texture(target, Some(texture));
        for (p, v) in [
            (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
            (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
            (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
            (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
        ] {
            gl.tex_parameter_i32(target, p, v as i32);
        }
        bind(target, image.as_ptr());
        let err = gl.get_error();
        gl.bind_texture(target, None);
        if err != glow::NO_ERROR {
            gl.delete_texture(texture);
            let _ = egl.destroy_image(display, image);
            return Err(format!("glEGLImageTargetTexture2DOES: GL error {err:#x}"));
        }
        Ok(Image {
            image,
            texture,
            size,
        })
    }
}

impl Image {
    /// Frees the texture and the image (on the thread whose context made them).
    pub fn destroy(self, egl: &Egl, display: k::Display, gl: &glow::Context) {
        // SAFETY: the context that made the texture is current here.
        unsafe { gl.delete_texture(self.texture) };
        self.release(egl, display);
    }

    /// Lets go of the image alone, its context lost to a GPU reset (its texture went with
    /// it): an EGLImage is the display's, not the context's, and holds its DMA-BUF until
    /// destroyed (a reset left a 4K clip's 10-21 buffers, ~12 MB each, held: QA 2026-12-05).
    pub fn release(self, egl: &Egl, display: k::Display) {
        if let Err(e) = egl.destroy_image(display, self.image) {
            log::error!("live wallpaper: eglDestroyImage: {e}");
        }
    }
}

/// A picture the CPU made (an animated GIF's frame) as a plain texture, its pixels uploaded
/// in place when the next one comes (one texture per surface, however many frames).
pub struct Rgba {
    pub texture: glow::Texture,
    pub size: (u32, u32),
}

impl Rgba {
    /// Uploads `pixels` (straight RGBA, `size`, top row first) into this texture, made or
    /// resized as needed (`texture` none: a new one).
    pub fn upload(
        gl: &glow::Context,
        texture: Option<Rgba>,
        size: (u32, u32),
        pixels: &[u8],
    ) -> Result<Rgba, String> {
        if pixels.len() != size.0 as usize * size.1 as usize * 4 {
            return Err("picture: wrong size".into());
        }
        // SAFETY: GL calls on the current context; `pixels` is the whole picture.
        unsafe {
            let (texture, same) = match texture {
                Some(t) => (t.texture, t.size == size),
                None => (gl.create_texture()?, false),
            };
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
            let data = glow::PixelUnpackData::Slice(Some(pixels));
            if same {
                gl.tex_sub_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    0,
                    0,
                    size.0 as i32,
                    size.1 as i32,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    data,
                );
            } else {
                for (p, v) in [
                    (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                    (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                    (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                    (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
                ] {
                    gl.tex_parameter_i32(glow::TEXTURE_2D, p, v as i32);
                }
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    glow::RGBA8 as i32,
                    size.0 as i32,
                    size.1 as i32,
                    0,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    data,
                );
            }
            let err = gl.get_error();
            gl.bind_texture(glow::TEXTURE_2D, None);
            if err != glow::NO_ERROR {
                gl.delete_texture(texture);
                return Err(format!("picture upload: GL error {err:#x}"));
            }
            Ok(Rgba { texture, size })
        }
    }

    pub fn destroy(self, gl: &glow::Context) {
        // SAFETY: the context that made it is current.
        unsafe { gl.delete_texture(self.texture) };
    }
}

/// Which texture kind a [`Program`] samples.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sampler {
    /// An imported DMA-BUF (`samplerExternalOES`: YUV to RGB in the texture unit).
    External,
    /// A plain RGBA texture ([`Rgba`]).
    Plain,
}

/// Draws a texture over the whole target, the part `src` (in 0..1 of the picture, x0, y0, x1,
/// y1) of it: a wallpaper's "cover" crop is a `src` smaller than the picture.
pub struct Program {
    program: glow::Program,
    src: Option<glow::UniformLocation>,
    vao: glow::VertexArray,
    sampler: Sampler,
}

const VERTEX: &str = "#version 300 es
uniform vec4 u_src;
out vec2 v_uv;
void main() {
    // A strip of four corners from the vertex number alone (no buffer).
    vec2 p = vec2(float(gl_VertexID & 1), float(gl_VertexID >> 1));
    v_uv = mix(u_src.xy, u_src.zw, vec2(p.x, 1.0 - p.y));
    gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}
";

const FRAGMENT: &str = "#version 300 es
#extension GL_OES_EGL_image_external_essl3 : require
precision mediump float;
uniform samplerExternalOES u_tex;
in vec2 v_uv;
out vec4 o;
void main() {
    o = vec4(texture(u_tex, v_uv).rgb, 1.0);
}
";

/// The same for a plain texture. A GIF's see-through pixels are black (their colour is 0 in
/// the composed canvas): drawn as they are, opaque, the wallpaper's own black.
const FRAGMENT_PLAIN: &str = "#version 300 es
precision mediump float;
uniform sampler2D u_tex;
in vec2 v_uv;
out vec4 o;
void main() {
    vec4 c = texture(u_tex, v_uv);
    o = vec4(c.rgb * c.a, 1.0);
}
";

impl Program {
    /// The program for imported DMA-BUFs.
    pub fn new(gl: &glow::Context) -> Result<Program, String> {
        Self::with(gl, Sampler::External)
    }

    pub fn with(gl: &glow::Context, sampler: Sampler) -> Result<Program, String> {
        let fragment = match sampler {
            Sampler::External => FRAGMENT,
            Sampler::Plain => FRAGMENT_PLAIN,
        };
        // SAFETY: GL calls on the current context.
        unsafe {
            let program = gl.create_program()?;
            let mut shaders = Vec::new();
            for (kind, src) in [
                (glow::VERTEX_SHADER, VERTEX),
                (glow::FRAGMENT_SHADER, fragment),
            ] {
                let s = gl.create_shader(kind)?;
                gl.shader_source(s, src);
                gl.compile_shader(s);
                if !gl.get_shader_compile_status(s) {
                    let log = gl.get_shader_info_log(s);
                    gl.delete_shader(s);
                    gl.delete_program(program);
                    return Err(format!("video shader: {log}"));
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
                let log = gl.get_program_info_log(program);
                gl.delete_program(program);
                return Err(format!("video program: {log}"));
            }
            let vao = gl.create_vertex_array()?;
            Ok(Program {
                src: gl.get_uniform_location(program, "u_src"),
                program,
                vao,
                sampler,
            })
        }
    }

    pub fn sampler(&self) -> Sampler {
        self.sampler
    }

    /// Draws `image`'s `src` part over the bound framebuffer's viewport (an external
    /// program's).
    pub fn draw(&self, gl: &glow::Context, image: &Image, src: [f32; 4]) {
        self.draw_texture(gl, image.texture, src);
    }

    /// Draws `texture` (of this program's sampler kind), its `src` part, over the bound
    /// framebuffer's viewport.
    pub fn draw_texture(&self, gl: &glow::Context, texture: glow::Texture, src: [f32; 4]) {
        let target = match self.sampler {
            Sampler::External => TEXTURE_EXTERNAL,
            Sampler::Plain => glow::TEXTURE_2D,
        };
        // SAFETY: GL calls on the current context, which made the program and the texture.
        unsafe {
            gl.use_program(Some(self.program));
            gl.uniform_4_f32(self.src.as_ref(), src[0], src[1], src[2], src[3]);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(target, Some(texture));
            gl.bind_vertex_array(Some(self.vao));
            gl.disable(glow::BLEND);
            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
            gl.bind_vertex_array(None);
            gl.bind_texture(target, None);
        }
    }

    pub fn destroy(self, gl: &glow::Context) {
        // SAFETY: the context that made them is current.
        unsafe {
            gl.delete_vertex_array(self.vao);
            gl.delete_program(self.program);
        }
    }
}

/// The part of a `picture`-sized image that covers a `target`-sized surface, centred (the
/// wallpaper's fill, as the still picture's `resize_to_fill`), in 0..1 of the picture.
pub fn cover(picture: (u32, u32), target: (u32, u32)) -> [f32; 4] {
    let (pw, ph) = (picture.0.max(1) as f32, picture.1.max(1) as f32);
    let (tw, th) = (target.0.max(1) as f32, target.1.max(1) as f32);
    let scale = (tw / pw).max(th / ph);
    let (w, h) = (tw / scale / pw, th / scale / ph);
    let (x, y) = ((1.0 - w) / 2.0, (1.0 - h) / 2.0);
    [x, y, x + w, y + h]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cover_crops_the_long_side() {
        assert_eq!(cover((1920, 1080), (1920, 1080)), [0.0, 0.0, 1.0, 1.0]);
        // A 4:3 clip on a 16:9 screen: full width, the middle three quarters of its height.
        let c = cover((1440, 1080), (1920, 1080));
        assert_eq!([c[0], c[2]], [0.0, 1.0]);
        assert!((c[1] - 0.125).abs() < 1e-6 && (c[3] - 0.875).abs() < 1e-6);
    }

    /// The first picture of kestrel-video's H.264 test clip (ffmpeg's testsrc2, 256x144),
    /// decoded by ffmpeg's software decoder and converted with BT.601 studio range: the
    /// pixel at the centre of each 16-px cell, row by row.
    const REFERENCE: [[u8; 3]; 144] = include!("dmabuf_reference.in");

    /// The whole path on the GPU: VA-API decodes the clip's first picture into a DMA-BUF, EGL
    /// imports it, GL samples it to RGB in an offscreen target, and the pixels are compared
    /// with the software decoder's. A surfaceless EGL display: no Wayland, no window.
    /// `cargo test -p kestrel-scene --profile fast dmabuf -- --ignored`
    #[test]
    #[ignore = "needs a VA-API GPU and EGL"]
    fn decoded_picture_samples_as_the_software_decoder_does() {
        let clip = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../kestrel-video/tests/data/h264.mp4");
        let player = kestrel_video::Player::open(
            &clip,
            kestrel_video::Options {
                looped: false,
                ..Default::default()
            },
        )
        .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let frame = loop {
            if let Some(f) = player.frame(std::time::Instant::now()) {
                break f;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "{:?}",
                player.status()
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        };
        let (w, h) = frame.size();
        let gpu = super::super::offscreen::Offscreen::new().unwrap();
        let (egl, display, gl) = (&gpu.egl, gpu.display, &gpu.gl);

        let kestrel_video::Picture::Dmabuf { fd, planes: p } = frame.picture() else {
            panic!("a video picture is a DMA-BUF");
        };
        let t0 = std::time::Instant::now();
        let image = import(
            egl,
            display,
            gl,
            &Dmabuf {
                fd,
                fourcc: p.fourcc,
                modifier: p.modifier,
                size: (w, h),
                planes: p.planes,
                matrix: Matrix::Rec601,
                narrow: true,
            },
        )
        .unwrap();
        let imported = t0.elapsed();
        let program = Program::new(gl).unwrap();
        let px = gpu.read(w, h, |gl| program.draw(gl, &image, [0.0, 0.0, 1.0, 1.0]));
        program.destroy(gl);
        image.destroy(egl, display, gl);

        let at = |x: u32, y: u32| {
            let o = ((y * w + x) * 4) as usize;
            [px[o], px[o + 1], px[o + 2]]
        };
        let mut errors: Vec<u32> = Vec::new();
        for j in 0..9 {
            for i in 0..16 {
                let got = at(8 + 16 * i, 8 + 16 * j);
                let want = REFERENCE[(j * 16 + i) as usize];
                let e = (0..3)
                    .map(|c| (got[c] as i32 - want[c] as i32).unsigned_abs())
                    .max()
                    .unwrap_or(0);
                errors.push(e);
            }
        }
        errors.sort_unstable();
        let median = errors[errors.len() / 2];
        let p90 = errors[errors.len() * 9 / 10];
        eprintln!(
            "imported in {:.3} ms; error per sample: median {median}, 90th percentile {p90}, \
             worst {}",
            imported.as_secs_f64() * 1e3,
            errors[errors.len() - 1]
        );
        // Bit-exact decoders; what differs is the chroma upsampling filter and rounding.
        assert!(median <= 4, "median error {median}");
        assert!(p90 <= 24, "90th percentile error {p90}");
    }

    /// A window's picture in GPU memory (services::gpu_frame) as the overview draws it: made on
    /// the render node, written, imported once as a plain texture and sampled; written again,
    /// the same texture shows the new picture with no import or upload (the buffer is the
    /// texture's memory). `cargo test -p kestrel-scene --profile fast gpu_frame -- --ignored`
    #[test]
    #[ignore = "needs a GPU with EGL"]
    fn a_gpu_frame_is_its_texture_without_an_upload() {
        use kestrel_services::gpu_frame::{Allocator, XRGB8888};
        use std::os::fd::AsRawFd;
        let (w, h) = (64u32, 32u32);
        let f = Allocator::open().unwrap().frame(w, h, XRGB8888).unwrap();
        let len = (f.offset + f.stride * h) as usize;
        // SAFETY: a linear DMA-BUF of `len` bytes, mapped for this test's writes only.
        let map = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                f.fd.as_raw_fd(),
                0,
            )
        };
        assert_ne!(map, libc::MAP_FAILED);
        // XRGB8888 is B, G, R, X in memory.
        let fill = |left: [u8; 3], right: [u8; 3]| {
            for y in 0..h {
                for x in 0..w {
                    let [r, g, b] = if x < w / 2 { left } else { right };
                    let o = (f.offset + y * f.stride + x * 4) as usize;
                    // SAFETY: inside the mapping.
                    unsafe {
                        let p = (map as *mut u8).add(o);
                        *p = b;
                        *p.add(1) = g;
                        *p.add(2) = r;
                        *p.add(3) = 255;
                    }
                }
            }
        };
        fill([255, 0, 0], [0, 255, 0]);
        let gpu = super::super::offscreen::Offscreen::new().unwrap();
        let (egl, display, gl) = (&gpu.egl, gpu.display, &gpu.gl);
        let image = import_rgb(egl, display, gl, &f).unwrap();
        let program = Program::with(gl, Sampler::Plain).unwrap();
        let px = |gpu: &super::super::offscreen::Offscreen| {
            gpu.read(w, h, |gl| {
                program.draw_texture(gl, image.texture, [0.0, 0.0, 1.0, 1.0])
            })
        };
        let at = |px: &[u8], x: u32, y: u32| {
            let o = ((y * w + x) * 4) as usize;
            [px[o], px[o + 1], px[o + 2]]
        };
        let first = px(&gpu);
        assert_eq!(at(&first, 8, 16), [255, 0, 0]);
        assert_eq!(at(&first, 56, 16), [0, 255, 0]);
        fill([0, 0, 255], [0, 0, 255]);
        let second = px(&gpu);
        assert_eq!(
            at(&second, 8, 16),
            [0, 0, 255],
            "the new picture, no upload"
        );
        program.destroy(gl);
        image.destroy(egl, display, gl);
        // SAFETY: the mapping made above.
        unsafe { libc::munmap(map, len) };
    }

    /// A GIF's frame as the live surface draws it: uploaded into a plain texture, drawn upright
    /// with the plain program, a see-through pixel black; the next frame uploaded in place.
    /// `cargo test -p kestrel-scene --profile fast rgba -- --ignored`
    #[test]
    #[ignore = "needs a GPU with EGL"]
    fn rgba_frames_draw_upright_and_upload_in_place() {
        let gpu = super::super::offscreen::Offscreen::new().unwrap();
        let gl = &gpu.gl;
        let program = Program::with(gl, Sampler::Plain).unwrap();
        // Top row: red, green; bottom row: blue, see-through.
        let first = [255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 9, 9, 9, 0];
        let t = Rgba::upload(gl, None, (2, 2), &first).unwrap();
        let px = gpu.read(2, 2, |gl| {
            program.draw_texture(gl, t.texture, [0.0, 0.0, 1.0, 1.0])
        });
        let at = |px: &[u8], i: usize| [px[i * 4], px[i * 4 + 1], px[i * 4 + 2], px[i * 4 + 3]];
        assert_eq!(at(&px, 0), [255, 0, 0, 255]);
        assert_eq!(at(&px, 1), [0, 255, 0, 255]);
        assert_eq!(at(&px, 2), [0, 0, 255, 255]);
        assert_eq!(at(&px, 3), [0, 0, 0, 255], "see-through is black, opaque");
        let texture = t.texture;
        let next = [255u8; 16];
        let t = Rgba::upload(gl, Some(t), (2, 2), &next).unwrap();
        assert_eq!(t.texture, texture, "the same texture");
        let px = gpu.read(2, 2, |gl| {
            program.draw_texture(gl, t.texture, [0.0, 0.0, 1.0, 1.0])
        });
        assert_eq!(at(&px, 0), [255, 255, 255, 255]);
        assert!(Rgba::upload(gl, None, (2, 2), &next[..8]).is_err());
        t.destroy(gl);
        program.destroy(gl);
    }
}
