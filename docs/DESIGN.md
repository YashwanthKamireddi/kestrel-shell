# kestrel design

kestrel is one calm, solid surface around the screen. The bar is the top edge of that surface;
every panel grows out of the bar, under the thing you clicked, and sinks back into it. Nothing
floats, nothing appears from somewhere unexpected.

This document is the contract. Every screen is built only from the tokens and components below.
If a screen needs something that isn't here, it is added here first.

## Principles

1. **One material.** Bar, frame and panels are the same opaque `base` colour and join with
   smooth concave curves. Cards and controls inside a panel sit one step lighter (`raised`).
2. **The accent means "on".** The wallpaper's accent colour is used only for active state:
   the current workspace, a switched-on tile, a slider's fill, today's date, the focused row, the
   primary button. Never as decoration, never for headings, and not for which option of a set is
   chosen (a segment, a mode tile, a delay chip: `Kind::Chosen`, a lighter ink fill, as macOS's
   and iOS's segmented controls), so the one action that matters stands out (the pick,
   2026-11-26). Everything else is ink on surface.
3. **Every pixel is earned.** No placeholder text, no empty boxes, no controls that do nothing.
   If a value is unknown it is hidden, not shown as "Unknown".
4. **Motion answers, it never decorates.** A tap or a key gets no overshoot; only a gesture
   with momentum (a swipe let go) may settle past its place. Controls respond on hover within
   one frame; press and the keyboard show at once. Nothing animates while idle.
5. **Concentric, continuous corners.** An inner radius is the outer radius minus the padding
   between them, so curves stay parallel. Every corner is a superellipse of exponent 4 inside
   its radius (`kestrel_scene::compositor::corner_power`), as Apple's shapes and Hyprland's windows
   (Hyprland `rounding_power = 4`) are; a capsule's ends stay half circles.
6. **A 4 px grid.** All sizes and gaps come from the spacing scale.

## Tokens

### Colour (dark)

`theme::Scheme` (src/theme/mod.rs). The base is true black (AMOLED, the owner's call 2026-11-13); text
and surfaces are neutral greys; only the accent comes from the wallpaper. With a wallpaper that
has a colour of its own (Material You's source colour, enough of the picture), the accent is
Material 3's Vibrant dark `primary` (spec 2025), `on_accent` its `on_primary`, and
`accent_soft` the accent mixed 28 % into `raised`. Otherwise the roles below come from OKLCH in
the wallpaper's hue `h` (255 when it has none); surfaces take a trace of chroma only when the
picture is broadly that colour.

| Role | Lightness | Chroma | Use |
|---|---|---|---|
| `base` | black | 0 | bar, frame, panels |
| `raised` | 0.215 | 0.013 (tinted) | apps' cards and sidebars (GTK, Qt themes); in the shell, fills are ink layers (`tok` alphas) |
| `raised_hi` | 0.25 | 0.015 (tinted) | a keycap; the terminal's colour 0 |
| `raised_press` | `ink` at `PRESS` (.14) | — | a held control on clear (the state layer) |
| `line` | 0.30 | 0.012 (tinted) | hairlines, dividers |
| `ink` | 0.97 | 0.006 | primary text and icons |
| `ink_dim` | 0.84 | 0.010 | secondary text |
| `ink_faint` | 0.66 | 0.012 | tertiary text, empty dots, disabled |
| `accent` | 0.74 (0.90 without a colour) | 2c, within 0.15…0.2 (0 without a colour) | active state |
| `on_accent` | 0.18 | 0.35 × the accent's | text and icons on accent |
| `accent_soft` | 0.32 | 0.5 × the accent's | selected row, open-panel button |
| `good` / `warn` / `bad` | 0.80 / 0.84 / 0.70 | 0.13 / 0.13 / 0.17 | hues 150 / 85 / 25 |
| `info` | 0.78 | 0.12 | hue 245: connected, informational |

`Scheme::hover()` and `Scheme::selected()` are the state layer's `HOVER` and `SELECTED` ink.

### Type

Rubik (chosen 2026-11-12), one ramp (`theme::text`). Every line of the shell's own text is made
by `theme::text::run`, which sets its size's optical tracking and line height; the icon font
and emoji keep their own spacing. Weights Regular 400 (the lock clock's Light 300 aside),
Medium 500 (text's own weight), SemiBold 600 (a title, a heading: one per row). No bold.

| Step | Size | Line | Tracking (em) | Use |
|---|---|---|---|---|
| `CAPTION` | 11 | 14 | +0.005 | a second line, a value beside a slider |
| `SMALL` | 12 | 15 | 0 | the bar, secondary text |
| `BODY` | 13 | 16 | -0.003 | body; a title in a row is BODY at SemiBold |
| `HEADING` | 17 | 22 | -0.013 | panel headings, the search fields' text (macOS Title 2; the 14 between 13 and 16 read as a mistake and was dropped 2026-11-26) |
| `DISPLAY` | 32 | 38 | -0.022 | a time read at a glance (a timer's card, a pairing code) |
| `LARGE` | 48 | 56 | -0.022 | a reading that is the panel's subject (the weather's temperature) |
| `HERO` | 168 | 168 | -0.022 | the lock screen's clock (Rubik Light, `CLOCK_FONT`), set solid |

Line heights are Apple's text styles' (HIG Typography: macOS 11/14, 12/15, 13/16, 17/22; iOS
Large Title 32-34/39-41); tracking is Inter's dynamic metrics, the shape of Apple's macOS SF
tracking table (research: docs/research/REFINEMENT-2026-11-30.md). Sizes between steps
interpolate.

**Figures.** A number that changes in place (a time, a percentage, a level, a counter, a column of
values) is drawn with tabular figures (`ui::core::figures`, OpenType `tnum`): Rubik's own digits
are proportional (its 1 is 70 % of its 0), so a changing value otherwise shakes what is beside
it, and a column does not line up. Numbers in prose stay proportional.

### Space and shape

One token set, `theme::tok` (`theme::size` was merged into it on 2026-11-16); panels use the
names, never numbers. `tools/lint/tokens.sh` counts literal radii, paddings, gaps, edges, alphas,
colours and icon sizes outside `src/ui` and `src/theme`; the count is zero and must stay zero.

| Tokens | Values |
|---|---|
| Spacing `XXS…XXXL` | 2 · 4 · 6 · 8 · 12 · 16 · 20 · 24 (`INDENT` 28, `HAIR` 1) |
| Radii | `R_PANEL()` 24, `R_CARD()` 12 (= 24 − `PANEL_PAD`), `R_ROW()` 12 (concentric with the panel, as a card; 10 was almost-but-not concentric, 2026-11-26), `R_CONTROL()` 8, `R_JOIN()` 4, `FULL` (a pill). Functions since 2026-11-18: each is multiplied by `[look] radius` (default 1); pills are never scaled |
| Heights | `H_SMALL` 28, `H_CONTROL` 32, `H_ROW` 40, `H_ROW2` 48; bar `BAR` 40, its round items `BAR_ITEM` 30 |
| Panels | widths `PANEL_S` 320, `PANEL_M` 400, `PANEL_L` 560, `PANEL_XL` 860; padding `PANEL_PAD` 12; `JOIN` 16 (the concave curve to the bar) |
| Icons | `ICON_XS` 12, `ICON_S` 14, `ICON` 16, `ICON_M` 18, `ICON_L` 20, `ICON_XL` 22, `ICON_XXL` 28, `ICON_HERO` 40, `ICON_DISPLAY` 52 (the weather panel's condition). Material Symbols Rounded, filled, weight 500, from an embedded subset font (assets/fonts/kestrel-icons.ttf, built by tools/icons) |
| State layer (ink alpha) | `HOVER` .08, `PRESS` .14, `SELECTED` .14, `TONAL` .06, `FILL` .08, `FILL_STRONG` .10, `TRACK` .24 (a gauge's track; a switch's off track is `TRACK − HOVER`, `TRACK` under the pointer), `RING` .55 (a selection ring), `DISABLED` .38. Every kit control's rest, hover and press come from these through `Kind::tones` (`Scheme::hover()` is `HOVER`, `raised_press` is `PRESS`); no hand-picked alphas |

Measures that only make sense in one place (a table's columns, a fixed button width) are named
constants in that file, shared by everything that must line up with them (header and rows).

### Motion

- **Frosted surfaces never fade** (2026-11-23). The compositor blurs a region wholly or not at
  all: anything blurred that fades shows the wallpaper sharp through its glass, then the blur
  pops on. A frosted card is whole from its first frame to its last; only content inside a
  whole card may fade.
- **A surface shows with its content in one transaction.** Never commit a card visible before
  its first content (an empty card for a frame); `render::Panels::sync` adds the card's showing
  to the first content commit.

Motion tokens (2026-11-18), one named set in `theme::tok` like ii's presets. They are read only
through `crate::motion` (`Spring::to`, `motion::secs`), where `[motion] speed` and `reduce`
apply (docs/CUSTOMIZE.md). `tools/lint/tokens.sh` counts literal springs, durations and rates
anywhere outside `src/theme` and `src/motion.rs` (src/ui included).

| Token | Value | Use |
|---|---|---|
| `SPRING_OPEN` | ω 19.5, ζ 0.95 (90 % in ~190 ms, settled ~300 ms, no overshoot) | a card growing out of the island, a sheet opening |
| `SPRING_CLOSE` | ω 30, ζ 0.95 (settled ~200 ms, no overshoot) | closing; the switch's knob |
| `SPRING_SHOW` | ω 60, ζ 1 (90 % in 65 ms, settled ~110 ms) | something appearing |
| `SPRING_SNAP` | ω 24, ζ 0.86 (0.5 % overshoot) | a gesture let go: a swiped card flying out or coming back |
| `SPRING_SCROLL` | ω 30, ζ 1 | a wheel notch or a key scrolling a list |
| `SPRING_LEAD` / `SPRING_TRAIL` | ω 60 / 45, ζ 1 | the workspace pill's stretch (leading / trailing edge) |
| `SPRING_MORPH` | ω 38, ζ 0.86 (90 % in ~85 ms, done in ~120 ms, 0.45 % overshoot: ends crisply, no creeping edge) | the island changing shape, and what lies beside it with it |
| `MORPH_OUT` / `MORPH_WAIT` / `MORPH_IN` / `MORPH_BACK` | 70 / 45 / 100 / 120 ms | the island's old content fading out; its new content waiting (overlapping), then fading in; what it covered coming back once it has shrunk |
| `HOVER_IN` / `HOVER_OUT` | 70 / 120 ms | the bar's veil easing in and out (both ways in `HOVER_IN`; `HOVER_OUT` is read by nothing now); the kit's hover is at once |
| `CARD_BODY_IN` | 0.12 s | what an island card adds under the pill's row, coming in as the card grows |
| `PANEL_SEED` | 48 × 8 | the pill the OSD card and a system prompt grow from |

Not motion, so never scaled: `HOLD_FLASH` 2.2 s, `HOLD_FLASH_LONG` 4 s, `HOLD_OSD` 1.4 s,
`HOLD_EVENT` 2.8 s (how long things stay to be read), `EXPAND_GRACE` 0.25 s, `PANEL_GONE`
0.26 s, `FLING` 0.2 s and `WHEEL_IDLE` 0.12 s (swipe gestures), `METER_RISE` / `METER_FALL` /
`METER_GLIDE` (the visualiser following sound).

**The grammar** (2026-11-25, docs/research/DESIGN-REFINEMENT-2026-11-25.md). A tap or a key
gets ζ ≥ 0.95; only a gesture let go with momentum gets ζ 0.8-0.86; colour and opacity play
on a short ease-out; nothing scrolls on an underdamped spring. An element's place and size
(`El::motion`) and its tones (`El::tones`: colour, opacity, corners, shadow, scale) are two
tracks, so a hover fade never moves a box.

| What | Track | How |
|---|---|---|
| Hover in and out (the kit's controls) | tones | at once, as macOS and Windows lists light up (2026-11-25: the 70 ms fade read as a smudge following the pointer) |
| The bar's veil (Black look) | the item's opacity | `HOVER_IN` ease-out both ways |
| Press down, the keyboard arriving | tones | at once |
| Release | tones | at once (the kit); an element with its own `tones` motion eases back on it |
| A list or a page reflowing (a row found or gone, a page's height) | boxes | at once, everything together: the kit's controls carry tones only |
| A wheel notch or a key scrolling | the scrolled content (`El::glide`) | `SPRING_SCROLL` |
| A touchpad or a dragged scrollbar | the same | at once, 1:1 with the hand |
| A swipe let go | the card (`El::swipe_motion`) | `SPRING_SNAP` |
| A switch flipped | its knob's box | `SPRING_CLOSE` |
| A panel opening / closing | none: whole on its first frame, gone on the click, in place (macOS menus, Control Centre, Spotlight; the owner's call 2026-11-27, the unroll read as slow) | — |
| A panel closing | — | at once, on the click (2026-11-22) |
| The island changing what it shows | its shape, its parts' places and the bar's centre beside it (one spring); its content's opacity | `SPRING_MORPH`; old out `MORPH_OUT`, new in `MORPH_IN` after `MORPH_WAIT` (the Dynamic Island's two tracks; the owner's call 2026-11-26, after the neighbours stopped sliding against it) |
| An island card growing / going back | the card's box | `SPRING_OPEN` / `SPRING_CLOSE` |
| The active workspace | the pill's edges | `SPRING_LEAD` / `SPRING_TRAIL` |
| OSD / flash | — | held for its `HOLD_*` |

## Layout

```
╭─────────────────────────────────────────────────────────────────────────╮
│ ⌘  ● ━━ ● ·  kitty — ~/Projects      16:06 · Thu 12 Nov    ♪ title  ▣ ▣  ⌔ ᛒ ◖ 82%  🔔  ⏻ │
│╭───────────────────────────────────╮     ╭───────────────╮               │
││                                   ╰─────╯   calendar     │               │
```

- **Left:** launcher button, workspaces (dots; the active one is a wide accent pill), active
  window title.
- **Centre:** time (SemiBold) and date (dim). Opens the calendar.
- **Right:** now-playing chip (opens media), tray icons, a status cluster (network, Bluetooth,
  volume, battery; opens the control centre), notifications bell, power.

A button whose panel is open shows `accent_soft` behind an `accent` icon.

## Panels

| Panel | Width | Contents |
|---|---|---|
| Control centre | 360 | header (battery, lock, power); 2×3 tiles (Wi-Fi, Bluetooth, Do not disturb, Night light, Caffeine, Power mode); card of sliders (volume, microphone, brightness). Wi-Fi, Bluetooth and the volume output open sub-pages inside the panel |
| Media | 380 | art, title, artist, player; seek bar with times; previous / play-pause / next. Player chips only when two different things play at once |
| Calendar | 320 | today's time and date; month grid; today is an accent circle |
| Notifications | 380 | header with Do not disturb and Clear all; cards grouped by app; empty state |
| Tray menu | ≥ 220 | the app's menu: rows with icons, checks, separators; sub-menus slide in |
| Power | 220 | Lock, Suspend, Log out, Restart, Shut down; destructive rows confirm on a second click |
| Launcher | 560 | search field; app results with icons, then open windows, the apps' own actions and files used lately; sums and conversions (units, time zones, dates, currency) answered on top; Ctrl+K or a right click on a window row shows its actions in the same rows; `=` calculator, `>` command, `:` clipboard |
| Toasts | 380 | the notification card, under the bell, auto-dismissed |
| OSD | 240 | icon, level bar, value; under the clock |
| Quick Look | the list's | Space on a file in the file picker or the launcher (once the arrows or a click are on the list): the picture or the first lines (monospace) on a tonal `R_CARD` card with the name and facts under it, or the file's card (hero icon, name, kind, size, modified); in the list's place at its size, so nothing else moves; shown once made, Space or Esc closes it at once |

## Enforcement and interaction states (2026-11-15)

The contract above was right; the code drifted from it. Measured on 2026-11-15: 94 literal radii
in 15 values (2…20, against the contract's 24 / 12 / 10 / 8 / pill), 214 literal paddings, 283
literal gaps and 87 hand-picked `.colors(rest, hover, press)` triples with ~15 different ink
alphas. So nothing looked quite like anything else. Popular shells prevent this by rule (Noctalia and DMS
forbid raw values); kestrel does it with a lint.

**Tokens in code.** `theme::tok` holds this document's scales as named constants: spacing
(`XXS 2 · XS 4 · S 6 · M 8 · L 12 · XL 16 · XXL 20 · XXXL 24`), radii (`PANEL 24 · CARD 12 ·
ROW 12 · CONTROL 8`, pill = half the height), control heights, state alphas, motion. Panels use
these names, never numbers.

**One state layer** (Material 3's model, as Caelestia and ii use it): every interactive element is
drawn by `ui::control`, and its hover / pressed / selected looks come from the same ink alphas
laid over its container:

| State | Ink over the container | Timing |
|---|---|---|
| Hover | 0.08 | at once, in and out (2026-11-25; it eased over 70 ms before) |
| Pressed | 0.14 | at once |
| Selected / open | 0.14 | at once |
| Disabled | content at 0.38 | no hover |

Fills at rest have three levels (`tok`): `TONAL` 0.06 (fields and their edge, chips, quick-settings tiles), `FILL` 0.08
(slider and meter tracks, picture placeholders), `FILL_STRONG` 0.10 (an icon's circle on a
card). Fields, keycaps and app icons are one kit function each (`ui::input_style`,
`ui::keycap`, `ui::app_icon`). `tools/lint/tokens.sh` also counts struct paddings
(`top: 10.0`), spacer gaps (`Space::new().height(8)`) and ink alphas, so none of them drift
back.

The motion table above said hover fades in over 110 ms; it later snapped on instantly (the "no
lag" rule), which made clear-at-rest buttons (Clear all, ×) flash a pill out of nothing as the
pointer crossed them: the "cheap and glitchy" hover seen in a recording of 2026-11-15. 70 ms keeps
it instant to the eye without the pop.

**Disabled.** A button that cannot be pressed is `ui::button(s, words, Pill, None)`: its words at
`DISABLED` (.38) and a filled button's fill a .12 ink layer (Material 3's disabled state). No
panel draws its own disabled look.

**Keyboard.** The keyboard's place is the control's pressed tone, shown at once (no ring, no
animation: keyboard selection in Raycast and Spotlight); Tab and the arrows move it
(`panels::focus_step`, `ui::focus`), scoped to the open panel or window. When its control
goes (a row removed), the same kind of control nearest its place takes it: the next row, or
the previous after the last (`ui::focus::keep`, at every panel's and Settings' root). The bar
is reached with `kestrel focus bar` (docs/CUSTOMIZE.md); a bar button shows the keyboard as
it shows the pointer (its veil lifts), since its press has no tone of its own.

**Components.** Buttons come in four variants only (Primary: accent fill · Tonal: faint ink fill ·
Ghost: clear at rest · Danger), plus the icon button, chip, row, card, section heading, field,
switch, slider and segmented control. A screen built from anything else adds it here first.

**The check.** `tools/lint/tokens.sh` counts literal radii, paddings, gaps and colour triples
outside `src/ui` and `src/theme`; `make check` fails if a count rises above the recorded baseline,
which only goes down as panels move onto the kit.

## Nothing moves under the pointer (2026-11-15)

A list that is open keeps its rows where they are: Wi-Fi networks and nearby Bluetooth devices
are sorted when their page opens, then found ones join at the end and lost ones drop out
(`control::keep_order` / `in_order`); a rescan used to reorder them by signal or name under
the pointer. A change the user started holds the picture they chose until it lands: switching a
Bluetooth mode keeps the device and the new mode shown while PipeWire rebuilds the output
(`App::mode_switch`), instead of flashing the speaker for a second.
