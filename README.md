<h1 align="center">kestrel</h1>

<p align="center">My desktop shell for Hyprland, written in Rust.</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="docs/CUSTOMIZE.md">Customize</a> ·
  <a href="docs/ARCHITECTURE.md">Architecture</a> ·
  <a href="docs/showcase/kestrel-showcase.mp4">Video</a>
</p>

<img src="docs/showcase/hero.avif" alt="A new wallpaper re-themes Spotify, Discord and cava in the same frame" width="100%">

I wanted a desktop that felt like one thing instead of a bar, a launcher, a notification daemon,
a lock screen and a wallpaper player that each look and behave a little differently. So kestrel
is all of them, in one program, drawn by its own code: no GTK, no Qt, no QML.

It's what I use every day. It's shared here in case it's useful to someone else.

## How it's built

- **Its own UI stack.** An Elm-style update loop on the Wayland socket, views as plain functions
  diffed into a retained layer tree, and a render thread per surface drawing with OpenGL ES.
  Springs keep their velocity when interrupted; only changed pixels are redrawn.
- **Video wallpapers in-process.** Rust demuxers and VA-API decoders hand frames to the GPU
  without a CPU copy. No mpv, ffmpeg or GStreamer. HDR clips are tone mapped on the GPU.
- **System services spoken directly.** Notifications, tray, polkit, keyring prompts, portals,
  NetworkManager, BlueZ and PipeWire over D-Bus and their own protocols, each supervised and
  re-read from its source rather than trusted from events.
- **One palette for every app.** A new wallpaper re-themes the shell and GTK, Qt, kitty, Neovim,
  Zed, btop, Spotify, Discord and Skykeep together, each through whatever it reloads fastest.
- **A lock screen that keeps playing.** The wallpaper carries on under the lock from the same
  frame. The lock and password prompts run as their own processes, so a crash never unlocks.

On an i5-1245U it sits at about 90 MB and under 1 % CPU at rest.

<table>
  <tr>
    <td width="50%"><img src="docs/showcase/desk.webp" alt="Control centre on an empty desktop"></td>
    <td width="50%"><img src="docs/showcase/code.webp" alt="Zed and Neovim in the wallpaper's colours"></td>
  </tr>
  <tr>
    <td><img src="docs/showcase/settings.webp" alt="Settings"></td>
    <td><img src="docs/showcase/lock.webp" alt="The lock screen over a live wallpaper"></td>
  </tr>
</table>

## Install

Arch Linux, Hyprland 0.56+ (Lua config), and your GPU's VA-API driver for video wallpapers.

```sh
git clone https://github.com/YashwanthKamireddi/kestrel-shell && cd kestrel-shell
make install
systemctl --user enable --now kestrel kestrel-prompt kestrel-tray kestrel-idle
```

`kestrel-idle` replaces hypridle. Everything is driven from the command line, so bind what you
like:

```lua
hl.bind("SUPER + SUPER_L", hl.dsp.exec_cmd("kestrel toggle launcher"), { release = true })
hl.bind("SUPER + V",       hl.dsp.exec_cmd("kestrel toggle clipboard"))
hl.bind("SUPER + Tab",     hl.dsp.exec_cmd("kestrel toggle overview"))
```

Settings live in `~/.config/kestrel/config.toml` or the Settings app; the bar and scripting in
`init.lua`. See [CUSTOMIZE.md](docs/CUSTOMIZE.md), [ARCHITECTURE.md](docs/ARCHITECTURE.md) and
[LIVE-WALLPAPER.md](docs/LIVE-WALLPAPER.md).

## Thanks

[cros-codecs](https://github.com/chromeos/cros-codecs),
[tiny-skia](https://github.com/linebender/tiny-skia),
[cosmic-text](https://github.com/pop-os/cosmic-text), [taffy](https://github.com/DioxusLabs/taffy),
[smithay-client-toolkit](https://github.com/Smithay/client-toolkit),
[zbus](https://github.com/dbus2/zbus), and [libplacebo](https://code.videolan.org/videolan/libplacebo)
for the HDR maths. Music in the video: "It's Going Down Now" (Persona 3 Reload, ATLUS Sound Team).

[MIT](LICENSE)
