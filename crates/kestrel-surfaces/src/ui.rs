//! The design kit (crates/kestrel-kit) for the shell's surfaces: their views send the surfaces'
//! own message (`panels::Message`: each surface's, and what one asks of the shell, which
//! `app::dispatch::panels` maps to the shell's message). Everything else is the kit's own.

pub use kestrel_kit::ui::*;

pub mod core {
    pub use kestrel_kit::ui::core::*;

    /// What a press of a surface's view asks for.
    pub type Outbox = kestrel_kit::ui::core::Outbox<crate::panels::Message>;
    /// A surface's view.
    pub type View = kestrel_kit::ui::core::View<crate::panels::Message>;
}
