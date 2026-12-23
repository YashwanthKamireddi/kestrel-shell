//! A retained scene and a render thread that draws it on its own.
//!
//! The logic thread describes layers and commits them as one [`Transaction`]; the render thread
//! ([`spawn`]) applies committed transactions once the frame may be drawn, sets what a driver
//! follows (a live source, [`Driver`]), works out what changed (damage) and draws only that.
//! Every change is drawn at once: nothing here moves on its own.

pub mod blur;
pub mod compositor;
pub mod geom;
pub mod gpu;
pub mod ink;
pub mod live;
pub mod pace;
pub mod scene;
mod shadow;
pub mod starter;
pub mod text;
pub mod thread;
pub mod wayland;

pub use compositor::{CONTINUOUS, Compositor, DrawCmd, Kind};
pub use geom::{Px, Rect};
pub use scene::{
    Content, Corner, Driven, Driver, Gradient, Ids, LayerId, Op, Place, Prop, Ring, Transaction,
};
#[cfg(feature = "devtools")]
pub use thread::stall_next_present;
pub use thread::{
    Client, Frame, FrameClock, Lit, Mark, RenderThread, STUCK_AFTER, Sink, Stuck, deferred_wakes,
    forget_kept_thread, on_context, on_lit, on_thread_start, spawn, stuck, trace_ms, tracing,
};
// The pixel type layers and frames use, for callers that make pictures.
/// A picture in GPU memory (`scene::Content::Frame`).
pub use kestrel_services::gpu_frame::{GpuFrame, LiveFrame};
pub use tiny_skia;
