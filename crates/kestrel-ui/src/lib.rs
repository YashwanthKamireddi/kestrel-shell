//! kestrel's own UI core (docs/design/CORE.md): views return a keyed tree of plain elements
//! ([`El`]); the tree is laid out with taffy at its target state and committed to the render
//! thread's scene as differences only, so every change of size, place or colour animates there,
//! whatever this thread is doing. Shapes after rune (anomalyco/rune, MIT): `el.rs` for the
//! element, `runtime/commit.rs` for the commit, `runtime/input` for input.
//!
//! `ui.rs` holds a surface's `Ui`; `commit.rs` the diff into the scene; `input/` the view state
//! input keeps, one owner each: pointer, scroll, focus, text; `id.rs` element identity.

mod commit;
mod el;
mod field;
mod id;
mod input;
mod layout;
mod ui;

pub use el::{
    Away, El, Handler, Kick, PressScale, Ripple, ScrollHandler, Wheel, WheelHandler, col, dial, el,
    fillet, image, ring, row, shape, text,
};
pub use field::{Caret, Edit, FieldLook, InputHandler, field, secret_field};
pub use id::Id;
pub use kestrel_scene::text::TextRun;
pub use kestrel_scene::{Motion, Shape};
pub use layout::{Measurer, measure};
pub use ui::{Placed, Ui};
