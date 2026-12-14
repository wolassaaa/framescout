//! Opening the app's library to read it, for the examples that report on
//! it (`audit_holding`, `usage_report`). Included by path: this folder has
//! no `main.rs`, so Cargo does not take it for an example of its own.
//!
//! Read-only twice over: the file is opened read-only and the connection
//! is set to `query_only`, so no statement can write. Nothing the app does
//! on opening (migrations, settling moves) is run.
//!
//! Before anything else the library is described (path, size, time, photo
//! count): an agent on this machine may be shown a stale copy of
//! `%LOCALAPPDATA%`, and `--expect-at-least N` stops on a library with
//! fewer photos than the person knows there are.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use rusqlite::{Connection, OpenFlags};

/// The library file named by `given` (the file, or the folder holding
/// it), or the app's own: `%LOCALAPPDATA%\com.framescout.app\library.sqlite`.
pub fn library_path(given: Option<&str>) -> Result<PathBuf> {
    let path = match given {
        Some(given) => PathBuf::from(given),
        None => PathBuf::from(std::env::var_os("LOCALAPPDATA").context("LOCALAPPDATA is not set")?)
            .join("com.framescout.app"),
    };
    Ok(if path.is_dir() {
        path.join("library.sqlite")
    } else {
        path
    })
}

/// The library at `path`, opened so that nothing can be written.
pub fn open_read_only(path: &Path) -> Result<Connection> {
    if !path.is_file() {
        bail!("no library at {}", path.display());
    }
    let connection = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .with_context(|| format!("open {} read-only", path.display()))?;
    connection.pragma_update(None, "query_only", "ON")?;
    Ok(connection)
}

/// What the library at `path` is: printed first, so the person can tell it
/// is the library they mean.
pub fn describe(connection: &Connection, path: &Path) -> Result<(String, u64)> {
    let photos: u64 = connection.query_row("SELECT COUNT(*) FROM photos", [], |row| row.get(0))?;
    let mut text = format!("library: {}\n", path.display());
    let metadata = std::fs::metadata(path)?;
    text += &format!(
        "size: {:.1} MB, modified {}\n",
        metadata.len() as f64 / 1e6,
        metadata.modified().map_or_else(|_| "?".into(), utc)
    );
    // Recent changes may still be in the write-ahead log, not the file.
    let log = PathBuf::from(format!("{}-wal", path.display()));
    if let Ok(metadata) = std::fs::metadata(&log) {
        text += &format!(
            "write-ahead log: {:.1} MB, modified {}\n",
            metadata.len() as f64 / 1e6,
            metadata.modified().map_or_else(|_| "?".into(), utc)
        );
    }
    text += &format!("photos: {photos}\n");
    Ok((text, photos))
}

/// Stops unless the library holds at least `expected` photos.
pub fn check_count(photos: u64, expected: Option<u64>) -> Result<()> {
    match expected {
        Some(expected) if photos < expected => bail!(
            "the library holds {photos} photos, fewer than the {expected} expected: \
             this may be a stale copy, not the app's library; nothing was read further"
        ),
        _ => Ok(()),
    }
}

/// The value after `--name` among `args`, and `args` without the pair.
pub fn take_option(args: &mut Vec<String>, name: &str) -> Option<String> {
    let at = args.iter().position(|arg| arg == name)?;
    args.remove(at);
    (at < args.len()).then(|| args.remove(at))
}

/// `time` as `YYYY-MM-DD HH:MM:SS UTC`.
pub fn utc(time: SystemTime) -> String {
    let seconds = time
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs() as i64);
    utc_seconds(seconds)
}

/// Unix `seconds` as `YYYY-MM-DD HH:MM:SS UTC` (Howard Hinnant's
/// civil-from-days algorithm).
pub fn utc_seconds(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    let of_day = seconds.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02} UTC",
        of_day / 3_600,
        of_day % 3_600 / 60,
        of_day % 60
    )
}
