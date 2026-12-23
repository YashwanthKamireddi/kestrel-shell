//! The prompt process (`kestrel prompt`, its own systemd service): kestrel's polkit
//! authentication agent, NetworkManager secret agent and BlueZ pairing agent, with their window,
//! apart from the shell. A shell that crashes, freezes or restarts never cancels a password,
//! Wi-Fi or pairing question, and a question never waits on the shell
//! (docs/ARCHITECTURE.md, Stability).
//!
//! It shows panels::auth (the same component the shell shows when there is no prompt process)
//! in a window of its own, under the bar's centre, made when a question arrives and gone when
//! it is answered. The window is a panel on kestrel's own core (`render::Panels`, as the
//! shell's): its card shows whole under the bar and goes when answered, the keyboard starts in
//! its field. It reads the shell's colours from state.toml and never writes there.
//!
//! It also shows AI agents' tool calls to approve (panels::approve, asked on its own socket:
//! `ipc::approvals`). The system's questions come first; an approval card alone takes the
//! keyboard only when given it explicitly, by `kestrel agent answer` (a key the user binds themselves):
//! then A allows once, D denies and Esc gives the keyboard back, the keys working only
//! `approve::ARM` after the window has the keyboard (`wl_keyboard.enter`), for
//! `approve::GRANT_FOR`, and Enter is never bound (`approve::Grant`). The same command again,
//! the grant lapsing or the card going gives the keyboard back, and Hyprland returns it to
//! the window that had it. Otherwise
//! the card is answered with the pointer only. On-demand was not enough: Hyprland hands an
//! on-demand layer the keyboard when it maps, so an Enter typed in a terminal landed on the
//! card's first button and denied the call (2026-12-02).

use crate::panels::{PanelKind, approve, auth};
use crate::services::{bluetooth, keyring, network, polkit};
use crate::theme::{Scheme, Seed, tok};
use kestrel_runtime::task::{
    InputRegionRect, destroy_layer_surface, new_layer_surface, set_input_region,
    set_keyboard_interactivity,
};
use kestrel_runtime::{
    Anchor, KeyboardInteractivity, Layer, LayerShellSettings, Subscription, SurfaceId, Task,
};

/// The card's top on the screen: under the bar, at the bubbles' gap.
fn card_top() -> f32 {
    tok::BAR + crate::ui::shape::FLOAT_GAP
}

/// The window's box round a card `h` tall: the card and its shadow's reach, never more
/// (`theme::material::lift_reach`). Hyprland blacks out a private surface's whole box in a
/// screen share, so the window is no larger than what it shows (a 720 px strip blacked out
/// the screen under the card). Its size, and its top on the screen (centred across it).
fn window_box(h: f32) -> ((u32, u32), i32) {
    let (up, side, down) = crate::theme::material::lift_reach();
    let w = tok::PANEL_M + 2.0 * side;
    let top = (card_top() - up).max(0.0);
    let up = card_top() - top;
    (
        (w.ceil() as u32, (up + h.max(1.0) + down).ceil() as u32),
        top.round() as i32,
    )
}

pub struct App {
    auth: auth::State,
    /// Agents' tool calls waiting for an answer.
    approve: approve::State,
    /// How the window takes the keyboard now: exclusive for the system's questions,
    /// on-demand for an approval card alone.
    keyboard: KeyboardInteractivity,
    scheme: Scheme,
    /// The window, while something is asked, and the card's height its input region has.
    window: Option<(SurfaceId, f32)>,
    /// Windows answered, their card hidden, until they go (`Message::Gone`).
    closing: Vec<(SurfaceId, crate::render::Card)>,
    /// The windows drawn on kestrel's own core.
    host: crate::render::Panels,
}

#[derive(Clone, Debug)]
pub enum Message {
    Polkit(polkit::Event),
    Wifi(network::Ask),
    Bt(bluetooth::Ask),
    Keyring(keyring::Ask),
    Auth(auth::Message),
    /// An agent's tool call asked on the prompt socket, or gone unanswered.
    Approval(crate::ipc::Approval),
    Approve(approve::Message),
    /// Pointer and keys on the window.
    CoreInput(
        SurfaceId,
        kestrel_runtime::Event,
        Option<kestrel_runtime::Point>,
    ),
    /// A window may now be drawn.
    Configured,
    /// An answered window has shrunk back: it goes.
    Gone(SurfaceId),
    /// The approval card's grant has lapsed (`approve::GRANT_FOR`).
    Lapsed,
    Alive,
    /// Memory is short (`services::pressure`).
    Pressure,
}

/// The shell's colours as they are now, its material set (`theme::material`) as the shell's.
pub(crate) fn look() -> Scheme {
    let l = crate::state::read_fresh().look;
    let seed = if l.chroma == 0.0 && l.source.is_none() {
        Seed::default()
    } else {
        Seed {
            hue: l.hue,
            chroma: l.chroma,
            coverage: l.coverage,
            source: l.source,
            ..Seed::default()
        }
    };
    let config = crate::config::load();
    crate::look::apply(&config);
    crate::theme::material::set_tint(l.tint.unwrap_or(crate::theme::material::SHELL_TINT));
    Scheme::dark(seed)
}

pub fn boot() -> (App, Task<Message>) {
    let scheme = look();
    (
        App {
            auth: auth::State::default(),
            approve: approve::State::default(),
            keyboard: KeyboardInteractivity::None,
            scheme,
            window: None,
            closing: Vec::new(),
            host: crate::render::Panels::default(),
        },
        kestrel_runtime::Task::batch([preview(), crate::render::priority(false)]),
    )
}

/// `KESTREL_PREVIEW=<which>` (devtools builds): a made-up question instead of the real agents,
/// to see the window in the rig.
#[cfg(feature = "devtools")]
fn preview_name() -> Option<String> {
    std::env::var("KESTREL_PREVIEW").ok()
}

#[cfg(not(feature = "devtools"))]
fn preview_name() -> Option<String> {
    None
}

#[cfg(feature = "devtools")]
fn preview() -> Task<Message> {
    use auth::Preview;
    match preview_name().as_deref().and_then(auth::preview) {
        Some(Preview::Polkit(r)) => Task::done(Message::Polkit(polkit::Event::Ask(r))),
        Some(Preview::Wifi(a)) => Task::done(Message::Wifi(a)),
        Some(Preview::Bt(a)) => Task::done(Message::Bt(a)),
        Some(Preview::Keyring(p)) => Task::done(Message::Keyring(keyring::Ask::Prompt(p))),
        None => Task::none(),
    }
}

#[cfg(not(feature = "devtools"))]
fn preview() -> Task<Message> {
    Task::none()
}

impl App {
    /// A question arrived: the window is made (with the shell's colours as they are now) if it
    /// is not there.
    /// (The keyboard goes to the question's first field on the window's first frame:
    /// `registry::Keyboard::starts_focused`.)
    fn open(&mut self, _focus: bool) -> Task<Message> {
        if self.window.is_some() {
            return Task::none();
        }
        self.scheme = look();
        self.keyboard = self.wants_keyboard();
        // Sized to its card once that is measured (`tail`), with its first frame.
        let (size, top) = window_box(1.0);
        let (id, task) = new_layer_surface(LayerShellSettings {
            anchor: Anchor::TOP,
            layer: Layer::Overlay,
            keyboard_interactivity: self.keyboard,
            exclusive_zone: -1,
            size: Some(size),
            margin: (top, 0, 0, 0),
            namespace: crate::services::hyprland::PRIVATE_LAYER.into(),
            output: None,
        });
        self.window = Some((id, 0.0));
        // Nothing takes the pointer until the card's height is known (`tail`).
        Task::batch([task, set_input_region(id, Some(vec![]))])
    }

    /// The keyboard the window should take: all of it for the system's questions (their field
    /// has it from the first frame) and for an approval card given it (`kestrel agent
    /// answer`), none for an approval card otherwise (pointer only).
    fn wants_keyboard(&self) -> KeyboardInteractivity {
        if self.auth.is_empty() && self.approve.grant.is_none() {
            KeyboardInteractivity::None
        } else {
            KeyboardInteractivity::Exclusive
        }
    }

    /// A key on an approval card that has the keyboard (and no system question over it):
    /// only A, D and Esc do anything (`approve::Grant::key`). None: not such a key event.
    fn granted_key(&mut self, event: &kestrel_runtime::Event) -> Option<Task<Message>> {
        use kestrel_runtime::keyboard::Event as K;
        // Whether the window has the keyboard: a grant's keys arm from when it does.
        match event {
            kestrel_runtime::Event::Keyboard(K::Entered) => {
                self.approve.entered(std::time::Instant::now());
                return Some(Task::none());
            }
            kestrel_runtime::Event::Keyboard(K::Left) => {
                self.approve.left();
                return Some(Task::none());
            }
            _ => {}
        }
        let grant = self.approve.grant.filter(|_| self.auth.is_empty())?;
        let kestrel_runtime::Event::Keyboard(k) = event else {
            return None;
        };
        let K::KeyPressed {
            key,
            modifiers,
            repeat,
            ..
        } = k
        else {
            // Releases and modifiers: taken, nothing more.
            return Some(Task::none());
        };
        Some(
            match grant.key(key, *modifiers, *repeat, std::time::Instant::now()) {
                approve::KeyDo::Decide(m) => handle(self, Message::Approve(m)),
                approve::KeyDo::Leave => {
                    self.approve.grant = None;
                    Task::none()
                }
                approve::KeyDo::Nothing => Task::none(),
            },
        )
    }

    /// What the card shows: the system's question first, else the newest approval.
    fn view(auth: &auth::State, approve: &approve::State, s: Scheme) -> crate::ui::core::View {
        if auth.is_empty() {
            approve::core_view(approve, s)
        } else {
            auth::core_view(auth, s)
        }
    }

    /// The question is over: the card is hidden, the window takes no more input, and goes.
    fn close(&mut self) -> Task<Message> {
        let Some((id, _)) = self.window.take() else {
            return Task::none();
        };
        // The grant goes with the card.
        self.approve.grant = None;
        self.approve.focused = false;
        self.closing.push((
            id,
            crate::render::Card {
                closing: true,
                ..self.card(0.0)
            },
        ));
        Task::batch([
            set_input_region(id, Some(vec![])),
            set_keyboard_interactivity(id, KeyboardInteractivity::None),
            Task::done(Message::Gone(id)),
        ])
    }

    /// Where the card is in the window (`window_box`): the question's box, `h` tall, in the
    /// shell's material, lifted over the apps (`theme::material`).
    fn card(&self, h: f32) -> crate::render::Card {
        let (_, side, _) = crate::theme::material::lift_reach();
        let (_, top) = window_box(h);
        let rect =
            kestrel_scene::Rect::new(side, card_top() - top as f32, tok::PANEL_M, h.max(1.0));
        let g = crate::theme::material::shell(self.scheme);
        // The hairline sheet's corner; the view draws its edge (`auth::core_view`).
        let radius = tok::R_SHEET();
        crate::render::Card {
            rect,
            radius,
            fill: [g.fill.r, g.fill.g, g.fill.b, g.fill.a],
            blur: g.blur,
            closing: false,
            lift: Some(crate::render::Lift {
                cast: rect,
                radius: [radius; 4],
                inset: [0.0; 4],
            }),
        }
    }

    /// After every update: the question's view measured and committed (once), the card's
    /// input region kept to its box.
    fn tail(&mut self) -> Task<Message> {
        // The card's keyboard follows what it shows (re-armed for another request, gone with
        // the last), before the window's keyboard is decided below.
        self.approve
            .follow(std::time::Instant::now(), self.auth.is_empty());
        // Built and measured under a guard (`guard::surface`): a panic keeps the window as it
        // was, at its size; one that never showed declines its question instead of holding
        // the keyboard with nothing on screen.
        let shown = crate::render::Shown::Panel(PanelKind::Auth);
        let mut view = self.window.and_then(|_| {
            crate::guard::surface(shown, || {
                let v = Self::view(&self.auth, &self.approve, self.scheme);
                let h = kestrel_ui::measure(&v, tok::PANEL_M).ceil();
                (v, h)
            })
        });
        let mut tasks = Vec::new();
        let mut live: Vec<(SurfaceId, crate::render::Card, Option<crate::render::Shown>)> =
            Vec::new();
        if let Some((id, had)) = self.window {
            let h = view.as_ref().map_or(had, |(_, h)| *h);
            if view.is_none() && had == 0.0 {
                tasks.push(Task::done(self.decline()));
            }
            let keyboard = self.wants_keyboard();
            if keyboard != self.keyboard {
                self.keyboard = keyboard;
                tasks.push(set_keyboard_interactivity(id, keyboard));
            }
            if h != had {
                self.window = Some((id, h));
                let at = self.card(h).rect;
                tasks.push(set_input_region(
                    id,
                    Some(vec![InputRegionRect {
                        x: at.x as i32,
                        y: at.y as i32,
                        width: tok::PANEL_M as i32,
                        height: h as i32,
                    }]),
                ));
                // The window to the card's size, with the frame drawn at it.
                let (size, top) = window_box(h);
                self.host.place(
                    id,
                    kestrel_scene::Place {
                        size,
                        margin: (top, 0, 0, 0),
                    },
                );
            }
            live.push((
                id,
                self.card(h),
                Some(crate::render::Shown::Panel(PanelKind::Auth)),
            ));
        }
        live.extend(self.closing.iter().map(|&(id, m)| (id, m, None)));
        // A view that failed above is asked again under the host's guard, which keeps what
        // the window showed.
        let (state, approve, scheme) = (&self.auth, &self.approve, self.scheme);
        let _ = self.host.sync(&live, |_| {
            view.take()
                .map_or_else(|| Self::view(state, approve, scheme), |(v, _)| v)
        });
        Task::batch(tasks)
    }

    /// Declining what the card shows (Escape, a view that never drew): the system's question,
    /// else the newest approval, answered with nothing.
    fn decline(&self) -> Message {
        if self.auth.is_empty() {
            Message::Approve(approve::Message::Dismiss)
        } else {
            Message::Auth(auth::Message::Cancel)
        }
    }

    /// After a question ended: the window closes once nothing at all is asked.
    fn outcome(&mut self, o: auth::Outcome) -> Task<Message> {
        match o {
            auth::Outcome::Close if self.approve.is_empty() => self.close(),
            _ => Task::none(),
        }
    }

    /// After an approval ended: the window closes once nothing at all is asked.
    fn settled(&mut self) -> Task<Message> {
        if self.approve.is_empty() && self.auth.is_empty() {
            self.close()
        } else {
            Task::none()
        }
    }
}

/// Handles one message, under a guard as the shell's updates are (`guard::isolate`): a panic
/// drops that event, never the process, whose agents would go with it (and every question
/// waiting on them).
pub fn update(app: &mut App, m: Message) -> Task<Message> {
    let task = crate::guard::isolate("Handling a question", || handle(app, m), Task::none);
    Task::batch([task, app.tail()])
}

fn handle(app: &mut App, m: Message) -> Task<Message> {
    match m {
        Message::Polkit(polkit::Event::Ask(r)) => {
            app.auth.ask(r);
            app.open(true)
        }
        Message::Polkit(polkit::Event::Done(cookie)) => {
            let o = app.auth.ended_polkit(&cookie);
            app.outcome(o)
        }
        Message::Wifi(network::Ask::Done(id)) => {
            let o = app.auth.ended_wifi(id);
            app.outcome(o)
        }
        Message::Wifi(a) => {
            if app.auth.ask_wifi(a) {
                app.open(true)
            } else {
                Task::none()
            }
        }
        Message::Bt(bluetooth::Ask::Done(id)) => {
            let o = app.auth.ended_bt(id);
            app.outcome(o)
        }
        Message::Bt(a) => {
            let pin = matches!(a, bluetooth::Ask::Pin { .. });
            if app.auth.ask_bt(a) {
                app.open(pin)
            } else {
                Task::none()
            }
        }
        Message::Keyring(keyring::Ask::Done(id)) => {
            let o = app.auth.ended_keyring(id);
            app.outcome(o)
        }
        Message::Keyring(keyring::Ask::Prompt(p)) => {
            let typing = p.kind == Some(keyring::Kind::Password);
            if app.auth.ask_keyring(p) {
                app.open(typing)
            } else {
                Task::none()
            }
        }
        Message::Auth(m) => {
            let o = app.auth.update(m);
            app.outcome(o)
        }
        Message::Approval(crate::ipc::Approval::Ask { id, hook }) => {
            match approve::parse(id, &hook) {
                Some(r) => {
                    app.approve.ask(r);
                    app.open(false)
                }
                // Not a tool call: no answer, the agent asks in its terminal.
                None => {
                    crate::ipc::answer(id, String::new());
                    Task::none()
                }
            }
        }
        // `kestrel agent answer`: the card's keyboard given or taken back (`tail` applies
        // it to the window). A system question shown over the card has the keyboard already.
        // With a session: the shell's triage run come to that agent, its card shown and given
        // the keyboard (`approve::State::grant_for`).
        Message::Approval(crate::ipc::Approval::Answer(id, session)) => {
            let reply = if app.auth.is_empty() {
                let now = std::time::Instant::now();
                let given = match session {
                    Some(s) => app.approve.grant_for(&s, now),
                    None => app.approve.toggle_grant(now).map(|_| ()),
                };
                match given {
                    Ok(()) => "ok".to_string(),
                    Err(why) => format!("error: {why}"),
                }
            } else {
                "error: a system question is shown first and has the keyboard".to_string()
            };
            crate::ipc::answer(id, reply);
            Task::none()
        }
        Message::Approval(crate::ipc::Approval::Gone(id)) => {
            app.approve.gone(id);
            app.settled()
        }
        Message::Approve(m) => {
            if let Some((id, answer)) = app.approve.update(m) {
                crate::ipc::answer(id, answer);
            }
            app.settled()
        }
        Message::CoreInput(id, event, at) => {
            // Keys on a card given the keyboard never reach its buttons (no Enter, no Space).
            if let Some(task) = app.granted_key(&event) {
                return task;
            }
            // The core view speaks the shell's messages: the prompt's own are taken back.
            let mut tasks = Vec::new();
            for m in app.host.input(id, &event, at) {
                match m {
                    crate::app::Message::Panel(crate::panels::Message::Auth(a)) => {
                        tasks.push(handle(app, Message::Auth(a)));
                    }
                    crate::app::Message::Panel(crate::panels::Message::Approve(a)) => {
                        tasks.push(handle(app, Message::Approve(a)));
                    }
                    // Escape (the core's `Panel(Escape)`): what the card shows is declined.
                    crate::app::Message::Close
                    | crate::app::Message::Panel(crate::panels::Message::Escape) => {
                        let m = app.decline();
                        tasks.push(handle(app, m));
                    }
                    _ => {}
                }
            }
            Task::batch(tasks)
        }
        Message::Configured => Task::none(),
        // `tail` drops it (`approve::State::follow`) and gives the keyboard back.
        Message::Lapsed => Task::none(),
        Message::Gone(id) => {
            app.closing.retain(|(s, _)| *s != id);
            destroy_layer_surface(id)
        }
        Message::Alive => {
            crate::watchdog::notify("WATCHDOG=1");
            Task::none()
        }
        // As the shell answers it: measured sizes, the kept render thread, then free memory
        // back to the system.
        Message::Pressure => {
            kestrel_scene::text::forget_sizes();
            kestrel_scene::forget_kept_thread();
            crate::render::trim_off_thread();
            Task::none()
        }
    }
}

pub fn subscription(app: &App) -> Subscription<Message> {
    // A grant lapses at its time: one wake then (`tail` gives the keyboard back).
    let lapse = match app.approve.grant_until() {
        Some(at) => crate::subs::at(at).map(|_| Message::Lapsed),
        None => Subscription::none(),
    };
    let agents = match preview_name().as_deref() {
        // The rig's approval card: only the approvals' own socket (the rig's,
        // `KESTREL_PROMPT_SOCKET`), none of the system's agents, which are the machine's.
        Some("approve") => crate::ipc::approvals().map(Message::Approval),
        Some(_) => Subscription::none(),
        None => Subscription::batch([
            crate::subs::polkit().map(Message::Polkit),
            crate::subs::wifi_agent().map(Message::Wifi),
            crate::subs::bt_agent().map(Message::Bt),
            crate::subs::keyring().map(Message::Keyring),
            crate::ipc::approvals().map(Message::Approval),
        ]),
    };
    Subscription::batch([
        agents,
        lapse,
        crate::subs::pressure().map(|()| Message::Pressure),
        match crate::watchdog::interval() {
            Some(every) => kestrel_runtime::time::every(every).map(|_| Message::Alive),
            None => Subscription::none(),
        },
    ])
}

/// Runs the prompt process.
pub fn run() -> anyhow::Result<()> {
    // Polkit's and the keyring's passwords are typed here: never into a core dump.
    crate::watchdog::private_memory();
    kestrel_runtime::application(boot, update)
        .subscription(subscription)
        .on_input(Message::CoreInput)
        .on_configured(|_| Message::Configured)
        // Four agents waiting on D-Bus and a watchdog tick: one worker.
        .workers(1)
        .run()?;
    Ok(())
}
