# Customising kestrel

Everything here can be done from Settings; this is for doing it by hand, scripting it, or
extending kestrel. Files live in `~/.config/kestrel/`. Saving any of them applies at once.

## config.toml

The one source of truth for every choice made in Settings (Settings writes it; editing it by
hand is the same as using Settings). Copying it to another machine is the export.

| Table / key | What |
|---|---|
| `wallpaper`, `wallpaper_dir` | the wallpaper and the folder the picker shows (everything in it kestrel can set: pictures, clips, GIFs, shaders); a video (MP4, MOV, MKV, WebM), an animated GIF (both told by their first bytes) or a Shadertoy shader (`.frag`, `.glsl`) is a live wallpaper (docs/LIVE-WALLPAPER.md). A wallpaper file that is not there (deleted, on a drive not mounted) leaves the last wallpaper on screen and says so |
| `[live]` | live wallpapers: `pause` (when it holds still, its last picture on screen: any of `"fullscreen"`, `"maximized"`, `"battery"`, `"locked"`, `"game"`; default all but `"maximized"`), `fps` (pictures per second at most; `0`, the default: the clip's own, shaders 30), `release_after` (seconds held on every screen before the decoder and its buffers are freed, to go on from the same picture when it plays again; default 30, `0` never), `render_node` (`"auto"`: the first `/dev/dri/renderD*`) |
| `material` | `"black"` or `"frosted"` |
| `accent` | `"#4c8df6"`; absent: from the wallpaper |
| `theme_apps` | write kestrel's colours into GTK, Qt, kitty, hyprlock, starship, btop, Discord (Vesktop), Neovim (`colorscheme kestrel`) and lazygit; apps on the terminal's sixteen colours (fish, git) follow kitty |
| `workspaces` | how many workspace slots the bar shows |
| `editor` | `$EDITOR` / `$VISUAL` for the session |
| `weather_city`, `weather_units` | `"celsius"` / `"fahrenheit"` |
| `night_light_temperature`, `night_light_schedule` | kelvin; sunset to sunrise |
| `cursor_size` | pointer size |
| `gpu` | draw on the GPU (default `true`); `false` draws on the CPU |
| `[bar]` | `style` (`"pills"` / `"bubbles"` / `"full"`), `left`, `center`, `right` (module ids in order), `groups` (bubble style: modules that share a bubble), `visualiser`, `battery_percent` |
| `[clock]` | `format` (`"24h"` / `"12h"`), `date`, `seconds`, `week_starts_sunday` |
| `[sound]` | `step`, `max` (volume keys), `alerts` (alert volume %), `feedback`, `screenshot` |
| `[notifications]` | `muted`, `quiet`, `silent` (app lists), `sound`, `banner` (seconds), `urgent_in_dnd`, `quiet_while_sharing` (default `true`: while the screen is shared, recorded or mirrored, banners wait in the list without a sound; urgent ones still show), `health` (default `true`: a notice when `/` or the home folder is nearly full, by GNOME's rule of at most 5 % and 1 GB free, and when one of your systemd user units fails; units already failed when kestrel starts are not told), `pop_ups_off` (kinds of pop-up turned off: `levels keyboard devices output power copied recording`) |
| `[power]` | power by source (Settings › Power): `plugged_in`, `on_battery` (the power mode set when the charger is plugged in or out: `"power-saver"` / `"balanced"` / `"performance"`; default `"performance"` / `"balanced"`), `plugged_in_brightness`, `on_battery_brightness` (percent; absent: brightness is left alone), `saver_at` (percent: power saver turns on by itself on battery at this charge, off again with the charger; `0`, the default: never). Only a change of source (or the charge crossing `saver_at`) acts; whatever was in use on the source being left is kept here for it |
| `[look]` | `font`, `font_size`, `mono`, `mono_size`, `icons`, `cursor`; `radius` (below) |
| `[motion]` | `speed`, `reduce` (below) |
| `[hyprland]` | any Hyprland option, nested as `hl.config` nests it (written to `hypr/conf/settings.lua`) |
| `[[window_rules]]` | `class`, `float`, `size` (`"small"`/`"medium"`/`"large"`), `center`, `workspace`, `opacity`, `pin` |
| `[[devices]]` | `name`, `sensitivity` (per pointing device) |
| `[[shortcuts]]` | `keys`, `name`, `command` |
| `[plugins.<id>]` | `enabled`, and the plugin's own settings |

Bar module ids: `workspaces app island clock media weather airpods tray system updates
privacy network bluetooth volume battery notifications power` (docs/BAR.md says what each
does). An older `status` is read as `network bluetooth volume battery` plus the bell.

### Shape and motion

```toml
[look]
radius = 1.0     # every corner radius token times this: 0.5 half as round, 0 square

[motion]
speed = 1.0      # every animation: 2 twice as fast, 0.5 half as fast
reduce = false   # true: no animations, everything arrives at once
```

- `radius` scales the radius tokens (`R_PANEL` 24, `R_CARD` 12, `R_ROW` 10, `R_CONTROL` 8,
  `R_JOIN` 4). Pills stay pills, the bar's concave join (`JOIN`) and the screen frame's own
  `[frame] radius` are not scaled. Unset or 1.0 is the design as drawn.
- `speed` scales every motion token (`theme::tok` `SPRING_*`, `HOVER_*`, `CARD_*`):
  durations are divided by it, springs get stiffer by it with the same damping, so motion keeps
  its shape. 0 or less counts as `reduce`.
- `reduce = true` makes every transition arrive at once (springs, hover fades, smooth scroll,
  pulsing icons), and apps are told "reduced motion" through kestrel's portal
  (`org.freedesktop.appearance` `reduced-motion`). The visualiser is a meter, not a transition,
  and keeps moving (game mode stops it). How long things stay to be read (the island's flash,
  the OSD) is not motion and does not change.
- Both apply in one place (`theme::apply`, read through `crate::motion` and the `tok::R_*`
  functions), on start and whenever config.toml is saved.

### Snippets and the control centre

```toml
[[snippets]]
name = "addr"
text = "221B Baker Street"

[[snippets]]
name = "sig"
text = "Thanks,\nSam — {date}"

[control]
tiles = ["wifi", "bluetooth", "dnd", "caffeine", "power"]
```

- In the launcher, `;` and a name (or words of the text) lists the snippets; Enter types it
  into the app in front. `{date}` and `{time}` become today's date and the time.
- `[control] tiles` chooses the control centre's tiles and their order (Settings › Bar ›
  Control centre tiles writes it); empty means every tile.

## init.lua

Runs on its own thread with a time limit on every call, so a slow or broken script never
stalls the shell; errors show as a notification.

```lua
-- Bar sections set here replace config.toml's.
kestrel.bar { style = "pills", right = { "disk", "network", "volume", "battery", "power" } }

-- A widget: a name you can put in the bar layout.
kestrel.widget("disk", {
  interval = 60,                        -- seconds between updates (default 10)
  update = function()                   -- { text =, icon = } / a string / nil hides it
    return { icon = "hard-drive", text = kestrel.read("df --output=pcent / | tail -1") }
  end,
  click = "kitty -e btop",              -- a command, or a function
})

kestrel.on("device", function(e)
  if e.connected then kestrel.island{ icon = "headphones", title = e.name, detail = "Ready" } end
end)
```

- `kestrel.exec(cmd)` starts a program; `kestrel.read(cmd)` runs one and returns its output
  (2 s limit); `kestrel.notify(title, body)`; `kestrel.island{ icon, title, detail }`.
- Events for `kestrel.on`: `workspace {id}`, `window {class, title}`,
  `notification {app, summary, body}`, `media {title, artist, playing}`,
  `device {name, connected}`, `power {charging, percent}`, `battery {percent}`,
  `wallpaper {state, reason, path}` (sent when it changes; `state` is `playing`, `paused`,
  `failed` or `still` for a picture; `reason` says why it is paused or failed, or which screens
  hold it while others play).
- The live wallpaper: `kestrel.wallpaper.pause()` (or `pause(true)`) holds it until
  `kestrel.wallpaper.play()` (or `pause(false)`); `kestrel.wallpaper.toggle()`;
  `kestrel.wallpaper.status()` returns `{ state, reason, path }` as the event has them. The
  same as `kestrel wallpaper pause|play|toggle|status`.

```lua
-- Hold the wallpaper while a game's window has focus.
kestrel.on("window", function(e)
  kestrel.wallpaper.pause(e.class == "steam_app_default")
end)
kestrel.on("wallpaper", function(e)
  if e.state == "failed" then kestrel.notify("Wallpaper", e.reason) end
end)
```
- Icons: a name from kestrel's set (`src/ui/icon.rs`), an icon theme name, or a file path.

## Plugins

`~/.config/kestrel/plugins/<id>/`, listed and switched on or off in Settings › Plugins.

```toml
# plugin.toml
name = "Disk"
description = "Free space on /"
main = "main.lua"        # default
[settings]               # defaults; [plugins.<id>] in config.toml overrides them
path = "/"
```

The script has the same `kestrel` API as init.lua, its own globals (plugins never collide),
and its settings as the global `config` (`config.path`).

## Theme templates

`~/.config/kestrel/templates/*.toml` theme any app with kestrel's colours:

```toml
input = "foot.ini"                     # beside this file, or a full path
output = "~/.config/foot/kestrel.ini"  # where the filled-in copy goes
hook = "pkill -USR1 foot"              # optional: run when the output changed
```

Placeholders (`#rrggbb`, or `r, g, b` with `.rgb`): `{{base}} {{surface}} {{surface_high}}
{{line}} {{ink}} {{ink_dim}} {{ink_faint}} {{accent}} {{on_accent}} {{accent_soft}} {{good}}
{{warn}} {{bad}} {{info}}`, plus `{{accent_hover}}`, `{{accent_tint}}` and `{{wallpaper}}`.

## Commands

`kestrel <command>` (what keybinds call; Settings › Developer copies them):
`toggle <panel>`, `close`, `volume up|down|mute|+N|-N`, `mic mute`, `brightness +N|-N`,
`osd caps|num`, `game-mode`, `screenshot screen|region|window [copy]` (region and window are
chosen over the live screen; `copy` skips saving to Pictures/Screenshots), `record
screen|region|window [sound|mic]` (again to stop), `pick colour` (a colour off the focused
screen, live: a loupe beside a ring at the pointer, the arrows move one pixel and Shift+arrows
ten, a click or Enter copies it as `#RRGGBB`, Esc cancels; the island's card copies it as RGB,
HSL or OKLCH too), `pick text` (drag over text on the screen: it is read on this computer and
copied; also the capture panel's Text mode), `keys` (the shortcuts pressed shown at the bottom of the screen, or no longer: a
helper started through pkexec reads the keyboards while it is on and passes on only shortcuts,
never plain typing; also a switch in the capture panel's Record mode), `lock`, `open-default <kind> [path]`, `settings <page>` (Settings on a
page: `sound`, `bluetooth`, `mouse-touchpad`, `date-time`…, or a page's first word),
`timer 25m|1h30|90s|pause|resume|cancel`, `stopwatch [pause|resume|lap|cancel]`, `alarm
7:30|6:45pm|cancel` (the island shows them; the launcher takes the same words), `wallpaper
play|pause|toggle|status` (the live wallpaper: `pause` holds it until `play`; `status` says
whether it plays, on which screens it is held and why, or why it failed). Panels: `launcher overview
control calendar power clipboard emoji wallpaper keys capture monitor weather media privacy
settings` (also `wifi`, `bluetooth`, `sound` for the control centre).

`kestrel health` prints what every running service is doing: its name (`network`, `audio`,
`mpris`, …), its state, how often it was started again, and its last error with the time:

```
service     state       restarts  last error
audio       running            0
network     restarting         2  14:02:11 ended before its first reading
tray        failed             6  14:01:40 panicked: …
```

`running`: its stream is up. `restarting`: it ended or panicked and is made again after 1 s
(doubling to 30 s while it keeps failing). `failed`: it failed (panicked, or ended before its
first reading) more than 5 times in 60 s, so it is tried only once every 2 minutes until it
works again. A service whose module is switched off has no row.

**The bar from the keyboard.** `kestrel focus bar` gives the bar on the focused screen the
keyboard with its first button lit (the button's own pointer-over look; no ring). Left and Right
(also Up/Down, Tab and Shift+Tab) move along the buttons in screen order; Enter or Space presses
the lit one, and a panel opened that way takes the keyboard (Esc closes it). Esc, a click, the
same command again, or any panel opening gives the keyboard back to the app in use. It is
GNOME's Ctrl+Alt+Tab ("Switch system controls") and KDE's Meta+Alt+P ("Activate panel"): bind
it to one of those in Settings › Shortcuts, or in Hyprland's config to
`exec kestrel focus bar`. Inside panels, Tab and the arrows already move between controls; when
the control with the keyboard goes (a row's ✕ pressed with Enter), the next row takes the
keyboard, or the one before when it was the last (`ui::focus::keep`).
