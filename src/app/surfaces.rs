//! Surfaces on each output: making them for an output, what each takes (input, keyboard,
//! exclusive zones), the open panel's own surface, the frame and the workspace pill.

use super::*;
use crate::panels::PanelSpec;
use crate::panels::registry::{self, Material, Place, Spec, Yields, rank};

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
        let f = self.config.frame();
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
        // resized (a resize shows the old frame stretched for a moment). Being small, a change
        // in it repaints a strip instead of the whole screen.
        // On the overlay layer (docs/design/CHROME-2026-12-16.md): a panel hung from the bar is
        // drawn on this surface, and must show over a fullscreen app; over one the bar itself
        // draws nothing (`shell::core_bar::view`). Its height follows what it holds
        // (`App::chrome_of`).
        let bar = make(
            Role::Bar,
            LayerShellSettings {
                anchor: Anchor::TOP | Anchor::LEFT | Anchor::RIGHT,
                size: Some((0, BAR_SURFACE as u32)),
                layer: Layer::Overlay,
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
            bar_plan: None,
            under: false,
            island_w: 0.0,
            island_rest: 0.0,
        });
        Task::batch(tasks)
    }

    /// The screen frame in effect (`shell::hang::frame`).
    pub fn frame(&self) -> config::Frame {
        shell::hang::frame(&self.config, self.switches.game_mode)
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
        let kept = self.unpark(|p| p.output == id);
        Task::batch(
            [gone, kept]
                .into_iter()
                .chain(o.surfaces.into_iter().map(|s| {
                    self.roles.remove(&s);
                    destroy_layer_surface(s)
                })),
        )
    }

    /// The output where toasts and the OSD appear: the focused one.
    /// The island on `id` measures `w` wide inside (its content): what is placed by it follows.
    /// Reported only when it changed, so an unchanged view wakes nothing.
    pub(crate) fn island_measured(&mut self, id: OutputId, w: f32) {
        let rest = !self.island_taken();
        if let Some(o) = self.outputs.iter_mut().find(|o| o.id == id) {
            o.island_w = w;
            if rest {
                o.island_rest = w;
            }
        }
    }

    /// The screen Hyprland has focused, or why there is none: the one place "the focused
    /// screen" is looked up. Never another screen in its place: the first one stood in, so a
    /// panel or a banner opened on a screen the user was not looking at (QA 2026-12-05).
    pub(crate) fn focused(&self) -> Result<&Output, String> {
        let name = &self.hypr.focused_monitor;
        if name.is_empty() {
            return Err("Hyprland has not said which screen is focused yet".into());
        }
        self.outputs
            .iter()
            .find(|o| &o.name == name)
            .ok_or_else(|| format!("the focused screen {name} has no kestrel surface yet"))
    }

    /// `focused`'s id, for callers that wait for one (a banner shows once it is known).
    pub fn focused_output(&self) -> Option<OutputId> {
        self.focused().ok().map(|o| o.id)
    }

    /// The overlay's input and keyboard for what it shows: everything below the bar while a
    /// panel is open (a click outside closes it; the bar's own pills still switch panels), the
    /// toasts otherwise, and nothing when idle so the screen stays usable.
    pub(crate) fn sync_surfaces(&mut self) -> Task<Message> {
        let mut tasks = Vec::new();
        // A closing panel gives the keyboard and the screen back at once, so the app you return
        // to responds immediately.
        // A panel hung on the bar's surface catches its own outside clicks there
        // (`shell::core_bar::view`'s ground): the catcher is for the others.
        let panel = self
            .panel
            .as_ref()
            .filter(|p| p.open && self.chrome_panel(p.output).is_none())
            .map(|p| (p.output, p.kind));
        // The keyboard the open panel takes (given to its own surface, below): on demand
        // opened with the mouse, then the panel has it once the user clicks into it (a click into a
        // search field types there, as in any window). With none at all, a field clicked in a
        // mouse-opened panel (the notifications' search) got its keys only after a later
        // switch to exclusive, and the first ones went to the app (a report).
        let mode = self.panel_keyboard_mode();
        let mut panel_keyboard: Option<u8> = None;
        for o in &mut self.outputs {
            let plan = if panel.is_some_and(|(id, _)| id == o.id) {
                panel_keyboard = Some(mode);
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
                // Idle: no input at all (banners and the island's card have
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
            tasks.push(set_keyboard_interactivity(id, keyboard(k)));
        }
        tasks.push(self.sync_layers());
        Task::batch(tasks)
    }

    /// The bar's and the overlay's layer on each screen: the top layer while a fullscreen window
    /// is there and neither shows anything over it (no panel open there, no island pop-up),
    /// else the overlay layer. Hyprland gives a fullscreen window the screen to itself (direct
    /// scanout, tearing under an `immediate` rule) only while no overlay-layer surface is mapped
    /// on that screen (`CMonitor::isSolitaryBlocked`'s SC_OVERLAYS, 0.57.2), and both stayed
    /// mapped over every game and video, drawing nothing (OMARCHY-2026-12-18 §5 #1). Moved,
    /// never unmapped: a surface mapping makes Hyprland re-check focus, and a move rides on the
    /// surface's next commit, so one coming back over the window shows with its first frame.
    pub(crate) fn sync_layers(&mut self) -> Task<Message> {
        let under: Vec<bool> = self
            .outputs
            .iter()
            .map(|o| {
                self.hypr.fullscreen.contains(&o.name)
                    && self.chrome_pop_up(o.id).is_none()
                    && !self
                        .panel
                        .as_ref()
                        .is_some_and(|p| p.open && p.output == o.id)
            })
            .collect();
        let mut tasks = Vec::new();
        for (o, under) in self.outputs.iter_mut().zip(under) {
            if o.under == under {
                continue;
            }
            o.under = under;
            log::debug!(
                "{}: the bar and the overlay {}",
                o.name,
                if under {
                    "under the fullscreen window"
                } else {
                    "on top"
                }
            );
            let layer = if under { Layer::Top } else { Layer::Overlay };
            tasks.push(set_layer(o.bar, layer));
            tasks.push(set_layer(o.overlay, layer));
        }
        Task::batch(tasks)
    }

    /// Where the open panel stands on its screen: a hung one where `shell::hang` places it
    /// (under the item it came from, `Panel::item`), the others in the middle (Command
    /// a little above it, the markup editor in it, the password prompt under the bar), the
    /// screen picker over the whole screen, the bar included.
    pub(crate) fn panel_place(&self) -> Option<(OutputId, shell::hang::Hang)> {
        let p = self.panel.as_ref().filter(|p| p.open)?;
        let o = self.output(p.output)?;
        let screen = o.size;
        let spec = p.kind.spec();
        if spec.place == Place::Screen {
            let all = shell::hang::Hang {
                x: tok::NONE,
                top: tok::NONE,
                w: screen.width,
                h: screen.height,
                join: None,
            };
            return Some((p.output, all));
        }
        let w = self.panel_width(p.kind);
        let h = crate::app::route::height(self, p.kind)
            .or_else(|| self.natural.get(&p.kind).map(|s| s.height))
            .unwrap_or(p.h)
            .max(1.0);
        if spec.hangs() {
            let floating = self.config.bar.style.floating();
            let hang = shell::hang::place(floating, self.frame(), screen, p.item, w, h);
            return Some((p.output, hang));
        }
        let w = w.min(screen.width);
        let x = ((screen.width - w) / 2.0).round();
        let top = tok::BAR + crate::ui::shape::FLOAT_GAP;
        let free = (screen.height - tok::BAR - h).max(0.0);
        let top = match spec.place {
            Place::Middle => (tok::BAR + free / 2.0).round().max(top),
            Place::Centred => (tok::BAR + free * SHEET_ABOVE).round().max(top),
            _ => top,
        };
        let sheet = shell::hang::Hang {
            x,
            top,
            w,
            h,
            join: None,
        };
        Some((p.output, sheet))
    }

    /// The panel the bar's own surface holds on output `out` (docs/design/CHROME-2026-12-16.md):
    /// the open panel there when it hangs joined to the bar (the full style), and is not
    /// private (a private one keeps its own surface, out of captures). With its place.
    pub(crate) fn chrome_panel(&self, out: OutputId) -> Option<(PanelKind, shell::hang::Hang)> {
        let p = self.panel.as_ref().filter(|p| p.open && p.output == out)?;
        if self.config.bar.style.floating() || self.panel_private() || !p.kind.spec().hangs() {
            return None;
        }
        let (o, h) = self.panel_place()?;
        (o == out && h.join.is_some()).then_some((p.kind, h))
    }

    /// Output `o`'s bar surface's view, `w` × `h` (`shell::core_bar::view`): what hangs from
    /// the bar built here (taken from `built` when this sync measured it already), what the
    /// bar's drawing needs of the shell read once.
    pub(crate) fn bar_view(
        &self,
        o: &Output,
        w: f32,
        h: f32,
        built: &mut shell::core_bar::Built,
    ) -> crate::ui::core::View {
        let s = self.scheme;
        let look = self.card_look();
        let hung = self.chrome_panel(o.id).map(|(kind, hang)| {
            let body = built
                .panel
                .take()
                .unwrap_or_else(|| super::route::core_view(self, kind));
            shell::hang::on_bar("hung-panel", s, look, &hang, body)
        });
        let sheets = self
            .chrome_sheets(o.id)
            .into_iter()
            .filter_map(|(sheet, hang)| {
                let (key, body) = match sheet {
                    ChromeSheet::Banner => (
                        "hung-banner",
                        built.banner.take().or_else(|| self.banner_view()),
                    ),
                    ChromeSheet::IslandCard => (
                        "hung-card",
                        built.card.take().or_else(|| self.island_card_view()),
                    ),
                };
                Some(shell::hang::on_bar(key, s, look, &hang, body?))
            })
            .collect();
        shell::core_bar::view(
            shell::core_bar::Chrome {
                bar: super::cx::bar(self),
                screen: o.screen(),
                hung,
                sheets,
                fullscreen: self.hypr.fullscreen.contains(&o.name),
                pop_up: self.chrome_pop_up(o.id).is_some(),
                open: self
                    .panel
                    .as_ref()
                    .filter(|p| p.output == o.id && p.open)
                    .map(|p| p.kind),
                covers: self.covers(o.id),
                taken: self.island_taken(),
            },
            w,
            h,
        )
    }

    /// What hangs from the island on output `out`'s bar surface (the full style): the banner
    /// and the island's card, with their places.
    pub(crate) fn chrome_sheets(&self, out: OutputId) -> Vec<(ChromeSheet, shell::hang::Hang)> {
        if self.config.bar.style.floating() || self.focused_output() != Some(out) {
            return Vec::new();
        }
        let banner = self.banner_hang().map(|h| (ChromeSheet::Banner, h));
        let card = self
            .island_card_hang()
            .map(|h| (ChromeSheet::IslandCard, h));
        banner.into_iter().chain(card).collect()
    }

    /// What output `out`'s bar surface holds (`render::Chrome`): the bar's strip, or the
    /// screen's height with the panel hung from the bar (its sheet's box, where the keyboard
    /// stays) or what hangs from the island (their boxes, what takes the pointer).
    pub(crate) fn chrome_of(&self, out: OutputId) -> Option<crate::render::Chrome> {
        let o = self.output(out)?;
        let panel = self.chrome_panel(out);
        let sheets: Vec<kestrel_scene::Rect> = self
            .chrome_sheets(out)
            .into_iter()
            .map(|(_, h)| kestrel_scene::Rect::new(h.x, h.top, h.w, h.h))
            .collect();
        let height = if panel.is_some() || !sheets.is_empty() {
            o.size.height
        } else {
            super::BAR_SURFACE
        };
        Some(crate::render::Chrome {
            height: height.round() as u32,
            panel: panel.map(|(k, h)| (k, kestrel_scene::Rect::new(h.x, h.top, h.w, h.h))),
            sheets,
        })
    }

    /// Panel `kind`'s view `body` as it stands (`shell::hang::view` round a hung one).
    pub(crate) fn placed_view(
        &self,
        kind: PanelKind,
        body: crate::ui::core::View,
    ) -> crate::ui::core::View {
        match self.panel_place() {
            Some((_, h))
                if kind.spec().hangs() && self.panel.as_ref().is_some_and(|p| p.kind == kind) =>
            {
                shell::hang::view(self.scheme, self.card_look(), &h, body)
            }
            _ => body,
        }
    }

    /// The frame's own corners the open panel lies over on output `id` (`Hang::covers`): the
    /// bar and the frame's bottom leave them out while it does.
    pub(crate) fn covers(&self, id: OutputId) -> shell::hang::Covers {
        match self.panel_place() {
            Some((o, h))
                if o == id && self.panel.as_ref().is_some_and(|p| p.kind.spec().hangs()) =>
            {
                h.covers()
            }
            _ => shell::hang::Covers::default(),
        }
    }

    /// The open panel on a surface of its own, a card drawn by the render thread
    /// (`render::Panels`): its surface is its card and its shadow's reach, never more
    /// (`panel_box`), placed and sized with the frame drawn for it (`render::Panels::place`),
    /// taking input only where the panel is.
    pub(crate) fn sync_panel_surface(&mut self) -> Task<Message> {
        let Some((output, place)) = self.panel_place() else {
            return self.park_panel_surface();
        };
        // Hung from the bar, it is drawn on the bar's own surface (`chrome_panel`): none of its
        // own.
        if self.chrome_panel(output).is_some() {
            return self.park_panel_surface();
        }
        let Some(screen) = self.output(output).map(|o| o.size) else {
            return self.drop_panel_surface();
        };
        let kind = self.panel.as_ref().map(|p| p.kind);
        let spec = kind.map(PanelKind::spec);
        let (size, margin, region, card) = {
            // The picker is its picture over the whole screen: no card of its own, square,
            // nothing blurred, no shadow. Every other panel is the shell over the apps
            // (`theme::material`): lifted.
            let material = spec.map_or(Material::Panel, |s| s.material);
            let clear = material == Material::Clear;
            let (x0, y0, size) = panel_box(&place, screen, !clear);
            // A hung panel's card and input are its place's (`shell::hang`): joined, a clear
            // card its view draws the material and the corners on, input on the sheet alone (a
            // press on its corners is a press outside, which closes it).
            let region = shell::hang::input(&place, x0, y0);
            let rect = kestrel_scene::Rect::new(place.x - x0, place.top - y0, place.w, place.h);
            let card = if spec.is_some_and(Spec::hangs) {
                shell::hang::card(&place, x0, y0, self.card_look())
            } else if clear {
                crate::render::Card {
                    rect,
                    radius: tok::NONE,
                    fill: [0.0; 4],
                    blur: false,
                    closing: false,
                    lift: None,
                }
            } else {
                let (fill, blur) = self.card_look();
                let radius = material.radius();
                crate::render::Card {
                    rect,
                    radius,
                    fill,
                    blur,
                    closing: false,
                    lift: Some(crate::render::Lift {
                        cast: rect,
                        radius: [radius; 4],
                        inset: [0.0; 4],
                    }),
                }
            };
            (size, (y0 as i32, 0, 0, x0 as i32), Some(region), card)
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
        // A panel that turns private while open (the Desk showing a network's password) moves
        // to a surface on the private namespace, and back: a surface's namespace is fixed when
        // it is made.
        let role = if self.panel_private() {
            Role::Private
        } else {
            Role::Panel
        };
        match self.panel_surface {
            Some((id, k, _)) if Some(k) == kind && self.roles.get(&id) == Some(&(output, role)) => {
                self.panel_card = Some(card);
                // Told only when its place, size or input region really changes (this runs
                // after every update). Its place goes with the frame drawn for it.
                let mut tasks = Vec::new();
                if self.panel_region != region {
                    self.panel_region = region;
                    tasks.push(region_task(id, region));
                }
                if self.panel_geom != Some((size, margin)) {
                    self.panel_geom = Some((size, margin));
                    self.panel_host
                        .place(id, kestrel_scene::Place { size, margin });
                }
                Task::batch(tasks)
            }
            _ => {
                // The surface handed over keeps its own card as it was: given the new panel's
                // card (set before the handover read it), the old card moved to the new
                // panel's place on its own strip for the handover's frames.
                let gone = self.hand_over_panel_surface();
                self.panel_card = Some(card);
                self.panel_geom = Some((size, margin));
                self.panel_region = region;
                // The keyboard it needs from the start (set after creation it raced the
                // surface being made, and typing went nowhere).
                let k = self.panel_keyboard_mode();
                // A surface kept on this output (`park_panel_surface`) is given the panel: its
                // input region and keyboard (the keyboard before the card shows, so a panel for
                // typing has it on its first frame), and its place, which goes with the frame
                // that shows the panel (`render::Panels::place`). The panel shows on it once
                // the input and keyboard have gone to the compositor (`Message::PanelReady`,
                // queued behind them: opened in an update, that is still this turn's sync). A
                // private panel's surface is never kept (`park`).
                if role == Role::Panel
                    && let Some(i) = self
                        .parked
                        .iter()
                        .position(|p| p.output == output && p.layer == PANEL_LAYER)
                {
                    let p = self.parked.remove(i);
                    if kestrel_scene::tracing() {
                        log::info!("{:.1} panel surface reused", kestrel_scene::trace_ms());
                    }
                    if let Some(kd) = kind {
                        self.panel_surface = Some((p.id, kd, k));
                    }
                    self.panel_waiting = Some((p.id, p.card));
                    self.panel_host
                        .place(p.id, kestrel_scene::Place { size, margin });
                    return Task::batch([
                        gone,
                        set_keyboard_interactivity(p.id, keyboard(k)),
                        region_task(p.id, region),
                        Task::done(Message::PanelReady(p.id)),
                    ]);
                }
                if kestrel_scene::tracing() {
                    log::info!("{:.1} panel surface asked for", kestrel_scene::trace_ms());
                }
                let (id, task) = new_layer_surface(LayerShellSettings {
                    anchor: Anchor::TOP | Anchor::LEFT,
                    layer: PANEL_LAYER,
                    keyboard_interactivity: keyboard(k),
                    exclusive_zone: -1,
                    size: Some(size),
                    margin,
                    namespace: if role == Role::Private {
                        crate::services::hyprland::PRIVATE_LAYER
                    } else {
                        PANEL_NAMESPACE
                    }
                    .into(),
                    output: Some(output),
                });
                self.roles.insert(id, (output, role));
                if let Some(kd) = kind {
                    self.panel_surface = Some((id, kd, k | FRESH));
                }
                Task::batch([gone, task, region_task(id, region)])
            }
        }
    }

    /// Panel `kind`'s width on screen now (`registry::Spec::width_now`).
    pub(crate) fn panel_width(&self, kind: PanelKind) -> f32 {
        let (st, cx) = crate::app::cx::of(self);
        kind.spec().width_now(st, &cx)
    }

    /// Whether the open panel shows what must never reach a screen share or a screenshot now
    /// (its registry entry's `Private`): its surface is then on the private namespace
    /// (`services::hyprland::PRIVATE_LAYER`).
    pub(crate) fn panel_private(&self) -> bool {
        self.panel.as_ref().filter(|p| p.open).is_some_and(|p| {
            let (st, cx) = crate::app::cx::of(self);
            p.kind.spec().private(st, &cx)
        })
    }

    /// The keyboard the open panel needs: 2 exclusive (it waits for typing now, or was opened
    /// from a key: Esc and the arrows are expected there), 1 on demand (opened with the mouse:
    /// your app keeps its focus until you click into it), 0 with none open.
    pub(crate) fn panel_keyboard_mode(&self) -> u8 {
        let Some(kind) = self.panel.as_ref().filter(|p| p.open).map(|p| p.kind) else {
            return 0;
        };
        let (st, cx) = crate::app::cx::of(self);
        if kind.spec().typing(st, &cx) || self.panel_keys {
            2
        } else {
            1
        }
    }

    /// Where what hangs from the island stands on the focused screen (`shell::hang::from_island`),
    /// `w` × `h`: its output, its screen and its place.
    fn island_hang(&self, w: f32, h: f32) -> Option<(OutputId, Size, shell::hang::Hang)> {
        let o = self.focused_output().and_then(|id| self.output(id))?;
        let floating = self.config.bar.style.floating();
        let hang = shell::hang::from_island(floating, self.frame(), o.size, w, h);
        Some((o.id, o.size, hang))
    }

    /// Where the banner stands now (its measured height `banner_h`), while one shows and does
    /// not wait for the open surface over its lane (`banner_waits`). The notification is in the
    /// Desk's list meanwhile.
    pub(crate) fn banner_hang(&self) -> Option<shell::hang::Hang> {
        (!self.toasts.is_empty() && self.banner_h > 0.0)
            .then(|| self.island_hang(TOAST_WIDTH, self.banner_h))
            .flatten()
            .filter(|(o, _, h)| !self.gives_way(registry::Layer::Banner, *o, h.outer()))
            .map(|(_, _, h)| h)
    }

    /// Whether the banners wait for the open surface over their lane (`registry::Yields::Lane`):
    /// not drawn, their time still (`expire`), and their whole time again once it is clear
    /// (`app::update`).
    pub(crate) fn banner_waits(&self) -> bool {
        !self.toasts.is_empty()
            && self
                .island_hang(TOAST_WIDTH, self.banner_h.max(1.0))
                .is_some_and(|(o, _, h)| self.gives_way(registry::Layer::Banner, o, h.outer()))
    }

    /// Whether `layer`, standing at `at` on output `o`, gives way to the open surface now (its
    /// rank's `Yields`): the one layering rule.
    fn gives_way(&self, layer: registry::Layer, o: OutputId, at: kestrel_scene::Rect) -> bool {
        match rank(layer).yields {
            Yields::Nothing => false,
            Yields::Surface => self.panel.as_ref().is_some_and(|p| p.open),
            Yields::Lane => self.panel_place().is_some_and(|(on, p)| {
                let b = p.outer();
                on == o
                    && at.x < b.x + b.w
                    && b.x < at.x + at.w
                    && at.y < b.y + b.h
                    && b.y < at.y + at.h
            }),
        }
    }

    /// Where the island's card stands now (its measured height `osd_h`), while it shows.
    pub(crate) fn island_card_hang(&self) -> Option<shell::hang::Hang> {
        let shown = self.osd_expanded && self.expandable();
        (shown && self.osd_h > 0.0)
            .then(|| self.island_hang(self.card_width(), self.osd_h))
            .flatten()
            .filter(|(o, _, h)| !self.gives_way(registry::Layer::IslandCard, *o, h.outer()))
            .map(|(_, _, h)| h)
    }

    /// `body` as it hangs from the island at `hang` (`shell::hang::view`; as it is with none).
    pub(crate) fn hung_from_island(
        &self,
        hang: Option<shell::hang::Hang>,
        body: crate::ui::core::View,
    ) -> crate::ui::core::View {
        match hang {
            Some(h) => shell::hang::view(self.scheme, self.card_look(), &h, body),
            None => body,
        }
    }

    /// The banner's own surface follows the state after every update: there while a banner
    /// shows on the focused screen, hung from the island (`banner_hang`); with none left it
    /// goes. As wide as the screen (taking the pointer only on its sheet): swiped, the card
    /// follows the pointer past the screen's edge, nothing cuts it on the way.
    pub(crate) fn sync_banner_surface(&mut self) -> Task<Message> {
        // Joined (the full style), it hangs on the bar's own surface (`chrome_sheets`).
        let joined = !self.config.bar.style.floating();
        let spec = self
            .banner_hang()
            .filter(|_| !joined)
            .and_then(|h| self.island_hang(h.w, h.h).map(|(o, size, _)| (o, size, h)))
            .map(|(output, screen, hang)| CardSpec::hung(output, screen, &hang, self.card_look()));
        let mut slot = self.banner.take();
        let task = sync_card(&mut slot, spec, self);
        self.banner = slot;
        task
    }

    /// The island's flash grown into its card (`osd_expanded`: a click on it),
    /// hung from the island (`island_card_hang`): under it, at the bubbles' gap or on the
    /// band. With the card closed it goes.
    pub(crate) fn sync_island_card(&mut self) -> Task<Message> {
        // Joined (the full style), it hangs on the bar's own surface (`chrome_sheets`).
        let joined = !self.config.bar.style.floating();
        let spec = self
            .island_card_hang()
            .filter(|_| !joined)
            .and_then(|h| self.island_hang(h.w, h.h).map(|(o, size, _)| (o, size, h)))
            .map(|(output, screen, hang)| CardSpec::hung(output, screen, &hang, self.card_look()));
        let mut slot = self.expanded_card.take();
        let task = sync_card(&mut slot, spec, self);
        self.expanded_card = slot;
        task
    }

    /// The island's pop-up over a fullscreen window (`modules::island::over_fullscreen`), drawn
    /// on the bar's own surface at the island's place (`shell::core_bar::view`): the box of its
    /// pill on output `out`, the one place the surface takes the pointer there. It never takes
    /// the keyboard. Its own strip surface went (docs/design/CHROME-2026-12-16.md): the bar's
    /// surface is on the overlay layer already.
    pub(crate) fn chrome_pop_up(&self, out: OutputId) -> Option<(i32, i32, i32, i32)> {
        // A pop-up, or a timer or an alarm ringing (seen as well as heard over a fullscreen
        // video: POPUPS-2026-12-16 3.3.5).
        let ringing = self.island_under_fullscreen()
            && matches!(
                self.attention(),
                Some(crate::modules::island::moment::Attention::Rang(..))
            );
        if self.pop_up_over_fullscreen().is_none() && !ringing {
            return None;
        }
        let o = self
            .output(out)
            .filter(|o| self.focused_output() == Some(o.id))?;
        let strip = kestrel_scene::Rect::new(0.0, 0.0, o.size.width, tok::BAR);
        if self.gives_way(registry::Layer::PopUp, o.id, strip) {
            return None;
        }
        let w = o.size.width;
        let pill_w = (o.island_w + 2.0 * tok::L).min(w);
        let pill_h = crate::modules::kit::PILL_H;
        Some((
            ((w - pill_w) / 2.0).round() as i32,
            ((tok::BAR - pill_h) / 2.0).round() as i32,
            pill_w.ceil() as i32,
            pill_h.ceil() as i32,
        ))
    }

    /// The pop-up over a fullscreen window gone under a resting pointer: its hold on the island
    /// goes with it (a pill that goes is never told the pointer left, and the hold stood over
    /// every pop-up after it).
    pub(crate) fn sync_pop_up_over(&mut self) {
        let shown = self
            .outputs
            .iter()
            .any(|o| self.chrome_pop_up(o.id).is_some());
        if self.pop_up_over && !shown {
            self.island_hover = false;
        }
        self.pop_up_over = shown;
    }

    /// The shortcuts on screen (`shell::keys`): a clear strip at the bottom of the focused
    /// screen while they are on, holding the pill; it takes no input. Clear (no card of its
    /// own): the pill is the strip's content and comes and goes by itself.
    pub(crate) fn sync_keys_surface(&mut self) -> Task<Message> {
        let spec = self
            .focused_output()
            .filter(|_| self.keys_on || self.keys_shown.is_some())
            .and_then(|id| self.output(id))
            .and_then(|o| {
                let x0 = ((o.size.width - KEYS_WIDTH) / 2.0).round();
                let strip = kestrel_scene::Rect::new(
                    0.0,
                    (o.size.height
                        - crate::shell::keys::BOTTOM
                        - crate::shell::keys::STRIP_H / 2.0)
                        .round(),
                    KEYS_WIDTH,
                    crate::shell::keys::STRIP_H,
                );
                let on_screen = kestrel_scene::Rect::new(x0, strip.y, strip.w, strip.h);
                (!self.gives_way(registry::Layer::Keys, o.id, on_screen)).then_some((o, x0, strip))
            })
            .map(|(o, x0, strip)| {
                // Clear: the pill is the strip's content.
                CardSpec {
                    output: o.id,
                    x0,
                    width: KEYS_WIDTH,
                    screen: o.size,
                    card: crate::render::Card {
                        rect: strip,
                        radius: tok::NONE,
                        fill: [0.0; 4],
                        blur: false,
                        closing: false,
                        lift: None,
                    },
                    region: None,
                }
            });
        let mut slot = self.keys_card.take();
        let task = sync_card(&mut slot, spec, self);
        self.keys_card = slot;
        task
    }

    /// A card's fill and whether the compositor blurs behind it: the shell's material
    /// (`theme::material::shell`), for the bar, the frame and every panel.
    pub(crate) fn card_look(&self) -> ([f32; 4], bool) {
        let g = crate::theme::material::shell(self.scheme);
        ([g.fill.r, g.fill.g, g.fill.b, g.fill.a], g.blur)
    }

    /// The panel's own surface goes, at once: a panel leaves where it rests, at once (design
    /// call 2026-11-22, `render::Panels::sync`), so nothing is left to show. It stayed 260 ms
    /// for a shrink that no longer plays, and what waits for it to be gone (a window chosen in
    /// the overview, a capture) waited that long: the overview's click felt slow (a report
    /// 2026-11-24). Its renderer lets it go on the next sync; the surface is destroyed then.
    pub(crate) fn drop_panel_surface(&mut self) -> Task<Message> {
        self.panel_geom = None;
        self.panel_region = None;
        self.panel_card = None;
        self.panel_waiting = None;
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
        // A kept surface not shown yet (`panel_waiting`) has nothing on screen to hand over:
        // kept again (shown in place as it was, it would be an empty card).
        if self.panel_waiting.is_some() {
            return self.park_panel_surface();
        }
        let Some(c) = self.panel_card else {
            return self.drop_panel_surface();
        };
        self.panel_geom = None;
        self.panel_region = None;
        self.panel_card = None;
        let Some((id, _, _)) = self.panel_surface.take() else {
            return Task::none();
        };
        // In place as it was (not closing): the render thread keeps its last picture, until
        // the new panel's view has started (`App::handing`, after the panels' sync), or at
        // the latest after PANEL_HANDOVER; then it is kept for the next panel (`handed_over`).
        self.closing_panels.push((id, c));
        self.handing.push((id, Instant::now()));
        Task::batch([
            set_input_region(id, Some(vec![])),
            set_keyboard_interactivity(id, KeyboardInteractivity::None),
            Task::perform(
                async { tokio::time::sleep(tok::PANEL_HANDOVER).await },
                move |()| Message::PanelGone(id),
            ),
        ])
    }

    /// The open panel's surface is kept for the next panel on its output, as macOS keeps its
    /// menus' and Control Centre's windows between uses: the next opening, of any panel,
    /// skips making a layer surface, waiting for its first configure and starting a GPU surface
    /// for it. Kept, it takes nothing: an empty input region (never `None`, which is the whole
    /// surface), no keyboard, its card hidden at once as a closing panel's is (no blur region
    /// left) and its view let go (`render::Panels`); its render thread waits with no wakeups.
    /// It goes with its output, under memory pressure, or when something waits for Hyprland to
    /// show no panel (`after_close`). Not after a while unused: freed after 10 minutes, every
    /// panel opened after a pause started on a new surface, whose first frame (its textures
    /// made, ~21 ms) and the two after it came 22-25 ms apart, the opening's fastest part
    /// stuttering (traced 2026-12-04: on a kept surface every frame is 16.6 ms apart); it
    /// costs a few MB, and speed comes first (a call).
    pub(crate) fn park_panel_surface(&mut self) -> Task<Message> {
        let Some(c) = self.panel_card else {
            return self.drop_panel_surface();
        };
        self.panel_geom = None;
        self.panel_region = None;
        self.panel_card = None;
        self.panel_waiting = None;
        let Some((id, _, _)) = self.panel_surface.take() else {
            return Task::none();
        };
        // Closed: gone at once, as macOS's menus go.
        self.park(id, c)
    }

    /// A panel surface another panel took the place of, no longer needed on screen (the new
    /// one shows, or `PANEL_HANDOVER` passed): kept for the next panel.
    pub(crate) fn handed_over(&mut self, id: SurfaceId) -> Task<Message> {
        self.handing.retain(|(s, _)| *s != id);
        let card = self
            .closing_panels
            .iter()
            .position(|(s, _)| *s == id)
            .map(|i| self.closing_panels.remove(i).1);
        match card {
            Some(c) => self.park(id, c),
            None => {
                self.roles.remove(&id);
                destroy_layer_surface(id)
            }
        }
    }

    /// Panel surface `id`, its card last at `c`, kept for the next panel on its output (the
    /// one kept there before goes); destroyed if its output is gone, or if it is private: a
    /// mapped surface on the private namespace is a black box in every screen share and
    /// screenshot (Hyprland boxes the whole surface, shown or not), so one kept would black
    /// out a strip of the screen in each until the shell restarted.
    fn park(&mut self, id: SurfaceId, c: crate::render::Card) -> Task<Message> {
        let Some(output) = self
            .roles
            .get(&id)
            .filter(|r| r.1 != Role::Private)
            .map(|r| r.0)
            .filter(|o| self.output(*o).is_some())
        else {
            self.roles.remove(&id);
            return destroy_layer_surface(id);
        };
        let older = self.unpark(|p| p.output == output);
        let card = crate::render::Card { closing: true, ..c };
        // Hidden now: kept after a handover (in the sync, after the panels'), left to the next
        // sync it showed beside the panel that took its place.
        self.panel_host.hide(id, card);
        self.parked.push(Parked {
            id,
            output,
            layer: PANEL_LAYER,
            card,
        });
        Task::batch([
            older,
            set_input_region(id, Some(vec![])),
            set_keyboard_interactivity(id, KeyboardInteractivity::None),
        ])
    }

    /// The kept panel surfaces `which` picks go.
    pub(crate) fn unpark(&mut self, which: impl Fn(&Parked) -> bool) -> Task<Message> {
        let (gone, kept): (Vec<Parked>, Vec<Parked>) = std::mem::take(&mut self.parked)
            .into_iter()
            .partition(|p| which(p));
        self.parked = kept;
        Task::batch(gone.into_iter().map(|p| {
            self.roles.remove(&p.id);
            destroy_layer_surface(p.id)
        }))
    }

    pub fn output(&self, id: OutputId) -> Option<&Output> {
        self.outputs.iter().find(|o| o.id == id)
    }
}

/// Every panel's layer: above fullscreen apps (the overview over a fullscreen window must
/// show). A kept surface is given only to a panel on its own layer.
const PANEL_LAYER: Layer = Layer::Overlay;

/// The layer namespace of panels and what hangs from the bar (the user's Hyprland config keeps the
/// compositor's animations off it); a private panel's is `services::hyprland::PRIVATE_LAYER`.
pub(crate) const PANEL_NAMESPACE: &str = "kestrel-panel";

/// A closed panel's surface kept for the next panel on its output.
pub(crate) struct Parked {
    pub id: SurfaceId,
    pub output: OutputId,
    /// The layer it was made on.
    layer: Layer,
    /// Its card, closed: hidden, its view let go.
    pub card: crate::render::Card,
}

/// A layer surface's keyboard for a panel's keyboard mode (`App::panel_keyboard_mode`).
pub(crate) fn keyboard(mode: u8) -> KeyboardInteractivity {
    match mode {
        2 => KeyboardInteractivity::Exclusive,
        1 => KeyboardInteractivity::OnDemand,
        _ => KeyboardInteractivity::None,
    }
}

/// Where panel surface for a panel at `place` on a screen `screen` big stands: its top left
/// corner on the screen and its size. Its card's box, and with `lifted` its shadow's reach
/// (`theme::material::lift_reach`; a joined sheet's starts at the band, nothing of it showing
/// above), kept on the screen; never more. Hyprland blacks out a private surface's whole box
/// in a screen share and a screenshot, so a strip the screen's height under Command blacked out
/// the bar's clock above it as well.
fn panel_box(
    place: &shell::hang::Hang,
    screen: kestrel_runtime::Size,
    lifted: bool,
) -> (f32, f32, (u32, u32)) {
    let outer = place.outer();
    let (up, side, down) = if lifted {
        crate::theme::material::lift_reach()
    } else {
        (0.0, 0.0, 0.0)
    };
    let up = if place.join.is_some() { 0.0 } else { up };
    let x0 = (outer.x - side).floor().max(0.0);
    let y0 = (outer.y - up).floor().max(0.0);
    let x1 = (outer.x + outer.w + side).ceil().min(screen.width.ceil());
    let y1 = (outer.y + outer.h + down).ceil().min(screen.height.ceil());
    (
        x0,
        y0,
        ((x1 - x0).max(1.0) as u32, (y1 - y0).max(1.0) as u32),
    )
}

/// A centred sheet's share of the free height above it (the rest below): a little above the
/// middle, where the eye rests, as Spotlight and Raycast stand (the approved mockup's 196 of
/// 1080 px).
const SHEET_ABOVE: f32 = 0.4;

/// A card surface on the core that is not a panel (the banner, the island's card, the pop-up
/// over a fullscreen window, the shortcuts): its surface, output, input region and where its
/// card is.
pub(crate) struct CardSurface {
    pub id: SurfaceId,
    output: OutputId,
    pub(crate) region: Option<crate::app::Region>,
    pub card: crate::render::Card,
}

/// Where a card surface should be: its output and screen, its strip (its left edge on the
/// screen and its width), its card (strip coordinates) and where it takes clicks (none: never).
struct CardSpec {
    output: OutputId,
    x0: f32,
    width: f32,
    screen: kestrel_runtime::Size,
    card: crate::render::Card,
    region: Option<crate::app::Region>,
}

impl CardSpec {
    /// What hangs from the island (`shell::hang`), on a strip as wide as the screen (a banner
    /// swiped away follows the pointer past the screen's edge, nothing cuts it on the way),
    /// taking clicks on its sheet alone.
    fn hung(
        output: OutputId,
        screen: kestrel_runtime::Size,
        hang: &shell::hang::Hang,
        look: ([f32; 4], bool),
    ) -> CardSpec {
        CardSpec {
            output,
            x0: 0.0,
            width: screen.width,
            screen,
            card: shell::hang::card(hang, 0.0, 0.0, look),
            region: Some(shell::hang::input(hang, 0.0, 0.0)),
        }
    }
}

/// Card surface `c` goes: its card hidden at once, its surface destroyed on the next update
/// (`Message::PanelGone`).
fn card_gone(c: CardSurface, app: &mut App) -> Task<Message> {
    let id = c.id;
    app.closing_panels.push((
        id,
        crate::render::Card {
            closing: true,
            ..c.card
        },
    ));
    Task::batch([
        set_input_region(id, Some(vec![])),
        Task::done(Message::PanelGone(id)),
    ])
}

/// A card surface follows `spec` (none: it goes at once).
fn sync_card(
    slot: &mut Option<CardSurface>,
    spec: Option<CardSpec>,
    app: &mut App,
) -> Task<Message> {
    let Some(spec) = spec else {
        return match slot.take() {
            Some(c) => card_gone(c, app),
            None => Task::none(),
        };
    };
    let card = spec.card;
    let region = spec.region;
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
            c.card = card;
            if c.region == region {
                return Task::none();
            }
            c.region = region;
            region_task(c.id, region)
        }
        _ => {
            let gone = sync_card(slot, None, app);
            let x0 = spec.x0.round();
            let (id, task) = new_layer_surface(LayerShellSettings {
                anchor: Anchor::TOP | Anchor::LEFT,
                layer: Layer::Overlay,
                keyboard_interactivity: KeyboardInteractivity::None,
                exclusive_zone: -1,
                size: Some((spec.width as u32, spec.screen.height.ceil() as u32)),
                margin: (0, 0, 0, x0 as i32),
                // A panel's namespace: the compositor does not animate it.
                namespace: PANEL_NAMESPACE.into(),
                output: Some(spec.output),
            });
            app.roles.insert(id, (spec.output, Role::Panel));
            *slot = Some(CardSurface {
                id,
                output: spec.output,
                region,
                card,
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

/// What hangs from the island on the bar's own surface (`App::chrome_sheets`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChromeSheet {
    Banner,
    IslandCard,
}
