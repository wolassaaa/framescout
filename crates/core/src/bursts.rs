//! Burst grouping: consecutive frames from the same camera taken within a
//! short gap of each other form one burst. Grouping is derived from capture
//! time on every load, so it never needs storing or migrating.

use crate::library::Photo;

/// Frames closer together than this belong to the same burst. High-speed
/// bursts run at 10–40 frames per second; a pause of a second or more is the
/// photographer re-framing, so it starts a new group.
pub const BURST_GAP_SECONDS: f64 = 1.0;

/// Assigns `burst` (group index, in order) and `burst_size` to photos that
/// are already sorted by capture time. Photos without a capture time are
/// each a group of one.
pub fn assign_bursts(photos: &mut [Photo]) {
    let frames: Vec<(Option<&str>, Option<&str>)> = photos
        .iter()
        .map(|photo| {
            (
                photo.meta.captured_at.as_deref(),
                photo.meta.camera.as_deref(),
            )
        })
        .collect();
    let numbers = burst_numbers(&frames);
    for (photo, (burst, size)) in photos.iter_mut().zip(numbers) {
        photo.burst = burst;
        photo.burst_size = size;
    }
}

/// The burst (group index, in order) and the burst's size of each frame,
/// given as its capture time and camera, for frames already sorted by
/// capture time: what [`assign_bursts`] gives photos, for code that reads
/// the library without them.
pub fn burst_numbers(frames: &[(Option<&str>, Option<&str>)]) -> Vec<(u32, u32)> {
    let times: Vec<Option<f64>> = frames
        .iter()
        .map(|(captured_at, _)| captured_at.and_then(capture_seconds))
        .collect();
    let mut group = 0u32;
    let mut numbers = Vec::with_capacity(frames.len());
    let mut starts = vec![0usize];
    for index in 0..frames.len() {
        if index > 0 {
            let joined = match (times[index - 1], times[index]) {
                (Some(previous), Some(current)) => {
                    let gap = current - previous;
                    (0.0..=BURST_GAP_SECONDS).contains(&gap)
                        && frames[index - 1].1 == frames[index].1
                }
                _ => false,
            };
            if !joined {
                group += 1;
                starts.push(index);
            }
        }
        numbers.push((group, 1));
    }
    starts.push(frames.len());
    for window in starts.windows(2) {
        let size = (window[1] - window[0]) as u32;
        for number in &mut numbers[window[0]..window[1]] {
            number.1 = size;
        }
    }
    numbers
}

/// `YYYY-MM-DDTHH:MM:SS[.fraction]` → seconds since 1970-01-01 (the zone does
/// not matter, only differences are used).
pub fn capture_seconds(text: &str) -> Option<f64> {
    let bytes = text.as_bytes();
    if bytes.len() < 19 || bytes[4] != b'-' || bytes[7] != b'-' || bytes[10] != b'T' {
        return None;
    }
    let number = |range: std::ops::Range<usize>| text.get(range)?.parse::<i64>().ok();
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let fraction = match text.get(19..) {
        Some(rest) if rest.starts_with('.') => format!("0{rest}").parse::<f64>().ok()?,
        _ => 0.0,
    };
    let days = days_from_civil(year, month, day);
    Some((days * 86_400 + hour * 3_600 + minute * 60 + second) as f64 + fraction)
}

/// Howard Hinnant's days-from-civil algorithm.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month_index = (month + 9) % 12;
    let day_of_year = (153 * month_index + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meta::PhotoMeta;

    fn photo(captured_at: Option<&str>, camera: &str) -> Photo {
        Photo {
            id: String::new(),
            shoot_id: String::new(),
            file_name: String::new(),
            jpeg_path: String::new(),
            raw_path: None,
            file_size: 0,
            thumb_path: String::new(),
            preview_path: String::new(),
            thumb_ready: false,
            flag: 0,
            rating: 0,
            color: None,
            burst: 0,
            burst_size: 0,
            score: None,
            subject: None,
            meta: PhotoMeta {
                captured_at: captured_at.map(str::to_string),
                camera: Some(camera.to_string()),
                orientation: 1,
                ..PhotoMeta::default()
            },
        }
    }

    #[test]
    fn parses_capture_times() {
        assert_eq!(capture_seconds("1970-01-01T00:00:00"), Some(0.0));
        assert_eq!(capture_seconds("1970-01-02T00:00:01.5"), Some(86_401.5));
        let leap = capture_seconds("2024-03-01T00:00:00").unwrap()
            - capture_seconds("2024-02-28T00:00:00").unwrap();
        assert_eq!(leap, 2.0 * 86_400.0);
        assert_eq!(capture_seconds("not a date"), None);
        assert_eq!(capture_seconds("2024-13-01T00:00:00"), None);
    }

    #[test]
    fn groups_close_frames_from_the_same_camera() {
        let mut photos = vec![
            photo(Some("2026-03-13T14:00:00.10"), "R5"),
            photo(Some("2026-03-13T14:00:00.13"), "R5"),
            photo(Some("2026-03-13T14:00:00.90"), "R5"),
            // A pause: new burst.
            photo(Some("2026-03-13T14:00:05.00"), "R5"),
            // Same instant, other camera: new burst.
            photo(Some("2026-03-13T14:00:05.03"), "R6"),
            photo(None, "R6"),
            photo(None, "R6"),
        ];
        assign_bursts(&mut photos);
        let groups: Vec<(u32, u32)> = photos.iter().map(|p| (p.burst, p.burst_size)).collect();
        assert_eq!(
            groups,
            vec![(0, 3), (0, 3), (0, 3), (1, 1), (2, 1), (3, 1), (4, 1)]
        );
    }

    #[test]
    fn frames_read_without_photos_group_the_same_way() {
        let frames = [
            (Some("2026-03-13T14:00:00.10"), Some("R5")),
            (Some("2026-03-13T14:00:00.50"), Some("R5")),
            (Some("2026-03-13T14:00:03.00"), Some("R5")),
            (None, Some("R5")),
        ];
        assert_eq!(burst_numbers(&frames), [(0, 2), (0, 2), (1, 1), (2, 1)]);
        assert!(burst_numbers(&[]).is_empty());
    }
}
