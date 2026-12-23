//! M1 of docs/design/CORE.md: layout, commit (differences only), headless pixels.

use kestrel_scene::{Compositor, Op, Prop, Rect};
use kestrel_ui::{El, TextRun, Ui, el, row, text};

struct S;

const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];

/// A row of two boxes, the first `w` wide, inside padding, with a gap.
fn view(w: f32, first: [f32; 4]) -> El<S> {
    row()
        .padding(10.0, 5.0)
        .gap(8.0)
        .child(el().key("a").size(w, 20.0).fill(first))
        .child(el().key("b").size(30.0, 20.0).fill(BLUE))
}

fn rect_of(ui: &Ui<S>, path: &str) -> Rect {
    ui.placed()
        .iter()
        .find(|p| ui.path(p.id) == path)
        .unwrap_or_else(|| panic!("{path} not placed"))
        .rect
}

#[test]
fn layout_is_exact() {
    let mut ui = Ui::new();
    let _ = ui.commit(&view(40.0, RED), 300.0, 100.0);
    assert_eq!(rect_of(&ui, "/a"), Rect::new(10.0, 5.0, 40.0, 20.0));
    assert_eq!(rect_of(&ui, "/b"), Rect::new(58.0, 5.0, 30.0, 20.0));
}

#[test]
fn the_same_view_again_sends_nothing() {
    let mut ui = Ui::new();
    let first = ui.commit(&view(40.0, RED), 300.0, 100.0);
    assert!(!first.is_empty());
    let again = ui.commit(&view(40.0, RED), 300.0, 100.0);
    assert!(again.is_empty(), "{:?}", again.into_ops());
}

#[test]
fn a_change_sends_only_itself() {
    let mut ui = Ui::new();
    let _ = ui.commit(&view(40.0, RED), 300.0, 100.0);
    let a = ui
        .placed()
        .iter()
        .find(|p| ui.path(p.id) == "/a")
        .unwrap()
        .layer;
    let ops = ui.commit(&view(60.0, RED), 300.0, 100.0).into_ops();
    // "a" grows, "b" moves along. Nothing else.
    let width: Vec<_> = ops
        .iter()
        .filter_map(|op| match op {
            Op::Set {
                id,
                prop: Prop::Width,
                to,
                ..
            } if *id == a => Some(*to),
            _ => None,
        })
        .collect();
    assert_eq!(width, vec![60.0]);
    assert!(
        ops.iter().all(|op| matches!(
            op,
            Op::Set {
                prop: Prop::X | Prop::Y | Prop::Width | Prop::Height,
                ..
            }
        )),
        "only geometry changed: {ops:?}"
    );
    // A colour change alone: four colour channels of "a", nothing else.
    let ops = ui.commit(&view(60.0, BLUE), 300.0, 100.0).into_ops();
    assert_eq!(ops.len(), 4, "{ops:?}");
}

#[test]
fn a_new_element_is_added_alone() {
    let mut ui = Ui::new();
    let _ = ui.commit(&view(40.0, RED), 300.0, 100.0);
    let before: Vec<_> = ui.placed().iter().map(|p| p.layer).collect();
    let more = view(40.0, RED).child(el().key("c").size(10.0, 10.0).fill(RED));
    let ops = ui.commit(&more, 300.0, 100.0).into_ops();
    let removed = ops.iter().filter(|op| matches!(op, Op::Remove(_))).count();
    let created = ops
        .iter()
        .filter(|op| matches!(op, Op::Create { .. }))
        .count();
    assert_eq!((removed, created), (0, 1), "only c is new: {ops:?}");
    let after: Vec<_> = ui.placed().iter().map(|p| p.layer).collect();
    assert_eq!(after[..3], before[..], "row, a and b keep their layers");
    // And gone again: only c goes (the row narrows back).
    let ops = ui.commit(&view(40.0, RED), 300.0, 100.0).into_ops();
    let removed = ops.iter().filter(|op| matches!(op, Op::Remove(_))).count();
    assert_eq!(removed, 1, "{ops:?}");
    assert!(
        !ops.iter().any(|op| matches!(op, Op::Create { .. })),
        "{ops:?}"
    );
}

#[test]
fn an_element_put_in_between_stacks_in_view_order() {
    // Two overlapping layers; a third put between them must draw between them.
    let v = |mid: bool| -> El<S> {
        let mut root = el().size(40.0, 40.0);
        root = root.child(el().key("low").layer().fill(RED));
        if mid {
            root = root.child(el().key("mid").layer().fill([0.0, 1.0, 0.0, 1.0]));
        }
        root.child(
            el().key("top")
                .layer()
                .padding(10.0, 10.0)
                .child(el().key("dot").size(10.0, 10.0).fill(BLUE)),
        )
    };
    let mut ui = Ui::new();
    let mut comp = Compositor::new(40, 40).unwrap();
    comp.apply(ui.commit(&v(false), 40.0, 40.0).into_ops());
    comp.frame(std::time::Instant::now());
    comp.apply(ui.commit(&v(true), 40.0, 40.0).into_ops());
    comp.frame(std::time::Instant::now());
    let px = |x, y| comp.pixmap().pixel(x, y).unwrap();
    assert!(px(15, 15).blue() > 200, "top stays on top");
    assert!(px(2, 2).green() > 200, "mid covers low");
}

#[test]
fn a_view_draws_headlessly() {
    let mut ui = Ui::new();
    let mut comp = Compositor::new(120, 40).unwrap();
    comp.apply(ui.commit(&view(40.0, RED), 120.0, 40.0).into_ops());
    comp.frame(std::time::Instant::now());
    let px = |x, y| comp.pixmap().pixel(x, y).unwrap();
    assert!(px(30, 15).red() > 200, "a is red");
    assert!(px(70, 15).blue() > 200, "b is blue");
    assert_eq!(px(54, 15).alpha(), 0, "the gap is empty");
}

#[test]
fn text_is_laid_out_by_its_measured_size() {
    kestrel_scene::text::register_fonts(
        &[include_bytes!(
            "../../../assets/fonts/kestrel-Inter-Regular.ttf"
        )],
        "kestrel Inter",
    );
    let mut ui = Ui::new();
    let v: El<S> = row()
        .gap(4.0)
        .child(text(TextRun::new("12:30 PM", 14.0, 500), [1.0; 4]).key("t"))
        .child(el().key("dot").size(6.0, 6.0).fill(RED));
    let _ = ui.commit(&v, 300.0, 40.0);
    let t = rect_of(&ui, "/t");
    let (w, _) = kestrel_scene::text::measure(&TextRun::new("12:30 PM", 14.0, 500));
    assert_eq!(t.w, w);
    assert_eq!(rect_of(&ui, "/dot").x, t.w + 4.0);
}

#[test]
fn growing_lanes_centre_what_is_between_them() {
    let mut ui: Ui<S> = Ui::new();
    let v: El<S> = row()
        .w(300.0)
        .child(el().key("l").grow().child(el().size(80.0, 10.0).fill(RED)))
        .child(el().key("mid").size(40.0, 10.0).fill(BLUE))
        .child(el().key("r").grow().child(el().size(10.0, 10.0).fill(RED)));
    let _ = ui.commit(&v, 300.0, 20.0);
    assert_eq!(
        rect_of(&ui, "/mid").x,
        130.0,
        "exactly centred whatever the lanes hold"
    );
}

#[test]
fn a_layer_lies_over_its_parent() {
    let mut ui: Ui<S> = Ui::new();
    let v: El<S> = el()
        .size(200.0, 40.0)
        .child(el().key("a").size(50.0, 10.0).fill(RED))
        .child(el().key("over").layer().fill(BLUE));
    let _ = ui.commit(&v, 200.0, 40.0);
    assert_eq!(rect_of(&ui, "/over"), Rect::new(0.0, 0.0, 200.0, 40.0));
}

#[test]
fn a_layer_takes_its_parents_size_not_the_room_offered() {
    let mut ui: Ui<S> = Ui::new();
    let v: El<S> = el().size(200.0, 40.0).child(
        el().key("over")
            .layer()
            .center_cross()
            .child(el().key("dot").size(10.0, 10.0).fill(RED)),
    );
    let _ = ui.commit(&v, 200.0, 72.0);
    assert_eq!(
        rect_of(&ui, ""),
        Rect::new(0.0, 0.0, 200.0, 40.0),
        "the root"
    );
    assert_eq!(rect_of(&ui, "/over"), Rect::new(0.0, 0.0, 200.0, 40.0));
}

/// A box at `x` holding a dot.
fn carrier(x: f32) -> El<S> {
    el().size(300.0, 40.0).child(
        el().key("box")
            .at(x, 0.0)
            .size(60.0, 20.0)
            .fill(BLUE)
            .child(el().key("dot").size(10.0, 10.0).fill(RED)),
    )
}

#[test]
fn a_moving_box_carries_what_it_holds() {
    let mut ui = Ui::new();
    let _ = ui.commit(&carrier(10.0), 300.0, 40.0);
    let dot = ui
        .placed()
        .iter()
        .find(|p| ui.path(p.id) == "/box/dot")
        .unwrap()
        .layer;
    let ops = ui.commit(&carrier(50.0), 300.0, 40.0).into_ops();
    // Only the box moves; the dot is inside it, so it is sent nothing.
    assert!(
        ops.iter()
            .all(|op| !matches!(op, Op::Set { id, .. } if *id == dot)),
        "{ops:?}"
    );
    assert_eq!(
        rect_of(&ui, "/box/dot").x,
        50.0,
        "placed in surface coordinates"
    );
}

#[test]
fn a_clipping_box_hides_what_spills_out() {
    let v = |w: f32| -> El<S> {
        el().size(120.0, 40.0).child(
            el().key("cap")
                .size(w, 20.0)
                .clip()
                .child(el().key("wide").size(100.0, 20.0).fill(RED)),
        )
    };
    let mut ui = Ui::new();
    let mut comp = Compositor::new(120, 40).unwrap();
    comp.apply(ui.commit(&v(40.0), 120.0, 40.0).into_ops());
    comp.frame(std::time::Instant::now());
    assert!(
        comp.pixmap().pixel(20, 10).unwrap().red() > 200,
        "inside shows"
    );
    assert_eq!(
        comp.pixmap().pixel(70, 10).unwrap().alpha(),
        0,
        "outside is cut"
    );
    // The clip follows the box.
    comp.apply(ui.commit(&v(80.0), 120.0, 40.0).into_ops());
    comp.frame(std::time::Instant::now());
    assert!(
        comp.pixmap().pixel(70, 10).unwrap().red() > 200,
        "the wider box shows more"
    );
}

#[test]
fn a_blurred_box_is_in_the_frames_blur_region_where_it_is() {
    let v = |x: f32| -> El<S> {
        el().size(200.0, 40.0).child(
            el().key("glass")
                .at(x, 0.0)
                .size(60.0, 20.0)
                .radius(10.0)
                .fill([0.0, 0.0, 0.0, 0.3])
                .blur(),
        )
    };
    let mut ui = Ui::new();
    let mut comp = Compositor::new(200, 40).unwrap();
    comp.apply(ui.commit(&v(10.0), 200.0, 40.0).into_ops());
    comp.frame(std::time::Instant::now());
    let region = kestrel_scene::blur::region(comp.draw_list());
    let (x0, x1) = (
        region.iter().map(|p| p.x0).min().unwrap(),
        region.iter().map(|p| p.x1).max().unwrap(),
    );
    assert_eq!((x0, x1), (10, 70), "{region:?}");
    comp.apply(ui.commit(&v(100.0), 200.0, 40.0).into_ops());
    comp.frame(std::time::Instant::now());
    let region = kestrel_scene::blur::region(comp.draw_list());
    assert_eq!(region.iter().map(|p| p.x0).min(), Some(100), "it follows");
}

#[test]
fn a_ring_shows_its_value_as_an_arc_from_the_top_clockwise() {
    let track = [1.0, 1.0, 1.0, 0.2];
    let v: El<S> = el()
        .size(40.0, 40.0)
        .child(kestrel_ui::ring(0.25, 40.0, 3.0, RED, track).key("r"));
    let mut ui = Ui::new();
    let mut comp = Compositor::new(40, 40).unwrap();
    comp.apply(ui.commit(&v, 40.0, 40.0).into_ops());
    comp.frame(std::time::Instant::now());
    let px = |x, y| comp.pixmap().pixel(x, y).unwrap();
    // A quarter: from the top to the right, in the arc's colour.
    assert!(
        px(30, 4).red() > 150 && px(30, 4).green() < 80,
        "upper right is the arc"
    );
    assert!(px(38, 18).red() > 150, "the right is the arc's end");
    // The rest is the faint track; the middle is empty.
    let left = px(2, 20);
    assert!(
        left.alpha() > 20 && left.alpha() < 100,
        "left is track: {left:?}"
    );
    assert_eq!(px(20, 20).alpha(), 0, "hollow");
}

#[test]
fn each_corner_has_its_own_radius() {
    // Square at the top, round at the bottom: the island bar hanging from the screen edge.
    let v: El<S> = el().size(100.0, 40.0).child(
        el().key("bar")
            .size(100.0, 40.0)
            .corners(0.0, 0.0, 20.0, 20.0)
            .fill(RED),
    );
    let mut ui = Ui::new();
    let mut comp = Compositor::new(100, 40).unwrap();
    comp.apply(ui.commit(&v, 100.0, 40.0).into_ops());
    comp.frame(std::time::Instant::now());
    let px = |x, y| comp.pixmap().pixel(x, y).unwrap().alpha();
    assert_eq!(px(0, 0), 255, "top left is square");
    assert_eq!(px(99, 0), 255, "top right is square");
    assert_eq!(px(0, 39), 0, "bottom left is round");
    assert_eq!(px(99, 39), 0, "bottom right is round");
}

#[test]
fn corners_too_big_for_the_box_shrink_together() {
    use kestrel_scene::compositor::fit_radii;
    assert_eq!(fit_radii([9999.0; 4], 100.0, 34.0), [17.0; 4], "a pill");
    assert_eq!(
        fit_radii([0.0, 0.0, 30.0, 30.0], 100.0, 20.0),
        [0.0, 0.0, 20.0, 20.0]
    );
    assert_eq!(fit_radii([8.0; 4], 100.0, 40.0), [8.0; 4], "fits: kept");
}

#[test]
fn a_fillet_flows_a_bar_into_the_edge() {
    use kestrel_scene::Corner;
    // A 20 px fillet filled at its top right, as left of a bar hanging from the top edge.
    let v: El<S> = el()
        .size(20.0, 20.0)
        .child(kestrel_ui::fillet(Corner::TopRight, 20.0, RED).key("f"));
    let mut ui = Ui::new();
    let mut comp = Compositor::new(20, 20).unwrap();
    comp.apply(ui.commit(&v, 20.0, 20.0).into_ops());
    comp.frame(std::time::Instant::now());
    let px = |x, y| comp.pixmap().pixel(x, y).unwrap().alpha();
    assert_eq!(px(19, 0), 255, "filled at its corner");
    assert_eq!(px(0, 19), 0, "cut away at the opposite corner");
    assert_eq!(
        px(2, 2),
        0,
        "the curve passes near the far corner of its edge"
    );
    // The curve is the continuous corner (`kestrel_scene::CONTINUOUS`, exponent 4), squarer
    // than a circle's: (18, 6) lies inside a circle's cut but outside this one.
    assert!(px(19, 6) > 200, "and hugs the filled side");
    assert!(px(18, 6) < 255, "the continuous curve, not a circle's");
    // Its blur region stays inside the filled part.
    let region = kestrel_scene::blur::region(
        &comp
            .draw_list()
            .iter()
            .map(|c| kestrel_scene::DrawCmd { blur: true, ..*c })
            .collect::<Vec<_>>(),
    );
    assert!(region.iter().all(|p| p.x1 == 20 && p.y0 >= 0), "{region:?}");
    // Its top row starts where the continuous curve meets the top edge (x = 11.1), as drawn.
    assert!(region.iter().any(|p| p.y0 == 0 && p.x0 <= 11), "{region:?}");
}

#[test]
fn a_shadow_falls_under_its_box() {
    let v: El<S> = el().size(120.0, 80.0).child(
        el().key("card")
            .at(30.0, 20.0)
            .size(60.0, 30.0)
            .radius(12.0)
            .fill([1.0, 1.0, 1.0, 1.0])
            .shadow(9.0, 4.0, 0.6),
    );
    let mut ui = Ui::new();
    let mut comp = Compositor::new(120, 80).unwrap();
    comp.apply(ui.commit(&v, 120.0, 80.0).into_ops());
    comp.frame(std::time::Instant::now());
    let px = |x, y| comp.pixmap().pixel(x, y).unwrap();
    assert!(px(60, 35).red() > 250, "the box draws over its shadow");
    let under = px(60, 53).alpha();
    assert!(under > 40, "dark just below: {under}");
    let far = px(60, 75).alpha();
    assert!(far < under / 4, "fading with distance: {far} vs {under}");
    let side = px(25, 35).alpha();
    assert!(side > 0 && side < under, "softly at the sides too: {side}");
    assert_eq!(px(2, 2).alpha(), 0, "nothing far away");
}

#[test]
fn a_shadow_has_no_seams() {
    let v: El<S> = el().size(200.0, 100.0).child(
        el().key("card")
            .at(40.0, 20.0)
            .size(120.0, 40.0)
            .radius(16.0)
            .fill([1.0, 1.0, 1.0, 1.0])
            .shadow(10.0, 3.0, 0.8),
    );
    let mut ui = Ui::new();
    let mut comp = Compositor::new(200, 100).unwrap();
    comp.apply(ui.commit(&v, 200.0, 100.0).into_ops());
    comp.frame(std::time::Instant::now());
    let a = |x: u32, y: u32| i32::from(comp.pixmap().pixel(x, y).unwrap().alpha());
    // Along a row under the box and a column beside it, each step changes only a little.
    for y in [64, 70] {
        for x in 21..179 {
            assert!(
                (a(x, y) - a(x + 1, y)).abs() <= 6,
                "row {y} at {x}: {} {}",
                a(x, y),
                a(x + 1, y)
            );
        }
    }
    for x in [34, 166] {
        for y in 5..90 {
            assert!(
                (a(x, y) - a(x, y + 1)).abs() <= 6,
                "column {x} at {y}: {} {}",
                a(x, y),
                a(x, y + 1)
            );
        }
    }
}
