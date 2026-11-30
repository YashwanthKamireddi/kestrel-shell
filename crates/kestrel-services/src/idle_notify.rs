//! The compositor's idle timers and lock state, for `kestrel idle`, on a Wayland connection of
//! its own:
//! - ext-idle-notify-v1 (<https://wayland.app/protocols/ext-idle-notify-v1>): one notification
//!   per timer, made with `get_idle_notification`, the request that **honours idle inhibitors**
//!   (a video player's or a browser's `zwp_idle_inhibitor_v1`); version 2's
//!   `get_input_idle_notification` ignores them and is not used. A notification sends `idled`
//!   once its time passes without input and `resumed` at the next input; its timer starts
//!   when it is made. cosmic-idle (`src/main.rs`, `IdleNotification`) and hypridle
//!   (`src/core/Hypridle.cpp`) use it the same way.
//! - hyprland-lock-notify-v1 (protocols/hyprland-lock-notify-v1.xml, from hyprwm/hyprland-protocols,
//!   BSD-3-Clause, unchanged): `locked` once the session lock shows on every output (the same
//!   moment as ext-session-lock's `locked`), `unlocked` when it ends, whoever the locker is.
//!   hypridle's `inhibit_sleep = 3` waits on the same event.
//!
//! The events are read on a thread of their own (`kestrel-idle-wl`); timers are made and
//! destroyed from the caller's thread (wayland-client's proxies may send from any thread).

#[allow(
    clippy::all,
    clippy::pedantic,
    missing_docs,
    unused_imports,
    unused_qualifications
)]
pub mod protocol {
    use wayland_client;
    use wayland_client::protocol::*;

    pub mod __interfaces {
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("protocols/hyprland-lock-notify-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_client_code!("protocols/hyprland-lock-notify-v1.xml");
}

use protocol::hyprland_lock_notification_v1::{
    self as lock_notification, HyprlandLockNotificationV1,
};
use protocol::hyprland_lock_notifier_v1::HyprlandLockNotifierV1;
use std::collections::HashMap;
use wayland_client::protocol::{wl_registry, wl_seat::WlSeat};
use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols::ext::idle_notify::v1::client::{
    ext_idle_notification_v1::{self, ExtIdleNotificationV1},
    ext_idle_notifier_v1::ExtIdleNotifierV1,
};

/// What the compositor said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// The timer with this id ran out without input.
    Idled(u64),
    /// Input came after that timer's `Idled`.
    Resumed(u64),
    /// The session is locked (true) or unlocked (false).
    Locked(bool),
    /// The connection to the compositor ended (it quit or dropped this client).
    Closed,
}

struct St {
    seat: Option<WlSeat>,
    notifier: Option<ExtIdleNotifierV1>,
    lock_notifier: Option<HyprlandLockNotifierV1>,
    tx: tokio::sync::mpsc::UnboundedSender<Event>,
}

impl Dispatch<wl_registry::WlRegistry, ()> for St {
    fn event(
        st: &mut Self,
        reg: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name, interface, ..
        } = event
        {
            match interface.as_str() {
                "wl_seat" if st.seat.is_none() => st.seat = Some(reg.bind(name, 1, qh, ())),
                // Version 1: `get_idle_notification` (honours inhibitors) is all that is used.
                "ext_idle_notifier_v1" => st.notifier = Some(reg.bind(name, 1, qh, ())),
                "hyprland_lock_notifier_v1" => {
                    st.lock_notifier = Some(reg.bind(name, 1, qh, ()));
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<WlSeat, ()> for St {
    fn event(
        _: &mut Self,
        _: &WlSeat,
        _: wayland_client::protocol::wl_seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtIdleNotifierV1, ()> for St {
    fn event(
        _: &mut Self,
        _: &ExtIdleNotifierV1,
        _: wayland_protocols::ext::idle_notify::v1::client::ext_idle_notifier_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtIdleNotificationV1, u64> for St {
    fn event(
        st: &mut Self,
        _: &ExtIdleNotificationV1,
        event: ext_idle_notification_v1::Event,
        id: &u64,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let e = match event {
            ext_idle_notification_v1::Event::Idled => Event::Idled(*id),
            ext_idle_notification_v1::Event::Resumed => Event::Resumed(*id),
            _ => return,
        };
        let _ = st.tx.send(e);
    }
}

impl Dispatch<HyprlandLockNotifierV1, ()> for St {
    fn event(
        _: &mut Self,
        _: &HyprlandLockNotifierV1,
        _: protocol::hyprland_lock_notifier_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<HyprlandLockNotificationV1, ()> for St {
    fn event(
        st: &mut Self,
        _: &HyprlandLockNotificationV1,
        event: lock_notification::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let e = match event {
            lock_notification::Event::Locked => Event::Locked(true),
            lock_notification::Event::Unlocked => Event::Locked(false),
        };
        let _ = st.tx.send(e);
    }
}

/// The idle timers: made and destroyed by id.
pub struct Timers {
    conn: Connection,
    notifier: ExtIdleNotifierV1,
    seat: WlSeat,
    qh: QueueHandle<St>,
    armed: HashMap<u64, ExtIdleNotificationV1>,
    /// Whether the compositor tells when the session locks (hyprland-lock-notify-v1).
    pub lock_notify: bool,
}

impl Timers {
    /// Connects to the compositor (`WAYLAND_DISPLAY`) and starts reading its events. The
    /// session's lock state, when it is locked already, is among the first events (the
    /// protocol sends `locked` at once to a notification made while locked).
    pub fn connect() -> anyhow::Result<(Self, tokio::sync::mpsc::UnboundedReceiver<Event>)> {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let conn = Connection::connect_to_env()?;
        let mut queue = conn.new_event_queue();
        let qh = queue.handle();
        let _reg = conn.display().get_registry(&qh, ());
        let mut st = St {
            seat: None,
            notifier: None,
            lock_notifier: None,
            tx: tx.clone(),
        };
        queue.roundtrip(&mut st)?;
        let (Some(seat), Some(notifier)) = (st.seat.clone(), st.notifier.clone()) else {
            anyhow::bail!("the compositor has no seat or no ext-idle-notifier-v1");
        };
        let lock_notify = match &st.lock_notifier {
            Some(n) => {
                // Kept for the connection's life (the thread's state holds the notifier).
                let _ = n.get_lock_notification(&qh, ());
                true
            }
            None => false,
        };
        queue.roundtrip(&mut st)?;
        std::thread::Builder::new()
            .name("kestrel-idle-wl".into())
            .spawn(move || {
                while queue.blocking_dispatch(&mut st).is_ok() {}
                let _ = tx.send(Event::Closed);
            })?;
        Ok((
            Self {
                conn,
                notifier,
                seat,
                qh,
                armed: HashMap::new(),
                lock_notify,
            },
            rx,
        ))
    }

    /// A timer of `ms` milliseconds without input, counted from now, told apart by `id`.
    pub fn arm(&mut self, id: u64, ms: u32) {
        let n = self
            .notifier
            .get_idle_notification(ms, &self.seat, &self.qh, id);
        if let Some(old) = self.armed.insert(id, n) {
            old.destroy();
        }
        let _ = self.conn.flush();
    }

    /// Ends the timer `id` (nothing if there is none).
    pub fn disarm(&mut self, id: u64) {
        if let Some(n) = self.armed.remove(&id) {
            n.destroy();
            let _ = self.conn.flush();
        }
    }
}
