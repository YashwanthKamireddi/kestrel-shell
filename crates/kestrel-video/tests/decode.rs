//! The test clips (tests/data, 30 pictures of ffmpeg's testsrc2 at 256x144, 30 fps, made once
//! with the ffmpeg CLI: `ffmpeg -f lavfi -i testsrc2=size=256x144:rate=30 -frames:v 30 …`;
//! `vp8.webm` with `-c:v libvpx -b:v 1M`).
//! For seeking, 60 pictures with a key picture every 10 (`-g 10 -keyint_min 10`): `seek.mp4`
//! (H.264 with B-frames, so decode and show order differ), `seek.webm` (VP9, with Cues) and
//! `seek-nocues.mkv` (H.264 written to a pipe, so ffmpeg wrote no Cues). GIFs: `anim.gif`
//! (64x36, 6 frames of 50 ms, `-loop 0`: forever) and `once.gif` (5 frames of 10 ms, `-loop
//! -1`: no NETSCAPE2.0 block, played once).
//!
//! Demuxing runs everywhere. Decoding needs a VA-API GPU and is ignored by default:
//! `cargo test -p kestrel-video --profile fast -- --ignored --test-threads=1`
//! (`KESTREL_RENDER_NODE` picks another node than /dev/dri/renderD128).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use kestrel_video::{Codec, Demuxer, Options, Player, Status};

fn clip(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(name)
}

const CLIPS: [(&str, Codec); 6] = [
    ("h264.mp4", Codec::H264),
    ("h264.mkv", Codec::H264),
    ("hevc.mp4", Codec::Hevc),
    ("vp8.webm", Codec::Vp8),
    ("vp9.webm", Codec::Vp9),
    ("av1.mkv", Codec::Av1),
];

#[test]
fn demuxes_every_container() {
    for (name, codec) in CLIPS {
        let mut d = Demuxer::open(&clip(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(d.info().codec, codec, "{name}");
        assert_eq!(d.info().size, (256, 144), "{name}");
        let mut n = 0;
        let mut first_key = None;
        while let Some(p) = d.next_packet().unwrap_or_else(|e| panic!("{name}: {e}")) {
            first_key.get_or_insert(p.key);
            assert!(!p.data.is_empty(), "{name}");
            n += 1;
        }
        assert_eq!(n, 30, "{name}: pictures");
        assert_eq!(first_key, Some(true), "{name}: starts on a key picture");
        // Annex B for the NAL codecs, with the parameter sets in front.
        d.rewind().unwrap();
        let p = d.next_packet().unwrap().unwrap();
        if matches!(codec, Codec::H264 | Codec::Hevc) {
            assert_eq!(&p.data[..4], &[0, 0, 0, 1], "{name}: start code");
        }
    }
}

#[test]
fn rejects_what_is_not_a_clip() {
    let err = Demuxer::open(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"));
    assert!(err.is_err());
}

fn options(looped: bool) -> Options {
    let mut o = Options {
        looped,
        ..Options::default()
    };
    if let Some(n) = std::env::var_os("KESTREL_RENDER_NODE") {
        o.render_node = n.into();
    }
    o
}

/// A picture seen: (seq, pts, size, time in the clip).
type Seen = (u64, Duration, (u32, u32), Duration);

/// Plays `name` against a made-up clock (one picture's length per question) and returns the
/// pictures seen, in order.
fn play(name: &str, looped: bool, want: usize) -> Vec<Seen> {
    play_with(name, options(looped), want).0
}

/// `play` with these options, and the player after.
fn play_with(name: &str, options: Options, want: usize) -> (Vec<Seen>, Player) {
    let player = Player::open(&clip(name), options).unwrap();
    let start = Instant::now();
    let mut now = start;
    let mut seen: Vec<Seen> = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(20);
    while seen.len() < want {
        assert!(
            Instant::now() < deadline,
            "{name}: timed out at {} ({:?}, next due {:?})",
            seen.len(),
            player.status(),
            player.next_due()
        );
        if let Status::Failed(e) = player.status() {
            panic!("{name}: {e}");
        }
        match player.frame(now) {
            Some(f) if seen.last().is_none_or(|l| l.0 != f.seq()) => {
                if seen.is_empty() {
                    eprintln!("{name}: first picture {f:?}");
                }
                seen.push((f.seq(), f.pts(), f.size(), f.clip_time()));
            }
            // Nothing new: the clock moves to the next picture's time, as a renderer that
            // sleeps until `next_due` would.
            _ => match player.next_due() {
                Some(d) => now += d,
                None if player.status() == Status::Ended => break,
                None => std::thread::sleep(Duration::from_millis(1)),
            },
        }
    }
    (seen, player)
}

const SEEK_CLIPS: [&str; 3] = ["seek.mp4", "seek.webm", "seek-nocues.mkv"];

/// Each clip's picture times, in show order, read from its container.
fn shown_times(name: &str) -> Vec<Duration> {
    let mut d = Demuxer::open(&clip(name)).unwrap();
    let mut t = Vec::new();
    while let Some(p) = d.next_packet().unwrap() {
        t.push(p.pts);
    }
    t.sort();
    t
}

#[test]
fn seeks_to_the_key_picture_at_or_before() {
    for name in SEEK_CLIPS {
        let mut d = Demuxer::open(&clip(name)).unwrap();
        let keys: Vec<Duration> = std::iter::from_fn(|| d.next_packet().unwrap())
            .filter(|p| p.key)
            .map(|p| p.pts)
            .collect();
        assert_eq!(keys.len(), 6, "{name}: key pictures {keys:?}");
        for ms in [0, 10, 400, 1000, 1500, 1990, 5000] {
            let t = Duration::from_millis(ms);
            let k = d.seek(t).unwrap_or_else(|e| panic!("{name} {ms}: {e}"));
            let want = keys
                .iter()
                .copied()
                .filter(|k| *k <= t)
                .max()
                .unwrap_or(keys[0]);
            assert_eq!(k, want, "{name}: seek to {ms} ms");
            let p = d
                .next_packet()
                .unwrap()
                .unwrap_or_else(|| panic!("{name} {ms}: nothing after the seek to {k:?}"));
            assert!(p.key, "{name} {ms}: starts on a key picture");
            assert_eq!(p.pts, k, "{name} {ms}");
            // The parameter sets come with it (a decoder can start here).
            if name != "seek.webm" {
                assert_eq!(&p.data[..4], &[0, 0, 0, 1], "{name}: start code");
            }
            // The rest follows in decode order to the end.
            let rest = std::iter::from_fn(|| d.next_packet().unwrap()).count();
            let from = keys.iter().position(|x| *x == k).unwrap();
            assert_eq!(
                rest + 1,
                60 - from * 10,
                "{name} {ms}: pictures after the seek"
            );
        }
        d.rewind().unwrap();
        let p = d.next_packet().unwrap().unwrap();
        assert!(p.key && p.pts == keys[0], "{name}: rewound");
    }
}

#[test]
fn gifs_play_their_frames_at_their_delays_and_loops() {
    let info = kestrel_video::probe(&clip("anim.gif")).unwrap();
    assert_eq!((info.codec, info.size), (Codec::Gif, (64, 36)));
    // Forever: three times round, 50 ms apart throughout.
    let seen = play("anim.gif", true, 18);
    assert_eq!(seen.len(), 18);
    assert!(seen.iter().all(|s| s.2 == (64, 36)));
    for w in seen.windows(2) {
        assert_eq!(w[1].1 - w[0].1, Duration::from_millis(50), "{seen:?}");
    }
    assert_eq!(seen[6].3, Duration::ZERO, "the second loop starts again");
    // No loop block: once; 10 ms delays shown for 100 ms, as browsers do.
    let (seen, player) = play_with("once.gif", options(true), 50);
    assert_eq!(seen.len(), 5, "{seen:?}");
    for w in seen.windows(2) {
        assert_eq!(w[1].1 - w[0].1, Duration::from_millis(100));
    }
    assert_eq!(player.status(), Status::Ended);
    // A start part way: the frame showing then first.
    let o = Options {
        start: Duration::from_millis(120),
        ..options(true)
    };
    let (seen, _) = play_with("anim.gif", o, 3);
    assert_eq!(seen[0].3, Duration::from_millis(100), "{seen:?}");
}

#[test]
#[ignore = "needs a VA-API GPU"]
fn starts_at_the_picture_asked_for() {
    for name in SEEK_CLIPS {
        let times = shown_times(name);
        for ms in [0, 500, 1500, 1980] {
            let t = Duration::from_millis(ms);
            let o = Options {
                start: t,
                ..options(false)
            };
            let (seen, _) = play_with(name, o, 60);
            let want: Vec<Duration> = times.iter().copied().filter(|p| *p >= t).collect();
            let got: Vec<Duration> = seen.iter().map(|s| s.3).collect();
            assert_eq!(
                got, want,
                "{name} from {ms} ms: only the pictures from there"
            );
        }
    }
}

#[test]
#[ignore = "needs a VA-API GPU"]
fn a_clip_opened_again_goes_on_where_it_was() {
    for name in SEEK_CLIPS {
        // Played a while and a loop: 75 pictures of 60.
        let (seen, player) = play_with(name, options(true), 75);
        let at = player.position();
        assert_eq!(at, seen[74].3, "{name}: the picture on screen");
        drop(player);
        let o = Options {
            start: at,
            ..options(true)
        };
        let (again, _) = play_with(name, o, 3);
        assert_eq!(again[0].3, at, "{name}: the same picture first");
        assert!(again[1].3 > at, "{name}: then onward");
    }
}

#[test]
#[ignore = "needs a VA-API GPU"]
fn decodes_every_codec_on_the_gpu() {
    for (name, _) in CLIPS {
        let seen = play(name, false, 30);
        assert_eq!(seen.len(), 30, "{name}: pictures");
        assert!(seen.iter().all(|s| s.2 == (256, 144)), "{name}: size");
        assert!(
            seen.windows(2).all(|w| w[1].1 > w[0].1),
            "{name}: shown in time order: {:?}",
            seen.iter().map(|s| s.1).collect::<Vec<_>>()
        );
    }
}

#[test]
#[ignore = "needs a VA-API GPU"]
fn loops_with_rising_time() {
    for name in ["h264.mp4", "vp9.webm"] {
        let seen = play(name, true, 75);
        assert_eq!(seen.len(), 75, "{name}");
        assert!(seen.windows(2).all(|w| w[1].1 > w[0].1), "{name}");
        // Two and a half loops of one second.
        assert!(
            seen[74].1 >= Duration::from_millis(2400),
            "{name}: {:?}",
            seen[74].1
        );
    }
}

/// 10-bit clips, 10 pictures at 256x144: `hevc10-sdr.mp4` (testsrc2, HEVC Main10, BT.709). The
/// HDR ones are one made picture (written as raw 10-bit 4:2:0 with numpy for the test: a grey
/// ramp 0-1000 cd/m² across the top half, BT.709 colours at 50, 100, 200, 400 and 800 cd/m²
/// below it, a row of BT.2020-only colours at 100 cd/m² at the bottom; BT.2020 matrix, studio
/// range): `hevc10-pq.mp4` (HEVC Main10 HDR10, `colr` written with `-movflags +write_colr`, the
/// mastering display and light levels only in the SEI: x265's `master-display=…
/// L(10000000,50):max-cll=1000,400`), `vp9-pq.webm` (VP9 profile 2, PQ, in Matroska's Colour,
/// no light levels), `av1-hlg.mkv` (AV1 10-bit, the same picture HLG-encoded for 1000 cd/m²).
const TEN_BIT: [&str; 4] = [
    "hevc10-sdr.mp4",
    "hevc10-pq.mp4",
    "vp9-pq.webm",
    "av1-hlg.mkv",
];

#[test]
fn colour_comes_from_the_container_and_the_bitstream() {
    use kestrel_video::colour::{Matrix, Primaries, Transfer};
    let c = |name: &str| Demuxer::open(&clip(name)).unwrap().info().colour;
    let sdr = c("hevc10-sdr.mp4");
    assert_eq!(
        (sdr.primaries, sdr.transfer, sdr.matrix, sdr.hdr()),
        (Primaries::Bt709, Transfer::Sdr, Matrix::Bt709, false)
    );
    let pq = c("hevc10-pq.mp4");
    assert_eq!(
        (pq.primaries, pq.transfer, pq.matrix, pq.full_range),
        (Primaries::Bt2020, Transfer::Pq, Matrix::Bt2020, Some(false))
    );
    // From the SEI: the container has no mdcv/clli.
    let m = pq.mastering.expect("mastering display from the SEI");
    assert!((m.max_luma - 1000.0).abs() < 0.01 && (m.min_luma - 0.005).abs() < 1e-4);
    assert_eq!((pq.max_cll, pq.max_fall), (Some(1000), Some(400)));
    let vp9 = c("vp9-pq.webm");
    assert_eq!(
        (vp9.primaries, vp9.transfer),
        (Primaries::Bt2020, Transfer::Pq)
    );
    let hlg = c("av1-hlg.mkv");
    assert_eq!(
        (hlg.primaries, hlg.transfer, hlg.matrix),
        (Primaries::Bt2020, Transfer::Hlg, Matrix::Bt2020)
    );
}

/// 12-bit, 4:2:2 and 4:4:4 clips (10 pictures of testsrc2 at 256x144, BT.709, made with
/// `ffmpeg -c:v libx265 -pix_fmt … -profile:v main12|main422-10|main422-12|main444-8|
/// main444-10|main444-12` and `-c:v libvpx-vp9 -profile:v 1|2|3`), each with the layout VA-API
/// decodes it into on Intel (vendor/cros-codecs patches 50 and 51). The 8-bit 4:2:2 HEVC is
/// x265's main422-10 at 8 bits (VA-API has no 8-bit 4:2:2 profile).
const LAYOUTS: [(&str, &[u8; 4]); 10] = [
    ("hevc12-sdr.mp4", b"P012"),
    ("hevc422.mp4", b"YUYV"),
    ("hevc422-10.mp4", b"Y210"),
    ("hevc422-12.mp4", b"Y212"),
    ("hevc444.mp4", b"XYUV"),
    ("hevc444-10.mp4", b"Y410"),
    ("hevc444-12.mp4", b"Y412"),
    ("vp9-12.webm", b"P012"),
    ("vp9-444.webm", b"XYUV"),
    ("vp9-444-10.webm", b"Y410"),
];

#[test]
#[ignore = "needs a VA-API GPU"]
fn every_sampling_and_depth_decodes_into_its_layout() {
    for (name, fourcc) in LAYOUTS {
        let player = Player::open(&clip(name), options(false)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let f = loop {
            if let Some(f) = player.frame(Instant::now()) {
                break f;
            }
            if let Status::Failed(e) = player.status() {
                panic!("{name}: {e}");
            }
            assert!(Instant::now() < deadline, "{name}: no picture");
            std::thread::sleep(Duration::from_millis(1));
        };
        let kestrel_video::Picture::Dmabuf { planes, .. } = f.picture() else {
            panic!("{name}: a DMA-BUF");
        };
        assert_eq!(planes.fourcc.to_le_bytes(), *fourcc, "{name}");
        drop(f);
        assert_eq!(play(name, false, 10).len(), 10, "{name}: every picture");
    }
    // VP9 4:2:2 (`vp9-422.webm`, libvpx profile 1): refused in plain words.
    let node = std::env::var_os("KESTREL_RENDER_NODE")
        .map(PathBuf::from)
        .unwrap_or_else(kestrel_video::caps::default_node);
    let why = kestrel_video::playable(&clip("vp9-422.webm"), &node).unwrap_err();
    assert_eq!(
        why,
        "8-bit VP9 4:2:2 (Profile 1): GPUs do not decode VP9 4:2:2 through VA-API"
    );
}

#[test]
#[ignore = "needs a VA-API GPU"]
fn ten_bit_clips_decode_into_p010() {
    for name in TEN_BIT {
        let player = Player::open(&clip(name), options(false)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let f = loop {
            if let Some(f) = player.frame(Instant::now()) {
                break f;
            }
            if let Status::Failed(e) = player.status() {
                panic!("{name}: {e}");
            }
            assert!(Instant::now() < deadline, "{name}: no picture");
            std::thread::sleep(Duration::from_millis(1));
        };
        let kestrel_video::Picture::Dmabuf { planes, .. } = f.picture() else {
            panic!("{name}: a DMA-BUF");
        };
        assert_eq!(planes.fourcc, kestrel_video::P010, "{name}");
        drop(f);
        let seen = play(name, false, 10);
        assert_eq!(seen.len(), 10, "{name}: every picture");
    }
}

/// `h264-444.mp4`: 2 pictures of H.264 High 4:4:4 (64x36), which no VA-API driver decodes.
#[test]
fn a_clip_this_machine_cannot_play_is_refused_in_plain_words() {
    let node = std::env::var_os("KESTREL_RENDER_NODE")
        .map(PathBuf::from)
        .unwrap_or_else(kestrel_video::caps::default_node);
    let why = kestrel_video::playable(&clip("h264-444.mp4"), &node).unwrap_err();
    assert_eq!(
        why,
        "8-bit H.264 4:4:4 (High 4:4:4): no GPU decodes this through VA-API"
    );
    let why = Player::open(&clip("h264-444.mp4"), options(true))
        .err()
        .unwrap();
    assert!(why.contains("4:4:4"), "{why}");
    // Not a clip at all: said so, without the parser's words.
    let why = kestrel_video::playable(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"),
        &node,
    )
    .unwrap_err();
    assert_eq!(
        why,
        "it is not a video kestrel reads (MP4, MOV, MKV, WebM or GIF)"
    );
}

#[test]
#[ignore = "needs a VA-API GPU"]
fn every_test_clip_is_playable_here() {
    let node = std::env::var_os("KESTREL_RENDER_NODE")
        .map(PathBuf::from)
        .unwrap_or_else(kestrel_video::caps::default_node);
    for name in CLIPS
        .iter()
        .map(|c| c.0)
        .chain(TEN_BIT)
        .chain(LAYOUTS.iter().map(|l| l.0))
        .chain(SEEK_CLIPS)
    {
        let info =
            kestrel_video::playable(&clip(name), &node).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(info.stream.is_some(), "{name}: its stream read");
    }
}

/// `wide-5120.mp4`: 2 grey pictures of H.264 at 5120 x 1440, wider than Intel's decoders take
/// (4096): refused in plain words, with the driver's own limit.
#[test]
#[ignore = "needs a VA-API GPU (an Intel one: its H.264 limit is 4096)"]
fn a_clip_wider_than_the_gpu_decodes_is_refused_in_plain_words() {
    let node = std::env::var_os("KESTREL_RENDER_NODE")
        .map(PathBuf::from)
        .unwrap_or_else(kestrel_video::caps::default_node);
    let why = kestrel_video::playable(&clip("wide-5120.mp4"), &node).unwrap_err();
    assert_eq!(
        why,
        "5120 × 1440 is wider than this GPU decodes H.264 (4096)"
    );
}
