//! The render thread, and the logic side's handle to it.
//!
//! The logic thread commits transactions into a two-buffer inbox: a commit appends under a lock
//! held for the copy only; the render thread swaps the whole buffer for its empty spare at the
//! start of a frame (an O(1) swap; both buffers keep their capacity, so neither side allocates
//! in the steady state). Nothing the render thread does waits for the logic thread: a logic
//! thread stuck in a slow `update` holds no lock the render thread needs.
//!
//! With nothing committed and no driver on its way the render thread parks on a condition
//! variable with no timeout: zero wakeups when idle.
//!
//! A render thread outlives its surface: let go of (`RenderThread::release`: a panel closed), it
//! lets go of the surface and waits, parked, for the next one ([`spawn`] hands it over), keeping
//! what it learnt drawing: its font system (fonts opened and parsed, fallbacks matched) and its
//! raised priority. One is kept at most; any other ends. So a panel opening finds a thread
//! ready, as Quickshell keeps a hidden window's renderer and GTK 4 its GL context and glyph
//! cache across windows (its `GskGLDriver`, one per display), instead of creating a thread,
//! waiting for the scheduler to raise it and loading its fonts again for every opening.

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use tiny_skia::Pixmap;

use crate::compositor::{Compositor, DrawCmd};
use crate::geom::Px;
use crate::scene::{Content, Ids, LayerId, Op, Transaction};

/// When frames may be drawn. On Wayland: a `wl_surface.frame` callback (or a
/// `wp_presentation` feedback) per frame; in tests a simulated or wall clock.
pub trait FrameClock: Send + 'static {
    /// Blocks until the next frame may be drawn, and returns the time it will be shown at:
    /// drivers are stepped to that time.
    fn next_frame(&mut self) -> Instant;

    /// Cuts a wait in `next_frame` short, from another thread (the render thread is told to
    /// quit, and is joined): none for a clock that never waits long.
    fn interrupter(&self) -> Option<Box<dyn Fn() + Send + Sync>> {
        None
    }

    /// Nothing was shown this frame though something is on its way (a driver between visible
    /// steps): with no frame callback asked for, the next `next_frame` would return at once,
    /// and the next, spinning a core on frames that show nothing. Waits until the next frame
    /// could be shown instead (about a refresh). Nothing for a clock that paces every frame
    /// itself.
    fn idle(&mut self) {}
}

/// One frame, handed to whoever puts it on screen: its draw list and what changed, and its
/// pixels when the CPU drew them ([`Sink::pixels`]).
pub struct Frame<'a> {
    /// Only these pixels changed since the previous frame (`wl_surface.damage_buffer`).
    pub damage: &'a [Px],
    pub draw_list: &'a [DrawCmd],
    pub time: Instant,
    /// Ask when this frame reaches the screen, answered with this number (`Sink::lit`): it
    /// carries a marked change (`Client::mark`).
    pub watch: Option<u64>,
    comp: &'a Compositor,
}

/// A change whose way to the screen is measured (`Client::mark`): what started it. The frame
/// that carries it asks the compositor when it lit (`wp_presentation`), and the answer goes to
/// [`on_lit`]'s function.
#[derive(Clone, Copy, Debug)]
pub struct Mark {
    /// What it is ("panel open", "key in a panel", "bar first frame", …).
    pub what: &'static str,
    /// The marker's own number for it (which output's bar, …).
    pub tag: u64,
    /// When the input came (a key's own time, the sender's start).
    pub input: Instant,
    /// When the logic thread's update for it ran.
    pub update: Instant,
}

/// A marked change on screen, as the compositor said (`on_lit`).
#[derive(Clone, Debug)]
pub struct Lit {
    /// Which surface (`Client::set_name`).
    pub surface: String,
    pub mark: Mark,
    /// When it was committed to the render thread, and when its frame's present returned.
    pub commit: Instant,
    pub swap: Instant,
    /// When it turned to light; none: the compositor never showed it (discarded).
    pub presented: Option<Instant>,
}

/// What every marked change's answer is handed to (`on_lit`), on the render thread.
static ON_LIT: std::sync::OnceLock<fn(&Lit)> = std::sync::OnceLock::new();

/// Sets what is told when a marked change reaches the screen (once; later calls are ignored).
/// It runs on the render thread: it must be quick (an atomic, a channel send).
pub fn on_lit(f: fn(&Lit)) {
    let _ = ON_LIT.set(f);
}

/// The most marks waiting for a frame: inputs come at human rates, so more means nothing is
/// drawn for them.
const MARKS: usize = 16;

/// How long a mark whose commit changed nothing on screen waits for the next frame shown
/// (the input's change may come a turn later); past this it is let go unmeasured.
const MARK_KEEP: Duration = Duration::from_millis(500);

/// How often a render thread with frames watched and nothing to draw reads its queue for the
/// compositor's answer (`wp_presentation_feedback`, which comes within a refresh or two): a
/// thread parked on its inbox does not see its queue.
const LIT_POLL: Duration = Duration::from_millis(8);

/// A watched frame's answer is given up on after this long (the compositor never said).
const LIT_WITHIN: Duration = Duration::from_secs(2);

/// A frame presented with marks, waiting for the compositor's answer.
struct Watched {
    seq: u64,
    marks: Vec<(Mark, Instant)>,
    swap: Instant,
}

impl<'a> Frame<'a> {
    /// The frame drawn by the CPU (only when the sink asked for pixels; else one pixel).
    pub fn pixmap(&self) -> &'a Pixmap {
        self.comp.pixmap()
    }

    /// What a layer of the draw list shows (its text, picture, ring or shape).
    pub fn content(&self, id: LayerId) -> Option<&'a Content> {
        self.comp.content(id)
    }

    /// The target's size, in pixels.
    pub fn size(&self) -> (u32, u32) {
        self.comp.size()
    }
}

/// Puts frames on screen (on Wayland: copy damage into the free shm buffer, attach, damage,
/// commit).
pub trait Sink: Send + 'static {
    /// Returns whether the frame reached the screen. A frame not shown (no buffer free) is
    /// owed: the thread presents again, damage or not, until one is, so a last frame (a layer
    /// gone, its blur with it) is never lost because nothing changed after it.
    fn present(&mut self, frame: Frame<'_>) -> bool;
    /// Whether frames are wanted drawn by the CPU ([`Frame::pixmap`]). A sink that draws the
    /// draw list itself (on the GPU) says no; asked before every frame, so it may change its
    /// mind (a GPU that failed hands back to the CPU, which then draws everything again).
    fn pixels(&mut self) -> bool {
        true
    }
    /// Commits the surface without a new picture, so state set on it elsewhere (an input
    /// region, a size, a blur region) takes effect. Only the render thread commits a surface it
    /// owns; this is how other changes reach the screen.
    fn commit(&mut self) {}

    /// Sets the surface's place ([`crate::Place`]) without committing it: the next commit
    /// (the frame's present, or `commit`) carries it.
    fn place(&mut self, _place: crate::Place) {}

    /// Commits the surface with a pixel of damage and no new picture (`Client::toucher`): a
    /// compositor that repaints only for damage repaints what lies under or over it.
    fn touch(&mut self) {
        self.commit();
    }
    /// Frames are `width` × `height` from now on (the surface was resized).
    fn resize(&mut self, _width: u32, _height: u32) {}

    /// Whether it can say when a frame reaches the screen ([`Frame::watch`], `lit`).
    fn can_watch(&mut self) -> bool {
        false
    }

    /// The watched frames the compositor has answered for since last asked, without waiting:
    /// each one's number and when it lit (none: discarded).
    fn lit(&mut self, _out: &mut Vec<(u64, Option<Instant>)>) {}
}

#[derive(Default)]
struct Inbox {
    ops: Vec<Op>,
    quit: bool,
    /// A commit was asked for (`Client::commit_surface`).
    commit: bool,
    /// The surface's new size (`Client::resize`).
    resize: Option<(u32, u32)>,
    /// Where the surface goes with the next frame ([`crate::Place`]): the newest committed.
    place: Option<crate::Place>,
    /// Everything to be drawn again (`Client::redraw_all`).
    redraw: bool,
    /// Nothing more is taken: the thread ended (a panic) or stopped draining (`MAX_PENDING`).
    refused: bool,
    /// A frame asked for with nothing committed (`Client::waker`: a driver's source has news).
    wake: bool,
    /// A commit with damage asked for (`Client::toucher`).
    touch: bool,
    /// Told to end with `quit`: the thread may stay for the next surface (`release`).
    keep: bool,
    /// The surface is let go: the thread drew it for the last time and dropped it.
    over: bool,
    /// Run once the surface is let go (`RenderThread::release`).
    then: Option<Box<dyn FnOnce() + Send>>,
    /// Changes measured to the screen, with when each was marked (`Client::mark`): taken with
    /// the next frame's commits.
    marks: Vec<(Mark, Instant)>,
}

/// The most operations waiting for the render thread. A thread that drains its inbox takes
/// everything at each frame (a few thousand at most, a Settings page's first commit); one that
/// stopped (stuck in its driver or its compositor) would grow it without end. Past this the
/// queue is let go and the thread told to end; its host starts it again with a fresh view
/// (`Client::alive`), since a scene missing some of its operations cannot be drawn right.
const MAX_PENDING: usize = 1 << 18;

struct Shared {
    inbox: Mutex<Inbox>,
    wake: Condvar,
    frames: AtomicU64,
    /// Its drawing is over: let go of, or ended on its own (a panic, or told to by
    /// `MAX_PENDING`).
    ended: AtomicBool,
    /// Signalled when the surface is let go (`Inbox::over`).
    gone: Condvar,
    /// What the thread is doing now (a [`Doing`]), and when it last made progress (left its
    /// park or finished a turn: nanoseconds on [`now_ns`]'s clock), for the watchdog
    /// ([`stuck`]). Set by the thread with a store each, read by the checker.
    doing: AtomicU8,
    since: AtomicU64,
    /// Which surface, for the watchdog's log (`Client::set_name`).
    name: Mutex<String>,
}

impl Shared {
    /// Takes no more operations, and lets go of those waiting.
    fn refuse(inbox: &mut Inbox) {
        inbox.refused = true;
        inbox.ops = Vec::new();
    }

    /// The thread made progress (a turn done, or woken from its park with work).
    fn moved(&self) {
        self.since.store(now_ns(), Ordering::Relaxed);
    }

    /// The thread now does `d` (after `moved`, so a checker that sees it sees that time too).
    fn doing(&self, d: Doing) {
        self.doing.store(d as u8, Ordering::Release);
    }
}

/// What a render thread is doing, for the watchdog ([`stuck`]): parked with nothing owed, or
/// one of the steps of a frame it owes its surface.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
enum Doing {
    /// Nothing owed: parked until a commit or a wake.
    Parked = 0,
    /// Handed its surface, not drawing it yet (its thread being created, its scene made).
    Starting,
    /// Waiting for the compositor's go-ahead (the last frame's callback, a free buffer):
    /// `FRAME_WAIT` at most each.
    Waiting,
    /// Applying what was committed and drawing the frame.
    Drawing,
    /// Putting the frame on screen (the GPU's swap, or the copy into a buffer and its commit).
    Presenting,
    /// Committing the surface without a new picture.
    Committing,
    /// Between a driver's steps, waiting about a refresh for the next.
    Resting,
    /// Letting go of its surface and GPU context.
    Ending,
}

impl Doing {
    fn from(v: u8) -> Doing {
        [
            Doing::Parked,
            Doing::Starting,
            Doing::Waiting,
            Doing::Drawing,
            Doing::Presenting,
            Doing::Committing,
            Doing::Resting,
            Doing::Ending,
        ]
        .get(usize::from(v))
        .copied()
        .unwrap_or(Doing::Drawing)
    }

    /// For the watchdog's log: "… has been presenting a frame for 6.0 s".
    fn words(self) -> &'static str {
        match self {
            Doing::Parked => "parked",
            Doing::Starting => "starting",
            Doing::Waiting => "waiting for the compositor",
            Doing::Drawing => "drawing a frame",
            Doing::Presenting => "presenting a frame",
            Doing::Committing => "committing its surface",
            Doing::Resting => "resting between a driver's steps",
            Doing::Ending => "letting go of its surface",
        }
    }
}

/// Nanoseconds since this clock's first use (monotonic): the render threads' progress
/// stamps, one atomic each.
fn now_ns() -> u64 {
    static EPOCH: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
    EPOCH.elapsed().as_nanos() as u64
}

/// How long a render thread may owe its surface a frame without making progress before the
/// watchdog calls it stuck: five times the longest a frame waits for the compositor, so a
/// surface the compositor stopped answering (a wait, then a frame anyway) never counts.
pub const STUCK_AFTER: Duration = Duration::from_secs(5 * crate::wayland::FRAME_WAIT.as_secs());

/// Every render thread made by [`spawn`] (pruned as they end): what the watchdog asks.
static LIVE: Mutex<Vec<Weak<Shared>>> = Mutex::new(Vec::new());

/// A render thread that owes its surface a frame and has made no progress for longer than
/// [`STUCK_AFTER`] ([`stuck`]).
#[derive(Clone, Debug)]
pub struct Stuck {
    /// Which surface (`Client::set_name`; "a surface" if it was never named).
    pub surface: String,
    /// What it was doing: "presenting a frame", "waiting for the compositor", …
    pub doing: &'static str,
    /// How long since it last made progress.
    pub since: Duration,
}

/// The render threads that are stuck. Each one is either parked with nothing owed, or made
/// progress (a turn of its loop: a frame presented, a commit, a driver's step) within
/// [`STUCK_AFTER`], or it is listed here. As Android's Watchdog checks every thread that must
/// progress, not only the one that pings: a render thread hung in its driver freezes its
/// surface while the update loop still turns (cosmic-panel#608: a panel frozen but alive).
/// One lock for the list, then two atomic loads per thread.
pub fn stuck() -> Vec<Stuck> {
    let now = now_ns();
    let mut live = lock(&LIVE);
    live.retain(|w| {
        w.upgrade()
            .is_some_and(|s| !s.ended.load(Ordering::Acquire))
    });
    live.iter()
        .filter_map(Weak::upgrade)
        .filter_map(|s| {
            let doing = Doing::from(s.doing.load(Ordering::Acquire));
            if doing == Doing::Parked {
                return None;
            }
            let since = Duration::from_nanos(now.saturating_sub(s.since.load(Ordering::Relaxed)));
            (since > STUCK_AFTER).then(|| Stuck {
                surface: {
                    let n = lock(&s.name);
                    if n.is_empty() {
                        "a surface".into()
                    } else {
                        n.clone()
                    }
                },
                doing: doing.words(),
                since,
            })
        })
        .collect()
}

/// `kestrel preview stall-render` (the rig, devtools builds): the next frame any render thread
/// presents blocks there for good, as a thread hung in its driver would, so the rig can prove
/// the watchdog names it and systemd starts the process again.
#[cfg(feature = "devtools")]
static STALL: AtomicBool = AtomicBool::new(false);

/// Blocks the next frame any render thread presents, for good (devtools builds only).
#[cfg(feature = "devtools")]
pub fn stall_next_present() {
    STALL.store(true, Ordering::Relaxed);
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

thread_local! {
    /// The render threads this thread has news for while it defers their wakes
    /// (`deferred_wakes`); None: each is woken at once.
    static DEFERRED: std::cell::RefCell<Option<Vec<Arc<Shared>>>> =
        const { std::cell::RefCell::new(None) };
}

/// Wakes the render thread of `shared`, now or, inside `deferred_wakes` on this thread, when
/// that ends (once, however many times it was asked).
fn wake(shared: &Arc<Shared>) {
    let deferred = DEFERRED.with(|d| {
        let mut d = d.borrow_mut();
        let Some(list) = d.as_mut() else {
            return false;
        };
        if !list.iter().any(|s| Arc::ptr_eq(s, shared)) {
            list.push(shared.clone());
        }
        true
    });
    if !deferred {
        shared.wake.notify_one();
    }
}

/// Runs `f` with the wakes of the render threads it commits to (`Client::commit`, `resize`,
/// `redraw_all`, `commit_surface` and the functions they hand out) held until it returns,
/// then wakes each once. What is committed is queued as before; only the wake waits.
///
/// For the logic thread's turn: on a machine with no idle CPU, the scheduler puts a woken
/// render thread on the waker's own CPU (wake-affine), and once the waker has used its slice
/// the wakee, with the same weight and slice and an earlier deadline, preempts it (EEVDF). A
/// sync that commits to the bar and a panel then waited for both frames to be drawn before
/// committing the rest, and the journal showed the update off the CPU. Woken at the end, the
/// render threads run when the logic thread is about to wait anyway, and every surface's
/// changes of one turn reach their threads together (as Chromium commits to its compositor
/// thread once per frame, and GPUI marks windows dirty and draws once). Nested calls defer
/// to the outermost; a panic in `f` still wakes them.
pub fn deferred_wakes<R>(f: impl FnOnce() -> R) -> R {
    struct Flush(bool);
    impl Drop for Flush {
        fn drop(&mut self) {
            if !self.0 {
                return;
            }
            let woken = DEFERRED.with(|d| d.borrow_mut().take());
            for s in woken.into_iter().flatten() {
                s.wake.notify_one();
            }
        }
    }
    let outermost = DEFERRED.with(|d| {
        let mut d = d.borrow_mut();
        d.is_none() && d.replace(Vec::new()).is_none()
    });
    let _flush = Flush(outermost);
    f()
}

/// The logic side: builds and commits transactions, reads back what is on screen.
pub struct Client {
    shared: Arc<Shared>,
    ids: Ids,
}

impl Client {
    pub fn create(
        &mut self,
        tx: &mut Transaction,
        parent: Option<LayerId>,
        content: Content,
    ) -> LayerId {
        self.ids.create(tx, parent, content)
    }

    pub fn remove(&mut self, tx: &mut Transaction, id: LayerId) {
        self.ids.remove(tx, id);
    }

    /// Hands `tx` to the render thread, which shows all of it on one frame.
    pub fn commit(&self, tx: Transaction) {
        self.commit_marked(tx, None);
    }

    /// `commit`, measuring `mark` to the screen with it (`mark`); a transaction that changes
    /// nothing lets the mark go unmeasured.
    pub fn commit_marked(&self, mut tx: Transaction, mark: Option<Mark>) {
        if tx.is_empty() {
            return;
        }
        let mut inbox = lock(&self.shared.inbox);
        if inbox.refused {
            return;
        }
        if let Some(m) = mark {
            if inbox.marks.len() >= MARKS {
                inbox.marks.remove(0);
            }
            inbox.marks.push((m, Instant::now()));
        }
        inbox.ops.append(&mut tx.ops);
        if let Some(p) = tx.place {
            inbox.place = Some(p);
        }
        if inbox.ops.len() > MAX_PENDING {
            log::error!(
                "render thread: {} operations waiting, it stopped drawing; ended to start again",
                inbox.ops.len()
            );
            Shared::refuse(&mut inbox);
            inbox.quit = true;
        }
        drop(inbox);
        wake(&self.shared);
    }

    /// Whether the render thread still runs. One that ended on its own (a panic while drawing,
    /// or told to end after it stopped draining: `MAX_PENDING`) draws nothing more and takes
    /// no more commits; its host starts another for the surface.
    pub fn alive(&self) -> bool {
        !self.shared.ended.load(Ordering::Acquire)
    }

    /// The surface is now `width` × `height` (a window the compositor resized): the thread
    /// draws at that size from its next frame, all of it, with no new thread.
    pub fn resize(&self, width: u32, height: u32) {
        lock(&self.shared.inbox).resize = Some((width, height));
        wake(&self.shared);
    }

    /// Asks the render thread to draw all of its surface again (the fonts changed).
    pub fn redraw_all(&self) {
        lock(&self.shared.inbox).redraw = true;
        wake(&self.shared);
    }

    /// Asks the render thread to commit its surface (state set on it elsewhere waits for a
    /// commit). Done with the next frame, or on its own if nothing is drawn.
    pub fn commit_surface(&self) {
        lock(&self.shared.inbox).commit = true;
        wake(&self.shared);
    }

    /// [`Client::commit_surface`] as a function of its own, for whoever changes the surface's
    /// state elsewhere to call the moment it does (no round trip through the logic side).
    pub fn committer(&self) -> impl Fn() + Send + Sync + 'static {
        let shared = self.shared.clone();
        move || {
            lock(&shared.inbox).commit = true;
            wake(&shared);
        }
    }

    /// A commit of the surface with a pixel of damage and nothing drawn, as a function of its
    /// own, for another thread to call each time it commits a surface under this one that the
    /// compositor repaints only for this one's damage (Hyprland's lock screen: it repaints when
    /// the lock surface commits damage, never for its subsurfaces: `lock::live`). A frame drawn
    /// meanwhile carries it.
    pub fn toucher(&self) -> impl Fn() + Send + Sync + 'static {
        let shared = self.shared.clone();
        move || {
            lock(&shared.inbox).touch = true;
            wake(&shared);
        }
    }

    /// A frame without a commit, as a function of its own for whatever feeds a [`Driver`]
    /// (`Op::Drive`) to call when it has news: a thread parked with its drivers at rest steps
    /// them again. Cheap when the thread is running anyway.
    ///
    /// [`Driver`]: crate::Driver
    pub fn waker(&self) -> impl Fn() + Send + Sync + 'static {
        let shared = self.shared.clone();
        move || {
            lock(&shared.inbox).wake = true;
            wake(&shared);
        }
    }

    /// Frames presented so far.
    pub fn frames(&self) -> u64 {
        self.shared.frames.load(Ordering::Relaxed)
    }

    /// Names the surface this thread draws, for the watchdog's log ([`stuck`]).
    pub fn set_name(&self, name: impl Into<String>) {
        *lock(&self.shared.name) = name.into();
    }

    /// Measures what is committed next to the screen: the frame that shows it asks the
    /// compositor when it lit, and [`on_lit`]'s function hears ([`Lit`]). A mark whose commit
    /// changes nothing on screen goes with that frame unmeasured.
    pub fn mark(&self, mark: Mark) {
        let mut inbox = lock(&self.shared.inbox);
        if inbox.marks.len() >= MARKS {
            inbox.marks.remove(0);
        }
        inbox.marks.push((mark, Instant::now()));
    }
}

/// Owns a surface's drawing on a render thread. Dropped, it stops drawing the surface and waits
/// until the thread let go of it (for a surface taken over next); `release` does not wait.
pub struct RenderThread {
    shared: Arc<Shared>,
    /// Ends its clock's wait for the compositor (`FrameClock::interrupter`).
    interrupt: Option<Box<dyn Fn() + Send + Sync>>,
    /// Let go of with `release`: dropping it waits for nothing.
    released: bool,
}

impl RenderThread {
    /// Tells the thread to stop drawing the surface (`keep`: and stay for the next one),
    /// cutting its wait for the compositor short (a thread waiting for a frame callback that a
    /// closing surface never gets).
    fn stop(&self, keep: bool, then: Option<Box<dyn FnOnce() + Send>>) {
        let mut inbox = lock(&self.shared.inbox);
        inbox.quit = true;
        inbox.keep = keep;
        if let Some(then) = then {
            if inbox.over {
                // Already let go (the thread ended on its own): run where it cannot hold up
                // the caller.
                drop(crate::starter::start("kestrel-reap", then));
            } else {
                inbox.then = Some(then);
            }
        }
        drop(inbox);
        self.shared.wake.notify_one();
        if let Some(i) = &self.interrupt {
            i();
        }
    }

    /// Stops drawing the surface without waiting for it here: the thread lets go of the surface
    /// and its GPU context on its own (the driver can block for milliseconds doing that: a
    /// panel's close held the UI thread ~9 ms, 2026-11-23), runs `then` once it has, and stays
    /// for the next surface if no other thread is kept (see the module's comment). For a
    /// surface that is gone (its lease keeps it alive until the thread lets go); a surface
    /// another thread takes over next must be dropped instead, which waits.
    pub fn release(mut self, then: impl FnOnce() + Send + 'static) {
        self.stop(true, Some(Box::new(then)));
        self.released = true;
    }
}

impl Drop for RenderThread {
    fn drop(&mut self) {
        if self.released {
            return;
        }
        self.stop(false, None);
        // Waited for here: its surface is taken over next (`release` does not wait).
        let mut inbox = lock(&self.shared.inbox);
        while !inbox.over {
            inbox = self
                .shared
                .gone
                .wait(inbox)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// Called first on every render thread, before it draws (the shell raises the thread's
/// scheduling priority there).
static ON_START: std::sync::OnceLock<fn()> = std::sync::OnceLock::new();

/// Sets what every render thread calls as it starts (once; later calls are ignored).
pub fn on_thread_start(f: fn()) {
    let _ = ON_START.set(f);
}

/// What a thread that draws calls first (`on_thread_start`): the render threads and the live
/// wallpapers' (`live::Live`).
pub(crate) fn thread_started() {
    if let Some(f) = ON_START.get() {
        f();
    }
}

/// Called on a thread right before it makes a GL context (the shell waits there until the
/// thread's raised priority is in place, so the driver threads Mesa makes with the context
/// start at that level: Linux copies a thread's nice into the threads it creates).
static ON_CONTEXT: std::sync::OnceLock<fn()> = std::sync::OnceLock::new();

/// Sets what a thread calls before it makes a GL context (once; later calls are ignored).
pub fn on_context(f: fn()) {
    let _ = ON_CONTEXT.set(f);
}

/// What a thread calls right before it makes a GL context (`on_context`).
pub(crate) fn making_context() {
    if let Some(f) = ON_CONTEXT.get() {
        f();
    }
}

/// Marks a surface's drawing over when dropped (after its clock and sink: the surface let go):
/// what was queued for it is let go, nothing more is taken, whoever waits for it is told, and
/// what `release` asked for runs.
struct Ended(Arc<Shared>);

impl Drop for Ended {
    fn drop(&mut self) {
        let then = {
            let mut inbox = lock(&self.0.inbox);
            Shared::refuse(&mut inbox);
            inbox.over = true;
            inbox.then.take()
        };
        self.0.ended.store(true, Ordering::Release);
        self.0.gone.notify_all();
        if let Some(then) = then {
            then();
        }
    }
}

/// A surface for a render thread to draw. Its fields go in this order (the clock and sink
/// before `ended`), so a job dropped undrawn (its thread could not be created) lets go of the
/// surface before it says so.
struct Job {
    shared: Arc<Shared>,
    size: (u32, u32),
    clock: Box<dyn FrameClock>,
    sink: Box<dyn Sink>,
    ended: Ended,
}

/// Where the render thread kept for the next surface waits (`dock`).
struct Dock {
    next: Mutex<Next>,
    came: Condvar,
}

enum Next {
    Waiting,
    Draw(Job),
    /// Memory is short: the kept thread ends (`forget_kept_thread`).
    End,
}

/// The render thread kept for the next surface, at most one: a panel, a banner, the pop-up and
/// a Settings window rarely open at once, and each kept thread holds its font system and its
/// stack.
static KEPT: Mutex<Option<Arc<Dock>>> = Mutex::new(None);

/// This thread, its surface let go, waits to be handed the next (parked with no timeout: no
/// wakeups while kept). None: another thread is already kept, or it is told to end.
fn dock() -> Option<Job> {
    let dock = Arc::new(Dock {
        next: Mutex::new(Next::Waiting),
        came: Condvar::new(),
    });
    {
        let mut kept = lock(&KEPT);
        if kept.is_some() {
            return None;
        }
        *kept = Some(dock.clone());
    }
    let mut next = lock(&dock.next);
    loop {
        match std::mem::replace(&mut *next, Next::Waiting) {
            Next::Waiting => {
                next = dock.came.wait(next).unwrap_or_else(PoisonError::into_inner);
            }
            Next::Draw(job) => return Some(job),
            Next::End => return None,
        }
    }
}

/// The kept render thread ends (memory is short: its font system goes with it); the next
/// surface starts a thread of its own.
pub fn forget_kept_thread() {
    if let Some(dock) = lock(&KEPT).take() {
        *lock(&dock.next) = Next::End;
        dock.came.notify_one();
    }
}

/// A render thread: draws each surface it is handed until told to stop, then waits for the
/// next one if it is kept (`dock`).
fn host(mut job: Job) {
    thread_started();
    loop {
        let Job {
            shared,
            size: (w, h),
            mut clock,
            mut sink,
            ended,
        } = job;
        let keep = match Compositor::new(w, h) {
            Some(mut comp) => {
                // A panic while shaping, rasterising or presenting ends this surface's
                // drawing and this thread: its scene, clock and sink go (the surface and GPU
                // context let go), what was queued for it is let go and nothing more is taken
                // (before, the frozen surface's queue grew for as long as the shell ran), and
                // the host sees it ended and starts the surface again (`Client::alive`).
                let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    run(&shared, &mut comp, &mut *clock, &mut *sink);
                }));
                shared.moved();
                shared.doing(Doing::Ending);
                if let Err(e) = &ran {
                    let why = e
                        .downcast_ref::<&str>()
                        .map(|s| (*s).to_string())
                        .or_else(|| e.downcast_ref::<String>().cloned())
                        .unwrap_or_else(|| "unknown error".into());
                    log::error!("render thread ended by a panic: {why}");
                }
                // The scene first, then the surface, so the pictures its layers held are let
                // go before the surface hands its GPU context back (`Renderer::forget_scene`
                // deletes those no one else holds; with the surface first it kept them all).
                drop(comp);
                ran.is_ok() && lock(&shared.inbox).keep
            }
            None => false,
        };
        drop(clock);
        drop(sink);
        drop(ended);
        drop(shared);
        if !keep {
            return;
        }
        match dock() {
            Some(next) => job = next,
            None => return,
        }
    }
}

/// Starts drawing a `width` × `height` scene, paced by `clock`, presenting to `sink`, on the
/// render thread kept from a surface let go if there is one, else on a new one.
pub fn spawn(
    width: u32,
    height: u32,
    clock: impl FrameClock,
    sink: impl Sink,
) -> std::io::Result<(Client, RenderThread)> {
    if !Compositor::fits(width, height) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "bad scene size",
        ));
    }
    let shared = Arc::new(Shared {
        inbox: Mutex::new(Inbox::default()),
        wake: Condvar::new(),
        frames: AtomicU64::new(0),
        ended: AtomicBool::new(false),
        gone: Condvar::new(),
        // Owes its first frame from now (a thread never created is counted too).
        doing: AtomicU8::new(Doing::Starting as u8),
        since: AtomicU64::new(now_ns()),
        name: Mutex::new(String::new()),
    });
    {
        let mut live = lock(&LIVE);
        // Pruned here too: a process with no watchdog never asks (`stuck`).
        live.retain(|w| w.strong_count() > 0);
        live.push(Arc::downgrade(&shared));
    }
    let interrupt = clock.interrupter();
    let job = Job {
        shared: shared.clone(),
        size: (width, height),
        clock: Box::new(clock),
        sink: Box::new(sink),
        // Over however its drawing goes: run to its end, unwound by a panic, or never started
        // (its thread not created: the job dropped by the starter): the host sees it and
        // starts the surface again.
        ended: Ended(shared.clone()),
    };
    let kept = lock(&KEPT).take();
    match kept {
        Some(dock) => {
            *lock(&dock.next) = Next::Draw(job);
            dock.came.notify_one();
        }
        // Created by the starter, not here: creating a thread on the UI thread waited for any
        // library being loaded meanwhile (`starter`).
        None => drop(crate::starter::start("kestrel-render", move || host(job))),
    }
    Ok((
        Client {
            shared: shared.clone(),
            ids: Ids::new(),
        },
        RenderThread {
            shared,
            interrupt,
            released: false,
        },
    ))
}

/// Milliseconds since the trace's clock started (its first use): every trace line carries it, so
/// steps on different threads line up (a panel asked for, configured, first presented).
pub fn trace_ms() -> f64 {
    static START: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
    START.elapsed().as_secs_f64() * 1e3
}

/// Whether every frame is logged (`KESTREL_TRACE=1`): its size, how long since the frame before
/// (or that it is the first after a rest), how long drawing it took and how much changed. What
/// "no lag" is checked with: a panel's open-to-screen time.
pub fn tracing() -> bool {
    static ON: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var_os("KESTREL_TRACE").is_some());
    *ON
}

/// Draws one surface until told to stop (`Inbox::quit`); its owner lets go of the scene and the
/// surface (`host`).
fn run(
    shared: &Arc<Shared>,
    comp: &mut Compositor,
    clock: &mut dyn FrameClock,
    sink: &mut dyn Sink,
) {
    let mut spare: Vec<Op> = Vec::new();
    // What marks drawn here call when they change (`Content::Ink`): a frame, as a driver's
    // source asks for one (`Client::waker`).
    let waker: Arc<dyn Fn() + Send + Sync> = {
        let shared = shared.clone();
        Arc::new(move || {
            lock(&shared.inbox).wake = true;
            wake(&shared);
        })
    };
    // The trace's last presented frame, and whether the thread rested since.
    let mut last: Option<Instant> = None;
    let mut rested = true;
    let mut commit;
    let mut touch;
    // The last frame drawn did not reach the screen (see `Sink::present`).
    let mut owed = false;
    // The CPU drew the last frame (its pixels are kept until the sink stops wanting them).
    let mut pixels = true;
    // Marks taken with the commits of the frame being drawn, the frames presented with marks
    // that wait for the compositor's answer, its answers, and the last frame watched.
    let mut latched: Vec<(Mark, Instant)> = Vec::new();
    let mut watched: Vec<Watched> = Vec::new();
    let mut answers: Vec<(u64, Option<Instant>)> = Vec::new();
    let mut seq = 0u64;
    loop {
        // A turn done (or the first begun): the watchdog's proof of progress (`stuck`).
        shared.moved();
        if !watched.is_empty() {
            settle(shared, sink, &mut watched, &mut answers);
        }
        // Parked until there is something to draw (no timeout: no wakeups while idle; while
        // frames are watched, the queue is read every `LIT_POLL` for their answers).
        {
            let mut inbox = lock(&shared.inbox);
            let mut parked = false;
            while inbox.ops.is_empty()
                && !inbox.quit
                && !inbox.commit
                && !inbox.redraw
                && inbox.resize.is_none()
                && inbox.place.is_none()
                && !inbox.wake
                && !inbox.touch
                && !comp.busy()
                && !owed
            {
                if !parked {
                    shared.doing(Doing::Parked);
                }
                parked = true;
                if watched.is_empty() {
                    inbox = shared
                        .wake
                        .wait(inbox)
                        .unwrap_or_else(PoisonError::into_inner);
                } else {
                    inbox = shared
                        .wake
                        .wait_timeout(inbox, LIT_POLL)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0;
                    // Read without the inbox held: a commit never waits for the queue.
                    drop(inbox);
                    settle(shared, sink, &mut watched, &mut answers);
                    inbox = lock(&shared.inbox);
                }
            }
            inbox.wake = false;
            if parked {
                rested = true;
                // Owes a frame from now.
                shared.moved();
            }
            if inbox.quit {
                drop(inbox);
                return;
            }
        }
        // Then the frame: the compositor's go-ahead for it first (the last frame's callback),
        // and only then what was committed, everything committed up to now, so a change made
        // while the thread waited is in this frame, not the next one (latched as late as
        // possible, as Mutter's frame clock and Android's Choreographer run the frame's updates
        // after the vsync, not before the wait). The time is when this frame will be shown:
        // drivers are stepped to it.
        shared.doing(Doing::Waiting);
        let time = clock.next_frame();
        shared.doing(Doing::Drawing);
        // Only taken under the lock: the resize itself (a new pixmap, mask and shm buffers:
        // allocations and syscalls) is done after it is let go, so a commit from the logic
        // thread never waits for it (the lock is held for swaps and copies only).
        let (redraw, resize, place) = {
            let mut inbox = lock(&shared.inbox);
            if inbox.quit {
                drop(inbox);
                return;
            }
            std::mem::swap(&mut inbox.ops, &mut spare);
            latched.append(&mut inbox.marks);
            commit = std::mem::take(&mut inbox.commit);
            touch = std::mem::take(&mut inbox.touch);
            (
                std::mem::take(&mut inbox.redraw),
                inbox.resize.take(),
                inbox.place.take(),
            )
        };
        if redraw {
            comp.redraw_all();
        }
        if let Some((w, h)) = resize
            && comp.resize(w, h)
        {
            sink.resize(w, h);
        }
        // A place's size after the compositor's: it is the newer (the compositor's configure
        // follows it).
        if let Some(p) = place
            && p.size != comp.size()
            && comp.resize(p.size.0, p.size.1)
        {
            sink.resize(p.size.0, p.size.1);
        }
        for op in &spare {
            match op {
                Op::Create {
                    content: Content::Ink(ink),
                    ..
                }
                | Op::Content(_, Content::Ink(ink)) => ink.attach(waker.clone()),
                // A window's live picture wakes this thread when a new one is published.
                Op::Create {
                    content: Content::Frame(live),
                    ..
                }
                | Op::Content(_, Content::Frame(live)) => live.attach(waker.clone()),
                _ => {}
            }
        }
        comp.apply(spare.drain(..));
        let started = Instant::now();
        // KESTREL_GPU_CHECK: the CPU draws every frame too, for the GPU's to be compared with.
        let gpu = !sink.pixels();
        let wanted = !gpu || crate::gpu::checking();
        if pixels && !wanted {
            // The GPU draws from now on: the whole surface, at once.
            comp.release_pixels();
            comp.invalidate();
        }
        pixels = wanted;
        if comp.frame_for(time, pixels) || owed {
            let drawn = started.elapsed();
            shared.doing(Doing::Presenting);
            #[cfg(feature = "devtools")]
            if STALL.swap(false, Ordering::Relaxed) {
                log::warn!("render thread: blocked in its present for good (preview stall-render)");
                loop {
                    std::thread::park();
                }
            }
            // A frame that carries a marked change asks when it lit (`settle`); so does every
            // frame after it until it is answered, since a frame the compositor discards (a
            // newer one came before the screen refreshed) hands its marks to the next.
            let watch = ((!latched.is_empty() || !watched.is_empty())
                && ON_LIT.get().is_some()
                && sink.can_watch())
            .then(|| {
                seq += 1;
                seq
            });
            // A present commits too: it carries whatever state is pending, the place among it.
            if let Some(p) = place {
                sink.place(p);
            }
            owed = !sink.present(Frame {
                damage: comp.damage(),
                draw_list: comp.draw_list(),
                time,
                watch,
                comp,
            });
            shared.frames.fetch_add(1, Ordering::Relaxed);
            // Not shown: its marks wait for the frame that is (owed, drawn next).
            if !owed {
                match watch {
                    Some(seq) => watched.push(Watched {
                        seq,
                        marks: std::mem::take(&mut latched),
                        swap: Instant::now(),
                    }),
                    None => latched.clear(),
                }
            }
            if tracing() {
                let changed: i64 = comp
                    .damage()
                    .iter()
                    .map(|d| i64::from(d.x1 - d.x0) * i64::from(d.y1 - d.y0))
                    .sum();
                let since = match last {
                    Some(t) if !rested => format!("{:.1} ms", (started - t).as_secs_f64() * 1e3),
                    _ => "first".into(),
                };
                let (w, h) = comp.size();
                // On the GPU the drawing is in the present: counted to its end.
                let drawn = if gpu { started.elapsed() } else { drawn };
                // Where: the box around what changed (what keeps a surface busy).
                let at = comp.damage().iter().fold(Px::EMPTY, |a, d| a.union(d));
                log::info!(
                    "{:.1} frame {w}x{h}{}: after {since}, drawn {:.2} ms, {changed} px changed in {},{} {}x{}",
                    trace_ms(),
                    if gpu { " (gpu)" } else { "" },
                    drawn.as_secs_f64() * 1e3,
                    at.x0,
                    at.y0,
                    at.width(),
                    at.height(),
                );
            }
            last = Some(started);
            rested = false;
        } else {
            // Nothing on screen changed (a press whose look is the same): its marks wait for
            // the next frame shown, the input's change coming a turn later (a workspace
            // switched by the compositor's event), but not for long.
            latched.retain(|(m, _)| m.update.elapsed() < MARK_KEEP);
            shared.doing(Doing::Committing);
            if let Some(p) = place {
                sink.place(p);
            }
            if touch {
                sink.touch();
            } else if commit || place.is_some() {
                sink.commit();
            }
            // Nothing shown, and so no frame callback to wait for: still busy, the next frame
            // waits its turn rather than being drawn at once (`FrameClock::idle`).
            if comp.busy() {
                shared.doing(Doing::Resting);
                clock.idle();
            }
        }
    }
}

/// Takes the compositor's answers for the watched frames (`Sink::lit`) and tells each of their
/// marks to [`on_lit`]'s function; a frame not answered within `LIT_WITHIN` is let go.
fn settle(
    shared: &Shared,
    sink: &mut dyn Sink,
    watched: &mut Vec<Watched>,
    answers: &mut Vec<(u64, Option<Instant>)>,
) {
    sink.lit(answers);
    for (seq, presented) in answers.drain(..) {
        let Some(i) = watched.iter().position(|w| w.seq == seq) else {
            continue;
        };
        let mut w = watched.remove(i);
        // Discarded for a newer frame: its marks light with that one (watched too).
        if presented.is_none()
            && let Some(next) = watched.iter_mut().find(|n| n.seq > seq)
        {
            next.marks.append(&mut w.marks);
            continue;
        }
        if let Some(f) = ON_LIT.get() {
            let surface = lock(&shared.name).clone();
            for (mark, commit) in w.marks {
                f(&Lit {
                    surface: surface.clone(),
                    mark,
                    commit,
                    swap: w.swap,
                    presented,
                });
            }
        }
    }
    let now = Instant::now();
    watched.retain(|w| {
        let keep = now.duration_since(w.swap) < LIT_WITHIN;
        if !keep && tracing() {
            log::info!(
                "{:.1} lit: no answer from the compositor for a frame of {} ({})",
                trace_ms(),
                lock(&shared.name),
                w.marks.first().map_or("", |(m, _)| m.what)
            );
        }
        keep
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::Rect;
    use crate::scene::Prop;
    use std::time::Duration;

    /// A clock that never says a frame may be drawn until it is interrupted (a surface whose
    /// compositor stopped answering), or one that lets every frame through at once.
    struct Clock(Option<Arc<(Mutex<bool>, Condvar)>>);

    impl FrameClock for Clock {
        fn next_frame(&mut self) -> Instant {
            if let Some(gate) = &self.0 {
                let mut open = lock(&gate.0);
                while !*open {
                    open = gate.1.wait(open).unwrap_or_else(PoisonError::into_inner);
                }
            }
            Instant::now()
        }

        fn interrupter(&self) -> Option<Box<dyn Fn() + Send + Sync>> {
            let gate = self.0.clone()?;
            Some(Box::new(move || {
                *lock(&gate.0) = true;
                gate.1.notify_all();
            }))
        }
    }

    /// A sink that panics at its first frame (a bug in drawing), or shows every frame.
    struct Panicky(bool);

    impl Sink for Panicky {
        fn present(&mut self, _: Frame<'_>) -> bool {
            assert!(!self.0, "drawing went wrong");
            true
        }
    }

    fn wait_until(what: &str, f: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(5);
        while !f() {
            assert!(Instant::now() < end, "never: {what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// One test at a time hands surfaces to render threads: the kept thread is one for the
    /// process, and a test that spawns takes the one another test is checking.
    fn serial() -> MutexGuard<'static, ()> {
        static ONE: Mutex<()> = Mutex::new(());
        lock(&ONE)
    }

    fn a_layer(client: &mut Client) -> Transaction {
        let mut tx = Transaction::new();
        let r = client.create(&mut tx, None, Content::Rect);
        tx.frame(r, Rect::new(0.0, 0.0, 10.0, 10.0));
        tx
    }

    /// A thread that panics while drawing ends on its own (the process goes on), says so to
    /// its host, and takes no more commits: nothing grows for a surface nobody draws.
    #[test]
    fn a_render_thread_that_panics_ends_and_takes_nothing_more() {
        let _one = serial();
        let (mut client, thread) = spawn(40, 40, Clock(None), Panicky(true)).expect("thread");
        assert!(client.alive());
        let tx = a_layer(&mut client);
        client.commit(tx);
        wait_until("the thread ended", || !client.alive());
        for _ in 0..1000 {
            let tx = a_layer(&mut client);
            client.commit(tx);
        }
        let inbox = lock(&client.shared.inbox);
        assert!(inbox.refused);
        assert!(inbox.ops.is_empty() && inbox.ops.capacity() == 0);
        drop(inbox);
        // Its host lets it go at once (it has already ended).
        drop(thread);
    }

    /// A surface let go leaves its thread for the next: the next surface is drawn by the same
    /// thread, no thread created, and what `release` asked for ran there once the first was
    /// let go.
    #[test]
    fn a_released_render_thread_draws_the_next_surface() {
        let _one = serial();
        struct Shows(std::sync::mpsc::Sender<std::thread::ThreadId>);
        impl Sink for Shows {
            fn present(&mut self, _: Frame<'_>) -> bool {
                let _ = self.0.send(std::thread::current().id());
                true
            }
        }
        let wait = Duration::from_secs(5);
        let (shown, drawn) = std::sync::mpsc::channel();
        let (mut client, thread) = spawn(40, 40, Clock(None), Shows(shown.clone())).expect("one");
        let tx = a_layer(&mut client);
        client.commit(tx);
        let first = drawn.recv_timeout(wait).expect("the first surface drawn");
        let (done, ran) = std::sync::mpsc::channel();
        thread.release(move || {
            let _ = done.send(std::thread::current().id());
        });
        assert_eq!(ran.recv_timeout(wait).ok(), Some(first));
        assert!(!client.alive(), "the first surface takes nothing more");
        wait_until("the thread kept", || lock(&KEPT).is_some());
        while drawn.try_recv().is_ok() {}
        let (mut client, thread) = spawn(40, 40, Clock(None), Shows(shown)).expect("two");
        let tx = a_layer(&mut client);
        client.commit(tx);
        assert_eq!(drawn.recv_timeout(wait).ok(), Some(first));
        // Dropped: waits until the surface is let go, and the thread ends (not kept).
        drop(thread);
        assert!(!client.alive());
        assert!(lock(&KEPT).is_none());
    }

    /// What a surface's first frame costs on a new render thread and on the kept one: from
    /// `spawn` to its first frame shown, a hundred labels drawn by the CPU. A measurement, not
    /// a check: `cargo test --release -p kestrel-scene open_costs -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn open_costs() {
        let _one = serial();
        struct Shows(std::sync::mpsc::Sender<Instant>);
        impl Sink for Shows {
            fn present(&mut self, _: Frame<'_>) -> bool {
                let _ = self.0.send(Instant::now());
                true
            }
        }
        crate::text::register_fonts(
            &[
                include_bytes!("../../../assets/fonts/kestrel-Inter-Regular.ttf"),
                include_bytes!("../../../assets/fonts/kestrel-icons.ttf"),
            ],
            "kestrel Inter",
        );
        crate::text::wait_for_system_fonts();
        let open = |what: &str, round: usize, keep: bool| {
            let (shown, drawn) = std::sync::mpsc::channel();
            let t = Instant::now();
            let (mut client, thread) = spawn(400, 1500, Clock(None), Shows(shown)).expect("one");
            let mut tx = Transaction::new();
            for i in 0..100 {
                let run =
                    crate::text::TextRun::new(format!("Label {i} of round {round}"), 13.0, 500);
                let id = client.create(&mut tx, None, Content::Text(Arc::new(run)));
                tx.frame(id, Rect::new(0.0, i as f32 * 15.0, 300.0, 15.0));
                tx.color(id, [1.0; 4]);
            }
            client.commit(tx);
            let at = drawn.recv_timeout(Duration::from_secs(5)).expect("drawn");
            eprintln!("{what}: {:.3} ms", (at - t).as_secs_f64() * 1e3);
            if keep {
                thread.release(|| {});
                wait_until("kept", || lock(&KEPT).is_some());
            } else {
                drop(thread);
            }
        };
        open("warm-up", 0, false);
        for round in 1..4 {
            forget_kept_thread();
            open("new thread, new labels", round * 10, true);
            open("kept thread, new labels", round * 10 + 1, true);
            open("kept thread, same labels", round * 10 + 1, true);
            forget_kept_thread();
            open("new thread, same labels", round * 10 + 1, true);
        }
    }

    /// A thread that stopped draining (stuck waiting for a frame that never comes): the queue
    /// stops at `MAX_PENDING`, is let go, and the thread is told to end, so its host starts
    /// the surface again.
    #[test]
    fn a_stuck_render_thread_has_a_bounded_queue() {
        let _one = serial();
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let (mut client, thread) =
            spawn(40, 40, Clock(Some(gate.clone())), Panicky(false)).expect("thread");
        let mut tx = a_layer(&mut client);
        let id = client.create(&mut tx, None, Content::Rect);
        client.commit(tx);
        // Stuck in `next_frame` (changes are taken after the frame wait, so the first commit
        // waits in the inbox with the rest: the bound counts it too).
        let mut most = 0;
        for i in 0..MAX_PENDING / 256 + 2 {
            let mut tx = Transaction::new();
            for _ in 0..512 {
                tx.set(id, Prop::Opacity, (i % 2) as f32);
            }
            client.commit(tx);
            most = most.max(lock(&client.shared.inbox).ops.len());
        }
        assert!(most <= MAX_PENDING, "{most} waiting");
        {
            let inbox = lock(&client.shared.inbox);
            assert!(inbox.refused && inbox.quit && inbox.ops.is_empty());
        }
        // Let through: it sees it was told to end, and does.
        *lock(&gate.0) = true;
        gate.1.notify_all();
        wait_until("the thread ended", || !client.alive());
        drop(thread);
    }
}
