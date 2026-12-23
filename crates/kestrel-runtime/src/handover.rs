//! Surfaces handed to the app's renderer. Its render threads draw and commit them on their own
//! queue of this connection; the loop still makes, configures and closes them. Updates run on
//! the loop's thread, so a thread-local table is enough.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use smithay_client_toolkit::reexports::protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::ZwlrLayerSurfaceV1;
use smithay_client_toolkit::subcompositor::SubcompositorState;
use wayland_client::protocol::wl_subsurface::WlSubsurface;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, QueueHandle};

use crate::wayland::State;

use crate::settings::SurfaceId;

struct Known {
    surface: WlSurface,
    /// The last configure's size (acknowledged by then); no buffer may come before one.
    configured: Option<(u32, u32)>,
    /// Taken over by the app's renderer: from then on it alone commits the surface.
    taken: bool,
    /// Never committed without a buffer (a lock surface: that would be a protocol error).
    lock: bool,
    /// Held by the renderer it was handed to (`Lease`).
    lease: Option<Arc<()>>,
    /// Its layer-shell role, for a layer surface (`Placer`).
    layer: Option<ZwlrLayerSurfaceV1>,
}

/// Sets a handed-over layer surface's size and margins (top, right, bottom, left) without
/// committing them: its renderer sets them just before the commit that shows the picture made
/// for that place, so the place and the picture reach the screen together (a move set by the
/// loop's own commit showed the old picture at the new place, or the new one at the old place,
/// for a frame).
pub struct Placer(ZwlrLayerSurfaceV1);

impl Placer {
    pub fn place(&self, size: (u32, u32), margin: (i32, i32, i32, i32)) {
        self.0.set_size(size.0, size.1);
        self.0.set_margin(margin.0, margin.1, margin.2, margin.3);
    }
}

/// A handed-over surface's lease: while the renderer holds it, the loop does not destroy the
/// surface, even once closed; it is destroyed when the last holder lets go. A GPU driver keeps
/// raw pointers to the surface (Mesa's `wl_egl_window`), and a surface destroyed under a render
/// thread still drawing it is a use-after-free in libwayland (with shared-memory buffers it was
/// only a request on a dead object).
/// Its last holder letting go wakes the loop, which destroys the closed surface then: a
/// renderer often ends on a thread of its own after the surface was closed, and the loop,
/// waiting for events, would otherwise leave the surface mapped (holding its input region and
/// keyboard) until something else woke it.
pub struct Lease(Option<Arc<()>>);

impl Clone for Lease {
    fn clone(&self) -> Self {
        Lease(self.0.clone())
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        drop(self.0.take());
        if let Some(p) = LOOP_PING.get() {
            p.ping();
        }
    }
}

/// Wakes the loop from any thread (set once the loop starts).
pub(crate) static LOOP_PING: std::sync::OnceLock<calloop::ping::Ping> = std::sync::OnceLock::new();

thread_local! {
    static CONN: RefCell<Option<Connection>> = const { RefCell::new(None) };
    /// What makes surfaces under others (`hand_over_below`), when the compositor has it.
    static BELOW: RefCell<Option<(SubcompositorState, QueueHandle<State>)>> =
        const { RefCell::new(None) };
    static SURFACES: RefCell<HashMap<SurfaceId, Known>> = RefCell::new(HashMap::new());
    /// How each taken surface's owner commits it (`set_committer`).
    static COMMITTERS: RefCell<HashMap<SurfaceId, Box<dyn Fn()>>> = RefCell::new(HashMap::new());
    /// Taken surfaces with a property change waiting for their owner to register.
    static WAITING: RefCell<Vec<SurfaceId>> = const { RefCell::new(Vec::new()) };
}

/// A surface for the app's renderer: the connection, the `wl_surface` and its size.
pub struct Handover {
    pub conn: Connection,
    pub surface: WlSurface,
    pub size: (u32, u32),
    /// Keep it for as long as the surface is drawn ([`Lease`]).
    pub lease: Lease,
    /// A layer surface's place, set by its renderer ([`Placer`]).
    pub placer: Option<Placer>,
}

pub(crate) fn connected(conn: &Connection) {
    CONN.with(|c| *c.borrow_mut() = Some(conn.clone()));
}

pub(crate) fn subcompositor(sub: SubcompositorState, qh: QueueHandle<State>) {
    BELOW.with(|b| *b.borrow_mut() = Some((sub, qh)));
}

/// A surface under another (`hand_over_below`): a subsurface placed below its parent, at its
/// top-left corner, committing on its own (desynchronised: its pictures never wait for the
/// parent's). Dropped, the subsurface and its surface are destroyed: drop it only once its
/// renderer has stopped drawing it.
pub struct Below {
    subsurface: WlSubsurface,
    surface: WlSurface,
}

impl Drop for Below {
    fn drop(&mut self) {
        self.subsurface.destroy();
        self.surface.destroy();
        if let Some(c) = CONN.with(|c| c.borrow().clone()) {
            let _ = c.flush();
        }
    }
}

/// A surface for the app's renderer under surface `parent`, as large as it: what `parent`
/// draws lies over it, and its input stays `parent`'s (the parent is on top). For a picture
/// that moves on its own under a surface drawn by another thread: a live wallpaper under the
/// lock screen. `None` before `parent` is configured, or when the compositor has no
/// subsurfaces. Call from an update.
#[must_use]
pub fn hand_over_below(parent: SurfaceId) -> Option<(Handover, Below)> {
    let conn = CONN.with(|c| c.borrow().clone())?;
    let (above, size) = SURFACES.with(|s| {
        let s = s.borrow();
        let k = s.get(&parent)?;
        let size = k.configured.filter(|&(w, h)| w > 0 && h > 0)?;
        Some((k.surface.clone(), size))
    })?;
    let (subsurface, surface) = BELOW.with(|b| {
        let b = b.borrow();
        let (sub, qh) = b.as_ref()?;
        Some(sub.create_subsurface(above.clone(), qh))
    })?;
    subsurface.set_position(0, 0);
    subsurface.place_below(&above);
    subsurface.set_desync();
    let _ = conn.flush();
    Some((
        Handover {
            conn,
            surface: surface.clone(),
            size,
            lease: Lease(None),
            placer: None,
        },
        Below {
            subsurface,
            surface,
        },
    ))
}

pub(crate) fn created(
    id: SurfaceId,
    surface: &WlSurface,
    lock: bool,
    layer: Option<ZwlrLayerSurfaceV1>,
) {
    SURFACES.with(|s| {
        s.borrow_mut().insert(
            id,
            Known {
                surface: surface.clone(),
                configured: None,
                taken: false,
                lock,
                lease: None,
                layer,
            },
        )
    });
}

pub(crate) fn configured(id: SurfaceId, size: (u32, u32)) {
    SURFACES.with(|s| {
        if let Some(k) = s.borrow_mut().get_mut(&id) {
            k.configured = Some(size);
        }
    });
}

/// Surface `id` is closed: forgotten here. Returns its lease when a renderer still holds it
/// (the surface must then outlive the renderer: [`Lease`]).
pub(crate) fn closed(id: SurfaceId) -> Option<Arc<()>> {
    let known = SURFACES.with(|s| s.borrow_mut().remove(&id));
    COMMITTERS.with(|c| c.borrow_mut().remove(&id));
    WAITING.with(|w| w.borrow_mut().retain(|x| *x != id));
    known
        .and_then(|k| k.lease)
        .filter(|l| Arc::strong_count(l) > 1)
}

/// The loop's Wayland connection (from the app's `boot` on): for a renderer to prepare what it
/// needs before its first surface. Call from an update or `boot`.
#[must_use]
pub fn connection() -> Option<Connection> {
    CONN.with(|c| c.borrow().clone())
}

/// Surface `id` for the app's renderer, once the compositor has configured it (`None` before,
/// or once it is gone). From then on the loop never commits it: its renderer does. Call from
/// an update.
#[must_use]
pub fn hand_over(id: SurfaceId) -> Option<Handover> {
    let conn = CONN.with(|c| c.borrow().clone())?;
    SURFACES.with(|s| {
        let mut s = s.borrow_mut();
        let k = s.get_mut(&id)?;
        let size = k.configured.filter(|&(w, h)| w > 0 && h > 0)?;
        k.taken = true;
        let lease = k.lease.get_or_insert_with(|| Arc::new(())).clone();
        Some(Handover {
            conn,
            surface: k.surface.clone(),
            size,
            lease: Lease(Some(lease)),
            placer: k.layer.clone().map(Placer),
        })
    })
}

/// How surface `id`'s new owner commits it: a property set on it later (input region, size,
/// keyboard...) calls it at once, so the change reaches the screen without waiting for the
/// owner's next frame. A change made before it registered is committed now.
pub fn set_committer(id: SurfaceId, commit: impl Fn() + 'static) {
    let waiting = WAITING.with(|w| {
        let mut w = w.borrow_mut();
        let had = w.contains(&id);
        w.retain(|x| *x != id);
        had
    });
    if waiting {
        commit();
    }
    COMMITTERS.with(|c| c.borrow_mut().insert(id, Box::new(commit)));
}

/// The size of surface `id`'s last configure (a taken surface the compositor resized).
#[must_use]
pub fn configured_size(id: SurfaceId) -> Option<(u32, u32)> {
    SURFACES.with(|s| s.borrow().get(&id).and_then(|k| k.configured))
}

/// Commits surface `id` after a property change. A taken surface is committed by its owner
/// (its pending state is the surface's, not a thread's: the owner's commit carries it), now
/// or when it registers; a lock surface only ever with its buffer.
pub(crate) fn commit(id: SurfaceId) {
    let (surface, taken, lock) = match SURFACES.with(|s| {
        s.borrow()
            .get(&id)
            .map(|k| (k.surface.clone(), k.taken, k.lock))
    }) {
        Some(k) => k,
        None => return,
    };
    if lock {
        return;
    }
    if !taken {
        surface.commit();
        return;
    }
    if COMMITTERS.with(|c| c.borrow().get(&id).map(|f| f()).is_some()) {
        return;
    }
    WAITING.with(|w| {
        let mut w = w.borrow_mut();
        if !w.contains(&id) {
            w.push(id);
        }
    });
}
