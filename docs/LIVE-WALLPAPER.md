# Live wallpapers

Video and GLSL shader wallpapers, drawn by kestrel itself: no mpv, ffmpeg, GStreamer or webview,
no helper process. Video is decoded by the GPU (VA-API) through ChromeOS's pure-Rust decoders
straight into DMA-BUFs that EGL samples as textures, so no picture is ever copied or touched by
the CPU. Written 2026-11-30.

## Where it stands

| Part | State |
|---|---|
| `crates/kestrel-video`: demux (MP4/MOV, MKV/WebM), VA-API decode (H.264, HEVC, VP8, VP9, AV1) into NV12 DMA-BUFs, a decode thread, a shared clock, looping | built, tested on this machine (all five test clips 30/30 pictures in order; loops) |
| `kestrel-scene::gpu::dmabuf`: DMA-BUF → `EGLImage` → external texture, a "cover" draw | built, tested: the GPU's picture matches the software decoder's (median error 0/255) |
| `kestrel-scene::gpu::shadertoy`: Shadertoy-compatible shader host | built, tested offscreen on the GPU |
| The wallpaper surface drawing either of them (`kestrel-scene::live`, `render::Lives`), players shared by path, still and colours from the first picture, pause policy (`app::live`), `[live]` keys, `kestrel wallpaper play\|pause\|toggle\|status` | built 2026-11-30 (see "Built" below) |
| Shader wallpapers on the same surface (fps cap, reload on save) | built 2026-11-30 |
| Picker: Wallpaper Engine workshop/projects, Lively library, video files, GIFs and shaders (`services::wallpapers`) | built 2026-11-30 |
| Lua (`kestrel.on("wallpaper")`, `kestrel.wallpaper.pause/play/toggle/status`) | built 2026-11-30 (unit-tested; see "Second pass") |
| Animated GIF wallpapers (Lively's `gif` type, plain `.gif` files) | built 2026-11-30 (see "Second pass") |
| Seek (resume a released clip where it was) | built 2026-11-30: MP4, MKV/WebM with and without Cues, tested on the GPU |
| Never a black screen: the last wallpaper stands in for a clip with no still of its own | built 2026-11-30 |
| Late pictures: time ahead, raised decode and live threads, the clock started with the first picture | built 2026-11-30, measured below |
| 10-bit (HEVC Main10, VP9 profile 2, AV1 10-bit) into P010, sampled at full precision, dithered | built 2026-11-30, tested on the GPU (Apple's 4K Main10 aerials play) |
| Colour metadata (primaries, transfer, matrix, range, mastering display, MaxCLL/MaxFALL) from container and bitstream | built 2026-11-30, tested |
| HDR → SDR (BT.2390, libplacebo's cone-space tone mapping and IPT gamut mapping) | built 2026-11-30, checked against libplacebo (see "HDR") |
| HDR10 and HLG passed through to an HDR screen (`wp-color-management-v1`, 10-bit surface) | built 2026-11-30, tested in the rig with a forced HDR output; not on a real HDR screen (none here) |
| The picker never offers a clip this GPU cannot play; failures in plain words | built 2026-11-30 |
| VP8 | tested 2026-11-30 (`vp8.webm`, libvpx: demuxed and decoded, 30/30 pictures in order) |

## What this machine has (checked 2026-11-30)

- Intel Alder Lake-UP3 GT2 (Iris Xe, `8086:46a8`), i915, Mesa 26.3.1, libva 2.24, iHD driver
  26.3.5 (`intel-media-driver`). `vainfo` lists VLD (decode) for H.264 Main/High/CB, HEVC
  Main/Main10/Main12/422/444, VP8, VP9 profiles 0-3 and AV1 Profile 0.
- Screens: HDMI-A-1 Dell E2216HV 1920x1080@60 (the laptop's eDP-1 1920x1080@60 is off now).

## Findings that shaped the code

1. **cros-codecs works on desktop Intel, with two fixes on kestrel's side.** It is the decoder
   stack of ChromeOS (and crosvm's virtio-video), pure Rust over VA-API:
   <https://github.com/chromeos/cros-codecs>. crates.io 0.0.6 (2025-06-18); the GitHub mirror's
   last commits are 2025-03 and one in 2026-10, so it moves slowly, but it is used in
   production by Google. The API is "stateless decoder + caller-supplied frames": the decoder
   writes into buffers the caller allocates (`VideoFrame`), which is exactly what a zero-copy
   renderer wants.
2. **Its VA-API bindings did not compile here.** cros-libva generates bindings from the system
   headers, and libva 2.23 added two fields to a VP9 *encoder* struct. Fixed upstream
   (chromeos/cros-libva#37, 2026-09-01) but not released, and cros-codecs 0.0.6 pins 0.0.12.
   Vendored with that one change: vendor/README.md, patch 46.
3. **Desktop Mesa's GBM cannot allocate NV12 at all.** Probed on this machine: for NV12,
   `gbm_device_is_format_supported` says yes, yet `gbm_bo_create` returns null for every
   usage flag and every modifier (linear, X, Y tiled). cros-codecs' own example passes minigbm's
   `GBM_BO_USE_HW_VIDEO_DECODER` (1 << 13), which Mesa does not have. So kestrel allocates as
   minigbm does inside: one R8 buffer tall enough for both planes, the UV plane on a 32-row
   (one Y tile) boundary, described to VA-API and EGL as NV12 with Intel's Y-tiled modifier
   (`0x0100000000000002`); linear is the fallback, chosen by asking VA-API to take the first
   buffer (`Buffer::va_takes`). iHD decodes into it and EGL samples it correctly (test below).
   This is Intel-specific (the tiling arithmetic); AMD would take the linear fallback, untested.
4. **AV1 `show_existing_frame` pictures carry the wrong time in cros-codecs.** A frame shown
   from the reference list keeps the timestamp of the sample that decoded it (earlier), so a
   renderer drops it as late: 8 of 30 pictures of an SVT-AV1 clip vanished. kestrel stamps
   pictures itself: each container sample shows exactly one picture and pictures come out in
   display order, so a picture's time is the earliest sample time not yet shown (what ffmpeg
   calls best-effort timestamps). Fixed for every codec at once.
5. **cros-codecs panics on some driver errors** (`expect` in `VaapiPicture::new`, in
   `VaapiBackend::new`). The decode thread runs under `catch_unwind` (the release profile
   unwinds): a panic there ends that clip only, with its reason.
6. **Its decoders are `Rc`, not `Send`.** The decoder lives and dies on its own thread; only
   finished pictures (DMA-BUFs, `Arc`) cross threads.
7. **Containers:** `re_mp4` 0.6 (rerun's maintained fork of `mp4`, released 2026-11-27,
   <https://github.com/rerun-io/re_mp4>) and `matroska-demuxer` 0.8.1 (2026-08,
   <https://github.com/hasenbanck/matroska-demuxer>). The original `mp4` crate's last release
   is 2023-08. MP4/MKV store H.264/HEVC as length-prefixed NAL units; cros-codecs parses Annex
   B, so samples are rewritten with start codes and the parameter sets (from `avcC`/`hvcC`) are
   put before every key picture, so a loop can restart at any key picture.

## How others do it (sources read)

| Project | Decode | Pause | Pacing |
|---|---|---|---|
| mpvpaper (C, libmpv) <https://github.com/GhostNaN/mpvpaper> | mpv (`--hwdec`) | `-p` auto-pause / `-s` auto-stop when no frame callback has come for 2 s (a dead-man timer in `handle_auto_pause`, `src/main.c`); `--auto-mode full/max/active` from foreign-toplevel window states. The man page: "whatever hidden means is up to compositor", "at best a hack" | renders on mpv's update callback, throttled to one frame per `wl_surface.frame` callback per output |
| Smart Video Wallpaper Reborn (KDE Plasma 6) <https://github.com/luisbocanegra/plasma-smart-video-wallpaper-reborn> | Qt Multimedia | maximized or fullscreen window, active window, any window, desktop effect, screen off/locked, battery below a threshold; per monitor | Qt Quick's scene graph |
| Hanabi (GNOME) <https://github.com/jeffshee/gnome-ext-hanabi> | GStreamer (`gtk4paintablesink`) | maximized/fullscreen, on battery or low battery, other media playing | GTK's frame clock |
| linux-wallpaperengine <https://github.com/Almamu/linux-wallpaperengine> | ffmpeg/mpv | pauses for fullscreen apps (`--no-fullscreen-pause`, `--fullscreen-pause-only-active`) | `--fps` cap ("to save power") |
| wallpapernux (Plasma fork) <https://github.com/javier-marroquin/wallpapernux> | Qt | plays only while no window is on its screen; always pauses on battery | caps at 24 fps by default; scales down clips larger than the screen |
| waywe-rs <https://github.com/hack3rmann/waywe-rs> | FFmpeg + libva | — | wgpu |
| shaderbg <https://sr.ht/~mstoeckl/shaderbg/> | (shaders) Shadertoy `mainImage`, `iTime`, `iResolution`, `iTimeDelta`, `iFrame`, `iMouse` | — | `--fps` |
| hyprglaze <https://github.com/slastra/hyprglaze> | (shaders) Shadertoy-style uniforms | — | `--fps` cap "if one of them pins your GPU" |

On frame callbacks as the "hidden" signal: niri sends none to a surface completely covered by
opaque elements (its author, <https://github.com/niri-wm/niri/discussions/1626>); whether
Hyprland withholds them from a covered background layer is not established
(<https://github.com/noctalia-dev/official-plugins/issues/140> reports mpvpaper's frame-callback
auto-pause misfiring on Hyprland 0.57). So kestrel uses both: the clock stops by itself when
callbacks stop, and the shell pauses explicitly from what Hyprland reports (fullscreen) and
what the system reports (lock, battery, output off).

## Architecture

```
 UI thread (App)                     decode thread "kestrel-video" (one per clip)
 ─────────────────                   ──────────────────────────────────────────────
 config / IPC / pause policy  ──►    Demuxer (re_mp4 | matroska-demuxer)
   Player::set_paused                  │ Annex B / OBUs, one sample at a time from the file
                                       ▼
                                     cros-codecs StatelessDecoder (VA-API, iHD)
                                       │ decodes into a pool of NV12 DMA-BUFs (GBM, R8 as NV12)
                                       ▼
                                     ready queue (~100 ms of pictures), then it sleeps
                                       │ (condition variable: no timer, no polling)
 wallpaper render thread, per output   ▼
 ───────────────────────────────── Player::frame(now) at each frame callback
   EGLImage per pool buffer (cached) ◄─ Frame { DMA-BUF fd, planes, modifier, pts, seq }
   external texture, cover-cropped draw, swap with damage = whole surface, only when seq changed
```

- **Never on the UI thread.** `Player::open` reads only the container's index (up to 148 ms
  cold: the shell calls it from a blocking task); VA-API start-up, buffer allocation and
  decoding are on the decode thread; drawing is on the wallpaper surface's render thread;
  dropping a `Player` never waits for its thread. A clip that fails says so (`Status::Failed`)
  and the still picture stays.
- **Decode only what is shown.** The decode thread keeps about 100 ms of pictures ahead of the
  one on screen (`AHEAD_TIME`, counted at the clip's rate: 3 at 24-30 fps, 6 at 60, at most 8)
  and then waits on a condition variable until a renderer takes one. Nobody asking means no
  decoding: covered, paused, or a frame-callback-less output cost nothing after those.
- **The clock moves only while asked.** Media time advances by the time between two
  `Player::frame` calls, unless the gap is over 250 ms (`STALL`): then the compositor stopped
  asking (covered, output off, locked) and the clip continues where it was instead of jumping.
  This is the automatic pause; `set_paused` is the explicit one.
- **Frame-callback paced, never faster than the display or the clip.** The render thread asks
  `frame(now)` when a frame callback arrives; it draws and commits only when `seq` changed. When
  nothing new is due (a 30 fps clip on a 60 Hz screen) it does not commit; it sleeps until
  `next_due()` (a timerfd) and then asks for one frame callback, so a 30 fps clip wakes the
  thread 30 times a second, not 60 (mpvpaper commits only on mpv's update, the same idea).
  The scene's `FRAME_WAIT` (draw anyway after 1 s without a callback) must not apply to this
  surface: a hidden wallpaper should draw nothing.
- **Zero copy.** Each pool buffer is imported once per GL context (`gpu::dmabuf::import`,
  0.12 ms measured) and kept; the decoder cycles through a fixed pool, so after the first loop
  no frame imports anything. YUV → RGB happens in the texture unit (external sampler with
  `EGL_YUV_COLOR_SPACE_HINT_EXT`/`EGL_SAMPLE_RANGE_HINT_EXT`; BT.709 from 720 lines up, BT.601
  below, studio range: mpv's and Chromium's rule when a clip does not say).
- **No tearing, no reuse under the screen.** A picture's buffer returns to the pool only when the
  decoder (as a reference) and every renderer have dropped their `Frame`; a renderer keeps the
  `Frame` it showed until the compositor releases that buffer (the next swap).
- **Multi-monitor: one decode per clip.** Outputs showing the same file share one `Player`
  (keyed by the path); each output's render thread asks the same clock, so the screens stay in
  step at their own refresh rates. A different clip per output is a `Player` each.
- **The still picture comes first, and is the fallback.** The clip's first decoded picture is
  read back once (scaled to the screen) and stored exactly like a still wallpaper's cache
  (`wallpaper_cache_write`: the picture plus its colour seed), so the theme's colours come from
  the clip, the next start shows that still at once (as fast as the bar), and the live surface
  takes over when its first picture is decoded: it is the same picture, so there is no jump.
  Any failure (no VA-API, codec not supported, a decode error, a panic in the decoder) leaves
  that still on screen, logs the reason, and shows one notification.
- **A new wallpaper:** it changes in place on the same surfaces, at once (no cross-fade: no
  motion anywhere, a call 2026-12-14).

### Memory budget (measured where it says)

- Decode buffers are GPU memory (system RAM on this iGPU), in a fixed pool: the decoder's
  references (`min_num_frames`: H.264/HEVC max DPB + 4, VP9 12, AV1 16), plus the pictures
  ahead (3 at 30 fps, 6 at 60), plus 2 (the one shown and the one being replaced). Measured
  (log line): 1080p30 H.264 13 buffers × ~3 MiB = ~39 MiB, 1080p60 16 × ~3 MiB = ~48 MiB; 4K30
  H.264 10 × ~12 MiB = ~120 MiB. VP9 and AV1 need more (17 and 21 buffers at 30 fps: ~51 /
  ~63 MiB at 1080p, computed, not measured).
- An animated GIF is CPU memory: its whole canvas (width × height × 4) per frame. Every frame
  is kept after the first time round when they fit in 64 MiB (`GIF_KEEP`: later loops decode
  nothing); a larger one is decoded again each loop, a few frames ahead at most.
- A clip larger than the screen wastes all of that and decode time; kestrel says so in the log
  (and Settings could offer to make a screen-size copy; not designed).
- Paused for longer than `release_after` (default 30 s), the `Player` is dropped: the decode
  thread ends and every buffer is freed; playing again opens it anew (start-up below) at the
  picture that was on screen (`Player::position`, `Options::start`: see "Second pass").

### Pause policy

Paused (the last picture stays on screen, never black) when any of these holds, each one
switchable in config:

| Reason | Source kestrel already has |
|---|---|
| a fullscreen window on that output | Hyprland clients (`fullscreen` 2, per monitor: `services::hyprland`) |
| a maximized window on that output (off by default) | the same (`fullscreen` 1) |
| the session is locked, or the output is off (DPMS) | logind / hypridle, Hyprland's monitor events |
| on battery (or below a charge) | UPower (`services::power`, `on_battery`) |
| game mode | kestrel's own game mode |
| the compositor sends no frame callbacks | automatic (the clock's 250 ms stall rule) |

### Configuration (config.toml), proposed

```toml
# A picture, a video (.mp4 .mov .mkv .webm: by its first bytes, not its name) or a shader (.frag).
wallpaper = "~/Videos/rain.mp4"

[live]
# When the clip holds still: any of "fullscreen", "maximized", "battery", "locked", "game".
pause = ["fullscreen", "battery", "locked", "game"]
# Pictures per second at most (0: the clip's own). Shaders default to 30.
fps = 0
# Seconds paused before the decoder and its buffers are freed.
release_after = 30
# The DRM render node ("auto": the one the compositor uses).
render_node = "auto"
```

### IPC and Lua (built)

- `kestrel wallpaper play | pause | toggle` (keybinds), `kestrel wallpaper status` (playing,
  paused and why, or failed and why).
- Lua: `kestrel.on("wallpaper", function(e) ... end)` with `e.state` (`playing`, `paused`,
  `failed`, `still` for a picture), `e.reason` and `e.path`, sent when it changes;
  `kestrel.wallpaper.pause(true|false)`, `.play()`, `.toggle()`, `.status()` (docs/CUSTOMIZE.md).

## GLSL shader wallpapers

Built: `kestrel-scene::gpu::shadertoy::Shadertoy`. A Shadertoy image shader
(`void mainImage(out vec4 fragColor, in vec2 fragCoord)`) runs unchanged; kestrel puts the
inputs in front of it: `iResolution`, `iTime`, `iTimeDelta`, `iFrameRate`, `iFrame`, `iMouse`,
`iDate`, and `kAccent` (the theme's accent), then `#line 1`, so a compile error names the
user's own line (tested: Mesa reports `0:2(...)` for line 2). Output alpha is forced to 1.
`iChannel0..3` (textures), multi-pass buffers and sound are refused with that reason, never a
black screen.

Design for the surface (not built):

- Drawn on the wallpaper surface's render thread, in its GL context, the whole surface each
  frame (a shader changes every pixel; damage = whole).
- Paced by frame callbacks and capped at `fps` (default 30: a shader costs GPU time every frame,
  unlike a video, which the decoder already paid for); between frames the thread sleeps on a
  timerfd, then asks for one frame callback.
- `iTime` is the same stall-aware clock as video (it stops while hidden or paused). The same
  pause policy applies.
- The file is watched (inotify, as config.toml is): saving it recompiles; a broken edit keeps
  the last good shader on screen and says why in one notification.
- The colour seed comes from one frame rendered offscreen at start (as the video's first
  picture).
- A heavy shader can be drawn at a fraction of the screen size and scaled up (`scale = 0.5`);
  not needed for the first version.

## Measurements (this machine, 2026-11-30)

`cargo run -p kestrel-video --profile fast --example bench -- CLIP 8`. **Taken under heavy load**
(load average ~80 on 12 threads: other builds and a VM were running), so the times and the late
counts are pessimistic; the CPU percentages are this process's own CPU time and hold. Clips:
ffmpeg testsrc2 with noise, 10 s, made with the ffmpeg CLI for the test only.

| Clip | Decode, as fast as it goes | Real time: CPU (decode only, one core) | Late pictures in 8 s | GPU buffers |
|---|---|---|---|---|
| H.264 1080p30, 8 Mbit/s | 139 fps | 2.5 % | 7 of 244 | 13 × ~3 MiB = ~39 MiB |
| H.264 1080p30, 56 Mbit/s (worst case) | 97 fps | 5.1 % | 5 of 234 | 13 × ~3 MiB |
| H.264 1080p60, 35 Mbit/s | 121 fps (206-242 fps in two earlier, less loaded runs) | 6.3 % | 42 of 469 | 13 × ~3 MiB |
| H.264 2160p30, 30 Mbit/s | 66 fps | 4.5 % | 36 of 244 | 10 × ~12 MiB = ~120 MiB |
| HEVC / VP9 / AV1 4K | not measured (encoding the clips was stopped to unload the machine) | | | |

- **Start-up** (open to first picture): 0.2-0.55 s on a quieter machine, 0.6-1.1 s under this
  load (1080p and 4K). Of that: VA-API decoder 40-220 ms, the buffer pool 50-390 ms, the rest
  the first packets and VA's context for the stream (not broken down further). Invisible by
  design: the still (the clip's own first picture) is on screen meanwhile.
- **Container read** (`Player::open`, on the caller's thread): 0.7 ms warm, 12 ms for a 37 MB
  4K file, 148 ms cold (file not in the page cache). The shell must call it from a blocking
  task, never on the UI thread.
- **Memory (process resident)**: 3 MiB before, ~77 MiB while playing 1080p or 4K, 44 MiB after
  the player is dropped (libva, the iHD driver and Mesa stay loaded). kestrel already has Mesa
  loaded for GPU drawing, so part of that is already in its resident size; how much is new is
  **unverified**. The GPU buffers above are separate (iGPU: system RAM).
- **EGL import** of one decode buffer: 0.12 ms (once per buffer per GL context, then cached).
- **Picture correctness**: VA-API decode → DMA-BUF → EGLImage → RGB on the GPU, compared with
  ffmpeg's software decode of the same frame at 144 points: median error 0/255, 90th percentile
  3, worst 26 (an edge sample: chroma filter difference). `gpu::dmabuf` test.
- **Late pictures under load.** The decode thread kept 3 pictures ahead (50 ms at 60 fps, 100
  ms at 30 fps); with every core saturated its wake-ups came late often enough to miss 9 % of
  pictures at 60 fps. Fixed (2026-11-30, measured in "Second pass"): a *time* ahead (100 ms: 6
  pictures at 60 fps, +3 buffers) and the decode and live threads raised as the render threads
  are (rtkit's nice -11 and a short EEVDF slice).
- Not measured: the drawing side (it is not wired to a surface yet), battery draw, a 4K screen.

## Risks

- **cros-codecs is young and slow-moving** (0.0.x, last release 2025-06). kestrel uses a small
  part of it (the stateless decoders and its frame trait). If it stalls for good, the same
  design works over cros-libva alone or another VA-API wrapper; the frame pool, demuxers,
  clock and EGL import do not change.
- **Intel-specific buffer layout** (finding 3). On AMD/NVIDIA (nvidia-vaapi-driver) the linear
  fallback is untested; the clean fix is VA-allocated surfaces exported with
  `vaExportSurfaceHandle` (what mpv and Chromium do), which cros-codecs' frame trait cannot
  express today (it wants caller-owned frames that are `Send + Sync`).
- **libva and libgbm become load-time dependencies of the kestrel binary** once it links
  kestrel-video (cros-libva links `-lva -lva-drm`); every Arch desktop with Mesa has both, but a
  machine without libva would not start kestrel at all. Either keep it that way and add
  `libva` to the PKGBUILD's depends, or load libva with `dlopen` as kestrel already does for
  EGL and fontconfig (cros-libva would need a patch). Decision needed before integration.
- **cros-libva needs bindgen (libclang) and libva headers at build time** (`clang` is already a
  makedepend).
- **Per-picture VA surface import.** cros-codecs makes a VA surface from the DMA-BUF for every
  picture (`to_native_handle`); measured CPU cost is in the table, small but nonzero.
- **HDR / 10-bit / 12-bit / 4:2:2 / 4:4:4**: built (see "HDR and 10-bit"). Every layout Intel
  decodes into is drawn: P010, P012, packed YUYV/Y210/Y212 and XYUV/Y410/Y412 (vendor patches
  50-51). VP9 4:2:2 is refused (no VA-API driver decodes it); H.264 beyond 4:2:0 8-bit too
  (VA-API has no profile for it).
- **Vendored crates carry decode-path fixes** (vendor/README.md 47-51): cros-codecs (HEVC
  entry points, the RT format, P010, the other layouts, HEVC range extensions), cros-libva
  (HEVC extension buffers) and matroska-demuxer (seeking through Cues, MaxCLL).
- **Hyprland and covered surfaces**: unknown whether it stops frame callbacks for a fully
  covered background layer (see above); the explicit pause policy covers the cases that matter.

## Built (2026-11-30)

- **The surface.** `kestrel-scene::live::Live`: the wallpaper surface's `Target` on a thread
  of its own (`kestrel-live`). It shows the still (shared memory, `Target::show`) until its
  GPU context (`gpu::LiveGl`: its own context, no glyph atlases) and first live picture are
  ready, then draws on the GPU; any failure (no EGL, an import, a swap, a GPU reset) drops the
  context and shows the still again. One inbox + eventfd for the host's commands; the decoder
  pokes the same eventfd (`Player::watch`) when a picture becomes ready while none was, so a
  thread waiting for its first picture or a late one sleeps instead of polling. Frame callback
  per swap, no `FRAME_WAIT`; nothing new due: a poll timeout until `next_due`. The shown
  `Frame` is held until the next swap; imports are cached by the DMA-BUF's inode (at most 48,
  dropped with the clip).
- **The host.** `render::Lives` beside `Stills`: a `Role::Wallpaper` surface is a live one
  while the wallpaper is live; a still/live switch on the same surface lets the old owner go
  first (`App::retain_live`, then `Stills::sync`, then `App::sync_live`); a surface that is
  going is released on a reaper thread (the UI thread never waits for a GL teardown there).
- **The app.** `app::live`: `kind_of` (a video by its first bytes, a shader by `.frag`/
  `.glsl`), `load_wallpaper` reads the cached still and colours for a live path too; with
  none cached, one screen reads its first live picture back at 1920x1080 and the app writes the
  cache and takes the colours from it (`Msg::Seeded`). `Player::open` on a blocking task.
  Pause per screen (`live_pause_reason`): `kestrel wallpaper pause`, game mode, the lock
  (hyprland-lock-notify-v1, `subs::locked`), on battery, a fullscreen (or maximized) window on
  that screen's workspace; the clip's clock is held when every screen holds it, and its decoder
  freed `release_after` seconds later (one wake, `subs::at`); playing again opens it anew
  where it was (second pass). A failure: the journal, one notification, the still.
- **Shaders.** The same thread compiles and draws `Shadertoy`; `iTime` moves only while drawn
  (the 250 ms stall rule), capped at `fps` (30 by default); the file's folder is watched
  (`subs::shader_saved`), a broken edit keeps the last good shader and says why once.

Measured in the rig (nested Hyprland, headless 1920x1080@60, `make fast` build, this machine,
2026-11-30; CPU from /proc of the rig's kestrel, the whole process; ffmpeg test clips):

| Case | CPU (one core) | Frames |
|---|---|---|
| H.264 1080p60 playing | 10.2 % (decode thread 4.7, live thread 3.2, UI thread 1.4: the Wayland socket's events are read there and routed to the live queue) | 621 in 10 s, mean 16.79 ms apart, 12 over 20 ms (with `KESTREL_TRACE`) |
| H.264 1080p30 playing | 5.6 % | 33.4 ms apart |
| Shader (`plasma.frag`), 30 fps cap | 1.4 % | |
| Held (fullscreen window, or `kestrel wallpaper pause`) | 0.1 % (no wake-ups from the wallpaper) | none |
| Start, still cached | the still on the first frame; first live picture 109 ms after start (decoder 20 ms, buffers 18 ms, GL root 89 ms) | |

## Second pass (2026-11-30)

### Never a black screen

A clip with no still of its own (never played to its first picture) used to leave nothing on
the surface while it started, and plain black when it failed first. Now the last picture shown
(the newest copy in the wallpaper cache that is not the clip's own: `wallpaper_cache_last`)
stays up until the clip's first picture (`live::State::shown_until_first`). Only a transition (QA 2026-12-05, zero fallbacks): when the
clip fails before its first picture, or its decoder has none 30 s after opening
(`FIRST_PICTURE_WITHIN`), the borrowed picture goes, the notice says why, and the wallpaper is
black (`Show::Failed`) until another is chosen. The live thread draws a still that comes after its GPU
context through the GPU (`still_gl`), since the surface is EGL's by then. Every path, checked
in the rig where it says:

| Failure | What stays |
|---|---|
| Opens, fails before its first picture (H.264 4:4:4: now refused before opening; a broken file) | black, and the notice (since 2026-12-05; the last wallpaper before) |
| Shader fails to compile at start | black, and the notice (since 2026-12-05) |
| Decoder error mid-play, GPU import refused | the last picture drawn; after a resize, the still |
| File deleted while playing | plays on (MP4, GIF and now MKV read the same open file; a rewind no longer opens the path again) |
| Drive removed while playing | the last picture; "the file could not be read any more" once |
| File not there at start (deleted, drive not mounted) | the last wallpaper from the cache, one notice (rig, `gone.mp4`) |
| GPU reset, no EGL | the still (as before) |

### Seek and resume

`Demuxer::seek(t)` goes to the key picture at or before `t`: MP4 from the sample table's sync
samples; Matroska/WebM through matroska-demuxer's seek (its Cues, else a scan of the cluster
headers) a second before `t`, the key pictures from there to `t` read, the window doubling back
until one is found. The crate resolved a Cue's relative position against the first cluster and
landed past the end of every ffmpeg-written file: fixed in the vendored copy (patch 48).
`Options::start` decodes from that key picture and shows nothing before `start`; a clip whose
decoder was freed (`release_after`) opens again at `Player::position()`, the picture that was on
screen, so playing again shows the same picture and goes on. Tests: every key picture of
`seek.mp4` (H.264 with B-frames), `seek.webm` (VP9, Cues) and `seek-nocues.mkv`, exact first
pictures from 0, 0.5, 1.5 and 1.98 s on the GPU, and a release-and-resume after a loop. Rig:
held 3 s at 4.867 s, played again "starting at 4.867 s (key picture at 3.967 s)".

### Late pictures

Three changes: about 100 ms decoded ahead (`AHEAD_TIME`: 3 pictures at 30 fps, 6 at 60, at
most 8; +3 buffers at 60 fps); the decode thread and the live surface's thread raised as the
render threads are (`on_thread_start` hooks: kestrel-video and kestrel-scene take a function,
the shell passes `services::rtkit::raise_this_thread`: a 300 µs EEVDF slice, then rtkit's nice
-11); and the clock starts with the first picture shown (it ran while the decoder started, so
the first pictures were late and skipped: the bench's "1 not decoded in time" on every clip,
and a thumbnail or poster that was not the first picture).

`examples/bench`, H.264 1080p60 35 Mbit/s, 15 s real time, during a fresh `cargo build -j 24`
of three workspace crates (rustc at nice -4), two runs in opposite orders:

| | Load average | Shown of 900 | Not decoded in time |
|---|---|---|---|
| Before (3 ahead, normal priority) | 14 / 29 | 883 / 900 | 6 / 10 |
| 6 ahead, normal priority (`--plain`) | 17 / 28 | 900 / 900 | 5 / 5 |
| 6 ahead, raised | 21 / 27 | 900 / 900 | 3 / 3 |

Idle, after the clock fix: 0 of 480 (1080p60) and 0 of 240 (4K30 Main10). The load here was
lighter than the first measurement's (load ~80); not measured at that load.

### Animated GIFs

GIFs play through the same `Player` and clock: decoded on the CPU by the shell's `image` crate
(frames composed onto the canvas with their disposal), the browsers' timing (a delay under
20 ms is 100 ms; the NETSCAPE2.0 loop count: none plays once, 0 forever), frames kept after the
first loop when all fit in 64 MiB (else decoded each loop, a few ahead). Drawn as one texture,
each frame uploaded into it (`dmabuf::Rgba`); the still is frame 0. Listed and playable in the
picker (Lively's `gif` items and `.gif` files in the folders). Rig: 480x270, 30 frames at 15
fps: 0.6 % of a core for the whole shell.

### Lua

`kestrel.on("wallpaper", fn)` gets `{state, reason, path}` (`playing`, `paused`, `failed`,
`still`) when it changes (`App::tell_wallpaper_state`, after every turn, sent only on a
change); `kestrel.wallpaper.pause(true|false)`, `.play()`, `.toggle()` (`App::wallpaper_do`,
shared with the socket's commands) and `.status()` (read from the state the shell last
published: the Lua thread never asks the UI thread). Unit-tested; docs/CUSTOMIZE.md.

### Plain failures, and the picker checks first

`caps`: the stream's codec, profile, bit depth and chroma format from its first key picture
(H.264/HEVC SPS, the VP9 frame header, the AV1 sequence header), checked against what kestrel
draws (4:2:0, 4:2:2 and 4:4:4 of 8 to 12 bits, not VP9 4:2:2) and the profiles this GPU's
driver decodes (`vaQueryConfigProfiles`
and `VAEntrypointVLD`, asked once per render node), and a decoding context made at the clip's
size (the driver's `VAConfigAttribMaxPictureWidth` is not the limit: iHD says 8192 for H.264
and refuses a 5120-wide context; the largest it takes is found by halving and said: "5120 ×
1440 is wider than this GPU decodes H.264 (4096)"). The picker runs it on every clip it lists,
in both views (remembered by path, size and time), and dims what fails with the reason ("8-bit
H.264 4:4:4 (High 4:4:4): no GPU decodes this through VA-API"); `Player::open` and
the wallpaper load refuse the same way.

The picker's folder view shows everything in the folder kestrel can set (pictures, clips, GIFs,
shaders: `services::wallpapers::classify`, the one rule both views use; a clip's thumbnail is
its first picture, a shader's its icon), and it opens on the view that holds the current
wallpaper (`opens_live`: in the folder, the folder; a clip or shader elsewhere, Live). An
empty folder says "Nothing to set in ~/Videos/Wallpapers". Errors are plain words ("the GPU could not decode the picture at
0.1 s (the file may be damaged)", "the file could not be read any more (moved, deleted, or its
drive removed)"); the driver's detail is in the journal only.

## HDR and 10-bit

### Decode

10-bit streams decode into P010 DMA-BUFs: the same one-R8-buffer layout as NV12 at two bytes a
sample, Intel Y-tiled, taken by iHD for HEVC Main10, VP9 profile 2 and AV1 10-bit (cros-codecs
needed the stream's RT format and a P010 format: vendored patch 49). Apple's aerials (4K HEVC
Main10 in MOV, wavefront: also patch 47) play: 242-253 pictures a second as fast as it goes,
3840x2160 at 30 fps in real time 1.8-3.1 % of a core for decoding (bench) and 5.1 % for the
whole shell in the rig (decode, the live thread, the UI thread), each frame drawn in 0.1 ms.
Memory: 15 P010 buffers of 24 MiB = 360 MiB of GPU memory at 4K (log line), about twice NV12.

### Drawing

A picture that is not 8-bit 4:2:0 SDR BT.709/601 is imported as plain textures
(`dmabuf::import_planes`: two planes as `R16` and `GR1616`, or `R8` and `GR88`; packed 4:2:2
as one half-width `ABGR16161616`/`ABGR8888` of Y0 Cb Y1 Cr pairs; packed 4:4:4 as one
`ABGR8888` (XYUV), `ABGR2101010` (Y410) or `ABGR16161616` (Y412)) and converted by kestrel's
own shader (`gpu::colour`, `colour::Store`), not the driver's external sampler: full precision
(each layout's 8, 10 or 12 bits read exactly), packed 4:2:2's luma and left-sited chroma
interpolated from the samples themselves, the clip's matrix and range, chroma sited as
MPEG-2's, then by what the clip is:

- SDR BT.709/601: R'G'B' as it is, ordered-dithered (8x8 Bayer) to the 8-bit surface.
- SDR BT.2020: linear (BT.1886), gamut mapped to BT.709, encoded again.
- HDR (PQ, HLG) on an SDR screen: libplacebo's colour mapping (v7.387, what mpv's default
  `vo_gpu_next` uses), evaluated in the shader instead of LUTs: the ITU-R BT.2390 EETF in PQ
  (knee offset 0.5, the ITU's; black point adaptation to SDR white / 1000), applied per cone
  in libplacebo's LMS (Hunt-Pointer-Estevez, 4 % crosstalk) and blended at its default film
  strength 0.3 with the brightest channel's gain; gamut mapped as its `desaturate` (IPT, the
  intensity and hue kept, chroma halved to fit BT.709); encoded with a pure 2.2 gamma (its
  `pl_color_space_monitor`). The source's peak as libplacebo infers it: the mastering display's,
  else MaxCLL, else 10000 cd/m² for PQ, 1000 for HLG. HLG: inverse OETF and the BT.2100 OOTF
  for 1000 cd/m² (gamma 1.2). Sources: libplacebo `src/shaders/colorspace.c`,
  `src/tone_mapping.c`, `src/gamut_mapping.c`, `src/colorspace.c` at v7.387.0; mpv's
  `video/out/gpu/video_shaders.c` read for its BT.2390 branch.

Colour metadata: Matroska's `Colour` (its MaxCLL/MaxFALL fixed in the vendored crate: they read
the matrix element), MP4's `colr`/`mdcv`/`clli` from the sample entry, then the H.264/HEVC VUI
and SEI 137/144, the AV1 sequence header and metadata OBUs (`kestrel_video::colour`).

Checked against libplacebo itself (`ffmpeg -vf libplacebo` on Vulkan, same target, BT.2390 at
0.5, desaturate, no peak detection), first pictures of the 10-bit test clips at 144 points,
largest channel error of 255 (`gpu::colour` test):

| Clip | Median | 90th percentile | Worst |
|---|---|---|---|
| HEVC Main10 SDR BT.709 | 0 | 6 | 16 (chroma edges) |
| HEVC Main10 PQ, mastered 1000 cd/m² | 1 | 11 | 18 (saturated 400-800 cd/m² patches) |
| VP9 profile 2 PQ, no metadata (10000) | 1 | 4 | 21 |
| AV1 10-bit HLG | 6 | 12 | 16 |

The test pictures are made for it (described in tests/decode.rs): a grey ramp 0-1000 cd/m²,
BT.709 colours at 50-800 cd/m², and BT.2020-only colours. What differs is
libplacebo's adaptive film-response weight and its LUT-sampled gamut mapping; greys match.

**Measured light** (`gpu::peak`, mpv's default `hdr-compute-peak`): on a GPU with OpenGL ES 3.1
each HDR picture is measured before it is drawn, all on the GPU and never waited for: a compute
pass at the points the picture is shown at (a 4K clip on a 1080p screen: 1920x1080 points, read
as the picture shader reads them), each group a 16x16 block of them as libplacebo groups pixels,
8x8 invocations of 2x2 points combined by a tree reduction (libplacebo's `pl_shader_detect_peak`:
12 slices of counters, 14-bit PQ
luminance and 16-bit linear brightest channel, 1 % PQ black cutoff, the brightest pixel), then
one invocation that smooths it (`update_peak_buf`: IIR over 20 pictures, scene changes of 1-3 %
PQ taken at once) and works out the curve into the buffer the picture shader reads as its
`Tone` block (`colour::tone`, the same function the static path uses, and the GPU's tested
against it). With the measurement come libplacebo 7.387's dynamic target (a scene whose
average is far above SDR white is tone mapped into a virtual target and dimmed by the rest)
and its mastering-peak soft clip (trusted while the measured scene stays under the mastering
peak). A clip with no metadata is no longer taken at 10000 cd/m². Each new clip starts the
smoothing afresh. Checked against libplacebo with its peak detection on (`peak_detect=1:
percentile=100`, `colour_reference_peak.in`):

| Clip, measured | Median | 90th percentile | Worst |
|---|---|---|---|
| HEVC Main10 PQ, mastered 1000 cd/m² (measures 1543) | 1 | 8 | 18 |
| VP9 profile 2 PQ, no metadata | 1 | 6 | 22 |
| AV1 10-bit HLG | 5 | 11 | 14 |

Its GPU cost on Iris Xe (`what_measuring_costs`): a 4K PQ picture 3.4 ms at all its pixels, 1.1
ms at the 1080p points it is shown at on a 1080p screen (about 3 % of the GPU at 30 fps). A
first version, one invocation a pixel with five shared atomics each, cost 4.5 ms at 4K.

### Pacing on the screen's refresh

Each picture is chosen for the refresh it is seen on and committed at the same point of the
refresh every time (`live::Present`), as mpv's display-synced timing and Android's
Choreographer do. The grid is the compositor's own: the wallpaper surface asks
`wp_presentation` feedback for every frame (when it turned to light, and the period). A frame
committed now is for the first refresh at least half a refresh ahead, and the picture shown is
the one whose time is at most half a refresh past it (mpv's `vo.c` lead). When nothing new is
due, the thread wakes half a refresh before the refresh the next picture is for, not when a
free-running timer says the picture fell due.

Measured on the live desktop (Dell 1920x1080@60, Hyprland 0.57.2, `KESTREL_TRACE` "live
presented" lines): before, woken by the timer, a commit reached the screen 10 or 20 ms later by
where it fell in the refresh, and of a 30 fps clip's pictures 169 of 301 showed for exactly 2
refreshes (the rest 1 or 3: judder). After, every commit reaches the screen 8 ms later, and 383
of 389 show for exactly 2 refreshes (3 single late frames); a 60 fps clip shows 540 of 540 on
consecutive refreshes. The rig's headless output reports frames as shown when drawn, so pacing
is judged on a real screen only.

### An HDR screen

When the compositor's preferred description for the wallpaper surface (`wp-color-management-v1`
surface feedback) has the PQ transfer, a PQ clip is not tone mapped: its R'G'B' is drawn onto a
10-bit EGL surface (`RGB10_A2`) described as HDR10 (PQ, BT.2020, the clip's mastering display,
MaxCLL and MaxFALL), dithered to 10 bits; a change of the screen's preference makes the context
again. Hyprland 0.57.2 offers it (parametric descriptions, PQ, BT.2020, mastering primaries,
perceptual intent). Tested only in the rig: its headless output switched to HDR (`cm = "hdr"`,
`supports_hdr`) made the surface HDR10 and back to SDR live; no real HDR screen here, so how it
looks on one is not verified. An HLG clip on an HDR screen is passed through the same way, its
surface described as HLG (BT.2020) when the compositor takes that transfer (Hyprland 0.57.2
does); tested in the rig (`drawn as HLG for an HDR screen`), not on a real screen.

### Files

`crates/kestrel-video/src/{caps,colour,gif}.rs`, `player.rs` (seek start, ahead by time, GIFs,
plain errors, clock), `demux.rs` (seek, colour, stream), `buffers.rs` (P010);
`crates/kestrel-scene/src/gpu/colour.rs` (+ `colour_reference.in`), `gpu/peak.rs` (+
`colour_reference_peak.in`), `gpu/dmabuf.rs` (planes,
RGBA textures), `gpu/egl.rs` and `gpu/mod.rs` (10-bit config), `live.rs`, `wayland.rs` (colour
management); `src/app/live.rs`, `src/app/wallpaper.rs`, `src/lua.rs`, `src/panels/wallpaper.rs`,
`crates/kestrel-services/src/wallpapers.rs`; vendor/cros-codecs and vendor/matroska-demuxer.

## Next integration steps

Steps 1-8 below are built (above, and "Second pass"); 9 (a rig recording to review) is what is
left.

1. **Decide the libva linking question** (risk above), then add `kestrel-video` to the shell's
   dependencies, to the Makefile's clippy/test lists, and `libva` (and `intel-media-driver` as an
   optdepend) to the PKGBUILD.
2. **A live wallpaper surface on a render thread.** Today the wallpaper is a `Stills` surface
   (CPU, shared memory, no thread). Add a `render::Live` kind beside `Stills`: the same layer
   surface (`surfaces::wallpaper_settings`), handed over to a thread that makes a `GlSurface`
   for it, waits on frame callbacks with no `FRAME_WAIT` fallback, and each callback calls
   `Player::frame(now)`; when `seq` changed it imports (cached by the buffer's inode: `fstat` of
   the fd), draws `dmabuf::Program` with `dmabuf::cover(picture, surface)` and swaps the whole
   surface; when not, it sleeps until `next_due()` and asks for one callback. Keep the shown
   `Frame` until the next swap. A render-thread failure falls back to the still.
3. **`App` owns the players**: `HashMap<PathBuf, Arc<Player>>` shared by the outputs showing a
   path; `config.wallpaper` pointing at a video or `.frag` makes `Role::Wallpaper` surfaces
   live ones; `Status::Failed` → log + one notification + still.
4. **Poster and colours**: on the first picture, the render thread draws it once into an
   offscreen 1920x1080 FBO, reads it back and sends it to the UI thread, which runs
   `wallpaper_cache_write` and the colour seed as for a still picture (`load_wallpaper`).
5. **Pause policy** in a new `src/app/live.rs`: from the Hyprland clients state, logind lock,
   UPower and game mode, per output → `Player::set_paused`; drop players paused longer than
   `release_after`.
6. **Config, IPC, Lua** as above; docs/CUSTOMIZE.md.
7. **Seek** in kestrel-video (MP4: the last sync sample before the time; MKV: cues), for
   resuming a released clip where it was. And the late-picture fixes from Measurements (a time
   ahead, rtkit priority), checked on an unloaded machine with `examples/bench.rs`.
8. **Shader wallpapers** on the same live surface: `Shadertoy::draw` instead of the video draw,
   fps cap, file watch.
9. Rig test with a fake fullscreen window and the trace log (`KESTREL_TRACE`) before anything
   is shown; a rig recording is reviewed before installing.
