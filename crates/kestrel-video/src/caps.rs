//! Whether this machine plays a clip, decided before anything is decoded: the stream's codec,
//! profile, bit depth and chroma format read from its first key picture (the H.264/HEVC SPS,
//! the VP9 frame header, the AV1 sequence header) checked against what kestrel draws (8- and
//! 10-bit 4:2:0) and against the profiles this GPU's VA-API driver decodes
//! (`vaQueryConfigProfiles`, `vaQueryConfigEntrypoints` with `VAEntrypointVLD`). The reasons
//! are plain words ("10-bit H.264 (High 10): this GPU does not decode it"), for the picker and
//! the notification; the technical detail goes to the journal.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use cros_codecs::libva::{Display, VAConfigAttrib, VAConfigAttribType, VAEntrypoint, VAProfile};

use crate::demux::Codec;

/// What a stream is, as far as playing it goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stream {
    pub codec: Codec,
    /// The VA-API profile that decodes it (`VAProfile::Type`); none: no VA-API profile exists.
    pub va_profile: Option<i32>,
    /// Its profile's name, for people ("Main 10").
    pub profile: &'static str,
    pub bits: u8,
    /// Chroma subsampling: 420, 422, 444, or 400 (monochrome).
    pub chroma: u16,
}

impl Stream {
    /// The codec's name for people ("H.264").
    pub fn codec_name(&self) -> &'static str {
        match self.codec {
            Codec::H264 => "H.264",
            Codec::Hevc => "HEVC",
            Codec::Vp8 => "VP8",
            Codec::Vp9 => "VP9",
            Codec::Av1 => "AV1",
            Codec::Gif => "GIF",
        }
    }

    /// "10-bit HEVC (Main 10)", "8-bit H.264 4:4:4 (High 4:4:4)".
    pub fn describe(&self) -> String {
        let codec = self.codec_name();
        let chroma = match self.chroma {
            420 => String::new(),
            400 => " monochrome".into(),
            c => format!(" 4:{}:{}", c / 10 % 10, c % 10),
        };
        format!("{}-bit {codec}{chroma} ({})", self.bits, self.profile)
    }

    /// Whether kestrel draws it: 4:2:0, 4:2:2 or 4:4:4 of 8, 10 or 12 bits (the decode
    /// buffers `buffers::Format` has a layout for).
    pub fn drawable(&self) -> bool {
        matches!(self.chroma, 420 | 422 | 444) && matches!(self.bits, 8 | 10 | 12)
    }

    /// VA-API's render target format for it (its sampling and depth).
    fn rt_format(&self) -> u32 {
        use cros_codecs::libva as va;
        match (self.chroma, self.bits) {
            (422, 8) => va::VA_RT_FORMAT_YUV422,
            (422, 10) => va::VA_RT_FORMAT_YUV422_10,
            (422, _) => va::VA_RT_FORMAT_YUV422_12,
            (444, 8) => va::VA_RT_FORMAT_YUV444,
            (444, 10) => va::VA_RT_FORMAT_YUV444_10,
            (444, _) => va::VA_RT_FORMAT_YUV444_12,
            (_, 8) => va::VA_RT_FORMAT_YUV420,
            (_, 10) => va::VA_RT_FORMAT_YUV420_10,
            _ => va::VA_RT_FORMAT_YUV420_12,
        }
    }
}

/// What the first key picture (as the demuxer hands it: Annex B with its parameter sets, a VP9
/// frame, AV1 OBUs with the sequence header) says the stream is.
pub fn stream_of(codec: Codec, first: &[u8]) -> Result<Stream, String> {
    match codec {
        Codec::H264 => h264(first),
        Codec::Hevc => hevc(first),
        Codec::Vp9 => vp9(first),
        Codec::Av1 => av1(first),
        Codec::Vp8 => Ok(Stream {
            codec,
            va_profile: Some(VAProfile::VAProfileVP8Version0_3),
            profile: "VP8",
            bits: 8,
            chroma: 420,
        }),
        Codec::Gif => Err("a GIF is not a video stream".into()),
    }
}

fn chroma_of(idc: u8) -> u16 {
    match idc {
        0 => 400,
        2 => 422,
        3 => 444,
        _ => 420,
    }
}

fn h264(data: &[u8]) -> Result<Stream, String> {
    use cros_codecs::codec::h264::parser::{Nalu, NaluType, Parser};
    let mut parser = Parser::default();
    let mut cursor = std::io::Cursor::new(data);
    while let Ok(nalu) = Nalu::next(&mut cursor) {
        if nalu.header.type_ != NaluType::Sps {
            continue;
        }
        let sps = parser.parse_sps(&nalu)?;
        let bits = sps.bit_depth_luma_minus8.max(sps.bit_depth_chroma_minus8) + 8;
        let chroma = chroma_of(sps.chroma_format_idc);
        let (profile, va) = match sps.profile_idc {
            66 => (
                "Baseline",
                Some(VAProfile::VAProfileH264ConstrainedBaseline),
            ),
            77 | 88 => ("Main", Some(VAProfile::VAProfileH264Main)),
            100 => ("High", Some(VAProfile::VAProfileH264High)),
            // VA-API has no profile for these (iHD and Mesa decode none of them).
            110 => ("High 10", None),
            122 => ("High 4:2:2", None),
            244 => ("High 4:4:4", None),
            _ => ("an unknown profile", None),
        };
        return Ok(Stream {
            codec: Codec::H264,
            va_profile: va,
            profile,
            bits,
            chroma,
        });
    }
    Err("H.264: no sequence parameter set".into())
}

fn hevc(data: &[u8]) -> Result<Stream, String> {
    use cros_codecs::codec::h265::parser::{Nalu, NaluType, Parser};
    let mut parser = Parser::default();
    let mut cursor = std::io::Cursor::new(data);
    while let Ok(nalu) = Nalu::next(&mut cursor) {
        if nalu.header.type_ != NaluType::SpsNut {
            continue;
        }
        let sps = parser.parse_sps(&nalu)?;
        let bits = sps.bit_depth_luma_minus8.max(sps.bit_depth_chroma_minus8) + 8;
        let chroma = chroma_of(sps.chroma_format_idc);
        // Table A.2's profiles by the bit depth and chroma format they allow.
        let (profile, va) = match (sps.profile_tier_level.general_profile_idc, bits, chroma) {
            (1..=3, 8, 420 | 400) => ("Main", Some(VAProfile::VAProfileHEVCMain)),
            (1 | 2, 10, 420 | 400) => ("Main 10", Some(VAProfile::VAProfileHEVCMain10)),
            // The range extensions by the smallest VA-API profile that holds them (as
            // vendor/cros-codecs decodes them, patch 50, and ffmpeg's VA-API decoder).
            (4, 8..=12, 420) => ("Main 12", Some(VAProfile::VAProfileHEVCMain12)),
            (4, 8..=10, 422) => ("Main 4:2:2 10", Some(VAProfile::VAProfileHEVCMain422_10)),
            (4, 12, 422) => ("Main 4:2:2 12", Some(VAProfile::VAProfileHEVCMain422_12)),
            (4, 8, 444) => ("Main 4:4:4", Some(VAProfile::VAProfileHEVCMain444)),
            (4, 10, 444) => ("Main 4:4:4 10", Some(VAProfile::VAProfileHEVCMain444_10)),
            (4, 12, 444) => ("Main 4:4:4 12", Some(VAProfile::VAProfileHEVCMain444_12)),
            (4, _, _) => ("a range extensions profile", None),
            _ => ("an unknown profile", None),
        };
        return Ok(Stream {
            codec: Codec::Hevc,
            va_profile: va,
            profile,
            bits,
            chroma,
        });
    }
    Err("HEVC: no sequence parameter set".into())
}

/// VP9's uncompressed header (VP9 bitstream spec §6.2): the profile, and for a key frame of
/// profile 2 or 3 the bit depth; profiles 1 and 3 carry 4:2:2/4:4:4/4:4:0.
fn vp9(data: &[u8]) -> Result<Stream, String> {
    let mut bit = 0usize;
    let mut read = |n: usize| -> Option<u32> {
        let mut v = 0u32;
        for _ in 0..n {
            let byte = *data.get(bit / 8)?;
            v = v << 1 | u32::from(byte >> (7 - bit % 8) & 1);
            bit += 1;
        }
        Some(v)
    };
    let short = || "VP9: the first frame is cut short".to_string();
    if read(2).ok_or_else(short)? != 2 {
        return Err("VP9: not a frame".into());
    }
    let low = read(1).ok_or_else(short)?;
    let high = read(1).ok_or_else(short)?;
    let profile = high << 1 | low;
    if profile == 3 {
        read(1).ok_or_else(short)?;
    }
    let mut bits = 8;
    let mut chroma = if profile == 1 || profile == 3 {
        444
    } else {
        420
    };
    // show_existing_frame, frame_type (0: key), show_frame, error_resilient_mode, sync code.
    if read(1).ok_or_else(short)? == 0 && read(1).ok_or_else(short)? == 0 {
        read(2).ok_or_else(short)?;
        if read(24).ok_or_else(short)? != 0x49_83_42 {
            return Err("VP9: no sync code".into());
        }
        if profile >= 2 {
            bits = if read(1).ok_or_else(short)? == 1 {
                12
            } else {
                10
            };
        }
        let colour_space = read(3).ok_or_else(short)?;
        // Not sRGB: range, then (profiles 1 and 3) the subsampling.
        if colour_space != 7 && (profile == 1 || profile == 3) {
            read(1).ok_or_else(short)?;
            let x = read(1).ok_or_else(short)?;
            let y = read(1).ok_or_else(short)?;
            chroma = match (x, y) {
                (1, 1) => 420,
                (1, 0) => 422,
                _ => 444,
            };
        }
    }
    let (name, va) = match profile {
        0 => ("Profile 0", VAProfile::VAProfileVP9Profile0),
        1 => ("Profile 1", VAProfile::VAProfileVP9Profile1),
        2 => ("Profile 2", VAProfile::VAProfileVP9Profile2),
        _ => ("Profile 3", VAProfile::VAProfileVP9Profile3),
    };
    Ok(Stream {
        codec: Codec::Vp9,
        va_profile: Some(va),
        profile: name,
        bits,
        chroma,
    })
}

fn av1(data: &[u8]) -> Result<Stream, String> {
    use cros_codecs::codec::av1::parser::{BitDepth, ObuAction, ParsedObu, Parser, Profile};
    let mut parser = Parser::default();
    let mut rest = data;
    while !rest.is_empty() {
        match parser.read_obu(rest)? {
            ObuAction::Process(obu) => {
                let used = obu.bytes_used;
                if let ParsedObu::SequenceHeader(seq) = parser.parse_obu(obu)? {
                    let cc = &seq.color_config;
                    let bits = match seq.bit_depth {
                        BitDepth::Depth8 => 8,
                        BitDepth::Depth10 => 10,
                        BitDepth::Depth12 => 12,
                    };
                    let chroma = if cc.mono_chrome {
                        400
                    } else {
                        match (cc.subsampling_x, cc.subsampling_y) {
                            (true, true) => 420,
                            (true, false) => 422,
                            _ => 444,
                        }
                    };
                    let (name, va) = match seq.seq_profile {
                        Profile::Profile0 => ("Main", Some(VAProfile::VAProfileAV1Profile0)),
                        Profile::Profile1 => ("High", Some(VAProfile::VAProfileAV1Profile1)),
                        Profile::Profile2 => ("Professional", None),
                    };
                    return Ok(Stream {
                        codec: Codec::Av1,
                        va_profile: va,
                        profile: name,
                        bits,
                        chroma,
                    });
                }
                rest = rest.get(used..).unwrap_or_default();
            }
            ObuAction::Drop(n) => rest = rest.get(n as usize..).unwrap_or_default(),
        }
    }
    Err("AV1: no sequence header".into())
}

/// A profile the driver decodes, and the largest picture it decodes in it (`None`: not said).
#[derive(Debug, Clone, Copy)]
struct Decodes {
    profile: i32,
    max: Option<(u32, u32)>,
}

/// `VA_ATTRIB_NOT_SUPPORTED`: the driver does not say.
const NOT_SAID: u32 = 0x8000_0000;

/// The VA-API profiles the driver on `node` decodes (`VAEntrypointVLD`) with their largest
/// picture (`VAConfigAttribMaxPictureWidth`/`Height`), asked once per node. Err: VA-API is not
/// there (no driver, no render node), in plain words.
fn decodable(node: &Path) -> Result<Vec<Decodes>, String> {
    type Asked = HashMap<PathBuf, Result<Vec<Decodes>, String>>;
    static ASKED: OnceLock<Mutex<Asked>> = OnceLock::new();
    let asked = ASKED.get_or_init(Default::default);
    if let Some(r) = asked.lock().unwrap_or_else(|e| e.into_inner()).get(node) {
        return r.clone();
    }
    let r = (|| {
        let display = Display::open_drm_display(node).map_err(|e| {
            log::warn!("video: VA-API on {}: {e:?}", node.display());
            "this computer's GPU video decoder (VA-API) is not available".to_string()
        })?;
        let profiles = display.query_config_profiles().map_err(|e| {
            log::warn!("video: vaQueryConfigProfiles: {e:?}");
            "the GPU video decoder did not say what it decodes".to_string()
        })?;
        let vld = VAEntrypoint::VAEntrypointVLD;
        Ok(profiles
            .into_iter()
            .filter(|&p| {
                display
                    .query_config_entrypoints(p)
                    .is_ok_and(|e| e.contains(&vld))
            })
            .map(|profile| {
                let mut attrs = [
                    VAConfigAttribType::VAConfigAttribMaxPictureWidth,
                    VAConfigAttribType::VAConfigAttribMaxPictureHeight,
                ]
                .map(|type_| VAConfigAttrib { type_, value: 0 });
                let max = display
                    .get_config_attributes(profile, vld, &mut attrs)
                    .ok()
                    .map(|()| (attrs[0].value, attrs[1].value))
                    .filter(|&(w, h)| w != NOT_SAID && h != NOT_SAID && w > 0 && h > 0);
                Decodes { profile, max }
            })
            .collect::<Vec<Decodes>>())
    })();
    if let Ok(p) = &r {
        log::info!(
            "video: {} decodes (VA-API profile, largest picture) {p:?}",
            node.display()
        );
    }
    asked
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(node.to_path_buf(), r.clone());
    r
}

/// Whether `stream`, `size` pictures (the container's), plays here (decoded by the GPU on
/// `node`, drawn by kestrel); Err: why not, in plain words.
pub fn check(stream: &Stream, size: (u32, u32), node: &Path) -> Result<(), String> {
    let what = stream.describe();
    let Some(profile) = stream.va_profile else {
        return Err(format!("{what}: no GPU decodes this through VA-API"));
    };
    if !stream.drawable() {
        return Err(format!(
            "{what}: kestrel plays 4:2:0, 4:2:2 and 4:4:4 video of 8 to 12 bits"
        ));
    }
    // VA-API's VP9 decoding is 4:2:0 and 4:4:4 (iHD lists profile 1's 4:2:2 and fails its
    // first picture with an invalid parameter; ffmpeg offers no VA-API decoding of it).
    if stream.codec == Codec::Vp9 && stream.chroma == 422 {
        return Err(format!(
            "{what}: GPUs do not decode VP9 4:2:2 through VA-API"
        ));
    }
    let decodes = decodable(node)?;
    let Some(d) = decodes.iter().find(|d| d.profile == profile) else {
        return Err(format!("{what}: this GPU does not decode it"));
    };
    if let Some(why) = too_large(stream, size, d.max) {
        return Err(why);
    }
    // The attribute is not always the limit (iHD says 8192 for H.264 and refuses a 5120-wide
    // context): a decoding context is made at the clip's size, as the decoder will make it.
    if let Some(why) = context_refused(stream, size, profile, node) {
        return Err(why);
    }
    Ok(())
}

/// Why the driver makes no decoding context for `stream` at `size`, if it makes none: the
/// largest width (or height) it does take found by halving, said as `too_large` says it.
/// Remembered per node, profile, depth and size.
fn context_refused(stream: &Stream, size: (u32, u32), profile: i32, node: &Path) -> Option<String> {
    type Seen = HashMap<(PathBuf, i32, u8, u16, (u32, u32)), Option<String>>;
    static SEEN: OnceLock<Mutex<Seen>> = OnceLock::new();
    let key = (
        node.to_path_buf(),
        profile,
        stream.bits,
        stream.chroma,
        size,
    );
    let seen = SEEN.get_or_init(Default::default);
    if let Some(r) = seen.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return r.clone();
    }
    // A GPU that could not be asked is a refusal saying so, not a pass (read as "fits", a clip
    // it cannot decode went through: QA 2026-12-05); not remembered, as it may pass next time.
    let display = match Display::open_drm_display(node) {
        Ok(d) => d,
        Err(e) => {
            return Some(format!(
                "kestrel could not ask the GPU whether it decodes this clip (VA-API on {}: \
                 {e:?})",
                node.display()
            ));
        }
    };
    let r = (|| {
        let rt = stream.rt_format();
        let fits = |w: u32, h: u32| {
            let attrs = vec![VAConfigAttrib {
                type_: VAConfigAttribType::VAConfigAttribRTFormat,
                value: rt,
            }];
            display
                .create_config(attrs, profile, VAEntrypoint::VAEntrypointVLD)
                .and_then(|c| display.create_context::<()>(&c, w, h, None, true))
                .is_ok()
        };
        // In whole macroblocks, as the decoder makes it.
        let (w, h) = (size.0.next_multiple_of(16), size.1.next_multiple_of(16));
        if fits(w, h) {
            return None;
        }
        // The largest that fits at the other side's size, in 16-pixel steps.
        let largest = |of: u32, fit: &dyn Fn(u32) -> bool| {
            let (mut lo, mut hi) = (0u32, of / 16);
            while lo < hi {
                let mid = (lo + hi).div_ceil(2);
                if fit(mid * 16) {
                    lo = mid
                } else {
                    hi = mid - 1
                }
            }
            lo * 16
        };
        let codec = stream.codec_name();
        let (sw, sh) = size;
        let mw = largest(w, &|x| fits(x, h));
        if mw > 0 && mw < sw {
            return Some(format!(
                "{sw} × {sh} is wider than this GPU decodes {codec} ({mw})"
            ));
        }
        let mh = largest(h, &|y| fits(w.min(mw.max(16)), y));
        if mh > 0 && mh < sh {
            return Some(format!(
                "{sw} × {sh} is taller than this GPU decodes {codec} ({mh})"
            ));
        }
        Some(format!(
            "this GPU cannot decode {} at {sw} × {sh}",
            stream.describe()
        ))
    })();
    if let Some(why) = &r {
        log::info!("video: {why}");
    }
    seen.lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key, r.clone());
    r
}

/// Why a `size` picture is larger than the driver decodes in this profile (`max`), if it is:
/// "5120 × 1440 is wider than this GPU decodes H.264 (4096)".
fn too_large(stream: &Stream, size: (u32, u32), max: Option<(u32, u32)>) -> Option<String> {
    let (mw, mh) = max?;
    let (w, h) = size;
    let codec = stream.codec_name();
    if w > mw {
        Some(format!(
            "{w} × {h} is wider than this GPU decodes {codec} ({mw})"
        ))
    } else if h > mh {
        Some(format!(
            "{w} × {h} is taller than this GPU decodes {codec} ({mh})"
        ))
    } else {
        None
    }
}

/// The DRM render node the shell decodes on, when it is not told one: the first there is.
pub fn default_node() -> PathBuf {
    let mut nodes: Vec<PathBuf> = std::fs::read_dir("/dev/dri")
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .is_some_and(|n| n.to_string_lossy().starts_with("renderD"))
                })
                .collect()
        })
        .unwrap_or_default();
    nodes.sort();
    nodes
        .into_iter()
        .next()
        .unwrap_or_else(|| PathBuf::from("/dev/dri/renderD128"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vp9_profile_and_bit_depth_from_the_key_frame() {
        // frame_marker 2, profile 2 (low 0, high 1), show_existing 0, key 0, show 1,
        // error_resilient 0, sync code, ten_or_twelve 0 (10-bit), colour space 2.
        let mut bits: Vec<u8> = vec![1, 0, 0, 1, 0, 0, 1, 0];
        for i in (0..24).rev() {
            bits.push(((0x49_83_42u32 >> i) & 1) as u8);
        }
        bits.extend_from_slice(&[0, 0, 1, 0, 0, 0, 0, 0]);
        let bytes: Vec<u8> = bits
            .chunks(8)
            .map(|c| c.iter().fold(0u8, |a, b| a << 1 | b))
            .collect();
        let s = vp9(&bytes).unwrap();
        assert_eq!((s.bits, s.chroma, s.profile), (10, 420, "Profile 2"));
        assert_eq!(s.describe(), "10-bit VP9 (Profile 2)");
        assert!(s.drawable());
    }

    #[test]
    fn a_picture_larger_than_the_gpu_decodes_is_said_plainly() {
        let s = Stream {
            codec: Codec::H264,
            va_profile: Some(VAProfile::VAProfileH264High),
            profile: "High",
            bits: 8,
            chroma: 420,
        };
        // Intel's H.264 limit (iHD reports 4096 x 4096).
        let max = Some((4096, 4096));
        assert_eq!(
            too_large(&s, (5120, 1440), max).as_deref(),
            Some("5120 × 1440 is wider than this GPU decodes H.264 (4096)")
        );
        assert_eq!(
            too_large(&s, (1080, 5000), max).as_deref(),
            Some("1080 × 5000 is taller than this GPU decodes H.264 (4096)")
        );
        assert_eq!(too_large(&s, (3840, 2160), max), None);
        assert_eq!(
            too_large(&s, (9000, 9000), None),
            None,
            "the driver did not say"
        );
    }

    #[test]
    fn what_kestrel_does_not_draw_is_said_plainly() {
        let s = Stream {
            codec: Codec::H264,
            va_profile: None,
            profile: "High 4:4:4",
            bits: 8,
            chroma: 444,
        };
        let why = check(&s, (64, 36), Path::new("/nonexistent")).unwrap_err();
        assert_eq!(
            why,
            "8-bit H.264 4:4:4 (High 4:4:4): no GPU decodes this through VA-API"
        );
        // A sampling kestrel has no buffer for (VP9's 4:4:0).
        let s = Stream {
            codec: Codec::Vp9,
            va_profile: Some(VAProfile::VAProfileVP9Profile1),
            profile: "Profile 1",
            bits: 8,
            chroma: 440,
        };
        let why = check(&s, (64, 36), Path::new("/nonexistent")).unwrap_err();
        assert_eq!(
            why,
            "8-bit VP9 4:4:0 (Profile 1): kestrel plays 4:2:0, 4:2:2 and 4:4:4 video of 8 to 12 bits"
        );
    }
}
