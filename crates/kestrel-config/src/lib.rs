//! kestrel's config and state, below the command API and the surfaces
//! (docs/BUILD-SPLIT-2026-12-15.md): config.toml read (each wrong key keeping its last good
//! value), checked and written; state.toml; the disk writer that orders those writes; the
//! clocks; snippet placeholders; Hyprland's settings kestrel writes. The shell names these
//! modules as its own (`crate::config`, `crate::state`, …).

pub mod clocks;
pub mod config;
pub mod disk;
pub mod format;
pub mod hypr_settings;
pub mod placeholders;
pub mod state;

use kestrel_guard as guard;
use kestrel_services as services;
