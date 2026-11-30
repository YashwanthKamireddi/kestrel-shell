//! The render thread takes what was committed as late as it can: after the compositor's
//! go-ahead for the frame, right before drawing it. A change committed while it waited for that
//! go-ahead is in the very next frame (it was a frame late: applied before the wait, the
//! inbox was not looked at again until the frame after).

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kestrel_scene::{Content, Frame, FrameClock, LayerId, Rect, Sink, Transaction};

/// A frame clock that waits for the test's go (a frame callback), saying when it starts to.
struct Gate {
    waiting: Sender<()>,
    go: Receiver<Instant>,
}

impl FrameClock for Gate {
    fn next_frame(&mut self) -> Instant {
        let _ = self.waiting.send(());
        self.go
            .recv_timeout(Duration::from_secs(5))
            .unwrap_or_else(|_| Instant::now())
    }
}

/// Each presented frame: its time and where the watched layer was.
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

fn presented(rec: &Recorder, n: usize) -> Vec<(Instant, f32)> {
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        let v = rec.0.lock().expect("recorder").clone();
        if v.len() >= n || Instant::now() > until {
            return v;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// A display refreshing every 2 ms that counts the frames which showed nothing.
struct Fast(Arc<Mutex<u32>>);

impl FrameClock for Fast {
    fn next_frame(&mut self) -> Instant {
        std::thread::sleep(Duration::from_millis(2));
        Instant::now()
    }

    fn idle(&mut self) {
        if let Ok(mut n) = self.0.lock() {
            *n += 1;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Moves its layer 10 px a frame for `moves` frames, then waits there for `waits` frames still
/// saying it moves (an animation between visible steps), then rests; `news` makes it move once
/// more.
struct Mover {
    step: Mutex<(u32, u32)>,
    moves: u32,
    waits: u32,
    news: std::sync::atomic::AtomicBool,
}

impl kestrel_scene::Driver for Mover {
    fn step(&self, _: Instant, set: &mut dyn FnMut(kestrel_scene::Prop, f32)) -> bool {
        let mut s = self.step.lock().expect("step");
        if self.news.swap(false, std::sync::atomic::Ordering::Relaxed) {
            s.1 += 1;
            set(kestrel_scene::Prop::X, 10.0 * (s.0 + s.1) as f32);
            return true;
        }
        if s.0 < self.moves {
            s.0 += 1;
            set(kestrel_scene::Prop::X, 10.0 * s.0 as f32);
            return true;
        }
        if s.1 < self.waits {
            s.1 += 1;
            return true;
        }
        false
    }
}

#[test]
fn a_driven_layer_moves_each_frame_rests_without_spinning_and_wakes_for_news() {
    let idle = Arc::new(Mutex::new(0));
    let rec = Recorder::default();
    let (mut client, _render) =
        kestrel_scene::spawn(200, 100, Fast(idle.clone()), rec.clone()).expect("render thread");
    let mover = Arc::new(Mover {
        step: Mutex::new((0, 0)),
        moves: 5,
        waits: 3,
        news: std::sync::atomic::AtomicBool::new(false),
    });
    let mut tx = Transaction::new();
    let dot: LayerId = client.create(&mut tx, None, Content::Rect);
    tx.frame(dot, Rect::new(0.0, 10.0, 20.0, 20.0), None)
        .color(dot, [1.0, 1.0, 1.0, 1.0], None)
        .drive(dot, mover.clone());
    client.commit(tx);
    let frames = presented(&rec, 5);
    std::thread::sleep(Duration::from_millis(100));
    // Each frame one step on, by the render thread alone.
    let xs: Vec<f32> = frames.iter().map(|f| f.1).collect();
    assert_eq!(xs, [10.0, 20.0, 30.0, 40.0, 50.0]);
    // The frames that showed nothing while it still moved waited their turn (no spinning),
    // and then the thread rested: no more frames.
    assert_eq!(*idle.lock().expect("idle"), 3);
    assert_eq!(client.frames(), 5);
    // News from its source: woken, one more frame.
    mover.news.store(true, std::sync::atomic::Ordering::Relaxed);
    client.waker()();
    let frames = presented(&rec, 6);
    assert_eq!(frames.last().map(|f| f.1), Some(90.0));
}

#[test]
fn a_change_made_while_waiting_for_the_frame_is_in_that_frame() {
    let (waiting_tx, waiting) = channel();
    let (go, go_rx) = channel();
    let rec = Recorder::default();
    let (mut client, _render) = kestrel_scene::spawn(
        200,
        100,
        Gate {
            waiting: waiting_tx,
            go: go_rx,
        },
        rec.clone(),
    )
    .expect("render thread");

    let mut tx = Transaction::new();
    let dot: LayerId = client.create(&mut tx, None, Content::Rect);
    tx.frame(dot, Rect::new(0.0, 10.0, 20.0, 20.0), None)
        .color(dot, [1.0, 1.0, 1.0, 1.0], None);
    client.commit(tx);
    // The thread woke for it and waits for the compositor's go-ahead.
    waiting
        .recv_timeout(Duration::from_secs(5))
        .expect("waits for its frame");
    // Meanwhile the dot moves (the pointer went somewhere during the wait).
    let mut tx = Transaction::new();
    tx.frame(dot, Rect::new(100.0, 10.0, 20.0, 20.0), None);
    client.commit(tx);
    let shown_at = Instant::now() + Duration::from_millis(16);
    go.send(shown_at).expect("go");

    let frames = presented(&rec, 1);
    assert_eq!(frames.len(), 1, "one frame");
    // The frame shows where the dot is now, at the time the clock said it is shown.
    assert_eq!(frames[0], (shown_at, 100.0));
    // Nothing is left over for a second frame.
    let _ = waiting.recv_timeout(Duration::from_millis(100));
    assert_eq!(client.frames(), 1);
}
