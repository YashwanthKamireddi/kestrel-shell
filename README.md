<h1 align="center">kestrel</h1>

<p align="center">The whole Hyprland desktop in one Rust program. No toolkit, no QML, no helper daemons.</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#keys">Keys</a> ·
  <a href="docs/CUSTOMIZE.md">Customize</a> ·
  <a href="docs/ARCHITECTURE.md">Architecture</a> ·
  <a href="docs/media/kestrel-showcase.mp4">Video</a>
</p>

<img src="docs/media/hero.avif" alt="A new live wallpaper re-themes Spotify, Discord, cava and the bar in the same frame" width="100%">

kestrel is a desktop shell written from the Wayland socket up: its own event loop, its own UI
layout and diffing, its own retained scene graph and GPU renderer, its own video pipeline. About
120,000 lines of Rust, one binary, talking to the system directly over D-Bus, Hyprland's socket
and Wayland protocols.

<a href="docs/media/kestrel-showcase.mp4"><img src="docs/media/apps.webp" alt="Spotify, Discord and cava tiled in the wallpaper's colours. Click for the video" width="100%"></a>

## Built from scratch

**Its own UI stack.** No GTK, Qt, QML, Electron or immediate-mode GUI. Views are plain Rust
functions laid out with taffy and diffed into a retained layer tree; every surface has its own
render thread drawing with OpenGL ES through EGL (tiny-skia when there is no GPU), animating
with springs that keep their velocity when retargeted, and redrawing only what changed.

**Video wallpapers decoded inside the shell.** Pure-Rust demuxing (MP4, MOV, Matroska, WebM)
and ChromeOS's Rust decoders on VA-API (H.264, HEVC, VP8, VP9, AV1) decode into DMA-BUFs that are
imported into EGL without a copy, then paced to the display's refresh. HDR10 and HLG clips are
tone mapped on the GPU or passed through to an HDR screen. No mpv, ffmpeg or GStreamer anywhere.
Wallpaper Engine and Lively scenes, GIFs and Shadertoy shaders play the same way.

**One process instead of a dozen.** Bar, launcher, notification server, tray host, polkit agent,
GNOME Keyring prompter, file chooser and screen-share portals, clipboard history, screenshots,
colour picker, on-device OCR (pure Rust, no Tesseract), idle manager and lock screen. The lock
screen and password prompts run as processes of their own, so a shell restart never unlocks
anything.

**Your apps in the wallpaper's colours, in the same frame.** A new wallpaper re-themes the shell,
GTK and Qt apps, kitty, Neovim, Zed, btop, lazygit, cava, Spotify and Discord at once. Each app
is told the way it listens fastest: a signal, its RPC socket, a stylesheet swapped live in its
page. Measured on screen, they change within a frame or two of the bar.

**A lock screen that keeps the moment.** The live wallpaper plays on under the lock from the
exact frame the desktop showed, the clock glides in, and unlocking hands the frame back.

**Efficient by design.** Video frames travel from the decoder to the screen without a single
CPU copy. Each surface redraws only the pixels that changed, and the wallpaper stops decoding
under fullscreen apps and on battery. Panels are complete on their first frame,
and theming reaches every app within a frame or two of the shell.
On a laptop i5-1245U: about 90 MB of memory, under 1 % CPU at rest, about 6 % of one core
while a 1440p 60 fps video wallpaper plays.

## What it does

Launcher with maths, units, time zones, timers and files · clipboard history · emoji · an
overview of every workspace with live window pictures · control centre · per-app mixer and
output switching · music with synced lyrics · AirPods battery per bud · notifications with
replies · system monitor · open ports · screenshots and recording · colour picker · text from
the screen · a shortcut cheatsheet generated from your Hyprland binds · on-screen keys for
recordings · Settings for all of it.

<table>
  <tr>
    <td width="33%"><img src="docs/screenshots/control.webp" alt="Control centre"><br><sub><b>Control centre</b></sub></td>
    <td width="33%"><img src="docs/screenshots/media.webp" alt="Music"><br><sub><b>Music</b></sub></td>
    <td width="33%"><img src="docs/screenshots/notifications.webp" alt="Notifications"><br><sub><b>Notifications</b></sub></td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/launcher.webp" alt="Launcher"><br><sub><b>Launcher</b></sub></td>
    <td><img src="docs/screenshots/clipboard.webp" alt="Clipboard"><br><sub><b>Clipboard</b></sub></td>
    <td><img src="docs/screenshots/system.webp" alt="System monitor"><br><sub><b>System</b></sub></td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/weather.webp" alt="Weather"><br><sub><b>Weather</b></sub></td>
    <td><img src="docs/screenshots/wallpaper.webp" alt="Wallpaper picker"><br><sub><b>Wallpapers</b></sub></td>
    <td><img src="docs/screenshots/lock.webp" alt="Lock screen"><br><sub><b>Lock screen</b></sub></td>
  </tr>
</table>

## Install

Arch Linux, Hyprland 0.56 or newer (Lua config), and your GPU's VA-API driver for live
wallpapers (`intel-media-driver` on Intel).

```sh
git clone https://github.com/YashwanthKamireddi/kestrel-shell && cd kestrel-shell
make install
systemctl --user enable --now kestrel kestrel-prompt kestrel-tray kestrel-idle
```

`kestrel-idle` replaces hypridle: stop hypridle first.

## Keys

kestrel is driven through its command line, so any binding works. In `hyprland.lua`:

```lua
local kestrel = function(args) return hl.dsp.exec_cmd("kestrel " .. args) end

hl.bind("SUPER + SUPER_L", kestrel("toggle launcher"), { release = true })
hl.bind("SUPER + V",       kestrel("toggle clipboard"))
hl.bind("SUPER + Period",  kestrel("toggle emoji"))
hl.bind("SUPER + A",       kestrel("toggle control"))
hl.bind("SUPER + Tab",     kestrel("toggle overview"))
hl.bind("SUPER + Slash",   kestrel("toggle keys"))
hl.bind("CTRL + SUPER + T", kestrel("toggle wallpaper"))
hl.bind("Print",           kestrel("screenshot screen copy"))
hl.bind("XF86AudioRaiseVolume", kestrel("volume up"), { locked = true, repeating = true })
```

```
kestrel toggle <panel>     launcher clipboard emoji media control sound overview wallpaper
                           notifications calendar weather system ports keys
kestrel screenshot screen|region|window [copy]      kestrel record screen|region|window [sound|mic]
kestrel volume up|down     kestrel brightness ±N    kestrel mic mute    kestrel timer 25m
kestrel settings [page]    kestrel lock             kestrel wallpaper play|pause|status
```

Settings live in `~/.config/kestrel/config.toml` (or the Settings app); the bar's layout and
scripting in `~/.config/kestrel/init.lua`. See [CUSTOMIZE.md](docs/CUSTOMIZE.md) and
[BAR.md](docs/BAR.md).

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

- **kestrel-runtime**: an Elm-style loop over the Wayland socket. Input, outputs, the session
  lock, tasks and subscriptions arrive as messages; nothing blocks the UI thread.
- **kestrel-ui**: views are plain functions of state. The keyed tree is laid out with taffy and
  diffed, and only the differences reach the render thread, so moved elements animate from where
  they were.
- **kestrel-scene**: every surface has a retained layer tree and its own render thread, as Core
  Animation does. Springs keep their velocity when retargeted; only damaged regions redraw.
- **kestrel-services**: NetworkManager, BlueZ, UPower, polkit, the Secret Service prompter,
  notifications, the tray, portals, PipeWire and Hyprland, spoken directly over their
  protocols. Each is a supervised stream that re-reads its source instead of trusting events.
- **kestrel-video**: demuxing and VA-API decoding into DMA-BUFs, imported into EGL without a
  copy, for live wallpapers and the lock screen.

More in [ARCHITECTURE.md](docs/ARCHITECTURE.md), [LIVE-WALLPAPER.md](docs/LIVE-WALLPAPER.md)
and [LOCK.md](docs/LOCK.md).

## Credits

Built on [cros-codecs](https://github.com/chromeos/cros-codecs),
[tiny-skia](https://github.com/linebender/tiny-skia),
[cosmic-text](https://github.com/pop-os/cosmic-text), [taffy](https://github.com/DioxusLabs/taffy),
[smithay-client-toolkit](https://github.com/Smithay/client-toolkit) and
[zbus](https://github.com/dbus2/zbus); HDR tone mapping after
[libplacebo](https://code.videolan.org/videolan/libplacebo); Spotify's glass after
[spicetify-glassy](https://github.com/blavkice/spicetify-glassy). Vendored patches are listed
in [vendor/README.md](vendor/README.md).

Video: "It's Going Down Now" (Persona 3 Reload, ATLUS Sound Team); wallpapers from MoeWalls
and Wallper.

## License

[MIT](LICENSE)
