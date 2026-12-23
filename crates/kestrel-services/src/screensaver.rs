//! `org.freedesktop.ScreenSaver` on the session bus, served by `kestrel idle`: apps that must
//! keep the screen on (a browser playing a video, a presentation) call `Inhibit` and get a
//! cookie, and `UnInhibit` with it when done. Portal apps land here too: kestrel's Inhibit
//! backend (crate::inhibit) asks this name, as xdg-desktop-portal-gtk's does with no
//! gnome-session (its `src/inhibit.c`).
//!
//! As KDE (PowerDevil's `PolicyAgent`), hypridle (`handleDbusScreensaver`) and DMS
//! (`core/internal/server/freedesktop/screensaver.go`) do it: each inhibitor is kept with the
//! bus name that asked, and all of a name's inhibitors go when that name leaves the bus (the
//! app quit or crashed without `UnInhibit`). `UnInhibit` takes the cookie from any sender, as
//! theirs do. Served at `/org/freedesktop/ScreenSaver` and `/ScreenSaver` (both are called).

use futures::StreamExt;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc::UnboundedSender;
use zbus::object_server::SignalEmitter;
use zbus::{Connection, interface};

pub const NAME: &str = "org.freedesktop.ScreenSaver";
pub const PATHS: [&str; 2] = ["/org/freedesktop/ScreenSaver", "/ScreenSaver"];

/// What the service tells its owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// Whether any app holds an inhibitor now (sent when that changes).
    Inhibited(bool),
    /// `SimulateUserActivity`: count the idle time from now.
    Activity,
    /// `Lock` (or `SetActive(true)`): lock the session.
    Lock,
}

/// One inhibitor: who asked, as what app, why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inhibitor {
    pub cookie: u32,
    pub owner: String,
    pub app: String,
    pub reason: String,
}

/// The inhibitors held. Pure: the bus side only feeds it.
#[derive(Debug, Default)]
pub struct Table {
    next: u32,
    held: Vec<Inhibitor>,
}

impl Table {
    /// Adds one; its cookie (never 0, never one in use).
    pub fn add(&mut self, owner: &str, app: &str, reason: &str) -> u32 {
        loop {
            self.next = self.next.wrapping_add(1);
            if self.next != 0 && !self.held.iter().any(|i| i.cookie == self.next) {
                break;
            }
        }
        self.held.push(Inhibitor {
            cookie: self.next,
            owner: owner.to_string(),
            app: app.to_string(),
            reason: reason.to_string(),
        });
        self.next
    }

    /// Removes the one with `cookie`; false when there is none.
    pub fn remove(&mut self, cookie: u32) -> bool {
        let before = self.held.len();
        self.held.retain(|i| i.cookie != cookie);
        self.held.len() != before
    }

    /// Removes every one `owner` holds (it left the bus); how many went.
    pub fn drop_owner(&mut self, owner: &str) -> usize {
        let before = self.held.len();
        self.held.retain(|i| i.owner != owner);
        before - self.held.len()
    }

    pub fn is_empty(&self) -> bool {
        self.held.is_empty()
    }

    pub fn list(&self) -> &[Inhibitor] {
        &self.held
    }
}

/// What the service objects share with their owner.
#[derive(Clone)]
pub struct Shared {
    pub table: Arc<Mutex<Table>>,
    /// The session is locked (`GetActive`), and since when (`GetActiveTime`).
    pub locked: Arc<Mutex<Option<std::time::Instant>>>,
    tx: UnboundedSender<Event>,
}

impl Shared {
    pub fn new(tx: UnboundedSender<Event>) -> Self {
        Self {
            table: Arc::default(),
            locked: Arc::default(),
            tx,
        }
    }

    fn table(&self) -> std::sync::MutexGuard<'_, Table> {
        self.table
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Runs `f` on the table and says when "any inhibitor" changed.
    fn change<T>(&self, f: impl FnOnce(&mut Table) -> T) -> T {
        let mut t = self.table();
        let was = !t.is_empty();
        let r = f(&mut t);
        let now = !t.is_empty();
        drop(t);
        if was != now {
            let _ = self.tx.send(Event::Inhibited(now));
        }
        r
    }
}

struct ScreenSaver(Shared);

#[interface(name = "org.freedesktop.ScreenSaver")]
impl ScreenSaver {
    fn inhibit(
        &self,
        application_name: String,
        reason_for_inhibit: String,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> u32 {
        let owner = header.sender().map(|s| s.to_string()).unwrap_or_default();
        let cookie = self
            .0
            .change(|t| t.add(&owner, &application_name, &reason_for_inhibit));
        log::info!("screensaver: {application_name} ({owner}) inhibits idle: {reason_for_inhibit}");
        cookie
    }

    fn un_inhibit(&self, cookie: u32) {
        if !self.0.change(|t| t.remove(cookie)) {
            log::info!("screensaver: UnInhibit of an unknown cookie {cookie}");
        }
    }

    fn simulate_user_activity(&self) {
        let _ = self.0.tx.send(Event::Activity);
    }

    fn lock(&self) {
        let _ = self.0.tx.send(Event::Lock);
    }

    fn get_active(&self) -> bool {
        self.0
            .locked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some()
    }

    /// Only locking is offered: `SetActive(true)` locks; false is refused (the lock screen
    /// ends only with the password). Returns whether it did what was asked.
    fn set_active(&self, active: bool) -> bool {
        if active {
            let _ = self.0.tx.send(Event::Lock);
        }
        active
    }

    /// Seconds the session has been locked (0 when it is not).
    fn get_active_time(&self) -> u32 {
        self.0
            .locked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .map_or(0, |t| t.elapsed().as_secs() as u32)
    }

    #[zbus(signal)]
    async fn active_changed(e: &SignalEmitter<'_>, active: bool) -> zbus::Result<()>;
}

/// Serves the interface at both paths on `c` (the name is requested by the owner).
pub async fn serve(c: &Connection, shared: &Shared) -> zbus::Result<()> {
    for path in PATHS {
        c.object_server()
            .at(path, ScreenSaver(shared.clone()))
            .await?;
    }
    Ok(())
}

/// Tells the locked state (`GetActive`) and announces it (`ActiveChanged`) on both paths.
pub async fn set_locked(c: &Connection, shared: &Shared, locked: bool) {
    {
        let mut l = shared
            .locked
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match (locked, l.is_some()) {
            (true, false) => *l = Some(std::time::Instant::now()),
            (false, true) => *l = None,
            _ => return,
        }
    }
    for path in PATHS {
        if let Ok(e) = SignalEmitter::new(c, path) {
            let _ = ScreenSaver::active_changed(&e, locked).await;
        }
    }
}

/// Drops the inhibitors of every bus name that leaves, until the connection closes.
pub async fn follow_owners(c: &Connection, shared: &Shared) -> zbus::Result<()> {
    let bus = zbus::fdo::DBusProxy::new(c).await?;
    let mut gone = bus.receive_name_owner_changed().await?;
    while let Some(ch) = gone.next().await {
        let Ok(a) = ch.args() else { continue };
        if a.new_owner().is_some() || !a.name().starts_with(':') {
            continue;
        }
        let name = a.name().to_string();
        let n = shared.change(|t| t.drop_owner(&name));
        if n > 0 {
            log::info!("screensaver: {name} left the bus; its {n} inhibitor(s) dropped");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookies_are_unique_and_never_zero() {
        let mut t = Table {
            next: u32::MAX - 1,
            ..Table::default()
        };
        let a = t.add(":1.1", "a", "");
        let b = t.add(":1.1", "b", "");
        assert_eq!(a, u32::MAX);
        assert_eq!(b, 1);
        assert_ne!(a, 0);
    }

    #[test]
    fn uninhibit_removes_only_its_cookie() {
        let mut t = Table::default();
        let a = t.add(":1.1", "firefox", "video");
        let b = t.add(":1.2", "mpv", "video");
        assert!(t.remove(a));
        assert!(!t.remove(a));
        assert_eq!(t.list().len(), 1);
        assert_eq!(t.list()[0].cookie, b);
    }

    #[test]
    fn a_name_leaving_drops_all_it_held() {
        let mut t = Table::default();
        t.add(":1.1", "chromium", "video");
        t.add(":1.1", "chromium", "call");
        t.add(":1.2", "mpv", "video");
        assert_eq!(t.drop_owner(":1.1"), 2);
        assert_eq!(t.drop_owner(":1.1"), 0);
        assert!(!t.is_empty());
        assert_eq!(t.drop_owner(":1.2"), 1);
        assert!(t.is_empty());
    }

    #[test]
    fn only_a_change_of_any_inhibitor_is_announced() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let s = Shared::new(tx);
        let a = s.change(|t| t.add(":1.1", "a", ""));
        let _b = s.change(|t| t.add(":1.1", "b", ""));
        s.change(|t| t.remove(a));
        s.change(|t| t.drop_owner(":1.1"));
        assert_eq!(rx.try_recv(), Ok(Event::Inhibited(true)));
        assert_eq!(rx.try_recv(), Ok(Event::Inhibited(false)));
        assert!(rx.try_recv().is_err());
    }
}
