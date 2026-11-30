//! Session actions through systemd-logind on the system bus.

use zbus::Connection;

const DEST: &str = "org.freedesktop.login1";
const PATH: &str = "/org/freedesktop/login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Lock,
    Suspend,
    Reboot,
    PowerOff,
}

pub async fn run(action: Action) {
    if let Err(e) = call(action).await {
        log::warn!("logind {action:?}: {e}");
    }
}

async fn call(action: Action) -> zbus::Result<()> {
    let c = Connection::system().await?;
    match action {
        Action::Lock => {
            // Locks this session; the idle manager (`kestrel idle`, or hypridle) shows the lock.
            c.call_method(
                Some(DEST),
                "/org/freedesktop/login1/session/auto",
                Some("org.freedesktop.login1.Session"),
                "Lock",
                &(),
            )
            .await?;
        }
        Action::Suspend => {
            c.call_method(Some(DEST), PATH, Some(MANAGER), "Suspend", &(true,))
                .await?;
        }
        Action::Reboot => {
            c.call_method(Some(DEST), PATH, Some(MANAGER), "Reboot", &(true,))
                .await?;
        }
        Action::PowerOff => {
            c.call_method(Some(DEST), PATH, Some(MANAGER), "PowerOff", &(true,))
                .await?;
        }
    }
    Ok(())
}

// --- For `kestrel idle` -------------------------------------------------------------------------
//
// The session's own object (its `Lock` and `Unlock` signals, the locked hint), the sleep delay
// lock that holds suspend until the lock screen is up, and the idle block inhibitors other
// programs hold. As hypridle (`setupDBUS`, `inhibitSleep`) and DMS (`loginctl/monitor.go`) do.

/// What logind says that the idle manager acts on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// `loginctl lock-session` (or anything calling the session's `Lock`): show the lock.
    Lock,
    /// `loginctl unlock-session`.
    Unlock,
    /// The machine is about to sleep (true) or has woken (false).
    PrepareForSleep(bool),
    /// Whether any program holds an idle block inhibitor (`systemd-inhibit --what=idle`).
    IdleInhibited(bool),
}

/// This session's object path. `auto` is the caller's session, or for a process outside any
/// session (a user service, as `kestrel idle` is) the user's display session (logind's
/// `GetSession` documentation).
pub async fn session_path(c: &Connection) -> zbus::Result<zbus::zvariant::OwnedObjectPath> {
    crate::dbus::proxy(c, DEST, PATH, MANAGER)
        .await?
        .call("GetSession", &("auto",))
        .await
}

/// Whether logind's `BlockInhibited` list (colon-separated) has "idle".
pub fn blocks_idle(block_inhibited: &str) -> bool {
    block_inhibited.split(':').any(|w| w == "idle")
}

/// logind's events for the session at `session`, from now until the connection closes. The
/// idle block state is read once at the start, then on every change.
pub fn events(
    c: Connection,
    session: zbus::zvariant::OwnedObjectPath,
) -> impl futures::Stream<Item = Event> {
    use futures::{SinkExt, StreamExt};
    crate::stream::channel(8, async move |mut out| {
        let rules = (
            zbus::MatchRule::builder()
                .msg_type(zbus::message::Type::Signal)
                .sender(DEST)
                .and_then(|b| b.path(session.as_str()))
                .and_then(|b| b.interface("org.freedesktop.login1.Session"))
                .map(zbus::match_rule::Builder::build),
            zbus::MatchRule::builder()
                .msg_type(zbus::message::Type::Signal)
                .sender(DEST)
                .and_then(|b| b.path(PATH))
                .and_then(|b| b.interface(MANAGER))
                .and_then(|b| b.member("PrepareForSleep"))
                .map(zbus::match_rule::Builder::build),
            zbus::MatchRule::builder()
                .msg_type(zbus::message::Type::Signal)
                .sender(DEST)
                .and_then(|b| b.path(PATH))
                .and_then(|b| b.interface("org.freedesktop.DBus.Properties"))
                .and_then(|b| b.member("PropertiesChanged"))
                .map(zbus::match_rule::Builder::build),
        );
        let (Ok(a), Ok(b), Ok(p)) = rules else {
            return;
        };
        let (Ok(a), Ok(b), Ok(p)) = (
            zbus::MessageStream::for_match_rule(a, &c, Some(16)).await,
            zbus::MessageStream::for_match_rule(b, &c, Some(16)).await,
            zbus::MessageStream::for_match_rule(p, &c, Some(16)).await,
        ) else {
            return;
        };
        // Listening first, then the state read: a change in between is not missed.
        let block = crate::dbus::get::<String>(&c, DEST, PATH, MANAGER, "BlockInhibited").await;
        let mut idle = block.as_deref().is_ok_and(blocks_idle);
        if out.send(Event::IdleInhibited(idle)).await.is_err() {
            return;
        }
        let mut all = futures::stream::select(futures::stream::select(a, b), p);
        while let Some(m) = all.next().await {
            let Ok(m) = m else { continue };
            let member = m
                .header()
                .member()
                .map(|m| m.as_str().to_string())
                .unwrap_or_default();
            let e = match member.as_str() {
                "Lock" => Some(Event::Lock),
                "Unlock" => Some(Event::Unlock),
                "PrepareForSleep" => m
                    .body()
                    .deserialize::<bool>()
                    .ok()
                    .map(Event::PrepareForSleep),
                "PropertiesChanged" => {
                    type Changed = (
                        String,
                        std::collections::HashMap<String, zbus::zvariant::OwnedValue>,
                        Vec<String>,
                    );
                    let now = m
                        .body()
                        .deserialize::<Changed>()
                        .ok()
                        .filter(|(iface, _, _)| iface == MANAGER)
                        .and_then(|(_, props, _)| props.get("BlockInhibited").cloned())
                        .and_then(|v| String::try_from(v).ok());
                    match now {
                        Some(s) if blocks_idle(&s) != idle => {
                            idle = blocks_idle(&s);
                            Some(Event::IdleInhibited(idle))
                        }
                        _ => None,
                    }
                }
                _ => None,
            };
            if let Some(e) = e
                && out.send(e).await.is_err()
            {
                return;
            }
        }
    })
}

/// A sleep delay lock: logind waits (at most its `InhibitDelayMaxSec`, 5 s by default) before
/// sleeping until the returned descriptor is closed.
pub async fn hold_sleep(c: &Connection, why: &str) -> zbus::Result<std::os::fd::OwnedFd> {
    let fd: zbus::zvariant::OwnedFd = crate::dbus::proxy(c, DEST, PATH, MANAGER)
        .await?
        .call("Inhibit", &("sleep", "kestrel", why, "delay"))
        .await?;
    Ok(std::os::fd::OwnedFd::from(fd))
}

/// Locks the session at `session` (logind then sends its `Lock` signal).
pub async fn lock_session(c: &Connection, session: &str) -> zbus::Result<()> {
    crate::dbus::proxy(c, DEST, session, "org.freedesktop.login1.Session")
        .await?
        .call::<_, _, ()>("Lock", &())
        .await
}

/// Tells logind whether the session is locked (`LockedHint`, what `loginctl show-session`
/// shows and other programs read), as GNOME's and KDE's lockers do.
pub async fn set_locked_hint(c: &Connection, session: &str, locked: bool) -> zbus::Result<()> {
    crate::dbus::proxy(c, DEST, session, "org.freedesktop.login1.Session")
        .await?
        .call::<_, _, ()>("SetLockedHint", &(locked,))
        .await
}

#[cfg(test)]
mod tests {
    #[test]
    fn idle_is_found_in_the_block_list() {
        assert!(super::blocks_idle("idle"));
        assert!(super::blocks_idle("sleep:idle:handle-lid-switch"));
        assert!(!super::blocks_idle("sleep:handle-power-key"));
        assert!(!super::blocks_idle("idlexyz"));
        assert!(!super::blocks_idle(""));
    }
}
