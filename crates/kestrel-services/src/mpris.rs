//! Media players over MPRIS on the session bus.
//!
//! A browser often appears twice (its own player and the browser-integration extension, which
//! carries the artwork and artist). Players without a title are hidden, and players showing
//! the same title are merged into one.

use super::dbus;
use futures::{SinkExt, Stream, StreamExt};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use zbus::zvariant::OwnedValue;
use zbus::{Connection, MatchRule, MessageStream};

const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const ROOT: &str = "org.mpris.MediaPlayer2";
const PREFIX: &str = "org.mpris.MediaPlayer2.";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Player {
    /// Bus name commands go to.
    pub bus: String,
    pub identity: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Local file path of the artwork.
    pub art: Option<String>,
    /// The artwork's web address, when the player gives one (Spotify, most native players
    /// streaming: `https://…`): fetched into the cache (`remote_art`), then `art` is that file.
    pub art_url: Option<String>,
    pub playing: bool,
    /// Microseconds.
    pub length: i64,
    pub can_next: bool,
    pub can_prev: bool,
    pub can_seek: bool,
    /// The browser behind it: a browser's own player ends its bus name in `.instance<PID>`,
    /// the integration players carry it in their metadata (`kestrel:pid`, `kde:pid`). Used to
    /// join the two.
    pub pid: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub players: Vec<Player>,
}

impl State {
    /// The player to show: the first one playing, else the first.
    pub fn main(&self) -> Option<&Player> {
        self.players
            .iter()
            .find(|p| p.playing)
            .or(self.players.first())
    }
}

#[derive(Clone, Debug)]
pub enum Command {
    PlayPause(String),
    Play(String),
    Pause(String),
    Stop(String),
    /// The next track; a player that has none to go to (`CanGoNext` false: a single video in
    /// a browser) is taken to the end of this one instead, which ends it as a skip would.
    Next(String),
    Previous(String),
    /// Absolute position in microseconds.
    Seek(String, i64),
}

/// A title, an artist or an album as one line: invisible direction marks gone, and every run
/// of white space (line breaks, tabs, non-breaking spaces) one space. A browser playing a post's
/// video hands the whole post over as its title, blank lines and all: drawn as it came, its
/// lines spilled out of the player's row over the section's head and the song's place (a
/// screenshot 2026-12-17).
fn clean(t: &str) -> String {
    t.chars()
        .filter(|c| !matches!(c, '\u{200e}' | '\u{200f}' | '\u{200b}' | '\u{feff}'))
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn s(m: &HashMap<String, OwnedValue>, k: &str) -> Option<String> {
    m.get(k).and_then(|v| String::try_from(v.clone()).ok())
}

/// What is known of one player, as read from it. Read whole when it appears and again, whole,
/// whenever it signals a change (the signal only says "look again": truth over events,
/// docs/ARCHITECTURE.md, Stability: truth over events). Only the player that signalled is read: before, any signal from
/// any player re-listed the bus and re-read every player (~6 calls per player per signal).
#[derive(Clone, Debug, Default)]
pub(crate) struct Known {
    /// Its unique name (`:1.42`): its signals come from it.
    pub(crate) owner: String,
    /// None while its properties cannot be read: a player can take its name before its object
    /// is ready. It is not shown, and its owner is kept, so its next signal reads it again.
    /// Before, it was forgotten, its signals then came from no one known, and the player
    /// stayed missing until it left the bus and came back.
    pub(crate) player: Option<HashMap<String, OwnedValue>>,
    pub(crate) root: HashMap<String, OwnedValue>,
}

/// How long a player has to answer a read. Players are read one after another, so a hung one
/// (a frozen browser tab) held every other player's change back for as long as it hung.
const PLAYER_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// Reads a player that appeared: who owns the name, and every property, in one call each.
/// Nothing when the name has no owner (it is gone). A player that does not answer in
/// `PLAYER_WAIT` is not shown, its owner kept, and read again at its next signal (`Known`).
async fn learn(c: &Connection, bus: &str) -> Option<Known> {
    let name = zbus::names::BusName::try_from(bus.to_string()).ok()?;
    let owner = zbus::fdo::DBusProxy::new(c)
        .await
        .ok()?
        .get_name_owner(name)
        .await
        .ok()?
        .to_string();
    let read = |iface| async move {
        tokio::time::timeout(PLAYER_WAIT, dbus::get_all(c, bus, PATH, iface))
            .await
            .ok()
            .and_then(Result::ok)
    };
    Some(Known {
        owner,
        player: read(PLAYER).await,
        root: read(ROOT).await.unwrap_or_default(),
    })
}

/// Where a player's web artwork is kept once fetched: `$XDG_CACHE_HOME/kestrel/art/`, named
/// by the address's hash (a track's cover is the same file every time it plays).
pub fn art_cache(url: &str) -> std::path::PathBuf {
    use sha2::Digest;
    let hash = sha2::Sha256::digest(url.as_bytes());
    let name: String = hash[..12].iter().map(|b| format!("{b:02x}")).collect();
    crate::xdg::cache_home().join("kestrel/art").join(name)
}

/// Fetches a player's web artwork into the cache (`art_cache`), at most 8 MB; its path, or none
/// when it could not be had. Off the UI thread: a network wait.
pub async fn remote_art(url: String) -> Option<String> {
    let path = art_cache(&url);
    if path.is_file() {
        return Some(path.to_string_lossy().into_owned());
    }
    let r = crate::web::client().get(&url).send().await.ok()?;
    if !r.status().is_success() {
        return None;
    }
    let bytes = r.bytes().await.ok()?;
    if bytes.is_empty() || bytes.len() > 8 << 20 {
        return None;
    }
    let p = path.clone();
    tokio::task::spawn_blocking(move || {
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        crate::files::write_atomic(&p, &bytes).ok()
    })
    .await
    .ok()??;
    Some(path.to_string_lossy().into_owned())
}

fn flag(m: &HashMap<String, OwnedValue>, k: &str) -> bool {
    m.get(k)
        .and_then(|v| bool::try_from(v.clone()).ok())
        .unwrap_or(false)
}

fn player(bus: &str, k: &Known) -> Player {
    let unread = HashMap::new();
    let props = k.player.as_ref().unwrap_or(&unread);
    let meta: HashMap<String, OwnedValue> = props
        .get("Metadata")
        .and_then(|v| HashMap::try_from(v.clone()).ok())
        .unwrap_or_default();
    let artist = meta
        .get("xesam:artist")
        .and_then(|v| Vec::<String>::try_from(v.clone()).ok())
        .map(|a| a.join(", "))
        .or_else(|| s(&meta, "xesam:artist"))
        .map(|a| clean(&a))
        .unwrap_or_default();
    let length = meta
        .get("mpris:length")
        .and_then(|v| {
            i64::try_from(v.clone())
                .ok()
                .or_else(|| u64::try_from(v.clone()).ok().map(|u| u as i64))
        })
        .unwrap_or(0);
    let url = s(&meta, "mpris:artUrl");
    let art_url = url
        .clone()
        .filter(|u| u.starts_with("https://") || u.starts_with("http://"));
    // A local picture, or a web one already fetched into the cache.
    let art = url
        .as_deref()
        .and_then(|u| u.strip_prefix("file://"))
        .map(crate::open::percent_decode)
        .or_else(|| {
            art_url
                .as_deref()
                .map(art_cache)
                .filter(|p| p.is_file())
                .map(|p| p.to_string_lossy().into_owned())
        });
    // kestrel's own browser host says it (`kestrel:pid`), as KDE's integration does (`kde:pid`).
    let pid = meta
        .get("kestrel:pid")
        .or_else(|| meta.get("kde:pid"))
        .and_then(|v| {
            i64::try_from(v.clone())
                .ok()
                .or_else(|| u32::try_from(v.clone()).ok().map(i64::from))
        })
        .and_then(|p| u32::try_from(p).ok())
        .or_else(|| bus.rsplit(".instance").next().and_then(|p| p.parse().ok()));
    Player {
        bus: bus.to_string(),
        identity: s(&k.root, "Identity").unwrap_or_default(),
        // Pages put invisible direction marks, non-breaking spaces and whole posts in titles.
        title: clean(&s(&meta, "xesam:title").unwrap_or_default()),
        artist,
        album: clean(&s(&meta, "xesam:album").unwrap_or_default()),
        art,
        art_url,
        playing: s(props, "PlaybackStatus").as_deref() == Some("Playing"),
        length,
        can_next: flag(props, "CanGoNext"),
        can_prev: flag(props, "CanGoPrevious"),
        can_seek: flag(props, "CanSeek"),
        pid,
    }
}

/// One browser tab can be reported twice: by the browser itself (true playback state,
/// position and controls, but a generic title like "Apple Music - Web Player") and by the
/// browser integration (the song, artist and cover, but a playback state that goes stale).
/// Join them: what is playing from the integration, how it is playing from the browser.
fn join_browser_players(players: &mut Vec<Player>) {
    // kestrel's own browser player (the "kestrel media" extension) reads the page itself and
    // is exact: with it there, the browser's generic player and the integration's go.
    // Only one that knows what is playing counts (a freshly started helper has nothing yet).
    // It is stale when the browser says something plays and it says nothing does: the
    // playing tab is one it does not follow (an old Apple Music tab paused, YouTube playing in
    // another). Then the browser's own player is the truth.
    // It is also stale when the browser is playing something else: the helper follows one tab
    // and can keep saying "playing" for it after you moved to another (2026-11-15: it showed
    // the Omarchy video at 0:00 while the herdr video played; the browser's player was right).
    let norm = |t: &str| {
        let t = t.trim().to_lowercase();
        t.strip_suffix(" - youtube")
            .unwrap_or(&t)
            .trim()
            .to_string()
    };
    let same = |a: &str, b: &str| {
        let (a, b) = (norm(a), norm(b));
        a.is_empty() || b.is_empty() || a.contains(&b) || b.contains(&a)
    };
    // The browser's own player leads whenever there is one for that browser: its state, position
    // and controls have been right every time, while the helper fell behind (the wrong tab,
    // "Stopped" with no title while a video played: 0:00, paused, no visualiser). The helper only
    // fills in what the browser's player lacks for the same video (an exact title, a picture),
    // then goes.
    let helpers: Vec<Player> = players
        .iter()
        .filter(|p| p.bus.contains(".kestrel_browser."))
        .cloned()
        .collect();
    let is_native = |p: &Player| {
        !p.bus.contains(".kestrel_browser.")
            && !p.bus.contains("browser_integration")
            && !p.bus.contains("browser-integration")
    };
    let mut led: Vec<String> = Vec::new();
    for n in players
        .iter_mut()
        .filter(|p| is_native(p) && p.pid.is_some())
    {
        for h in helpers.iter().filter(|h| h.pid == n.pid) {
            led.push(h.bus.clone());
            if !h.title.trim().is_empty() && same(&n.title, &h.title) {
                if n.art.is_none() {
                    n.art.clone_from(&h.art);
                }
                if h.title.len() > n.title.len() {
                    n.title.clone_from(&h.title);
                }
                if n.artist.trim().is_empty() {
                    n.artist.clone_from(&h.artist);
                }
            }
        }
    }
    players.retain(|p| !led.contains(&p.bus));
    let stale = |helper: &Player, all: &[Player]| {
        !helper.playing
            && all
                .iter()
                .any(|p| !p.bus.contains(".kestrel_browser.") && p.pid == helper.pid && p.playing)
    };
    // The browser's own player for the same video as a trusted helper is a duplicate; one for
    // a different video (two tabs, two windows) is another player and stays.
    let duplicate = |p: &Player, helpers: &[&Player]| {
        helpers
            .iter()
            .any(|h| h.pid == p.pid && same(&h.title, &p.title))
    };
    let snapshot = players.clone();
    let trusted = |p: &Player| {
        p.bus.contains(".kestrel_browser.") && !p.title.trim().is_empty() && !stale(p, &snapshot)
    };
    let own: Vec<u32> = players
        .iter()
        .filter(|p| trusted(p))
        .filter_map(|p| p.pid)
        .collect();
    if !own.is_empty() {
        // The page may not give a picture (YouTube live, some Shorts); the browser's own player
        // for the same tab usually has its thumbnail: borrow it rather than show none.
        for helper in players.iter_mut() {
            if trusted(helper) && helper.art.is_none() {
                let pid = helper.pid;
                // Only from the same video: another tab's thumbnail would be wrong.
                let title = helper.title.clone();
                helper.art = snapshot
                    .iter()
                    .find(|p| {
                        !p.bus.contains(".kestrel_browser.")
                            && p.pid == pid
                            && p.art.is_some()
                            && same(&p.title, &title)
                    })
                    .and_then(|p| p.art.clone());
            }
        }
        let helpers: Vec<Player> = snapshot.iter().filter(|p| trusted(p)).cloned().collect();
        let helpers: Vec<&Player> = helpers.iter().collect();
        players.retain(|p| {
            trusted(p)
                || !(p.bus.contains(".kestrel_browser.")
                    || (p.pid.is_some_and(|pid| own.contains(&pid)) && duplicate(p, &helpers)))
        });
        return;
    }
    // No helper to trust: its stale entries go, the browser's own players stay.
    players.retain(|p| !p.bus.contains(".kestrel_browser.") || trusted(p));
    let integration: Vec<Player> = players
        .iter()
        .filter(|p| p.bus.contains("browser_integration") || p.bus.contains("browser-integration"))
        .cloned()
        .collect();
    for rich in integration {
        let Some(pid) = rich.pid else {
            continue;
        };
        let Some(native) = players
            .iter_mut()
            .find(|p| p.bus != rich.bus && p.pid == Some(pid))
        else {
            continue;
        };
        native.title = rich.title.clone();
        native.artist = rich.artist.clone();
        native.album = rich.album.clone();
        if rich.art.is_some() {
            native.art = rich.art.clone();
        }
        players.retain(|p| p.bus != rich.bus);
    }
}

/// Richer metadata wins when two players show the same thing.
fn richness(p: &Player) -> u8 {
    u8::from(p.art.is_some()) * 2 + u8::from(!p.artist.is_empty()) + u8::from(p.length > 0)
}

/// The players to show, from what is known of each. Taken in name order: joining and merging
/// keep the first of equals, so in a HashMap's order the player shown (and the one commands
/// went to) could change with nothing changed on the bus but the map's layout.
fn build(known: &BTreeMap<String, Known>) -> State {
    let mut all: Vec<Player> = known
        .iter()
        .filter(|(_, k)| k.player.is_some())
        .map(|(bus, k)| player(bus, k))
        .collect();
    join_browser_players(&mut all);
    let mut players: Vec<Player> = Vec::new();
    for p in all {
        if p.title.trim().is_empty() {
            continue;
        }
        if let Some(dup) = players.iter_mut().find(|q| same_media(q, &p)) {
            if richness(&p) > richness(dup) {
                *dup = p;
            }
        } else {
            players.push(p);
        }
    }
    // A browser often keeps a bare placeholder ("Apple Music - Web Player": no cover, no
    // artist, no length) next to the real track; drop it when the same app has a real one.
    let real: Vec<String> = players
        .iter()
        .filter(|p| richness(p) > 0)
        .map(|p| p.identity.clone())
        .collect();
    players.retain(|p| richness(p) > 0 || !real.contains(&p.identity));
    players.sort_by(|a, b| b.playing.cmp(&a.playing).then(a.bus.cmp(&b.bus)));
    State { players }
}

pub(crate) fn same_media(a: &Player, b: &Player) -> bool {
    let norm = |t: &str| {
        t.trim()
            .trim_end_matches(" - YouTube")
            .trim_end_matches(" - YouTube Music")
            .to_lowercase()
    };
    norm(&a.title) == norm(&b.title)
}

pub async fn command(cmd: Command) {
    let r = async {
        let c = dbus::session().await?;
        match &cmd {
            Command::PlayPause(b) => {
                dbus::proxy(&c, b, PATH, PLAYER)
                    .await?
                    .call::<_, _, ()>("PlayPause", &())
                    .await
            }
            Command::Play(b) | Command::Pause(b) | Command::Stop(b) => {
                let method = match &cmd {
                    Command::Play(_) => "Play",
                    Command::Pause(_) => "Pause",
                    _ => "Stop",
                };
                dbus::proxy(&c, b, PATH, PLAYER)
                    .await?
                    .call(method, &())
                    .await
            }
            Command::Next(b) => {
                let p = dbus::proxy(&c, b, PATH, PLAYER).await?;
                // Read from the player now, not from the last state shown.
                if p.get_property::<bool>("CanGoNext").await.unwrap_or(true) {
                    return p.call("Next", &()).await;
                }
                let meta: HashMap<String, OwnedValue> = p.get_property("Metadata").await?;
                let track = meta
                    .get("mpris:trackid")
                    .and_then(|v| zbus::zvariant::OwnedObjectPath::try_from(v.clone()).ok());
                let length = meta.get("mpris:length").and_then(|v| {
                    i64::try_from(v.clone())
                        .ok()
                        .or_else(|| u64::try_from(v.clone()).ok().map(|u| u as i64))
                });
                match (track, length) {
                    // MPRIS ignores a position past the track's length, so the length itself.
                    (Some(t), Some(len)) if len > 0 => p.call("SetPosition", &(t, len)).await,
                    _ => Ok(()),
                }
            }
            Command::Previous(b) => {
                dbus::proxy(&c, b, PATH, PLAYER)
                    .await?
                    .call("Previous", &())
                    .await
            }
            Command::Seek(b, pos) => {
                let p = dbus::proxy(&c, b, PATH, PLAYER).await?;
                let meta: HashMap<String, OwnedValue> = p.get_property("Metadata").await?;
                let track = meta
                    .get("mpris:trackid")
                    .and_then(|v| zbus::zvariant::OwnedObjectPath::try_from(v.clone()).ok());
                match track {
                    Some(t) => p.call("SetPosition", &(t, *pos)).await,
                    None => Ok(()),
                }
            }
        }
    }
    .await;
    if let Err(e) = r {
        log::warn!("mpris {cmd:?}: {e}");
    }
}

/// Current position (microseconds); MPRIS does not signal it, so it is read on demand.
pub async fn position(bus: String) -> Option<i64> {
    let c = dbus::session().await.ok()?;
    dbus::get(&c, &bus, PATH, PLAYER, "Position").await.ok()
}

/// A player's name worth following (playerctld only mirrors the others).
pub(crate) fn followed(name: &str) -> bool {
    name.starts_with(PREFIX) && !name.ends_with(".playerctld")
}

/// What the bus said, as far as the players' state is concerned.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Event {
    /// A player's properties changed (`PropertiesChanged`, from its unique name).
    Changed { sender: String },
    /// A player's name changed hands (`NameOwnerChanged`); `new` is empty when it left.
    Owner { name: String, new: String },
}

impl Event {
    fn from_message(m: &zbus::Message) -> Option<Event> {
        let h = m.header();
        match h.member().map(|m| m.as_str()) {
            Some("PropertiesChanged") => Some(Event::Changed {
                sender: h.sender()?.to_string(),
            }),
            Some("NameOwnerChanged") => {
                let (name, _old, new) = m.body().deserialize::<(String, String, String)>().ok()?;
                Some(Event::Owner { name, new })
            }
            _ => None,
        }
    }
}

/// The players' state kept from the bus's signals, with no I/O: it says which player to read
/// and takes what was read (`learned`). `stream` is its driver on the real bus; the simulation
/// tests (`crate::sim::mpris`) drive it against a simulated one.
#[derive(Default)]
pub(crate) struct Tracker {
    known: BTreeMap<String, Known>,
    /// Unique names that signalled since the last `take_stale`.
    dirty: BTreeSet<String>,
}

impl Tracker {
    /// One signal. Returns the player to read now (one that appeared or changed hands); one
    /// that left goes, and one that said something changed is only marked, to be read once at
    /// the end of the burst (`take_stale`).
    pub(crate) fn event(&mut self, e: Event) -> Option<String> {
        match e {
            Event::Changed { sender } => {
                self.dirty.insert(sender);
                None
            }
            Event::Owner { name, .. } if !followed(&name) => None,
            Event::Owner { name, new } if new.is_empty() => {
                self.known.remove(&name);
                None
            }
            Event::Owner { name, .. } => Some(name),
        }
    }

    /// What reading `name` gave: nothing means it is gone.
    pub(crate) fn learned(&mut self, name: String, k: Option<Known>) {
        match k {
            Some(k) => self.known.insert(name, k),
            None => self.known.remove(&name),
        };
    }

    /// The players that signalled since the last call, to be read again (each once, however
    /// many signals it sent).
    pub(crate) fn take_stale(&mut self) -> Vec<String> {
        let dirty = std::mem::take(&mut self.dirty);
        self.known
            .iter()
            .filter(|(_, k)| dirty.contains(&k.owner))
            .map(|(bus, _)| bus.clone())
            .collect()
    }

    pub(crate) fn state(&self) -> State {
        build(&self.known)
    }

    /// Each followed name with its owner and the player read from it, in name order.
    #[cfg(test)]
    pub(crate) fn snapshot(&self) -> Vec<(String, String, Player)> {
        let mut v: Vec<_> = self
            .known
            .iter()
            .map(|(bus, k)| (bus.clone(), k.owner.clone(), player(bus, k)))
            .collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v
    }
}

/// One message from the bus, given to the tracker; a player it asks for is read at once.
async fn feed(c: &Connection, t: &mut Tracker, m: &zbus::Message) {
    if let Some(name) = Event::from_message(m).and_then(|e| t.event(e)) {
        let k = learn(c, &name).await;
        t.learned(name, k);
    }
}

/// The service's state stream: a snapshot on start and after every change.
pub fn stream() -> impl Stream<Item = State> {
    crate::stream::channel(4, async |mut out| {
        let c = match dbus::connect(dbus::Bus::Session).await {
            Ok(c) => c,
            Err(e) => {
                log::error!("media: no session bus ({e})");
                return;
            }
        };
        let props = MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface("org.freedesktop.DBus.Properties")
            .and_then(|b| b.member("PropertiesChanged"))
            .and_then(|b| b.path(PATH))
            .map(|b| b.build());
        let owners = MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface("org.freedesktop.DBus")
            .and_then(|b| b.member("NameOwnerChanged"))
            .and_then(|b| b.arg0ns(ROOT))
            .map(|b| b.build());
        let (Ok(props), Ok(owners)) = (props, owners) else {
            return;
        };
        // Listening before the first read: nothing said in between is missed.
        let (Ok(a), Ok(b)) = (
            MessageStream::for_match_rule(props, &c, Some(64)).await,
            MessageStream::for_match_rule(owners, &c, Some(16)).await,
        ) else {
            return;
        };
        let mut events = Box::pin(futures::stream::select(a, b).filter_map(|m| async { m.ok() }));
        let mut t = Tracker::default();
        let names = match zbus::fdo::DBusProxy::new(&c).await {
            Ok(d) => d.list_names().await.unwrap_or_default(),
            Err(_) => Vec::new(),
        };
        for n in names.iter().map(|n| n.to_string()).filter(|n| followed(n)) {
            let k = learn(&c, &n).await;
            t.learned(n, k);
        }
        // Signals that come together (a new track: title, art, length) are shown together.
        const QUIET: std::time::Duration = std::time::Duration::from_millis(60);
        let mut last: Option<State> = None;
        // A browser drops its player and makes a new one on every switch (the next Short, the
        // next video); shown as is, the music bubble vanished and came back each time. A
        // player that leaves is kept for a moment: if one comes back, it simply updates.
        const GRACE: std::time::Duration = std::time::Duration::from_millis(1500);
        let mut hold_until: Option<tokio::time::Instant> = None;
        loop {
            let s = t.state();
            let lost = last
                .as_ref()
                .is_some_and(|l| !l.players.is_empty() && s.players.len() < l.players.len());
            let mut first = None;
            if lost {
                let deadline =
                    *hold_until.get_or_insert_with(|| tokio::time::Instant::now() + GRACE);
                if tokio::time::Instant::now() < deadline {
                    match tokio::time::timeout_at(deadline, events.next()).await {
                        Ok(None) => return,
                        Ok(Some(m)) => first = Some(m),
                        // The moment passed: look again.
                        Err(_) => continue,
                    }
                }
            }
            if first.is_none() {
                hold_until = None;
                if last.as_ref() != Some(&s) {
                    last = Some(s.clone());
                    let _ = out.send(s).await;
                }
                match events.next().await {
                    Some(m) => first = Some(m),
                    None => return,
                }
            }
            let Some(m) = first else { continue };
            feed(&c, &mut t, &m).await;
            let start = tokio::time::Instant::now();
            while let Some(m) = crate::stream::in_burst(&mut events, start, QUIET).await {
                let Some(m) = m else { return };
                feed(&c, &mut t, &m).await;
            }
            // Each player that signalled, read again whole (once, however many signals).
            for bus in t.take_stale() {
                let k = learn(&c, &bus).await;
                t.learned(bus, k);
            }
        }
    })
}

#[cfg(test)]
mod join_tests {
    use super::*;

    #[test]
    fn a_helper_without_a_picture_borrows_the_browsers() {
        let native = Player {
            bus: "org.mpris.MediaPlayer2.chromium.instance1".into(),
            title: "Video".into(),
            playing: true,
            pid: Some(1),
            art: Some("/tmp/thumb".into()),
            ..Player::default()
        };
        let helper = Player {
            bus: "org.mpris.MediaPlayer2.kestrel_browser.instance1".into(),
            title: "Video, exact title".into(),
            playing: true,
            pid: Some(1),
            ..Player::default()
        };
        let mut v = vec![native, helper];
        join_browser_players(&mut v);
        // The browser's player leads (its controls and position), with the helper's exact title.
        assert_eq!(v.len(), 1);
        assert!(v[0].bus.contains(".chromium."));
        assert_eq!(v[0].title, "Video, exact title");
        assert_eq!(v[0].art.as_deref(), Some("/tmp/thumb"));
    }

    #[test]
    fn the_browsers_own_player_leads() {
        let native = Player {
            bus: "org.mpris.MediaPlayer2.chromium.instance1".into(),
            title: "I LOVE the herdr desktop app".into(),
            playing: true,
            pid: Some(1),
            ..Player::default()
        };
        let helper = Player {
            bus: "org.mpris.MediaPlayer2.kestrel_browser.instance1".into(),
            title: "So I've Been Using Omarchy for 357 Days".into(),
            playing: true,
            pid: Some(1),
            ..Player::default()
        };
        let mut v = vec![native, helper];
        join_browser_players(&mut v);
        // Chromium's own player is the truth for its browser; the helper's other tab goes.
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].title, "I LOVE the herdr desktop app");
    }

    #[test]
    fn a_stale_helper_loses_to_the_browser_playing() {
        let native = Player {
            bus: "org.mpris.MediaPlayer2.chromium.instance1".into(),
            title: "A YouTube video".into(),
            playing: true,
            pid: Some(1),
            ..Player::default()
        };
        let helper = Player {
            bus: "org.mpris.MediaPlayer2.kestrel_browser.instance1".into(),
            title: "Monday".into(),
            playing: false,
            pid: Some(1),
            ..Player::default()
        };
        let mut v = vec![native, helper];
        join_browser_players(&mut v);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].title, "A YouTube video");
        assert!(v[0].playing);
    }

    #[test]
    fn a_tab_reported_twice_becomes_one_player() {
        let native = Player {
            bus: "org.mpris.MediaPlayer2.chromium.instance132820".into(),
            identity: "Chromium".into(),
            title: "Apple Music - Web Player".into(),
            playing: true,
            length: 620_000_000,
            pid: Some(132_820),
            ..Player::default()
        };
        let rich = Player {
            bus: "org.mpris.MediaPlayer2.plasma-browser-integration".into(),
            identity: "Chromium".into(),
            title: "Cry".into(),
            artist: "Charlie Puth & Kenny G".into(),
            art: Some("/tmp/a.jpg".into()),
            playing: false,
            pid: Some(132_820),
            ..Player::default()
        };
        let mut v = vec![native, rich];
        join_browser_players(&mut v);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].title, "Cry");
        assert!(v[0].playing, "playback state comes from the browser");
        assert_eq!(v[0].bus, "org.mpris.MediaPlayer2.chromium.instance132820");
        assert_eq!(v[0].art.as_deref(), Some("/tmp/a.jpg"));
    }
}

#[cfg(test)]
mod clean_tests {
    #[test]
    fn a_title_is_one_line() {
        assert_eq!(
            super::clean("\u{200e}Day one\n\nI looked\u{a0}at it\t now  "),
            "Day one I looked at it now"
        );
    }
}
