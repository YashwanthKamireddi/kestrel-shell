//! Video for live wallpapers, in pure Rust: containers read by re_mp4 and matroska-demuxer,
//! pictures decoded by the GPU through VA-API with ChromeOS's cros-codecs (H.264, HEVC, VP8,
//! VP9, AV1), straight into DMA-BUFs the renderer imports into EGL. No ffmpeg, GStreamer or
//! mpv, no helper process, no picture ever copied by the CPU. Animated GIFs play through the
//! same player, decoded on the CPU into RGBA canvases. Design: docs/LIVE-WALLPAPER.md.
//!
//! No UI and no Wayland here: a [`Player`] hands out [`Frame`]s (a DMA-BUF and its layout, or
//! a GIF's pixels); kestrel-scene draws them (`gpu::dmabuf`), the shell decides when a clip
//! plays.

mod buffers;
pub mod caps;
pub mod colour;
mod demux;
mod gif;
mod player;

pub use buffers::{Format, Layout, NV12, P010, Planes};
pub use demux::{Codec, Demuxer, Info, Packet, is_video};
pub use gif::is_gif;
pub use player::{Frame, Options, Picture, Player, Status, on_thread_start, playable, probe};

/// Whether a file starting with `head` (its first 12 bytes or more) is something [`Player`]
/// plays: a container (MP4/MOV, Matroska/WebM) or a GIF, by content, not by name.
pub fn is_clip(head: &[u8]) -> bool {
    is_video(head) || is_gif(head)
}
