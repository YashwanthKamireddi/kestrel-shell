//! What the shell hands its surfaces to see (`panels::cx::Cx`, the Desk's and the bar's
//! models), built from `App` here, where `App` is.

use super::App;
use crate::panels::cx::{Cx, Light};

/// The screen's light as the Desk shows it: the backlight on a laptop, a monitor's over DDC/CI,
/// else the dimming.
fn light(app: &App) -> Light {
    let laptop = app.outputs.iter().any(|o| o.name.starts_with("eDP"));
    match app.brightness.filter(|_| laptop) {
        Some(v) => Light::Backlight(v),
        None => match app.ddc_target() {
            Some(bus) => Light::Monitor(app.ddc_level.get(&bus).copied().unwrap_or(0.5)),
            None => Light::Dim(app.dim),
        },
    }
}

/// The panels' states (writable) and the context (read-only), from the same shell (for the
/// panels' updates as they move onto it).
#[allow(dead_code)]
pub(crate) fn split(app: &mut App) -> (&mut crate::panels::State, Cx<'_>) {
    let screen = screen(app);
    let light = light(app);
    let agents_refused = app.agents_refused();
    let App {
        panels,
        scheme,
        seed,
        config,
        hypr,
        audio,
        bt,
        net,
        connecting,
        device_error,
        media,
        length_unreliable,
        weather,
        tray,
        pods,
        privacy,
        screentime,
        notes,
        power,
        vpn,
        effects,
        effects_seen,
        meters,
        switches,
        pairing,
        net_error,
        paste,
        back,
        coding,
        system,
        keys_on,
        ..
    } = app;
    let cx = Cx {
        scheme: *scheme,
        seed: *seed,
        config,
        hypr,
        audio,
        bt,
        net,
        connecting: connecting.as_ref(),
        device_error: device_error.as_ref(),
        media,
        length_unreliable,
        weather: weather.as_ref(),
        tray,
        pods: pods.as_ref(),
        camera_apps: &privacy.camera,
        screen_apps: &privacy.screen,
        screentime,
        privacy_recent: &privacy.recent,
        notifications: &notes.list,
        screen,
        power,
        vpn,
        effects: effects.as_ref(),
        effects_installed: *effects_seen,
        meters,
        dnd: switches.dnd,
        night_light: switches.night_light,
        caffeine: switches.caffeine,
        game_mode: switches.game_mode,
        light,
        pairing: pairing.as_deref(),
        net_error: net_error.as_ref(),
        paste_stack: &paste.stack,
        back: back.as_ref(),
        agents: &coding.sessions,
        agents_refused,
        system,
        keys_on: *keys_on,
        frame: crate::shell::hang::frame(config, switches.game_mode),
    };
    (panels, cx)
}

/// The context alone, for drawing.
pub(crate) fn of(app: &App) -> (&crate::panels::State, Cx<'_>) {
    let cx = Cx {
        scheme: app.scheme,
        seed: app.seed,
        config: &app.config,
        hypr: &app.hypr,
        audio: &app.audio,
        bt: &app.bt,
        net: &app.net,
        connecting: app.connecting.as_ref(),
        device_error: app.device_error.as_ref(),
        media: &app.media,
        length_unreliable: &app.length_unreliable,
        weather: app.weather.as_ref(),
        tray: &app.tray,
        pods: app.pods.as_ref(),
        camera_apps: &app.privacy.camera,
        screen_apps: &app.privacy.screen,
        screentime: &app.screentime,
        privacy_recent: &app.privacy.recent,
        notifications: &app.notes.list,
        screen: screen(app),
        power: &app.power,
        vpn: &app.vpn,
        effects: app.effects.as_ref(),
        effects_installed: app.effects_seen,
        meters: &app.meters,
        dnd: app.switches.dnd,
        night_light: app.switches.night_light,
        caffeine: app.switches.caffeine,
        game_mode: app.switches.game_mode,
        light: light(app),
        pairing: app.pairing.as_deref(),
        net_error: app.net_error.as_ref(),
        paste_stack: &app.paste.stack,
        back: app.back.as_ref(),
        agents: &app.coding.sessions,
        agents_refused: app.agents_refused(),
        system: &app.system,
        keys_on: app.keys_on,
        frame: app.frame(),
    };
    (&app.panels, cx)
}

/// What the Desk shows (`desk::Model`).
pub(crate) fn desk(app: &App) -> crate::panels::desk::Model<'_> {
    let (panels, cx) = of(app);
    crate::panels::desk::Model {
        cx,
        desk: &panels.desk,
        notes: &panels.notifications,
        player: &panels.media,
        calendar: &panels.calendar,
        now: app.now,
        clocks: &app.clocks,
        way_back: app.way_back(),
        dismissal: app.undo.dismissal(),
        agent_details: &app.coding.details,
        ci: &app.coding.ci,
    }
}

/// What the bar's modules see (`modules::Model`), read once as a bar is built.
pub(crate) fn bar(app: &App) -> crate::modules::Model<'_> {
    let (panels, cx) = of(app);
    crate::modules::Model {
        cx,
        now: app.now,
        unseen: app.notes.unseen,
        osd: app.live_osd(),
        attention: app.attention(),
        flash: app.flash.as_ref(),
        clocks: &app.clocks,
        focusing: app.focusing(),
        way_back: app.way_back(),
        digest: app.return_digest(),
        sleep_told: app.sleep_told,
        paused_since: app.paused_since,
        dictation: &app.dictation.status,
        dictation_level: app.dictation.level,
        dictation_wave: &app.dictation.wave,
        dictation_since: app.dictation.since,
        dictation_shown: app.dictation_shown(),
        updates: &app.updates,
        containers_running: app.containers_running,
        ports: &app.ports,
        net_rate: app.net_rate,
        privacy_on: app.privacy.on,
        privacy_glyphs: &app.privacy.glyphs,
        chips: &app.chips,
        desk: &panels.desk,
        command: &panels.command,
        tray: &panels.tray,
        island_rest: app
            .focused_output()
            .and_then(|id| app.output(id))
            .map_or(0.0, |o| o.island_rest),
    }
}

/// The size of the screen the open panel is on.
fn screen(app: &App) -> Option<kestrel_runtime::Size> {
    let p = app.panel.as_ref()?;
    app.output(p.output).map(|o| o.size)
}
