//! Opening Settings and reading what each page shows (off the UI thread).

use super::*;

/// config.toml as it is on disk (module options are read from it) and the installed plugins,
/// read by the disk writer: off the UI thread, and after any change to the file queued before.
pub(super) fn read_doc() -> Task<Message> {
    Task::perform(
        crate::disk::run(|| {
            let doc = std::fs::read_to_string(config::path())
                .ok()
                .and_then(|t| t.parse().ok())
                .unwrap_or_default();
            (doc, crate::lua::installed())
        }),
        |r| {
            let (doc, plugins) = r.unwrap_or_default();
            Message::Doc(doc, plugins)
        },
    )
}

/// Hyprland's binds and the shortcuts kept in config.toml, read once `change` is done: a
/// shortcut's live change (its file change already queued on the disk writer, which the
/// shortcuts' read waits behind), or nothing when the page is opened.
pub(super) fn read_binds(change: impl Future<Output = ()> + Send + 'static) -> Task<Message> {
    Task::perform(
        async move {
            change.await;
            futures::join!(
                crate::services::hyprland::binds(),
                crate::hypr_settings::kept_shortcuts()
            )
        },
        |(binds, kept)| Message::Binds(binds, kept),
    )
}

pub fn open(st: &mut State, cx: &Cx<'_>) -> Action {
    // Each open starts fresh: no search left from last time.
    st.query.clear();
    st.city = cx.config.weather_city.clone().unwrap_or_default();
    // The first open reads every page's data in the background, so switching pages shows a full
    // page at once (a page read only when chosen drew empty for a frame, then filled in). Later
    // opens keep that data and read again only the page shown: each page refreshes itself when
    // chosen. Updates is left to its page: checking for updates is slow and uses the network.
    let mut tasks: Vec<Task<Message>> = vec![read_doc()];
    if !st.preloaded {
        st.preloaded = true;
        tasks.extend(
            SYSTEM
                .into_iter()
                .filter(|p| *p != Page::Updates && *p != st.page)
                .map(load),
        );
    }
    tasks.push(load(st.page));
    // The search takes the keyboard at the window's first frame (`render::Windows::sync`).
    Act::Run(Task::batch(tasks))
}

/// Settings' window went (its ✕, a toggle, `kestrel close settings`): what was half done in it
/// ends with it. A shortcut being recorded stopped listening (it heard the keys typed into the
/// next panel and rebound the user's shortcut to them), and a button pressed once to arm it asks
/// again next time (an armed Restart restarted the shell on the next open's first click).
/// What was read for the pages stays, so the next open is full at once; a display change
/// waiting to be kept still goes back by itself.
pub fn closed(st: &mut State) {
    st.recording = false;
    st.rebinding = None;
    st.restart_armed = false;
    st.bar_reset_armed = false;
    st.clear_armed = None;
    st.forget = None;
    st.forget_net = None;
    st.bar_drag = None;
    st.bar_target = None;
    st.password = None;
}

/// Prepares app icons at the size the Default apps and Startup pages draw them (looked up and
/// decoded), so drawing the page only finds them kept. Blocking: for a background thread.
fn warm_icons<'a>(names: impl Iterator<Item = &'a str>) {
    for n in names {
        if let Some(p) = crate::services::icons::lookup(n) {
            crate::ui::warm_picture(&p, super::APP_CHIP_ICON);
        }
    }
}

/// What a system page shows, read fresh when it opens (off the UI thread).
pub(super) fn load(p: Page) -> Task<Message> {
    match p {
        Page::About => Task::perform(
            async {
                tokio::task::spawn_blocking(crate::services::about::read_all)
                    .await
                    .unwrap_or_default()
            },
            Message::About,
        ),
        Page::DateTime => Task::batch([
            Task::perform(crate::services::timedate::read(), Message::Time),
            Task::perform(
                async {
                    tokio::task::spawn_blocking(|| {
                        (
                            crate::services::region::supported(),
                            crate::services::region::current(),
                        )
                    })
                    .await
                    .unwrap_or_default()
                },
                |(r, now)| Message::Regions(r, now),
            ),
        ]),
        Page::Power => Task::batch([
            Task::perform(crate::services::power::lid(), Message::Lid),
            Task::perform(crate::services::power::low_battery(), |l| {
                Message::LowBattery(l)
            }),
            Task::perform(
                async {
                    let ours = crate::services::idle::kestrel_in_charge().await;
                    tokio::task::spawn_blocking(move || {
                        (
                            crate::services::power::health(),
                            crate::services::power::charging(),
                            crate::idle::settings_times(ours),
                        )
                    })
                    .await
                    .unwrap_or_default()
                },
                |(h, c, i)| Message::Power(h, c, i),
            ),
        ]),
        Page::Account => Task::perform(
            async {
                tokio::task::spawn_blocking(|| {
                    // The account picture read and decoded here, off the UI thread: the page
                    // draws it once the account is in (it was read from disk while drawing,
                    // 13.5 ms of waiting on the UI thread).
                    if let Some(face) = super::face_path().filter(|p| p.exists()) {
                        let _ = crate::ui::rounded_file(&face, FACE, FACE, FACE / 2.0);
                    }
                    crate::services::about::account()
                })
                .await
                .unwrap_or_default()
            },
            Message::Account,
        ),
        Page::Storage => Task::perform(crate::services::disks::list(), Message::Volumes),
        Page::ScreenTime => Task::perform(week(), Message::UsageWeek),
        Page::Privacy => Task::perform(
            async {
                let ours = crate::services::idle::kestrel_in_charge().await;
                tokio::task::spawn_blocking(move || {
                    use crate::services::gsettings as g;
                    const P: &str = "org.gnome.desktop.privacy";
                    (
                        crate::idle::settings_lock_on_sleep(ours),
                        g::get_bool(P, "remember-recent-files").unwrap_or(true),
                        g::get_i64(P, "recent-files-max-age")
                            .and_then(|v| i32::try_from(v).ok())
                            .unwrap_or(-1),
                    )
                })
                .await
                .unwrap_or((None, true, -1))
            },
            |(l, r, d)| Message::Privacy(l, r, d),
        ),
        Page::Appearance => Task::perform(
            async {
                tokio::task::spawn_blocking(|| {
                    let (fonts, monos) = crate::look::fonts();
                    let get = |k: &str| {
                        crate::services::gsettings::get_string("org.gnome.desktop.interface", k)
                            .unwrap_or_default()
                    };
                    LookLists {
                        fonts,
                        monos,
                        icons: crate::look::icon_themes(),
                        cursors: crate::look::cursor_themes(),
                        // kestrel's own theme is the chosen one with folders in the accent:
                        // the one under it is what is in use.
                        icons_now: {
                            let now = get("icon-theme");
                            if crate::apptheme::is_own_icons(&now) {
                                crate::apptheme::icon_base(None)
                            } else {
                                now
                            }
                        },
                        cursor_now: get("cursor-theme"),
                        font_now: font_pair(&get("font-name")),
                        mono_now: font_pair(&get("monospace-font-name")),
                    }
                })
                .await
                .unwrap_or_default()
            },
            Message::Look,
        ),
        Page::Network => Task::batch([
            Task::perform(
                async {
                    tokio::join!(
                        crate::services::network::primary(),
                        crate::services::network::hotspot()
                    )
                },
                |(p, h)| Message::NetRead(p, h),
            ),
            // Networks in range, fresh (NetworkManager scans rarely while connected).
            Task::future(crate::services::network::command(
                crate::services::network::Command::Scan,
            ))
            .discard(),
        ]),
        Page::Updates => Task::perform(crate::services::updates::list(), Message::Updates),
        Page::Startup => Task::perform(
            async {
                tokio::task::spawn_blocking(|| {
                    let (list, apps) = (
                        crate::services::autostart::list(),
                        crate::services::apps::load(),
                    );
                    // The icons the page and its app list draw, prepared here.
                    warm_icons(list.iter().map(|e| e.icon.as_str()));
                    warm_icons(apps.iter().map(|a| a.icon.as_str()));
                    (list, apps)
                })
                .await
                .unwrap_or_default()
            },
            |(l, a)| Message::Startup(l, a),
        ),
        Page::Displays => Task::perform(crate::services::displays::read(), Message::Displays),
        Page::Defaults => Task::batch([
            Task::perform(
                async {
                    tokio::task::spawn_blocking(|| {
                        let apps = crate::services::apps::load();
                        (
                            crate::services::defaults::terminal(),
                            crate::services::defaults::terminals(&apps),
                            crate::services::defaults::editors(),
                        )
                    })
                    .await
                    .unwrap_or_default()
                },
                |(t, ts, es)| Message::Terminals(t, ts, es),
            ),
            Task::perform(
                async {
                    tokio::task::spawn_blocking(|| {
                        let apps = crate::services::apps::load();
                        let now = crate::services::defaults::KINDS
                            .iter()
                            .map(|k| crate::services::defaults::current(k.types[0]))
                            .collect();
                        // The icons of the defaults and their choices, prepared here: decoded
                        // while the page was drawn, opening it kept the UI thread 20 ms
                        // (the journal, 2026-11).
                        warm_icons(
                            crate::services::defaults::KINDS
                                .iter()
                                .flat_map(|k| crate::services::defaults::candidates(&apps, k))
                                .map(|a| a.icon.as_str()),
                        );
                        (apps, now)
                    })
                    .await
                    .unwrap_or_default()
                },
                |(a, n)| Message::Defaults(a, n),
            ),
        ]),
        Page::Shortcuts => read_binds(async {}),
        Page::Access => Task::batch([
            Task::perform(crate::services::audio::mono(), Message::Mono),
            Task::perform(crate::hypr_settings::text_scale(), |f| {
                Message::TextScale(f)
            }),
            Task::perform(
                crate::hypr_settings::read(crate::hypr_settings::ACCESS.to_vec()),
                Message::Hypr,
            ),
        ]),
        Page::Windows => {
            use crate::hypr_settings::{WINDOW_BEHAVIOUR, WINDOW_LOOK};
            Task::batch([
                Task::perform(
                    crate::hypr_settings::read([WINDOW_LOOK, WINDOW_BEHAVIOUR].concat()),
                    Message::Hypr,
                ),
                Task::perform(
                    async {
                        // Read behind any rule change still queued, so never stale.
                        let rules = crate::hypr_settings::kept_window_rules().await;
                        tokio::task::spawn_blocking(move || {
                            // Their icons prepared here, off the UI thread, before the page
                            // shows them.
                            for r in &rules {
                                crate::ui::core::warm_app_icon(&r.class, super::RULE_ICON);
                            }
                            (rules, crate::services::apps::load())
                        })
                        .await
                        .unwrap_or_default()
                    },
                    |(r, a)| Message::Rules(r, a),
                ),
            ])
        }
        Page::Mouse => {
            use crate::hypr_settings::{KEYBOARD, MOUSE, Opt, TOUCHPAD};
            let mut opts: Vec<Opt> = [KEYBOARD, MOUSE, TOUCHPAD].concat();
            opts.push(LAYOUTS);
            opts.push(crate::hypr_settings::KB_OPTIONS);
            Task::batch([
                Task::perform(crate::hypr_settings::read(opts), Message::Hypr),
                Task::perform(
                    async {
                        let devices = crate::services::hyprland::pointer_devices().await;
                        // Read behind any speed change still queued, so never stale.
                        let speeds = crate::hypr_settings::kept_device_speeds().await;
                        (devices, speeds)
                    },
                    |(d, sp)| Message::Pointers(d, sp),
                ),
            ])
        }
        Page::Keyboard => {
            use crate::hypr_settings::{KEYBOARD, MOUSE, Opt, TOUCHPAD};
            let mut opts: Vec<Opt> = [KEYBOARD, MOUSE, TOUCHPAD].concat();
            opts.push(LAYOUTS);
            opts.push(crate::hypr_settings::KB_OPTIONS);
            Task::perform(crate::hypr_settings::read(opts), Message::Hypr)
        }
        _ => Task::none(),
    }
}

/// The network changed: the Network page, when shown, reads its connection and hotspot again
/// (another network's IP settings, a hotspot started).
pub fn network_changed(
    st: &State,
    now: &crate::services::network::State,
    before: &crate::services::network::State,
) -> Action {
    let moved = now.link != before.link
        || now.ssid != before.ssid
        || now.hotspot != before.hotspot
        || now.wired.as_ref().map(|w| w.connected) != before.wired.as_ref().map(|w| w.connected);
    if moved && st.page == Page::Network {
        Act::Run(load(Page::Network))
    } else {
        Act::None
    }
}

impl State {
    /// The Wi-Fi networks or nearby devices changed: the lists keep their rows where they
    /// are; found ones join at the end (called by the shell after each report).
    pub fn lists_changed(
        &mut self,
        net: &crate::services::network::State,
        bt: &crate::services::bluetooth::State,
    ) {
        crate::panels::control::keep_order(
            &mut self.wifi_order,
            net.networks.iter().map(|n| n.ssid.as_str()),
        );
        crate::panels::control::keep_order(
            &mut self.nearby_order,
            bt.nearby.iter().map(|d| d.path.as_str()),
        );
    }
}
