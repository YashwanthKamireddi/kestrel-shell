//! Pointer and key events on a view on the core (panels, bars, windows).

use super::*;

/// A pointer or key event on a view on the core (a panel's, the Settings window's), at (`x`,
/// `y`) in the view's own coordinates: hover and press change its looks (shown at the next
/// commit), a click, a drag, the wheel or typing return what its handlers ask for; keys the view
/// does not use go to the panel's own handler (`owns_keys`: all of them). Escape closes. Also
/// returns whether the view's own state may have changed what it shows (its surface is then
/// committed again at the turn's sync): a pointer move or leave says whether it did (the hover
/// moved, a swipe or a selection followed it, a drag), anything else is taken as a change.
pub(super) fn ui_input(
    ui: &mut kestrel_ui::Ui<crate::ui::core::Outbox>,
    id: SurfaceId,
    event: &kestrel_runtime::Event,
    x: f32,
    y: f32,
    owns_keys: bool,
) -> (Vec<crate::app::Message>, bool) {
    use kestrel_runtime::mouse::Event as M;
    let mut changed = !matches!(
        event,
        kestrel_runtime::Event::Mouse(M::CursorMoved { .. } | M::CursorEntered | M::CursorLeft)
    );
    let out = ui_event(ui, id, event, x, y, owns_keys, &mut changed);
    // The pointer's image follows what it is over: the text beam over a field.
    if matches!(event, kestrel_runtime::Event::Mouse(_)) {
        kestrel_runtime::set_cursor(if ui.over_field() {
            kestrel_runtime::CursorShape::Text
        } else {
            kestrel_runtime::CursorShape::Default
        });
    }
    (out, changed)
}

/// `ui_input`'s work; a pointer move or leave sets `changed` when it changed a look.
#[allow(clippy::too_many_lines)]
fn ui_event(
    ui: &mut kestrel_ui::Ui<crate::ui::core::Outbox>,
    id: SurfaceId,
    event: &kestrel_runtime::Event,
    x: f32,
    y: f32,
    owns_keys: bool,
    changed: &mut bool,
) -> Vec<crate::app::Message> {
    use kestrel_runtime::keyboard::key::Named as N;
    use kestrel_runtime::mouse::Event as M;
    let run = |h: Option<(kestrel_ui::Handler<crate::ui::core::Outbox>, Rect)>| {
        h.map_or_else(Vec::new, |(h, _)| {
            let mut out = crate::ui::core::Outbox::default();
            h(&mut out);
            super::asked(out)
        })
    };
    match event {
        kestrel_runtime::Event::Mouse(M::CursorMoved { .. } | M::CursorEntered) => {
            let mut out = crate::ui::core::Outbox::default();
            // What the pointer has left (a list going back to its resting look).
            for h in ui.left(Some((x, y))) {
                h(&mut out);
            }
            // A card being swiped follows the pointer.
            if ui.swipe_move(x) {
                *changed = true;
                return super::asked(out);
            }
            if ui.swiping() {
                return super::asked(out);
            }
            // Held on a text field: the selection follows the pointer.
            if ui.field_drag(x) {
                *changed = true;
                return super::asked(out);
            }
            // By the view's own boxes, as a press is: a row clear at rest is never drawn,
            // so the render thread's hit test (what is presented) cannot find it. A panel
            // is at rest whenever the pointer aims at a row. What it came into, its parents
            // too (`Ui::arrived`): a tile marking itself, a card held under the pointer.
            *changed |= ui.pointer_move(x, y);
            for h in ui.arrived() {
                h(&mut out);
            }
            // Held on something that follows drags (a slider): it follows.
            if let Some((h, f, _)) = ui.drag(x, y) {
                *changed = true;
                h(&mut out, f);
            }
            // Held on something carried (a window in the overview): where it is now.
            if let Some((h, cx, cy)) = ui.carry(x, y) {
                h(&mut out, cx, cy);
            }
            if !out.messages.is_empty() {
                return super::asked(out);
            }
        }
        kestrel_runtime::Event::Mouse(M::CursorLeft) => {
            *changed |= ui.pointer_leave();
            let mut out = crate::ui::core::Outbox::default();
            for h in ui.left(None) {
                h(&mut out);
            }
            return super::asked(out);
        }
        kestrel_runtime::Event::Mouse(M::ButtonPressed(kestrel_runtime::mouse::Button::Left)) => {
            ui.button_down(x, y);
            // A slider takes the value where it is pressed.
            if let Some((h, f, _)) = ui.drag(x, y) {
                let mut out = crate::ui::core::Outbox::default();
                h(&mut out, f);
                return super::asked(out);
            }
            // Something carried is taken up where it is pressed.
            if let Some((h, cx, cy)) = ui.carry(x, y) {
                let mut out = crate::ui::core::Outbox::default();
                h(&mut out, cx, cy);
                return super::asked(out);
            }
        }
        kestrel_runtime::Event::Mouse(M::ButtonReleased(kestrel_runtime::mouse::Button::Left)) => {
            if let Some(end) = ui.drag_end() {
                let _ = ui.button_up(x, y);
                return run(Some(end));
            }
            return run(ui.button_up(x, y));
        }
        kestrel_runtime::Event::Mouse(M::ButtonPressed(kestrel_runtime::mouse::Button::Right)) => {
            ui.right_down(x, y);
        }
        kestrel_runtime::Event::Mouse(M::ButtonReleased(kestrel_runtime::mouse::Button::Right)) => {
            return run(ui.right_up(x, y));
        }
        kestrel_runtime::Event::Mouse(M::WheelScrolled { delta }) => {
            // A wheel's notches and a touchpad's pixels stay apart (each panel takes them
            // as its iced view did: a touchpad sends many small steps).
            let (wheel, dy) = match delta {
                kestrel_runtime::mouse::ScrollDelta::Lines { y, .. } => {
                    (kestrel_ui::Wheel::Lines(*y), -*y * SCROLL_LINE)
                }
                kestrel_runtime::mouse::ScrollDelta::Pixels { y, .. } => {
                    (kestrel_ui::Wheel::Pixels(*y), -*y)
                }
            };
            if dy != 0.0 {
                // What takes the wheel itself (the month), else the list under it scrolls.
                if let Some((h, _)) = ui.scroll(x, y) {
                    let mut out = crate::ui::core::Outbox::default();
                    h(&mut out, wheel);
                    return super::asked(out);
                }
                ui.scroll_view(x, y, dy);
            }
        }
        // A text field with the keyboard: typing, editing and Enter go to it first.
        kestrel_runtime::Event::Keyboard(kestrel_runtime::keyboard::Event::KeyPressed {
            key,
            modifiers,
            text,
            ..
        }) if ui.field_focused() => {
            use kestrel_runtime::keyboard::Key;
            use kestrel_ui::Edit;
            let change =
                |c: Option<(kestrel_ui::InputHandler<crate::ui::core::Outbox>, String)>| {
                    c.map_or_else(Vec::new, |(h, v)| {
                        let mut out = crate::ui::core::Outbox::default();
                        h(&mut out, v);
                        super::asked(out)
                    })
                };
            let (shift, word) = (modifiers.shift(), modifiers.control());
            match key {
                // Esc goes to the panel: one level back on its stack, else it closes
                // (`panels::back`; what shows over a list, Quick Look too, is a level there).
                Key::Named(N::Escape) => return escape(),
                // Space is a named key, but in a field it is a character: typed, as any letter
                // (it went to the panel, so no field ever took a space). Unless the field gives
                // it to the list under it (Quick Look on the selected file: `on_space`).
                Key::Named(N::Space) if !word && !modifiers.alt() && !modifiers.logo() => {
                    if let Some(h) = ui.field_space() {
                        let mut out = crate::ui::core::Outbox::default();
                        h(&mut out);
                        return super::asked(out);
                    }
                    return change(ui.type_text(" "));
                }
                // Shift or Ctrl held, where the field says so: the panel's other action
                // (`held_enter_to_panel`).
                Key::Named(N::Enter) if (shift || word) && ui.field_held_enter() => {
                    return panel(
                        id,
                        if word {
                            crate::panels::Key::CtrlEnter
                        } else {
                            crate::panels::Key::ShiftEnter
                        },
                    );
                }
                Key::Named(N::Enter) => {
                    if let Some(h) = ui.field_submit() {
                        let mut out = crate::ui::core::Outbox::default();
                        h(&mut out);
                        return super::asked(out);
                    }
                    return to_panel(id, N::Enter, shift);
                }
                // Alt with an arrow is going back, forward or up (the file picker's, a file
                // manager's), never a move in the text: the panel's.
                Key::Named(n @ (N::ArrowLeft | N::ArrowRight | N::ArrowUp | N::ArrowDown))
                    if modifiers.alt() =>
                {
                    return to_panel(id, *n, shift);
                }
                // An empty field has nowhere to move to and nothing to delete: Home, End and the
                // side arrows go to the list under it (its first and last row, a grid's next
                // tile), Backspace to the panel (Command's project chip goes: a token field's
                // Backspace).
                Key::Named(
                    n @ (N::Home | N::End | N::ArrowLeft | N::ArrowRight | N::Backspace),
                ) if ui.field_empty() => {
                    return to_panel(id, *n, shift);
                }
                // Delete is the field's: at its end, or in an empty field, it deletes nothing.
                // It went to the list there and did the lit row's destructive action (a window
                // closed, a notification group dismissed) on a key meant for the text; a row's
                // destructive action has its own chord, shown in its menu (Ctrl+D). Only a
                // field that says so gives it to its list (`on_field_delete`: a file manager's list
                // that has the keyboard).
                Key::Named(N::Delete) if !word && ui.field_delete().is_some() => {
                    if let Some(h) = ui.field_delete() {
                        let mut out = crate::ui::core::Outbox::default();
                        h(&mut out);
                        return super::asked(out);
                    }
                }
                Key::Named(n) => {
                    let edit = match n {
                        N::Backspace => Some(Edit::Backspace),
                        N::Delete => Some(Edit::Delete),
                        N::ArrowLeft => Some(Edit::Left),
                        N::ArrowRight => Some(Edit::Right),
                        N::Home => Some(Edit::Home),
                        N::End => Some(Edit::End),
                        _ => None,
                    };
                    return match edit {
                        Some(e) => change(ui.field_edit(e, shift, word)),
                        // Up, Down, Tab, Page Up/Down: the panel's (a list under the field).
                        None => to_panel(id, *n, shift),
                    };
                }
                // A window's actions (Raycast's Ctrl+K): the panel's.
                Key::Character(c) if word && c.as_str() == "k" => {
                    return panel(id, crate::panels::Key::Actions);
                }
                Key::Character(c)
                    if word
                        && matches!(
                            c.as_str(),
                            "l" | "h" | "d" | "s" | "z" | "p" | "n" | "o" | "t"
                        ) =>
                {
                    let ch = c.chars().next().unwrap_or('l');
                    return panel(id, crate::panels::Key::Ctrl(ch));
                }
                // Nothing in the field to select: everything in the list under it.
                Key::Character(c) if word && c.as_str() == "a" && ui.field_empty() => {
                    return panel(id, crate::panels::Key::Ctrl('a'));
                }
                Key::Character(c) if word && c.as_str() == "a" => {
                    return change(ui.field_edit(Edit::SelectAll, false, false));
                }
                // The clipboard: kestrel's one connection (`services::clipboard`), as
                // iced's text fields use it.
                // Asked off the UI thread, typed in when it comes (`Message::Pasted`): it
                // waited here up to half a second, the whole shell frozen while the copying
                // app was slow (QA 2026-12-05).
                Key::Character(c) if word && c.as_str() == "v" => {
                    return vec![crate::app::Message::Paste(id)];
                }
                // Ctrl+C with nothing selected in the field: the list's (the lit file's path
                // copied). Ctrl+X with nothing selected cuts nothing: it is the field's, never
                // a delete of the lit row (it deleted a clip on a key meant to cut text).
                Key::Character(c)
                    if word && c.as_str() == "c" && ui.field_selection().is_none() =>
                {
                    return panel(id, crate::panels::Key::Ctrl('c'));
                }
                Key::Character(c)
                    if word && c.as_str() == "x" && ui.field_selection().is_none() =>
                {
                    return Vec::new();
                }
                Key::Character(c) if word && (c.as_str() == "c" || c.as_str() == "x") => {
                    if let Some(t) = ui.field_selection() {
                        // Nothing waits for the compositor's answer.
                        drop(crate::services::clipboard::copy(
                            crate::services::clipboard::TEXT_TYPES,
                            t.into_bytes(),
                        ));
                        if c.as_str() == "x" {
                            return change(ui.field_edit(Edit::Backspace, false, false));
                        }
                    }
                    return Vec::new();
                }
                // Alt and 1-9: the list's row of that number (`panels::Key::Nth`).
                Key::Character(c)
                    if modifiers.alt()
                        && !word
                        && !modifiers.logo()
                        && matches!(
                            c.as_str(),
                            "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9"
                        ) =>
                {
                    let n = c.as_str().parse::<usize>().unwrap_or(1);
                    return panel(id, crate::panels::Key::Nth(n - 1));
                }
                _ if word || modifiers.alt() || modifiers.logo() => {}
                _ => {
                    if let Some(t) = text.as_ref().filter(|t| !t.chars().any(char::is_control)) {
                        return change(ui.type_text(t));
                    }
                }
            }
        }
        // A letter typed with no field taking it: type to find (`find`).
        kestrel_runtime::Event::Keyboard(kestrel_runtime::keyboard::Event::KeyPressed {
            key: kestrel_runtime::keyboard::Key::Character(_),
            modifiers,
            text: Some(t),
            ..
        }) if !modifiers.control()
            && !modifiers.alt()
            && !modifiers.logo()
            && !t.is_empty()
            && !t.chars().any(|c| c.is_control() || c.is_whitespace()) =>
        {
            return find(ui, id, t, owns_keys);
        }
        // Ctrl+Z with no field: the shell's one undo (`app::undo`).
        kestrel_runtime::Event::Keyboard(kestrel_runtime::keyboard::Event::KeyPressed {
            key: kestrel_runtime::keyboard::Key::Character(c),
            modifiers,
            ..
        }) if modifiers.control() && c.as_str() == "z" => {
            return panel(id, crate::panels::Key::Ctrl('z'));
        }
        // Ctrl+K in a panel that handles its keys (the overview's window menu).
        kestrel_runtime::Event::Keyboard(kestrel_runtime::keyboard::Event::KeyPressed {
            key: kestrel_runtime::keyboard::Key::Character(c),
            modifiers,
            ..
        }) if owns_keys && modifiers.control() && c.as_str() == "k" => {
            return panel(id, crate::panels::Key::Actions);
        }
        // Alt and 1-9 in a panel that handles its keys: the Nth thing it shows (the window
        // switcher's Nth window while Alt is held), as in a list with a field.
        kestrel_runtime::Event::Keyboard(kestrel_runtime::keyboard::Event::KeyPressed {
            key: kestrel_runtime::keyboard::Key::Character(c),
            modifiers,
            ..
        }) if owns_keys
            && modifiers.alt()
            && !modifiers.control()
            && !modifiers.logo()
            && matches!(
                c.as_str(),
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9"
            ) =>
        {
            let n = c.as_str().parse::<usize>().unwrap_or(1);
            return panel(id, crate::panels::Key::Nth(n - 1));
        }
        // Ctrl+D in a panel that handles its keys: its destructive action on what its keys
        // chose (the window switcher's Close, asked first in the window's menu).
        kestrel_runtime::Event::Keyboard(kestrel_runtime::keyboard::Event::KeyPressed {
            key: kestrel_runtime::keyboard::Key::Character(c),
            modifiers,
            ..
        }) if owns_keys && modifiers.control() && c.as_str() == "d" => {
            return panel(id, crate::panels::Key::Ctrl('d'));
        }
        // Ctrl+K on what the keyboard is on: its other actions, what a right click on it does
        // (DESIGN-v2 §4: Ctrl+K and the right click are one; a Desk tile's page, a
        // notification's dismissal).
        kestrel_runtime::Event::Keyboard(kestrel_runtime::keyboard::Event::KeyPressed {
            key: kestrel_runtime::keyboard::Key::Character(c),
            modifiers,
            ..
        }) if modifiers.control() && c.as_str() == "k" && ui.focused().is_some() => {
            return run(ui.context());
        }
        // Ctrl+D on what the keyboard is on: its destructive action (a notification
        // dismissed), the chord its menu shows.
        kestrel_runtime::Event::Keyboard(kestrel_runtime::keyboard::Event::KeyPressed {
            key: kestrel_runtime::keyboard::Key::Character(c),
            modifiers,
            ..
        }) if modifiers.control() && c.as_str() == "d" && ui.delete().is_some() => {
            return run(ui.delete());
        }
        kestrel_runtime::Event::Keyboard(kestrel_runtime::keyboard::Event::KeyPressed {
            key: kestrel_runtime::keyboard::Key::Named(k),
            modifiers,
            ..
        }) => match k {
            N::Escape => return escape(),
            // A panel that handles its keys itself gets them all (below).
            _ if owns_keys => return to_panel(id, *k, modifiers.shift()),
            N::Enter | N::Space if ui.focused().is_some() => return run(ui.activate()),
            // Its right click (a tray app's menu, a window's rules in the overview).
            N::ContextMenu if ui.focused().is_some() => return run(ui.context()),
            // Its destructive action (a notification dismissed), where it has one.
            N::Delete | N::Backspace if ui.delete().is_some() => return run(ui.delete()),
            N::F10 if modifiers.shift() && ui.focused().is_some() => return run(ui.context()),
            // On something stepped (a slider): its keys step it, as GTK's and WAI-ARIA's do.
            N::ArrowLeft
            | N::ArrowRight
            | N::ArrowUp
            | N::ArrowDown
            | N::PageUp
            | N::PageDown
            | N::Home
            | N::End
                if ui.adjust().is_some() =>
            {
                let step = match k {
                    N::ArrowRight | N::ArrowUp => 0.05,
                    N::ArrowLeft | N::ArrowDown => -0.05,
                    N::PageUp => 0.1,
                    N::PageDown => -0.1,
                    N::Home => -1.0,
                    _ => 1.0,
                };
                if let Some(h) = ui.adjust() {
                    let mut out = crate::ui::core::Outbox::default();
                    h(&mut out, step);
                    return super::asked(out);
                }
            }
            // The keyboard moves along what can be pressed; with nothing to press, the
            // arrows scroll the list (the shortcuts sheet).
            // Arrows go their way, Tab in reading order (GTK, macOS, the W3C's spatial
            // navigation); the bar keeps its left-to-right step (`render::bars`).
            N::ArrowDown if ui.focus_move(0, 1) => {}
            N::ArrowUp if ui.focus_move(0, -1) => {}
            N::ArrowRight if ui.focus_move(1, 0) => {}
            N::ArrowLeft if ui.focus_move(-1, 0) => {}
            N::ArrowDown | N::ArrowRight if ui.scroll_keys(SCROLL_LINE, None) => {}
            N::ArrowUp | N::ArrowLeft if ui.scroll_keys(-SCROLL_LINE, None) => {}
            N::PageDown if ui.scroll_keys(SCROLL_PAGE, None) => {}
            N::PageUp if ui.scroll_keys(-SCROLL_PAGE, None) => {}
            N::Home if ui.scroll_keys(0.0, Some(false)) => {}
            N::End if ui.scroll_keys(0.0, Some(true)) => {}
            N::Tab if ui.focus_tab(!modifiers.shift()) => {}
            // What the view does not use is the panel's own (Enter takes the screenshot,
            // Space plays or pauses).
            _ => {
                return to_panel(id, *k, modifiers.shift());
            }
        },
        _ => {}
    }
    // A look changed (hover, press, the keyboard's place): shown at the turn's sync, the
    // surface marked by its host (`changed`).
    Vec::new()
}

/// Type to find, on every surface the same (WORLD-UX §1 #4: Things' Type Travel, GNOME's
/// "just start typing"): letters typed with no field taking them start a find, never lost and
/// never a command (a surface whose letters are commands has its field with the keyboard, as
/// Command's, or takes them with a modifier, as the switcher's Alt+1-9).
/// - A surface with a search field: the field takes the keyboard and the letters, and its list
///   narrows (Settings' search, the Desk's Notifications', the file picker's).
/// - On a panel that moves its own choice (the overview and switcher), the letters go to the
///   panel as typed (`panels::Message::Find`): it keeps its own query and narrows what it shows
///   to what has them, as a search field's list narrows.
/// - Otherwise the letters typed so far (`Ui::find_typed`) move the keyboard to the first row,
///   tile or menu entry whose words start with them (`Ui::focus_find`: "wi" to Wi-Fi in the
///   Desk, "so" to Sound).
fn find(
    ui: &mut kestrel_ui::Ui<crate::ui::core::Outbox>,
    id: SurfaceId,
    text: &str,
    owns_keys: bool,
) -> Vec<crate::app::Message> {
    if !owns_keys && ui.focus_field() {
        ui.focus_clear();
        return typed(ui, text);
    }
    if owns_keys {
        return vec![crate::app::Message::Panel(crate::panels::Message::Find(
            id,
            text.to_string(),
        ))];
    }
    let word = ui.find_typed(text);
    ui.focus_find(&word);
    Vec::new()
}

/// Escape: the open panel backs out of what it shows over its content, or closes.
fn escape() -> Vec<crate::app::Message> {
    vec![crate::app::Message::Panel(crate::panels::Message::Escape)]
}

/// A key for the panel's own handler on surface `id`.
/// `text` typed into the focused field of `ui`: what its handler asks for.
pub(super) fn typed(
    ui: &mut kestrel_ui::Ui<crate::ui::core::Outbox>,
    text: &str,
) -> Vec<crate::app::Message> {
    ui.type_text(text).map_or_else(Vec::new, |(h, v)| {
        let mut out = crate::ui::core::Outbox::default();
        h(&mut out, v);
        super::asked(out)
    })
}

fn panel(id: SurfaceId, key: crate::panels::Key) -> Vec<crate::app::Message> {
    vec![crate::app::Message::Panel(crate::panels::Message::Key(
        id, key,
    ))]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panels::Key as PanelKey;
    use kestrel_runtime::keyboard::{Event as K, Key, Modifiers, key::Named as N};

    /// A focused search field holding `text`, its caret at the end (the launcher's, the Desk's
    /// Notifications'), and `delete` its `on_field_delete` when set.
    fn field(text: &str, delete: bool) -> kestrel_ui::Ui<crate::ui::core::Outbox> {
        let look = kestrel_ui::FieldLook {
            text: [1.0; 4],
            placeholder: [0.5; 4],
            caret: [1.0; 4],
            selection: [0.3; 4],
        };
        let mut f = kestrel_ui::field(
            text,
            kestrel_ui::TextRun::new("", 14.0, 500),
            "",
            look,
            |_: &mut crate::ui::core::Outbox, _| {},
        )
        .w(200.0);
        if delete {
            f = f.on_field_delete(|o: &mut crate::ui::core::Outbox| {
                o.messages.push(crate::panels::Message::Close);
            });
        }
        let mut ui = kestrel_ui::Ui::new();
        let _ = ui.commit(&f, 300.0, 40.0);
        assert!(ui.focus_field());
        let _ = ui.field_edit(kestrel_ui::Edit::End, false, false);
        ui
    }

    fn press(
        ui: &mut kestrel_ui::Ui<crate::ui::core::Outbox>,
        key: Key,
        modifiers: Modifiers,
    ) -> Vec<crate::app::Message> {
        let e = kestrel_runtime::Event::Keyboard(K::KeyPressed {
            key,
            modifiers,
            text: None,
            repeat: false,
        });
        let (out, _) = ui_input(ui, SurfaceId::unique(), &e, 0.0, 0.0, false);
        out
    }

    fn panel_key(out: &[crate::app::Message]) -> Option<PanelKey> {
        out.iter().find_map(|m| match m {
            crate::app::Message::Panel(crate::panels::Message::Key(_, k)) => Some(*k),
            _ => None,
        })
    }

    /// Text keys stay in the field (critique of 2026-12-14): Delete at the end of the text or in
    /// an empty field, and Ctrl+X with nothing selected, did the lit row's destructive action
    /// (a window closed, a notification group dismissed, a clip deleted). They now do nothing
    /// there; the row's destructive action is its own chord, Ctrl+D; a field that says its
    /// list has the keyboard (`on_field_delete`) gives Delete to it.
    #[test]
    fn delete_and_cut_never_leave_the_field_by_themselves() {
        let none = Modifiers::empty();
        for text in ["firefox", ""] {
            let mut ui = field(text, false);
            let out = press(&mut ui, Key::Named(N::Delete), none);
            assert_eq!(panel_key(&out), None, "Delete at the end of {text:?}");
            let out = press(&mut ui, Key::Character("x".into()), Modifiers::CTRL);
            assert!(out.is_empty(), "Ctrl+X with nothing selected in {text:?}");
            let out = press(&mut ui, Key::Character("d".into()), Modifiers::CTRL);
            assert_eq!(
                panel_key(&out),
                Some(PanelKey::Ctrl('d')),
                "the shown chord"
            );
        }
        let mut ui = field("notes", true);
        let out = press(&mut ui, Key::Named(N::Delete), none);
        assert!(
            matches!(
                out.as_slice(),
                [crate::app::Message::Panel(crate::panels::Message::Close)]
            ),
            "the field's own Delete (its handler's message)"
        );
    }
}
