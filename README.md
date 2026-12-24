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

<img src="docs/showcase/tour-v3.webp" alt="kestrel in use: the Agents page, an agent's tool call allowed from its card, Alt+Tab, the System page, Command answering a currency and finding a project, synced lyrics, the wallpaper picker setting a live video and then a still with the whole shell recolouring each time, the overview, and the lock screen" width="100%">

<table>
  <tr>
    <td width="50%" valign="top"><img src="docs/showcase/hero-v3.webp" alt="Neovim, yazi and lazygit tiled in Frosted with the Agents page open"><br><sub><b>Agents</b> · every Claude Code session, its tool, its background agents, its context and plan limits</sub></td>
    <td width="50%" valign="top"><img src="docs/showcase/approve-v3.webp" alt="An agent asking to run sqlx migrate run, Deny or Allow once"><br><sub><b>Approval card</b> · an agent's tool call, allowed or denied from a surface no window can cover</sub></td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/showcase/lock-v3.webp" alt="The lock screen in Frosted"><br><sub><b>Lock screen</b> · a large clock over the song with its live lyric, the weather ahead, the battery</sub></td>
    <td width="50%" valign="top"><img src="docs/showcase/system-v3.webp" alt="The System page over tiled windows"><br><sub><b>System</b> · CPU, memory, graphics and heat with history, disks, network, the busiest apps</sub></td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/showcase/command-v3.webp" alt="Command over a live video wallpaper of a dawn valley"><br><sub><b>Command</b> · apps, windows, files, clipboard, agents, conversions, actions on every result</sub></td>
    <td width="50%" valign="top"><img src="docs/showcase/media-v3.webp" alt="The media player with Midnight City and its lyrics"><br><sub><b>Media</b> · artwork, controls and synced lyrics, over a live neon city in Black</sub></td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/showcase/desk-v3.webp" alt="The Desk over a live aerial of Patagonia"><br><sub><b>Desk</b> · quick tiles, sound, what's playing, agents and the day, over a live 4K aerial</sub></td>
    <td width="50%" valign="top"><img src="docs/showcase/settings-v3.webp" alt="Settings tiled beside Neovim over a lagoon"><br><sub><b>Settings</b> · kestrel and Hyprland in one place, Black or Frosted, colours from the wallpaper</sub></td>
  </tr>
  <tr>
    <td width="50%" valign="top"><img src="docs/showcase/actions-v3.webp" alt="Command with its actions open for kitty"><br><sub><b>Ctrl+K</b> · every action of any result, on the keyboard</sub></td>
    <td width="50%" valign="top"><img src="docs/showcase/notification-v3.webp" alt="A notification banner in Black"><br><sub><b>Notifications</b> · grouped, with inline reply, encrypted history, over a live black hole</sub></td>
  </tr>
</table>

## Features

One Rust program is the whole shell, with its own Wayland runtime, UI core and GPU renderer: no
GTK, Qt, QML or web views. Every change is drawn whole on the frame it happens. Panels are on
screen within 50 ms, the shell idles at 0.4 % of one core, and a new wallpaper recolours the
shell and every themed app in the same frame.

| | |
|---|---|
| **Bar** | Two styles, a band with a frame or a bubble per module; an island for the time, music, timers, recordings and anything that needs you; a live system monitor |
| **Command** | Apps, windows, files, clipboard, emoji, dev servers, containers, Settings; sums, currencies, units and time zones as you type; snippets, quicklinks; Ctrl+K actions on every result |
| **Agents** | Claude Code sessions live, with their tools, background agents, context and plan limits; tool calls approved on a card no window can cover, every answer logged; an MCP server for agents to read and drive the desktop |
| **Desk** | Quick tiles, sound with per-app levels, Wi-Fi, Bluetooth, power, notifications, calendar, weather, the System page |
| **Media** | Any MPRIS player: artwork, controls, synced lyrics, a visualiser in the bar |
| **Windows** | Alt+Tab and the overview as live pictures, most recently used first |
| **Wallpaper** | Stills, videos, GIFs and Shadertoy shaders, decoded by the GPU through VA-API with no CPU copy; 4K, 10-bit, HDR10 and HLG; Wallpaper Engine and Lively libraries in the picker |
| **Look** | Black or Frosted; colours from the wallpaper, written into GTK, Qt, kitty, Neovim, Zed, btop, Spotify, Discord and more |
| **Capture** | Screenshots and recordings of a region, window or screen, scrolling captures, markup, on-device text and QR reading, a colour picker |
| **Session** | A lock screen in its own process on `ext-session-lock-v1` with PAM; an idle manager that honours inhibitors; polkit, Wi-Fi, Bluetooth and keyring prompts and the portals, each in a process of its own |
| **Settings** | kestrel and Hyprland's everyday options in one app and one `config.toml`, with Lua, plugins and a full command line |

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
