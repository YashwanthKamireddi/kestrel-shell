<h1 align="center">kestrel</h1>

<p align="center">A desktop shell for Hyprland, written in Rust from the Wayland socket to the GPU.</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="docs/CUSTOMIZE.md">Customize</a> ·
  <a href="docs/ARCHITECTURE.md">Architecture</a> ·
  <a href="docs/media/kestrel-showcase.mp4">Video</a>
</p>

<img src="docs/media/hero.avif" alt="kestrel: a live wallpaper, the apps tiled, and the whole desktop re-theming to a new wallpaper" width="100%">

kestrel is the whole shell of a Hyprland session in one program: the bar, launcher,
notifications, control centre, lock screen, system prompts, file picker, settings and live
wallpaper. It draws everything itself, with no GUI toolkit, and it talks to the system directly.

<a href="docs/media/kestrel-showcase.mp4"><img src="docs/media/apps.webp" alt="Spotify, Zed and btop tiled in the wallpaper's colours. Click for the video" width="100%"></a>

## Highlights

- One wallpaper change re-themes the shell and your apps together: GTK, Qt, kitty, btop,
  Neovim, Zed, Spotify and Discord.
- Live wallpapers decoded on the GPU inside the shell, with no player process. Video files,
  Wallpaper Engine and Lively wallpapers, GIFs and shaders; HDR clips tone mapped or passed
  through to an HDR screen.
- A launcher that also does maths, units, time zones and files; clipboard history, emoji,
  colour picker, screenshots and recording.
- Music with synced lyrics, a per-app mixer, AirPods battery for each bud, a system monitor and
  a watcher for the ports your machine has open.
- A lock screen and password prompts that run as their own processes, so the session stays
  safe even if the shell restarts.
- Idles at 0 % CPU and about 80 MB of memory; every panel shows complete on its first frame.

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

## Install

Arch Linux with Hyprland 0.56 or newer (Lua config).

```sh
git clone https://github.com/YashwanthKamireddi/kestrel-shell && cd kestrel-shell
make install
systemctl --user enable --now kestrel kestrel-prompt
```

For live wallpapers, install your GPU's VA-API driver (`intel-media-driver` on Intel).

## Usage

```
kestrel toggle <panel>      launcher, media, sound, calendar, overview, wallpaper, clipboard, emoji, system, ports…
kestrel screenshot screen|region|window [copy]
kestrel record screen|region|window [sound|mic]
kestrel volume | brightness | mic | settings | lock | health
```

Bind these in Hyprland and set `lock_cmd = kestrel lock` in `hypridle.conf`. Configuration lives
in `~/.config/kestrel/config.toml`, the bar layout and scripting in `~/.config/kestrel/init.lua`
([CUSTOMIZE.md](docs/CUSTOMIZE.md), [BAR.md](docs/BAR.md)).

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
  diffed, and only the differences go to the render thread, so moved elements animate from
  where they were.
- **kestrel-scene**: every surface has a retained layer tree and its own render thread, as Core
  Animation does. Springs keep their velocity when retargeted; only damaged regions redraw.
- **kestrel-services**: NetworkManager, BlueZ, polkit, the keyring prompter, notifications, the
  tray, portals, PipeWire and Hyprland, spoken directly over their protocols. Each is a
  supervised stream that re-reads its source instead of trusting events.
- **kestrel-video**: demuxing and VA-API decoding straight into GPU buffers for live
  wallpapers, paced to the screen's refresh.

More in [ARCHITECTURE.md](docs/ARCHITECTURE.md), [LIVE-WALLPAPER.md](docs/LIVE-WALLPAPER.md)
and [LOCK.md](docs/LOCK.md).

## Credits

Built on [cros-codecs](https://github.com/chromeos/cros-codecs),
[tiny-skia](https://github.com/linebender/tiny-skia),
[cosmic-text](https://github.com/pop-os/cosmic-text), [taffy](https://github.com/DioxusLabs/taffy),
[smithay-client-toolkit](https://github.com/Smithay/client-toolkit) and
[zbus](https://github.com/dbus2/zbus); HDR tone mapping after
[libplacebo](https://code.videolan.org/videolan/libplacebo). Vendored patches are listed in
[vendor/README.md](vendor/README.md).

Video: music "It's Going Down Now" (Persona 3 Reload, ATLUS Sound Team); wallpapers from
MoeWalls and Wallper.

## License

[MIT](LICENSE)
