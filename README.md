<h1 align="center">kestrel</h1>

<p align="center">
  My desktop shell for Hyprland: one Rust program, no toolkit, drawn on the GPU.
</p>

<p align="center">
  <img alt="Rust" src="https://img.shields.io/badge/Rust-1.98-F74C00?style=flat-square&logo=rust&logoColor=white&labelColor=161B22">
  <img alt="Hyprland 0.57+" src="https://img.shields.io/badge/Hyprland-0.57%2B-58E1FF?style=flat-square&logo=hyprland&logoColor=white&labelColor=161B22">
  <img alt="Wayland" src="https://img.shields.io/badge/Wayland-native-FFBC00?style=flat-square&logo=wayland&logoColor=white&labelColor=161B22">
  <img alt="No toolkit, OpenGL ES 3" src="https://img.shields.io/badge/toolkit-none_%C2%B7_OpenGL_ES_3-C04BF2?style=flat-square&logo=opengl&logoColor=white&labelColor=161B22">
  <a href="LICENSE"><img alt="License" src="https://img.shields.io/github/license/YashwanthKamireddi/kestrel-shell?style=flat-square&color=2EA043&labelColor=161B22"></a>
  <a href="https://github.com/YashwanthKamireddi/kestrel-shell/commits/main"><img alt="Last commit" src="https://img.shields.io/github/last-commit/YashwanthKamireddi/kestrel-shell?style=flat-square&color=E5397A&labelColor=161B22"></a>
  <a href="https://github.com/YashwanthKamireddi/kestrel-shell/stargazers"><img alt="Stars" src="https://img.shields.io/github/stars/YashwanthKamireddi/kestrel-shell?style=flat-square&color=F2C94C&labelColor=161B22"></a>
</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#make-it-yours">Make it yours</a> ·
  <a href="#how-its-built">How it's built</a> ·
  <a href="docs/ARCHITECTURE.md">Architecture</a>
</p>

<img src="docs/showcase/command.webp" alt="Command, the launcher, open over the desktop with the bubbles bar above" width="100%">

kestrel is the part of the desktop you touch: the bar, the launcher, notifications, the control
centre, the overview, the lock screen, the system's password prompts, the file picker, Settings
and the wallpaper. I wanted them to behave as one thing, so they are one program, with its own
Wayland runtime, its own UI core and its own renderer. No GTK, no Qt, no QML.

It's the shell I use every day. It's here in case any of it is useful to you.

## What's in it

<img src="docs/showcase/bars.webp" alt="The bar in its two styles: bubbles above, full with its frame below" width="100%">

| | |
|---|---|
| **Bar** | Two styles: `full`, one band joined to a thin frame round the screen, or `bubbles`, one floating bubble per module with neighbours grouped. One function, one button: network, Bluetooth, sound and battery each open their own page. A module with nothing to say is not drawn, so a quiet machine has a quiet bar. |
| **Island** | The bar's centre. The time, with what is live beside it: music, a timer, a recording, the weather. Volume and brightness pop up in it. It is the one place for what needs you: a coding agent waiting, a timer about to end, a battery running out. |
| **Command** | The launcher, on Super. Apps, windows, clipboard history, files, emoji, running dev servers and containers, Settings pages. Sums, unit and time-zone conversions answered inline, snippets with placeholders, quicklinks. Ctrl+K lists any row's actions. |
| **Desk** | The control centre, on Super+A. Quick tiles, sound, Wi-Fi, Bluetooth, power, notifications, what's playing, the calendar and weather, AirPods, coding agents. |
| **Notifications** | Banners and a history grouped by app, inline reply where the app offers one, Do not disturb and focus sessions. The history is encrypted at rest with a key kept in your keyring. |
| **Overview** | Every window on every workspace as its live picture. The same surface is the Alt+Tab switcher. |
| **Capture** | Screenshots and recordings of a region, a window or the screen; scrolling captures; an editor to mark them up; text and QR codes read off the screen on this computer; a colour picker with a loupe. |
| **Lock and idle** | The lock screen is its own process on `ext-session-lock-v1` with PAM: if it dies, the session stays locked. The idle manager replaces hypridle and honours apps' inhibitors. |
| **System prompts** | polkit, Wi-Fi secrets, Bluetooth pairing and keyring unlocks, asked in kestrel's own window, from a process of their own. |
| **Portals** | The file picker (with Quick Look on Space), the app chooser, screenshots and the screen-share picker. |
| **Settings** | One app for kestrel and Hyprland's everyday options. Everything it sets lands in one `config.toml`. |
| **Live wallpaper** | Videos, GIFs and Shadertoy shaders. Decoded by the GPU through VA-API into DMA-BUFs that are drawn without a copy; HDR10 and HLG tone mapped on the GPU. Wallpaper Engine and Lively libraries show up in the picker. |
| **Colours** | A Material You scheme from the wallpaper, written into GTK, Qt, kitty, Neovim, Zed, btop, Spotify, Discord, lazygit, fzf, cava and more. Each app is told the way it reloads fastest, so the whole desktop changes together. |

<table>
  <tr>
    <td width="50%"><img src="docs/showcase/desk.webp" alt="The Desk: quick tiles, sliders, what's playing, today"></td>
    <td width="50%"><img src="docs/showcase/notification.webp" alt="A notification under the full bar, music in the island"></td>
  </tr>
  <tr>
    <td><img src="docs/showcase/settings.webp" alt="Settings, on its Appearance page"></td>
    <td><img src="docs/showcase/lock.webp" alt="The lock screen at rest: date, clock, status and music over the frosted wallpaper"></td>
  </tr>
</table>

## How it's built

**No toolkit.** `kestrel-runtime` owns the Wayland connection (layer surfaces, windows, session
lock surfaces, input, outputs) and runs the update loop. `kestrel-ui` is the UI core: views are
plain functions of state, laid out with taffy and committed into a retained scene.
`kestrel-scene` gives each surface a render thread of its own that draws with OpenGL ES 3.

**Nothing animates.** Every change is drawn whole on the next frame, and a panel is complete on
its first. A render thread draws only when something it shows has changed, so an idle desktop
wakes for nothing. What follows a live source or your hand (the visualiser, a dragged slider)
follows it.

**It talks to the system directly.** Hyprland through its sockets, NetworkManager, BlueZ,
UPower, logind and the rest over D-Bus, audio through PipeWire itself. A change signal only
means "read again": each service re-reads its source, so a dropped signal can't leave a wrong
value on screen. Every service runs under a supervisor; `kestrel health` shows how they are.

**What must never die runs apart.** The lock screen, the system prompts, the idle manager, the
tray watcher and the night light are processes of their own under systemd. A module that
panics is switched off and says why; the rest of the shell carries on.

**One design.** Every surface is built from one kit and its tokens. A lint in `make check`
fails on a literal radius, padding or colour outside it.

<details>
<summary>The crates, top to bottom</summary>

<br>

Each depends only on the ones below it.

| Crate | |
|---|---|
| `kestrel` (`src/`) | The shell: state and update, IPC, MCP, the lock, idle, prompts |
| `kestrel-surfaces` | The panels, the bar's modules, the bar and frame |
| `kestrel-kit` | The theme's tokens and the widgets every surface is made of |
| `kestrel-lua` | `init.lua` and plugins, on a thread of their own |
| `kestrel-api` | Commands, reads and events: every way into the shell goes through it |
| `kestrel-config` | `config.toml` read, checked and written; state |
| `kestrel-guard` | Fault isolation: a part that panics is switched off and reported once |
| `kestrel-icons` | The icon font and its names |
| `kestrel-services` | System integration. No UI |
| `kestrel-ui` | Element tree, layout, input |
| `kestrel-scene` | The retained scene and the render threads |
| `kestrel-runtime` | The Wayland loop |
| `kestrel-video` | Containers read in Rust, pictures decoded through VA-API |

</details>

## Make it yours

Settings covers most of it. By hand, it's `~/.config/kestrel/`, and saving applies at once.

**`config.toml`** holds every choice. It ships with a JSON Schema, so a TOML language server
completes and checks keys as you type; `kestrel config check` finds mistakes without the shell.

```toml
#:schema /usr/share/kestrel/config.schema.json
material = "frosted"

[bar]
style = "bubbles"
right = ["tray", "network", "bluetooth", "volume", "battery", "power"]

[desk]
tiles = ["wifi", "bluetooth", "dnd", "night-light", "caffeine"]
```

**`init.lua`** adds bar widgets, reacts to the shell's events and puts things in the island.
Each script runs in its own Lua state with a time and memory budget, so a broken one can't stall
the shell.

```lua
kestrel.widget("disk", {
  interval = 60,
  update = function()
    return { icon = "hard-drive", text = kestrel.read("df --output=pcent / | tail -1") }
  end,
  click = "kitty -e btop",
})

kestrel.on("device", function(e)
  if e.connected then kestrel.island{ icon = "headphones", title = e.name, detail = "Ready" } end
end)
```

**Plugins** are folders with a `plugin.toml` and a script; their settings get rows in Settings.
**Templates** fill any app's theme file with kestrel's colours.

**Scripts and agents.** Everything is a command (`kestrel --help`). `kestrel q windows` prints
desktop state, `kestrel subscribe windows --json` streams it, and `kestrel mcp` is an MCP server
for AI agents: reads and reversible actions, anything consequential asked on an approval card
first, and nothing at all while the session is locked or the screen is shared. Once released,
a command, read or event is never removed or changed: a test holds every saved API level.

## Install

| Needs | |
|---|---|
| Arch Linux | kestrel is packaged with a PKGBUILD and installed with pacman |
| Hyprland 0.57 or newer | with the Lua config, started as a systemd session (`graphical-session.target`) |
| rustup, clang, mold | `rust-toolchain.toml` pins the compiler; `.cargo/config.toml` links with mold |
| A VA-API driver | for video wallpapers (`intel-media-driver` on Intel) |
| wf-recorder | optional, for screen recording |

```sh
git clone https://github.com/YashwanthKamireddi/kestrel-shell && cd kestrel-shell
make install
systemctl --user enable --now kestrel kestrel-prompt kestrel-tray kestrel-idle kestrel-lockd
```

`make install` fetches the text reader's models the first time, builds, packages, installs with
`pacman -U` and restarts the shell; if the new
build doesn't stay up, it puts the previous one back. `kestrel-idle` replaces hypridle, so turn
that off first.

Every command binds like anything else. `kestrel-msg` is the small sender meant for keys:

```lua
hl.bind("SUPER + SUPER_L", hl.dsp.exec_cmd("kestrel-msg toggle command"), { release = true })
hl.bind("SUPER + A",       hl.dsp.exec_cmd("kestrel-msg toggle desk"))
hl.bind("SUPER + Tab",     hl.dsp.exec_cmd("kestrel-msg toggle overview"))
hl.bind("SUPER + SHIFT + S", hl.dsp.exec_cmd("kestrel-msg screenshot region"))
```

Working on it: `make dev` runs the shell from the tree and restarts it on every save that
builds; `make check` runs fmt, the design-kit lint, clippy and the tests;
`make install PROFILE=release` installs the LTO build.

## Docs

| | |
|---|---|
| [CUSTOMIZE.md](docs/CUSTOMIZE.md) | Every config key, the Lua API, plugins, templates, commands, `kestrel q`, MCP |
| [BAR.md](docs/BAR.md) | The bar's modules and styles |
| [ARCHITECTURE.md](docs/ARCHITECTURE.md) | How the code is organised, and why |
| [DESIGN.md](docs/DESIGN.md) | The design rules and tokens |
| [LIVE-WALLPAPER.md](docs/LIVE-WALLPAPER.md) | The video and shader pipeline |
| [LOCK.md](docs/LOCK.md) · [IDLE.md](docs/IDLE.md) | The lock screen and the idle manager |

## Thanks

[cros-codecs](https://github.com/chromeos/cros-codecs),
[tiny-skia](https://github.com/linebender/tiny-skia),
[cosmic-text](https://github.com/pop-os/cosmic-text),
[taffy](https://github.com/DioxusLabs/taffy),
[smithay-client-toolkit](https://github.com/Smithay/client-toolkit),
[zbus](https://github.com/z-galaxy/zbus),
[mlua](https://github.com/mlua-rs/mlua),
[material-colors](https://github.com/Aiving/material-colors),
[ocrs](https://github.com/robertknight/ocrs),
and [libplacebo](https://code.videolan.org/videolan/libplacebo), whose tone mapping kestrel
follows.

<p align="center"><sub><a href="LICENSE">MIT</a></sub></p>
