//! kestrel's surfaces (docs/BUILD-SPLIT-2026-12-15.md): the panels, each seeing its state and
//! the shell's read-only context (`panels::cx::Cx`) and sending its own message; the bar's
//! modules, seeing their model (`modules::Model`); the shell's drawing (the bar, the frame, what
//! hangs from them). They never see the shell's `App`: it builds what they see and carries out
//! what they ask (`app::route`, `app::cx`). The shell names these modules as its own.

pub mod agent_setup;
pub mod history;
pub mod keymap;
pub mod look;
pub mod modules;
pub mod panels;
pub mod screentime;
pub mod shell;
pub mod ui;

use kestrel_api as api;
use kestrel_api::paste;
use kestrel_config::{clocks, config, disk, hypr_settings, placeholders, state};
use kestrel_guard as guard;
use kestrel_kit::theme;
use kestrel_lua as lua;
use kestrel_services as services;
