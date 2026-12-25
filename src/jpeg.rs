// SPDX-License-Identifier: GPL-3.0-or-later
//! EXIF / XMP Orientation inspection and metadata-only rotation for JPEG.
//!
//! The same parser is used for the decision ("can this file be rotated by
//! rewriting metadata only?") and for the actual mutation, so both always
//! agree about which bytes represent the orientation.

use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::OnceLock;

use regex::bytes::Regex;

/// Result of an orientation inspection.
///
/// * `exif`: 1..=8 valid Orientation, 0 missing, -1 malformed/unexpected.
/// * `xmp`: 1..=8 valid `tiff:Orientation`, 0 missing, -1 present but not
///   safely interpretable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OrientationInfo {
    pub exif: i32,
    pub xmp: i32,
}

#[derive(Debug, Default)]
struct Parsed {
    orientation: i32,
    xmp_orientation: i32,
    xmp_value_offset: Option<usize>,
    xmp_match_count: usize,
    orientation_value_offset: Option<usize>,
    little_endian: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum HeaderCoverage {
    Complete,
    NeedMore,
    Malformed,
}

const XMP_HEADER: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
const EXIF_HEADER: &[u8] = b"Exif\0\0";
const HEADER_PROBE_SIZE: u64 = 256 * 1024;

fn xmp_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    // ASCII semantics, byte offsets: equivalent to the former Latin-1 QRegularExpression.
    RE.get_or_init(|| Regex::new(r#"(?-u)tiff:Orientation\s*(?:=\s*["']|>)\s*([1-8])\b"#).expect("valid XMP regex"))
}

fn count_occurrences(haystack: &[u8], needle: &[u8]) -> usize {
    if needle.is_empty() || haystack.len() < needle.len() {
        return 0;
    }
    haystack.windows(needle.len()).filter(|w| *w == needle).count()
}

/// Returns `(value, digit_offset, match_count)` for an XMP packet.
///
/// Covers both `tiff:Orientation="6"` and `<tiff:Orientation>6</tiff:Orientation>`.
/// If an Orientation token exists in a form that is not understood, the
/// packet is reported as unsafe (-1) instead of rewriting only a subset.
fn xmp_orientation_value(payload: &[u8]) -> (i32, Option<usize>, usize) {
    if count_occurrences(payload, b"tiff:Orientation") == 0 {
        return (0, None, 0);
    }

    // The element form contains the token twice; the closing tag is not a
    // separate metadata value.
    let token_count = count_occurrences(payload, b"tiff:Orientation")
        .saturating_sub(count_occurrences(payload, b"</tiff:Orientation"));

    let mut value = -1;
    let mut last_offset = None;
    let mut count = 0;
    for captures in xmp_regex().captures_iter(payload) {
        let digit = captures.get(1).expect("group 1 always participates");
        count += 1;
        value = i32::from(payload[digit.start()] - b'0');
        last_offset = Some(digit.start());
    }

    if count == 0 || count != token_count {
        return (-1, last_offset, count);
    }
    (value, last_offset, count)
}

fn is_standalone_marker(marker: u8) -> bool {
    marker == 0x01 || (0xD0..=0xD7).contains(&marker)
}

fn header_coverage(data: &[u8]) -> HeaderCoverage {
    if data.len() < 2 {
        return HeaderCoverage::NeedMore;
    }
    if data[0] != 0xFF || data[1] != 0xD8 {
        return HeaderCoverage::Malformed;
    }

    let mut position = 2usize;
    loop {
        if position >= data.len() {
            return HeaderCoverage::NeedMore;
        }
        if data[position] != 0xFF {
            return HeaderCoverage::Malformed;
        }
        while position < data.len() && data[position] == 0xFF {
            position += 1;
        }
        if position >= data.len() {
            return HeaderCoverage::NeedMore;
        }

        let marker = data[position];
        position += 1;
        if marker == 0xDA || marker == 0xD9 {
            return HeaderCoverage::Complete;
        }
        if is_standalone_marker(marker) {
            continue;
        }
        if position + 2 > data.len() {
            return HeaderCoverage::NeedMore;
        }
        let length = (usize::from(data[position]) << 8) | usize::from(data[position + 1]);
        if length < 2 {
            return HeaderCoverage::Malformed;
        }
        let end = position + length;
        if end > data.len() {
            return HeaderCoverage::NeedMore;
        }
        position = end;
    }
}

fn malformed() -> Parsed {
    Parsed { orientation: -1, little_endian: true, ..Parsed::default() }
}

fn parse(data: &[u8]) -> Parsed {
    let mut result = Parsed { little_endian: true, ..Parsed::default() };

    if data.len() < 4 || data[0] != 0xFF || data[1] != 0xD8 {
        return malformed();
    }

    let mut position = 2usize;
    while position + 1 < data.len() {
        if data[position] != 0xFF {
            return Parsed { orientation: -1, ..result };
        }
        // JPEG permits fill bytes between markers.
        while position < data.len() && data[position] == 0xFF {
            position += 1;
        }
        if position >= data.len() {
            return Parsed { orientation: -1, ..result };
        }

        let marker = data[position];
        position += 1;
        if marker == 0xDA || marker == 0xD9 {
            break; // SOS / EOI
        }
        if is_standalone_marker(marker) {
            continue;
        }
        if position + 2 > data.len() {
            return Parsed { orientation: -1, ..result };
        }

        let length = (usize::from(data[position]) << 8) | usize::from(data[position + 1]);
        if length < 2 {
            return Parsed { orientation: -1, ..result };
        }
        let segment = position + 2;
        let end = position + length;
        if end > data.len() {
            return Parsed { orientation: -1, ..result };
        }

        if marker == 0xE1 {
            if length >= 2 + XMP_HEADER.len() && data.get(segment..segment + XMP_HEADER.len()) == Some(XMP_HEADER) {
                let payload_start = segment + XMP_HEADER.len();
                let (value, digit_offset, match_count) = xmp_orientation_value(&data[payload_start..end]);

                if match_count > 0 {
                    result.xmp_match_count += match_count;
                    // A metadata-only rewrite is safe only with exactly one
                    // matching XMP Orientation value in the whole JPEG.
                    result.xmp_value_offset = match digit_offset {
                        Some(offset) if result.xmp_match_count == 1 => Some(payload_start + offset),
                        _ => None,
                    };
                }

                if value != 0 {
                    if result.xmp_orientation == 0 {
                        result.xmp_orientation = value;
                    } else if result.xmp_orientation != value {
                        result.xmp_orientation = -1;
                    }
                }
            }

            if length >= 16 && data.get(segment..segment + EXIF_HEADER.len()) == Some(EXIF_HEADER) {
                let tiff = segment + 6;
                if tiff + 8 > end {
                    return Parsed { orientation: -1, ..result };
                }

                let little_endian = match &data[tiff..tiff + 2] {
                    b"II" => true,
                    b"MM" => false,
                    _ => return Parsed { orientation: -1, ..result },
                };

                let read16 = |index: usize| -> u16 {
                    if index + 2 > end {
                        return 0;
                    }
                    let bytes = [data[index], data[index + 1]];
                    if little_endian {
                        u16::from_le_bytes(bytes)
                    } else {
                        u16::from_be_bytes(bytes)
                    }
                };
                let read32 = |index: usize| -> u32 {
                    if index + 4 > end {
                        return 0;
                    }
                    let bytes = [data[index], data[index + 1], data[index + 2], data[index + 3]];
                    if little_endian {
                        u32::from_le_bytes(bytes)
                    } else {
                        u32::from_be_bytes(bytes)
                    }
                };

                if read16(tiff + 2) != 42 {
                    return Parsed { orientation: -1, ..result };
                }

                let ifd_offset = read32(tiff + 4) as usize;
                if ifd_offset > end - tiff {
                    return Parsed { orientation: -1, ..result };
                }
                let ifd = tiff + ifd_offset;
                if ifd + 2 > end {
                    return Parsed { orientation: -1, ..result };
                }

                let entry_count = usize::from(read16(ifd));
                for index in 0..entry_count {
                    let entry = ifd + 2 + 12 * index;
                    if entry + 12 > end {
                        return Parsed { orientation: -1, ..result };
                    }
                    if read16(entry) != 0x0112 {
                        continue;
                    }

                    // EXIF Orientation is SHORT with count 1. Any other form is
                    // not guessed at, because other readers may disagree.
                    if read16(entry + 2) != 3 || read32(entry + 4) != 1 {
                        return Parsed { orientation: -1, ..result };
                    }
                    let value = i32::from(read16(entry + 8));
                    if !(1..=8).contains(&value) {
                        return Parsed { orientation: -1, ..result };
                    }
                    if result.orientation != 0 && result.orientation != value {
                        return Parsed { orientation: -1, ..result };
                    }

                    result.orientation = value;
                    result.orientation_value_offset = Some(entry + 8);
                    result.little_endian = little_endian;
                    // Keep scanning other APP1 segments so XMP is still detected.
                    break;
                }
            }
        }

        position = end;
    }

    result
}

/// Inspects in-memory JPEG data.
pub fn inspect(data: &[u8]) -> OrientationInfo {
    let parsed = parse(data);
    OrientationInfo { exif: parsed.orientation, xmp: parsed.xmp_orientation }
}

/// Pixel dimensions `(width, height)` of a baseline, extended or progressive
/// Huffman JPEG, as stored (before EXIF orientation). Other frame types
/// (lossless, hierarchical, arithmetic) and DNL-defined heights return None.
pub fn frame_size(data: &[u8]) -> Option<(u32, u32)> {
    if data.len() < 4 || data[0] != 0xFF || data[1] != 0xD8 {
        return None;
    }
    let mut position = 2usize;
    loop {
        if *data.get(position)? != 0xFF {
            return None;
        }
        while data.get(position) == Some(&0xFF) {
            position += 1;
        }
        let marker = *data.get(position)?;
        position += 1;
        if marker == 0xDA || marker == 0xD9 {
            return None;
        }
        if is_standalone_marker(marker) {
            continue;
        }
        let length = (usize::from(*data.get(position)?) << 8) | usize::from(*data.get(position + 1)?);
        if length < 2 {
            return None;
        }
        if (0xC0..=0xC2).contains(&marker) {
            // Length (2), precision (1), height (2), width (2).
            let frame = data.get(position + 2..position + 7)?;
            let height = (u32::from(frame[1]) << 8) | u32::from(frame[2]);
            let width = (u32::from(frame[3]) << 8) | u32::from(frame[4]);
            return (width > 0 && height > 0).then_some((width, height));
        }
        if (0xC3..=0xCF).contains(&marker) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
            return None;
        }
        position += length;
    }
}

/// Reads a 256 KiB prefix first and the remainder only when the marker
/// chain before Start of Scan does not fit into it.
fn read_header_bytes(path: &Path) -> Option<Vec<u8>> {
    let file = File::open(path).ok()?;
    let mut data = Vec::new();
    let mut reader = file.take(HEADER_PROBE_SIZE);
    reader.read_to_end(&mut data).ok()?;
    if header_coverage(&data) == HeaderCoverage::NeedMore {
        reader.into_inner().read_to_end(&mut data).ok()?;
    }
    Some(data)
}

/// Inspects a JPEG file's orientation metadata.
pub fn inspect_file(path: &Path) -> OrientationInfo {
    read_header_bytes(path).map(|data| inspect(&data)).unwrap_or(OrientationInfo { exif: -1, xmp: 0 })
}

/// Orientation metadata and stored frame size of a JPEG file; None for
/// anything that is not a JPEG whose size could be read.
pub fn inspect_file_with_size(path: &Path) -> Option<(OrientationInfo, (u32, u32))> {
    let data = read_header_bytes(path)?;
    let size = frame_size(&data)?;
    Some((inspect(&data), size))
}

const ROTATE_CW: [i32; 9] = [0, 6, 7, 8, 5, 2, 3, 4, 1];
const ROTATE_CCW: [i32; 9] = [0, 8, 5, 6, 7, 4, 1, 2, 3];

/// Composes a 90° rotation into the EXIF Orientation value (and the single
/// matching XMP value, when present). Pixel data is never touched.
///
/// Returns the previous orientation (1..=8), or 0 when a lossless metadata
/// update is not safely possible.
pub fn rewrite_orientation(data: &mut [u8], rotate_clockwise: bool) -> i32 {
    let parsed = parse(data);
    let xmp_rewritable = parsed.xmp_orientation == parsed.orientation
        && parsed.xmp_match_count == 1
        && parsed.xmp_value_offset.is_some();

    let Some(exif_offset) = parsed.orientation_value_offset else {
        return 0;
    };
    if (parsed.xmp_orientation != 0 && !xmp_rewritable) || !(1..=8).contains(&parsed.orientation) {
        return 0;
    }

    let map = if rotate_clockwise { &ROTATE_CW } else { &ROTATE_CCW };
    let new_orientation = map[parsed.orientation as usize] as u8;
    if parsed.little_endian {
        data[exif_offset] = new_orientation;
        data[exif_offset + 1] = 0;
    } else {
        data[exif_offset] = 0;
        data[exif_offset + 1] = new_orientation;
    }
    if parsed.xmp_orientation != 0 {
        if let Some(xmp_offset) = parsed.xmp_value_offset {
            data[xmp_offset] = b'0' + new_orientation;
        }
    }
    parsed.orientation
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Builds a minimal JPEG marker chain: SOI, optional APP1 EXIF, optional
    /// APP1 XMP, SOS and EOI.
    pub(crate) fn synthetic_jpeg(exif: Option<(u16, bool)>, xmp: Option<&str>) -> Vec<u8> {
        let mut out = vec![0xFF, 0xD8];
        if let Some((orientation, little)) = exif {
            let mut tiff = Vec::new();
            let w16 = |v: u16| if little { v.to_le_bytes() } else { v.to_be_bytes() };
            let w32 = |v: u32| if little { v.to_le_bytes() } else { v.to_be_bytes() };
            tiff.extend_from_slice(if little { b"II" } else { b"MM" });
            tiff.extend_from_slice(&w16(42));
            tiff.extend_from_slice(&w32(8));
            tiff.extend_from_slice(&w16(1));
            tiff.extend_from_slice(&w16(0x0112));
            tiff.extend_from_slice(&w16(3));
            tiff.extend_from_slice(&w32(1));
            tiff.extend_from_slice(&w16(orientation));
            tiff.extend_from_slice(&[0, 0]);
            tiff.extend_from_slice(&w32(0));
            let mut payload = EXIF_HEADER.to_vec();
            payload.extend_from_slice(&tiff);
            out.extend_from_slice(&[0xFF, 0xE1]);
            out.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
            out.extend_from_slice(&payload);
        }
        if let Some(xml) = xmp {
            let mut payload = XMP_HEADER.to_vec();
            payload.extend_from_slice(xml.as_bytes());
            out.extend_from_slice(&[0xFF, 0xE1]);
            out.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
            out.extend_from_slice(&payload);
        }
        out.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x02, 0x12, 0x34, 0xFF, 0xD9]);
        out
    }

    #[test]
    fn frame_sizes() {
        let with_frame = |marker: u8| {
            let mut data = synthetic_jpeg(Some((6, true)), None);
            let sof = [0xFF, marker, 0x00, 0x0B, 0x08, 0x17, 0x70, 0x1F, 0x40, 0x01, 0x01, 0x11, 0x00];
            data.splice(data.len() - 8..data.len() - 8, sof);
            data
        };
        assert_eq!(frame_size(&with_frame(0xC0)), Some((8000, 6000)));
        assert_eq!(frame_size(&with_frame(0xC2)), Some((8000, 6000)));
        assert_eq!(frame_size(&with_frame(0xC3)), None, "lossless frames are not scaled");
        assert_eq!(frame_size(&synthetic_jpeg(None, None)), None);
        assert_eq!(frame_size(b"\x89PNG\r\n\x1a\n"), None);
    }

    #[test]
    fn missing_metadata() {
        let data = synthetic_jpeg(None, None);
        assert_eq!(inspect(&data), OrientationInfo { exif: 0, xmp: 0 });
        let mut copy = data.clone();
        assert_eq!(rewrite_orientation(&mut copy, true), 0);
        assert_eq!(copy, data);
    }

    #[test]
    fn exif_both_byte_orders() {
        for little in [true, false] {
            let mut data = synthetic_jpeg(Some((6, little)), None);
            assert_eq!(inspect(&data), OrientationInfo { exif: 6, xmp: 0 });
            assert_eq!(rewrite_orientation(&mut data, true), 6);
            assert_eq!(inspect(&data).exif, 3);
            assert_eq!(rewrite_orientation(&mut data, false), 3);
            assert_eq!(inspect(&data).exif, 6);
        }
    }

    #[test]
    fn four_clockwise_turns_are_identity() {
        for start in 1..=8u16 {
            let mut data = synthetic_jpeg(Some((start, true)), None);
            let original = data.clone();
            for _ in 0..4 {
                assert_ne!(rewrite_orientation(&mut data, true), 0);
            }
            assert_eq!(data, original, "orientation {start}");
            for _ in 0..4 {
                assert_ne!(rewrite_orientation(&mut data, false), 0);
            }
            assert_eq!(data, original);
        }
    }

    #[test]
    fn xmp_attribute_and_element_forms() {
        let attr = r#"<x:xmpmeta><rdf:Description tiff:Orientation="6"/></x:xmpmeta>"#;
        let elem = "<x:xmpmeta><tiff:Orientation>6</tiff:Orientation></x:xmpmeta>";
        for xmp in [attr, elem] {
            let mut data = synthetic_jpeg(Some((6, true)), Some(xmp));
            assert_eq!(inspect(&data), OrientationInfo { exif: 6, xmp: 6 });
            assert_eq!(rewrite_orientation(&mut data, false), 6);
            assert_eq!(inspect(&data), OrientationInfo { exif: 1, xmp: 1 });
            assert_eq!(rewrite_orientation(&mut data, true), 1);
            assert_eq!(inspect(&data), OrientationInfo { exif: 6, xmp: 6 });
        }
    }

    #[test]
    fn xmp_disagreement_and_ambiguity_refuse_rewrite() {
        let mut data = synthetic_jpeg(Some((6, true)), Some(r#"tiff:Orientation="8""#));
        assert_eq!(inspect(&data), OrientationInfo { exif: 6, xmp: 8 });
        assert_eq!(rewrite_orientation(&mut data, true), 0);

        let twice = r#"tiff:Orientation="6" tiff:Orientation="6""#;
        let mut data = synthetic_jpeg(Some((6, true)), Some(twice));
        assert_eq!(inspect(&data).xmp, 6);
        assert_eq!(rewrite_orientation(&mut data, true), 0);

        let unparsed = "tiff:Orientation='six'";
        let data = synthetic_jpeg(Some((6, true)), Some(unparsed));
        assert_eq!(inspect(&data).xmp, -1);
    }

    #[test]
    fn invalid_exif_value_is_malformed() {
        let data = synthetic_jpeg(Some((9, true)), None);
        assert_eq!(inspect(&data).exif, -1);
        assert_eq!(inspect(b"not a jpeg").exif, -1);
    }

    #[test]
    fn header_coverage_detects_truncation() {
        let data = synthetic_jpeg(Some((1, true)), None);
        assert_eq!(header_coverage(&data), HeaderCoverage::Complete);
        assert_eq!(header_coverage(&data[..10]), HeaderCoverage::NeedMore);
        assert_eq!(header_coverage(b"PNG...."), HeaderCoverage::Malformed);
    }
}
