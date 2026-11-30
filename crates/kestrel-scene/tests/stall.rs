//! The point of the render thread: a logic thread that stalls for 200 ms does not stop an
//! animation it already committed. Wall clock, real threads.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kestrel_scene::{Content, Frame, FrameClock, LayerId, Motion, Prop, Rect, Sink, Transaction};

/// A display refreshing every `period` (stands in for frame callbacks).
struct Vsync {
    period: Duration,
    next: Option<Instant>,
}

impl FrameClock for Vsync {
    fn next_frame(&mut self) -> Instant {
        let now = Instant::now();
        let mut at = self.next.unwrap_or(now);
        while at < now {
            at += self.period;
        }
        std::thread::sleep(at - now);
        self.next = Some(at + self.period);
        at
    }
}

/// Where the watched layer was drawn in each presented frame.
#[derive(Clone, Default)]
struct Recorder(Arc<Mutex<Vec<(Instant, f32)>>>);

impl Sink for Recorder {
    fn present(&mut self, frame: Frame<'_>) -> bool {
        if let Some(c) = frame.draw_list.last()
            && let Ok(mut v) = self.0.lock()
        {
            v.push((frame.time, c.rect.x));
        }
        true
    }
}

fn busy(d: Duration) {
    let end = Instant::now() + d;
    while Instant::now() < end {
        std::hint::spin_loop();
    }
}

#[test]
fn a_stalled_logic_thread_does_not_stop_animation() {
    const PERIOD: Duration = Duration::from_millis(8);
    let rec = Recorder::default();
    let (mut client, _render) = kestrel_scene::spawn(
        400,
        100,
        Vsync {
            period: PERIOD,
            next: None,
        },
        rec.clone(),
    )
    .expect("render thread");

    let mut tx = Transaction::new();
    let dot: LayerId = client.create(&mut tx, None, Content::RoundedRect);
    tx.frame(dot, Rect::new(0.0, 40.0, 20.0, 20.0), None)
        .radius(dot, [10.0; 4], None)
        .animate(
            dot,
            Prop::X,
            360.0,
            Motion::EaseOut(Duration::from_millis(400)),
        );
    client.commit(tx);

    // The logic thread is now busy for 200 ms: no commits, no reads, a core spinning.
    let stall_start = Instant::now();
    busy(Duration::from_millis(200));
    let stall_end = Instant::now();

    // Clicking where the dot is drawn now hits it (presented values, not the model's 360).
    let shown = client.presented(dot).expect("drawn");
    assert!(shown.rect.x > 0.0 && shown.rect.x < 360.0, "{shown:?}");
    assert_eq!(client.hit_test(shown.rect.x + 10.0, 50.0), Some(dot));

    std::thread::sleep(Duration::from_millis(300));
    let frames = rec.0.lock().expect("recorder").clone();
    let during: Vec<f32> = frames
        .iter()
        .filter(|(t, _)| *t >= stall_start && *t <= stall_end)
        .map(|(_, x)| *x)
        .collect();
    // 200 ms at 8 ms is 25 refreshes; allow for a loaded test machine.
    assert!(
        during.len() >= 15,
        "only {} frames during the stall",
        during.len()
    );
    assert!(
        during.windows(2).all(|w| w[1] > w[0]),
        "motion paused during the stall: {during:?}"
    );
    // Consecutive presented frames are one refresh apart: none was skipped.
    let times: Vec<Instant> = frames.iter().map(|(t, _)| *t).collect();
    let longest = times.windows(2).map(|w| w[1] - w[0]).max().expect("frames");
    assert!(longest <= PERIOD * 3, "a frame took {longest:?}");
    assert_eq!(frames.last().map(|f| f.1), Some(360.0));
    assert!(client.frames() as usize >= frames.len());
}

#[test]
fn idle_render_thread_presents_nothing() {
    let rec = Recorder::default();
    let (mut client, _render) = kestrel_scene::spawn(
        100,
        100,
        Vsync {
            period: Duration::from_millis(8),
            next: None,
        },
        rec.clone(),
    )
    .expect("render thread");
    let mut tx = Transaction::new();
    let r = client.create(&mut tx, None, Content::Rect);
    tx.frame(r, Rect::new(10.0, 10.0, 10.0, 10.0), None);
    client.commit(tx);
    std::thread::sleep(Duration::from_millis(100));
    // One frame for the change, then parked: no more frames (and no wakeups) while idle.
    assert_eq!(client.frames(), 1);
}
