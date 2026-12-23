//! Workspaces: a click goes there, scrolling steps through them. The numbers are the bar's body
//! text; the one you are on is on the accent ("on").

#![deny(clippy::disallowed_methods)]

use super::kit::*;
use crate::theme::{Ink, Role};
use crate::ui;

/// Hyprland's scratchpad: the special workspace `togglespecialworkspace` opens with no name,
/// as Hyprland names it in its workspace lists, and the name its toggle takes.
const SCRATCHPAD: &str = "special:special";
const SCRATCHPAD_NAME: &str = "special";

use crate::shell::bar::{SLOT, SLOT_GAP};

pub fn view(bar: &Model<'_>, o: &Screen<'_>, s: Scheme, _open: Option<PanelKind>) -> Vec<View> {
    vec![slots(bar, o, s)]
}

/// Workspaces (`modules::workspaces`): the one you are on is an accent circle behind its number.
/// Open workspaces show their app's icon, empty ones a quiet number.
#[expect(
    clippy::disallowed_methods,
    reason = "the workspaces' strip: its slots (shell::bar::SLOT, shared with the bar's \
              geometry), the accent circle placed under one and the urgent badges at their corners"
)]
fn slots(bar: &Model<'_>, o: &Screen<'_>, s: Scheme) -> View {
    let active = bar.cx.hypr.active_on(o.name).unwrap_or(1);
    let n_ws = bar.cx.config.workspaces;
    let (first, n) = crate::shell::bar::group(active, n_ws);
    let stride = SLOT + SLOT_GAP;
    // The circle: a little smaller than a slot.
    const DOT: f32 = 22.0;
    // The scratchpad (Hyprland's own special workspace, `special:special`) has a slot of its
    // own after the numbers while windows are put away there or it is shown over this screen;
    // shown, the accent circle is on it (a pick A, 2026-12-04). Only that one: any special
    // workspace counted, and the toggle fell back to "special" unless one was shown, so with
    // windows kept in `special:magic` the slot opened an empty scratchpad (QA 2026-12-05).
    let on_pad = bar
        .cx
        .hypr
        .special
        .iter()
        .any(|(m, sp)| *m == o.name && sp == SCRATCHPAD);
    let pad_used = bar.cx.hypr.windows.iter().any(|w| w.special == SCRATCHPAD);
    let pad_slot = pad_used || on_pad;
    let width = (n + usize::from(pad_slot)) as f32 * stride - SLOT_GAP;
    // The shown group's slots; the rest of the workspaces are another group's.
    let slots = row()
        .layer()
        .key("strip")
        .size(n as f32 * stride - SLOT_GAP, SLOT)
        .gap(SLOT_GAP)
        .children((first..first + n as i32).map(|id| {
            let ws = bar
                .cx
                .hypr
                .workspaces
                .iter()
                .find(|w| w.id == id && w.windows > 0);
            // On the accent circle the number is in the accent's own dark ink.
            let ink = if id == active && !on_pad {
                Ink::OnAccent
            } else if ws.is_some() {
                Ink::Secondary
            } else {
                Ink::Tertiary
            };
            let content = ui::text(s, id.to_string(), Role::Body, ink);
            el().key(format!("ws{id}"))
                .size(SLOT, SLOT)
                .center()
                .radius(tok::FULL)
                .child(content)
                .reach_top()
                .on_press(send(Message::Dispatch(
                    crate::services::compositor::Action::FocusWorkspace(id),
                )))
                // Every window at once: the overview (the switcher, sticky).
                .on_right_press(send(Message::Run(crate::api::Command::toggle(
                    crate::panels::PanelKind::Overview,
                ))))
                // Counted where it lands (`App::workspace_scroll`): a step per notch, from the
                // workspace last asked for.
                .on_scroll(move |b: &mut Outbox, w| {
                    let l = lines(w);
                    if l != 0.0 {
                        b.messages.push(Message::WorkspaceScroll(l));
                    }
                })
        }));
    let pad = pad_slot.then(|| {
        // A layer of its own, placed by the circle's rule (`at` from the pill's corner): in the
        // pill's flow it went under the numbers, out of the bar.
        el().key("scratchpad")
            .layer()
            .size(SLOT, SLOT)
            .at(n as f32 * stride, 0.0)
            .center()
            .radius(tok::FULL)
            .child(ui::icon(
                s,
                Icon::AppWindow,
                Role::Caption,
                if on_pad {
                    Ink::OnAccent
                } else {
                    Ink::Secondary
                },
            ))
            .reach_top()
            .on_press(send(Message::Dispatch(
                crate::services::compositor::Action::ToggleSpecial(SCRATCHPAD_NAME.into()),
            )))
    });
    // The solid accent, small, just behind the icon or number.
    let at = if on_pad {
        n as f32
    } else {
        (active.max(1) - first) as f32
    };
    let x = at * stride + (SLOT - DOT) / 2.0;
    let circle = el()
        .key("active")
        .size(DOT, DOT)
        .at(x, (SLOT - DOT) / 2.0)
        .radius(tok::FULL)
        .fill(rgba(s.accent));
    // A window asking for attention (`hyprland::State::urgent`) marks its workspace with a
    // small red dot at the slot's corner, as a badge, until it is focused; the workspace you
    // are on needs none.
    const MARK: f32 = 6.0;
    let marks = (first..first + n as i32)
        .filter(|id| *id != active && bar.cx.hypr.urgent_on(*id))
        .map(|id| {
            let x = (id - first) as f32 * stride + SLOT - MARK - tok::XXS;
            el().key(format!("urgent{id}"))
                .size(MARK, MARK)
                .at(x, tok::XXS)
                .radius(tok::FULL)
                .fill(rgba(s.bad))
        });
    el().key("workspaces")
        .size(width, SLOT)
        .child(circle)
        .child(slots)
        .children(pad)
        .children(marks)
}
