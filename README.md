<h1 align="center">kestrel</h1>

<p align="center">A desktop shell for Hyprland, written in Rust.</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="docs/CUSTOMIZE.md">Customize</a> ·
  <a href="docs/ARCHITECTURE.md">Architecture</a> ·
  <a href="docs/showcase/kestrel-showcase.mp4">Video</a>
</p>

<img src="docs/showcase/hero.avif" alt="A new wallpaper re-themes Spotify, Discord and cava in the same frame" width="100%">

kestrel is the part of the desktop you touch: the bar, launcher, notifications, control centre,
overview, lock screen, system prompts, file picker, settings and live wallpaper. I wanted them to
behave as one piece, so they are one program, drawn by code written for it.

## Design

**One process, its own renderer.** No GTK, Qt or QML. Views are plain functions of state, diffed
into a retained layer tree; each surface has a render thread that animates and draws with OpenGL
ES. Animations are springs that keep their velocity when interrupted, and only damaged regions
are redrawn, so an idle desktop costs nothing.

**Video wallpapers without a player.** Rust demuxers and VA-API decoders produce DMA-BUFs that are
imported into EGL directly, paced to the display's presentation feedback. HDR10 and HLG are tone
mapped on the GPU. The same pipeline keeps the wallpaper playing under the lock screen, from the
frame the desktop last showed.

**The desktop speaks to the system directly.** Notifications, the tray, polkit, keyring prompts,
portals, NetworkManager, BlueZ and PipeWire are spoken over their own protocols. Each runs as a
supervised stream that re-reads its source instead of trusting events, and the parts that must
never fail, the lock screen and password prompts, run as separate processes.

**One palette across applications.** A wallpaper becomes a colour scheme for the shell and for
GTK, Qt, kitty, Neovim, Zed, btop, Spotify, Discord and Skykeep. Each app is updated through the
mechanism it reloads fastest, so the whole desktop changes in the same frame.

<table>
  <tr>
    <td width="50%"><img src="docs/showcase/apps.webp" alt="Spotify, Discord and cava in the wallpaper's colours"></td>
    <td width="50%"><img src="docs/showcase/code.webp" alt="Zed and Neovim in the wallpaper's colours"></td>
  </tr>
  <tr>
    <td><img src="docs/showcase/settings.webp" alt="Settings"></td>
    <td><img src="docs/showcase/lock.webp" alt="The lock screen over a live wallpaper"></td>
  </tr>
</table>

## Install

Arch Linux, Hyprland 0.56 or newer (Lua config), and a VA-API driver for video wallpapers.

```sh
git clone https://github.com/YashwanthKamireddi/kestrel-shell && cd kestrel-shell
make install
systemctl --user enable --now kestrel kestrel-prompt kestrel-tray kestrel-idle
```

`kestrel-idle` replaces hypridle. Everything is a command, so it binds like anything else:

```lua
hl.bind("SUPER + SUPER_L", hl.dsp.exec_cmd("kestrel toggle launcher"), { release = true })
hl.bind("SUPER + V",       hl.dsp.exec_cmd("kestrel toggle clipboard"))
hl.bind("SUPER + Tab",     hl.dsp.exec_cmd("kestrel toggle overview"))
```

Configuration is `~/.config/kestrel/config.toml` or the Settings app; the bar and scripting are
`init.lua`. [CUSTOMIZE.md](docs/CUSTOMIZE.md), [ARCHITECTURE.md](docs/ARCHITECTURE.md) and
[LIVE-WALLPAPER.md](docs/LIVE-WALLPAPER.md) go further.

## Thanks

[cros-codecs](https://github.com/chromeos/cros-codecs),
[tiny-skia](https://github.com/linebender/tiny-skia),
[cosmic-text](https://github.com/pop-os/cosmic-text), [taffy](https://github.com/DioxusLabs/taffy),
[smithay-client-toolkit](https://github.com/Smithay/client-toolkit),
[zbus](https://github.com/dbus2/zbus), and [libplacebo](https://code.videolan.org/videolan/libplacebo),
whose tone mapping kestrel follows. Music in the video: "It's Going Down Now" (Persona 3 Reload,
ATLUS Sound Team).

[MIT](LICENSE)
