//! kestrel's runtime: the Wayland connection and its surfaces (layer surfaces, ordinary
//! windows, session lock surfaces), input and outputs, and the app's tasks and subscriptions on
//! tokio. It draws nothing: the app takes every surface over once the compositor configured it
//! ([`hand_over`]) and draws it with its own renderer (`kestrel-scene`).
//!
//! The app is an update function over its state (as Elm, iced and every retained-state UI
//! has it): messages come from input, outputs, the session lock, configures, its tasks and its
//! subscriptions, one at a time, on this loop's thread.

pub mod activation;
mod cursor;
pub mod event;
pub mod geom;
mod handover;
mod run;
pub mod settings;
pub mod subscription;
pub mod task;
mod wayland;

pub use cursor::{CursorShape, set_cursor};
pub use event::Event;
pub use event::{keyboard, mouse, window};
pub use geom::{Point, Rectangle, Size};
pub use handover::{
    Below, Handover, Lease, Placer, configured_size, connection, hand_over, hand_over_below,
    set_committer,
};
pub use run::{Application, Error, application};
pub use settings::{
    Anchor, InputRegionRect, KeyboardInteractivity, Layer, LayerShellSettings, LockEvent,
    OutputEvent, OutputId, OutputInfo, SurfaceId, WindowSettings,
};
pub use subscription::{Subscription, stream, time};
pub use task::Task;
pub use wayland::{last_press, layer_holds_keyboard, modifiers};
