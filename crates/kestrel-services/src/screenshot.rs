//! Pictures of a screen, taken as grim takes them: `wlr-screencopy` (version 3) on a Wayland
//! connection of its own, into a shared-memory buffer. No `grim`, `hyprshot` or `slurp`
//! processes. Blocking: call off the UI thread. A scrolling capture (`scrolling`) copies a part
//! of the screen each time it changes and joins the pictures where their rows overlap
//! (`stitch`).

mod stitch;

use std::io::{Read, Seek};
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use wayland_client::protocol::{wl_buffer, wl_output, wl_registry, wl_shm, wl_shm_pool};
use wayland_client::{Connection, Dispatch, QueueHandle, WEnum};
use wayland_protocols_wlr::screencopy::v1::client::{
    zwlr_screencopy_frame_v1::{self as frame, ZwlrScreencopyFrameV1},
    zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1,
};

/// A picture of a screen: straight RGBA, opaque, `width` × `height` buffer pixels (the
/// screen's own resolution: logical size × scale).
#[derive(Clone)]
pub struct Shot {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Shot {
    /// As a PNG file's bytes (encoded from its pixels where they are: a scrolling capture's
    /// can be hundreds of megabytes).
    pub fn png(&self) -> Option<Vec<u8>> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::ImageBuffer::<image::Rgba<u8>, &[u8]>::from_raw(
            self.width,
            self.height,
            self.rgba.as_slice(),
        )?
        .write_to(&mut out, image::ImageFormat::Png)
        .ok()?;
        Some(out.into_inner())
    }
}

/// The part `(x, y, w, h)` of an opaque `width` × `height` RGBA picture held elsewhere (a
/// picture already on screen, so it is not copied whole first), clamped to it.
#[must_use]
pub fn cut(rgba: &[u8], width: u32, height: u32, (x, y, w, h): (u32, u32, u32, u32)) -> Shot {
    let x = x.min(width);
    let y = y.min(height);
    let w = w.min(width - x);
    let h = h.min(height - y);
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for row in y..y + h {
        let start = ((row * width + x) * 4) as usize;
        out.extend_from_slice(&rgba[start..start + (w * 4) as usize]);
    }
    Shot {
        width: w,
        height: h,
        rgba: out,
    }
}

#[derive(Default)]
struct Grab {
    shm: Option<wl_shm::WlShm>,
    manager: Option<ZwlrScreencopyManagerV1>,
    /// Every output, by its name once known (`wl_output` version 4).
    outputs: Vec<(wl_output::WlOutput, String)>,
    /// The shared-memory buffer offered for the frame: format, width, height, stride.
    offer: Option<(wl_shm::Format, u32, u32, u32)>,
    /// The offers are all in (`buffer_done`, version 3).
    offered: bool,
    y_invert: bool,
    ready: bool,
    failed: bool,
}

impl Dispatch<wl_registry::WlRegistry, ()> for Grab {
    fn event(
        st: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        else {
            return;
        };
        match interface.as_str() {
            "wl_shm" => st.shm = Some(registry.bind(name, 1, qh, ())),
            "zwlr_screencopy_manager_v1" if version >= 3 => {
                st.manager = Some(registry.bind(name, 3, qh, ()));
            }
            "wl_output" if version >= 4 => {
                let o: wl_output::WlOutput = registry.bind(name, 4, qh, ());
                st.outputs.push((o, String::new()));
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_output::WlOutput, ()> for Grab {
    fn event(
        st: &mut Self,
        output: &wl_output::WlOutput,
        event: wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = event
            && let Some(o) = st.outputs.iter_mut().find(|(o, _)| o == output)
        {
            o.1 = name;
        }
    }
}

impl Dispatch<ZwlrScreencopyFrameV1, ()> for Grab {
    fn event(
        st: &mut Self,
        _: &ZwlrScreencopyFrameV1,
        event: frame::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            frame::Event::Buffer {
                format: WEnum::Value(f),
                width,
                height,
                stride,
            } if st.offer.is_none() && layout(f).is_some() => {
                st.offer = Some((f, width, height, stride));
            }
            frame::Event::BufferDone => st.offered = true,
            frame::Event::Flags {
                flags: WEnum::Value(f),
            } => st.y_invert = f.contains(frame::Flags::YInvert),
            frame::Event::Ready { .. } => st.ready = true,
            frame::Event::Failed => st.failed = true,
            _ => {}
        }
    }
}

wayland_client::delegate_noop!(Grab: ignore wl_shm::WlShm);
wayland_client::delegate_noop!(Grab: ignore wl_shm_pool::WlShmPool);
wayland_client::delegate_noop!(Grab: ignore wl_buffer::WlBuffer);
wayland_client::delegate_noop!(Grab: ignore ZwlrScreencopyManagerV1);

/// How a pixel of a buffer format is laid out: the 8-bit formats every compositor offers,
/// and the 10-bit ones an output in 10-bit colour offers (Hyprland's `bitdepth = 10`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Layout {
    /// One byte each: where red, green and blue sit in memory.
    Bytes([usize; 3]),
    /// A little-endian 32-bit word of 2:10:10:10 bits, red in the high ten (XRGB) or the low
    /// ten (XBGR).
    Deep { red_high: bool },
}

/// `f`'s layout, if kestrel reads it.
fn layout(f: wl_shm::Format) -> Option<Layout> {
    use wl_shm::Format as F;
    match f {
        F::Argb8888 | F::Xrgb8888 => Some(Layout::Bytes([2, 1, 0])),
        F::Abgr8888 | F::Xbgr8888 => Some(Layout::Bytes([0, 1, 2])),
        F::Argb2101010 | F::Xrgb2101010 => Some(Layout::Deep { red_high: true }),
        F::Abgr2101010 | F::Xbgr2101010 => Some(Layout::Deep { red_high: false }),
        _ => None,
    }
}

/// One pixel in `layout` as opaque 8-bit RGBA. Ten bits become eight by rounding
/// (`v × 255 / 1023`, as hyprpicker does), so a colour picked is the nearest 8-bit value of
/// what was on screen; nothing else is done to it (no colour management).
fn to_rgba(layout: Layout, px: &[u8; 4]) -> [u8; 4] {
    match layout {
        Layout::Bytes(o) => [px[o[0]], px[o[1]], px[o[2]], 255],
        Layout::Deep { red_high } => {
            let v = u32::from_le_bytes(*px);
            let eight = |shift: u32| ((((v >> shift) & 0x3ff) * 255 + 511) / 1023) as u8;
            let (r, b) = if red_high { (20, 0) } else { (0, 20) };
            [eight(r), eight(10), eight(b), 255]
        }
    }
}

/// A connection to the compositor's screen copying, kept for several pictures (a colour
/// picker's live loupe asks for one many times a second; each `output` call connects anew).
pub struct Copier {
    queue: wayland_client::EventQueue<Grab>,
    qh: QueueHandle<Grab>,
    st: Grab,
    shm: wl_shm::WlShm,
    manager: ZwlrScreencopyManagerV1,
    output: wl_output::WlOutput,
    conn: Connection,
}

impl Copier {
    /// Copying from the output named `name` ("eDP-1").
    pub fn new(name: &str) -> Result<Copier, String> {
        let conn = Connection::connect_to_env().map_err(|e| e.to_string())?;
        let mut queue = conn.new_event_queue();
        let qh = queue.handle();
        conn.display().get_registry(&qh, ());
        let mut st = Grab::default();
        // The globals, then what the outputs say about themselves (their names).
        for _ in 0..2 {
            queue.roundtrip(&mut st).map_err(|e| e.to_string())?;
        }
        let (Some(shm), Some(manager)) = (st.shm.clone(), st.manager.clone()) else {
            return Err("the compositor has no wlr-screencopy".into());
        };
        let Some(output) = st
            .outputs
            .iter()
            .find(|(_, n)| n == name)
            .map(|(o, _)| o.clone())
        else {
            return Err(format!("no output {name}"));
        };
        Ok(Copier {
            queue,
            qh,
            st,
            shm,
            manager,
            output,
            conn,
        })
    }

    /// The whole output, without the pointer.
    pub fn whole(&mut self) -> Result<Shot, String> {
        let frame = self.manager.capture_output(0, &self.output, &self.qh, ());
        self.copy(frame, false, None)?
            .ok_or_else(|| "the copy was stopped".to_string())
    }

    /// The part `(x, y, w, h)` of the output (logical pixels from its corner), without the
    /// pointer, at the output's own resolution.
    pub fn region(&mut self, area: (i32, i32, i32, i32)) -> Result<Shot, String> {
        self.region_when(area, false, None)?
            .ok_or_else(|| "the copy was stopped".to_string())
    }

    /// `region`, and when `damage` only once something on the output changed since the last
    /// copy (wlr-screencopy's `copy_with_damage`: the compositor answers at its next frame with
    /// damage, so nothing is copied while the screen rests); None when `stop` asked first.
    fn region_when(
        &mut self,
        (x, y, w, h): (i32, i32, i32, i32),
        damage: bool,
        stop: Option<&Stop>,
    ) -> Result<Option<Shot>, String> {
        let frame = self
            .manager
            .capture_output_region(0, &self.output, x, y, w, h, &self.qh, ());
        self.copy(frame, damage, stop)
    }

    /// Events dispatched until `done` holds of what they said (true), or `stop` asks (false).
    /// The connection and the stop's eventfd are waited on together, so a copy waiting for
    /// damage on a resting screen wakes nothing until one of them speaks.
    fn wait(&mut self, done: impl Fn(&Grab) -> bool, stop: Option<&Stop>) -> Result<bool, String> {
        let Some(stop) = stop else {
            while !done(&self.st) {
                self.queue
                    .blocking_dispatch(&mut self.st)
                    .map_err(|e| e.to_string())?;
            }
            return Ok(true);
        };
        loop {
            self.queue
                .dispatch_pending(&mut self.st)
                .map_err(|e| e.to_string())?;
            if done(&self.st) {
                return Ok(true);
            }
            if stop.asked() != Ask::Go {
                return Ok(false);
            }
            self.queue.flush().map_err(|e| e.to_string())?;
            // None: events already read wait to be dispatched (above, on the next turn).
            let Some(guard) = self.queue.prepare_read() else {
                continue;
            };
            let mut fds = [
                libc::pollfd {
                    fd: guard.connection_fd().as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: stop.fd.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
            ];
            // Safety: two valid pollfds, and their count.
            let n = unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
            if n < 0 {
                let e = std::io::Error::last_os_error();
                if e.kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(e.to_string());
            }
            if fds[0].revents != 0 {
                match guard.read() {
                    Ok(_) => {}
                    Err(wayland_client::backend::WaylandError::Io(e))
                        if e.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(e) => return Err(e.to_string()),
                }
            }
        }
    }

    /// `frame` copied into a shared-memory buffer and read as RGBA: once there is damage when
    /// `damage`; None when `stop` asked before it was done.
    fn copy(
        &mut self,
        frame: ZwlrScreencopyFrameV1,
        damage: bool,
        stop: Option<&Stop>,
    ) -> Result<Option<Shot>, String> {
        self.st.offer = None;
        self.st.offered = false;
        self.st.ready = false;
        self.st.failed = false;
        self.st.y_invert = false;
        if !self.wait(|st| st.offered || st.failed, stop)? {
            frame.destroy();
            return Ok(None);
        }
        let st = &self.st;
        let Some((format, w, h, stride)) = st.offer.filter(|_| !st.failed) else {
            frame.destroy();
            return Err("no buffer kestrel can read was offered".into());
        };
        let size = (stride * h) as usize;
        // Safety: a fresh anonymous memory file, owned at once.
        let fd = unsafe { libc::memfd_create(c"kestrel-shot".as_ptr(), libc::MFD_CLOEXEC) };
        if fd < 0 {
            frame.destroy();
            return Err("no memory file".into());
        }
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        let mut file = std::fs::File::from(fd);
        file.set_len(size as u64).map_err(|e| e.to_string())?;
        let pool = self
            .shm
            .create_pool(file.as_fd(), size as i32, &self.qh, ());
        let buffer = pool.create_buffer(0, w as i32, h as i32, stride as i32, format, &self.qh, ());
        if damage {
            frame.copy_with_damage(&buffer);
        } else {
            frame.copy(&buffer);
        }
        let copied = self.wait(|st| st.ready || st.failed, stop);
        frame.destroy();
        buffer.destroy();
        pool.destroy();
        let _ = self.conn.flush();
        if !copied? {
            return Ok(None);
        }
        let st = &self.st;
        if st.failed {
            return Err("the compositor could not copy the screen".into());
        }
        let mut raw = vec![0u8; size];
        file.rewind().map_err(|e| e.to_string())?;
        file.read_exact(&mut raw).map_err(|e| e.to_string())?;
        let Some(layout) = layout(format) else {
            return Err("no buffer kestrel can read was offered".into());
        };
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for row in 0..h {
            let src = if st.y_invert { h - 1 - row } else { row };
            let line = &raw[(src * stride) as usize..(src * stride + w * 4) as usize];
            for px in line.as_chunks::<4>().0 {
                rgba.extend_from_slice(&to_rgba(layout, px));
            }
        }
        Ok(Some(Shot {
            width: w,
            height: h,
            rgba,
        }))
    }
}

/// A picture of the output named `name` ("eDP-1"), without the pointer.
pub fn output(name: &str) -> Result<Shot, String> {
    Copier::new(name)?.whole()
}

/// What the live loupe shows: the screen around a point, as it is now.
#[derive(Clone)]
pub struct Sample {
    /// The part copied (logical pixels from the output's corner): x, y, width, height.
    pub area: (i32, i32, i32, i32),
    /// Its pixels, at the output's resolution.
    pub shot: Shot,
}

impl std::fmt::Debug for Sample {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sample")
            .field("area", &self.area)
            .field("pixels", &(self.shot.width, self.shot.height))
            .finish()
    }
}

/// Where the live loupe looks (logical pixels on its output), set as the pointer moves.
static LOOK: std::sync::LazyLock<tokio::sync::watch::Sender<Option<(i32, i32)>>> =
    std::sync::LazyLock::new(|| tokio::sync::watch::channel(None).0);

/// The live loupe looks at `(x, y)` now (`live`).
pub fn look_at(x: i32, y: i32) {
    LOOK.send_if_modified(|now| {
        let new = Some((x, y));
        let changed = *now != new;
        *now = new;
        changed
    });
}

/// How far around the point looked at is copied (logical pixels each way): enough for the
/// loupe's grid at any scale.
pub const REACH: i32 = 7;

/// The screen around the point looked at (`look_at`) on output `name`, `size` logical pixels,
/// copied as it is now: at once when the point moves, and ten times a second while it rests
/// (a video or a hover under it changes). Only that small square is copied, without the
/// pointer, so the loupe beside it (kept clear of it) is never in its own picture.
pub fn live(name: String, size: (i32, i32)) -> impl futures::Stream<Item = Sample> {
    use futures::SinkExt;
    crate::stream::channel(2, async move |mut out| {
        let mut look = LOOK.subscribe();
        let made = tokio::task::spawn_blocking(move || Copier::new(&name)).await;
        let Ok(Ok(mut copier)) = made else {
            log::warn!("colour picker: no screen copying");
            return;
        };
        loop {
            let point = *look.borrow_and_update();
            if let Some((x, y)) = point {
                // Kept on the screen (a part off its edge is refused).
                let side = 2 * REACH + 1;
                let area = (
                    (x - REACH).clamp(0, (size.0 - side).max(0)),
                    (y - REACH).clamp(0, (size.1 - side).max(0)),
                    side.min(size.0),
                    side.min(size.1),
                );
                let Ok((c, shot)) = tokio::task::spawn_blocking(move || {
                    let shot = copier.region(area);
                    (copier, shot)
                })
                .await
                else {
                    return;
                };
                copier = c;
                match shot {
                    Ok(shot) => {
                        if out.send(Sample { area, shot }).await.is_err() {
                            return;
                        }
                    }
                    Err(e) => log::debug!("colour picker: {e}"),
                }
            }
            let _ =
                tokio::time::timeout(std::time::Duration::from_millis(100), look.changed()).await;
        }
    })
}

/// What a scrolling capture is asked to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// Go on following the scroll.
    Go,
    /// End and give the picture.
    Save,
    /// End with nothing.
    Cancel,
}

/// How a scrolling capture is told to end: the word, and an eventfd its thread waits on beside
/// the compositor's connection (so it ends at once, even while the screen rests).
pub struct Stop {
    fd: OwnedFd,
    ask: AtomicU8,
}

impl Stop {
    pub fn new() -> Result<Arc<Stop>, String> {
        // Safety: a fresh eventfd, owned at once.
        let fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
        if fd < 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(Arc::new(Stop {
            fd: unsafe { OwnedFd::from_raw_fd(fd) },
            ask: AtomicU8::new(Ask::Go as u8),
        }))
    }

    /// End, giving the picture.
    pub fn save(&self) {
        self.tell(Ask::Save);
    }

    /// End with nothing.
    pub fn cancel(&self) {
        self.tell(Ask::Cancel);
    }

    /// The first word stands: a Cancel after Save (the session's card gone, then the shell
    /// stopping) does not take the picture back.
    fn tell(&self, a: Ask) {
        if self
            .ask
            .compare_exchange(Ask::Go as u8, a as u8, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            let one = 1u64.to_ne_bytes();
            // Safety: 8 bytes to an eventfd we own.
            let _ = unsafe { libc::write(self.fd.as_raw_fd(), one.as_ptr().cast(), one.len()) };
        }
    }

    fn asked(&self) -> Ask {
        match self.ask.load(Ordering::Acquire) {
            x if x == Ask::Save as u8 => Ask::Save,
            x if x == Ask::Cancel as u8 => Ask::Cancel,
            _ => Ask::Go,
        }
    }

    /// Waits `d` (for good: None) unless told to end first: whether it was.
    fn sleep(&self, d: Option<std::time::Duration>) -> bool {
        let ms = d.map_or(-1, |d| i32::try_from(d.as_millis()).unwrap_or(i32::MAX));
        let mut fd = libc::pollfd {
            fd: self.fd.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        loop {
            if self.asked() != Ask::Go {
                return true;
            }
            // Safety: one valid pollfd.
            let n = unsafe { libc::poll(&raw mut fd, 1, ms) };
            if n < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return self.asked() != Ask::Go;
        }
    }
}

/// How a scrolling capture is going.
#[derive(Clone)]
pub enum Scrolled {
    /// The picture so far, `width` × `height` pixels; `lost`: the last view does not join it
    /// (the page jumped further than one view), so nothing is added until one does or the
    /// view rests (then it is added under the picture as a new part); `full`: as long as a
    /// picture is kept (128 MB, 30 000 rows: `stitch::MAX_CANVAS_BYTES`), nothing more is added.
    Going {
        width: u32,
        height: u32,
        lost: bool,
        full: bool,
    },
    /// Saved: the picture joined.
    Done(Arc<Shot>),
    /// It could not go on, or nothing was captured: why.
    Failed(String),
}

impl std::fmt::Debug for Scrolled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Scrolled::Going {
                width,
                height,
                lost,
                full,
            } => write!(f, "Going({width}×{height}, lost {lost}, full {full})"),
            Scrolled::Done(s) => write!(f, "Done({}×{})", s.width, s.height),
            Scrolled::Failed(why) => write!(f, "Failed({why})"),
        }
    }
}

/// How long a view that does not join is left to rest before it is looked at again (DMS's
/// capture interval), and how many such looks at a resting view make it a new part.
const LOST_LOOK: std::time::Duration = std::time::Duration::from_millis(45);
const SEAM_LOOKS: u32 = 4;
/// Failed copies in a row that end the capture.
const MOST_FAILURES: u32 = 5;

/// A scrolling capture of the part `area` (logical pixels from its corner) of the output named
/// `name`, until `stop` says (DMS's and CleanShot's scrolling capture): the part copied each
/// time the screen changes (`copy_with_damage`: nothing while it rests), each view joined
/// where it overlaps the picture so far (`stitch`), how it goes said after each change, the
/// picture given at Save. Its own thread; the stream ends with it.
pub fn scrolling(
    name: String,
    area: (i32, i32, i32, i32),
    stop: Arc<Stop>,
) -> impl futures::Stream<Item = Scrolled> {
    let (tx, mut rx) = tokio::sync::mpsc::channel(8);
    let said = tx.clone();
    let made = std::thread::Builder::new()
        .name("kestrel-scroll".into())
        .spawn(move || follow_scroll(&name, area, &stop, &tx));
    if let Err(e) = made {
        let _ = said.try_send(Scrolled::Failed(format!("no thread for it: {e}")));
    }
    drop(said);
    futures::stream::poll_fn(move |cx| rx.poll_recv(cx))
}

/// `scrolling`'s thread.
fn follow_scroll(
    name: &str,
    area: (i32, i32, i32, i32),
    stop: &Stop,
    tx: &tokio::sync::mpsc::Sender<Scrolled>,
) {
    // Nobody listens any more: the capture ends.
    let say = |s: Scrolled| tx.blocking_send(s).is_ok();
    let mut copier = match Copier::new(name) {
        Ok(c) => c,
        Err(e) => {
            say(Scrolled::Failed(e));
            return;
        }
    };
    let mut st: Option<stitch::Stitcher> = None;
    let mut seen: Vec<f32> = Vec::new();
    let (mut placed, mut lost, mut looks, mut failures) = (false, false, 0u32, 0u32);
    // The first view at once; the next ones when the screen changes, or after a pause while
    // the last one did not join (a resting view gives no damage).
    let mut damage = false;
    loop {
        if st.as_ref().is_some_and(stitch::Stitcher::full) {
            stop.sleep(None);
            break;
        }
        let shot = match copier.region_when(area, damage, Some(stop)) {
            Ok(Some(s)) => {
                failures = 0;
                s
            }
            Ok(None) => break,
            Err(e) => {
                failures += 1;
                if failures >= MOST_FAILURES {
                    say(Scrolled::Failed(e));
                    return;
                }
                continue;
            }
        };
        let stitcher = st.get_or_insert_with(|| stitch::Stitcher::new(shot.width));
        if shot.width != stitcher.width() {
            say(Scrolled::Failed("the screen changed size".into()));
            return;
        }
        let bands = stitcher.bands(&shot.rgba);
        let signature = stitcher.signature(&shot.rgba);
        let still = stitch::duplicate(&signature, &seen);
        seen = signature;
        let was_lost = lost;
        let added = if still && lost {
            looks += 1;
            if looks < SEAM_LOOKS {
                damage = false;
                if stop.sleep(Some(LOST_LOOK)) {
                    break;
                }
                continue;
            }
            // Rested where the capture could not follow: a new part, under the picture.
            let (n, ok) = stitcher.push(&shot.rgba, &bands);
            let n = if ok {
                n
            } else {
                stitcher.seam(&shot.rgba, &bands)
            };
            (placed, lost, looks) = (true, false, 0);
            n
        } else if still && placed {
            damage = true;
            continue;
        } else {
            let (n, ok) = stitcher.push(&shot.rgba, &bands);
            (placed, lost, looks) = (ok, !ok, 0);
            n
        };
        damage = !lost;
        if (added > 0 || lost != was_lost)
            && !say(Scrolled::Going {
                width: stitcher.width(),
                height: stitcher.rows() as u32,
                lost,
                full: stitcher.full(),
            })
        {
            return;
        }
        if lost && stop.sleep(Some(LOST_LOOK)) {
            break;
        }
    }
    if stop.asked() != Ask::Save {
        return;
    }
    match st.filter(|s| s.rows() > 0) {
        Some(s) => {
            let (width, height, rgba) = s.into_parts();
            say(Scrolled::Done(Arc::new(Shot {
                width,
                height,
                rgba,
            })));
        }
        None => {
            say(Scrolled::Failed("nothing was captured".into()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixels_are_read_in_every_offered_layout() {
        let bytes = |f| layout(f).map(|l| to_rgba(l, &[10, 20, 30, 0]));
        assert_eq!(bytes(wl_shm::Format::Xrgb8888), Some([30, 20, 10, 255]));
        assert_eq!(bytes(wl_shm::Format::Xbgr8888), Some([10, 20, 30, 255]));
        // 10-bit: 1023, 512 and 0, the first in the high ten bits.
        let word = ((1023u32 << 20) | (512 << 10)).to_le_bytes();
        let deep = |f| layout(f).map(|l| to_rgba(l, &word));
        assert_eq!(deep(wl_shm::Format::Xrgb2101010), Some([255, 128, 0, 255]));
        assert_eq!(deep(wl_shm::Format::Xbgr2101010), Some([0, 128, 255, 255]));
        assert_eq!(layout(wl_shm::Format::Rgb565), None);
    }
}
