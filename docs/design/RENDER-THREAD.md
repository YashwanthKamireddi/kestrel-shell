# Render thread and retained scene (Phase 4 groundwork)

**2026-12-14: no motion.** Decided: every change is drawn at once. The motion engine
(springs, curves, `Motion`, the channels, retired layers, ripples, shape morphs, the
presentation hit test) is removed from kestrel-scene and kestrel-ui; what this document says
about animating is history. The scene, the render thread, damage and drivers (the visualiser)
stay as described.

Status (2026-11-18 night): `crates/kestrel-scene` is in main. Done: motion maths shared with the
shell; `wayland::Target` (own event queue, three shm buffers, buffer-age copies); vendor patch 29
(`iced::hand_over`); `src/render.rs` draws the wallpaper on the render thread behind
`KESTREL_RENDER_THREAD=1` (tried in the rig: shows, and a live wallpaper change works). The iced
bridge works too (vendor patch 30, `hand_over_drawn`): the screen-frame surfaces are drawn by iced
offscreen and shown by the render thread, pixel-identical to iced's own presentation (rig, diff
0). Off by default. Next: the bar (it carries the island), then the island's morph as a clip
animation on the render thread. Roadmap: docs/ROADMAP-v3.md, Phase 4.

## The problem

Today one thread does everything: Wayland events, `update`, `view`, layout, raster, commit
(vendor/iced_layershell/src/application.rs, the `while running` loop). Animations step when
that loop draws a frame. A slow `update` (200 ms) means 200 ms with no frames: the animation
freezes, then jumps.

## The design (Core Animation / Chrome compositor model)

```
logic thread (iced update/view)                 render thread ("kestrel-render")
-------------------------------                 --------------------------------
Ids::create / Transaction ops    -- commit -->  inbox (Vec<Op>), swapped for an empty spare
                                                at frame start (O(1), lock held for the swap)
                                                apply ops to the Scene
Client::presented / hit_test   <-- try_lock --  FrameClock::next_frame()  (frame callback)
                                                step every Channel by dt (motion.rs maths)
                                                flatten tree -> draw list (DrawCmd)
                                                damage = old ∪ new bounds of changed layers
                                                raster only damage (tiny-skia, rect-hint clip)
                                                Sink::present(pixmap, damage)
                                                nothing animating? park on Condvar (no timer)
```

- **Scene** (`scene.rs`): a tree of layers. Content: `Group`, `Rect`, `RoundedRect`, `Text`
  (placeholder: a pill; real text would be a cached glyph-run bitmap), `Image(Arc<Pixmap>)`.
  Properties that animate cheaply, each an `anim::Channel`: X, Y, Width, Height, Opacity
  (multiplies down the tree), CornerRadius, colour RGBA, clip rect (clips content and children:
  panels grow by clip, never by scale).
- **Transactions** (`Transaction`, `Op`): created on the logic side; ids are allocated there
  (`Ids`, index + generation) so a transaction can create a layer and refer to it at once. All
  ops of one commit are applied before the same frame: never half a transaction on screen.
- **Animations are data**: `Op::Set { prop, to, motion }` with `Motion::Spring{omega,zeta}`
  (`Motion::OPEN/CLOSE/SHOW/SNAP` = `motion::Spring` constants) or `Motion::EaseOut(duration)`.
- **Maths reuse**: `motion.rs` lives in this crate and the shell re-exports it, so springs are
  the very same code. An ease-out from rest is exactly `motion::ease_out_cubic` (tested).
- **Retargeting**: a new target continues from the current value *and* velocity. Springs keep
  their state and change target. Timed curves are a cubic Hermite from (value, velocity) to
  (target, 0); from rest that Hermite is ease_out_cubic, while moving it carries the speed on.
- **Damage**: each layer keeps the `DrawCmd` it was last drawn with. A layer whose command
  changed (or whose content changed) damages its old and new bounds (+1 px anti-aliasing);
  removed or hidden layers damage what they showed. Overlapping areas merge; more than 8 collapse
  into one. Only damaged areas are cleared and redrawn, each draw clipped by a rectangle-hint
  mask (vendored tiny-skia patch: a scan clip, no per-pixel mask stage).
- **Presentation values**: after each frame the render thread copies the draw list's geometry to
  a shared list with `try_lock` (it never waits for the logic side). `Client::hit_test` uses it,
  so a click during motion lands on what is shown.
- **Idle**: no commits and nothing animating -> `Condvar::wait` with no timeout. On waking the
  clock is reset so the first step is one refresh, not the parked time.

## Test results (cargo test --release -p kestrel-scene)

- 200 ms busy stall on the logic thread right after committing a 400 ms ease-out: the render
  thread (8 ms simulated vsync) presents >= 15 frames during the stall (25 expected) with
  strictly increasing position, no gap over 3 periods, ends at the target; hit test at the
  presented position finds the layer (`tests/stall.rs`).
- Idle: one frame for a static change, then no further frames.
- Retargeting: value and velocity unchanged by a retarget (exact), speed continuous across it
  for spring->spring, curve->curve, curve->spring, spring->curve; mid-flight in the compositor
  the momentum carried matches one frame of velocity (`anim.rs`, `tests/compositor.rs`).
- Damage: a moved card damages exactly `old ∪ new` (+1 px); two separate changes give two
  exact rectangles; fading a parent damages its child; removal damages what was shown; every
  changed pixel lies inside damage; the incrementally drawn frame is byte-identical to the same
  scene drawn whole.
- Allocation: **zero** allocations over 120 animated frames (springs/curves, tree walk, damage,
  clear, rect fills, image fills, clip). Rounded shapes: ~10 allocations per frame, all in
  tiny-skia's anti-aliased path scanner (`AlphaRuns::new` and the edge list per `fill_path`).
  Removing those needs a vendored tiny-skia patch (keep a scanner with reusable buffers);
  not done because the same tiny-skia builds the live shell.

## Integration with iced_layershell and Wayland

Today the event loop (calloop + `WaylandSource`) dispatches, runs `update`, then for every
surface: `wl_surface.frame()`, softbuffer present (attach + damage + commit). Frame callbacks
set `frame_pending = false` in `handlers/compositor.rs`.

What a real render thread needs:

1. **Its own event queue.** wayland-client allows several `EventQueue`s on one connection. The
   render thread creates one and requests `wl_surface.frame` (and `wp_presentation.feedback`)
   on it, so callbacks wake the render thread directly, not the busy logic loop. `FrameClock`
   becomes: dispatch that queue until the callback arrives (with presentation feedback, return
   the predicted presentation time = last presented + refresh).
2. **One committer per surface.** The render thread alone attaches, damages and commits an
   animated surface. Configures still arrive on the main queue; the main thread forwards the
   new size (and the serial to ack) to the render thread as a transaction, and the render
   thread acks and commits with the right-sized buffer. Blur region and input region ride the
   same commit (as patch 10 does today).
3. **Buffers.** Replace softbuffer for those surfaces with the render thread's own wl_shm pool
   of three buffers (same reason as the softbuffer patch: never wait for a release). Copy only
   the damage rectangles from the compositor pixmap into the free buffer (buffer age), then
   `damage_buffer` with the same list.
4. **iced content as a bitmap layer** (roadmap deliverable 4): iced_tiny_skia already draws into a
   pixel buffer. A panel's iced drawing is rendered by the logic thread into a `Pixmap`, handed
   over as `Op::Content(id, Content::Image(..))`; its open/close/slide run as clip/position
   animations on the render thread. Text stays sharp because content is never scaled.
5. **Frame pacing** (`wp_fifo_v1`, `wp_commit_timing_v1`): set a target presentation time on
   each commit and FIFO so each frame stays up one refresh; step animations to that time
   rather than to "now". Only if Phase 0 measures a gain over frame callbacks alone.
6. **Motion maths in the crate** (done 2026-11-18): `kestrel_scene::motion`, re-exported by the
   shell's `src/motion.rs`, so game mode (`still`) and `[motion]` are one switch for both
   threads. The crate holds no tokens; `Spring::to` takes the shell's `tok::SPRING_*`.

Order: panel open/close/slide first (behind a config switch, one animation at a time), then
island morph and bar pill, toasts/OSD, smooth scrolling.

## Risks

- Patching iced_layershell so some surfaces are committed by another thread is deep: its loop
  assumes it owns every surface (`frame_pending`, `needs_rerender`, blur, configure acks). It may
  be cleaner to create the animated surfaces outside iced_layershell (part of Phase 8 earlier).
- Configure vs commit races: rule above (render thread is the only committer; configures are
  forwarded). An ack must precede the commit of the new size.
- Content that changes every frame (music visualiser) gains nothing from the bitmap bridge;
  it must become scene shapes.
- Group opacity is multiplied per layer (no offscreen group), so overlapping children of a
  half-transparent parent show through each other. Needs an offscreen layer if a design needs it.
- Path fills allocate inside tiny-skia (see above). Fine for correctness, not for the "no
  allocation per frame" goal until tiny-skia is patched.
- Memory: one full-size pixmap + mask per animated surface (8 MB + 2 MB at 1920x1080). The
  mask's data is never read (rect hint only) and could shrink to a 1x1 once tiny-skia allows it.
- Scale factor and fractional scaling are not modelled: the scene is in buffer pixels.
- A logic thread that commits nothing during a stall cannot start *new* animations; only those
  already committed keep running. That is the model (Core Animation behaves the same).

## The bar on the render thread (design, 2026-11-19)

What moves when the island changes: the island pill grows or shrinks *and* every pill in the
centre lane slides (the lane is centred). A bitmap of the whole bar cannot do that; each pill
must be its own layer.

Plan (Core Animation's model: the app commits a layer tree, the render server animates it):
1. **Layout owned by kestrel for the bar lanes**: each pill's natural size is measured (iced
   lays the pill's element out alone, as screens.rs does), kestrel places the pills in their
   lanes (left, centre, right) and knows every pill's target x and width.
2. **Each pill a layer group**: a RoundedRect layer for its glass (fill, radius `tok::FULL`;
   x/width animated by the render thread with the motion tokens), its content an image layer
   rasterised by iced offscreen (patch 30's path, per pill, only when that pill's content
   changes), clipped to the pill so a growing island reveals its content.
3. **The island**: its pill's width springs on the render thread (SPRING_OPEN), the centre
   lane's other pills animate x with the same spring, so they slide together, at the
   display's rate, whatever the logic thread is doing.
4. **Input**: iced keeps hit-testing the bar from its own layout (the final positions), as
   Core Animation hit-tests the model layer; during a 0.2 s morph a click lands where the pill
   is going.
5. **Text and icons** already draw on the scene (step 5) for pills that are simple enough to
   be scene content (time, weather); the rest stay iced-rasterised images.
6. Behind the switch until a side-by-side (rig, pixel diff on still frames, a person's eyes on the
   motion) shows no difference except smoothness.
