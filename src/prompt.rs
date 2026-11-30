//! The prompt process (`kestrel prompt`, its own systemd service): kestrel's polkit
//! authentication agent, NetworkManager secret agent and BlueZ pairing agent, with their window,
//! apart from the shell. A shell that crashes, freezes or restarts never cancels a password,
//! Wi-Fi or pairing question, and a question never waits on the shell
//! (docs/ARCHITECTURE.md, Stability).
//!
//! It shows panels::auth (the same component the shell shows when there is no prompt process)
//! in a window of its own, under the bar's centre, made when a question arrives and gone when
//! it is answered. The window is a panel on kestrel's own core (`render::Panels`, as the
//! shell's): its card grows from a small pill under the bar and shrinks back when answered,
//! its parts arrive in turn, the keyboard starts in its field. It reads the shell's colours
//! from state.toml and never writes there.

use crate::panels::{PanelKind, auth};
use crate::services::{bluetooth, keyring, network, polkit};
use crate::theme::{Scheme, Seed, tok};
use kestrel_runtime::task::{
    InputRegionRect, destroy_layer_surface, new_layer_surface, set_input_region,
    set_keyboard_interactivity,
};
use kestrel_runtime::{
    Anchor, KeyboardInteractivity, Layer, LayerShellSettings, Subscription, SurfaceId, Task,
};

/// The window's height: room for the tallest question; the card inside is the question's
/// own height, and only it takes the pointer. Never resized while shown (a resize would
/// restart its render thread).
const STRIP_H: f32 = 720.0;

pub struct App {
    auth: auth::State,
    scheme: Scheme,
    frosted: bool,
    /// The window, while something is asked, and the card's height its input region has.
    window: Option<(SurfaceId, f32)>,
    /// Windows answered, their card shrinking back before they go.
    closing: Vec<(SurfaceId, crate::render::Morph)>,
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
    Alive,
    /// Memory is short (`services::pressure`).
    Pressure,
}

/// The shell's colours and material as they are now.
pub(crate) fn look() -> (Scheme, bool) {
    let l = crate::state::read_fresh().look;
    let seed = if l.chroma == 0.0 && l.source.is_none() {
        Seed::default()
    } else {
        Seed {
            hue: l.hue,
            chroma: l.chroma,
            coverage: l.coverage,
            source: l.source,
        }
    };
    let config = crate::config::load();
    crate::theme::apply(&config);
    let frosted = config.material != crate::config::Material::Black;
    (Scheme::dark(seed), frosted)
}

pub fn boot() -> (App, Task<Message>) {
    let (scheme, frosted) = look();
    (
        App {
            auth: auth::State::default(),
            scheme,
            frosted,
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
    /// `panels::core_starts_focused`.)
    fn open(&mut self, _focus: bool) -> Task<Message> {
        if self.window.is_some() {
            return Task::none();
        }
        (self.scheme, self.frosted) = look();
        let (id, task) = new_layer_surface(LayerShellSettings {
            anchor: Anchor::TOP,
            layer: Layer::Overlay,
            keyboard_interactivity: KeyboardInteractivity::Exclusive,
            exclusive_zone: -1,
            size: Some((tok::PANEL_M as u32, STRIP_H as u32)),
            margin: ((tok::BAR + crate::ui::shape::FLOAT_GAP) as i32, 0, 0, 0),
            namespace: "kestrel-panel".into(),
            output: None,
        });
        self.window = Some((id, 0.0));
        // Nothing takes the pointer until the card's height is known (`tail`).
        Task::batch([task, set_input_region(id, Some(vec![]))])
    }

    /// The question is over: the card shrinks back into its pill, the window takes no more
    /// input, and goes once it has.
    fn close(&mut self) -> Task<Message> {
        let Some((id, _)) = self.window.take() else {
            return Task::none();
        };
        self.closing.push((
            id,
            crate::render::Morph {
                closing: true,
                ..self.morph(0.0)
            },
        ));
        Task::batch([
            set_input_region(id, Some(vec![])),
            set_keyboard_interactivity(id, KeyboardInteractivity::None),
            Task::perform(tokio::time::sleep(tok::PANEL_GONE), move |()| {
                Message::Gone(id)
            }),
        ])
    }

    /// Where the card goes: from a small pill at the window's top centre to the question's
    /// box, `h` tall.
    fn morph(&self, h: f32) -> crate::render::Morph {
        let w = tok::PANEL_M;
        let (sw, sh) = tok::PANEL_SEED;
        let s = self.scheme;
        let alpha = if self.frosted {
            tok::GLASS * s.opacity
        } else {
            1.0
        };
        crate::render::Morph {
            from: kestrel_scene::Rect::new((w - sw) / 2.0, 0.0, sw, sh),
            from_radius: sh / 2.0,
            to: kestrel_scene::Rect::new(0.0, 0.0, w, h.max(1.0)),
            radius: tok::R_PANEL(),
            fill: [s.base.r, s.base.g, s.base.b, s.base.a * alpha],
            blur: self.frosted,
            closing: false,
        }
    }

    /// After every update: the question's view measured and committed (once), the card's
    /// input region kept to its box.
    fn tail(&mut self) -> Task<Message> {
        // Built and measured under a guard (`guard::surface`): a panic keeps the window as it
        // was, at its size; one that never showed declines its question instead of holding
        // the keyboard with nothing on screen.
        let shown = crate::render::Shown::Panel(PanelKind::Auth);
        let mut view = self.window.and_then(|_| {
            crate::guard::surface(shown, || {
                let v = auth::core_view(&self.auth, self.scheme);
                let h = kestrel_ui::measure(&v, tok::PANEL_M).ceil();
                (v, h)
            })
        });
        let mut tasks = Vec::new();
        let mut live: Vec<(
            SurfaceId,
            crate::render::Morph,
            Option<crate::render::Shown>,
        )> = Vec::new();
        if let Some((id, had)) = self.window {
            let h = view.as_ref().map_or(had, |(_, h)| *h);
            if view.is_none() && had == 0.0 {
                tasks.push(Task::done(Message::Auth(auth::Message::Cancel)));
            }
            if h != had {
                self.window = Some((id, h));
                tasks.push(set_input_region(
                    id,
                    Some(vec![InputRegionRect {
                        x: 0,
                        y: 0,
                        width: tok::PANEL_M as i32,
                        height: h as i32,
                    }]),
                ));
            }
            live.push((
                id,
                self.morph(h),
                Some(crate::render::Shown::Panel(PanelKind::Auth)),
            ));
        }
        live.extend(self.closing.iter().map(|&(id, m)| (id, m, None)));
        // A view that failed above is asked again under the host's guard, which keeps what
        // the window showed.
        let (state, scheme) = (&self.auth, self.scheme);
        let _ = self.host.sync(&live, |_| {
            view.take()
                .map_or_else(|| auth::core_view(state, scheme), |(v, _)| v)
        });
        Task::batch(tasks)
    }

    fn outcome(&mut self, o: auth::Outcome) -> Task<Message> {
        match o {
            auth::Outcome::Close => self.close(),
            auth::Outcome::Stay => Task::none(),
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
        Message::CoreInput(id, event, at) => {
            // The core view speaks the shell's messages: the prompt's own are taken back.
            let mut tasks = Vec::new();
            for m in app.host.input(id, &event, at) {
                match m {
                    crate::app::Message::Panel(crate::panels::Message::Auth(a)) => {
                        tasks.push(handle(app, Message::Auth(a)));
                    }
                    // Escape: the question is declined.
                    crate::app::Message::Close => {
                        tasks.push(handle(app, Message::Auth(auth::Message::Cancel)));
                    }
                    _ => {}
                }
            }
            Task::batch(tasks)
        }
        Message::Configured => Task::none(),
        Message::Gone(id) => {
            app.closing.retain(|(s, _)| *s != id);
            destroy_layer_surface(id)
        }
        Message::Alive => {
            crate::watchdog::notify("WATCHDOG=1");
            Task::none()
        }
        // As the shell answers it: measured sizes, then free memory back to the system.
        Message::Pressure => {
            kestrel_scene::text::forget_sizes();
            crate::render::trim();
            Task::none()
        }
    }
}

pub fn subscription(_app: &App) -> Subscription<Message> {
    let agents = if preview_name().is_some() {
        Subscription::none()
    } else {
        Subscription::batch([
            crate::subs::polkit().map(Message::Polkit),
            crate::subs::wifi_agent().map(Message::Wifi),
            crate::subs::bt_agent().map(Message::Bt),
            crate::subs::keyring().map(Message::Keyring),
        ])
    };
    Subscription::batch([
        agents,
        crate::subs::pressure().map(|()| Message::Pressure),
        match crate::watchdog::interval() {
            Some(every) => kestrel_runtime::time::every(every).map(|_| Message::Alive),
            None => Subscription::none(),
        },
    ])
}

/// Runs the prompt process.
pub fn run() -> anyhow::Result<()> {
    kestrel_runtime::application(boot, update)
        .subscription(subscription)
        .on_input(Message::CoreInput)
        .on_configured(|_| Message::Configured)
        // Four agents waiting on D-Bus and a watchdog tick: one worker.
        .workers(1)
        .run()?;
    Ok(())
}
