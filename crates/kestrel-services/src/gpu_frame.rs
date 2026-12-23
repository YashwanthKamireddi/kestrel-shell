//! Pictures in GPU memory (DMA-BUFs): what the compositor copies a window into for the
//! overview, and the renderer draws as a texture, so no pixel crosses the CPU
//! (docs/research/OVERVIEW-GPU-2026-12-19.md; Quickshell's screencopy does the same).
//!
//! `GpuFrame` is plain data (the plane's descriptor and layout) shared by whoever made it, the
//! Wayland buffer the compositor writes into, and the render thread that imports it once as an
//! `EGLImage` (kestrel-scene `gpu::dmabuf`). The memory is the buffer's: the compositor's next
//! copy shows at the next draw, nothing uploaded.
//!
//! The allocator is Mesa's libgbm on the render node, as kestrel-video's decode buffers are
//! (theirs are shaped for the decoder; these are one RGB plane), LINEAR: every EGL and every
//! compositor takes it, and a window's picture is read once a frame, not sampled across tiles.

use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::io::AsRawFd;

/// DRM fourcc `AR24` (ARGB8888) and `XR24` (XRGB8888): the formats a window is offered in.
pub const ARGB8888: u32 = 0x3432_5241;
pub const XRGB8888: u32 = 0x3432_5258;

/// One picture in GPU memory: a single plane.
#[derive(Debug)]
pub struct GpuFrame {
    pub fd: OwnedFd,
    /// DRM fourcc.
    pub fourcc: u32,
    pub modifier: u64,
    pub width: u32,
    pub height: u32,
    pub offset: u32,
    pub stride: u32,
}

/// A window's newest picture in GPU memory, shared by the capture that publishes each new one
/// and the render thread that draws it (kestrel-scene `Content::Frame`), as the screenshot
/// editor's `Ink` is: a new picture is a swap under a short lock and a wake of the render
/// thread, which draws it at its next frame. It never passes through the UI thread (each did,
/// a whole overview rebuilt and committed per picture: docs/research/OVERVIEW-GPU-2026-12-19.md).
pub struct LiveFrame {
    latest: std::sync::Mutex<Option<std::sync::Arc<GpuFrame>>>,
    revision: std::sync::atomic::AtomicU64,
    wake: std::sync::Mutex<Option<std::sync::Arc<dyn Fn() + Send + Sync>>>,
}

impl std::fmt::Debug for LiveFrame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveFrame")
            .field("revision", &self.revision())
            .finish_non_exhaustive()
    }
}

impl LiveFrame {
    pub fn new(first: std::sync::Arc<GpuFrame>) -> LiveFrame {
        LiveFrame {
            latest: std::sync::Mutex::new(Some(first)),
            revision: std::sync::atomic::AtomicU64::new(1),
            wake: std::sync::Mutex::new(None),
        }
    }

    /// The newest picture.
    pub fn latest(&self) -> Option<std::sync::Arc<GpuFrame>> {
        self.latest
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Counts the pictures published: a frame drawn at one revision shows the picture then.
    pub fn revision(&self) -> u64 {
        self.revision.load(std::sync::atomic::Ordering::Acquire)
    }

    /// `f` is the newest picture now; the render thread drawing it is woken.
    pub fn publish(&self, f: std::sync::Arc<GpuFrame>) {
        *self
            .latest
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(f);
        self.revision
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        let w = self
            .wake
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if let Some(w) = w {
            w();
        }
    }

    /// The render thread drawing it, woken by `publish`.
    pub fn attach(&self, wake: std::sync::Arc<dyn Fn() + Send + Sync>) {
        *self
            .wake
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(wake);
    }
}

/// Mesa's GBM device on the render node, which makes `GpuFrame`s.
pub struct Allocator {
    device: *mut gbm_sys::gbm_device,
    _node: std::fs::File,
}

// SAFETY: the device is used from the one thread that owns the allocator at a time (it is moved,
// never shared); libgbm's device has no thread affinity.
unsafe impl Send for Allocator {}

impl Allocator {
    /// The first render node (`/dev/dri/renderD*`).
    pub fn open() -> Result<Allocator, String> {
        let node = std::fs::read_dir("/dev/dri")
            .map_err(|e| format!("/dev/dri: {e}"))?
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("renderD"))
            })
            .min()
            .ok_or("no render node in /dev/dri")?;
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&node)
            .map_err(|e| format!("{}: {e}", node.display()))?;
        // SAFETY: a live DRM render node descriptor, kept open as long as the device.
        let device = unsafe { gbm_sys::gbm_create_device(file.as_raw_fd()) };
        if device.is_null() {
            return Err("gbm_create_device failed".into());
        }
        Ok(Allocator {
            device,
            _node: file,
        })
    }

    /// A `width` × `height` picture in `fourcc`, linear, that the compositor can render into.
    pub fn frame(&self, width: u32, height: u32, fourcc: u32) -> Result<GpuFrame, String> {
        // SAFETY: a live device; the buffer object is destroyed below, its exported fd kept
        // (a DMA-BUF outlives the GBM object that made it).
        unsafe {
            let bo = gbm_sys::gbm_bo_create(
                self.device,
                width,
                height,
                fourcc,
                gbm_sys::gbm_bo_flags::GBM_BO_USE_LINEAR
                    | gbm_sys::gbm_bo_flags::GBM_BO_USE_RENDERING,
            );
            if bo.is_null() {
                return Err(format!("gbm: no {width}x{height} buffer ({fourcc:#x})"));
            }
            let fd = gbm_sys::gbm_bo_get_fd(bo);
            let frame = (fd >= 0).then(|| GpuFrame {
                fd: OwnedFd::from_raw_fd(fd),
                fourcc,
                modifier: gbm_sys::gbm_bo_get_modifier(bo),
                width,
                height,
                offset: gbm_sys::gbm_bo_get_offset(bo, 0),
                stride: gbm_sys::gbm_bo_get_stride(bo),
            });
            gbm_sys::gbm_bo_destroy(bo);
            frame.ok_or_else(|| "gbm: buffer not exported".to_string())
        }
    }
}

impl Drop for Allocator {
    fn drop(&mut self) {
        // SAFETY: made by gbm_create_device, destroyed once.
        unsafe { gbm_sys::gbm_device_destroy(self.device) };
    }
}

#[cfg(test)]
mod tests {
    /// A window's picture can be made on this machine's GPU: linear, its stride at least a row.
    #[test]
    #[ignore = "needs a GPU render node"]
    fn a_frame_is_made_on_the_render_node() {
        let a = super::Allocator::open().unwrap();
        let f = a.frame(640, 360, super::XRGB8888).unwrap();
        assert!(f.stride >= 640 * 4, "{f:?}");
        assert_eq!(f.modifier, 0, "linear");
    }
}
