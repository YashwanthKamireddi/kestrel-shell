//! A render thread at rest: once what was committed is drawn, it parks and presents nothing.
//! Wall clock, real threads.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kestrel_scene::{Content, Frame, FrameClock, Rect, Sink, Transaction};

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
    tx.frame(r, Rect::new(10.0, 10.0, 10.0, 10.0));
    client.commit(tx);
    // The change's frame, however long a loaded machine takes to draw it (a fixed 100 ms wait
    // failed the gate under load with no frame yet: the test, not the thread).
    let start = Instant::now();
    while client.frames() == 0 && start.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(client.frames(), 1, "the change is drawn");
    // Then parked: no more frames (and no wakeups) while idle, a dozen vsync periods on.
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(client.frames(), 1);
}
