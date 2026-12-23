//! How times and temperatures are written, and the faces apps are given: plain choices the
//! config holds and the UI kit writes with (`ui::fmt`, `theme` re-export them). They lived in the
//! kit, which made the config, and every crate under the surfaces, depend on the renderer and
//! the video decoder (STRUCTURE-AUDIT 2026-12-17 #6).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

// `[clock] format`: how every clock time is written (a plain comment: a doc comment would be the
// config schema's description).
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
pub enum ClockFormat {
    /// 24-hour
    #[default]
    #[serde(rename = "24h")]
    H24,
    /// 12-hour
    #[serde(rename = "12h")]
    H12,
}

// `weather_units`: how every temperature is written (the same).
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Units {
    /// °C
    #[default]
    Celsius,
    /// °F
    Fahrenheit,
}

/// The face apps are given (Qt and GTK through `look`, hyprlock through `apptheme`): an
/// installed family, since apps cannot read the shell's embedded ones (the package depends on
/// ttf-rubik-vf for it). The shell's own text is set in its embedded Inter (`text::Face`).
pub const FONT_NAME: &str = "Rubik";
/// The monospace face before `[look] mono` names one (`mono`), and the one apps are given.
pub const MONO_NAME: &str = "JetBrainsMono Nerd Font";
