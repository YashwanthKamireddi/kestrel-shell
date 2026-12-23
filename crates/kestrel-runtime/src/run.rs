//! The loop: Wayland events and task results in, one message at a time through the app's
//! update, the changes it asks for out. Each turn of the loop handles every message waiting,
//! then lets the app bring what it shows up to date once (`Application::on_sync`), not once per
//! message: Zed's GPUI marks a window dirty on `notify` and draws it once per frame, Mutter and
//! Android's Choreographer run one layout and paint per frame whatever arrived before it.

use std::collections::{HashMap, VecDeque};
use std::sync::mpsc;
use std::task::{Context, Poll};

use calloop::EventLoop;
use calloop_wayland_source::WaylandSource;
use futures::StreamExt;
use smithay_client_toolkit::compositor::{CompositorState, Region};
use smithay_client_toolkit::output::OutputState;
use smithay_client_toolkit::registry::RegistryState;
use smithay_client_toolkit::seat::SeatState;
use smithay_client_toolkit::seat::pointer::cursor_shape::CursorShapeManager;
use smithay_client_toolkit::session_lock::SessionLockState;
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::wlr_layer::LayerShell;
use smithay_client_toolkit::shell::xdg::XdgShell;
use smithay_client_toolkit::shell::xdg::window::WindowDecorations;
use wayland_client::globals::registry_queue_init;
use wayland_client::{Connection, QueueHandle};

use crate::event::Event;
use crate::geom::Point;
use crate::handover;
use crate::settings::{Layer, LayerShellSettings, LockEvent, OutputEvent, SurfaceId};
use crate::subscription::Subscription;
use crate::task::{Command, Job, Task};
use crate::wayland::{Role, State};

/// Why the loop could not start or stopped.
#[derive(Debug)]
pub struct Error(String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

fn err(what: &str, e: impl std::fmt::Display) -> Error {
    Error(format!("{what}: {e}"))
}

type Boot<S, M> = Box<dyn FnOnce() -> (S, Task<M>)>;
type Update<S, M> = Box<dyn Fn(&mut S, M) -> Task<M>>;
type SyncHook<S, M> = Box<dyn Fn(&mut S) -> Task<M>>;

/// How many times one turn syncs at most: a sync whose work queues messages (a view that
/// moved under the pointer) is followed by their handling and another sync in the same turn,
/// but never forever: what is left waits for the next turn, after the compositor was heard.
const SYNCS_PER_TURN: usize = 16;

/// An app for the loop: its boot, update and what it hears.
#[allow(clippy::type_complexity)]
pub struct Application<S, M> {
    boot: Boot<S, M>,
    update: Update<S, M>,
    sync: Option<SyncHook<S, M>>,
    subscription: Option<Box<dyn Fn(&S) -> Subscription<M>>>,
    input: Option<Box<dyn Fn(SurfaceId, Event, Option<Point>) -> M>>,
    configured: Option<Box<dyn Fn(SurfaceId) -> M>>,
    output: Option<Box<dyn Fn(OutputEvent) -> M>>,
    lock: Option<Box<dyn Fn(LockEvent) -> M>>,
    /// The async runtime's worker threads (`workers`).
    workers: usize,
    /// Run once on each worker thread (`on_worker_start`).
    worker_start: Option<fn()>,
}

/// The async runtime's worker threads unless the app says (`Application::workers`). Its work
/// is waiting: sockets, D-Bus, timers, each task running for microseconds between waits.
/// Anything that blocks goes to tokio's blocking pool (`spawn_blocking`), whose threads are
/// made on demand and end after 10 s idle, apart from the workers. tokio's default, one
/// worker per CPU thread, kept 12 threads parked in each process all day (the 2026-11-30
/// audit, finding 6); two leave one free while another task runs long.
const WORKERS: usize = 2;

/// An app: `boot` makes its state (and its first work), `update` handles each message.
pub fn application<S: 'static, M: Send + 'static>(
    boot: impl FnOnce() -> (S, Task<M>) + 'static,
    update: impl Fn(&mut S, M) -> Task<M> + 'static,
) -> Application<S, M> {
    Application {
        boot: Box::new(boot),
        update: Box::new(update),
        sync: None,
        subscription: None,
        input: None,
        configured: None,
        output: None,
        lock: None,
        workers: WORKERS,
        worker_start: None,
    }
}

impl<S: 'static, M: Send + 'static> Application<S, M> {
    /// After the messages of one turn of the loop are handled, every one: the app brings what
    /// it shows up to date, once (its views built and committed for the surfaces those messages
    /// changed). Its work joins the turn: messages it queues are handled, then it runs again.
    /// Without it, the app's update does everything itself.
    #[must_use]
    pub fn on_sync(mut self, f: impl Fn(&mut S) -> Task<M> + 'static) -> Self {
        self.sync = Some(Box::new(f));
        self
    }

    /// What it listens to, asked again after every turn that handled a message.
    #[must_use]
    pub fn subscription(mut self, f: impl Fn(&S) -> Subscription<M> + 'static) -> Self {
        self.subscription = Some(Box::new(f));
        self
    }

    /// Input on one of its surfaces: the event, and the pointer's place on that surface while
    /// it is over it (logical pixels).
    #[must_use]
    pub fn on_input(mut self, f: impl Fn(SurfaceId, Event, Option<Point>) -> M + 'static) -> Self {
        self.input = Some(Box::new(f));
        self
    }

    /// A surface configured for the first time, or resized by the compositor: its renderer
    /// takes it over ([`crate::hand_over`]) or follows its size.
    #[must_use]
    pub fn on_configured(mut self, f: impl Fn(SurfaceId) -> M + 'static) -> Self {
        self.configured = Some(Box::new(f));
        self
    }

    /// Outputs connected, changed and gone (those there at the start come first of all).
    #[must_use]
    pub fn on_output(mut self, f: impl Fn(OutputEvent) -> M + 'static) -> Self {
        self.output = Some(Box::new(f));
        self
    }

    /// The session lock's answers ([`crate::task::lock_session`]).
    #[must_use]
    pub fn on_lock(mut self, f: impl Fn(LockEvent) -> M + 'static) -> Self {
        self.lock = Some(Box::new(f));
        self
    }

    /// The async runtime's worker threads (at least one; [`WORKERS`] unless set): a process
    /// whose tasks are few and short (the prompt's agents) needs one.
    #[must_use]
    pub fn workers(mut self, n: usize) -> Self {
        self.workers = n.max(1);
        self
    }

    /// Runs `f` once on each of the async runtime's worker threads, before its first wait,
    /// and on none of the blocking pool's (the shell raises its workers' priority there: they
    /// read the IPC socket, Hyprland's events and every bus, the input path; the blocking pool
    /// decodes and reads files, which can wait). tokio's `on_thread_start` runs on both kinds
    /// alike; its park hook runs on workers only (the blocking pool's threads wait on a
    /// condition variable of their own), so `f` runs at a worker's first park: one
    /// thread-local check per park after that.
    #[must_use]
    pub fn on_worker_start(mut self, f: fn()) -> Self {
        self.worker_start = Some(f);
        self
    }

    /// Runs until the app asks to exit ([`crate::task::exit`]) or the connection ends.
    ///
    /// # Errors
    /// No Wayland connection, or the compositor lacks what a shell needs.
    pub fn run(self) -> Result<(), Error> {
        Loop::start(self)?.run()
    }
}

/// The loop's own state.
struct Loop<S, M> {
    app: Application<S, M>,
    state: S,
    wl: State,
    events: EventLoop<'static, State>,
    conn: Connection,
    qh: QueueHandle<State>,
    _rt: tokio::runtime::Runtime,
    tx: mpsc::Sender<M>,
    rx: mpsc::Receiver<M>,
    ping: calloop::ping::Ping,
    /// The subscriptions running, by identity.
    running: HashMap<u64, tokio::task::JoinHandle<()>>,
    queue: VecDeque<M>,
    exit: bool,
    /// Closed surfaces whose renderer still holds their lease (`handover::Lease`): destroyed
    /// once it lets go.
    parked: Vec<(std::sync::Arc<()>, crate::wayland::Surface)>,
}

impl<S: 'static, M: Send + 'static> Loop<S, M> {
    fn start(mut app: Application<S, M>) -> Result<Self, Error> {
        let conn = Connection::connect_to_env().map_err(|e| err("no Wayland connection", e))?;
        handover::connected(&conn);
        let (globals, queue) =
            registry_queue_init::<State>(&conn).map_err(|e| err("Wayland globals", e))?;
        let qh = queue.handle();
        let events: EventLoop<'static, State> =
            EventLoop::try_new().map_err(|e| err("event loop", e))?;
        let mut wl = State::new(
            RegistryState::new(&globals),
            CompositorState::bind(&globals, &qh).map_err(|e| err("wl_compositor", e))?,
            // Missing, what needs them says so when asked for (a layer or a window refused);
            // said here too, at once.
            LayerShell::bind(&globals, &qh)
                .inspect_err(|e| log::error!("the compositor has no zwlr_layer_shell_v1: {e}"))
                .ok(),
            XdgShell::bind(&globals, &qh)
                .inspect_err(|e| log::error!("the compositor has no xdg_wm_base: {e}"))
                .ok(),
            SessionLockState::new(&globals, &qh),
            SeatState::new(&globals, &qh),
            OutputState::new(&globals, &qh),
            // Without it the pointer's image is never set over kestrel's surfaces.
            CursorShapeManager::bind(&globals, &qh)
                .inspect_err(|e| {
                    log::error!("the compositor has no wp_cursor_shape_manager_v1: {e}")
                })
                .ok(),
            events.handle(),
        );
        // Activation tokens for the apps it starts (`crate::activation`); without it they are
        // started with none, and their windows cannot take the focus by asking.
        wl.activation = globals
            .bind(&qh, 1..=1, ())
            .inspect_err(|e| log::warn!("the compositor has no xdg_activation_v1: {e}"))
            .ok();
        match smithay_client_toolkit::subcompositor::SubcompositorState::bind(
            wl.compositor.wl_compositor().clone(),
            &globals,
            &qh,
        ) {
            Ok(sub) => handover::subcompositor(sub, qh.clone()),
            Err(e) => log::warn!("no wl_subcompositor: {e}"),
        }
        // The outputs and the seat, before the app starts: it hears of every output first.
        let mut queue = queue;
        queue
            .roundtrip(&mut wl)
            .map_err(|e| err("Wayland roundtrip", e))?;
        WaylandSource::new(conn.clone(), queue)
            .insert(events.handle())
            .map_err(|e| err("Wayland source", e))?;
        let (ping, ping_source) = calloop::ping::make_ping().map_err(|e| err("ping", e))?;
        let _ = handover::LOOP_PING.set(ping.clone());
        events
            .handle()
            .insert_source(ping_source, |(), (), _| {})
            .map_err(|e| err("ping source", e))?;
        // Tokens asked for from any thread (`activation::token`), asked of the compositor on
        // this loop, which owns the connection's state.
        let (ask, asked) = calloop::channel::channel::<crate::activation::Reply>();
        let token_qh = qh.clone();
        events
            .handle()
            .insert_source(asked, move |e, (), wl: &mut State| {
                if let calloop::channel::Event::Msg(reply) = e {
                    wl.ask_token(&token_qh, reply);
                }
            })
            .map_err(|e| err("activation source", e.error))?;
        let _ = crate::activation::ASK.set(std::sync::Mutex::new(ask));
        // The one async runtime: tasks, subscriptions and the app's own spawns (its update
        // runs inside it, so `tokio::spawn` works there).
        // Multi-threaded, not `current_thread`: this loop's thread waits on Wayland, not on
        // tokio, so the runtime needs threads of its own to drive its tasks.
        let mut builder = tokio::runtime::Builder::new_multi_thread();
        builder.worker_threads(app.workers).enable_all();
        if let Some(f) = app.worker_start {
            builder.on_thread_park(move || {
                thread_local! {
                    static DONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
                }
                if !DONE.replace(true) {
                    f();
                }
            });
        }
        let rt = builder.build().map_err(|e| err("tokio", e))?;
        let (tx, rx) = mpsc::channel();
        let guard = rt.enter();
        let boot = std::mem::replace(&mut app.boot, Box::new(|| unreachable!()));
        let (state, task) = boot();
        drop(guard);
        let mut l = Self {
            app,
            state,
            wl,
            events,
            conn,
            qh,
            _rt: rt,
            tx,
            rx,
            ping,
            running: HashMap::new(),
            queue: VecDeque::new(),
            exit: false,
            parked: Vec::new(),
        };
        let _guard = l._rt.enter();
        l.perform(task);
        Ok(l)
    }

    fn run(mut self) -> Result<(), Error> {
        let rt = self._rt.handle().clone();
        let _guard = rt.enter();
        // The app's subscriptions from the start, not only after a turn that had a message: a
        // process whose boot queues nothing (the prompt) never started its agents or its
        // watchdog tick, and systemd killed it every 20 s.
        self.subscribe();
        loop {
            self.collect();
            let busy = !self.queue.is_empty();
            let mut syncs = 0;
            while !self.queue.is_empty() && !self.exit && syncs < SYNCS_PER_TURN {
                while let Some(m) = self.queue.pop_front() {
                    let task = (self.app.update)(&mut self.state, m);
                    self.perform(task);
                    if self.exit {
                        break;
                    }
                }
                if self.exit {
                    break;
                }
                if let Some(sync) = &self.app.sync {
                    let task = sync(&mut self.state);
                    self.perform(task);
                }
                syncs += 1;
            }
            self.close();
            self.wl.apply_cursor();
            if self.exit {
                // What the app asked last (an unlock) reaches the compositor before the end.
                let _ = self.conn.flush();
                return Ok(());
            }
            if busy {
                self.subscribe();
            }
            let _ = self.conn.flush();
            // Messages left by a turn that synced its most: heard from the compositor without
            // waiting, then handled.
            let wait = (!self.queue.is_empty()).then_some(std::time::Duration::ZERO);
            self.events
                .dispatch(wait, &mut self.wl)
                .map_err(|e| err("Wayland", e))?;
            // The compositor ended the connection with a protocol error (Hyprland does when an
            // output is bound as it goes, a monitor coming back on wake): nothing more can be
            // drawn or read, so the process ends with it and systemd starts it again within a
            // second. It ran on with a dead connection before: a black screen after waking
            // until the shell was restarted by hand (a report, 2026-12-14).
            if let Some(e) = self.conn.protocol_error() {
                return Err(err("the compositor ended the connection", e));
            }
        }
    }

    /// What happened since the last look, as messages, in order.
    fn collect(&mut self) {
        for e in std::mem::take(&mut self.wl.output_events) {
            if let Some(f) = &self.app.output {
                self.queue.push_back(f(e));
            }
        }
        for e in std::mem::take(&mut self.wl.lock_events) {
            if let Some(f) = &self.app.lock {
                self.queue.push_back(f(e));
            }
        }
        for (id, e, at) in coalesce_motion(std::mem::take(&mut self.wl.events)) {
            if let Some(f) = &self.app.input {
                self.queue.push_back(f(id, e, at));
            }
        }
        for id in std::mem::take(&mut self.wl.configured) {
            if let Some(size) = self.wl.get(id).and_then(|s| s.configured) {
                handover::configured(id, size);
            }
            if let Some(f) = &self.app.configured {
                self.queue.push_back(f(id));
            }
        }
        while let Ok(m) = self.rx.try_recv() {
            self.queue.push_back(m);
        }
    }

    /// Surfaces closed by the compositor, the user or the app: let go of.
    fn close(&mut self) {
        // Renderers that have let go: their surfaces go now.
        self.parked
            .retain(|(lease, _)| std::sync::Arc::strong_count(lease) > 1);
        for id in std::mem::take(&mut self.wl.closed) {
            let lease = handover::closed(id);
            if let Some(wl) = self.wl.ids.remove(&id) {
                // Dropping the role destroys its objects (smithay-client-toolkit), unless its
                // renderer still draws it: kept until that lets go.
                if let Some(s) = self.wl.surfaces.remove(&wl)
                    && let Some(lease) = lease
                {
                    self.parked.push((lease, s));
                }
            }
            if self.wl.pointer_surface == Some(id) {
                self.wl.pointer_surface = None;
            }
            if self.wl.keyboard_focus == Some(id) {
                self.wl.keyboard_focus = None;
            }
        }
    }

    /// Carries out `task`: what is ready now joins the queue (handled in this turn, after the
    /// message that asked), the rest runs on tokio; changes are made in the order asked.
    fn perform(&mut self, task: Task<M>) {
        for job in task.0 {
            match job {
                Job::Command(c) => self.command(c),
                Job::Stream(mut s) => {
                    let mut cx = Context::from_waker(std::task::Waker::noop());
                    loop {
                        match s.poll_next_unpin(&mut cx) {
                            Poll::Ready(Some(m)) => self.queue.push_back(m),
                            Poll::Ready(None) => break,
                            Poll::Pending => {
                                self.forward(s);
                                break;
                            }
                        }
                    }
                }
            }
        }
    }

    /// Runs `s` on tokio, each item a message for the loop (woken for it).
    fn forward(
        &self,
        mut s: futures::stream::BoxStream<'static, M>,
    ) -> tokio::task::JoinHandle<()> {
        let (tx, ping) = (self.tx.clone(), self.ping.clone());
        tokio::spawn(async move {
            while let Some(m) = s.next().await {
                if tx.send(m).is_err() {
                    break;
                }
                ping.ping();
            }
        })
    }

    /// The app's subscriptions now: new ones started, ones it no longer asks for stopped.
    fn subscribe(&mut self) {
        let Some(f) = &self.app.subscription else {
            return;
        };
        let wanted = f(&self.state).0;
        let mut keep = HashMap::with_capacity(wanted.len());
        for r in wanted {
            if keep.contains_key(&r.id) {
                continue;
            }
            let h = match self.running.remove(&r.id) {
                Some(h) => h,
                None => self.forward((r.start)()),
            };
            keep.insert(r.id, h);
        }
        for (_, h) in self.running.drain() {
            h.abort();
        }
        self.running = keep;
    }

    #[allow(clippy::too_many_lines)]
    fn command(&mut self, c: Command) {
        let wl = &mut self.wl;
        let qh = &self.qh;
        let layer = |wl: &State, id: SurfaceId| match wl.get(id).map(|s| &s.role) {
            Some(Role::Layer(l)) => Some(l.clone()),
            _ => None,
        };
        match c {
            Command::NewSurface(id, settings) => new_layer(wl, qh, id, &settings),
            Command::NewWindow(id, s) => {
                let Some(xdg) = wl.xdg_shell.as_ref() else {
                    log::warn!("no xdg-shell: window {id} not made");
                    return;
                };
                let surface = wl.compositor.create_surface(qh);
                let w = xdg.create_window(surface, WindowDecorations::RequestServer, qh);
                w.set_title(s.title);
                w.set_app_id(s.app_id);
                w.set_min_size(Some(s.min_size));
                w.commit();
                handover::created(id, w.wl_surface(), false, None);
                wl.register(id, Role::Window(w), s.size);
            }
            Command::Destroy(id) => wl.closed.push(id),
            Command::LockSession => {
                if wl.session_lock.is_some() {
                    log::warn!("session lock already asked for");
                    return;
                }
                match wl.session_lock_state.lock(qh) {
                    Ok(lock) => wl.session_lock = Some(lock),
                    Err(e) => {
                        log::error!("the compositor has no session lock: {e}");
                        wl.lock_events.push(LockEvent::Finished);
                    }
                }
            }
            Command::NewLockSurface(id, output) => {
                let Some(lock) = wl.session_lock.clone() else {
                    log::warn!("lock surface {id} not made: no session lock");
                    return;
                };
                let Some(o) = wl
                    .outputs
                    .iter()
                    .find(|(_, i)| i.id == output)
                    .map(|(o, _)| o.clone())
                else {
                    log::warn!("lock surface {id} not made: output {output} is gone");
                    return;
                };
                let surface = wl.compositor.create_surface(qh);
                let l = lock.create_lock_surface(surface, &o, qh);
                handover::created(id, l.wl_surface(), true, None);
                wl.register(id, Role::Lock(l), (0, 0));
            }
            Command::UnlockSession => {
                let Some(lock) = wl.session_lock.take() else {
                    log::warn!("unlock asked with no session lock");
                    return;
                };
                if !lock.is_locked() {
                    // Unlocking before `locked` is a protocol error: keep it (the app waits).
                    log::error!("unlock asked before the session was locked: ignored");
                    wl.session_lock = Some(lock);
                    return;
                }
                lock.unlock();
                let lock_surfaces: Vec<_> = wl
                    .surfaces
                    .values()
                    .filter(|s| matches!(s.role, Role::Lock(_)))
                    .map(|s| s.id)
                    .collect();
                wl.closed.extend(lock_surfaces);
                // At once: the process usually ends right after.
                if let Err(e) = self.conn.flush() {
                    log::error!("sending the unlock failed: {e}");
                }
            }
            Command::Exit => self.exit = true,
            Command::SetAnchor(id, a) => {
                if let Some(l) = layer(wl, id) {
                    l.set_anchor(a.to_sctk());
                    handover::commit(id);
                }
            }
            Command::SetLayer(id, to) => {
                if let Some(l) = layer(wl, id) {
                    l.set_layer(to.to_sctk());
                    handover::commit(id);
                }
            }
            Command::SetExclusiveZone(id, z) => {
                if let Some(l) = layer(wl, id) {
                    l.set_exclusive_zone(z);
                    handover::commit(id);
                }
            }
            Command::SetKeyboardInteractivity(id, k) => {
                if let Some(l) = layer(wl, id) {
                    l.set_keyboard_interactivity(k.to_sctk());
                    handover::commit(id);
                }
            }
            Command::SetInputRegion(id, rects) => {
                let Some(s) = wl.get(id) else {
                    return;
                };
                let surface = s.role.wl_surface().clone();
                match rects {
                    None => surface.set_input_region(None),
                    Some(rects) => {
                        // A region that can't be made is said and nothing is committed: the
                        // surface took clicks over its whole size, unsaid (QA 2026-12-05).
                        let region = match Region::new(&wl.compositor) {
                            Ok(r) => r,
                            Err(e) => {
                                log::error!("surface {id}: input region not made: {e}");
                                return;
                            }
                        };
                        for r in &rects {
                            region.add(r.x, r.y, r.width, r.height);
                        }
                        surface.set_input_region(Some(region.wl_region()));
                    }
                }
                handover::commit(id);
            }
        }
    }
}

/// Input as it arrived, each run of pointer motions on one surface kept as its last (GTK
/// compresses queued motion the same way, `_gdk_event_queue_handle_motion_compression`): the
/// pointer's place handed with each is read once, when the turn collects them, so the motions
/// before the last carried the same place and were only work. Anything between two motions
/// (a press, an enter, a key) keeps both.
fn coalesce_motion(events: Vec<Input>) -> Vec<Input> {
    use crate::event::mouse::Event as M;
    let moved = |e: &Event| matches!(e, Event::Mouse(M::CursorMoved { .. }));
    let mut out: Vec<Input> = Vec::with_capacity(events.len());
    for (id, e, at) in events {
        if let Some(last) = out.last_mut()
            && last.0 == id
            && moved(&last.1)
            && moved(&e)
        {
            *last = (id, e, at);
            continue;
        }
        out.push((id, e, at));
    }
    out
}

/// An input event, its surface and where the pointer was on that surface when it happened.
type Input = (SurfaceId, Event, Option<crate::Point>);

/// A new layer surface from `settings`, on the output it names (if it is still there).
fn new_layer(
    wl: &mut State,
    qh: &QueueHandle<State>,
    id: SurfaceId,
    settings: &LayerShellSettings,
) {
    let Some(shell) = wl.layer_shell.as_ref() else {
        log::error!("the compositor has no layer shell: surface {id} not made");
        return;
    };
    // A surface for an output that has just gone is not made, as a lock surface is not: made
    // with no output, the compositor put it on a screen of its choosing (a second bar on the
    // laptop's screen when a monitor was unplugged: QA 2026-12-05). The app lets its surfaces
    // for that output go when it hears the output went.
    let output = match settings.output {
        None => None,
        Some(o) => {
            let Some(w) = wl
                .outputs
                .iter()
                .find(|(_, i)| i.id == o)
                .map(|(w, _)| w.clone())
            else {
                log::warn!("surface {id} not made: output {o} is gone");
                return;
            };
            Some(w)
        }
    };
    let surface = wl.compositor.create_surface(qh);
    let l = shell.create_layer_surface(
        qh,
        surface,
        settings.layer.to_sctk(),
        Some(settings.namespace.clone()),
        output.as_ref(),
    );
    l.set_anchor(settings.anchor.to_sctk());
    l.set_exclusive_zone(settings.exclusive_zone);
    l.set_keyboard_interactivity(settings.keyboard_interactivity.to_sctk());
    if let Some((w, h)) = settings.size {
        l.set_size(w, h);
    }
    let (t, r, b, left) = settings.margin;
    l.set_margin(t, r, b, left);
    // A surface on the background layer takes no input meant for those above it. Without its
    // empty region it would take input meant for the windows above: not made, said.
    if settings.layer == Layer::Background {
        match Region::new(&wl.compositor) {
            Ok(empty) => l.wl_surface().set_input_region(Some(empty.wl_region())),
            Err(e) => {
                log::error!("surface {id} not made: its empty input region could not be: {e}");
                return;
            }
        }
    }
    l.commit();
    let role = match l.kind() {
        smithay_client_toolkit::shell::wlr_layer::SurfaceKind::Wlr(w) => Some(w.clone()),
        _ => None,
    };
    handover::created(id, l.wl_surface(), false, role);
    wl.register(id, Role::Layer(l), (0, 0));
}

#[cfg(test)]
mod tests {
    use super::coalesce_motion;
    use crate::event::Event;
    use crate::event::mouse::{Button, Event as M};
    use crate::geom::Point;
    use crate::settings::SurfaceId;

    fn moved(x: f32) -> Event {
        Event::Mouse(M::CursorMoved {
            position: Point::new(x, 0.0),
        })
    }

    /// Each event with the place it happened at (x: the pointer's x then).
    fn at(id: SurfaceId, e: Event, x: f32) -> (SurfaceId, Event, Option<Point>) {
        (id, e, Some(Point::new(x, 0.0)))
    }

    #[test]
    fn a_run_of_motions_on_one_surface_is_its_last() {
        let (a, b) = (SurfaceId::unique(), SurfaceId::unique());
        let press = Event::Mouse(M::ButtonPressed(Button::Left));
        let events = vec![
            at(a, moved(1.0), 1.0),
            at(a, moved(2.0), 2.0),
            at(a, moved(3.0), 3.0),
            at(a, press.clone(), 3.0),
            at(a, moved(4.0), 4.0),
            at(b, moved(5.0), 5.0),
            at(b, moved(6.0), 6.0),
            at(a, moved(7.0), 7.0),
        ];
        let out = coalesce_motion(events);
        assert_eq!(
            out,
            vec![
                at(a, moved(3.0), 3.0),
                // The press keeps the place it happened at, not the later moves'.
                at(a, press, 3.0),
                at(a, moved(4.0), 4.0),
                at(b, moved(6.0), 6.0),
                at(a, moved(7.0), 7.0),
            ]
        );
        // 125 motions a second from one mouse, read in one turn: one.
        let burst: Vec<_> = (0..100).map(|i| at(a, moved(i as f32), i as f32)).collect();
        assert_eq!(coalesce_motion(burst), vec![at(a, moved(99.0), 99.0)]);
    }
}
