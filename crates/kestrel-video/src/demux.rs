//! Reading a clip's compressed pictures out of its container, in pure Rust: MP4/MOV through
//! re_mp4 (rerun's, maintained, the WebCodecs-shaped fork of the `mp4` crate) and Matroska/WebM
//! through matroska-demuxer. Only the first video track is read; audio is ignored (a wallpaper
//! is silent).
//!
//! The pictures are handed to the decoder in the form cros-codecs parses: H.264 and HEVC as
//! Annex B (start codes, the parameter sets in front of every key picture, as a broadcast
//! stream carries them, so a loop or a seek can start at any key picture), VP8/VP9 frames as
//! they are, AV1 as OBUs with the sequence header from `av1C` in front of the first.

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::time::Duration;

/// The codecs the VA-API decoders of cros-codecs handle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    H264,
    Hevc,
    Vp8,
    Vp9,
    Av1,
    /// An animated GIF (decoded on the CPU: `gif`), not a container's codec.
    Gif,
}

/// One compressed picture, in decode order.
#[derive(Debug)]
pub struct Packet {
    pub data: Vec<u8>,
    /// When it is shown, from the clip's start.
    pub pts: Duration,
    pub key: bool,
}

/// What the container says about the clip.
#[derive(Debug, Clone)]
pub struct Info {
    pub codec: Codec,
    /// The picture's size as the container states it (the decoder's is the truth).
    pub size: (u32, u32),
    /// The clip's length, when the container knows it.
    pub duration: Option<Duration>,
    /// Pictures per second, when the container knows it (from sample durations or the track's
    /// default duration).
    pub fps: Option<f64>,
    /// What its numbers mean as colour (container first, then bitstream: `colour`).
    pub colour: crate::colour::Colour,
    /// Its codec's profile, bit depth and chroma format (`caps`), when the first key picture
    /// said.
    pub stream: Option<crate::caps::Stream>,
}

/// The parameter sets and NAL length size of an `avcC` or `hvcC` record.
#[derive(Debug, Clone, Default)]
struct Nal {
    length_size: usize,
    /// The parameter sets as Annex B (start code before each).
    sets: Vec<u8>,
}

const START: [u8; 4] = [0, 0, 0, 1];

/// `avcC` (ISO/IEC 14496-15 §5.3.3.1): version, profile, compatibility, level,
/// lengthSizeMinusOne, then the SPS and PPS lists.
fn parse_avcc(b: &[u8]) -> Option<Nal> {
    if b.first() != Some(&1) || b.len() < 7 {
        return None;
    }
    let length_size = (b[4] & 3) as usize + 1;
    let mut sets = Vec::new();
    let mut i = 5;
    for mask in [0x1f_u8, 0xff] {
        let count = (*b.get(i)? & mask) as usize;
        i += 1;
        for _ in 0..count {
            let n = u16::from_be_bytes([*b.get(i)?, *b.get(i + 1)?]) as usize;
            sets.extend_from_slice(&START);
            sets.extend_from_slice(b.get(i + 2..i + 2 + n)?);
            i += 2 + n;
        }
    }
    Some(Nal { length_size, sets })
}

/// `hvcC` (ISO/IEC 14496-15 §8.3.3.1): 22 bytes of profile and format, lengthSizeMinusOne in
/// the low bits of byte 21, then arrays of VPS/SPS/PPS/SEI.
fn parse_hvcc(b: &[u8]) -> Option<Nal> {
    if b.first() != Some(&1) || b.len() < 23 {
        return None;
    }
    let length_size = (b[21] & 3) as usize + 1;
    let mut sets = Vec::new();
    let arrays = b[22] as usize;
    let mut i = 23;
    for _ in 0..arrays {
        let count = u16::from_be_bytes([*b.get(i + 1)?, *b.get(i + 2)?]) as usize;
        i += 3;
        for _ in 0..count {
            let n = u16::from_be_bytes([*b.get(i)?, *b.get(i + 1)?]) as usize;
            sets.extend_from_slice(&START);
            sets.extend_from_slice(b.get(i + 2..i + 2 + n)?);
            i += 2 + n;
        }
    }
    Some(Nal { length_size, sets })
}

/// `av1C` (AV1-ISOBMFF §2.3): four bytes of profile and format, then the config OBUs (the
/// sequence header).
fn parse_av1c(b: &[u8]) -> Vec<u8> {
    b.get(4..).map(<[u8]>::to_vec).unwrap_or_default()
}

/// What turns a container sample into the decoder's input.
#[derive(Debug, Clone)]
enum Shape {
    /// Length-prefixed NAL units to Annex B, the parameter sets before key pictures.
    Nal(Nal),
    /// AV1: `head` (the sequence header) before the first picture after a (re)start.
    Obu { head: Vec<u8> },
    /// As stored (VP8, VP9).
    Plain,
}

impl Shape {
    fn from_config(codec: Codec, config: Option<&[u8]>) -> Result<Shape, String> {
        let config = config.unwrap_or_default();
        Ok(match codec {
            Codec::H264 => Shape::Nal(parse_avcc(config).ok_or("H.264: no usable avcC")?),
            Codec::Hevc => Shape::Nal(parse_hvcc(config).ok_or("HEVC: no usable hvcC")?),
            Codec::Av1 => Shape::Obu {
                head: parse_av1c(config),
            },
            Codec::Vp8 | Codec::Vp9 => Shape::Plain,
            Codec::Gif => return Err("a GIF is not in a container".into()),
        })
    }

    /// `sample` as the decoder takes it; `first`: the first picture since the (re)start.
    fn convert(&self, sample: &[u8], key: bool, first: bool) -> Result<Vec<u8>, String> {
        match self {
            Shape::Plain => Ok(sample.to_vec()),
            Shape::Obu { head } => {
                let mut out = Vec::with_capacity(head.len() + sample.len());
                if first {
                    out.extend_from_slice(head);
                }
                out.extend_from_slice(sample);
                Ok(out)
            }
            Shape::Nal(nal) => {
                let mut out = Vec::with_capacity(nal.sets.len() + sample.len() + 16);
                if key || first {
                    out.extend_from_slice(&nal.sets);
                }
                let mut i = 0;
                while i < sample.len() {
                    let len = sample
                        .get(i..i + nal.length_size)
                        .ok_or("NAL length cut short")?
                        .iter()
                        .fold(0usize, |a, &b| a << 8 | b as usize);
                    i += nal.length_size;
                    let unit = sample.get(i..i + len).ok_or("NAL unit cut short")?;
                    out.extend_from_slice(&START);
                    out.extend_from_slice(unit);
                    i += len;
                }
                Ok(out)
            }
        }
    }
}

/// A clip's container, read one picture at a time (only the sample table is kept in memory;
/// each picture is read from the file when it is needed).
pub struct Demuxer {
    kind: Kind,
    shape: Shape,
    info: Info,
    /// No picture read since the start or the last rewind or seek.
    first: bool,
    /// After a seek: pictures before the first key one are passed over (a decoder must start
    /// on a key picture).
    want_key: bool,
}

enum Kind {
    Mp4 {
        file: BufReader<File>,
        samples: Vec<re_mp4::Sample>,
        next: usize,
    },
    Mkv {
        /// The file as opened, read again from its start by a rewind (the same open file: a
        /// clip deleted or renamed while it plays still loops).
        origin: File,
        file: Box<matroska_demuxer::MatroskaFile<BufReader<File>>>,
        track: u64,
        /// Nanoseconds per container tick.
        scale: u64,
        frame: matroska_demuxer::Frame,
    },
}

/// Whether a file starting with `head` (its first 12 bytes or more) is a container kestrel
/// reads: Matroska/WebM or MP4/MOV (what `Demuxer::open` takes), by content, not by name.
pub fn is_video(head: &[u8]) -> bool {
    (head.len() >= 4 && head[..4] == [0x1a, 0x45, 0xdf, 0xa3])
        || (head.len() >= 8 && &head[4..8] == b"ftyp")
}

impl Demuxer {
    /// Opens `path`, by what its first bytes say it is (not its name).
    pub fn open(path: &Path) -> Result<Demuxer, String> {
        let mut file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut magic = [0u8; 12];
        let n = file.read(&mut magic).map_err(|e| e.to_string())?;
        file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
        let mut d = if n >= 4 && magic[..4] == [0x1a, 0x45, 0xdf, 0xa3] {
            Self::open_mkv(file)?
        } else if n >= 8 && &magic[4..8] == b"ftyp" {
            Self::open_mp4(file)?
        } else {
            return Err("not an MP4, MOV, MKV or WebM file".into());
        };
        // What the container did not say about colour, from the first picture's bitstream
        // (its parameter sets and SEI, or the AV1 sequence header and metadata OBUs). A stream
        // whose header can't be read is not opened: read as unknown, it went to the decoder
        // unchecked (`caps::check`), the clip that most needed checking (QA 2026-12-05).
        let p = d
            .next_packet()?
            .ok_or_else(|| "the clip has no pictures".to_string())?;
        use crate::colour::{from_av1, from_h264, from_hevc};
        let stream = match d.info.codec {
            Codec::H264 => from_h264(&p.data),
            Codec::Hevc => from_hevc(&p.data),
            Codec::Av1 => from_av1(&p.data),
            _ => Default::default(),
        };
        d.info.colour = d.info.colour.or(stream);
        d.info.stream = Some(
            crate::caps::stream_of(d.info.codec, &p.data)
                .map_err(|e| format!("its stream's header can't be read: {e}"))?,
        );
        d.rewind()?;
        Ok(d)
    }

    fn open_mp4(file: File) -> Result<Demuxer, String> {
        let len = file.metadata().map_err(|e| e.to_string())?.len();
        let mut file = BufReader::new(file);
        let colour = crate::colour::from_mp4(&mut file);
        file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
        let mp4 = re_mp4::Mp4::read(&mut file, len).map_err(|e| format!("mp4: {e}"))?;
        let track = mp4
            .tracks()
            .values()
            .find(|t| t.kind == Some(re_mp4::TrackKind::Video))
            .ok_or("mp4: no video track")?;
        use re_mp4::StsdBoxContent as S;
        // The picture's own size is the sample entry's (the track header's is where it is
        // presented, scaled: 3639.25 wide for a 3640-wide picture).
        let (codec, w, h) = match &track.trak(&mp4).mdia.minf.stbl.stsd.contents {
            S::Avc1(b) => (Codec::H264, b.width, b.height),
            S::Hev1(b) | S::Hvc1(b) => (Codec::Hevc, b.width, b.height),
            S::Vp08(b) => (Codec::Vp8, b.width, b.height),
            S::Vp09(b) => (Codec::Vp9, b.width, b.height),
            S::Av01(b) => (Codec::Av1, b.width, b.height),
            other => return Err(format!("mp4: unsupported codec {other:?}")),
        };
        let config = track.raw_codec_config(&mp4);
        let shape = Shape::from_config(codec, config.as_deref())?;
        let timescale = track.timescale.max(1);
        let duration = Duration::from_secs_f64(track.duration as f64 / timescale as f64);
        let fps = (!track.samples.is_empty() && track.duration > 0)
            .then(|| track.samples.len() as f64 / duration.as_secs_f64());
        let mut samples = track.samples.clone();
        // Decode order: the order the samples are stored (decode timestamps rise).
        samples.sort_by_key(|s| s.decode_timestamp);
        Ok(Demuxer {
            info: Info {
                codec,
                size: (u32::from(w), u32::from(h)),
                duration: (track.duration > 0).then_some(duration),
                fps,
                colour,
                stream: None,
            },
            kind: Kind::Mp4 {
                file,
                samples,
                next: 0,
            },
            shape,
            first: true,
            want_key: false,
        })
    }

    /// Matroska read from the start of `origin` (a new reader on the same open file).
    fn read_mkv(origin: &File) -> Result<matroska_demuxer::MatroskaFile<BufReader<File>>, String> {
        let mut f = origin.try_clone().map_err(|e| format!("mkv: {e}"))?;
        f.seek(SeekFrom::Start(0))
            .map_err(|e| format!("mkv: {e}"))?;
        matroska_demuxer::MatroskaFile::open(BufReader::new(f)).map_err(|e| format!("mkv: {e}"))
    }

    fn open_mkv(origin: File) -> Result<Demuxer, String> {
        let mkv = Self::read_mkv(&origin)?;
        let track = mkv
            .tracks()
            .iter()
            .find(|t| t.track_type() == matroska_demuxer::TrackType::Video)
            .ok_or("mkv: no video track")?;
        let codec = match track.codec_id() {
            "V_MPEG4/ISO/AVC" => Codec::H264,
            "V_MPEGH/ISO/HEVC" => Codec::Hevc,
            "V_VP8" => Codec::Vp8,
            "V_VP9" => Codec::Vp9,
            "V_AV1" => Codec::Av1,
            other => return Err(format!("mkv: unsupported codec {other}")),
        };
        let shape = Shape::from_config(codec, track.codec_private())?;
        let scale = mkv.info().timestamp_scale().get();
        let size = track
            .video()
            .map(|v| (v.pixel_width().get() as u32, v.pixel_height().get() as u32))
            .unwrap_or_default();
        let fps = track
            .default_duration()
            .map(|d| 1e9 / d.get() as f64)
            .filter(|f| f.is_finite() && *f > 0.0);
        let duration = mkv
            .info()
            .duration()
            .map(|d| Duration::from_nanos((d * scale as f64) as u64));
        let number = track.track_number().get();
        let colour = track
            .video()
            .and_then(|v| v.colour())
            .map(crate::colour::from_mkv)
            .unwrap_or_default();
        Ok(Demuxer {
            info: Info {
                codec,
                size,
                duration,
                fps,
                colour,
                stream: None,
            },
            kind: Kind::Mkv {
                origin,
                file: Box::new(mkv),
                track: number,
                scale,
                frame: Default::default(),
            },
            shape,
            first: true,
            want_key: false,
        })
    }

    pub fn info(&self) -> &Info {
        &self.info
    }

    /// The next picture in decode order; `None` at the end.
    pub fn next_packet(&mut self) -> Result<Option<Packet>, String> {
        let raw = match &mut self.kind {
            Kind::Mp4 {
                file,
                samples,
                next,
            } => {
                let Some(s) = samples.get(*next).copied() else {
                    return Ok(None);
                };
                *next += 1;
                let mut data = vec![0; s.size as usize];
                file.seek(SeekFrom::Start(s.offset))
                    .and_then(|_| file.read_exact(&mut data))
                    .map_err(|e| format!("mp4: {e}"))?;
                let pts = s.composition_timestamp.max(0) as f64 / s.timescale.max(1) as f64;
                (data, Duration::from_secs_f64(pts), s.is_sync)
            }
            Kind::Mkv {
                file,
                track,
                scale,
                frame,
                ..
            } => loop {
                if !file.next_frame(frame).map_err(|e| format!("mkv: {e}"))? {
                    return Ok(None);
                }
                if frame.track == *track {
                    // Only simple blocks say; a block group's picture is taken as a key one
                    // only at the start (its parameter sets are then repeated harmlessly).
                    let key = frame.is_keyframe.unwrap_or(self.first && !self.want_key);
                    let pts = Duration::from_nanos(frame.timestamp.saturating_mul(*scale));
                    break (std::mem::take(&mut frame.data), pts, key);
                }
            },
        };
        let (data, pts, key) = raw;
        if self.want_key && !key {
            return self.next_packet();
        }
        self.want_key = false;
        let data = self.shape.convert(&data, key, self.first)?;
        self.first = false;
        Ok(Some(Packet { data, pts, key }))
    }

    /// Back to the first picture.
    pub fn rewind(&mut self) -> Result<(), String> {
        self.first = true;
        self.want_key = false;
        match &mut self.kind {
            Kind::Mp4 { next, .. } => *next = 0,
            // matroska-demuxer's seek to 0 trusts the first cluster to start at time 0 (with no
            // Cues it lands on the file's first byte otherwise), so the header is read again
            // instead (well under a millisecond), from the same open file.
            Kind::Mkv { origin, file, .. } => **file = Self::read_mkv(origin)?,
        }
        Ok(())
    }

    /// Goes to the key picture at or before `t` (the last one shown no later than `t`), so a
    /// decoder fed from here decodes forward to the picture at `t`; returns the key picture's
    /// time.
    ///
    /// MP4: the sample table's sync samples (ISO/IEC 14496-12 `stss`), in memory already.
    /// Matroska/WebM: matroska-demuxer's seek (through the Cues when the file has them, else a
    /// scan of the cluster headers) to a little before `t`, then the key pictures from there to
    /// `t` are read, the window doubling back until one is found (a clip's first picture is
    /// always one). The Cues name key pictures too, but the crate keeps them private.
    pub fn seek(&mut self, t: Duration) -> Result<Duration, String> {
        self.first = true;
        self.want_key = true;
        match &mut self.kind {
            Kind::Mp4 { samples, next, .. } => {
                let pts = |s: &re_mp4::Sample| {
                    Duration::from_secs_f64(
                        s.composition_timestamp.max(0) as f64 / s.timescale.max(1) as f64,
                    )
                };
                let i = samples
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| s.is_sync && pts(s) <= t)
                    .map(|(i, _)| i)
                    .next_back()
                    .unwrap_or(0);
                *next = i;
                // The first sample starts a clip whatever its flag says.
                if i == 0 {
                    self.want_key = false;
                }
                Ok(samples.get(i).map(pts).unwrap_or_default())
            }
            Kind::Mkv {
                origin,
                file,
                track,
                scale,
                frame,
            } => {
                let scale = (*scale).max(1);
                let target = (t.as_nanos() / u128::from(scale)) as u64;
                // One second back first, in the container's ticks.
                let mut back = (1_000_000_000 / scale).max(1);
                loop {
                    let from = target.saturating_sub(back);
                    if from == 0 {
                        **file = Self::read_mkv(origin)?;
                    } else {
                        file.seek(from).map_err(|e| format!("mkv: {e}"))?;
                    }
                    let mut key = None;
                    let mut seen = false;
                    while file.next_frame(frame).map_err(|e| format!("mkv: {e}"))? {
                        if frame.track != *track {
                            continue;
                        }
                        if frame.timestamp > target {
                            break;
                        }
                        // The clip's very first picture is a key one whatever its block says.
                        if frame.is_keyframe == Some(true) || (from == 0 && !seen) {
                            key = Some(frame.timestamp);
                        }
                        seen = true;
                    }
                    match key {
                        // Its block is the first at or after its time (no picture of the GOP
                        // before shows later than it), so the crate's seek lands on it; the
                        // first cluster starts no later than any picture, so that seek is safe.
                        Some(k) if k > 0 => {
                            file.seek(k).map_err(|e| format!("mkv: {e}"))?;
                            return Ok(Duration::from_nanos(k.saturating_mul(scale)));
                        }
                        // The start: read from the top, its first picture taken as it is.
                        Some(_) => {
                            **file = Self::read_mkv(origin)?;
                            self.want_key = false;
                            return Ok(Duration::ZERO);
                        }
                        None if from == 0 => {
                            **file = Self::read_mkv(origin)?;
                            self.want_key = false;
                            return Ok(Duration::ZERO);
                        }
                        None => back = back.saturating_mul(2),
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avcc_to_annex_b() {
        // version 1, profile 100, compat 0, level 31, 4-byte lengths, one SPS (2 bytes), one
        // PPS (1 byte).
        let avcc = [1, 100, 0, 31, 0xff, 0xe1, 0, 2, 0x67, 0xaa, 1, 0, 1, 0x68];
        let nal = parse_avcc(&avcc).unwrap();
        assert_eq!(nal.length_size, 4);
        assert_eq!(nal.sets, [0, 0, 0, 1, 0x67, 0xaa, 0, 0, 0, 1, 0x68]);
        let shape = Shape::Nal(nal);
        let sample = [0, 0, 0, 2, 0x65, 0x01, 0, 0, 0, 1, 0x06];
        let key = shape.convert(&sample, true, false).unwrap();
        assert_eq!(
            key,
            [
                0, 0, 0, 1, 0x67, 0xaa, 0, 0, 0, 1, 0x68, 0, 0, 0, 1, 0x65, 0x01, 0, 0, 0, 1, 0x06
            ]
        );
        let other = shape.convert(&sample, false, false).unwrap();
        assert_eq!(other, [0, 0, 0, 1, 0x65, 0x01, 0, 0, 0, 1, 0x06]);
        // A length running past the sample is an error, not a panic.
        assert!(shape.convert(&[0, 0, 0, 9, 1], false, false).is_err());
    }

    #[test]
    fn hvcc_arrays() {
        let mut hvcc = vec![1u8; 22];
        hvcc[21] = 0x03; // 4-byte lengths
        hvcc.push(2); // two arrays
        hvcc.extend_from_slice(&[0x20, 0, 1, 0, 1, 0x40]); // VPS
        hvcc.extend_from_slice(&[0x21, 0, 1, 0, 2, 0x42, 0x01]); // SPS
        let nal = parse_hvcc(&hvcc).unwrap();
        assert_eq!(nal.length_size, 4);
        assert_eq!(nal.sets, [0, 0, 0, 1, 0x40, 0, 0, 0, 1, 0x42, 0x01]);
    }
}
