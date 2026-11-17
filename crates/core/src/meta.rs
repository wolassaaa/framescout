//! Camera metadata read from the JPEG's EXIF block. Every field is optional:
//! a photo with broken or missing EXIF is still imported.

use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use exif::{In, Reader, Tag, Value};
use serde::Serialize;

#[derive(Debug, Default, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhotoMeta {
    /// `YYYY-MM-DDTHH:MM:SS[.sss]`, camera local time; sortable as text.
    pub captured_at: Option<String>,
    pub camera: Option<String>,
    pub lens: Option<String>,
    pub focal_length: Option<f64>,
    /// Seconds.
    pub exposure_time: Option<f64>,
    pub aperture: Option<f64>,
    pub iso: Option<u32>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// EXIF orientation 1–8; 1 when absent.
    pub orientation: u16,
}

pub fn read_meta(path: &Path) -> PhotoMeta {
    let fallback = PhotoMeta {
        orientation: 1,
        ..PhotoMeta::default()
    };
    let Ok(file) = File::open(path) else {
        return fallback;
    };
    let Ok(exif) = Reader::new().read_from_container(&mut BufReader::new(file)) else {
        return fallback;
    };
    let field = |tag| exif.get_field(tag, In::PRIMARY);
    let text = |tag| field(tag).and_then(|field| ascii(&field.value));
    let rational = |tag| field(tag).and_then(|field| first_rational(&field.value));
    let uint = |tag| field(tag).and_then(|field| field.value.get_uint(0));

    let captured_at = text(Tag::DateTimeOriginal)
        .or_else(|| text(Tag::DateTime))
        .and_then(|value| exif_datetime(&value, text(Tag::SubSecTimeOriginal).as_deref()));

    PhotoMeta {
        captured_at,
        camera: camera_name(text(Tag::Make), text(Tag::Model)),
        lens: text(Tag::LensModel),
        focal_length: rational(Tag::FocalLength),
        exposure_time: rational(Tag::ExposureTime),
        aperture: rational(Tag::FNumber),
        iso: uint(Tag::PhotographicSensitivity),
        width: uint(Tag::PixelXDimension),
        height: uint(Tag::PixelYDimension),
        orientation: uint(Tag::Orientation)
            .and_then(|value| u16::try_from(value).ok())
            .filter(|value| (1..=8).contains(value))
            .unwrap_or(1),
    }
}

fn ascii(value: &Value) -> Option<String> {
    let Value::Ascii(parts) = value else {
        return None;
    };
    let text = parts.first().map(|bytes| {
        String::from_utf8_lossy(bytes)
            .trim_matches(char::from(0))
            .trim()
            .to_string()
    })?;
    (!text.is_empty()).then_some(text)
}

fn first_rational(value: &Value) -> Option<f64> {
    match value {
        Value::Rational(values) => values.first().map(|value| value.to_f64()),
        Value::SRational(values) => values.first().map(|value| value.to_f64()),
        _ => None,
    }
    .filter(|value| value.is_finite() && *value > 0.0)
}

/// "Canon" + "Canon EOS 5D Mark IV" → "Canon EOS 5D Mark IV".
fn camera_name(make: Option<String>, model: Option<String>) -> Option<String> {
    match (make, model) {
        (Some(make), Some(model)) => {
            let first_word = make
                .split_whitespace()
                .next()
                .unwrap_or(&make)
                .to_lowercase();
            if model.to_lowercase().starts_with(&first_word) {
                Some(model)
            } else {
                Some(format!("{make} {model}"))
            }
        }
        (make, model) => model.or(make),
    }
}

/// "2026:11:16 14:03:22" (+ sub-seconds "45") → "2026-11-16T14:03:22.45".
fn exif_datetime(value: &str, subsec: Option<&str>) -> Option<String> {
    let bytes = value.as_bytes();
    if bytes.len() < 19 || !value.is_char_boundary(19) {
        return None;
    }
    let digits_ok = [0, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15, 17, 18]
        .iter()
        .all(|&index| bytes[index].is_ascii_digit());
    if !digits_ok || &value[0..4] == "0000" {
        return None;
    }
    let mut out = format!(
        "{}-{}-{}T{}",
        &value[0..4],
        &value[5..7],
        &value[8..10],
        &value[11..19]
    );
    if let Some(subsec) = subsec
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
    {
        out.push('.');
        out.push_str(subsec);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_exif_datetimes() {
        assert_eq!(
            exif_datetime("2026:11:16 14:03:22", Some("45")).as_deref(),
            Some("2026-11-16T14:03:22.45")
        );
        assert_eq!(
            exif_datetime("2026:11:16 14:03:22", None).as_deref(),
            Some("2026-11-16T14:03:22")
        );
        assert_eq!(exif_datetime("0000:00:00 00:00:00", None), None);
        assert_eq!(exif_datetime("garbage", None), None);
    }

    #[test]
    fn avoids_repeating_the_maker_in_the_camera_name() {
        assert_eq!(
            camera_name(Some("Canon".into()), Some("Canon EOS 7D Mark II".into())).as_deref(),
            Some("Canon EOS 7D Mark II")
        );
        assert_eq!(
            camera_name(Some("SONY".into()), Some("ILCE-7M4".into())).as_deref(),
            Some("SONY ILCE-7M4")
        );
        assert_eq!(
            camera_name(Some("NIKON CORPORATION".into()), Some("NIKON Z 9".into())).as_deref(),
            Some("NIKON Z 9")
        );
    }

    #[test]
    fn missing_exif_still_returns_upright_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.jpg");
        std::fs::write(&path, b"not a jpeg").unwrap();
        let meta = read_meta(&path);
        assert_eq!(meta.orientation, 1);
        assert_eq!(meta.captured_at, None);
    }
}
