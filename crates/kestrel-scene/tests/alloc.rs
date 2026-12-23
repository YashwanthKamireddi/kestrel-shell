//! No allocation per frame in the steady state: applying a frame's changes, building the draw
//! list, finding damage and rasterising reuse what earlier frames allocated.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Arc;
use std::time::{Duration, Instant};

use kestrel_scene::{Compositor, Content, Ids, Op, Prop, Rect, Transaction};
use tiny_skia::Pixmap;

struct Counting;

thread_local! {
    /// `Some(n)`: counting on this thread.
    static COUNT: Cell<Option<u64>> = const { Cell::new(None) };
}

fn bump() {
    let _ = COUNT.try_with(|c| c.set(c.get().map(|n| n + 1)));
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        bump();
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new: usize) -> *mut u8 {
        bump();
        unsafe { System.realloc(ptr, layout, new) }
    }
}

#[global_allocator]
static A: Counting = Counting;

/// Counts allocations over 120 frames that each change something, after 10 warm-up frames, and
/// checks that each of them had something to draw. `radius` 0 keeps every shape off
/// tiny-skia's path scanner.
fn count(radius: f32) -> u64 {
    let shape = if radius > 0.0 {
        Content::RoundedRect
    } else {
        Content::Rect
    };
    let mut comp = Compositor::new(640, 360).expect("size");
    let mut ids = Ids::new();
    let mut img = Pixmap::new(8, 8).expect("size");
    img.fill(tiny_skia::Color::from_rgba8(200, 100, 50, 255));
    let mut tx = Transaction::new();
    let bg = ids.create(&mut tx, None, Content::Rect);
    tx.frame(bg, Rect::new(0.0, 0.0, 640.0, 360.0));
    let panel = ids.create(&mut tx, None, shape.clone());
    tx.frame(panel, Rect::new(40.0, 40.0, 300.0, 200.0))
        .radius(panel, [radius; 4])
        .clip(panel, Rect::new(0.0, 0.0, 300.0, 10.0));
    let pic = ids.create(&mut tx, Some(panel), Content::Image(Arc::new(img)));
    tx.frame(pic, Rect::new(16.0, 40.0, 64.0, 64.0))
        .radius(pic, [radius; 4]);
    let dot = ids.create(&mut tx, None, shape);
    tx.frame(dot, Rect::new(0.0, 300.0, 24.0, 24.0))
        .radius(dot, [radius; 4]);
    if radius > 0.0 {
        let text = ids.create(
            &mut tx,
            Some(panel),
            Content::Text(std::sync::Arc::new(kestrel_scene::text::TextRun::new(
                "Hello", 14.0, 400,
            ))),
        );
        tx.frame(text, Rect::new(16.0, 16.0, 120.0, 14.0));
    }
    comp.apply(tx.into_ops());
    // Every frame moves, clips, fades and recolours something: its changes made beforehand,
    // so what is counted is the compositor's work, not the making of them.
    let changes: Vec<Vec<Op>> = (1..=130)
        .map(|i| {
            let f = i as f32 / 130.0;
            let mut tx = Transaction::new();
            tx.set(panel, Prop::ClipHeight, 10.0 + 190.0 * f)
                .set(dot, Prop::X, 600.0 * f)
                .set(pic, Prop::Opacity, 1.0 - 0.8 * f)
                .set(bg, Prop::Red, 0.5 * f);
            tx.into_ops()
        })
        .collect();
    let mut changes = changes.into_iter();

    let mut t = Instant::now();
    for ops in changes.by_ref().take(10) {
        t += Duration::from_micros(16_667);
        comp.apply(ops);
        comp.frame(t);
    }
    COUNT.with(|c| c.set(Some(0)));
    let mut drawn = 0;
    for ops in changes {
        t += Duration::from_micros(16_667);
        comp.apply(ops);
        drawn += usize::from(comp.frame(t));
    }
    let n = COUNT.with(|c| c.replace(None)).unwrap_or(0);
    assert_eq!(drawn, 120, "every frame had damage");
    n
}

/// Applying changes, the tree walk, damage, clearing, rectangles and images: none of it
/// allocates once warm.
#[test]
fn steady_state_frames_do_not_allocate() {
    let n = count(0.0);
    assert_eq!(n, 0, "{n} allocations in 120 changing frames");
}

/// Rounded shapes go through tiny-skia's anti-aliased path scanner, which allocates its
/// coverage rows (`AlphaRuns::new`, two `Vec`s) and its edge list on every `fill_path`. That is
/// inside the vendored tiny-skia, not this crate (docs/design/RENDER-THREAD.md, "Allocation").
/// This keeps the count from growing.
#[test]
fn rounded_fills_allocate_only_in_the_path_scanner() {
    let per_frame = count(8.0) as f64 / 120.0;
    eprintln!("rounded scene: {per_frame:.1} allocations per frame");
    assert!(per_frame <= 16.0, "{per_frame} allocations per frame");
}
