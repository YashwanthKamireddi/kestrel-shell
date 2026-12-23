//! Live window previews: a picture of any window, on any workspace, for the overview and the
//! window switcher. Uses Hyprland's toplevel export protocol (the one its portal uses to share
//! a window) on its own Wayland connection. `snapshot` takes one picture of each window; `live`
//! keeps following them while the overview is open (Hyprland answers a copy on its next monitor
//! redraw, so a still screen sends nothing), reusing one shared buffer per window and scaling
//! straight from it into each picture it is wanted at: one copy from the compositor serves
//! every size (the switcher's card and the overview's tile), never one copy per size.
//!
//! Protocol definition: protocols/hyprland-toplevel-export-v1.xml, from hyprwm/hyprland-protocols
//! (BSD-3-Clause), unchanged.

#![allow(clippy::all, clippy::pedantic, missing_docs, unused_qualifications)]

pub mod protocol {
    use wayland_client;
    use wayland_client::protocol::*;
    use wayland_protocols_wlr::foreign_toplevel::v1::client::*;

    pub mod __interfaces {
        use wayland_client::protocol::__interfaces::*;
        use wayland_protocols_wlr::foreign_toplevel::v1::client::__interfaces::*;
        wayland_scanner::generate_interfaces!("protocols/hyprland-toplevel-export-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_client_code!("protocols/hyprland-toplevel-export-v1.xml");
}

use crate::gpu_frame::{ARGB8888, Allocator, GpuFrame, LiveFrame, XRGB8888};
use protocol::hyprland_toplevel_export_frame_v1::{self as frame, HyprlandToplevelExportFrameV1};
use protocol::hyprland_toplevel_export_manager_v1::HyprlandToplevelExportManagerV1;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::sync::Arc;
use wayland_client::protocol::{wl_buffer, wl_registry, wl_shm, wl_shm_pool};
use wayland_client::{Connection, Dispatch, QueueHandle, WEnum};
use wayland_protocols::wp::linux_dmabuf::zv1::client::{
    zwp_linux_buffer_params_v1::{self, ZwpLinuxBufferParamsV1},
    zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
};

/// One picture of each job's window, already cropped, scaled and rounded to its size. All
/// windows are asked for at once (the live follower's first round), so it takes about one frame
/// whatever the number of windows; anything not in after `limit` is left out. The Wayland
/// follower runs on its own thread; the wait is on the runtime's timer (it was a thread started
/// for every wait).
///
/// The follower is one thread with one Wayland connection kept for the process's life
/// (`snapshots`): each snapshot used to start a thread and connect anew (a registry roundtrip,
/// the globals bound again) for one picture. Only while it is busy with another snapshot
/// does one get a thread and connection of its own, so an overview opening never waits
/// behind a picture taken in the background.
pub async fn snapshot(jobs: Vec<Job>, limit: std::time::Duration) -> Vec<Frame> {
    let want: usize = jobs.iter().map(|j| j.targets.len()).sum();
    let (tx, rx) = futures::channel::mpsc::unbounded();
    let Some((stop, held)) = stop_pipe() else {
        return Vec::new();
    };
    let request = match snapshots() {
        Some(kept) if !SNAPSHOT_BUSY.swap(true, std::sync::atomic::Ordering::AcqRel) => {
            match kept.send((jobs, tx, stop)) {
                Ok(()) => None,
                Err(std::sync::mpsc::SendError(r)) => {
                    SNAPSHOT_BUSY.store(false, std::sync::atomic::Ordering::Release);
                    Some(r)
                }
            }
        }
        _ => Some((jobs, tx, stop)),
    };
    if let Some((jobs, tx, stop)) = request {
        let worker = std::thread::Builder::new()
            .name("kestrel-snapshot".into())
            .spawn(move || {
                let _ = follow(jobs, &tx, &stop);
            });
        if worker.is_err() {
            return Vec::new();
        }
    }
    let got = gather(rx, want, limit).await;
    // Done: the follower stops at once.
    drop(held);
    got
}

/// A snapshot for the kept follower: its windows, where their pictures go, and its stop pipe.
type Request = (
    Vec<Job>,
    futures::channel::mpsc::UnboundedSender<Vec<Frame>>,
    OwnedFd,
);

/// The kept follower is taking a snapshot.
static SNAPSHOT_BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The kept snapshot follower (started with the first snapshot): it waits on its channel,
/// costing nothing between snapshots, and connects again only after its connection failed.
fn snapshots() -> Option<std::sync::mpsc::Sender<Request>> {
    static KEPT: std::sync::Mutex<Option<std::sync::mpsc::Sender<Request>>> =
        std::sync::Mutex::new(None);
    let mut kept = KEPT.lock().ok()?;
    if let Some(tx) = kept.as_ref() {
        return Some(tx.clone());
    }
    let (tx, rx) = std::sync::mpsc::channel::<Request>();
    std::thread::Builder::new()
        .name("kestrel-snapshot".into())
        .spawn(move || {
            let mut session: Option<Session> = None;
            while let Ok((jobs, out, stop)) = rx.recv() {
                if session.is_none() {
                    session = Session::connect();
                }
                if let Some(s) = session.as_mut()
                    && follow_on(s, jobs, &out, &stop).is_none()
                {
                    // The connection failed (the compositor restarted): made again next time.
                    session = None;
                }
                SNAPSHOT_BUSY.store(false, std::sync::atomic::Ordering::Release);
            }
        })
        .ok()?;
    *kept = Some(tx.clone());
    Some(tx)
}

/// A pipe for stopping a follower thread: its reading end for the thread, its writing end for
/// whoever waits on it; dropping the writing end wakes the thread's poll at once.
fn stop_pipe() -> Option<(std::os::fd::OwnedFd, std::os::fd::OwnedFd)> {
    use std::os::fd::FromRawFd;
    let mut fds = [0; 2];
    // Safety: pipe2 writes two new fds into `fds`.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return None;
    }
    // Safety: two new fds that nothing else owns.
    Some(unsafe {
        (
            std::os::fd::OwnedFd::from_raw_fd(fds[0]),
            std::os::fd::OwnedFd::from_raw_fd(fds[1]),
        )
    })
}

/// The first picture of each window at each size from `rx` until `want` are in, the follower ends,
/// or `limit` has passed (whichever is first). Dropping the receiver ends the follower.
async fn gather(
    mut rx: futures::channel::mpsc::UnboundedReceiver<Vec<Frame>>,
    want: usize,
    limit: std::time::Duration,
) -> Vec<Frame> {
    use futures::StreamExt;
    let mut got: Vec<Frame> = Vec::new();
    let _ = tokio::time::timeout(limit, async {
        while got.len() < want {
            let Some(batch) = rx.next().await else {
                return;
            };
            for f in batch {
                if !got.iter().any(|g| g.same(&f)) {
                    got.push(f);
                }
            }
        }
    })
    .await;
    got
}

/// The window handle the protocol wants: the address's low 32 bits.
fn handle(address: &str) -> Option<u32> {
    u64::from_str_radix(address.trim_start_matches("0x"), 16)
        .ok()
        .map(|v| v as u32)
}

/// A window to keep live: its address and every picture of it wanted.
#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub struct Job {
    pub address: String,
    pub targets: Vec<Target>,
}

/// One picture of a window: its size on screen (pixels) and the corner radius it is rounded
/// to.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub struct Target {
    pub width: u32,
    pub height: u32,
    pub radius: u32,
}

/// A fresh picture of a window, already cropped, scaled and rounded to one of its job's
/// targets.
#[derive(Clone, Debug)]
pub struct Frame {
    pub address: String,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// The live overview's picture in GPU memory instead (`rgba` empty, `width` × `height` the
    /// window's own), sent once a window: the compositor's later copies are published into it
    /// and reach the renderer without passing here (docs/research/OVERVIEW-GPU-2026-12-19.md).
    pub gpu: Option<Arc<LiveFrame>>,
}

impl Frame {
    /// The same window at the same size (a newer picture of it replaces this one).
    fn same(&self, o: &Frame) -> bool {
        self.address == o.address && (self.width, self.height) == (o.width, o.height)
    }
}

/// One window being followed: its buffer (kept and reused while the window keeps its size).
struct Slot {
    job: Job,
    handle: u32,
    frame: Option<HyprlandToplevelExportFrameV1>,
    offer: Option<(wl_shm::Format, u32, u32, u32)>,
    buffer: Option<Shared>,
    ready: bool,
    failed: bool,
    /// When the next picture may be asked for.
    next: std::time::Instant,
    /// A fingerprint of the last picture sent (sampled pixels), to skip unchanged ones.
    last: Option<u64>,
    /// When the picture in flight was asked for (the next is due a frame after that, so the
    /// compositor's own delay overlaps the wait instead of adding to it).
    asked: std::time::Instant,
    /// Rounded-corner coverage for each of the job's targets (0..=255 per pixel).
    masks: Vec<Vec<u8>>,
    /// The GPU copy offered (fourcc, width, height: `linux_dmabuf`), the window's two buffers
    /// (the compositor copies into the one not shown), the next to copy into, and the one a
    /// copy is in flight to.
    gpu_offer: Option<(u32, u32, u32)>,
    gpu: Vec<GpuBuf>,
    gpu_next: usize,
    gpu_copy: Option<usize>,
    /// The window's live picture, once its first copy came (sent once; then published into).
    live: Option<Arc<LiveFrame>>,
}

/// One of a window's two GPU buffers: the picture and the Wayland buffer the compositor copies
/// into (destroyed with it; the picture lives on while the renderer still draws it).
struct GpuBuf {
    key: (u32, u32, u32),
    frame: Arc<GpuFrame>,
    buffer: wl_buffer::WlBuffer,
    /// The buffer mapped for reading (linear), to tell a changed picture (`sample`).
    map: *const u8,
    len: usize,
}

impl Drop for GpuBuf {
    fn drop(&mut self) {
        self.buffer.destroy();
        // SAFETY: mapped in `GpuBuf::new`, unmapped once here.
        unsafe { libc::munmap(self.map as *mut libc::c_void, self.len) };
    }
}

/// `DMA_BUF_IOCTL_SYNC` and its flags (linux/dma-buf.h): a CPU read of the buffer between
/// START and END sees the GPU's writes finished.
const DMA_BUF_IOCTL_SYNC: libc::c_ulong = 0x4008_6200;
const DMA_BUF_SYNC_READ: u64 = 1;
const DMA_BUF_SYNC_END: u64 = 4;

impl GpuBuf {
    fn new(
        gpu: &Allocator,
        dmabuf: &ZwpLinuxDmabufV1,
        qh: &QueueHandle<Live>,
        key: (u32, u32, u32),
    ) -> Option<GpuBuf> {
        let (fourcc, w, h) = key;
        let frame = gpu
            .frame(w, h, fourcc)
            .map_err(|e| log::warn!("previews: {e}"))
            .ok()?;
        let params = dmabuf.create_params(qh, ());
        params.add(
            frame.fd.as_fd(),
            0,
            frame.offset,
            frame.stride,
            (frame.modifier >> 32) as u32,
            (frame.modifier & 0xffff_ffff) as u32,
        );
        let buffer = params.create_immed(
            w as i32,
            h as i32,
            fourcc,
            zwp_linux_buffer_params_v1::Flags::empty(),
            qh,
            (),
        );
        params.destroy();
        let len = (frame.offset + frame.stride * h) as usize;
        // SAFETY: the DMA-BUF just made, `len` bytes, mapped for reading only (unmapped in drop).
        let map = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ,
                libc::MAP_SHARED,
                frame.fd.as_raw_fd(),
                0,
            )
        };
        if map == libc::MAP_FAILED {
            buffer.destroy();
            return None;
        }
        Some(GpuBuf {
            key,
            frame: Arc::new(frame),
            buffer,
            map: map as *const u8,
            len,
        })
    }

    /// The picture's fingerprint (`signature`'s sampled grid, about 3000 pixels: a few
    /// microseconds), read between the buffer's sync marks so it sees the copy finished.
    fn sample(&self) -> u64 {
        let f = &self.frame;
        let sync = |flags: u64| {
            // SAFETY: an ioctl on the buffer's own descriptor with its documented argument.
            unsafe { libc::ioctl(f.fd.as_raw_fd(), DMA_BUF_IOCTL_SYNC, &flags) };
        };
        sync(DMA_BUF_SYNC_READ);
        // SAFETY: the mapping lives as long as `self`.
        let src = unsafe { std::slice::from_raw_parts(self.map, self.len) };
        let sig = signature(&src[f.offset as usize..], (f.width, f.height, f.stride));
        sync(DMA_BUF_SYNC_READ | DMA_BUF_SYNC_END);
        sig
    }
}

struct Shared {
    key: (wl_shm::Format, u32, u32, u32),
    pool: wl_shm_pool::WlShmPool,
    buffer: wl_buffer::WlBuffer,
    ptr: *mut libc::c_void,
    size: usize,
    _fd: OwnedFd,
}

impl Drop for Shared {
    fn drop(&mut self) {
        self.buffer.destroy();
        self.pool.destroy();
        // Safety: mapped in `Shared::new`, unmapped once here.
        unsafe {
            libc::munmap(self.ptr, self.size);
        }
    }
}

impl Shared {
    fn new(
        shm: &wl_shm::WlShm,
        qh: &QueueHandle<Live>,
        key: (wl_shm::Format, u32, u32, u32),
    ) -> Option<Self> {
        use std::os::fd::AsRawFd;
        let (format, w, h, stride) = key;
        let size = (stride * h) as usize;
        // Safety: a fresh anonymous memory file, owned at once; mapped for reading only.
        let fd = unsafe { libc::memfd_create(c"kestrel-live".as_ptr(), libc::MFD_CLOEXEC) };
        if fd < 0 {
            return None;
        }
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        if unsafe { libc::ftruncate(fd.as_raw_fd(), size as libc::off_t) } != 0 {
            return None;
        }
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                size,
                libc::PROT_READ,
                libc::MAP_SHARED,
                fd.as_raw_fd(),
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return None;
        }
        let pool = shm.create_pool(fd.as_fd(), size as i32, qh, ());
        let buffer = pool.create_buffer(0, w as i32, h as i32, stride as i32, format, qh, ());
        Some(Self {
            key,
            pool,
            buffer,
            ptr,
            size,
            _fd: fd,
        })
    }
}

#[derive(Default)]
struct Live {
    shm: Option<wl_shm::WlShm>,
    manager: Option<HyprlandToplevelExportManagerV1>,
    slots: Vec<Slot>,
    /// The live overview's GPU copies (`follow`): the compositor's DMA-BUF buffers and the
    /// allocator; none for the snapshots (a capture needs the pixels) or where either is missing.
    dmabuf: Option<ZwpLinuxDmabufV1>,
    gpu: Option<Allocator>,
}

impl Dispatch<wl_registry::WlRegistry, ()> for Live {
    fn event(
        st: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                "wl_shm" => st.shm = Some(registry.bind(name, version.min(1), qh, ())),
                "hyprland_toplevel_export_manager_v1" => {
                    st.manager = Some(registry.bind(name, version.min(1), qh, ()));
                }
                // `create_immed` is version 2.
                "zwp_linux_dmabuf_v1" if version >= 2 => {
                    st.dmabuf = Some(registry.bind(name, version.min(3), qh, ()));
                }
                _ => {}
            }
        }
    }
}

macro_rules! ignore_live {
    ($($t:ty),*) => {$(
        impl Dispatch<$t, ()> for Live {
            fn event(_: &mut Self, _: &$t, _: <$t as wayland_client::Proxy>::Event, _: &(),
                _: &Connection, _: &QueueHandle<Self>) {}
        }
    )*};
}
ignore_live!(
    wl_shm::WlShm,
    wl_shm_pool::WlShmPool,
    wl_buffer::WlBuffer,
    HyprlandToplevelExportManagerV1,
    ZwpLinuxDmabufV1,
    ZwpLinuxBufferParamsV1
);

impl Dispatch<HyprlandToplevelExportFrameV1, usize> for Live {
    fn event(
        st: &mut Self,
        f: &HyprlandToplevelExportFrameV1,
        event: frame::Event,
        k: &usize,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let Some(shm) = st.shm.clone() else { return };
        let Some(slot) = st.slots.get_mut(*k) else {
            return;
        };
        let gpu = st.gpu.as_ref().zip(st.dmabuf.as_ref());
        match event {
            frame::Event::LinuxDmabuf {
                format,
                width,
                height,
            } if gpu.is_some() && matches!(format, ARGB8888 | XRGB8888) => {
                slot.gpu_offer = Some((format, width, height));
            }
            frame::Event::Buffer {
                format: WEnum::Value(format),
                width,
                height,
                stride,
            } => {
                if matches!(format, wl_shm::Format::Argb8888 | wl_shm::Format::Xrgb8888) {
                    slot.offer = Some((format, width, height, stride));
                }
            }
            frame::Event::BufferDone => {
                // Into GPU memory when offered (the live overview): no pixel read back.
                if let (Some(key), Some((alloc, dmabuf))) = (slot.gpu_offer, gpu) {
                    if slot.gpu.first().is_none_or(|b| b.key != key) {
                        slot.gpu = (0..2)
                            .filter_map(|_| GpuBuf::new(alloc, dmabuf, qh, key))
                            .collect();
                        slot.gpu_next = 0;
                    }
                    if let Some(b) = slot.gpu.get(slot.gpu_next).filter(|_| slot.gpu.len() == 2) {
                        // At once, changed or not (the shm copies answered at the next redraw
                        // too): into GPU memory Hyprland otherwise waits for the window to
                        // change, and a still one held every other window's turn. A still
                        // picture is told by its fingerprint (`GpuBuf::sample`).
                        f.copy(&b.buffer, 1);
                        slot.gpu_copy = Some(slot.gpu_next);
                        return;
                    }
                }
                let Some(key) = slot.offer else {
                    slot.failed = true;
                    return;
                };
                if slot.buffer.as_ref().is_none_or(|b| b.key != key) {
                    slot.buffer = Shared::new(&shm, qh, key);
                }
                match &slot.buffer {
                    // Waits for the window to change: a still window costs nothing.
                    Some(b) => f.copy(&b.buffer, 0),
                    None => slot.failed = true,
                }
            }
            frame::Event::Ready { .. } => slot.ready = true,
            frame::Event::Failed => slot.failed = true,
            _ => {}
        }
    }
}

/// Coverage of a `w`×`h` rounded rectangle with corner radius `r`, per pixel.
fn corner_mask(w: u32, h: u32, r: f32) -> Vec<u8> {
    let r = r.min(w as f32 / 2.0).min(h as f32 / 2.0);
    let mut m = vec![255u8; (w * h) as usize];
    if r <= 0.5 {
        return m;
    }
    for y in 0..h {
        for x in 0..w {
            let cx = (x as f32 + 0.5).clamp(r, w as f32 - r);
            let cy = (y as f32 + 0.5).clamp(r, h as f32 - r);
            let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            m[(y * w + x) as usize] = ((r - d + 0.5).clamp(0.0, 1.0) * 255.0) as u8;
        }
    }
    m
}

/// The window's picture in shared memory (BGRA rows), cropped to the target's shape (centred),
/// scaled down by averaging a small grid of samples per pixel, and rounded: straight from the
/// compositor's buffer to the final picture in one pass.
fn compose(
    src: &[u8],
    key: (wl_shm::Format, u32, u32, u32),
    target: &Target,
    mask: &[u8],
) -> Vec<u8> {
    let (format, sw, sh, stride) = key;
    let alpha = format == wl_shm::Format::Argb8888;
    let (tw, th) = (target.width.max(1), target.height.max(1));
    let (cw, ch) = if u64::from(sw) * u64::from(th) > u64::from(sh) * u64::from(tw) {
        ((u64::from(sh) * u64::from(tw) / u64::from(th)) as u32, sh)
    } else {
        (sw, (u64::from(sw) * u64::from(th) / u64::from(tw)) as u32)
    };
    let (cw, ch) = (cw.clamp(1, sw.max(1)), ch.clamp(1, sh.max(1)));
    let (ox, oy) = ((sw - cw) / 2, (sh - ch) / 2);
    let (fx, fy) = (cw as f32 / tw as f32, ch as f32 / th as f32);
    // Samples per output pixel: up to 4 across, 2 down. Every sampled source row is a full
    // trip through memory (the buffer is fresh from the compositor, never in cache), so rows
    // are the cost; columns in the same rows are nearly free.
    let nx = (fx.ceil() as usize).clamp(1, 4);
    let ny = (fy.ceil() as usize).clamp(1, 2);
    // Where every sample falls, worked out once: byte offsets of the sampled columns and rows.
    let place = |o: u32, f: f32, len: u32, k: u32, i: usize, n: usize| {
        o + (((k as f32 + (i as f32 + 0.5) / n as f32) * f) as u32).min(len - 1)
    };
    let cols: Vec<usize> = (0..tw)
        .flat_map(|x| (0..nx).map(move |i| place(ox, fx, cw, x, i, nx) as usize * 4))
        .collect();
    let rows: Vec<usize> = (0..th)
        .flat_map(|y| (0..ny).map(move |j| place(oy, fy, ch, y, j, ny) as usize * stride as usize))
        .collect();
    let need =
        rows.iter().max().copied().unwrap_or(0) + cols.iter().max().copied().unwrap_or(0) + 4;
    if src.len() < need {
        return vec![0; (tw * th * 4) as usize];
    }
    let c = (nx * ny) as u32;
    let mut out = vec![0u8; (tw * th * 4) as usize];
    for (y, ry) in rows.chunks_exact(ny).enumerate() {
        let line = &mut out[y * tw as usize * 4..(y + 1) * tw as usize * 4];
        for (x, (px, cx)) in line
            .chunks_exact_mut(4)
            .zip(cols.chunks_exact(nx))
            .enumerate()
        {
            let (mut b, mut g, mut r, mut a) = (0u32, 0u32, 0u32, 0u32);
            for &row in ry {
                for &col in cx {
                    let p = &src[row + col..row + col + 4];
                    b += u32::from(p[0]);
                    g += u32::from(p[1]);
                    r += u32::from(p[2]);
                    a += u32::from(p[3]);
                }
            }
            let a = if alpha { a / c } else { 255 };
            let cover = u32::from(mask.get(y * tw as usize + x).copied().unwrap_or(255));
            px.copy_from_slice(&[
                (r / c) as u8,
                (g / c) as u8,
                (b / c) as u8,
                (a * cover / 255) as u8,
            ]);
        }
    }
    out
}

/// A fingerprint of a window's pixels: a 64 x 48 grid of samples, hashed (cheap: about three
/// thousand reads of a buffer the compositor just wrote). Text scrolling, a cursor, video all
/// change it; a still window keeps it.
fn signature(src: &[u8], (w, h, stride): (u32, u32, u32)) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (w, h).hash(&mut hasher);
    for gy in 0..48u32 {
        let y = (u64::from(gy) * u64::from(h.max(1)) / 48) as usize;
        let row = y * stride as usize;
        for gx in 0..64u32 {
            let x = (u64::from(gx) * u64::from(w.max(1)) / 64) as usize;
            if let Some(px) = src.get(row + x * 4..row + x * 4 + 4) {
                px.hash(&mut hasher);
            }
        }
    }
    hasher.finish()
}

/// Fastest a window's picture is renewed.
const FRAME: std::time::Duration = std::time::Duration::from_millis(33);

/// After the first round (every window at once, so the overview opens complete), one window's
/// picture is asked for at a time, at most this often: each picture is a copy Hyprland makes
/// and reads back from the GPU while it draws the screen (into shared memory), and every
/// window followed at 30 a second (nine windows: up to 270 copies a second) held the whole
/// desktop to 11-13 frames a second while the overview was open (measured with a screen
/// recorder, 2026-12-01). Windows whose picture just changed come round again first.
const SPACING: std::time::Duration = std::time::Duration::from_millis(25);

/// How long a copy may go unanswered before it is let go (`follow_loop`).
const STUCK: std::time::Duration = std::time::Duration::from_secs(2);

/// How long an unchanged window waits before it is looked at again.
const QUIET: std::time::Duration = std::time::Duration::from_millis(400);

/// Follows `jobs`' windows while the receiver lives: each time a window changes (at most
/// about 30 times a second) its new picture is sent. Blocking: runs on its own thread.
/// Until when (ms since the epoch) screen captures are kestrel's own: Hyprland announces every
/// capture as a `screencast`, and the overview's pictures lit the "screen shared" indicator.
static OWN_UNTIL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Marks the captures of the next 1.5 s as kestrel's own.
fn own_capture_now() {
    OWN_UNTIL.store(now_ms() + 1500, std::sync::atomic::Ordering::Relaxed);
}

/// Whether a capture happening now is kestrel's (window pictures), not a share or a recording.
pub fn own_capture() -> bool {
    now_ms() < OWN_UNTIL.load(std::sync::atomic::Ordering::Relaxed)
}

/// A Wayland connection with the export manager bound, for following windows.
struct Session {
    conn: Connection,
    queue: wayland_client::EventQueue<Live>,
    qh: QueueHandle<Live>,
    st: Live,
}

impl Session {
    fn connect() -> Option<Session> {
        let conn = Connection::connect_to_env().ok()?;
        let mut queue = conn.new_event_queue();
        let qh = queue.handle();
        conn.display().get_registry(&qh, ());
        let mut st = Live::default();
        queue.roundtrip(&mut st).ok()?;
        st.manager.as_ref()?;
        Some(Session {
            conn,
            queue,
            qh,
            st,
        })
    }
}

/// `follow_on` on a connection of its own (the live overview's follower).
fn follow(
    jobs: Vec<Job>,
    tx: &futures::channel::mpsc::UnboundedSender<Vec<Frame>>,
    stop: &std::os::fd::OwnedFd,
) -> Option<()> {
    own_capture_now();
    let mut s = Session::connect()?;
    // The live overview's pictures go into GPU memory where the compositor offers it.
    if s.st.dmabuf.is_some() {
        s.st.gpu = Allocator::open()
            .map_err(|e| log::warn!("previews: pictures through shared memory ({e})"))
            .ok();
    }
    follow_on(&mut s, jobs, tx, stop)
}

/// Follows `jobs`' windows on session `s` until told to stop; then lets go of their frames
/// and buffers, leaving the connection ready for the next. None: the connection failed.
fn follow_on(
    s: &mut Session,
    jobs: Vec<Job>,
    tx: &futures::channel::mpsc::UnboundedSender<Vec<Frame>>,
    stop: &std::os::fd::OwnedFd,
) -> Option<()> {
    let r = follow_loop(s, jobs, tx, stop);
    for slot in s.st.slots.drain(..) {
        if let Some(f) = slot.frame {
            f.destroy();
        }
    }
    s.conn.flush().ok()?;
    r
}

fn follow_loop(
    s: &mut Session,
    jobs: Vec<Job>,
    tx: &futures::channel::mpsc::UnboundedSender<Vec<Frame>>,
    stop: &std::os::fd::OwnedFd,
) -> Option<()> {
    own_capture_now();
    use std::os::fd::AsRawFd;
    use std::time::Instant;
    let Session {
        conn,
        queue,
        qh,
        st,
    } = s;
    let manager = st.manager.clone()?;
    st.slots = jobs
        .into_iter()
        .filter_map(|job| {
            let handle = handle(&job.address)?;
            Some(Slot {
                masks: job
                    .targets
                    .iter()
                    .map(|t| corner_mask(t.width.max(1), t.height.max(1), t.radius as f32))
                    .collect(),
                job,
                handle,
                frame: None,
                offer: None,
                buffer: None,
                ready: false,
                failed: false,
                next: Instant::now(),
                asked: Instant::now(),
                last: None,
                gpu_offer: None,
                gpu: Vec::new(),
                gpu_next: 0,
                gpu_copy: None,
                live: None,
            })
        })
        .collect();
    let mut batch: Vec<Frame> = Vec::new();
    // The first round asks every window at once; then one at a time (`SPACING`).
    let mut first = true;
    let mut last_ask = Instant::now();
    loop {
        own_capture_now();
        if tx.is_closed() {
            return Some(());
        }
        let now = Instant::now();
        let ask = |slot: &mut Slot, k: usize, now: Instant| {
            slot.offer = None;
            slot.ready = false;
            slot.failed = false;
            slot.asked = now;
            slot.frame = Some(manager.capture_toplevel(0, slot.handle, qh, k));
        };
        if first {
            for (k, slot) in st.slots.iter_mut().enumerate() {
                ask(slot, k, now);
            }
            first = false;
            last_ask = now;
        } else if st.slots.iter().all(|s| s.frame.is_none()) && now >= last_ask + SPACING {
            // The window most overdue.
            if let Some((k, slot)) = st
                .slots
                .iter_mut()
                .enumerate()
                .filter(|(_, s)| s.next <= now)
                .min_by_key(|(_, s)| s.next)
            {
                ask(slot, k, now);
                last_ask = now;
            }
        }
        conn.flush().ok()?;
        // Sleep until the compositor speaks or the next picture is due (never long, so a
        // closed overview is noticed at once).
        // While a copy is in flight no other is asked for (one at a time), so nothing is due
        // before it answers: counting the others as due made the wait 0 and the thread spun
        // (a copy the compositor held for a still window: 97 % of a core in the rig, 2026-12-19).
        let in_flight = st.slots.iter().any(|s| s.frame.is_some());
        let due = if in_flight {
            None
        } else {
            st.slots
                .iter()
                .map(|s| s.next.max(last_ask + SPACING))
                .min()
        };
        let wait = due
            .map_or(100, |d| {
                d.saturating_duration_since(Instant::now()).as_millis() as i32
            })
            .clamp(0, 100);
        if let Some(guard) = queue.prepare_read() {
            let mut pfd = [
                libc::pollfd {
                    fd: guard.connection_fd().as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
                // The overview closed (the stream's end of the pipe went): stop at once.
                libc::pollfd {
                    fd: stop.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
            ];
            // Safety: two valid pollfds.
            let n = unsafe { libc::poll(pfd.as_mut_ptr(), 2, wait) };
            if pfd[1].revents != 0 {
                return Some(());
            }
            if n > 0 && pfd[0].revents != 0 {
                guard.read().ok()?;
            }
        }
        queue.dispatch_pending(st).ok()?;
        let now = Instant::now();
        // A copy unanswered for long (a window gone mid-copy, a compositor that holds it) is let
        // go and tried again later, so one window never stops the others' turns.
        for slot in &mut st.slots {
            if slot.frame.is_some()
                && !slot.ready
                && !slot.failed
                && now.saturating_duration_since(slot.asked) > STUCK
            {
                if let Some(f) = slot.frame.take() {
                    f.destroy();
                }
                slot.gpu_copy = None;
                slot.next = now + QUIET;
            }
        }
        for slot in &mut st.slots {
            if slot.ready
                && let Some(i) = slot.gpu_copy.take()
                && let Some(b) = slot.gpu.get(i)
            {
                // Copied into GPU memory: sent as it is, for every size (the renderer scales
                // it), nothing scaled here. Whether it changed is read from a sampled grid
                // (Hyprland 0.57 says every frame damaged whole): a changed one is shown and the
                // next copy goes into the other buffer, so the shown one is never written; an
                // unchanged one is not sent (the other stays shown), its buffer used again, and
                // the window looked at again later (`QUIET`), as before.
                let sig = b.sample();
                let changed = slot.last != Some(sig);
                slot.next = slot.asked + if changed { FRAME } else { QUIET };
                if changed {
                    slot.last = Some(sig);
                    slot.gpu_next = 1 - i;
                    match &slot.live {
                        // Published: the render thread draws it at its next frame, nothing
                        // sent to the UI thread.
                        Some(live) => live.publish(b.frame.clone()),
                        None => {
                            let live = Arc::new(LiveFrame::new(b.frame.clone()));
                            slot.live = Some(live.clone());
                            let f = Frame {
                                address: slot.job.address.clone(),
                                width: b.frame.width,
                                height: b.frame.height,
                                rgba: Vec::new(),
                                gpu: Some(live),
                            };
                            batch.retain(|o| o.address != f.address);
                            batch.push(f);
                        }
                    }
                }
            } else if slot.ready {
                slot.next = slot.asked + QUIET;
                if let (Some(b), Some(key)) = (&slot.buffer, slot.offer) {
                    // Safety: the mapping lives as long as `b`; the compositor finished writing.
                    let src = unsafe { std::slice::from_raw_parts(b.ptr as *const u8, b.size) };
                    // Unchanged since the last picture (most windows, most of the time): nothing
                    // is scaled, sent or redrawn.
                    let sig = signature(src, (key.1, key.2, key.3));
                    let changed = slot.last != Some(sig);
                    // Changing windows come round again soonest; still ones later.
                    slot.next = slot.asked + if changed { FRAME } else { QUIET };
                    if changed {
                        slot.last = Some(sig);
                        // One copy from the compositor, every size it is wanted at.
                        for (t, mask) in slot.job.targets.iter().zip(&slot.masks) {
                            let f = Frame {
                                address: slot.job.address.clone(),
                                width: t.width.max(1),
                                height: t.height.max(1),
                                rgba: compose(src, key, t, mask),
                                gpu: None,
                            };
                            batch.retain(|o| !o.same(&f));
                            batch.push(f);
                        }
                    }
                }
            } else if slot.failed {
                // Gone or not capturable right now: try again a little later.
                slot.next = now + std::time::Duration::from_millis(500);
            } else {
                continue;
            }
            if let Some(f) = slot.frame.take() {
                f.destroy();
            }
            slot.ready = false;
            slot.failed = false;
        }
        if !batch.is_empty() && tx.unbounded_send(std::mem::take(&mut batch)).is_err() {
            return Some(());
        }
    }
}

/// Live pictures of `jobs`' windows, as they change, while the stream is polled.
pub fn live(jobs: Vec<Job>) -> impl futures::Stream<Item = Vec<Frame>> {
    crate::stream::channel(2, async move |mut out| {
        use futures::{SinkExt, StreamExt};
        let (tx, mut rx) = futures::channel::mpsc::unbounded();
        // A pipe whose writing end this stream holds: dropped with it (the overview closed),
        // the thread's poll wakes at once and stops asking the compositor for pictures. It
        // noticed only at its next wake (up to 100 ms), capturing every window meanwhile, all
        // through the workspace switch a click had started: the switch ran at a low frame
        // rate (a recording 2026-11-25).
        let Some((stop, _held)) = stop_pipe() else {
            return;
        };
        let spawned = std::thread::Builder::new()
            .name("kestrel-previews".into())
            .spawn(move || {
                let _ = follow(jobs, &tx, &stop);
            });
        if spawned.is_err() {
            return;
        }
        while let Some(mut v) = rx.next().await {
            // Behind: take everything waiting and keep each window's newest picture only.
            while let Ok(more) = rx.try_recv() {
                for f in more {
                    v.retain(|o| !o.same(&f));
                    v.push(f);
                }
            }
            if out.send(v).await.is_err() {
                return;
            }
        }
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn handles_are_the_low_32_bits() {
        assert_eq!(super::handle("0x55d1a2b3c4d5"), Some(0xa2b3_c4d5));
        assert_eq!(super::handle("nonsense"), None);
    }

    fn frame(address: &str) -> super::Frame {
        super::Frame {
            address: address.into(),
            width: 1,
            height: 1,
            rgba: vec![0; 4],
            gpu: None,
        }
    }

    // The wait runs on the runtime's timer: it ends at its limit when a window never answers,
    // and as soon as every window is in otherwise, without a thread per wait.
    #[tokio::test]
    async fn waits_until_the_limit_for_a_window_that_never_answers() {
        let (tx, rx) = futures::channel::mpsc::unbounded();
        tx.unbounded_send(vec![frame("0x1")]).unwrap();
        let limit = std::time::Duration::from_millis(80);
        let start = std::time::Instant::now();
        let got = super::gather(rx, 2, limit).await;
        let took = start.elapsed();
        assert_eq!(got.len(), 1);
        assert!(took >= limit, "ended early: {took:?}");
        assert!(took < limit * 5, "ended late: {took:?}");
        drop(tx);
    }

    #[tokio::test]
    async fn ends_as_soon_as_every_window_is_in() {
        let (tx, rx) = futures::channel::mpsc::unbounded();
        tx.unbounded_send(vec![frame("0x1"), frame("0x1")]).unwrap();
        tx.unbounded_send(vec![frame("0x2")]).unwrap();
        let start = std::time::Instant::now();
        let got = super::gather(rx, 2, std::time::Duration::from_secs(10)).await;
        assert_eq!(got.len(), 2);
        assert!(start.elapsed() < std::time::Duration::from_secs(1));
        drop(tx);
    }

    #[tokio::test]
    async fn ends_when_the_follower_does() {
        let (tx, rx) = futures::channel::mpsc::unbounded::<Vec<super::Frame>>();
        drop(tx);
        let start = std::time::Instant::now();
        let got = super::gather(rx, 3, std::time::Duration::from_secs(10)).await;
        assert!(got.is_empty());
        assert!(start.elapsed() < std::time::Duration::from_secs(1));
    }
}

#[cfg(test)]
mod bench {
    #[test]
    #[ignore]
    fn compose_speed() {
        let key = (super::wl_shm::Format::Xrgb8888, 1920, 1080, 1920 * 4);
        let src: Vec<u8> = (0..1920 * 1080 * 4).map(|i| (i % 251) as u8).collect();
        let target = super::Target {
            width: 236,
            height: 126,
            radius: 7,
        };
        let mask = super::corner_mask(236, 126, 7.0);
        let t = std::time::Instant::now();
        for _ in 0..100 {
            std::hint::black_box(super::compose(&src, key, &target, &mask));
        }
        eprintln!("compose: {} us per frame", t.elapsed().as_micros() / 100);
    }
}
