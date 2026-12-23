//! A mono capture stream on PipeWire, handing its samples over as they arrive: the
//! microphone test, the Sound page's meters and the music visualiser are each one.
//!
//! Built as PipeWire's own audio-capture example and pw-cat's record mode: a `pw_stream` with
//! one 32-bit float channel (PipeWire's adapter mixes the source down and resamples to the
//! rate asked), connected with AUTOCONNECT so WirePlumber links it (to the default source, or
//! to what `target.object` / `stream.capture.sink` name). Its callbacks run on the thread's own
//! main loop (no RT_PROCESS: nothing here needs the realtime thread).

use pipewire as pw;
use pw::properties::PropertiesBox;
use pw::spa;
use pw::stream::{StreamFlags, StreamListener, StreamRc, StreamState};

/// The running stream; dropping it disconnects it.
pub(crate) struct Capture {
    // Declared before what it listens to, so it is dropped first (fields and tuple elements
    // drop in order): destroying a PipeWire object unlinks its listeners' hooks, and a listener
    // dropped after it unlinked its hook again through the freed object, a use-after-free (`audio::play::Playing`).
    _listener: StreamListener<Feed>,
    stream: StreamRc,
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.stream.disconnect();
    }
}

/// What a capture stream calls with each buffer's samples and the rate.
type OnSamples = Box<dyn FnMut(&[f32], u32)>;

pub(crate) struct Feed {
    /// The negotiated rate (samples a second).
    rate: u32,
    samples: Vec<f32>,
    on_samples: OnSamples,
    on_state: Box<dyn FnMut(&StreamState)>,
}

/// One channel of 32-bit floats at `rate` (None: the graph's own rate).
pub(crate) fn format_pod(rate: Option<u32>) -> Option<Vec<u8>> {
    let mut info = spa::param::audio::AudioInfoRaw::new();
    info.set_format(spa::param::audio::AudioFormat::F32LE);
    info.set_channels(1);
    if let Some(r) = rate {
        info.set_rate(r);
    }
    let mut position = [0; spa::param::audio::MAX_CHANNELS];
    position[0] = spa::sys::SPA_AUDIO_CHANNEL_MONO;
    info.set_position(position);
    let obj = spa::pod::Object {
        type_: spa::sys::SPA_TYPE_OBJECT_Format,
        id: spa::sys::SPA_PARAM_EnumFormat,
        properties: info.into(),
    };
    spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &spa::pod::Value::Object(obj),
    )
    .ok()
    .map(|(c, _)| c.into_inner())
}

/// Starts capturing. `props` are the stream's properties beyond its media type and category;
/// `on_samples` gets each buffer's samples with the rate, `on_state` each state change.
pub(crate) fn start(
    core: &pw::core::CoreRc,
    name: &str,
    props: &[(&str, &str)],
    rate: Option<u32>,
    flags: StreamFlags,
    on_samples: impl FnMut(&[f32], u32) + 'static,
    on_state: impl FnMut(&StreamState) + 'static,
) -> Option<Capture> {
    let mut p = PropertiesBox::new();
    p.insert(*pw::keys::MEDIA_TYPE, "Audio");
    p.insert(*pw::keys::MEDIA_CATEGORY, "Capture");
    for (k, v) in props {
        p.insert(*k, *v);
    }
    let stream = StreamRc::new(core.clone(), name, p).ok()?;
    let feed = Feed {
        rate: rate.unwrap_or(48_000),
        samples: Vec::new(),
        on_samples: Box::new(on_samples),
        on_state: Box::new(on_state),
    };
    let listener = stream
        .add_local_listener_with_user_data(feed)
        .state_changed(|_, f, _, new| (f.on_state)(&new))
        .param_changed(|_, f, id, param| {
            let Some(param) = param else {
                return;
            };
            if id != spa::param::ParamType::Format.as_raw() {
                return;
            }
            let mut info = spa::param::audio::AudioInfoRaw::new();
            if info.parse(param).is_ok() && info.rate() > 0 {
                f.rate = info.rate();
            }
        })
        .process(|s, f| {
            let Some(mut buffer) = s.dequeue_buffer() else {
                return;
            };
            let Some(d) = buffer.datas_mut().first_mut() else {
                return;
            };
            let (offset, size) = (d.chunk().offset() as usize, d.chunk().size() as usize);
            f.samples.clear();
            if let Some(bytes) = d.data() {
                let end = offset.saturating_add(size).min(bytes.len());
                let start = offset.min(end);
                f.samples.extend(
                    bytes[start..end]
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|c| f32::from_le_bytes(*c)),
                );
            }
            drop(buffer);
            if !f.samples.is_empty() {
                let rate = f.rate;
                let samples = std::mem::take(&mut f.samples);
                (f.on_samples)(&samples, rate);
                f.samples = samples;
            }
        })
        .register()
        .ok()?;
    let format = format_pod(rate)?;
    let mut params = [spa::pod::Pod::from_bytes(&format)?];
    stream
        .connect(
            spa::utils::Direction::Input,
            None,
            StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS | flags,
            &mut params,
        )
        .ok()?;
    Some(Capture {
        stream,
        _listener: listener,
    })
}
