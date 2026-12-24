//! Screen checks (`make check`): every panel is built, laid out and drawn with the real
//! renderer (kestrel's own core: the scene's compositor), without a screen, in its plain state and in a busy one. A panel fails when its
//! view, layout or drawing panics, when it is empty, or when it takes all the height it is
//! offered (a Fill inside a panel sized to its content: the notification list that never
//! opened, 2026-11-16). No pictures are compared, so changing the look never breaks them.
//!
//! Pictures on demand (`KESTREL_SHOTS=dir cargo test --release shots -- --ignored`): every
//! panel, plain and busy, rasterised headlessly with the shell's own fonts to `dir/<panel>.png`,
//! with `<panel>.txt` listing where every element sits (its depth, position and size). A design
//! is checked exactly from these before anyone is shown it (rune's agent loop: render to PNG,
//! read the element tree).

#[cfg(test)]
mod tests {
    use crate::app::App;
    use crate::panels::{self, PanelKind};
    use kestrel_runtime::Size;
    use kestrel_ui::el;

    /// Every panel as a picture and an element list (see the module docs).
    #[test]
    #[ignore = "makes pictures on demand: KESTREL_SHOTS=dir cargo test --release shots -- --ignored"]
    fn shots() {
        let dir = std::path::PathBuf::from(
            std::env::var("KESTREL_SHOTS").unwrap_or_else(|_| "/tmp/kestrel-shots".into()),
        );
        let _ = std::fs::create_dir_all(&dir);
        let (mut app, _) = crate::app::boot();
        // The system's fonts (Twemoji, other scripts) are indexed on a thread of their own:
        // drawn before they are in, the emoji came out as empty boxes in some runs.
        crate::render::fonts();
        kestrel_scene::text::wait_for_system_fonts();
        let write = |app: &App, state: &str| {
            for kind in ALL {
                let width = app.panel_width(kind);
                let name = format!("{kind:?}-{state}").to_lowercase();
                let Some((w, h, png, list)) = core_shot(app, kind, width) else {
                    continue;
                };
                let _ = (w, h);
                let _ = std::fs::write(dir.join(format!("{name}.png")), png);
                let _ = std::fs::write(dir.join(format!("{name}.txt")), list);
            }
        };
        write(&app, "plain");
        desk_pages(&mut app, &dir, "plain");
        colour_shots(&mut app, &dir);
        markup_shots(&mut app, &dir);
        qr_shots(&mut app, &dir);
        busy(&mut app);
        write(&app, "busy");
        desk_pages(&mut app, &dir, "busy");
        // Settings' window at the pages whose rows depend on the machine (a laptop on battery
        // with power profiles), at its usual size.
        app.power = crate::services::power::State {
            has_battery: true,
            on_battery: true,
            percent: 64.0,
            profile: Some(crate::services::power::Profile::Balanced),
            warning: 1,
            ..Default::default()
        };
        app.brightness = Some(0.6);
        // Every power-by-source row shown (brightness per source, power saver at 20 %).
        app.config.power.plugged_in_brightness = Some(90);
        app.config.power.on_battery_brightness = Some(45);
        app.config.power.saver_at = 20;
        let _ = app.open_settings();
        // Plugins with a setting of every kind, and one that can't run (Settings › Plugins).
        crate::panels::settings::shot_plugins(&mut app.panels.settings);
        for page in crate::panels::settings::every_page() {
            app.panels.settings.seed(page);
            let view = {
                let (p, cx) = crate::app::cx::of(&app);
                crate::panels::settings::core_window(&p.settings, &cx, 1100.0, 900.0)
            };
            if let Some((_, _, png, list)) = draw(&app, &view, 1100.0, Some(900.0)) {
                let name = format!("settings-{}", page.slug());
                let _ = std::fs::write(dir.join(format!("{name}.png")), png);
                let _ = std::fs::write(dir.join(format!("{name}.txt")), list);
            }
        }
        // The launcher's and the overview's rows one by one.
        moments(&mut app, &dir);
        notification_search(&mut app, &dir);
        banner(&app, &dir);
        quick_look_shots(&mut app, &dir);
        bar_and_lock(&mut app, &dir);
        clocks(&mut app, &dir);
        live_wallpapers(&mut app, &dir);
    }

    /// The Desk's own pages (the panels it took in) and its tiles' and levels' pages, each drawn
    /// in the Desk's place (the tiles' pages were a fixture gap: AUDIT-SURFACES §3 #15).
    const DESK_PAGES: [crate::panels::desk::DeskPage; 17] = [
        crate::panels::desk::DeskPage::Wifi,
        crate::panels::desk::DeskPage::Bluetooth,
        crate::panels::desk::DeskPage::Sound,
        crate::panels::desk::DeskPage::NightLight,
        crate::panels::desk::DeskPage::DoNotDisturb,
        crate::panels::desk::DeskPage::Caffeine,
        crate::panels::desk::DeskPage::Notifications,
        crate::panels::desk::DeskPage::Battery,
        crate::panels::desk::DeskPage::Now,
        crate::panels::desk::DeskPage::Calendar,
        crate::panels::desk::DeskPage::Weather,
        crate::panels::desk::DeskPage::Agents,
        crate::panels::desk::DeskPage::AirPods,
        crate::panels::desk::DeskPage::Privacy,
        crate::panels::desk::DeskPage::Warp,
        crate::panels::desk::DeskPage::Tailscale,
        crate::panels::desk::DeskPage::EasyEffects,
    ];

    fn desk_pages(app: &mut App, dir: &std::path::Path, state: &str) {
        for page in DESK_PAGES {
            app.panels.desk.seed(page);
            let kind = PanelKind::Desk;
            if let Some((_, _, png, list)) = core_shot(app, kind, app.panel_width(kind)) {
                let name = format!("desk-{page:?}-{state}").to_lowercase();
                let _ = std::fs::write(dir.join(format!("{name}.png")), png);
                let _ = std::fs::write(dir.join(format!("{name}.txt")), list);
            }
        }
        app.panels.desk.seed(crate::panels::desk::DeskPage::Main);
    }

    /// The wallpaper picker's live wallpapers: none found (the empty state says where they come
    /// from), and a library with playable and unplayable ones, one of each kind marked.
    fn live_wallpapers(app: &mut App, dir: &std::path::Path) {
        use crate::panels::wallpaper::{LiveTile, show_live_for_shots};
        use crate::services::wallpapers::{Item, Play, Source};
        let save = |app: &App, name: &str| {
            let kind = PanelKind::Wallpaper;
            if let Some((.., png, list)) = core_shot(app, kind, app.panel_width(kind)) {
                let _ = std::fs::write(dir.join(format!("{name}.png")), png);
                let _ = std::fs::write(dir.join(format!("{name}.txt")), list);
            }
        };
        show_live_for_shots(&mut app.panels.wallpaper, Some(Vec::new()), None);
        save(app, "wallpaper-live-empty");
        let picture = |r: u8, g: u8, b: u8| {
            let (w, h) = (376u32, 212u32);
            let px: Vec<u8> = (0..w * h)
                .flat_map(|i| {
                    let x = (i % w) as f32 / w as f32;
                    [(f32::from(r) * x) as u8, g, b, 255]
                })
                .collect();
            crate::ui::picture_rgba(w, h, px)
        };
        let item = |title: &str, source, play, file: Option<&str>| Item {
            source,
            title: title.into(),
            file: file.map(std::path::PathBuf::from),
            preview: None,
            play,
        };
        let tiles = vec![
            LiveTile {
                item: item(
                    "Rain on glass",
                    Source::WallpaperEngine,
                    Play::Video,
                    Some("/x/rain.mp4"),
                ),
                thumb: picture(40, 90, 160),
            },
            LiveTile {
                item: item(
                    "Neon city",
                    Source::WallpaperEngine,
                    Play::No("a Wallpaper Engine scene (drawn by Wallpaper Engine itself)".into()),
                    Some("/x/scene.json"),
                ),
                thumb: picture(200, 40, 120),
            },
            LiveTile {
                item: item("Waves", Source::Lively, Play::Video, Some("/x/waves.webm")),
                thumb: picture(20, 160, 140),
            },
            LiveTile {
                item: item("Clock", Source::Lively, Play::No("a web page".into()), None),
                thumb: None,
            },
            LiveTile {
                item: item(
                    "plasma",
                    Source::Folder,
                    Play::Shader,
                    Some("/x/plasma.frag"),
                ),
                thumb: None,
            },
            LiveTile {
                item: item("beach", Source::Folder, Play::Video, Some("/x/beach.mp4")),
                thumb: None,
            },
        ];
        show_live_for_shots(&mut app.panels.wallpaper, Some(tiles), Some(1));
        save(app, "wallpaper-live");
        show_live_for_shots(&mut app.panels.wallpaper, None, None);
        save(app, "wallpaper-live-reading");
        // The folder view of a folder of clips: pictures, clips, a GIF and a shader, the
        // current one checked, one clip this GPU cannot decode marked (its reason under the
        // grid); then an empty folder.
        use crate::panels::wallpaper::show_folder_for_shots;
        let folder = |title: &str, play, file: &str, thumb| LiveTile {
            item: item(title, Source::Folder, play, Some(file)),
            thumb,
        };
        let was = app.config.wallpaper.replace("/x/sea.mp4".into());
        let current = "/x/sea.mp4".to_string();
        let tiles = vec![
            folder(
                "dunes",
                Play::Picture,
                "/x/dunes.jpg",
                picture(220, 150, 90),
            ),
            folder("sea", Play::Video, &current, picture(30, 110, 190)),
            folder(
                "ultrawide",
                Play::No("5120 × 1440 is wider than this GPU decodes H.264 (4096)".into()),
                "/x/ultrawide.mp4",
                None,
            ),
            folder("cat", Play::Gif, "/x/cat.gif", picture(170, 120, 60)),
            folder("plasma", Play::Shader, "/x/plasma.frag", None),
            folder(
                "aurora",
                Play::Video,
                "/x/aurora.mov",
                picture(40, 200, 150),
            ),
        ];
        show_folder_for_shots(&mut app.panels.wallpaper, Some(tiles), Some(2));
        save(app, "wallpaper-folder");
        show_folder_for_shots(&mut app.panels.wallpaper, Some(Vec::new()), None);
        save(app, "wallpaper-folder-empty");
        app.config.wallpaper = was;
    }

    /// The bar on a busy shell (each style), and the lock screen on a made-up machine.
    fn bar_and_lock(app: &mut App, dir: &std::path::Path) {
        let save = |name: &str, shot: Option<(u32, u32, Vec<u8>, String)>| {
            if let Some((.., png, list)) = shot {
                let _ = std::fs::write(dir.join(format!("{name}.png")), png);
                let _ = std::fs::write(dir.join(format!("{name}.txt")), list);
            }
        };
        let o = crate::app::tests::output(1, "DP-1");
        let style = app.config.bar.style;
        for (st, name) in [
            (crate::config::BarStyle::Full, "bar-full"),
            (crate::config::BarStyle::Bubbles, "bar-bubbles"),
        ] {
            app.config.bar.style = st;
            let h = crate::theme::tok::BAR + crate::theme::tok::XL;
            let view = app.bar_view(&o, 1920.0, h, &mut Default::default());
            save(name, draw(app, &view, 1920.0, Some(h)));
        }
        app.config.bar.style = style;
        every_module(app, dir, &o);
        attention(app, dir, &o);
        // The coding agents' bubble in each of its states, three times its size, and the bar
        // holding it.
        agent_bubbles(app, dir);
        {
            let saved = (app.coding.sessions.clone(), app.config.bar.clone());
            app.coding.sessions = crate::panels::desk::column::for_shots();
            app.config.bar.style = crate::config::BarStyle::Bubbles;
            app.config.bar.left.push("agents".into());
            let h = crate::theme::tok::BAR + crate::theme::tok::XL;
            let view = app.bar_view(&o, 1920.0, h, &mut Default::default());
            save("bar-agents", draw(app, &view, 1920.0, Some(h)));
            (app.coding.sessions, app.config.bar) = saved;
        }
        // The system monitor: a build ramping every core up over its half-minute, memory
        // steady (`modules::system`'s columns).
        {
            let saved = (app.system.clone(), app.config.bar.clone());
            let mut history = crate::services::system::History::default();
            for i in 0..12u8 {
                history.cpu.push_back(10 + i * 8);
                history.mem.push_back(58 + i % 3);
            }
            app.system = crate::services::system::State {
                cpu: 98,
                mem: 60,
                temp: Some(92),
                history,
                ..Default::default()
            };
            app.config.bar.style = crate::config::BarStyle::Bubbles;
            app.config.bar.left.push("system".into());
            let h = crate::theme::tok::BAR + crate::theme::tok::XL;
            let view = app.bar_view(&o, 1920.0, h, &mut Default::default());
            save("bar-system", draw(app, &view, 1920.0, Some(h)));
            (app.system, app.config.bar) = saved;
        }
        save(
            "lock",
            draw(
                app,
                &crate::lock::shot_view(1920.0, 1080.0),
                1920.0,
                Some(1080.0),
            ),
        );
        // The prompt process's agent approval card: a long command, two more waiting.
        let approvals = crate::panels::approve::for_shots();
        save(
            "agent-approve",
            draw(
                app,
                &crate::panels::approve::core_view(&approvals, app.scheme),
                crate::panels::approve::WIDTH,
                None,
            ),
        );
        // The shell's own question (an agent's consequential tool), with the session's grant.
        let asked = crate::panels::approve::for_shots_session();
        save(
            "agent-approve-session",
            draw(
                app,
                &crate::panels::approve::core_view(&asked, app.scheme),
                crate::panels::approve::WIDTH,
                None,
            ),
        );
    }

    /// Every built-in module on a busy machine, in each style (`bar-every-<style>.png`): with
    /// the island in the centre, and with the clock and the bell in its place
    /// (`bar-every-clock-<style>.png`), since the island holds those two when it is there.
    fn every_module(app: &mut App, dir: &std::path::Path, o: &crate::app::Output) {
        let saved = (
            app.config.bar.clone(),
            app.coding.sessions.clone(),
            app.ports.clone(),
            app.containers_running,
            app.notes.unseen,
            app.updates,
        );
        app.coding.sessions = crate::panels::desk::column::for_shots();
        app.ports = vec![crate::services::ports::Port {
            port: 5173,
            exposed: false,
            pid: Some(4242),
            program: "node".into(),
            connections: 1,
        }];
        app.containers_running = 3;
        app.notes.unseen = 4;
        let v = |ids: &[&str]| {
            ids.iter()
                .map(|s| (*s).to_string())
                .collect::<Vec<String>>()
        };
        for (st, style) in [
            (crate::config::BarStyle::Full, "full"),
            (crate::config::BarStyle::Bubbles, "bubbles"),
        ] {
            for (centre, name) in [
                (v(&["media", "island", "weather"]), "bar-every"),
                (
                    v(&["media", "clock", "weather", "airpods"]),
                    "bar-every-clock",
                ),
            ] {
                app.config.bar.style = st;
                app.config.bar.left = v(&[
                    "command",
                    "workspaces",
                    "app",
                    "agents",
                    "system",
                    "netspeed",
                ]);
                app.config.bar.center = centre;
                app.config.bar.right = v(&[
                    "privacy",
                    "running",
                    "updates",
                    "tray",
                    "network",
                    "bluetooth",
                    "volume",
                    "battery",
                    "notifications",
                    "power",
                ]);
                let h = crate::theme::tok::BAR + crate::theme::tok::XL;
                let view = app.bar_view(o, 1920.0, h, &mut Default::default());
                if let Some((.., png, list)) = draw(app, &view, 1920.0, Some(h)) {
                    let _ = std::fs::write(dir.join(format!("{name}-{style}.png")), png);
                    let _ = std::fs::write(dir.join(format!("{name}-{style}.txt")), list);
                }
            }
        }
        (
            app.config.bar,
            app.coding.sessions,
            app.ports,
            app.containers_running,
            app.notes.unseen,
            app.updates,
        ) = saved;
    }

    /// The island as the bar's one level-3 slot (`App::attention`), in the full style: an
    /// agent waiting (two in all), a timer about to end, the battery nearly empty, a
    /// key-binding mode in force, and the way back after a jump (`island-attention-*.png`).
    fn attention(app: &mut App, dir: &std::path::Path, o: &crate::app::Output) {
        use crate::services::agents::Status;
        let saved = (
            app.config.bar.clone(),
            app.coding.sessions.clone(),
            app.clocks.clone(),
            app.power.clone(),
            app.hypr.clone(),
        );
        let shoot = |app: &App, name: &str| {
            let h = crate::theme::tok::BAR + crate::theme::tok::XL;
            let view = app.bar_view(o, 1920.0, h, &mut Default::default());
            if let Some((.., png, list)) = draw(app, &view, 1920.0, Some(h)) {
                let _ = std::fs::write(dir.join(format!("{name}.png")), png);
                let _ = std::fs::write(dir.join(format!("{name}.txt")), list);
            }
        };
        app.config.bar = crate::config::BarConfig::default();
        app.power.has_battery = true;
        app.power.charging = false;
        app.power.percent = 64.0;
        let mut agents = crate::panels::desk::column::for_shots();
        for a in &mut agents {
            a.parents.clear();
            a.herdr_pane = None;
        }
        let waiting = agents
            .iter()
            .filter(|a| a.status == Status::Waiting)
            .count();
        if waiting < 2
            && let Some(a) = agents.iter_mut().find(|a| a.status != Status::Waiting)
        {
            a.status = Status::Waiting;
        }
        app.coding.sessions = agents;
        shoot(app, "island-attention-agent");
        app.coding.sessions.clear();
        app.clocks.timer = Some(crate::clocks::Timer {
            total: 25 * 60_000,
            end: crate::clocks::now_ms() + 42_000,
            paused: None,
        });
        shoot(app, "island-attention-timer");
        app.clocks.timer = None;
        // Nearly empty as UPower says it (its warning level 4, critical: the one rule,
        // `modules::battery::critical`), on battery.
        (app.power.percent, app.power.warning, app.power.on_battery) = (7.0, 4, true);
        shoot(app, "island-attention-battery");
        (app.power.percent, app.power.warning, app.power.on_battery) = (64.0, 1, false);
        app.hypr.submap = "virtual-machine".into();
        app.hypr.submap_exit = vec!["Super".into(), "Alt".into(), "F1".into()];
        shoot(app, "island-mode");
        app.hypr.submap.clear();
        // The pop-ups (a fixture gap: none was ever shot): a volume key's level, and Caps Lock
        // turned on, as `App::pop_up_of` makes them.
        let saved_osd = app.osd.take();
        let pop = |kind, shows| crate::modules::island::moment::Osd {
            kind,
            shows,
            until: std::time::Instant::now() + std::time::Duration::from_secs(60),
            hold: std::time::Duration::from_secs(60),
            action: None,
        };
        use crate::modules::island::moment::{PopUp, Shows};
        app.osd = Some(pop(PopUp::Levels, Shows::Volume));
        shoot(app, "island-osd-volume");
        app.osd = Some(pop(
            PopUp::Keyboard,
            Shows::Words {
                icon: crate::ui::Icon::Keyboard,
                title: "Caps Lock on".into(),
                sub: None,
                picture: None,
            },
        ));
        shoot(app, "island-osd-caps");
        app.osd = saved_osd;
        (
            app.config.bar,
            app.coding.sessions,
            app.clocks,
            app.power,
            app.hypr,
        ) = saved;
    }

    /// The agents' bubble in each state, side by side on the bar's pills, drawn three times its
    /// size (`agents-bubbles.png`): at work (one session, three), waiting (one, two of three),
    /// failed, all done.
    fn agent_bubbles(app: &mut App, dir: &std::path::Path) {
        use crate::services::agents::Status;
        use crate::theme::{text, tok};
        use kestrel_ui::{col, row};
        let o = crate::app::tests::output(1, "DP-1");
        let saved = app.coding.sessions.clone();
        let base = crate::panels::desk::column::for_shots();
        let with = |st: &[Status]| {
            st.iter()
                .zip(base.iter().cycle())
                .enumerate()
                .map(|(i, (st, a))| crate::services::agents::Session {
                    id: format!("{i}"),
                    status: *st,
                    // Done just now: it shows its tick (after a while it goes).
                    since: std::time::SystemTime::now(),
                    ..a.clone()
                })
                .collect::<Vec<_>>()
        };
        let cases = [
            ("working", with(&[Status::Working])),
            ("3 working", with(&[Status::Working; 3])),
            ("waiting", with(&[Status::Waiting])),
            (
                "2 of 3 waiting",
                with(&[Status::Waiting, Status::Waiting, Status::Working]),
            ),
            ("failed", with(&[Status::Failed])),
            ("done", with(&[Status::Done])),
        ];
        let inset = (tok::BAR - 6.0 - tok::BAR_ITEM) / 2.0;
        // On a lighter ground than the bar's black, so the pills' edges show.
        let mut sheet = row()
            .w_full()
            .h_full()
            .padding(tok::XL, tok::XL)
            .gap(tok::XXXL)
            .start_cross()
            .fill(crate::ui::core::rgba(app.scheme.raised));
        for (name, agents) in cases {
            app.coding.sessions = agents;
            let items = crate::modules::agents::view(
                &crate::app::cx::bar(app),
                &o.screen(),
                app.scheme,
                None,
            );
            let pill = crate::modules::kit::frost(
                app.scheme,
                row()
                    .h(crate::modules::kit::PILL_H)
                    .padding(inset, tok::NONE)
                    .gap(tok::XS)
                    .center_cross()
                    .children(items),
                crate::modules::kit::PILL_H / 2.0,
            );
            sheet = sheet.child(col().gap(tok::M).center_cross().child(pill).child(
                crate::ui::core::label(name, text::CAPTION, app.scheme.ink_dim),
            ));
        }
        app.coding.sessions = saved;
        let (w, h) = (640.0, 80.0);
        if let Some(png) = zoomed(app, &sheet, w, h, 3.0) {
            let _ = std::fs::write(dir.join("agents-bubbles.png"), png);
        }
    }

    /// `view` laid out `width` × `height` and drawn `k` times its size (a close look at
    /// something small).
    fn zoomed(
        app: &App,
        view: &crate::ui::core::View,
        width: f32,
        height: f32,
        k: f32,
    ) -> Option<Vec<u8>> {
        crate::render::fonts();
        let (w, h) = ((width * k).ceil() as u32, (height * k).ceil() as u32);
        let mut comp = kestrel_scene::Compositor::new(w, h)?;
        let mut ui = kestrel_ui::Ui::<crate::ui::core::Outbox>::new();
        let mut tx = kestrel_scene::Transaction::new();
        let base = ui.create(&mut tx, None, kestrel_scene::Content::Rect);
        tx.frame(base, kestrel_scene::Rect::new(0.0, 0.0, w as f32, h as f32));
        let b = app.scheme.base;
        tx.color(base, [b.r, b.g, b.b, 1.0]);
        let content = ui.create(&mut tx, Some(base), kestrel_scene::Content::Group);
        // Scaled about its centre: placed so that its centre is the picture's.
        tx.frame(
            content,
            kestrel_scene::Rect::new(
                width * (k - 1.0) / 2.0,
                height * (k - 1.0) / 2.0,
                width,
                height,
            ),
        );
        tx.set(content, kestrel_scene::Prop::Scale, k);
        ui.mount_under(content);
        comp.apply(tx.into_ops());
        comp.apply(ui.commit(view, width, height).into_ops());
        let t0 = std::time::Instant::now();
        comp.frame(t0);
        comp.frame(t0 + std::time::Duration::from_secs(10));
        comp.pixmap().encode_png().ok()
    }

    /// The launcher's and overview's states worth a picture each, set up one after the other
    /// on a busy shell: open windows, app actions and recent files found by name, the
    /// conversions, a window's actions (one armed), the overview's window menu, each shot to
    /// `dir` as it is set up.
    fn moments(app: &mut App, dir: &std::path::Path) {
        use panels::command::Message as L;
        let launcher = |app: &mut App, m: L| {
            let _ = crate::app::route::update(app, panels::Message::Command(m));
        };
        let shoot = |app: &App, kind: PanelKind, name: &str| {
            let width = app.panel_width(kind);
            if let Some((_, _, png, list)) = core_shot(app, kind, width) {
                let _ = std::fs::write(dir.join(format!("{name}.png")), png);
                let _ = std::fs::write(dir.join(format!("{name}.txt")), list);
            }
        };
        let firefox = crate::services::apps::App {
            id: "firefox.desktop".into(),
            name: "Firefox".into(),
            generic: "Web Browser".into(),
            comment: String::new(),
            icon: "firefox".into(),
            exec: "firefox %u".into(),
            keywords: String::new(),
            terminal: false,
            wm_class: String::new(),
            mime: String::new(),
            categories: String::new(),
            actions: ["New Window", "New Private Window"]
                .map(|n| crate::services::apps::AppAction {
                    name: n.into(),
                    exec: "firefox".into(),
                    icon: String::new(),
                })
                .to_vec(),
        };
        launcher(app, L::Apps(vec![firefox]));
        launcher(
            app,
            L::Recent(vec![
                std::path::PathBuf::from("/home/u/Documents/firefox-notes.md"),
                std::path::PathBuf::from("/home/u/Downloads/report.pdf"),
            ]),
        );
        launcher(app, L::Query("firefox".into()));
        shoot(app, PanelKind::Command, "launcher-windows-actions-files");
        launcher(
            app,
            L::Projects(vec![crate::services::agents::Project {
                name: "kestrel".into(),
                dir: "/home/u/Projects/kestrel".into(),
                recent: vec![
                    ("66b1".into(), "Agent sessions in the bar".into()),
                    ("9d47".into(), "Launcher rows".into()),
                ],
            }]),
        );
        launcher(app, L::Query("kestrel".into()));
        shoot(app, PanelKind::Command, "launcher-agents");
        // The keyboard shortcuts, Command's scope (the shortcuts sheet's place), as Hyprland's
        // described binds group them.
        {
            use crate::services::hyprland::Bind;
            let bind = |keys: &[&str], what: &str| Bind {
                keys: keys.iter().map(|k| (*k).to_string()).collect(),
                what: what.into(),
            };
            launcher(app, L::Query(String::new()));
            launcher(app, L::Scope(crate::panels::command::Scope::Shortcuts));
            launcher(
                app,
                L::Keys(Ok(vec![
                    (
                        "Shell".into(),
                        vec![
                            bind(&["Super", "Space"], "Command"),
                            bind(&["Super", "A"], "Desk"),
                            bind(&["Super", "/"], "Keyboard shortcuts"),
                        ],
                    ),
                    (
                        "Windows".into(),
                        vec![
                            bind(&["Super", "Q"], "Close the window"),
                            bind(&["Super", "F"], "Fullscreen"),
                        ],
                    ),
                ])),
            );
            shoot(app, PanelKind::Command, "launcher-shortcuts");
            launcher(app, L::Query("full".into()));
            shoot(app, PanelKind::Command, "launcher-shortcuts-found");
            launcher(app, L::Query(String::new()));
            launcher(app, L::Scope(crate::panels::command::Scope::All));
        }
        // What runs: a dev server's port, then the processes with their shares (an app holding
        // a core on its own, the desktop's own without End), and the machine beside them:
        // eight cores, swap, the GPU at work.
        {
            use crate::services::system::{Detail, Gpu, Proc, Stall, Why};
            let proc = |pid: u32, name: &str, cpu: f32, mb: u64, own: bool| Proc {
                pid,
                name: name.into(),
                cpu,
                rss: mb * 1_000_000,
                own,
            };
            app.system.stall = Some(Stall {
                pid: 4300,
                name: "electron".into(),
                why: Why::Holds(150),
            });
            launcher(app, L::Query("!".into()));
            launcher(
                app,
                L::Ports(vec![crate::services::ports::Port {
                    port: 5173,
                    exposed: false,
                    pid: Some(4400),
                    program: "node".into(),
                    connections: 2,
                }]),
            );
            launcher(
                app,
                L::Machine(Detail {
                    cores: vec![34, 12, 88, 5, 21, 9, 47, 3],
                    mem: (9_400_000_000, 16_000_000_000),
                    swap: (1_200_000_000, 16_000_000_000),
                    // Shares of the whole machine (27 % across eight cores).
                    procs: vec![
                        proc(4300, "electron", 12.5, 820, true),
                        proc(4100, "chromium", 5.3, 1_250, true),
                        proc(1200, "Hyprland", 2.2, 310, true),
                        proc(1300, "kestrel", 0.8, 140, true),
                        proc(900, "systemd-journald", 0.1, 40, false),
                        proc(4400, "node", 0.0, 95, true),
                    ],
                    temp: Some(58),
                    gpu: Some(Gpu {
                        busy: 37,
                        mhz: Some(1050),
                    }),
                    ..Detail::default()
                }),
            );
            shoot(app, PanelKind::Command, "launcher-running");
            launcher(app, L::Move(1));
            shoot(app, PanelKind::Command, "launcher-running-process");
            launcher(app, L::Move(3));
            shoot(app, PanelKind::Command, "launcher-running-desktops");
            app.system.stall = None;
            launcher(app, L::Query(String::new()));
        }
        // A long path pasted in, typing at its end: the text clipped inside the capsule's
        // padding, scrolled so the caret shows (2026-12-02: it ran to the panel's edge).
        launcher(
            app,
            L::Query(
                "/usr/share/icons/hicolor/scalable/apps/org.freedesktop.ExampleViewer.svg"
                    .into(),
            ),
        );
        let kind = PanelKind::Command;
        let view = crate::app::route::core_view(app, kind);
        if let Some((.., png, list)) = draw_with(app, &view, app.panel_width(kind), None, true) {
            let _ = std::fs::write(dir.join("launcher-long-query.png"), png);
            let _ = std::fs::write(dir.join("launcher-long-query.txt"), list);
        }
        fields(app, dir);
        launcher(app, L::Query("5 km in mi".into()));
        shoot(app, PanelKind::Command, "launcher-units");
        let tz = |n: &str| jiff::tz::TimeZone::get(n).ok();
        launcher(
            app,
            L::Places(
                std::sync::Arc::new(
                    [("london", "Europe/London"), ("tokyo", "Asia/Tokyo")]
                        .map(|(a, b)| (a.to_string(), b.to_string()))
                        .into(),
                ),
                tz("Asia/Kolkata"),
            ),
        );
        launcher(
            app,
            L::Zones(
                ["Europe/London", "Asia/Tokyo"]
                    .into_iter()
                    .filter_map(|n| Some((n.to_string(), tz(n)?)))
                    .collect(),
            ),
        );
        launcher(app, L::Query("5pm london in tokyo".into()));
        shoot(app, PanelKind::Command, "launcher-time");
        launcher(
            app,
            L::Rates(Ok(crate::services::rates::Rates {
                date: "2026-11-24".into(),
                fetched: 0,
                per_euro: vec![
                    ("EUR".into(), 1.0),
                    ("USD".into(), 1.0963),
                    ("INR".into(), 92.5),
                ],
            })),
        );
        launcher(app, L::Query("100 usd in inr".into()));
        shoot(app, PanelKind::Command, "launcher-currency");
        launcher(app, L::Query("days until dec 25".into()));
        shoot(app, PanelKind::Command, "launcher-date");
        launcher(app, L::Query("kitty".into()));
        launcher(app, L::Actions(Some(0)));
        shoot(app, PanelKind::Command, "launcher-window-actions");
        // Force quit, asked once (after the default, Go to window, and the window's own).
        let n = app.hypr.workspaces.len();
        launcher(app, L::Launch(n + 5));
        shoot(app, PanelKind::Command, "launcher-window-actions-armed");
        panels::command::back(&mut app.panels.command);
        // Developer sources (`@`), made up: SSH hosts, Zed projects, herdr workspaces, git
        // projects and a project's actions.
        use crate::services::{agents::Project, dev, herdr::Workspace};
        let ssh = |name: &str, detail: &str| dev::SshHost {
            name: name.into(),
            detail: detail.into(),
        };
        launcher(
            app,
            L::Dev(std::sync::Arc::new(dev::Sources {
                ssh: vec![
                    ssh("build-box", "ci@build.example.test:2222"),
                    ssh("pi", "pi@10.0.0.7"),
                    ssh("staging", "deploy@staging.example.test"),
                ],
                zed: ["orbit", "notes", "kestrel"]
                    .map(|n| dev::ZedProject {
                        paths: vec![format!("/home/u/Projects/{n}").into()],
                    })
                    .to_vec(),
                zed_bin: Some("zeditor".into()),
            })),
        );
        let ws = |id: &str, label: &str, number: u64, tabs: u64, status: &str| Workspace {
            id: id.into(),
            label: label.into(),
            number,
            focused: number == 1,
            tabs,
            status: status.into(),
        };
        launcher(
            app,
            L::Herdr(vec![
                ws("w1", "kestrel", 1, 3, "working"),
                ws("w2", "orbit", 2, 1, "blocked"),
            ]),
        );
        launcher(
            app,
            L::Projects(
                ["kestrel", "notes", "orbit"]
                    .map(|n| Project {
                        name: n.into(),
                        dir: format!("/home/u/Projects/{n}").into(),
                        recent: Vec::new(),
                    })
                    .to_vec(),
            ),
        );
        for (q, name) in [
            ("@", "launcher-dev"),
            ("@ssh", "launcher-dev-ssh"),
            ("@zed", "launcher-dev-zed"),
            ("@herdr", "launcher-dev-herdr"),
            ("@git", "launcher-dev-git"),
            ("orbit", "launcher-dev-mixed"),
        ] {
            launcher(app, L::Query(q.into()));
            shoot(app, PanelKind::Command, name);
        }
        launcher(app, L::Query("@git orbit".into()));
        launcher(app, L::Actions(Some(0)));
        shoot(app, PanelKind::Command, "launcher-dev-git-actions");
        panels::command::back(&mut app.panels.command);
        let _ = crate::app::route::update(
            app,
            panels::Message::Overview(panels::overview::Message::Menu("0x2".into())),
        );
        shoot(app, PanelKind::Overview, "overview-menu");
        // The overview (Super+Tab): the workspaces as they are, on the window you are in, then
        // on an empty workspace.
        crate::panels::overview::back(&mut app.panels.overview);
        let _ = crate::panels::overview::prepare(
            &mut app.panels.overview,
            &app.hypr,
            kestrel_runtime::OutputId::for_tests(1),
            kestrel_runtime::Rectangle::default(),
            crate::panels::overview::Room::default(),
            5,
        );
        shoot(app, PanelKind::Overview, "overview-spaces");
        for _ in 0..3 {
            let (p, cx) = crate::app::cx::split(app);
            let _ = crate::panels::overview::key(&mut p.overview, crate::panels::Key::Right, &cx);
        }
        shoot(app, PanelKind::Overview, "overview-spaces-empty");
    }

    /// The kit's fields holding more than fits, the first one typing at its end (scrolled to
    /// show the caret), the other without the keyboard (its start shown): a plain field first,
    /// then a password first.
    fn fields(app: &App, dir: &std::path::Path) {
        use crate::theme::tok;
        let s = app.scheme;
        let long = "a value much longer than the field it is typed into, to its very end";
        let input =
            |secret: bool| crate::ui::core::input(s, "Hint", long, secret, |_, _| {}, None, false);
        for (name, secret_first) in [("fields-long", false), ("fields-long-secret", true)] {
            let view = el()
                .w(320.0)
                .padding(tok::L, tok::L)
                .gap(tok::M)
                .child(input(secret_first))
                .child(input(!secret_first));
            if let Some((.., png, list)) = draw_with(app, &view, 320.0, None, true) {
                let _ = std::fs::write(dir.join(format!("{name}.png")), png);
                let _ = std::fs::write(dir.join(format!("{name}.txt")), list);
            }
        }
    }

    /// The Desk's Notifications searched: what is found marked (in a title, in a text from near
    /// the words, by an app's name) with the keyboard's place on the second row, and a search
    /// that finds nothing.
    /// A banner: the newest notification as its card on the banner's sheet (`banner_core`), a
    /// fixture gap (no banner was ever shot).
    fn banner(app: &App, dir: &std::path::Path) {
        let Some(n) = app.notes.list.last() else {
            return;
        };
        let Some(view) =
            crate::panels::notifications::banner_core(n, &app.panels.notifications, app.scheme)
        else {
            return;
        };
        if let Some((.., png, list)) = view_shot(app, &view, app.panel_width(PanelKind::Desk)) {
            let _ = std::fs::write(dir.join("banner.png"), png);
            let _ = std::fs::write(dir.join("banner.txt"), list);
        }
    }

    fn notification_search(app: &mut App, dir: &std::path::Path) {
        use panels::notifications::Message as N;
        app.panels
            .desk
            .seed(crate::panels::desk::DeskPage::Notifications);
        let shoot = |app: &App, name: &str| {
            let kind = PanelKind::Desk;
            if let Some((_, _, png, list)) = core_shot(app, kind, app.panel_width(kind)) {
                let _ = std::fs::write(dir.join(format!("{name}.png")), png);
                let _ = std::fs::write(dir.join(format!("{name}.txt")), list);
            }
        };
        let said = |id: u32, from: &str, summary: &str, body: &str| {
            let mut n = notification(id, from, body);
            n.summary = summary.into();
            n
        };
        let saved = std::mem::take(&mut app.notes.list);
        app.notes.list = vec![
            said(
                1,
                "Mail",
                "Invoice #2041 from Hetzner",
                "Your invoice for November is ready.",
            ),
            said(2, "Signal", "Ana", "Did you see the photos from Saturday?"),
            said(
                3,
                "Firefox",
                "Download finished",
                "The quarterly report you asked for, with the invoice totals for every \
                 client in the second table, saved to Downloads.",
            ),
            said(
                4,
                "Slack",
                "#billing",
                "Can someone check the invoice numbers before Friday?",
            ),
            said(
                5,
                "Invoice Ninja",
                "Payment received",
                "Client paid 1,200.00 EUR.",
            ),
            said(6, "Discord", "kestrel", "New release is out"),
        ];
        let _ = crate::app::route::update(
            app,
            panels::Message::Notifications(N::Query("invoice".into())),
        );
        let _ = panels::notifications::key(
            &mut app.panels.notifications,
            crate::panels::Key::Down,
            &app.notes.list,
        );
        shoot(app, "notifications-search");
        let _ = crate::app::route::update(
            app,
            panels::Message::Notifications(N::Query("lasagne".into())),
        );
        shoot(app, "notifications-search-none");
        let _ =
            crate::app::route::update(app, panels::Message::Notifications(N::Query(String::new())));
        app.notes.list = saved;
        app.panels.desk.seed(crate::panels::desk::DeskPage::Main);
    }

    /// The colour picker on a made-up screen (the loupe in the open and at a corner), and the
    /// island's card for a colour picked.
    fn colour_shots(app: &mut App, dir: &std::path::Path) {
        use crate::panels::picker::{Choosing, colour};
        let save = |name: &str, shot: Option<(u32, u32, Vec<u8>, String)>| {
            if let Some((_, _, png, list)) = shot {
                let _ = std::fs::write(dir.join(format!("{name}.png")), png);
                let _ = std::fs::write(dir.join(format!("{name}.txt")), list);
            }
        };
        let (w, h) = (960u32, 540u32);
        let picture = colour::sample_screen(w, h);
        for (name, at) in [
            ("picker-colour", (357.0, 157.0)),
            ("picker-colour-corner", (950.0, 530.0)),
        ] {
            let mut c = colour::Sampling::new((w as f32, h as f32), "test".into(), Some(at));
            c.sampled(picture.clone());
            app.panels.picker.choosing = Some(Choosing::Colour(c));
            save(name, core_shot(app, PanelKind::Picker, w as f32));
        }
        app.panels.picker.choosing = None;
        let rgb = [0x4C, 0x8D, 0xF6];
        app.flash = Some(crate::app::Flash {
            icon: crate::ui::Icon::Clipboard,
            title: "Colour copied".into(),
            detail: colour::hex(rgb),
            until: std::time::Instant::now() + std::time::Duration::from_secs(60),
            action: None,
            card: Some(crate::app::FlashCard::Colour { rgb }),
        });
        app.osd_expanded = true;
        if let Some(card) = {
            let (p, cx) = crate::app::cx::of(app);
            crate::modules::island::card::expanded_core(
                p,
                &cx,
                app.flash.as_ref(),
                app.card_width(),
            )
        } {
            save(
                "island-colour-card",
                view_shot(app, &card, app.card_width()),
            );
        }
        app.flash = None;
        app.osd_expanded = false;
        // The break reminder's card, as it opens by itself out of the island.
        app.say(crate::app::Said::Break("50 min on screen".into()));
        if let Some(card) = {
            let (p, cx) = crate::app::cx::of(app);
            crate::modules::island::card::expanded_core(
                p,
                &cx,
                app.flash.as_ref(),
                app.card_width(),
            )
        } {
            save("island-break-card", view_shot(app, &card, app.card_width()));
        }
        app.flash = None;
        app.osd_expanded = false;
    }

    /// The screenshot editor on a made-up screen: as it opens, with one mark of each kind, with
    /// words being typed, while a crop is chosen and once cropped; a small part of a screen (the
    /// editor at its narrowest); and the island's screenshot card with its "Edit".
    fn markup_shots(app: &mut App, dir: &std::path::Path) {
        use crate::panels::markup::{self, Editing, Message, Tool};
        let save = |app: &App, name: &str| {
            if let Some((_, _, png, list)) =
                core_shot(app, PanelKind::Markup, app.panel_width(PanelKind::Markup))
            {
                let _ = std::fs::write(dir.join(format!("{name}.png")), png);
                let _ = std::fs::write(dir.join(format!("{name}.txt")), list);
            }
        };
        let picture = crate::panels::picker::colour::sample_screen(960, 540);
        let file = std::env::temp_dir().join("kestrel-markup-sample.png");
        let Some(png) = picture.shot.png() else {
            return;
        };
        if std::fs::write(&file, png).is_err() {
            return;
        }
        let Ok(loaded) = markup::load(file.clone(), (1920.0, 1080.0), 1.0) else {
            return;
        };
        app.panels.markup.editing = Some(Editing::new(loaded.clone()));
        save(app, "markup-empty");
        let colours = markup::palette(app.scheme);
        let rgba = |i: usize| {
            let c = colours[i];
            [c.r, c.g, c.b, c.a]
        };
        if let Some(e) = app.panels.markup.editing.as_mut() {
            let draw =
                |e: &mut Editing, tool: Tool, colour: usize, thick: bool, path: &[(f32, f32)]| {
                    e.set_tool(tool);
                    e.colour = colour;
                    e.thick = thick;
                    e.begin(path[0], rgba(colour));
                    for p in &path[1..] {
                        e.ink.extend(*p);
                    }
                    e.finish();
                };
            // A pen circling the blue button, smoothed through its points.
            let ring: Vec<(f32, f32)> = (0..=48)
                .map(|i| {
                    let t = i as f32 / 48.0 * std::f32::consts::TAU * 1.08;
                    (
                        300.0 + 92.0 * t.cos(),
                        140.0 + 38.0 * t.sin() + (i % 3) as f32,
                    )
                })
                .collect();
            draw(e, Tool::Pen, 0, true, &ring);
            draw(e, Tool::Arrow, 0, true, &[(560.0, 300.0), (420.0, 170.0)]);
            draw(e, Tool::Rect, 1, false, &[(612.0, 72.0), (908.0, 148.0)]);
            draw(
                e,
                Tool::Highlight,
                1,
                false,
                &[(240.0, 236.0), (330.0, 237.0), (480.0, 236.0)],
            );
            draw(
                e,
                Tool::Pixelate,
                0,
                false,
                &[(240.0, 270.0), (520.0, 360.0)],
            );
            e.set_tool(Tool::Text);
            e.colour = 4;
            e.start_typing((620.0, 240.0));
            markup::update(e, &Message::Typed("Gradient is off here".into()), rgba(4));
            e.end_typing(rgba(4));
            e.set_tool(Tool::Pen);
            e.colour = 3;
        }
        save(app, "markup-marks");
        if let Some(e) = app.panels.markup.editing.as_mut() {
            e.set_tool(Tool::Text);
            e.start_typing((60.0, 440.0));
            markup::update(e, &Message::Typed("Typing".into()), rgba(3));
        }
        save(app, "markup-typing");
        if let Some(e) = app.panels.markup.editing.as_mut() {
            e.typing = None;
            e.set_tool(Tool::Crop);
            e.begin((180.0, 50.0), rgba(0));
            e.ink.extend((940.0, 420.0));
        }
        save(app, "markup-cropping");
        if let Some(e) = app.panels.markup.editing.as_mut() {
            e.finish();
        }
        // The crop kept, the crop tool still chosen: its frame with its handles.
        save(app, "markup-crop-frame");
        // Another tool: the cropped part alone.
        if let Some(e) = app.panels.markup.editing.as_mut() {
            e.set_tool(Tool::Pen);
        }
        save(app, "markup-cropped");
        // A small part of a screen: the editor at its narrowest, the picture on its room.
        let part =
            crate::services::screenshot::cut(&picture.shot.rgba, 960, 540, (200, 80, 360, 160));
        if let Some(png) = part.png()
            && std::fs::write(&file, png).is_ok()
            && let Ok(small) = markup::load(file.clone(), (1920.0, 1080.0), 1.0)
        {
            app.panels.markup.editing = Some(Editing::new(small));
            save(app, "markup-small");
        }
        app.panels.markup.editing = None;
        let _ = std::fs::remove_file(&file);
        // The island's card for a screenshot: Open, Edit, Copy, Save.
        let preview = crate::ui::picture_rgba(480, 270, {
            let img = image::RgbaImage::from_raw(960, 540, picture.shot.rgba.clone());
            img.map(|i| image::imageops::thumbnail(&i, 480, 270).into_raw())
                .unwrap_or_default()
        });
        app.flash = Some(crate::app::Flash {
            icon: crate::ui::Icon::Camera,
            title: "Screenshot".into(),
            detail: String::new(),
            until: std::time::Instant::now() + std::time::Duration::from_secs(60),
            action: None,
            card: Some(crate::app::FlashCard::Shot {
                note: 1,
                file: "/tmp/Screenshot.png".into(),
                saved: false,
                preview,
            }),
        });
        app.osd_expanded = true;
        if let Some(card) = {
            let (p, cx) = crate::app::cx::of(app);
            crate::modules::island::card::expanded_core(
                p,
                &cx,
                app.flash.as_ref(),
                app.card_width(),
            )
        } {
            let shot = view_shot(app, &card, app.card_width());
            if let Some((_, _, png, list)) = shot {
                let _ = std::fs::write(dir.join("island-shot-card.png"), png);
                let _ = std::fs::write(dir.join("island-shot-card.txt"), list);
            }
        }
        app.flash = None;
        app.osd_expanded = false;
    }

    /// QR codes: the island's card for a link, a Wi-Fi network and plain text read off the
    /// screen; the control centre's Share page for a made-up network; the capture panel in its
    /// QR mode.
    fn qr_shots(app: &mut App, dir: &std::path::Path) {
        use crate::app::{FlashCard, QrCard};
        let save = |name: &str, shot: Option<(u32, u32, Vec<u8>, String)>| {
            if let Some((_, _, png, list)) = shot {
                let _ = std::fs::write(dir.join(format!("{name}.png")), png);
                let _ = std::fs::write(dir.join(format!("{name}.txt")), list);
            }
        };
        for (name, text, detail) in [
            (
                "island-qr-link",
                "https://example.org/menu?table=12",
                "example.org",
            ),
            (
                "island-qr-wifi",
                r"WIFI:T:WPA;S:Orchard Guest;P:not-a-real-one;;",
                "Orchard Guest",
            ),
            ("island-qr-text", "Locker 42\nCode 1979", ""),
        ] {
            app.flash = Some(crate::app::Flash {
                icon: crate::ui::Icon::QrCode,
                title: "QR code copied".into(),
                detail: detail.into(),
                until: std::time::Instant::now() + std::time::Duration::from_secs(60),
                action: None,
                card: Some(FlashCard::Qr(QrCard::of(text))),
            });
            app.osd_expanded = true;
            if let Some(card) = {
                let (p, cx) = crate::app::cx::of(app);
                crate::modules::island::card::expanded_core(
                    p,
                    &cx,
                    app.flash.as_ref(),
                    app.card_width(),
                )
            } {
                save(name, view_shot(app, &card, app.card_width()));
            }
        }
        app.flash = None;
        app.osd_expanded = false;
        let code = crate::services::qr::make(&crate::services::qr::wifi_payload(
            &crate::services::qr::Wifi {
                ssid: "Orchard Guest".into(),
                security: crate::services::qr::Security::Wpa,
                password: Some("not-a-real-one".into()),
                hidden: false,
            },
        ))
        .expect("a code");
        let control = &mut app.panels.desk;
        control.share =
            panels::desk::code_picture(&code, app.scheme).map(|p| ("Orchard Guest".to_string(), p));
        control.seed(panels::desk::DeskPage::ShareNetwork);
        save(
            "control-wifi-share",
            core_shot(app, PanelKind::Desk, app.panel_width(PanelKind::Desk)),
        );
        app.panels.desk = panels::desk::State::default();
        // The Wi-Fi page with a long name and a long reason under a network: each row's
        // lines are cut with "…" inside the row (NetworkManager's raw error ran past the
        // panel's edge, 2026-12-03).
        let net = |ssid: &str, known: bool, active: bool| crate::services::network::Network {
            ssid: ssid.into(),
            strength: 80,
            secure: true,
            known,
            active,
            ap: String::new(),
        };
        let saved_net = app.net.clone();
        app.net.wifi_enabled = true;
        app.net.networks = vec![
            net("Orchard Guest", true, true),
            net(
                "Orchard Upstairs Extender With A Very Long Name 5G",
                true,
                false,
            ),
            net("Corner Café", false, false),
        ];
        // As a join refused for a profile saved for another card comes back: in the words the
        // service puts it in (`network::refusal`), never NetworkManager's own (the shot showed
        // those raw, straight quotes and all, cut mid-sentence).
        app.net_error = Some((
            "Orchard Upstairs Extender With A Very Long Name 5G".into(),
            crate::services::network::refusal(
                "org.freedesktop.NetworkManager.ConnectionNotAvailable",
                "Connection 'Orchard Upstairs' is not available on device wlp0s20f3 because \
                 profile is not compatible with device (mismatching interface name)",
            ),
        ));
        app.panels.desk.seed(panels::desk::DeskPage::Wifi);
        app.panels.desk.lists_changed(&app.net, &app.bt);
        save(
            "control-wifi-long",
            core_shot(app, PanelKind::Desk, app.panel_width(PanelKind::Desk)),
        );
        app.net = saved_net;
        app.net_error = None;
        app.panels.desk = panels::desk::State::default();
        app.panels.capture.mode = panels::capture::Mode::Qr;
        save(
            "capture-qr",
            core_shot(app, PanelKind::Capture, app.panel_width(PanelKind::Capture)),
        );
        app.panels.capture.mode = panels::capture::Mode::Scroll;
        save(
            "capture-scroll",
            core_shot(app, PanelKind::Capture, app.panel_width(PanelKind::Capture)),
        );
        // The most the strip holds: a recording of a window with both sounds after a timer (its
        // options folded into the Options button so it never runs past its edge).
        app.panels.capture.mode = panels::capture::Mode::Record;
        app.panels.capture.what = panels::capture::What::Window;
        app.panels.capture.sound = panels::capture::Sound::Both;
        app.panels.capture.delay = 10;
        save(
            "capture-record-folded",
            core_shot(app, PanelKind::Capture, app.panel_width(PanelKind::Capture)),
        );
        app.panels.capture = panels::capture::State::default();
        // Capture's floating cards: a pin (a made-up picture), the scrolling capture's card.
        let (pw, ph) = (480u32, 270u32);
        let px: Vec<u8> = (0..pw * ph)
            .flat_map(|i| {
                let (x, y) = (i % pw, i / pw);
                [(x * 255 / pw) as u8, (y * 255 / ph) as u8, 160, 255]
            })
            .collect();
        if let Some(picture) = crate::ui::picture_rgba(pw, ph, px) {
            for (name, view, (w, h)) in app.floating_shots(picture) {
                save(&name, draw(app, &view, w, Some(h)));
            }
        }
    }

    /// Quick Look on each kind of file, in the file picker and the launcher.
    fn quick_look_shots(app: &mut App, dir: &std::path::Path) {
        // Quick Look on each kind of file, in the file picker and the launcher.
        let files = quick_look_files();
        for (state, name) in [
            ("look-picture", "Roll 2026.png"),
            ("look-text", "main.rs"),
            ("look-card", "Holiday.mp4"),
            ("look-folder", "Drafts"),
        ] {
            panels::files::looking_at(
                &mut app.panels.files,
                crate::services::filechooser::Request::default(),
                files.clone(),
                name,
            );
            if let Some((_, _, png, list)) =
                core_shot(app, PanelKind::Files, app.panel_width(PanelKind::Files))
            {
                let _ = std::fs::write(dir.join(format!("files-{state}.png")), png);
                let _ = std::fs::write(dir.join(format!("files-{state}.txt")), list);
            }
        }
        panels::files::closed(&mut app.panels.files);
        // The picker's own states: saving (with a browser's three types), its type menu,
        // saving over a file, a folder that could not be made, several picked, a folder that
        // cannot be read.
        for state in [
            "save",
            "save-menu",
            "save-replace",
            "folder-failed",
            "open-many",
            "unreadable",
            "path-long",
        ] {
            panels::files::picture(&mut app.panels.files, files.clone(), state);
            if let Some((_, _, png, list)) =
                core_shot(app, PanelKind::Files, app.panel_width(PanelKind::Files))
            {
                let _ = std::fs::write(dir.join(format!("files-{state}.png")), png);
                let _ = std::fs::write(dir.join(format!("files-{state}.txt")), list);
            }
            panels::files::closed(&mut app.panels.files);
        }
        for (state, name) in [("look-picture", "Roll 2026.png"), ("look-text", "main.rs")] {
            panels::command::looking_at(&mut app.panels.command, files.join(name));
            if let Some((_, _, png, list)) =
                core_shot(app, PanelKind::Command, app.panel_width(PanelKind::Command))
            {
                let _ = std::fs::write(dir.join(format!("launcher-{state}.png")), png);
                let _ = std::fs::write(dir.join(format!("launcher-{state}.txt")), list);
            }
        }
        let _ = std::fs::remove_dir_all(&files);
    }

    /// A folder to look into: a photo, a source file, a video (no thumbnail: its card), a
    /// folder.
    fn quick_look_files() -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("kestrel-look-shots-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let _ = std::fs::create_dir_all(d.join("Drafts"));
        // A dusk sky over a dark hill, 1600 × 1000.
        let sky = ::image::RgbaImage::from_fn(1600, 1000, |x, y| {
            let t = y as f32 / 1000.0;
            let hill = 700.0 + 120.0 * ((x as f32 / 260.0).sin());
            if (y as f32) > hill {
                ::image::Rgba([18, 22, 30, 255])
            } else {
                ::image::Rgba([
                    (40.0 + 200.0 * t) as u8,
                    (60.0 + 90.0 * t) as u8,
                    (140.0 - 40.0 * t) as u8,
                    255,
                ])
            }
        });
        let _ = sky.save(d.join("Roll 2026.png"));
        let _ = std::fs::write(
            d.join("main.rs"),
            include_str!("../crates/kestrel-surfaces/src/panels/quicklook.rs"),
        );
        let _ = std::fs::write(d.join("Holiday.mp4"), vec![7u8; 3_400_000]);
        for f in ["notes.md", "plan.txt"] {
            let _ = std::fs::write(d.join("Drafts").join(f), "draft\n".repeat(400));
        }
        d
    }

    /// The timer, stopwatch, alarms and a focus session: the launcher offering them, the
    /// island at rest with them, and each one's card (pill style, where the island opens
    /// cards).
    fn clocks(app: &mut App, dir: &std::path::Path) {
        use crate::clocks::{Alarm, Clocks, Focus, Stopwatch, Timer, now_ms};
        let save = |name: &str, shot: Option<(u32, u32, Vec<u8>, String)>| {
            if let Some((.., png, list)) = shot {
                let _ = std::fs::write(dir.join(format!("{name}.png")), png);
                let _ = std::fs::write(dir.join(format!("{name}.txt")), list);
            }
        };
        for q in ["timer 25m", "alarm 7:30", "stopwatch", "focus 50m"] {
            let _ = crate::app::route::update(
                app,
                panels::Message::Command(panels::command::Message::Query(q.into())),
            );
            let kind = PanelKind::Command;
            let name = format!("launcher-{}", q.split(' ').next().unwrap_or(q));
            save(
                &name,
                view_shot(
                    app,
                    &crate::app::route::core_view(app, kind),
                    app.panel_width(kind),
                ),
            );
        }
        app.config.bar.style = crate::config::BarStyle::Bubbles;
        app.notes.list.clear();
        app.notes.unseen = 0;
        app.switches.dnd = false;
        let now = now_ms();
        app.clocks = Clocks {
            timer: Some(Timer {
                total: 25 * 60_000,
                end: now + (24 * 60 + 13) * 1000 + 400,
                paused: None,
            }),
            stopwatch: Some(Stopwatch {
                start: now - 95_000,
                paused: Some(95_000),
                laps: vec![31_000, 64_000],
            }),
            alarms: vec![
                Alarm {
                    at: crate::clocks::next_at(7, 30, now).unwrap_or(now),
                },
                Alarm {
                    at: crate::clocks::next_at(9, 0, now).unwrap_or(now),
                },
            ],
            focus: Some(Focus {
                total: 50 * 60_000,
                end: now + (31 * 60 + 5) * 1000 + 400,
                paused: None,
            }),
        };
        let o = crate::app::tests::output(1, "DP-1");
        let island = el()
            .padding(crate::theme::tok::L, crate::theme::tok::S)
            .child(
                crate::modules::island::view(
                    &crate::app::cx::bar(app),
                    &o.screen(),
                    app.scheme,
                    None,
                )
                .remove(0),
            );
        // As wide as the island grows with every clock, a music part and the time (974 px): at
        // 760 the shot cut its end off and read as an island cut short (AUDIT-SURFACES §2).
        save("island-clocks", view_shot(app, &island, 1200.0));
        // Their home, Desk › Now: each clock one row (the island's own card for them went).
        let kind = PanelKind::Desk;
        app.panels.desk.seed(crate::panels::desk::DeskPage::Now);
        save(
            "desk-now-clocks",
            core_shot(app, kind, app.panel_width(kind)),
        );
        app.panels.desk.seed(crate::panels::desk::DeskPage::Main);
    }

    /// A panel on the core drawn by the scene's compositor, as its render thread draws it, on
    /// the panel glass's dark base: its size, a PNG and its element list
    /// (path, x, y, size). None when it is empty (a question nobody asked).
    fn core_shot(app: &App, kind: PanelKind, width: f32) -> Option<(u32, u32, Vec<u8>, String)> {
        view_shot(app, &crate::app::route::core_view(app, kind), width)
    }

    /// `view` drawn as `core_shot` draws a panel.
    fn view_shot(
        app: &App,
        view: &crate::ui::core::View,
        width: f32,
    ) -> Option<(u32, u32, Vec<u8>, String)> {
        draw(app, view, width, None)
    }

    /// `view` drawn `width` wide and `height` tall (its own height when None).
    fn draw(
        app: &App,
        view: &crate::ui::core::View,
        width: f32,
        height: Option<f32>,
    ) -> Option<(u32, u32, Vec<u8>, String)> {
        draw_with(app, view, width, height, false)
    }

    /// `draw`; `typing`: its first text field has the keyboard (its caret shown, at the end),
    /// as when its panel opens.
    fn draw_with(
        app: &App,
        view: &crate::ui::core::View,
        width: f32,
        height: Option<f32>,
        typing: bool,
    ) -> Option<(u32, u32, Vec<u8>, String)> {
        crate::render::fonts();
        let h = height.unwrap_or_else(|| kestrel_ui::measure(view, width).ceil());
        if h < 1.0 {
            return None;
        }
        let (w, h) = (width.ceil() as u32, h as u32);
        let mut comp = kestrel_scene::Compositor::new(w, h)?;
        let mut ui = kestrel_ui::Ui::<crate::ui::core::Outbox>::new();
        let mut tx = kestrel_scene::Transaction::new();
        let base = ui.create(&mut tx, None, kestrel_scene::Content::Rect);
        tx.frame(base, kestrel_scene::Rect::new(0.0, 0.0, w as f32, h as f32));
        let b = app.scheme.base;
        tx.color(base, [b.r, b.g, b.b, 1.0]);
        let content = ui.create(&mut tx, Some(base), kestrel_scene::Content::Group);
        tx.frame(
            content,
            kestrel_scene::Rect::new(0.0, 0.0, w as f32, h as f32),
        );
        ui.mount_under(content);
        comp.apply(tx.into_ops());
        comp.apply(ui.commit(view, w as f32, h as f32).into_ops());
        if typing && ui.focus_field() {
            comp.apply(ui.commit(view, w as f32, h as f32).into_ops());
        }
        // A first frame starts the arrivals; one far enough ahead shows them all played out.
        let t0 = std::time::Instant::now();
        comp.frame(t0);
        comp.frame(t0 + std::time::Duration::from_secs(10));
        let png = comp.pixmap().encode_png().ok()?;
        let list = ui
            .placed()
            .iter()
            .map(|p| {
                format!(
                    "{} {:.0},{:.0} {:.0}x{:.0}\n",
                    ui.path(p.id),
                    p.rect.x,
                    p.rect.y,
                    p.rect.w,
                    p.rect.h
                )
            })
            .collect();
        Some((w, h, png, list))
    }

    /// The height offered: no panel may need it all.
    const ROOM: f32 = 4000.0;

    const ALL: [PanelKind; 12] = [
        PanelKind::Desk,
        PanelKind::Power,
        PanelKind::Tray,
        PanelKind::Command,
        PanelKind::Wallpaper,
        PanelKind::Overview,
        PanelKind::Files,
        PanelKind::Auth,
        PanelKind::Capture,
        PanelKind::OpenWith,
        PanelKind::Share,
        PanelKind::Markup,
    ];

    /// Shown only while something asks (a password, a file): with nothing asked they are
    /// closed, never drawn empty.
    fn only_when_asked(kind: PanelKind) -> bool {
        matches!(
            kind,
            PanelKind::Auth
                | PanelKind::Files
                | PanelKind::OpenWith
                | PanelKind::Share
                | PanelKind::Markup
        )
    }

    /// Every panel of `app`: none panics, none is empty, none fills the room.
    fn check_all(app: &App, state: &str) {
        let mut bad = Vec::new();
        for kind in ALL {
            let width = crate::theme::tok::PANEL_XL;
            let size = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let view = crate::app::route::core_view(app, kind);
                Size::new(width, kestrel_ui::measure(&view, width))
            }));
            match size {
                Err(_) => bad.push(format!("{kind:?} ({state}): panicked")),
                Ok(s) if s.height >= ROOM => {
                    bad.push(format!("{kind:?} ({state}): takes all the height offered"));
                }
                Ok(s) if (s.height <= 0.0 || s.width <= 0.0) && !only_when_asked(kind) => {
                    bad.push(format!("{kind:?} ({state}): empty {s:?}"));
                }
                Ok(_) => {}
            }
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }

    fn notification(
        id: u32,
        app: &str,
        body: &str,
    ) -> crate::services::notifications::Notification {
        crate::services::notifications::Notification {
            desktop: String::new(),
            id,
            app: app.into(),
            app_icon: String::new(),
            summary: format!("Message {id}"),
            body: body.into(),
            actions: vec![
                ("default".into(), "Open".into()),
                ("reply".into(), "Reply".into()),
            ],
            image: None,
            urgency: 1,
            timeout: -1,
            time: std::time::SystemTime::now(),
            sound: Default::default(),
            replaced: false,
            resident: false,
            progress: false,
            transient: false,
            category: String::new(),
            own: crate::services::notifications::Own::None,
            sender: String::new(),
            reply: None,
        }
    }

    /// Every panel docs/CUSTOMIZE.md says `kestrel toggle <panel>` opens is one, and one with
    /// something in it on its own (not a question that shows only when an app asks).
    #[test]
    fn documented_panels_open() {
        let doc = include_str!("../docs/CUSTOMIZE.md");
        let list = doc
            .split("Panels: `")
            .nth(1)
            .and_then(|rest| rest.split('`').next())
            .expect("CUSTOMIZE.md lists the panels");
        let mut bad = Vec::new();
        for name in list
            .split_whitespace()
            .chain(["wifi", "bluetooth", "sound"])
        {
            match crate::panels::registry::named(name).and_then(|r| r.kind()) {
                _ if name == "settings" => {}
                Some(kind) if !only_when_asked(kind) => {}
                other => bad.push(format!("{name}: {other:?}")),
            }
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }

    // --- Alignment and rhythm (the user's report 2026-12-15: "alignment, spacing and hierarchy are
    // really random"). Every surface's blocks start at its column's edges (`ui::Column`) and
    // its rows stand on the 4 px grid, measured on the laid-out view as the screen pictures
    // lay it out, so a block that picks its own inset fails here, not on the user's screen.

    /// What a laid-out element shows of its own.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Shows {
        Words,
        Glyph,
        Box,
    }

    /// One element that shows something, where it is.
    struct Shown {
        path: String,
        rect: kestrel_scene::Rect,
        what: Shows,
    }

    /// `view` laid out `width` wide at its own height, as the pictures draw it: every element's
    /// box by its path, and what shows (words, glyphs, boxes painted at rest).
    fn laid_out(
        view: &crate::ui::core::View,
        width: f32,
    ) -> (
        std::collections::HashMap<String, kestrel_scene::Rect>,
        Vec<Shown>,
    ) {
        let h = kestrel_ui::measure(view, width).ceil();
        let mut ui = kestrel_ui::Ui::<crate::ui::core::Outbox>::new();
        let _ = ui.commit(view, width, h);
        let mut boxes = std::collections::HashMap::new();
        let mut shown = Vec::new();
        for p in ui.placed() {
            let path = ui.path(p.id);
            boxes.insert(path.clone(), p.rect);
            if p.rect.w <= 0.0 || p.rect.h <= 0.0 {
                continue;
            }
            let what = match ui.text_of(p.id) {
                Some(t) if t.family.as_deref() == Some(crate::ui::icon::FAMILY) => Shows::Glyph,
                Some(t) if !t.text.trim().is_empty() => Shows::Words,
                Some(_) => continue,
                None if ui.paints(p.id) => Shows::Box,
                None => continue,
            };
            shown.push(Shown {
                path,
                rect: p.rect,
                what,
            });
        }
        (boxes, shown)
    }

    /// Where a surface's blocks may start, read from its column (`ui::Column`) over `x0..x1`:
    /// a row's fill across the column from its side, what a block shows at the edge, a row's
    /// words after its mark at the lead, or a thing centred (in the column, or in a box that
    /// itself starts on one of these). Each leading thing (nothing shown left of it on its
    /// line) that starts anywhere else is a problem: its path and where it starts.
    fn off_edges(
        view: &crate::ui::core::View,
        width: f32,
        col: crate::ui::Column,
        (x0, x1): (f32, f32),
    ) -> Vec<String> {
        let (boxes, shown) = laid_out(view, width);
        let near = |a: f32, b: f32| (a - b).abs() <= 1.0;
        let right = |r: &kestrel_scene::Rect| r.x + r.w;
        // A row's fill across the column, or the surface's own: a row, not a block's start.
        let across = |r: &kestrel_scene::Rect| {
            (near(r.x, x0 + col.side()) && near(right(r), x1 - col.side()))
                || (r.x <= x0 + 1.0 && right(r) >= x1 - 1.0)
                || r.w <= 1.0
                || r.h <= 1.0
        };
        let inside = |r: &kestrel_scene::Rect| r.x >= x0 - 0.5 && right(r) <= x1 + 0.5;
        let items: Vec<&Shown> = shown
            .iter()
            .filter(|s| inside(&s.rect) && !(s.what == Shows::Box && across(&s.rect)))
            .collect();
        let parent = |path: &str| path.rsplit_once('/').map(|(p, _)| p.to_string());
        let mut bad = std::collections::BTreeMap::new();
        for it in &items {
            let r = it.rect;
            // Inside a box drawn at rest (a field, a chip, a card), the box is what starts.
            let boxed = items
                .iter()
                .any(|o| o.what == Shows::Box && it.path.starts_with(&format!("{}/", o.path)));
            let leading = !boxed
                && !items.iter().any(|o| {
                    let overlap = (r.y + r.h).min(o.rect.y + o.rect.h) - r.y.max(o.rect.y);
                    o.rect.x < r.x - 0.5
                        && overlap > 1.0
                        && !it.path.starts_with(&format!("{}/", o.path))
                });
            if !leading {
                continue;
            }
            // Centred in its box: the box is what starts (an icon in its slot, a figure in a
            // cell, a glyph on its well).
            let (mut a, mut at) = (r, it.path.clone());
            while let Some(p) = parent(&at) {
                let Some(pr) = boxes.get(&p).copied() else {
                    break;
                };
                let centred = near(a.x - pr.x, right(&pr) - right(&a));
                // A slot, a well, a square button or a grid's cell (a mark's size up to a
                // `Header`), or a row across: what is centred in it starts where it does.
                let holds = pr.w <= crate::theme::Height::Header.px() || across(&pr);
                if pr.w >= a.w - 0.5 && centred && holds && inside(&pr) {
                    a = pr;
                    at = p;
                } else {
                    break;
                }
            }
            // A cell of a grid (three or more boxes of one width side by side: a month, the
            // hours): the grid is what starts.
            if let Some(p) = parent(&at) {
                let cells = boxes
                    .iter()
                    .filter(|(k, r)| {
                        k.strip_prefix(&format!("{p}/"))
                            .is_some_and(|n| !n.contains('/'))
                            && near(r.w, a.w)
                            && near(r.y, a.y)
                    })
                    .count();
                if let (true, Some(pr)) = (cells >= 3, boxes.get(&p)) {
                    a = *pr;
                }
            }
            let off = a.x - x0;
            // What stands at a row's end with nothing before it (a lone button, a figure)
            // is aligned to the end, not the edge.
            if a.x > (x0 + x1) / 2.0 {
                continue;
            }
            let ok = near(off, col.edge())
                || near(off, col.lead())
                || across(&a)
                || near(a.x - x0, x1 - right(&a));
            if !ok {
                bad.entry(off.round() as i32)
                    .or_insert_with(|| format!("{:?} {}", it.what, it.path));
            }
        }
        bad.into_iter()
            .map(|(x, what)| format!("x {x} (edges {}, {}): {what}", col.edge(), col.lead()))
            .collect()
    }

    /// The rows of a surface on the 4 px grid: each innermost box across the column (a row, a
    /// heading, a card) starts on the grid counted from the surface's top (a hairline rule
    /// above it not counted) and is a whole number of steps tall.
    fn off_grid(
        view: &crate::ui::core::View,
        width: f32,
        col: crate::ui::Column,
        (x0, x1): (f32, f32),
    ) -> Vec<String> {
        let h = kestrel_ui::measure(view, width).ceil();
        let mut ui = kestrel_ui::Ui::<crate::ui::core::Outbox>::new();
        let _ = ui.commit(view, width, h);
        let near = |a: f32, b: f32| (a - b).abs() <= 0.5;
        let rows: Vec<(String, kestrel_scene::Rect)> = ui
            .placed()
            .iter()
            .map(|p| (ui.path(p.id), p.rect))
            .filter(|(_, r)| {
                near(r.x, x0 + col.side()) && near(r.x + r.w, x1 - col.side()) && r.h > 0.0
            })
            .collect();
        let rules: Vec<(f32, f32)> = ui
            .placed()
            .iter()
            .filter(|p| p.rect.h > 0.0 && p.rect.h <= 1.0 && p.rect.w >= (x1 - x0) / 2.0)
            .map(|p| (p.rect.x, p.rect.y))
            .collect();
        let mut bad = Vec::new();
        for (path, r) in rows.iter().filter(|(_, r)| r.h > 1.0) {
            let innermost = !rows.iter().any(|(p, o)| {
                o.h > 1.0 && p.len() > path.len() && p.starts_with(&format!("{path}/"))
            });
            if !innermost {
                continue;
            }
            // Hairline rules are felt, not counted: above it, and inside it.
            let above = rules.iter().filter(|(_, y)| *y < r.y).count() as f32;
            let within = rules
                .iter()
                .filter(|(_, y)| *y >= r.y && *y < r.y + r.h)
                .count() as f32;
            let (top, tall) = (r.y - above, r.h - within);
            if top % 4.0 > 0.01 || tall % 4.0 > 0.01 {
                bad.push(format!("y {} h {}: {path}", r.y, r.h));
            }
        }
        bad
    }

    /// The surfaces held to their column: the Desk and each of its pages, the menus, Command.
    #[allow(clippy::type_complexity)]
    fn columns(
        app: &mut App,
    ) -> Vec<(
        String,
        crate::ui::core::View,
        f32,
        crate::ui::Column,
        (f32, f32),
    )> {
        use crate::panels::desk::DeskPage;
        use crate::ui::Column;
        let mut out = Vec::new();
        let desk = PanelKind::Desk;
        for page in [
            DeskPage::Main,
            DeskPage::Notifications,
            DeskPage::Now,
            DeskPage::Calendar,
            DeskPage::Weather,
            DeskPage::Agents,
            DeskPage::AirPods,
            DeskPage::Privacy,
            DeskPage::Wifi,
            DeskPage::Bluetooth,
            DeskPage::Sound,
            DeskPage::NightLight,
            DeskPage::Battery,
            DeskPage::DoNotDisturb,
            DeskPage::Caffeine,
            DeskPage::OtherNetwork,
            DeskPage::EasyEffects,
            DeskPage::Warp,
            DeskPage::Tailscale,
        ] {
            app.panels.desk.seed(page);
            let view = crate::app::route::core_view(app, desk);
            let w = app.panel_width(desk);
            out.push((format!("desk {page:?}"), view, w, Column::DESK, (0.0, w)));
        }
        app.panels.desk.seed(DeskPage::Main);
        for kind in [PanelKind::Power, PanelKind::Tray] {
            let view = crate::app::route::core_view(app, kind);
            let w = app.panel_width(kind);
            out.push((format!("{kind:?}"), view, w, Column::MENU, (0.0, w)));
        }
        // Command: its query, chips and results (the detail beside them is its own column).
        let kind = PanelKind::Command;
        let view = crate::app::route::core_view(app, kind);
        let w = app.panel_width(kind);
        let list = (0.0, crate::panels::command::LIST_W);
        out.push(("Command".into(), view, w, Column::LIST, list));
        out
    }

    /// Every surface's blocks start on its column's edges and its rows stand on the grid: the
    /// list of what does not, plain and busy.
    #[test]
    fn every_block_starts_on_its_columns_edges_and_rows_stand_on_the_grid() {
        crate::render::fonts();
        let (mut app, _) = crate::app::boot();
        let mut bad = Vec::new();
        for state in ["plain", "busy", "busy, bubbles"] {
            if state == "busy" {
                busy(&mut app);
            }
            if state == "busy, bubbles" {
                app.config.bar.style = crate::config::BarStyle::Bubbles;
            }
            for (name, view, width, col, span) in columns(&mut app) {
                for p in off_edges(&view, width, col, span) {
                    bad.push(format!("{name} ({state}) edge: {p}"));
                }
                for p in off_grid(&view, width, col, span) {
                    bad.push(format!("{name} ({state}) grid: {p}"));
                }
            }
        }
        assert!(
            bad.is_empty(),
            "{} problems:\n{}",
            bad.len(),
            bad.join("\n")
        );
    }

    /// A field holding more than fits keeps its box (its text never widens it), scrolls to
    /// keep the caret in view, and a press lands on the character drawn under it, scrolled.
    #[test]
    fn a_long_field_keeps_its_box_and_scrolls_to_its_caret() {
        crate::render::fonts();
        let s = crate::theme::Scheme::default();
        let long = "/usr/share/icons/hicolor/scalable/apps/io.github.example.Long.svg";
        let view = || {
            el().w(200.0).child(crate::ui::core::input(
                s,
                "",
                long,
                false,
                |_, _| {},
                None,
                false,
            ))
        };
        let mut ui = kestrel_ui::Ui::<crate::ui::core::Outbox>::new();
        let _ = ui.commit(&view(), 200.0, 100.0);
        assert!(ui.focus_field());
        let _ = ui.commit(&view(), 200.0, 100.0);
        let field = ui
            .placed()
            .iter()
            .filter(|p| p.rect.h > 0.0)
            .map(|p| p.rect)
            .find(|r| r.w < 200.0 && r.x > 0.0)
            .expect("the field inside its capsule's padding");
        assert!(field.x + field.w <= 200.0, "{field:?}");
        // A press at the field's right edge: the caret at the end (the end shows there).
        let y = field.y + field.h / 2.0;
        ui.button_down(field.x + field.w - 1.0, y);
        let _ = ui.button_up(field.x + field.w - 1.0, y);
        let (_, v) = ui.type_text("X").expect("typing");
        assert!(v.ends_with(".svgX"), "{v}");
        // At its left edge: inside the text, its start scrolled out.
        let _ = ui.commit(&view(), 200.0, 100.0);
        ui.button_down(field.x + 1.0, y);
        let _ = ui.button_up(field.x + 1.0, y);
        let (_, v) = ui.type_text("X").expect("typing");
        let at = v.find('X').unwrap();
        assert!(at > 10 && at < long.len() - 10, "{v}");
    }

    #[test]
    fn every_panel_lays_out_and_draws() {
        let (mut app, _) = crate::app::boot();
        check_all(&app, "as started");
        check_desk(&mut app, "as started");
        busy(&mut app);
        check_all(&app, "busy");
        check_desk(&mut app, "busy");
    }

    /// Every one of the Desk's own pages: none panics, none is empty, none fills the room.
    fn check_desk(app: &mut App, state: &str) {
        let mut bad = Vec::new();
        for page in DESK_PAGES {
            app.panels.desk.seed(page);
            let width = crate::theme::tok::PANEL_XL;
            let size = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let view = crate::app::route::core_view(app, PanelKind::Desk);
                Size::new(width, kestrel_ui::measure(&view, width))
            }));
            match size {
                Err(_) => bad.push(format!("{page:?} ({state}): panicked")),
                Ok(s) if s.height >= ROOM => {
                    bad.push(format!("{page:?} ({state}): takes all the height offered"));
                }
                Ok(s) if s.height <= 0.0 || s.width <= 0.0 => {
                    bad.push(format!("{page:?} ({state}): empty {s:?}"));
                }
                Ok(_) => {}
            }
        }
        app.panels.desk.seed(crate::panels::desk::DeskPage::Main);
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }

    /// Busy: many notifications from several apps (a list longer than the panel), a player
    /// with long names, a query in the launcher, a long clipboard history, windows on three
    /// workspaces.
    fn busy(app: &mut App) {
        // A password asked (the busy auth shot drew nothing: nothing was asking, AUDIT-SURFACES
        // §2), as pacman's pkexec asks it.
        app.panels.auth.ask(crate::services::polkit::Request {
            cookie: "shot".into(),
            message: "Authentication is required to install packages".into(),
            action: "org.archlinux.pkexec.pacman".into(),
            user: "user".into(),
            retry: false,
        });
        // An app's tray menu open (the busy tray): a check, a radio pair, a separator, a
        // sub-menu and one it cannot do now, as Steam's and Discord's menus hold them.
        {
            use crate::services::tray::{Item, MenuItem};
            let item = Item {
                key: "shot/StatusNotifierItem".into(),
                bus: "shot".into(),
                path: "/StatusNotifierItem".into(),
                id: "steam".into(),
                title: "Steam".into(),
                icon: None,
                menu: Some("/Menu".into()),
                item_is_menu: false,
                passive: false,
            };
            let row = |id: i32, label: &str| MenuItem {
                id,
                label: label.into(),
                enabled: true,
                separator: false,
                toggle: None,
                radio: false,
                icon: None,
                children: Vec::new(),
            };
            let menu = MenuItem {
                children: vec![
                    row(1, "Store"),
                    row(2, "Library"),
                    MenuItem {
                        toggle: Some(true),
                        ..row(3, "Show friends online")
                    },
                    MenuItem {
                        separator: true,
                        ..row(4, "")
                    },
                    MenuItem {
                        toggle: Some(true),
                        radio: true,
                        ..row(5, "Online")
                    },
                    MenuItem {
                        toggle: Some(false),
                        radio: true,
                        ..row(6, "Invisible")
                    },
                    MenuItem {
                        children: vec![row(8, "Big Picture")],
                        ..row(7, "View")
                    },
                    MenuItem {
                        enabled: false,
                        ..row(9, "Check for updates")
                    },
                    row(10, "Exit Steam"),
                ],
                ..row(0, "")
            };
            app.tray.items = vec![item.clone()];
            app.panels.tray.item = Some(item);
            app.panels.tray.menu = Some(menu);
        }
        // A call: the camera in use, the microphone used a moment ago (the Privacy page).
        app.privacy.camera = vec!["firefox".into()];
        app.privacy.recent = vec![(
            crate::ui::Icon::Mic,
            "discord".into(),
            std::time::Instant::now() - std::time::Duration::from_secs(240),
        )];
        // An app holding a core on its own: the bar's slowdown item names it.
        app.system.stall = Some(crate::services::system::Stall {
            pid: 4300,
            name: "electron".into(),
            why: crate::services::system::Why::Holds(150),
        });
        // Three coding agents: one at work with two background agents, one waiting, one done.
        app.coding.sessions = crate::panels::desk::column::for_shots();
        // Packages being installed, Restart armed: the power menu warns and asks "anyway?".
        app.panels.power.installing = true;
        // A machine that dual-boots: the one-time restarts show.
        crate::services::logind::set_boot_choices(true, true);
        app.panels
            .power
            .armed
            .ask(crate::panels::power::Action::Restart);
        // A level part filled.
        app.dim = 0.9;
        // A volume level too, with its page button at the track's end.
        app.audio.sinks = vec![crate::services::audio::Device {
            name: "speakers".into(),
            description: "Speakers".into(),
            volume: 0.55,
            channels: 2,
            plugged: true,
            ..Default::default()
        }];
        app.audio.default_sink = "speakers".into();
        // The microphone muted with an app recording from it: the bar's Sound item says it is
        // muted, the Desk's Microphone tile says Muted, the Privacy page lists the app as
        // hearing nothing.
        app.audio.sources = vec![crate::services::audio::Device {
            name: "mic".into(),
            description: "Digital Microphone".into(),
            volume: 0.62,
            muted: true,
            channels: 2,
            plugged: true,
            ..Default::default()
        }];
        app.audio.default_source = "mic".into();
        app.audio.recorders = vec![crate::services::audio::App {
            name: "Discord".into(),
            sink: "mic".into(),
            ..Default::default()
        }];
        app.audio.recording = vec!["Discord".into()];
        let window = |n: u32, class: &str, title: &str, workspace: i32, x: f32| {
            crate::services::hyprland::Window {
                address: format!("0x{n}"),
                class: class.into(),
                title: title.into(),
                workspace,
                focus: n as i32,
                x,
                y: 0.0,
                w: 950.0,
                h: 1080.0,
                ..Default::default()
            }
        };
        app.hypr.windows = vec![
            window(
                1,
                "firefox",
                "Rust lifetimes explained \u{2014} Mozilla Firefox",
                1,
                0.0,
            ),
            window(2, "kitty", "~/Projects/kestrel", 1, 970.0),
            window(3, "kitty", "btop", 2, 0.0),
            window(
                4,
                "firefox",
                "Hyprland Wiki \u{2014} Mozilla Firefox",
                3,
                0.0,
            ),
        ];
        app.hypr.workspaces = [1, 2, 3]
            .map(|id| crate::services::hyprland::Workspace {
                id,
                ..Default::default()
            })
            .to_vec();
        app.hypr.active = vec![(String::new(), 1)];
        // A second screen plugged in (Present offered), and a laptop on the charger held at
        // its charge limit (the top-up offered).
        app.hypr.connected = 2;
        app.power = crate::services::power::State {
            has_battery: true,
            percent: 80.0,
            held: true,
            profile: Some(crate::services::power::Profile::Balanced),
            warning: 1,
            limit: Some(80),
            ..Default::default()
        };
        let long = "A much longer message that wraps across several lines of the card, with \
                    enough words to need the second and third line of its text.";
        app.notes.list = (1..=30)
            .map(|i| notification(i, ["Discord", "Mail", "Signal"][i as usize % 3], long))
            .collect();
        // A player whose title and artist are longer than their room (Desk › Now).
        app.media.players = vec![crate::services::mpris::Player {
            bus: "org.mpris.MediaPlayer2.shots".into(),
            identity: "Music".into(),
            title: "A title long enough to need both of its lines and to be cut at the end of \
                    the second one of them"
                .into(),
            artist: "An artist whose name is long enough to be cut at its line's end".into(),
            playing: true,
            length: 200_000_000,
            can_next: true,
            can_prev: true,
            ..Default::default()
        }];
        let _ = crate::app::route::update(
            app,
            panels::Message::Command(panels::command::Message::Query("a".into())),
        );
        let _ = crate::app::route::update(
            app,
            panels::Message::Command(panels::command::Message::Clips(Ok(
                panels::clipboard::sample_clips(200),
            ))),
        );
        // Two dev servers and two containers up: the bar's Running item.
        let port = |port: u16, exposed: bool, program: &str| crate::services::ports::Port {
            port,
            exposed,
            pid: Some(4000 + u32::from(port % 1000)),
            program: program.into(),
            connections: 1,
        };
        app.ports = vec![port(3000, false, "node"), port(8080, true, "python3")];
        app.containers_running = 2;
        // WARP connected, a tailnet disconnected and EasyEffects running with its presets: the
        // third-party pages, never drawn with anything to show before (the user's report 2026-12-18:
        // they were buggy, and no picture had shown it).
        app.vpn = crate::services::vpn::State {
            warp: Some(true),
            tailscale: Some(true),
        };
        app.effects = Some(crate::services::easyeffects::State {
            bypassed: false,
            input: "Voice".into(),
            output: "Loudness".into(),
        });
        let pairs = |v: &[(&str, &str)]| -> Vec<(String, String)> {
            v.iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect()
        };
        let warp = crate::services::vpn::Warp {
            status: "Connected".into(),
            reason: String::new(),
            mode: "warp+doh".into(),
            account: "Free".into(),
            stats: pairs(&[
                ("Protocol", "MASQUE (HTTPS via UDP)"),
                ("Endpoint", "162.159.198.2"),
                ("Sent", "142.8 MB"),
                ("Received", "339.6 MB"),
                ("Latency", "32 ms"),
                ("Loss", "0.00%"),
            ]),
        };
        let peer =
            |name: &str, ip: &str, os: &str, online: bool, exit: bool| crate::services::vpn::Peer {
                name: name.into(),
                ip: ip.into(),
                os: os.into(),
                online,
                exit_node: false,
                exit_option: exit,
                last_seen: if online { "" } else { "2026-12-01" }.into(),
            };
        let net = crate::services::vpn::Tailnet {
            state: "Stopped".into(),
            name: "laptop".into(),
            tailnet: "example.ts.net".into(),
            ip: "100.64.0.1".into(),
            ip6: "fd7a:115c:a1e0::1".into(),
            magic_dns: true,
            ssh: false,
            shields_up: false,
            peers: vec![
                peer("phone", "100.64.0.3", "android", true, false),
                peer("server", "100.64.0.2", "linux", false, true),
            ],
        };
        use panels::desk::Message as D;
        for m in [
            D::WarpInfo(Ok(Some(warp))),
            D::Tailnet(Ok(net)),
            D::Presets(
                vec!["Voice".into(), "Podcast".into()],
                vec!["Loudness".into(), "Bass boost".into(), "Flat".into()],
            ),
        ] {
            let _ = crate::app::route::update(app, panels::Message::Desk(m));
        }
    }
}
