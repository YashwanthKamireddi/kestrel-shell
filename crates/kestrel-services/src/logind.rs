//! Session actions through systemd-logind on the system bus.

use zbus::Connection;

const DEST: &str = "org.freedesktop.login1";
const PATH: &str = "/org/freedesktop/login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Lock,
    /// The machine's sleep: logind's `Sleep`, which takes the first of its `SleepOperation`
    /// (logind.conf) the machine can do, in logind's fixed order (suspend then hibernate
    /// before suspend alone: Settings › Power sets which). The lid's and the power button's
    /// "sleep" and the idle suspend are this same sleep. org.freedesktop.login1(5): "UIs
    /// should expose these calls as the primary mechanism".
    Suspend,
    /// Hibernate now (where `can_hibernate`).
    Hibernate,
    Reboot,
    PowerOff,
    /// Restart once into Windows: systemd-boot's `auto-windows` entry for the next boot only
    /// (the Boot Loader Interface: the boot order is untouched).
    RebootToWindows,
    /// Restart once into the firmware's setup (the BIOS screen).
    RebootToFirmware,
}

/// The systemd-boot entry for Windows (its own, found on the EFI partition).
const WINDOWS_ENTRY: &str = "auto-windows";

/// Which one-time restarts logind can do here: (into Windows, into the firmware's setup), read
/// once off the UI thread (`boot_choices_read`); both false until then.
static BOOT_CHOICES: std::sync::Mutex<(bool, bool)> = std::sync::Mutex::new((false, false));

/// Whether logind can hibernate here (`CanHibernate`: a swap big enough, `resume=` set), last
/// read (at start and as the power menu opens: `hibernate_read`); false until then.
static HIBERNATE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the power menu offers Hibernate (`HIBERNATE`).
pub fn can_hibernate() -> bool {
    HIBERNATE.load(std::sync::atomic::Ordering::Relaxed)
}

/// Whether one of logind's `Can…` answers means the machine can do it: anything but "na" and
/// "no" ("challenge" asks for the password first; "inhibitor-blocked" is a block held now,
/// said when pressed).
pub fn can(answer: &str) -> bool {
    !matches!(answer, "na" | "no")
}

/// Sets what `boot_choices` says, for the screen tests' made-up machine.
pub fn set_boot_choices(windows: bool, firmware: bool) {
    if let Ok(mut b) = BOOT_CHOICES.lock() {
        *b = (windows, firmware);
    }
}

/// The one-time restarts this machine offers now (`BOOT_CHOICES`).
pub fn boot_choices() -> (bool, bool) {
    BOOT_CHOICES.lock().map_or((false, false), |c| *c)
}

/// One of logind's `Can…` answers, said in the log and read as "can't" when it fails (that one
/// choice is not offered; the others stand).
async fn ask(method: &'static str) -> Option<String> {
    let r: zbus::Result<String> = async {
        let c = crate::dbus::system().await?;
        crate::dbus::proxy(&c, DEST, PATH, MANAGER)
            .await?
            .call(method, &())
            .await
    }
    .await;
    r.map_err(|e| log::error!("logind {method}: {e}")).ok()
}

/// Asks logind which one-time restarts it can do (its `CanRebootTo…` and the boot loader's
/// entries) and whether it can hibernate, for the power menu's rows. Each read stands alone: a
/// failed one hides only its own row.
pub async fn boot_choices_read() {
    let windows = async {
        if ask("CanRebootToBootLoaderEntry").await.as_deref() != Some("yes") {
            return false;
        }
        let entries: zbus::Result<Vec<String>> = async {
            let c = crate::dbus::system().await?;
            crate::dbus::get(&c, DEST, PATH, MANAGER, "BootLoaderEntries").await
        }
        .await;
        entries
            .map_err(|e| log::error!("logind BootLoaderEntries: {e}"))
            .is_ok_and(|e| e.iter().any(|e| e == WINDOWS_ENTRY))
    };
    let firmware = async { ask("CanRebootToFirmwareSetup").await.as_deref() == Some("yes") };
    let (windows, firmware, _) = futures::join!(windows, firmware, hibernate_read());
    if let Ok(mut b) = BOOT_CHOICES.lock() {
        *b = (windows, firmware);
    }
}

/// Asks logind whether it can hibernate now (`CanHibernate`, one call), keeps the answer for
/// `can_hibernate` and gives it: read as the power menu opens, so a swap added or `resume=` set
/// since the shell started shows at once.
pub async fn hibernate_read() -> bool {
    let can = ask("CanHibernate").await.is_some_and(|a| can(&a));
    HIBERNATE.store(can, std::sync::atomic::Ordering::Relaxed);
    can
}

/// Carries out `action`: Ok, or logind's refusal (logged) for the shell to say. Before, a
/// refusal stayed in the log: Lock pressed, nothing happened, nothing said why.
pub async fn run(action: Action) -> Result<(), String> {
    call(action).await.map_err(|e| {
        log::error!("logind {action:?}: {e}");
        match &e {
            zbus::Error::MethodError(_, Some(m), _) => m.clone(),
            e => e.to_string(),
        }
    })
}

async fn call(action: Action) -> zbus::Result<()> {
    // The kept system bus, whose calls give up after `dbus::CALL_TIMEOUT` (a plain
    // connection waited forever on a wedged logind).
    let c = crate::dbus::system().await?;
    match action {
        Action::Lock => {
            // Locks this session; the idle manager (`kestrel idle`) shows the lock.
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
            // No flags: logind's own choice of sleep (`SleepOperation`).
            c.call_method(Some(DEST), PATH, Some(MANAGER), "Sleep", &(0u64,))
                .await?;
        }
        Action::Hibernate => {
            c.call_method(Some(DEST), PATH, Some(MANAGER), "Hibernate", &(true,))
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
        // The choice first, the restart only once logind took it (a restart without it would
        // start Linux again).
        Action::RebootToWindows => {
            c.call_method(
                Some(DEST),
                PATH,
                Some(MANAGER),
                "SetRebootToBootLoaderEntry",
                &(WINDOWS_ENTRY,),
            )
            .await?;
            c.call_method(Some(DEST), PATH, Some(MANAGER), "Reboot", &(true,))
                .await?;
        }
        Action::RebootToFirmware => {
            c.call_method(
                Some(DEST),
                PATH,
                Some(MANAGER),
                "SetRebootToFirmwareSetup",
                &(true,),
            )
            .await?;
            c.call_method(Some(DEST), PATH, Some(MANAGER), "Reboot", &(true,))
                .await?;
        }
    }
    Ok(())
}

// --- For the shell's events -------------------------------------------------------------------

/// A change to the machine the shell's scripts can hear (`api::Event::Session`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Sleep,
    Wake,
    /// The lid closed (true) or opened.
    Lid(bool),
}

/// logind's `PrepareForSleep` and its `LidClosed` changing, from now on. No delay lock is held
/// for them: a handler of `sleep` may run once the machine is awake again.
pub fn changes() -> impl futures::Stream<Item = Change> {
    use futures::{SinkExt, StreamExt};
    crate::stream::channel(4, async |mut out| {
        let setup = async {
            let c = crate::dbus::system().await?;
            let sleep = zbus::MatchRule::builder()
                .msg_type(zbus::message::Type::Signal)
                .sender(DEST)?
                .path(PATH)?
                .interface(MANAGER)?
                .member("PrepareForSleep")?
                .build();
            let props = zbus::MatchRule::builder()
                .msg_type(zbus::message::Type::Signal)
                .sender(DEST)?
                .path(PATH)?
                .interface("org.freedesktop.DBus.Properties")?
                .member("PropertiesChanged")?
                .arg(0, MANAGER)?
                .build();
            let sleep = zbus::MessageStream::for_match_rule(sleep, &c, Some(4)).await?;
            let props = zbus::MessageStream::for_match_rule(props, &c, Some(8)).await?;
            zbus::Result::Ok(futures::stream::select(sleep, props))
        };
        let mut signals = match setup.await {
            Ok(s) => s,
            Err(e) => {
                log::warn!("logind: sleep and the lid can't be followed ({e})");
                return;
            }
        };
        while let Some(m) = signals.next().await {
            let Ok(m) = m else { continue };
            let change = if m.header().member().is_some_and(|n| n == "PrepareForSleep") {
                match m.body().deserialize::<bool>() {
                    Ok(true) => Change::Sleep,
                    Ok(false) => Change::Wake,
                    Err(_) => continue,
                }
            } else {
                type Changed = (
                    String,
                    std::collections::HashMap<String, zbus::zvariant::OwnedValue>,
                    Vec<String>,
                );
                let Ok((_, changed, _)) = m.body().deserialize::<Changed>() else {
                    continue;
                };
                match changed.get("LidClosed").map(|v| bool::try_from(v.clone())) {
                    Some(Ok(closed)) => Change::Lid(closed),
                    _ => continue,
                }
            };
            if out.send(change).await.is_err() {
                return;
            }
        }
    })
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

/// The programs holding an idle block inhibitor now (`systemd-inhibit --what=idle`): (who,
/// why), from logind's `ListInhibitors` (what, who, why, mode, uid, pid).
pub async fn idle_blockers(c: &Connection) -> Vec<(String, String)> {
    let Ok(p) = crate::dbus::proxy(c, DEST, PATH, MANAGER).await else {
        return Vec::new();
    };
    let all: Vec<(String, String, String, String, u32, u32)> =
        p.call("ListInhibitors", &()).await.unwrap_or_default();
    idle_blocks(all)
}

fn idle_blocks(all: Vec<(String, String, String, String, u32, u32)>) -> Vec<(String, String)> {
    all.into_iter()
        .filter(|(what, _, _, mode, _, _)| mode == "block" && blocks_idle(what))
        .map(|(_, who, why, ..)| (who, why))
        .collect()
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

/// The machine going to sleep and waking, for a reader that looks at something on both sides
/// of a sleep (the battery's charge: `power::stream`).
#[derive(Debug)]
pub enum Sleep {
    /// About to sleep: logind waits for this delay lock (`hold_sleep`, at most its
    /// `InhibitDelayMaxSec`) until the reader drops it, its reading taken. None: logind gave
    /// none (the reading may then come late).
    Going(Option<std::os::fd::OwnedFd>),
    /// Woken (the lock for the next sleep taken again first).
    Woke,
}

/// logind's `PrepareForSleep` (true going, false woken) as `Sleep`, from now until the
/// connection closes, holding a delay lock in `why`'s name between sleeps so that the reader's
/// "before" is read before the machine sleeps, not after it wakes (org.freedesktop.login1(5):
/// delay locks let a program do quick work before sleep, as `kestrel idle` locks the screen).
pub fn sleeps(c: Connection, why: &'static str) -> impl futures::Stream<Item = Sleep> {
    use futures::{SinkExt, StreamExt};
    crate::stream::channel(2, async move |mut out| {
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(DEST)
            .and_then(|b| b.path(PATH))
            .and_then(|b| b.interface(MANAGER))
            .and_then(|b| b.member("PrepareForSleep"))
            .map(zbus::match_rule::Builder::build);
        let watch = match rule {
            Ok(rule) => zbus::MessageStream::for_match_rule(rule, &c, Some(4)).await,
            Err(e) => Err(e),
        };
        let mut signals = match watch {
            Ok(s) => s,
            Err(e) => {
                log::error!("logind: sleep can't be followed for {why} ({e})");
                return;
            }
        };
        let hold = async |c: &Connection| {
            hold_sleep(c, why)
                .await
                .map_err(|e| log::warn!("logind: no sleep delay lock for {why} ({e})"))
                .ok()
        };
        // Listening first, then the lock: a sleep in between is still seen.
        let mut held = hold(&c).await;
        while let Some(m) = signals.next().await {
            let Ok(m) = m else { continue };
            let Ok(going) = m.body().deserialize::<bool>() else {
                continue;
            };
            let e = if going {
                Sleep::Going(held.take())
            } else {
                if held.is_none() {
                    held = hold(&c).await;
                }
                Sleep::Woke
            };
            if out.send(e).await.is_err() {
                return;
            }
        }
    })
}

/// A block lock on `what` (colon-separated: "sleep", "shutdown", "idle"…) taken for another
/// program: `who` and `why` are what `systemd-inhibit --list` shows. Held until the returned
/// descriptor is closed.
pub async fn block(
    c: &Connection,
    what: &str,
    who: &str,
    why: &str,
) -> zbus::Result<std::os::fd::OwnedFd> {
    let fd: zbus::zvariant::OwnedFd = crate::dbus::proxy(c, DEST, PATH, MANAGER)
        .await?
        .call("Inhibit", &(what, who, why, "block"))
        .await?;
    Ok(std::os::fd::OwnedFd::from(fd))
}

/// Whether the session at `session` is locked (`LockedHint`, set by its locker; `kestrel idle`
/// sets it from the compositor's lock state).
pub async fn locked_hint(c: &Connection, session: &str) -> zbus::Result<bool> {
    crate::dbus::get(
        c,
        DEST,
        session,
        "org.freedesktop.login1.Session",
        "LockedHint",
    )
    .await
}

/// The session's `LockedHint`: read once at the start, then each time it changes, until the
/// connection closes. A read logind did not answer (or a watch that could not be set up, which
/// ends the stream) is an `Err` with its reason, never taken as "not locked".
pub fn locked_hint_changes(
    c: Connection,
    session: zbus::zvariant::OwnedObjectPath,
) -> impl futures::Stream<Item = Result<bool, String>> {
    use futures::{SinkExt, StreamExt};
    crate::stream::channel(4, async move |mut out| {
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(DEST)
            .and_then(|b| b.path(session.as_str()))
            .and_then(|b| b.interface("org.freedesktop.DBus.Properties"))
            .and_then(|b| b.member("PropertiesChanged"))
            .and_then(|b| b.arg(0, "org.freedesktop.login1.Session"))
            .map(zbus::match_rule::Builder::build);
        let watch = match rule {
            Ok(rule) => zbus::MessageStream::for_match_rule(rule, &c, Some(8)).await,
            Err(e) => Err(e),
        };
        let mut changes = match watch {
            Ok(s) => s,
            Err(e) => {
                let _ = out
                    .send(Err(format!("LockedHint changes can't be followed: {e}")))
                    .await;
                return;
            }
        };
        let read = async |c: &Connection| {
            locked_hint(c, session.as_str())
                .await
                .map_err(|e| format!("logind did not say whether the session is locked: {e}"))
        };
        // Listening first, then the state read: a change in between is not missed. Unknown
        // (`None`) after a read that failed: the next value logind gives is sent.
        let first = read(&c).await;
        let mut now = first.as_ref().ok().copied();
        if out.send(first).await.is_err() {
            return;
        }
        while let Some(m) = changes.next().await {
            let Ok(m) = m else { continue };
            type Changed = (
                String,
                std::collections::HashMap<String, zbus::zvariant::OwnedValue>,
                Vec<String>,
            );
            let Ok((_, props, invalidated)) = m.body().deserialize::<Changed>() else {
                continue;
            };
            let hint = match props.get("LockedHint") {
                Some(v) => bool::try_from(v.clone()).ok().map(Ok),
                // Announced without its value: read it.
                None if invalidated.iter().any(|p| p == "LockedHint") => Some(read(&c).await),
                None => None,
            };
            let send = match hint {
                Some(Ok(h)) if now != Some(h) => {
                    now = Some(h);
                    Ok(h)
                }
                Some(Err(why)) => {
                    now = None;
                    Err(why)
                }
                _ => continue,
            };
            if out.send(send).await.is_err() {
                return;
            }
        }
    })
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

    #[test]
    fn only_idle_blocks_are_holders() {
        let i = |what: &str, who: &str, mode: &str| {
            (what.into(), who.into(), "why".into(), mode.into(), 1000, 1)
        };
        let held = super::idle_blocks(vec![
            i("sleep", "UPower", "delay"),
            i("idle:sleep", "Totem", "block"),
            i("idle", "Steam", "delay"),
            i("shutdown", "Brave", "block"),
        ]);
        assert_eq!(held, [("Totem".to_string(), "why".to_string())]);
    }
}
