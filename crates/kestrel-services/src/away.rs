//! Whether the person is at the computer: no input for `AWAY` means away, any input means
//! back, heard from the compositor through ext-idle-notify-v1 (Hyprland's, as hypridle hears
//! it) on a Wayland connection of its own. Screen time counts only while someone is there.

use wayland_client::protocol::{wl_registry, wl_seat::WlSeat};
use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols::ext::idle_notify::v1::client::{
    ext_idle_notification_v1::{self, ExtIdleNotificationV1},
    ext_idle_notifier_v1::ExtIdleNotifierV1,
};

/// No input for this long counts as away (the time before it is taken back by whoever counts).
pub const AWAY: std::time::Duration = std::time::Duration::from_secs(120);

struct St {
    seat: Option<WlSeat>,
    notifier: Option<ExtIdleNotifierV1>,
    tx: tokio::sync::mpsc::UnboundedSender<bool>,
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
                "ext_idle_notifier_v1" => st.notifier = Some(reg.bind(name, 1, qh, ())),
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

impl Dispatch<ExtIdleNotificationV1, ()> for St {
    fn event(
        st: &mut Self,
        _: &ExtIdleNotificationV1,
        event: ext_idle_notification_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let _ = st
            .tx
            .send(matches!(event, ext_idle_notification_v1::Event::Idled));
    }
}

/// True when away, false when back; nothing until the first change.
pub fn stream() -> impl futures::Stream<Item = bool> {
    use futures::SinkExt;
    crate::stream::channel(4, async |mut out| {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        std::thread::Builder::new()
            .name("kestrel-away".into())
            .spawn(move || {
                let Ok(conn) = Connection::connect_to_env() else {
                    return;
                };
                let mut queue = conn.new_event_queue();
                let qh = queue.handle();
                let _reg = conn.display().get_registry(&qh, ());
                let mut st = St {
                    seat: None,
                    notifier: None,
                    tx,
                };
                if queue.roundtrip(&mut st).is_err() {
                    return;
                }
                let (Some(seat), Some(notifier)) = (st.seat.clone(), st.notifier.clone()) else {
                    log::warn!("away: the compositor has no idle notifier");
                    return;
                };
                let _n = notifier.get_idle_notification(AWAY.as_millis() as u32, &seat, &qh, ());
                while queue.blocking_dispatch(&mut st).is_ok() {}
            })
            .ok();
        while let Some(away) = rx.recv().await {
            if out.send(away).await.is_err() {
                return;
            }
        }
        std::future::pending::<()>().await;
    })
}
