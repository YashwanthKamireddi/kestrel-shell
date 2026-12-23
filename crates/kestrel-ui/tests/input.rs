//! M2 of docs/design/CORE.md: hit testing, hover and press looks, clicks.

use kestrel_scene::{Op, Prop};
use kestrel_ui::{El, Ui, el, row};

#[derive(Default)]
struct Count {
    a: u32,
    b: u32,
}

const BASE: [f32; 4] = [0.1, 0.1, 0.1, 1.0];
const HOVER: [f32; 4] = [0.2, 0.2, 0.2, 1.0];
const PRESS: [f32; 4] = [0.3, 0.3, 0.3, 1.0];

/// Two buttons, 40 × 20, at x 0 and 50; under them, filling the row, a plain backdrop.
fn view() -> El<Count> {
    let button = |key: &str, f: fn(&mut Count)| {
        el().key(key)
            .size(40.0, 20.0)
            .fill(BASE)
            .hover_fill(HOVER)
            .press_fill(PRESS)
            .on_press(f)
    };
    row()
        .gap(10.0)
        .child(button("a", |c| c.a += 1))
        .child(button("b", |c| c.b += 1))
}

fn fill_of(ops: &[Op]) -> Vec<f32> {
    ops.iter()
        .filter_map(|op| match op {
            Op::Set {
                prop: Prop::Red,
                to,
                ..
            } => Some(*to),
            _ => None,
        })
        .collect()
}

#[test]
fn hover_and_press_change_the_look() {
    let mut ui: Ui<Count> = Ui::new();
    let _ = ui.commit(&view(), 200.0, 40.0);
    assert!(ui.pointer_move(10.0, 10.0), "now over a");
    let ops = ui.commit(&view(), 200.0, 40.0).into_ops();
    assert_eq!(fill_of(&ops), vec![HOVER[0]]);
    assert!(!ui.pointer_move(12.0, 11.0), "still a: nothing to commit");
    assert!(ui.button_down(12.0, 11.0));
    let ops = ui.commit(&view(), 200.0, 40.0).into_ops();
    assert_eq!(fill_of(&ops), vec![PRESS[0]]);
    // Let go: back to the hover tone.
    let _ = ui.button_up(12.0, 11.0);
    let ops = ui.commit(&view(), 200.0, 40.0).into_ops();
    assert_eq!(fill_of(&ops), vec![HOVER[0]]);
}

#[test]
fn a_click_is_down_and_up_on_the_same_element() {
    let mut ui: Ui<Count> = Ui::new();
    let mut c = Count::default();
    let _ = ui.commit(&view(), 200.0, 40.0);
    ui.button_down(60.0, 5.0);
    if let Some((f, at)) = ui.button_up(61.0, 6.0) {
        assert_eq!(
            at,
            kestrel_scene::Rect::new(50.0, 0.0, 40.0, 20.0),
            "the button's box"
        );
        f(&mut c);
    }
    assert_eq!((c.a, c.b), (0, 1));
    // Down on a, up on b: no click.
    ui.button_down(5.0, 5.0);
    assert!(ui.button_up(60.0, 5.0).is_none());
    // Down in the gap: nothing held, nothing runs.
    assert!(!ui.button_down(45.0, 5.0));
    assert!(ui.button_up(45.0, 5.0).is_none());
}

#[test]
fn leaving_clears_hover_and_press() {
    let mut ui: Ui<Count> = Ui::new();
    let _ = ui.commit(&view(), 200.0, 40.0);
    ui.pointer_move(5.0, 5.0);
    ui.button_down(5.0, 5.0);
    let held = ui.commit(&view(), 200.0, 40.0).into_ops();
    assert_eq!(fill_of(&held), vec![PRESS[0]]);
    assert!(ui.pointer_leave());
    let ops = ui.commit(&view(), 200.0, 40.0).into_ops();
    assert_eq!(fill_of(&ops), vec![BASE[0]]);
    assert!(
        ui.button_up(5.0, 5.0).is_none(),
        "the press went with the pointer"
    );
}

#[test]
fn right_clicks_and_scroll_reach_their_element() {
    #[derive(Default)]
    struct St {
        right: u32,
        scrolled: f32,
    }
    let v = || -> El<St> {
        row().child(
            el().key("vol")
                .size(30.0, 30.0)
                .fill(BASE)
                .on_right_press(|s: &mut St| s.right += 1)
                .on_scroll(|s: &mut St, w| {
                    if let kestrel_ui::Wheel::Lines(lines) = w {
                        s.scrolled += lines;
                    }
                })
                .child(
                    el().key("label")
                        .size(10.0, 10.0)
                        .fill(HOVER)
                        .on_press(|_: &mut St| {}),
                ),
        )
    };
    let mut ui: Ui<St> = Ui::new();
    let mut st = St::default();
    let _ = ui.commit(&v(), 100.0, 40.0);
    ui.right_down(20.0, 20.0);
    if let Some((f, _)) = ui.right_up(21.0, 20.0) {
        f(&mut st);
    }
    // The label on top takes clicks but not scrolling: the scroll goes through to "vol".
    if let Some((f, _)) = ui.scroll(5.0, 5.0) {
        f(&mut st, kestrel_ui::Wheel::Lines(-1.0));
    }
    assert_eq!((st.right, st.scrolled), (1, -1.0));
    // A right press moved off before release: nothing.
    ui.right_down(20.0, 20.0);
    assert!(ui.right_up(90.0, 20.0).is_none());
}

#[test]
fn the_keyboard_moves_along_what_can_be_pressed_and_presses_it() {
    use kestrel_ui::{El, Ui, el, row};
    #[derive(Default)]
    struct N(Vec<u8>);
    let lit = [0.0, 1.0, 0.0, 1.0];
    let button = |k: &'static str, n: u8| -> El<N> {
        el().key(k)
            .size(20.0, 20.0)
            .focus_fill(lit)
            .on_press(move |s: &mut N| s.0.push(n))
    };
    // A label between two buttons: passed over.
    let v = || -> El<N> {
        row()
            .gap(10.0)
            .child(button("a", 1))
            .child(el().key("label").size(20.0, 20.0))
            .child(button("b", 2))
    };
    let mut ui: Ui<N> = Ui::new();
    let _ = ui.commit(&v(), 200.0, 20.0);
    assert!(ui.focus_first());
    assert_eq!(ui.focused().map(|f| ui.path(f)).as_deref(), Some("/a"));
    assert!(ui.focus_step(true));
    assert_eq!(
        ui.focused().map(|f| ui.path(f)).as_deref(),
        Some("/b"),
        "the label is passed over"
    );
    assert!(!ui.focus_step(true), "the end stays");
    let mut n = N::default();
    let (h, _) = ui.activate().unwrap();
    h(&mut n);
    assert_eq!(n.0, vec![2]);
    // Lit: its fill is set.
    let ops = ui.commit(&v(), 200.0, 20.0).into_ops();
    assert!(ops.iter().any(|op| matches!(op,
        kestrel_scene::Op::Set { prop: kestrel_scene::Prop::Green, to, .. } if *to == 1.0)));
    assert!(ui.focus_step(false));
    assert_eq!(ui.focused().map(|f| ui.path(f)).as_deref(), Some("/a"));
    ui.focus_clear();
    assert!(ui.activate().is_none());
}

#[test]
fn a_drag_follows_the_pointer_along_the_element() {
    #[derive(Default)]
    struct V {
        at: Vec<f32>,
        ended: u32,
    }
    let v = || -> El<V> {
        el().size(200.0, 40.0).child(
            el().key("track")
                .at(50.0, 10.0)
                .size(100.0, 20.0)
                .on_drag(|s: &mut V, f| s.at.push(f))
                .on_drag_end(|s: &mut V| s.ended += 1),
        )
    };
    let mut ui: Ui<V> = Ui::new();
    let _ = ui.commit(&v(), 200.0, 40.0);
    let mut s = V::default();
    assert!(ui.drag(75.0, 0.0).is_none(), "nothing held");
    ui.button_down(75.0, 20.0);
    let (h, f, _) = ui.drag(75.0, 0.0).unwrap();
    h(&mut s, f);
    let (h, f, _) = ui.drag(130.0, 0.0).unwrap();
    h(&mut s, f);
    let (h, f, _) = ui.drag(400.0, 0.0).unwrap();
    h(&mut s, f);
    assert_eq!(
        s.at,
        vec![0.25, 0.8, 1.0],
        "where along it, kept to its ends"
    );
    let (h, _) = ui.drag_end().unwrap();
    h(&mut s);
    let _ = ui.button_up(130.0, 20.0);
    assert_eq!(s.ended, 1);
    assert!(ui.drag(100.0, 0.0).is_none(), "nothing held after");
}

/// A button that reaches the top edge (`El::reach_top`) takes a press on the surface's first
/// pixel row and as far below its box, at its own width only; one that does not, does not.
#[test]
fn a_button_reaching_the_top_takes_the_edge_row() {
    let bar = |reach: bool| -> El<Count> {
        let a = el()
            .key("a")
            .size(40.0, 30.0)
            .on_press(|c: &mut Count| c.a += 1);
        let a = if reach { a.reach_top() } else { a };
        row()
            .h(40.0)
            .padding(8.0, 0.0)
            .center_cross()
            .child(a)
            .child(
                el().key("b")
                    .size(40.0, 30.0)
                    .on_press(|c: &mut Count| c.b += 1),
            )
    };
    let mut ui: Ui<Count> = Ui::new();
    let _ = ui.commit(&bar(false), 200.0, 40.0);
    assert!(
        ui.hit(20.0, 0.0).is_none(),
        "the edge row is above a plain button"
    );
    let _ = ui.commit(&bar(true), 200.0, 40.0);
    let a = ui.hit(20.0, 20.0);
    assert!(a.is_some());
    assert_eq!(ui.hit(20.0, 0.0), a, "the top pixel row");
    assert_eq!(
        ui.hit(20.0, 39.0),
        a,
        "as far below its box as the edge is above"
    );
    assert!(ui.hit(60.0, 0.0).is_none(), "beside it, nothing new");
    assert!(ui.hit(70.0, 0.0).is_none(), "b does not reach");
}

/// An element that shrank away from a still pointer is still left when the pointer next
/// moves: leaving is by the element, not by its box (the island narrowed under the pointer
/// and stayed "hovered" for good).
#[test]
fn an_element_that_moved_from_under_the_pointer_is_still_left() {
    let view = |w: f32| -> El<Count> {
        row().child(
            el().key("pill")
                .size(w, 20.0)
                .on_hover(|c: &mut Count| c.a += 1)
                .on_leave(|c: &mut Count| c.b += 1),
        )
    };
    let mut ui: Ui<Count> = Ui::new();
    let mut c = Count::default();
    let _ = ui.commit(&view(100.0), 200.0, 40.0);
    for h in ui.left(Some((80.0, 10.0))) {
        h(&mut c);
    }
    for h in ui.arrived() {
        h(&mut c);
    }
    assert_eq!((c.a, c.b), (1, 0), "arrived");
    // It narrows: the pointer, still at 80, is no longer over it.
    let _ = ui.commit(&view(50.0), 200.0, 40.0);
    for h in ui.left(Some((150.0, 10.0))) {
        h(&mut c);
    }
    assert_eq!(c.b, 1, "left, though its box no longer held the old place");
    for h in ui.left(None) {
        h(&mut c);
    }
    assert_eq!(c.b, 1, "left once");
}
