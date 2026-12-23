//! Recording from a microphone for a few seconds (Settings > Sound's microphone test): a
//! capture stream on the default source, at 48 kHz mono, kept in memory.

use super::{Later, Msg, Reply, capture};
use pipewire as pw;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// A recording under way: its stream, what it has heard, how many samples it wants, and who
/// is waiting for it.
pub(super) struct Recording {
    _capture: capture::Capture,
    /// The stall limit's `RecordEnd`, set once the stream runs; unsent once this is finished.
    late: Rc<RefCell<Option<Later>>>,
    heard: Rc<RefCell<Vec<i16>>>,
    wanted: usize,
    reply: Reply<Result<Arc<crate::sounds::Pcm>, String>>,
}

const RATE: u32 = 48_000;

/// Starts recording `secs` seconds from the default microphone; `Msg::RecordEnd` comes when
/// that much sound has arrived (counted in sound, not on a clock: the microphone takes a
/// moment to start), or two seconds late if the microphone stalls.
pub(super) fn record(
    core: &pw::core::CoreRc,
    rt: &tokio::runtime::Handle,
    secs: u32,
    reply: Reply<Result<Arc<crate::sounds::Pcm>, String>>,
    tx: &pw::channel::Sender<Msg>,
) -> Option<Recording> {
    let wanted = secs as usize * RATE as usize;
    let heard = Rc::new(RefCell::new(Vec::with_capacity(wanted)));
    let (h, full) = (heard.clone(), tx.clone());
    let mut said = false;
    let on_samples = move |s: &[f32], _rate: u32| {
        let mut h = h.borrow_mut();
        h.extend(
            s.iter()
                .map(|&v| (v.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16),
        );
        if h.len() >= wanted && !said {
            said = true;
            let _ = full.send(Msg::RecordEnd);
        }
    };
    let late = Rc::new(RefCell::new(None));
    let (timer, ended, rt) = (late.clone(), tx.clone(), rt.clone());
    let on_state = move |st: &pw::stream::StreamState| match st {
        pw::stream::StreamState::Streaming => {
            let mut timer = timer.borrow_mut();
            if timer.is_none() {
                let after = std::time::Duration::from_secs(u64::from(secs) + 2);
                *timer = Some(Later::new(&rt, after, &ended, Msg::RecordEnd));
            }
        }
        pw::stream::StreamState::Error(e) => {
            log::warn!("microphone test: {e}");
            let _ = ended.send(Msg::RecordEnd);
        }
        _ => {}
    };
    // Delivered every 50 ms (the latency asked of the graph).
    let latency = format!("{}/{RATE}", RATE / 20);
    let Some(capture) = capture::start(
        core,
        "kestrel microphone test",
        &[
            (*pw::keys::APP_NAME, "kestrel"),
            (*pw::keys::MEDIA_NAME, "kestrel microphone test"),
            (*pw::keys::NODE_LATENCY, latency.as_str()),
        ],
        Some(RATE),
        pw::stream::StreamFlags::empty(),
        on_samples,
        on_state,
    ) else {
        reply.send(Err("The microphone could not be opened".into()));
        return None;
    };
    Some(Recording {
        _capture: capture,
        late,
        heard,
        wanted,
        reply,
    })
}

/// The microphone test is over: its stream closed and what it heard handed back.
pub(super) fn finish_recording(r: Recording) {
    let Recording {
        _capture: capture,
        late,
        heard,
        wanted,
        reply,
    } = r;
    // The stream closed first: nothing is added after this, and its stall limit goes unsent.
    drop(capture);
    drop(late.take());
    let mut samples = std::mem::take(&mut *heard.borrow_mut());
    samples.truncate(wanted);
    let pcm = crate::sounds::Pcm {
        file: "microphone-test".into(),
        rate: RATE,
        channels: 1,
        samples,
    };
    reply.send(if pcm.samples.is_empty() {
        Err("The microphone could not be recorded".into())
    } else {
        Ok(Arc::new(pcm))
    });
}
