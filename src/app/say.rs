//! The one door for everything kestrel shows or sounds by itself (docs/research/
//! POPUPS-2026-12-16.md, Part 3.4). A producer says what happened (`Said`: what it is about,
//! never where it shows); `rule`, one table with one row per kind, decides its channel, its
//! class, how long it stays and its sound; `App::say` carries that out. The channels' own
//! functions (the island's pop-up and flash, a banner, an entry in the list, a sound) are
//! private to this file, so no producer can pick a channel, or add a second one, by itself:
//! before, about fifty call sites in twenty files each chose their own, and the same thing
//! reached the user twice (the research's Part 1.3).
//!
//! The rows say what each producer did before the door (e70e2a95), gate for gate: the noise
//! the research found is taken out row by row from here, each a change to this table.

use super::*;
use crate::config::Tell;
use crate::panels::registry::{Fullscreen, Layer, rank};
use services::agents::Status;

/// Everything kestrel may say by itself, by what it is about. Where and how it shows is the
/// table's (`rule`), never the producer's.
#[derive(Clone, Debug)]
pub(crate) enum Said {
    // --- The user's keys, and what they made ---------------------------------------------------------
    /// The output's level after the volume keys stepped it (Settings > Sound's step).
    VolumeKey,
    /// The output's level otherwise: the mute key, the wheel on the volume, the rig's preview.
    Volume,
    /// The microphone on or off, after its key.
    Mic,
    /// The screen's brightness as read back after the user's keys or the wheel, 0 to 1.
    Brightness(f32),
    /// The keyboard's light after its key, 0 to 1.
    KeyboardLight(f32),
    /// Caps Lock or Num Lock (`name`), after its key.
    Lock { name: &'static str, on: bool },
    /// The keyboard layout Hyprland reports now.
    Layout(String),
    /// The focused window's app muted or heard again: its name and its icon file.
    AppMuted {
        name: String,
        muted: bool,
        picture: Option<std::path::PathBuf>,
    },
    /// Dictation under way.
    Dictation(Dictating),
    /// A reply to what the user did, in words: a title and a line beside it (empty: none).
    Reply {
        icon: Icon,
        title: String,
        sub: String,
    },
    /// What the user did failed (`Message::Failed`): what, and why.
    Failed { what: String, why: String },
    /// Something the user can undo was done (`Undo::said`): what, with Undo on it.
    Undo(String),
    /// A picture the size of a screen, or the user's screenshot, reached the clipboard.
    Shutter,
    /// The user's screenshot copied: its file, where it was saved (if it was), its card's preview.
    Screenshot {
        file: String,
        saved: Option<std::path::PathBuf>,
        preview: Option<crate::ui::Picture>,
    },
    /// A colour kestrel picked, copied as `text`.
    Colour {
        rgb: crate::panels::picker::colour::Rgb,
        text: String,
    },
    /// A QR code kestrel read, copied: what it holds, and its pill's word for it.
    Qr { qr: QrCard, detail: String },
    /// Text kestrel read off the screen, copied (`read`: all of it, for its card's Send).
    Copied { text: String, read: Arc<str> },
    /// The user's recording, saved at this file.
    Recording(String),
    /// Notification `id`'s banner asked for again (`kestrel notification restore`).
    Again(u32),
    // --- What the user asked to be told ---------------------------------------------------------------
    /// What the user asked to be told of came (or never will).
    Watched {
        icon: Icon,
        title: String,
        detail: String,
    },
    /// Timers, alarms and a focus session that fell due together.
    Rang(Vec<Ring>),
    /// The break reminder, saying what it comes after.
    Break(String),
    // --- The coding agents ----------------------------------------------------------------------
    /// A session entered `status` (waiting, failed, done), and its notice's words.
    Agent { status: Status, notice: Notice },
    /// An account's 5-hour plan limit at 80 or 95 %.
    /// The plan's 5-hour limit reached this share (percent).
    Limit(u8, Notice),
    /// An agent's own notice (the MCP tool `notify`), shown as app "agent".
    AgentNotice(Notice),
    // --- The machine ----------------------------------------------------------------------------
    /// The laptop's battery at UPower's warning level (low), or its critical one.
    Battery { critical: bool, notice: Notice },
    /// A Bluetooth device's battery at 20 %, or almost empty at 10 %.
    DeviceBattery { notice: Notice },
    /// Disks nearly full.
    Disk(Notice),
    /// One of the user's systemd units failed.
    Unit(Notice),
    /// The running kernel was replaced by an upgrade.
    Kernel(Notice),
    /// A network wants its sign-in page first.
    Portal(Notice),
    /// Heat or memory at its red level.
    SystemRed {
        icon: Icon,
        title: String,
        detail: String,
    },
    /// An app closed by the system for memory.
    AppKilled(Notice),
    /// A program that crashed.
    AppCrashed(Notice),
    /// An app began recording from a muted microphone: it hears nothing.
    MicMuted(Notice),
    // --- kestrel itself and the user's scripts ---------------------------------------------------------
    /// config.toml's mistakes.
    Config(Notice),
    /// A fault inside kestrel (`guard`).
    Fault(crate::guard::Fault, Notice),
    /// An error in the user's Lua.
    LuaError(Notice),
    /// The user's script's `kestrel.notify`.
    Script(Notice),
    /// The user's script's `kestrel.island`.
    ScriptIsland {
        icon: Icon,
        title: String,
        detail: String,
    },
    /// Why the live wallpaper cannot play.
    LiveWallpaper(Notice),
    // --- Apps -----------------------------------------------------------------------------------
    /// An app's notification, from the notifications server.
    App(Box<notifications::Notification>),
}

/// One timer, alarm or focus session that rang: its glyph, its icon's name in the list, and
/// its words ("Timer", "25 min").
#[derive(Clone, Debug)]
pub(crate) struct Ring {
    pub icon: Icon,
    pub title: String,
    pub detail: String,
}

/// The words of a notice kestrel itself puts in the list, and what it takes the place of.
#[derive(Clone, Debug, Default)]
pub(crate) struct Notice {
    pub title: String,
    pub body: String,
    /// Its icon (none: kestrel's). Typed: named by strings, the freedesktop names
    /// ("drive-harddisk", "dialog-warning", "utilities-terminal") were not kestrel's and drew a
    /// generic ⓘ (CONSISTENCY-2026-12-16 B1).
    pub icon: Option<crate::ui::Icon>,
    /// Its buttons: (key, label).
    pub actions: Vec<(String, String)>,
    /// The entry it replaces (a warning by a worse one), taken away just before it comes.
    pub replaces: Option<u32>,
}

impl Notice {
    pub(crate) fn new(title: impl Into<String>, body: impl Into<String>) -> Notice {
        Notice {
            title: title.into(),
            body: body.into(),
            ..Notice::default()
        }
    }
}

/// Where something said shows (the research's Part 3.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Channel {
    /// The island's pop-up: the answer to a key the user just pressed.
    PopUp,
    /// The island's attention slot: read from the state it is about (`App::attention`), so
    /// nothing is kept here; only its sound is played.
    Slot,
    /// A part of the island at rest beside the time (the flash), with its card.
    Result,
    /// A banner out of the island, and the notification list.
    Banner,
    /// Nothing on screen (a sound at most).
    Nowhere,
}

/// What kind of thing it is to the user, which is what decides how far it may reach.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Class {
    /// The answer to the user's own key or click.
    HisKey,
    /// Worth knowing; nothing to do.
    Passive,
    /// Something the user may act on.
    Active,
    /// Something the user asked to be told of when it comes (a timer, an alarm).
    Ring,
    /// Must reach the user now: an urgent notice, through Do not disturb, for an hour.
    Critical,
}

/// How long it stays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Hold {
    /// A level: `tok::HOLD_OSD`.
    Level,
    /// Words, to be read: `tok::HOLD_EVENT` (dictation's lasts while dictation does,
    /// `App::osd_lasts`).
    Words,
    /// A flash: `tok::HOLD_FLASH`.
    Flash,
    /// A flash to be noticed: `tok::HOLD_FLASH_LONG`.
    FlashLong,
    /// A question: `tok::HOLD_ASK`.
    Ask,
    /// A banner: `[notifications] banner`, 2 to 30 s.
    Banner,
    /// Until it is dealt with (the slot).
    Held,
    /// It shows nothing.
    Not,
}

impl Hold {
    /// Its time, `banner` the configured banner seconds.
    fn time(self, banner: u64) -> Duration {
        match self {
            Hold::Level => tok::HOLD_OSD,
            Hold::Words => tok::HOLD_EVENT,
            Hold::Flash => tok::HOLD_FLASH,
            Hold::FlashLong => tok::HOLD_FLASH_LONG,
            Hold::Ask => tok::HOLD_ASK,
            Hold::Banner => Duration::from_secs(banner.clamp(2, 30)),
            Hold::Held | Hold::Not => Duration::ZERO,
        }
    }
}

/// What it sounds, already past its row's gate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sound {
    /// The volume keys' click, at the output's own level.
    Click,
    /// A sound of the freedesktop theme, at Settings > Sound's alert volume.
    Named(&'static str),
    /// A notice's: the theme's message sound, heard under the notices' rules (`App::news`).
    Default,
    /// What an app asked for, heard under its rules (`App::news`).
    Asked,
}

/// What the table says for one thing said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Rule {
    pub channel: Channel,
    pub class: Class,
    pub hold: Hold,
    /// None: silent. A banner's sound is asked of the notification rules (`App::news`), which
    /// may still hold it; the others play as the row says.
    pub sound: Option<Sound>,
}

/// What the table reads besides the thing said.
pub(crate) struct Ctx<'a> {
    pub config: &'a crate::config::Config,
    /// An Active sound waits (POPUPS-2026-12-16 3.3.1, one sound gate): Do not disturb or a
    /// focus session, a fullscreen
    /// window focused (a video, a game, a talk), or the screen shared, recorded or mirrored.
    /// What the user asked for (an alarm) and what cannot wait (the battery about to die) ring anyway.
    pub held: bool,
}

/// How a session entering `status` is told (`[agents] waiting`, `failed`, `done`), with its
/// own sound (freedesktop sound theme names; COMMUNITY §6.1: "a bell when finished and a gong
/// when a question needs an answer"); None: a status that is not news (at work). The island and
/// the Desk's Agents are the inbox whatever this says.
pub(crate) fn agent_tell(
    status: Status,
    c: &crate::config::AgentsConfig,
) -> Option<(Tell, &'static str)> {
    match status {
        Status::Waiting => Some((c.waiting, "window-question")),
        Status::Failed => Some((c.failed, "dialog-error")),
        Status::Done => Some((c.done, "complete")),
        Status::Working => None,
    }
}

/// THE table: one row per kind, exhaustive, so a new kind does not compile until it has a row,
/// and a row has exactly one channel.
pub(crate) fn rule(s: &Said, cx: &Ctx<'_>) -> Rule {
    use {Channel as C, Class as K, Hold as H};
    let r = |channel, class, hold, sound| Rule {
        channel,
        class,
        hold,
        sound,
    };
    let named = |name| Some(Sound::Named(name));
    match s {
        // The click only with `[sound] feedback`.
        Said::VolumeKey => r(
            C::PopUp,
            K::HisKey,
            H::Level,
            cx.config.sound.feedback.then_some(Sound::Click),
        ),
        Said::Volume | Said::Brightness(_) | Said::KeyboardLight(_) => {
            r(C::PopUp, K::HisKey, H::Level, None)
        }
        // Only the unusual state of a lock key: Caps Lock turned on, Num Lock turned off (macOS
        // marks Caps Lock only while it is on; none of GNOME, KDE, Windows pops up for it).
        // Its usual state turned back takes the pop-up away (`App::say`).
        Said::Lock { name, on } if (*name == "Caps Lock") != *on => {
            r(C::Nowhere, K::HisKey, H::Not, None)
        }
        Said::Mic
        | Said::Lock { .. }
        | Said::Layout(_)
        | Said::AppMuted { .. }
        | Said::Dictation(_)
        | Said::Reply { .. }
        | Said::Failed { .. }
        | Said::Undo(_) => r(C::PopUp, K::HisKey, H::Words, None),
        // Only with `[sound] screenshot`.
        Said::Shutter => r(
            C::Nowhere,
            K::HisKey,
            H::Not,
            cx.config
                .sound
                .screenshot
                .then_some(Sound::Named("screen-capture")),
        ),
        // A screenshot is also kept in the list's history (`Own::Capture`).
        Said::Screenshot { .. } | Said::Colour { .. } | Said::Copied { .. } => {
            r(C::Result, K::HisKey, H::Flash, None)
        }
        Said::Qr { .. } => r(C::Result, K::HisKey, H::FlashLong, None),
        // Its banner shown as it is, past the notification rules (Do not disturb, a
        // fullscreen app); kept in the list's history (`Own::Capture`).
        // A recording saved is a result, as a screenshot is (one shape for what a capture
        // made): it was a banner that went past Do not disturb (POPUPS-2026-12-16 rank 7).
        Said::Recording(_) => r(C::Result, K::HisKey, H::FlashLong, None),
        Said::Again(_) => r(C::Banner, K::HisKey, H::Banner, None),
        Said::Watched { .. } => r(C::Result, K::Ring, H::FlashLong, None),
        // A timer or an alarm rang: the island's slot until dismissed, its sound whatever else
        // is set (it was asked for). It was a 4 s flash, a list entry and a bell count: three
        // signals, and unseen over a fullscreen video (POPUPS-2026-12-16 rank 3).
        Said::Rang(_) => r(C::Slot, K::Ring, H::Held, named("alarm-clock-elapsed")),
        // Its card opens by itself.
        Said::Break(_) => r(C::Result, K::Passive, H::Ask, None),
        Said::ScriptIsland { .. } => r(C::Result, K::Passive, H::Flash, None),
        // Heat or memory gone red: the bar's system item names what stalls; a flash beside it
        // said it twice (POPUPS-2026-12-16 rank 8).
        Said::SystemRed { .. } => r(C::Nowhere, K::Passive, H::Not, None),
        // As `[agents]` says for the status: the island's slot (a wait, a finished turn or a
        // failure, until seen), each heard unless Do not disturb or a focus
        // session; a banner, heard as notices are; or nothing.
        Said::Agent { status, .. } => match agent_tell(*status, &cx.config.agents) {
            Some((Tell::Island, sound)) => {
                // A failure waits in the slot until seen, as a wait does (a 2 s flash was missed,
                // and its work had stopped: POPUPS-2026-12-16 3.2).
                let (channel, hold) = (C::Slot, H::Held);
                r(
                    channel,
                    K::Active,
                    hold,
                    (!cx.held).then_some(Sound::Named(sound)),
                )
            }
            Some((Tell::Banner, sound)) => r(C::Banner, K::Active, H::Banner, named(sound)),
            Some((Tell::Silent, _)) | None => r(C::Nowhere, K::Passive, H::Not, None),
        },
        // The laptop's battery low: the bar's battery turns its warning colour, and under 10 %
        // the island's slot says it; a banner and its sound beside them said it a third time
        // (POPUPS-2026-12-16 rank 4). Almost empty: one banner and its sound, for as long as a
        // banner lasts (it was an hour, through Do not disturb).
        Said::Battery {
            critical: false, ..
        } => r(C::Nowhere, K::Passive, H::Not, None),
        Said::Battery { critical: true, .. } => {
            r(C::Banner, K::Critical, H::Banner, named("dialog-warning"))
        }
        // A device's battery (AirPods, a mouse): a banner and its sound at 20 %, updated in place
        // at 10 %; never an hour-long banner through Do not disturb.
        Said::DeviceBattery { .. } => r(C::Banner, K::Active, H::Banner, named("dialog-warning")),
        Said::AppKilled(_) => r(C::Banner, K::Active, H::Banner, Some(Sound::Default)),
        // Seen, not heard (a program crashing in a loop is one a minute).
        Said::AppCrashed(_) => r(C::Banner, K::Active, H::Banner, None),
        // Seen, not heard: it comes as a call starts.
        Said::MicMuted(_) => r(C::Banner, K::Active, H::Banner, None),
        // The plan's limit: the Desk's Agents shows its meter; only 95 % is a banner, silent.
        Said::Limit(n, _) if *n < 95 => r(C::Nowhere, K::Passive, H::Not, None),
        // Only a part switched off needs the user (a restart brings it back): the rest is the
        // journal's (an event dropped, a view kept, a surface retried).
        Said::Fault(crate::guard::Fault::SwitchedOff, _) => {
            r(C::Banner, K::Active, H::Banner, None)
        }
        Said::Fault(..) => r(C::Nowhere, K::Passive, H::Not, None),
        // kestrel's own notices are seen, not heard (21 sounded banners a week, the journal
        // 12-16): what a script or an agent asked to say follows the notification rules.
        Said::Limit(..)
        | Said::Disk(_)
        | Said::Unit(_)
        | Said::Kernel(_)
        | Said::Portal(_)
        | Said::Config(_)
        | Said::LuaError(_)
        | Said::LiveWallpaper(_) => r(C::Banner, K::Active, H::Banner, None),
        Said::AgentNotice(_) | Said::Script(_) => {
            r(C::Banner, K::Active, H::Banner, Some(Sound::Asked))
        }
        // Its app's rules decide (`App::news`).
        Said::App(_) => r(C::Banner, K::Active, H::Banner, Some(Sound::Asked)),
    }
}

impl Said {
    /// Its kind's name, for the journal (never its words).
    fn kind(&self) -> &'static str {
        match self {
            Said::VolumeKey => "VolumeKey",
            Said::Volume => "Volume",
            Said::Mic => "Mic",
            Said::Brightness(_) => "Brightness",
            Said::KeyboardLight(_) => "KeyboardLight",
            Said::Lock { .. } => "Lock",
            Said::Layout(_) => "Layout",
            Said::AppMuted { .. } => "AppMuted",
            Said::Dictation(_) => "Dictation",
            Said::Reply { .. } => "Reply",
            Said::Failed { .. } => "Failed",
            Said::Undo(_) => "Undo",
            Said::Shutter => "Shutter",
            Said::Screenshot { .. } => "Screenshot",
            Said::Colour { .. } => "Colour",
            Said::Qr { .. } => "Qr",
            Said::Copied { .. } => "Copied",
            Said::Recording(_) => "Recording",
            Said::Again(_) => "Again",
            Said::Watched { .. } => "Watched",
            Said::Rang(_) => "Rang",
            Said::Break(_) => "Break",
            Said::Agent { .. } => "Agent",
            Said::Limit(..) => "Limit",
            Said::AgentNotice(_) => "AgentNotice",
            Said::Battery { .. } => "Battery",
            Said::DeviceBattery { .. } => "DeviceBattery",
            Said::Disk(_) => "Disk",
            Said::Unit(_) => "Unit",
            Said::Kernel(_) => "Kernel",
            Said::Portal(_) => "Portal",
            Said::SystemRed { .. } => "SystemRed",
            Said::AppKilled(_) => "AppKilled",
            Said::AppCrashed(_) => "AppCrashed",
            Said::MicMuted(_) => "MicMuted",
            Said::Config(_) => "Config",
            Said::Fault(..) => "Fault",
            Said::LuaError(_) => "LuaError",
            Said::Script(_) => "Script",
            Said::ScriptIsland { .. } => "ScriptIsland",
            Said::LiveWallpaper(_) => "LiveWallpaper",
            Said::App(_) => "App",
        }
    }
}

impl App {
    /// The one way anything appears or sounds by itself: the table's row for `s` (`rule`),
    /// carried out. Returns the entry it put in the notification list, if it put one, for its
    /// producer to take away when it no longer holds (a warning once the charger is in).
    pub(crate) fn say(&mut self, s: Said) -> Option<u32> {
        let cx = Ctx {
            config: &self.config,
            held: self.switches.dnd
                || self.focusing()
                || self.island_under_fullscreen()
                || self.hypr.screencast
                || !self.privacy.screen.is_empty()
                || self.hypr.recording.is_some()
                || self.hypr.mirrored,
        };
        let rule = rule(&s, &cx);
        // Attributable (POPUPS-2026-12-16 3.3.7): what was said and where it went, its kind only,
        // never its words, so a week's journal counts which ones were noise. The user's own keys (a
        // volume step, a lock key) are left out: they are many and the user made them.
        if rule.class != Class::HisKey {
            log::info!(
                "said {} via {:?} ({:?}{}{})",
                s.kind(),
                rule.channel,
                rule.class,
                if cx.held { ", held" } else { "" },
                if rule.sound.is_some() { ", heard" } else { "" },
            );
        }
        // A banner's sound goes with its notification, under the notices' rules.
        if rule.channel != Channel::Banner {
            match rule.sound {
                Some(Sound::Click) => self.heard(
                    &services::sounds::Sound::Named("audio-volume-change".into()),
                    1.0,
                ),
                Some(Sound::Named(name)) => self.heard(
                    &services::sounds::Sound::Named(name.into()),
                    self.config.sound.alert_volume(),
                ),
                Some(Sound::Default | Sound::Asked) | None => {}
            }
        }
        match rule.channel {
            Channel::PopUp => {
                self.pop_up_of(s, rule.hold);
                None
            }
            Channel::Result => {
                self.result(s, rule.hold);
                None
            }
            Channel::Banner => self.banner(s, rule),
            // A lock key back to its usual state: its "on" pop-up goes with it.
            Channel::Nowhere if matches!(s, Said::Lock { .. }) => {
                if self
                    .osd
                    .as_ref()
                    .is_some_and(|o| o.kind == crate::modules::island::moment::PopUp::Keyboard)
                {
                    self.hide_osd();
                }
                None
            }
            Channel::Slot => {
                if let Said::Rang(rang) = s {
                    self.rung
                        .extend(rang.into_iter().map(|r| (r.icon, r.title, r.detail)));
                }
                None
            }
            Channel::Nowhere => None,
        }
    }

    /// The only sound kestrel plays by itself.
    #[expect(
        clippy::disallowed_methods,
        reason = "the one place a sound is played: its row in `rule` decided it"
    )]
    fn heard(&self, sound: &services::sounds::Sound, volume: f32) {
        services::sounds::play(sound, volume);
    }

    /// Something kestrel itself did (a recording saved, an image copied), kept in the
    /// notification list so it can be found and opened later. The island already said it, so
    /// no banner and no unread count. Ids count down from the top, apart from the apps' ones.
    fn remember(
        &mut self,
        app_icon: Icon,
        summary: String,
        body: String,
        image: Option<notifications::Image>,
        actions: Vec<(String, String)>,
    ) -> u32 {
        let id = own_id();
        // Its picture made off the UI thread (a copied screenshot), as an app's are
        // (`notification`): the list read it from disk while drawing.
        if let Some(picture) = image.clone() {
            let _ = std::thread::Builder::new()
                .name("kestrel-warm".into())
                .spawn(move || crate::panels::notifications::warm_image(&picture));
        }
        self.notes.list.push(notifications::Notification {
            desktop: String::new(),
            id,
            app: "kestrel".into(),
            app_icon: app_icon.name().into(),
            summary,
            body,
            actions,
            image,
            urgency: 1,
            timeout: 0,
            time: std::time::SystemTime::now(),
            sound: services::sounds::Sound::Silent,
            replaced: false,
            resident: false,
            progress: false,
            transient: false,
            category: String::new(),
            own: notifications::Own::None,
            sender: String::new(),
            reply: None,
        });
        crate::history::trim(&mut self.notes.list);
        self.notes_changed();
        id
    }

    /// `remember`, for a capture of the user's own (a screenshot, a recording): history to find, never a
    /// row in the open list (`Own::Capture`).
    fn remember_capture(
        &mut self,
        app_icon: Icon,
        summary: String,
        body: String,
        image: Option<notifications::Image>,
        actions: Vec<(String, String)>,
    ) -> u32 {
        let id = self.remember(app_icon, summary, body, image, actions);
        if let Some(n) = self.notes.list.iter_mut().find(|n| n.id == id) {
            n.own = notifications::Own::Capture;
        }
        self.notes_changed();
        id
    }

    /// Notification `id` shows as a banner out of the island for `secs` (held while the pointer
    /// is on it). At most three at once; none while the notification list is open (it shows
    /// there).
    fn show_banner(&mut self, id: u32, secs: Duration) {
        let centre_open = self.desk_on(panels::desk::DeskPage::Notifications);
        if centre_open {
            return;
        }
        self.toasts.retain(|t| t.id != id);
        self.toast_last = Some(id);
        self.toasts.push(Toast {
            id,
            until: Instant::now() + secs,
            secs,
        });
        if self.toasts.len() > 3 {
            self.toasts.remove(0);
        }
    }

    /// A notification as it comes to the list (an app's, or kestrel's own notice): its app's
    /// rules, Do not disturb, a focus session, a fullscreen app and a shared screen decide its
    /// banner and its sound.
    fn news(&mut self, n: Box<notifications::Notification>) {
        // Remembered for Settings, then the app's rule: muted ones are dropped.
        if !n.app.is_empty() && !crate::state::get(|s| s.notifiers.contains(&n.app)) {
            let app = n.app.clone();
            crate::state::update(|s| {
                s.notifiers.insert(app);
            });
        }
        let rules = &self.config.notifications;
        if rules.muted.contains(&n.app) || muted_for_now(&n.app, unix_now()) {
            return;
        }
        // A burst of the same words (a chat app sending one message twice, a script in
        // a loop): one within `FOLD` of the same one still shown takes its place, with no
        // second banner or sound (DMS's de-duplication).
        let fold = (!n.replaced)
            .then(|| {
                let shown = if n.transient {
                    &self.notes.passing
                } else {
                    &self.notes.list
                };
                shown.iter().rev().find(|x| same_burst(x, &n)).map(|x| x.id)
            })
            .flatten();
        let quiet = rules.quiet.contains(&n.app);
        // An update sounds when it says something new (a chat app replacing its last
        // message with the next); not a progress, nor the same words again.
        let said_new = !n.replaced
            || (!n.progress
                && self
                    .notes
                    .list
                    .iter()
                    .find(|x| x.id == n.id)
                    .is_none_or(|o| o.summary != n.summary || o.body != n.body));
        let silent = !rules.sound || rules.silent.contains(&n.app) || !said_new || fold.is_some();
        // What comes through Do not disturb and a focus session: kestrel decides
        // (`breaks_through`), never the sender's urgency flag (POWER-USERS U5).
        let breaks = breaks_through(&n, rules);
        let banner_secs = rules.banner.clamp(2, 30);
        let sound = n.sound.clone();
        let app_name = n.app.clone();
        crate::api::emit(crate::api::Kind::Notification, || {
            crate::api::Event::Notification {
                app: n.app.clone(),
                summary: n.summary.clone(),
                body: n.body.clone(),
            }
        });
        let id = n.id;
        let urgent = n.urgency >= 2;
        let timeout = n.timeout;
        // An update to one already listed (a download's progress, a changed message)
        // changes it where it is (Noctalia), as does one folded into the same words
        // just shown; anything else goes on top. A transient one is kept only beside
        // its banner (`passing`), never in the list.
        let (replaced, transient) = (n.replaced, n.transient);
        // Something new is unread again (`history::needs_him`); a progress or the
        // same words keep how it was read.
        if said_new {
            crate::history::came(id);
        }
        // Counted only when the list shows it (`notifications::listed`): the bell and
        // the Desk's page read one set.
        let listed = panels::notifications::listed(&n);
        let (list, other) = if transient {
            (&mut self.notes.passing, &mut self.notes.list)
        } else {
            (&mut self.notes.list, &mut self.notes.passing)
        };
        other.retain(|x| x.id != id);
        let at = fold.unwrap_or(id);
        match list.iter_mut().find(|x| x.id == at) {
            Some(old) if replaced || fold.is_some() => *old = *n,
            _ => {
                list.retain(|x| x.id != id);
                list.push(*n);
            }
        }
        crate::history::trim(&mut self.notes.list);
        let centre_open = self.desk_on(panels::desk::DeskPage::Notifications);
        // The folded one's banner, if it still shows, is now this one's, its time
        // started again (DMS restarts it).
        if let Some(old) = fold {
            for t in self.toasts.iter_mut().filter(|t| t.id == old) {
                t.id = id;
                t.until = Instant::now() + t.secs;
            }
            for k in [&mut self.toast_last, &mut self.toast_hover] {
                if *k == Some(old) {
                    *k = Some(id);
                }
            }
        }
        if !centre_open && !transient && fold.is_none() && listed {
            self.notes.unread = true;
            self.notes.unseen += 1;
        }
        // A fullscreen app (a video, a game) is not interrupted by banners; they wait in
        // the list. Urgent ones still show (the banner's rank, `registry::Fullscreen`).
        let fullscreen = rank(Layer::Banner).fullscreen == Fullscreen::Quiet
            && self.hypr.fullscreen.contains(&self.hypr.focused_monitor);
        // Nor is a shared, recorded or mirrored screen (`sharing_quiet`).
        let sharing = self.sharing_quiet();
        // A focus session holds them as Do not disturb does; what kestrel lets through
        // either (`breaks_through`) still comes.
        let focus = self.focusing();
        let through = !(self.switches.dnd || focus) || breaks;
        let heard = through && (!quiet && !fullscreen && !sharing || urgent);
        // The sound goes with what would show (with the centre open too: the list
        // takes it there); never for quiet or muted apps, in Do not disturb, or over a
        // fullscreen app.
        if heard && !silent {
            self.heard(&sound, self.config.sound.alert_volume());
        }
        // Why one was heard or not, in the journal (the app only, never the message):
        // "sometimes I hear it, sometimes not" is answered from there.
        let asked_none = sound == services::sounds::Sound::Silent;
        let why = if heard && !silent && !asked_none {
            "played"
        } else if !rules.sound {
            "silent: sounds are off"
        } else if self.switches.dnd && !breaks {
            "silent: do not disturb"
        } else if focus && !breaks {
            "silent: a focus session"
        } else if fold.is_some() {
            "silent: the same as one shown just now (folded into it)"
        } else if !said_new {
            "silent: an update with nothing new (or a progress)"
        } else if rules.silent.contains(&app_name) || rules.quiet.contains(&app_name) {
            "silent: this app is set quiet"
        } else if fullscreen {
            "silent: a fullscreen app"
        } else if sharing {
            "silent: the screen is shared"
        } else {
            "silent: the app asked for none"
        };
        log::info!("notification from {app_name}: {why}");
        if heard && !centre_open && fold.is_none() {
            // Its own time; 0 is "never expires" (the spec): it stays until dismissed,
            // as an urgent one does (macOS's alert style); -1 the user's banner time.
            let secs = match timeout {
                0 => 3600,
                t if t > 0 => (t as u64 / 1000).clamp(2, 30),
                _ => banner_secs,
            };
            self.show_banner(id, Duration::from_secs(if urgent { 3600 } else { secs }));
        }
        self.notes_changed();
        self.settle_toasts();
    }

    /// The island's pop-up for `s`.
    fn pop_up_of(&mut self, s: Said, hold: Hold) {
        let words = |icon, title, sub: String| Shows::Words {
            icon,
            title,
            sub: (!sub.is_empty()).then_some(sub),
            picture: None,
        };
        let (kind, shows) = match s {
            Said::VolumeKey | Said::Volume => (PopUp::Levels, Shows::Volume),
            Said::Mic => (PopUp::Levels, Shows::Mic),
            // Read back from where it lives (`Shows::Level`).
            Said::Brightness(v) => (PopUp::Levels, Shows::Level(Icon::Sun, v)),
            Said::KeyboardLight(v) => (PopUp::Keyboard, Shows::Level(Icon::Keyboard, v)),
            Said::Lock { name, on } => (
                PopUp::Keyboard,
                words(
                    Icon::Keyboard,
                    format!("{name} {}", if on { "on" } else { "off" }),
                    String::new(),
                ),
            ),
            Said::Layout(layout) => (
                PopUp::Keyboard,
                words(Icon::Keyboard, layout, "Keyboard layout".into()),
            ),
            Said::AppMuted {
                name,
                muted,
                picture,
            } => (
                PopUp::Levels,
                Shows::Words {
                    icon: if muted { Icon::VolumeX } else { Icon::Volume2 },
                    title: name,
                    sub: Some(if muted { "Muted" } else { "Sound on" }.into()),
                    picture,
                },
            ),
            Said::Dictation(doing) => (PopUp::Dictation, Shows::Dictation(doing)),
            Said::Reply { icon, title, sub } => (PopUp::Reply, words(icon, title, sub)),
            Said::Failed { what, why } => (
                PopUp::Reply,
                words(Icon::Ban, what, crate::ui::fmt::reason(&why)),
            ),
            // A click undoes it.
            Said::Undo(said) => {
                let shows = words(Icon::Undo, format!("{said} \u{b7} Undo"), String::new());
                self.pop_up(PopUp::Reply, shows, Some(panels::Message::Undo), hold);
                return;
            }
            other => {
                log::error!("say: {} has no pop-up", other.kind());
                return;
            }
        };
        self.pop_up(kind, shows, kind.press(), hold);
    }

    /// The island's pop-up now: the one way one is made. The same moment again (a level
    /// changing, the same words) keeps its place and starts its time again; anything else is a
    /// new moment, which takes the island from a flash still showing, as on macOS and iOS (an
    /// older pop-up held the island over a newer one: "Caffeine Off" kept showing over the
    /// "Copied" after it, a take 2026-12-01). A card open under the island stays (a key
    /// pressed while a screenshot's card is in use never takes it away); and a pointer resting
    /// on the island since before does not hold the new moment (`hold_island`).
    fn pop_up(&mut self, kind: PopUp, shows: Shows, action: Option<panels::Message>, hold: Hold) {
        if !self.pop_up_shows(kind) {
            return;
        }
        let hold = hold.time(self.config.notifications.banner);
        let o = Osd {
            kind,
            shows,
            until: Instant::now() + hold,
            hold,
            action,
        };
        if !self.live_osd().is_some_and(|l| l.key() == o.key()) {
            self.island_hover = false;
        }
        // A result showing (a screenshot, a colour) stays, under the pop-up, for the rest of its
        // time: it was erased, so a volume key right after a screenshot lost its card
        // (POPUPS-2026-12-16 3.3.3).
        self.osd = Some(o);
    }

    /// The island's flash for `s` (with its card, if it has one).
    fn result(&mut self, s: Said, hold: Hold) {
        let until = Instant::now() + hold.time(self.config.notifications.banner);
        // A click on one with a card opens it (`modules::island::card::expanded_core`).
        let expand = Some(panels::Message::ExpandOsd);
        let flash = |icon, title: &str, detail, action, card| Flash {
            icon,
            title: title.into(),
            detail,
            until,
            action,
            card,
        };
        // The flash, and whether it is a new moment (`new_moment`: any card closes, a
        // pointer resting on the island does not hold it).
        let (f, fresh) = match s {
            // Kept in the list with its picture: a click opens it, "Save" puts it in
            // Pictures/Screenshots; the card's buttons tell the rest (a "Save" only when it was
            // not saved).
            // Saved: the island says so, a click opens it; its entry in the list keeps Open, Copy
            // and Folder.
            Said::Recording(file) => {
                let name = std::path::Path::new(&file)
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                let folder = std::path::Path::new(&file)
                    .parent()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.remember_capture(
                    Icon::Video,
                    "Recording saved".into(),
                    name.clone(),
                    None,
                    vec![
                        (format!("kestrel-open:{file}"), "Open".into()),
                        (format!("kestrel-copy:{file}"), "Copy".into()),
                        (format!("kestrel-open:{folder}"), "Folder".into()),
                    ],
                );
                let open = panels::Message::Dispatch(services::compositor::Action::Open(file));
                (
                    flash(Icon::Video, "Recording saved", name, Some(open), None),
                    true,
                )
            }
            Said::Screenshot {
                file,
                saved,
                preview,
            } => {
                let mut actions = vec![
                    (format!("kestrel-open:{file}"), "Open".into()),
                    (format!("kestrel-copy:{file}"), "Copy".into()),
                ];
                if saved.is_none() {
                    actions.push((format!("kestrel-save:{file}"), "Save".into()));
                }
                let note = self.remember_capture(
                    Icon::Camera,
                    "Screenshot".into(),
                    saved
                        .as_ref()
                        .and_then(|p| p.parent())
                        .map_or(String::new(), |d| format!("Saved in {}", d.display())),
                    Some(notifications::Image::Path(file.clone())),
                    actions,
                );
                let card = FlashCard::Shot {
                    note,
                    file,
                    saved: saved.is_some(),
                    preview,
                };
                (
                    flash(
                        Icon::Camera,
                        "Screenshot",
                        String::new(),
                        expand,
                        Some(card),
                    ),
                    true,
                )
            }
            Said::Colour { rgb, text } => {
                // Copied from its own card: the card stays open, saying what was copied now.
                if let Some(f) = self.flash.as_mut()
                    && matches!(f.card, Some(FlashCard::Colour { rgb: was }) if was == rgb)
                {
                    f.detail = text;
                    f.until = until;
                    return;
                }
                let card = Some(FlashCard::Colour { rgb });
                (
                    flash(Icon::Clipboard, "Colour copied", text, expand, card),
                    true,
                )
            }
            Said::Qr { qr, detail } => (
                flash(
                    Icon::QrCode,
                    "QR code copied",
                    detail,
                    expand,
                    Some(FlashCard::Qr(qr)),
                ),
                true,
            ),
            Said::Copied { text, read } => {
                let card = Some(FlashCard::Copied {
                    text,
                    read: Some(read),
                });
                (
                    flash(Icon::Clipboard, "Copied", String::new(), expand, card),
                    true,
                )
            }
            Said::Watched {
                icon,
                title,
                detail,
            } => (flash(icon, &title, detail, None, None), false),
            // One gentle card out of the island, its question open at once (no sound, no
            // entry in the list: a nudge, not news).
            Said::Break(after) => (
                flash(
                    panels::desk::clock_icon(crate::clocks::Which::Focus),
                    "Time for a break",
                    after,
                    expand,
                    Some(FlashCard::Break),
                ),
                true,
            ),
            Said::ScriptIsland {
                icon,
                title,
                detail,
            } => (flash(icon, &title, detail, None, None), true),
            // A click on it opens what runs (Command's Running scope, the machine beside it).
            Said::SystemRed {
                icon,
                title,
                detail,
            } => {
                let running = Some(panels::Message::Run(crate::api::Command::Toggle(
                    crate::api::Route::Command(crate::panels::command::Scope::Running),
                )));
                (flash(icon, &title, detail, running, None), false)
            }
            other => {
                log::error!("say: {} has no island part", other.kind());
                return;
            }
        };
        let opens = matches!(f.card, Some(FlashCard::Break));
        if fresh {
            self.new_moment();
        }
        self.put_flash(f);
        if opens && self.expandable() {
            self.expand(true);
        }
    }

    /// The island's flash now (something copied, a screenshot, a timer): the newest moment,
    /// so a pop-up still showing goes.
    fn put_flash(&mut self, f: Flash) {
        self.osd = None;
        self.flash = Some(f);
    }

    /// A banner for `s`, and its entry in the list.
    fn banner(&mut self, s: Said, rule: Rule) -> Option<u32> {
        let secs = rule.hold.time(self.config.notifications.banner);
        let live = matches!(s, Said::LiveWallpaper(_));
        let (notice, app, own) = match s {
            // An app's: its own rules (`news`).
            Said::App(n) => {
                let id = n.id;
                self.news(n);
                return Some(id);
            }
            Said::Again(id) => {
                self.show_banner(id, secs);
                return None;
            }
            // Its notice is never also a row in the Desk's Notifications
            // (`notifications::groups`): it goes with the session's state.
            Said::Agent { status, notice, .. } => {
                let own = match status {
                    Status::Waiting => notifications::Own::AgentWaiting,
                    Status::Failed => notifications::Own::AgentFailed,
                    _ => notifications::Own::AgentDone,
                };
                (notice, "kestrel", own)
            }
            Said::AgentNotice(notice) => (notice, "agent", notifications::Own::None),
            Said::Battery { notice, .. }
            | Said::DeviceBattery { notice, .. }
            | Said::Limit(_, notice)
            | Said::Disk(notice)
            | Said::Unit(notice)
            | Said::Kernel(notice)
            | Said::Portal(notice)
            | Said::Config(notice)
            | Said::AppKilled(notice)
            | Said::AppCrashed(notice)
            | Said::MicMuted(notice)
            | Said::Fault(_, notice)
            | Said::LuaError(notice)
            | Said::Script(notice)
            | Said::LiveWallpaper(notice) => (notice, "kestrel", notifications::Own::None),
            other => {
                log::error!("say: {} has no banner", other.kind());
                return None;
            }
        };
        // The live wallpaper's one notice: each says what is true now and takes the place of
        // the last (trying clips one after another stacked a notice per clip), as a download's
        // progress updates its own.
        let fixed = live.then(|| {
            static ID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
            *ID.get_or_init(own_id)
        });
        let mut n = own_notification(&notice.title, &notice.body);
        if let Some(id) = fixed {
            n.id = id;
            n.replaced = self.notes.list.iter().any(|x| x.id == id);
        }
        n.app = app.into();
        n.app_icon = notice
            .icon
            .map_or_else(String::new, |i| i.name().to_string());
        n.actions = notice.actions;
        n.own = own;
        // Urgent: through Do not disturb, for an hour (`news`, `breaks_through`).
        if rule.class == Class::Critical {
            n.urgency = 2;
        }
        n.sound = match rule.sound {
            Some(Sound::Named(name)) => services::sounds::Sound::Named(name.into()),
            Some(Sound::Default | Sound::Asked | Sound::Click) => services::sounds::Sound::Default,
            None => services::sounds::Sound::Silent,
        };
        if let Some(old) = notice.replaces {
            self.notify(notifications::Event::Closed(old));
        }
        let id = n.id;
        self.news(n);
        Some(id)
    }
}

/// How close together the same words come to be folded into one (`same_burst`).
const FOLD: Duration = Duration::from_secs(2);

/// `new` is the same as `shown` (its app, title and text), within `FOLD` of it: a burst, folded
/// into one. Not the same id sent again as new: that one goes to the top as before.
fn same_burst(shown: &notifications::Notification, new: &notifications::Notification) -> bool {
    shown.id != new.id
        && shown.app == new.app
        && shown.summary == new.summary
        && shown.body == new.body
        && new.time.duration_since(shown.time).is_ok_and(|d| d <= FOLD)
}

/// Whether `n` comes through Do not disturb and a focus session (POWER-USERS U5, as Apple's
/// entitlement-gated Critical and Android's allowed apps): kestrel's own urgent ones (the
/// battery almost empty, an app closed for memory) and an agent waiting on the user (an
/// approval), and the apps the user let through by name (`[notifications] through`). An app's
/// own urgency never decides it: chat apps mark everything urgent.
fn breaks_through(
    n: &notifications::Notification,
    rules: &crate::config::NotificationRules,
) -> bool {
    // Tagged where kestrel made it (`Own`): only a wait on the user, never a failed or finished
    // turn, and never an app that calls itself "kestrel".
    let own = n.own == notifications::Own::AgentWaiting
        || (n.app == "kestrel" && n.own == notifications::Own::None && n.urgency >= 2);
    own || rules.through.contains(&n.app)
}

/// `app` is muted for a while (a card's "Mute for 1 hour", "Mute until tomorrow") at `now`.
fn muted_for_now(app: &str, now: u64) -> bool {
    crate::state::get(|s| s.muted_until.get(app).is_some_and(|t| now < *t))
}

/// A notification from kestrel itself (ids from the top of the range, clear of the server's).
fn own_notification(summary: &str, body: &str) -> Box<notifications::Notification> {
    Box::new(notifications::Notification {
        desktop: String::new(),
        id: own_id(),
        app: "kestrel".into(),
        app_icon: String::new(),
        summary: summary.into(),
        body: body.into(),
        actions: Vec::new(),
        image: None,
        urgency: 1,
        timeout: -1,
        time: std::time::SystemTime::now(),
        sound: services::sounds::Sound::Default,
        replaced: false,
        resident: false,
        progress: false,
        transient: false,
        category: String::new(),
        own: notifications::Own::None,
        sender: String::new(),
        reply: None,
    })
}

/// Ids for kestrel's own notifications: one counter from the top of the range (clear of the
/// server's, which count up), shared by every kind so two never get the same id.
fn own_id() -> u32 {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(u32::MAX);
    NEXT.fetch_sub(1, std::sync::atomic::Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    #[test]
    fn kestrels_own_entries_are_listed_quietly_with_their_own_ids() {
        let mut app = crate::app::tests::app();
        app.remember(
            crate::ui::Icon::Camera,
            "Screenshot".into(),
            String::new(),
            None,
            Vec::new(),
        );
        app.remember(
            crate::ui::Icon::Camera,
            "Recording".into(),
            String::new(),
            None,
            Vec::new(),
        );
        assert_eq!(app.notes.list.len(), 2);
        assert!(!app.notes.unread);
        assert!(app.toasts.is_empty());
        let (a, b) = (app.notes.list[0].id, app.notes.list[1].id);
        assert_ne!(a, b);
        assert!(
            a > 0x4000_0000 && b > 0x4000_0000,
            "clear of the apps' and restored ids"
        );
        for _ in 0..60 {
            app.remember(
                crate::ui::Icon::Camera,
                "Shot".into(),
                String::new(),
                None,
                Vec::new(),
            );
        }
        assert_eq!(app.notes.list.len(), 50);
    }
}
