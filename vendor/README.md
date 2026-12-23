# Vendored dependencies

Six crates are vendored and patched: tiny-skia, the CPU rasteriser kestrel-scene draws with,
cosmic-text, which shapes kestrel's text, cros-libva and cros-codecs, the VA-API bindings and
decoders under kestrel-video, matroska-demuxer, which reads its MKV/WebM clips, and pipewire,
the bindings the sound service talks to PipeWire through. Every
change against the published source is listed below (numbered as they were when four crates were
vendored). In the code most are marked `kestrel patch` or `kestrel:`, so `grep -rn kestrel
vendor/` finds them.

| Directory | Original | Wired in |
|---|---|---|
| `tiny-skia/` | crates.io `tiny-skia` 0.11.4 (BSD-3-Clause) | `[patch.crates-io]` |
| `cosmic-text/` | crates.io `cosmic-text` 0.19.0 (MIT OR Apache-2.0) | `[patch.crates-io]` |
| `cros-libva/` | crates.io `cros-libva` 0.0.12 (BSD-3-Clause) | `[patch.crates-io]` |
| `cros-codecs/` | crates.io `cros-codecs` 0.0.6 (BSD-3-Clause) | `[patch.crates-io]` |
| `matroska-demuxer/` | crates.io `matroska-demuxer` 0.8.1 (Zlib OR MIT OR Apache-2.0) | `[patch.crates-io]` |
| `pipewire/` | crates.io `pipewire` 0.10.1 (MIT) | `[patch.crates-io]` |

Files that differ only by packaging are not patches: `.cargo-ok`, `Cargo.toml.orig`,
`.cargo_vcs_info.json` and `Cargo.lock`.

The vendored iced_layershell (patches 1-16, 26-39), iced_tiny_skia (17-20, 28) and softbuffer
(24-25) went with iced on 2026-11-22: kestrel's own runtime (crates/kestrel-runtime) owns the
Wayland connection, its surfaces and input, and kestrel-scene draws and presents every surface
with its own buffers. Their notes are in git history (this file before that day).

## tiny-skia (0.11.4)

21. **Rectangle hint on `Mask`**: `Mask::set_rect_hint` declares the mask to be exactly a
    rectangle (opaque inside, empty outside); `fill_rect` and `fill_path` then clip their scan to
    it and skip the per-pixel mask stage. Every way of changing the mask's data (`data_mut`,
    `clear`, `invert`, `fill_path`, `intersect_path`, sub-pixmaps) drops the hint. `src/mask.rs`,
    `src/painter.rs`. Why: profiled 2026-11-14, `mask_u8` was 47 % of drawing time (every shape
    crossing a damaged area was scanned whole and masked pixel by pixel); clipboard key moves
    ~12 -> ~3.8 ms raster per frame. Only pays with a caller that sets it (kestrel-scene's compositor, for its damage clip). Upstream: no.
    Keep. Note: `set_rect_hint` was inserted below `data_mut`'s doc line, so rustdoc shows
    "Returns the mutable internal data." on `set_rect_hint` and none on `data_mut`.
    `stroke_path` with a hinted mask skips the hairline stroker (which reads the mask's pixels,
    none here: every stroke 1 px or thinner was masked away, so the core's 1 px borders, the
    frosted pills' rims and the lock screen's field edge never showed; found 2026-11-22) and
    strokes through `fill_path`, which clips to the hint.
22. **`SUPERSAMPLE_SHIFT = 3`**: 8x8 anti-aliasing samples per pixel instead of 4x4, so curves
    on 1x screens (pills, circles, rings) get 64 edge shades instead of 16. `src/scan/path_aa.rs`
    (marked `kestrel:`; 2026-11-13). Upstream: no, no issue; unlikely as a default (slower,
    changes every resvg output). Keep.
23. **Lints off for the vendored code**: `#![allow(warnings, clippy::all, clippy::pedantic)]` in
    `src/lib.rs`, so `make check`'s clippy `-D warnings` does not fail on upstream code. Its
    comment still says "Vendored for one change (SUPERSAMPLE_SHIFT)", which 21 made out of date.
    Not for upstream.

## cosmic-text (0.19.0)

Vendored 2026-11-22 (0.15.0) without its screenshots, sample texts, test fonts and shell scripts
(not built); moved to 0.19.0 on 2026-12-16 with patches 40-45 carried over (44 rebased onto
0.19's variable-weight match: the filter it drops now also took variable faces; the keys stay
sorted by weight difference). 0.19's own: lazy `Buffer` setters (no font system passed),
ellipsizing at the start, middle or end, ligature-safe line breaks, variable fonts matched on
their `wght` axis. kestrel's 146 headless shots are identical but for the clock.

40. **Fallback families at their nearest weight**: the script and common fallback stages take a
    listed family's face closest in weight (the match keys are sorted by weight difference), not
    only a face at exactly the weight asked for. `src/font/fallback/mod.rs` (marked `kestrel
    patch 40`). Why: kestrel's text is 500/600 and fallback families mostly ship 400 (Noto Sans
    CJK, Noto Sans Symbols), so no fallback family ever matched and the last stage loaded every
    font on the system until one had the glyphs: 55 ms and 42 MB of mapped font files for one CJK
    word (measured 2026-11-22), per thread (each render thread has its own font system); after:
    0.3 ms and one font file. Pango and fontconfig substitute the nearest weight the same way.
    Upstream: still exact-weight in 0.19.0; related open PR pop-os/cosmic-text#551 (nearest weight
    in the requested family, not in fallbacks). Keep until upstream does both.
41. **Lints off for the vendored code**: `#![allow(warnings, clippy::all, clippy::pedantic)]` in
    `src/lib.rs`, as tiny-skia's 23.

42. **A word the last stage found nothing for is remembered**: `NO_FALLBACK` in
    `src/font/fallback/mod.rs`, set from `src/font/shape.rs` (marked `kestrel patch 42`) when the
    every-font stage ran and covered nothing; the next font system (one per render thread) and
    the next time the word comes skip that stage. Words where it covered anything are never
    kept, so nothing that renders can lose a glyph. Why: a character no installed font has
    loaded every font once per render thread (rig, no CJK font: ~1,330 font files for one
    notification, 2026-11-22); now once per process (674). Upstream: no. Keep until the stage
    asks fontconfig.

43. **The last stage asks which fonts have the characters**: `set_coverage` (exported) takes a
    function from a character to the font files that have it; the last stage then tries only
    those files, and none for a character no font has. `src/font/fallback/mod.rs` (marked
    `kestrel patch 43`). kestrel gives it fontconfig's cache (`look::coverage`, kept per
    character; fontconfig read on its own thread at start), as Chrome and Pango find fallbacks
    without opening fonts. Why: the first sight of a character no installed font has loaded
    every font (rig: 674 files, 201 ms on the UI thread for one notification, 2026-11-22);
    now 16 files, 11 ms. Upstream: no. Keep.
44. **The requested family at its nearest weight**: the first stage takes the asked-for family's
    face closest in weight, not only an exact match; and patch 43's last stage always tries the
    app's own fonts (given as bytes, unknown to fontconfig). `src/font/fallback/mod.rs` (marked
    `kestrel patch 44`). Why: kestrel's icon font is weight 500 and icons ask for 400; the family
    was skipped, and once patch 43 limited the last stage to fontconfig's files, other fonts'
    glyphs at the icon code points showed everywhere (a Nerd Font's magnet for the thermometer,
    boxes in Settings; seen in screenshots 2026-11-23). Upstream: pop-os/cosmic-text#551 (open).
45. **Never no font at all**: when every stage finds nothing before any font was given, the
    first font that fits the attributes stands in (`impl Iterator for FontFallbackIter`, marked
    `kestrel patch 45`). Why: the shaper does `font_iter.next().expect("no default font
    found")`; since kestrel starts with its own fonts and adds the system's when indexed
    (2026-11-23), a run naming a system family (the emoji panel's Twemoji) in those first
    moments panicked (the screen checks caught it). The FontsReady redraw then shapes it with
    the right font. Upstream: no.

## cros-libva (0.0.12)

46. **VP9 encoder picture parameters zero what newer headers add**: `..Default::default()` after
    the listed fields of `VAEncPictureParameterBufferVP9` (`src/buffer/vp9.rs`, marked
    `kestrel patch`). Why: its bindings are generated from the system's libva headers, and libva
    2.23 added `seg_id_block_size` and `va_reserved8` to that struct, so the crate did not
    compile at all against Arch's libva 2.24 (kestrel never encodes; the decoders need the
    crate to build). 0.0.12 is the version cros-codecs 0.0.6 asks for (0.0.13 has the same
    error). Upstream: fixed in chromeos/cros-libva#37 (2026-09-01), not released yet. Drop this
    when a release with it is out and cros-codecs takes it.

## 47. cros-codecs: HEVC entry points as a list (2026-11-30)

`vendor/cros-codecs` (0.0.6). `SliceHeader::entry_point_offset_minus1` was `[u32; 32]`, but
`num_entry_point_offsets` is bounded by the stream (wavefront: one per CTB row; tiles: one per
tile; both: their product), not 32. Apple's 4K HEVC aerials (3840x2160, 64x64 CTBs, wavefront)
carry 33 and the parser indexed past the end: "index out of bounds: the len is 32 but the index
is 32", the decode thread panicked and the clip could not play. Now a `Vec<u32>` filled as read;
the copy-and-restore in the dependent-slice path takes it with `mem::take`. To drop when
upstream fixes it (chromeos/cros-codecs).

Its `test_data` folders (binary streams for cros-codecs' own tests, not built by kestrel) are left out.

## 48. matroska-demuxer: seeking through the Cues, and the light levels (2026-11-30)

`vendor/matroska-demuxer` (0.8.1, Zlib OR MIT OR Apache-2.0), both marked `kestrel patch` in
`src/lib.rs`:

- **A cue's relative position counts from its own cluster**: in `seek_broad_phase`, a Cue point
  with a `CueRelativePosition` was resolved against the file's *first* cluster
  (`get_cluster_offset_and_timestamp(cluster_start)`) instead of the cluster the cue names, so
  every seek through the Cues of a file that has relative positions (all of ffmpeg's: it
  writes them) landed in the wrong place, usually past the end. Why: kestrel-video resumes a
  released clip where it was (`Demuxer::seek`).
- **MaxCLL and MaxFALL read their own elements**: `Colour::new` read both from
  `MatrixCoefficients` (a BT.2020 clip said its brightest pixel was 9 cd/m²). Why: the HDR tone
  mapping takes the clip's peak from them.

Upstream: both still in master as of 2026-11-30 (last commit 2026-08-07, release 0.8.1); not
reported yet. Packaging only: the crate's own tests (and their `[[test]]` entry), its CI folder,
`.gitignore` and `Cargo.lock` were left out.

## 49. cros-codecs: 10-bit decoding (2026-11-30)

`vendor/cros-codecs` (0.0.6), marked `kestrel patch`. The VA config was always made with
`VA_RT_FORMAT_YUV420` whatever the stream (its own `TODO: We should obtain RT_FORMAT from
stream_info`), so HEVC Main10, VP9 profile 2 and AV1 10-bit either got no config ("Could not
create VAConfig") or decoded into 8-bit surfaces ("invalid parameter" at the first picture):

- `backend/vaapi/decoder.rs` `new_sequence`: the config takes the stream's own RT format
  (`rt_format()`, which every codec already computes), and `StreamInfo::format` says `P010`
  for 10-bit 4:2:0, so the caller allocates P010 frames.
- `lib.rs`: `DecodedFormat::P010` (with its fourcc), `video_frame.rs`: its planes (two, 2 and
  4 bytes an element), `video_frame/generic_dma_video_frame.rs`: imported into VA-API as
  `VA_RT_FORMAT_YUV420_10`.

Upstream: the TODO is still in cros-codecs' main; not reported yet.

## 50. cros-codecs: 12-bit, 4:2:2 and 4:4:4 decoding (2026-11-30)

`vendor/cros-codecs` (0.0.6), marked `kestrel patch (50)`. Only 4:2:0 at 8 and 10 bits had a
frame format, and HEVC's range extensions profile had no VA profile at all (`unimplemented!
("Adding more profile support based on A.3. is still TODO")`: the decoder thread panicked):

- `lib.rs`: `DecodedFormat::{P012, YUYV, Y210, Y212, XYUV, Y410, Y412}`, the layouts Intel's
  driver decodes 12-bit 4:2:0, 4:2:2 and 4:4:4 into (as ffmpeg's VA-API decoder picks them:
  p012le, yuyv422, y210le, y212le, vuyx, xv30le, xv36le), with their fourccs and sizes;
  `video_frame.rs`: their planes (P012 two like P010, the packed ones one) and bytes a pixel;
  `video_frame/generic_dma_video_frame.rs`: their VA RT formats, and DRM's `YUYV` named
  `YUY2` to VA-API (the one fourcc the two name differently);
  `backend/vaapi/decoder.rs`: the RT format to the frame format.
- `decoder/stateless/h265/vaapi.rs`: `Profile::RangeExtensions` by the smallest VA profile
  that holds the stream (4:2:0 up to 12 bits Main12; 4:2:2 Main422_10 or _12, 8-bit too, as
  VA-API has no 8-bit 4:2:2 profile; 4:4:4 Main444, _10, _12), as ffmpeg maps them.

## 51. cros-codecs and cros-libva: HEVC range extension parameters in one buffer (2026-11-30)

`vendor/cros-codecs` (`kestrel patch (51)`) and `vendor/cros-libva` (`kestrel patch`). For the
range extensions and SCC profiles cros-codecs sent the picture's range extension (and SCC)
parameters, and each slice's, as buffers of their own; VA-API takes them in one
`VAPictureParameterBufferHEVCExtension` / `VASliceParameterBufferHEVCExtension` (va_dec_hevc.h,
as ffmpeg's `vaapi_hevc.c` sends them). iHD read the 24-byte extension as a whole picture's
parameters and failed every picture ("internal decoding error"). cros-libva gains
`PictureParameterBufferHEVCExtension` and `SliceParameterBufferHEVCExtension` (the bindings
already had the structs) and the `HEVCExtension` buffer variants; cros-codecs builds them.
Also `is_scc_ext_profile` listed `VAProfileHEVCMain444_10` (a range extensions profile) where
`VAProfileHEVCSccMain444_10` was meant, so 10-bit 4:4:4 got SCC parameters.

Checked: the 12-bit, 4:2:2 and 4:4:4 test clips decode on this GPU and draw within 1 of 255
of libplacebo's rendering (17 at a chroma edge for 12-bit 4:2:0, as 10-bit); kestrel-scene
`every_decode_layout_matches_libplacebo`, kestrel-video `every_sampling_and_depth_decodes_into_its_layout`.

## 52. cros-codecs: the start code search (2026-11-30)

`vendor/cros-codecs` (`kestrel patch (52)`, `codec/h264/nalu.rs`, shared by H.264 and HEVC).
Each NAL unit's start code was found by comparing every 3-byte window of the stream
(`windows(3).position`): the decode thread's largest single cost (11.6 % of its samples on a
30 Mbit/s 1440p60 H.264 clip, `perf record`). Now the rare `01` byte is found with memchr's
vector search and only its two preceding zeros are checked, as ffmpeg's
`avpriv_find_start_code` skips ahead: 0.25 % of the samples. Tested against the old scan on
random streams dense with 00 and 01 (`start_code_tests`). `memchr` was already in the build.

## 53. cros-codecs: decode surfaces by what the decoder holds (2026-11-30)

`vendor/cros-codecs` (`kestrel patch (53)`). Each codec told its caller to allocate its DPB's
worth of pictures plus 4 spare (VP9 12, AV1 16, VP8 7), and the caller added what it holds on
top (pictures ahead, the one shown, the one being swapped out), so 3-7 buffers were never used:
at 4K 10-bit, 24 MB each. Now each says what the decoder itself holds and the picture it
decodes: H.264 its DPB (already the stream's `max_dec_frame_buffering` when the VUI says it)
plus 1; HEVC the DPB the stream declares (`sps_max_dec_pic_buffering_minus1` of its highest
sub-layer, 7.4.3.2.1, within the level's maximum; `Sps::dpb_size`, also the DPB's own size)
plus 1; VP9 and AV1 their 8 reference slots plus 1; VP8 its 3 references plus 1. kestrel-video
adds one buffer at a time should a stream ever hold more than it said (`Run::grow`: the decoder
starved with no picture waiting to be shown). Measured: a 4K 10-bit HEVC clip 15 to 12 buffers
(73 MB less), 4K60 H.264 18 to 15 (37 MB), 1440p60 H.264 17 to 14; every test clip and seven
real clips played through with no picture late and no buffer added.

## 54. pipewire: param enumerations return their sequence number (2026-12-02)

`vendor/pipewire` (`kestrel patch 54`, `src/node.rs` and `src/device.rs`). `Node::enum_params`
and `Device::enum_params` dropped the C call's return value. Over the native protocol the `seq`
given is not sent: the request carries its own message's number (`SPA_RESULT_RETURN_ASYNC`),
which `pw_node_enum_params` returns and every `param` reply carries. pipewire-pulse matches
replies to their enumeration by that returned number (manager.c); without it the sound
service's graph matched them by the number it gave, kept none, and found no outputs (seen live:
replies carried 1073741837.. while 1.. was asked). Both now return the call's `SpaResult`.
Upstream: 0.10.1 is the latest release, its source marks it `FIXME: Return result?`. Keep until
upstream returns it.
