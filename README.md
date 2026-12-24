<h1 align="center">kestrel</h1>

<p align="center">A desktop shell for Hyprland, written from the ground up in Rust and drawn on the GPU.</p>

<p align="center">
  <img alt="Rust 1.98" src="https://img.shields.io/badge/Rust-1.98-F2A07B?style=for-the-badge&logo=rust&logoColor=F2A07B&labelColor=1B1F24">
  <img alt="Hyprland 0.57+" src="https://img.shields.io/badge/Hyprland-0.57%2B-7DD3E8?style=for-the-badge&logo=hyprland&logoColor=7DD3E8&labelColor=1B1F24">
  <img alt="Wayland native" src="https://img.shields.io/badge/Wayland-native-F5C26B?style=for-the-badge&logo=wayland&logoColor=F5C26B&labelColor=1B1F24">
  <img alt="GPU: OpenGL ES 3" src="https://img.shields.io/badge/GPU-OpenGL_ES_3-9BD6A4?style=for-the-badge&labelColor=1B1F24">
</p>

<p align="center">
  <a href="#features">Features</a> ·
  <a href="#install">Install</a> ·
  <a href="#make-it-yours">Make it yours</a> ·
  <a href="#how-its-built">How it's built</a> ·
  <a href="docs/CUSTOMIZE.md">Docs</a>
</p>

<img src="docs/showcase/tour.webp" alt="kestrel in use: the Agents page and an agent's tool call allowed from its card over tiled windows in the Black material, Command finding a project, then Frosted over a live video wallpaper with the media player's synced lyrics, a notification, a 4K aerial wallpaper, and back to Black over a neon city" width="100%">

## About

kestrel is the whole shell: the bar, the launcher, the control centre, notifications, the
overview and Alt+Tab, the lock screen, the system's password prompts, the file picker, Settings
and live wallpapers. It is one Rust program with its own Wayland runtime, its own UI core and its
own GPU renderer. No GTK, no Qt, no QML, no web views.

Every change is drawn whole on the frame it happens, so nothing is ever animating, loading or
out of date. Panels are on screen within 50 ms, the shell idles at 0.4 % of one core, and a new
wallpaper recolours the shell and every themed app in the same frame.

## Features

- **Bar and island.** Two styles: one band joined to a thin frame round the screen, or a
  floating bubble per module. Its centre, the island, holds the time and whatever is live:
  music, a timer, a recording, volume and brightness, and anything that needs you.
- **Command**, the launcher. Apps, windows, clipboard history, files, emoji, dev servers and
  containers, Settings pages; sums, currencies at the day's ECB rate, units and time zones
  answered as you type; snippets and quicklinks. Ctrl+K opens every action of any result.
- **Desk**, the control centre: quick tiles, sound, Wi-Fi, Bluetooth, power, notifications,
  the calendar and weather.
- **System monitor** always in the bar, CPU and memory as their last 30 seconds; a click opens
  CPU, memory, graphics and heat with their history, disks, network, temperatures, and the
  busiest apps by name, each one a click from ending.
- **Coding agents.** Every Claude Code session with its state, the tool it is running, its
  background agents, its context and your plan's limits. A session waiting for you shows in
  the island; its tool calls are allowed or denied on a card drawn by a separate process that
  no window can cover, and every answer is logged. Command starts or resumes any project's
  sessions, and `kestrel mcp` lets agents read and drive the desktop, asking first for anything
  consequential.
- **Media player** for anything on MPRIS: artwork, controls and synced lyrics line by line,
  with a visualiser in the bar.
- **Notifications** grouped by app with inline reply, Do not disturb and focus sessions; the
  history is encrypted at rest with a key in your keyring.
- **Overview and Alt+Tab**: every window on every workspace as its live picture, in its own
  shape, most recently used first.
- **Live wallpapers**: videos, GIFs and Shadertoy shaders, decoded by the GPU through VA-API
  straight into textures, never copied by the CPU; 4K and 10-bit clips, HDR10 and HLG tone
  mapped. Wallpaper Engine and Lively libraries show up in the picker.
- **Two materials**: Black, solid and quiet, and Frosted, glass over a blurred wallpaper that
  keeps its text readable over any picture.
- **Colours from the wallpaper**, written into GTK, Qt, kitty, Neovim, Zed, btop, Spotify,
  Discord and more, each told the way it reloads fastest.
- **Capture**: screenshots and recordings of a region, window or screen, scrolling captures, a
  markup editor, text and QR codes read on this computer, a colour picker.
- **Lock screen** with a large clock over widget cards: the song and the line being sung, the
  weather for the next hours, the battery. Its own process on `ext-session-lock-v1` with PAM: if
  it dies, the session stays locked. An idle manager that honours apps' inhibitors.
- **System prompts** for polkit, Wi-Fi secrets, Bluetooth pairing and keyring unlocks, and
  **portals** for the file picker, app chooser and screen sharing, each from a process of its own.
- **Settings** for kestrel and Hyprland's everyday options, all of it in one `config.toml`, with
  Lua, plugins and a full command line for the rest.

<img src="docs/showcase/hero.webp" alt="Neovim, yazi and lazygit tiled under a bright sky in the Frosted material, the Agents page open: three Claude Code sessions, one waiting for permission, one working with two background agents, one done" width="100%">

<table>
  <tr>
    <td width="50%"><img src="docs/showcase/approve.webp" alt="Black material over tiled windows: an agent's tool call waiting on its card under the island, Allow Bash? sqlx migrate run, Deny or Allow once"></td>
    <td width="50%"><img src="docs/showcase/command.webp" alt="Command over a live video wallpaper of a mountain valley at dawn, finding a project's Claude sessions"></td>
  </tr>
  <tr>
    <td><img src="docs/showcase/media.webp" alt="Black material over a live neon city: the media player with Midnight City by M83 and its synced lyrics, The night city grows"></td>
    <td><img src="docs/showcase/actions.webp" alt="Command over a painted desert road: apps and open windows for kitty, its actions open with Ctrl+K"></td>
  </tr>
  <tr>
    <td><img src="docs/showcase/notification.webp" alt="Black material over a live black hole: a notification under the island"></td>
    <td><img src="docs/showcase/settings.webp" alt="Settings tiled beside Neovim over a turquoise lagoon, on its Appearance page with Black and Frosted"></td>
  </tr>
</table>

<table>
  <tr>
    <td width="50%"><img src="docs/showcase/lock.webp" alt="The lock screen in Frosted: the date over a large clock, over widget cards: Midnight City with the line being sung, the weather with the next four hours, the battery"></td>
    <td width="50%"><img src="docs/showcase/system.webp" alt="The System page open from the bar's monitor over tiled windows: CPU, memory, graphics and heat with their history, disks, network, temperatures, and the busiest apps by name with End"></td>
  </tr>
</table>

<img src="docs/showcase/desk.webp" alt="The Desk in Frosted over a live 4K aerial of Patagonia: quick tiles, sliders, what's playing, focus, agent sessions, today" width="100%">

## How it's built

**No toolkit.** `kestrel-runtime` owns the Wayland connection (layer surfaces, windows, session
lock surfaces, input, outputs) and runs the update loop. `kestrel-ui` is the UI core: views are
plain functions of state, laid out with taffy and committed into a retained scene.
`kestrel-scene` gives each surface a render thread of its own that draws with OpenGL ES 3.

**Fast where it counts.** A panel is complete on its first frame. Measured over 33 openings in
daily use, it was on screen in 33 ms at the median and 50 ms at worst; idle, the whole shell uses
0.4 % of one core. A render thread draws only when something it shows has changed, so an idle desktop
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
<summary>The crates</summary>

<br>

Each crate depends only on the ones below it.

```mermaid
graph TD
  kestrel["kestrel · the shell"] --> surfaces["kestrel-surfaces · panels, bar"]
  surfaces --> kit["kestrel-kit · tokens, widgets"]
  surfaces --> lua["kestrel-lua · init.lua, plugins"]
  lua --> api["kestrel-api · commands, reads, events"]
  kit --> ui["kestrel-ui · elements, layout, input"]
  kit --> runtime["kestrel-runtime · the Wayland loop"]
  kit --> config
  kit --> icons
  api --> config["kestrel-config · config, state"]
  api --> icons["kestrel-icons"]
  config --> guard["kestrel-guard · fault isolation"]
  guard --> services["kestrel-services · D-Bus, Hyprland, PipeWire"]
  ui --> scene["kestrel-scene · scene, render threads"]
  scene --> services
  scene --> video["kestrel-video · VA-API decoding"]
```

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

**Scripts.** Everything is a command (`kestrel --help`). `kestrel q windows` prints desktop
state and `kestrel subscribe windows --json` streams it. Once released, a command, read or event
is never removed or changed: a test holds every saved API level.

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
