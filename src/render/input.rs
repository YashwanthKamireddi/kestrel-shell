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
            out.messages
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
                return out.messages;
            }
            if ui.swiping() {
                return out.messages;
            }
            // Held on a text field: the selection follows the pointer.
            if ui.field_drag(x) {
                *changed = true;
                return out.messages;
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
            if !out.messages.is_empty() {
                return out.messages;
            }
        }
        kestrel_runtime::Event::Mouse(M::CursorLeft) => {
            *changed |= ui.pointer_leave();
            let mut out = crate::ui::core::Outbox::default();
            for h in ui.left(None) {
                h(&mut out);
            }
            return out.messages;
        }
        kestrel_runtime::Event::Mouse(M::ButtonPressed(kestrel_runtime::mouse::Button::Left)) => {
            ui.button_down(x, y);
            // A slider takes the value where it is pressed.
            if let Some((h, f, _)) = ui.drag(x, y) {
                let mut out = crate::ui::core::Outbox::default();
                h(&mut out, f);
                return out.messages;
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
            // A touchpad's fingers are followed 1:1; a wheel's notches glide.
            let direct = matches!(wheel, kestrel_ui::Wheel::Pixels(_));
            if dy != 0.0 {
                ui.set_direct(direct);
                // What takes the wheel itself (the month), else the list under it scrolls.
                if let Some((h, _)) = ui.scroll(x, y) {
                    let mut out = crate::ui::core::Outbox::default();
                    h(&mut out, wheel);
                    return out.messages;
                }
                ui.scroll_view(x, y, dy, direct);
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
                        out.messages
                    })
                };
            let (shift, word) = (modifiers.shift(), modifiers.control());
            match key {
                // Esc goes to the panel (it backs out of what it shows first), unless the
                // field has something of its own to close first (a preview shown over the
                // list: `on_escape`).
                Key::Named(N::Escape) => {
                    return match ui.field_escape() {
                        Some(h) => {
                            let mut out = crate::ui::core::Outbox::default();
                            h(&mut out);
                            out.messages
                        }
                        None => escape(),
                    };
                }
                // Space is a named key, but in a field it is a character: typed, as any letter
                // (it went to the panel, so no field ever took a space). Unless the field gives
                // it to the list under it (Quick Look on the selected file: `on_space`).
                Key::Named(N::Space) if !word && !modifiers.alt() && !modifiers.logo() => {
                    if let Some(h) = ui.field_space() {
                        let mut out = crate::ui::core::Outbox::default();
                        h(&mut out);
                        return out.messages;
                    }
                    return change(ui.type_text(" "));
                }
                Key::Named(N::Enter) => {
                    if let Some(h) = ui.field_submit() {
                        let mut out = crate::ui::core::Outbox::default();
                        h(&mut out);
                        return out.messages;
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
                // An empty field has nowhere to move to and nothing to delete: Home, End, the
                // side arrows and Delete go to the list under it (its first and last row, a
                // grid's next tile, the selection).
                Key::Named(n @ (N::Home | N::End | N::Delete | N::ArrowLeft | N::ArrowRight))
                    if ui.field_empty() =>
                {
                    return to_panel(id, *n, shift);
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
                Key::Character(c) if word && matches!(c.as_str(), "l" | "h" | "d") => {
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
                Key::Character(c) if word && c.as_str() == "v" => {
                    return match crate::services::clipboard::paste_text() {
                        Some(t) => change(ui.type_text(&t)),
                        None => Vec::new(),
                    };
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
                _ if word || modifiers.alt() || modifiers.logo() => {}
                _ => {
                    if let Some(t) = text.as_ref().filter(|t| !t.chars().any(char::is_control)) {
                        return change(ui.type_text(t));
                    }
                }
            }
        }
        // Ctrl+K in a panel that handles its keys (the overview's window menu).
        kestrel_runtime::Event::Keyboard(kestrel_runtime::keyboard::Event::KeyPressed {
            key: kestrel_runtime::keyboard::Key::Character(c),
            modifiers,
            ..
        }) if owns_keys && modifiers.control() && c.as_str() == "k" => {
            return panel(id, crate::panels::Key::Actions);
        }
        kestrel_runtime::Event::Keyboard(kestrel_runtime::keyboard::Event::KeyPressed {
            key: kestrel_runtime::keyboard::Key::Named(k),
            modifiers,
            ..
        }) => match k {
            N::Escape => return escape(),
            // A panel that handles its keys itself gets them all (below).
            _ if owns_keys => {
                // Its keys step through its list: what glides glides, whatever scrolled last.
                ui.set_direct(false);
                return to_panel(id, *k, modifiers.shift());
            }
            N::Enter | N::Space if ui.focused().is_some() => return run(ui.activate()),
            // Its right click (a tray app's menu, a window's rules in the overview).
            N::ContextMenu if ui.focused().is_some() => return run(ui.context()),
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
                    return out.messages;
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

/// Escape: the open panel backs out of what it shows over its content, or closes.
fn escape() -> Vec<crate::app::Message> {
    vec![crate::app::Message::Panel(crate::panels::Message::Escape)]
}

/// A key for the panel's own handler on surface `id`.
fn panel(id: SurfaceId, key: crate::panels::Key) -> Vec<crate::app::Message> {
    vec![crate::app::Message::Panel(crate::panels::Message::Key(
        id, key,
    ))]
}
