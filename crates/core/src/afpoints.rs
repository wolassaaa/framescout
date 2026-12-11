//! Where the camera focused: the autofocus points it reports in focus, read
//! from the maker note in the JPEG's EXIF block. Only Canon's layout is
//! known (`AFInfo2`, maker-note tag 0x0026, the layout ExifTool documents);
//! a photo from another camera, or one whose camera found no focus, has no
//! points, and is judged without them.
//!
//! On an EOS R5 in whole-area tracking the points are a grid of 1,053 cells
//! and the ones in focus cover the subject being tracked; with a single
//! point or face and eye tracking there is one box, on the eye. Checked by
//! eye on frames of the F1 library (2026-12-11).

use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use exif::{Exif, In, Reader, Tag, Value};

/// One AF point as shares of the frame as the sensor saw it (before EXIF
/// orientation): left, top, width, height.
pub type Area = [f32; 4];

const AF_INFO2: u16 = 0x0026;
const SHORT: u16 = 3;

/// The points in focus, read from the photo at `path`; empty when there are none.
pub fn in_focus(path: &Path) -> Vec<Area> {
    let Ok(file) = File::open(path) else {
        return Vec::new();
    };
    Reader::new()
        .read_from_container(&mut BufReader::new(file))
        .map(|exif| in_focus_of(&exif))
        .unwrap_or_default()
}

/// The points in focus in an EXIF block already read.
pub fn in_focus_of(exif: &Exif) -> Vec<Area> {
    let canon = exif
        .get_field(Tag::Make, In::PRIMARY)
        .and_then(|field| match &field.value {
            Value::Ascii(parts) => parts.first().map(|part| part.starts_with(b"Canon")),
            _ => None,
        })
        .unwrap_or(false);
    if !canon {
        return Vec::new();
    }
    let Some(Value::Undefined(_, offset)) = exif
        .get_field(Tag::MakerNote, In::PRIMARY)
        .map(|field| &field.value)
    else {
        return Vec::new();
    };
    let little = exif.little_endian();
    af_info(exif.buf(), *offset as usize, little)
        .map(|values| areas(&values))
        .unwrap_or_default()
}

fn u16_at(buf: &[u8], at: usize, little: bool) -> Option<u16> {
    let bytes: [u8; 2] = buf.get(at..at + 2)?.try_into().ok()?;
    Some(if little {
        u16::from_le_bytes(bytes)
    } else {
        u16::from_be_bytes(bytes)
    })
}

fn u32_at(buf: &[u8], at: usize, little: bool) -> Option<u32> {
    let bytes: [u8; 4] = buf.get(at..at + 4)?.try_into().ok()?;
    Some(if little {
        u32::from_le_bytes(bytes)
    } else {
        u32::from_be_bytes(bytes)
    })
}

/// The `AFInfo2` array of the Canon maker note, an IFD at `start` in the
/// EXIF block whose offsets count from the block's start.
fn af_info(buf: &[u8], start: usize, little: bool) -> Option<Vec<u16>> {
    let entries = usize::from(u16_at(buf, start, little)?);
    (0..entries).find_map(|index| {
        let entry = start + 2 + 12 * index;
        if u16_at(buf, entry, little)? != AF_INFO2 || u16_at(buf, entry + 2, little)? != SHORT {
            return None;
        }
        let count = u32_at(buf, entry + 4, little)? as usize;
        let at = if count <= 2 {
            entry + 8
        } else {
            u32_at(buf, entry + 8, little)? as usize
        };
        (0..count)
            .map(|i| u16_at(buf, at + 2 * i, little))
            .collect()
    })
}

/// `AFInfo2`: size, area mode, number of points, valid points, image width
/// and height, AF image width and height, then each point's width, height,
/// x and y (signed, from the centre, y up), then the in-focus bits.
fn areas(values: &[u16]) -> Vec<Area> {
    let get = |i: usize| values.get(i).copied();
    let (Some(count), Some(valid)) = (get(2), get(3)) else {
        return Vec::new();
    };
    let count = usize::from(count);
    let width = get(6).filter(|w| *w > 0).or(get(4)).unwrap_or(0);
    let height = get(7).filter(|h| *h > 0).or(get(5)).unwrap_or(0);
    let focus_bits = 8 + 4 * count;
    if count == 0 || width == 0 || height == 0 || values.len() < focus_bits + count.div_ceil(16) {
        return Vec::new();
    }
    let (frame_w, frame_h) = (f32::from(width), f32::from(height));
    (0..count.min(usize::from(valid)))
        .filter(|i| values[focus_bits + i / 16] >> (i % 16) & 1 == 1)
        .filter_map(|i| {
            let w = f32::from(values[8 + i]);
            let h = f32::from(values[8 + count + i]);
            let x = f32::from(values[8 + 2 * count + i] as i16);
            let y = f32::from(values[8 + 3 * count + i] as i16);
            let left = ((frame_w / 2.0 + x - w / 2.0) / frame_w).clamp(0.0, 1.0);
            let top = ((frame_h / 2.0 - y - h / 2.0) / frame_h).clamp(0.0, 1.0);
            let right = ((frame_w / 2.0 + x + w / 2.0) / frame_w).clamp(0.0, 1.0);
            let bottom = ((frame_h / 2.0 - y + h / 2.0) / frame_h).clamp(0.0, 1.0);
            (right > left && bottom > top).then_some([left, top, right - left, bottom - top])
        })
        .collect()
}

/// An area of the sensor's frame as it lies in the photo turned upright by
/// its EXIF `orientation` (the turns `derive::apply_orientation` makes).
pub fn oriented(area: Area, orientation: u16) -> Area {
    let [l, t, w, h] = area;
    match orientation {
        2 => [1.0 - l - w, t, w, h],
        3 => [1.0 - l - w, 1.0 - t - h, w, h],
        4 => [l, 1.0 - t - h, w, h],
        5 => [t, l, h, w],
        6 => [1.0 - t - h, l, h, w],
        7 => [1.0 - t - h, 1.0 - l - w, h, w],
        8 => [t, 1.0 - l - w, h, w],
        _ => area,
    }
}

/// The points in focus of the photo at `path`, turned upright.
pub fn in_focus_upright(path: &Path, orientation: u16) -> Vec<Area> {
    in_focus(path)
        .into_iter()
        .map(|area| oriented(area, orientation))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A little-endian EXIF block (TIFF) with a Make and a Canon maker note
    /// holding `af` as `AFInfo2`.
    fn exif_with(make: &str, af: &[u16]) -> Vec<u8> {
        let mut b: Vec<u8> = b"II*\0".to_vec();
        b.extend(8u32.to_le_bytes());
        let entry = |b: &mut Vec<u8>, tag: u16, kind: u16, count: u32, value: u32| {
            b.extend(tag.to_le_bytes());
            b.extend(kind.to_le_bytes());
            b.extend(count.to_le_bytes());
            b.extend(value.to_le_bytes());
        };
        // IFD0 at 8: Make, ExifIFD pointer.
        let make_bytes: Vec<u8> = make.bytes().chain([0]).collect();
        let ifd0_end = 8 + 2 + 2 * 12 + 4;
        let make_at = ifd0_end;
        let exif_at = make_at + make_bytes.len() as u32;
        b.extend(2u16.to_le_bytes());
        entry(&mut b, 0x010F, 2, make_bytes.len() as u32, make_at);
        entry(&mut b, 0x8769, 4, 1, exif_at);
        b.extend(0u32.to_le_bytes());
        b.extend(&make_bytes);
        // Exif IFD: MakerNote.
        let note_at = exif_at + 2 + 12 + 4;
        let note_len = 2 + 12 + 4 + 2 * af.len() as u32;
        b.extend(1u16.to_le_bytes());
        entry(&mut b, 0x927C, 7, note_len, note_at);
        b.extend(0u32.to_le_bytes());
        // Maker note: one entry, AFInfo2, its values right after.
        let values_at = note_at + 2 + 12 + 4;
        b.extend(1u16.to_le_bytes());
        entry(&mut b, AF_INFO2, SHORT, af.len() as u32, values_at);
        b.extend(0u32.to_le_bytes());
        for value in af {
            b.extend(value.to_le_bytes());
        }
        b
    }

    /// Two points on a 1000 × 600 frame: one 100 × 100 to the right of and
    /// above the centre (in focus), one at the centre (not).
    fn two_points() -> Vec<u16> {
        let mut af = vec![0, 2, 2, 2, 1000, 600, 1000, 600];
        af.extend([100, 100]); // widths
        af.extend([100, 100]); // heights
        af.extend([200u16, 0]); // x
        af.extend([100u16, 0]); // y, up
        af.push(0b01); // in focus: point 0
        af.push(0b11); // selected
        af
    }

    #[test]
    fn reads_the_points_a_canon_reports_in_focus() {
        let exif = Reader::new()
            .read_raw(exif_with("Canon", &two_points()))
            .unwrap();
        let areas = in_focus_of(&exif);
        assert_eq!(areas.len(), 1);
        let [l, t, w, h] = areas[0];
        assert!(
            (l - 0.65).abs() < 1e-6 && (t - 0.25).abs() < 1e-6,
            "{areas:?}"
        );
        assert!((w - 0.1).abs() < 1e-6 && (h - 1.0 / 6.0).abs() < 1e-6);
    }

    #[test]
    fn negative_offsets_are_left_of_and_below_the_centre() {
        let mut af = two_points();
        af[12] = (-200i16) as u16;
        af[14] = (-100i16) as u16;
        let exif = Reader::new().read_raw(exif_with("Canon", &af)).unwrap();
        let [l, t, ..] = in_focus_of(&exif)[0];
        assert!((l - 0.25).abs() < 1e-6 && (t - (0.5 + 100.0 / 600.0 - 50.0 / 600.0)).abs() < 1e-6);
    }

    #[test]
    fn other_makers_and_points_past_the_valid_ones_give_nothing() {
        let exif = Reader::new()
            .read_raw(exif_with("NIKON", &two_points()))
            .unwrap();
        assert!(in_focus_of(&exif).is_empty());
        let mut af = two_points();
        af[3] = 0;
        let exif = Reader::new().read_raw(exif_with("Canon", &af)).unwrap();
        assert!(in_focus_of(&exif).is_empty());
    }

    #[test]
    fn a_photo_without_exif_has_no_points() {
        assert!(in_focus(Path::new("no such file.jpg")).is_empty());
    }

    #[test]
    fn areas_turn_with_the_photo() {
        let area = [0.1, 0.2, 0.3, 0.4];
        assert_eq!(oriented(area, 1), area);
        // Turned a quarter clockwise: the top-left corner goes top-right.
        let [l, t, w, h] = oriented(area, 6);
        assert!((l - 0.4).abs() < 1e-6 && (t - 0.1).abs() < 1e-6 && w == 0.4 && h == 0.3);
        let [l, t, ..] = oriented(area, 8);
        assert!((l - 0.2).abs() < 1e-6 && (t - 0.6).abs() < 1e-6);
        let [l, t, ..] = oriented(area, 3);
        assert!((l - 0.6).abs() < 1e-6 && (t - 0.4).abs() < 1e-6);
    }
}
