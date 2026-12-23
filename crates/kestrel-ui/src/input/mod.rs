//! Input on a committed view (rune `runtime/input`), one owner per concern. Each keeps its own
//! state in `Ui` and is asked by the commit only through its own methods:
//!
//! - `pointer`: hover, presses (left, right, middle), swipes, drags, wheel handlers;
//! - `scroll`: the scroll boxes, how far each is scrolled, keeping a marked element in view;
//! - `focus`: the keyboard's place among what can be pressed or stepped;
//! - `text`: the field the keyboard types into, carets, selections, edits on their way.

mod focus;
mod pointer;
mod scroll;
mod text;

pub(crate) use focus::Focus;
pub use focus::find_next;
pub(crate) use pointer::Pointer;
pub(crate) use scroll::Scroll;
pub(crate) use text::Typing;
