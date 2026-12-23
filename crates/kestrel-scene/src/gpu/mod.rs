//! Drawing on the GPU (ROADMAP-v3 phase 6), as Noctalia does: GL ES 3 through EGL, one root
//! context made at start-up and shared by a context per render thread, each drawing its
//! surface's draw list with one program (`shader.rs`). The CPU draws only for the screen tests,
//! with GPU drawing turned off (`[gpu]`), and before the root is ready at start; a GPU that
//! cannot draw or is reset ends the process to be started again (`fatal`), never a quiet move
//! to the CPU (a call, 2026-12-05).
//!
//! What differs from Noctalia: damage. Noctalia clears and draws whole surfaces; here a frame
//! redraws only what changed since its buffer was last shown (`EGL_EXT_buffer_age`) and tells
//! the compositor only that (`eglSwapBuffersWithDamageKHR`), as GTK 4 does.

pub mod colour;
pub mod dmabuf;
mod draw;
mod egl;
pub mod offscreen;
pub mod peak;
mod shader;
pub mod shadertoy;

use std::sync::atomic::{AtomicBool, Ordering};

use khronos_egl as k;
use wayland_client::Proxy;
use wayland_client::protocol::wl_surface::WlSurface;

use crate::geom::Px;
use crate::thread::Frame;

/// Whether surfaces are drawn on the GPU (`set_enabled`; off until the shell says).
static ENABLED: AtomicBool = AtomicBool::new(false);

/// Turns GPU drawing on or off: each surface moves over at its next frame. On, the root
/// context starts being made (at the first surface, if none is there yet).
pub fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::Relaxed);
    let display = DISPLAY.load(Ordering::Relaxed);
    if on && display != 0 {
        egl::start(display as *mut std::ffi::c_void, ready);
    }
}

/// The shell's `wl_display*`, once a surface has been made (to start the root later).
static DISPLAY: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub(crate) fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// The GPU failed where nothing else may draw (a call, 2026-12-05: no CPU drawing in its
/// place): said as the error it is, and the process ends, so systemd starts it again on a fresh
/// GPU state (kestrel.service, kestrel-lockd: `Restart=`).
pub(crate) fn fatal(why: &str) -> ! {
    log::error!("gpu: {why}; ending, to be started again");
    std::process::exit(1)
}

/// `KESTREL_GPU_CHECK=1`: every GPU frame is read back before it is shown and compared with the
/// CPU's drawing of the same frame; a difference past anti-aliasing is logged with where it is
/// and what was repainted (a pixel test on the live path, as Skia's and Chrome's: it finds a
/// buffer left with stale or missing parts whatever caused it). For diagnosis only: slow.
pub(crate) fn checking() -> bool {
    static ON: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var_os("KESTREL_GPU_CHECK").is_some());
    *ON
}

/// Starts making the root for `conn`'s display (once; at once, on a thread of its own).
pub(crate) fn start(conn: &wayland_client::Connection) {
    let display = conn.backend().display_ptr();
    DISPLAY.store(display as usize, Ordering::Relaxed);
    if enabled() {
        egl::start(display.cast(), ready);
    }
}

/// Starts making the root for `conn`'s display whatever the GPU setting: a live wallpaper
/// draws on the GPU or not at all (its pictures are GPU buffers).
pub(crate) fn start_always(conn: &wayland_client::Connection) {
    let display = conn.backend().display_ptr();
    DISPLAY.store(display as usize, Ordering::Relaxed);
    egl::start(display.cast(), ready);
}

/// Compiles the program on the root, as soon as it is made, and makes one context ready for
/// the first surface (making a context and its renderer took 11-35 ms of the first panel's
/// first frame; the pool only filled when a panel closed). Again for each root made after a
/// GPU reset (`egl::lost`): a program belongs to its root's share group.
fn ready(root: &'static egl::Root) {
    match draw::Program::compile(&gl_for(root)) {
        Ok(p) => {
            let _ = root.program.set(p);
            fill(root, p);
        }
        Err(e) => log::warn!("gpu: not used, its program did not build: {e}"),
    }
}

/// GL's functions, looked up through `root`'s EGL.
fn gl_for(root: &egl::Root) -> glow::Context {
    // SAFETY: the loader returns EGL's own function pointers for GL ES (or null).
    unsafe {
        glow::Context::from_loader_function(|name| {
            root.egl
                .get_proc_address(name)
                .map_or(std::ptr::null(), |f| f as *const std::ffi::c_void)
        })
    }
}

/// Tops the pool up to `KEEP` contexts, on this thread (the GPU's own at start; one of its
/// own when a surface took the last: `refill`).
fn fill(root: &'static egl::Root, program: draw::Program) {
    loop {
        if KEPT.lock().map_or(true, |p| p.len() >= KEEP) {
            return;
        }
        match Kept::new(root, program) {
            // Kept unless its root was lost meanwhile (a GPU reset while it was made).
            Ok(k) if root.generation == egl::generation() => {
                if let Ok(mut pool) = KEPT.lock() {
                    pool.push(k);
                }
            }
            Ok(k) => {
                k.discard();
                return;
            }
            Err(e) => {
                log::warn!("gpu: no context made ahead: {e}");
                return;
            }
        }
    }
}

/// A surface took the last kept context: another is made on a thread of its own, so the next
/// surface (a panel opening) finds one ready instead of making it in its first frame.
fn refill(root: &'static egl::Root, program: draw::Program) {
    let _ = std::thread::Builder::new()
        .name("kestrel-gpu".into())
        .spawn(move || {
            crate::thread::thread_started();
            fill(root, program);
        });
}

/// A context and what draws with it (its glyph atlases filled), kept between surfaces: a
/// panel opening takes the last one's instead of making a context and filling an atlas again
/// (3-4 ms and up to 8 ms of its first frame under load, measured 2026-11-23). Current on no
/// thread while kept.
struct Kept {
    context: k::Context,
    renderer: draw::Renderer,
    /// The root it shares (its generation says whether a GPU reset lost it).
    root: &'static egl::Root,
}

// SAFETY: a kept context is current on no thread (made so before it is kept), and the
// renderer's objects are that context's; whichever thread takes it makes it current there.
unsafe impl Send for Kept {}

impl Kept {
    /// A new context sharing the root's, with its renderer, current on no thread when done.
    fn new(root: &'static egl::Root, program: draw::Program) -> Result<Kept, String> {
        let (egl, d) = (&root.egl, root.display);
        // This thread raised first: the context's driver thread starts at its level.
        crate::thread::making_context();
        let context = egl
            .create_context(d, root.config, Some(root.context), &root.attribs())
            .map_err(|e| format!("eglCreateContext: {e}"))?;
        // Surfaceless while its renderer is made (EGL_KHR_surfaceless_context: the root's).
        let made = egl
            .make_current(d, None, None, Some(context))
            .map_err(|e| format!("eglMakeCurrent: {e}"))
            .and_then(|()| draw::Renderer::new(gl_for(root), program, (&root.egl, root.display)));
        let _ = egl.make_current(d, None, None, None);
        match made {
            Ok(renderer) => Ok(Kept {
                context,
                renderer,
                root,
            }),
            Err(e) => {
                let _ = egl.destroy_context(d, context);
                Err(e)
            }
        }
    }

    /// Whether its root is the current one (not lost to a GPU reset).
    fn current(&self) -> bool {
        self.root.generation == egl::generation()
    }

    /// Lets go of it (current on no thread): what its renderer made, then the context. One
    /// lost to a reset just goes: its objects went with the GPU's state.
    fn discard(mut self) {
        let (egl, d) = (&self.root.egl, self.root.display);
        if self.current() && egl.make_current(d, None, None, Some(self.context)).is_ok() {
            self.renderer.destroy();
            let _ = egl.make_current(d, None, None, None);
        }
        let _ = egl.destroy_context(d, self.context);
    }
}

/// The contexts kept for new surfaces, let go of: their root was lost to a GPU reset
/// (`egl::lost`).
pub(crate) fn forget_kept() {
    let kept = KEPT.lock().map(|mut p| std::mem::take(&mut *p));
    for k in kept.unwrap_or_default() {
        k.discard();
    }
}

/// Contexts kept for the next surfaces. One: a panel opening takes it, and another is made
/// on a thread of its own at once (`refill`), long before a second opens; two kept a driver
/// context (its thread and memory) idle in every process all day (the 2026-11-30 audit,
/// finding 6).
static KEPT: std::sync::Mutex<Vec<Kept>> = std::sync::Mutex::new(Vec::new());
const KEEP: usize = 1;

/// A render thread's surface on the GPU: a context (sharing the root's), its EGL window on
/// the `wl_surface`, and what draws into it. Made and used on that thread only.
pub(crate) struct GlSurface {
    root: &'static egl::Root,
    /// Always there until dropped (then kept for the next surface, or destroyed).
    kept: Option<Kept>,
    surface: k::Surface,
    /// Dropped after the EGL surface (it must outlive it; the `wl_surface` outlives both:
    /// the target's lease).
    window: wayland_egl::WlEglSurface,
    size: (u32, u32),
    /// The damage of the last frames shown, newest first (a buffer `age` frames old needs the
    /// union of the newest `age - 1` and this frame's).
    history: Vec<Vec<Px>>,
    /// Nothing shown yet: the whole surface is damage.
    fresh: bool,
}

/// Why a frame was not shown on the GPU.
pub(crate) enum Failed {
    /// The GPU was reset: every context is lost (`fatal`: started again on a fresh state).
    Reset,
    /// Anything else: the surface's GPU state is made again (`fatal` after a few in a row).
    Other(String),
}

/// What putting a surface on the GPU came to.
pub(crate) enum Made {
    /// The root is still being made: ask again at a later frame.
    NotYet,
    /// It cannot be (said in the journal): `fatal`.
    Never,
    Done(Box<GlSurface>),
}

// SAFETY: a GlSurface is made on its render thread (`Target::pixels`, called only there) and
// used and dropped there; the target holding it only crosses threads before it has one (made
// on the UI thread, then moved to its render thread for good). Its context is current on that
// thread alone.
unsafe impl Send for GlSurface {}

impl GlSurface {
    /// Puts `surface` (`w` × `h` buffer pixels) on the GPU, on this thread, once the root is
    /// ready.
    pub(crate) fn make(surface: &WlSurface, w: u32, h: u32) -> Made {
        if !egl::settled() {
            return Made::NotYet;
        }
        let Some((root, program)) = egl::root().and_then(|r| Some((r, *r.program.get()?))) else {
            return Made::Never;
        };
        let t0 = std::time::Instant::now();
        let made = (|| -> Result<GlSurface, String> {
            let (egl, d) = (&root.egl, root.display);
            let window = wayland_egl::WlEglSurface::new(surface.id(), w as i32, h as i32)
                .map_err(|e| format!("wl_egl_window: {e}"))?;
            // SAFETY: the window is a live wl_egl_window on this display's connection.
            let egl_surface = unsafe {
                egl.create_platform_window_surface(
                    d,
                    root.config,
                    window.ptr() as k::NativeWindowType,
                    &[k::ATTRIB_NONE],
                )
            }
            .map_err(|e| format!("eglCreatePlatformWindowSurface: {e}"))?;
            let undo = |e: String| {
                let _ = egl.make_current(d, None, None, None);
                let _ = egl.destroy_surface(d, egl_surface);
                e
            };
            let (pooled, last) = KEPT.lock().map_or((None, false), |mut k| {
                let p = k.pop();
                let last = p.is_some() && k.is_empty();
                (p, last)
            });
            if last {
                refill(root, program);
            }
            // One kept from before a GPU reset is lost: not used.
            let pooled = pooled.and_then(|k| {
                if k.root.generation == root.generation {
                    Some(k)
                } else {
                    k.discard();
                    None
                }
            });
            let kept = match pooled {
                Some(kept) => {
                    egl.make_current(d, Some(egl_surface), Some(egl_surface), Some(kept.context))
                        .map_err(|e| {
                            let _ = egl.destroy_context(d, kept.context);
                            undo(format!("eglMakeCurrent: {e}"))
                        })?;
                    kept
                }
                None => {
                    let kept = Kept::new(root, program).map_err(undo)?;
                    egl.make_current(d, Some(egl_surface), Some(egl_surface), Some(kept.context))
                        .map_err(|e| {
                            let _ = egl.destroy_context(d, kept.context);
                            undo(format!("eglMakeCurrent: {e}"))
                        })?;
                    kept
                }
            };
            // Paced by the surface's frame callbacks (the target's), never by the swap.
            let _ = egl.swap_interval(d, 0);
            Ok(GlSurface {
                root,
                kept: Some(kept),
                surface: egl_surface,
                window,
                size: (w, h),
                history: Vec::new(),
                fresh: true,
            })
        })();
        if crate::thread::tracing() {
            log::info!(
                "gpu surface {w}x{h} made in {:.2} ms",
                t0.elapsed().as_secs_f64() * 1e3
            );
        }
        match made {
            Ok(s) => Made::Done(Box::new(s)),
            Err(e) => {
                log::error!("gpu: a surface could not be put on the GPU: {e}");
                Made::Never
            }
        }
    }

    /// The surface is now `w` × `h`: the next frame draws all of it.
    pub(crate) fn resize(&mut self, w: u32, h: u32) {
        self.window.resize(w as i32, h as i32, 0, 0);
        self.size = (w, h);
        self.history.clear();
        self.fresh = true;
    }

    /// Draws `frame` and shows it (the swap commits the surface, with whatever state is
    /// pending on it). Err: the GPU failed (`Failed`).
    pub(crate) fn present(&mut self, frame: &Frame<'_>) -> Result<(), Failed> {
        // Asked once a frame, before drawing, as KWin does: a reset that does not make the
        // swap fail drew garbage or black, unnoticed.
        if self.root.generation != egl::generation() {
            return Err(Failed::Reset);
        }
        if self.root.reset() {
            egl::lost(self.root.generation);
            return Err(Failed::Reset);
        }
        let (w, h) = self.size;
        let whole = Px::new(0, 0, w as i32, h as i32);
        let age = if self.root.buffer_age && !self.fresh {
            self.root
                .egl
                .query_surface(self.root.display, self.surface, egl::BUFFER_AGE)
                .unwrap_or(0)
        } else {
            0
        };
        // What this buffer lacks: everything if it is new (or of unknown age), else what
        // changed in the frames since it was shown, and now.
        let repaint: Vec<Px> = if age <= 0 || age as usize - 1 > self.history.len() {
            vec![whole]
        } else {
            let mut r: Vec<Px> = frame.damage.to_vec();
            for d in self.history.iter().take(age as usize - 1) {
                r.extend_from_slice(d);
            }
            // Many small pieces cost a pass each: past a few, one box around them.
            if r.len() > 6 {
                let b = r.iter().fold(Px::EMPTY, |a, d| a.union(d));
                vec![b]
            } else {
                r
            }
        };
        let Some(kept) = self.kept.as_mut() else {
            return Err(Failed::Other("no context".into()));
        };
        let t0 = std::time::Instant::now();
        kept.renderer
            .draw(frame, (w, h), &repaint)
            .map_err(Failed::Other)?;
        let drawn = t0.elapsed();
        if checking() {
            kept.renderer.check(frame, (w, h), age, &repaint);
        }
        let shown: &[Px] = if self.fresh {
            std::slice::from_ref(&whole)
        } else {
            frame.damage
        };
        self.root
            .swap(self.surface, h as i32, shown)
            .map_err(|e| match e {
                // A power event or a reset the driver could not report (no robustness).
                k::Error::ContextLost => {
                    egl::lost(self.root.generation);
                    Failed::Reset
                }
                e => Failed::Other(format!("swap: {e}")),
            })?;
        if self.fresh && crate::thread::tracing() {
            log::info!(
                "gpu first frame {w}x{h}: drawn {:.2} ms, swapped {:.2} ms",
                drawn.as_secs_f64() * 1e3,
                (t0.elapsed() - drawn).as_secs_f64() * 1e3
            );
        }
        self.fresh = false;
        self.history.insert(0, frame.damage.to_vec());
        self.history.truncate(4);
        Ok(())
    }
}

impl Drop for GlSurface {
    fn drop(&mut self) {
        let (egl, d) = (&self.root.egl, self.root.display);
        if let Some(mut kept) = self.kept.take() {
            let current = egl
                .make_current(
                    d,
                    Some(self.surface),
                    Some(self.surface),
                    Some(kept.context),
                )
                .is_ok();
            let mut pool = KEPT.lock().ok();
            // Not one lost to a GPU reset.
            let keep = current && kept.current() && pool.is_some();
            if keep {
                // What this surface showed goes; the glyph atlases stay for the next.
                kept.renderer.forget_scene();
            } else {
                kept.renderer.destroy();
            }
            let _ = egl.make_current(d, None, None, None);
            let _ = egl.destroy_surface(d, self.surface);
            // This one, its atlases filled, is kept over one made ahead with empty ones
            // (`refill`), which goes instead.
            let cold = match pool.as_mut() {
                Some(p) if keep => {
                    let cold = (p.len() >= KEEP).then(|| p.remove(0));
                    p.push(kept);
                    cold
                }
                _ => {
                    let _ = egl.destroy_context(d, kept.context);
                    None
                }
            };
            drop(pool);
            if let Some(c) = cold {
                c.discard();
            }
        } else {
            let _ = egl.destroy_surface(d, self.surface);
        }
        // `window` goes after this, the wl_surface after that (the target's lease).
    }
}

/// A live wallpaper's surface on the GPU (`crate::live`): a context of its own (no glyph
/// atlases, no draw-list program: it draws one picture or one shader over the whole surface)
/// and its EGL window on the `wl_surface`. Made, used and dropped on its thread.
pub(crate) struct LiveGl {
    pub root: &'static egl::Root,
    context: k::Context,
    surface: k::Surface,
    window: wayland_egl::WlEglSurface,
    pub gl: glow::Context,
    pub size: (u32, u32),
    /// Its window has 10 bits a channel (`make`'s `deep`, when the driver had such a config).
    pub deep: bool,
}

/// What putting a live surface on the GPU came to.
pub(crate) enum LiveMade {
    /// The root is still being made.
    NotYet,
    /// It cannot be (no EGL, no GL ES 3): the reason.
    Never(String),
    Done(Box<LiveGl>),
}

// SAFETY: made, used and dropped on its live thread only (see `GlSurface`).
unsafe impl Send for LiveGl {}

impl LiveGl {
    /// `deep`: 10 bits a channel (an HDR10 picture for an HDR screen), if the driver can.
    pub(crate) fn make(surface: &WlSurface, w: u32, h: u32, deep: bool) -> LiveMade {
        if !egl::settled() {
            return LiveMade::NotYet;
        }
        let Some(root) = egl::root() else {
            return LiveMade::Never("no EGL display (the GPU could not start)".into());
        };
        let (egl, d) = (&root.egl, root.display);
        let config = if deep {
            root.deep.unwrap_or(root.config)
        } else {
            root.config
        };
        let made = (|| -> Result<LiveGl, String> {
            let window = wayland_egl::WlEglSurface::new(surface.id(), w as i32, h as i32)
                .map_err(|e| format!("wl_egl_window: {e}"))?;
            // SAFETY: the window is a live wl_egl_window on this display's connection.
            let egl_surface = unsafe {
                egl.create_platform_window_surface(
                    d,
                    config,
                    window.ptr() as k::NativeWindowType,
                    &[k::ATTRIB_NONE],
                )
            }
            .map_err(|e| format!("eglCreatePlatformWindowSurface: {e}"))?;
            // Shares nothing: its textures (the video's pictures) are imported here. This
            // thread raised first, as for every context.
            crate::thread::making_context();
            let context = match egl.create_context(d, config, None, &root.attribs()) {
                Ok(c) => c,
                Err(e) => {
                    let _ = egl.destroy_surface(d, egl_surface);
                    return Err(format!("eglCreateContext: {e}"));
                }
            };
            if let Err(e) = egl.make_current(d, Some(egl_surface), Some(egl_surface), Some(context))
            {
                let _ = egl.destroy_context(d, context);
                let _ = egl.destroy_surface(d, egl_surface);
                return Err(format!("eglMakeCurrent: {e}"));
            }
            // Paced by frame callbacks, never by the swap.
            let _ = egl.swap_interval(d, 0);
            Ok(LiveGl {
                root,
                context,
                surface: egl_surface,
                window,
                gl: gl_for(root),
                size: (w, h),
                deep: config != root.config,
            })
        })();
        match made {
            Ok(g) => LiveMade::Done(Box::new(g)),
            Err(e) => LiveMade::Never(e),
        }
    }

    /// The EGL instance and display, for importing DMA-BUFs (`dmabuf::import`).
    pub(crate) fn egl(&self) -> (&dmabuf::Egl, k::Display) {
        (&self.root.egl, self.root.display)
    }

    pub(crate) fn resize(&mut self, w: u32, h: u32) {
        self.window.resize(w as i32, h as i32, 0, 0);
        self.size = (w, h);
    }

    /// Whether this context is lost (a GPU reset): the caller lets it go and shows the still.
    pub(crate) fn lost(&self) -> bool {
        if self.root.generation != egl::generation() {
            return true;
        }
        if self.root.reset() {
            egl::lost(self.root.generation);
            return true;
        }
        false
    }

    /// Shows what was drawn, the whole surface changed (the swap commits).
    pub(crate) fn swap(&self) -> Result<(), String> {
        let (w, h) = self.size;
        self.root
            .swap(self.surface, h as i32, &[Px::new(0, 0, w as i32, h as i32)])
            .map_err(|e| {
                if e == k::Error::ContextLost {
                    egl::lost(self.root.generation);
                }
                format!("swap: {e}")
            })
    }
}

impl Drop for LiveGl {
    fn drop(&mut self) {
        let (egl, d) = (&self.root.egl, self.root.display);
        let _ = egl.make_current(d, None, None, None);
        let _ = egl.destroy_surface(d, self.surface);
        let _ = egl.destroy_context(d, self.context);
        // `window` goes after this, the wl_surface after that (the target's lease).
    }
}
