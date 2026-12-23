//! The registry's commands as rows (Raycast lists every command it has): what `kestrel <verb>`
//! does from a keybind or a script, found here by typing, so no feature is reachable only from
//! a terminal (a rule, 2026-12-14). Each row holds the typed `api::Command` it sends, never a
//! line of text. The verbs that are no feature of their own are left out on purpose: `osd`
//! (a lock key's note, sent by the key itself), `close` (closes this), `q`, `mcp`, `subscribe`,
//! `health`, `dmenu`, `share-pick` and `agent event|status|answer` (doors for scripts, agents
//! and the prompt), and `wallpaper` (a question answered on its socket: Settings › Wallpaper
//! has its switch).

use super::*;
use crate::api::{Area, Command as Api, Media, Notify, Paste, Pick, Volume};

/// One command row: its title, the everyday words it is also found by, its glyph, and what it
/// sends.
pub struct Verb {
    pub title: &'static str,
    pub words: &'static str,
    pub icon: Icon,
    pub command: fn() -> Api,
}

const fn verb(title: &'static str, words: &'static str, icon: Icon, command: fn() -> Api) -> Verb {
    Verb {
        title,
        words,
        icon,
        command,
    }
}

/// Every command row, in the order equals are listed. A screenshot's rows carry its area's
/// glyph, as the capture surface draws its Region, Window and Screen.
pub const VERBS: &[Verb] = &[
    verb(
        "Screenshot of the screen",
        "capture screen shot print grab",
        Icon::Monitor,
        || Api::Screenshot {
            area: Area::Screen,
            copy: false,
        },
    ),
    verb(
        "Screenshot of a region",
        "capture snip area part shot",
        Icon::Crop,
        || Api::Screenshot {
            area: Area::Region,
            copy: false,
        },
    ),
    verb(
        "Screenshot of a window",
        "capture shot app",
        Icon::AppWindow,
        || Api::Screenshot {
            area: Area::Window,
            copy: false,
        },
    ),
    verb(
        "Record the screen",
        "recording video capture screencast",
        Icon::Video,
        || Api::Record {
            area: Area::Screen,
            sound: crate::panels::capture::Sound::None,
        },
    ),
    verb(
        "Record a region",
        "recording video capture area",
        Icon::Video,
        || Api::Record {
            area: Area::Region,
            sound: crate::panels::capture::Sound::None,
        },
    ),
    verb(
        "Pick a colour",
        "color picker eyedropper hex",
        Icon::Pipette,
        || Api::Pick(Pick::Colour),
    ),
    verb(
        "Copy text from the screen",
        "ocr read text recognise",
        Icon::Type,
        || Api::Pick(Pick::Text),
    ),
    verb(
        "Read a QR code",
        "qr scan code barcode",
        Icon::QrCode,
        || Api::Pick(Pick::Qr),
    ),
    verb(
        "Mute sound",
        "volume silence speakers audio",
        Icon::VolumeX,
        || Api::Volume(Volume::Mute),
    ),
    verb(
        "Mute the app in front",
        "volume silence app window",
        Icon::VolumeX,
        || Api::Volume(Volume::App(None)),
    ),
    verb(
        "Mute the microphone",
        "mic microphone silence call unmute",
        Icon::MicOff,
        || Api::MicMute,
    ),
    verb(
        "Play or pause",
        "music media song track",
        Icon::Play,
        || Api::Media(Media::PlayPause),
    ),
    verb(
        "Next track",
        "music media song skip",
        Icon::SkipForward,
        || Api::Media(Media::Next),
    ),
    verb(
        "Previous track",
        "music media song back",
        Icon::SkipBack,
        || Api::Media(Media::Previous),
    ),
    verb(
        "Open the file manager",
        "files folders browse home",
        Icon::Folder,
        || Api::OpenDefault {
            kind: "files".into(),
            path: String::new(),
        },
    ),
    verb(
        "Show the keys pressed",
        "keys shortcuts screencast keystrokes",
        Icon::Keyboard,
        || Api::Keys,
    ),
    verb(
        "Keyboard to the bar",
        "bar buttons keyboard navigate",
        Icon::Keyboard,
        || Api::FocusBar,
    ),
    verb(
        "Act on the newest notification",
        "notification open reply banner",
        Icon::Bell,
        || Api::Notification(Notify::Act),
    ),
    verb(
        "Dismiss the newest notification",
        "notification close banner",
        Icon::BellOff,
        || Api::Notification(Notify::Dismiss),
    ),
    verb(
        "Show the last notification again",
        "notification restore banner again",
        Icon::BellRing,
        || Api::Notification(Notify::Restore),
    ),
    verb(
        "Go to the agent waiting for you",
        "agent claude next waiting needs",
        Icon::Claude,
        || Api::AgentNext,
    ),
    verb(
        "Clear the paste stack",
        "paste stack queue clipboard empty",
        Icon::List,
        || Api::Paste(Paste::Clear),
    ),
];

impl Verb {
    /// How well it matches `q`, scored as the other commands are (its title counts most).
    fn score(&self, q: &str) -> Option<i32> {
        [
            apps::score_word(q, self.title).map(|v| v * 3),
            // Its everyday words count less than an app's: "folders" is Dolphin first.
            apps::score_word(q, self.words).map(|v| v / 2),
        ]
        .into_iter()
        .flatten()
        .max()
    }
}

/// The command rows `q` finds, best first (two letters at least, as the others).
/// `stacked`: how many are on the paste stack (clearing an empty one is no command to offer).
pub(super) fn found<'a>(q: &str, stacked: usize) -> Vec<(i32, Entry<'a>)> {
    let mut v: Vec<(i32, Entry<'a>)> = VERBS
        .iter()
        .filter(|v| stacked > 0 || !matches!((v.command)(), Api::Paste(Paste::Clear)))
        .filter_map(|r| Some((r.score(q)?, Entry::Verb(r))))
        .collect();
    v.sort_by_key(|p| std::cmp::Reverse(p.0));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every registry verb a person uses is a row here or elsewhere in Command (panels,
    /// Settings pages, switches, clocks, the clipboard's pastes, apps, back), or is named above
    /// as a door for scripts.
    #[test]
    fn every_verb_has_a_row_or_a_reason() {
        let elsewhere = [
            "toggle",
            "open",
            "settings",
            "focus",
            "game-mode",
            "timer",
            "stopwatch",
            "alarm",
            "paste",
            "app",
            "back",
            // The island's level-3 slot is its row: a press on it.
            "attention",
            "agent next",
            "volume",
            "brightness",
            // Alt+Tab held: the switcher is its own key (Command's Windows scope switches).
            "switch",
            // Right Alt held: dictation is its key, pressed and let go; its pop-up cancels.
            "dictation",
            // The system's switches, power modes and the session: Command's own Switch,
            // power-mode and Session rows (`search::Switch`, `search::Command`).
            "wifi",
            "bluetooth",
            "airplane",
            "dnd",
            "night-light",
            "caffeine",
            "warp",
            "tailscale",
            "present",
            "power-mode",
            "session",
        ];
        let doors = [
            "close",
            "osd",
            "q",
            "mcp",
            "subscribe",
            "health",
            "dmenu",
            "share-pick",
            "agent",
            "agent answer",
            "agent status",
            "wallpaper",
        ];
        let here: Vec<&str> = VERBS.iter().map(|v| (v.command)().name()).collect();
        for v in crate::api::VERBS {
            assert!(
                here.iter().any(|h| h.starts_with(v.name))
                    || elsewhere.contains(&v.name)
                    || doors.contains(&v.name),
                "{} has no row",
                v.name
            );
        }
        assert!(found("screenshot", 0).len() >= 3);
        assert!(
            matches!(found("ocr", 0).first(), Some((_, Entry::Verb(v))) if v.title == "Copy text from the screen")
        );
        assert!(found("paste stack", 0).is_empty() && !found("paste stack", 2).is_empty());
    }
}
