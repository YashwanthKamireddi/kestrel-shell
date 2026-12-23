//! Apps keeping the session from idling, sleeping or ending, as the desktop portal's Inhibit
//! backend (`org.freedesktop.impl.portal.Inhibit`, served by crate::portal): GTK 4 and other
//! portal apps ask xdg-desktop-portal, which forwards the request here with the app's id and
//! reason.
//!
//! Each kind goes where the session's own decisions are made, so nothing is a second list:
//! - **Idle** (8): an inhibitor on `org.freedesktop.ScreenSaver`, held by the idle manager
//!   (`kestrel idle`), under the app's id and reason, so `kestrel idle status` names the app.
//!   When it restarts every idle inhibitor held here is taken again from the new one; while it
//!   is not running, it is taken as soon as it comes (nothing idles meanwhile anyway).
//! - **Suspend** (4) and **Logout** (1): a logind block lock on "sleep" and "shutdown", taken
//!   under the app's id and reason (`systemd-inhibit --list` shows them), held as its descriptor.
//! - **User switch** (2): accepted with nothing to hold: logind has no such lock, and kestrel
//!   offers no user switching.
//!
//! Each request's own object (`org.freedesktop.impl.portal.Request`) is served at the handle the
//! portal gave; its `Close` lets everything go. When the caller leaves the bus (the portal
//! frontend quit or crashed), everything it held goes too. xdg-desktop-portal-gtk's design
//! (`src/inhibit.c`, its ScreenSaver fallback), including a `Close` that comes while the
//! inhibitors are still being taken.
//!
//! Monitors (`CreateMonitor`): each is a session object (`org.freedesktop.impl.portal.Session`)
//! at the handle given, told the state on creation and on every change (`StateChanged`):
//! `screensaver-active` is logind's `LockedHint` for this session (set from the compositor's
//! lock state by `kestrel idle`); `session-state` is always 1 (running): kestrel has no
//! "query end" step before a logout, so `QueryEndResponse` has nothing to wait for. The
//! session's `LockedHint` is followed only while a monitor exists.

use crate::{logind, screensaver};
use futures::StreamExt;
use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::sync::{LazyLock, Mutex, MutexGuard};
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, interface};

/// What an app may inhibit (the `flags` of `Inhibit`).
pub const LOGOUT: u32 = 1;
pub const USER_SWITCH: u32 = 2;
pub const SUSPEND: u32 = 4;
pub const IDLE: u32 = 8;

/// `session-state`: running (2 would be "query end", 3 "ending").
const RUNNING: u32 = 1;

/// What one request holds.
struct Held {
    /// The bus name that asked (the portal frontend).
    owner: String,
    app: String,
    reason: String,
    /// Idle was asked for: held through the idle manager whenever there is one.
    idle: bool,
    /// The idle manager's cookie, while it holds one for this request.
    cookie: Option<u32>,
    /// logind's block lock (sleep, shutdown), while held.
    locks: Option<OwnedFd>,
}

/// Each request's handle → what it holds.
static HELD: LazyLock<Mutex<HashMap<String, Held>>> = LazyLock::new(Default::default);
/// Each monitor's session handle → the bus name that made it.
static MONITORS: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);
/// The task following logind's `LockedHint`, while monitors exist.
static WATCHER: Mutex<Option<tokio::task::JoinHandle<()>>> = Mutex::new(None);
/// One change of idle inhibitors at a time: a request's first take, and the takes again when
/// the idle manager changes, so a cookie is never taken twice for one request or kept from an
/// idle manager that left.
static IDLE_TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
/// The callers whose leaving the bus is watched, and each one's watching task.
static OWNERS: LazyLock<Mutex<HashMap<String, tokio::task::JoinHandle<()>>>> =
    LazyLock::new(Default::default);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What logind blocks for `flags`, as its `Inhibit` takes it ("sleep:shutdown"); None: nothing.
fn logind_what(flags: u32) -> Option<String> {
    let mut what = Vec::new();
    if flags & SUSPEND != 0 {
        what.push("sleep");
    }
    if flags & LOGOUT != 0 {
        what.push("shutdown");
    }
    (!what.is_empty()).then(|| what.join(":"))
}

/// The name an app is listed by: its id, or "unnamed app" (a program the portal could not
/// name).
fn app_name(app_id: &str) -> String {
    let id = app_id.trim();
    if id.is_empty() {
        "unnamed app".to_string()
    } else {
        id.to_string()
    }
}

/// The idle manager's inhibitor for `app`; None when there is no idle manager to ask.
async fn idle_inhibit(conn: &Connection, app: &str, reason: &str) -> Option<u32> {
    let r: zbus::Result<u32> = async {
        crate::dbus::proxy(
            conn,
            screensaver::NAME,
            screensaver::PATHS[0],
            screensaver::NAME,
        )
        .await?
        .call("Inhibit", &(app, reason))
        .await
    }
    .await;
    match r {
        Ok(c) => Some(c),
        Err(e) => {
            log::info!("inhibit: no idle manager holds idle off for {app} yet ({e})");
            None
        }
    }
}

/// Lets go of what a request held.
async fn release(conn: &Connection, cookie: Option<u32>, locks: Option<OwnedFd>) {
    drop(locks);
    if let Some(c) = cookie {
        let r: zbus::Result<()> = async {
            crate::dbus::proxy(
                conn,
                screensaver::NAME,
                screensaver::PATHS[0],
                screensaver::NAME,
            )
            .await?
            .call("UnInhibit", &(c,))
            .await
        }
        .await;
        if let Err(e) = r {
            log::info!("inhibit: UnInhibit {c}: {e}");
        }
    }
}

/// The state monitors are told: whether the session is locked, and that it runs.
async fn state_changed(conn: &Connection, session: &str, locked: bool) {
    let (Ok(e), Ok(path)) = (
        SignalEmitter::new(conn, crate::portal::PATH),
        ObjectPath::try_from(session),
    ) else {
        return;
    };
    let state: HashMap<&str, Value<'_>> = HashMap::from([
        ("screensaver-active", Value::from(locked)),
        ("session-state", Value::from(RUNNING)),
    ]);
    if let Err(err) = Inhibit::state_changed(&e, path, state).await {
        log::info!("inhibit: StateChanged: {err}");
    }
}

/// Whether this session is locked, read from logind now; or why logind could not say (never
/// taken as "not locked": a monitor is then told nothing rather than a made-up state).
async fn locked_now() -> Result<bool, String> {
    let r: zbus::Result<bool> = async {
        let sys = crate::dbus::system().await?;
        let session = logind::session_path(&sys).await?;
        logind::locked_hint(&sys, session.as_str()).await
    }
    .await;
    r.map_err(|e| format!("logind did not say whether the session is locked: {e}"))
}

/// Follows logind's `LockedHint` and tells every monitor each change, unless already following.
/// Its first reading (the state as it starts) goes to every monitor too.
fn follow_locked(conn: &Connection) {
    let mut w = lock(&WATCHER);
    if w.as_ref().is_some_and(|h| !h.is_finished()) {
        return;
    }
    let conn = conn.clone();
    *w = Some(tokio::spawn(async move {
        let session = async {
            let sys = crate::dbus::system().await?;
            let session = logind::session_path(&sys).await?;
            zbus::Result::Ok((sys, session))
        }
        .await;
        let (sys, session) = match session {
            Ok(s) => s,
            Err(e) => {
                log::error!(
                    "inhibit: logind's session can't be found, monitors are told no lock state: {e}"
                );
                return;
            }
        };
        let mut changes = std::pin::pin!(logind::locked_hint_changes(sys, session));
        while let Some(locked) = changes.next().await {
            // Unknown is not "unlocked": the monitors keep the last state they were told.
            let locked = match locked {
                Ok(l) => l,
                Err(why) => {
                    log::error!("inhibit: {why}");
                    continue;
                }
            };
            let sessions: Vec<String> = lock(&MONITORS).keys().cloned().collect();
            for s in sessions {
                state_changed(&conn, &s, locked).await;
            }
        }
    }));
}

/// No monitor left: logind's `LockedHint` is no longer followed.
fn stop_following_if_unwatched() {
    if lock(&MONITORS).is_empty()
        && let Some(h) = lock(&WATCHER).take()
    {
        h.abort();
    }
}

/// Watches `owner` leave the bus (unless already watched); then all it held goes.
fn watch_owner(conn: &Connection, owner: &str) {
    if owner.is_empty() {
        return;
    }
    let mut owners = lock(&OWNERS);
    if owners.contains_key(owner) {
        return;
    }
    let (conn, name) = (conn.clone(), owner.to_string());
    // The task takes OWNERS only once done, after this has put its handle there.
    let task = tokio::spawn(async move {
        let gone: zbus::Result<()> = async {
            let bus = zbus::fdo::DBusProxy::new(&conn).await?;
            let mut changes = bus
                .receive_name_owner_changed_with_args(&[(0, name.as_str())])
                .await?;
            // Listening first, then asked: a caller gone in between is not missed.
            if bus
                .name_has_owner(zbus::names::BusName::try_from(name.as_str())?)
                .await?
            {
                while let Some(c) = changes.next().await {
                    if c.args().is_ok_and(|a| a.new_owner().is_none()) {
                        break;
                    }
                }
            }
            Ok(())
        }
        .await;
        lock(&OWNERS).remove(&name);
        match gone {
            Ok(()) => drop_owner(&conn, &name).await,
            Err(e) => log::warn!("inhibit: watching {name}: {e}"),
        }
    });
    owners.insert(owner.to_string(), task);
}

/// `owner` left the bus: every request and monitor it had goes.
async fn drop_owner(conn: &Connection, owner: &str) {
    let requests: Vec<(String, Held)> = {
        let mut held = lock(&HELD);
        let keys: Vec<String> = held
            .iter()
            .filter(|(_, h)| h.owner == owner)
            .map(|(k, _)| k.clone())
            .collect();
        keys.into_iter()
            .filter_map(|k| held.remove(&k).map(|h| (k, h)))
            .collect()
    };
    let monitors: Vec<String> = {
        let mut m = lock(&MONITORS);
        let keys: Vec<String> = m
            .iter()
            .filter(|(_, o)| *o == owner)
            .map(|(k, _)| k.clone())
            .collect();
        for k in &keys {
            m.remove(k);
        }
        keys
    };
    stop_following_if_unwatched();
    if !requests.is_empty() {
        log::info!(
            "inhibit: {owner} left the bus; its {} inhibitor(s) dropped",
            requests.len()
        );
    }
    let server = conn.object_server();
    for (handle, h) in requests {
        release(conn, h.cookie, h.locks).await;
        let _ = server.remove::<Request, _>(handle.as_str()).await;
    }
    for s in monitors {
        let _ = server.remove::<Monitor, _>(s.as_str()).await;
    }
}

/// The idle manager holding org.freedesktop.ScreenSaver changed: the cookies of the one that
/// left (`left`) mean nothing to the next, and every idle inhibitor not held is taken from the
/// one that came (`came`).
async fn idle_manager_changed(conn: &Connection, left: bool, came: bool) {
    let _turn = IDLE_TURN.lock().await;
    if left {
        for h in lock(&HELD).values_mut() {
            h.cookie = None;
        }
    }
    if !came {
        return;
    }
    let wanted: Vec<(String, String, String)> = lock(&HELD)
        .iter()
        .filter(|(_, h)| h.idle && h.cookie.is_none())
        .map(|(k, h)| (k.clone(), h.app.clone(), h.reason.clone()))
        .collect();
    if wanted.is_empty() {
        return;
    }
    log::info!(
        "inhibit: a new idle manager; {} idle inhibitor(s) taken again",
        wanted.len()
    );
    for (handle, app, reason) in wanted {
        let cookie = idle_inhibit(conn, &app, &reason).await;
        let closed = {
            let mut held = lock(&HELD);
            match held.get_mut(&handle) {
                Some(h) => {
                    h.cookie = cookie;
                    None
                }
                None => cookie,
            }
        };
        // Closed while it was being taken again.
        release(conn, closed, None).await;
    }
}

/// Follows who holds org.freedesktop.ScreenSaver until the connection closes, taking every idle
/// inhibitor again from each new idle manager. A failure to listen is logged, and waits for
/// the connection to close.
pub(crate) async fn follow_idle_manager(conn: &Connection) {
    let r: zbus::Result<()> = async {
        let bus = zbus::fdo::DBusProxy::new(conn).await?;
        let mut changes = bus
            .receive_name_owner_changed_with_args(&[(0, screensaver::NAME)])
            .await?;
        while let Some(c) = changes.next().await {
            if let Ok(a) = c.args() {
                idle_manager_changed(conn, a.old_owner().is_some(), a.new_owner().is_some()).await;
            }
        }
        Ok(())
    }
    .await;
    if let Err(e) = r {
        log::warn!("inhibit: following the idle manager: {e}");
        conn.closed().await;
    }
}

/// The portal's connection is gone: so are its objects, and with them every request and
/// monitor. What was held is let go (the idle manager drops the cookies of the closed
/// connection by itself).
pub(crate) fn clear() {
    lock(&HELD).clear();
    lock(&MONITORS).clear();
    for (_, t) in lock(&OWNERS).drain() {
        t.abort();
    }
    if let Some(h) = lock(&WATCHER).take() {
        h.abort();
    }
}

/// A request's own object, at the handle the portal gave: `Close` ends the inhibition.
struct Request {
    handle: OwnedObjectPath,
}

#[interface(name = "org.freedesktop.impl.portal.Request")]
impl Request {
    async fn close(
        &self,
        #[zbus(connection)] conn: &Connection,
        #[zbus(object_server)] server: &zbus::ObjectServer,
    ) {
        // Gone from the list first: one still being taken sees that and lets go itself.
        let held = lock(&HELD).remove(self.handle.as_str());
        if let Some(h) = held {
            release(conn, h.cookie, h.locks).await;
        }
        let _ = server.remove::<Request, _>(&self.handle).await;
    }
}

/// A monitor's session object, at the handle the portal gave: `Close` ends the monitoring.
struct Monitor {
    handle: OwnedObjectPath,
}

#[interface(name = "org.freedesktop.impl.portal.Session")]
impl Monitor {
    async fn close(&self, #[zbus(object_server)] server: &zbus::ObjectServer) {
        lock(&MONITORS).remove(self.handle.as_str());
        stop_following_if_unwatched();
        let _ = server.remove::<Monitor, _>(&self.handle).await;
    }

    /// The session was closed by the backend: kestrel never does (part of the interface).
    #[zbus(signal)]
    async fn closed(e: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(property)]
    fn version(&self) -> u32 {
        1
    }
}

/// The Inhibit interface (served by crate::portal).
pub(crate) struct Inhibit;

#[interface(name = "org.freedesktop.impl.portal.Inhibit")]
impl Inhibit {
    // The arguments are the interface's (plus zbus's connection, server and header).
    #[allow(clippy::too_many_arguments)]
    async fn inhibit(
        &self,
        #[zbus(connection)] conn: &Connection,
        #[zbus(object_server)] server: &zbus::ObjectServer,
        #[zbus(header)] header: zbus::message::Header<'_>,
        handle: OwnedObjectPath,
        app_id: String,
        _window: String,
        flags: u32,
        options: HashMap<String, OwnedValue>,
    ) -> zbus::fdo::Result<()> {
        let owner = header.sender().map(|s| s.to_string()).unwrap_or_default();
        let app = app_name(&app_id);
        let reason = options
            .get("reason")
            .and_then(|v| String::try_from(v.try_clone().ok()?).ok())
            .unwrap_or_default();
        let key = handle.to_string();
        let served = server
            .at(
                &handle,
                Request {
                    handle: handle.clone(),
                },
            )
            .await?;
        if !served {
            return Err(zbus::fdo::Error::Failed(format!("{key} is already in use")));
        }
        let idle = flags & IDLE != 0;
        lock(&HELD).insert(
            key.clone(),
            Held {
                owner: owner.clone(),
                app: app.clone(),
                reason: reason.clone(),
                idle,
                cookie: None,
                locks: None,
            },
        );
        watch_owner(conn, &owner);
        log::info!("inhibit: {app} ({flags:#x}): {reason}");

        let what = logind_what(flags);
        let mut refused = None;
        let locks = match &what {
            Some(what) => {
                let why = if reason.is_empty() {
                    "no reason given"
                } else {
                    reason.as_str()
                };
                let r: zbus::Result<OwnedFd> = async {
                    let sys = crate::dbus::system().await?;
                    logind::block(&sys, what, &app, why).await
                }
                .await;
                match r {
                    Ok(fd) => Some(fd),
                    Err(e) => {
                        log::warn!("inhibit: logind {what} for {app}: {e}");
                        refused = Some(e);
                        None
                    }
                }
            }
            None => None,
        };

        // The idle inhibitor last, in turn with the idle manager's changes. A Close may have
        // come while these were being taken: then they go at once.
        let closed = {
            let _turn = IDLE_TURN.lock().await;
            let cookie = if idle {
                idle_inhibit(conn, &app, &reason).await
            } else {
                None
            };
            let mut held = lock(&HELD);
            match held.get_mut(&key) {
                Some(h) => {
                    h.cookie = cookie;
                    h.locks = locks;
                    None
                }
                None => Some((cookie, locks)),
            }
        };
        if let Some((cookie, locks)) = closed {
            release(conn, cookie, locks).await;
            return Ok(());
        }
        // Only a block lock was asked for and logind refused it: nothing is held, and the
        // request says so (an idle inhibitor is kept even without an idle manager: it is
        // taken as soon as one comes).
        if let Some(e) = refused
            && !idle
        {
            lock(&HELD).remove(&key);
            let _ = server.remove::<Request, _>(&handle).await;
            return Err(zbus::fdo::Error::Failed(format!("logind: {e}")));
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn create_monitor(
        &self,
        #[zbus(connection)] conn: &Connection,
        #[zbus(object_server)] server: &zbus::ObjectServer,
        #[zbus(header)] header: zbus::message::Header<'_>,
        _handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        _app_id: String,
        _window: String,
    ) -> u32 {
        let owner = header.sender().map(|s| s.to_string()).unwrap_or_default();
        let served = server
            .at(
                &session_handle,
                Monitor {
                    handle: session_handle.clone(),
                },
            )
            .await;
        if !matches!(served, Ok(true)) {
            return 2;
        }
        let key = session_handle.to_string();
        lock(&MONITORS).insert(key.clone(), owner.clone());
        watch_owner(conn, &owner);
        let following = lock(&WATCHER).as_ref().is_some_and(|h| !h.is_finished());
        if following {
            // Its state, read fresh from logind. The frontend drops a StateChanged for a
            // session it has not registered yet, which it does on this call's reply: the read
            // is a system bus round trip, so the signal leaves after the reply.
            let conn = conn.clone();
            tokio::spawn(async move {
                match locked_now().await {
                    Ok(locked) if lock(&MONITORS).contains_key(&key) => {
                        state_changed(&conn, &key, locked).await;
                    }
                    Ok(_) => {}
                    Err(why) => log::error!("inhibit: a new monitor is told no lock state: {why}"),
                }
            });
        } else {
            // Its first reading (after a session lookup, two round trips) goes to this one.
            follow_locked(conn);
        }
        0
    }

    /// The caller saw a "query end" state. kestrel never sends one (no query-end step before
    /// a logout), so nothing waits on the answer.
    fn query_end_response(&self, _session_handle: OwnedObjectPath) {}

    #[zbus(signal)]
    async fn state_changed(
        e: &SignalEmitter<'_>,
        session_handle: ObjectPath<'_>,
        state: HashMap<&str, Value<'_>>,
    ) -> zbus::Result<()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suspend_and_logout_become_logind_locks() {
        assert_eq!(logind_what(SUSPEND).as_deref(), Some("sleep"));
        assert_eq!(logind_what(LOGOUT).as_deref(), Some("shutdown"));
        assert_eq!(
            logind_what(LOGOUT | SUSPEND | IDLE).as_deref(),
            Some("sleep:shutdown")
        );
        // Idle goes to the idle manager; user switching has no lock.
        assert_eq!(logind_what(IDLE | USER_SWITCH), None);
    }

    #[test]
    fn an_app_without_an_id_still_has_a_name() {
        assert_eq!(app_name("org.gnome.Totem"), "org.gnome.Totem");
        assert_eq!(app_name(""), "unnamed app");
        assert_eq!(app_name("  "), "unnamed app");
    }
}
