# The bar

How kestrel's bar is built, and the rules every module follows. Researched against macOS's
menu bar (each status item its own button and menu; Settings › Control Centre: show / show
when active / don't show; reorder), COSMIC's panel (start / centre / end segments of separate
applets, added, removed and reordered in Settings) and KDE's system tray. Windows and GNOME
merge network, sound and battery into one button; kestrel does not: one function, one button.

## Principles

1. **One function, one button.** Network, Bluetooth, sound, battery and notifications are
   separate modules. Each opens its own page of the Desk (or its own panel), so a
   click goes straight to what was clicked.
2. **Every module is the same kind of thing.** A module is a file in `crates/kestrel-surfaces/src/modules/` with one
   entry in the registry (`modules::MODULES`): its id, its name in Settings, its icon, its
   default section, its options, its view, and where a click on it leads (`opens`, a
   `panels::registry::Route`: its one press is `kit::opens`; a key opening that route hangs it
   under this item, and the island's parts declare theirs in `parts`). Adding a module is
   adding a file and a line.
3. **Settings arranges everything.** Settings › Bar edits the layout: modules in Left /
   Centre / Right, in order, moved between sections, added and removed; each module's options
   under it. Nothing needs the config file by hand (it stays the source of truth: `[bar]`).
4. **One design language.** Every module is drawn on kestrel's own core from the same pieces
   (`modules::kit`: `chip`, `round` and `capsule` buttons at `tok::BAR_ITEM`, their states;
   the kit's types for the rest: words and figures by role, `Body` (the clock `BodyStrong`),
   numbers from `ui::fmt`, glyphs at the body's 16, a state's colour on a mark only
   (`kit::tinted`), never on words; a panel opened under the button pressed), so heights, padding,
   hover and pressed states match everywhere. The bar's lanes and styles are
   `shell::core_bar`.
5. **Nothing costs anything while hidden.** A module only asks for the services it needs
   (`modules::needs`); a module not in the layout runs nothing.

## Attention levels (kestrel 2, DESIGN-v2 §3)

Every module declares its level from its state (`modules::Info::level`, `modules::kit::Level`);
the bar draws only what is above level 0, so a quiet machine has a quiet bar (Omarchy's Waybar
hides a module with nothing to say; macOS shows Bluetooth only when asked).

| Level | Look | |
|---|---|---|
| 0 hidden | not drawn | nothing to know |
| 1 ambient | `ink_dim` | useful at a glance |
| 2 notable | `ink` | changed, worth knowing |
| 3 needs you | `ink` and a count, in the island | asks for an action (`App::attention`, below) |

The accent means "on" only (DESIGN-v2 §11, B1): the current workspace, a slider's fill. A
count (the bell's, the agents') is ink.

**The island is the one level-3 slot** (`app::attention`): the agent waiting longest for you,
then a timer with under a minute left, then the battery under 10 % and draining, then a
mistake in Hyprland's configuration (its file and line). A press acts: the agent is shown
(`kestrel agent next`, and the island then offers Back to where you were), the timer's card
opens, the Desk opens, the file opens. A key-binding mode in force (Hyprland's submap, a
virtual machine taking every key) is said in the island with the keys that leave it.

Every bar button takes the pointer up to the screen's top pixel row (`El::reach_top`): the
pointer thrown at the top edge lands on the button under it, in every style (Fitts).

The wheel over the bar's empty left half sets the brightness (it has no item in the bar); the
volume has one wheel, its own item's (the empty right half was a second path, gone 2026-12-15).

## Modules

| id | Level 0 (hidden) | Ambient | Notable | Click | Other input |
|---|---|---|---|---|---|
| command | — | the magnifier | — | Command (the launcher) | — |
| workspaces | — | numbers, open apps' icons; the current one an accent circle | a window asking for attention: a red dot | switch workspace | scroll: next/previous; right: overview |
| app | no focused window here | its app's name | — | — | — |
| island | — | time, date, visualiser, timers | the pop-ups, flashes; level 3 above | the Desk's Today (its music: Now; a timer: Now) | wheel on a level |
| clock | the island is in the bar | time (ink, SemiBold), date | — | the Desk's Today | — |
| media | nothing plays (or the island holds it) | — | cover and title | the Desk's Now | — |
| weather | not known yet (or the island holds it) | icon and temperature | — | the Desk's Today | — |
| airpods | not connected | — | charge ring | the Desk's AirPods page | — |
| tray | no tray app | icons | — | per icon | per icon |
| system | nothing slows the desktop (a busy CPU alone is not a reason) | — | the app slowing it: the desktop waited 250 ms+ in 3 s for a CPU, memory or the disk, or one app kept a whole core busy on its own for a minute (not one started from a terminal); a warning-colour mark and its name | Show: Command's Running scope on that app (End, Tell me when it ends; the machine beside it) | — |
| updates | none, or a focus session | — | package and count | Settings › Updates | — |
| running | no dev server (a port held by a program started from a terminal) and no container | — | server glyph and how many (orange: reachable from the network) | Command on what runs | — |
| agents | no session | all done | at work (accent mark), failed (red) | the Desk's Agents | — |
| netspeed | — | up and down | — | — | — |
| privacy | nothing in use | — | a recording (stop mark, running time), screen, camera, microphone, dictation making its text | who uses them; the stop mark stops the recording | — |
| network | no NetworkManager | Wi-Fi strength, Ethernet | offline, a sign-in page, limited | the Wi-Fi page | — |
| bluetooth | off, or on with nothing connected | — | a device connected | the Bluetooth page | — |
| volume | — | the level's glyph | muted, or no output | the Desk | scroll: volume; right: mute |
| battery | no battery | charge (optional %) | under 15 % draining (its glyph red); under 10 % it is also the island's | the Desk (its Power line) | — |
| notifications | the island is in the bar (it holds the bell) | a bell | unseen (count in ink), Do not disturb | the Desk's Notifications, under the bell | right: Do not disturb |
| power | — | the power button | — | power menu | — |

The colour picker left the bar on 2026-12-14 (Command's "Pick a colour" row, `kestrel pick
colour`); a config that still lists `picker` is read without it (`config::migrate`). With the
island in the bar, `clock` and `notifications` entries (which drew nothing beside it) are read
without them too (2026-12-15).

A fresh install's bar: `command`, `workspaces`, `app` on the left, the island in the centre,
the status on the right. A config that lists its own bar keeps it.

`status` (the old combined button) is read as `network, bluetooth, volume, battery`, so an
older config keeps working and shows the separate buttons.

## Styles

Two styles (`[bar] style`, also in Settings → Bar):

- `full` (the default): one band across the top, joined to the screen frame; what hangs from the
  bar (the Desk, menus, pop-ups) is joined to the band.
- `bubbles`: a floating bubble per module; neighbours of one `[bar] groups` entry share one
  (the default groups the status buttons the way macOS keeps its status items together).

The pill style went on 2026-12-15; a config or script still naming `pills` gets `bubbles`.
Buttons are bare in both: only "on" turns the accent (the current workspace). Weather and music
show inside the island when they are not listed; otherwise they are modules of their own.
