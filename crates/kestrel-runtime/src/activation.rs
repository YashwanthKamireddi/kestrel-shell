//! Activation tokens (xdg-activation-v1): what lets an app the shell starts or wakes on the
//! user's behalf take the focus when its window comes, and nothing else take it. The token is
//! asked of the compositor on this connection, bound to the serial of the user's last press
//! (a key or a button) on the surface it was made on, as GTK's and Qt's launchers bind theirs:
//! the compositor gives activation rights only for a serial it sent (Hyprland 0.57
//! `CXDGActivationToken`: `serialValid`, else the window is only marked urgent; KWin's and
//! Mutter's strict modes likewise). The app gets it as `XDG_ACTIVATION_TOKEN` (and
//! `DESKTOP_STARTUP_ID` for X apps) or in a D-Bus call, and activates its window with it.

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use smithay_client_toolkit::reexports::protocols::xdg::activation::v1::client::{
    xdg_activation_token_v1::{self, XdgActivationTokenV1},
    xdg_activation_v1::XdgActivationV1,
};
use wayland_client::{Connection, Dispatch, QueueHandle};

use crate::wayland::State;

/// Where a token's answer goes.
pub(crate) type Reply = tokio::sync::oneshot::Sender<Option<String>>;

/// The loop's side of `token`: set once the loop runs.
pub(crate) static ASK: OnceLock<Mutex<calloop::channel::Sender<Reply>>> = OnceLock::new();

/// How recent the press a token is bound to must be. A launch follows its press by
/// milliseconds (Enter in Command, a click on a notification's action) or by an app lookup; a
/// launch nobody pressed for (a script's, a service started in the background) gets no token,
/// so its window cannot take the focus. Without the limit, any serial among the last hundred
/// Hyprland sent kestrel is valid however old (`SeatManager::serialValid`).
const PRESSED_WITHIN: Duration = Duration::from_secs(5);

/// How long the compositor has to answer (it answers at once, on the next round trip).
const ANSWER_WAIT: Duration = Duration::from_millis(500);

/// A token for an app started or activated because the user just pressed something on one of
/// this app's surfaces; `None` when nothing was pressed in the last few seconds, the compositor
/// has no xdg-activation, or there is no loop in this process. Callable from any thread.
pub async fn token() -> Option<String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    ASK.get()?.lock().ok()?.send(tx).ok()?;
    tokio::time::timeout(ANSWER_WAIT, rx)
        .await
        .ok()?
        .ok()
        .flatten()
}

/// The last press on one of this app's surfaces: its serial, the surface and when.
#[derive(Clone, Copy)]
pub(crate) struct Press {
    pub serial: u32,
    pub surface: crate::settings::SurfaceId,
    pub at: Instant,
}

/// A token asked for, waiting for its answer.
pub(crate) struct Asked(Mutex<Option<Reply>>);

impl State {
    /// Asks the compositor for a token bound to the last press, the answer going to `reply`
    /// (`Dispatch` below); `None` at once when there is nothing to bind it to.
    pub(crate) fn ask_token(&self, qh: &QueueHandle<State>, reply: Reply) {
        let press = self.last_press.filter(|p| p.at.elapsed() < PRESSED_WITHIN);
        // The seat the press came from: the one seat a desktop has.
        let seat = self.seat.seats().next();
        let (Some(activation), Some(seat), Some(press)) = (&self.activation, seat, press) else {
            let _ = reply.send(None);
            return;
        };
        let t = activation.get_activation_token(qh, Asked(Mutex::new(Some(reply))));
        t.set_serial(press.serial, &seat);
        // The surface pressed on, while it is there (KWin and Mutter check it had the focus;
        // Hyprland goes by the serial alone).
        if let Some(s) = self.ids.get(&press.surface) {
            t.set_surface(s);
        }
        t.commit();
    }
}

impl Dispatch<XdgActivationV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &XdgActivationV1,
        _: <XdgActivationV1 as wayland_client::Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // xdg_activation_v1 has no events.
    }
}

impl Dispatch<XdgActivationTokenV1, Asked> for State {
    fn event(
        _: &mut Self,
        token: &XdgActivationTokenV1,
        event: xdg_activation_token_v1::Event,
        asked: &Asked,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_activation_token_v1::Event::Done { token: t } = event {
            if let Some(reply) = asked.0.lock().ok().and_then(|mut r| r.take()) {
                // Hyprland answers a refused request with an empty token.
                let _ = reply.send(Some(t).filter(|t| !t.is_empty()));
            }
            // The token itself stays valid; its request object is let go (kept, the
            // compositor would hold one per launch until the shell ends).
            token.destroy();
        }
    }
}
