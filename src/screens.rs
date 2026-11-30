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
                let width = kind.width_for(app);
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
        colour_shots(&mut app, &dir);
        busy(&mut app);
        write(&app, "busy");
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
        for page in crate::panels::settings::every_page() {
            app.panels.settings.page = page;
            let view = {
                let (p, cx) = crate::panels::cx::of(&app);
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
        quick_look_shots(&mut app, &dir);
        bar_and_lock(&mut app, &dir);
        clocks(&mut app, &dir);
        live_wallpapers(&mut app, &dir);
    }

    /// The wallpaper picker's live wallpapers: none found (the empty state says where they come
    /// from), and a library with playable and unplayable ones, one of each kind marked.
    fn live_wallpapers(app: &mut App, dir: &std::path::Path) {
        use crate::panels::wallpaper::{LiveTile, show_live_for_shots};
        use crate::services::wallpapers::{Item, Play, Source};
        let save = |app: &App, name: &str| {
            let kind = PanelKind::Wallpaper;
            if let Some((.., png, list)) = core_shot(app, kind, kind.width_for(app)) {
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
            (crate::config::BarStyle::Pills, "bar-pills"),
        ] {
            app.config.bar.style = st;
            let h = crate::theme::tok::BAR + crate::theme::tok::XL;
            let view = crate::shell::core_bar::view(app, &o, 1920.0, h);
            save(name, draw(app, &view, 1920.0, Some(h)));
        }
        app.config.bar.style = style;
        save(
            "lock",
            draw(
                app,
                &crate::lock::shot_view(1920.0, 1080.0),
                1920.0,
                Some(1080.0),
            ),
        );
    }

    /// The launcher's and overview's states worth a picture each, set up one after the other
    /// on a busy shell: open windows, app actions and recent files found by name, the
    /// conversions, a window's actions (one armed), the overview's window menu, each shot to
    /// `dir` as it is set up.
    fn moments(app: &mut App, dir: &std::path::Path) {
        use panels::launcher::Message as L;
        let launcher = |app: &mut App, m: L| {
            let _ = panels::update(app, panels::Message::Launcher(m));
        };
        let shoot = |app: &App, kind: PanelKind, name: &str| {
            let width = kind.width_for(app);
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
        shoot(app, PanelKind::Launcher, "launcher-windows-actions-files");
        launcher(app, L::Query("5 km in mi".into()));
        shoot(app, PanelKind::Launcher, "launcher-units");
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
        shoot(app, PanelKind::Launcher, "launcher-time");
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
        shoot(app, PanelKind::Launcher, "launcher-currency");
        launcher(app, L::Query("days until dec 25".into()));
        shoot(app, PanelKind::Launcher, "launcher-date");
        launcher(app, L::Query("kitty".into()));
        launcher(app, L::Actions(Some(0)));
        shoot(app, PanelKind::Launcher, "launcher-window-actions");
        // Force quit, asked once.
        let n = app.hypr.workspaces.len();
        launcher(app, L::Launch(n + 4));
        shoot(app, PanelKind::Launcher, "launcher-window-actions-armed");
        let _ = panels::update(
            app,
            panels::Message::Overview(panels::overview::Message::Menu("0x2".into())),
        );
        shoot(app, PanelKind::Overview, "overview-menu");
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
        if let Some(card) = crate::shell::bar::expanded_core(app) {
            save(
                "island-colour-card",
                view_shot(app, &card, app.card_width()),
            );
        }
        app.flash = None;
        app.osd_expanded = false;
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
                core_shot(app, PanelKind::Files, PanelKind::Files.width_for(app))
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
        ] {
            panels::files::picture(&mut app.panels.files, files.clone(), state);
            if let Some((_, _, png, list)) =
                core_shot(app, PanelKind::Files, PanelKind::Files.width_for(app))
            {
                let _ = std::fs::write(dir.join(format!("files-{state}.png")), png);
                let _ = std::fs::write(dir.join(format!("files-{state}.txt")), list);
            }
            panels::files::closed(&mut app.panels.files);
        }
        for (state, name) in [("look-picture", "Roll 2026.png"), ("look-text", "main.rs")] {
            panels::launcher::looking_at(&mut app.panels.launcher, files.join(name));
            if let Some((_, _, png, list)) =
                core_shot(app, PanelKind::Launcher, PanelKind::Launcher.width_for(app))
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
        let _ = std::fs::write(d.join("main.rs"), include_str!("panels/quicklook.rs"));
        let _ = std::fs::write(d.join("Holiday.mp4"), vec![7u8; 3_400_000]);
        for f in ["notes.md", "plan.txt"] {
            let _ = std::fs::write(d.join("Drafts").join(f), "draft\n".repeat(400));
        }
        d
    }

    /// The timer, stopwatch and alarms: the launcher offering them, the island at rest with
    /// them, and each one's card (pill style, where the island grows cards).
    fn clocks(app: &mut App, dir: &std::path::Path) {
        use crate::clocks::{Alarm, Clocks, Stopwatch, Timer, Which, now_ms};
        let save = |name: &str, shot: Option<(u32, u32, Vec<u8>, String)>| {
            if let Some((.., png, list)) = shot {
                let _ = std::fs::write(dir.join(format!("{name}.png")), png);
                let _ = std::fs::write(dir.join(format!("{name}.txt")), list);
            }
        };
        for q in ["timer 25m", "alarm 7:30", "stopwatch"] {
            let _ = panels::update(
                app,
                panels::Message::Launcher(panels::launcher::Message::Query(q.into())),
            );
            let kind = PanelKind::Launcher;
            let name = format!("launcher-{}", q.split(' ').next().unwrap_or(q));
            save(
                &name,
                view_shot(
                    app,
                    &crate::panels::core_view(app, kind),
                    kind.width_for(app),
                ),
            );
        }
        app.config.bar.style = crate::config::BarStyle::Pills;
        app.notifications.clear();
        app.unseen = 0;
        app.dnd = false;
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
        };
        let o = crate::app::tests::output(1, "DP-1");
        let island = el()
            .padding(crate::theme::tok::L, crate::theme::tok::S)
            .child(crate::modules::island::view(app, &o, app.scheme, None).remove(0));
        save("island-clocks", view_shot(app, &island, 760.0));
        app.osd_expanded = true;
        for (w, name) in [
            (Which::Timer, "timer"),
            (Which::Stopwatch, "stopwatch"),
            (Which::Alarm, "alarm"),
        ] {
            app.clock_card = Some(w);
            let card = crate::shell::bar::osd_core(app).expect("a clock card");
            save(
                &format!("card-{name}"),
                view_shot(app, &card, app.card_width()),
            );
        }
    }

    /// A panel on the core drawn by the scene's compositor, as its render thread draws it (its
    /// motion played out), on the panel glass's dark base: its size, a PNG and its element list
    /// (path, x, y, size). None when it is empty (a question nobody asked).
    fn core_shot(app: &App, kind: PanelKind, width: f32) -> Option<(u32, u32, Vec<u8>, String)> {
        view_shot(app, &crate::panels::core_view(app, kind), width)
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
        tx.frame(
            base,
            kestrel_scene::Rect::new(0.0, 0.0, w as f32, h as f32),
            None,
        );
        let b = app.scheme.base;
        tx.color(base, [b.r, b.g, b.b, 1.0], None);
        let content = ui.create(&mut tx, Some(base), kestrel_scene::Content::Group);
        tx.frame(
            content,
            kestrel_scene::Rect::new(0.0, 0.0, w as f32, h as f32),
            None,
        );
        ui.mount_under(content);
        comp.apply(tx.into_ops());
        comp.apply(ui.commit(view, w as f32, h as f32).into_ops());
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

    const ALL: [PanelKind; 24] = [
        PanelKind::Control,
        PanelKind::Media,
        PanelKind::Calendar,
        PanelKind::Power,
        PanelKind::Tray,
        PanelKind::Launcher,
        PanelKind::Wallpaper,
        PanelKind::Keys,
        PanelKind::Island,
        PanelKind::Overview,
        PanelKind::Clipboard,
        PanelKind::Emoji,
        PanelKind::Weather,
        PanelKind::Pods,
        PanelKind::Files,
        PanelKind::Auth,
        PanelKind::Capture,
        PanelKind::Monitor,
        PanelKind::Privacy,
        PanelKind::Notifications,
        PanelKind::OpenWith,
        PanelKind::Ports,
        PanelKind::Containers,
        PanelKind::Share,
    ];

    /// Shown only while something asks (a password, a file): with nothing asked they are
    /// closed, never drawn empty.
    fn only_when_asked(kind: PanelKind) -> bool {
        matches!(
            kind,
            PanelKind::Auth | PanelKind::Files | PanelKind::OpenWith | PanelKind::Share
        )
    }

    /// Every panel of `app`: none panics, none is empty, none fills the room.
    fn check_all(app: &App, state: &str) {
        let mut bad = Vec::new();
        for kind in ALL {
            let width = crate::theme::tok::PANEL_XL;
            let size = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let view = crate::panels::core_view(app, kind);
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
            match PanelKind::from_name(name) {
                _ if name == "settings" => {}
                Some(kind) if !only_when_asked(kind) => {}
                other => bad.push(format!("{name}: {other:?}")),
            }
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }

    #[test]
    fn every_panel_lays_out_and_draws() {
        let (mut app, _) = crate::app::boot();
        check_all(&app, "as started");
        busy(&mut app);
        check_all(&app, "busy");
    }

    /// Busy: many notifications from several apps (a list longer than the panel), a player
    /// with long names, a query in the launcher, a long clipboard history, windows on three
    /// workspaces.
    fn busy(app: &mut App) {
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
                screen: (1920.0, 1080.0),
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
        let long = "A much longer message that wraps across several lines of the card, with \
                    enough words to need the second and third line of its text.";
        app.notifications = (1..=30)
            .map(|i| notification(i, ["Discord", "Mail", "Signal"][i as usize % 3], long))
            .collect();
        // A player whose title and artist are longer than their room (the media panel and the
        // dashboard).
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
        let _ = panels::update(
            app,
            panels::Message::Launcher(panels::launcher::Message::Query("a".into())),
        );
        let _ = panels::update(
            app,
            panels::Message::Clipboard(panels::clipboard::Message::Loaded(
                panels::clipboard::sample_clips(200),
            )),
        );
        // Ports open to this computer and to the network, one with no program found.
        let port = |port: u16, exposed: bool, program: &str, connections: u32| {
            crate::services::ports::Port {
                port,
                exposed,
                pid: (!program.is_empty()).then_some(4000 + u32::from(port % 1000)),
                program: program.into(),
                connections,
            }
        };
        app.ports = vec![
            port(3000, false, "node", 2),
            port(5432, false, "postgres", 0),
            port(8080, true, "python3", 1),
            port(9229, false, "", 0),
        ];
        // Containers running and stopped, one publishing ports.
        let container = |name: &str, state: &str, status: &str, ports: Vec<u16>| {
            crate::services::containers::Container {
                id: format!("{name}-id"),
                name: name.into(),
                image: format!("docker.io/library/{name}:latest"),
                state: state.into(),
                status: status.into(),
                ports,
            }
        };
        let _ = panels::update(
            app,
            panels::Message::Containers(panels::containers::Message::Loaded(Ok(vec![
                container("postgres", "running", "Up 3 hours", vec![5432]),
                container("redis", "running", "Up 3 hours", vec![]),
                container(
                    "nginx-with-a-long-name-for-its-row",
                    "exited",
                    "Exited (0) 2 days ago",
                    vec![],
                ),
            ]))),
        );
    }
}
