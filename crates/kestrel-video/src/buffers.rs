//! The buffers the hardware decodes into: DMA-BUFs in the layout VA-API decodes the stream's
//! sampling and depth into (`Format`: NV12, P010 and P012 for 4:2:0; packed YUYV, Y210, Y212
//! for 4:2:2; packed XYUV, Y410, Y412 for 4:4:4), allocated through GBM on the render node,
//! each imported into VA-API by cros-codecs (DRM PRIME 2) and later into EGL by the renderer,
//! so a decoded picture is never copied or read by the CPU.
//!
//! cros-codecs decodes into frames its caller supplies (its `GenericDmaVideoFrame` keeps its
//! file descriptors private), so kestrel wraps it: `Buffer` keeps its own descriptor and plane
//! layout for the EGL import beside the one handed to the decoder, and `Pooled` returns the
//! buffer to its pool when the decoder and every viewer have let go of it.

use std::fs::File;
use std::mem::ManuallyDrop;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Weak};

use cros_codecs::libva::{Display, Surface};
use cros_codecs::video_frame::generic_dma_video_frame::GenericDmaVideoFrame;
use cros_codecs::video_frame::{ReadMapping, VideoFrame, WriteMapping};
use cros_codecs::{FrameLayout, PlaneLayout, Resolution};

/// `DRM_FORMAT_NV12`: a full-size Y plane, then a half-size interleaved UV plane.
pub const NV12: u32 = u32::from_le_bytes(*b"NV12");

/// `DRM_FORMAT_P010`: NV12's layout with 16-bit samples, the 10 bits in the high bits of each
/// (what VA-API decodes 10-bit 4:2:0 into).
pub const P010: u32 = u32::from_le_bytes(*b"P010");

/// How a decode buffer's samples sit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// A Y plane and a half-size plane of interleaved U, V (4:2:0: NV12, P010, P012).
    TwoPlanes,
    /// One plane, Y0 U Y1 V for each pair of pixels (4:2:2: YUYV, Y210, Y212).
    Packed422,
    /// One plane, a pixel's Y, U and V together (4:4:4: XYUV, Y410, Y412).
    Packed444,
}

/// A decode buffer's format: its DRM fourcc, the bits a sample holds (in the top of 16 when
/// more than 8, except Y410's 10-bit fields) and how they sit. The renderer imports and
/// samples by it (kestrel-scene `gpu::dmabuf`, `gpu::colour`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    pub fourcc: u32,
    pub bits: u8,
    pub layout: Layout,
}

impl Format {
    /// What VA-API decodes into (vendor/cros-codecs patch 50: the layouts Intel's driver picks,
    /// as ffmpeg's VA-API decoder chooses them), by DRM fourcc.
    pub const ALL: [Format; 9] = [
        Format::new(*b"NV12", 8, Layout::TwoPlanes),
        Format::new(*b"P010", 10, Layout::TwoPlanes),
        Format::new(*b"P012", 12, Layout::TwoPlanes),
        Format::new(*b"YUYV", 8, Layout::Packed422),
        Format::new(*b"Y210", 10, Layout::Packed422),
        Format::new(*b"Y212", 12, Layout::Packed422),
        Format::new(*b"XYUV", 8, Layout::Packed444),
        Format::new(*b"Y410", 10, Layout::Packed444),
        Format::new(*b"Y412", 12, Layout::Packed444),
    ];

    const fn new(fourcc: [u8; 4], bits: u8, layout: Layout) -> Format {
        Format {
            fourcc: u32::from_le_bytes(fourcc),
            bits,
            layout,
        }
    }

    pub fn of(fourcc: u32) -> Option<Format> {
        Format::ALL.into_iter().find(|f| f.fourcc == fourcc)
    }

    /// The format cros-codecs decodes a stream into.
    pub(crate) fn decoded(d: cros_codecs::DecodedFormat) -> Option<Format> {
        Format::of(u32::from(cros_codecs::Fourcc::from(d)))
    }

    /// Bytes a pixel takes in its one plane (packed), or a sample in each plane (two planes).
    pub fn bytes(&self) -> u32 {
        match (self.layout, self.bits) {
            (Layout::TwoPlanes, 8) => 1,
            (Layout::TwoPlanes, _) => 2,
            (Layout::Packed422, 8) => 2,
            (Layout::Packed444, 12) => 8,
            _ => 4,
        }
    }
}

/// `DRM_FORMAT_R8`: one byte per pixel, what the two NV12 planes are allocated as.
const R8: u32 = u32::from_le_bytes(*b"R8  ");

/// Intel's Y tiling (`I915_FORMAT_MOD_Y_TILED`): what iHD decodes into natively on Gen9-12.
const I915_FORMAT_MOD_Y_TILED: u64 = 1 << 56 | 2;

/// The layout a decode buffer is made in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tiling {
    /// Intel's Y tiling: the decoder's own layout.
    Intel,
    /// Rows one after another: what any driver takes, at more memory traffic.
    Linear,
}

impl Tiling {
    /// The layout the decoder on render node `node` decodes into: Intel's tiling on Intel's
    /// kernel drivers (i915, xe), rows on any other (the layouts vendor/cros-codecs patch 50
    /// knows), chosen by the GPU in the machine rather than tried one after the other.
    pub(crate) fn for_node(node: &std::path::Path) -> Result<Self, String> {
        let name = node
            .file_name()
            .ok_or_else(|| format!("{} is not a render node", node.display()))?;
        let link = std::path::Path::new("/sys/class/drm")
            .join(name)
            .join("device/driver");
        let driver = std::fs::read_link(&link).map_err(|e| format!("{}: {e}", link.display()))?;
        Ok(match driver.file_name().and_then(|d| d.to_str()) {
            Some("i915" | "xe") => Self::Intel,
            _ => Self::Linear,
        })
    }
}

/// The plane layout of one DMA-BUF, what `eglCreateImage` needs (EGL_EXT_image_dma_buf_import
/// with modifiers).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Planes {
    /// DRM fourcc (one of [`Format::ALL`]).
    pub fourcc: u32,
    /// DRM format modifier (tiling and compression).
    pub modifier: u64,
    /// The allocation's size (the decoder's coded size, at least the picture's).
    pub coded: (u32, u32),
    /// `(offset, stride)` of the Y and the UV plane, in bytes, within the one buffer (a packed
    /// format's one plane first, the second unused).
    pub planes: [(u32, u32); 2],
}

impl Planes {
    pub fn format(&self) -> Format {
        Format::of(self.fourcc).unwrap_or(Format::ALL[0])
    }
}

/// One decode buffer: its DMA-BUF, the decoder's view of it, and its layout.
#[derive(Debug)]
pub(crate) struct Buffer {
    /// What the renderer imports (kept apart from the decoder's descriptor, a dup of it).
    fd: OwnedFd,
    layout: Planes,
    /// The decoder's view: the same buffer, a descriptor of its own.
    dma: GenericDmaVideoFrame,
    /// The pool generation it was made for: a buffer coming back after the stream changed
    /// size is freed, not reused.
    pub generation: u64,
}

impl Buffer {
    pub fn fd(&self) -> BorrowedFd<'_> {
        self.fd.as_fd()
    }

    pub fn planes(&self) -> Planes {
        self.layout
    }

    /// Whether VA-API takes this buffer as a surface (made and dropped at once): checked on a
    /// stream's first buffer, as cros-codecs panics when the import fails mid-decode.
    pub fn va_takes(&self, display: &Rc<Display>) -> Result<(), String> {
        self.dma.to_native_handle(display).map(drop)
    }
}

/// The render node GBM allocates on. One device per stream, dropped once its buffers are made
/// (an exported DMA-BUF outlives the GBM objects that made it).
pub(crate) struct Gbm {
    device: *mut gbm_sys::gbm_device,
    _node: File,
}

impl Gbm {
    pub fn open(node: &Path) -> Result<Gbm, String> {
        let node = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(node)
            .map_err(|e| format!("{}: {e}", node.display()))?;
        // SAFETY: a live DRM render node descriptor, kept open as long as the device.
        let device = unsafe { gbm_sys::gbm_create_device(node.as_raw_fd()) };
        if device.is_null() {
            return Err("gbm_create_device failed".into());
        }
        Ok(Gbm {
            device,
            _node: node,
        })
    }

    /// A buffer in `format` of `coded` size, laid out in `tiling`. The decoder's view of it is the coded size too (VA-API makes
    /// its surface at the size it is given; the visible size, smaller, cut off the last
    /// macroblock row: every picture failed); what is shown is the frame's display size.
    ///
    /// Desktop Mesa's GBM makes no NV12 buffer object at all (any usage, any modifier: tried on
    /// iris, Mesa 26.3, 2026-11-30, though it says the format is supported), and minigbm's
    /// video-decoder usage (1 << 13) that cros-codecs' own example passes does not exist there.
    /// So the buffer is made the way minigbm makes it inside: one single-channel (R8) buffer
    /// tall enough for both planes, the half-height UV plane starting on a 32-row boundary
    /// (one Y tile; how iHD lays out its own NV12 surfaces), described to VA-API and EGL as
    /// NV12 with that layout and the buffer's modifier. A packed format is one plane, as wide
    /// as its pixels' bytes.
    pub fn frame(
        &self,
        format: Format,
        coded: Resolution,
        tiling: Tiling,
        generation: u64,
    ) -> Result<Buffer, String> {
        let fourcc = format.fourcc;
        // Bytes a row: a sample's or a packed pixel's (the UV plane's pairs are as wide as a Y
        // row).
        let width = coded.width.next_multiple_of(2) * format.bytes();
        let y_rows = coded.height.next_multiple_of(32);
        let uv_rows = match format.layout {
            Layout::TwoPlanes => coded.height.div_ceil(2).next_multiple_of(32),
            Layout::Packed422 | Layout::Packed444 => 0,
        };
        // SAFETY: a live device; the BO is destroyed below in every path.
        let bo = unsafe {
            match tiling {
                Tiling::Intel => gbm_sys::gbm_bo_create_with_modifiers2(
                    self.device,
                    width,
                    y_rows + uv_rows,
                    R8,
                    &I915_FORMAT_MOD_Y_TILED,
                    1,
                    0,
                ),
                Tiling::Linear => gbm_sys::gbm_bo_create(
                    self.device,
                    width,
                    y_rows + uv_rows,
                    R8,
                    gbm_sys::gbm_bo_flags::GBM_BO_USE_LINEAR,
                ),
            }
        };
        if bo.is_null() {
            return Err(format!(
                "gbm: no {tiling:?} buffer for {}x{} {}",
                coded.width,
                coded.height,
                String::from_utf8_lossy(&fourcc.to_le_bytes())
            ));
        }
        // SAFETY: `bo` is live until destroyed at the end of this block.
        let made = unsafe {
            let modifier = gbm_sys::gbm_bo_get_modifier(bo);
            let stride = gbm_sys::gbm_bo_get_stride(bo);
            let fd = gbm_sys::gbm_bo_get_fd(bo);
            gbm_sys::gbm_bo_destroy(bo);
            if fd < 0 {
                Err("gbm: buffer not exported".to_string())
            } else {
                let second = match format.layout {
                    Layout::TwoPlanes => (stride * y_rows, stride),
                    Layout::Packed422 | Layout::Packed444 => (0, 0),
                };
                Ok((OwnedFd::from_raw_fd(fd), modifier, [(0, stride), second]))
            }
        };
        let (fd, modifier, layout) = made?;
        let decoder_fd = fd.try_clone().map_err(|e| format!("dup: {e}"))?;
        let dma = GenericDmaVideoFrame::new(
            vec![File::from(decoder_fd)],
            FrameLayout {
                format: (fourcc.into(), modifier),
                // The decoder's surface is made at this size, so it is the coded one: a
                // picture is decoded in whole macroblocks (16 px for H.264) and VA-API refuses
                // a target narrower than that (a 3640-wide clip is coded 3648 wide and failed
                // its first picture as "internal decoding error"); the frame's own size is the
                // shown part.
                size: coded,
                planes: layout
                    .iter()
                    .take(if format.layout == Layout::TwoPlanes {
                        2
                    } else {
                        1
                    })
                    .map(|&(offset, stride)| PlaneLayout {
                        buffer_index: 0,
                        offset: offset as usize,
                        stride: stride as usize,
                    })
                    .collect(),
            },
        )?;
        Ok(Buffer {
            fd,
            layout: Planes {
                fourcc,
                modifier,
                coded: (coded.width, coded.height),
                planes: layout,
            },
            dma,
            generation,
        })
    }
}

impl Drop for Gbm {
    fn drop(&mut self) {
        // SAFETY: made by gbm_create_device, destroyed once.
        unsafe { gbm_sys::gbm_device_destroy(self.device) };
    }
}

/// Where a buffer goes back when nothing holds it any more.
pub(crate) trait Recycle: Send + Sync {
    fn give_back(&self, buffer: Buffer);
}

/// A buffer lent to the decoder (and, once decoded, to whoever shows it). Dropped by its last
/// holder, it goes back to its pool.
#[derive(Debug)]
pub(crate) struct Pooled {
    /// Taken only in `drop`.
    buffer: ManuallyDrop<Buffer>,
    home: Weak<dyn Recycle>,
}

impl std::fmt::Debug for dyn Recycle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("pool")
    }
}

impl Pooled {
    pub fn new(buffer: Buffer, home: &Arc<dyn Recycle>) -> Pooled {
        Pooled {
            buffer: ManuallyDrop::new(buffer),
            home: Arc::downgrade(home),
        }
    }

    pub fn buffer(&self) -> &Buffer {
        &self.buffer
    }
}

impl Drop for Pooled {
    fn drop(&mut self) {
        // SAFETY: taken once, here, and never used after.
        let b = unsafe { ManuallyDrop::take(&mut self.buffer) };
        if let Some(home) = self.home.upgrade() {
            home.give_back(b);
        }
    }
}

/// The decoder's side: everything but `to_native_handle` is the wrapped frame's, which imports
/// the DMA-BUF into a VA surface for each picture.
impl VideoFrame for Pooled {
    type MemDescriptor = GenericDmaVideoFrame;
    type NativeHandle = Surface<GenericDmaVideoFrame>;

    fn fourcc(&self) -> cros_codecs::Fourcc {
        self.buffer().dma.fourcc()
    }

    fn resolution(&self) -> Resolution {
        self.buffer().dma.resolution()
    }

    fn get_plane_size(&self) -> Vec<usize> {
        self.buffer().dma.get_plane_size()
    }

    fn get_plane_pitch(&self) -> Vec<usize> {
        self.buffer().dma.get_plane_pitch()
    }

    fn map<'a>(&'a self) -> Result<Box<dyn ReadMapping<'a> + 'a>, String> {
        self.buffer().dma.map()
    }

    fn map_mut<'a>(&'a mut self) -> Result<Box<dyn WriteMapping<'a> + 'a>, String> {
        self.buffer.dma.map_mut()
    }

    fn to_native_handle(&self, display: &Rc<Display>) -> Result<Self::NativeHandle, String> {
        self.buffer().dma.to_native_handle(display)
    }
}
