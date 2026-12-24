//! The Wayland side: the protocol state and its handlers (smithay-client-toolkit), adapted
//! from iced_layershell's (MIT) with everything for drawing taken out: kestrel draws every
//! surface itself (`kestrel-scene`), on its own queue of this connection.

use std::collections::{HashMap, HashSet};

use calloop::LoopHandle;

use crate::cursor::CursorShape;
use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState};
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryHandler, RegistryState};
use smithay_client_toolkit::seat::keyboard::{KeyEvent, KeyboardHandler, Keysym};
use smithay_client_toolkit::seat::pointer::cursor_shape::CursorShapeManager;
use smithay_client_toolkit::reexports::protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1};
use smithay_client_toolkit::seat::pointer::{PointerEvent, PointerEventKind, PointerHandler};
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::session_lock::{
    SessionLock, SessionLockHandler, SessionLockState, SessionLockSurface,
    SessionLockSurfaceConfigure,
};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::wlr_layer::{
    LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure,
};
use smithay_client_toolkit::shell::xdg::XdgShell;
use smithay_client_toolkit::shell::xdg::window::{Window, WindowConfigure, WindowHandler};
use smithay_client_toolkit::{
    delegate_compositor, delegate_keyboard, delegate_layer, delegate_output, delegate_pointer,
    delegate_registry, delegate_seat, delegate_session_lock, delegate_xdg_shell,
    delegate_xdg_window,
};
use smithay_client_toolkit::reexports::protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;
use wayland_client::protocol::{
    wl_callback::{self, WlCallback},
    wl_keyboard::WlKeyboard, wl_output::WlOutput, wl_pointer::WlPointer, wl_seat::WlSeat,
    wl_surface::WlSurface,
};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};

use crate::event::{Event, keyboard, mouse, window};
use crate::geom::Point;
use crate::settings::{LockEvent, OutputEvent, OutputId, OutputInfo, SurfaceId};

/// What a surface is to the compositor.
pub(crate) enum Role {
    Layer(LayerSurface),
    /// An ordinary window (xdg-toplevel): moved, tiled and closed like any app's.
    Window(Window),
    /// A session lock surface, one per output while locked. Never committed without a
    /// buffer: the compositor takes that as a protocol error and drops the client (the
    /// session would then stay locked, unusable).
    Lock(SessionLockSurface),
}

impl Role {
    pub fn wl_surface(&self) -> &WlSurface {
        match self {
            Role::Layer(l) => l.wl_surface(),
            Role::Window(w) => w.wl_surface(),
            Role::Lock(l) => l.wl_surface(),
        }
    }
}

/// One surface.
pub(crate) struct Surface {
    pub id: SurfaceId,
    pub role: Role,
    /// A window's size until the compositor picks one.
    pub default_size: (u32, u32),
    /// The size of the last configure, once there was one (acknowledged by then).
    pub configured: Option<(u32, u32)>,
}

pub(crate) struct State {
    pub registry: RegistryState,
    pub compositor: CompositorState,
    pub layer_shell: Option<LayerShell>,
    pub xdg_shell: Option<XdgShell>,
    pub session_lock_state: SessionLockState,
    /// The session lock this client holds, from the request until unlocked or finished.
    pub session_lock: Option<SessionLock>,
    pub seat: SeatState,
    pub output: OutputState,
    pub cursor_shapes: Option<CursorShapeManager>,
    pub loop_handle: LoopHandle<'static, State>,

    pub surfaces: HashMap<WlSurface, Surface>,
    pub ids: HashMap<SurfaceId, WlSurface>,
    pub outputs: HashMap<WlOutput, OutputInfo>,
    next_output: u32,
    /// Outputs announced after start, by global name, not bound until a `wl_display.sync`
    /// answers (`OutputSync`).
    unbound_outputs: HashSet<u32>,

    pub keyboard: Option<WlKeyboard>,
    pub keyboard_focus: Option<SurfaceId>,
    pub modifiers: keyboard::Modifiers,
    pub pointer: Option<WlPointer>,
    pub pointer_surface: Option<SurfaceId>,
    pub cursor: Point,
    /// The pointer's image (`crate::cursor`): its shape device, the serial of the last enter
    /// (each shape request names it) and the shape last sent.
    cursor_device: Option<WpCursorShapeDeviceV1>,
    enter_serial: u32,
    cursor_shown: CursorShape,
    /// xdg-activation (`crate::activation`), when the compositor has it, and the last press its
    /// tokens are bound to.
    pub activation: Option<XdgActivationV1>,
    pub last_press: Option<crate::activation::Press>,

    // What happened since the loop last looked, in order.
    /// Input as it came, each with where the pointer was on its surface at that moment (not
    /// when the batch is read: a press followed by a move in one read landed at the move's
    /// place, and a release followed by leaving the surface lost the click).
    pub events: Vec<(SurfaceId, Event, Option<Point>)>,
    pub output_events: Vec<OutputEvent>,
    pub lock_events: Vec<LockEvent>,
    /// Surfaces configured for the first time, or resized by the compositor.
    pub configured: Vec<SurfaceId>,
    /// Surfaces the compositor or the user closed.
    pub closed: Vec<SurfaceId>,
}

impl State {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        registry: RegistryState,
        compositor: CompositorState,
        layer_shell: Option<LayerShell>,
        xdg_shell: Option<XdgShell>,
        session_lock_state: SessionLockState,
        seat: SeatState,
        output: OutputState,
        cursor_shapes: Option<CursorShapeManager>,
        loop_handle: LoopHandle<'static, State>,
    ) -> Self {
        Self {
            registry,
            compositor,
            layer_shell,
            xdg_shell,
            session_lock_state,
            session_lock: None,
            seat,
            output,
            cursor_shapes,
            loop_handle,
            surfaces: HashMap::new(),
            ids: HashMap::new(),
            outputs: HashMap::new(),
            next_output: 0,
            unbound_outputs: HashSet::new(),
            keyboard: None,
            keyboard_focus: None,
            modifiers: keyboard::Modifiers::empty(),
            pointer: None,
            pointer_surface: None,
            cursor: Point::ORIGIN,
            cursor_device: None,
            enter_serial: 0,
            cursor_shown: CursorShape::Default,
            activation: None,
            last_press: None,
            events: Vec::new(),
            output_events: Vec::new(),
            lock_events: Vec::new(),
            configured: Vec::new(),
            closed: Vec::new(),
        }
    }

    pub fn register(&mut self, id: SurfaceId, role: Role, default_size: (u32, u32)) {
        let wl = role.wl_surface().clone();
        self.surfaces.insert(
            wl.clone(),
            Surface {
                id,
                role,
                default_size,
                configured: None,
            },
        );
        self.ids.insert(id, wl);
    }

    pub fn get(&self, id: SurfaceId) -> Option<&Surface> {
        self.ids.get(&id).and_then(|wl| self.surfaces.get(wl))
    }

    fn id_of(&self, wl: &WlSurface) -> Option<SurfaceId> {
        self.surfaces.get(wl).map(|s| s.id)
    }

    /// A configure for `wl` at `size` (acknowledged already: smithay-client-toolkit acks
    /// before the handler runs): told to the app the first time and when the size changes,
    /// so its renderer takes the surface over, or follows its new size.
    fn configure(&mut self, wl: &WlSurface, size: (u32, u32)) {
        if let Some(s) = self.surfaces.get_mut(wl) {
            let size = if size.0 > 0 && size.1 > 0 {
                size
            } else {
                s.configured.unwrap_or(s.default_size)
            };
            if s.configured != Some(size) {
                s.configured = Some(size);
                self.configured.push(s.id);
            }
        }
    }
}

impl CompositorHandler for State {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: i32,
    ) {
    }
    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: wayland_client::protocol::wl_output::Transform,
    ) {
    }
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: u32) {}
    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &WlOutput,
    ) {
    }
    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &WlOutput,
    ) {
    }
}

impl LayerShellHandler for State {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        if let Some(id) = self.id_of(layer.wl_surface()) {
            self.closed.push(id);
        }
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        self.configure(layer.wl_surface(), configure.new_size);
    }
}

impl WindowHandler for State {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, w: &Window) {
        if let Some(id) = self.id_of(w.wl_surface()) {
            self.push_event(id, Event::Window(window::Event::CloseRequested));
            self.closed.push(id);
        }
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        w: &Window,
        configure: WindowConfigure,
        _: u32,
    ) {
        let size = match configure.new_size {
            (Some(w), Some(h)) => (w.get(), h.get()),
            _ => (0, 0),
        };
        self.configure(w.wl_surface(), size);
    }
}

impl SessionLockHandler for State {
    fn locked(&mut self, _: &Connection, _: &QueueHandle<Self>, _: SessionLock) {
        self.lock_events.push(LockEvent::Locked);
    }

    fn finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: SessionLock) {
        // The lock is inert now; letting it go is allowed (it is not locked).
        self.session_lock = None;
        let lock_surfaces = self
            .surfaces
            .values()
            .filter(|s| matches!(s.role, Role::Lock(_)))
            .map(|s| s.id);
        self.closed.extend(lock_surfaces.collect::<Vec<_>>());
        self.lock_events.push(LockEvent::Finished);
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: SessionLockSurface,
        configure: SessionLockSurfaceConfigure,
        _: u32,
    ) {
        self.configure(surface.wl_surface(), configure.new_size);
    }
}

impl OutputHandler for State {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output
    }

    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, output: WlOutput) {
        let id = OutputId(self.next_output);
        self.next_output += 1;
        let mut info = OutputInfo {
            id,
            name: String::new(),
            description: None,
            scale_factor: 1,
            logical_size: None,
            make: String::new(),
            model: String::new(),
        };
        fill(&mut info, &self.output, &output);
        self.output_events.push(OutputEvent::Added(info.clone()));
        self.outputs.insert(output, info);
    }

    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, output: WlOutput) {
        if let Some(info) = self.outputs.get_mut(&output) {
            fill(info, &self.output, &output);
            self.output_events
                .push(OutputEvent::InfoChanged(info.clone()));
        }
    }

    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, output: WlOutput) {
        if let Some(info) = self.outputs.remove(&output) {
            self.output_events.push(OutputEvent::Removed(info.id));
        }
    }
}

/// `info` with what the compositor said about `output`.
fn fill(info: &mut OutputInfo, state: &OutputState, output: &WlOutput) {
    if let Some(i) = state.info(output) {
        info.name = i.name.clone().unwrap_or_default();
        info.description.clone_from(&i.description);
        info.scale_factor = i.scale_factor;
        info.logical_size = i.logical_size;
        info.make.clone_from(&i.make);
        info.model.clone_from(&i.model);
    }
}

impl SeatHandler for State {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}

    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: WlSeat,
        c: Capability,
    ) {
        match c {
            Capability::Keyboard if self.keyboard.is_none() => {
                // Repeats made here, on this loop, at the rate the compositor asks for.
                self.keyboard = self
                    .seat
                    .get_keyboard_with_repeat(
                        qh,
                        &seat,
                        None,
                        self.loop_handle.clone(),
                        Box::new(|state, _, event| state.key(&event, true)),
                    )
                    // No keyboard means nothing can be typed (the launcher, a password):
                    // never silent (a keymap xkbcommon cannot compile, for one).
                    .inspect_err(|e| log::error!("the keyboard could not be set up: {e}"))
                    .ok();
            }
            Capability::Pointer if self.pointer.is_none() => {
                self.pointer = self
                    .seat
                    .get_pointer(qh, &seat)
                    .inspect_err(|e| log::error!("the pointer could not be set up: {e}"))
                    .ok();
            }
            _ => {}
        }
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: WlSeat,
        c: Capability,
    ) {
        match c {
            Capability::Keyboard => {
                if let Some(k) = self.keyboard.take()
                    && k.version() >= 3
                {
                    k.release();
                }
                self.keyboard_focus = None;
                self.modifiers = keyboard::Modifiers::empty();
            }
            Capability::Pointer => {
                if let Some(d) = self.cursor_device.take() {
                    d.destroy();
                }
                if let Some(p) = self.pointer.take()
                    && p.version() >= 3
                {
                    p.release();
                }
                self.pointer_surface = None;
            }
            _ => {}
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}
}

/// The keyboard's modifiers as the seat last said (`modifiers`), one bit set per
/// `keyboard::Modifiers` flag.
static MODIFIERS: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// The modifiers held now, as the seat last said (`wl_keyboard.modifiers`): what a click or a
/// key means with Ctrl, Shift or Alt is read here at that moment, from the seat itself. A copy
/// kept by a surface from the modifier events it is sent goes stale as soon as those events
/// go elsewhere (the file picker's, once panels were drawn on the bar's surface: Ctrl- and
/// Shift-clicks and Alt+arrows did nothing, 2026-12-16).
pub fn modifiers() -> keyboard::Modifiers {
    keyboard::Modifiers::from_bits(MODIFIERS.load(std::sync::atomic::Ordering::Relaxed))
}

/// One of this process's layer surfaces has the keyboard (`layer_holds_keyboard`).
static KEYBOARD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether one of this process's layer surfaces (a bar, a panel; not a window) has the
/// keyboard now, between its `wl_keyboard.enter` and `wl_keyboard.leave`: while one holds it,
/// the compositor focuses no window (Hyprland refuses a window's focus while a layer has the
/// keyboard exclusively).
pub fn layer_holds_keyboard() -> bool {
    KEYBOARD.load(std::sync::atomic::Ordering::Relaxed)
}

/// When the newest key or button press happened (`last_press`).
static LAST_PRESS: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

/// Notes a press at the compositor's `time` (`wl_keyboard.key`, `wl_pointer.button`:
/// milliseconds; Hyprland's, as wlroots' and libinput's, are CLOCK_MONOTONIC, this process's
/// `Instant` clock) as an `Instant`. A time that does not fit (another clock, or older than a
/// few seconds) is not kept.
fn pressed_at(time: u32) {
    let ts = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    let now_ms = (ts.tv_sec as u64 * 1000 + ts.tv_nsec as u64 / 1_000_000) as u32;
    let ago = now_ms.wrapping_sub(time);
    let at = (ago < 5_000)
        .then(|| {
            std::time::Instant::now().checked_sub(std::time::Duration::from_millis(ago.into()))
        })
        .flatten();
    if let Ok(mut l) = LAST_PRESS.lock() {
        *l = at;
    }
}

/// When the newest key or button press on one of this app's surfaces happened, by the
/// compositor's own time on it (none: it gave none this process's clock can read). For
/// measuring an input to the screen (the shell's `latency`).
pub fn last_press() -> Option<std::time::Instant> {
    LAST_PRESS.lock().ok().and_then(|l| *l)
}

impl State {
    /// Queues `e` for surface `id` with where the pointer is on it now (`events`).
    fn push_event(&mut self, id: SurfaceId, e: Event) {
        let at = (self.pointer_surface == Some(id)).then_some(self.cursor);
        self.events.push((id, e, at));
    }

    /// A key or button press with `serial` on `surface`: what an activation token is bound to
    /// (`crate::activation`).
    fn pressed(&mut self, serial: u32, surface: Option<SurfaceId>) {
        if let Some(surface) = surface {
            self.last_press = Some(crate::activation::Press {
                serial,
                surface,
                at: std::time::Instant::now(),
            });
        }
    }

    fn key(&mut self, event: &KeyEvent, repeat: bool) {
        if let Some(id) = self.keyboard_focus {
            // A repeat comes from the loop's own timer: no time of the compositor's.
            if !repeat {
                pressed_at(event.time);
            }
            let text = event
                .utf8
                .clone()
                .filter(|s| !s.is_empty() && !s.chars().any(char::is_control));
            self.push_event(
                id,
                Event::Keyboard(keyboard::Event::KeyPressed {
                    key: key_of(event.keysym),
                    modifiers: self.modifiers,
                    text,
                    repeat,
                }),
            );
        }
    }
}

impl KeyboardHandler for State {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        surface: &WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
        self.keyboard_focus = self.id_of(surface);
        let layer = self
            .surfaces
            .get(surface)
            .is_some_and(|s| matches!(s.role, Role::Layer(_)));
        KEYBOARD.store(layer, std::sync::atomic::Ordering::Relaxed);
        if let Some(id) = self.keyboard_focus {
            self.push_event(id, Event::Keyboard(keyboard::Event::Entered));
        }
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: &WlSurface,
        _: u32,
    ) {
        KEYBOARD.store(false, std::sync::atomic::Ordering::Relaxed);
        if let Some(id) = self.keyboard_focus.take() {
            self.push_event(id, Event::Keyboard(keyboard::Event::Left));
        }
    }

    fn press_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        serial: u32,
        event: KeyEvent,
    ) {
        self.pressed(serial, self.keyboard_focus);
        self.key(&event, false);
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        if let Some(id) = self.keyboard_focus {
            self.push_event(
                id,
                Event::Keyboard(keyboard::Event::KeyReleased {
                    key: key_of(event.keysym),
                    modifiers: self.modifiers,
                }),
            );
        }
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        m: smithay_client_toolkit::seat::keyboard::Modifiers,
        _: smithay_client_toolkit::seat::keyboard::RawModifiers,
        _: u32,
    ) {
        use keyboard::Modifiers as M;
        let mut ours = M::empty();
        for (on, bit) in [
            (m.shift, M::SHIFT),
            (m.ctrl, M::CTRL),
            (m.alt, M::ALT),
            (m.logo, M::LOGO),
            (m.caps_lock, M::CAPS_LOCK),
        ] {
            if on {
                ours |= bit;
            }
        }
        self.modifiers = ours;
        MODIFIERS.store(ours.bits(), std::sync::atomic::Ordering::Relaxed);
        if let Some(id) = self.keyboard_focus {
            self.push_event(id, Event::Keyboard(keyboard::Event::ModifiersChanged(ours)));
        }
    }

    // Repeats come from the loop's own timer (`get_keyboard_with_repeat`); the compositor's
    // would be duplicates.
    fn repeat_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        _: KeyEvent,
    ) {
    }
}

impl PointerHandler for State {
    #[allow(clippy::cast_possible_truncation)]
    fn pointer_frame(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        pointer: &WlPointer,
        events: &[PointerEvent],
    ) {
        for e in events {
            let Some(id) = self.id_of(&e.surface) else {
                continue;
            };
            let at = Point::new(e.position.0 as f32, e.position.1 as f32);
            let event = match e.kind {
                PointerEventKind::Enter { serial } => {
                    // Wayland wants the pointer's image set on every enter: the plain arrow
                    // (left unset, the pointer could be invisible over a surface), until the
                    // app asks for another one over what the pointer is on.
                    if self.cursor_device.is_none() {
                        self.cursor_device = self
                            .cursor_shapes
                            .as_ref()
                            .map(|m| m.get_shape_device(pointer, qh));
                    }
                    self.enter_serial = serial;
                    crate::cursor::entered();
                    if let Some(d) = &self.cursor_device {
                        d.set_shape(serial, shape_of(CursorShape::Default));
                    }
                    self.cursor_shown = CursorShape::Default;
                    self.pointer_surface = Some(id);
                    self.cursor = at;
                    mouse::Event::CursorEntered
                }
                PointerEventKind::Leave { .. } => {
                    if self.pointer_surface == Some(id) {
                        self.pointer_surface = None;
                    }
                    mouse::Event::CursorLeft
                }
                PointerEventKind::Motion { .. } => {
                    self.cursor = at;
                    mouse::Event::CursorMoved { position: at }
                }
                PointerEventKind::Press {
                    button,
                    time,
                    serial,
                } => {
                    pressed_at(time);
                    self.pressed(serial, Some(id));
                    mouse::Event::ButtonPressed(button_of(button))
                }
                PointerEventKind::Release { button, .. } => {
                    mouse::Event::ButtonReleased(button_of(button))
                }
                PointerEventKind::Axis {
                    horizontal,
                    vertical,
                    ..
                } => {
                    // Wayland's axis values are the content's direction (positive y scrolls
                    // down); a scroll delta is the other way round. The compositor has applied
                    // natural scrolling already.
                    let delta = if horizontal.value120 != 0 || vertical.value120 != 0 {
                        mouse::ScrollDelta::Lines {
                            x: -horizontal.value120 as f32 / 120.0,
                            y: -vertical.value120 as f32 / 120.0,
                        }
                    } else if horizontal.discrete != 0 || vertical.discrete != 0 {
                        mouse::ScrollDelta::Lines {
                            x: -horizontal.discrete as f32,
                            y: -vertical.discrete as f32,
                        }
                    } else {
                        mouse::ScrollDelta::Pixels {
                            x: -horizontal.absolute as f32,
                            y: -vertical.absolute as f32,
                        }
                    };
                    mouse::Event::WheelScrolled { delta }
                }
            };
            self.push_event(id, Event::Mouse(event));
        }
    }
}

impl State {
    /// Sends the pointer image the app asked for, when it differs from the one shown.
    pub fn apply_cursor(&mut self) {
        let wanted = crate::cursor::wanted();
        if self.pointer_surface.is_none() || wanted == self.cursor_shown {
            return;
        }
        if wanted == CursorShape::Hidden {
            if let Some(p) = &self.pointer {
                p.set_cursor(self.enter_serial, None, 0, 0);
                self.cursor_shown = wanted;
            }
            return;
        }
        if let Some(d) = &self.cursor_device {
            d.set_shape(self.enter_serial, shape_of(wanted));
            self.cursor_shown = wanted;
        }
    }
}

fn shape_of(s: CursorShape) -> Shape {
    match s {
        CursorShape::Default => Shape::Default,
        CursorShape::Text => Shape::Text,
        CursorShape::Crosshair => Shape::Crosshair,
        CursorShape::Hidden => Shape::Default,
    }
}

#[allow(clippy::cast_possible_truncation)]
fn button_of(b: u32) -> mouse::Button {
    match b {
        0x110 => mouse::Button::Left,
        0x111 => mouse::Button::Right,
        0x112 => mouse::Button::Middle,
        other => mouse::Button::Other(other as u16),
    }
}

/// A key from its keysym: before modifiers (Ctrl+C is `Character("c")`).
fn key_of(keysym: Keysym) -> keyboard::Key {
    use keyboard::Key;
    use keyboard::key::Named as N;
    let raw = keysym.raw();
    let named = match raw {
        0xff08 => N::Backspace,
        0xff09 | 0xfe20 => N::Tab,
        0xff0d | 0xff8d => N::Enter,
        0xff1b => N::Escape,
        0xffff => N::Delete,
        0xff50 => N::Home,
        0xff51 => N::ArrowLeft,
        0xff52 => N::ArrowUp,
        0xff53 => N::ArrowRight,
        0xff54 => N::ArrowDown,
        0xff55 => N::PageUp,
        0xff56 => N::PageDown,
        0xff57 => N::End,
        0xffe1 | 0xffe2 => N::Shift,
        0xffe3 | 0xffe4 => N::Control,
        0xffe5 => N::CapsLock,
        0xffe7 | 0xffe8 | 0xffeb | 0xffec => N::Super,
        0xffe9 | 0xffea => N::Alt,
        0xff63 => N::Insert,
        0x0020 => N::Space,
        0xffbe => N::F1,
        0xffbf => N::F2,
        0xffc0 => N::F3,
        0xffc1 => N::F4,
        0xffc2 => N::F5,
        0xffc3 => N::F6,
        0xffc4 => N::F7,
        0xffc5 => N::F8,
        0xffc6 => N::F9,
        0xffc7 => N::F10,
        0xffc8 => N::F11,
        0xffc9 => N::F12,
        0x1008_ff11 => N::AudioVolumeDown,
        0x1008_ff12 => N::AudioVolumeMute,
        0x1008_ff13 => N::AudioVolumeUp,
        0x1008_ff14 => N::MediaPlayPause,
        0x1008_ff15 => N::MediaStop,
        0x1008_ff16 => N::MediaTrackPrevious,
        0x1008_ff17 => N::MediaTrackNext,
        0xff61 => N::PrintScreen,
        0xff13 => N::Pause,
        0xff14 => N::ScrollLock,
        0xff67 => N::ContextMenu,
        0xff7f => N::NumLock,
        // Printable ASCII is itself; other characters from the keysym's own Unicode.
        0x21..=0x7e => return Key::Character(char::from(raw as u8).to_string()),
        _ => {
            return keysym
                .key_char()
                .filter(|c| !c.is_control())
                .map_or(Key::Unidentified, |c| Key::Character(c.to_string()));
        }
    };
    Key::Named(named)
}

/// An output announced after start (a screen plugged in or woken), bound only once the
/// compositor has answered a `wl_display.sync` sent after its announcement, and not at all if
/// it was removed before that answer. Hyprland destroys a retired output's global at once
/// (`retireOutputGlobal`, no `wl_fixes`), and a bind that reaches it after that is a protocol
/// error that ends the client: on a monitor flicker at wake (2026-12-14 07:48:07) the shell,
/// the tint, the prompts, the portal and an app all died in the same millisecond, each with
/// a bind in flight. The answer comes after every event sent before it, so an output gone by
/// then is never bound; the window left is the round trip after the answer, which only the
/// compositor can close (wlroots keeps a removed global 5 s). winit PR #4867 does the same.
/// The outputs there at start are bound with the first round trip (`OutputState::new`).
pub(crate) struct OutputSync(u32);

impl ProvidesRegistryState for State {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }

    fn runtime_add_global(
        &mut self,
        conn: &Connection,
        qh: &QueueHandle<Self>,
        name: u32,
        interface: &str,
        version: u32,
    ) {
        if interface == "wl_output" {
            self.unbound_outputs.insert(name);
            conn.display().sync(qh, OutputSync(name));
            return;
        }
        <SeatState as RegistryHandler<Self>>::new_global(self, conn, qh, name, interface, version);
    }

    fn runtime_remove_global(
        &mut self,
        conn: &Connection,
        qh: &QueueHandle<Self>,
        name: u32,
        interface: &str,
    ) {
        // Gone before it was bound: nothing of it exists here (SCTK's output state would
        // panic on a removal of an output it never had).
        if interface == "wl_output" && self.unbound_outputs.remove(&name) {
            return;
        }
        <OutputState as RegistryHandler<Self>>::remove_global(self, conn, qh, name, interface);
        <SeatState as RegistryHandler<Self>>::remove_global(self, conn, qh, name, interface);
    }
}

impl Dispatch<WlCallback, OutputSync> for State {
    fn event(
        state: &mut Self,
        _: &WlCallback,
        event: wl_callback::Event,
        sync: &OutputSync,
        conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        // Still announced: bound now (its `new_output` follows its first `done`).
        if let wl_callback::Event::Done { .. } = event
            && state.unbound_outputs.remove(&sync.0)
        {
            <OutputState as RegistryHandler<Self>>::new_global(
                state,
                conn,
                qh,
                sync.0,
                "wl_output",
                0,
            );
        }
    }
}

delegate_compositor!(State);
delegate_layer!(State);
delegate_xdg_shell!(State);
delegate_xdg_window!(State);
delegate_session_lock!(State);
delegate_output!(State);
delegate_seat!(State);
delegate_keyboard!(State);
delegate_pointer!(State);
delegate_registry!(State);
smithay_client_toolkit::delegate_subcompositor!(State);
