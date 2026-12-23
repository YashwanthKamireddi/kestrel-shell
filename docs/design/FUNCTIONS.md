# What kestrel's surfaces do (behaviour only, no look)

**2026-12-14: no motion.** Decided: every change is drawn at once. Where a line below says
how something animates (grows, fades, springs, staggers, breathes), only the behaviour stays;
the motion is gone (docs/DESIGN.md, Motion).

The base for kestrel's own design (a call, 2026-11-19: build our own look; learn how things
work from the best shells). Every line here is behaviour: what happens, when, and why. How it
looks (shapes, colours, sizes, fonts) is decided from pictures, separately.
Source of each idea: docs/research/P3DROVFX.md (section in brackets) unless said otherwise.

## Principles (how behaviour is built)

- **One geometry, one animation**: when one value drives several dimensions (a pill and the
  room the bar keeps for it), interpolate one progress and derive everything from it; two
  animations on one size show two movements (§2, §7.13).
- **Content resize never animates the container** (a widget animates its own width; the bar
  follows exactly). Only a change of *mode* animates the container (§7.3).
- **Springs for geometry that gets retargeted mid-flight** (keeps velocity: reads as one
  physical object); curves for content fades (§5.3).
- **Decide layout on the settled size**, never on the animating one (§2).
- **Declared sizes**: a surface animates toward the size its content declares; the content is
  laid out at its final size from the first frame (§7.24, §7.26).
- **Nothing ticks while hidden**; build on open, release after close (kept a short while so a
  reopen is instant) (§1, §7.24).
- **Quiet window**: after boot, reload or unlock, state restored in bulk (workspaces,
  Bluetooth reconnecting, Wi-Fi) is not an event and announces nothing (§7.19).
- **Never move a surface out from under the pointer**; never change geometry while a mouse
  button is held (Hyprland ends the drag) (§5.3, §7.18).

## Bar

- Sections left / centre / right from config; widgets come and go with their state (no track:
  no media widget); a group fades when it empties or fills (§7.4).
- Scroll on the bar's empty left half: brightness; right half: volume (with a small hint while
  hovered); leaving closes that OSD (§7.3).
- Right click on the empty bar: a desktop menu (§7.2).
- Auto-hide (option): revealed by an edge strip (optional delay), by holding Super (100 ms),
  and held while a popup, sidebar or edit mode is open; a separate invisible surface keeps the
  exclusive zone so hiding never re-tiles windows (§7.2, §5.1).
- Over a fullscreen window the bar slides out of the way instead of blinking (§7.2).
- Layout editing (option for later): drag widgets between sections in place, with undo (§7.16).

## Widget behaviour

- **Workspaces**: a page of N around the active one; scrolling steps one per full wheel notch
  (deltas summed: one notch arrives as several events and used to skip one), within range, no
  endless walk into empty workspaces; right click: overview; numbers always or while Super is
  held (300 ms) (§7.5). The active marker changes in step with the switch (§7.5).
- **Clock**: tabular digits so the width never jumps on the minute; hover/click: calendar.
- **Status icons** (network, Bluetooth, volume, mic, notifications, VPN, keep-awake): an icon
  appears only while it has something to say (mic only when muted, VPN while connected...);
  appearing = reserve the room, then show the icon; leaving = hide the icon, then release the
  room (a glyph never clipped by a container resizing at once); state changes animate *a part
  of the glyph* (no pulses for p3dro; a call: kestrel keeps its breathing icons); nothing
  animates for 1.4 s after start (§7.8).
- **Battery**: low under 20 %, critical 5 %; "full" only if configured; charging / held at
  limit shown distinctly (§7.9).
- **Privacy**: when what is accessed changes it announces itself (camera/mic/screen), then
  shrinks to a small persistent mark while access lasts; it is a report, not a control (§7.13).
- **Media**: middle click play/pause, back/forward buttons previous/next, wheel = player
  volume; hidden while the island shows the track (§7.12).
- **Active window**: the change slides in the direction of the workspace move (§7.14).
- **System**: CPU / RAM, warning past 85 % (§7.15).

## Hover popups (every bar widget)

- Open after a 60 ms hover debounce; stay while the pointer is on the widget or the popup;
  close after a 100 ms grace (§7.4).
- Click mode (option / touch): a press toggles; a press within 350 ms of a dismissal is that
  dismissal; an outside press closes (grab armed 250 ms after opening).
- A close is never reversed halfway: a reopen during it is queued.
- Input region = the popup's resting box, not its animated one.
- Opens from the bar's side; content cards enter staggered (each a little after the previous).

## Island (the bar's centre)

- **Sources / priorities / slots** (§7.18): each activity reports itself; tiers decide the
  centre: interrupt (OSD, notification, search, session, Alt+Tab, password prompt) > transient
  (workspace, keyboard, Wi-Fi, battery announcements) > live (recording, timer) > ambient
  (media) > idle (the clock, the resting face). Inside a tier: own priority, then newest.
  Nothing is dropped: what does not fit waits (overflow).
- **Resting face**: the time, with long-running glanceable things at its ends (media: cover at
  one end, visualiser at the other so the time stays centred) (§7.22).
- **Morph**: one surface changes size between faces; the bar's centre gap follows its *live*
  width so the groups move with it (§7.18, §7.23).
- **Face change**: the old content dims and blurs out quickly, the new one comes in (one
  transition, two halves) (§7.24).
- **Hover intent**: expand after a short dwell, only if the pointer is slow (crossing is not
  aiming); collapse after a grace; nothing changes while a button is held (§7.18).
- **Explicit requests win at once**: search, session menu, overview, lock collapse whatever was
  expanded, and nothing re-expands until the pointer leaves (§7.23).
- **Notification**: a strip that grows *in place* into a card under the pointer (actions,
  copy, close); TTL paused while hovered (§7.27).
- **Bubbles** (option): an activity can sit in a small round surface beside the island; the
  island growing pulls them in, shrinking lets them out; hovering one opens it (§7.25).
- **Session menu in the island**: 4 × 2 actions, arrows/Tab/Enter/Esc, the pointer focuses
  what it hovers (§7.29).

## Control centre (right sidebar)

- A full-height sheet from the right; follows a touchpad drag directly, then settles (§5.2).
- Built while open, kept a minute after closing (instant reopen) (§5.2).
- Keyboard: exclusive while opening, then on-demand so the first outside click closes it (the
  Hyprland focus problem) (§5.2).
- Content: header (battery, session buttons), sliders (volume, brightness), quick toggles
  (resizable tiles, edit mode), notifications, calendar (§5.2).
- A toggle's details open as a page replacing the grid (Wi-Fi, Bluetooth, audio output ...),
  the grid sliding out, the page in (§7.26).

## Notifications

- Swipe sideways to dismiss: the card follows, neighbours follow elastically, past a threshold
  it goes, else springs back; grouped by app; actions; copy (§5.4).
- Popups kept clear of the bar and open sidebars by reading their live sizes (§5.4).

## OSD

- Volume / brightness / player volume shown in the island (or an edge panel); timeout
  configurable; hidden over fullscreen apps if asked (§5.5, §7.24).

## Launcher, overview

- Grows from the island; results arrive at once even while the surface animates or the user types
  fast; the workspace overview sits under the search field while the query is empty (§5.6,
  §7.23).

## Lock, session

- Lock: password in the centre, now-playing/battery around it; a wrong password shakes; an
  always-on mode (§5.9).
- Session: connected grid of actions, keyboard first (§7.29).

## Customisation (config + Settings, applied live)

- Bar: style (to design), position, auto-hide, sections and their order, per-widget options
  (numbers/dots, percentage, icons...), colour mode per widget (§7.3, §7.5).
- Island: on/off, bubbles, hover delay vs click to expand (§7.19).
- Motion: speed multiplier, reduced motion (§3).
