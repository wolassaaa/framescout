//! What the app's library says has been done, so the trial's numbers come
//! from the record rather than from memory.
//!
//! `cargo run --release -p framescout-core --example usage_report --
//!   [library.sqlite or its folder] [--expect-at-least N]`
//!
//! Reads the library read-only (`shared/read_library.rs`; first it says
//! which library it is reading), and the photo drive only to see whether
//! files are there and how much each holding folder holds. Writes nothing.
//!
//! Per shoot: photos kept, rejected and unflagged; rejected photos that also
//! have stars or a colour (should be none); the time spent marking, from the
//! times photos were marked with pauses over five minutes left out (only a
//! photo's latest mark is recorded, so this is a lower bound); each finishing
//! run with the files and bytes it moved, by where they are now; and files
//! back at their place although the library has them as moved (dragged back
//! by hand). Then the size of every `确定删除` folder the runs moved to.

#[path = "shared/read_library.rs"]
mod read_library;

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result};
use framescout_core::holding::HOLDING_DIR;
use framescout_core::recycle::plain_path;
use rusqlite::{params, Connection};

use read_library::{check_count, describe, library_path, open_read_only, take_option, utc_seconds};

/// A pause longer than this between two marks is time away, not culling.
const PAUSE_SECONDS: i64 = 5 * 60;
/// Paths listed of the files dragged back by hand, per shoot.
const LISTED: usize = 5;

/// Seconds spent marking: the gaps between consecutive marks, leaving out
/// pauses longer than `pause`.
fn marking_seconds(times: &[i64], pause: i64) -> i64 {
    let mut times = times.to_vec();
    times.sort_unstable();
    times
        .windows(2)
        .map(|two| two[1] - two[0])
        .filter(|gap| *gap <= pause)
        .sum()
}

fn duration(seconds: i64) -> String {
    format!("{} h {:02} min", seconds / 3_600, seconds % 3_600 / 60)
}

fn gigabytes(bytes: i64) -> String {
    format!("{:.2} GB", bytes as f64 / 1e9)
}

/// The holding folder a file moved to lies in: the path up to and
/// including `确定删除`. `None` for a file in the Recycle Bin.
fn holding_folder_of(moved_to: &Path) -> Option<PathBuf> {
    let mut folder = PathBuf::new();
    for part in plain_path(moved_to).components() {
        folder.push(part);
        if part == Component::Normal(OsStr::new(HOLDING_DIR)) {
            return Some(folder);
        }
    }
    None
}

/// The files in `folder` and their bytes; `None` when it is not there.
fn folder_size(folder: &Path) -> Option<(u64, u64)> {
    if !folder.is_dir() {
        return None;
    }
    let (mut files, mut bytes) = (0, 0);
    for entry in walkdir::WalkDir::new(folder).into_iter().flatten() {
        if entry.file_type().is_file() {
            files += 1;
            bytes += entry.metadata().map_or(0, |metadata| metadata.len());
        }
    }
    Some((files, bytes))
}

/// What a `finish_files.state` means, for a run to `destination`.
fn state_name(state: i64, destination: &str) -> &'static str {
    match (state, destination) {
        (0, "holding") => "in the holding folder",
        (0, _) => "in the Recycle Bin",
        (1, _) => "back in place (undone)",
        (2, _) => "gone from where they were moved (emptied)",
        _ => "written down before the move, not settled",
    }
}

/// The whole report as text.
fn report(connection: &Connection) -> Result<String> {
    let mut text = String::new();
    let mut holding_folders: BTreeMap<String, PathBuf> = BTreeMap::new();
    let shoots: Vec<(String, String, String)> = connection
        .prepare("SELECT id, name, root FROM shoots ORDER BY name")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (id, name, root) in &shoots {
        let (photos, kept, rejected, moved, unflagged, rated_rejects): (
            i64,
            i64,
            i64,
            i64,
            i64,
            i64,
        ) = connection.query_row(
            "SELECT COUNT(*), COALESCE(SUM(flag = 1), 0), COALESCE(SUM(flag = -1), 0),
                    COALESCE(SUM(flag = -1 AND recycled_batch IS NOT NULL), 0),
                    COALESCE(SUM(flag = 0), 0),
                    COALESCE(SUM(flag = -1 AND (rating > 0 OR color IS NOT NULL)), 0)
             FROM photos WHERE shoot_id = ?1",
            params![id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            },
        )?;
        let _ = writeln!(text, "\nshoot {name} ({root})");
        let _ = writeln!(
            text,
            "  photos {photos}: kept {kept}, rejected {rejected} (moved {moved}), unflagged {unflagged}"
        );
        let _ = writeln!(
            text,
            "  rejected but rated or coloured: {rated_rejects} (must be 0)"
        );
        let times: Vec<i64> = connection
            .prepare("SELECT marked_at FROM photos WHERE shoot_id = ?1 AND marked_at IS NOT NULL")?
            .query_map(params![id], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        if let (Some(first), Some(last)) = (times.iter().min(), times.iter().max()) {
            let _ = writeln!(
                text,
                "  marking time: {} over {} marked photos, {} to {} (pauses over {} min left out)",
                duration(marking_seconds(&times, PAUSE_SECONDS)),
                times.len(),
                utc_seconds(*first),
                utc_seconds(*last),
                PAUSE_SECONDS / 60
            );
        }

        let runs: Vec<(String, i64, String, Option<i64>)> = connection
            .prepare(
                "SELECT id, created_at, destination, undone_at FROM finish_batches
                 WHERE shoot_id = ?1 ORDER BY created_at, rowid",
            )?
            .query_map(params![id], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        for (batch, created, destination, undone) in &runs {
            let _ = writeln!(
                text,
                "  finishing run {} to {destination}{}",
                utc_seconds(*created),
                undone.map_or_else(String::new, |at| format!(", undone {}", utc_seconds(at)))
            );
            let states: Vec<(i64, i64, i64)> = connection
                .prepare(
                    "SELECT state, COUNT(*), COALESCE(SUM(size), 0) FROM finish_files
                     WHERE batch_id = ?1 GROUP BY state ORDER BY state",
                )?
                .query_map(params![batch], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                })?
                .collect::<rusqlite::Result<_>>()?;
            for (state, files, bytes) in states {
                let _ = writeln!(
                    text,
                    "    {files} files, {}: {}",
                    gigabytes(bytes),
                    state_name(state, destination)
                );
            }
        }

        // Moved files whose place has a file again and whose moved copy is
        // gone: the person brought them back without undo.
        let away: Vec<(String, String)> = connection
            .prepare(
                "SELECT f.original_path, f.bin_path FROM finish_files f
                 JOIN finish_batches b ON b.id = f.batch_id
                 WHERE b.shoot_id = ?1 AND f.state = 0",
            )?
            .query_map(params![id], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut by_hand = Vec::new();
        for (original, moved_to) in &away {
            if let Some(folder) = holding_folder_of(Path::new(moved_to)) {
                holding_folders
                    .entry(folder.to_string_lossy().to_lowercase())
                    .or_insert(folder);
            }
            if Path::new(original).exists() && !Path::new(moved_to).exists() {
                by_hand.push(original);
            }
        }
        if !away.is_empty() {
            let _ = writeln!(
                text,
                "  back at their place by hand: {} of {} moved files",
                by_hand.len(),
                away.len()
            );
            for original in by_hand.iter().take(LISTED) {
                let _ = writeln!(text, "    {original}");
            }
        }
    }

    // Folders that moves of every state went to, emptied ones included.
    let every: Vec<String> = connection
        .prepare(
            "SELECT DISTINCT f.bin_path FROM finish_files f
             JOIN finish_batches b ON b.id = f.batch_id WHERE b.destination = 'holding'",
        )?
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for moved_to in &every {
        if let Some(folder) = holding_folder_of(Path::new(moved_to)) {
            holding_folders
                .entry(folder.to_string_lossy().to_lowercase())
                .or_insert(folder);
        }
    }
    let _ = writeln!(text, "\nholding folders:");
    if holding_folders.is_empty() {
        let _ = writeln!(text, "  none yet: no run has moved to one");
    }
    for folder in holding_folders.values() {
        match folder_size(folder) {
            Some((files, bytes)) => {
                let _ = writeln!(
                    text,
                    "  {}: {files} files, {} now",
                    folder.display(),
                    gigabytes(bytes as i64)
                );
            }
            None => {
                let _ = writeln!(
                    text,
                    "  {}: not there (emptied, or its drive is not connected)",
                    folder.display()
                );
            }
        }
    }
    Ok(text)
}

fn main() -> Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let expected = take_option(&mut args, "--expect-at-least")
        .map(|value| value.parse::<u64>())
        .transpose()
        .context("--expect-at-least takes a number of photos")?;
    let path = library_path(args.first().map(String::as_str))?;

    let connection = open_read_only(&path)?;
    let (description, photos) = describe(&connection, &path)?;
    print!("{description}");
    check_count(photos, expected)?;
    print!("{}", report(&connection)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use framescout_core::recycle::{DriveKind, Volume};
    use framescout_core::{
        Destination, FinishOptions, HoldingFolder, LabelNames, Library, MarkUpdate,
    };
    use image::{Rgb, RgbImage};

    #[test]
    fn marking_time_leaves_out_long_pauses() {
        assert_eq!(marking_seconds(&[100, 0, 10, 1_000, 1_030], 300), 130);
        assert_eq!(marking_seconds(&[5], 300), 0);
        assert_eq!(marking_seconds(&[], 300), 0);
    }

    #[test]
    fn the_holding_folder_is_found_in_a_moved_file_path() {
        assert_eq!(
            holding_folder_of(Path::new(r"G:\确定删除\f1\3.15\A.JPG")),
            Some(PathBuf::from(r"G:\确定删除"))
        );
        assert_eq!(
            holding_folder_of(Path::new(r"C:\$Recycle.Bin\S-1\$RAB.JPG")),
            None
        );
    }

    #[test]
    fn a_library_after_one_finishing_run_is_reported_as_it_is() {
        let photos = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(photos.path()).unwrap();
        for name in ["A", "B", "C", "D"] {
            RgbImage::from_pixel(64, 48, Rgb([40, 90, 200]))
                .save(root.join(format!("{name}.JPG")))
                .unwrap();
        }
        let library = Library::open(data.path()).unwrap();
        let shoot = library.import_folder(&root).unwrap();
        let ids: Vec<String> = library
            .photos(&shoot.id)
            .unwrap()
            .into_iter()
            .map(|photo| photo.id)
            .collect();
        let mark = |id: &String, flag: i8, rating: u8| MarkUpdate {
            photo_id: id.clone(),
            flag,
            rating,
            color: None,
        };
        // A kept, B and C rejected (C with stars, by mistake), D unflagged.
        library
            .apply_marks(&[
                mark(&ids[0], 1, 0),
                mark(&ids[1], -1, 0),
                mark(&ids[2], -1, 2),
            ])
            .unwrap();
        let holding = HoldingFolder::on(Volume {
            root: root.clone(),
            kind: DriveKind::Fixed,
            bin_disabled: false,
            bin_capacity: None,
            bin_used: 0,
        });
        let options = FinishOptions {
            recycle: true,
            write_sidecars: false,
            label_names: LabelNames::Chinese,
            destination: Destination::Holding,
        };
        let moved = library.finish(&shoot.id, &options, &holding).unwrap();
        assert_eq!(moved.recycled_files, 2, "{moved:?}");
        // C is dragged back from the holding folder by hand.
        std::fs::rename(root.join(HOLDING_DIR).join("C.JPG"), root.join("C.JPG")).unwrap();
        drop(library);
        let before: Vec<(PathBuf, u64)> = walkdir::WalkDir::new(&root)
            .into_iter()
            .flatten()
            .map(|entry| (entry.path().to_path_buf(), entry.metadata().unwrap().len()))
            .collect();

        let connection = open_read_only(&data.path().join("library.sqlite")).unwrap();
        let text = report(&connection).unwrap();

        assert!(
            text.contains("photos 4: kept 1, rejected 2 (moved 2), unflagged 1"),
            "{text}"
        );
        assert!(text.contains("rejected but rated or coloured: 1"), "{text}");
        assert!(
            text.contains("2 files, 0.00 GB: in the holding folder"),
            "{text}"
        );
        assert!(
            text.contains("back at their place by hand: 1 of 2"),
            "{text}"
        );
        assert!(
            text.contains(&format!(
                "{}: 1 files",
                plain_path(&root.join(HOLDING_DIR)).display()
            )),
            "{text}"
        );
        assert!(
            text.contains("marking time: 0 h 00 min over 3 marked photos"),
            "{text}"
        );
        // Nothing was written: the photo folder is as it was.
        let after: Vec<(PathBuf, u64)> = walkdir::WalkDir::new(&root)
            .into_iter()
            .flatten()
            .map(|entry| (entry.path().to_path_buf(), entry.metadata().unwrap().len()))
            .collect();
        assert_eq!(after, before);
    }
}
