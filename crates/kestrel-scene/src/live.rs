//! A live wallpaper's surface: a thread of its own that owns the surface ([`Target`]) and draws
//! a video (kestrel-video's DMA-BUF pictures, imported into EGL without a copy), an animated
//! GIF (its frames uploaded into one texture in turn) or a Shadertoy shader over all of it on
//! the GPU, and shows the still picture (the clip's own first picture from the shell's cache,
//! or the last wallpaper shown standing in for it) whenever there is nothing live to show:
//! before the first picture, while the GPU is not ready, after a failure.
//!
//! Pacing (docs/LIVE-WALLPAPER.md): a frame is drawn only when the picture changed, and the next
//! one is not drawn before the compositor's frame callback for the last; with nothing new due
//! the thread sleeps until the next picture is (`Player::next_due`), or until the decoder says
//! one is ready (`Player::watch`). There is no "draw anyway" timeout: a wallpaper the compositor
//! does not show (covered, locked, the output off) gets no callback and draws nothing, and the
//! clip's clock stops with it. A shader is capped at its frame rate (30 by default).
//!
//! The thread is told what to show through an inbox and an eventfd; it never waits for the UI
//! thread.

use std::collections::HashMap;
use std::os::fd::{AsFd, OwnedFd};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use glow::HasContext;
use kestrel_video::{Frame as Picture, Player, Status};
use tiny_skia::Pixmap;

use crate::gpu::colour;
use crate::gpu::dmabuf::{self, Dmabuf, Matrix};
use crate::gpu::shadertoy::{Inputs, Shadertoy};
use crate::gpu::{LiveGl, LiveMade};
use crate::wayland::Target;
use kestrel_video::colour::Colour;

/// The size of the picture read back for the still and the colours (the shell's wallpaper
/// cache keeps its pictures at this size).
pub const POSTER: (u32, u32) = (1920, 1080);

/// The longest gap between two frames that still counts as playing (a shader's `iTime`, as
/// the video clock's `STALL`): longer, and the thread was not asked to draw (hidden, paused).
const STALL: Duration = Duration::from_millis(250);

/// A shader's frame rate when none is set.
const SHADER_FPS: u32 = 30;

/// Imports kept at most (a decoder's pool is 10-21 buffers; a new pool after a size change
/// or a new clip would otherwise add to the old one's).
const IMAGES: usize = 48;

/// What the surface shows.
#[derive(Clone)]
pub enum Show {
    /// The still picture only.
    Still,
    /// A clip, shared with the other outputs that show it.
    Video(Arc<Player>),
    /// A Shadertoy image shader's source.
    Shader(Arc<str>),
    /// What was to show cannot play (the host said why): the still, or black with none.
    Failed,
}

impl Show {
    /// Whether two are the same thing to show (the same clip, the same source).
    pub fn same(&self, o: &Show) -> bool {
        match (self, o) {
            (Show::Still, Show::Still) => true,
            (Show::Video(a), Show::Video(b)) => Arc::ptr_eq(a, b),
            (Show::Shader(a), Show::Shader(b)) => a == b,
            (Show::Failed, Show::Failed) => true,
            _ => false,
        }
    }
}

/// What the thread tells its host.
#[derive(Debug)]
pub enum Event {
    /// The first live picture of what is shown now (a clip's or a shader's) is on the surface;
    /// said again after each change of what to show.
    Live,
    /// A live picture was committed (every one, on this thread: whoever needs the compositor
    /// to see it through another surface's commit does that here).
    Drawn,
    /// The first live picture read back at [`POSTER`] size (straight RGBA, top row first), as
    /// asked (`Live::want_poster`): the shell keeps it as the still and takes its colours.
    Poster {
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    },
    /// What was asked cannot be shown, and why; the still stays (or the last good picture).
    Failed(String),
}

#[derive(Default)]
struct Inbox {
    show: Option<Show>,
    poster: Option<Option<Arc<Pixmap>>>,
    resize: Option<(u32, u32)>,
    paused: bool,
    fps: u32,
    accent: [f32; 3],
    want_poster: bool,
    quit: bool,
}

struct Shared {
    inbox: Mutex<Inbox>,
    /// Written to wake the thread (an eventfd): commands, and the decoder's news.
    wake: OwnedFd,
    ended: AtomicBool,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inbox> {
        self.inbox.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn poke(&self) {
        let _ = rustix::io::write(&self.wake, &1u64.to_ne_bytes());
    }
}

/// The host's handle on a live surface's thread. Dropped, the thread ends and is joined (its
/// surface may be taken over next).
pub struct Live {
    shared: Arc<Shared>,
    join: Option<crate::starter::Started>,
}

/// Marks a live surface's thread ended when dropped.
struct Ended(Arc<Shared>);

impl Drop for Ended {
    fn drop(&mut self) {
        self.0.ended.store(true, Ordering::Release);
    }
}

/// How a live surface starts.
pub struct Start {
    pub show: Show,
    /// The still picture (premultiplied, the surface's size or any: drawn as it is).
    pub poster: Option<Arc<Pixmap>>,
    /// Pictures per second at most (0: the clip's own; shaders 30).
    pub fps: u32,
    pub paused: bool,
    /// The theme's accent, 0..1 RGB (a shader's `kAccent`).
    pub accent: [f32; 3],
    /// Read back the first live picture (`Event::Poster`).
    pub want_poster: bool,
}

impl Live {
    /// Takes `target` over on a thread of its own.
    pub fn spawn(
        target: Target,
        start: Start,
        events: impl Fn(Event) + Send + 'static,
    ) -> std::io::Result<Live> {
        let wake = rustix::event::eventfd(
            0,
            rustix::event::EventfdFlags::CLOEXEC | rustix::event::EventfdFlags::NONBLOCK,
        )?;
        let shared = Arc::new(Shared {
            inbox: Mutex::new(Inbox {
                show: Some(start.show),
                poster: Some(start.poster),
                paused: start.paused,
                fps: start.fps,
                accent: start.accent,
                want_poster: start.want_poster,
                ..Default::default()
            }),
            wake,
            ended: AtomicBool::new(false),
        });
        let s = shared.clone();
        // Ended however the thread goes, never created included (its work dropped by the
        // starter): the host sees it.
        let ended = Ended(shared.clone());
        // Created by the starter, not here: creating a thread on the UI thread waited for any
        // library being loaded meanwhile (`crate::starter`).
        let join = crate::starter::start("kestrel-live", move || {
            let _ended = ended;
            // Raised as the render threads are (the shell's rtkit request, a short slice):
            // a frame callback answered late is a late picture.
            crate::thread::thread_started();
            let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                Run::new(target, &s, Box::new(events)).run();
            }));
            if ran.is_err() {
                log::error!("live wallpaper: its thread ended by a panic");
            }
        });
        Ok(Live {
            shared,
            join: Some(join),
        })
    }

    fn send(&self, f: impl FnOnce(&mut Inbox)) {
        f(&mut self.shared.lock());
        self.shared.poke();
    }

    pub fn set_show(&self, show: Show) {
        self.send(|i| i.show = Some(show));
    }

    pub fn set_poster(&self, poster: Option<Arc<Pixmap>>) {
        self.send(|i| i.poster = Some(poster));
    }

    pub fn resize(&self, w: u32, h: u32) {
        self.send(|i| i.resize = Some((w, h)));
    }

    /// Held (the last picture stays) or playing; the clip's own clock is the host's to hold.
    pub fn set_paused(&self, paused: bool) {
        self.send(|i| i.paused = paused);
    }

    pub fn set_fps(&self, fps: u32) {
        self.send(|i| i.fps = fps);
    }

    pub fn set_accent(&self, accent: [f32; 3]) {
        self.send(|i| i.accent = accent);
    }

    /// Reads the next live picture back (`Event::Poster`).
    pub fn want_poster(&self) {
        self.send(|i| i.want_poster = true);
    }

    /// Whether its thread still runs.
    pub fn alive(&self) -> bool {
        !self.shared.ended.load(Ordering::Acquire)
    }
}

impl Live {
    /// Ends the thread without waiting for it here: it lets go of its surface and GPU context
    /// on its own (for a surface that is going: its lease keeps it until then). One whose
    /// surface is taken over next must be dropped instead, which waits.
    pub fn release(mut self) {
        self.send(|i| i.quit = true);
        if let Some(j) = self.join.take() {
            j.join_then(|| {});
        }
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.send(|i| i.quit = true);
        if let Some(j) = self.join.take() {
            j.join();
        }
    }
}

/// What draws a clip on the GPU: the programs (made with the first picture of their kind), the
/// imported decode buffers by buffer, a GIF's texture (its frames uploaded into it in turn),
/// the clip's colour grade, and the picture on screen (kept until the next one is swapped in:
/// its buffer is not decoded into while the GPU may still read it).
#[derive(Default)]
struct VideoGl {
    external: Option<dmabuf::Program>,
    plain: Option<dmabuf::Program>,
    colour: Option<colour::Program>,
    images: HashMap<u64, Imported>,
    rgba: Option<dmabuf::Rgba>,
    /// The grade worked out for a clip's colour and how its buffers are stored (once per
    /// clip).
    grade: Option<(Colour, colour::Store, colour::Grade)>,
    /// An HDR clip's light measured on each picture (`gpu::peak`), made with the first HDR
    /// clip tone mapped here; an error: this GPU cannot (the metadata's curve then).
    peak: Option<Result<crate::gpu::peak::Peak, String>>,
    /// The picture being drawn has a measured curve (`peak`).
    measured: bool,
    held: Option<Picture>,
    seq: u64,
}

/// A decode buffer as textures: one external texture (8-bit SDR BT.709/601: the driver
/// converts it), or its two planes (10-bit, HDR or wide gamut: `gpu::colour` converts them).
enum Imported {
    One(dmabuf::Image),
    /// The picture (luma, or packed) and the chroma of two planes.
    Planes(dmabuf::Image, Option<dmabuf::Image>),
}

impl Imported {
    fn destroy(self, egl: &dmabuf::Egl, d: khronos_egl::Display, gl: &glow::Context) {
        match self {
            Imported::One(i) => i.destroy(egl, d, gl),
            Imported::Planes(y, uv) => {
                y.destroy(egl, d, gl);
                if let Some(uv) = uv {
                    uv.destroy(egl, d, gl);
                }
            }
        }
    }

    /// The images alone, their context lost to a GPU reset (`dmabuf::Image::release`).
    fn release(self, egl: &dmabuf::Egl, d: khronos_egl::Display) {
        match self {
            Imported::One(i) => i.release(egl, d),
            Imported::Planes(y, uv) => {
                y.release(egl, d);
                if let Some(uv) = uv {
                    uv.release(egl, d);
                }
            }
        }
    }
}

/// What a picture is drawn for: a surface described as the HDR clip itself (`hdr`), of `size`
/// pixels.
#[derive(Clone, Copy)]
struct Out {
    hdr: bool,
    size: (u32, u32),
}

/// A picture ready to draw: its textures and how.
#[derive(Clone, Copy)]
enum Prepared {
    External(glow::Texture),
    Plain(glow::Texture),
    /// The picture (luma, or packed) and two planes' chroma, drawn with the clip's grade
    /// (`VideoGl::grade`).
    Planes(glow::Texture, Option<glow::Texture>),
}

impl VideoGl {
    /// `f` as textures of the context current here: a DMA-BUF imported once per buffer (cached
    /// by the buffer's inode), as one external texture or as its planes when its colour needs
    /// kestrel's conversion (`colour::needed`); a GIF frame uploaded into the one plain
    /// texture. The programs are made with the first picture that needs them.
    fn prepare(
        &mut self,
        egl: &dmabuf::Egl,
        d: khronos_egl::Display,
        gl: &glow::Context,
        f: &Picture,
        clip: &Colour,
        out: Out,
    ) -> Result<Prepared, String> {
        let Out {
            hdr: hdr_out,
            size: shown,
        } = out;
        let (w, h) = f.size();
        match f.picture() {
            kestrel_video::Picture::Dmabuf { fd, planes } => {
                let store = colour::Store::of(planes.format());
                let graded = colour::needed(clip, store);
                if graded && self.colour.is_none() {
                    self.colour = Some(colour::Program::new(gl)?);
                }
                if !graded && self.external.is_none() {
                    self.external = Some(dmabuf::Program::new(gl)?);
                }
                // The buffer's identity: its inode. Unknown, every picture would be taken for
                // the first one imported, one frame shown for good.
                let key = rustix::fs::fstat(fd)
                    .map_err(|e| format!("fstat of a decoded picture: {e}"))?
                    .st_ino;
                if !self.images.contains_key(&key) {
                    if self.images.len() >= IMAGES {
                        for (_, img) in self.images.drain() {
                            img.destroy(egl, d, gl);
                        }
                    }
                    let buf = Dmabuf {
                        fd,
                        fourcc: planes.fourcc,
                        modifier: planes.modifier,
                        size: (w, h),
                        planes: planes.planes,
                        matrix: match clip.matrix {
                            kestrel_video::colour::Matrix::Bt709 => Matrix::Rec709,
                            kestrel_video::colour::Matrix::Bt601 => Matrix::Rec601,
                            _ => Matrix::guess(h),
                        },
                        narrow: clip.full_range != Some(true),
                    };
                    let img = if graded {
                        let (y, uv) = dmabuf::import_planes(egl, d, gl, &buf)?;
                        Imported::Planes(y, uv)
                    } else {
                        Imported::One(dmabuf::import(egl, d, gl, &buf)?)
                    };
                    self.images.insert(key, img);
                }
                match self.images.get(&key) {
                    Some(Imported::One(i)) => {
                        self.measured = false;
                        Ok(Prepared::External(i.texture))
                    }
                    Some(Imported::Planes(y, uv)) => {
                        let uv_t = uv.as_ref().map(|u| u.texture);
                        let mut fresh = false;
                        match &self.grade {
                            Some((c, st, _)) if c == clip && *st == store => {}
                            _ => {
                                fresh = true;
                                let g = if hdr_out {
                                    colour::Grade::passthrough(clip, store)
                                } else {
                                    colour::Grade::of(clip, store)
                                };
                                log::info!(
                                    "live wallpaper: {}-bit {}, {}; drawn as {:?}, source \
                                     peak {:.0} cd/m²",
                                    store.bits,
                                    String::from_utf8_lossy(&planes.fourcc.to_le_bytes()),
                                    clip.describe(),
                                    g.mode,
                                    g.peak
                                );
                                self.grade = Some((*clip, store, g));
                            }
                        }
                        // HDR tone mapped for this screen: each picture's light measured
                        // first (as mpv does), the curve made from it on the GPU.
                        let grade = self.grade.as_ref().map(|(_, _, g)| g);
                        self.measured = false;
                        if let Some(g) = grade.filter(|g| {
                            !hdr_out && matches!(g.mode, colour::Mode::Pq | colour::Mode::Hlg)
                        }) {
                            let peak = self.peak.get_or_insert_with(|| {
                                // A missing capability, said at error level (info before:
                                // QA 2026-12-05); once per GL state, as it is kept.
                                crate::gpu::peak::Peak::new(gl).inspect_err(|e| {
                                    log::error!(
                                        "live wallpaper: the GPU can't measure HDR light \
                                         ({e}); the clip's metadata sets its tone curve"
                                    );
                                })
                            });
                            if let Ok(p) = peak {
                                if fresh {
                                    p.reset(gl);
                                }
                                let uv = uv.as_ref().map(|u| u.texture);
                                // Measured at the points it is shown at (a 4K clip on a
                                // 1080p screen: a quarter of its pixels, 3.5 ms of GPU a
                                // picture at full size on Iris Xe).
                                p.run(
                                    gl,
                                    y.texture,
                                    uv,
                                    measured_at((w, h), shown),
                                    g,
                                    clip.primaries,
                                );
                                self.measured = true;
                            }
                        }
                        Ok(Prepared::Planes(y.texture, uv_t))
                    }
                    None => Err("picture not imported".into()),
                }
            }
            kestrel_video::Picture::Rgba(px) => {
                if self.plain.is_none() {
                    self.plain = Some(dmabuf::Program::with(gl, dmabuf::Sampler::Plain)?);
                }
                let t = dmabuf::Rgba::upload(gl, self.rgba.take(), (w, h), px)?;
                let tex = t.texture;
                self.rgba = Some(t);
                Ok(Prepared::Plain(tex))
            }
        }
    }

    /// Draws `p`, its `src` part, over the bound framebuffer's viewport.
    fn draw(&self, gl: &glow::Context, p: &Prepared, src: [f32; 4]) {
        match p {
            Prepared::External(t) => {
                if let Some(pr) = &self.external {
                    pr.draw_texture(gl, *t, src);
                }
            }
            Prepared::Plain(t) => {
                if let Some(pr) = &self.plain {
                    pr.draw_texture(gl, *t, src);
                }
            }
            Prepared::Planes(y, uv) => {
                if let (Some(pr), Some((_, _, grade))) = (&self.colour, &self.grade) {
                    let measured = self
                        .peak
                        .as_ref()
                        .and_then(|p| p.as_ref().ok())
                        .filter(|_| self.measured)
                        .map(crate::gpu::peak::Peak::tone);
                    pr.draw(gl, *y, *uv, src, grade, measured);
                }
            }
        }
    }

    /// Frees every GL object (with their context current); `lost`: the context is gone, only
    /// forget them.
    fn destroy(
        mut self,
        egl: &dmabuf::Egl,
        d: khronos_egl::Display,
        gl: &glow::Context,
        lost: bool,
    ) {
        for (_, img) in self.images.drain() {
            if lost {
                img.release(egl, d);
            } else {
                img.destroy(egl, d, gl);
            }
        }
        if !lost {
            for p in [self.external.take(), self.plain.take()]
                .into_iter()
                .flatten()
            {
                p.destroy(gl);
            }
            if let Some(p) = self.colour.take() {
                p.destroy(gl);
            }
            if let Some(Ok(p)) = self.peak.take() {
                p.destroy(gl);
            }
            if let Some(t) = self.rgba.take() {
                t.destroy(gl);
            }
        }
        drop(self.held.take());
    }
}

/// A shader's clock: it moves only while frames are drawn back to back (as the video's).
#[derive(Default)]
struct ShaderClock {
    time: Duration,
    at: Option<Instant>,
    frame: i32,
}

struct Run<'a> {
    shared: &'a Shared,
    target: Target,
    events: Box<dyn Fn(Event) + Send>,
    show: Show,
    poster: Option<Arc<Pixmap>>,
    paused: bool,
    fps: u32,
    accent: [f32; 3],
    want_poster: bool,
    gl: Option<Box<LiveGl>>,
    /// Why the GPU cannot draw here (said once); retried when the GPU's root is made again.
    gl_never: Option<String>,
    video: Option<VideoGl>,
    /// The compiled shader and the source it was made from; the last source tried.
    shader: Option<(Arc<str>, Shadertoy)>,
    shader_tried: Option<Arc<str>>,
    clock: ShaderClock,
    /// The player being watched (its decoder pokes this thread), and the watch's number.
    watching: Option<(Arc<Player>, u64)>,
    /// The failure of the clip shown, said once.
    failed: bool,
    /// The still is on screen (shared memory); a live picture is (GPU).
    still_on: bool,
    live_on: bool,
    /// What to show changed and its first picture is not drawn yet: drawn even while paused
    /// and without waiting for the last frame's callback (a surface the compositor hides, as
    /// the desktop's under the lock screen, gets none), so the picture is ready when it shows.
    /// Until then the old picture stays (never the still in between).
    fresh: bool,
    /// `Event::Live` was said for what is shown now.
    told_live: bool,
    /// A frame callback is owed for the last swap.
    waiting: bool,
    /// The surface is described as the HDR clip it shows (PQ or HLG) and drawn as it is on 10
    /// bits (`hdr_wanted`).
    hdr_out: bool,
    last_draw: Option<Instant>,
    /// When the screen shows what is drawn (`Present`).
    present: Present,
}

/// Which refresh a video picture is for, so each picture is chosen for the refresh it is seen
/// on, as mpv chooses it (`video/out/vo.c`: the picture whose time is nearest that vsync, half
/// a vsync of lead), and committed at the same point of the refresh every time: a 24 or 30 fps
/// clip on a 60 Hz screen then steps on whole refreshes evenly (3-2-3-2, 2-2-2). The refresh
/// grid is the compositor's own (`wp_presentation` feedback: when the last frame was shown and
/// the period). A commit made at a random point of the refresh (woken by a timer when the next
/// picture fell due) reached the screen 10 or 20 ms later on Hyprland by where it fell, and a
/// third of a 30 fps clip's pictures showed for 1 or 3 refreshes; committed half a refresh
/// before the refresh it is for, every one lands the same way (Android's Choreographer and
/// mpv's display-synced timing also wake on the display's grid, not a free-running timer).
#[derive(Debug, Default)]
struct Present {
    /// When the last frame was committed, and whether its showing has been read.
    committed: Option<Instant>,
    measured: bool,
    /// A commit's delay to the screen, smoothed (none: not seen yet, a refresh is assumed).
    latency: Option<Duration>,
    /// When the last frame was shown (for the trace).
    last_shown: Option<Instant>,
}

/// A refresh assumed before the compositor has said one (60 Hz).
const ASSUMED_REFRESH: Duration = Duration::from_nanos(16_666_667);

impl Present {
    /// Reads the compositor's last presentation (`Target::presented`): the delay of the frame
    /// committed last, once.
    fn learn(&mut self, shown: Option<crate::wayland::Presented>) {
        let (Some(p), Some(c)) = (shown, self.committed) else {
            return;
        };
        if self.measured || p.at < c {
            return;
        }
        self.measured = true;
        if crate::thread::tracing() {
            log::info!(
                "{:.1} live presented {:.1} ms after its commit, {} after the last shown",
                crate::thread::trace_ms(),
                (p.at - c).as_secs_f64() * 1e3,
                self.last_shown.map_or("first".into(), |l| format!(
                    "{:.1} ms",
                    p.at.saturating_duration_since(l).as_secs_f64() * 1e3
                ))
            );
        }
        self.last_shown = Some(p.at);
        let d = (p.at - c).min(Duration::from_millis(100));
        if self.latency.is_none() {
            log::info!(
                "live wallpaper: a frame reaches the screen {:.1} ms after its commit",
                d.as_secs_f64() * 1e3
            );
        }
        self.latency = Some(match self.latency {
            // Smoothed: one late frame does not move the grid point it rounds to.
            Some(l) => l.mul_f64(0.75) + d.mul_f64(0.25),
            None => d,
        });
    }

    fn committed(&mut self, at: Instant) {
        self.committed = Some(at);
        self.measured = false;
    }

    /// The refresh a frame committed `now` is for, and the period: the first point of the
    /// compositor's grid (the last showing plus whole periods) at least half a refresh ahead;
    /// without feedback (or after a long rest), a refresh from now.
    fn when(&self, now: Instant, shown: Option<crate::wayland::Presented>) -> (Instant, Duration) {
        let refresh = shown.and_then(|p| p.refresh).unwrap_or(ASSUMED_REFRESH);
        match shown.filter(|p| now.saturating_duration_since(p.at) < Duration::from_secs(1)) {
            Some(p) => (grid_at_or_after(p.at, refresh, now + refresh / 2), refresh),
            None => (now + refresh, refresh),
        }
    }

    /// When to wake to commit the picture that falls due at `due` (the time `when` + half a
    /// refresh must reach): half a refresh before the refresh it is for, on the grid.
    fn wake_for(&self, due: Instant, shown: Option<crate::wayland::Presented>) -> Instant {
        let refresh = shown.and_then(|p| p.refresh).unwrap_or(ASSUMED_REFRESH);
        match shown.filter(|p| due.saturating_duration_since(p.at) < Duration::from_secs(2)) {
            Some(p) => grid_at_or_after(p.at, refresh, due - refresh / 2) - refresh / 2,
            None => due,
        }
    }
}

/// The points a `picture`-sized clip is measured at when it covers a `screen`-sized surface: its
/// pixels scaled as it is drawn (`dmabuf::cover`), never more than its own.
fn measured_at(picture: (u32, u32), screen: (u32, u32)) -> (u32, u32) {
    let (pw, ph) = (f64::from(picture.0.max(1)), f64::from(picture.1.max(1)));
    let s = (f64::from(screen.0) / pw)
        .max(f64::from(screen.1) / ph)
        .min(1.0);
    (
        ((pw * s).round() as u32).max(1),
        ((ph * s).round() as u32).max(1),
    )
}

/// The first point of the grid `at + k * period` (k >= 0) at or after `t` (a microsecond's
/// slack: a `t` made from a grid point, as `wake_for`'s, is on it despite rounding).
fn grid_at_or_after(at: Instant, period: Duration, t: Instant) -> Instant {
    if t <= at {
        return at;
    }
    let k = (((t - at).as_secs_f64() - 1e-6) / period.as_secs_f64())
        .ceil()
        .max(0.0);
    at + period.mul_f64(k)
}

/// The GL objects and the EGL window go before the surface's lease, however the thread ends
/// (a panic unwinding dropped `target` first, the surface destroyed under a live EGL window).
impl Drop for Run<'_> {
    fn drop(&mut self) {
        self.drop_gl();
    }
}

impl<'a> Run<'a> {
    fn new(target: Target, shared: &'a Shared, events: Box<dyn Fn(Event) + Send>) -> Run<'a> {
        target.start_gpu();
        Run {
            shared,
            target,
            events,
            show: Show::Still,
            poster: None,
            paused: false,
            fps: 0,
            accent: [1.0; 3],
            want_poster: false,
            gl: None,
            gl_never: None,
            video: None,
            shader: None,
            shader_tried: None,
            clock: ShaderClock::default(),
            watching: None,
            failed: false,
            still_on: false,
            live_on: false,
            fresh: false,
            told_live: false,
            waiting: false,
            hdr_out: false,
            last_draw: None,
            present: Present::default(),
        }
    }

    /// Sleeps until `wait` passes (none: until woken), the compositor sends something, or
    /// the inbox is poked.
    fn wait(&mut self, wait: Option<Duration>) {
        if self.target.wait_with(wait, self.shared.wake.as_fd()) {
            let mut b = [0u8; 8];
            let _ = rustix::io::read(&self.shared.wake, &mut b);
        }
    }

    /// Takes what the host asked; false: end.
    fn take_inbox(&mut self) -> bool {
        let (show, poster, resize) = {
            let mut i = self.shared.lock();
            if i.quit {
                return false;
            }
            self.paused = i.paused;
            self.fps = i.fps;
            self.accent = i.accent;
            self.want_poster |= std::mem::take(&mut i.want_poster);
            (i.show.take(), i.poster.take(), i.resize.take())
        };
        if let Some(p) = poster {
            self.poster = p;
            // Shown again only where nothing live is.
            self.still_on = false;
        }
        if let Some(s) = show
            && !s.same(&self.show)
        {
            self.unwatch();
            self.show = s;
            self.failed = matches!(self.show, Show::Failed);
            if self.failed {
                // Drawn again: black where the still was taken away with it.
                self.still_on = false;
            }
            if self.hdr_out {
                self.drop_gl();
            }
            // A new clip's pictures are new buffers: the old imports go.
            self.forget_images();
            self.clock = ShaderClock::default();
            self.fresh = true;
            self.told_live = false;
            self.waiting = false;
        }
        if let Some((w, h)) = resize
            && (w, h) != self.target.size()
            && w > 0
            && h > 0
        {
            self.target.resize(w, h);
            if let Some(g) = self.gl.as_mut() {
                g.resize(w, h);
                self.target.drop_buffers();
            }
            self.still_on = false;
            self.live_on = false;
        }
        true
    }

    fn unwatch(&mut self) {
        if let Some((p, id)) = self.watching.take() {
            p.unwatch(id);
        }
    }

    fn watch(&mut self, p: &Arc<Player>) {
        if self
            .watching
            .as_ref()
            .is_some_and(|(w, _)| Arc::ptr_eq(w, p))
        {
            return;
        }
        self.unwatch();
        // The eventfd, borrowed by a copy of its descriptor the closure owns.
        let Ok(fd) = self.shared.wake.try_clone() else {
            return;
        };
        let id = p.watch(move || {
            let _ = rustix::io::write(&fd, &1u64.to_ne_bytes());
        });
        self.watching = Some((p.clone(), id));
    }

    fn forget_images(&mut self) {
        if let (Some(v), Some(g)) = (self.video.as_mut(), self.gl.as_ref()) {
            let (egl, d) = g.egl();
            for (_, img) in v.images.drain() {
                img.destroy(egl, d, &g.gl);
            }
            v.held = None;
            v.seq = 0;
            v.grade = None;
        }
    }

    /// Lets go of the GPU (its objects first, with its context current), back to the still.
    fn drop_gl(&mut self) {
        if let Some(g) = self.gl.as_ref() {
            let lost = g.lost();
            if let Some(v) = self.video.take() {
                let (egl, d) = g.egl();
                v.destroy(egl, d, &g.gl, lost);
            }
            if let Some((_, s)) = self.shader.take()
                && !lost
            {
                s.destroy(&g.gl);
            }
        }
        self.video = None;
        self.shader = None;
        self.shader_tried = None;
        self.gl = None;
        self.live_on = false;
        self.still_on = false;
        self.waiting = false;
        self.hdr_out = false;
    }

    /// The still on screen, if there is one and nothing live is.
    fn show_still(&mut self) {
        if self.still_on || self.live_on {
            return;
        }
        // With the GPU context made, the surface is EGL's: the still is drawn through it too
        // (a still that comes after the context, as the shell's stand-in for a clip slow to
        // its first picture, showed nothing).
        if self.gl.is_some() {
            self.still_gl();
            return;
        }
        let p = match self.poster.clone() {
            Some(p) => p,
            // Failed before any picture, with no still of its own: the plain black the shell
            // shows with no wallpaper, not an empty surface.
            None if self.failed => {
                let (w, h) = self.target.size();
                let Some(mut black) = Pixmap::new(w, h) else {
                    return;
                };
                black.fill(tiny_skia::Color::BLACK);
                Arc::new(black)
            }
            None => return,
        };
        self.target.ensure_buffers();
        let (w, h) = self.target.size();
        let fitted = if (p.width(), p.height()) == (w, h) {
            None
        } else {
            cover_pixmap(&p, w, h)
        };
        if self.target.show(Some(fitted.as_ref().unwrap_or(&p))) {
            self.still_on = true;
        }
    }

    /// The still (or, failed with none, black) drawn on the GPU over the whole surface.
    fn still_gl(&mut self) {
        let poster = self.poster.clone();
        if poster.is_none() && !self.failed {
            return;
        }
        let Some(g) = self.gl.as_ref() else {
            return;
        };
        let gl = &g.gl;
        let (w, h) = g.size;
        // SAFETY: GL calls on this thread's current context.
        unsafe { gl.viewport(0, 0, w as i32, h as i32) };
        if let Some(p) = poster {
            let v = self.video.get_or_insert_with(VideoGl::default);
            if v.plain.is_none() {
                match dmabuf::Program::with(gl, dmabuf::Sampler::Plain) {
                    Ok(pr) => v.plain = Some(pr),
                    Err(e) => {
                        log::warn!("live wallpaper: still not drawn: {e}");
                        return;
                    }
                }
            }
            // Premultiplied, and opaque: the same numbers straight.
            let size = (p.width(), p.height());
            match dmabuf::Rgba::upload(gl, v.rgba.take(), size, p.data()) {
                Ok(t) => {
                    if let Some(pr) = v.plain.as_ref() {
                        pr.draw_texture(gl, t.texture, dmabuf::cover(size, (w, h)));
                    }
                    v.rgba = Some(t);
                }
                Err(e) => {
                    log::warn!("live wallpaper: still not drawn: {e}");
                    return;
                }
            }
        } else {
            // SAFETY: as above.
            unsafe {
                gl.clear_color(0.0, 0.0, 0.0, 1.0);
                gl.clear(glow::COLOR_BUFFER_BIT);
            }
        }
        if let Err(e) = g.swap() {
            // Not made again until the GPU is (a reset clears it): remade at once, a surface
            // whose every swap fails spun a whole core (QA 2026-12-05).
            log::error!("live wallpaper: the still's swap failed: {e}");
            self.drop_gl();
            self.gl_never = Some(e);
            return;
        }
        self.still_on = true;
    }

    fn fail(&mut self, why: String) {
        if !self.failed {
            self.failed = true;
            log::warn!("live wallpaper: {why}");
            (self.events)(Event::Failed(why));
        }
    }

    fn run(mut self) {
        loop {
            if !self.take_inbox() {
                break;
            }
            if self.gl.as_ref().is_some_and(|g| g.lost()) {
                log::warn!("live wallpaper: the GPU was reset; the still shows until it is back");
                self.drop_gl();
                self.gl_never = None;
            }
            // The screen now prefers something else (moved to another output, HDR switched
            // on or off): the context is made again when that changes how a PQ clip is drawn.
            if self.target.screen_changed()
                && self.gl.is_some()
                && self.hdr_wanted().is_some() != self.hdr_out
            {
                log::info!("live wallpaper: the screen's colour changed; drawn again for it");
                self.drop_gl();
            }
            let live = !matches!(self.show, Show::Still) && !self.failed;
            if live && self.gl.is_none() && self.gl_never.is_none() {
                let (w, h) = self.target.size();
                let hdr = self.hdr_wanted();
                match LiveGl::make(self.target.surface(), w, h, hdr.is_some()) {
                    LiveMade::NotYet => {
                        // The GPU's root is being made (once, at start): the still meanwhile.
                        self.show_still();
                        self.wait(Some(Duration::from_millis(50)));
                        continue;
                    }
                    LiveMade::Never(e) => {
                        self.gl_never = Some(e.clone());
                        self.fail(format!("no GPU drawing: {e}"));
                    }
                    LiveMade::Done(g) => {
                        // HDR10 as it is: a 10-bit surface described as such, else tone
                        // mapped to SDR as everywhere else.
                        let hdr_out = match hdr {
                            Some(meta) if g.deep => self.target.describe_hdr(&meta),
                            Some(_) => Err("the driver has no 10-bit config".into()),
                            None => Ok(()),
                        };
                        if let Err(e) = &hdr_out {
                            log::warn!(
                                "live wallpaper: an HDR clip on an HDR screen is tone mapped \
                                 to SDR: {e}"
                            );
                        }
                        self.hdr_out = hdr.is_some() && hdr_out.is_ok();
                        if !self.hdr_out {
                            self.target.describe_sdr();
                        }
                        log::info!(
                            "live wallpaper: drawn {}",
                            match hdr {
                                Some(h) if self.hdr_out && h.hlg => "as HLG for an HDR screen",
                                _ if self.hdr_out => "as HDR10 for an HDR screen",
                                Some(_) => "tone mapped to SDR on an HDR screen",
                                None => "for an SDR screen",
                            }
                        );
                        self.gl = Some(g);
                        self.target.drop_buffers();
                        self.still_on = false;
                    }
                }
            }
            if !live || self.gl.is_none() {
                self.unwatch();
                self.show_still();
                self.wait(None);
                continue;
            }
            // The last frame's callback first: never faster than the screen.
            if self.waiting {
                self.wait(None);
                if self.target.take_frame_done() {
                    self.waiting = false;
                }
                self.present.learn(self.target.presented());
                continue;
            }
            match self.show.clone() {
                Show::Video(p) => self.video_step(&p),
                Show::Shader(src) => self.shader_step(&src),
                Show::Still | Show::Failed => {}
            }
        }
        self.unwatch();
        self.drop_gl();
    }

    /// The description to give the surface when what is shown is an HDR clip (PQ or HLG) and
    /// the screen takes HDR itself (the compositor's preferred description): the clip's own,
    /// passed through as mpv's `--target-colorspace-hint` does; none: drawn for SDR (tone
    /// mapped).
    fn hdr_wanted(&mut self) -> Option<crate::wayland::Hdr10> {
        use kestrel_video::colour::Transfer;
        let Show::Video(p) = &self.show else {
            return None;
        };
        let c = p.info().colour;
        if !matches!(c.transfer, Transfer::Pq | Transfer::Hlg) {
            return None;
        }
        if !self.target.screen().is_some_and(|s| s.hdr) {
            return None;
        }
        let m = c.mastering;
        Some(crate::wayland::Hdr10 {
            hlg: c.transfer == Transfer::Hlg,
            primaries: m.map(|m| [m.primaries[0], m.primaries[1], m.primaries[2], m.white]),
            mastering: m.map(|m| (m.min_luma, m.max_luma)),
            max_cll: c.max_cll,
            max_fall: c.max_fall,
        })
    }

    /// The fps cap's wait before the next frame, if it is not time yet.
    fn capped(&self, fps: u32) -> Option<Duration> {
        if fps == 0 {
            return None;
        }
        let step = Duration::from_secs_f64(1.0 / f64::from(fps));
        let since = self.last_draw?.elapsed();
        // A little early is on time (the wake-up's jitter).
        (since + Duration::from_millis(2) < step).then(|| step - since)
    }

    fn video_step(&mut self, p: &Arc<Player>) {
        self.watch(p);
        // Held, it draws only to have its picture read back (`want_poster`: the lock screen
        // shows the desktop's held picture).
        if self.paused && self.live_on && !self.fresh && !self.want_poster {
            self.wait(None);
            return;
        }
        if let Status::Failed(e) = p.status() {
            self.fail(e);
            if !self.live_on {
                self.drop_gl();
            }
            return;
        }
        if let Some(d) = self.capped(self.fps) {
            self.wait(Some(d));
            return;
        }
        // The picture for the refresh a frame drawn now is seen on (`Present`): its time at most
        // half a refresh past that refresh.
        let now = Instant::now();
        self.present.learn(self.target.presented());
        let (shown, refresh) = self.present.when(now, self.target.presented());
        let at = shown + refresh / 2;
        let Some(f) = p.frame(at) else {
            // Its first picture is being decoded: the still meanwhile (if one came after the
            // GPU context); the decoder wakes this thread.
            self.show_still();
            self.wait(None);
            return;
        };
        let new = self.video.as_ref().is_none_or(|v| v.seq != f.seq());
        if new || !self.live_on || self.want_poster {
            self.draw_video(f, &p.info().colour);
            return;
        }
        // Nothing new is due: asleep until the point of the refresh its picture is committed at
        // (`Present::wake_for`), or until the decoder has it (the clock was just moved to
        // `at`, so the time left is the wall clock's too).
        let shown = self.target.presented();
        let next = p.next_due().map(|d| {
            let wake = self.present.wake_for(at + d, shown);
            wake.saturating_duration_since(Instant::now())
                .max(Duration::from_millis(1))
        });
        self.wait(next);
    }

    fn draw_video(&mut self, f: Picture, clip: &Colour) {
        let Some(g) = self.gl.as_ref() else {
            return;
        };
        let t0 = Instant::now();
        let gl = &g.gl;
        let v = self.video.get_or_insert_with(VideoGl::default);
        let (egl, d) = g.egl();
        let prepared = match v.prepare(
            egl,
            d,
            gl,
            &f,
            clip,
            Out {
                hdr: self.hdr_out,
                size: g.size,
            },
        ) {
            Ok(t) => t,
            Err(e) => {
                // An import or upload refused: the picture on screen stays (the last good
                // one), else the still.
                self.fail(e);
                if !self.live_on {
                    self.drop_gl();
                }
                return;
            }
        };
        if self.want_poster {
            self.want_poster = false;
            let (pw, ph) = POSTER;
            match crate::gpu::offscreen::read_back(gl, pw, ph, |gl| {
                v.draw(gl, &prepared, dmabuf::cover(f.size(), (pw, ph)));
            }) {
                Ok(rgba) => (self.events)(Event::Poster {
                    width: pw,
                    height: ph,
                    rgba,
                }),
                Err(e) => log::warn!("live wallpaper: poster not read back: {e}"),
            }
        }
        let (w, h) = g.size;
        // SAFETY: GL calls on this thread's current context.
        unsafe { gl.viewport(0, 0, w as i32, h as i32) };
        v.draw(gl, &prepared, dmabuf::cover(f.size(), (w, h)));
        let drawn = t0.elapsed();
        self.target.ask_frame();
        if let Err(e) = g.swap() {
            // Failed until something changes (a new show, a resize, a GPU reset): made again
            // at once, a surface whose every swap fails spun a whole core (QA 2026-12-05).
            self.drop_gl();
            self.fail(format!("swap: {e}"));
            return;
        }
        self.present.committed(Instant::now());
        let seq = f.seq();
        if crate::thread::tracing() {
            log::info!(
                "{:.1} live frame {w}x{h} (gpu): after {}, drawn {:.2} ms, picture {seq}, \
                 to screen {}",
                crate::thread::trace_ms(),
                self.last_draw.map_or("first".into(), |t| format!(
                    "{:.1} ms",
                    (t0 - t).as_secs_f64() * 1e3
                )),
                drawn.as_secs_f64() * 1e3,
                self.present
                    .latency
                    .map_or("?".into(), |l| format!("{:.1} ms", l.as_secs_f64() * 1e3)),
            );
        }
        // The picture shown before this one may be decoded into again now.
        v.held = Some(f);
        v.seq = seq;
        self.waiting = true;
        self.live_on = true;
        let first = std::mem::take(&mut self.fresh) || !self.told_live;
        self.still_on = false;
        self.last_draw = Some(t0);
        (self.events)(Event::Drawn);
        if first {
            self.told_live = true;
            (self.events)(Event::Live);
        }
    }

    fn shader_step(&mut self, src: &Arc<str>) {
        let Some(g) = self.gl.as_ref() else {
            return;
        };
        if self.shader_tried.as_ref() != Some(src) {
            self.shader_tried = Some(src.clone());
            match Shadertoy::new(&g.gl, src) {
                Ok(s) => {
                    if let Some((_, old)) = self.shader.replace((src.clone(), s)) {
                        old.destroy(&g.gl);
                    }
                    self.failed = false;
                    self.live_on = false;
                }
                Err(e) => {
                    // A broken edit keeps the last good shader on screen.
                    self.fail(e);
                    self.failed = self.shader.is_none();
                }
            }
        }
        let Some(g) = self.gl.as_ref() else {
            return;
        };
        let Some((_, shader)) = self.shader.as_ref() else {
            self.wait(None);
            return;
        };
        if self.paused && self.live_on {
            self.clock.at = None;
            self.wait(None);
            return;
        }
        let fps = if self.fps == 0 { SHADER_FPS } else { self.fps };
        if let Some(d) = self.capped(fps) {
            self.wait(Some(d));
            return;
        }
        let t0 = Instant::now();
        let gap = self.clock.at.map_or(Duration::ZERO, |a| t0 - a);
        let delta = if gap <= STALL { gap } else { Duration::ZERO };
        self.clock.time += delta;
        self.clock.at = Some(t0);
        let (w, h) = g.size;
        let mut inputs = Inputs {
            size: (w, h),
            time: self.clock.time.as_secs_f32(),
            delta: delta.as_secs_f32(),
            frame: self.clock.frame,
            mouse: [0.0; 4],
            date: date_now(),
            accent: self.accent,
        };
        let gl = &g.gl;
        if self.want_poster {
            self.want_poster = false;
            let (pw, ph) = POSTER;
            let mut at = inputs;
            at.size = (pw, ph);
            match crate::gpu::offscreen::read_back(gl, pw, ph, |gl| shader.draw(gl, &at)) {
                Ok(rgba) => (self.events)(Event::Poster {
                    width: pw,
                    height: ph,
                    rgba,
                }),
                Err(e) => log::warn!("live wallpaper: poster not read back: {e}"),
            }
        }
        inputs.size = (w, h);
        // SAFETY: GL calls on this thread's current context.
        unsafe { gl.viewport(0, 0, w as i32, h as i32) };
        shader.draw(gl, &inputs);
        self.target.ask_frame();
        if let Err(e) = g.swap() {
            // Failed until something changes (a new show, a resize, a GPU reset): made again
            // at once, a surface whose every swap fails spun a whole core (QA 2026-12-05).
            self.drop_gl();
            self.fail(format!("swap: {e}"));
            return;
        }
        if crate::thread::tracing() {
            log::info!(
                "{:.1} live shader frame {w}x{h} (gpu): drawn {:.2} ms",
                crate::thread::trace_ms(),
                t0.elapsed().as_secs_f64() * 1e3
            );
        }
        self.clock.frame += 1;
        self.waiting = true;
        self.live_on = true;
        self.fresh = false;
        self.still_on = false;
        self.last_draw = Some(t0);
        (self.events)(Event::Drawn);
        if !self.told_live {
            self.told_live = true;
            (self.events)(Event::Live);
        }
    }
}

/// `p` scaled to cover `w` x `h`, centred (a still of another size than the screen).
fn cover_pixmap(p: &Pixmap, w: u32, h: u32) -> Option<Pixmap> {
    let mut out = Pixmap::new(w, h)?;
    let scale = (w as f32 / p.width() as f32).max(h as f32 / p.height() as f32);
    let dx = (w as f32 - p.width() as f32 * scale) / 2.0;
    let dy = (h as f32 - p.height() as f32 * scale) / 2.0;
    out.draw_pixmap(
        0,
        0,
        p.as_ref(),
        &tiny_skia::PixmapPaint {
            quality: tiny_skia::FilterQuality::Bilinear,
            ..Default::default()
        },
        tiny_skia::Transform::from_row(scale, 0.0, 0.0, scale, dx, dy),
        None,
    );
    Some(out)
}

/// Shadertoy's `iDate`: year, month (0-11), day (1-31), seconds into the day (UTC: the scene
/// has no time zone database; a shader showing a clock is rare on a wallpaper).
fn date_now() -> [f32; 4] {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64());
    let days = (secs / 86_400.0).floor() as i64;
    let in_day = secs - days as f64 * 86_400.0;
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    [y as f32, (m - 1) as f32, d as f32, in_day as f32]
}

/// A clip's first picture (a video's or a GIF's), `w` x `h` cover-cropped, straight RGBA (top
/// row first): a thumbnail, made off screen on the GPU (VA-API decode and EGL import, or the
/// GIF frame uploaded; read back). Blocks for the decoder's start (0.2-1 s for a video): call it
/// from a blocking task. Decoded on `node`, the render node playback uses (the configured
/// one): a fixed renderD128 decoded thumbnails on one GPU and the clip on another, and the two
/// could disagree on whether it plays (QA 2026-12-05).
pub fn first_picture(
    path: &std::path::Path,
    node: &std::path::Path,
    w: u32,
    h: u32,
) -> Result<Vec<u8>, String> {
    let player = Player::open(
        path,
        kestrel_video::Options {
            looped: false,
            render_node: node.to_path_buf(),
            ..Default::default()
        },
    )?;
    let deadline = Instant::now() + Duration::from_secs(5);
    let frame = loop {
        if let Some(f) = player.frame(Instant::now()) {
            break f;
        }
        if let Status::Failed(e) = player.status() {
            return Err(e);
        }
        if Instant::now() > deadline {
            return Err("no picture within 5 s".into());
        }
        std::thread::sleep(Duration::from_millis(4));
    };
    let gpu = crate::gpu::offscreen::Offscreen::new()?;
    let (egl, display, gl) = (&gpu.egl, gpu.display, &gpu.gl);
    // Drawn as the wallpaper draws it (10-bit and HDR clips made right by `gpu::colour`).
    let mut v = VideoGl::default();
    let px = v
        .prepare(
            egl,
            display,
            gl,
            &frame,
            &player.info().colour,
            Out {
                hdr: false,
                size: (w, h),
            },
        )
        .and_then(|p| {
            crate::gpu::offscreen::read_back(gl, w, h, |gl| {
                v.draw(gl, &p, dmabuf::cover(frame.size(), (w, h)));
            })
        });
    v.destroy(egl, display, gl, false);
    px
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_civil() {
        let d = date_now();
        assert!(d[0] >= 2024.0 && (0.0..12.0).contains(&d[1]) && (1.0..=31.0).contains(&d[2]));
        assert!((0.0..86_400.0).contains(&d[3]));
    }

    #[test]
    fn a_still_of_another_size_covers_the_surface() {
        let mut p = Pixmap::new(4, 2).expect("pixmap");
        p.fill(tiny_skia::Color::from_rgba8(255, 0, 0, 255));
        let c = cover_pixmap(&p, 6, 6).expect("covered");
        assert!(
            c.pixels()
                .iter()
                .all(|px| px.alpha() == 255 && px.red() == 255)
        );
    }
}

#[cfg(test)]
mod present_tests {
    use super::*;
    use crate::wayland::Presented;

    /// Woken at `wake_for`, a frame is for the refresh its picture falls due in, committed half
    /// a refresh before it; a 30 fps clip on a 60 Hz grid lands on every other refresh, a 24 fps
    /// one in 3-2-3-2, wherever the due times fall within a refresh.
    #[test]
    fn pictures_land_on_whole_refreshes_evenly() {
        let r = Duration::from_nanos(16_666_667);
        let t0 = Instant::now();
        let shown = Some(Presented {
            at: t0,
            refresh: Some(r),
        });
        let p = Present::default();
        for (fps, want) in [(30.0, vec![2u32; 8]), (24.0, vec![3, 2, 3, 2, 3, 2, 3, 2])] {
            // Due times of the pictures, started at an odd point of the refresh.
            let start = t0 + Duration::from_micros(5_300);
            let mut refreshes = Vec::new();
            for i in 0..=8u32 {
                let due = start + Duration::from_secs_f64(f64::from(i) / fps);
                let wake = p.wake_for(due, shown);
                let (v, period) = p.when(wake, shown);
                // The picture chosen at `v + period / 2` includes this one.
                assert!(v + period / 2 >= due, "{fps} fps picture {i}");
                // Committed half a refresh before its refresh.
                assert_eq!(v - wake, r / 2, "{fps} fps picture {i}");
                refreshes.push(((v - t0).as_secs_f64() / r.as_secs_f64()).round() as u32);
            }
            let steps: Vec<u32> = refreshes.windows(2).map(|w| w[1] - w[0]).collect();
            // 24 fps: 3-2 or 2-3 by the phase, never 3-3 or 2-2.
            if fps == 24.0 {
                assert!(steps.windows(2).all(|w| w[0] != w[1]), "{steps:?}");
                assert_eq!(
                    steps.iter().sum::<u32>(),
                    want.iter().sum::<u32>(),
                    "{steps:?}"
                );
            } else {
                assert_eq!(steps, want, "{fps} fps");
            }
        }
    }
}
