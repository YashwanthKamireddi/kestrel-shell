//! The island's moments, what the bar shows of what just happened: its pop-up (`Osd`: what it
//! is about, what it shows), a flash and the card it opens into, and the one thing that needs
//! you (`Attention`). The shell makes and times them (`app::say`, `app::attention`); the
//! bar's modules draw them (`island`). Here, below both, so a module never names the shell.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::panels;
use crate::services::agents::Session;
use crate::services::{self, audio};
use crate::ui::Icon;

/// The island's pop-up (DESIGN-v2 §12 rule 3): what it is about (`kind`, which decides where
/// it shows and what a click on it does), what it shows, and until when. Made in one place,
/// `App::say` (src/app/say.rs); its time is its row's in that table (`hold`).
#[derive(Clone, Debug)]
pub struct Osd {
    pub kind: PopUp,
    pub shows: Shows,
    pub until: Instant,
    /// How long it shows, from when it shows, and again in full once the pointer leaves it
    /// (`App::leave_moment`): a level `HOLD_OSD`, words, to be read, `HOLD_EVENT`.
    pub hold: Duration,
    /// What a click on it does (`PopUp::press`; Undo for what can be undone).
    pub action: Option<panels::Message>,
}

/// What a pop-up shows. A level is read where it lives as it is drawn (the sound server's
/// state for the volume and the microphone) or as its source read it back (the backlight from
/// the kernel, the keyboard light from UPower): never the level asked for.
#[derive(Clone, Debug)]
pub enum Shows {
    /// The sound output's level and mute, from the sound server's state.
    Volume,
    /// The microphone on or off, from the sound server's state.
    Mic,
    /// Another level, 0 to 1, as read back: brightness, the keyboard light.
    Level(Icon, f32),
    /// Words: a state ("Caps Lock on"), a layout, a reply; a second line, and an app's own
    /// icon file in the glyph's place (an app muted by its window: the one prepared for the
    /// sound lists, so nothing is decoded while drawing).
    Words {
        icon: Icon,
        title: String,
        sub: Option<String>,
        picture: Option<std::path::PathBuf>,
    },
    /// Dictation under way: listening while the key is held (the microphone's level as voxtype
    /// hears it, `App::dictation_level`), then writing until the words are typed.
    Dictation(Dictating),
}

/// What dictation is doing, as its pop-up shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dictating {
    /// The key is held: the microphone glyph and its live level.
    Listening,
    /// The key was let go: the words are being made and typed.
    Writing,
}

/// What a pop-up is about. Only a key press whose result is otherwise unseen pops up (DESIGN-v2
/// §12 rule 3): the volume, brightness, the microphone, Caps and Num Lock, the layout; and a
/// reply to something the user did that failed, in words, or whose result shows nowhere else (a
/// capture's countdown, the paste stack). A device, the charger, a song, a mode, the sound
/// output and something copied show where they live. Every pop-up shows over a fullscreen
/// window too (`modules::island::over_fullscreen`), as macOS shows its volume over a fullscreen
/// video.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopUp {
    /// Volume, brightness, the microphone, an app's sound: their home is the Desk's levels.
    Levels,
    /// Caps and Num Lock, the keyboard layout and backlight.
    Keyboard,
    /// What the user just did failed (why, in words), or where it stands when that shows nowhere
    /// else (a capture's countdown, the paste stack).
    Reply,
    /// Dictation's key held, then its words being made: it lasts while dictation does
    /// (`App::osd_lasts`), not for a time, and is dictation's one place on screen (the privacy
    /// item leaves its microphone to it; voxtype sends no notifications).
    Dictation,
}

impl PopUp {
    /// The Desk's pages that show the same thing: while one is open, a pop-up of this kind
    /// says nothing new (`App::pop_up_shows`).
    pub fn homes(self) -> &'static [panels::desk::DeskPage] {
        use panels::desk::DeskPage;
        match self {
            PopUp::Levels => &[DeskPage::Main, DeskPage::Sound],
            PopUp::Keyboard | PopUp::Reply | PopUp::Dictation => &[],
        }
    }

    /// What a click on its pop-up does: a level opens its home, the Desk's levels (opened
    /// there, never closed: a toggle closed the Desk when it was open on another page); words
    /// have nowhere to go (before, every reply opened the Desk, and with no action the island
    /// opened the Calendar); dictation under way is cancelled, nothing typed (as a press on a
    /// recording's mark stops it).
    pub fn press(self) -> Option<panels::Message> {
        match self {
            PopUp::Levels => Some(panels::Message::Run(crate::api::Command::Open(
                crate::api::Route::Desk(panels::desk::DeskPage::Main),
            ))),
            PopUp::Dictation => Some(panels::Message::CancelDictation),
            PopUp::Keyboard | PopUp::Reply => None,
        }
    }
}

/// A moment the island shows instead of its usual content (something was copied, a
/// screenshot taken), then goes.
pub struct Flash {
    pub icon: Icon,
    pub title: String,
    pub detail: String,
    pub until: Instant,
    /// What a click on it does: open the screenshot or recording, open the clipboard, stop
    /// the recording.
    pub action: Option<panels::Message>,
    /// The card it opens into under the island while the pointer is on it.
    pub card: Option<FlashCard>,
}

/// The island's key for what a pop-up or flash shows: the same moment again (a level changing,
/// the same event repeated) keeps it and changes in place; anything else is a new key, so the
/// old one's layers go and the new one's are made whole.
fn moment_key(tag: &str, parts: impl std::hash::Hash) -> String {
    use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
    let h = BuildHasherDefault::<DefaultHasher>::default().hash_one(parts);
    format!("{tag}-{h:x}")
}

impl Osd {
    /// See `moment_key`: a level is keyed by what it is the level of (the volume and the
    /// microphone whatever they read now); words by everything they say.
    pub fn key(&self) -> String {
        match &self.shows {
            Shows::Volume => "osd-volume".into(),
            Shows::Mic => "osd-mic".into(),
            Shows::Level(icon, _) => moment_key("osd-level", icon),
            Shows::Words {
                icon,
                title,
                sub,
                picture,
            } => moment_key("osd-text", (icon, title, sub, picture)),
            Shows::Dictation(Dictating::Listening) => "osd-listening".into(),
            Shows::Dictation(Dictating::Writing) => "osd-writing".into(),
        }
    }

    /// Its words, if it says some (the microphone's are read from `audio`).
    pub fn words(&self, audio: &audio::State) -> Option<String> {
        match &self.shows {
            Shows::Words { title, .. } => Some(title.clone()),
            Shows::Mic => Some(mic_words(audio).1.into()),
            Shows::Volume | Shows::Level(..) | Shows::Dictation(_) => None,
        }
    }
}

/// The microphone as its pop-up says it, from the sound server's state: its glyph and words
/// (off, not "at 0": an empty level read as the microphone at 0, as macOS and iOS say it).
pub fn mic_words(audio: &audio::State) -> (Icon, &'static str) {
    if audio.source().is_none_or(|d| d.muted) {
        (Icon::MicOff, "Microphone muted")
    } else {
        (Icon::Mic, "Microphone on")
    }
}

impl Flash {
    /// See `moment_key`.
    pub fn key(&self) -> String {
        moment_key("flash", (self.icon, &self.title, &self.detail))
    }
}

/// A flash's expanded card (`modules::island::card::expanded_core`).
#[derive(Clone, Debug)]
pub enum FlashCard {
    /// A screenshot: its picture and what can be done with it, through its entry in the
    /// notification list (`note`: Open, Edit, Copy, and Save unless it is saved).
    Shot {
        note: u32,
        file: String,
        saved: bool,
        preview: Option<crate::ui::Picture>,
    },
    /// Text copied: its first lines, and the clipboard's history a click away; `read`: the
    /// text kestrel read off the screen, whole, when that is what was copied (its Send).
    Copied {
        text: String,
        read: Option<Arc<str>>,
    },
    /// A colour picked (`kestrel pick colour`): its swatch, and its other formats to copy.
    Colour {
        rgb: crate::panels::picker::colour::Rgb,
    },
    /// Time for a break (`[screentime] break_after_minutes`): Snooze 10 min and Done.
    Break,
    /// A QR code read (`kestrel pick qr`): what it holds, and Open for a link or Join for a
    /// Wi-Fi network.
    Qr(QrCard),
}

/// What a QR code read off the screen holds, as its card shows it.
#[derive(Clone, Debug)]
pub enum QrCard {
    /// A link (`https:`, `mailto:`, …): opened by its default app.
    Link(String),
    /// A Wi-Fi network: joined through NetworkManager.
    Wifi(services::qr::Wifi),
    Text(String),
}

impl QrCard {
    /// What `text` (a code's) is.
    pub fn of(text: &str) -> QrCard {
        let t = text.trim();
        if let Some(w) = services::qr::parse_wifi(t) {
            return QrCard::Wifi(w);
        }
        let scheme = t.split_once(':').map(|(s, _)| s.to_ascii_lowercase());
        let link = !t.contains(char::is_whitespace)
            && matches!(
                scheme.as_deref(),
                Some("http" | "https" | "mailto" | "tel" | "sms" | "geo" | "matrix")
            );
        if link {
            QrCard::Link(t.to_string())
        } else {
            QrCard::Text(text.to_string())
        }
    }
}

/// What needs you now.
#[derive(Clone, Copy, Debug)]
pub enum Attention<'a> {
    /// A coding agent in the queue (`App::agent_queue`: one waiting for you, else a finished
    /// turn not yet seen; in a run, the one the run shows), and how many the queue holds.
    Agent(&'a Session, usize),
    /// A timer or an alarm rang and waits to be dismissed (a click, or acting on the slot):
    /// its glyph, its name, what it was, and how many rang.
    Rang(Icon, &'a str, &'a str, usize),
    /// The timer is about to end: what is left, in ms.
    Timer(u64),
    /// The battery is nearly empty and running down: its charge in percent.
    Battery(f32),
    /// Hyprland's configuration has a mistake: its first line as Hyprland says it, and how
    /// many there are.
    Config(&'a str, usize),
    /// A check failed on the user's own branch: its repository and its runs.
    Ci(&'a crate::services::ci::Repo, &'a crate::services::ci::Run),
}

/// The file a Hyprland configuration mistake is in: the path it names ("… in file PATH at
/// line N …", or the first absolute path in it), else Hyprland's own configuration folder.
pub fn config_file(error: &str) -> String {
    let named = error
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| matches!(c, ':' | ',' | '"' | '\'' | '(' | ')')))
        .find(|w| w.starts_with('/') || w.starts_with("~/"));
    match named {
        Some(p) => p.to_string(),
        None => {
            let home = std::env::var("HOME").unwrap_or_default();
            format!("{home}/.config/hypr")
        }
    }
}

/// The line a Hyprland configuration mistake is on, if it says ("line 12", "12:").
pub fn config_line(error: &str) -> Option<u32> {
    let words: Vec<&str> = error.split_whitespace().collect();
    words
        .windows(2)
        .find(|w| w[0].eq_ignore_ascii_case("line"))
        .and_then(|w| w[1].trim_end_matches([':', ',']).parse().ok())
}
