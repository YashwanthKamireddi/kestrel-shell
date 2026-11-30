//! The pointer's image over kestrel's surfaces, by name (wp_cursor_shape_v1): the compositor
//! draws it from the user's cursor theme, as GTK 4 and Qt ask for theirs. The app says which
//! one it wants after handling a pointer event ([`set_cursor`]); the loop sends it once it has
//! handled what came in, and only when it changed.

use std::cell::Cell;

/// The pointer's image: the arrow, or the text beam over a text field (GTK 4's `text`
/// cursor on entries, macOS's I-beam on text fields; buttons keep the arrow on both).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorShape {
    #[default]
    Default,
    Text,
    /// A cross, for choosing a point or a region of the screen (the screen picker).
    Crosshair,
    /// No pointer image: the app draws its own marker (the colour picker's reticle, which a
    /// copy of the screen around the point never contains, where a pointer drawn by the
    /// compositor can be).
    Hidden,
}

thread_local! {
    static WANTED: Cell<CursorShape> = const { Cell::new(CursorShape::Default) };
}

/// The image the pointer should have over the surface it is on now.
pub fn set_cursor(shape: CursorShape) {
    WANTED.set(shape);
}

pub(crate) fn wanted() -> CursorShape {
    WANTED.get()
}

/// The pointer entered a surface: it shows the arrow until the app asks for another image
/// (Wayland wants the image set on every enter).
pub(crate) fn entered() {
    WANTED.set(CursorShape::Default);
}
