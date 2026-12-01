//! The render thread's own way onto the screen: a `wl_surface` it alone commits, paced by
//! frame callbacks on its own event queue, drawn into three shared-memory buffers.
//!
//! wayland-client allows several event queues on one connection. This one carries only what
//! the render thread needs (frame callbacks, buffer releases, `wl_shm`), so a logic thread
//! stuck in a slow `update` never stands between the compositor and the next frame
//! (docs/design/RENDER-THREAD.md, "Integration", points 1-3).
//!
//! Rule: once a surface is handed to a [`Target`], nothing else attaches or commits it.

use std::fs::File;
use std::os::fd::{AsFd, AsRawFd};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use memmap2::MmapMut;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::protocol::{
    wl_buffer, wl_callback, wl_compositor, wl_region, wl_registry, wl_shm, wl_shm_pool,
};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};
use wayland_protocols::ext::background_effect::v1::client::{
    ext_background_effect_manager_v1::{self, ExtBackgroundEffectManagerV1},
    ext_background_effect_surface_v1::ExtBackgroundEffectSurfaceV1,
};

use wayland_protocols::wp::alpha_modifier::v1::client::{
    wp_alpha_modifier_surface_v1::WpAlphaModifierSurfaceV1, wp_alpha_modifier_v1::WpAlphaModifierV1,
};
use wayland_protocols::wp::color_management::v1::client::{
    wp_color_management_surface_feedback_v1::{self, WpColorManagementSurfaceFeedbackV1},
    wp_color_management_surface_v1::WpColorManagementSurfaceV1,
    wp_color_manager_v1::{self, WpColorManagerV1},
    wp_image_description_creator_params_v1::WpImageDescriptionCreatorParamsV1,
    wp_image_description_info_v1::{self, WpImageDescriptionInfoV1},
    wp_image_description_v1::{self, WpImageDescriptionV1},
};

use wayland_protocols::wp::presentation_time::client::{
    wp_presentation::{self, WpPresentation},
    wp_presentation_feedback::{self, WpPresentationFeedback},
};

use crate::geom::Px;
use crate::thread::{Frame, FrameClock, Sink};

/// Three buffers: drawing never waits for the compositor to release the one on screen (the
/// same reason as the vendored softbuffer's third buffer).
const BUFFERS: usize = 3;

/// How long a frame callback is waited for. A surface the compositor does not show (another
/// workspace, a closed output) gets none; past this the render thread draws anyway, so it
/// never hangs, at one frame a second at most.
const FRAME_WAIT: Duration = Duration::from_secs(1);

/// What this queue's events change.
#[derive(Default)]
struct Events {
    shm: Option<wl_shm::WlShm>,
    /// For blur regions (`wl_region`s are made by the compositor global).
    compositor: Option<wl_compositor::WlCompositor>,
    /// The compositor's background effects, if it has them (`ext-background-effect-v1`).
    effects: Option<ExtBackgroundEffectManagerV1>,
    /// It said it can blur.
    can_blur: bool,
    /// The compositor's surface opacity (`wp-alpha-modifier-v1`), if it has it.
    alpha: Option<WpAlphaModifierV1>,
    frame_done: bool,
    /// The compositor's presentation feedback (`wp_presentation`), if it has it, and the clock
    /// its times are on.
    presentation: Option<WpPresentation>,
    clock: Option<u32>,
    /// When the last frame asked about was shown and the screen's refresh then (`presented`).
    presented: Option<Presented>,
    /// The compositor's colour management (`wp-color-management-v1`), and what it takes.
    cm: Option<WpColorManagerV1>,
    cm_can: CmSupport,
    /// An image description asked for: made (true) or refused (false); none: not yet.
    described: Option<bool>,
    /// What the last image description's information said.
    info: DescriptionInfo,
    /// The compositor prefers another description for the surface (its output changed).
    preferred_changed: bool,
}

/// What a compositor's colour manager takes (its `supported_*` events).
#[derive(Default, Clone, Copy, Debug)]
struct CmSupport {
    parametric: bool,
    mastering: bool,
    pq: bool,
    hlg: bool,
    bt2020: bool,
    perceptual: bool,
}

/// An image description's information (`wp_image_description_info_v1`), as far as kestrel
/// reads it.
#[derive(Default, Clone, Copy, Debug)]
struct DescriptionInfo {
    tf: Option<wp_color_manager_v1::TransferFunction>,
    /// Maximum and reference white luminance, cd/m².
    max_lum: u32,
    reference_lum: u32,
    /// The target (display) peak, cd/m².
    target_max: u32,
    done: bool,
}

/// What a surface's screen shows best, from the compositor (`Target::screen`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    /// It takes PQ (HDR10) pictures, described as such, without kestrel tone mapping them.
    pub hdr: bool,
    /// Its peak and its SDR white, cd/m² (0: not said).
    pub peak: u32,
    pub white: u32,
}

/// An HDR clip's own description for a surface (`Target::describe_hdr`): its transfer and
/// its HDR10 metadata (none for most HLG).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hdr10 {
    /// HLG (else PQ).
    pub hlg: bool,
    /// CIE xy of red, green, blue, white.
    pub primaries: Option<[[f32; 2]; 4]>,
    /// Mastering display min and max luminance, cd/m².
    pub mastering: Option<(f32, f32)>,
    pub max_cll: Option<u16>,
    pub max_fall: Option<u16>,
}

impl Dispatch<wl_registry::WlRegistry, ()> for Events {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name, interface, ..
        } = event
        {
            match interface.as_str() {
                "wl_shm" if state.shm.is_none() => {
                    state.shm = Some(registry.bind(name, 1, qh, ()));
                }
                "wl_compositor" if state.compositor.is_none() => {
                    state.compositor = Some(registry.bind(name, 1, qh, ()));
                }
                "ext_background_effect_manager_v1" if state.effects.is_none() => {
                    state.effects = Some(registry.bind(name, 1, qh, ()));
                }
                "wp_alpha_modifier_v1" if state.alpha.is_none() => {
                    state.alpha = Some(registry.bind(name, 1, qh, ()));
                }
                "wp_color_manager_v1" if state.cm.is_none() => {
                    state.cm = Some(registry.bind(name, 1, qh, ()));
                }
                "wp_presentation" if state.presentation.is_none() => {
                    state.presentation = Some(registry.bind(name, 1, qh, ()));
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<ExtBackgroundEffectManagerV1, ()> for Events {
    fn event(
        state: &mut Self,
        _: &ExtBackgroundEffectManagerV1,
        event: ext_background_effect_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_background_effect_manager_v1::Event::Capabilities { flags } = event {
            state.can_blur = flags
                .into_result()
                .is_ok_and(|f| f.contains(ext_background_effect_manager_v1::Capability::Blur));
        }
    }
}

wayland_client::delegate_noop!(Events: ignore wl_compositor::WlCompositor);
wayland_client::delegate_noop!(Events: ignore wl_region::WlRegion);
wayland_client::delegate_noop!(Events: ignore ExtBackgroundEffectSurfaceV1);
wayland_client::delegate_noop!(Events: ignore WpAlphaModifierV1);
wayland_client::delegate_noop!(Events: ignore WpColorManagementSurfaceV1);
wayland_client::delegate_noop!(Events: ignore WpImageDescriptionCreatorParamsV1);

impl Dispatch<WpColorManagerV1, ()> for Events {
    fn event(
        state: &mut Self,
        _: &WpColorManagerV1,
        event: wp_color_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wayland_client::WEnum::Value;
        use wp_color_manager_v1::{Event, Feature, Primaries, RenderIntent, TransferFunction};
        let c = &mut state.cm_can;
        match event {
            Event::SupportedFeature {
                feature: Value(Feature::Parametric),
            } => c.parametric = true,
            Event::SupportedFeature {
                feature: Value(Feature::SetMasteringDisplayPrimaries),
            } => c.mastering = true,
            Event::SupportedTfNamed {
                tf: Value(TransferFunction::St2084Pq),
            } => c.pq = true,
            Event::SupportedTfNamed {
                tf: Value(TransferFunction::Hlg),
            } => c.hlg = true,
            Event::SupportedPrimariesNamed {
                primaries: Value(Primaries::Bt2020),
            } => c.bt2020 = true,
            Event::SupportedIntent {
                render_intent: Value(RenderIntent::Perceptual),
            } => c.perceptual = true,
            _ => {}
        }
    }
}

impl Dispatch<WpColorManagementSurfaceFeedbackV1, ()> for Events {
    fn event(
        state: &mut Self,
        _: &WpColorManagementSurfaceFeedbackV1,
        event: wp_color_management_surface_feedback_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_color_management_surface_feedback_v1::Event::PreferredChanged { .. } = event {
            state.preferred_changed = true;
        }
    }
}

impl Dispatch<WpImageDescriptionV1, ()> for Events {
    fn event(
        state: &mut Self,
        _: &WpImageDescriptionV1,
        event: wp_image_description_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wp_image_description_v1::Event::Ready { .. } => state.described = Some(true),
            wp_image_description_v1::Event::Failed { msg, .. } => {
                log::info!("colour management: description refused: {msg}");
                state.described = Some(false);
            }
            _ => {}
        }
    }
}

impl Dispatch<WpImageDescriptionInfoV1, ()> for Events {
    fn event(
        state: &mut Self,
        _: &WpImageDescriptionInfoV1,
        event: wp_image_description_info_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use wp_image_description_info_v1::Event;
        let i = &mut state.info;
        match event {
            Event::TfNamed { tf } => i.tf = tf.into_result().ok(),
            Event::Luminances {
                max_lum,
                reference_lum,
                ..
            } => {
                i.max_lum = max_lum;
                i.reference_lum = reference_lum;
            }
            Event::TargetLuminance { max_lum, .. } => i.target_max = max_lum,
            Event::Done => i.done = true,
            _ => {}
        }
    }
}
wayland_client::delegate_noop!(Events: ignore WpAlphaModifierSurfaceV1);

impl Dispatch<wl_shm::WlShm, ()> for Events {
    fn event(
        _: &mut Self,
        _: &wl_shm::WlShm,
        _: wl_shm::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_shm_pool::WlShmPool, ()> for Events {
    fn event(
        _: &mut Self,
        _: &wl_shm_pool::WlShmPool,
        _: wl_shm_pool::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_buffer::WlBuffer, Arc<AtomicBool>> for Events {
    fn event(
        _: &mut Self,
        _: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        released: &Arc<AtomicBool>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event {
            released.store(true, Ordering::Release);
        }
    }
}

/// A frame on screen, as the compositor said (`wp_presentation_feedback.presented`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Presented {
    /// When it turned to light (on this process's monotonic clock).
    pub at: Instant,
    /// The screen's refresh period then; none: it has no fixed one (VRR) or did not say.
    pub refresh: Option<Duration>,
}

impl Dispatch<WpPresentation, ()> for Events {
    fn event(
        state: &mut Self,
        _: &WpPresentation,
        event: wp_presentation::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_presentation::Event::ClockId { clk_id } = event {
            if state.clock.is_none() {
                log::info!("presentation feedback: on (clock {clk_id})");
            }
            state.clock = Some(clk_id);
        }
    }
}

impl Dispatch<WpPresentationFeedback, ()> for Events {
    fn event(
        state: &mut Self,
        _: &WpPresentationFeedback,
        event: wp_presentation_feedback::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_presentation_feedback::Event::Presented {
            tv_sec_hi,
            tv_sec_lo,
            tv_nsec,
            refresh,
            ..
        } = event
        {
            let shown = Duration::new((u64::from(tv_sec_hi) << 32) | u64::from(tv_sec_lo), tv_nsec);
            if let Some(at) = state.clock.and_then(|c| on_our_clock(c, shown)) {
                state.presented = Some(Presented {
                    at,
                    refresh: (refresh > 0).then(|| Duration::from_nanos(u64::from(refresh))),
                });
            }
        }
    }
}

/// `t` on clock `clock` (the compositor's presentation clock) as an `Instant` of this process:
/// read both clocks now and step back by the difference. Only CLOCK_MONOTONIC (what Hyprland,
/// wlroots, KWin and Mutter use; `Instant`'s own clock on Linux); another: none.
fn on_our_clock(clock: u32, t: Duration) -> Option<Instant> {
    const CLOCK_MONOTONIC: u32 = 1;
    if clock != CLOCK_MONOTONIC {
        return None;
    }
    let now = Instant::now();
    let ts = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    let then = Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32);
    Some(match then.checked_sub(t) {
        Some(ago) => now.checked_sub(ago)?,
        None => now + (t - then),
    })
}

impl Dispatch<wl_callback::WlCallback, ()> for Events {
    fn event(
        state: &mut Self,
        _: &wl_callback::WlCallback,
        event: wl_callback::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { .. } = event {
            state.frame_done = true;
        }
    }
}

/// One shared-memory buffer the size of the surface.
struct Buffer {
    _file: File,
    map: MmapMut,
    _pool: wl_shm_pool::WlShmPool,
    buffer: wl_buffer::WlBuffer,
    released: Arc<AtomicBool>,
    /// Frames since its pixels were last written (0: never written, copy everything).
    age: u32,
}

impl Drop for Buffer {
    fn drop(&mut self) {
        self.buffer.destroy();
    }
}

fn memfd() -> std::io::Result<File> {
    use rustix::fs::{MemfdFlags, SealFlags};
    let fd = rustix::fs::memfd_create(
        c"kestrel-render",
        MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING,
    )?;
    rustix::fs::fcntl_add_seals(&fd, SealFlags::SHRINK | SealFlags::SEAL)?;
    Ok(File::from(fd))
}

impl Buffer {
    fn new(
        shm: &wl_shm::WlShm,
        width: u32,
        height: u32,
        qh: &QueueHandle<Events>,
    ) -> std::io::Result<Buffer> {
        let stride = width as i32 * 4;
        let size = stride * height as i32;
        let file = memfd()?;
        file.set_len(size as u64)?;
        // SAFETY: the file is ours, sealed against shrinking, and kept alive with the map.
        let map = unsafe { MmapMut::map_mut(file.as_raw_fd())? };
        let pool = shm.create_pool(file.as_fd(), size, qh, ());
        let released = Arc::new(AtomicBool::new(true));
        let buffer = pool.create_buffer(
            0,
            width as i32,
            height as i32,
            stride,
            wl_shm::Format::Argb8888,
            qh,
            released.clone(),
        );
        Ok(Buffer {
            _file: file,
            map,
            _pool: pool,
            buffer,
            released,
            age: 0,
        })
    }
}

/// A surface the render thread draws and commits: both its [`FrameClock`] and its [`Sink`]
/// (one object, since both work on the same queue; see [`Target::split`]).
pub struct Target {
    conn: Connection,
    queue: EventQueue<Events>,
    events: Events,
    qh: QueueHandle<Events>,
    surface: WlSurface,
    width: u32,
    height: u32,
    buffers: Vec<Buffer>,
    /// The damage of the last frames, newest first: a buffer `age` frames old needs the union
    /// of the newest `age` entries copied in (buffer age, as EGL's).
    history: Vec<Vec<Px>>,
    /// The damage of frames drawn but not shown (every buffer was with the compositor): shown
    /// with the next frame that is, in its history entry and its damage to the compositor.
    /// `history` holds presented frames only, as buffer age counts them: a skipped frame kept
    /// there put the two out of step, and its changes (and the frame before's) were never
    /// copied into the next buffer nor told to the compositor.
    unshown: Vec<Px>,
    /// A frame callback was asked for with the last commit and has not come yet.
    waiting: bool,
    /// When each frame will be shown, from the callbacks' timing (`next_frame`).
    pacer: crate::pace::Pacer,
    /// The last present found no free buffer (`next_frame` waits for a release).
    starved: bool,
    /// It blurs behind its blurred layers itself ([`Target::with_blur`]).
    owns_blur: bool,
    /// This surface's blur object (its only one: a second is a protocol error), made at the
    /// first frame.
    blur: Option<ExtBackgroundEffectSurfaceV1>,
    /// Its opacity object while it is drawn see-through (`set_alpha`; its only one, as blur).
    alpha: Option<WpAlphaModifierSurfaceV1>,
    /// The blur region last sent (`None`: none sent yet; the first frame always sends one, as
    /// an empty region means "blur nothing" where no region would let a compositor rule blur
    /// the whole surface).
    blurred: Option<Vec<Px>>,
    /// Drawn on the GPU ([`crate::gpu`]) once it can be; the shared-memory buffers are let go
    /// then (made again if the GPU fails).
    gl: Option<Box<crate::gpu::GlSurface>>,
    /// The GPU cannot draw this surface: the CPU does, for good.
    cpu_only: bool,
    /// Its colour management objects (`screen`, `describe_hdr`), made when first needed.
    feedback: Option<WpColorManagementSurfaceFeedbackV1>,
    colour: Option<WpColorManagementSurfaceV1>,
    /// Raised when its render thread is told to stop: every wait for the compositor ends at
    /// once (`split` makes it).
    stop: Option<Arc<Stop>>,
    /// Keeps the surface alive while this target draws it ([`Target::leased`]). Last, so it is
    /// let go after everything above that uses the surface.
    lease: Option<Box<dyn std::any::Any + Send>>,
}

/// The globals a target needs, for one connection: bound once, on a queue kept for the
/// connection's life. Each target used to make its own registry and bind them on its own queue;
/// a registry and those globals cannot be destroyed (the protocol has no request for it), so
/// every panel opening left them, and its queue, behind for good, here and in the compositor
/// (measured: one 29 KiB queue per opening, 2026-11-21).
#[derive(Clone)]
struct Globals {
    shm: Option<wl_shm::WlShm>,
    compositor: Option<wl_compositor::WlCompositor>,
    effects: Option<ExtBackgroundEffectManagerV1>,
    can_blur: bool,
    alpha: Option<WpAlphaModifierV1>,
    cm: Option<WpColorManagerV1>,
    cm_can: CmSupport,
    presentation: Option<WpPresentation>,
    clock: Option<u32>,
}

/// Binds the connection's globals (and with `gpu`, starts the GPU's root) on a thread of their
/// own, at start: the two roundtrips they take (tens of ms while the compositor is busy
/// starting) held up the first bar on the UI thread when the first target bound them. Without
/// `gpu` the root is made with the first surface (`Target::new`).
pub fn prepare(conn: &Connection, gpu: bool) {
    let conn = conn.clone();
    let _ = std::thread::Builder::new()
        .name("kestrel-globals".into())
        .spawn(move || {
            let _ = globals(&conn);
            if gpu {
                crate::gpu::start(&conn);
            }
        });
}

fn globals(conn: &Connection) -> std::io::Result<Globals> {
    use std::sync::Mutex;
    // By connection (the shell has one; a test may have others): its display's id, and the
    // queue the globals live on.
    type Bound = (
        wayland_client::backend::ObjectId,
        EventQueue<Events>,
        Globals,
    );
    static BOUND: Mutex<Vec<Bound>> = Mutex::new(Vec::new());
    let id = conn.display().id();
    let mut bound = BOUND
        .lock()
        .map_err(|_| std::io::Error::other("globals poisoned"))?;
    if let Some((_, _, g)) = bound.iter().find(|(d, ..)| *d == id) {
        return Ok(g.clone());
    }
    let mut queue = conn.new_event_queue();
    let qh = queue.handle();
    let mut events = Events::default();
    conn.display().get_registry(&qh, ());
    // Two: the globals, then what the ones bound say about themselves (blur capability).
    for _ in 0..2 {
        queue
            .roundtrip(&mut events)
            .map_err(|e| std::io::Error::other(e.to_string()))?;
    }
    let g = Globals {
        shm: events.shm,
        compositor: events.compositor,
        effects: events.effects,
        can_blur: events.can_blur,
        alpha: events.alpha,
        cm: events.cm,
        cm_can: events.cm_can,
        presentation: events.presentation,
        clock: events.clock,
    };
    if g.cm.is_some() {
        log::info!("colour management: the compositor takes {:?}", g.cm_can);
    }
    bound.push((id, queue, g.clone()));
    Ok(g)
}

impl Target {
    /// Takes over `surface` (already configured to `width` × `height` buffer pixels): from now
    /// on only this target attaches and commits it.
    pub fn new(
        conn: &Connection,
        surface: WlSurface,
        width: u32,
        height: u32,
    ) -> std::io::Result<Target> {
        let queue = conn.new_event_queue();
        let qh = queue.handle();
        // The connection's globals, bound once and shared by every target (`globals`).
        let g = globals(conn)?;
        // The GPU's root starts being made with the first surface (on a thread of its own).
        crate::gpu::start(conn);
        let events = Events {
            shm: g.shm.clone(),
            compositor: g.compositor.clone(),
            effects: g.effects.clone(),
            can_blur: g.can_blur,
            alpha: g.alpha.clone(),
            frame_done: false,
            presentation: g.presentation.clone(),
            clock: g.clock,
            presented: None,
            cm: g.cm.clone(),
            cm_can: g.cm_can,
            described: None,
            info: DescriptionInfo::default(),
            preferred_changed: false,
        };
        let Some(shm) = events.shm.clone() else {
            return Err(std::io::Error::other("no wl_shm"));
        };
        let buffers = (0..BUFFERS)
            .map(|_| Buffer::new(&shm, width, height, &qh))
            .collect::<std::io::Result<Vec<_>>>()?;
        Ok(Target {
            conn: conn.clone(),
            queue,
            events,
            qh,
            surface,
            width,
            height,
            buffers,
            history: Vec::with_capacity(BUFFERS),
            unshown: Vec::new(),
            waiting: false,
            pacer: crate::pace::Pacer::new(),
            starved: false,
            owns_blur: false,
            blur: None,
            alpha: None,
            blurred: None,
            gl: None,
            cpu_only: false,
            feedback: None,
            colour: None,
            stop: None,
            lease: None,
        })
    }

    /// Holds `lease` for as long as this target lives: whoever destroys the surface waits for
    /// it (the shell's runtime destroys a closed surface only once its renderer let go).
    #[must_use]
    pub fn leased(mut self, lease: impl Send + 'static) -> Target {
        self.lease = Some(Box::new(lease));
        self
    }

    /// This target blurs behind the frame's blurred layers itself: the surface's one blur
    /// object is its (a surface may have only one; a second is a protocol error that ends the
    /// connection). Nothing else in kestrel makes one.
    #[must_use]
    pub fn with_blur(mut self) -> Target {
        self.owns_blur = true;
        self
    }

    /// The clock and the sink for [`crate::spawn`], sharing this target.
    pub fn split(mut self) -> (TargetClock, TargetSink) {
        self.stop = Stop::new().map(Arc::new);
        let stop = self.stop.clone();
        let shared = Arc::new(std::sync::Mutex::new(self));
        (TargetClock(shared.clone(), stop), TargetSink(shared))
    }

    /// Told to stop (`Stop::raise`).
    fn stopped(&self) -> bool {
        self.stop
            .as_ref()
            .is_some_and(|s| s.raised.load(Ordering::Acquire))
    }

    /// Reads and handles this queue's events, waiting up to `wait` for some to arrive.
    fn dispatch(&mut self, wait: Duration) {
        let _ = self.conn.flush();
        if let Some(guard) = self.queue.prepare_read() {
            // The shell's other threads read this connection too, and route what they read to
            // each object's queue: an event for this queue read by them before this read was
            // prepared (the frame callback, while this thread was parked) is already waiting
            // here, and the socket will never wake the poll for it. Handled first: polling
            // past it held a bar's next frame for the whole `FRAME_WAIT` (a workspace click
            // showed a second late, 2026-11-22). Once prepared, no other thread can read
            // until this one does, so nothing slips in after this check.
            if self.queue.dispatch_pending(&mut self.events).unwrap_or(0) > 0 {
                drop(guard);
                return;
            }
            if self.stopped() {
                drop(guard);
                return;
            }
            let fd = guard.connection_fd();
            let timeout = rustix::event::Timespec {
                tv_sec: wait.as_secs() as i64,
                tv_nsec: i64::from(wait.subsec_nanos()),
            };
            // The socket, and the stop: a thread told to quit is not held here until the
            // compositor answers (a closed surface's frame callback never comes; the UI thread
            // joining it waited for up to `FRAME_WAIT`).
            let read = match &self.stop {
                Some(stop) => {
                    let mut fds = [
                        rustix::event::PollFd::new(&fd, rustix::event::PollFlags::IN),
                        rustix::event::PollFd::new(&stop.fd, rustix::event::PollFlags::IN),
                    ];
                    rustix::event::poll(&mut fds, Some(&timeout)).is_ok()
                        && !fds[0].revents().is_empty()
                }
                None => {
                    let mut fds = [rustix::event::PollFd::new(
                        &fd,
                        rustix::event::PollFlags::IN,
                    )];
                    rustix::event::poll(&mut fds, Some(&timeout)).is_ok_and(|n| n > 0)
                }
            };
            if read {
                let _ = guard.read();
            }
        }
        let _ = self.queue.dispatch_pending(&mut self.events);
    }

    /// Waits for the compositor's go-ahead (the last frame's callback, a free buffer) and
    /// returns when the frame drawn now will be shown (`pace::Pacer`).
    fn next_frame(&mut self) -> Instant {
        let mut callback = false;
        if self.waiting {
            let until = Instant::now() + FRAME_WAIT;
            while !self.events.frame_done && !self.stopped() {
                let now = Instant::now();
                if now >= until {
                    break;
                }
                self.dispatch(until - now);
            }
            callback = self.events.frame_done;
            self.events.frame_done = false;
            self.waiting = false;
        }
        if self.starved {
            // A frame was skipped for want of a buffer: wait for one to come back rather than
            // spin drawing frames that cannot be shown.
            let until = Instant::now() + FRAME_WAIT;
            while !self
                .buffers
                .iter()
                .any(|b| b.released.load(Ordering::Acquire))
                && !self.stopped()
            {
                let now = Instant::now();
                if now >= until {
                    break;
                }
                self.dispatch(until - now);
            }
            self.starved = false;
        }
        self.pacer.frame(Instant::now(), callback)
    }

    /// A frame that showed nothing (`FrameClock::idle`): waits until the time it would have
    /// been shown (the pacer's prediction, about a refresh away), still reading this queue and
    /// heeding a stop.
    fn idle(&mut self) {
        let until = self
            .pacer
            .last()
            .unwrap_or_else(|| Instant::now() + self.pacer.refresh());
        while !self.stopped() {
            let now = Instant::now();
            if now >= until {
                break;
            }
            self.dispatch(until - now);
        }
    }

    /// Whether the CPU draws the next frame: until the GPU can (then never again, unless it
    /// fails).
    fn pixels(&mut self) -> bool {
        if self.gl.is_some() {
            if crate::gpu::enabled() {
                return false;
            }
            // Turned off: the CPU draws from this frame on.
            self.gl = None;
            self.cpu_again();
            return true;
        }
        if self.cpu_only || !crate::gpu::enabled() {
            return true;
        }
        match crate::gpu::GlSurface::make(&self.surface, self.width, self.height) {
            crate::gpu::Made::Done(gl) => {
                self.gl = Some(gl);
                // EGL brings its own buffers.
                self.buffers.clear();
                self.history.clear();
                self.starved = false;
                false
            }
            crate::gpu::Made::NotYet => true,
            crate::gpu::Made::Never => {
                self.cpu_only = true;
                true
            }
        }
    }

    /// Shows a frame drawn on the GPU (the swap commits, with the frame callback and the blur
    /// region asked for here). False if the GPU failed: the CPU draws from the next frame on.
    fn present_gl(&mut self, frame: &Frame<'_>) -> bool {
        self.blur_region(crate::blur::region(frame.draw_list));
        self.surface.frame(&self.qh, ());
        let Some(gl) = self.gl.as_mut() else {
            return false;
        };
        match gl.present(frame) {
            Ok(()) => {
                self.waiting = true;
                let _ = self.conn.flush();
                true
            }
            // The GPU was reset: the CPU draws until a new root is ready (`pixels` asks for
            // one at every frame meanwhile), then the surface moves back as it did at start.
            Err(crate::gpu::Failed::Reset) => {
                self.gl = None;
                self.cpu_again();
                false
            }
            Err(crate::gpu::Failed::Other(e)) => {
                log::warn!("gpu: this surface goes back to the CPU: {e}");
                self.gl = None;
                self.cpu_only = true;
                self.cpu_again();
                false
            }
        }
    }

    /// Shared-memory buffers again, for the CPU's frames after the GPU's.
    fn cpu_again(&mut self) {
        if let Some(shm) = self.events.shm.clone() {
            self.buffers = (0..BUFFERS)
                .filter_map(|_| Buffer::new(&shm, self.width, self.height, &self.qh).ok())
                .collect();
        }
        self.history.clear();
        self.starved = false;
    }

    fn present(&mut self, frame: Frame<'_>) -> bool {
        // Releases that arrived since the last frame.
        self.dispatch(Duration::ZERO);
        if self.gl.is_some() {
            return self.present_gl(&frame);
        }
        // This frame's damage, with that of frames drawn but never shown.
        let mut damage = std::mem::take(&mut self.unshown);
        damage.extend_from_slice(frame.damage);
        let Some(i) = self
            .buffers
            .iter()
            .position(|b| b.released.load(Ordering::Acquire))
        else {
            // All three still with the compositor: skip this frame; its damage waits for the
            // next frame shown (`unshown`). The thread owes it: the next frame waits for a
            // release (`next_frame`) and presents even without new damage.
            self.unshown = damage;
            self.starved = true;
            return false;
        };
        self.history.insert(0, damage.clone());
        self.history.truncate(BUFFERS);
        let (w, h) = (self.width, self.height);
        let buf = &mut self.buffers[i];
        let src = frame.pixmap().data();
        let whole = Px {
            x0: 0,
            y0: 0,
            x1: w as i32,
            y1: h as i32,
        };
        let copy: Vec<Px> = if buf.age == 0 || buf.age as usize > self.history.len() {
            vec![whole]
        } else {
            self.history[..buf.age as usize].concat()
        };
        for r in &copy {
            copy_rect(src, &mut buf.map, w, h, *r);
        }
        buf.released.store(false, Ordering::Release);
        for b in &mut self.buffers {
            if b.age > 0 {
                b.age += 1;
            }
        }
        self.buffers[i].age = 1;
        // The blur where this frame's blurred shapes are, committed with this picture.
        self.blur_region(crate::blur::region(frame.draw_list));
        let surface = &self.surface;
        surface.attach(Some(&self.buffers[i].buffer), 0, 0);
        for d in &damage {
            surface.damage_buffer(d.x0, d.y0, d.x1 - d.x0, d.y1 - d.y0);
        }
        surface.frame(&self.qh, ());
        surface.commit();
        self.waiting = true;
        let _ = self.conn.flush();
        true
    }
}

impl Target {
    /// Reads this queue's events, waiting up to `wait` (none: for as long as it takes) for
    /// some to arrive or for `also` to become readable (the live wallpaper's inbox). Returns
    /// whether `also` is readable. For a thread that owns its target outright (`crate::live`).
    pub(crate) fn wait_with(
        &mut self,
        wait: Option<Duration>,
        also: std::os::fd::BorrowedFd<'_>,
    ) -> bool {
        let _ = self.conn.flush();
        let mut ready = false;
        if let Some(guard) = self.queue.prepare_read() {
            // Already read by another thread for this queue: handled first (see `dispatch`).
            if self.queue.dispatch_pending(&mut self.events).unwrap_or(0) > 0 {
                drop(guard);
                return false;
            }
            let fd = guard.connection_fd();
            let timeout = wait.map(|w| rustix::event::Timespec {
                tv_sec: w.as_secs() as i64,
                tv_nsec: i64::from(w.subsec_nanos()),
            });
            let mut fds = [
                rustix::event::PollFd::new(&fd, rustix::event::PollFlags::IN),
                rustix::event::PollFd::new(&also, rustix::event::PollFlags::IN),
            ];
            let polled = rustix::event::poll(&mut fds, timeout.as_ref()).is_ok();
            let read = polled && !fds[0].revents().is_empty();
            ready = polled && !fds[1].revents().is_empty();
            if read {
                let _ = guard.read();
            }
        }
        let _ = self.queue.dispatch_pending(&mut self.events);
        ready
    }

    /// Starts making the GPU's root for this connection, whatever the GPU setting (a live
    /// wallpaper draws on the GPU or not at all).
    pub(crate) fn start_gpu(&self) {
        crate::gpu::start_always(&self.conn);
    }

    /// Whether the frame callback asked for has come (and forgets it).
    pub(crate) fn take_frame_done(&mut self) -> bool {
        std::mem::take(&mut self.events.frame_done)
    }

    /// Asks for a frame callback with the next commit, and when the compositor has
    /// presentation feedback, when that commit is shown (`presented`).
    pub(crate) fn ask_frame(&self) {
        self.surface.frame(&self.qh, ());
        if let Some(p) = &self.events.presentation {
            p.feedback(&self.surface, &self.qh, ());
        }
    }

    /// When the last frame asked about (`ask_frame`) was shown, if the compositor said.
    pub(crate) fn presented(&self) -> Option<Presented> {
        self.events.presented
    }

    pub(crate) fn surface(&self) -> &WlSurface {
        &self.surface
    }

    pub(crate) fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// What the compositor says this surface's screen shows best (its preferred image
    /// description), asked once and again after it changes (`screen_changed`); none: it has
    /// no colour management. Blocks for a few round trips (the live thread, at a GPU start).
    pub(crate) fn screen(&mut self) -> Option<Screen> {
        let cm = self.events.cm.clone()?;
        if self.feedback.is_none() {
            self.feedback = Some(cm.get_surface_feedback(&self.surface, &self.qh, ()));
        }
        let feedback = self.feedback.clone()?;
        self.events.described = None;
        let desc = feedback.get_preferred(&self.qh, ());
        let mut tries = 0;
        while self.events.described.is_none() && tries < 4 {
            let _ = self.queue.roundtrip(&mut self.events);
            tries += 1;
        }
        let mut screen = None;
        if self.events.described == Some(true) {
            self.events.info = DescriptionInfo::default();
            let _info = desc.get_information(&self.qh, ());
            let mut tries = 0;
            while !self.events.info.done && tries < 4 {
                let _ = self.queue.roundtrip(&mut self.events);
                tries += 1;
            }
            let i = self.events.info;
            use wp_color_manager_v1::TransferFunction as Tf;
            screen = Some(Screen {
                hdr: matches!(i.tf, Some(Tf::St2084Pq)),
                peak: i.target_max.max(i.max_lum),
                white: i.reference_lum,
            });
            log::info!("colour management: the screen prefers {i:?}");
        }
        desc.destroy();
        self.events.preferred_changed = false;
        screen
    }

    /// Whether the compositor said the surface's screen changed what it prefers since
    /// `screen` was asked (and forgets it).
    pub(crate) fn screen_changed(&mut self) -> bool {
        std::mem::take(&mut self.events.preferred_changed)
    }

    /// Describes what is drawn as the HDR clip it is (PQ with `meta`'s HDR10 metadata, or
    /// HLG; BT.2020 primaries), so the compositor shows it as it is on an HDR screen; false:
    /// it cannot be (the compositor does not take that transfer). The next commit applies it.
    pub(crate) fn describe_hdr(&mut self, meta: &Hdr10) -> bool {
        use wp_color_manager_v1::{Primaries, RenderIntent, TransferFunction};
        let c = self.events.cm_can;
        let Some(cm) = self.events.cm.clone() else {
            return false;
        };
        let tf_ok = if meta.hlg { c.hlg } else { c.pq };
        if !(c.parametric && tf_ok && c.bt2020 && c.perceptual) {
            return false;
        }
        let params = cm.create_parametric_creator(&self.qh, ());
        params.set_tf_named(if meta.hlg {
            TransferFunction::Hlg
        } else {
            TransferFunction::St2084Pq
        });
        params.set_primaries_named(Primaries::Bt2020);
        if c.mastering {
            if let Some(p) = meta.primaries {
                let v = |x: f32| (x * 1_000_000.0).round() as i32;
                params.set_mastering_display_primaries(
                    v(p[0][0]),
                    v(p[0][1]),
                    v(p[1][0]),
                    v(p[1][1]),
                    v(p[2][0]),
                    v(p[2][1]),
                    v(p[3][0]),
                    v(p[3][1]),
                );
            }
            if let Some((min, max)) = meta.mastering {
                params.set_mastering_luminance((min * 10_000.0) as u32, max as u32);
            }
        }
        if let Some(c) = meta.max_cll {
            params.set_max_cll(u32::from(c));
        }
        if let Some(f) = meta.max_fall {
            params.set_max_fall(u32::from(f));
        }
        self.events.described = None;
        let desc = params.create(&self.qh, ());
        let mut tries = 0;
        while self.events.described.is_none() && tries < 4 {
            let _ = self.queue.roundtrip(&mut self.events);
            tries += 1;
        }
        if self.events.described != Some(true) {
            desc.destroy();
            return false;
        }
        let qh = self.qh.clone();
        let surface = self
            .colour
            .get_or_insert_with(|| cm.get_surface(&self.surface, &qh, ()));
        surface.set_image_description(&desc, RenderIntent::Perceptual);
        desc.destroy();
        true
    }

    /// What is drawn is the default (sRGB) again.
    pub(crate) fn describe_sdr(&mut self) {
        if let Some(c) = self.colour.take() {
            c.destroy();
        }
    }

    /// Lets go of the shared-memory buffers (EGL brings its own).
    pub(crate) fn drop_buffers(&mut self) {
        self.buffers.clear();
        self.history.clear();
        self.starved = false;
    }

    /// Shared-memory buffers again, if they were let go (a still picture to show).
    pub(crate) fn ensure_buffers(&mut self) {
        if self.buffers.is_empty() {
            self.cpu_again();
        }
    }
}

impl Target {
    /// Sends `region` as the surface's blur region if it changed; the next commit applies it.
    fn blur_region(&mut self, region: Vec<Px>) {
        if !self.owns_blur || self.blurred.as_ref() == Some(&region) {
            return;
        }
        let (Some(effects), Some(compositor)) = (&self.events.effects, &self.events.compositor)
        else {
            return;
        };
        if !self.events.can_blur {
            return;
        }
        let blur = self
            .blur
            .get_or_insert_with(|| effects.get_background_effect(&self.surface, &self.qh, ()));
        let r = compositor.create_region(&self.qh, ());
        for p in &region {
            r.add(p.x0, p.y0, p.width(), p.height());
        }
        blur.set_blur_region(Some(&r));
        r.destroy();
        self.blurred = Some(region);
    }
}

/// Copies `r` of a premultiplied RGBA pixmap into a premultiplied ARGB8888 buffer (little
/// endian: B, G, R, A in memory).
fn copy_rect(src: &[u8], dst: &mut [u8], w: u32, h: u32, r: Px) {
    let (x0, x1) = (r.x0.max(0) as usize, (r.x1.max(0) as usize).min(w as usize));
    let (y0, y1) = (r.y0.max(0) as usize, (r.y1.max(0) as usize).min(h as usize));
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let stride = w as usize * 4;
    for y in y0..y1 {
        let row = y * stride;
        let s = &src[row + x0 * 4..row + x1 * 4];
        let d = &mut dst[row + x0 * 4..row + x1 * 4];
        for (s, d) in s.as_chunks::<4>().0.iter().zip(d.as_chunks_mut::<4>().0) {
            *d = [s[2], s[1], s[0], s[3]];
        }
    }
}

/// The frame clock half of a [`Target`].
pub struct TargetClock(Arc<std::sync::Mutex<Target>>, Option<Arc<Stop>>);

/// A render thread's stop, seen by its waits without the target's lock (a thread waiting for
/// the compositor holds it): a flag, and an eventfd that wakes a poll under way.
pub struct Stop {
    fd: rustix::fd::OwnedFd,
    raised: AtomicBool,
}

impl Stop {
    fn new() -> Option<Stop> {
        rustix::event::eventfd(
            0,
            rustix::event::EventfdFlags::CLOEXEC | rustix::event::EventfdFlags::NONBLOCK,
        )
        .inspect_err(|e| log::warn!("render thread: no stop eventfd: {e}"))
        .ok()
        .map(|fd| Stop {
            fd,
            raised: AtomicBool::new(false),
        })
    }

    fn raise(&self) {
        self.raised.store(true, Ordering::Release);
        let _ = rustix::io::write(&self.fd, &1u64.to_ne_bytes());
    }
}
/// The sink half of a [`Target`].
pub struct TargetSink(Arc<std::sync::Mutex<Target>>);

fn lock(t: &std::sync::Mutex<Target>) -> std::sync::MutexGuard<'_, Target> {
    t.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl FrameClock for TargetClock {
    fn next_frame(&mut self) -> Instant {
        lock(&self.0).next_frame()
    }

    fn interrupter(&self) -> Option<Box<dyn Fn() + Send + Sync>> {
        let stop = self.1.clone()?;
        Some(Box::new(move || stop.raise()))
    }

    fn idle(&mut self) {
        lock(&self.0).idle();
    }
}

impl Target {
    /// Shows `picture` (premultiplied, the target's size) as the surface's whole content, at
    /// once and on this thread: a surface that only ever shows a still picture (the wallpaper, the
    /// screen frame) needs no render thread. None shows nothing: a buffer never written is
    /// transparent (its pages are not even made until touched), for a surface that only takes
    /// input or only reserves space. False when no buffer is free.
    pub fn show(&mut self, picture: Option<&tiny_skia::Pixmap>) -> bool {
        self.dispatch(Duration::ZERO);
        let Some(i) = self
            .buffers
            .iter()
            .position(|b| b.released.load(Ordering::Acquire))
        else {
            return false;
        };
        let (w, h) = (self.width, self.height);
        let buf = &mut self.buffers[i];
        if let Some(p) = picture.filter(|p| p.width() == w && p.height() == h) {
            copy_rect(
                p.data(),
                &mut buf.map,
                w,
                h,
                Px {
                    x0: 0,
                    y0: 0,
                    x1: w as i32,
                    y1: h as i32,
                },
            );
        }
        buf.released.store(false, Ordering::Release);
        self.history.clear();
        for b in &mut self.buffers {
            b.age = 0;
        }
        self.surface.attach(Some(&self.buffers[i].buffer), 0, 0);
        self.surface.damage_buffer(0, 0, w as i32, h as i32);
        self.surface.commit();
        let _ = self.conn.flush();
        true
    }

    /// Draws the whole surface at `opacity` (0 to 1), blended by the compositor on its GPU
    /// (`wp-alpha-modifier-v1`): nothing is redrawn here, so a still picture can fade in or
    /// out for the cost of a commit a frame. Committed now (`commit`), or with the next
    /// picture shown. At 1 the opacity object goes (opaque is the surface's own state). False
    /// when the compositor cannot.
    pub fn set_alpha(&mut self, opacity: f32, commit: bool) -> bool {
        let Some(manager) = self.events.alpha.as_ref() else {
            return false;
        };
        if opacity >= 1.0 {
            if let Some(a) = self.alpha.take() {
                // Its removal takes effect with the next commit: the surface opaque again.
                a.destroy();
            }
        } else {
            let a = self
                .alpha
                .get_or_insert_with(|| manager.get_surface(&self.surface, &self.qh, ()));
            a.set_multiplier((opacity.clamp(0.0, 1.0) as f64 * f64::from(u32::MAX)) as u32);
        }
        if commit {
            self.surface.commit();
            let _ = self.conn.flush();
        }
        true
    }

    /// Buffers of the new size: the old ones go (the compositor may still read the one shown;
    /// it keeps its own reference until it releases it).
    pub fn resize(&mut self, width: u32, height: u32) {
        if let Some(gl) = self.gl.as_mut() {
            gl.resize(width, height);
            self.width = width;
            self.height = height;
            return;
        }
        let Some(shm) = self.events.shm.clone() else {
            return;
        };
        let Ok(buffers) = (0..BUFFERS)
            .map(|_| Buffer::new(&shm, width, height, &self.qh))
            .collect::<std::io::Result<Vec<_>>>()
        else {
            return;
        };
        for b in &self.buffers {
            b.buffer.destroy();
        }
        self.buffers = buffers;
        self.width = width;
        self.height = height;
        self.history.clear();
        self.starved = false;
    }
}

impl Sink for TargetSink {
    fn present(&mut self, frame: Frame<'_>) -> bool {
        lock(&self.0).present(frame)
    }

    fn pixels(&mut self) -> bool {
        lock(&self.0).pixels()
    }

    fn resize(&mut self, width: u32, height: u32) {
        lock(&self.0).resize(width, height);
    }

    fn commit(&mut self) {
        let t = lock(&self.0);
        t.surface.commit();
        let _ = t.conn.flush();
    }

    fn touch(&mut self) {
        let t = lock(&self.0);
        t.surface.damage_buffer(0, 0, 1, 1);
        t.surface.commit();
        let _ = t.conn.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::copy_rect;
    use crate::geom::Px;

    #[test]
    fn copies_only_the_rectangle_and_swaps_red_and_blue() {
        let (w, h) = (4u32, 3u32);
        let src: Vec<u8> = (0..w * h).flat_map(|i| [i as u8, 100, 200, 255]).collect();
        let mut dst = vec![0u8; (w * h * 4) as usize];
        copy_rect(
            &src,
            &mut dst,
            w,
            h,
            Px {
                x0: 1,
                y0: 1,
                x1: 3,
                y1: 2,
            },
        );
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                let inside = (1..3).contains(&x) && y == 1;
                if inside {
                    assert_eq!(&dst[i..i + 4], &[200, 100, (y * w + x) as u8, 255]);
                } else {
                    assert_eq!(&dst[i..i + 4], &[0, 0, 0, 0]);
                }
            }
        }
    }

    #[test]
    fn a_rectangle_past_the_edges_is_clamped() {
        let (w, h) = (2u32, 2u32);
        let src = vec![9u8; 16];
        let mut dst = vec![0u8; 16];
        copy_rect(
            &src,
            &mut dst,
            w,
            h,
            Px {
                x0: -5,
                y0: -5,
                x1: 50,
                y1: 50,
            },
        );
        assert!(dst.iter().all(|&b| b == 9));
    }
}
