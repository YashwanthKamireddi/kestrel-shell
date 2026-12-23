//! Opening Settings and reading what each page shows (off the UI thread).

#![deny(clippy::disallowed_methods)]

use super::*;

/// config.toml as it is on disk (module options are read from it) and the installed plugins,
/// read by the disk writer: off the UI thread, and after any change to the file queued before.
/// A file that can't be read or doesn't parse is said (its line and what is wrong): read as an
/// empty table, one typo showed every option at its default as if set so (QA 2026-12-05). No
/// file yet is an empty one: every option at its default, truly.
pub(super) fn read_doc() -> Task<Message> {
    Task::perform(
        crate::disk::run(|| {
            let path = config::path();
            let text = match std::fs::read_to_string(&path) {
                Ok(t) => t,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(e) => return Err(format!("config.toml can't be read: {e}")),
            };
            // Said as the shell says it (`config::check`: one wording for every path).
            let doc: toml::Table = text.parse().map_err(|_: toml::de::Error| {
                crate::config::check("config.toml", &text)
                    .0
                    .into_iter()
                    .next()
                    .unwrap_or_else(|| "config.toml does not read as TOML".into())
            })?;
            Ok((doc, crate::lua::installed()))
        }),
        |r| {
            Message::Doc(
                r.unwrap_or_else(
                    || Err("config.toml was not read: the disk writer stopped".into()),
                ),
            )
        },
    )
}

/// Hyprland's binds and the shortcuts kept in config.toml, read once `change` is done: a
/// shortcut's live change (its file change already queued on the disk writer, which the
/// shortcuts' read waits behind), or nothing when the page is opened.
pub(super) fn read_binds(
    change: impl Future<Output = Result<(), String>> + Send + 'static,
) -> Task<Message> {
    // Read back after the change either way (a refused one shows the shortcuts as they are),
    // and a refusal said.
    super::said("Shortcut not changed", change).chain(Task::perform(
        async move {
            futures::join!(
                crate::services::hyprland::binds(),
                crate::hypr_settings::kept_shortcuts()
            )
        },
        |(binds, kept)| {
            // Settings' list stays as it was when Hyprland does not answer (said in the log).
            let binds = binds.unwrap_or_else(|why| {
                log::warn!("settings: {why}");
                Vec::new()
            });
            Message::Binds(binds, kept)
        },
    ))
}

pub fn open(st: &mut State, cx: &Cx<'_>) -> Action {
    // Each open starts fresh: no search left from last time.
    st.shut(|r| matches!(r, Route::Search(_)));
    st.city = cx.config.weather_city.clone().unwrap_or_default();
    // Only what the page shown needs is read: an open never pays for a page not shown. Every
    // page's data read at the first open (each page's own reads, its icons decoded, all at
    // once) held the first frame to 134 ms (the QA audit, 2026-12-15); each page reads its own
    // when chosen, and what was read stays for the next visit.
    // The search takes the keyboard at the window's first frame (`render::Windows::sync`).
    Act::Run(Task::batch([read_doc(), load(st.page())]))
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
    // Its page stays; what was open over it (a list, a card dragged, a name typed) goes.
    let page = st.page();
    st.seed(page);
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

/// `read` on the blocking pool, its answer the page's message (`then`). A panic in it is said
/// on the page as a failure (`Message::Done`), never read as an empty page: each read's
/// `.unwrap_or_default()` showed a page of nothing, unsaid (QA 2026-12-05).
fn read_page<T: Send + 'static>(
    what: &'static str,
    read: impl FnOnce() -> T + Send + 'static,
    then: impl FnOnce(T) -> Message + Send + 'static,
) -> Task<Message> {
    Task::perform(super::super::blocking(what, read), |r| match r {
        Ok(v) => then(v),
        Err(why) => Message::Done(Err(why)),
    })
}

/// What a system page shows, read fresh when it opens (off the UI thread).
pub(super) fn load(p: Page) -> Task<Message> {
    match p {
        Page::About => read_page(
            "Reading about this computer",
            || {
                (
                    crate::services::about::read_all(),
                    crate::services::power::health(),
                )
            },
            |(a, h)| Message::About(a, h),
        ),
        Page::DateTime => Task::batch([
            Task::perform(crate::services::timedate::read(), Message::Time),
            read_page(
                "Reading the regions",
                || {
                    (
                        crate::services::region::supported(),
                        crate::services::region::current(),
                    )
                },
                |(r, now)| Message::Regions(r, now),
            ),
        ]),
        Page::Power => Task::batch([
            Task::perform(crate::services::power::lid(), Message::Lid),
            Task::perform(crate::services::power::low_battery(), |l| {
                Message::LowBattery(l)
            }),
            read_page(
                "Reading the battery's charging modes",
                crate::services::power::charging,
                Message::Power,
            ),
        ]),
        Page::Account => read_page(
            "Reading the account",
            || {
                // The account picture read and decoded here, off the UI thread: the page
                // draws it once the account is in (it was read from disk while drawing,
                // 13.5 ms of waiting on the UI thread).
                if let Some(face) = super::face_path().filter(|p| p.exists()) {
                    let _ = crate::ui::rounded_file(&face, FACE, FACE, FACE / 2.0);
                }
                crate::services::about::account()
            },
            Message::Account,
        ),
        Page::Storage => Task::perform(crate::services::disks::list(), Message::Volumes),
        Page::ScreenTime => read_page("Reading screen time", week, Message::UsageWeek),
        Page::Privacy => read_page(
            "Reading the privacy settings",
            || {
                use crate::services::gsettings as g;
                const P: &str = "org.gnome.desktop.privacy";
                // Unset keys are GNOME's own defaults (remember, kept for ever).
                (
                    g::get_bool(P, "remember-recent-files").unwrap_or(true),
                    g::get_i64(P, "recent-files-max-age")
                        .and_then(|v| i32::try_from(v).ok())
                        .unwrap_or(-1),
                )
            },
            |(r, d)| Message::Privacy(r, d),
        ),
        Page::Appearance => read_page(
            "Reading the fonts and pointers",
            || {
                let (fonts, monos) = crate::look::fonts();
                let get = |k: &str| {
                    crate::services::gsettings::get_string("org.gnome.desktop.interface", k)
                        .unwrap_or_default()
                };
                let fonts_why = [fonts.as_ref().err(), monos.as_ref().err()].map(|w| w.cloned());
                LookLists {
                    fonts: fonts.unwrap_or_default(),
                    monos: monos.unwrap_or_default(),
                    fonts_why,
                    cursors: crate::look::cursor_themes(),
                    cursor_now: get("cursor-theme"),
                    font_now: font_pair(&get("font-name")),
                    mono_now: font_pair(&get("monospace-font-name")),
                }
            },
            Message::Look,
        ),
        Page::Network => Task::perform(
            async {
                tokio::join!(
                    crate::services::network::primary(),
                    crate::services::network::hotspot()
                )
            },
            |(p, h)| Message::NetRead(p, h),
        ),
        Page::Updates => Task::perform(crate::services::updates::list(), Message::Updates),
        Page::Agents => read_page(
            "Reading the Claude Code folders",
            crate::agent_setup::all,
            Message::AgentFolders,
        ),
        Page::Apps => Task::batch([
            read_page(
                "Reading the startup apps",
                || {
                    let (list, apps) = (
                        crate::services::autostart::list(),
                        crate::services::apps::load(),
                    );
                    // The icons the page and its app list draw, prepared here.
                    warm_icons(list.iter().map(|e| e.icon.as_str()));
                    warm_icons(apps.iter().map(|a| a.icon.as_str()));
                    (list, apps)
                },
                |(l, a)| Message::Startup(l, a),
            ),
            read_page(
                "Reading the terminals and editors",
                || {
                    let apps = crate::services::apps::load();
                    (
                        crate::services::defaults::terminal(),
                        crate::services::defaults::terminals(&apps),
                        crate::services::defaults::editors(),
                    )
                },
                |(t, ts, es)| Message::Terminals(t, ts, es),
            ),
            read_page(
                "Reading the default apps",
                || {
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
                },
                |(a, n)| Message::Defaults(a, n),
            ),
        ]),
        Page::Displays => Task::perform(crate::services::displays::read(), Message::Displays),
        Page::Shortcuts => read_binds(async { Ok(()) }),
        Page::Access => Task::batch([
            Task::perform(crate::services::audio::mono(), Message::Mono),
            Task::perform(crate::hypr_settings::text_scale(), Message::TextScaleRead),
            Task::perform(
                crate::hypr_settings::read(crate::hypr_settings::ACCESS.to_vec()),
                Message::Hypr,
            ),
        ]),
        Page::Windows => {
            use crate::hypr_settings::WINDOWS;
            Task::batch([
                Task::perform(crate::hypr_settings::read(WINDOWS.to_vec()), Message::Hypr),
                Task::perform(
                    async {
                        // Read behind any rule change still queued, so never stale.
                        let rules = crate::hypr_settings::kept_window_rules().await;
                        super::super::blocking("Reading the window rules", move || {
                            // Their icons prepared here, off the UI thread, before the page
                            // shows them.
                            for r in &rules {
                                crate::ui::core::warm_app_icon(&r.class, super::RULE_ICON);
                            }
                            (rules, crate::services::apps::load())
                        })
                        .await
                    },
                    |r| match r {
                        Ok((r, a)) => Message::Rules(r, a),
                        Err(why) => Message::Done(Err(why)),
                    },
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
    if moved && st.page() == Page::Network {
        Act::Run(load(Page::Network))
    } else {
        Act::None
    }
}

impl State {
    /// The Wi-Fi networks or nearby devices changed. Settings lists neither since 2026-12-15
    /// (their one home is the Desk's pages, which keep their own order): nothing to keep. It
    /// stays only for its caller in src/panels/mod.rs (a file being changed by other work), and
    /// goes with that call.
    pub fn lists_changed(
        &mut self,
        _net: &crate::services::network::State,
        _bt: &crate::services::bluetooth::State,
    ) {
    }
}
