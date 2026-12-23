//! The screen's tint (night light's warmth, the dimming of screens without a backlight) as
//! Hyprland's colour transform matrix, for `kestrel tint`, on a Wayland connection of its own.
//!
//! hyprland-ctm-control-v1 (protocols/hyprland-ctm-control-v1.xml, from hyprwm/hyprland-protocols,
//! BSD-3-Clause, unchanged): one 3x3 matrix per output, applied together on `commit`; an output
//! left out of a commit goes back to identity, so every commit sets every output. Hyprland
//! allows one client (a second gets `blocked` and is ignored), resets every matrix when that
//! client's manager goes, and animates each change itself (`render:ctm_animation`). The matrix
//! is hyprsunset's (hyprwm/hyprsunset `src/Hyprsunset.cpp`, `matrixForKelvin` and
//! `calculateMatrix`): the temperature's RGB multipliers on the diagonal, times the brightness.
//!
//! The events (outputs coming and going, `blocked`) are read on a thread of their own
//! (`kestrel-tint-wl`); the matrix is set from the caller's thread (wayland-client's proxies
//! may send from any thread). Both go through one lock, so an output that appears while the
//! matrix changes gets the new one.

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
        wayland_scanner::generate_interfaces!("protocols/hyprland-ctm-control-v1.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_client_code!("protocols/hyprland-ctm-control-v1.xml");
}

use protocol::hyprland_ctm_control_manager_v1::{self as manager, HyprlandCtmControlManagerV1};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};
use wayland_client::protocol::{
    wl_callback::{self, WlCallback},
    wl_output::WlOutput,
    wl_registry,
};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};

/// A row-major 3x3 colour transform matrix.
pub type Matrix = [f64; 9];

/// The temperatures hyprsunset accepts; outside them its formula no longer means a colour.
pub const KELVIN_MIN: u32 = 1000;
pub const KELVIN_MAX: u32 = 20000;

/// The red, green and blue multipliers (0 to 1) of light at `kelvin` (Tanner Helland's fit,
/// <https://tannerhelland.com/2012/09/18/convert-temperature-rgb-algorithm-code.html>, as
/// hyprsunset uses it).
pub fn rgb(kelvin: u32) -> [f64; 3] {
    let t = f64::from(kelvin.clamp(KELVIN_MIN, KELVIN_MAX)) / 100.0;
    let (r, g, b) = if t <= 66.0 {
        let g = (99.470_802_586_1 * t.ln() - 161.119_568_166_1).clamp(0.0, 255.0);
        let b = if t <= 19.0 {
            0.0
        } else {
            ((t - 10.0).ln() * 138.517_731_223_1 - 305.044_792_730_7).clamp(0.0, 255.0)
        };
        (255.0, g, b)
    } else {
        (
            (329.698_727_446 * (t - 60.0).powf(-0.133_204_759_2)).clamp(0.0, 255.0),
            (288.122_169_528_3 * (t - 60.0).powf(-0.075_514_849_2)).clamp(0.0, 255.0),
            255.0,
        )
    };
    [r / 255.0, g / 255.0, b / 255.0]
}

/// The matrix for night light at `kelvin` (None: off) and a brightness of `percent` (100: full).
pub fn matrix(kelvin: Option<u32>, percent: u32) -> Matrix {
    let [r, g, b] = kelvin.map_or([1.0; 3], rgb);
    let k = f64::from(percent.min(100)) / 100.0;
    [r * k, 0.0, 0.0, 0.0, g * k, 0.0, 0.0, 0.0, b * k]
}

/// Why the tint could not be taken.
#[derive(Debug)]
pub enum Error {
    /// The compositor has no hyprland-ctm-control-v1 (not Hyprland, or too old).
    Unsupported,
    /// Another client holds the colour matrix already (hyprsunset, another `kestrel tint`).
    Blocked,
    Wayland(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsupported => write!(f, "the compositor has no hyprland-ctm-control-v1"),
            Self::Blocked => write!(
                f,
                "another program (hyprsunset?) holds the compositor's colour matrix"
            ),
            Self::Wayland(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for Error {}

/// What both threads share: the manager, the outputs by their global name, the matrix.
struct Shared {
    manager: Option<HyprlandCtmControlManagerV1>,
    outputs: HashMap<u32, WlOutput>,
    matrix: Matrix,
    blocked: bool,
}

impl Shared {
    /// Every output to the matrix, in one commit.
    fn apply(&self) {
        let Some(m) = &self.manager else {
            return;
        };
        let x = self.matrix;
        for o in self.outputs.values() {
            m.set_ctm_for_output(o, x[0], x[1], x[2], x[3], x[4], x[5], x[6], x[7], x[8]);
        }
        m.commit();
    }
}

struct St {
    shared: Arc<Mutex<Shared>>,
    conn: Connection,
    registry: wl_registry::WlRegistry,
    /// Outputs announced and not bound yet, by global name (`OutputSync`).
    unbound: HashSet<u32>,
}

/// An output is bound only once a `wl_display.sync` sent after its announcement is answered,
/// and not if it was removed before: Hyprland destroys a retired output's global at once, and
/// a bind that reaches it after is a protocol error that ends the connection (the tint died
/// with the shell on a monitor flicker at wake, 2026-12-14 07:48:07). As kestrel-runtime
/// does (`wayland.rs`, `OutputSync`).
struct OutputSync {
    name: u32,
    version: u32,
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
        let mut s = st.shared.lock().unwrap_or_else(PoisonError::into_inner);
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } => match interface.as_str() {
                "hyprland_ctm_control_manager_v1" if s.manager.is_none() => {
                    s.manager = Some(reg.bind(name, version.min(2), qh, ()));
                }
                "wl_output" => {
                    st.unbound.insert(name);
                    st.conn.display().sync(qh, OutputSync { name, version });
                }
                _ => {}
            },
            wl_registry::Event::GlobalRemove { name } => {
                if st.unbound.remove(&name) {
                    return;
                }
                if let Some(o) = s.outputs.remove(&name)
                    && o.version() >= 3
                {
                    o.release();
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<WlCallback, OutputSync> for St {
    fn event(
        st: &mut Self,
        _: &WlCallback,
        event: wl_callback::Event,
        sync: &OutputSync,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let wl_callback::Event::Done { .. } = event else {
            return;
        };
        if !st.unbound.remove(&sync.name) {
            return;
        }
        let mut s = st.shared.lock().unwrap_or_else(PoisonError::into_inner);
        let o: WlOutput = st.registry.bind(sync.name, sync.version.min(3), qh, ());
        s.outputs.insert(sync.name, o);
        // A screen plugged in while tinted: tinted at once (the first ones are set by
        // `connect`, after its round trips).
        if s.manager.is_some() {
            s.apply();
            let _ = st.conn.flush();
        }
    }
}

impl Dispatch<WlOutput, ()> for St {
    fn event(
        _: &mut Self,
        _: &WlOutput,
        _: wayland_client::protocol::wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<HyprlandCtmControlManagerV1, ()> for St {
    fn event(
        st: &mut Self,
        _: &HyprlandCtmControlManagerV1,
        event: manager::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // `blocked` is the manager's only event.
        let manager::Event::Blocked = event;
        st.shared
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .blocked = true;
    }
}

/// The compositor's colour matrix, held: every output tinted until this process ends (the
/// compositor then puts identity back).
pub struct Ctm {
    conn: Connection,
    shared: Arc<Mutex<Shared>>,
}

impl Ctm {
    /// Connects to the compositor (`WAYLAND_DISPLAY`), takes its colour matrix and sets every
    /// output to `matrix`. The receiver resolves when the connection ends (the compositor quit
    /// or dropped this client).
    pub fn connect(matrix: Matrix) -> Result<(Self, tokio::sync::oneshot::Receiver<()>), Error> {
        let wl = |e: &dyn std::fmt::Display| Error::Wayland(e.to_string());
        let conn = Connection::connect_to_env().map_err(|e| wl(&e))?;
        let mut queue = conn.new_event_queue();
        let qh = queue.handle();
        let shared = Arc::new(Mutex::new(Shared {
            manager: None,
            outputs: HashMap::new(),
            matrix,
            blocked: false,
        }));
        let registry = conn.display().get_registry(&qh, ());
        let mut st = St {
            shared: shared.clone(),
            conn: conn.clone(),
            registry,
            unbound: HashSet::new(),
        };
        // The globals, then the manager's `blocked` (sent right after its bind, when another
        // client holds the matrix) and the outputs (bound once their sync is answered, which
        // comes before this second round trip's).
        queue.roundtrip(&mut st).map_err(|e| wl(&e))?;
        queue.roundtrip(&mut st).map_err(|e| wl(&e))?;
        {
            let s = shared.lock().unwrap_or_else(PoisonError::into_inner);
            if s.manager.is_none() {
                return Err(Error::Unsupported);
            }
            if s.blocked {
                return Err(Error::Blocked);
            }
            s.apply();
        }
        conn.flush().map_err(|e| wl(&e))?;
        let (tx, rx) = tokio::sync::oneshot::channel();
        std::thread::Builder::new()
            .name("kestrel-tint-wl".into())
            .spawn(move || {
                while queue.blocking_dispatch(&mut st).is_ok() {}
                let _ = tx.send(());
            })
            .map_err(|e| wl(&e))?;
        Ok((Self { conn, shared }, rx))
    }

    /// Every output to `matrix` (the compositor animates the change).
    pub fn set(&self, matrix: Matrix) {
        let mut s = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
        s.matrix = matrix;
        s.apply();
        let _ = self.conn.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn off_at_full_brightness_is_identity() {
        assert_eq!(
            matrix(None, 100),
            [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]
        );
    }

    #[test]
    fn daylight_is_nearly_white() {
        let [r, g, b] = rgb(6500);
        assert!(near(r, 1.0));
        assert!(near(g, 254.115 / 255.0), "{g}");
        assert!(near(b, 250.055 / 255.0), "{b}");
    }

    #[test]
    fn warm_light_drops_blue_then_green() {
        // At or below 1900 K the fit has no blue at all.
        let [r, g, b] = rgb(1000);
        assert!(near(r, 1.0));
        assert!(near(g, 67.92 / 255.0), "{g}");
        assert_eq!(b, 0.0);
        let [_, g4, b4] = rgb(4000);
        assert!(g4 > g && b4 > 0.0 && b4 < g4);
    }

    #[test]
    fn cool_light_drops_red() {
        let [r, g, b] = rgb(10000);
        assert!(near(r, 201.74 / 255.0), "{r}");
        assert!(g < 1.0 && g > r);
        assert_eq!(b, 1.0);
    }

    #[test]
    fn temperatures_outside_the_fit_are_clamped() {
        assert_eq!(rgb(200), rgb(KELVIN_MIN));
        assert_eq!(rgb(90_000), rgb(KELVIN_MAX));
    }

    #[test]
    fn brightness_scales_the_diagonal() {
        let [r, g, b] = rgb(4000);
        let m = matrix(Some(4000), 50);
        assert!(near(m[0], r * 0.5) && near(m[4], g * 0.5) && near(m[8], b * 0.5));
        assert!(m.iter().enumerate().all(|(i, v)| i % 4 == 0 || *v == 0.0));
        assert_eq!(matrix(None, 30)[4], 0.3);
        assert_eq!(matrix(None, 150)[0], 1.0);
    }
}
