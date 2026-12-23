//! Event sounds (and the microphone test's playback) as PipeWire playback streams: one
//! short stream per sound, fed from the decoded samples, drained and closed when they end
//! (pw-cat's playback: write until the data runs out, `pw_stream_flush(drain)`, close on
//! `drained`). The stream carries the event role, so the session's policy applies to it, and
//! the level asked is applied to the samples (a linear gain, as PulseAudio's sample playing
//! applied it).

use super::{Later, Msg};
use crate::sounds::Pcm;
use pipewire as pw;
use pw::properties::PropertiesBox;
use pw::spa;
use pw::stream::{Stream, StreamFlags, StreamListener, StreamRc, StreamState};
use std::sync::Arc;

/// A sound playing; dropping it closes its stream (and its late end goes unsent).
pub(super) struct Playing {
    // Declared before what it listens to, so it is dropped first (fields and tuple elements
    // drop in order): destroying a PipeWire object unlinks its listeners' hooks, and a listener
    // dropped after it unlinked its hook again through the freed object, a use-after-free that
    // segfaulted the audio thread after a notification sound (2026-12-16 11:35:22).
    _listener: StreamListener<Feed>,
    stream: StreamRc,
    _late: Later,
}

impl Drop for Playing {
    fn drop(&mut self) {
        let _ = self.stream.disconnect();
    }
}

struct Feed {
    id: u64,
    pcm: Arc<Pcm>,
    /// The next sample to write.
    at: usize,
    gain: f32,
    flushed: bool,
    /// Said to be over (once).
    over: bool,
    tx: pw::channel::Sender<Msg>,
}

impl Feed {
    fn end(&mut self) {
        if !self.over {
            self.over = true;
            let _ = self.tx.send(Msg::Played(self.id));
        }
    }
}

/// Channel positions for `n` channels (the sound theme's files are mono or stereo).
fn positions(n: u8) -> Option<[u32; spa::param::audio::MAX_CHANNELS]> {
    use spa::sys::*;
    let layout: &[u32] = match n {
        1 => &[SPA_AUDIO_CHANNEL_MONO],
        2 => &[SPA_AUDIO_CHANNEL_FL, SPA_AUDIO_CHANNEL_FR],
        3..=8 => &[
            SPA_AUDIO_CHANNEL_FL,
            SPA_AUDIO_CHANNEL_FR,
            SPA_AUDIO_CHANNEL_FC,
            SPA_AUDIO_CHANNEL_LFE,
            SPA_AUDIO_CHANNEL_RL,
            SPA_AUDIO_CHANNEL_RR,
            SPA_AUDIO_CHANNEL_SL,
            SPA_AUDIO_CHANNEL_SR,
        ][..usize::from(n)],
        _ => return None,
    };
    let mut p = [0; spa::param::audio::MAX_CHANNELS];
    p[..layout.len()].copy_from_slice(layout);
    Some(p)
}

/// Writes the next samples into the stream's buffer; at the end, asks it to drain.
fn fill(s: &Stream, f: &mut Feed) {
    let Some(mut buffer) = s.dequeue_buffer() else {
        return;
    };
    let ch = usize::from(f.pcm.channels.max(1));
    let stride = 2 * ch;
    let Some(d) = buffer.datas_mut().first_mut() else {
        return;
    };
    let mut frames = 0;
    if let Some(out) = d.data() {
        let left = (f.pcm.samples.len() - f.at) / ch;
        frames = (out.len() / stride).min(left);
        let src = &f.pcm.samples[f.at..f.at + frames * ch];
        for (o, &v) in out.as_chunks_mut::<2>().0.iter_mut().zip(src) {
            let v = (f32::from(v) * f.gain)
                .round()
                .clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16;
            o.copy_from_slice(&v.to_le_bytes());
        }
        f.at += frames * ch;
    }
    let c = d.chunk_mut();
    *c.offset_mut() = 0;
    *c.stride_mut() = stride as i32;
    *c.size_mut() = (frames * stride) as u32;
    drop(buffer);
    if (f.pcm.samples.len() - f.at) / ch == 0 && !f.flushed {
        f.flushed = true;
        let _ = s.flush(true);
    }
}

/// Starts playing `pcm` at `volume` (0 to 1); `Msg::Played(id)` follows when it has played,
/// failed, or (no output to play on) its time plus a margin has passed.
pub(super) fn start(
    core: &pw::core::CoreRc,
    rt: &tokio::runtime::Handle,
    id: u64,
    pcm: Arc<Pcm>,
    volume: f32,
    tx: &pw::channel::Sender<Msg>,
) -> Option<Playing> {
    let name = pcm.file.display().to_string();
    let Some(position) = positions(pcm.channels) else {
        log::warn!("sound {name}: unplayable format");
        return None;
    };
    let mut p = PropertiesBox::new();
    p.insert(*pw::keys::MEDIA_TYPE, "Audio");
    p.insert(*pw::keys::MEDIA_CATEGORY, "Playback");
    p.insert(*pw::keys::MEDIA_ROLE, "Notification");
    p.insert(*pw::keys::MEDIA_NAME, name.as_str());
    p.insert(*pw::keys::APP_NAME, "kestrel");
    p.insert("event.id", name.as_str());
    // Its loudness is kestrel's own (Settings > Sound's alert volume, `gain`): WirePlumber
    // neither restores a remembered volume onto it nor remembers one from it. It keys that
    // memory by role, shared by every app's notification sounds, and had kept 0.3 % (-50 dB)
    // there: every ding played, inaudible (2026-12-03). WirePlumber's state-stream.lua skips a
    // stream whose `state.restore-props` is "false".
    p.insert("state.restore-props", "false");
    let stream = StreamRc::new(core.clone(), "kestrel sound", p).ok()?;
    let (length, rate, channels) = (pcm.duration(), pcm.rate, pcm.channels);
    let feed = Feed {
        id,
        pcm,
        at: 0,
        gain: volume.clamp(0.0, 1.0),
        flushed: false,
        over: false,
        tx: tx.clone(),
    };
    let listener = stream
        .add_local_listener_with_user_data(feed)
        .state_changed(|_, f, _, new| {
            if let StreamState::Error(e) = &new {
                log::warn!("sound {}: {e}", f.pcm.file.display());
                f.end();
            }
        })
        .process(fill)
        .drained(|_, f| f.end())
        .register()
        .ok()?;
    let mut info = spa::param::audio::AudioInfoRaw::new();
    info.set_format(spa::param::audio::AudioFormat::S16LE);
    info.set_rate(rate);
    info.set_channels(u32::from(channels));
    info.set_position(position);
    let format = spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &spa::pod::Value::Object(spa::pod::Object {
            type_: spa::sys::SPA_TYPE_OBJECT_Format,
            id: spa::sys::SPA_PARAM_EnumFormat,
            properties: info.into(),
        }),
    )
    .ok()?
    .0
    .into_inner();
    let mut params = [spa::pod::Pod::from_bytes(&format)?];
    stream
        .connect(
            spa::utils::Direction::Output,
            None,
            StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS,
            &mut params,
        )
        .ok()?;
    // With no output to play on, the stream would wait for one for good: it is closed once
    // its time has passed with a margin.
    let late = Later::new(
        rt,
        length + std::time::Duration::from_secs(3),
        tx,
        Msg::Played(id),
    );
    Some(Playing {
        _listener: listener,
        stream,
        _late: late,
    })
}
