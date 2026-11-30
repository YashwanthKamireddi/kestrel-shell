//! A retained scene and a render thread that plays its animations on its own.
//!
//! Phase 4 groundwork (docs/ROADMAP-v3.md, design in docs/design/RENDER-THREAD.md). The logic
//! thread describes layers and animations and commits them as one [`Transaction`]; the render
//! thread ([`spawn`]) applies committed transactions once the frame may be drawn, steps every
//! running animation from its frame clock, works out what changed (damage) and draws only that.
//! A logic thread that stalls does not stop motion that is already committed, as in Core
//! Animation's render server and Chrome's compositor thread.
//!
//! Nothing in the running shell uses this crate yet.

pub mod anim;
pub mod blur;
pub mod compositor;
pub mod geom;
pub mod gpu;
pub mod live;
pub mod motion;
pub mod pace;
pub mod scene;
mod shadow;
pub mod shape;
pub mod text;
pub mod thread;
pub mod wayland;

pub use anim::Motion;
pub use compositor::{Compositor, DrawCmd, Kind};
pub use geom::{Px, Rect};
pub use scene::{
    Content, Corner, Dial, Driven, Driver, Gradient, Ids, LayerId, Op, Prop, Ring, Transaction,
};
pub use shape::{Shape, ShapeMorph};
pub use thread::{
    Client, Frame, FrameClock, Presented, RenderThread, Sink, on_thread_start, spawn, trace_ms,
    tracing,
};
// The pixel type layers and frames use, for callers that make pictures.
pub use tiny_skia;
