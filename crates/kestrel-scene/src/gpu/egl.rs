//! EGL: one display for the shell's Wayland connection, one root context every render thread's
//! context shares with (Noctalia's `gl_shared_context`), and each thread's window surface.
//!
//! The root is made on a thread of its own at start-up: `eglInitialize` takes 0.4-1.5 s cold
//! (docs/research/RENDERING.md, section 4), which nothing on screen may wait for. Surfaces drawn
//! before it is ready are drawn by the CPU and move over at their next frame after.

use std::ffi::c_void;
use std::sync::OnceLock;

use khronos_egl as egl;

pub(crate) type Egl = egl::DynamicInstance<egl::EGL1_5>;

/// `EGL_PLATFORM_WAYLAND_KHR`.
const PLATFORM_WAYLAND: egl::Enum = 0x31D8;
/// `EGL_BUFFER_AGE_EXT`.
pub(crate) const BUFFER_AGE: egl::Int = 0x313D;

/// `eglSwapBuffersWithDamageKHR` (or the EXT one): the commit carries the changed rectangles.
type SwapWithDamage =
    unsafe extern "system" fn(*mut c_void, *mut c_void, *const egl::Int, egl::Int) -> egl::Boolean;

/// `glGetGraphicsResetStatus` (KHR/EXT_robustness): `GL_NO_ERROR` until the GPU was reset.
type ResetStatus = unsafe extern "system" fn() -> u32;

/// `EGL_EXT_create_context_robustness`'s attribute and value: a GPU reset loses the context
/// and says so (`glGetGraphicsResetStatus`), instead of drawing garbage or black unnoticed.
const RESET_NOTIFICATION_STRATEGY_EXT: egl::Int = 0x3138;
const LOSE_CONTEXT_ON_RESET_EXT: egl::Int = 0x31BF;

/// The display, its config and the root context: made once (and again after a GPU reset:
/// `lost`), shared by every thread.
pub(crate) struct Root {
    pub egl: Egl,
    pub display: egl::Display,
    pub config: egl::Config,
    /// A 10-bit RGB window config (`RGB10_A2`), for a surface drawn in PQ for an HDR screen
    /// (8 bits would band); none: the driver has none.
    pub deep: Option<egl::Config>,
    pub context: egl::Context,
    swap_with_damage: Option<SwapWithDamage>,
    /// `EGL_EXT_buffer_age`: a frame redraws only what changed since its buffer was last shown.
    pub buffer_age: bool,
    /// Contexts are made to report a GPU reset (every context sharing the root's must be made
    /// the same way: `attribs`), and how to ask.
    reset_status: Option<ResetStatus>,
    /// The program, compiled on this root (`gpu::ready`).
    pub program: OnceLock<super::draw::Program>,
    /// Which root this is: 1, 2 after the first GPU reset, ...
    pub generation: u64,
}

/// A GL ES 3.0 context's attributes, robust (`robust`) or not.
fn context_attribs(robust: bool) -> Vec<egl::Int> {
    let mut a = vec![egl::CONTEXT_MAJOR_VERSION, 3, egl::CONTEXT_MINOR_VERSION, 0];
    if robust {
        a.extend([RESET_NOTIFICATION_STRATEGY_EXT, LOSE_CONTEXT_ON_RESET_EXT]);
    }
    a.push(egl::NONE);
    a
}

// SAFETY: EGL display, config and context handles may be used from any thread (EGL 1.4 §3.2;
// only making a context current is per thread, and each thread makes its own current).
unsafe impl Send for Root {}
unsafe impl Sync for Root {}

impl Root {
    /// Connects to the Wayland display at `display` (a live `wl_display*`), and makes the root
    /// context, current on this thread with no surface.
    pub(crate) fn new(display: *mut c_void, generation: u64) -> Result<Root, String> {
        // SAFETY: loads libEGL.so.1, a system library with no initialisers of concern.
        let egl = unsafe { Egl::load_required() }.map_err(|e| format!("libEGL: {e}"))?;
        // SAFETY: `display` is the shell's live wl_display, for the platform it is.
        let dpy =
            unsafe { egl.get_platform_display(PLATFORM_WAYLAND, display, &[egl::ATTRIB_NONE]) }
                .map_err(|e| format!("eglGetPlatformDisplay: {e}"))?;
        egl.initialize(dpy)
            .map_err(|e| format!("eglInitialize: {e}"))?;
        let exts = egl
            .query_string(Some(dpy), egl::EXTENSIONS)
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let has = |name: &str| exts.split(' ').any(|e| e == name);
        if !has("EGL_KHR_surfaceless_context") {
            return Err("no EGL_KHR_surfaceless_context".into());
        }
        egl.bind_api(egl::OPENGL_ES_API)
            .map_err(|e| format!("eglBindAPI: {e}"))?;
        let config = choose_config(&egl, dpy)?;
        let deep = choose_deep_config(&egl, dpy);
        // Raised before the context, so its driver thread is (asked at this thread's start:
        // answered while the driver loaded).
        crate::thread::making_context();
        // Robust where the driver offers it, as KWin asks (eglcontext.cpp): a GPU reset is
        // then seen and recovered from (`Root::reset`, `lost`); else a plain context.
        let robust = has("EGL_EXT_create_context_robustness")
            .then(|| egl.create_context(dpy, config, None, &context_attribs(true)))
            .and_then(Result::ok);
        let (context, robust) = match robust {
            Some(c) => (c, true),
            None => (
                egl.create_context(dpy, config, None, &context_attribs(false))
                    .map_err(|e| format!("eglCreateContext: {e}"))?,
                false,
            ),
        };
        egl.make_current(dpy, None, None, Some(context))
            .map_err(|e| format!("eglMakeCurrent (root): {e}"))?;
        // The context was made robust, so the driver has GL robustness: its query is real.
        let reset_status = robust
            .then(|| {
                [
                    "glGetGraphicsResetStatusKHR",
                    "glGetGraphicsResetStatusEXT",
                    "glGetGraphicsResetStatus",
                ]
                .iter()
                .find_map(|f| egl.get_proc_address(f))
            })
            .flatten()
            // SAFETY: the extension's documented signature.
            .map(|f| unsafe { std::mem::transmute::<extern "system" fn(), ResetStatus>(f) });
        let swap_with_damage = [
            (
                "EGL_KHR_swap_buffers_with_damage",
                "eglSwapBuffersWithDamageKHR",
            ),
            (
                "EGL_EXT_swap_buffers_with_damage",
                "eglSwapBuffersWithDamageEXT",
            ),
        ]
        .iter()
        .filter(|(ext, _)| has(ext))
        .find_map(|(_, f)| egl.get_proc_address(f))
        // SAFETY: the extension's documented signature.
        .map(|f| unsafe { std::mem::transmute::<extern "system" fn(), SwapWithDamage>(f) });
        let buffer_age = has("EGL_EXT_buffer_age");
        // What the driver lacks is said at error level, once (each root made after a reset
        // would say it again): a GPU reset then draws garbage unnoticed, every swap commits
        // the whole surface, or every frame repaints it all, throwing away the damage design.
        // Said at info, or not at all, before (QA 2026-12-05).
        static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        let missing: Vec<&str> = [
            (
                reset_status.is_none(),
                "context robustness (GPU resets are not seen)",
            ),
            (
                swap_with_damage.is_none(),
                "swap_buffers_with_damage (every swap commits the whole surface)",
            ),
            (
                !buffer_age,
                "EGL_EXT_buffer_age (every frame repaints the whole surface)",
            ),
        ]
        .into_iter()
        .filter_map(|(gone, what)| gone.then_some(what))
        .collect();
        if !missing.is_empty() && !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
            log::error!("gpu: the driver lacks {}", missing.join("; "));
        }
        Ok(Root {
            buffer_age,
            egl,
            display: dpy,
            deep,
            config,
            context,
            swap_with_damage,
            reset_status,
            program: OnceLock::new(),
            generation,
        })
    }

    /// The attributes of a context sharing this root's (made the same way, as EGL requires
    /// of a share group's reset strategy).
    pub(crate) fn attribs(&self) -> Vec<egl::Int> {
        context_attribs(self.reset_status.is_some())
    }

    /// Whether the GPU was reset since this root's contexts were made (asked of the context
    /// current on this thread; false where the driver cannot say). Every context of the
    /// group is lost then (`LOSE_CONTEXT_ON_RESET`), guilty or not.
    pub(crate) fn reset(&self) -> bool {
        // SAFETY: GL's own query, with one of this root's contexts current on this thread.
        self.reset_status.is_some_and(|f| unsafe { f() } != 0)
    }

    /// Shows `surface`'s frame with `damage` (whole-pixel rectangles, top-left origin, the
    /// surface `height` tall): only those parts change on screen.
    pub(crate) fn swap(
        &self,
        surface: egl::Surface,
        height: i32,
        damage: &[crate::geom::Px],
    ) -> Result<(), egl::Error> {
        let Some(f) = self.swap_with_damage else {
            return self.egl.swap_buffers(self.display, surface);
        };
        // EGL counts rows from the bottom.
        let rects: Vec<egl::Int> = damage
            .iter()
            .flat_map(|d| [d.x0, height - d.y1, d.width(), d.height()])
            .collect();
        // SAFETY: live display and surface; `rects` holds `damage.len()` rectangles.
        let ok = unsafe {
            f(
                self.display.as_ptr(),
                surface.as_ptr(),
                rects.as_ptr(),
                damage.len() as egl::Int,
            )
        };
        if ok == egl::TRUE {
            Ok(())
        } else {
            Err(self.egl.get_error().unwrap_or(egl::Error::BadSurface))
        }
    }
}

/// A 10-bit RGB (2-bit alpha) window config for GL ES 3, if the driver has one.
fn choose_deep_config(egl: &Egl, dpy: egl::Display) -> Option<egl::Config> {
    let attrs = [
        egl::SURFACE_TYPE,
        egl::WINDOW_BIT,
        egl::RENDERABLE_TYPE,
        egl::OPENGL_ES3_BIT,
        egl::RED_SIZE,
        10,
        egl::GREEN_SIZE,
        10,
        egl::BLUE_SIZE,
        10,
        egl::NONE,
    ];
    let mut configs = Vec::with_capacity(32);
    egl.choose_config(dpy, &attrs, &mut configs).ok()?;
    let size = |c: egl::Config, a| egl.get_config_attrib(dpy, c, a).unwrap_or(0);
    configs.into_iter().find(|&c| {
        [egl::RED_SIZE, egl::GREEN_SIZE, egl::BLUE_SIZE]
            .iter()
            .all(|&a| size(c, a) == 10)
    })
}

/// An 8-bit RGBA window config for GL ES 3 (the alpha a translucent shell needs).
fn choose_config(egl: &Egl, dpy: egl::Display) -> Result<egl::Config, String> {
    let attrs = [
        egl::SURFACE_TYPE,
        egl::WINDOW_BIT,
        egl::RENDERABLE_TYPE,
        egl::OPENGL_ES3_BIT,
        egl::RED_SIZE,
        8,
        egl::GREEN_SIZE,
        8,
        egl::BLUE_SIZE,
        8,
        egl::ALPHA_SIZE,
        8,
        egl::NONE,
    ];
    let mut configs = Vec::with_capacity(32);
    egl.choose_config(dpy, &attrs, &mut configs)
        .map_err(|e| format!("eglChooseConfig: {e}"))?;
    let size = |c: egl::Config, a| egl.get_config_attrib(dpy, c, a).unwrap_or(0);
    configs
        .into_iter()
        .find(|&c| {
            [
                egl::RED_SIZE,
                egl::GREEN_SIZE,
                egl::BLUE_SIZE,
                egl::ALPHA_SIZE,
            ]
            .iter()
            .all(|&a| size(c, a) == 8)
        })
        .ok_or_else(|| "no 8-bit RGBA config".into())
}

/// The root and how far making it is. A root is never freed: a surface still drawing with
/// one that was lost to a GPU reset keeps a valid reference until it notices (`lost`), and a
/// reset is rare enough that the few hundred bytes each costs do not matter.
struct Slot {
    /// The `wl_display*` it was started for (0: not started).
    display: usize,
    /// Making the current root has ended (made or not).
    settled: bool,
    root: Option<&'static Root>,
    /// The current root's generation (bumped by `lost`).
    generation: u64,
    /// What runs on the root once made (`start`'s `ready`).
    ready: Option<fn(&'static Root)>,
}

static SLOT: std::sync::Mutex<Slot> = std::sync::Mutex::new(Slot {
    display: 0,
    settled: false,
    root: None,
    generation: 1,
    ready: None,
});

fn slot() -> std::sync::MutexGuard<'static, Slot> {
    SLOT.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Makes the root on a thread of its own (once per process; later calls do nothing).
/// `display` is the shell's live `wl_display*`; `ready` runs on that thread after it is made
/// (it compiles the shared programs there, with the root current).
pub(crate) fn start(display: *mut c_void, ready: fn(&'static Root)) {
    let generation = {
        let mut s = slot();
        if s.display != 0 {
            return;
        }
        s.display = display as usize;
        s.ready = Some(ready);
        s.generation
    };
    build(display as usize, ready, generation);
}

/// Makes root `generation` on a thread of its own and puts it in the slot (unless another
/// reset came meanwhile).
fn build(display: usize, ready: fn(&'static Root), generation: u64) {
    let spawned = std::thread::Builder::new()
        .name("kestrel-gpu".into())
        .spawn(move || {
            // Its raise asked now, answered while `eglInitialize` loads the driver: the root's
            // and the first kept context are made here (`making_context`).
            crate::thread::thread_started();
            let t = std::time::Instant::now();
            let root = Root::new(display as *mut c_void, generation)
                .inspect_err(|e| log::error!("gpu: it could not start: {e}"))
                .ok()
                .map(|r| &*Box::leak(Box::new(r)));
            if let Some(r) = root {
                ready(r);
                // Nothing stays current on this thread (it ends).
                let _ = r.egl.make_current(r.display, None, None, None);
                log::info!("gpu: ready in {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
            }
            let mut s = slot();
            if s.generation == generation {
                s.root = root;
                s.settled = true;
            }
        });
    if spawned.is_err() {
        slot().settled = true;
    }
}

/// The GPU was reset under root `generation` (a surface saw it: `Root::reset`, or a swap
/// said the context was lost). The first to say so for that root drops it: the contexts kept
/// for new surfaces go (`gpu::forget_kept`) and a new root is made. A surface that saw the
/// reset ends the process (`gpu::fatal`); the live wallpaper's own threads take the new root.
pub(crate) fn lost(generation: u64) {
    let (display, ready, old) = {
        let mut s = slot();
        if s.generation != generation {
            return;
        }
        s.generation += 1;
        s.settled = false;
        (s.display, s.ready, s.root.take())
    };
    log::error!("gpu: the GPU was reset (its contexts are lost)");
    super::forget_kept();
    if let Some(old) = old {
        let _ = old.egl.destroy_context(old.display, old.context);
    }
    if let Some(ready) = ready
        && display != 0
    {
        build(display, ready, generation + 1);
    }
}

/// Whether making the root has ended (made or not).
pub(crate) fn settled() -> bool {
    slot().settled
}

/// The root if it is ready; never waits.
pub(crate) fn root() -> Option<&'static Root> {
    slot().root
}

/// The current root's generation: a surface or kept context made under an older one is lost.
pub(crate) fn generation() -> u64 {
    slot().generation
}
