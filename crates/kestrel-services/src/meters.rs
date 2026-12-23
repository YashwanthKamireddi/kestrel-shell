//! Live sound levels for the Sound page, like Windows' volume mixer: the output, the microphone
//! and each app playing sound, each a peak level 0 to 1, 25 times a second.
//!
//! Each is a small mono capture stream on PipeWire (as pavucontrol's peak meters are, through
//! pipewire-pulse's peak-detect streams): the default output's sound, the default microphone,
//! and each app stream's own output (`target.object` = its serial, read from the registry).
//! The peak of every 40 ms of sound is one reading. The streams exist only while the page is
//! open (while this stream is polled); the app streams are re-made when the apps change. They
//! are named "kestrel meters", which the audio service leaves out of "recording".

use futures::Stream;
use pipewire as pw;
use std::cell::RefCell;
use std::rc::Rc;

/// Peak levels, 0 to 1.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Meters {
    pub output: f32,
    pub input: f32,
    /// (stream node id, level) for each app stream asked for.
    pub apps: Vec<(u32, f32)>,
}

/// Readings a second.
const RATE: u32 = 25;

/// A peak as a meter shows it: decibels, -60 dB (silence) to 0 dB (full) over 0 to 1, as
/// sound meters read. Linear, speech into a laptop microphone (a few hundredths) was a sliver
/// and the microphone looked dead.
pub(crate) fn shown(peak: f32) -> f32 {
    if peak <= 0.001 {
        return 0.0;
    }
    ((20.0 * peak.log10() + 60.0) / 60.0).clamp(0.0, 1.0)
}

/// Which reading a stream feeds.
#[derive(Clone, Copy)]
enum Slot {
    Output,
    Input,
    App(usize),
}

/// The page's readings, and how they leave.
struct Board {
    m: Meters,
    sent: Option<Meters>,
    out: futures::channel::mpsc::UnboundedSender<Meters>,
    ml: pw::main_loop::MainLoopWeak,
}

impl Board {
    fn set(&mut self, slot: Slot, v: f32) {
        match slot {
            Slot::Output => self.m.output = v,
            Slot::Input => self.m.input = v,
            Slot::App(k) => {
                if let Some(a) = self.m.apps.get_mut(k) {
                    a.1 = v;
                }
            }
        }
        if self.sent.as_ref() != Some(&self.m) {
            self.sent = Some(self.m.clone());
            // Nobody listening any more (the page closed): stop measuring.
            if self.out.unbounded_send(self.m.clone()).is_err()
                && let Some(ml) = self.ml.upgrade()
            {
                ml.quit();
            }
        }
    }
}

/// A capture stream measuring into `slot`: the peak of each 1/25 s of its sound.
fn meter(
    core: &pw::core::CoreRc,
    board: &Rc<RefCell<Board>>,
    slot: Slot,
    props: &[(&str, &str)],
    flags: pw::stream::StreamFlags,
) -> Option<crate::audio::capture::Capture> {
    let b = board.clone();
    let (mut peak, mut frames) = (0f32, 0u32);
    let on_samples = move |s: &[f32], rate: u32| {
        peak = s.iter().fold(peak, |p, v| p.max(v.abs()));
        frames += s.len() as u32;
        if frames >= rate / RATE {
            b.borrow_mut().set(slot, shown(peak.min(1.0)));
            (peak, frames) = (0.0, 0);
        }
    };
    let mut all = vec![(*pw::keys::APP_NAME, "kestrel meters")];
    all.extend_from_slice(props);
    let latency = format!("1/{RATE}");
    all.push((*pw::keys::NODE_LATENCY, latency.as_str()));
    crate::audio::capture::start(core, "level", &all, None, flags, on_samples, |_| {})
}

/// `apps`: each app stream to measure (its node id).
fn run(
    apps: &[u32],
    out: futures::channel::mpsc::UnboundedSender<Meters>,
) -> Result<(), pw::Error> {
    pw::init();
    let ml = pw::main_loop::MainLoopRc::new(None)?;
    let ctx = pw::context::ContextRc::new(&ml, None)?;
    let core = ctx.connect_rc(None)?;
    let registry = core.get_registry_rc()?;
    let quit = ml.downgrade();
    let _core_listener = core
        .add_listener_local()
        .error(move |id, _, res, _| {
            if crate::pipewire::connection_lost(id, res)
                && let Some(ml) = quit.upgrade()
            {
                ml.quit();
            }
        })
        .register();
    let board = Rc::new(RefCell::new(Board {
        m: Meters {
            apps: apps.iter().map(|i| (*i, 0.0)).collect(),
            ..Meters::default()
        },
        sent: None,
        out,
        ml: ml.downgrade(),
    }));
    // The output and microphone in use, followed as the defaults change, never keeping a
    // suspended device awake (`node.passive`, as pipewire-pulse sets for PulseAudio's
    // DONT_INHIBIT_AUTO_SUSPEND).
    let _output = meter(
        &core,
        &board,
        Slot::Output,
        &[
            (*pw::keys::STREAM_CAPTURE_SINK, "true"),
            (*pw::keys::NODE_PASSIVE, "in-follow"),
        ],
        pw::stream::StreamFlags::empty(),
    );
    let _input = meter(
        &core,
        &board,
        Slot::Input,
        &[(*pw::keys::NODE_PASSIVE, "in-follow")],
        pw::stream::StreamFlags::empty(),
    );
    // Each app stream's own sound, once the registry names its serial; it stays on that
    // stream (DONT_RECONNECT: gone with it, not moved to another).
    let per_app: Rc<RefCell<Vec<crate::audio::capture::Capture>>> = Rc::default();
    let (wanted, b, c, held) = (apps.to_vec(), board.clone(), core.clone(), per_app.clone());
    let _registry_listener = registry
        .add_listener_local()
        .global(move |g| {
            let Some(k) = wanted.iter().position(|i| *i == g.id) else {
                return;
            };
            let Some(serial) = g.props.and_then(|p| p.get("object.serial")) else {
                return;
            };
            if let Some(m) = meter(
                &c,
                &b,
                Slot::App(k),
                &[("target.object", serial)],
                pw::stream::StreamFlags::DONT_RECONNECT,
            ) {
                held.borrow_mut().push(m);
            }
        })
        .register();
    ml.run();
    // The streams hold the board: closed first.
    per_app.borrow_mut().clear();
    Ok(())
}

/// The levels while polled; `apps` are the app streams to measure (their node ids).
pub fn stream(apps: Vec<u32>) -> impl Stream<Item = Meters> {
    crate::stream::channel(4, async move |mut out| {
        use futures::{SinkExt, StreamExt};
        let (tx, mut rx) = futures::channel::mpsc::unbounded();
        let spawned = std::thread::Builder::new()
            .name("kestrel-meters".into())
            .spawn(move || {
                if let Err(e) = run(&apps, tx) {
                    log::warn!("meters: {e}");
                }
            });
        if spawned.is_err() {
            return;
        }
        while let Some(v) = rx.next().await {
            if out.send(v).await.is_err() {
                return;
            }
        }
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn decibel_scale() {
        assert_eq!(super::shown(0.0), 0.0);
        assert!((super::shown(1.0) - 1.0).abs() < 1e-6);
        // -20 dB (0.1, speech) reads two thirds of the way, not a tenth.
        assert!((super::shown(0.1) - 2.0 / 3.0).abs() < 1e-3);
    }
}
