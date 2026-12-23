//! kestrel is the desktop's notification server (`org.freedesktop.Notifications`).

use futures::{SinkExt, Stream};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::SystemTime;
use tokio::sync::mpsc;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{OwnedValue, Structure};
use zbus::{Connection, interface};

/// Decoded RGBA pixels. `id` is a hash of the content, so the UI can keep one renderer
/// handle per distinct image however often the service re-reads it.
#[derive(Clone, Debug)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub data: Arc<Vec<u8>>,
    pub id: u64,
}

impl Pixels {
    pub fn new(width: u32, height: u32, data: Vec<u8>) -> Self {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (width, height).hash(&mut h);
        data.hash(&mut h);
        Self {
            width,
            height,
            data: Arc::new(data),
            id: h.finish(),
        }
    }
}

impl PartialEq for Pixels {
    fn eq(&self, o: &Self) -> bool {
        self.id == o.id
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Image {
    /// As the spec gives it: a path, a `file://` URI or a theme icon's name (`file_of`).
    Path(String),
    Rgba(Pixels),
}

/// What a notification kestrel makes itself is about, tagged where it is made: what it may do
/// (come through Do not disturb, be a Notifications row) is read from this, never inferred
/// from its app name or its buttons (an `kestrel-agent:` button let a failed or finished
/// agent's notice through Do not disturb as if it waited on an approval).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Own {
    /// Anything else (an app's, or kestrel's own system notices).
    #[default]
    None,
    /// An agent waiting on the user (an approval, a question).
    AgentWaiting,
    /// An agent's turn done.
    AgentDone,
    /// An agent failed.
    AgentFailed,
    /// A capture of the user's own (a screenshot, a recording saved): its card or banner said it at
    /// once, so it is history to find, never a row arriving in an open Desk (that reflowed the
    /// Desk under a screenshot of it: a report 2026-12-15).
    Capture,
}

impl Own {
    /// One of an agent's (the Desk's Agents shows the session itself).
    pub fn agent(self) -> bool {
        matches!(self, Own::AgentWaiting | Own::AgentDone | Own::AgentFailed)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Notification {
    pub id: u32,
    pub app: String,
    /// The app's desktop entry, as it names it (the spec's `desktop-entry` hint: "vesktop",
    /// "org.gnome.Nautilus"), empty when it does not: what a click on it brings forward.
    pub desktop: String,
    /// Icon name or path for the app.
    pub app_icon: String,
    pub summary: String,
    pub body: String,
    pub actions: Vec<(String, String)>,
    pub image: Option<Image>,
    pub urgency: u8,
    /// Milliseconds; -1 = server default, 0 = never.
    pub timeout: i32,
    pub time: SystemTime,
    /// The sound it asks for (spec hints `sound-file`, `sound-name`, `suppress-sound`).
    pub sound: crate::sounds::Sound,
    /// It updates one already shown (`replaces_id`): a progress or a changed message, which
    /// does not sound again.
    pub replaced: bool,
    /// The spec's `resident` hint: it stays after one of its actions is invoked (a reminder
    /// with "Snooze"), until dismissed or closed by its app.
    pub resident: bool,
    /// It shows a progress (the spec's `value` hint: a download, a copy): its updates never
    /// sound.
    pub progress: bool,
    /// The spec's `transient` hint: it shows as a banner but is never kept in the list or the
    /// history (a volume change, a screenshot taken: passing news).
    pub transient: bool,
    /// The spec's `category` hint ("im.received", "email.arrived", "device.added"), empty when
    /// it gives none: what kind of thing it is (the Desk groups by it).
    pub category: String,
    /// kestrel's own tag (`Own`); an app's is always `Own::None`.
    pub own: Own,
    /// The connection that sent it (its unique bus name): a reply goes to it alone.
    pub sender: String,
    /// It can be answered in place (KDE's inline reply, which Telegram, KDE Connect and the
    /// Chromium apps use): its `inline-reply` action, kept out of its buttons.
    pub reply: Option<Reply>,
}

/// An inline reply a notification asks for (plasma-workspace libnotificationmanager:
/// notification.cpp, server_p.cpp): its button's words (the `inline-reply` action's label),
/// and the field's placeholder (`x-kde-reply-placeholder-text`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reply {
    pub label: String,
    pub placeholder: String,
}

/// The `inline-reply` action taken out of `actions` as its own `Reply` (the first only, as
/// KDE's server takes it).
fn take_reply(
    actions: &mut Vec<(String, String)>,
    hints: &HashMap<String, OwnedValue>,
) -> Option<Reply> {
    let i = actions.iter().position(|(k, _)| k == "inline-reply")?;
    let (_, label) = actions.remove(i);
    let placeholder = hints
        .get("x-kde-reply-placeholder-text")
        .and_then(|v| String::try_from(v.clone()).ok())
        .unwrap_or_default();
    Some(Reply { label, placeholder })
}

#[derive(Clone, Debug)]
pub enum Event {
    Added(Box<Notification>),
    Closed(u32),
}

#[derive(Clone, Copy, Debug)]
pub enum Reason {
    Expired = 1,
    Dismissed = 2,
    Closed = 3,
    /// The spec's "undefined/reserved": a duplicate never shown (`SAME_WITHIN`).
    Undefined = 4,
}

/// A notification the same as one taken this recently (its app, words and buttons) is one
/// card, not two: a web app open in several tabs sends each message once per tab. The
/// duplicate is never shown and its sender hears it closed (Omarchy's two-second rule).
const SAME_WITHIN: std::time::Duration = std::time::Duration::from_secs(2);

/// The notifications taken in the last `SAME_WITHIN`: what each says (hashed) and when.
static RECENT: Mutex<Vec<(u64, std::time::Instant)>> = Mutex::new(Vec::new());

/// Whether a new notification saying `what` repeats one taken within `SAME_WITHIN`; if not,
/// it is remembered.
fn repeats(what: u64) -> bool {
    let now = std::time::Instant::now();
    let mut recent = RECENT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    recent.retain(|(_, at)| now.duration_since(*at) < SAME_WITHIN);
    if recent.iter().any(|(k, _)| *k == what) {
        return true;
    }
    recent.push((what, now));
    false
}

/// The server's connection while it runs, for the signals the shell sends (closed, an
/// action). Replaced on every reconnect: it was set once, so after the session bus restarted
/// every "closed" and action went to the dead first connection and apps never heard them.
static SERVER: Mutex<Option<Connection>> = Mutex::new(None);

/// The ids, kept for the process, not per connection: a server made again after a reconnect
/// started counting from 1 and gave out ids still shown, so a new notification replaced an
/// old one.
static IDS: LazyLock<Mutex<Ids>> = LazyLock::new(Mutex::default);

fn ids() -> std::sync::MutexGuard<'static, Ids> {
    IDS.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

struct Server {
    tx: mpsc::UnboundedSender<Event>,
}

/// The ids given out: the last one, and the ones the shell shows now (its list, sent after
/// every change by `shown`, plus the ones given since).
#[derive(Default)]
struct Ids {
    last: u32,
    shown: HashSet<u32>,
}

impl Ids {
    /// A new id: the one after the last, past `u32::MAX` back to 1 (0 means "none" in the
    /// spec), and never one still shown (an app's or one of kestrel's own, which count down
    /// from the top).
    fn next(&mut self) -> u32 {
        loop {
            self.last = self.last.checked_add(1).unwrap_or(1);
            if self.shown.insert(self.last) {
                return self.last;
            }
        }
    }
}

/// The last id given out, kept with the history so a restarted shell goes on from it.
pub fn last_id() -> u32 {
    ids().last
}

/// After a restart: ids go on from `last`, and `kept` (restored notifications whose apps may
/// still be running, and still close, update or answer them by id) are never given again.
pub fn resume(last: u32, kept: impl IntoIterator<Item = u32>) {
    let mut ids = ids();
    ids.last = ids.last.max(last);
    ids.shown.extend(kept);
}

/// The ids the shell shows now, after every change to its list: a new notification never gets
/// one of them, however far the counter has gone round.
pub fn shown(ids: impl IntoIterator<Item = u32>) {
    let shown = ids.into_iter().collect();
    self::ids().shown = shown;
}

fn sound_from_hints(hints: &HashMap<String, OwnedValue>) -> crate::sounds::Sound {
    use crate::sounds::Sound;
    let text = |k: &str| {
        hints
            .get(k)
            .and_then(|v| String::try_from(v.clone()).ok())
            .filter(|s| !s.is_empty())
    };
    if hints
        .get("suppress-sound")
        .and_then(|v| bool::try_from(v.clone()).ok())
        .unwrap_or(false)
    {
        Sound::Silent
    } else if let Some(f) = text("sound-file") {
        let f = f.strip_prefix("file://").unwrap_or(&f).to_string();
        Sound::File(f.into())
    } else if let Some(n) = text("sound-name") {
        Sound::Named(n)
    } else {
        Sound::Default
    }
}

/// The spec's `image-data` pixels (rows `stride` bytes apart, 3 or 4 bytes a pixel) as RGBA.
/// Every number comes from whichever program sent the notification: a negative or huge size,
/// a stride shorter than a row, or 1 or 2 channels made the old loop allocate exabytes or
/// slice past the data and panic. Now each is checked and such an image is simply not shown.
fn decode_rgba(w: i32, h: i32, stride: i32, channels: i32, data: &[u8]) -> Option<Pixels> {
    let (w, h, stride) = (
        usize::try_from(w).ok()?,
        usize::try_from(h).ok()?,
        usize::try_from(stride).ok()?,
    );
    if w == 0 || h == 0 || !matches!(channels, 3 | 4) {
        return None;
    }
    let channels = channels as usize;
    // Every row must fit its stride, and every row the data (the last may end short of it).
    let row = w.checked_mul(channels)?;
    if stride < row || data.len() < stride.checked_mul(h - 1)?.checked_add(row)? {
        return None;
    }
    let mut rgba = Vec::with_capacity(w.checked_mul(h)?.checked_mul(4)?);
    for line in (0..h).map(|y| &data[y * stride..y * stride + row]) {
        for px in line.chunks_exact(channels) {
            rgba.extend_from_slice(&px[..3]);
            rgba.push(if channels == 4 { px[3] } else { 255 });
        }
    }
    let (w, h) = (u32::try_from(w).ok()?, u32::try_from(h).ok()?);
    // Kept no bigger than it is ever drawn (as dunst's and mako's `max-icon-size`): a chat
    // app's avatar or a player's cover came at up to 1024 px (4 MB), and the list keeps 50.
    if w.max(h) > IMAGE_MAX {
        let img = image::RgbaImage::from_raw(w, h, rgba)?;
        let k = IMAGE_MAX as f32 / w.max(h) as f32;
        let (nw, nh) = (
            ((w as f32 * k).round() as u32).max(1),
            ((h as f32 * k).round() as u32).max(1),
        );
        let small = image::imageops::thumbnail(&img, nw, nh);
        return Some(Pixels::new(nw, nh, small.into_raw()));
    }
    Some(Pixels::new(w, h, rgba))
}

/// The largest side a notification's own pixels are kept at: twice the card's picture
/// (`panels::notifications::THUMB`, 56), so they stay sharp on a 2x screen.
const IMAGE_MAX: u32 = 128;

fn image_from_hints(hints: &HashMap<String, OwnedValue>) -> Option<Image> {
    for key in ["image-data", "image_data", "icon_data"] {
        if let Some(v) = hints.get(key)
            && let Ok(s) = Structure::try_from(v.clone())
        {
            let f = s.fields();
            if f.len() == 7 {
                let num = |i: usize| i32::try_from(&f[i]).ok();
                let (Some(w), Some(h), Some(stride)) = (num(0), num(1), num(2)) else {
                    continue;
                };
                let alpha = bool::try_from(&f[3]).unwrap_or(true);
                let channels = num(5).unwrap_or(if alpha { 4 } else { 3 });
                let Ok(data) = Vec::<u8>::try_from(f[6].try_clone().ok()?) else {
                    continue;
                };
                return decode_rgba(w, h, stride, channels, &data).map(Image::Rgba);
            }
        }
    }
    for key in ["image-path", "image_path"] {
        if let Some(v) = hints.get(key)
            && let Ok(p) = String::try_from(v.clone())
            && !p.is_empty()
        {
            // Kept as given (a file, a URI or a theme icon's name): `file_of` reads it.
            return Some(Image::Path(p));
        }
    }
    None
}

/// A notification's icon or picture as the spec gives it (`app_icon`, the `image-path` hint),
/// as a file: a `file://` URI (its `%XX` escapes decoded) or an absolute path is that file;
/// anything else is the name of an icon in the icon theme ("gtk-dialog-info"), found as every
/// icon is (`icons::lookup`: an .svg or a .png). The one reading for both, done where it is
/// drawn, so a name kept in the history is found again when the theme has it. None: a name in
/// no theme.
pub fn file_of(p: &str) -> Option<std::path::PathBuf> {
    if p.is_empty() {
        return None;
    }
    let file = match p.strip_prefix("file://") {
        Some(uri) => unescape(uri),
        None => p.to_string(),
    };
    let path = std::path::Path::new(&file);
    if path.is_absolute() {
        return Some(path.to_path_buf());
    }
    crate::icons::lookup(&file)
}

/// A URI's path with its `%XX` escapes decoded ("My%20Pictures" is "My Pictures"); an escape
/// that is not two hex digits is kept as written.
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16);
        match (
            b[i],
            b.get(i + 1).copied().and_then(hex),
            b.get(i + 2).copied().and_then(hex),
        ) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3;
            }
            (c, ..) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[interface(name = "org.freedesktop.Notifications")]
impl Server {
    #[allow(clippy::too_many_arguments)]
    async fn notify(
        &self,
        app_name: String,
        replaces_id: u32,
        app_icon: String,
        summary: String,
        body: String,
        actions: Vec<String>,
        hints: HashMap<String, OwnedValue>,
        expire_timeout: i32,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> u32 {
        let sender = header.sender().map(|s| s.to_string()).unwrap_or_default();
        // A repeat of one just taken: its own id (never shown), and closed at its sender once
        // it has that id (the reply goes first).
        if replaces_id == 0 {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (&app_name, &summary, &body, &actions).hash(&mut h);
            if repeats(h.finish()) {
                let id = {
                    let mut ids = ids();
                    let id = ids.next();
                    ids.shown.remove(&id);
                    id
                };
                log::debug!("notification from {app_name:?} repeats one shown: {id} closed");
                tokio::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    closed(id, Reason::Undefined).await;
                });
                return id;
            }
        }
        let id = {
            let mut ids = ids();
            if replaces_id > 0 {
                ids.shown.insert(replaces_id);
                replaces_id
            } else {
                ids.next()
            }
        };
        let urgency = hints
            .get("urgency")
            .and_then(|v| u8::try_from(v.clone()).ok())
            .unwrap_or(1);
        let desktop = hints
            .get("desktop-entry")
            .and_then(|v| String::try_from(v.clone()).ok())
            .unwrap_or_default();
        let sound = sound_from_hints(&hints);
        let resident = hints
            .get("resident")
            .and_then(|v| bool::try_from(v.clone()).ok())
            .unwrap_or(false);
        let transient = hints
            .get("transient")
            .and_then(|v| bool::try_from(v.clone()).ok())
            .unwrap_or(false);
        let category = hints
            .get("category")
            .and_then(|v| String::try_from(v.clone()).ok())
            .unwrap_or_default();
        let mut actions: Vec<(String, String)> = actions
            .chunks(2)
            .filter(|c| c.len() == 2)
            .map(|c| (c[0].clone(), c[1].clone()))
            .collect();
        let reply = take_reply(&mut actions, &hints);
        let n = Notification {
            id,
            desktop: desktop.clone(),
            app: if app_name.is_empty() {
                desktop.clone()
            } else {
                app_name
            },
            app_icon: if app_icon.is_empty() {
                desktop
            } else {
                app_icon
            },
            summary,
            body: clean_body(&body),
            actions,
            image: image_from_hints(&hints),
            urgency,
            timeout: expire_timeout,
            time: SystemTime::now(),
            sound,
            replaced: replaces_id > 0,
            resident,
            progress: hints.contains_key("value"),
            transient,
            category,
            own: Own::None,
            sender,
            reply,
        };
        let _ = self.tx.send(Event::Added(Box::new(n)));
        id
    }

    async fn close_notification(
        &self,
        id: u32,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) {
        let _ = self.tx.send(Event::Closed(id));
        let _ = Self::notification_closed(&emitter, id, Reason::Closed as u32).await;
    }

    fn get_capabilities(&self) -> Vec<&'static str> {
        vec![
            "body",
            "body-markup",
            "actions",
            "icon-static",
            "persistence",
            "sound",
            "inline-reply",
        ]
    }

    fn get_server_information(&self) -> (&'static str, &'static str, &'static str, &'static str) {
        ("kestrel", "kestrel", env!("CARGO_PKG_VERSION"), "1.2")
    }

    #[zbus(signal)]
    async fn notification_closed(
        emitter: &SignalEmitter<'_>,
        id: u32,
        reason: u32,
    ) -> zbus::Result<()>;

    /// KDE's inline reply: what was typed, sent to the notification's sender alone (a targeted
    /// signal, as plasma-workspace's `sendReplyText`), never broadcast on the bus.
    #[zbus(signal)]
    async fn notification_replied(
        emitter: &SignalEmitter<'_>,
        id: u32,
        text: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn action_invoked(emitter: &SignalEmitter<'_>, id: u32, action: &str)
    -> zbus::Result<()>;

    /// The spec's (1.2) token for the window an action brings up, sent just before
    /// `ActionInvoked`: GLib, Qt and Firefox activate their window with it.
    #[zbus(signal)]
    async fn activation_token(
        emitter: &SignalEmitter<'_>,
        id: u32,
        token: &str,
    ) -> zbus::Result<()>;
}

/// Bodies may carry a little markup; kestrel shows plain text.
fn clean_body(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    // `&amp;` last: decoded first, the text "&amp;lt;" became "<" instead of "&lt;".
    out.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
        // Chat apps send Markdown (Discord's **bold**): the marks are noise as plain text.
        .replace("**", "")
        .replace("~~", "")
        .replace('`', "")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

async fn emitter() -> Option<SignalEmitter<'static>> {
    let c = SERVER
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()?;
    SignalEmitter::new(&c, "/org/freedesktop/Notifications")
        .ok()
        .map(|e| e.into_owned())
}

/// Tell the sender a notification went away.
pub async fn closed(id: u32, reason: Reason) {
    if let Some(e) = emitter().await {
        let _ = Server::notification_closed(&e, id, reason as u32).await;
    }
}

/// Tell the sender one of its actions was chosen, with a token to bring its window forward
/// (`crate::activation`: the user pressed it); a notification that is not `resident` goes with it,
/// and its sender is told so.
pub async fn invoke(id: u32, action: String, resident: bool) {
    let token = crate::activation::token().await;
    if let Some(e) = emitter().await {
        if let Some(t) = token {
            let _ = Server::activation_token(&e, id, &t).await;
        }
        let _ = Server::action_invoked(&e, id, &action).await;
        if !resident {
            let _ = Server::notification_closed(&e, id, Reason::Dismissed as u32).await;
        }
    }
}

/// Answers notification `id` in place with `text`, to its `sender` alone, and closes it, as
/// KDE's server does after a reply.
pub async fn reply(id: u32, sender: String, text: String) {
    let Some(e) = emitter().await else {
        return;
    };
    let Ok(to) = zbus::names::BusName::try_from(sender) else {
        log::warn!("notification {id}: no sender to send its reply to");
        return;
    };
    let e = e.set_destination(to);
    if let Err(err) = Server::notification_replied(&e, id, &text).await {
        log::warn!("notification {id}: its reply was not sent ({err})");
    }
    closed(id, Reason::Dismissed).await;
}

/// Sends a notification from a process of kestrel's own (the idle manager, the lock) to the
/// desktop's notification server, as any app does (`Notify`): for a failure the user must
/// hear about. Its own failure is logged.
pub async fn tell(app: &str, summary: &str, body: &str) {
    let sent = async {
        let c = crate::dbus::session().await?;
        let hints: std::collections::HashMap<&str, zbus::zvariant::Value<'_>> =
            [("urgency", zbus::zvariant::Value::U8(2))].into();
        crate::dbus::proxy(
            &c,
            "org.freedesktop.Notifications",
            "/org/freedesktop/Notifications",
            "org.freedesktop.Notifications",
        )
        .await?
        .call::<_, _, u32>(
            "Notify",
            &(
                app,
                0u32,
                "dialog-error",
                summary,
                body,
                Vec::<&str>::new(),
                hints,
                -1i32,
            ),
        )
        .await
    };
    if let Err(e) = sent.await {
        log::error!("notification not sent ({summary}): {e}");
    }
}

/// The service's state stream: a snapshot on start and after every change.
pub fn stream() -> impl Stream<Item = Event> {
    crate::stream::channel(16, async |mut out| {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let server = Server { tx };
        let conn = async {
            crate::dbus::builder(crate::dbus::Bus::Session, crate::dbus::CALL_TIMEOUT)?
                .serve_at("/org/freedesktop/Notifications", server)?
                .build()
                .await
        }
        .await;
        let conn = match conn {
            Ok(c) => c,
            Err(e) => {
                log::error!("notifications: the bus connection could not be made ({e})");
                return;
            }
        };
        if let Err(e) = crate::dbus::own(&conn, "org.freedesktop.Notifications").await {
            log::error!("notifications: {e}");
            return;
        }
        *SERVER
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(conn.clone());
        // Until the bus goes (the server keeps its sender, so nothing else would end this):
        // then the name is taken again on a new connection.
        let forward = async {
            while let Some(e) = rx.recv().await {
                if out.send(e).await.is_err() {
                    return;
                }
            }
        };
        tokio::select! {
            () = forward => {}
            () = conn.closed() => {}
        }
        *SERVER
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    })
}

#[cfg(test)]
mod tests {
    /// KDE's inline reply: the `inline-reply` action becomes the reply (its label, the hint's
    /// placeholder), out of the buttons; the other actions stay in order.
    #[test]
    fn an_inline_reply_is_taken_out_of_the_buttons() {
        use std::collections::HashMap;
        let pair = |k: &str, l: &str| (k.to_string(), l.to_string());
        let mut actions = vec![
            pair("default", "Open"),
            pair("inline-reply", "Reply"),
            pair("mute", "Mute chat"),
        ];
        let hints: HashMap<String, zbus::zvariant::OwnedValue> = [(
            "x-kde-reply-placeholder-text".to_string(),
            zbus::zvariant::OwnedValue::try_from(zbus::zvariant::Value::from("Message Ana"))
                .unwrap(),
        )]
        .into();
        let r = super::take_reply(&mut actions, &hints).unwrap();
        assert_eq!(
            (r.label.as_str(), r.placeholder.as_str()),
            ("Reply", "Message Ana")
        );
        assert_eq!(
            actions,
            [pair("default", "Open"), pair("mute", "Mute chat")]
        );
        assert!(super::take_reply(&mut actions, &HashMap::new()).is_none());
    }

    /// The same words twice at once are one card; different words, or later, are not.
    #[test]
    fn a_repeat_within_two_seconds_is_one() {
        use super::repeats;
        assert!(!repeats(0xdead_0001));
        assert!(repeats(0xdead_0001), "the same, at once");
        assert!(!repeats(0xdead_0002), "different words");
    }

    #[test]
    fn image_data_from_any_sender_cannot_panic() {
        use super::decode_rgba;
        // 2x2 RGB, rows padded to 8 bytes; the last row may end without its padding.
        let data = [1, 2, 3, 4, 5, 6, 0, 0, 7, 8, 9, 10, 11, 12];
        let p = decode_rgba(2, 2, 8, 3, &data).unwrap();
        assert_eq!((p.width, p.height), (2, 2));
        assert_eq!(
            *p.data,
            [1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255]
        );
        // Each of these panicked or tried to allocate more memory than exists.
        assert!(decode_rgba(-1, 1, 4, 4, &[0; 4]).is_none());
        assert!(decode_rgba(i32::MAX, i32::MAX, i32::MAX, 4, &[0; 16]).is_none());
        assert!(decode_rgba(1, 1, 4, 1, &[0; 4]).is_none());
        assert!(decode_rgba(2, 2, -8, 4, &[0; 16]).is_none());
        assert!(
            decode_rgba(2, 2, 4, 4, &[0; 16]).is_none(),
            "stride under a row"
        );
        assert!(
            decode_rgba(2, 2, 8, 4, &[0; 15]).is_none(),
            "data too short"
        );
    }

    #[test]
    fn a_large_image_is_kept_at_the_size_it_is_drawn() {
        let p = super::decode_rgba(1024, 512, 1024 * 4, 4, &vec![200; 1024 * 512 * 4]).unwrap();
        assert_eq!(
            (p.width, p.height),
            (super::IMAGE_MAX, super::IMAGE_MAX / 2)
        );
        assert_eq!(
            p.data.len(),
            (super::IMAGE_MAX * super::IMAGE_MAX / 2 * 4) as usize
        );
        let small = super::decode_rgba(48, 48, 48 * 3, 3, &vec![9; 48 * 48 * 3]).unwrap();
        assert_eq!((small.width, small.height), (48, 48));
    }

    #[test]
    fn ids_go_round_and_skip_the_ones_shown() {
        let mut ids = super::Ids::default();
        assert_eq!((ids.next(), ids.next()), (1, 2));
        // Past the top it starts again at 1 (0 means "none"), stepping over every id still
        // shown: an app's (1) and kestrel's own, which count down from the top.
        ids.last = u32::MAX - 2;
        ids.shown = [u32::MAX - 1, 1].into();
        assert_eq!(ids.next(), u32::MAX);
        assert_eq!(ids.next(), 2);
        // Once gone from the shell's list, an id may come round again.
        ids.last = 0;
        ids.shown = [2].into();
        assert_eq!(ids.next(), 1);
        assert_eq!(ids.next(), 3);
    }

    #[test]
    fn bodies_are_plain_text() {
        assert_eq!(
            super::clean_body("<b>Hi</b> &amp; **Daily Digest**\n\n  `x` my__file  "),
            "Hi & Daily Digest\nx my__file"
        );
    }
}
