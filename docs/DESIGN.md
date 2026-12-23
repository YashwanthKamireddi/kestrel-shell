# kestrel design

This document is the contract for kestrel 2. Every surface is built from the kit and the system
below, and nothing else; if a surface needs something that is not here, it is added here first.
The reasoning and the measurements behind each value are in docs/DESIGN-SYSTEM-2026-12-14.md
(cited as DS §n); the structure is docs/DESIGN-v2-2026-12-14.md (§11 overrides the rest of it);
the order surfaces move onto the system is docs/MASTER-PLAN-2026-12-14.md §3. What still breaks a
rule today is listed in DS Part IV and docs/LESSONS.md, and is fixed as each surface moves.

## Principles

1. **Three places, one model.** The bar shows state; the Desk (Super+A) holds the daily controls
   and the first rows of each list; Command (Super) finds and acts. Overview, capture, Settings,
   the lock and the system's questions stay their own surfaces. Every thing has actions from one
   registry, so every button is also a key, a verb, a Lua call and an MCP tool (DESIGN-v2 §2).
2. **The accent means "on", and nothing else** (DESIGN-v2 §11 B1): a switch, a tile, a playing
   state, the current workspace, a level's fill, today's date, the primary button. Not what
   needs the user, not what is chosen from a set, never words: an "on" row shows the accent on its
   mark and its words stay `ink`. State colours (`good`, `warn`, `bad`, `info`) colour marks,
   never the words beside them, so meaning never rests on colour alone.
3. **One home per thing** (DS §9). The home is the one place with the thing's full controls;
   anywhere else is a pointer (its icon and one value, in the home's format) whose press opens
   the home. A control sits on the row of the reading it changes; sections are named for their
   subject; the most used comes first; at most seven sections per surface, five rows per list,
   nine actions per menu. Preferences live in Settings, never live state.
4. **Replace, never add.** A new place ships with every entry point redirected to it; the old
   one is deleted at parity (DESIGN-v2 §11 rule 1).
5. **Attention by level** (DESIGN-v2 §3). Level 0 is not drawn; 1 is ambient (`ink_dim`); 2 is
   notable (`ink`, an icon appears); 3 needs the user and lives only in the island, as ink plus a
   count. A quiet machine has a quiet bar.
6. **The hairline discipline** (DESIGN-v2 §8): structural edges are felt, not seen (`RULE`,
   `OUTLINE`); state edges are seen (`KEY_EDGE`, ≥ 3:1); three inks; tables rather than cards;
   tabular figures for what changes; one primary per view.
7. **States are drawn one way everywhere** (DS §6): one hover, one press; chosen is a fill;
   the keyboard's place is a fill plus an edge (DESIGN-v2 §11 B2). Keyboard ≠ pressed ≠ chosen.
8. **No motion.** Every change is drawn at once: nothing grows, fades, slides, springs, pulses
   or turns (a call 2026-12-14). A value that follows a live source (the visualiser, a level
   meter) or the hand (a touchpad scroll, a dragged slider, a swiped card) is not motion.
9. **Every pixel is earned.** No hint text, no instructions under a control, no tooltips. An
   unknown value is hidden, not "Unknown". A plainly empty list shows one faint glyph and no
   words; a failed state says why in one plain line.
10. **Nothing moves under the pointer.** An open list keeps its rows where they are: found ones
    join at the end, lost ones drop out (`control::keep_order`); a change the user started holds the
    picture the user chose until it lands (`App::mode_switch`).
11. **Concentric, continuous corners.** An inner radius is the outer one minus the inset between
    them; every corner is a superellipse of exponent 4 (`kestrel_scene::compositor::corner_power`,
    as the user's windows' `rounding_power = 4`); a capsule's ends stay half circles.
12. **One grammar** (DESIGN-v2 §4, §11 rule 4). Typing filters; ↑↓ move; Tab and Shift+Tab move
    between sections or scopes; Enter does the default; Ctrl+K and a right click always open the
    thing's actions and never act; Ctrl+D is a row's destructive action (Raycast's Remove
    chord), asked first on a live thing, while Delete and Ctrl+X stay with the text field;
    Alt+1…9 the Nth row; Space Quick Look; Esc back one level, then close. Hover lights a row,
    a click is Enter. Each kind of thing's other actions are on fixed chords (the Thing →
    Actions table, `launcher::actions::chord`): Shift+Enter copy, Ctrl+Enter a new window or a
    terminal, Ctrl+N a new session, Ctrl+C a path, Ctrl+O its folder, Ctrl+S and Ctrl+P a
    clip's stack and pin; the menu and the detail print them.

## The system

### Type (DS §1)

Every line of the shell's text is a **role** (`theme::Role`), never a size. A role carries its
size, line box (single line), wrapped leading, weight, tracking, figures and face.

| Role | Size / line / wrapped | Weight | Tracking (em) | Figures | Use |
|---|---|---|---|---|---|
| `Caption` | 11 / 14 / 16 | W1 | +0.005 | tabular when it changes | a row's second line, a time beside a title, a unit, a count, a keycap's text |
| `Label` | 11 / 14 / 16 | W2 | +0.02 | | a section's name (sentence case); a reading's name over its value |
| `Body` | 13 / 16 / 20 | W1 | −0.003 | tabular when it changes | a row's title, the bar's words, button words, field text, a notification's body |
| `BodyStrong` | 13 / 16 / 20 | W2 | −0.003 | tabular when it changes | the one title leading a row whose other words are `Body`; the bar's clock |
| `Title` | 17 / 22 | W2 | −0.013 | | a surface's or page's heading, a detail's name |
| `TitleL` | 22 / 26 | W2 | −0.018 | tabular | a section's subject reading (a timer, a pairing code); the lock's date |
| `Display` | 28 / 34 | W1 | −0.01 | tabular | a card's subject (the clock card's time) |
| `DisplayL` | 48 / 56 | W1 | −0.01 | tabular | a panel's subject (the temperature) |
| `Hero` | screen height × 0.155, solid | Light 300 | −0.01 | tabular | the lock's clock only |

- **Faces.** Inter for the roles up to 22 px and Inter Display from 28 px and for the lock's
  clock (decision D1): Inter 4.1's hinted static cuts, embedded and renamed so the system's
  Inter never stands in, `cv05` and `cv08` built in, `tnum` per run (`render::TEXT_FAMILY`,
  `render::DISPLAY_FAMILY`, tools/fonts/build.py). The theme names them in one place,
  `theme::text::Face`; the text face is every run's default family. Apps are given an
  installed face, `theme::FONT_NAME` (Rubik, from the package's ttf-rubik-vf).
- **Weights.** Two per surface: W1 Regular 400 (`theme::W1`; light text is drawn at its weight
  since the renderer corrects coverage) and W2 SemiBold 600; the lock's clock Light 300. No
  Bold.
- **Tracking** follows Inter's dynamic metrics, −0.0223 + 0.185·e^(−0.1745·px) (rsms), for the
  text cut up to 22 px; the display cut starts at −0.01 em, to be set from a rig shot, because
  Inter Display is drawn tighter already (Apple's own table turns positive above 24 pt for the
  same reason: DS §1.5).
- **Limits per surface:** three text sizes plus one display size, two weights, three inks, two
  faces. A size step always comes with a weight or ink step; hierarchy is position, then
  weight, then ink, then size.
- **Figures.** A number that changes in place or stands in a column is tabular, in the role's
  own face (numbers never change face to line up): `ui::figures` draws a `ui::Figure`, which
  only `ui::fmt` makes (45%, 26°, a narrow no-break space before units, "1 h 5 min", ages,
  the user's 12/24 h choice, Mb/s for bits and MB/s for bytes, decimal kB/MB/GB). Numbers in prose stay
  proportional.
- **Machine text** (hashes, paths, commands, keys, addresses) is the only text in `[look] mono`
  (`theme::mono`), at a caption's or a body's size, untracked, tabular: `ui::machine`. Never
  numbers in general, section names, dates or temperatures.
- **Words.** Sentence case everywhere (Title Case only for proper names). Buttons are verbs that
  say what happens ("Forget", "Join"); a destructive one names its thing when it confirms. An
  ellipsis only when the command asks for more before acting ("Rename…") or for a state in
  progress ("Connecting…"). Typographic punctuation: ’ “ ” × – ·. One name per thing everywhere
  ("Airplane mode", "Do not disturb", "End").
- **Truncation** by measured width only: at the end for prose, in the middle for paths and file
  names. Never for a name a container is sized around (a tile's, a section's, a button's).

### Colour (DS §3)

`theme::Scheme` (crates/kestrel-kit/src/theme/mod.rs). The base is true black (a call 2026-11-13); text and
surfaces are neutral greys; only the accent comes from the wallpaper (Material 3's Vibrant dark
`primary` from the wallpaper's source colour when it has enough colour, else OKLCH in its hue).

| Role | OKLCH L | Use | Target |
|---|---|---|---|
| `base` | black | bar, frame, panels | |
| `ink` | 0.97 | `Ink::Primary`: anything | APCA Lc ≥ 90 |
| `ink_dim` | 0.84 | `Ink::Secondary`: second lines, values, section labels | Lc ≥ 75 |
| `ink_faint` | 0.70 | `Ink::Tertiary`: words that can be inferred (counts, units, separators), never a section's name or the only carrier of a fact | Lc ≥ 45 (Lc 50) |
| ink × `DISABLED` .38 | | `Ink::Disabled`: what cannot be pressed | |
| `accent` | 0.74 (0.90 without a colour) | `Mark::On` only | |
| `on_accent` | 0.18 | `Ink::OnAccent`: words and glyphs on the accent | |
| `good` / `warn` / `bad` / `info` | 0.80 / 0.84 / 0.70 / 0.78 | `Mark::{Good, Warn, Bad, Info}`: marks only | |
| `raised`, `raised_hi`, `line`, `accent_soft` | | apps' themes (GTK, Qt, terminals); in the shell, fills are ink layers | |

- **Text has no accent ink.** `theme::Ink` has no accent; the accent is reached only through
  `theme::Mark::On` (a mark's well, a level's fill, a switch).
- **Edges:** `RULE` .08 between a surface's parts and under a heading; `OUTLINE` .12 a surface's
  own edge; `KEY_EDGE` .40 the keyboard's place (3.15:1 over the fill under it; neutral, never a
  colour).
- **The frost** (`theme::material`, one token pair): the shell is light frosted glass, `base`
  at `GLASS` .42 over the compositor's blur, rising over a light wallpaper only as far as its
  words need (`ink` Lc 75 and `ink_dim` Lc 60 over the wallpaper's lightest blurred region,
  within [.42, .65]: a snow wallpaper .65, a lake .61); the apps kestrel themes are calm and
  near-opaque, `APP_TINT` .80 (Windows 11's Mica principle), at least `GAP` .15 denser than the
  densest shell, so the two never read as one material (calls 2026-12-15: first "the app and
  the shell merge", then "the shell is too dark"). Over apps the shell casts a still shadow
  (`LIFT_BLUR` 20, `LIFT_FALL` 10, `LIFT_SHADOW` .45); a floating sheet also has its `OUTLINE`
  edge, a sheet joined to the frame none (the frame has none: an edge on the sheet alone read
  as stray lines down its sides). Black: one black for shell and apps, the shadow sets the
  shell apart. Glass is whole or gone: the compositor blurs a region wholly or not at all, and
  the region covers every pixel a shape touches (inscribed, its curves showed a see-through
  line).

### Space, height, width, shape (DS §2, §4)

| Scale | Steps |
|---|---|
| `Space` | `Tight` 4 (an icon and its number; one chord's keycaps) · `Related` 8 (one group; a dense row's inset) · `Inset` 12 (a surface's padding; a row's sides; an icon and its words) · `Group` 16 (two groups in a section) · `Section` 24 (two sections with no rule between; above a page's first section) · `None`. 2 px exists only inside the kit, as an optical correction |
| `Height` | `Key` 20 · `Small` 24 · `Control` 32 (buttons, fields, chips, dense rows, a section's heading) · `Row` 40 (a list row; the bar) · `Row2` 48 (a two-line row) · `Header` 56 (the Command query, a sheet's head): a line box plus equal padding. Two densities per surface (dense `Control`, regular `Row`/`Row2`), never mixed in one list |
| `Width` | `Menu` 320 · `Panel` 400 · `Large` 560 · `Wide` 860; a surface fits its longest typical content at its role's size without cutting a name |
| `Surface` | `Panel` 24 round, `Inset` in · `Sheet` 16, `Related` in · `Card` 12, `Related` in. `inner()` is the radius of what sits on its inset: 12, 8, 4 |
| `Shape` | `Of(Surface)`, `On(Surface)` (concentric), `Sized(Height)` (a standalone control: up to 20 → 4, 24 → 6, 32 and up → 8), `Pill` (a capsule by meaning: a switch's or level's track, the island) |

The space between unrelated things is at least twice the space between related ones. Columns
line up across rows: one lead slot per surface, headings at the titles' x. Every radius follows
`[look] radius` (default 1); pills never scale. Hairlines are one device pixel.

**Icons** (DS §5) are sized by the text they sit with, their box that text's line: 14 beside
`Caption`/`Label`, 16 beside `Body`, 20 beside `Title`, 24 beside `TitleL`, 40 for a surface's one
glyph. Material Symbols Rounded from an embedded subset (assets/fonts/kestrel-icons.ttf, built by
tools/icons). Wells are derived: a body icon plus `Tight` (24), plus `Related` (32), a `TitleL`
icon plus `Related` (40). Weather's illustrated icons are pictures, sized as pictures.

### States (DS §6)

One table for every control (`ui::control::Kind::states`), ink over the control's container,
drawn at once:

| State | Look |
|---|---|
| Rest | the kind's fill: clear (`Ghost`), `TONAL` .06 (`Tonal`), `CHOSEN` .10 (`Chosen`), the accent (`Primary`) or `bad` (`Danger`) |
| Hover | + `HOVER` .06, the same for every kind |
| Pressed | + `PRESS` .14 |
| Chosen (one of a set; a list's row while its menu is open) | `CHOSEN` .10, no edge |
| Keyboard's place | the hover fill plus a 1 px `KEY_EDGE` .40 edge inside (on an accent fill, in `on_accent`) |
| On | the mark in the accent; the words stay `ink` |
| Disabled | content × .38, a filled button's fill a .12 ink layer; no hover, no press |
| Error | a `bad` mark, `ink` words saying why |

### Keyboard

The keyboard's place is moved by Tab and the arrows, scoped to the open surface
(kestrel-ui's `input/focus.rs`); when its control goes, the one after its place takes it, else
the nearest before it.

### Time

Times that remain are how long something stays to be read or how a gesture is recognised, not
motion: `HOLD_FLASH` 2.2 s, `HOLD_FLASH_LONG` 4 s, `HOLD_OSD` 1.4 s, `HOLD_EVENT` 2.8 s,
`HOLD_ASK` 20 s, `EXPAND_GRACE` 0.25 s, `PANEL_HANDOVER` 0.3 s, and `METER_RISE` / `METER_FALL` /
`METER_GLIDE` (the visualiser following sound). A surface shows with its content in one
transaction, never as an empty card for a frame (`render::Panels::sync`).

## Layout

```
╭──────────────────────────────────────────────────────────────────────────╮
│ ⌘  1 2 3  kitty — ~/Projects        ◖ island ◗  16:06 Thu 12 Nov     ᯤ ◖ 82% ⏻ │
╰──────────────────────────────────────────────────────────────────────────╯
                       ╭─ Command (Super) ─────────────╮          ╭─ Desk ──╮
                       │ query · scope chips            │          │ Quick   │
                       │ results       │ detail         │          │ Now …   │
                       ╰───────────────────────────────╯          ╰─────────╯
```

- **The bar** (`Height::Row`): left, the Command button (a fresh install's), the workspaces (the
  current one `Mark::On`) and the focused app's name; centre, the island (the one level-3 slot)
  and the clock (`BodyStrong`, tabular); right, what has something to say at its level (docs/
  BAR.md), then power. Bar buttons take the pointer up to the screen's top pixel row
  (`El::reach_top`). Nothing in the bar marks an open panel with the accent.
- **The island** is the bar's attention slot (`app::attention`, at most one item: the oldest
  waiting agent, then a finishing timer, then low battery): an outlined capsule with a glyph, a
  `BodyStrong` name, a `Caption` line and a count, in ink. Its press and the Desk's Enter act
  on it.
- **The Desk** (Super+A, `Width::Panel`): one column of sections in a `Sheet` (floating bar
  styles) or the frame's widened right side (`full` style), scrolled when taller than the
  screen. Each section is `ui::section` (its `Label` name and an aside on a `Control` heading,
  its rows, hidden when empty) and sections are parted by rules (`ui::sections`). Quick is a
  table of tiles, two to a line so no name is cut, a press switches, a chevron opens the tile's
  page; a level is a `Pill` track filled in its `Mark` with its knob and its "62%". A section can
  open its page in the column's place, with a back row. Its target structure is DS §13
  (decision D3).
- **Command** (Super, `Width::Wide`): a `Sheet` a little above the screen's centre, one size
  whatever the results. The query on top (`Height::Header`, `Title` at W1); the scope chips
  (every prefix is a chip with its prefix drawn faint); results on the left (480: rows
  `Height::Row`, a `Well::Small` mark, the title with what was typed set W2, a `Caption` line or
  `machine` text for a place, an Alt+N keycap) grouped under `Label` headings; the selected
  thing's detail on the right (380); Ctrl+K its action menu (`Width::Menu`, solid
  `Scheme::menu`, `OUTLINE` edge). The clipboard (Super+V) and emoji (Super+.) are its scopes.
  Each keystroke and move draws within 50 ms (KESTREL_TRACE `command key` to `frame`).
- **System surfaces** (lock, prompts, approval, power, tray, privacy, OSD, banners, markup,
  Quick Look, the file chooser): the same kit; each is a `Sheet` or a `Card` in the hairline
  discipline. The never-die ones run in their own process.

## The kit

crates/kestrel-kit is the kit: its `ui` the views, its `theme` the tokens. Panels are assembled only from them.

**Typed API** (`ui::*`, DS §16), in which a wrong value does not compile:

| | |
|---|---|
| Text | `ui::text(s, words, Role, Ink)`, `text_cut` (cut at its box), `paragraph(…, width)` (wrapped at the role's leading) |
| Figures | `ui::figures(s, &Figure, Role, Ink)`; a `Figure` comes only from `ui::fmt` |
| Machine text | `ui::machine(s, words, Machine, Ink)`, `machine_cut`, `machine_paragraph`; `Machine::{Caption, Body}` |
| Icons and marks | `ui::icon(s, Icon, Role, Ink)`; `ui::mark(s, Icon, Well, Mark)`, `Well::{Small, Medium, Large}` |
| Layout | `ui::row(Space)`, `ui::stack(Space)`; on any box (`ui::Kit`): `.tall(Height)`, `.wide(Width)`, `.inset(Space, Space)`, `.shaped(Shape)` |
| Column | `ui::Column` (`DESK`, `LIST`, `MENU`) owns a surface's content edge: `side()` where a row's fill starts, `edge()` where every block's content starts, `lead()` where a row's words start after its mark. Its blocks: `of(blocks)` (the column), `line(Height)` (a row: its sides the column's), `slot(glyph)` (a mark's place), `heading(s, name, aside)` (a `Label` at the edge), `search(s, field)` (the kit's field box at the edge), `chips(chips)`. A block never sets its own sides; `screens.rs` fails any surface whose leading text, glyph or box starts off these x's or whose rows leave the 4 px grid |
| Fields and chips | `ui::field_box(s, Icon, field)` (every text field: `Control` tall, a quiet fill and outline, its glyph inside), `ui::chip(s, name, prefix, count, chosen)` (`Small`; the chosen one `Chosen`'s fill, the rest outlined) |
| Sections | `ui::section(s, name, aside, rows) -> Option<View>` (nothing when `rows` is empty), `ui::sections(s, parts)` (a rule between each two) |
| States | `ui::core::kind(e, s, Kind)`, `ui::core::hairline(s, e, Lit)` |
| Controls | `ui::button(s, words, Kind, key, ready, press)`, `ui::glyph_button`, `ui::segments(s, Height, [(Seg, chosen, press)])` (a segmented control: the chosen one `Chosen`'s fill); the one dialog foot `ui::foot(lead, cancel, primary)` with `ui::cancel` (the quiet button, Esc) on the left of `ui::primary` (↵ when Enter does it) |

**Older calls** (`ui::core::label*`, `figures`, `mono*`, `icon(i, px, color)`,
`chip` (now the kit's), `level_line`, `sheet_head`, `reading`, `kicker`, and
`theme::text::{CAPTION, SMALL, BODY, HEADING, …}`, `tok::{XS…XXXL, H_*, ICON_*, WELL*}`) take
sizes and colours and stay until every surface has moved; a surface's move replaces them
(DS §15 maps each old token to its type). `kicker` already draws `Role::Label`. Every
menu's row is `launcher::act_row` (or `act_row_drawn` for a glyph of its own); the old
`action_row` went 2026-12-15.

**The lint.** clippy.toml disallows, outside the kit (crates/kestrel-kit), `kestrel_scene::text::TextRun::new`,
`kestrel_ui::text` and `El::{padding, pad, gap, h, w, size, radius}`: text takes a role, and
room, heights, widths and corners come from the kit's types. It is switched on per file as
each surface moves (`#![deny(clippy::disallowed_methods)]` at the file's top; Cargo.toml allows
it elsewhere until all have moved, then it flips to on everywhere with the kit
allowed); a measure that only makes sense in one place (a table's column) is a named constant
there, its use marked `#[expect(clippy::disallowed_methods, reason = "…")]`. `make check` runs it
in clippy `-D warnings`. `tools/lint/tokens.sh` counts the rest outside the kit (literal radii,
paddings, gaps, edges, ink alphas, colour triples, icon sizes, and literal numbers given to the
core's `h`, `w`, `size`, `gap`, `padding`, raw `TextRun::new`); a count may only go down
(`tools/lint/tokens.sh --update` records a lower one).
