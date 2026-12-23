//! kestrel's own UI core (docs/design/CORE.md): views return a keyed tree of plain elements
//! ([`El`]); the tree is laid out with taffy and committed to the render thread's scene as
//! differences only: what changed is drawn again there, at once. Shapes after rune
//! (anomalyco/rune, MIT): `el.rs` for the element, `runtime/commit.rs` for the commit,
//! `runtime/input` for input.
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
    CarryHandler, El, Handler, ScrollHandler, Wheel, WheelHandler, col, el, fillet, frame, image,
    ink, ring, row, text,
};
pub use field::{Caret, Edit, FieldLook, InputHandler, field, secret_field};
pub use id::Id;
pub use input::find_next;
pub use kestrel_scene::text::TextRun;
pub use layout::{Measurer, measure};
pub use ui::{Placed, Ui};
