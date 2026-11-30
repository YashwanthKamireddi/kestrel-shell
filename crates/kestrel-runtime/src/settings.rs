//! What surfaces, outputs and the session lock are: ids and settings.

use smithay_client_toolkit::shell::wlr_layer;
use std::fmt;
use std::ops::BitOr;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_SURFACE_ID: AtomicU64 = AtomicU64::new(1);

/// One surface the app asked for (a layer surface, a window or a lock surface).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SurfaceId(u64);

impl SurfaceId {
    /// A new id, never given out before.
    #[must_use]
    pub fn unique() -> Self {
        Self(NEXT_SURFACE_ID.fetch_add(1, Ordering::Relaxed))
    }
}

impl fmt::Display for SurfaceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SurfaceId({})", self.0)
    }
}

/// The edges a layer surface is anchored to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Anchor(u32);

impl Anchor {
    pub const NONE: Self = Self(0);
    pub const TOP: Self = Self(1);
    pub const BOTTOM: Self = Self(2);
    pub const LEFT: Self = Self(4);
    pub const RIGHT: Self = Self(8);

    #[must_use]
    pub fn all() -> Self {
        Self::TOP | Self::BOTTOM | Self::LEFT | Self::RIGHT
    }

    #[must_use]
    pub fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub(crate) fn to_sctk(self) -> wlr_layer::Anchor {
        let mut a = wlr_layer::Anchor::empty();
        for (ours, theirs) in [
            (Self::TOP, wlr_layer::Anchor::TOP),
            (Self::BOTTOM, wlr_layer::Anchor::BOTTOM),
            (Self::LEFT, wlr_layer::Anchor::LEFT),
            (Self::RIGHT, wlr_layer::Anchor::RIGHT),
        ] {
            if self.contains(ours) {
                a |= theirs;
            }
        }
        a
    }
}

impl BitOr for Anchor {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

/// The layer a layer surface sits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Layer {
    Background,
    Bottom,
    #[default]
    Top,
    Overlay,
}

impl Layer {
    pub(crate) fn to_sctk(self) -> wlr_layer::Layer {
        match self {
            Self::Background => wlr_layer::Layer::Background,
            Self::Bottom => wlr_layer::Layer::Bottom,
            Self::Top => wlr_layer::Layer::Top,
            Self::Overlay => wlr_layer::Layer::Overlay,
        }
    }
}

/// Whether a layer surface takes the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum KeyboardInteractivity {
    #[default]
    None,
    Exclusive,
    OnDemand,
}

impl KeyboardInteractivity {
    pub(crate) fn to_sctk(self) -> wlr_layer::KeyboardInteractivity {
        match self {
            Self::None => wlr_layer::KeyboardInteractivity::None,
            Self::Exclusive => wlr_layer::KeyboardInteractivity::Exclusive,
            Self::OnDemand => wlr_layer::KeyboardInteractivity::OnDemand,
        }
    }
}

/// One output (monitor), numbered in the order the compositor announced them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OutputId(pub(crate) u32);

impl OutputId {
    /// An id made up by the app, for its tests (a screen without a compositor).
    #[doc(hidden)]
    #[must_use]
    pub const fn for_tests(n: u32) -> Self {
        Self(n)
    }
}

impl fmt::Display for OutputId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "OutputId({})", self.0)
    }
}

/// What the compositor says about an output.
#[derive(Debug, Clone)]
pub struct OutputInfo {
    pub id: OutputId,
    pub name: String,
    /// The compositor's description ("make model serial (connector)" on Hyprland), if any.
    pub description: Option<String>,
    pub scale_factor: i32,
    pub logical_size: Option<(i32, i32)>,
    pub make: String,
    pub model: String,
}

/// An output connected, changed or gone.
#[derive(Debug, Clone)]
pub enum OutputEvent {
    Added(OutputInfo),
    Removed(OutputId),
    InfoChanged(OutputInfo),
}

/// What the compositor says about the session lock this client asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockEvent {
    /// The session is locked: every output shows lock surfaces (or the compositor's own blank)
    /// and nothing else gets input until this client unlocks.
    Locked,
    /// The lock is over without this client unlocking: the compositor refused it (another
    /// locker holds the session, or it has no session lock) or ended it itself.
    Finished,
}

/// A layer surface's settings.
#[derive(Debug, Clone)]
pub struct LayerShellSettings {
    pub anchor: Anchor,
    pub layer: Layer,
    pub exclusive_zone: i32,
    pub keyboard_interactivity: KeyboardInteractivity,
    /// Width and height; 0 (or `None`) lets the compositor choose along anchored edges.
    pub size: Option<(u32, u32)>,
    /// Top, right, bottom, left.
    pub margin: (i32, i32, i32, i32),
    pub namespace: String,
    /// The output it goes on; `None` lets the compositor choose.
    pub output: Option<OutputId>,
}

impl Default for LayerShellSettings {
    fn default() -> Self {
        Self {
            anchor: Anchor::NONE,
            layer: Layer::Top,
            exclusive_zone: 0,
            keyboard_interactivity: KeyboardInteractivity::None,
            size: None,
            margin: (0, 0, 0, 0),
            namespace: String::from("kestrel"),
            output: None,
        }
    }
}

/// An ordinary window's settings.
#[derive(Debug, Clone)]
pub struct WindowSettings {
    pub title: String,
    /// The app id compositors match rules on ("kestrel-settings").
    pub app_id: String,
    /// Its size until the compositor picks one (a floating window keeps it).
    pub size: (u32, u32),
    pub min_size: (u32, u32),
}

/// A rectangle of a surface, in its coordinates: where it takes the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputRegionRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}
