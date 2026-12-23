//! A playing clip: one decode thread that keeps a little decoded ahead and then sleeps, and a
//! clock the renderers ask for the picture due now.
//!
//! The thread never runs far ahead of what is shown: with about `AHEAD_TIME` of pictures ready
//! it waits until a renderer takes one, so a clip nobody looks at costs nothing after its first
//! pictures (no timer, no polling: a condition variable). The clock only moves while it is
//! being asked: a gap of more than `STALL` between two questions (the compositor stopped sending
//! frame callbacks because the wallpaper is covered, the output went off, the session locked)
//! is not played through, so the clip continues where it was instead of skipping ahead.
//!
//! cros-codecs' decoders are `Rc` and VA-API contexts are best kept on one thread, so the
//! decoder lives and dies on the decode thread; only finished pictures (DMA-BUFs) cross over.
//! An animated GIF plays through the same player and clock: its thread decodes on the CPU
//! (`gif`) into whole RGBA canvases instead.

use std::collections::VecDeque;
use std::io::Read;
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use cros_codecs::BlockingMode;
use cros_codecs::decoder::stateless::{
    DecodeError, DynStatelessVideoDecoder, StatelessDecoder, StatelessVideoDecoder,
};
use cros_codecs::decoder::{DecodedHandle, DecoderEvent};

use cros_codecs::libva::Display;

use crate::buffers::{Buffer, Gbm, Planes, Pooled, Recycle, Tiling};
use crate::demux::{Codec, Demuxer, Info};
use crate::gif::{Gif, Plays};
use std::rc::Rc;

/// How much is decoded ahead of the picture shown: enough to ride out a late wake-up of the
/// decode thread under load (every core busy) and one slow decode (a key picture of a 4K clip).
/// Counted in pictures from the clip's rate (`ahead`): 100 ms is 3 at 30 fps, 6 at 60 fps.
/// Each one more is a buffer of memory held. A fixed 3 missed 9 % of pictures at 60 fps with
/// every core busy (docs/LIVE-WALLPAPER.md, Measurements).
const AHEAD_TIME: Duration = Duration::from_millis(100);
const AHEAD_MIN: usize = 3;
const AHEAD_MAX: usize = 8;

/// An animated GIF's frames are all kept (decoded once, replayed without decoding) when they
/// fit in this; a larger one is decoded on the fly each time round, `ahead` frames at most.
const GIF_KEEP: usize = 64 << 20;

/// The longest gap between two questions that still counts as playing.
const STALL: Duration = Duration::from_millis(250);

/// Called first on every decode thread (the shell raises the thread's priority there, as it
/// does for its render threads: `kestrel_scene::on_thread_start`).
static ON_START: OnceLock<fn()> = OnceLock::new();

/// Sets what every decode thread calls as it starts (once; later calls are ignored).
pub fn on_thread_start(f: fn()) {
    let _ = ON_START.set(f);
}

/// How a clip plays.
#[derive(Debug, Clone)]
pub struct Options {
    /// Start again at the end (a wallpaper loops; a GIF as many times as it says); otherwise
    /// the last picture stays.
    pub looped: bool,
    /// The DRM render node VA-API and GBM use (the GPU the compositor draws with).
    pub render_node: PathBuf,
    /// Where in the clip to start (a clip opened again where it was let go: `position`). The
    /// pictures between the key picture before it and it are decoded, not shown.
    pub start: Duration,
    /// `start` is where the clip was at this moment, and it plays on meanwhile: the first
    /// picture shown is the one due when it is ready, however long the decoder took to get
    /// there (the lock screen taking the desktop's clip over, and handing it back). A fixed
    /// allowance put the lock's first picture a second behind the desktop's: 4K pictures from a
    /// key picture 5 s back take that long (journal 2026-12-04).
    pub running_since: Option<Instant>,
}

/// How far a running start (`Options::running_since`) moves on at most: a decoder that cannot
/// catch up shows what it has by then.
const CATCH_UP: Duration = Duration::from_secs(3);

impl Default for Options {
    fn default() -> Options {
        Options {
            looped: true,
            // The one default render node (`caps::default_node`), as playback's "auto".
            render_node: crate::caps::default_node(),
            start: Duration::ZERO,
            running_since: None,
        }
    }
}

/// What a picture is held in.
#[derive(Clone)]
enum Pic {
    /// A decode buffer (GPU memory), back to its pool when the last holder lets go.
    Dmabuf(Arc<Pooled>),
    /// A GIF's canvas: straight RGBA, top row first.
    Rgba(Arc<[u8]>),
}

/// A picture to draw, as the renderer takes it.
pub enum Picture<'a> {
    /// A DMA-BUF to import (`eglCreateImage` with EGL_LINUX_DMA_BUF_EXT). Borrowed: EGL dups
    /// what it keeps, and the image must not outlive the frame being held.
    Dmabuf {
        fd: std::os::fd::BorrowedFd<'a>,
        planes: Planes,
    },
    /// Straight RGBA pixels, `Frame::size` of them, top row first (to upload as a texture).
    Rgba(&'a [u8]),
}

/// A decoded picture, held for as long as it is shown: its buffer is not decoded into again
/// before every `Frame` of it is dropped.
#[derive(Clone)]
pub struct Frame {
    pic: Pic,
    pts: Duration,
    /// Its time within the clip (`pts` less the loops played before it).
    clip: Duration,
    size: (u32, u32),
    seq: u64,
}

impl Frame {
    /// When it is shown, from the start of play (it keeps rising across loops).
    pub fn pts(&self) -> Duration {
        self.pts
    }

    /// Its time within the clip.
    pub fn clip_time(&self) -> Duration {
        self.clip
    }

    /// The picture's visible size (a decode buffer may be larger: `Planes::coded`).
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// A number that changes with each new picture: the renderer redraws only when it does.
    pub fn seq(&self) -> u64 {
        self.seq
    }

    pub fn picture(&self) -> Picture<'_> {
        match &self.pic {
            Pic::Dmabuf(b) => Picture::Dmabuf {
                fd: b.buffer().fd(),
                planes: b.buffer().planes(),
            },
            Pic::Rgba(px) => Picture::Rgba(px),
        }
    }
}

impl std::fmt::Debug for Frame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut d = f.debug_struct("Frame");
        d.field("pts", &self.pts)
            .field("clip", &self.clip)
            .field("size", &self.size)
            .field("seq", &self.seq);
        match &self.pic {
            Pic::Dmabuf(b) => d.field("planes", &b.buffer().planes()),
            Pic::Rgba(_) => d.field("planes", &"rgba"),
        };
        d.finish()
    }
}

/// Where the clip stands, for the shell to say why when there is no picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// Opening, or decoding its first picture.
    Starting,
    Playing,
    /// Played to its end (only when not looped, or a GIF's loops are done).
    Ended,
    /// It cannot be played: the reason, for the journal; the still picture stays.
    Failed(String),
}

/// Called when a renderer waiting for a picture should ask again (`Player::watch`).
type Watcher = Arc<dyn Fn() + Send + Sync>;

struct Shared {
    state: Mutex<State>,
    /// Who is told when a picture becomes ready after none was, and when the clip ends or
    /// fails: a renderer with nothing due sleeps until then instead of polling.
    watchers: Mutex<Vec<(u64, Watcher)>>,
    /// Signalled when the decode thread has something to do (a picture taken, a buffer back,
    /// a command) and when a picture is ready.
    wake: Condvar,
}

#[derive(Default)]
struct State {
    /// Decoded pictures not yet due, in display order.
    ready: VecDeque<Frame>,
    /// The picture shown now.
    current: Option<Frame>,
    /// Buffers free to decode into.
    free: Vec<Buffer>,
    /// The pool's generation: buffers of an older one are freed when they come back.
    generation: u64,
    clock: Clock,
    stop: bool,
    status: Option<Status>,
    seq: u64,
    /// One picture's length (from the container's rate).
    step: Duration,
    /// Pictures kept decoded ahead (`AHEAD_TIME` at the clip's rate).
    ahead: usize,
    /// Times a picture was due and not decoded yet (counted once per picture shown too long),
    /// and the picture last counted.
    late: u64,
    late_seq: u64,
}

/// Media time: where the clip is, moved by the time between questions while playing.
#[derive(Default)]
struct Clock {
    /// Media time at `at`.
    media: Duration,
    at: Option<Instant>,
    paused: bool,
}

impl Clock {
    /// Media time at `now`, moving the clock there. A gap past `STALL` (nobody asked) or a
    /// pause adds nothing.
    fn tick(&mut self, now: Instant) -> Duration {
        if let Some(at) = self.at {
            let gap = now.saturating_duration_since(at);
            if !self.paused && gap <= STALL {
                self.media += gap;
            }
        }
        self.at = Some(now);
        self.media
    }
}

impl Recycle for Shared {
    fn give_back(&self, buffer: Buffer) {
        // Called when the last holder drops a picture: never under this lock (see `lock`).
        let mut s = self.lock();
        if buffer.generation == s.generation {
            s.free.push(buffer);
        }
        drop(s);
        self.wake.notify_all();
    }
}

impl Shared {
    /// Tells every watcher (never under the state's lock: a watcher may ask the player).
    fn tell(&self) {
        let w: Vec<Watcher> = self
            .watchers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|(_, f)| f.clone())
            .collect();
        for f in w {
            f();
        }
    }

    /// The state. Rule: no `Frame` is dropped while this is held (its drop takes the lock to
    /// give its buffer back); frames leaving the state are moved out and dropped after.
    fn lock(&self) -> MutexGuard<'_, State> {
        // A panic while holding it leaves plain data behind: carry on with it.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Hands a decoded picture to the renderers, after waiting (without polling) while enough
    /// are ready ahead. False: the player stopped.
    fn deliver(&self, frame: Frame) -> bool {
        let mut s = self.lock();
        while s.ready.len() >= s.ahead.max(1) && !s.stop {
            s = self.wake.wait(s).unwrap_or_else(|e| e.into_inner());
        }
        if s.stop {
            drop(s);
            // Dropped outside the lock (its buffer goes back to the pool).
            drop(frame);
            return false;
        }
        s.seq += 1;
        let seq = s.seq;
        let was_empty = s.ready.is_empty();
        s.ready.push_back(Frame { seq, ..frame });
        if s.status == Some(Status::Starting) {
            s.status = Some(Status::Playing);
        }
        drop(s);
        self.wake.notify_all();
        if was_empty {
            self.tell();
        }
        true
    }

    fn stopped(&self) -> bool {
        self.lock().stop
    }
}

/// What a decode thread reads.
enum Source {
    Video(Box<Demuxer>),
    Gif(Gif),
}

/// A failure said in plain words, its technical detail in the journal only.
fn plain(words: impl Into<String>, detail: impl std::fmt::Display) -> String {
    let words = words.into();
    log::warn!("video: {words} ({detail})");
    words
}

/// What a file is, by its first bytes: a container kestrel reads, or a GIF. Errors in plain
/// words.
fn source(path: &Path) -> Result<Source, String> {
    let mut head = [0u8; 12];
    let n = std::fs::File::open(path)
        .and_then(|mut f| f.read(&mut head))
        .map_err(|e| plain(format!("the file could not be read ({e})"), path.display()))?;
    if crate::gif::is_gif(&head[..n]) {
        let g = Gif::open(path).map_err(|e| plain("the GIF is damaged", e))?;
        return Ok(Source::Gif(g));
    }
    Demuxer::open(path)
        .map(|d| Source::Video(Box::new(d)))
        .map_err(|e| {
            let words = if e.contains("unsupported codec") {
                "its video is in a format kestrel does not decode (H.264, HEVC, VP8, VP9 and AV1 \
             are)"
            } else if e.contains("no video track") {
                "it has no video in it"
            } else if e.starts_with("its stream's header") {
                "kestrel can't read its video stream's header, so can't tell whether it plays"
            } else if e.contains("has no pictures") {
                "it has no pictures in it"
            } else if e.starts_with("not an MP4") {
                "it is not a video kestrel reads (MP4, MOV, MKV, WebM or GIF)"
            } else {
                "the file is damaged or cut short"
            };
            plain(words, format!("{}: {e}", path.display()))
        })
}

/// Whether `path` plays on this machine, decoding on `node`: what [`probe`] reads, and the
/// stream checked against what kestrel draws and this GPU decodes (`caps::check`). Err: why
/// not, in plain words (for the picker and notifications).
pub fn playable(path: &Path, node: &Path) -> Result<Info, String> {
    let info = source(path)?.info();
    if let Some(stream) = &info.stream {
        crate::caps::check(stream, info.size, node)?;
    }
    Ok(info)
}

impl Source {
    fn info(&self) -> Info {
        match self {
            Source::Video(d) => d.info().clone(),
            Source::Gif(g) => Info {
                codec: Codec::Gif,
                size: g.size,
                duration: None,
                fps: None,
                colour: Default::default(),
                stream: None,
            },
        }
    }
}

/// What `path` holds as a clip (its container, or a GIF's header), read without decoding
/// anything: whether it can be played, said at once.
pub fn probe(path: &Path) -> Result<Info, String> {
    source(path).map(|s| s.info())
}

/// A clip being played. Dropped, its thread ends and frees its buffers (without the dropping
/// thread waiting for it).
pub struct Player {
    shared: Arc<Shared>,
    info: Info,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Player {
    /// Opens `path` (the container, or the GIF's header, is read here, so a file that cannot be
    /// played is said at once) and starts decoding its first pictures on a thread of its own.
    pub fn open(path: &Path, options: Options) -> Result<Player, String> {
        let src = source(path)?;
        let info = src.info();
        // A stream this GPU does not decode (or kestrel does not draw) is refused here, in
        // plain words, not by a driver error mid-decode.
        if let Some(stream) = &info.stream {
            crate::caps::check(stream, info.size, &options.render_node)?;
        }
        let step = frame_length(&info);
        // A start past the end is the same place in a later loop.
        let start = match info.duration {
            Some(d) if !d.is_zero() => {
                Duration::from_nanos((options.start.as_nanos() % d.as_nanos()) as u64)
            }
            _ => options.start,
        };
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                status: Some(Status::Starting),
                step,
                ahead: ahead(step),
                clock: Clock {
                    media: start,
                    ..Default::default()
                },
                ..Default::default()
            }),
            wake: Condvar::new(),
            watchers: Mutex::new(Vec::new()),
        });
        let s = shared.clone();
        let options = Options { start, ..options };
        let thread = std::thread::Builder::new()
            .name("kestrel-video".into())
            .spawn(move || {
                if let Some(f) = ON_START.get() {
                    f();
                }
                run(src, &s, &options);
            })
            .map_err(|e| format!("decode thread: {e}"))?;
        Ok(Player {
            shared,
            info,
            thread: Some(thread),
        })
    }

    pub fn info(&self) -> &Info {
        &self.info
    }

    pub fn status(&self) -> Status {
        self.shared
            .lock()
            .status
            .clone()
            .unwrap_or(Status::Starting)
    }

    /// The picture due at `now` (the first one as soon as it is decoded, whatever its time),
    /// or `None` before it. Call it at each frame callback; compare `seq` to see whether it
    /// changed.
    pub fn frame(&self, now: Instant) -> Option<Frame> {
        let mut stale = Vec::new();
        let shown = {
            let mut s = self.shared.lock();
            // The clock starts with the first picture shown: while the decoder starts (tens to
            // hundreds of ms) nothing is on screen, and time run then made the first pictures
            // late, skipped at once (the bench's "1 not decoded in time" for every clip, and
            // a first picture that was not the clip's first).
            let t = if s.current.is_none() {
                s.clock.at = Some(now);
                // From the first picture's own time (a running start skips past `start`;
                // left at `start`, the clip stood still until the clock reached it).
                if let Some(pts) = s.ready.front().map(|f| f.pts) {
                    s.clock.media = s.clock.media.max(pts);
                }
                s.clock.media
            } else {
                s.clock.tick(now)
            };
            while s
                .ready
                .front()
                .is_some_and(|f| f.pts <= t || s.current.is_none())
            {
                let next = s.ready.pop_front();
                if let Some(old) = std::mem::replace(&mut s.current, next) {
                    stale.push(old);
                }
            }
            // The next picture should be showing by now and is not decoded yet.
            if let Some((seq, pts)) = s.current.as_ref().map(|c| (c.seq, c.pts))
                && s.ready.is_empty()
                && s.status == Some(Status::Playing)
                && t > pts + s.step
                && s.late_seq != seq
            {
                s.late += 1;
                s.late_seq = seq;
            }
            s.current.clone()
        };
        if !stale.is_empty() {
            self.shared.wake.notify_all();
        }
        drop(stale);
        shown
    }

    /// How many times a picture was due before the decoder had it (a late frame on screen).
    pub fn late(&self) -> u64 {
        self.shared.lock().late
    }

    /// Where the clip is: the time within it of the picture on screen (none shown yet: where
    /// it starts). A player opened again with this as `Options::start` goes on from there.
    pub fn position(&self) -> Duration {
        let s = self.shared.lock();
        s.current.as_ref().map_or(s.clock.media, |f| f.clip)
    }

    /// When the next decoded picture is due, if one is ready: a renderer with nothing new to
    /// show can sleep until then instead of asking at every frame callback.
    pub fn next_due(&self) -> Option<Duration> {
        let s = self.shared.lock();
        let next = s.ready.front()?.pts;
        Some(next.saturating_sub(s.clock.media))
    }

    /// Whether the clock is held (`set_paused`).
    pub fn paused(&self) -> bool {
        self.shared.lock().clock.paused
    }

    /// Calls `f` (on the decode thread) whenever a picture becomes ready while none was, and
    /// when the clip ends or fails: a renderer with nothing due waits for it instead of
    /// polling. Returns its number for `unwatch`.
    pub fn watch(&self, f: impl Fn() + Send + Sync + 'static) -> u64 {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.shared
            .watchers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((id, Arc::new(f)));
        id
    }

    /// No longer calls watcher `id`.
    pub fn unwatch(&self, id: u64) {
        self.shared
            .watchers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|(i, _)| *i != id);
    }

    /// Holds or resumes the clock (the shell's pause policy: covered, fullscreen app, on
    /// battery, locked). The decode thread sleeps once its pictures ahead are ready.
    pub fn set_paused(&self, paused: bool) {
        let mut s = self.shared.lock();
        let now = Instant::now();
        s.clock.tick(now);
        s.clock.paused = paused;
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let frames = {
            let mut s = self.shared.lock();
            s.stop = true;
            let mut f: Vec<Frame> = s.ready.drain(..).collect();
            f.extend(s.current.take());
            f
        };
        drop(frames);
        self.shared.wake.notify_all();
        // Not joined: the shell drops players on its UI thread, which must never wait on a GPU
        // driver. The thread sees `stop` at its next step (at once when it waits; after the
        // picture it is decoding otherwise) and frees its decoder and buffers itself.
        drop(self.thread.take());
    }
}

/// The decode thread: a failure or a panic in the decoder (cros-codecs has `expect`s on driver
/// errors) ends only this clip, with its reason.
fn run(src: Source, shared: &Arc<Shared>, options: &Options) {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| match src {
        Source::Video(demux) => decode(*demux, shared, options),
        Source::Gif(gif) => decode_gif(gif, shared, options),
    }));
    let status = match result {
        Ok(Ok(end)) => end,
        Ok(Err(e)) => Status::Failed(e),
        Err(p) => Status::Failed(plain(
            "the video decoder stopped with an internal error",
            format!(
                "decoder panicked: {}",
                p.downcast_ref::<&str>()
                    .copied()
                    .or(p.downcast_ref::<String>().map(String::as_str))
                    .unwrap_or("?")
            ),
        )),
    };
    let mut s = shared.lock();
    if !s.stop {
        s.status = Some(status);
    }
    drop(s);
    shared.wake.notify_all();
    shared.tell();
}

fn new_decoder(
    codec: Codec,
    display: Rc<Display>,
) -> Result<DynStatelessVideoDecoder<Pooled>, String> {
    use cros_codecs::decoder::stateless::{av1::Av1, h264::H264, h265::H265, vp8::Vp8, vp9::Vp9};
    let m = BlockingMode::NonBlocking;
    let err = |e| format!("{codec:?} decoder: {e}");
    Ok(match codec {
        Codec::H264 => StatelessDecoder::<H264, _>::new_vaapi(display, m)
            .map_err(err)?
            .into_trait_object(),
        Codec::Hevc => StatelessDecoder::<H265, _>::new_vaapi(display, m)
            .map_err(err)?
            .into_trait_object(),
        Codec::Vp8 => StatelessDecoder::<Vp8, _>::new_vaapi(display, m)
            .map_err(err)?
            .into_trait_object(),
        Codec::Vp9 => StatelessDecoder::<Vp9, _>::new_vaapi(display, m)
            .map_err(err)?
            .into_trait_object(),
        Codec::Av1 => StatelessDecoder::<Av1, _>::new_vaapi(display, m)
            .map_err(err)?
            .into_trait_object(),
        Codec::Gif => return Err("a GIF has no video decoder".into()),
    })
}

/// What the decode loop keeps between pictures.
struct Run<'a> {
    shared: &'a Arc<Shared>,
    home: Arc<dyn Recycle>,
    gbm: Gbm,
    display: Rc<Display>,
    /// Added to each picture's time: the clip's length times the loops played.
    offset: Duration,
    /// The latest time shown in this loop, and one picture's length (the next loop starts
    /// after both).
    last: Duration,
    step: Duration,
    /// Pictures ahead (sizes the pool).
    ahead: usize,
    /// Pictures shown before this time in the first loop are decoded, not shown (a start
    /// after a seek: the pictures from the key picture to the one asked for).
    skip_before: Duration,
    /// `Options::running_since`: `skip_before` moves on with the clock from then.
    running_since: Option<Instant>,
    /// The way to the start asked for: when decoding began, pictures decoded and not shown,
    /// pictures left out (said once the first one shows).
    catch_up: Option<(Instant, u32, u32)>,
    /// The codec (which pictures nothing refers to: `disposable`).
    codec: crate::demux::Codec,
    /// The show times of the samples sent and not yet shown, earliest first.
    pending: std::collections::BinaryHeap<std::cmp::Reverse<Duration>>,
    /// The layout this GPU's decoder takes (`Tiling::for_node`).
    tiling: Tiling,
    /// How the pool's buffers are made (format, size, tiling, generation), to add one more.
    made: Option<(crate::buffers::Format, cros_codecs::Resolution, Tiling, u64)>,
    /// Buffers added to the pool beyond its size (`grow`).
    grown: usize,
}

impl Run<'_> {
    /// Pictures before this time in the first loop are decoded only as far as later ones need
    /// them, and not shown.
    fn target(&self) -> Duration {
        self.skip_before
            + self
                .running_since
                .map_or(Duration::ZERO, |t| t.elapsed().min(CATCH_UP))
    }

    /// Takes every event the decoder has: finished pictures to `ready` (waiting, without
    /// polling, while enough are already there), a new stream format to a new pool.
    fn events(&mut self, dec: &mut DynStatelessVideoDecoder<Pooled>) -> Result<bool, String> {
        while let Some(event) = dec.next_event() {
            match event {
                DecoderEvent::FrameReady(h) => {
                    let early = self.offset.is_zero() && {
                        let pts = self.pending.peek().map(|std::cmp::Reverse(t)| *t);
                        pts.is_some_and(|t| t < self.target())
                    };
                    // On the way to the start asked for: not shown, and not waited for (its
                    // buffer goes back to the pool once the decoder no longer references it;
                    // later decodes on this context are ordered after it). Waiting for each
                    // made the catch-up one picture at a time.
                    if early {
                        if let Some(std::cmp::Reverse(t)) = self.pending.pop() {
                            self.last = self.last.max(t);
                        }
                        if let Some(c) = self.catch_up.as_mut() {
                            c.1 += 1;
                        }
                        drop(h);
                        continue;
                    }
                    // The picture is finished before anyone samples it (the GPU would wait on
                    // the buffer's implicit fence anyway; here it never blocks a renderer).
                    h.sync().map_err(|e| {
                        plain(
                            "the GPU could not decode a picture (the file may be damaged)",
                            format!("decode: {e:#}"),
                        )
                    })?;
                    // Each container sample shows exactly one picture and pictures come out in
                    // display order, so the earliest time not yet shown is this picture's (as
                    // ffmpeg's best-effort timestamps). The handle's own is the time of the
                    // sample that decoded it, wrong for an AV1 `show_existing_frame` (its
                    // hidden frame's, earlier: such pictures were dropped as late).
                    // A picture with no sample time left is a decode accounting error: the clip
                    // fails saying so (the handle's known-wrong time stood in: QA 2026-12-05).
                    let pts = self
                        .pending
                        .pop()
                        .map(|std::cmp::Reverse(t)| t)
                        .ok_or_else(|| {
                            plain(
                                "the GPU decoder gave more pictures than the clip has",
                                "a decoded picture with no sample time left",
                            )
                        })?;
                    let size = h.display_resolution();
                    let clip = pts.saturating_sub(self.offset);
                    let frame = Frame {
                        pic: Pic::Dmabuf(h.video_frame()),
                        pts,
                        clip,
                        size: (size.width, size.height),
                        seq: 0,
                    };
                    self.last = self.last.max(clip);
                    drop(h);
                    if let Some((t, decoded, left)) = self.catch_up.take() {
                        log::info!(
                            "video: at {:.3} s in {} ms ({decoded} pictures decoded on the \
                             way, {left} left out)",
                            clip.as_secs_f64(),
                            t.elapsed().as_millis()
                        );
                    }
                    if !self.shared.deliver(frame) {
                        return Ok(false);
                    }
                }
                DecoderEvent::FormatChanged => {
                    let info = dec.stream_info().cloned().ok_or_else(|| {
                        plain(
                            "the GPU decoder did not say the clip's size",
                            "no stream info",
                        )
                    })?;
                    // The decoder's references plus the pictures ahead, the one shown and
                    // one being swapped out on screen.
                    let want = info.min_num_frames + self.ahead + 2;
                    let made = Instant::now();
                    let generation = {
                        let mut s = self.shared.lock();
                        s.generation += 1;
                        let old = std::mem::take(&mut s.free);
                        let g = s.generation;
                        drop(s);
                        drop(old);
                        g
                    };
                    // The layout VA-API decodes the stream's sampling and depth into
                    // (vendor/cros-codecs, patches 49 and 50).
                    let format = crate::buffers::Format::decoded(info.format).ok_or_else(|| {
                        plain(
                            "kestrel has no picture buffer for this clip's format",
                            format!("{:?}", info.format),
                        )
                    })?;
                    let make = |tiling| {
                        self.gbm
                            .frame(format, info.coded_resolution, tiling, generation)
                    };
                    // The decoder's own layout for this GPU, checked on the first buffer (a
                    // refused import mid-decode is a panic in cros-codecs). Refused, the clip
                    // fails saying so: linear buffers stood in, at more memory traffic on every
                    // picture, said at info only (QA 2026-12-05).
                    let tiling = self.tiling;
                    let first = make(tiling)
                        .and_then(|b| b.va_takes(&self.display).map(|()| b))
                        .map_err(|e| {
                            plain(
                                "the GPU decoder does not take kestrel's picture buffers",
                                format!("VA-API refused {tiling:?} decode buffers: {e}"),
                            )
                        })?;
                    self.made = Some((format, info.coded_resolution, tiling, generation));
                    self.grown = 0;
                    let mut fresh = Vec::with_capacity(want);
                    fresh.push(first);
                    for _ in 1..want {
                        fresh.push(make(tiling).map_err(|e| {
                            plain("the GPU has no memory left for this clip's pictures", e)
                        })?);
                    }
                    let p = fresh[0].planes();
                    log::info!(
                        "video: {}x{} (coded {}x{}), {want} {tiling:?} {} buffers of ~{} KiB \
                         (modifier {:#x}, {} ahead) made in {:.1} ms",
                        info.display_resolution.width,
                        info.display_resolution.height,
                        info.coded_resolution.width,
                        info.coded_resolution.height,
                        String::from_utf8_lossy(&format.fourcc.to_le_bytes()),
                        // The Y plane and the UV plane half its height, or the one packed.
                        match format.layout {
                            crate::buffers::Layout::TwoPlanes => p.planes[1].0 as usize * 3 / 2,
                            _ => p.planes[0].1 as usize * p.coded.1 as usize,
                        } / 1024,
                        p.modifier,
                        self.ahead,
                        made.elapsed().as_secs_f64() * 1e3,
                    );
                    self.shared.lock().free = fresh;
                }
            }
        }
        Ok(!self.shared.stopped())
    }

    /// A free buffer for the decoder, or `None` (it then says so and the loop waits for one).
    fn alloc(&self) -> Option<Pooled> {
        let b = self.shared.lock().free.pop()?;
        Some(Pooled::new(b, &self.home))
    }

    /// The pool is sized to what the stream says its decoder holds (vendor/cros-codecs patch
    /// 53: its DPB and the picture being decoded) plus what kestrel holds (the pictures ahead,
    /// the one shown and the one being swapped out). Should a stream hold more than it said, the
    /// decoder asks for a buffer while none is free and no picture waits to be shown, so none
    /// would ever come back: one more is made (at most 8, each said once in the journal).
    fn grow(&mut self) -> bool {
        let starved = {
            let s = self.shared.lock();
            s.free.is_empty() && s.ready.is_empty() && !s.stop
        };
        let Some((format, coded, tiling, generation)) = self.made else {
            return false;
        };
        if !starved || self.grown >= 8 {
            return false;
        }
        match self.gbm.frame(format, coded, tiling, generation) {
            Ok(b) => {
                self.grown += 1;
                log::info!(
                    "video: the decoder held more pictures than its stream said: one more buffer ({} added)",
                    self.grown
                );
                self.shared.lock().free.push(b);
                true
            }
            Err(e) => {
                log::warn!("video: no buffer to add ({e})");
                false
            }
        }
    }

    /// Waits until a buffer is free or the player stops; false: stop.
    fn wait_for_buffer(&self) -> bool {
        let mut s = self.shared.lock();
        while s.free.is_empty() && !s.stop {
            s = self.shared.wake.wait(s).unwrap_or_else(|e| e.into_inner());
        }
        !s.stop
    }
}

/// A container read that failed at `at`, in plain words: the file gone (deleted, its drive
/// removed: an I/O error) or damaged there.
fn read_failure(e: &str, at: Duration) -> String {
    let gone = e.contains("os error") || e.contains("I/O") || e.contains("Io(");
    if gone {
        plain(
            "the file could not be read any more (moved, deleted, or its drive removed)",
            e,
        )
    } else {
        plain(
            format!("the file is damaged at {:.1} s", at.as_secs_f64()),
            e,
        )
    }
}

/// One picture's length, from the container's rate (30 per second when it does not say).
fn frame_length(info: &Info) -> Duration {
    Duration::from_secs_f64(1.0 / info.fps.unwrap_or(30.0).clamp(1.0, 240.0))
}

/// Pictures kept ahead for pictures `step` apart: `AHEAD_TIME` of them, within bounds.
fn ahead(step: Duration) -> usize {
    // Less a hair: 100 ms at 30 fps is 3 pictures, not 3.0000000001.
    let n = (AHEAD_TIME.as_secs_f64() / step.as_secs_f64().max(1e-3) - 1e-6).ceil() as usize;
    n.clamp(AHEAD_MIN, AHEAD_MAX)
}

/// Whether nothing refers to this picture, so a decoder may leave it out: H.264 slices with
/// `nal_ref_idc` 0 (the standard's own rule, 7.4.1). Other codecs: never (an HEVC
/// sub-layer non-reference picture may still be referred to by a higher sub-layer).
fn disposable(codec: crate::demux::Codec, annex_b: &[u8]) -> bool {
    if codec != crate::demux::Codec::H264 {
        return false;
    }
    let mut slices = 0;
    let mut i = 0;
    while i + 3 < annex_b.len() {
        if annex_b[i] == 0 && annex_b[i + 1] == 0 && annex_b[i + 2] == 1 {
            let head = annex_b[i + 3];
            let kind = head & 0x1f;
            if (1..=5).contains(&kind) {
                if head & 0x60 != 0 {
                    return false;
                }
                slices += 1;
            }
            i += 3;
        } else {
            i += 1;
        }
    }
    slices > 0
}

fn decode(mut demux: Demuxer, shared: &Arc<Shared>, options: &Options) -> Result<Status, String> {
    let t0 = Instant::now();
    let info = demux.info().clone();
    let node = &options.render_node;
    let display = Display::open_drm_display(node).map_err(|e| {
        plain(
            "this computer's GPU video decoder (VA-API) is not available",
            format!("VA-API on {}: {e:?}", node.display()),
        )
    })?;
    let what = info
        .stream
        .map_or_else(|| format!("{:?}", info.codec), |s| s.describe());
    let mut dec = new_decoder(info.codec, display.clone())
        .map_err(|e| plain(format!("the GPU cannot start a decoder for {what}"), e))?;
    log::info!(
        "video: {:?} decoder ready in {:.1} ms",
        info.codec,
        t0.elapsed().as_secs_f64() * 1e3
    );
    // Opened again where it was: from the key picture before, the pictures up to the start
    // decoded and not shown.
    if !options.start.is_zero() {
        let key = demux
            .seek(options.start)
            .map_err(|e| read_failure(&e, options.start))?;
        log::info!(
            "video: starting at {:.3} s (key picture at {:.3} s)",
            options.start.as_secs_f64(),
            key.as_secs_f64()
        );
    }
    let home: Arc<dyn Recycle> = shared.clone();
    let step = frame_length(&info);
    let mut run = Run {
        shared,
        home,
        gbm: Gbm::open(node)
            .map_err(|e| plain("the GPU could not make picture buffers for the clip", e))?,
        display,
        offset: Duration::ZERO,
        last: Duration::ZERO,
        step,
        ahead: ahead(step),
        skip_before: options.start,
        running_since: options.running_since,
        catch_up: (!options.start.is_zero()).then(|| (Instant::now(), 0, 0)),
        codec: info.codec,
        pending: Default::default(),
        tiling: Tiling::for_node(node)
            .map_err(|e| plain("kestrel could not tell which GPU decodes the clip", e))?,
        made: None,
        grown: 0,
    };
    loop {
        let at = run.last + run.offset;
        let Some(packet) = demux.next_packet().map_err(|e| read_failure(&e, at))? else {
            dec.flush().map_err(|e| {
                plain(
                    "the GPU could not finish the clip's last pictures",
                    format!("flush: {e}"),
                )
            })?;
            if !run.events(&mut dec)? {
                return Ok(Status::Playing);
            }
            if !options.looped {
                return Ok(Status::Ended);
            }
            if run.last.is_zero() {
                return Err(plain(
                    "the clip has no pictures",
                    "nothing decoded in a loop",
                ));
            }
            demux
                .rewind()
                .map_err(|e| read_failure(&e, Duration::ZERO))?;
            run.offset += run.last + run.step;
            run.last = Duration::ZERO;
            continue;
        };
        // On the way to the start asked for, a picture no other refers to is not decoded at all
        // (most of a clip's B pictures: the catch-up from a key picture takes a fraction).
        if run.offset.is_zero()
            && !packet.key
            && packet.pts < run.target()
            && disposable(run.codec, &packet.data)
        {
            // Its time still counts toward the loop's length.
            run.last = run.last.max(packet.pts);
            if let Some(c) = run.catch_up.as_mut() {
                c.2 += 1;
            }
            continue;
        }
        let ts = packet.pts.as_nanos() as u64;
        run.pending.push(std::cmp::Reverse(packet.pts + run.offset));
        let mut rest = &packet.data[..];
        while !rest.is_empty() {
            let r = {
                let run = &run;
                dec.decode(ts, rest, &mut || run.alloc())
            };
            match r {
                Ok(n) => rest = &rest[n.min(rest.len())..],
                Err(DecodeError::CheckEvents) => {
                    if !run.events(&mut dec)? {
                        return Ok(Status::Playing);
                    }
                }
                Err(DecodeError::NotEnoughOutputBuffers(_)) => {
                    if !run.events(&mut dec)? {
                        return Ok(Status::Playing);
                    }
                    if !run.grow() && !run.wait_for_buffer() {
                        return Ok(Status::Playing);
                    }
                }
                Err(e) => {
                    return Err(plain(
                        format!(
                            "the GPU could not decode the picture at {:.1} s (the file may be \
                             damaged)",
                            packet.pts.as_secs_f64()
                        ),
                        format!("decode at {:?}: {e}", packet.pts),
                    ));
                }
            }
        }
        if !run.events(&mut dec)? {
            return Ok(Status::Playing);
        }
    }
}

/// An animated GIF: composed frames handed out on the clip's clock at their (browser-rule)
/// delays, as many times round as the file says (`Options::looped` false: once). The frames
/// are kept after the first time round when they fit in `GIF_KEEP`, so later loops decode
/// nothing; a larger GIF is decoded again each time, a few frames ahead at most.
fn decode_gif(gif: Gif, shared: &Arc<Shared>, options: &Options) -> Result<Status, String> {
    let (w, h) = gif.size;
    let frame_bytes = w as usize * h as usize * 4;
    let mut kept: Option<Vec<(Arc<[u8]>, Duration)>> = Some(Vec::new());
    let mut whole = false;
    let mut offset = Duration::ZERO;
    let mut plays = 0u32;
    loop {
        let mut t = Duration::ZERO;
        let send = |rgba: Arc<[u8]>, delay: Duration, t: &mut Duration| -> bool {
            let clip = *t;
            *t += delay;
            let pts = offset + clip;
            // On the way to the start asked for (first time round): not shown.
            if plays == 0 && clip + delay <= options.start && !options.start.is_zero() {
                return true;
            }
            shared.deliver(Frame {
                pic: Pic::Rgba(rgba),
                pts,
                clip,
                size: (w, h),
                seq: 0,
            })
        };
        if whole {
            for (rgba, delay) in kept.iter().flatten() {
                if !send(rgba.clone(), *delay, &mut t) {
                    return Ok(Status::Playing);
                }
            }
        } else {
            let mut n = 0usize;
            for frame in gif.frames()? {
                let frame = match frame {
                    Ok(f) => f,
                    // A cut or damaged file plays the frames before the damage, as browsers do.
                    Err(e) if n > 0 => {
                        log::warn!("video: {e}; the frames before it play");
                        break;
                    }
                    Err(e) => return Err(e),
                };
                n += 1;
                if let Some(k) = kept.as_mut() {
                    if (k.len() + 1) * frame_bytes <= GIF_KEEP {
                        k.push((frame.rgba.clone(), frame.delay));
                    } else {
                        kept = None;
                    }
                }
                if !send(frame.rgba, frame.delay, &mut t) {
                    return Ok(Status::Playing);
                }
                if shared.stopped() {
                    return Ok(Status::Playing);
                }
            }
            if n == 0 {
                return Err("the GIF has no frames".into());
            }
            if plays == 0 {
                log::info!(
                    "video: GIF {w}x{h}, {n} frames, {:.2} s a loop, {}",
                    t.as_secs_f64(),
                    if kept.is_some() {
                        "kept decoded"
                    } else {
                        "decoded each loop"
                    }
                );
            }
            whole = kept.is_some();
        }
        plays += 1;
        let more = match gif.plays {
            Plays::Forever => true,
            Plays::Times(n) => plays < n,
        };
        if !options.looped || !more {
            return Ok(Status::Ended);
        }
        offset += t;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ahead_is_a_time_counted_in_pictures() {
        let at = |fps: f64| ahead(Duration::from_secs_f64(1.0 / fps));
        assert_eq!(at(24.0), 3);
        assert_eq!(at(30.0), 3);
        assert_eq!(at(60.0), 6);
        assert_eq!(at(144.0), AHEAD_MAX);
        assert_eq!(at(5.0), AHEAD_MIN);
    }
}
