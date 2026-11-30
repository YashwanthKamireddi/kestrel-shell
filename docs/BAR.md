# The bar

How kestrel's bar is built, and the rules every module follows. Researched against macOS's
menu bar (each status item its own button and menu; Settings › Control Centre: show / show
when active / don't show; reorder), COSMIC's panel (start / centre / end segments of separate
applets, added, removed and reordered in Settings) and KDE's system tray. Windows and GNOME
merge network, sound and battery into one button; kestrel does not: one function, one button.

## Principles

1. **One function, one button.** Network, Bluetooth, sound, battery and notifications are
   separate modules. Each opens its own page of the control centre (or its own panel), so a
   click goes straight to what was clicked.
2. **Every module is the same kind of thing.** A module is a file in `src/modules/` with one
   entry in the registry (`modules::MODULES`): its id, its name in Settings, its icon, its
   default section, its options, and its view. Adding a module is adding a file and a line.
3. **Settings arranges everything.** Settings › Bar edits the layout: modules in Left /
   Centre / Right, in order, moved between sections, added and removed; each module's options
   under it. Nothing needs the config file by hand (it stays the source of truth: `[bar]`).
4. **One design language.** Every module is drawn on kestrel's own core from the same pieces
   (`modules::kit`: `chip` and `round` buttons at `tok::BAR_ITEM`, their states, `tok::ICON`
   icons, `text::SMALL` labels, a panel opened under the button pressed), so heights, padding,
   hover and pressed states match everywhere. The bar's lanes and styles are
   `shell::core_bar`.
5. **Nothing costs anything while hidden.** A module only asks for the services it needs
   (`modules::needs`); a module not in the layout runs nothing.

## Modules

| id | Shows | Click | Other input |
|---|---|---|---|
| workspaces | workspaces, open apps' icons | switch workspace | scroll: next/previous |
| app | focused app's name | — | — |
| island | time, date, music visualiser, OSD | dashboard | — |
| clock | time (without the island) | calendar | — |
| media | music (pill: a bubble) | media panel | — |
| weather | temperature, icon | weather panel | — |
| airpods | AirPods battery ring | AirPods panel | — |
| tray | tray icons | per icon | per icon |
| system | CPU and memory | system monitor | — |
| updates | pending updates (when any) | Settings › Updates | — |
| privacy | one capsule: screen / camera / microphone in use; click: who uses them, and recently | — | — |
| network | Wi-Fi strength, Ethernet, offline | control centre › Wi-Fi | — |
| bluetooth | on / connected (when on) | control centre › Bluetooth | — |
| volume | output level | control centre › Sound | scroll: volume; middle: mute |
| battery | charge (optional %) | control centre › Power | — |
| notifications | bell: unseen count, Do not disturb | notifications at the island | — |
| power | power button | power menu | — |

`status` (the old combined button) is read as `network, bluetooth, volume, battery`, so an
older config keeps working and shows the separate buttons.

## Pills

Three styles (`[bar] style`, also in Settings → Bar):

- `pills`: each section (left, centre, right) is one floating pill with its modules' buttons
  inside; the island is the centre's own pill.
- `bubbles`: a floating bubble per module; neighbours of one `[bar] groups` entry share one
  (the default groups the status buttons the way macOS keeps its status items together).
- `full`: one band across the top, joined to the screen frame.

Buttons are bare in all of them: only an active one turns the accent. Weather and music show
inside the island in the pill style (whatever the lists say), and when they are not listed;
otherwise they are modules of their own.
