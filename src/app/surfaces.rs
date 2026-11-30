//! Surfaces on each output: making them for an output, what each takes (input, keyboard,
//! exclusive zones), the open panel's own surface, the frame and the workspace pill.

use super::*;

/// The wallpaper's surface on output `out`: the whole screen, under everything.
pub(crate) fn wallpaper_settings(out: OutputId) -> LayerShellSettings {
    LayerShellSettings {
        namespace: "kestrel-wallpaper".into(),
        output: Some(out),
        exclusive_zone: -1,
        anchor: Anchor::all(),
        layer: Layer::Background,
        ..LayerShellSettings::default()
    }
}

impl App {
    pub(crate) fn add_output(&mut self, info: kestrel_runtime::OutputInfo) -> Task<Message> {
        if self.outputs.iter().any(|o| o.id == info.id) {
            return Task::none();
        }
        let (w, h) = info.logical_size.unwrap_or((1920, 1080));
        let size = Size::new(w as f32, h as f32);
        // Strips are sized for the configured frame and stay while it is off (game mode,
        // pills); they draw nothing then.
        let f = self.config.frame;
        let t = f.thickness;
        let out = Some(info.id);
        let mut tasks: Vec<Task<Message>> = Vec::new();
        let mut surfaces = Vec::new();
        let oid = info.id;
        let mut make = |role: Role,
                        s: LayerShellSettings,
                        roles: &mut HashMap<SurfaceId, (OutputId, Role)>,
                        tasks: &mut Vec<Task<Message>>| {
            let (id, task) = new_layer_surface(s);
            roles.insert(id, (oid, role));
            surfaces.push(id);
            tasks.push(task);
            id
        };
        let base = |namespace: &str| LayerShellSettings {
            namespace: namespace.into(),
            output: out,
            exclusive_zone: -1,
            ..LayerShellSettings::default()
        };
        make(
            Role::Wallpaper,
            wallpaper_settings(oid),
            &mut self.roles,
            &mut tasks,
        );
        // Space reservations: invisible, so drawing never depends on how the compositor
        // orders exclusive zones. Always present; `reserve_zones` sets how much each holds.
        let zones = self.reserve_zones();
        let mut reserves = Vec::new();
        for ((anchor, sz), zone) in [
            (Anchor::TOP | Anchor::LEFT | Anchor::RIGHT, (0, 1)),
            (Anchor::LEFT | Anchor::TOP | Anchor::BOTTOM, (1, 0)),
            (Anchor::RIGHT | Anchor::TOP | Anchor::BOTTOM, (1, 0)),
            (Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT, (0, 1)),
        ]
        .into_iter()
        .zip(zones)
        {
            let id = make(
                Role::Reserve,
                LayerShellSettings {
                    anchor,
                    exclusive_zone: zone,
                    size: Some(sz),
                    ..base("kestrel-reserve")
                },
                &mut self.roles,
                &mut tasks,
            );
            tasks.push(set_input_region(id, Some(vec![])));
            reserves.push(id);
        }
        for (edge, anchor, sz) in [
            (
                Edge::Left,
                Anchor::LEFT | Anchor::TOP | Anchor::BOTTOM,
                (t as u32, 0),
            ),
            (
                Edge::Right,
                Anchor::RIGHT | Anchor::TOP | Anchor::BOTTOM,
                (t as u32, 0),
            ),
            (
                Edge::Bottom,
                Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
                (0, (t + f.radius) as u32),
            ),
        ] {
            if t <= 0.0 {
                break;
            }
            let id = make(
                Role::Frame(edge),
                LayerShellSettings {
                    anchor,
                    size: Some(sz),
                    ..base("kestrel-frame")
                },
                &mut self.roles,
                &mut tasks,
            );
            tasks.push(set_input_region(id, Some(vec![])));
        }
        // The bar: a strip across the top, tall enough for the frame's corners under it. Never
        // resized (a resize shows the old frame stretched for a moment). Being small, its own
        // motion repaints a strip instead of the whole screen.
        let bar = make(
            Role::Bar,
            LayerShellSettings {
                anchor: Anchor::TOP | Anchor::LEFT | Anchor::RIGHT,
                size: Some((0, BAR_SURFACE as u32)),
                ..base("kestrel")
            },
            &mut self.roles,
            &mut tasks,
        );
        tasks.push(set_input_region(bar, Some(vec![bar_rect(size.width)])));
        // Panels, toasts and pop-ups: the whole output, always (never resized either), above
        // the bar. Input only where something is; idle, it draws and repaints nothing.
        let overlay = make(
            Role::Overlay,
            LayerShellSettings {
                anchor: Anchor::all(),
                size: Some((0, 0)),
                // Above fullscreen apps: a panel opened over one (the overview over a fullscreen
                // window) must show. Banners hold back while a screen is fullscreen instead.
                layer: Layer::Overlay,
                ..base("kestrel-overlay")
            },
            &mut self.roles,
            &mut tasks,
        );
        tasks.push(set_input_region(overlay, Some(vec![])));
        self.outputs.push(Output {
            id: info.id,
            name: info.name.clone(),
            info,
            size,
            overlay,
            surfaces,
            reserves,
            plan: None,
            bar,
            bar_keyboard: false,
            island_w: 0.0,
            island_rest: 0.0,
        });
        Task::batch(tasks)
    }

    /// The screen frame in effect: none in game mode (a game gets every pixel) and none with
    /// floating pills (nothing is drawn around the screen).
    pub fn frame(&self) -> config::Frame {
        if self.game_mode || self.config.bar.style.floating() {
            config::Frame {
                thickness: 0.0,
                radius: 0.0,
            }
        } else {
            self.config.frame
        }
    }

    /// How far panels keep from the screen's sides: flush with the frame, or lined up with the
    /// floating pills (never touching the screen edge).
    pub fn panel_edge(&self) -> f32 {
        if self.config.bar.style.floating() {
            crate::shell::bar::PILL_MARGIN
        } else {
            self.frame().thickness
        }
    }

    /// Exclusive zones for the top, left, right and bottom reservations.
    pub(crate) fn reserve_zones(&self) -> [i32; 4] {
        let t = self.frame().thickness as i32;
        let top = if self.config.bar.style.floating() {
            // Pills float a few pixels down; windows start just below them.
            shell::bar::PILL_BOTTOM.ceil() as i32
        } else {
            tok::BAR as i32
        };
        [top, t, t, t]
    }

    /// The frame in effect changed (game mode, bar style): move the reserved space and redraw
    /// the strips, without recreating any surface (that flashed the whole screen).
    pub fn apply_frame(&mut self) -> Task<Message> {
        let zones = self.reserve_zones();
        let mut tasks = Vec::new();
        for o in &self.outputs {
            for (id, zone) in o.reserves.iter().zip(zones) {
                tasks.push(set_exclusive_zone(*id, zone));
            }
        }
        tasks.push(self.sync_surfaces());
        Task::batch(tasks)
    }

    /// Recreates every output's surfaces (only when the configured frame size changes).
    pub fn rebuild_outputs(&mut self) -> Task<Message> {
        let infos: Vec<kestrel_runtime::OutputInfo> =
            self.outputs.iter().map(|o| o.info.clone()).collect();
        let mut tasks = Vec::new();
        for info in infos {
            tasks.push(self.remove_output(info.id));
            tasks.push(self.add_output(info));
        }
        Task::batch(tasks)
    }

    pub(crate) fn remove_output(&mut self, id: OutputId) -> Task<Message> {
        let Some(i) = self.outputs.iter().position(|o| o.id == id) else {
            return Task::none();
        };
        let o = self.outputs.remove(i);
        let mut gone = Task::none();
        if self.panel.as_ref().is_some_and(|p| p.output == id) {
            self.panel = None;
            gone = self.drop_panel_surface();
        }
        Task::batch(std::iter::once(gone).chain(o.surfaces.into_iter().map(|s| {
            self.roles.remove(&s);
            destroy_layer_surface(s)
        })))
    }

    /// The output where toasts and the OSD appear: the focused one.
    /// The island on `id` measures `w` wide inside (its content): what is placed by it follows.
    /// Reported only when it changed, so an unchanged view wakes nothing.
    pub(crate) fn island_measured(&mut self, id: OutputId, w: f32) {
        let rest = !crate::modules::island::taken(self);
        if let Some(o) = self.outputs.iter_mut().find(|o| o.id == id) {
            o.island_w = w;
            if rest {
                o.island_rest = w;
            }
        }
    }

    pub fn focused_output(&self) -> Option<OutputId> {
        self.outputs
            .iter()
            .find(|o| o.name == self.hypr.focused_monitor)
            .or(self.outputs.first())
            .map(|o| o.id)
    }

    /// The overlay's input and keyboard for what it shows: everything below the bar while a
    /// panel is open (a click outside closes it; the bar's own pills still switch panels), the
    /// toasts otherwise, and nothing when idle so the screen stays usable.
    pub(crate) fn sync_surfaces(&mut self) -> Task<Message> {
        let mut tasks = Vec::new();
        // A closing panel gives the keyboard and the screen back at once, not when its
        // animation ends, so the app you return to responds immediately.
        let panel = self
            .panel
            .as_ref()
            .filter(|p| p.open)
            .map(|p| (p.output, p.kind));
        let keys = self.panel_keys;
        let self_typing = &self.panels.control;
        // The keyboard the open panel takes (given to its own surface, below).
        let mut panel_keyboard: Option<u8> = None;
        for o in &mut self.outputs {
            let plan = if let Some((_, kind)) = panel.filter(|(id, _)| *id == o.id) {
                // Taking the keyboard makes the app you are using lose focus (it greys out).
                // So a panel takes it at once only when it is for typing, or was opened from
                // the keyboard (a shortcut: Esc and the arrows are expected there). Opened with
                // the mouse, it is on demand: your app keeps the keyboard until you click into
                // the panel, and then the panel has it (a click into a search field types
                // there, as in any window). With none at all, a field clicked in a
                // mouse-opened panel (the notifications' search) got its keys only after a
                // later switch to exclusive, and the first ones went to the app (a report).
                let typing = kind.takes_keyboard()
                    || (kind == PanelKind::Control && panels::control::typing(self_typing))
                    || (kind == PanelKind::Notifications && self.panels.notifications.searching);
                let keyboard = if typing || keys { 2 } else { 1 };
                panel_keyboard = Some(keyboard);
                Plan {
                    region: Some(vec![(
                        0,
                        tok::BAR as i32,
                        o.size.width as i32,
                        (o.size.height - tok::BAR) as i32,
                    )]),
                    // A panel on its own surface takes the keyboard there (its text fields
                    // live there); the overlay behind it only catches clicks.
                    keyboard: 0,
                }
            } else {
                // Idle: no input at all (the drop-down pop-up never takes clicks; banners have
                // their own surface).
                Plan {
                    region: Some(Vec::new()),
                    keyboard: 0,
                }
            };
            if o.plan.as_ref() == Some(&plan) {
                continue;
            }
            log::debug!("surface plan for {}: {:?}", o.name, plan);
            let old = o.plan.replace(plan.clone());
            if old.as_ref().map(|p| &p.region) != Some(&plan.region) {
                tasks.push(set_input_region(
                    o.overlay,
                    plan.region.as_ref().map(|r| {
                        r.iter()
                            .map(|&(x, y, width, height)| InputRegionRect {
                                x,
                                y,
                                width,
                                height,
                            })
                            .collect()
                    }),
                ));
            }
            if old.as_ref().map(|p| p.keyboard) != Some(plan.keyboard) {
                tasks.push(set_keyboard_interactivity(
                    o.overlay,
                    match plan.keyboard {
                        2 => KeyboardInteractivity::Exclusive,
                        1 => KeyboardInteractivity::OnDemand,
                        _ => KeyboardInteractivity::None,
                    },
                ));
            }
        }
        if let (Some(k), Some((id, kind, given))) = (panel_keyboard, self.panel_surface)
            && given & !FRESH != k
        {
            self.panel_surface = Some((id, kind, k | (given & FRESH)));
            tasks.push(set_keyboard_interactivity(
                id,
                match k {
                    2 => KeyboardInteractivity::Exclusive,
                    1 => KeyboardInteractivity::OnDemand,
                    _ => KeyboardInteractivity::None,
                },
            ));
        }
        Task::batch(tasks)
    }

    /// Where the open panel's own surface goes and how big it is: (x, top, width, height).
    pub(crate) fn panel_rect(&self) -> Option<(OutputId, f32, f32, f32, f32)> {
        let p = self.panel.as_ref().filter(|p| p.open)?;
        let o = self.output(p.output)?;
        // The screen picker covers its whole screen, the bar included.
        if p.kind == PanelKind::Picker {
            return Some((p.output, 0.0, 0.0, o.size.width, o.size.height));
        }
        let (x, w) = shell::bar::panel_span(self, p, o.size.width, self.panel_edge());
        let h = p
            .kind
            .height_for(self)
            .or_else(|| self.natural.get(&p.kind).map(|s| s.height))
            .unwrap_or(p.h)
            .max(1.0);
        let top = tok::BAR + crate::ui::shape::FLOAT_GAP;
        Some((p.output, x, top, w, h))
    }

    /// The open panel on a surface of its own, a card drawn by the render thread
    /// (`render::Panels`): its surface is a strip from the top of the screen, as wide as the
    /// panel and the button it came from, never resized while it is open (a resize would restart
    /// its thread), taking input only where the panel is; its card grows out of the button.
    pub(crate) fn sync_panel_surface(&mut self) -> Task<Message> {
        let Some((output, x, top, w, h)) = self.panel_rect() else {
            return self.drop_panel_surface();
        };
        let Some(screen) = self.output(output).map(|o| o.size) else {
            return self.drop_panel_surface();
        };
        let kind = self.panel.as_ref().map(|p| p.kind);
        let from = self.panel.as_ref().map(|p| p.from).unwrap_or_default();
        let (size, margin, region) = {
            // The strip covers the button too, so the card can start as it.
            let pressed = from.width >= 1.0;
            let x0 = if pressed { x.min(from.x) } else { x }.floor();
            let x1 = if pressed {
                (x + w).max(from.x + from.width)
            } else {
                x + w
            }
            .ceil();
            let region = (
                (x - x0).round() as i32,
                top.round() as i32,
                w.ceil() as i32,
                h.ceil() as i32,
            );
            let to = kestrel_scene::Rect::new(x - x0, top, w, h);
            // It grows out from under the bar, never over it: from a sliver as wide as the
            // button, where the panel's top is (starting on the button itself, the card was
            // drawn over the bar's icons: it read as a glitch above the bar, a report
            // 2026-11-21).
            let (start, start_r) = if pressed {
                let sh = tok::PANEL_SEED.1;
                (
                    kestrel_scene::Rect::new(from.x - x0, top, from.width, sh),
                    sh / 2.0,
                )
            } else {
                // Opened by a key: from a small pill where the panel's top meets the bar.
                let (sw, sh) = (tok::PANEL_SEED.0, tok::PANEL_SEED.1);
                (
                    kestrel_scene::Rect::new(to.x + (w - sw) / 2.0, top, sw, sh),
                    sh / 2.0,
                )
            };
            let frosted = self.config.material == config::Material::Frosted;
            let base = self.scheme.base;
            let alpha = if frosted {
                tok::GLASS * self.scheme.opacity
            } else {
                1.0
            };
            self.panel_morph = Some(if kind == Some(PanelKind::Picker) {
                // The picker is its picture: no card of its own, square, nothing blurred.
                crate::render::Morph {
                    from: to,
                    from_radius: tok::NONE,
                    to,
                    radius: tok::NONE,
                    fill: [0.0; 4],
                    blur: false,
                    closing: false,
                }
            } else {
                crate::render::Morph {
                    from: start,
                    from_radius: start_r,
                    to,
                    radius: tok::R_PANEL(),
                    fill: [base.r, base.g, base.b, base.a * alpha],
                    blur: frosted,
                    closing: false,
                }
            });
            (
                ((x1 - x0) as u32, screen.height.ceil() as u32),
                (0, 0, 0, x0 as i32),
                Some(region),
            )
        };
        let region_task = |id: SurfaceId, r: Option<(i32, i32, i32, i32)>| {
            set_input_region(
                id,
                r.map(|(x, y, width, height)| {
                    vec![InputRegionRect {
                        x,
                        y,
                        width,
                        height,
                    }]
                }),
            )
        };
        match self.panel_surface {
            Some((id, k, _))
                if Some(k) == kind && self.roles.get(&id).map(|r| r.0) == Some(output) =>
            {
                // Told only when its place, size or input region really changes (this runs
                // after every update).
                let mut tasks = Vec::new();
                if self.panel_region != region {
                    self.panel_region = region;
                    tasks.push(region_task(id, region));
                }
                if self.panel_geom != Some((size, margin)) {
                    self.panel_geom = Some((size, margin));
                    tasks.push(set_size(id, size));
                    tasks.push(set_margin(id, margin));
                }
                Task::batch(tasks)
            }
            _ => {
                let gone = self.hand_over_panel_surface();
                if kestrel_scene::tracing() {
                    log::info!("{:.1} panel surface asked for", kestrel_scene::trace_ms());
                }
                self.panel_geom = Some((size, margin));
                // The keyboard it needs from the start (set after creation it raced the
                // surface being made, and typing went nowhere).
                let k = self.panel_keyboard_mode();
                let (id, task) = new_layer_surface(LayerShellSettings {
                    anchor: Anchor::TOP | Anchor::LEFT,
                    layer: Layer::Overlay,
                    keyboard_interactivity: match k {
                        2 => KeyboardInteractivity::Exclusive,
                        1 => KeyboardInteractivity::OnDemand,
                        _ => KeyboardInteractivity::None,
                    },
                    exclusive_zone: -1,
                    size: Some(size),
                    margin,
                    namespace: "kestrel-panel".into(),
                    output: Some(output),
                });
                self.roles.insert(id, (output, Role::Panel));
                if let Some(kd) = kind {
                    self.panel_surface = Some((id, kd, k | FRESH));
                }
                self.panel_region = region;
                Task::batch([gone, task, region_task(id, region)])
            }
        }
    }

    /// The keyboard the open panel needs: 2 exclusive (typing panels, or opened from a key), 1
    /// on demand (opened with the mouse: your app keeps its focus until you click into it).
    pub(crate) fn panel_keyboard_mode(&self) -> u8 {
        let Some(kind) = self.panel.as_ref().filter(|p| p.open).map(|p| p.kind) else {
            return 0;
        };
        let typing = kind.takes_keyboard()
            || (kind == PanelKind::Control && panels::control::typing(&self.panels.control))
            || (kind == PanelKind::Notifications && self.panels.notifications.searching);
        if typing || self.panel_keys { 2 } else { 1 }
    }

    /// The banner's own surface follows the state after every update: there while a banner
    /// shows on the focused screen, its card grown out of the island to the banner's measured
    /// height (`banner_h`); with none left it shrinks back into the island and goes.
    pub(crate) fn sync_banner_surface(&mut self) -> Task<Message> {
        let pill_h = tok::BAR - 6.0;
        let island = |o: &Output, w: f32| {
            let pw = (o.island_w + 2.0 * tok::L).clamp(pill_h, w);
            kestrel_scene::Rect::new((w - pw) / 2.0, shell::bar::card_rect(0.0, w).1, pw, pill_h)
        };
        let spec = self
            .focused_output()
            .filter(|_| !self.toasts.is_empty() && self.banner_h > 0.0)
            .and_then(|id| self.output(id))
            .map(|o| {
                let (_, top, _, _) = shell::bar::card_rect(self.banner_h, o.size.width);
                // As wide as the screen (taking the pointer only on its card): swiped away, the
                // card slides out past the screen's edge, nothing cuts it on the way.
                let w = o.size.width;
                CardSpec {
                    output: o.id,
                    width: w,
                    screen: o.size,
                    from: island(o, w),
                    from_radius: pill_h / 2.0,
                    to: kestrel_scene::Rect::new(
                        ((w - TOAST_WIDTH) / 2.0).round(),
                        top,
                        TOAST_WIDTH,
                        self.banner_h,
                    ),
                    input: true,
                    radius: tok::R_PANEL(),
                }
            });
        // Back into the island as it is now.
        let back = self
            .focused_output()
            .and_then(|id| self.output(id))
            .map(|o| island(o, o.size.width));
        let look = self.card_look();
        let mut slot = self.banner.take();
        let task = sync_card(&mut slot, spec, back, look, self);
        self.banner = slot;
        task
    }

    /// The drop-down pop-up's own surface (volume, brightness, a device: where the island does
    /// not host it): a card growing from under the bar's centre to the pop-up, for as long as
    /// it lasts; it takes no input.
    pub(crate) fn sync_osd_surface(&mut self) -> Task<Message> {
        // Where the island hosts the pop-ups, this surface is their expanded card instead,
        // grown out of the island as a banner is and taking the pointer.
        if crate::modules::island::hosts_osd(self) {
            return self.sync_expanded_surface();
        }
        let seed = |w: f32| {
            let (sw, sh) = tok::PANEL_SEED;
            kestrel_scene::Rect::new((w - sw) / 2.0, OSD_TOP, sw, sh)
        };
        let shown = self.live_osd().is_some()
            && !crate::modules::island::hosts_osd(self)
            && self.panel.as_ref().is_none_or(|p| !p.open);
        let spec = self
            .focused_output()
            .filter(|_| shown && self.osd_h > 0.0)
            .and_then(|id| self.output(id))
            .map(|o| CardSpec {
                output: o.id,
                width: OSD_WIDTH,
                screen: o.size,
                from: seed(OSD_WIDTH),
                from_radius: tok::PANEL_SEED.1 / 2.0,
                to: kestrel_scene::Rect::new(0.0, OSD_TOP, OSD_WIDTH, self.osd_h),
                input: false,
                radius: tok::R_PANEL(),
            });
        let look = self.card_look();
        let mut slot = self.osd_card.take();
        let task = sync_card(&mut slot, spec, Some(seed(OSD_WIDTH)), look, self);
        self.osd_card = slot;
        task
    }

    /// The shortcuts on screen (`shell::keys`): a clear strip at the bottom of the focused
    /// screen while they are on, holding the pill; it takes no input. Clear (no card of its
    /// own): the pill is the strip's content and comes and goes by itself.
    pub(crate) fn sync_keys_surface(&mut self) -> Task<Message> {
        let spec = self
            .focused_output()
            .filter(|_| self.keys_on || self.keys_shown.is_some())
            .and_then(|id| self.output(id))
            .map(|o| {
                let strip = kestrel_scene::Rect::new(
                    0.0,
                    (o.size.height
                        - crate::shell::keys::BOTTOM
                        - crate::shell::keys::STRIP_H / 2.0)
                        .round(),
                    KEYS_WIDTH,
                    crate::shell::keys::STRIP_H,
                );
                CardSpec {
                    output: o.id,
                    width: KEYS_WIDTH,
                    screen: o.size,
                    from: strip,
                    from_radius: 0.0,
                    to: strip,
                    input: false,
                    radius: 0.0,
                }
            });
        let mut slot = self.keys_card.take();
        let task = sync_card(&mut slot, spec, None, ([0.0; 4], false), self);
        self.keys_card = slot;
        task
    }

    /// The island's pop-up grown into its card (`osd_expanded`: the pointer on it, or a click):
    /// a card out of the island, as wide as `EXPANDED_WIDTH`, to its measured height; with the
    /// card closed it shrinks back into the island and goes.
    fn sync_expanded_surface(&mut self) -> Task<Message> {
        let pill_h = tok::BAR - 6.0;
        let island = |o: &Output, w: f32| {
            let pw = (o.island_w + 2.0 * tok::L).clamp(pill_h, w);
            kestrel_scene::Rect::new((w - pw) / 2.0, shell::bar::card_rect(0.0, w).1, pw, pill_h)
        };
        let shown =
            self.osd_expanded && self.expandable() && self.panel.as_ref().is_none_or(|p| !p.open);
        let spec = self
            .focused_output()
            .filter(|_| shown && self.osd_h > 0.0)
            .and_then(|id| self.output(id))
            .map(|o| {
                // One object: the card is the pill grown (it starts as the pill, exactly, and
                // grows from the pill's top edge into the card; its top row is the pill's
                // content), and shrinks back into it. The pill hides while it shows.
                // Wider than the pill, it lies over what is beside the island, as a banner
                // does; the island never widens (its neighbours moving read as a glitch).
                let pill = island(o, EXPANDED_WIDTH);
                let w = self.card_width();
                CardSpec {
                    output: o.id,
                    width: EXPANDED_WIDTH,
                    screen: o.size,
                    from: pill,
                    from_radius: pill_h / 2.0,
                    to: kestrel_scene::Rect::new(
                        ((EXPANDED_WIDTH - w) / 2.0).round(),
                        pill.y,
                        w,
                        self.osd_h,
                    ),
                    input: true,
                    radius: tok::R_PANEL(),
                }
            });
        // Back into the pill.
        let back = self
            .focused_output()
            .and_then(|id| self.output(id))
            .map(|o| island(o, EXPANDED_WIDTH));
        let look = self.card_look();
        let mut slot = self.osd_card.take();
        let task = sync_card(&mut slot, spec, back, look, self);
        self.osd_card = slot;
        task
    }

    /// A card's fill and whether the compositor blurs behind it (the panels' material).
    fn card_look(&self) -> ([f32; 4], bool) {
        let frosted = self.config.material == config::Material::Frosted;
        let base = self.scheme.base;
        let alpha = if frosted {
            tok::GLASS * self.scheme.opacity
        } else {
            1.0
        };
        ([base.r, base.g, base.b, base.a * alpha], frosted)
    }

    /// The panel's own surface goes, at once: a panel leaves where it rests, at once (design
    /// call 2026-11-22, `render::Panels::sync`), so nothing is left to show. It stayed 260 ms
    /// for a shrink that no longer plays, and what waits for it to be gone (a window chosen in
    /// the overview, a capture) waited that long: the overview's click felt slow (a report
    /// 2026-11-24). Its renderer lets it go on the next sync; the surface is destroyed then.
    pub(crate) fn drop_panel_surface(&mut self) -> Task<Message> {
        self.panel_geom = None;
        self.panel_region = None;
        self.panel_morph = None;
        match self.panel_surface.take() {
            Some((id, _, _)) => {
                self.roles.remove(&id);
                destroy_layer_surface(id)
            }
            None => Task::none(),
        }
    }

    /// The panel's surface goes because another panel takes its place (the screen picker over
    /// the notifications, one panel for another): it stays as it is, taking no input, until
    /// the new one shows, then goes. Gone at once, the screen showed neither for the new
    /// surface's first frames, a flash (a report 2026-11-26: the notifications vanished for
    /// a moment when a screenshot was asked for over them).
    fn hand_over_panel_surface(&mut self) -> Task<Message> {
        let Some(m) = self.panel_morph else {
            return self.drop_panel_surface();
        };
        self.panel_geom = None;
        self.panel_region = None;
        self.panel_morph = None;
        let Some((id, _, _)) = self.panel_surface.take() else {
            return Task::none();
        };
        // In place as it was (not closing): the render thread keeps its last picture, until
        // the new panel's view has started (`App::handing`, after the panels' sync), or at
        // the latest after PANEL_HANDOVER.
        self.closing_panels.push((id, m));
        self.handing.push(id);
        Task::batch([
            set_input_region(id, Some(vec![])),
            set_keyboard_interactivity(id, KeyboardInteractivity::None),
            Task::perform(
                async { tokio::time::sleep(tok::PANEL_HANDOVER).await },
                move |()| Message::PanelGone(id),
            ),
        ])
    }

    pub fn output(&self, id: OutputId) -> Option<&Output> {
        self.outputs.iter().find(|o| o.id == id)
    }
}

/// Where the drop-down pop-up's card sits: under the bar, as the panels do.
const OSD_TOP: f32 = tok::BAR + crate::ui::shape::FLOAT_GAP;

/// A card surface on the core that is not a panel (the banner, the drop-down pop-up): its
/// surface, output, input region and where its card goes.
pub(crate) struct CardSurface {
    pub id: SurfaceId,
    output: OutputId,
    region: Option<crate::app::Region>,
    pub morph: crate::render::Morph,
}

/// Where a card surface should be: its output and screen, its strip's width (centred), where
/// its card grows from and to (strip coordinates), and whether it takes clicks there.
struct CardSpec {
    output: OutputId,
    width: f32,
    screen: kestrel_runtime::Size,
    from: kestrel_scene::Rect,
    from_radius: f32,
    to: kestrel_scene::Rect,
    input: bool,
    /// The card's corners once grown (`R_PANEL`; a pill's half its height).
    radius: f32,
}

/// A card surface follows `spec` (none: it shrinks back to `back` and goes, after
/// `PANEL_GONE`), its look `look` (fill, blur). While it stays it keeps where it grew from.
fn sync_card(
    slot: &mut Option<CardSurface>,
    spec: Option<CardSpec>,
    back: Option<kestrel_scene::Rect>,
    look: ([f32; 4], bool),
    app: &mut App,
) -> Task<Message> {
    let Some(spec) = spec else {
        let Some(c) = slot.take() else {
            return Task::none();
        };
        let id = c.id;
        app.closing_panels.push((
            id,
            crate::render::Morph {
                from: back.unwrap_or(c.morph.from),
                closing: true,
                ..c.morph
            },
        ));
        return Task::batch([
            set_input_region(id, Some(vec![])),
            Task::perform(
                async { tokio::time::sleep(tok::PANEL_GONE).await },
                move |()| Message::PanelGone(id),
            ),
        ]);
    };
    let morph = crate::render::Morph {
        from: spec.from,
        from_radius: spec.from_radius,
        to: spec.to,
        radius: spec.radius,
        fill: look.0,
        blur: look.1,
        closing: false,
    };
    let region = spec.input.then(|| {
        (
            spec.to.x as i32,
            spec.to.y as i32,
            spec.to.w.ceil() as i32,
            spec.to.h.ceil() as i32,
        )
    });
    let region_task = |id: SurfaceId, r: Option<crate::app::Region>| {
        set_input_region(
            id,
            Some(
                r.map(|(x, y, width, height)| InputRegionRect {
                    x,
                    y,
                    width,
                    height,
                })
                .into_iter()
                .collect(),
            ),
        )
    };
    match slot {
        Some(c) if c.output == spec.output => {
            // While it is there, the card keeps where it grew from.
            c.morph = crate::render::Morph {
                from: c.morph.from,
                ..morph
            };
            if c.region == region {
                return Task::none();
            }
            c.region = region;
            region_task(c.id, region)
        }
        _ => {
            let gone = sync_card(slot, None, back, look, app);
            let x0 = ((spec.screen.width - spec.width) / 2.0).round();
            let (id, task) = new_layer_surface(LayerShellSettings {
                anchor: Anchor::TOP | Anchor::LEFT,
                layer: Layer::Overlay,
                keyboard_interactivity: KeyboardInteractivity::None,
                exclusive_zone: -1,
                size: Some((spec.width as u32, spec.screen.height.ceil() as u32)),
                margin: (0, 0, 0, x0 as i32),
                // A panel's namespace: the compositor leaves its motion to it.
                namespace: "kestrel-panel".into(),
                output: Some(spec.output),
            });
            app.roles.insert(id, (spec.output, Role::Panel));
            *slot = Some(CardSurface {
                id,
                output: spec.output,
                region,
                morph,
            });
            Task::batch([gone, task, region_task(id, region)])
        }
    }
}

pub(crate) fn bar_rect(width: f32) -> InputRegionRect {
    InputRegionRect {
        x: 0,
        y: 0,
        width: width as i32,
        height: tok::BAR as i32,
    }
}

/// Centre a panel under its button. Near a screen edge it merges into the frame instead,
/// so there is never a sliver of wallpaper between panel and frame.
/// Where a panel of width `w` hangs under a button centred at `center`: centred on it, or held
/// against the edge (`edge` px in: the frame, or the floating pills' margin) when it would
/// come close to the screen's side.
pub(crate) fn place(center: f32, w: f32, screen_w: f32, edge: f32) -> f32 {
    let margin = edge + tok::JOIN + 24.0;
    let x = center - w / 2.0;
    if x < margin {
        edge
    } else if x + w > screen_w - margin {
        screen_w - edge - w
    } else {
        x
    }
}
