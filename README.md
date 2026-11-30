<h1 align="center">kestrel</h1>

<p align="center"><b>A desktop shell written in Rust, from the Wayland socket to the GPU.</b></p>

<img src="docs/media/hero.avif" alt="kestrel on Hyprland: a live wallpaper, the music panel, and the whole desktop re-theming to a new wallpaper" width="100%">

kestrel is the bar, panels, launcher, notifications, lock screen, system prompts, file picker,
settings and live wallpaper of a Hyprland session, in one program. It stands in for waybar, a
launcher, a notification daemon, hyprlock, a polkit agent, mpvpaper and matugen. It uses no GUI
toolkit: the Wayland client, the UI layer, the renderer and the system integrations are its own
four crates.

<a href="docs/media/kestrel-showcase.mp4"><img src="docs/media/apps.webp" alt="Spotify, btop and Zed in the wallpaper's colours. Click for the one-minute video" width="100%"></a>

<p align="center"><sub>One minute on a real desktop with real apps, recorded live at 60 fps (<a href="docs/media/kestrel-showcase.mp4">video, with sound</a>).</sub></p>

<table>
  <tr>
    <td width="33%"><img src="docs/screenshots/control.webp" alt="Control centre"><br><sub><b>Control centre</b></sub></td>
    <td width="33%"><img src="docs/screenshots/media.webp" alt="Music"><br><sub><b>Music</b></sub></td>
    <td width="33%"><img src="docs/screenshots/notifications.webp" alt="Notifications"><br><sub><b>Notifications</b></sub></td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/launcher.webp" alt="Launcher"><br><sub><b>Launcher</b></sub></td>
    <td><img src="docs/screenshots/files.webp" alt="File picker"><br><sub><b>File picker</b></sub></td>
    <td><img src="docs/screenshots/capture.webp" alt="Capture"><br><sub><b>Capture</b></sub></td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/weather.webp" alt="Weather"><br><sub><b>Weather</b></sub></td>
    <td><img src="docs/screenshots/calendar.webp" alt="Calendar"><br><sub><b>Calendar</b></sub></td>
    <td><img src="docs/screenshots/emoji.webp" alt="Emoji"><br><sub><b>Emoji</b></sub></td>
  </tr>
</table>

## What is different

- **Live wallpapers decoded on the GPU inside the shell.** No mpv, ffmpeg or helper process:
  VA-API decodes H.264, HEVC, VP8, VP9 and AV1 straight into DMA-BUFs that the shell's own GL
  thread draws, so no picture is copied by the CPU. 10- and 12-bit, 4:2:0 to 4:4:4. Wallpaper
  Engine and Lively video wallpapers, plain video files, GIFs and Shadertoy shaders all play.
  ([LIVE-WALLPAPER.md](docs/LIVE-WALLPAPER.md))
- **HDR wallpapers.** HDR10 and HLG clips are tone mapped to SDR with libplacebo's curves and
  its per-frame peak detection, ported and checked against libplacebo's own output; on an HDR
  screen they are passed through untouched (`wp-color-management-v1`).
- **Frames paced on the compositor's clock.** Each picture is committed for a refresh it will
  be seen on, read from `wp_presentation` feedback, the way mpv's display-synced mode does.
- **One wallpaper change re-themes everything.** The shell, GTK 3/4, Qt, kitty, btop, Neovim,
  Spotify and Vesktop change together, from inside the shell, with no flash in the apps.
- **AirPods read directly.** Battery for each bud and the case, and in-ear state, over Apple's
  accessory protocol on L2CAP.
- **Crash isolation by process.** The lock screen and password prompts are separate processes.
  If the shell crashes the session stays locked and prompts keep working; a panel that panics
  is switched off and the rest keeps running.
- **A render thread per surface**, as Core Animation's render server does: motion that is
  already committed keeps going while the UI thread works.

## Numbers

Intel i5-1245U (Iris Xe, Mesa 26.3, iHD 26.3), one 1920x1080@60 screen, Hyprland 0.57.2,
optimised build. CPU is the whole kestrel process, from `/proc`, as a share of one core.
"Nested Hyprland" rows ran in a headless Hyprland at the same size; pacing needs a real screen.

| What | Result | How |
|---|---|---|
| Idle | 0 % CPU, about 7 wake-ups a second across all threads, about 80 MB PSS | `/proc` (CPU, context switches), `smaps_rollup` (PSS) |
| Panel open to first frame | 3-7 ms, drawn complete | `KESTREL_TRACE` |
| Live wallpaper, H.264 1080p60 | 10.2 % | nested Hyprland, 10 s |
| Live wallpaper, H.264 1080p30 | 5.6 % | nested Hyprland, 10 s |
| Live wallpaper, Apple aerial, HEVC 4K 10-bit HDR | 1.5-2 % (decode only) | `kestrel-video` bench |
| Shader wallpaper, 30 fps cap | 1.4 % | nested Hyprland |
| Wallpaper covered or paused | 0.1 %, no wake-ups from it | nested Hyprland |
| Pacing, 30 fps clip | 383 of 389 pictures shown for exactly 2 refreshes (169 of 301 before) | `wp_presentation` feedback, real screen |
| Pacing, 60 fps clip | 540 of 540 on consecutive refreshes; commit to light 8 ms | same |
| HDR peak detection, 4K clip on a 1080p screen | 1.1 ms of GPU a frame | `glFinish`-bracketed, averaged |

Where it loses or is untested:

- While a 60 fps wallpaper plays, Hyprland itself spends about 13.6 % of a core re-blurring
  the bar and panels above it (0.2 % paused). That cost is the compositor's, not kestrel's, but you
  pay it.
- VA-API is tested on Intel only; AMD and NVIDIA are not.
- HDR pass-through is tested on an emulated HDR output, not a real HDR screen.

## Architecture

```
 D-Bus · Hyprland IPC · PipeWire · Wayland protocols
        │  supervised streams of whole state snapshots          kestrel-services
        ▼
 update(state, message) → tasks                                 kestrel-runtime
        │  one message at a time on the UI thread
        ▼
 view(state) → keyed element tree → taffy layout → diff         kestrel-ui
        │  one transaction per update, per surface
        ▼
 render thread per surface: apply · animate · damage · draw     kestrel-scene
        │  OpenGL ES 3 (EGL) · tiny-skia fallback
        ▼
 wl_surface commit
```

### Runtime: `kestrel-runtime`

An Elm-style loop: the shell is an `update` function over its state. Input, outputs, configures,
the session lock, tokio tasks and subscriptions all arrive as messages, handled one at a time on
a calloop loop over the Wayland socket (smithay-client-toolkit). Async work runs on a tokio
runtime and returns as messages; nothing in `update` blocks.

Once the compositor configures a surface, the runtime hands it to its renderer and never draws it
itself. A lease keeps a closed `wl_surface` alive until its renderer lets go, because the EGL
driver holds raw pointers to it; releasing the lease wakes the loop, which destroys the surface
at once.

### UI: `kestrel-ui`

Views are plain functions from state to a keyed element tree. The tree is laid out with taffy,
diffed against the last committed tree, and only the differences are sent to the render thread,
as one transaction. Keys keep identity across updates, so a moved or resized element animates
from where it was. Keyboard focus, hit testing and text fields (with mouse selection) live here
too.

Each update records which surfaces it touched (bars, panels, windows); untouched surfaces are
not rebuilt.

### Scene and rendering: `kestrel-scene`

Every surface owns a retained layer tree and a render thread, as Core Animation's render server
does. The UI thread only describes changes; the render thread applies each transaction at a
frame boundary, steps animations from the frame clock, computes damage and draws only what
changed. A stalled update cannot stop motion that is already committed.

- Animations are per-property channels driven by springs or Hermite curves. Retargeting keeps
  value and velocity continuous.
- GPU path: OpenGL ES 3 through EGL. One instanced SDF shader draws fills, borders, rings,
  shadows, images and glyphs; glyphs come from atlases; the frame size lives in a per-context
  uniform buffer; presentation uses buffer age and swap-with-damage. GL contexts are made ahead
  in a small pool, so a new surface does not wait for one.
- CPU path: tiny-skia with a rectangle-mask fast path for damage clipping, used when no GPU is
  available.
- Text is shaped with cosmic-text; blur uses `ext-background-effect`, with the region committed
  with its buffer.
- A surface's first transaction carries its setup, content and focus together, so it is never
  presented half drawn.

### Services: `kestrel-services`

Each integration exposes a stream of complete state snapshots. Signals (D-Bus properties,
Hyprland events, PipeWire changes) only mark state stale; the value is read back from the
service, so the shell's state cannot drift from the system's. Every stream is supervised and
restarted with backoff; `kestrel health` reports them.

The integrations talk to their protocols directly (zbus, libpulse, wayland-client), with no
command-line tools in between. Some of the larger ones:

- NetworkManager and BlueZ, including their secret and pairing agents
- polkit authentication agent and the GNOME Keyring system prompter, with gcr's secret
  exchange (DH, HKDF-SHA256, AES-128-CBC) implemented in Rust
- notification server, StatusNotifier host, xdg-desktop-portal file and app choosers
- `wlr-screencopy` capture, `wlr-data-control` clipboard, `hyprland-toplevel-export` previews
- Apple's accessory protocol over L2CAP for AirPods battery and in-ear state

The Hyprland tracker is sans-IO; it and the MPRIS and tray services are tested against seeded
simulations that replay any failure exactly.

### Processes and failure handling

- Three processes: the shell, `kestrel prompt` (polkit, network, Bluetooth and keyring
  passwords) and `kestrel lock` (`ext-session-lock`, PAM). A shell crash leaves the session
  locked and prompts working.
- A part that panics while drawing is switched off for the session and reported once; the rest
  keeps running.
- The update loop pings systemd's watchdog, so a hung UI thread is restarted.
- The shell's files are written by one thread, in order.
- Blocking work (files, image decoding, D-Bus calls, capture, render-thread teardown) stays off
  the UI thread. Any update over 8 ms is logged with its phase and its CPU time against wall time.

### Resources

At idle on a 1080p60 session: 0 % CPU, about 7 wake-ups a second across all threads, about 80 MB
PSS. A panel's first frame is drawn 3–7 ms after its surface is requested. Ending a render
thread trims the heap; picture caches are LRU by bytes; GPU textures go when the shell drops
their picture.

## Compositors

kestrel supports Hyprland. Most of it is compositor-neutral: surfaces use layer-shell and
ext-session-lock, capture and the clipboard use the wlr protocols, and every system service
goes through D-Bus or PipeWire. The Hyprland-specific parts are workspaces and window data
(Hyprland's IPC socket), window previews (`hyprland-toplevel-export`), and the Settings pages
that write Hyprland's own configuration. Supporting another compositor means providing those.

## Repository

```
crates/kestrel-runtime    Wayland loop, surfaces, input, outputs, session lock, tasks
crates/kestrel-ui         element tree, taffy layout, diffing, focus, text input
crates/kestrel-scene      layer tree, animation, render threads, GLES3 and tiny-skia backends
crates/kestrel-services   system integrations, simulations
crates/kestrel-video      demux, VA-API decode into DMA-BUFs, the clock for live wallpapers
src/                      the shell: state and update, bar, panels, lock, prompts, settings
vendor/                   tiny-skia, cosmic-text, cros-codecs and others, each patch documented
tools/                    design-token lint, nested-Hyprland test rig
```

## Building

Arch Linux, Hyprland 0.56+ with the Lua config, Rust and clang.

```sh
make check      # rustfmt, design-token lint, clippy -D warnings, the test suite
make install    # check, build, package, install with pacman, restart the user services
systemctl --user enable --now kestrel kestrel-prompt
```

Runtime options: a VA-API driver for live wallpapers (`intel-media-driver` on Intel), `wf-recorder`
for recording, `hyprsunset` for night light.

## Usage

```
kestrel toggle <panel>
kestrel screenshot screen|region|window [copy]
kestrel record screen|region|window [sound|mic]
kestrel volume | brightness | mic | settings | lock | health
```

Bind these in Hyprland and set `lock_cmd = kestrel lock` in `hypridle.conf`. Configuration:
`~/.config/kestrel/config.toml`, bar layout in `~/.config/kestrel/init.lua`
([CUSTOMIZE.md](docs/CUSTOMIZE.md), [BAR.md](docs/BAR.md)).

## Credits

Video decoding builds on ChromeOS's [cros-codecs](https://github.com/chromeos/cros-codecs) and
cros-libva; HDR tone mapping follows [libplacebo](https://code.videolan.org/videolan/libplacebo);
frame pacing follows mpv. Drawing and text use [tiny-skia](https://github.com/linebender/tiny-skia),
[cosmic-text](https://github.com/pop-os/cosmic-text) and [taffy](https://github.com/DioxusLabs/taffy);
Wayland through [smithay-client-toolkit](https://github.com/Smithay/client-toolkit); D-Bus through
[zbus](https://github.com/dbus2/zbus). Every vendored patch is listed with its reason in
[vendor/README.md](vendor/README.md).

In the video: wallpapers "Makoto Yuki In The Train", "Firewatch Tower Sunset", "Inazuma Shrine
of Depths" and "Frieren Winter" (community uploads on MoeWalls and Wallper); music "Get Lucky"
by Daft Punk.

## License

[MIT](LICENSE)
