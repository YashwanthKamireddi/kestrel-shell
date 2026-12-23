//! Small D-Bus helpers shared by the services: uncached property reads and a "something
//! changed" stream for a bus name, which the services answer by re-reading their state.

use futures::{Stream, StreamExt};
use std::time::Duration;
use zbus::zvariant::{OwnedValue, Value};
use zbus::{Connection, MatchRule, MessageStream, proxy::CacheProperties};

/// Which bus a kept connection is on.
#[derive(Clone, Copy, Debug)]
pub enum Bus {
    Session,
    System,
}

/// The longest a call to a service waits for its answer: libdbus's and GDBus's own default
/// (25 s). zbus waits forever unless told, so one wedged daemon (a hung player, a stuck
/// NetworkManager) froze the stream that asked it for good, with no error and no reconnect.
pub const CALL_TIMEOUT: Duration = Duration::from_secs(25);

/// A connection to `bus` whose calls give up after `timeout`, to be built (a service that
/// serves objects or owns a name adds them first).
pub fn builder(bus: Bus, timeout: Duration) -> zbus::Result<zbus::connection::Builder<'static>> {
    let b = match bus {
        Bus::Session => zbus::connection::Builder::session()?,
        Bus::System => zbus::connection::Builder::system()?,
    };
    Ok(b.method_timeout(timeout))
}

/// A new connection to `bus` whose calls give up after `CALL_TIMEOUT`: what every stream
/// reading a service connects with.
pub async fn connect(bus: Bus) -> zbus::Result<Connection> {
    builder(bus, CALL_TIMEOUT)?.build().await
}

/// One connection to a bus, kept for many calls: a connection per call cost a handshake each
/// time and told every program watching the bus about a name coming and going. Made on first
/// use, and made again once zbus reports it closed (the bus restarted, the socket died), so a
/// dead connection is never handed out. Its calls give up after its timeout.
pub struct Kept {
    bus: Bus,
    timeout: Duration,
    slot: tokio::sync::Mutex<Option<Connection>>,
}

impl Kept {
    pub const fn new(bus: Bus) -> Self {
        Self::with_timeout(bus, CALL_TIMEOUT)
    }

    /// For calls that rightly take longer than `CALL_TIMEOUT` (pairing waits for a person).
    pub const fn with_timeout(bus: Bus, timeout: Duration) -> Self {
        Self {
            bus,
            timeout,
            slot: tokio::sync::Mutex::const_new(None),
        }
    }

    /// The kept connection, or a new one if there is none yet or it was closed.
    pub async fn get(&self) -> zbus::Result<Connection> {
        // Held while connecting: calls arriving together share one new connection.
        let mut slot = self.slot.lock().await;
        if let Some(c) = slot.as_ref() {
            if !c.is_closed() {
                return Ok(c.clone());
            }
            log::info!(
                "{:?} bus: the connection closed; connecting again",
                self.bus
            );
        }
        let c = builder(self.bus, self.timeout)?.build().await?;
        *slot = Some(c.clone());
        Ok(c)
    }
}

/// The session bus, kept for the shell's one-off calls (a media key, a tray click, the media
/// position, a unit restarted).
pub async fn session() -> zbus::Result<Connection> {
    static CONN: Kept = Kept::new(Bus::Session);
    CONN.get().await
}

/// The system bus, kept for the shell's one-off calls (a brightness key press, the power
/// profile, the lid's and low battery's settings).
pub async fn system() -> zbus::Result<Connection> {
    static CONN: Kept = Kept::new(Bus::System);
    CONN.get().await
}

/// The system bus, kept for calls polkit may answer by asking the user for the user's password (a time
/// zone, the computer's name, a drive opened): a person typing gets as long as a Bluetooth
/// pairing does, not the 25 s a daemon gets.
pub async fn system_asking() -> zbus::Result<Connection> {
    static CONN: Kept = Kept::with_timeout(Bus::System, Duration::from_secs(180));
    CONN.get().await
}

pub async fn proxy<'a>(
    c: &Connection,
    dest: &'a str,
    path: &'a str,
    iface: &'a str,
) -> zbus::Result<zbus::Proxy<'a>> {
    zbus::proxy::Builder::new(c)
        .destination(dest)?
        .path(path)?
        .interface(iface)?
        .cache_properties(CacheProperties::No)
        .build()
        .await
}

pub async fn get<T>(
    c: &Connection,
    dest: &str,
    path: &str,
    iface: &str,
    name: &str,
) -> zbus::Result<T>
where
    T: TryFrom<OwnedValue>,
    T::Error: Into<zbus::Error>,
{
    proxy(c, dest, path, iface).await?.get_property(name).await
}

pub async fn set<'v, T>(
    c: &Connection,
    dest: &str,
    path: &str,
    iface: &str,
    name: &str,
    value: T,
) -> zbus::Result<()>
where
    T: 'v + Into<Value<'v>> + serde::Serialize + zbus::zvariant::DynamicType,
{
    proxy(c, dest, path, iface)
        .await?
        .set_property(name, value)
        .await
        .map_err(zbus::Error::from)
}

/// Every property of `iface` at `path` in one call (instead of one round trip per property).
pub async fn get_all(
    c: &Connection,
    dest: &str,
    path: &str,
    iface: &str,
) -> zbus::Result<std::collections::HashMap<String, OwnedValue>> {
    let props = zbus::fdo::PropertiesProxy::builder(c)
        .destination(dest.to_string())?
        .path(path.to_string())?
        .cache_properties(CacheProperties::No)
        .build()
        .await?;
    let iface = zbus::names::InterfaceName::try_from(iface.to_string())?;
    Ok(props.get_all(iface).await?)
}

/// For an agent registered with a daemon (polkit, BlueZ): resolves once `c` closes (the bus
/// went) or `name` gets a new owner (the daemon restarted and forgot its agents), so the
/// agent's stream ends and `stream::forever` registers it again. Listening starts when this is
/// called, before the registration it guards, so a restart in between is not missed. An error
/// when the listening can't be set up, so the registration fails and is tried again: before,
/// it waited forever and a daemon restart was never seen (password and pairing prompts stopped
/// until the shell restarted).
pub async fn restarted(
    c: &Connection,
    name: &'static str,
) -> zbus::Result<impl std::future::Future<Output = ()> + use<>> {
    let c = c.clone();
    let mut owners = zbus::fdo::DBusProxy::new(&c)
        .await?
        .receive_name_owner_changed_with_args(&[(0, name)])
        .await?;
    Ok(async move {
        let back = async {
            while let Some(ch) = owners.next().await {
                if ch.args().is_ok_and(|a| a.new_owner().is_some()) {
                    log::info!("{name} restarted: registering again");
                    return;
                }
            }
        };
        tokio::select! {
            () = c.closed() => {}
            () = back => {}
        }
    })
}

/// What `changes_seen` hands its watcher: a signal from the service, or a sign that everything
/// it knew may be stale (the machine woke, the service restarted).
pub enum Seen<'a> {
    Signal(&'a zbus::message::Message),
    Anew,
}

/// Fires (debounced) whenever `sender` emits any signal.
pub async fn changes(
    c: &Connection,
    sender: &str,
) -> zbus::Result<std::pin::Pin<Box<dyn Stream<Item = ()> + Send>>> {
    changes_seen(c, sender, |_| {}).await
}

/// `changes`, with each signal shown to `seen` first (which objects changed), so a reader can
/// read again only those; `Seen::Anew` when everything must be read again.
pub async fn changes_seen(
    c: &Connection,
    sender: &str,
    seen: impl Fn(Seen<'_>) + Send + Sync + 'static,
) -> zbus::Result<std::pin::Pin<Box<dyn Stream<Item = ()> + Send>>> {
    let rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(sender.to_string())?
        .build();
    let stream = MessageStream::for_match_rule(rule, c, Some(64)).await?;
    // Also "look again" after the machine wakes (changes during sleep can be missed) and when
    // the service itself restarts (its old signals are gone, its state is new): the state is
    // always read whole again, never patched from events (docs/ARCHITECTURE.md, Stability: truth over events).
    let resume = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender("org.freedesktop.login1")?
        .interface("org.freedesktop.login1.Manager")?
        .member("PrepareForSleep")?
        .build();
    let owner = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender("org.freedesktop.DBus")?
        .interface("org.freedesktop.DBus")?
        .member("NameOwnerChanged")?
        .arg(0, sender.to_string())?
        .build();
    let resume = MessageStream::for_match_rule(resume, c, Some(4)).await?;
    let owner = MessageStream::for_match_rule(owner, c, Some(4)).await?;
    let seen = std::sync::Arc::new(seen);
    let anew = seen.clone();
    let all = futures::stream::select(
        stream.map(move |m| {
            if let Ok(m) = &m {
                seen(Seen::Signal(m));
            }
        }),
        futures::stream::select(resume, owner).map(move |_| anew(Seen::Anew)),
    );
    Ok(Box::pin(debounce(all, Duration::from_millis(80))))
}

/// How soon a read that failed for a passing reason is tried again, doubling while it keeps
/// failing up to `RETRY_MOST`: a daemon that stays wedged is asked once a minute, not spun on.
const RETRY: Duration = Duration::from_secs(2);
const RETRY_MOST: Duration = Duration::from_secs(60);

/// Follows a service: reads its whole state now and after every change (`changes`), and sends
/// each new one. The read is the truth (docs/ARCHITECTURE.md, Stability: truth over events):
/// - it read: that is shown;
/// - the service is not on the bus (stopped, not installed): its empty state (`T::default()`,
///   "not available") is shown, never the last answer from before it went;
/// - it failed for a passing reason (a timeout, a busy daemon): what is shown stays, so
///   nothing flashes as missing, and it is read again soon even if the service says nothing
///   more; said once in the log and on its health row (not answering), not on every try.
///
/// Returns when `changes` ends (the connection closed: `stream::forever` connects again) or
/// the shell stopped listening.
pub async fn follow<T, R, Fut>(
    what: &str,
    changes: &mut (impl Stream<Item = ()> + Unpin),
    mut read: R,
    out: &mut futures::channel::mpsc::Sender<T>,
) where
    T: Clone + Default + PartialEq,
    R: FnMut() -> Fut,
    Fut: std::future::Future<Output = zbus::Result<T>>,
{
    use futures::SinkExt;
    let mut last: Option<T> = None;
    let mut retry: Option<Duration> = None;
    loop {
        let got = outcome(read().await);
        // Said once per change, in the log and on the service's health row ("not answering",
        // with the reason): the state shown is then known to be from before, and a first read
        // that fails is seen at all (before, nothing was sent and health said running).
        match (&got, retry) {
            (Ok(_), Some(_)) => {
                log::info!("{what}: read again");
                crate::health::answering(Ok(()));
            }
            (Err(e), None) => {
                log::error!("{what}: read failed, the last state is kept ({e})");
                crate::health::answering(Err(format!("not answering: {e}")));
            }
            _ => {}
        }
        retry = match &got {
            Ok(_) => None,
            Err(_) => Some(retry.map_or(RETRY, |r| (r * 2).min(RETRY_MOST))),
        };
        if let Ok(s) = got
            && last.as_ref() != Some(&s)
        {
            last = Some(s.clone());
            if out.send(s).await.is_err() {
                return;
            }
        }
        let next = changes.next();
        let ended = match retry {
            None => next.await.is_none(),
            Some(r) => matches!(tokio::time::timeout(r, next).await, Ok(None)),
        };
        if ended {
            return;
        }
    }
}

/// What a read says to show: its state; the empty state when the service is not on the bus (a
/// real absence); or the error when it failed for a passing reason (what is shown stays).
fn outcome<T: Default>(r: zbus::Result<T>) -> zbus::Result<T> {
    match r {
        Err(e) if absent(&e) => Ok(T::default()),
        r => r,
    }
}

/// The error says the service is not running (no owner for its bus name).
pub fn absent(e: &zbus::Error) -> bool {
    let name = match e {
        zbus::Error::MethodError(name, ..) => name.to_string(),
        zbus::Error::FDO(e) => zbus::DBusError::name(e.as_ref()).to_string(),
        _ => return false,
    };
    matches!(
        name.as_str(),
        "org.freedesktop.DBus.Error.ServiceUnknown" | "org.freedesktop.DBus.Error.NameHasNoOwner"
    )
}

/// Emits once after a burst of items has been quiet for `quiet`, or has lasted
/// `stream::BURST_MOST`.
pub fn debounce<S: Stream<Item = ()> + Unpin>(s: S, quiet: Duration) -> impl Stream<Item = ()> {
    futures::stream::unfold(s, move |mut s| async move {
        s.next().await?;
        let start = tokio::time::Instant::now();
        loop {
            match crate::stream::in_burst(&mut s, start, quiet).await {
                Some(Some(())) => continue,
                Some(None) => return None,
                None => return Some(((), s)),
            }
        }
    })
}

/// Takes `name` on `conn` for good: never queued, never given up to another program asking to
/// replace it (zbus's default flags allow replacement: a notification daemon started with
/// `--replace` took kestrel's notifications while its health said running, QA 2026-12-05).
/// An error when another program holds it.
pub async fn own(conn: &zbus::Connection, name: &str) -> Result<(), String> {
    let n = zbus::names::WellKnownName::try_from(name).map_err(|e| e.to_string())?;
    match conn
        .request_name_with_flags(n, zbus::fdo::RequestNameFlags::DoNotQueue.into())
        .await
    {
        Ok(
            zbus::fdo::RequestNameReply::PrimaryOwner | zbus::fdo::RequestNameReply::AlreadyOwner,
        ) => Ok(()),
        Ok(r) => Err(format!("{name} is held by another program ({r:?})")),
        Err(e) => Err(format!("{name}: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use zbus::fdo;

    #[derive(Clone, Debug, Default, PartialEq)]
    struct Shown(u8);

    #[test]
    fn a_good_read_is_shown() {
        assert_eq!(super::outcome(Ok(Shown(3))).ok(), Some(Shown(3)));
    }

    #[test]
    fn a_passing_failure_keeps_what_is_shown() {
        let timeout = zbus::Error::FDO(Box::new(fdo::Error::NoReply("timed out".into())));
        assert!(super::outcome::<Shown>(Err(timeout)).is_err());
        let reset = zbus::Error::InputOutput(std::io::Error::other("reset").into());
        assert!(super::outcome::<Shown>(Err(reset)).is_err());
    }

    #[test]
    fn a_service_not_running_is_its_empty_state() {
        for e in [
            fdo::Error::ServiceUnknown("org.bluez".into()),
            fdo::Error::NameHasNoOwner("org.bluez".into()),
        ] {
            let s = super::outcome::<Shown>(Err(zbus::Error::FDO(Box::new(e))));
            assert_eq!(s.ok(), Some(Shown(0)));
        }
    }

    /// A service that stops answering is asked again by itself, less and less often, and its
    /// last good state stays shown meanwhile; once it answers, that is shown.
    #[tokio::test(start_paused = true)]
    async fn a_failing_read_is_tried_again_with_backoff_without_a_signal() {
        use futures::StreamExt;
        use std::sync::atomic::{AtomicU32, Ordering};
        let tries = std::sync::Arc::new(AtomicU32::new(0));
        let (mut tx, mut rx) = futures::channel::mpsc::channel(4);
        // One change signal, 1 s in, then nothing more.
        let mut changes = Box::pin(
            futures::stream::once(tokio::time::sleep(std::time::Duration::from_secs(1)))
                .chain(futures::stream::pending()),
        );
        let t = tries.clone();
        let follow = super::follow(
            "test",
            &mut changes,
            move || {
                let n = t.fetch_add(1, Ordering::SeqCst);
                async move {
                    match n {
                        0 => Ok(Shown(1)),
                        1..=3 => Err(zbus::Error::InputOutput(
                            std::io::Error::other("timed out").into(),
                        )),
                        _ => Ok(Shown(2)),
                    }
                }
            },
            &mut tx,
        );
        tokio::pin!(follow);
        let mut seen = Vec::new();
        let _ = tokio::time::timeout(std::time::Duration::from_secs(120), async {
            loop {
                tokio::select! {
                    () = &mut follow => break,
                    Some(s) = rx.next() => seen.push(s),
                }
            }
        })
        .await;
        // Read at 0 s; the signal's read (1 s) fails, so does each retry after 2 and 4 s (3,
        // 7 s); the one after 8 s (15 s) answers. Meanwhile the first state stayed shown.
        assert_eq!(seen, [Shown(1), Shown(2)]);
        assert_eq!(tries.load(Ordering::SeqCst), 5);
    }
    #[tokio::test]
    async fn a_never_quiet_sender_is_still_answered() {
        use futures::StreamExt;
        // A signal every 20 ms, against 80 ms of quiet asked for: before, no answer ever.
        let signals = Box::pin(futures::stream::unfold((), |()| async {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            Some(((), ()))
        }));
        let mut d = Box::pin(super::debounce(signals, super::Duration::from_millis(80)));
        let got = tokio::time::timeout(std::time::Duration::from_secs(2), d.next()).await;
        assert_eq!(got.ok().flatten(), Some(()));
    }
}
