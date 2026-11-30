//! What a clip's numbers mean as colour: its primaries (BT.709, BT.601, BT.2020), transfer
//! (SDR gamma, PQ, HLG), YCbCr matrix and range, and for HDR its mastering display and content
//! light levels (SMPTE ST 2086, CTA-861.3). Read from the container first (Matroska's `Colour`,
//! MP4's `colr`/`mdcv`/`clli`), the gaps filled from the bitstream (H.264/HEVC VUI and SEI
//! messages 137/144, the AV1 sequence header and its metadata OBUs), as ffmpeg and libplacebo
//! take them: the container is what the muxer was told, the bitstream what the encoder wrote.

use std::io::{Read, Seek, SeekFrom};

/// The primaries (ITU-T H.273 `ColourPrimaries`), as far as kestrel tells them apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Primaries {
    #[default]
    Unknown,
    Bt709,
    /// BT.601 525 or 625 lines (close enough to BT.709 to draw as it).
    Bt601,
    Bt2020,
}

/// The transfer (H.273 `TransferCharacteristics`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Transfer {
    #[default]
    Unknown,
    /// BT.709, BT.601, BT.1886, sRGB, BT.2020 10/12-bit: an SDR gamma.
    Sdr,
    /// SMPTE ST 2084 (HDR10).
    Pq,
    /// ARIB STD-B67 (BT.2100 HLG).
    Hlg,
}

/// The YCbCr matrix (H.273 `MatrixCoefficients`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Matrix {
    #[default]
    Unknown,
    Bt709,
    Bt601,
    /// BT.2020 non-constant luminance (the constant one is drawn as it too).
    Bt2020,
}

/// The display a clip was graded on (SMPTE ST 2086): CIE 1931 xy of red, green, blue and white,
/// and its luminance range in cd/m².
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Mastering {
    pub primaries: [[f32; 2]; 3],
    pub white: [f32; 2],
    pub max_luma: f32,
    pub min_luma: f32,
}

/// A clip's colour, as said by its container and bitstream (`Unknown`: neither said).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Colour {
    pub primaries: Primaries,
    pub transfer: Transfer,
    pub matrix: Matrix,
    /// Full range (0-255 / 0-1023) rather than studio range; `None`: not said (studio).
    pub full_range: Option<bool>,
    pub mastering: Option<Mastering>,
    /// The brightest pixel and the brightest frame average, in cd/m² (CTA-861.3).
    pub max_cll: Option<u16>,
    pub max_fall: Option<u16>,
}

impl Primaries {
    pub fn from_h273(v: u32) -> Primaries {
        match v {
            1 => Primaries::Bt709,
            5 | 6 => Primaries::Bt601,
            9 => Primaries::Bt2020,
            _ => Primaries::Unknown,
        }
    }
}

impl Transfer {
    pub fn from_h273(v: u32) -> Transfer {
        match v {
            1 | 4 | 5 | 6 | 7 | 13 | 14 | 15 => Transfer::Sdr,
            16 => Transfer::Pq,
            18 => Transfer::Hlg,
            _ => Transfer::Unknown,
        }
    }
}

impl Matrix {
    pub fn from_h273(v: u32) -> Matrix {
        match v {
            1 => Matrix::Bt709,
            5 | 6 => Matrix::Bt601,
            9 | 10 => Matrix::Bt2020,
            _ => Matrix::Unknown,
        }
    }
}

impl Colour {
    /// `self` with what it does not say taken from `other`.
    pub fn or(self, other: Colour) -> Colour {
        Colour {
            primaries: if self.primaries == Primaries::Unknown {
                other.primaries
            } else {
                self.primaries
            },
            transfer: if self.transfer == Transfer::Unknown {
                other.transfer
            } else {
                self.transfer
            },
            matrix: if self.matrix == Matrix::Unknown {
                other.matrix
            } else {
                self.matrix
            },
            full_range: self.full_range.or(other.full_range),
            mastering: self.mastering.or(other.mastering),
            max_cll: self.max_cll.or(other.max_cll),
            max_fall: self.max_fall.or(other.max_fall),
        }
    }

    /// Whether it is HDR (PQ or HLG).
    pub fn hdr(&self) -> bool {
        matches!(self.transfer, Transfer::Pq | Transfer::Hlg)
    }

    /// The H.273 code points of this colour (primaries, transfer, matrix), for logs.
    pub fn describe(&self) -> String {
        let mut s = format!(
            "{:?} primaries, {:?} transfer, {:?} matrix, {} range",
            self.primaries,
            self.transfer,
            self.matrix,
            if self.full_range == Some(true) {
                "full"
            } else {
                "studio"
            }
        );
        if let Some(m) = self.mastering {
            s += &format!(", mastered at {:.4}-{:.0} cd/m²", m.min_luma, m.max_luma);
        }
        if let Some(c) = self.max_cll {
            s += &format!(", MaxCLL {c}");
        }
        if let Some(f) = self.max_fall {
            s += &format!(", MaxFALL {f}");
        }
        s
    }
}

/// Matroska's `Colour` element (the track's video settings).
pub fn from_mkv(c: &matroska_demuxer::Colour) -> Colour {
    use matroska_demuxer::{
        MatrixCoefficients as M, Primaries as P, Range as R, TransferCharacteristics as T,
    };
    let mastering = c.mastering_metadata().and_then(|m| {
        let f = |v: Option<f64>| v.map(|v| v as f32);
        Some(Mastering {
            primaries: [
                [
                    f(m.primary_r_chromaticity_x())?,
                    f(m.primary_r_chromaticity_y())?,
                ],
                [
                    f(m.primary_g_chromaticity_x())?,
                    f(m.primary_g_chromaticity_y())?,
                ],
                [
                    f(m.primary_b_chromaticity_x())?,
                    f(m.primary_b_chromaticity_y())?,
                ],
            ],
            white: [
                f(m.white_point_chromaticity_x())?,
                f(m.white_point_chromaticity_y())?,
            ],
            max_luma: f(m.luminance_max())?,
            min_luma: f(m.luminance_min()).unwrap_or(0.0),
        })
    });
    Colour {
        primaries: match c.primaries() {
            Some(P::Bt709) => Primaries::Bt709,
            Some(P::Bt601 | P::Smpte170) => Primaries::Bt601,
            Some(P::Bt2020) => Primaries::Bt2020,
            _ => Primaries::Unknown,
        },
        transfer: match c.transfer_characteristics() {
            Some(
                T::Bt709
                | T::Bt407m
                | T::Bt407bg
                | T::Smpte170
                | T::Smpte240
                | T::Iec61966_2_1
                | T::Bt220_10
                | T::Bt220_12,
            ) => Transfer::Sdr,
            Some(T::Bt2100) => Transfer::Pq,
            Some(T::Hlg) => Transfer::Hlg,
            _ => Transfer::Unknown,
        },
        matrix: match c.matrix_coefficients() {
            Some(M::Bt709) => Matrix::Bt709,
            Some(M::Bt470bg | M::Smpte170) => Matrix::Bt601,
            Some(M::Bt2020Ncl | M::Bt2020Cl) => Matrix::Bt2020,
            _ => Matrix::Unknown,
        },
        full_range: match c.range() {
            Some(R::Full) => Some(true),
            Some(R::Broadcast) => Some(false),
            _ => None,
        },
        mastering,
        max_cll: c.max_cll().and_then(|v| u16::try_from(v).ok()),
        max_fall: c.max_fall().and_then(|v| u16::try_from(v).ok()),
    }
}

/// MP4/MOV: the video sample entry's `colr` (`nclx`), `mdcv` and `clli` boxes (ISO/IEC 14496-12
/// §12.1.5, ISO/IEC 23001-8 / the AV1-ISOBMFF and HEVC-in-MP4 bindings), read from `moov`
/// (only the box tree is walked; samples are not read).
pub fn from_mp4(file: &mut (impl Read + Seek)) -> Colour {
    let Some(moov) = top_box(file, *b"moov") else {
        return Colour::default();
    };
    let mut out = Colour::default();
    walk(&moov, &mut out);
    out
}

/// The body of the first top-level box `name` (at most 64 MiB: a `moov` is a few MiB at most).
fn top_box(file: &mut (impl Read + Seek), name: [u8; 4]) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(0)).ok()?;
    loop {
        let mut head = [0u8; 8];
        file.read_exact(&mut head).ok()?;
        let mut size = u64::from(u32::from_be_bytes([head[0], head[1], head[2], head[3]]));
        let mut header = 8;
        if size == 1 {
            let mut big = [0u8; 8];
            file.read_exact(&mut big).ok()?;
            size = u64::from_be_bytes(big);
            header = 16;
        }
        if size != 0 && size < header {
            return None;
        }
        let body = if size == 0 { u64::MAX } else { size - header };
        if head[4..8] == name {
            let len = usize::try_from(body.min(64 << 20)).ok()?;
            let mut b = Vec::new();
            file.take(len as u64).read_to_end(&mut b).ok()?;
            return Some(b);
        }
        if size == 0 {
            return None;
        }
        file.seek(SeekFrom::Current(i64::try_from(body).ok()?))
            .ok()?;
    }
}

/// Children of a box body: (type, body).
fn boxes(mut b: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    std::iter::from_fn(move || {
        if b.len() < 8 {
            return None;
        }
        let size = u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize;
        let name = [b[4], b[5], b[6], b[7]];
        let (head, size) = match size {
            0 => (8, b.len()),
            1 => {
                let big = u64::from_be_bytes(b.get(8..16)?.try_into().ok()?);
                (16, usize::try_from(big).ok()?)
            }
            n => (8, n),
        };
        if size < head || size > b.len() {
            return None;
        }
        let body = &b[head..size];
        b = &b[size..];
        Some((name, body))
    })
}

/// Down the box tree to the visual sample entries, reading their colour boxes.
fn walk(body: &[u8], out: &mut Colour) {
    for (name, b) in boxes(body) {
        match &name {
            b"trak" | b"mdia" | b"minf" | b"stbl" => walk(b, out),
            // A full box (version, flags) and an entry count, then the sample entries.
            b"stsd" => {
                if let Some(entries) = b.get(8..) {
                    for (kind, entry) in boxes(entries) {
                        if matches!(
                            &kind,
                            b"avc1" | b"avc3" | b"hvc1" | b"hev1" | b"vp09" | b"vp08" | b"av01"
                        ) {
                            // VisualSampleEntry: 78 bytes before its child boxes.
                            if let Some(children) = entry.get(78..) {
                                sample_entry(children, out);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn sample_entry(children: &[u8], out: &mut Colour) {
    let u16_at = |b: &[u8], i: usize| -> Option<u16> {
        Some(u16::from_be_bytes(b.get(i..i + 2)?.try_into().ok()?))
    };
    for (name, b) in boxes(children) {
        match &name {
            // colour_type 'nclx': primaries, transfer, matrix (u16 each), full range (top bit).
            b"colr" if b.get(0..4) == Some(b"nclx") => {
                if let (Some(p), Some(t), Some(m), Some(r)) =
                    (u16_at(b, 4), u16_at(b, 6), u16_at(b, 8), b.get(10))
                {
                    let found = Colour {
                        primaries: Primaries::from_h273(p.into()),
                        transfer: Transfer::from_h273(t.into()),
                        matrix: Matrix::from_h273(m.into()),
                        full_range: Some(r & 0x80 != 0),
                        ..Default::default()
                    };
                    *out = out.or(found);
                }
            }
            // SMPTE ST 2086 in H.265's SEI order: G, B, R (x, y in 0.00002), white, then
            // max and min luminance in 0.0001 cd/m².
            b"mdcv" => {
                if out.mastering.is_none() {
                    out.mastering = mastering_from(b);
                }
            }
            b"clli" => {
                if let (Some(c), Some(f)) = (u16_at(b, 0), u16_at(b, 2)) {
                    out.max_cll = out.max_cll.or(Some(c));
                    out.max_fall = out.max_fall.or(Some(f));
                }
            }
            _ => {}
        }
    }
}

/// The 24 bytes of a mastering display colour volume (MP4 `mdcv`, H.264/H.265 SEI 137): G, B, R
/// and white xy in units of 0.00002, max and min luminance in 0.0001 cd/m².
fn mastering_from(b: &[u8]) -> Option<Mastering> {
    let u16_at = |i: usize| -> Option<f32> {
        Some(f32::from(u16::from_be_bytes(b.get(i..i + 2)?.try_into().ok()?)) * 0.00002)
    };
    let u32_at = |i: usize| -> Option<f32> {
        Some(u32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?) as f32 * 0.0001)
    };
    let (g, bl, r) = (
        [u16_at(0)?, u16_at(2)?],
        [u16_at(4)?, u16_at(6)?],
        [u16_at(8)?, u16_at(10)?],
    );
    Some(Mastering {
        primaries: [r, g, bl],
        white: [u16_at(12)?, u16_at(14)?],
        max_luma: u32_at(16)?,
        min_luma: u32_at(20)?,
    })
}

/// A NAL unit's payload with the emulation prevention bytes (00 00 03) taken out.
fn unescape(nal: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(nal.len());
    let mut zeros = 0;
    for &b in nal {
        if zeros >= 2 && b == 3 {
            zeros = 0;
            continue;
        }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
    out
}

/// The SEI messages of an SEI RBSP that kestrel reads: mastering display (137) and content
/// light level (144), the same payloads in H.264 and H.265.
fn sei(rbsp: &[u8], out: &mut Colour) {
    let mut i = 0;
    while i + 2 <= rbsp.len() && rbsp[i] != 0x80 {
        let mut read = || {
            let mut v = 0usize;
            while let Some(&b) = rbsp.get(i) {
                i += 1;
                v += usize::from(b);
                if b != 0xff {
                    break;
                }
            }
            v
        };
        let kind = read();
        let size = read();
        let Some(payload) = rbsp.get(i..i + size) else {
            return;
        };
        match kind {
            137 if out.mastering.is_none() => out.mastering = mastering_from(payload),
            144 if payload.len() >= 4 => {
                out.max_cll = out
                    .max_cll
                    .or(Some(u16::from_be_bytes([payload[0], payload[1]])));
                out.max_fall = out
                    .max_fall
                    .or(Some(u16::from_be_bytes([payload[2], payload[3]])));
            }
            _ => {}
        }
        i += size;
    }
}

/// H.265 in Annex B (a key picture with its parameter sets in front, as the demuxer hands it):
/// the SPS's VUI and the prefix SEI messages.
pub fn from_hevc(annex_b: &[u8]) -> Colour {
    use cros_codecs::codec::h265::parser::{Nalu, NaluType, Parser};
    let mut out = Colour::default();
    let mut parser = Parser::default();
    let mut cursor = std::io::Cursor::new(annex_b);
    while let Ok(nalu) = Nalu::next(&mut cursor) {
        match nalu.header.type_ {
            NaluType::SpsNut => {
                if let Ok(sps) = parser.parse_sps(&nalu)
                    && sps.vui_parameters_present_flag
                {
                    let v = &sps.vui_parameters;
                    let mut c = Colour {
                        full_range: Some(v.video_full_range_flag),
                        ..Default::default()
                    };
                    if v.colour_description_present_flag {
                        c.primaries = Primaries::from_h273(v.colour_primaries);
                        c.transfer = Transfer::from_h273(v.transfer_characteristics);
                        c.matrix = Matrix::from_h273(v.matrix_coeffs);
                    }
                    out = out.or(c);
                }
            }
            NaluType::PrefixSeiNut | NaluType::SuffixSeiNut => {
                // A two-byte NAL header.
                if let Some(body) = nalu.as_ref().get(2..) {
                    sei(&unescape(body), &mut out);
                }
            }
            _ => {}
        }
    }
    out
}

/// H.264 in Annex B: the SPS's VUI and the SEI messages.
pub fn from_h264(annex_b: &[u8]) -> Colour {
    use cros_codecs::codec::h264::parser::{Nalu, NaluType, Parser};
    let mut out = Colour::default();
    let mut parser = Parser::default();
    let mut cursor = std::io::Cursor::new(annex_b);
    while let Ok(nalu) = Nalu::next(&mut cursor) {
        match nalu.header.type_ {
            NaluType::Sps => {
                if let Ok(sps) = parser.parse_sps(&nalu)
                    && sps.vui_parameters_present_flag
                {
                    let v = &sps.vui_parameters;
                    let mut c = Colour {
                        full_range: Some(v.video_full_range_flag),
                        ..Default::default()
                    };
                    if v.colour_description_present_flag {
                        c.primaries = Primaries::from_h273(v.colour_primaries.into());
                        c.transfer = Transfer::from_h273(v.transfer_characteristics.into());
                        c.matrix = Matrix::from_h273(v.matrix_coefficients.into());
                    }
                    out = out.or(c);
                }
            }
            NaluType::Sei => {
                // A one-byte NAL header.
                if let Some(body) = nalu.as_ref().get(1..) {
                    sei(&unescape(body), &mut out);
                }
            }
            _ => {}
        }
    }
    out
}

/// AV1 OBUs (a temporal unit with the sequence header in front): the sequence header's colour
/// config, and the HDR metadata OBUs (AV1 spec §5.8: `METADATA_TYPE_HDR_CLL` 1,
/// `METADATA_TYPE_HDR_MDCV` 2).
pub fn from_av1(obus: &[u8]) -> Colour {
    use cros_codecs::codec::av1::parser::{ObuAction, ParsedObu, Parser};
    let mut out = Colour::default();
    // The metadata OBUs, read by hand (the parser has no use for them).
    let mut i = 0;
    while i < obus.len() {
        let head = obus[i];
        let kind = (head >> 3) & 0xf;
        let ext = head & 4 != 0;
        let has_size = head & 2 != 0;
        let mut j = i + 1 + usize::from(ext);
        let size = if has_size {
            let Some((v, n)) = leb128(obus.get(j..).unwrap_or_default()) else {
                break;
            };
            j += n;
            v
        } else {
            obus.len().saturating_sub(j)
        };
        let Some(payload) = obus.get(j..j + size) else {
            break;
        };
        if kind == 5
            && let Some((t, n)) = leb128(payload)
        {
            let p = &payload[n..];
            let be16 = |k: usize| p.get(k..k + 2).map(|s| u16::from_be_bytes([s[0], s[1]]));
            let be32 = |k: usize| {
                p.get(k..k + 4)
                    .map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
            };
            match t {
                1 => {
                    out.max_cll = out.max_cll.or(be16(0));
                    out.max_fall = out.max_fall.or(be16(2));
                }
                2 if out.mastering.is_none() => {
                    // R, G, B then white, 0.16 fixed point; max 24.8, min 18.14.
                    let xy = |k: usize| -> Option<[f32; 2]> {
                        Some([
                            f32::from(be16(k)?) / 65536.0,
                            f32::from(be16(k + 2)?) / 65536.0,
                        ])
                    };
                    if let (Some(r), Some(g), Some(b), Some(w), Some(max), Some(min)) =
                        (xy(0), xy(4), xy(8), xy(12), be32(16), be32(20))
                    {
                        out.mastering = Some(Mastering {
                            primaries: [r, g, b],
                            white: w,
                            max_luma: max as f32 / 256.0,
                            min_luma: min as f32 / 16384.0,
                        });
                    }
                }
                _ => {}
            }
        }
        i = j + size;
    }
    let mut parser = Parser::default();
    let mut rest = obus;
    while !rest.is_empty() {
        match parser.read_obu(rest) {
            Ok(ObuAction::Process(obu)) => {
                let used = obu.bytes_used;
                if let Ok(ParsedObu::SequenceHeader(seq)) = parser.parse_obu(obu) {
                    let cc = &seq.color_config;
                    let mut c = Colour {
                        full_range: Some(cc.color_range),
                        ..Default::default()
                    };
                    if cc.color_description_present_flag {
                        c.primaries = Primaries::from_h273(cc.color_primaries as u32);
                        c.transfer = Transfer::from_h273(cc.transfer_characteristics as u32);
                        c.matrix = Matrix::from_h273(cc.matrix_coefficients as u32);
                    }
                    out = out.or(c);
                    break;
                }
                rest = rest.get(used..).unwrap_or_default();
            }
            Ok(ObuAction::Drop(n)) => rest = rest.get(n as usize..).unwrap_or_default(),
            Err(_) => break,
        }
    }
    out
}

/// An unsigned LEB128 number and its length in bytes.
fn leb128(b: &[u8]) -> Option<(usize, usize)> {
    let mut v = 0usize;
    for (i, &byte) in b.iter().take(8).enumerate() {
        v |= usize::from(byte & 0x7f) << (7 * i);
        if byte & 0x80 == 0 {
            return Some((v, i + 1));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sei_messages_give_the_mastering_display_and_light_levels() {
        // payload 137 (24 bytes): G(13250,34500) B(7500,3000) R(34000,16000) WP(15635,16450)
        // L(10000000, 50); payload 144: 1000, 400; then the stop bit.
        let mut rbsp = vec![137, 24];
        for v in [13250u16, 34500, 7500, 3000, 34000, 16000, 15635, 16450] {
            rbsp.extend_from_slice(&v.to_be_bytes());
        }
        rbsp.extend_from_slice(&10_000_000u32.to_be_bytes());
        rbsp.extend_from_slice(&50u32.to_be_bytes());
        rbsp.extend_from_slice(&[144, 4, 0x03, 0xe8, 0x01, 0x90, 0x80]);
        let mut c = Colour::default();
        sei(&rbsp, &mut c);
        let m = c.mastering.expect("mastering");
        assert!((m.max_luma - 1000.0).abs() < 1e-3 && (m.min_luma - 0.005).abs() < 1e-6);
        assert!((m.primaries[0][0] - 0.68).abs() < 1e-4, "red x {m:?}");
        assert!((m.primaries[1][1] - 0.69).abs() < 1e-4, "green y {m:?}");
        assert_eq!((c.max_cll, c.max_fall), (Some(1000), Some(400)));
    }

    #[test]
    fn emulation_prevention_is_taken_out() {
        assert_eq!(unescape(&[0, 0, 3, 1, 0, 0, 3]), [0, 0, 1, 0, 0]);
    }

    #[test]
    fn the_container_wins_and_the_bitstream_fills_in() {
        let container = Colour {
            transfer: Transfer::Pq,
            ..Default::default()
        };
        let stream = Colour {
            transfer: Transfer::Sdr,
            primaries: Primaries::Bt2020,
            max_cll: Some(1000),
            ..Default::default()
        };
        let c = container.or(stream);
        assert_eq!(
            (c.transfer, c.primaries, c.max_cll),
            (Transfer::Pq, Primaries::Bt2020, Some(1000))
        );
    }
}
