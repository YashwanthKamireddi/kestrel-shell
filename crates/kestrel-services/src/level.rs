//! What the sound playing right now is made of, about 30 times a second, for the music
//! visualiser: its energy in four frequency bands (bass, low mids, high mids, treble), like
//! cava. A small record stream on the default output's monitor (16 kHz mono) feeds a 512-sample
//! window; each band is the summed spectrum over its bins, auto-levelled so quiet and loud music
//! both fill the bars. It reads the speakers, never a microphone, so it does not count as
//! "recording" in the privacy indicator. The stream exists only while someone listens to this.

use futures::Stream;
use pipewire as pw;

/// Samples per second, and per analysis window (~32 ms).
const RATE: u32 = 16_000;
const WINDOW: usize = 512;
/// The bands' edges in Hz.
const BANDS: [(f32, f32); 4] = [
    (40.0, 200.0),
    (200.0, 800.0),
    (800.0, 2_500.0),
    (2_500.0, 7_000.0),
];

/// Energy per band, 0 to 1.
pub type Bands = [f32; 4];

/// The Hann window, computed once.
static HANN: std::sync::LazyLock<Vec<f32>> = std::sync::LazyLock::new(|| {
    (0..WINDOW)
        .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / WINDOW as f32).cos())
        .collect()
});

/// The FFT's twiddles for `WINDOW` points: e^(-2πik/N) for k < N/2.
static TWIDDLES: std::sync::LazyLock<Vec<(f32, f32)>> = std::sync::LazyLock::new(|| {
    (0..WINDOW / 2)
        .map(|k| {
            let w = -std::f32::consts::TAU * k as f32 / WINDOW as f32;
            (w.cos(), w.sin())
        })
        .collect()
});

/// The spectrum of one `WINDOW`-sample window, Hann-windowed: each bin's magnitude, bins 0 to
/// N/2. An iterative radix-2 FFT, N log N (4.6 k butterflies for 512): the bands' bins summed
/// one by one were 229 DFT bins × 512 samples, 117 k complex steps a window, 30 windows a
/// second, and the largest part of the shell's CPU while music played (perf in the rig,
/// 2026-12-18: 44 % of kestrel's samples).
fn spectrum(x: &[f32]) -> Vec<f32> {
    let n = WINDOW;
    let bits = n.trailing_zeros();
    let mut re = vec![0f32; n];
    let mut im = vec![0f32; n];
    // In bit-reversed order, windowed.
    for (i, (&v, &h)) in x.iter().zip(HANN.iter()).take(n).enumerate() {
        let j = i.reverse_bits() >> (usize::BITS - bits);
        re[j] = v * h;
    }
    let tw = &*TWIDDLES;
    let mut len = 2;
    while len <= n {
        let half = len / 2;
        let step = n / len;
        for start in (0..n).step_by(len) {
            for k in 0..half {
                let (wr, wi) = tw[k * step];
                let (a, b) = (start + k, start + k + half);
                let (xr, xi) = (re[b] * wr - im[b] * wi, re[b] * wi + im[b] * wr);
                re[b] = re[a] - xr;
                im[b] = im[a] - xi;
                re[a] += xr;
                im[a] += xi;
            }
        }
        len *= 2;
    }
    (0..=n / 2)
        .map(|k| (re[k] * re[k] + im[k] * im[k]).sqrt())
        .collect()
}

/// The bands of one window of samples: each band the mean magnitude of its bins in the
/// window's spectrum (`spectrum`).
fn analyse(x: &[f32], gain: &mut [f32; 4]) -> Bands {
    let n = x.len() as f32;
    let hz = RATE as f32 / n;
    let mags = spectrum(x);
    let mut out = [0f32; 4];
    for (b, &(lo, hi)) in BANDS.iter().enumerate() {
        let (k0, k1) = (
            (lo / hz).floor().max(1.0) as usize,
            ((hi / hz).ceil() as usize).min(mags.len() - 1),
        );
        let sum: f32 = mags[k0..=k1].iter().sum();
        let e = sum / (k1 - k0 + 1) as f32;
        // Auto-level: each band remembers its recent peak (slowly forgotten) and is shown
        // against it, so every band moves whatever the music's loudness.
        gain[b] = (gain[b] * 0.995).max(e).max(0.02);
        out[b] = (e / gain[b]).clamp(0.0, 1.0);
    }
    out
}

/// Measures until nobody listens any more, or the stream or PipeWire fails.
fn run(out: futures::channel::mpsc::UnboundedSender<Bands>) -> Result<(), pw::Error> {
    pw::init();
    let ml = pw::main_loop::MainLoopRc::new(None)?;
    let ctx = pw::context::ContextRc::new(&ml, None)?;
    let core = ctx.connect_rc(None)?;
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
    let mut buf: Vec<f32> = Vec::with_capacity(WINDOW * 2);
    let mut gain = [0.02f32; 4];
    let (done, failed) = (ml.downgrade(), ml.downgrade());
    let on_samples = move |s: &[f32], _rate: u32| {
        buf.extend_from_slice(s);
        // The newest full window; older samples are dropped (the bars show now, not then).
        if buf.len() >= WINDOW {
            let bands = analyse(&buf[buf.len() - WINDOW..], &mut gain);
            buf.clear();
            // Nobody listening any more: stop measuring.
            if out.unbounded_send(bands).is_err()
                && let Some(ml) = done.upgrade()
            {
                ml.quit();
            }
        }
    };
    let on_state = move |st: &pw::stream::StreamState| {
        if matches!(st, pw::stream::StreamState::Error(_))
            && let Some(ml) = failed.upgrade()
        {
            ml.quit();
        }
    };
    // The default output's sound (`stream.capture.sink`, following the default as it
    // changes), never keeping a suspended output awake (`node.passive`, as pipewire-pulse
    // sets for PulseAudio's DONT_INHIBIT_AUTO_SUSPEND), about one window per wakeup.
    let latency = format!("{WINDOW}/{RATE}");
    let _capture = crate::audio::capture::start(
        &core,
        "music level",
        &[
            (*pw::keys::APP_NAME, "kestrel visualiser"),
            (*pw::keys::STREAM_CAPTURE_SINK, "true"),
            (*pw::keys::NODE_PASSIVE, "in-follow"),
            (*pw::keys::NODE_LATENCY, latency.as_str()),
        ],
        Some(RATE),
        pw::stream::StreamFlags::empty(),
        on_samples,
        on_state,
    )
    .ok_or(pw::Error::CreationFailed)?;
    ml.run();
    Ok(())
}

/// The four bands, about 30 readings a second, while the stream is polled.
/// The newest bands, for the frame clock to read (no message per reading: each one ran the
/// shell's whole update, a third of the visualiser's cost).
static LATEST: std::sync::Mutex<Bands> = std::sync::Mutex::new([0.0; 4]);

/// The newest reading.
pub fn latest() -> Bands {
    LATEST.lock().map(|b| *b).unwrap_or_default()
}

/// Called after each new reading (set once; later calls are ignored): whoever draws from
/// `latest` is told there is news, with no message through the shell's update (the shell wakes
/// the render threads whose bars follow the sound).
static ON_READING: std::sync::OnceLock<fn()> = std::sync::OnceLock::new();

/// Sets what is called after each new reading (see `ON_READING`).
pub fn on_reading(f: fn()) {
    let _ = ON_READING.set(f);
}

/// Listens while polled, keeping `latest()` current; yields nothing.
pub fn stream() -> impl Stream<Item = Bands> {
    crate::stream::channel(4, async |_out| {
        use futures::StreamExt;
        let (tx, mut rx) = futures::channel::mpsc::unbounded();
        let spawned = std::thread::Builder::new()
            .name("kestrel-level".into())
            .spawn(move || {
                if let Err(e) = run(tx) {
                    log::warn!("visualiser: {e}");
                }
            });
        if spawned.is_err() {
            return;
        }
        // Dropping rx (the stream no longer polled) makes the thread's next send fail: it stops.
        while let Some(v) = rx.next().await {
            if let Ok(mut b) = LATEST.lock() {
                *b = v;
            }
            if let Some(f) = ON_READING.get() {
                f();
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::{HANN, WINDOW, spectrum};

    /// The FFT's magnitudes are the direct DFT's (what the bands were summed from before).
    #[test]
    fn the_fft_is_the_dft() {
        let x: Vec<f32> = (0..WINDOW)
            .map(|i| {
                let t = i as f32 / 16_000.0;
                (std::f32::consts::TAU * 440.0 * t).sin()
                    + 0.3 * (std::f32::consts::TAU * 3_000.0 * t).sin()
                    + 0.1 * ((i * 7919) % 13) as f32 / 13.0
            })
            .collect();
        let fast = spectrum(&x);
        for k in [1usize, 14, 15, 96, 200, 256] {
            let w = std::f32::consts::TAU * k as f32 / WINDOW as f32;
            let (mut re, mut im) = (0f32, 0f32);
            for (i, (&v, &h)) in x.iter().zip(HANN.iter()).enumerate() {
                re += v * h * (w * i as f32).cos();
                im -= v * h * (w * i as f32).sin();
            }
            let slow = (re * re + im * im).sqrt();
            assert!(
                (fast[k] - slow).abs() <= 1e-2 * slow.max(1.0),
                "bin {k}: {} vs {slow}",
                fast[k]
            );
        }
    }
}
