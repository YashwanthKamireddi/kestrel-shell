//! The screen frame's pieces (full style) and the panels' gap under the bar.

/// Gap between the pills and a floating panel.
pub const FLOAT_GAP: f32 = 6.0;

/// Which piece of the frame a strip surface draws (`shell::frame`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Edge {
    Left,
    Right,
    /// The bottom band plus both bottom inner corners.
    Bottom,
}
