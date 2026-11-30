//! No allocation per frame in the steady state: stepping animations, building the draw list,
//! finding damage and rasterising reuse what earlier frames allocated.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Arc;
use std::time::{Duration, Instant};

use kestrel_scene::{Compositor, Content, Ids, Motion, Prop, Rect, Transaction};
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

/// Counts allocations over 120 animated frames after 10 warm-up frames, and checks that each of
/// them had something to draw. `radius` 0 keeps every shape off tiny-skia's path scanner.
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
    tx.frame(bg, Rect::new(0.0, 0.0, 640.0, 360.0), None);
    let panel = ids.create(&mut tx, None, shape.clone());
    tx.frame(panel, Rect::new(40.0, 40.0, 300.0, 200.0), None)
        .radius(panel, [radius; 4], None)
        .clip(panel, Rect::new(0.0, 0.0, 300.0, 10.0), None);
    let pic = ids.create(&mut tx, Some(panel), Content::Image(Arc::new(img)));
    tx.frame(pic, Rect::new(16.0, 40.0, 64.0, 64.0), None)
        .radius(pic, [radius; 4], None);
    let dot = ids.create(&mut tx, None, shape);
    tx.frame(dot, Rect::new(0.0, 300.0, 24.0, 24.0), None)
        .radius(dot, [radius; 4], None);
    if radius > 0.0 {
        let text = ids.create(
            &mut tx,
            Some(panel),
            Content::Text(std::sync::Arc::new(kestrel_scene::text::TextRun::new(
                "Hello", 14.0, 400,
            ))),
        );
        tx.frame(text, Rect::new(16.0, 16.0, 120.0, 14.0), None);
    }
    // Long animations so every measured frame moves, clips, fades and recolours something.
    let long = Motion::EaseOut(Duration::from_secs(20));
    tx.animate(panel, Prop::ClipHeight, 200.0, long)
        .animate(dot, Prop::X, 600.0, long)
        .animate(pic, Prop::Opacity, 0.2, long)
        .animate(bg, Prop::Red, 0.5, long);
    comp.apply(tx.into_ops());

    let mut t = Instant::now();
    for _ in 0..10 {
        t += Duration::from_micros(16_667);
        comp.frame(t);
    }
    COUNT.with(|c| c.set(Some(0)));
    let mut drawn = 0;
    for _ in 0..120 {
        t += Duration::from_micros(16_667);
        drawn += usize::from(comp.frame(t));
    }
    let n = COUNT.with(|c| c.replace(None)).unwrap_or(0);
    assert_eq!(drawn, 120, "every frame had damage");
    n
}

/// Stepping springs and curves, the tree walk, damage, clearing, rectangles and images: none
/// of it allocates once warm.
#[test]
fn steady_state_frames_do_not_allocate() {
    let n = count(0.0);
    assert_eq!(n, 0, "{n} allocations in 120 animated frames");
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
