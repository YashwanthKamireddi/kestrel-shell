# kestrel architecture

kestrel is a desktop shell for Hyprland: bar, panels, notifications, launcher, OSD, wallpaper and
app theming, in one Rust program. This document is the contract for how the code is organised.
New code follows it; code that doesn't is a bug.

## Goals

1. **Fast and quiet.** 0 % CPU when idle, nothing polls unless a feature that needs polling is
   switched on, small memory, start in well under a second.
2. **Stable.** A failing feature turns itself off and says why; the shell keeps running.
3. **Modular.** Every feature is a module that can be switched off. A switched-off module costs
   nothing: no service started, no wakeups, no memory.
4. **Customisable without recompiling.** Layout, modules and theme come from configuration; custom
   widgets and behaviour come from a Lua layer (phase 2).
5. **One design.** Every pixel comes from the component kit and the design tokens
   (`docs/DESIGN.md`).

## Layers

```
┌─────────────────────────────────────────────────────────────────┐
│ User layer        ~/.config/kestrel/   config.toml, init.lua    │  phase 2: Lua
├─────────────────────────────────────────────────────────────────┤
│ Modules           kestrel (bin)        src/modules/*            │  features
├─────────────────────────────────────────────────────────────────┤
│ Shell             kestrel (bin)        src/shell/*              │  surfaces, bar, panels host
├─────────────────────────────────────────────────────────────────┤
│ Component kit     src/ui, src/theme    widgets, tokens, motion  │  on kestrel-ui
├─────────────────────────────────────────────────────────────────┤
│ Services          crates/kestrel-services                       │  no UI
└─────────────────────────────────────────────────────────────────┘
```

Dependencies only point down. `kestrel-services` never imports anything visual;
the kit (`src/ui`, `src/theme`) never imports a service.

`crates/kestrel-scene`: the motion maths (springs, curves, the frame clock, `[motion]` and game
mode), used by the shell through `src/motion.rs`, and the Phase 4 groundwork not yet used by the
shell: a retained layer scene and a render thread that plays committed animations while the
logic thread is busy. No iced, no services, no tokens (the shell passes its `tok::SPRING_*`).

`crates/kestrel-video`: live wallpaper video (docs/LIVE-WALLPAPER.md): containers read in pure
Rust, pictures decoded by the GPU through VA-API (cros-codecs) on a decode thread of their own,
handed out as DMA-BUFs that `kestrel-scene::gpu::dmabuf` imports into EGL without a copy
(animated GIFs: decoded by the CPU through the same player and clock, uploaded as textures). No
UI, no Wayland. The shell plays a video, GIF or shader wallpaper through it:
`kestrel-scene::live` (each screen's wallpaper surface on a thread of its own), `render::Lives` and `app::live` (players,
pause policy, `kestrel wallpaper`); the picker lists Wallpaper Engine's and Lively's libraries
through `services::wallpapers`.

### Services (`crates/kestrel-services`)

System integration: Hyprland (sockets), audio (PulseAudio protocol), NetworkManager, BlueZ, UPower
and power profiles, logind, MPRIS, notifications server, StatusNotifier tray, desktop entries and
icons, weather and scores, updates, system load.

Every service has the same shape:

```rust
pub fn stream(/* config */) -> impl Stream<Item = State>   // full state snapshots, deduplicated
pub async fn command(cmd: Command)                          // actions (if the service has any)
```

- Event-driven: re-read state after a (debounced) change signal. A service that has no change
  signal says so in its doc comment and states its polling interval.
- No helper processes for data. The exceptions are documented where they occur (cliphist,
  checkupdates, hyprsunset, `pw-dump --monitor` for cameras used through PipeWire), and they run only on demand.
- A service only the switched-off modules need is never started (`modules::needs`).
- Parsing is pure and unit-tested.

### Component kit (`src/ui`, `src/theme`)

Design tokens (`theme::tok`: spacing, radii, heights, state alphas, motion; `theme`: colour roles
from the wallpaper, type), motion (springs), and the widgets every screen is built from: `Control`
(the one interactive element, drawn in a `Kind`: Ghost, Tonal, Chosen, Primary, Danger, Bare,
OnAccent), `Slider`, `Reveal`, `section`, `empty_reason`, surface shapes, icons, rows, tiles,
cards. Controls clip their content; nothing can overflow its box. Panels use only these:
`tools/lint/tokens.sh` (in `make check`) fails on new literal radii, paddings, gaps or colour
triples outside the kit (docs/DESIGN.md).

### Shell (`src/shell`)

Per-monitor surfaces (wallpaper, frame strips, space reservations, the bar surface) and the
panel host: one panel at a time grows out of the bar as one shape. The shell knows nothing about
what a panel contains.

### Modules (`src/modules`)

A module is one feature. It owns:

| Part | What |
|---|---|
| `id` | the name used in config (`"workspaces"`, `"media"`, `"weather"`, …) |
| config | its `[modules.<id>]` table, with defaults |
| state + messages | its own `State`, `Message`, `update` |
| subscription | the services it listens to; only built while the module is enabled |
| views | any of: bar item, island item, panel |

The app holds one registry of modules. The bar layout (`[bar] left/center/right`) and the island
(`[island] items`) are lists of module ids; a module not listed and not needed by another module is
not enabled, and its subscription is never created.

### Stability

- Truth over events: a change signal never carries state into the shell. It only means
  "read again", and the service re-reads the whole object from its source, so a dropped or
  reordered signal cannot leave a wrong value on screen.
- Module `update` and `view` run inside a guard: a panic disables that module, logs it, and shows
  a notification; the rest of the shell continues. Every surface's view, measure and commit
  (panels, banners, the pop-up, Settings, the bars, the stills, the prompt's window) runs under
  `guard::surface`: a panic keeps what that surface showed and is reported once. A render
  thread that panics ends alone, takes no more commits, and its host starts the surface again
  (`render::revive`, at most 5 times a minute per kind); a thread that stops draining has its
  queue bounded (`MAX_PENDING` in kestrel-scene's thread.rs) and is ended and restarted.
- GPU resets: contexts are made robust where EGL offers it (`EGL_EXT_create_context_robustness`,
  lose-context-on-reset, as KWin); each GPU frame checks `glGetGraphicsResetStatus`, and a reset
  sends every surface to the CPU while a new root context is made, then back to the GPU.
- No `unwrap()`/`expect()` on anything that can fail at runtime. Errors are values; services log
  and retry with backoff.
- Every service stream runs under `stream::forever`, a small supervisor with a stable name per
  service: more than 5 failures in 60 s and it is marked failed and tried every 2 minutes
  instead of spinning. Its state, restarts and last error are in `services::health`, printed by
  `kestrel health`.
- The process runs under systemd (`Restart=on-failure`) with a watchdog: the update loop pings
  every 10 s (`src/watchdog.rs`); a freeze of 20 s ends it and systemd starts it again.
- What must never die lives apart (Phase 3): the system prompts (polkit passwords, Wi-Fi
  secrets, Bluetooth pairing) are `kestrel prompt` (`src/prompt.rs`, kestrel-prompt.service),
  showing the same `panels::auth` component in a window of its own; the shell registers those
  agents only when `KESTREL_SEPARATE_PROMPTS` is unset (the rig). The lock screen is
  `kestrel lock` (`src/lock/`, docs/LOCK.md): a process of its own on ext-session-lock-v1 (the
  compositor keeps the session locked if it dies) with PAM, started by the idle manager on
  session lock. The idle manager is hypridle today; kestrel's own, `kestrel idle` (`src/idle/`,
  kestrel-idle.service, docs/IDLE.md), is built and unit-tested but not switched to yet: it
  starts the lock as a transient unit of its own, never as its child. Night light (hyprsunset)
  runs as a transient user service of its own (`services::systemd::run_service`), never as
  kestrel's child.
- Talk, don't spawn (Phase 4): services are reached through their own APIs. Hyprland's
  sockets (and hyprsunset's), D-Bus (systemd, dconf, fwupd, logind, UDisks…), PipeWire
  (`services::pipewire`), the PulseAudio protocol (sounds through the sample cache, the
  microphone test), Wayland data-control (clipboard watch, set and history:
  `services::clipboard`, `services::clips`), libalpm (`services::pacman`), fontconfig,
  i2c (DDC/CI), files by their freedesktop rules (`services::xdg`, `services::open`,
  `services::gsettings`). Programs are still started where starting one is the point: the
  user's own scripts and template hooks, pkexec for an admin change the user makes, the VPN
  tools that have no other interface, apps.

### Performance rules

- Measured, not assumed: `KESTREL_TRACE=1` logs every present, damage and frame cost; claims
  about speed or memory come with a number.
- A panel shows complete on its first frame: no loading sweeps, no fade-ins; data a panel needs
  is kept or read before it opens.
- Hyprland requests that must land with a frame (blur region) ride that frame's commit.
- Memory: every cache has a bound in bytes (or a small count), never "for the session";
  what comes from outside is kept at the size it is drawn (a notification's pixels at
  `IMAGE_MAX`). Under memory pressure (systemd's protocol, `services::pressure`) caches keep
  only what is on screen and free memory goes back to the system (`malloc_trim`), as
  systemd's own daemons do. glibc is held to two arenas and a fixed mmap threshold
  (`main.rs`, `memory_policy`).

- Views are built once per turn of the loop, not per message (Zed GPUI's invalidator): `update`
  only changes state and marks what it touched (`App::dirty`, by kind of surface: `Touched`);
  `sync` (`Application::on_sync`) then builds and commits only the views marked. A surface's
  own view state (hover, press, focus, scroll) marks that surface alone, and only when it
  really changed (`Ui::pointer_move` says so): a pointer moving over nothing builds nothing.
  An unknown or new message touches everything, so no view goes stale by being forgotten;
  frequent ones narrow it (`Second`, `System`, a window retitled in `Hypr`).
- Animation ticks follow the compositor's frame callbacks; nothing animates while idle.
- Motion runs on each surface's render thread, stepped by that surface's frame callbacks
  (`kestrel-scene`'s `next_frame`) to the time the frame will be shown (`pace::Pacer`), never by
  a timer on the UI thread (a timer drifts against vsync). The render thread takes what was
  committed after the frame's go-ahead, right before drawing. The UI thread only sends targets;
  a value that follows a live source (the visualiser's bars) is a `Driver` the render thread
  steps itself. Known exception: the wallpaper's cross-fade sets the compositor's opacity from
  an 8 ms timer for its one second (`App::wallpaper_fade_frame`); moving it onto the still
  surface's frame callbacks is open.
- No polling for something that announces itself: deadlines are one wake at the earliest
  (`subs::at`), a process's end is its pidfd, devices and the icon and application folders
  are inotify (`services::stale`), Hyprland is its event socket
  (a burst read once, 8 ms after its first event).
- Static surfaces (wallpaper, frame) skip redraws (`redraw_key`); surfaces are never resized per
  frame.
- Image handles are created once and stored, never in `view`.
- Large decodes (wallpaper) happen once, at display size, off the UI thread.

## Configuration

`~/.config/kestrel/config.toml` (layout, modules, theme): every key optional, unknown keys
ignored. `~/.config/kestrel/init.lua` (`src/lua.rs`) sets the bar layout on top of it and defines
widgets: named bar items whose `update` returns text and an icon, with an optional `click`;
handlers for shell events (`kestrel.on`: workspace, window, notification, media, device,
power, battery, wallpaper), sent only when the thing really changes; moments in the island
(`kestrel.island{}`); and the live wallpaper's commands (`kestrel.wallpaper.pause/play/toggle`,
and `status()`, read from the state the shell last published, never by asking the UI thread).

In `config.toml`, `[bar] groups = [["privacy", "status", "power"]]` decides which neighbouring
modules share a pill, and `[modules.<id>]` adds mouse actions to a module (`right`, `middle`,
`scroll_up`, `scroll_down`: a command, or `kestrel:<command>` for kestrel's own); they fill
buttons the module does not use. A mistake in the file keeps the running settings and is
reported once with its line.

Plugins are folders in `~/.config/kestrel/plugins/<id>/`: a `plugin.toml` (name, description,
`main` script, default `[settings]`) and its Lua script, which gets the same `kestrel` API with
its own globals and its settings as `config` (defaults overridden by `[plugins.<id>]` in
config.toml; `enabled = false` turns one off). They load after init.lua; a failing plugin is
reported by name and the rest still load; editing a plugin or its settings reloads them.

App theming goes further with templates: every `~/.config/kestrel/templates/*.toml`
(`input`, `output`, optional `hook`) is filled in (`{{accent}}`, `{{ink.rgb}}`, `{{wallpaper}}`, …)
when the colours change, and its hook runs when the output changed.

Both files are watched (the directory, since editors replace files) and apply on save:
config changes rebuild only what they touch (surfaces when the frame changes, the wallpaper when
its path changes). The script runs on its own thread with its own Lua state; every call has a
1 s instruction budget, `kestrel.read` commands a 2 s limit, and errors come back as a
notification (once per failing widget). A panic on that thread ends the Lua layer only.

## Quality gate

`make check` = `cargo fmt --check` + design-kit lint + `cargo clippy --all-targets -- -D warnings`
+ `cargo test`. `make install` = check, one release build, package that binary, install, restart.
Nothing is installed that fails it. GUI changes are tested in the rig (`tools/rig/rig.sh`) first.

## Decisions

- 2026-11-12: Rust + iced 0.14 on MalpenZibo's `iced_layershell` (vendored, with the kestrel patches
  listed in vendor/README.md), tiny-skia CPU renderer.
- 2026-11-12: one process with per-module crash guards (not one process per applet).
- 2026-11-12: customisation = config + Lua layer (not WASM plugins, not QML).
- 2026-11-13: the bar surface is only the bar's strip (+ room for the frame's corners); panels,
  toasts and pop-ups draw on a separate full-output overlay surface (Noctalia: every panel its
  own surface). Both are created once and never resized. The bar's motion (visualiser,
  workspaces) repaints a strip, and the idle overlay repaints nothing.
- 2026-11-13: the shell asks the compositor for things as typed actions
  (`services::compositor::Action`: focus workspace / window, cycle, exec); the Hyprland backend
  turns them into its Lua dispatchers. Another compositor is one new backend there.
- 2026-11-13: colours from the wallpaper the Material You way (material-colors, a port of
  Google's material-color-utilities): Celebi quantizer + score pick the source colour, a
  Material 3 Vibrant dark scheme (spec 2025) gives the roles; the base stays true black.
- 2026-11-15: stay on iced with the CPU renderer (measured: 0 % idle, frames 0.1–10 ms, panel
  on screen 12 ms idle / 22 ms at 92 % CPU); no GPUI or bare-metal rewrite. A GPU renderer stays
  possible later as a backend change (panels are written against iced, not tiny-skia).
- 2026-11-15: one design kit, enforced by a lint ratchet (docs/DESIGN.md).
- 2026-11-22: no toolkit. iced and the vendored iced_layershell, iced_tiny_skia and softbuffer
  are gone: `crates/kestrel-runtime` owns the Wayland connection (layer surfaces, windows,
  session lock surfaces, keyboard, pointer, outputs) and runs the app's update loop with its
  tasks and subscriptions on tokio; every surface is drawn by kestrel-scene from kestrel-ui
  views or still pictures.

## The core after Phase 2 (2026-11-16)

`src/app/` holds the shell's state and its flow, one concern per file:

| File | Owns |
|---|---|
| `mod.rs` | the types (`App`, `Message`, `Output`, `Panel`…), boot, `view`, `redraw_key` |
| `surfaces.rs` | each output's surfaces, input regions and keyboard, the panel's own surface |
| `panel_flow.rs` | opening, switching and closing panels and Settings |
| `alerts.rs` | notifications, kestrel's own entries, the island card, OSD, flashes, expiry |
| `clocks.rs` | the timer, stopwatch and alarms: asked for, kept, rung (their arithmetic is `src/clocks.rs`) |
| `wallpaper.rs` | reading, caching and handing back the wallpaper |
| `frames.rs` | whether the visualiser shows and dances (its bars move on the render thread: `render::vis`) |
| `commands.rs` | IPC commands and game mode |
| `system.rs` | readings turned into what is shown: colours, schedules, privacy, audio, DDC |
| `power_source.rs` | power by source: each source's power mode and brightness, power saver at a charge |
| `reload.rs` | applying a changed config.toml or init.lua |
| `listen.rs` | the subscriptions (every service under `stream::forever`) |
| `dispatch.rs` + `dispatch/` | every message routed to its domain: services, agents, outputs, panels, config (the router's match has no wildcard, so the compiler catches an unrouted message) |

Geometry that is both drawn and clicked has one source (e.g. `shell::bar::card_rect`).
