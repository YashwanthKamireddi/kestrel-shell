//! Workspaces: a click goes there, scrolling steps through them.

use super::kit::*;

/// A workspace's app icon (prepared off the UI thread when an app first shows: `Message::Hypr`).
pub const ICON: f32 = 16.0;
use crate::shell::bar::{SLOT, SLOT_GAP};

pub fn view(app: &App, o: &Output, s: Scheme, _open: Option<PanelKind>) -> Vec<View> {
    vec![slots(app, o, s)]
}

/// Workspaces (`modules::workspaces`): the one you are on is an accent circle that stretches
/// toward the next as you move (its edges on springs of their own: the leading one goes first,
/// the trailing one follows) and settles round on it. Open workspaces show their app's icon,
/// empty ones a quiet number.
fn slots(app: &App, o: &Output, s: Scheme) -> View {
    let active = app.hypr.active_on(&o.name).unwrap_or(1);
    let n_ws = app.config.workspaces;
    let (first, n) = crate::shell::bar::group(active, n_ws);
    let prev = crate::shell::bar::scroll_target(&app.hypr, active, n_ws, -1);
    let next = crate::shell::bar::scroll_target(&app.hypr, active, n_ws, 1);
    let stride = SLOT + SLOT_GAP;
    // The circle: a little smaller than a slot.
    const DOT: f32 = 22.0;
    let width = n as f32 * stride - SLOT_GAP;
    let ease = Motion::EaseOut(std::time::Duration::from_secs_f32(crate::motion::secs(
        tok::HOVER_IN,
    )));
    let slots = row()
        .layer()
        .gap(SLOT_GAP)
        .children((first..first + n as i32).map(|id| {
            let ws = app
                .hypr
                .workspaces
                .iter()
                .find(|w| w.id == id && w.windows > 0);
            let picture = ws
                .filter(|w| !w.app.is_empty())
                .and_then(|w| {
                    crate::services::icons::lookup(&crate::services::apps::icon_for_class(&w.app))
                })
                .and_then(|p| crate::ui::sharp_file(&p, ICON));
            // On the accent circle the number is in the accent's own dark ink.
            let ink = if id == active {
                s.on_accent
            } else if ws.is_some() {
                s.ink_dim
            } else {
                s.ink_faint
            };
            let content = match picture {
                Some(p) => kestrel_ui::image(p).size(16.0, 16.0),
                None => label_w(id.to_string(), text::SMALL, ink, theme::SEMIBOLD).motion(ease),
            };
            el().key(format!("ws{id}"))
                .size(SLOT, SLOT)
                .center()
                .radius(SLOT / 2.0)
                .child(content)
                .on_press(send(Message::Dispatch(
                    crate::services::compositor::Action::FocusWorkspace(id),
                )))
                // Every workspace at once (p3dro's workspaces open the overview so).
                .on_right_press(send(Message::Ipc("toggle overview".into())))
                .on_scroll(move |b: &mut Outbox, w| {
                    let l = lines(w);
                    if l != 0.0 {
                        b.messages.push(Message::Dispatch(
                            crate::services::compositor::Action::FocusWorkspace(if l > 0.0 {
                                prev
                            } else {
                                next
                            }),
                        ));
                    }
                })
        }));
    // The solid accent, small, just behind the icon or number.
    let x = (active.max(1) - first) as f32 * stride + (SLOT - DOT) / 2.0;
    let mut circle = el()
        .key("active")
        .size(DOT, DOT)
        .at(x, (SLOT - DOT) / 2.0)
        .radius(DOT / 2.0)
        .fill(rgba(s.fade(s.accent)));
    if let (Some(lead), Some(trail)) = (spring(tok::SPRING_LEAD), spring(tok::SPRING_TRAIL)) {
        circle = circle.stretch(lead, trail);
    }
    el().key("workspaces")
        .size(width, SLOT)
        .child(circle)
        .child(slots)
}
