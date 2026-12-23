//! The events: what Lua's `kestrel.on` and `kestrel subscribe` hear, sent at one place
//! ([`emit`]) from where the shell learns of them (alerts, the live wallpaper, the services'
//! readings) and from the reads' rows after each turn (`App::publish`).
//!
//! An event is built only when someone listens: [`emit`] takes the event's kind and a function
//! that builds it, and with no handler for it in Lua and no subscriber to its topic it is one
//! atomic load and nothing else (as `modules::needs` keeps unused services off).
//!
//! Every event belongs to a topic, one of the reads ([`Query`]): a subscriber to `windows` gets
//! the read's rows first (the snapshot, as `q windows --json` has them), then each `window`
//! event and the rows again whenever they change, so it can never drift from the shell
//! (niri's event stream; kestrel's own "truth over events"). Each subscriber has a bounded
//! queue ([`QUEUE`]); one that stops reading is told `overflow` and let go, never buffered
//! without end (wayle#395: an unread stream filled dbus-broker's quota and cost the user's other
//! apps their bus). While the session is locked or the screen shared, private topics are
//! `paused` until it ends, then sent whole again; an agent's subscriber (`kestrel mcp`'s,
//! `Subscriber::agent`) has every topic paused then, so not even the timing of changes reaches
//! it.

use super::Ty;
use super::query::{Field, QUERIES, Query, Row, cell, row_value, rows_text, rows_value};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

/// What happened.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The focused screen shows another workspace.
    Workspace { id: i32 },
    /// Another window has focus, or the focused one another title.
    Window { class: String, title: String },
    /// A notification came.
    Notification {
        app: String,
        summary: String,
        body: String,
    },
    /// The island's player plays another track, or starts or stops.
    Media {
        title: String,
        artist: String,
        playing: bool,
    },
    /// A Bluetooth device connected or left.
    Device { name: String, connected: bool },
    /// The charger went in or out.
    Power { charging: bool, percent: i64 },
    /// The battery's charge moved a whole percent.
    Battery { percent: i64 },
    /// The live wallpaper's state changed.
    Wallpaper {
        state: &'static str,
        reason: String,
        path: String,
    },
    /// The session: locked or unlocked, the machine going to sleep or woken, the lid closed or
    /// opened (`what`: `lock`, `unlock`, `sleep`, `wake`, `lid-closed`, `lid-opened`).
    Session { what: &'static str },
    /// A read's rows changed: all of them, again.
    Rows(Query, Arc<Vec<Row>>),
}

/// An event's kind: its name, topic and fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Workspace,
    Window,
    Notification,
    Media,
    Device,
    Power,
    Battery,
    Wallpaper,
    Session,
    /// A read's rows, named `<read>-rows` (`Query::rows_event`).
    Rows(Query),
}

/// The kinds that carry their own payload, in the order they are listed.
const TYPED: [Kind; 9] = [
    Kind::Workspace,
    Kind::Window,
    Kind::Notification,
    Kind::Media,
    Kind::Device,
    Kind::Power,
    Kind::Battery,
    Kind::Wallpaper,
    Kind::Session,
];

const fn f(name: &'static str, ty: Ty) -> Field {
    Field { name, ty }
}

const WORKSPACE: [Field; 1] = [f("id", Ty::Int)];
const WINDOW: [Field; 2] = [f("class", Ty::Str), f("title", Ty::Str)];
const NOTIFICATION: [Field; 3] = [f("app", Ty::Str), f("summary", Ty::Str), f("body", Ty::Str)];
const MEDIA: [Field; 3] = [
    f("title", Ty::Str),
    f("artist", Ty::Str),
    f("playing", Ty::Bool),
];
const DEVICE: [Field; 2] = [f("name", Ty::Str), f("connected", Ty::Bool)];
const POWER: [Field; 2] = [f("charging", Ty::Bool), f("percent", Ty::Int)];
const BATTERY: [Field; 1] = [f("percent", Ty::Int)];
const WALLPAPER: [Field; 3] = [
    f("state", Ty::Str),
    f("reason", Ty::Str),
    f("path", Ty::Str),
];
const SESSION: [Field; 1] = [f("what", Ty::Str)];
const ROWS: [Field; 1] = [f("rows", Ty::Rows)];

impl Kind {
    /// Every kind: the typed ones, then one per read.
    pub fn all() -> impl Iterator<Item = Kind> {
        TYPED.into_iter().chain(QUERIES.map(Kind::Rows))
    }

    /// Its name, as `kestrel.on(name, …)` takes it and a subscriber's line says it.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Workspace => "workspace",
            Kind::Window => "window",
            Kind::Notification => "notification",
            Kind::Media => "media",
            Kind::Device => "device",
            Kind::Power => "power",
            Kind::Battery => "battery",
            Kind::Wallpaper => "wallpaper",
            Kind::Session => "session",
            Kind::Rows(q) => q.rows_event(),
        }
    }

    pub fn named(name: &str) -> Option<Kind> {
        Kind::all().find(|k| k.name() == name)
    }

    /// The read it belongs to: what a subscriber names to hear it.
    pub fn topic(self) -> Query {
        match self {
            Kind::Workspace => Query::Workspaces,
            Kind::Window => Query::Windows,
            Kind::Notification => Query::Notifications,
            Kind::Media => Query::Media,
            Kind::Device => Query::Devices,
            Kind::Power | Kind::Battery => Query::Power,
            Kind::Wallpaper => Query::Wallpaper,
            // The machine's own state, as the health read is (not private: a subscriber hears
            // the lock come).
            Kind::Session => Query::Health,
            Kind::Rows(q) => q,
        }
    }

    /// Its payload's fields, in order.
    pub fn fields(self) -> &'static [Field] {
        match self {
            Kind::Workspace => &WORKSPACE,
            Kind::Window => &WINDOW,
            Kind::Notification => &NOTIFICATION,
            Kind::Media => &MEDIA,
            Kind::Device => &DEVICE,
            Kind::Power => &POWER,
            Kind::Battery => &BATTERY,
            Kind::Wallpaper => &WALLPAPER,
            Kind::Session => &SESSION,
            Kind::Rows(_) => &ROWS,
        }
    }

    /// The API level it came in.
    pub fn since(self) -> u32 {
        match self {
            // A read's rows came with the read.
            Kind::Rows(q) => q.since(),
            // Omarchy's hook moments (OMARCHY-2026-12-18 §5 #5).
            Kind::Session => 4,
            _ => 1,
        }
    }

    pub fn doc(self) -> &'static str {
        match self {
            Kind::Workspace => "the focused screen shows another workspace",
            Kind::Window => "another window has focus, or the focused one another title",
            Kind::Notification => "a notification came",
            Kind::Media => "the island's player plays another track, or starts or stops",
            Kind::Device => "a Bluetooth device connected or left",
            Kind::Power => "the charger went in or out",
            Kind::Battery => "the battery's charge moved a whole percent",
            Kind::Wallpaper => {
                "the live wallpaper's state changed: playing, paused, failed or still"
            }
            Kind::Session => {
                "the session: lock, unlock, sleep (the machine may be asleep before a handler \
                 runs), wake, lid-closed or lid-opened"
            }
            Kind::Rows(_) => "the read's rows changed: all of them, again",
        }
    }

    /// Its bit in the listeners' masks.
    fn bit(self) -> u64 {
        match self {
            Kind::Rows(q) => 1 << (32 + q as u32),
            k => 1 << TYPED.iter().position(|t| *t == k).unwrap_or(0),
        }
    }

    /// The bits of every kind of `topic`.
    fn of_topic(topic: Query) -> u64 {
        Kind::all()
            .filter(|k| k.topic() == topic)
            .fold(0, |m, k| m | k.bit())
    }

    /// Lines of this kind that may stand for one another: a burst (a terminal's title as it
    /// works, rows changing many times a second) reaches a subscriber at most once per
    /// [`COALESCE`] with the newest.
    fn coalesced(self) -> bool {
        matches!(self, Kind::Window | Kind::Rows(_))
    }
}

impl Event {
    pub fn kind(&self) -> Kind {
        match self {
            Event::Workspace { .. } => Kind::Workspace,
            Event::Window { .. } => Kind::Window,
            Event::Notification { .. } => Kind::Notification,
            Event::Media { .. } => Kind::Media,
            Event::Device { .. } => Kind::Device,
            Event::Power { .. } => Kind::Power,
            Event::Battery { .. } => Kind::Battery,
            Event::Wallpaper { .. } => Kind::Wallpaper,
            Event::Session { .. } => Kind::Session,
            Event::Rows(q, _) => Kind::Rows(*q),
        }
    }

    /// Its payload, in the order of its kind's fields.
    pub fn payload(&self) -> Row {
        let s = |v: &str| Value::String(v.to_string());
        let values: Vec<Value> = match self {
            Event::Workspace { id } => vec![json!(id)],
            Event::Window { class, title } => vec![s(class), s(title)],
            Event::Notification { app, summary, body } => vec![s(app), s(summary), s(body)],
            Event::Media {
                title,
                artist,
                playing,
            } => vec![s(title), s(artist), json!(playing)],
            Event::Device { name, connected } => vec![s(name), json!(connected)],
            Event::Power { charging, percent } => vec![json!(charging), json!(percent)],
            Event::Battery { percent } => vec![json!(percent)],
            Event::Wallpaper {
                state,
                reason,
                path,
            } => vec![s(state), s(reason), s(path)],
            Event::Session { what } => vec![s(what)],
            Event::Rows(_, rows) => vec![rows_value(rows)],
        };
        let fields = self.kind().fields();
        debug_assert_eq!(fields.len(), values.len());
        fields.iter().map(|f| f.name).zip(values).collect()
    }
}

/// How many lines wait for a subscriber before it is let go.
pub const QUEUE: usize = 256;
/// The least time between two lines of one coalesced kind to a subscriber.
pub const COALESCE: std::time::Duration = std::time::Duration::from_millis(100);

/// What a subscriber is sent.
#[derive(Clone, Debug)]
pub enum Out {
    /// A topic's rows, whole: the first line, and again after a pause.
    Snapshot(Query, Arc<Vec<Row>>),
    Event(Arc<Event>),
    /// A private topic held while the session is locked or the screen shared: why.
    Paused(Query, &'static str),
}

impl Out {
    /// Lines with the same key stand for one another (the newest is the truth).
    pub fn key(&self) -> Option<&'static str> {
        match self {
            Out::Snapshot(q, _) => Some(q.name()),
            Out::Event(e) if e.kind().coalesced() => Some(e.kind().name()),
            Out::Event(_) | Out::Paused(..) => None,
        }
    }

    pub fn topic(&self) -> Query {
        match self {
            Out::Snapshot(q, _) | Out::Paused(q, _) => *q,
            Out::Event(e) => e.kind().topic(),
        }
    }

    /// The line, as JSON (`--json`) or tab-separated, with its newline. JSON: an object with
    /// `event` (its kind's name), `topic`, `snapshot` (true for a topic's whole rows sent first
    /// or after a pause) and the payload's fields. Tab-separated: the kind's name, then the
    /// payload's values in order; rows as `<name> <count>`, then the rows as `kestrel q` prints
    /// them.
    pub fn line(&self, as_json: bool) -> String {
        let mut out = match (self, as_json) {
            (Out::Snapshot(q, rows), true) => json!({
                "event": q.rows_event(), "topic": q.name(), "snapshot": true,
                "rows": rows_value(rows)
            })
            .to_string(),
            (Out::Event(e), true) => {
                let mut v = row_value(&e.payload());
                v["event"] = json!(e.kind().name());
                v["topic"] = json!(e.kind().topic().name());
                v["snapshot"] = json!(false);
                v.to_string()
            }
            (Out::Paused(q, why), true) => {
                json!({ "event": "paused", "topic": q.name(), "why": why }).to_string()
            }
            (Out::Snapshot(q, rows), false) => rows_lines(q.rows_event(), rows),
            (Out::Event(e), false) => match &**e {
                Event::Rows(q, rows) => rows_lines(q.rows_event(), rows),
                e => std::iter::once(e.kind().name().to_string())
                    .chain(e.payload().iter().map(|(_, v)| cell(v)))
                    .collect::<Vec<_>>()
                    .join("\t"),
            },
            (Out::Paused(q, why), false) => format!("paused\t{}\t{why}", q.name()),
        };
        out.push('\n');
        out
    }
}

/// The last line a subscriber is sent before it is let go for not reading.
pub fn overflow_line(as_json: bool) -> &'static str {
    if as_json {
        "{\"event\":\"overflow\"}\n"
    } else {
        "overflow\n"
    }
}

fn rows_lines(topic: &str, rows: &[Row]) -> String {
    let body = rows_text(rows, false);
    if body.is_empty() {
        format!("{topic}\t0")
    } else {
        format!("{topic}\t{}\n{body}", rows.len())
    }
}

/// One subscriber: its topics, its queue, and how it is told it fell behind.
#[derive(Clone, Debug)]
pub struct Subscriber {
    pub topics: Vec<Query>,
    /// An agent's (`subscribe --agent`): every topic paused while agents are refused.
    pub agent: bool,
    pub tx: tokio::sync::mpsc::Sender<Out>,
    pub overflow: Arc<tokio::sync::Notify>,
}

/// Who listens: Lua's handlers and the subscribers, by kind, read without a lock.
pub struct Hub {
    lua: AtomicU64,
    subs: AtomicU64,
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    subs: Vec<Subscriber>,
    /// Why each private topic is held from subscribers, by read.
    paused: [Option<&'static str>; QUERIES.len()],
    /// Why every topic is held from agents' subscribers (locked, shared), while it is.
    refused: Option<&'static str>,
    /// The rows each read last went out with, while someone listens to them.
    last: [Option<Arc<Vec<Row>>>; QUERIES.len()],
    /// What each read's source was when its rows last went out (`Hub::same_source`).
    keys: [Option<Option<u64>>; QUERIES.len()],
}

static HUB: std::sync::LazyLock<Hub> = std::sync::LazyLock::new(Hub::new);

/// Where an event Lua listens to goes (`lua::event`), handed over by the shell as it starts:
/// the API sits below Lua (docs/BUILD-SPLIT-2026-12-15.md).
static LUA: std::sync::OnceLock<fn(&'static str, Row)> = std::sync::OnceLock::new();

/// Sets where Lua's events go (`LUA`), once.
pub fn set_lua(to_lua: fn(&'static str, Row)) {
    let _ = LUA.set(to_lua);
}

/// The shell's listeners.
pub fn hub() -> &'static Hub {
    &HUB
}

/// Sends what `make` builds to everyone listening to `kind`; with nobody listening it is not
/// built.
pub fn emit(kind: Kind, make: impl FnOnce() -> Event) {
    hub().emit(kind, make);
}

impl Hub {
    pub fn new() -> Hub {
        Hub {
            lua: AtomicU64::new(0),
            subs: AtomicU64::new(0),
            inner: Mutex::new(Inner::default()),
        }
    }

    fn inner(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn mask(&self) -> u64 {
        self.lua.load(Relaxed) | self.subs.load(Relaxed)
    }

    /// Anyone listens to anything.
    pub fn anyone(&self) -> bool {
        self.mask() != 0
    }

    #[cfg(any(test, feature = "testing"))]
    pub fn wants(&self, kind: Kind) -> bool {
        self.mask() & kind.bit() != 0
    }

    pub fn emit(&self, kind: Kind, make: impl FnOnce() -> Event) {
        let bit = kind.bit();
        let lua = self.lua.load(Relaxed) & bit != 0;
        let subs = self.subs.load(Relaxed) & bit != 0;
        if !lua && !subs {
            return;
        }
        let e = make();
        debug_assert_eq!(e.kind(), kind);
        if lua && let Some(to_lua) = LUA.get() {
            to_lua(kind.name(), e.payload());
        }
        if subs {
            self.inner().send(&self.subs, Out::Event(Arc::new(e)));
        }
    }

    /// Lua has a handler for `kind`.
    pub fn lua_listens(&self, kind: Kind) {
        self.lua.fetch_or(kind.bit(), Relaxed);
    }

    /// Lua's script (re)loads: none of its handlers yet.
    pub fn lua_reset(&self) {
        self.lua.store(0, Relaxed);
    }

    /// A new subscriber: each topic's rows first (`snapshot`: the rows, or why a private one is
    /// held), then it hears every change. On the UI thread, as every event is sent, so nothing
    /// happens between its snapshot and its first change.
    pub fn subscribe(
        &self,
        sub: Subscriber,
        snapshot: impl Fn(Query) -> Result<Vec<Row>, &'static str>,
    ) {
        let mut inner = self.inner();
        for &q in &sub.topics {
            let out = match inner
                .refused
                .filter(|_| sub.agent)
                .map_or_else(|| snapshot(q), Err)
            {
                Ok(rows) => {
                    let rows = Arc::new(rows);
                    let last = &mut inner.last[q as usize];
                    if last.is_none() {
                        *last = Some(rows.clone());
                    }
                    Out::Snapshot(q, rows)
                }
                Err(why) if sub.agent && inner.refused.is_some() => Out::Paused(q, why),
                Err(why) => {
                    inner.paused[q as usize] = Some(why);
                    Out::Paused(q, why)
                }
            };
            // A new queue holds every topic's first line.
            let _ = sub.tx.try_send(out);
        }
        inner.subs.push(sub);
        inner.count(&self.subs);
    }

    /// The reads whose rows someone listens to.
    pub fn rows_wanted(&self) -> impl Iterator<Item = Query> + use<> {
        let mask = self.mask();
        QUERIES
            .into_iter()
            .filter(move |q| mask & Kind::Rows(*q).bit() != 0)
    }

    /// `q`'s rows now: sent as an event if they changed since they last went out.
    pub fn rows(&self, q: Query, rows: Vec<Row>) {
        let rows = {
            let mut inner = self.inner();
            let last = &mut inner.last[q as usize];
            if last.as_deref() == Some(&rows) {
                return;
            }
            let rows = Arc::new(rows);
            *last = Some(rows.clone());
            rows
        };
        self.emit(Kind::Rows(q), || Event::Rows(q, rows));
    }

    /// The private topics someone subscribes to.
    pub fn private_subscribed(&self) -> impl Iterator<Item = Query> + use<> {
        let subs = self.subs.load(Relaxed);
        QUERIES
            .into_iter()
            .filter(move |q| q.private() && subs & Kind::Rows(*q).bit() != 0)
    }

    /// Private topic `q` is held from subscribers (`why`), or no longer: true when it was and is
    /// no longer, and its rows should go out whole again (`resume`).
    pub fn hold(&self, q: Query, why: Option<&'static str>) -> bool {
        let mut inner = self.inner();
        let was = inner.paused[q as usize];
        inner.paused[q as usize] = why;
        match (was, why) {
            (None, Some(why)) => {
                inner.send_to(&self.subs, q, Out::Paused(q, why));
                false
            }
            (Some(_), None) => true,
            _ => false,
        }
    }

    /// Every topic is held from agents' subscribers (`why`: locked, shared), or no longer: true
    /// when it was and is no longer, and their topics' rows should go out to them whole again
    /// (`resume_agents`, for `agent_topics`).
    pub fn hold_agents(&self, why: Option<&'static str>) -> bool {
        let mut inner = self.inner();
        let was = inner.refused;
        inner.refused = why;
        match (was, why) {
            (None, Some(why)) => {
                for q in QUERIES {
                    inner.send_where(&self.subs, q, Out::Paused(q, why), |s| s.agent);
                }
                false
            }
            (Some(_), None) => true,
            _ => false,
        }
    }

    /// The topics agents' subscribers listen to.
    pub fn agent_topics(&self) -> Vec<Query> {
        let inner = self.inner();
        QUERIES
            .into_iter()
            .filter(|q| inner.subs.iter().any(|s| s.agent && s.topics.contains(q)))
            .collect()
    }

    /// `q`'s rows, whole, to agents' subscribers (after their pause).
    pub fn resume_agents(&self, q: Query, rows: Vec<Row>) {
        let mut inner = self.inner();
        inner.send_where(&self.subs, q, Out::Snapshot(q, Arc::new(rows)), |s| s.agent);
    }

    /// `q`'s rows, whole, to its subscribers (after a pause).
    pub fn resume(&self, q: Query, rows: Vec<Row>) {
        let mut inner = self.inner();
        let rows = Arc::new(rows);
        inner.last[q as usize] = Some(rows.clone());
        inner.send_to(&self.subs, q, Out::Snapshot(q, rows));
    }

    /// Subscribers that have gone are let go, and what nobody listens to any more forgotten.
    pub fn sweep(&self) {
        if self.subs.load(Relaxed) == 0 && self.lua.load(Relaxed) == 0 {
            return;
        }
        let mut inner = self.inner();
        let before = inner.subs.len();
        inner.subs.retain(|s| !s.tx.is_closed());
        if inner.subs.len() != before {
            inner.count(&self.subs);
        }
        let mask = self.mask();
        for q in QUERIES {
            if mask & Kind::Rows(q).bit() == 0 {
                inner.last[q as usize] = None;
                inner.keys[q as usize] = None;
            }
        }
    }

    /// Whether `q`'s source still has the `key` it had when its rows last went out (a read
    /// that is costly to make, the clipboard's newest entry, is made again only when not).
    pub fn same_source(&self, q: Query, key: Option<u64>) -> bool {
        let mut inner = self.inner();
        let i = q as usize;
        let same = inner.last[i].is_some() && inner.keys[i] == Some(key);
        inner.keys[i] = Some(key);
        same
    }

    /// How many subscribers there are.
    #[cfg(any(test, feature = "testing"))]
    pub fn subscribers(&self) -> usize {
        self.inner().subs.len()
    }
}

impl Default for Hub {
    fn default() -> Self {
        Hub::new()
    }
}

impl Inner {
    /// The subscribers' mask again, from their topics.
    fn count(&self, mask: &AtomicU64) {
        let m = self
            .subs
            .iter()
            .flat_map(|s| s.topics.iter())
            .fold(0, |m, q| m | Kind::of_topic(*q));
        mask.store(m, Relaxed);
    }

    fn send(&mut self, mask: &AtomicU64, out: Out) {
        self.send_to(mask, out.topic(), out);
    }

    /// `out` to every subscriber of `topic`, unless the topic is held (a `paused` line goes
    /// out as the hold starts). One whose queue is full is told and let go.
    fn send_to(&mut self, mask: &AtomicU64, topic: Query, out: Out) {
        self.send_where(mask, topic, out, |_| true);
    }

    /// `send_to`, to the subscribers `who` picks; an agent's gets nothing but a pause while
    /// agents are refused.
    fn send_where(
        &mut self,
        mask: &AtomicU64,
        topic: Query,
        out: Out,
        who: impl Fn(&Subscriber) -> bool,
    ) {
        let pause = matches!(out, Out::Paused(..));
        if self.paused[topic as usize].is_some() && !pause {
            return;
        }
        let refused = self.refused.is_some() && !pause;
        let before = self.subs.len();
        self.subs.retain(|s| {
            if !s.topics.contains(&topic) || !who(s) || (refused && s.agent) {
                return true;
            }
            match s.tx.try_send(out.clone()) {
                Ok(()) => true,
                Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => {
                    s.overflow.notify_one();
                    false
                }
                Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => false,
            }
        });
        if self.subs.len() != before {
            self.count(mask);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sub(hub: &Hub, topics: &[Query], queue: usize) -> tokio::sync::mpsc::Receiver<Out> {
        let (tx, rx) = tokio::sync::mpsc::channel(queue);
        hub.subscribe(
            Subscriber {
                topics: topics.to_vec(),
                agent: false,
                tx,
                overflow: Arc::new(tokio::sync::Notify::new()),
            },
            |q| {
                if q.private() {
                    Err("the session is locked")
                } else {
                    Ok(Vec::new())
                }
            },
        );
        rx
    }

    fn window(title: &str) -> Event {
        Event::Window {
            class: "kitty".into(),
            title: title.into(),
        }
    }

    /// While agents are refused, an agent's subscriber hears a pause on every topic and nothing
    /// else, then the rows whole once it ends; a script's subscriber hears its public topics.
    #[test]
    fn an_agents_subscriber_hears_only_the_pause_while_refused() {
        let hub = Hub::new();
        let mut script = sub(&hub, &[Query::Windows], 16);
        let (tx, mut agent) = tokio::sync::mpsc::channel(16);
        hub.subscribe(
            Subscriber {
                topics: vec![Query::Windows],
                agent: true,
                tx,
                overflow: Arc::new(tokio::sync::Notify::new()),
            },
            |_| Ok(Vec::new()),
        );
        let first = |rx: &mut tokio::sync::mpsc::Receiver<Out>| rx.try_recv().ok();
        assert!(matches!(first(&mut agent), Some(Out::Snapshot(..))));
        assert!(matches!(first(&mut script), Some(Out::Snapshot(..))));
        assert!(!hub.hold_agents(Some("the screen is shared")));
        hub.emit(Kind::Window, || window("secret"));
        assert!(matches!(first(&mut agent), Some(Out::Paused(..))));
        assert!(first(&mut agent).is_none(), "nothing but the pause");
        assert!(matches!(first(&mut script), Some(Out::Event(_))));
        assert!(hub.hold_agents(None));
        assert_eq!(hub.agent_topics(), [Query::Windows]);
        hub.resume_agents(Query::Windows, Vec::new());
        assert!(matches!(first(&mut agent), Some(Out::Snapshot(..))));
        assert!(first(&mut script).is_none());
    }

    #[test]
    fn nothing_is_built_while_nobody_listens() {
        let hub = Hub::new();
        let mut built = false;
        hub.emit(Kind::Window, || {
            built = true;
            window("a")
        });
        assert!(!built);
        assert!(!hub.anyone());
        hub.lua_listens(Kind::Battery);
        assert!(hub.wants(Kind::Battery));
        assert!(!hub.wants(Kind::Window));
        hub.lua_reset();
        assert!(!hub.anyone());
    }

    #[test]
    fn a_subscriber_gets_its_snapshot_then_its_topics_changes() {
        let hub = Hub::new();
        let mut rx = sub(&hub, &[Query::Windows], QUEUE);
        assert!(matches!(
            rx.try_recv(),
            Ok(Out::Snapshot(Query::Windows, _))
        ));
        assert!(hub.wants(Kind::Window));
        assert!(hub.wants(Kind::Rows(Query::Windows)));
        assert!(!hub.wants(Kind::Battery));
        hub.emit(Kind::Window, || window("a"));
        hub.emit(Kind::Battery, || Event::Battery { percent: 5 });
        let Ok(Out::Event(e)) = rx.try_recv() else {
            panic!("no window event")
        };
        assert_eq!(*e, window("a"));
        assert!(rx.try_recv().is_err(), "battery is not its topic");
        // Rows go out only when they changed.
        let rows = vec![vec![("address", json!("0xa"))]];
        hub.rows(Query::Windows, rows.clone());
        hub.rows(Query::Windows, rows);
        assert!(matches!(rx.try_recv(), Ok(Out::Event(_))));
        assert!(rx.try_recv().is_err());
        // Gone: let go at the next sweep, and nothing is built for it any more.
        drop(rx);
        hub.sweep();
        assert_eq!(hub.subscribers(), 0);
        assert!(!hub.anyone());
    }

    #[test]
    fn one_that_stops_reading_is_told_and_let_go() {
        let hub = Hub::new();
        let (tx, mut rx) = tokio::sync::mpsc::channel(2);
        let overflow = Arc::new(tokio::sync::Notify::new());
        hub.subscribe(
            Subscriber {
                topics: vec![Query::Power],
                agent: false,
                tx,
                overflow: overflow.clone(),
            },
            |_| Ok(Vec::new()),
        );
        for p in 0..3 {
            hub.emit(Kind::Battery, || Event::Battery { percent: p });
        }
        assert_eq!(hub.subscribers(), 0);
        assert!(!hub.anyone());
        // Its writer hears of it (a permit is kept for it).
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        rt.block_on(async {
            tokio::time::timeout(std::time::Duration::from_secs(1), overflow.notified())
                .await
                .expect("told");
        });
        assert!(matches!(rx.try_recv(), Ok(Out::Snapshot(..))));
    }

    #[test]
    fn private_topics_pause_while_held_and_come_back_whole() {
        let hub = Hub::new();
        let mut rx = sub(&hub, &[Query::Notifications], QUEUE);
        assert!(matches!(
            rx.try_recv(),
            Ok(Out::Paused(Query::Notifications, _))
        ));
        assert_eq!(
            hub.private_subscribed().collect::<Vec<_>>(),
            [Query::Notifications]
        );
        let note = || Event::Notification {
            app: "Mail".into(),
            summary: "Hi".into(),
            body: String::new(),
        };
        hub.emit(Kind::Notification, note);
        assert!(rx.try_recv().is_err(), "held");
        assert!(hub.hold(Query::Notifications, None));
        hub.resume(Query::Notifications, Vec::new());
        assert!(matches!(rx.try_recv(), Ok(Out::Snapshot(..))));
        hub.emit(Kind::Notification, note);
        assert!(matches!(rx.try_recv(), Ok(Out::Event(_))));
        assert!(!hub.hold(Query::Notifications, Some("the screen is shared")));
        assert!(matches!(
            rx.try_recv(),
            Ok(Out::Paused(_, "the screen is shared"))
        ));
    }

    #[test]
    fn lines_are_json_or_tab_separated() {
        let e = Out::Event(Arc::new(window("a\tb")));
        let v: Value = serde_json::from_str(&e.line(true)).unwrap();
        assert_eq!(v["event"], "window");
        assert_eq!(v["topic"], "windows");
        assert_eq!(v["snapshot"], false);
        assert_eq!(v["title"], "a\tb");
        assert_eq!(e.line(false), "window\tkitty\ta b\n");
        let rows = Arc::new(vec![vec![("id", json!(1)), ("monitor", json!("DP-1"))]]);
        let s = Out::Snapshot(Query::Workspaces, rows);
        let v: Value = serde_json::from_str(&s.line(true)).unwrap();
        assert_eq!(v["event"], "workspaces-rows");
        assert_eq!(v["snapshot"], true);
        assert_eq!(v["rows"][0]["monitor"], "DP-1");
        assert_eq!(s.line(false), "workspaces-rows\t1\n1\tDP-1\n");
        assert_eq!(
            Out::Paused(Query::Clipboard, "the session is locked").line(false),
            "paused\tclipboard\tthe session is locked\n"
        );
    }

    #[test]
    fn every_event_has_its_kinds_fields_in_order_and_of_their_types() {
        let s = String::new;
        let events = [
            Event::Workspace { id: 1 },
            window("t"),
            Event::Notification {
                app: s(),
                summary: s(),
                body: s(),
            },
            Event::Media {
                title: s(),
                artist: s(),
                playing: true,
            },
            Event::Device {
                name: s(),
                connected: true,
            },
            Event::Power {
                charging: true,
                percent: 50,
            },
            Event::Battery { percent: 50 },
            Event::Wallpaper {
                state: "still",
                reason: s(),
                path: s(),
            },
            Event::Session { what: "lock" },
            Event::Rows(Query::Windows, Arc::new(Vec::new())),
        ];
        for k in TYPED {
            assert!(events.iter().any(|e| e.kind() == k), "{k:?} has a sample");
        }
        for e in &events {
            let k = e.kind();
            let p = e.payload();
            assert_eq!(p.len(), k.fields().len(), "{}", k.name());
            for ((name, v), f) in p.iter().zip(k.fields()) {
                assert_eq!(*name, f.name);
                assert!(f.ty.holds(v), "{}.{name}", k.name());
            }
        }
        // Names are unique and each is found again.
        let names: Vec<&str> = Kind::all().map(Kind::name).collect();
        for n in &names {
            assert_eq!(names.iter().filter(|m| *m == n).count(), 1, "{n}");
            assert_eq!(Kind::named(n).map(Kind::name), Some(*n));
        }
    }
}
