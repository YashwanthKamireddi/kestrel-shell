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
│ User layer        ~/.config/kestrel/   config.toml, init.lua    │
├─────────────────────────────────────────────────────────────────┤
│ The shell         kestrel (bin)        src/: app, render, lock, │  state, update, drawing
│                                        ipc, mcp                 │  threads, the socket
├─────────────────────────────────────────────────────────────────┤
│ Surfaces          crates/kestrel-surfaces  panels, modules,     │  each sees its model,
│                                        shell (bar, frame)       │  sends its message
├─────────────────────────────────────────────────────────────────┤
│ Component kit     crates/kestrel-kit   widgets, tokens          │  on kestrel-ui, scene
├─────────────────────────────────────────────────────────────────┤
│ Lua               crates/kestrel-lua   init.lua, plugins        │
├─────────────────────────────────────────────────────────────────┤
│ API               crates/kestrel-api   commands, reads, events, │  the surfaces' names
├─────────────────────────────────────────────────────────────────┤
│ Config            crates/kestrel-config  config, state, disk,   │
│                                        the formats the kit uses │
├─────────────────────────────────────────────────────────────────┤
│ Guard             crates/kestrel-guard  fault isolation, hangs  │
├─────────────────────────────────────────────────────────────────┤
│ Icons             crates/kestrel-icons  the icon font's names   │  plain data
├─────────────────────────────────────────────────────────────────┤
│ Services          crates/kestrel-services                       │  no UI
└─────────────────────────────────────────────────────────────────┘

Under the kit nothing draws: lua, api, config, guard and icons build without the renderer or
the video decoder (`cargo tree -p kestrel-api -e normal | grep kestrel-scene` finds nothing;
STRUCTURE-AUDIT 2026-12-17 #6). The frames' latency watch is the shell's (`src/latency.rs`).
```

A layer below never calls one above: what it needs of one is handed to it at start
(`config::set_action_check`, `api::event::set_lua`, `lua::set_builtin`) or built for it by the
shell (`app::cx`: `Cx`, the Desk's and the bar's models; `App::bar_view`: the bar's `Chrome`).

Dependencies only point down. `kestrel-services` never imports anything visual;
the kit (`crates/kestrel-kit`) never imports the shell: its views are generic over the message
a surface sends (`View<M>`, as iced's widgets are), and the shell names them for its own
(`crates/kestrel-surfaces/src/ui.rs`).

`crates/kestrel-scene`: a retained layer scene and a render thread per surface that draws what
the logic thread commits, at once (no motion anywhere: a call 2026-12-14), and steps the
drivers that follow a live source (the visualiser's bars). No services, no tokens.

`crates/kestrel-video`: live wallpaper video (docs/LIVE-WALLPAPER.md): containers read in pure
Rust, pictures decoded by the GPU through VA-API (cros-codecs) on a decode thread of their own,
handed out as DMA-BUFs that `kestrel-scene::gpu::dmabuf` imports into EGL without a copy
(animated GIFs: decoded by the CPU through the same player and clock, uploaded as textures). No
UI, no Wayland. The shell plays a video, GIF or shader wallpaper through it:
`kestrel-scene::live` (each screen's wallpaper surface on a thread of its own), `render::Lives` and `app::live` (players,
pause policy, `kestrel wallpaper`); the picker lists Wallpaper Engine's and Lively's libraries
through `services::wallpapers`.

### Services (`crates/kestrel-services`)

System integration: Hyprland (sockets), audio (PipeWire), NetworkManager, BlueZ, UPower
and power profiles, logind, MPRIS, notifications server, StatusNotifier tray, desktop entries and
icons, weather and scores, updates, system load.

Every service has the same shape:

```rust
pub fn stream(/* config */) -> impl Stream<Item = State>   // full state snapshots, deduplicated
pub async fn command(cmd: Command)                          // actions (if the service has any)
```

- Event-driven: re-read state after a (debounced) change signal. A service that has no change
  signal says so in its doc comment and states its polling interval.
- No helper processes for data. The exceptions are documented where they occur (checkupdates,
  `pw-dump --monitor` for cameras used through PipeWire), and they run only on demand.
- A service only the switched-off modules need is never started (`modules::needs`).
- Parsing is pure and unit-tested.

### Component kit (`crates/kestrel-kit`: `ui`, `theme`)

Design tokens (`theme::tok`: spacing, radii, heights, state alphas, how long things stay;
`theme`: colour roles from the wallpaper, type), and the widgets every screen is built from: `Control`
(the one interactive element, drawn in a `Kind`: Ghost, Tonal, Chosen, Primary, Danger, Bare,
OnAccent), `Slider`, `Reveal`, `section`, `empty_reason`, surface shapes, icons, rows, tiles,
cards. Controls clip their content; nothing can overflow its box. Panels use only these:
`tools/lint/tokens.sh` (in `make check`) fails on new literal radii, paddings, gaps or colour
triples outside the kit (docs/DESIGN.md).

### Shell (`crates/kestrel-surfaces/src/shell`)

Per-monitor surfaces (wallpaper, frame strips, space reservations, the bar surface) and the
panel host: one panel at a time, under the bar. The shell knows nothing about what a panel
contains.

### Modules (`crates/kestrel-surfaces/src/modules`)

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
  (or a surface the GPU cannot draw, or one failing three frames in a row) ends the process with
  the error (`gpu::fatal`), so systemd starts it again on a fresh GPU state. Nothing falls back
  to drawing on the CPU (a call, 2026-12-05).
- No `unwrap()`/`expect()` on anything that can fail at runtime. Errors are values; services log
  and retry with backoff.
- Every service stream runs under `stream::forever`, a small supervisor with a stable name per
  service: more than 5 failures in 60 s and it is marked failed and tried every 2 minutes
  instead of spinning. Its state, restarts and last error are in `services::health`, printed by
  `kestrel health`.
- The process runs under systemd (`Restart=on-failure`) with a watchdog: the update loop pings
  every 5 s (`src/watchdog.rs`), and holds the ping back while a render thread owes its surface
  a frame and has made no progress for 5 s (`kestrel_scene::stuck`, named in the journal); 20 s
  without one ends it and systemd starts it again. The lock (while it locks or shows), the
  tray, the idle manager and the tint ping from their own loops the same way.
- What must never die lives apart (Phase 3): the system prompts (polkit passwords, Wi-Fi
  secrets, Bluetooth pairing) are `kestrel prompt` (`src/prompt.rs`, kestrel-prompt.service),
  showing the same `panels::auth` component in a window of its own; the shell registers those
  agents only when `KESTREL_SEPARATE_PROMPTS` is unset (the rig). AI agents' tool calls to
  approve (`panels::approve`) reach it on its own socket (`kestrel-prompt.sock`,
  `ipc::approvals`), never through the shell, and so does `kestrel agent answer`, the only way
  the card takes the keyboard (`approve::Grant`). The lock screen is
  `kestrel lock` (`src/lock/`, docs/LOCK.md): a process of its own on ext-session-lock-v1 (the
  compositor keeps the session locked if it dies) with PAM, started by the idle manager on
  session lock. The idle manager is kestrel's own, `kestrel idle` (`src/idle/`,
  kestrel-idle.service, docs/IDLE.md; hypridle is off): it starts the lock as a transient unit
  of its own, never as its child. The screen's tint (night
  light, dim) is `kestrel tint` (`src/tint.rs`, `services::ctm`): it holds Hyprland's colour
  matrix over hyprland-ctm-control-v1, which Hyprland resets when its holder goes, so it runs
  as a transient user service of its own (kestrel-tint.service, `Type=dbus`,
  `services::systemd::run_bus_service`), never as kestrel's child, and takes new values on
  the session bus (`dev.kestrel.Tint`).
- AI agents reach the desktop through `kestrel q` and `kestrel mcp` (`src/mcp.rs`, an MCP
  server on stdio, one unprivileged process per agent). Neither holds state or decides
  anything: both ask the shell over its socket (`q …`, `mcp <tool> <json>`; the caller known from the socket's SO_PEERCRED, its agent as its parent, never from what it writes), and
  the shell's `app::query` answers from its own state, enforces the policy (refused while
  locked or shared, private reads only as `[agents]` allows, a consequential tool only after
  the user's yes on the prompt process's card, once or for that agent's session) and writes
  the audit log. Its tool table (`app::query::TOOLS`) is the one list `kestrel mcp` offers.
- Talk, don't spawn (Phase 4): services are reached through their own APIs. Hyprland's
  sockets and Wayland protocols (hyprland-ctm-control for the tint), D-Bus (systemd, dconf,
  fwupd, logind, UDisks…), PipeWire (`services::pipewire`: cameras, screen shares,
  WirePlumber's settings; `services::audio`: outputs, microphones, apps, cards, volumes
  through routes and node `Props`, defaults through WirePlumber's `default` metadata, event
  sounds and the microphone test as PipeWire streams; `services::meters` and
  `services::level`: capture streams; no libpulse), Wayland data-control (clipboard watch, set and history:
  `services::clipboard`, `services::clips`), pacman's databases (`services::pacman`), fontconfig,
  i2c (DDC/CI), files by their freedesktop rules (`services::xdg`, `services::open`,
  `services::gsettings`). Programs are still started where starting one is the point: the
  user's own scripts and template hooks, pkexec for an admin change the user makes, the VPN
  tools that have no other interface, apps.

### Performance rules

- Measured, not assumed: `KESTREL_TRACE=1` logs every present, damage and frame cost; claims
  about speed or memory come with a number.
- A panel shows complete on its first frame: no loading sweeps, no fade-ins; data a panel needs
  is kept or read before it opens.
- A panel opening makes only its surface: the render thread of a surface let go is kept, parked
  with no wakeups, for the next one (one at most, with its font system and raised priority:
  `kestrel_scene::spawn`); the GPU's contexts and glyph atlases are kept in its pool
  (`gpu::KEPT`); each label is shaped once for every thread (`text::SHAPES`, bounded); a
  surface the GPU draws never makes shared-memory buffers. Memory pressure lets the kept
  thread and the shapes go.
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
- No motion (a call 2026-12-14): every change is drawn at once, on the next frame. A render
  thread draws only when a commit changed something, or while a driver is on its way; it
  takes what was committed after the frame's go-ahead, right before drawing. A value that
  follows a live source (the visualiser's bars) is a `Driver` the render thread steps itself,
  to the time the frame will be shown (`pace::Pacer`), never by a timer on the UI thread.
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
ignored. Every table is read through the one typed `config::Config`, Hyprland's too (`[hyprland]`
an open table, as Hyprland's option tree is; `[[shortcuts]]`, `[[window_rules]]`, `[[devices]]`,
`[plugins.<id>]`), so a mistake anywhere is said with its line. (Settings also reads the file as
plain TOML, to show what each row has written.) `~/.config/kestrel/init.lua` (`crates/kestrel-lua`) sets the bar layout on top of it and defines
widgets: named bar items whose `update` returns text and an icon, with an optional `click`;
handlers for shell events (`kestrel.on`: workspace, window, notification, media, device,
power, battery, wallpaper), sent only when the thing really changes; moments in the island
(`kestrel.island{}`); and the live wallpaper's commands (`kestrel.wallpaper.pause/play/toggle`,
and `status()`, read from the state the shell last published, never by asking the UI thread).

In `config.toml`, `[bar] groups = [["privacy", "status", "power"]]` decides which neighbouring
modules share a pill, and `[modules.<id>]` adds mouse actions to a module (`right`, `middle`,
`scroll_up`, `scroll_down`: a command, or `kestrel:<command>` for kestrel's own); they fill
buttons the module does not use. A wrong value in one key applies everything else, keeps that
key's last good value (never its default) and is said with its line in one notification for the
save (`config/parse.rs`: the error's place in the text names the key; an array is one key
whole); a file that is not TOML keeps the running settings whole, said the same way.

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
  own surface). Both are created once and never resized. A change in the bar (the
  visualiser, the workspaces) repaints a strip, and the idle overlay repaints nothing.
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
| `clocks.rs` | the timer, stopwatch, alarms and focus session: asked for, kept, rung (their arithmetic is `src/clocks.rs`) |
| `markup.rs` | the screenshot editor: a picture opened in it, its pointer (a move while drawing only appends a point to its `kestrel_scene::ink::Ink`) and keys, its export |
| `wallpaper.rs` | reading, caching and handing back the wallpaper |
| `frames.rs` | whether the visualiser shows and dances (its bars move on the render thread: `render::vis`) |
| `commands.rs` | commands carried out (`App::command`, no wildcard arm) and game mode |
| `system.rs` | readings turned into what is shown: colours, schedules, privacy, audio, DDC |
| `power_source.rs` | power by source: each source's power mode and brightness, power saver at a charge |
| `reload.rs` | applying a changed config.toml or init.lua |
| `listen.rs` | the subscriptions (every service under `stream::forever`) |
| `dispatch.rs` + `dispatch/` | every message routed to its domain: services, agents, outputs, panels, config (the router's match has no wildcard, so the compiler catches an unrouted message) |

Geometry that is both drawn and clicked has one source (e.g. `shell::bar::card_rect`).

Commands have one reader: `crates/kestrel-api` (`api::parse`) turns a line from the socket, a `kestrel:`
mouse action (checked when config.toml is read) or one of the shell's own buttons into a typed
`api::Request`. The socket's task reads each line there and answers a wrong one
`error: <why> (one of …)` at once; a command goes to the app as `Message::Command`, a question
(`q`, `mcp`, `dmenu`, `share-pick`, `wallpaper`) as `Message::Asked` with its number. The shell's
own buttons hold typed `api::Command`s; only text that is text (a `kestrel:` mouse action, a line
typed in the launcher) goes through `api::parse` as a line.

The registry (docs/research/EXTENSIBILITY-2026-12-14.md, gaps 1, 2 and 6) also holds the reads
(`api::Query`: each with its fields in a fixed order, its level and effect; `kestrel q`, MCP's
`query`, Lua's `kestrel.query` and subscribers' snapshots all read it, and every row is built
from its field list) and the events (`api::Event`, sent at one place, `api::emit`, and made only
when a Lua handler or a subscriber listens: one atomic load otherwise). `kestrel subscribe`
(`ipc::stream_out`, `api::event::Hub`) sends a topic's rows, then its events and its rows again
after a turn that changed them (`App::publish`), each subscriber with a bounded queue (256) and
coalesced bursts. `kestrel --api-info` prints the registry; `tests/api/level_N.json` saves each
level, and a test fails when something a saved level has goes or changes type.
