<h1 align="center">kestrel</h1>

<p align="center">A desktop shell for Hyprland, written in Rust from the Wayland socket to the GPU.</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#keys">Keys</a> ·
  <a href="docs/CUSTOMIZE.md">Customize</a> ·
  <a href="docs/ARCHITECTURE.md">Architecture</a> ·
  <a href="docs/media/kestrel-showcase.mp4">Video</a>
</p>

<img src="docs/media/hero.avif" alt="A new live wallpaper re-themes Spotify, Discord, cava and the bar in the same frame" width="100%">

kestrel is every part of a Hyprland session's interface in one program: bar, launcher,
notifications, control centre, overview, lock screen, system prompts, file picker, settings and a
live wallpaper engine. It draws everything itself on the GPU, with no GUI toolkit, and talks to
the system directly over D-Bus, Hyprland's socket and Wayland protocols.

<a href="docs/media/kestrel-showcase.mp4"><img src="docs/media/apps.webp" alt="Zed and Neovim tiled in the wallpaper's colours. Click for the video" width="100%"></a>

## Highlights

**One look, everywhere.** A new wallpaper re-themes the shell and your apps in the same moment:
GTK and Qt apps, kitty, Neovim, Zed, btop, lazygit, cava, Spotify and Discord. Each app is told
the way it listens fastest (a signal, its RPC socket, a stylesheet swapped live), so they change
within a frame or two of the bar.

**Live wallpapers, natively.** Video files, Wallpaper Engine and Lively scenes, GIFs and
Shadertoy shaders, decoded with VA-API straight into GPU buffers and paced to the display. HDR
clips are tone mapped, or passed through to an HDR screen. Playback pauses for fullscreen apps,
battery and the lock screen's own copy.

**A lock screen that keeps the moment.** The wallpaper plays on under the lock from the exact
frame the desktop showed, the clock glides in, and unlocking hands the frame back. The lock and
the password prompts run as their own processes: a shell restart never unlocks anything.

**Built for the keyboard.** Launcher with maths, units, time zones, timers and files;
clipboard history; emoji; an overview of every workspace with live window pictures; a shortcut
cheatsheet generated from your Hyprland binds; an on-screen key display for recordings.

**The system at hand.** Control centre, per-app mixer and output switching, music with synced
lyrics, AirPods battery per bud, notifications with replies, system monitor, open ports,
screenshots, recording, colour picker and an idle manager that replaces hypridle.

**Fast by construction.** Idles at 0 % CPU and about 80 MB. Panels are complete on their first
frame; animations are springs run on each surface's own render thread, so nothing waits on the
main loop.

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
