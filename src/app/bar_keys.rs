//! The bar from the keyboard (`kestrel focus bar`), as GNOME's Ctrl+Alt+Tab and KDE's
//! "Activate panel" do it: the bar takes the keyboard with its first button lit, the arrows
//! (and Tab) move along it, Enter or Space presses the one lit (a panel opens and takes the
//! keyboard), Esc gives the keyboard back to the app in use. The bar is on kestrel's own core:
//! its view state keeps the keyboard's place (`render::Bars::focus`).

use super::*;

impl App {
    /// `kestrel focus bar`: the bar on the focused screen takes the keyboard; asked again, it
    /// gives it back. An open panel closes first (the bar is what the keys move along now).
    pub(crate) fn focus_bar(&mut self) -> Task<Message> {
        if self.bar_keys.is_some() {
            return self.leave_bar();
        }
        let Some(id) = self.focused_output() else {
            return Task::none();
        };
        let closed = if self.panel.as_ref().is_some_and(|p| p.open) {
            self.close()
        } else {
            Task::none()
        };
        self.bar_keys = Some(id);
        let Some(o) = self.output(id) else {
            return closed;
        };
        let bar = o.bar;
        self.bar_host.focus(bar, Some(None));
        closed
    }

    /// The bar gives the keyboard back; its lit button goes out.
    pub(crate) fn leave_bar(&mut self) -> Task<Message> {
        let Some(o) = self.bar_keys.take().and_then(|id| self.output(id)) else {
            return Task::none();
        };
        let bar = o.bar;
        self.bar_host.focus(bar, None);
        Task::none()
    }

    /// A key while the bar has the keyboard (None: Esc, or a click). Along the bar only: Tab
    /// and the arrows all move to the next button that way on screen (Tab's own order is the
    /// bar's build order, sides before the centre).
    pub(crate) fn bar_key(&mut self, k: Option<panels::Key>) -> Task<Message> {
        use panels::Key;
        let Some(k) = k else {
            return self.leave_bar();
        };
        let Some(o) = self.bar_keys.and_then(|id| self.output(id)) else {
            return Task::none();
        };
        let k = match k {
            Key::Tab | Key::Right | Key::Down => Key::Right,
            Key::BackTab | Key::Left | Key::Up => Key::Left,
            _ => return Task::none(),
        };
        let bar = o.bar;
        self.bar_host.focus(bar, Some(Some(k == Key::Right)));
        Task::none()
    }

    /// Each bar surface's input and keyboard (docs/design/CHROME-2026-12-16.md): holding a
    /// panel hung from the bar, the whole surface (a click outside the sheet closes it) and the
    /// panel's keyboard (`panel_keyboard_mode`); over a fullscreen window nothing; else the
    /// bar's strip, with the keyboard exactly while the bar is being used from it (a panel
    /// opened from it took the keyboard and ended this, as did one opened any other way, or
    /// the screen going).
    pub(crate) fn sync_bar_keyboard(&mut self) -> Task<Message> {
        let mut tasks = Vec::new();
        if self.bar_keys.is_some() && self.panel.as_ref().is_some_and(|p| p.open) {
            tasks.push(self.leave_bar());
        }
        if self
            .bar_keys
            .is_some_and(|id| !self.outputs.iter().any(|o| o.id == id))
        {
            self.bar_keys = None;
        }
        let want = self.bar_keys;
        let mode = self.panel_keyboard_mode();
        let plans: Vec<(crate::app::OutputId, BarInput, u8)> = self
            .outputs
            .iter()
            .map(|o| {
                let holds = self.chrome_panel(o.id).is_some();
                let sheets: Vec<(i32, i32, i32, i32)> = self
                    .chrome_sheets(o.id)
                    .into_iter()
                    .map(|(_, h)| crate::shell::hang::input(&h, 0.0, 0.0))
                    .collect();
                let input = if holds {
                    BarInput::Whole
                } else if self.hypr.fullscreen.contains(&o.name) {
                    // Over a fullscreen window: the island's pop-up's pill alone, or nothing.
                    match self.chrome_pop_up(o.id) {
                        Some(pill) => BarInput::Only(vec![pill]),
                        None => BarInput::None,
                    }
                } else if sheets.is_empty() {
                    BarInput::Strip
                } else {
                    BarInput::StripAnd(sheets)
                };
                let keys = if holds {
                    mode
                } else if want == Some(o.id) {
                    2
                } else {
                    0
                };
                (o.id, input, keys)
            })
            .collect();
        for (id, input, keys) in plans {
            let Some(o) = self.outputs.iter_mut().find(|o| o.id == id) else {
                continue;
            };
            let old = o.bar_plan.replace((input.clone(), keys));
            if old.as_ref().map(|p| &p.0) != Some(&input) {
                let strip = super::surfaces::bar_rect(o.size.width);
                tasks.push(set_input_region(
                    o.bar,
                    match input {
                        BarInput::Whole => None,
                        BarInput::None => Some(Vec::new()),
                        BarInput::Strip => Some(vec![strip]),
                        BarInput::Only(rects) => Some(
                            rects
                                .into_iter()
                                .map(|(x, y, width, height)| InputRegionRect {
                                    x,
                                    y,
                                    width,
                                    height,
                                })
                                .collect(),
                        ),
                        BarInput::StripAnd(rects) => Some(
                            std::iter::once(strip)
                                .chain(rects.into_iter().map(|(x, y, width, height)| {
                                    InputRegionRect {
                                        x,
                                        y,
                                        width,
                                        height,
                                    }
                                }))
                                .collect(),
                        ),
                    },
                ));
            }
            if old.map(|p| p.1) != Some(keys) {
                tasks.push(set_keyboard_interactivity(
                    o.bar,
                    super::surfaces::keyboard(keys),
                ));
            }
        }
        Task::batch(tasks)
    }
}

/// What a bar surface takes the pointer on (`App::sync_bar_keyboard`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BarInput {
    /// The bar's strip.
    Strip,
    /// The strip and what hangs from the island (their sheets, in the surface's coordinates).
    StripAnd(Vec<(i32, i32, i32, i32)>),
    /// These boxes alone (over a fullscreen window: the island's pop-up's pill).
    Only(Vec<(i32, i32, i32, i32)>),
    /// The whole surface: it holds a panel.
    Whole,
    /// Nothing: a fullscreen window is over the bar.
    None,
}
