//! A text field's text as typed here and as the app sets it.

use kestrel_ui::{El, FieldLook, TextRun, Ui, field};

#[derive(Default)]
struct S {
    text: String,
}

fn view(s: &S) -> El<S> {
    let look = FieldLook {
        text: [1.0; 4],
        placeholder: [0.5; 4],
        caret: [1.0; 4],
        selection: [0.3; 4],
    };
    field(
        &s.text,
        TextRun::new("", 14.0, 500),
        "",
        look,
        |s: &mut S, v| s.text = v,
    )
    .w(200.0)
}

#[test]
fn keys_faster_than_the_app_and_the_apps_own_change() {
    let mut s = S::default();
    let mut ui: Ui<S> = Ui::new();
    let _ = ui.commit(&view(&s), 300.0, 40.0);
    assert!(ui.focus_field());
    // Two keys before the app takes either: the second edits what the first made, and a
    // commit with the view still behind loses neither.
    let (h1, v1) = ui.type_text("a").expect("typed");
    let _ = ui.commit(&view(&s), 300.0, 40.0);
    let (h2, v2) = ui.type_text("b").expect("typed");
    assert_eq!((v1.as_str(), v2.as_str()), ("a", "ab"));
    h1(&mut s, v1);
    let _ = ui.commit(&view(&s), 300.0, 40.0);
    h2(&mut s, v2);
    let _ = ui.commit(&view(&s), 300.0, 40.0);
    assert_eq!(s.text, "ab");
    // The app completes it (Tab on a path): the field takes the new text, its caret at the
    // end, and typing goes on from there.
    s.text = "abc/".into();
    let _ = ui.commit(&view(&s), 300.0, 40.0);
    let (h, v) = ui.type_text("x").expect("typed");
    assert_eq!(v, "abc/x");
    h(&mut s, v);
}

/// The mouse selects as in GTK: held and moved from where it went down, a double click the
/// word under it, a triple click all of it; the selection is what Ctrl+C copies.
#[test]
fn the_mouse_selects_by_drag_word_and_line() {
    kestrel_scene::text::register_fonts(
        &[include_bytes!("../../../assets/fonts/Rubik-Medium.ttf")],
        "Rubik",
    );
    let s = S {
        text: "hello world".into(),
    };
    let mut ui: Ui<S> = Ui::new();
    let _ = ui.commit(&view(&s), 300.0, 40.0);
    // Down at the start, moved past the end.
    assert!(ui.button_down(1.0, 10.0));
    assert!(ui.field_drag(250.0));
    let _ = ui.button_up(250.0, 10.0);
    assert_eq!(ui.field_selection().as_deref(), Some("hello world"));
    // Let go: moving no longer selects.
    assert!(!ui.field_drag(1.0));
    // A double click on "world" (after the double-click time from the drag's press).
    std::thread::sleep(std::time::Duration::from_millis(450));
    let x = 60.0;
    ui.button_down(x, 10.0);
    let _ = ui.button_up(x, 10.0);
    ui.button_down(x, 10.0);
    let _ = ui.button_up(x, 10.0);
    assert_eq!(ui.field_selection().as_deref(), Some("world"));
    // A third: the whole text.
    ui.button_down(x, 10.0);
    let _ = ui.button_up(x, 10.0);
    assert_eq!(ui.field_selection().as_deref(), Some("hello world"));
}

/// Space and Esc go to the field's own handlers when it sets them (`on_space`, `on_escape`:
/// Quick Look over the list under a search field), set on the field or a box around it; a
/// field without them types the space and leaves Esc to the panel.
#[test]
fn space_and_escape_go_where_the_field_says() {
    let s = S::default();
    let wrapped = |on: bool| {
        let r = kestrel_ui::row().child(view(&s));
        if on {
            r.on_space(|s: &mut S| s.text = "space".into())
                .on_escape(|s: &mut S| s.text = "escape".into())
        } else {
            r
        }
    };
    let mut ui: Ui<S> = Ui::new();
    let _ = ui.commit(&wrapped(false), 300.0, 40.0);
    assert!(ui.focus_field());
    assert!(ui.field_space().is_none() && ui.field_escape().is_none());
    let _ = ui.commit(&wrapped(true), 300.0, 40.0);
    let mut out = S::default();
    ui.field_space().expect("Space is the field's")(&mut out);
    assert_eq!(out.text, "space");
    ui.field_escape().expect("Esc is the field's")(&mut out);
    assert_eq!(out.text, "escape");
}
