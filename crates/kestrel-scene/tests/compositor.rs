//! Damage, incremental drawing and retargeting through the compositor, on a simulated clock.

use std::sync::Arc;
use std::time::{Duration, Instant};

use kestrel_scene::{Compositor, Content, Ids, LayerId, Motion, Op, Prop, Px, Rect, Transaction};
use tiny_skia::Pixmap;

/// Typical opening and closing springs (the shell's `tok::SPRING_OPEN` / `SPRING_CLOSE`).
const OPEN: (f32, f32) = (19.5, 0.85);
const CLOSE: (f32, f32) = (30.0, 0.95);

const W: u32 = 200;
const H: u32 = 160;
const REFRESH: Duration = Duration::from_micros(16_667);

struct Rig {
    comp: Compositor,
    ids: Ids,
    /// Every op ever applied, to rebuild the same scene from scratch.
    log: Vec<Op>,
    t: Instant,
}

impl Rig {
    fn new() -> Self {
        Self {
            comp: Compositor::new(W, H).expect("size"),
            ids: Ids::new(),
            log: Vec::new(),
            t: Instant::now(),
        }
    }

    fn commit(&mut self, tx: Transaction) {
        let ops = tx.into_ops();
        self.log.extend(ops.iter().cloned());
        self.comp.apply(ops);
    }

    fn frame(&mut self) -> bool {
        self.t += REFRESH;
        self.comp.frame(self.t)
    }

    /// The same scene (with every animation already at rest) drawn whole on a new target.
    fn fresh(&self) -> Pixmap {
        let mut c = Compositor::new(W, H).expect("size");
        c.apply(self.log.iter().cloned().map(|op| match op {
            Op::Set { id, prop, .. } => Op::Set {
                id,
                prop,
                to: self.comp.value(id, prop).unwrap_or(0.0),
                motion: None,
            },
            op => op,
        }));
        c.frame(self.t);
        c.pixmap().clone()
    }
}

fn changed_pixels(a: &Pixmap, b: &Pixmap) -> Vec<(i32, i32)> {
    let mut out = Vec::new();
    for (i, (pa, pb)) in a.pixels().iter().zip(b.pixels()).enumerate() {
        if pa != pb {
            out.push(((i as u32 % W) as i32, (i as u32 / W) as i32));
        }
    }
    out
}

fn scene(rig: &mut Rig) -> (LayerId, LayerId) {
    let mut tx = Transaction::new();
    let bg = rig.ids.create(&mut tx, None, Content::Rect);
    tx.frame(bg, Rect::new(0.0, 0.0, W as f32, H as f32), None)
        .color(bg, [0.1, 0.1, 0.12, 1.0], None);
    let card = rig.ids.create(&mut tx, None, Content::RoundedRect);
    tx.frame(card, Rect::new(20.0, 20.0, 40.0, 40.0), None)
        .color(card, [0.9, 0.5, 0.2, 1.0], None)
        .radius(card, [8.0; 4], None);
    rig.commit(tx);
    (bg, card)
}

#[test]
fn damage_is_exactly_what_moved() {
    let mut rig = Rig::new();
    let (_, card) = scene(&mut rig);
    assert!(rig.frame());
    assert_eq!(rig.comp.damage(), &[Px::new(0, 0, W as i32, H as i32)]);

    // Nothing changed: no damage, nothing to present.
    assert!(!rig.frame());
    assert!(rig.comp.damage().is_empty());

    let before = rig.comp.pixmap().clone();
    let mut tx = Transaction::new();
    tx.set(card, Prop::X, 30.0);
    rig.commit(tx);
    assert!(rig.frame());
    // Old box ∪ new box, each one anti-aliasing pixel wider.
    assert_eq!(rig.comp.damage(), &[Px::new(19, 19, 71, 61)]);
    for (x, y) in changed_pixels(&before, rig.comp.pixmap()) {
        assert!(
            rig.comp.damage()[0].contains(x, y),
            "{x},{y} changed outside damage"
        );
    }
    // Every column of the swept area that the card left or reached did change.
    let changed = changed_pixels(&before, rig.comp.pixmap());
    assert!(changed.iter().any(|&(x, _)| x < 25) && changed.iter().any(|&(x, _)| x > 65));
    // Drawing only the damage gives the same picture as drawing everything.
    assert!(
        rig.comp.pixmap() == &rig.fresh(),
        "incremental frame differs"
    );
}

#[test]
fn separate_changes_stay_separate() {
    let mut rig = Rig::new();
    let mut tx = Transaction::new();
    let a = rig.ids.create(&mut tx, None, Content::Rect);
    let b = rig.ids.create(
        &mut tx,
        None,
        Content::Text(std::sync::Arc::new(kestrel_scene::text::TextRun::new(
            "Hello", 14.0, 400,
        ))),
    );
    tx.frame(a, Rect::new(10.0, 10.0, 20.0, 20.0), None).frame(
        b,
        Rect::new(120.0, 100.0, 50.0, 14.0),
        None,
    );
    rig.commit(tx);
    rig.frame();
    let mut tx = Transaction::new();
    tx.color(a, [1.0, 0.0, 0.0, 1.0], None)
        .color(b, [0.0, 1.0, 0.0, 1.0], None);
    rig.commit(tx);
    assert!(rig.frame());
    let mut d = rig.comp.damage().to_vec();
    d.sort_by_key(|p| p.x0);
    assert_eq!(d, vec![Px::new(9, 9, 31, 31), Px::new(119, 99, 171, 115)]);
}

#[test]
fn removal_and_hiding_damage_what_was_shown() {
    let mut rig = Rig::new();
    let mut tx = Transaction::new();
    let group = rig.ids.create(&mut tx, None, Content::Group);
    tx.frame(group, Rect::new(50.0, 50.0, 0.0, 0.0), None);
    let child = rig.ids.create(&mut tx, Some(group), Content::Rect);
    tx.frame(child, Rect::new(10.0, 10.0, 20.0, 20.0), None);
    let other = rig.ids.create(&mut tx, None, Content::Rect);
    tx.frame(other, Rect::new(150.0, 10.0, 10.0, 10.0), None);
    rig.commit(tx);
    rig.frame();

    // A parent faded out takes its child's pixels with it.
    let mut tx = Transaction::new();
    tx.set(group, Prop::Opacity, 0.0);
    rig.commit(tx);
    assert!(rig.frame());
    assert_eq!(rig.comp.damage(), &[Px::new(59, 59, 81, 81)]);
    assert!(rig.comp.pixmap() == &rig.fresh());

    let mut tx = Transaction::new();
    rig.ids.remove(&mut tx, other);
    rig.commit(tx);
    assert!(rig.frame());
    assert_eq!(rig.comp.damage(), &[Px::new(149, 9, 161, 21)]);
    assert!(rig.comp.pixmap().pixels().iter().all(|p| p.alpha() == 0));
    assert!(rig.comp.value(other, Prop::X).is_none());

    // An id freed by removal is reused with a new generation: the old name stays dead.
    let mut tx = Transaction::new();
    let reused = rig.ids.create(&mut tx, None, Content::Rect);
    rig.commit(tx);
    assert_ne!(reused, other);
    assert!(rig.comp.value(other, Prop::X).is_none());
    assert!(rig.comp.value(reused, Prop::X).is_some());
}

#[test]
fn clip_reveal_and_image() {
    let mut rig = Rig::new();
    let mut img = Pixmap::new(4, 4).expect("size");
    img.fill(tiny_skia::Color::from_rgba8(30, 200, 90, 255));
    let mut tx = Transaction::new();
    let panel = rig.ids.create(&mut tx, None, Content::Group);
    tx.frame(panel, Rect::new(20.0, 20.0, 100.0, 100.0), None)
        .clip(panel, Rect::new(0.0, 0.0, 100.0, 0.0), None);
    let pic = rig
        .ids
        .create(&mut tx, Some(panel), Content::Image(Arc::new(img)));
    tx.frame(pic, Rect::new(0.0, 0.0, 100.0, 100.0), None)
        .radius(pic, [12.0; 4], None);
    rig.commit(tx);
    rig.frame();
    assert!(rig.comp.draw_list().is_empty(), "clipped to nothing");

    // Panels grow by clip: the content stays where it is, more of it shows.
    let mut tx = Transaction::new();
    tx.animate(panel, Prop::ClipHeight, 100.0, Motion::spring(OPEN));
    rig.commit(tx);
    let mut last = 0;
    for _ in 0..40 {
        rig.frame();
        let shown = rig.comp.draw_list().first().map_or(0, |c| c.clip.height());
        assert!(
            shown >= last || shown >= 99,
            "clip went back: {last} -> {shown}"
        );
        last = shown;
        for d in rig.comp.damage() {
            assert!(d.x0 >= 19 && d.x1 <= 121, "damage {d:?} outside the panel");
        }
    }
    assert_eq!(rig.comp.value(panel, Prop::ClipHeight), Some(100.0));
    let px = rig.comp.pixmap().pixel(70, 70).expect("in bounds");
    assert_eq!((px.red(), px.green(), px.blue()), (30, 200, 90));
    // Rounded corner left clear.
    assert_eq!(rig.comp.pixmap().pixel(20, 20).map(|p| p.alpha()), Some(0));
    assert!(rig.comp.pixmap() == &rig.fresh());
}

#[test]
fn retarget_mid_flight_continues_from_presented_value_and_velocity() {
    let mut rig = Rig::new();
    let (_, card) = scene(&mut rig);
    rig.frame();
    let mut tx = Transaction::new();
    tx.animate(card, Prop::X, 140.0, Motion::spring(OPEN));
    rig.commit(tx);
    let mut xs = vec![20.0];
    for _ in 0..6 {
        rig.frame();
        xs.push(rig.comp.value(card, Prop::X).expect("live"));
    }
    let v = rig.comp.velocity(card, Prop::X).expect("live");
    let x = *xs.last().expect("frames");
    // A new transaction sends it back while it is moving fast to the right.
    let mut tx = Transaction::new();
    tx.animate(card, Prop::X, 20.0, Motion::spring(CLOSE));
    rig.commit(tx);
    assert_eq!(rig.comp.value(card, Prop::X), Some(x));
    assert_eq!(rig.comp.velocity(card, Prop::X), Some(v));
    rig.frame();
    let next = rig.comp.value(card, Prop::X).expect("live");
    // Its momentum carries on: against a restart from rest at the same place (what dropping
    // the velocity would do), it is about one frame of that velocity further along.
    let mut naive = kestrel_scene::anim::Channel::new(x);
    naive.animate(20.0, Motion::spring(CLOSE));
    naive.step(REFRESH.as_secs_f32());
    let carried = next - naive.value();
    let one_frame = v * REFRESH.as_secs_f32();
    assert!(
        carried > 0.5 * one_frame && carried < 1.5 * one_frame,
        "momentum lost: {carried} px carried, one frame of velocity is {one_frame} px"
    );
    for _ in 0..60 {
        rig.frame();
    }
    assert_eq!(rig.comp.value(card, Prop::X), Some(20.0));
    assert!(!rig.comp.busy());
}

#[test]
fn a_border_sits_inside_the_edge() {
    let mut rig = Rig::new();
    let mut tx = Transaction::new();
    let pill = rig.ids.create(&mut tx, None, Content::RoundedRect);
    tx.frame(pill, Rect::new(20.0, 20.0, 100.0, 40.0), None);
    tx.radius(pill, [8.0; 4], None);
    tx.color(pill, [0.0, 0.0, 1.0, 1.0], None);
    tx.border(pill, 2.0, [1.0, 0.0, 0.0, 1.0]);
    rig.commit(tx);
    rig.frame();
    let px = |x: u32, y: u32| rig.comp.pixmap().pixel(x, y).expect("in range");
    // Middle of the top edge: red border; well inside: blue fill; outside: nothing.
    let edge = px(70, 20);
    assert!(edge.red() > 200 && edge.blue() < 60, "edge {edge:?}");
    let inside = px(70, 40);
    assert!(
        inside.blue() > 200 && inside.red() < 30,
        "inside {inside:?}"
    );
    assert_eq!(px(70, 17).alpha(), 0, "outside");
}

/// A 1 px border is drawn too: the hairline stroker once ignored the scan's rectangle clip and
/// drew nothing (2026-11-22: every core 1 px edge was missing).
#[test]
fn a_hairline_border_is_drawn() {
    let mut rig = Rig::new();
    let mut tx = Transaction::new();
    let pill = rig.ids.create(&mut tx, None, Content::RoundedRect);
    tx.frame(pill, Rect::new(20.0, 20.0, 100.0, 40.0), None);
    tx.radius(pill, [8.0; 4], None);
    tx.color(pill, [0.0, 0.0, 1.0, 1.0], None);
    tx.border(pill, 1.0, [1.0, 0.0, 0.0, 1.0]);
    rig.commit(tx);
    rig.frame();
    let px = |x: u32, y: u32| rig.comp.pixmap().pixel(x, y).expect("in range");
    let edge = px(70, 20);
    assert!(edge.red() > 200 && edge.blue() < 60, "edge {edge:?}");
}

/// A resized target (a window the compositor resized) draws all of itself at the new size on
/// its next frame, with what it showed.
#[test]
fn a_resized_target_redraws_all_of_itself() {
    let mut rig = Rig::new();
    let mut tx = Transaction::new();
    let bg = rig.ids.create(&mut tx, None, Content::Rect);
    tx.frame(bg, Rect::new(0.0, 0.0, 500.0, 500.0), None);
    tx.color(bg, [0.0, 1.0, 0.0, 1.0], None);
    rig.commit(tx);
    rig.frame();
    assert!(rig.comp.resize(W + 40, H + 20));
    assert!(rig.frame(), "the whole new target is damaged");
    let p = rig.comp.pixmap();
    assert_eq!((p.width(), p.height()), (W + 40, H + 20));
    let corner = p.pixel(W + 39, H + 19).expect("in range");
    assert!(
        corner.green() > 200,
        "drawn out to the new edge: {corner:?}"
    );
}
