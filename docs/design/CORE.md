# kestrel's own UI core (ROADMAP-v3 Phases 4, 5 and 8)

**2026-12-14: no motion.** Decided: every change is drawn at once. The motion engine
(springs, curves, `Motion`, the channels, retired layers, ripples, shape morphs, the
presentation hit test) is removed from kestrel-scene and kestrel-ui; what this document says
about animating is history. The scene, the render thread, damage and drivers (the visualiser)
stay as described.

Status (2026-11-19, evening): the engine is done and kept: scene (per-corner radii, concave
corners, press scale, ripple, shadows, Material shapes and their morph, pies), kestrel-ui
(keyed elements, input, dragging, breathing `Motion::Pulse`), the render thread and vendor patches 29-35. No surface uses
it right now: the p3drovfx-style bar and control centre built on it were removed at a request
(our own design comes next), and the shell-side wiring (CoreSurfaces, core input, input region,
keyboard on the bar) went with them; it is in git (931b2f0 and before) to bring back when the new
design lands on the core. Before that: the bar ran on the core with clicks, right clicks and
scrolling routed (vendor patch 32), layout matching the iced bar to the pixel. Layers nest as elements do
(a box carries what it holds; `El::clip`), and commits are keyed: one element added or gone
is created or removed alone and its siblings are restacked (`Op::Order`), never rebuilt. Decided: our own core, built from proven parts of rune
(anomalyco/rune, MIT) and Zed's GPUI (Apache-2.0), keeping their notices where code is taken.

## Why

Smooth bar and island motion needs every pill to be its own layer animated by the render
thread, and pills keep their hover, press and focus looks. iced can't give either: its widgets
keep interaction state inside its own draw, and it redraws through app code. rune's architecture
(PLAN.md §3) is the one our roadmap describes: views state targets, the render thread animates
("Animation never runs through app code", tenet 2).

## Shape (rune PLAN.md §3, mapped onto what exists)

```
APP SIDE (kestrel's update thread)               RENDER THREAD (kestrel-scene, built)
view fn(&State) -> El tree (keyed, plain data)   presented tree: layers + springs (Scene)
taffy layout at the TARGET state                 property tracks retarget with velocity
diff by key -> scene Transaction ----commit----> damage, raster (tiny-skia; GPU in Phase 6)
handlers run with &mut State  <----hits------    hit test on PRESENTED rects (Client::hit_test)
```

## Crate: `crates/kestrel-ui` (depends on kestrel-scene, taffy; no iced, no services)

1. **El** (rune `el.rs`): plain data. A box with a taffy `Style`, paint (fill, radius, border,
   opacity), content (none, `TextRun`, picture), children, an optional key, the motion its
   changes play with, and handlers (`on_press: fn(&mut S)`), hover and press looks taken from
   the kit's state tokens. Builders: `el()`, `row()`, `col()`, `text()`, `image()`; methods in
   rune's names (`key`, `size`, `w_full`, `gap`, `padding`, `center`, `fill`, `radius`,
   `border`, `motion`, `on_press`).
2. **Layout**: taffy (what rune and Zed's GPUI use) on a tree rebuilt per commit; text measured
   by `kestrel_scene::text::measure` so layout and drawing agree. Later: rune's layout cache
   (rune-taffy/cache.rs) when commits measure as costly.
3. **Commit** (rune `runtime/commit.rs`, simplified; `kestrel-ui/src/commit.rs`): elements
   matched by identity, a `u64` hashed from the parent's identity and the key (unkeyed: the
   position under their parent, hashed with its own seed so a key never meets a position), as
   GPUI's `GlobalElementId` (`kestrel-ui/src/id.rs`; the readable path, `Ui::path`, is for
   element lists, traces and warnings only); new -> `Op::Create` inside its parent's layer, changed
   props -> `Op::Set` with the element's motion (so a width change springs on the render
   thread), changed content -> `Op::Content`, gone -> `Op::Remove`, children out of order ->
   `Op::Order`. Only differences are sent. An element with an `away` look (`El::away`) plays
   in from it and out to it: a leaving element is retired (`Op::Retire`: drawn, never hit,
   removed by the render thread once its motion has played; its id held meanwhile).
4. **Input** (rune `runtime/input`, GPUI hit testing): pointer position hit-tested against what
   is presented (a click during a morph lands on what you see); the hovered and pressed keys are
   runtime state, so a view shows hover/press from them and the change animates on the render
   thread. Handlers are queued and run with `&mut State`, then the view runs again. One owner
   per concern in `kestrel-ui/src/input/`: `pointer.rs` (hover, presses, swipes, drags),
   `scroll.rs` (scroll boxes), `focus.rs` (the keyboard's place, rune
   `runtime/input/focus.rs`), `text.rs` (the typing field, carets, edits on their way).
5. **Headless**: any view rendered to a PNG with its element list, without a screen (as the
   screen checks do for iced panels today).

## Surfaces

A surface on the core is handed to the render thread (patches 29-31); its pointer and keyboard
events go to the core instead of iced (a vendor patch: events of a core surface reach the app
as a message). The bar comes first, then the island, toasts, OSD and panels, each compared with
today's look (headless pictures + rig) before it is switched on.

## Milestones (each finished, tested, installed, committed)

- M1 ✅ (c35fac8): El, taffy layout, diff/commit into the scene, headless PNG of a view. Tests: layout
  numbers, a diff sends only changes, a picture of a sample view.
- M2 ✅: input: hit test, hover, press, handlers; tests with injected pointer events.
- M3: a core surface on the live loop (events routed); the bar's pills as core elements behind
  the switch, compared with today's bar.
- M4: island morph and lane slide on the render thread ✅ (`El::morph`: clip, children placed
  from the centre, `Op::Centred`; the middle lanes and pills spring with the island's spring,
  so their edges stay together); blur region following the pills ✅ (`El::blur`: the render
  thread owns the surface's blur object, vendor patch 33, and sends the presented shapes of the
  blurred layers with each frame, `blur::region`).
- M5: keyboard focus ✅ on the bar (`Ui::focus_first/focus_step/activate`, rune
  `runtime/input/focus.rs`: the next pressable element that way on screen; Enter/Space press it;
  the focused look shows at once, `El::focus_fill`); then panels, one by one (Phase 8: iced
  retired at the end). Panels: the power menu ✅ (2026-11-21, `panels::on_core`): the panel
  host (`render::Panels`) mounts a core view in the card's content (`Ui::mount_under`,
  `Ui::create`: one id allocator per surface), placed and scaled linearly with the card;
  input via `Message::CoreInput`; declared height (`PanelKind::height_for`); the shared kit
  is `ui::core` (tones from `control::Kind::tones`); rows arrive staggered (`El::enter`,
  `Motion::after`, `Away::rise`, `tok::STAGGER`). Hover and press hit by the view's boxes:
  clear rows are never drawn, so the presented hit test cannot find them. The island's
  dashboard ✅ (weather card with a scene gradient, `Op::Gradient`; cover art as a scene
  picture; month with scrolling); a core panel's height is its view's (`kestrel_ui::measure`).
  Also on the core (2026-11-21): weather (gradients across: `Op::Gradient` with a
  direction), privacy (app icons: `ui::core::picture` turns an iced-kit image into a scene
  picture), AirPods (system fonts as text fallbacks), tray (`modules::tray_picture`, the
  core switch, right clicks), media (core slider; drags), shortcuts sheet (`El::scroll`:
  scroll boxes, offsets kept per box), open-with (`core_starts_focused`), monitor
  (`El::w_frac`), capture (keys the view does not use go to the panel's `key`), wallpaper
  (`El::reveal`, `El::on_hover`, `core_owns_keys`; border-only boxes drawn). Not moved: the
  app switcher (a call: leave it). Next: notifications (needs swipe), then text fields
  (launcher, clipboard, files, emoji, prompts), then the control centre. The iced views stay for
  the full bar style (panels in the overlay) until that moves too.

  The bar on the core (2026-11-22, `shell::core_bar`, host `render::Bars`): the same layout,
  three styles, modules and looks as the iced bar had (the iced bar was removed once proven,
  2026-11-22: each module's file draws its items on the core, from `modules::kit`). Its buttons act on press, as iced's controls did (`Ui::held`); a module's
  configured right/middle click and wheel reach the area around its buttons (right and middle
  clicks go to the topmost element that takes them). Black's dimmed buttons brighten under the
  pointer (`El::lit_opacity`). The island and the centre's rows spring together on the render
  thread (an element's place is its parent's plus its own, so the rows it sits in move on the
  same spring); the workspace circle stretches (`El::stretch`). The app's island, workspace and
  privacy springs only follow (snapped), as no iced surface draws them now.

  Banners on the core (pill and bubble styles): their own surface, a card on `render::Panels`
  (`Shown::Banner`) growing out of the island and shrinking back into it, the newest
  notification's card (`notifications::banner_core`: the panel's card, held while hovered,
  swiped away), in every style. Since 2026-11-22 the full style's panels are cards on their
  own surfaces too (they were drawn joined to the band in the overlay). Still on iced: the
  overlay (the drop-down pop-up where the island does not host it, the click catcher), the
  frame, the app switcher, Settings.

  The lock screen on the core (2026-11-22): each screen a core surface (`render::Bars` named
  "lock", vendor patch 38 lets a lock surface be handed over); its keys come through
  `core_input` into the same `key_input` as before; PAM, the lock protocol and unlocking are
  unchanged. Known gaps: text measured 1 px wider than iced's in the
  island (fractional widths); the number the moving workspace circle passes over changes colour
  with a fade instead of by coverage.

  2026-11-22: the panels' iced views removed (every panel but the app switcher is on the core,
  `panels::on_core`); the screen checks and pictures (`screens.rs`) render the core views with
  the scene's compositor.
  The drop-down pop-up (where the island does not host it) is a card on its own surface too
  (`App::sync_osd_surface`, `Shown::Osd`); the overlay is now only the click catcher outside an
  open panel, drawing nothing.

  Settings on the core (2026-11-22): an ordinary window taken over like the panels
  (`render::Windows`, vendor patch 39: a window's configure reaches the app and every resize
  after), resized in place on its render thread (`kestrel_scene::Client::resize`: a tiled
  window resizes often). Its pages are built from `settings::kit` (the iced helpers' shapes);
  its keys go through the panels' input path (`render::ui_input`), with Settings' own ahead of
  the view (recording a shortcut, Esc ending a drag); the bar editor's drag is the grip's
  `on_drag` / `on_drag_end`. The iced Settings is gone. On iced now: the app switcher (a
  call), the wallpaper and the frame (still pictures: cheaper there, measured), the overlay's
  click catcher, and the processes' 1 px roots.

  No iced at all (2026-11-22): the overview replaced the app switcher (a call), the still
  surfaces went to `render::Stills`, and kestrel's own runtime (`crates/kestrel-runtime`)
  replaced the vendored iced_layershell: it makes, configures and closes surfaces and hands each
  to the app once configured (`kestrel_runtime::hand_over`), sends input, outputs and the
  session lock's answers as messages, and runs tasks and subscriptions on tokio. There are no
  1 px roots any more. The pointer's image is the runtime's too (`kestrel_runtime::set_cursor`,
  wp_cursor_shape_v1): the text beam over a field, the arrow elsewhere, as GTK 4 and macOS.
  `KESTREL_TRACE=1` logs every frame a render thread presents (its size, time since the frame
  before or "first" after a rest, drawing time, pixels changed). Gap it left: touch input (never
  reached kestrel's views).
