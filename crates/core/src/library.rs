//! The photo library: one SQLite file plus a cache of derived images, both in
//! the app's data directory. Nothing is ever written next to the photos.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, Context, Result};
use rayon::prelude::*;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::analyze::{self, Frame, Score, MEASURE_VERSION, MOTORSPORT};
use crate::bursts::assign_bursts;
use crate::derive::{self, DerivedKind};
use crate::meta::{read_meta, PhotoMeta};
use crate::scan::{scan_folder, ScannedPhoto};

const MIGRATIONS: &[&str] = &[
    r#"
CREATE TABLE shoots (
    id            TEXT PRIMARY KEY,
    root          TEXT NOT NULL UNIQUE,
    name          TEXT NOT NULL,
    imported_at   INTEGER NOT NULL,
    raw_only      INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE photos (
    id            TEXT PRIMARY KEY,
    shoot_id      TEXT NOT NULL REFERENCES shoots(id) ON DELETE CASCADE,
    jpeg_path     TEXT NOT NULL,
    raw_path      TEXT,
    file_size     INTEGER NOT NULL,
    modified_at   INTEGER NOT NULL,
    derive_key    TEXT NOT NULL,
    captured_at   TEXT,
    camera        TEXT,
    lens          TEXT,
    focal_length  REAL,
    exposure_time REAL,
    aperture      REAL,
    iso           INTEGER,
    width         INTEGER,
    height        INTEGER,
    orientation   INTEGER NOT NULL DEFAULT 1
);
CREATE INDEX photos_by_shoot ON photos(shoot_id, captured_at, jpeg_path);
"#,
    // Culling decisions. They live with the photo id (its path), so they
    // survive re-import and restarts.
    r#"
ALTER TABLE photos ADD COLUMN flag INTEGER NOT NULL DEFAULT 0;
ALTER TABLE photos ADD COLUMN rating INTEGER NOT NULL DEFAULT 0;
ALTER TABLE photos ADD COLUMN color TEXT;
ALTER TABLE photos ADD COLUMN marked_at INTEGER;
"#,
    // Finishing a shoot. A photo whose files are in the Recycle Bin keeps its
    // row (and its decisions) and is hidden until it is restored. Each batch
    // records what it moved and what it wrote, so it can be taken back.
    r#"
ALTER TABLE photos ADD COLUMN recycled_batch TEXT;
CREATE TABLE finish_batches (
    id            TEXT PRIMARY KEY,
    shoot_id      TEXT NOT NULL REFERENCES shoots(id) ON DELETE CASCADE,
    created_at    INTEGER NOT NULL,
    undone_at     INTEGER
);
CREATE TABLE finish_files (
    batch_id      TEXT NOT NULL REFERENCES finish_batches(id) ON DELETE CASCADE,
    photo_id      TEXT NOT NULL,
    original_path TEXT NOT NULL,
    bin_path      TEXT NOT NULL,
    size          INTEGER NOT NULL,
    -- 0 in the bin, 1 back in place, 2 no longer in the bin
    state         INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX finish_files_by_batch ON finish_files(batch_id);
CREATE TABLE finish_sidecars (
    batch_id      TEXT NOT NULL REFERENCES finish_batches(id) ON DELETE CASCADE,
    photo_id      TEXT NOT NULL,
    path          TEXT NOT NULL,
    -- copy of the sidecar as it was; NULL when FrameScout created it
    backup_path   TEXT,
    -- hash of the bytes FrameScout wrote
    written       TEXT NOT NULL,
    -- 0 as written, 1 taken back, 2 changed by another program since
    state         INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX finish_sidecars_by_batch ON finish_sidecars(batch_id);
"#,
    // Quick-pass measures, taken while the preview is made. They belong to
    // one version of the file (derive_key) and of the measures; verdicts are
    // worked out from them when photos load, so thresholds can change freely.
    r#"
CREATE TABLE measures (
    photo_id       TEXT PRIMARY KEY REFERENCES photos(id) ON DELETE CASCADE,
    derive_key     TEXT NOT NULL,
    version        INTEGER NOT NULL,
    peak           REAL NOT NULL,
    whole          REAL NOT NULL,
    shadow_clip    REAL NOT NULL,
    highlight_clip REAL NOT NULL
);
"#,
    // Sharpness in the weakest direction (measure version 2): tells a pan
    // that held the car from one that smeared it.
    r#"
ALTER TABLE measures ADD COLUMN crisp REAL NOT NULL DEFAULT 0;
"#,
];

/// Colour labels, matching Lightroom's names so they can be written to XMP.
pub const COLORS: &[&str] = &["red", "yellow", "green", "blue", "purple"];

/// The complete set of decisions for one photo. Updates are absolute, so the
/// interface can undo by sending the previous values back.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MarkUpdate {
    pub photo_id: String,
    /// -1 rejected, 0 unflagged, 1 kept.
    pub flag: i8,
    /// 0–5 stars.
    pub rating: u8,
    pub color: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Shoot {
    pub id: String,
    pub root: String,
    pub name: String,
    pub imported_at: i64,
    pub photo_count: u32,
    pub raw_count: u32,
    pub raw_only: u32,
    pub first_captured: Option<String>,
    pub last_captured: Option<String>,
    /// Thumbnail of the first photo, once it exists.
    pub cover_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Photo {
    pub id: String,
    pub shoot_id: String,
    pub file_name: String,
    pub jpeg_path: String,
    pub raw_path: Option<String>,
    pub file_size: u64,
    pub thumb_path: String,
    pub preview_path: String,
    pub thumb_ready: bool,
    pub flag: i8,
    pub rating: u8,
    pub color: Option<String>,
    /// Burst group index within the shoot, in capture order.
    pub burst: u32,
    pub burst_size: u32,
    /// The quick pass's sharpness and suggestion, once measured.
    pub score: Option<Score>,
    #[serde(flatten)]
    pub meta: PhotoMeta,
}

/// A photo made ready to show: its cached images and its score.
#[derive(Debug, Clone)]
pub struct Prepared {
    pub thumb: PathBuf,
    pub preview: PathBuf,
    pub score: Score,
}

pub struct Library {
    db: Mutex<Connection>,
    data_dir: PathBuf,
    cache_dir: PathBuf,
}

impl Library {
    pub fn open(data_dir: &Path) -> Result<Self> {
        fs::create_dir_all(data_dir).with_context(|| format!("create {}", data_dir.display()))?;
        let mut connection =
            Connection::open(data_dir.join("library.sqlite")).context("open library database")?;
        connection.pragma_update(None, "journal_mode", "WAL")?;
        connection.pragma_update(None, "foreign_keys", "ON")?;
        migrate(&mut connection)?;
        Ok(Self {
            db: Mutex::new(connection),
            data_dir: data_dir.to_path_buf(),
            cache_dir: data_dir.join("cache"),
        })
    }

    /// Where the library keeps its own files. Never a photo folder.
    pub(crate) fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub(crate) fn db(&self) -> std::sync::MutexGuard<'_, Connection> {
        // A panic while holding the lock leaves SQLite itself consistent.
        self.db
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Scans `root`, reads EXIF in parallel and records every JPEG (with its
    /// RAW partner, if any). Re-importing the same folder refreshes it.
    pub fn import_folder(&self, root: &Path) -> Result<Shoot> {
        let root = canonical_folder(root)?;
        let scan = scan_folder(&root);
        let shoot_id = self.record(&root, scan.photos, Some(scan.raw_only.len()))?;
        self.shoot(&shoot_id)?
            .context("shoot vanished after import")
    }

    /// Adds photos that have just landed in `root` (a card import in
    /// progress) to its shoot. Photos already on record keep their decisions
    /// and nothing is dropped; the import of the whole folder at the end of
    /// the copy settles the rest. The photos' paths must be under `root` as
    /// resolved by the file system, as the card import gives them.
    pub fn add_photos(&self, root: &Path, photos: Vec<ScannedPhoto>) -> Result<Shoot> {
        let root = canonical_folder(root)?;
        let shoot_id = self.record(&root, photos, None)?;
        self.shoot(&shoot_id)?
            .context("shoot vanished after import")
    }

    /// The id of the photo whose JPEG is at `jpeg` (a resolved path).
    pub fn photo_id(jpeg: &Path) -> String {
        path_key(jpeg)
    }

    /// Records `photos` in the shoot of `root`. With `raw_only` (a full scan),
    /// photos no longer in the folder drop out; without it, nothing is dropped.
    fn record(
        &self,
        root: &Path,
        photos: Vec<ScannedPhoto>,
        raw_only: Option<usize>,
    ) -> Result<String> {
        let records: Vec<(String, ScannedPhoto, u64, i64, PhotoMeta)> = photos
            .into_par_iter()
            .filter_map(|photo| {
                let metadata = fs::metadata(&photo.jpeg).ok()?;
                let modified = metadata
                    .modified()
                    .ok()
                    .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |duration| duration.as_secs() as i64);
                let meta = read_meta(&photo.jpeg);
                Some((path_key(&photo.jpeg), photo, metadata.len(), modified, meta))
            })
            .collect();

        let root_text = root.to_string_lossy().into_owned();
        let shoot_id = hash_hex(&root_text);
        let name = shoot_name(root).unwrap_or_else(|| root_text.clone());

        let mut db = self.db();
        let tx = db.transaction()?;
        tx.execute(
            "INSERT INTO shoots (id, root, name, imported_at, raw_only) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET imported_at = excluded.imported_at,
                raw_only = COALESCE(?6, raw_only)",
            params![
                shoot_id,
                root_text,
                name,
                unix_now(),
                raw_only.unwrap_or(0) as i64,
                raw_only.map(|count| count as i64)
            ],
        )?;
        if raw_only.is_some() {
            // Photos removed from the folder since the last import drop out;
            // everything else keeps its decisions. Photos FrameScout moved to
            // the Recycle Bin stay on record so that undo brings them back whole.
            let present: HashSet<&str> = records.iter().map(|record| record.0.as_str()).collect();
            let existing: Vec<String> = tx
                .prepare("SELECT id FROM photos WHERE shoot_id = ?1 AND recycled_batch IS NULL")?
                .query_map(params![shoot_id], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            let mut delete = tx.prepare("DELETE FROM photos WHERE id = ?1")?;
            for id in existing.iter().filter(|id| !present.contains(id.as_str())) {
                delete.execute(params![id])?;
            }
        }
        {
            // File facts are refreshed; flag, rating and colour are left alone.
            let mut insert = tx.prepare(
                "INSERT INTO photos (id, shoot_id, jpeg_path, raw_path, file_size, modified_at, derive_key,
                    captured_at, camera, lens, focal_length, exposure_time, aperture, iso, width, height, orientation)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
                 ON CONFLICT(id) DO UPDATE SET
                    shoot_id = excluded.shoot_id, jpeg_path = excluded.jpeg_path,
                    raw_path = excluded.raw_path, file_size = excluded.file_size,
                    modified_at = excluded.modified_at, derive_key = excluded.derive_key,
                    captured_at = excluded.captured_at, camera = excluded.camera,
                    lens = excluded.lens, focal_length = excluded.focal_length,
                    exposure_time = excluded.exposure_time, aperture = excluded.aperture,
                    iso = excluded.iso, width = excluded.width, height = excluded.height,
                    orientation = excluded.orientation, recycled_batch = NULL",
            )?;
            for (id, photo, size, modified, meta) in &records {
                let derive_key = hash_hex(&format!("{id}:{size}:{modified}"));
                insert.execute(params![
                    id,
                    shoot_id,
                    photo.jpeg.to_string_lossy(),
                    photo
                        .raw
                        .as_ref()
                        .map(|raw| raw.to_string_lossy().into_owned()),
                    *size as i64,
                    modified,
                    derive_key,
                    meta.captured_at,
                    meta.camera,
                    meta.lens,
                    meta.focal_length,
                    meta.exposure_time,
                    meta.aperture,
                    meta.iso,
                    meta.width,
                    meta.height,
                    meta.orientation,
                ])?;
            }
        }
        tx.commit()?;
        Ok(shoot_id)
    }

    pub fn shoots(&self) -> Result<Vec<Shoot>> {
        let db = self.db();
        let mut statement = db.prepare(&format!(
            "{SHOOT_SELECT} GROUP BY s.id ORDER BY s.imported_at DESC"
        ))?;
        let rows = statement.query_map([], shoot_from_row)?;
        let mut shoots: Vec<Shoot> = rows.collect::<rusqlite::Result<_>>()?;
        for shoot in &mut shoots {
            shoot.cover_path = self.cover(&db, &shoot.id)?;
        }
        Ok(shoots)
    }

    fn cover(&self, db: &Connection, shoot_id: &str) -> Result<Option<String>> {
        let key: Option<String> = db
            .query_row(
                "SELECT derive_key FROM photos WHERE shoot_id = ?1 AND recycled_batch IS NULL
                 ORDER BY captured_at IS NULL, captured_at, jpeg_path LIMIT 1",
                params![shoot_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(key
            .map(|key| self.derived_path(&key, DerivedKind::Thumb))
            .filter(|path| path.exists())
            .map(|path| path.to_string_lossy().into_owned()))
    }

    pub fn shoot(&self, id: &str) -> Result<Option<Shoot>> {
        let db = self.db();
        let shoot = db
            .query_row(
                &format!("{SHOOT_SELECT} WHERE s.id = ?1 GROUP BY s.id"),
                params![id],
                shoot_from_row,
            )
            .optional()?;
        match shoot {
            Some(mut shoot) => {
                shoot.cover_path = self.cover(&db, &shoot.id)?;
                Ok(Some(shoot))
            }
            None => Ok(None),
        }
    }

    /// Photos in capture order; files without a capture time sort by name at the end.
    pub fn photos(&self, shoot_id: &str) -> Result<Vec<Photo>> {
        let db = self.db();
        let mut statement = db.prepare(
            "SELECT photos.id, shoot_id, jpeg_path, raw_path, file_size, photos.derive_key, captured_at, camera, lens,
                    focal_length, exposure_time, aperture, iso, width, height, orientation,
                    flag, rating, color, m.peak, m.whole, m.shadow_clip, m.highlight_clip, m.crisp
             FROM photos
             LEFT JOIN measures m ON m.photo_id = photos.id
                AND m.derive_key = photos.derive_key AND m.version = ?2
             WHERE shoot_id = ?1 AND recycled_batch IS NULL
             ORDER BY captured_at IS NULL, captured_at, jpeg_path",
        )?;
        let rows = statement.query_map(params![shoot_id, MEASURE_VERSION], |row| {
            let jpeg_path: String = row.get(2)?;
            let derive_key: String = row.get(5)?;
            let exposure_time: Option<f64> = row.get(10)?;
            let frame = match row.get::<_, Option<f64>>(19)? {
                Some(peak) => Some(Frame {
                    peak,
                    whole: row.get(20)?,
                    shadow_clip: row.get(21)?,
                    highlight_clip: row.get(22)?,
                    crisp: row.get(23)?,
                }),
                None => None,
            };
            Ok((
                Photo {
                    id: row.get(0)?,
                    shoot_id: row.get(1)?,
                    file_name: Path::new(&jpeg_path)
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    jpeg_path,
                    raw_path: row.get(3)?,
                    file_size: row.get::<_, i64>(4)? as u64,
                    thumb_path: String::new(),
                    preview_path: String::new(),
                    thumb_ready: false,
                    flag: row.get(16)?,
                    rating: row.get(17)?,
                    color: row.get(18)?,
                    burst: 0,
                    burst_size: 1,
                    score: frame.map(|frame| Score::new(&frame, exposure_time, &MOTORSPORT)),
                    meta: PhotoMeta {
                        captured_at: row.get(6)?,
                        camera: row.get(7)?,
                        lens: row.get(8)?,
                        focal_length: row.get(9)?,
                        exposure_time,
                        aperture: row.get(11)?,
                        iso: row.get(12)?,
                        width: row.get(13)?,
                        height: row.get(14)?,
                        orientation: row.get(15)?,
                    },
                },
                derive_key,
            ))
        })?;
        let mut photos = Vec::new();
        for row in rows {
            let (mut photo, key) = row?;
            let thumb = self.derived_path(&key, DerivedKind::Thumb);
            photo.thumb_ready = thumb.exists();
            photo.thumb_path = thumb.to_string_lossy().into_owned();
            photo.preview_path = self
                .derived_path(&key, DerivedKind::Preview)
                .to_string_lossy()
                .into_owned();
            photos.push(photo);
        }
        assign_bursts(&mut photos);
        Ok(photos)
    }

    /// Stores decisions for several photos in one transaction: all or none.
    pub fn apply_marks(&self, updates: &[MarkUpdate]) -> Result<()> {
        for update in updates {
            if !(-1..=1).contains(&update.flag) {
                return Err(anyhow!("invalid flag {}", update.flag));
            }
            if update.rating > 5 {
                return Err(anyhow!("invalid rating {}", update.rating));
            }
            if let Some(color) = &update.color {
                if !COLORS.contains(&color.as_str()) {
                    return Err(anyhow!("invalid colour {color}"));
                }
            }
        }
        let now = unix_now();
        let mut db = self.db();
        let tx = db.transaction()?;
        {
            let mut statement = tx.prepare(
                "UPDATE photos SET flag = ?2, rating = ?3, color = ?4, marked_at = ?5 WHERE id = ?1",
            )?;
            for update in updates {
                let changed = statement.execute(params![
                    update.photo_id,
                    update.flag,
                    update.rating,
                    update.color,
                    now
                ])?;
                if changed == 0 {
                    return Err(anyhow!("unknown photo {}", update.photo_id));
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    fn derived_path(&self, derive_key: &str, kind: DerivedKind) -> PathBuf {
        let suffix = match kind {
            DerivedKind::Thumb => "t",
            DerivedKind::Preview => "p",
        };
        self.cache_dir
            .join(&derive_key[..2])
            .join(format!("{derive_key}_{suffix}.jpg"))
    }

    /// Returns the derived image for a photo, generating it if needed.
    pub fn ensure_derived(&self, photo_id: &str, kind: DerivedKind) -> Result<PathBuf> {
        let mut paths = self.ensure_kinds(photo_id, &[kind])?;
        Ok(paths.remove(0))
    }

    /// Returns `(thumb, preview)`, generating whatever is missing from a
    /// single read of the source.
    pub fn ensure_all(&self, photo_id: &str) -> Result<(PathBuf, PathBuf)> {
        let mut paths = self.ensure_kinds(photo_id, &[DerivedKind::Thumb, DerivedKind::Preview])?;
        let preview = paths.pop().context("missing preview path")?;
        let thumb = paths.pop().context("missing thumb path")?;
        Ok((thumb, preview))
    }

    /// Makes a photo ready to show: generates its thumbnail and preview if
    /// missing and measures it for the quick pass, all from one read of the
    /// source. A photo whose cache is already there is measured from its
    /// preview. Measures are stored, so each photo is measured once.
    pub fn prepare(&self, photo_id: &str) -> Result<Prepared> {
        let (jpeg_path, derive_key, orientation, exposure_time, stored): (
            String,
            String,
            u16,
            Option<f64>,
            Option<Frame>,
        ) = self
            .db()
            .query_row(
                "SELECT p.jpeg_path, p.derive_key, p.orientation, p.exposure_time,
                        m.peak, m.whole, m.shadow_clip, m.highlight_clip, m.crisp
                 FROM photos p LEFT JOIN measures m ON m.photo_id = p.id
                    AND m.derive_key = p.derive_key AND m.version = ?2
                 WHERE p.id = ?1",
                params![photo_id, MEASURE_VERSION],
                |row| {
                    let stored = match row.get::<_, Option<f64>>(4)? {
                        Some(peak) => Some(Frame {
                            peak,
                            whole: row.get(5)?,
                            shadow_clip: row.get(6)?,
                            highlight_clip: row.get(7)?,
                            crisp: row.get(8)?,
                        }),
                        None => None,
                    };
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, stored))
                },
            )
            .optional()?
            .with_context(|| format!("unknown photo {photo_id}"))?;
        let thumb = self.derived_path(&derive_key, DerivedKind::Thumb);
        let preview = self.derived_path(&derive_key, DerivedKind::Preview);
        let missing: Vec<(&Path, DerivedKind)> = [
            (thumb.as_path(), DerivedKind::Thumb),
            (preview.as_path(), DerivedKind::Preview),
        ]
        .into_iter()
        .filter(|(path, _)| !path.exists())
        .collect();
        let source = Path::new(&jpeg_path);

        let frame = match stored {
            Some(frame) => {
                if !missing.is_empty() {
                    derive::generate_set(source, &missing, orientation)?;
                }
                frame
            }
            None => {
                let frame = if missing.is_empty() {
                    analyze::measure_preview(&preview)?
                } else {
                    derive::generate_and_measure(source, &missing, orientation)?
                };
                self.db().execute(
                    "INSERT INTO measures (photo_id, derive_key, version, peak, whole, shadow_clip, highlight_clip, crisp)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                     ON CONFLICT(photo_id) DO UPDATE SET derive_key = excluded.derive_key,
                        version = excluded.version, peak = excluded.peak, whole = excluded.whole,
                        shadow_clip = excluded.shadow_clip, highlight_clip = excluded.highlight_clip,
                        crisp = excluded.crisp",
                    params![
                        photo_id,
                        derive_key,
                        MEASURE_VERSION,
                        frame.peak,
                        frame.whole,
                        frame.shadow_clip,
                        frame.highlight_clip,
                        frame.crisp
                    ],
                )?;
                frame
            }
        };
        Ok(Prepared {
            thumb,
            preview,
            score: Score::new(&frame, exposure_time, &MOTORSPORT),
        })
    }

    fn ensure_kinds(&self, photo_id: &str, kinds: &[DerivedKind]) -> Result<Vec<PathBuf>> {
        let (jpeg_path, derive_key, orientation): (String, String, u16) = self
            .db()
            .query_row(
                "SELECT jpeg_path, derive_key, orientation FROM photos WHERE id = ?1",
                params![photo_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?
            .with_context(|| format!("unknown photo {photo_id}"))?;
        let paths: Vec<PathBuf> = kinds
            .iter()
            .map(|kind| self.derived_path(&derive_key, *kind))
            .collect();
        let missing: Vec<(&Path, DerivedKind)> = paths
            .iter()
            .zip(kinds)
            .filter(|(path, _)| !path.exists())
            .map(|(path, kind)| (path.as_path(), *kind))
            .collect();
        if !missing.is_empty() {
            derive::generate_set(Path::new(&jpeg_path), &missing, orientation)?;
        }
        Ok(paths)
    }
}

const SHOOT_SELECT: &str = "SELECT s.id, s.root, s.name, s.imported_at, s.raw_only,
        COUNT(p.id), COUNT(p.raw_path), MIN(p.captured_at), MAX(p.captured_at)
    FROM shoots s LEFT JOIN photos p ON p.shoot_id = s.id AND p.recycled_batch IS NULL";

fn shoot_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Shoot> {
    Ok(Shoot {
        id: row.get(0)?,
        root: row.get(1)?,
        name: row.get(2)?,
        imported_at: row.get(3)?,
        raw_only: row.get(4)?,
        photo_count: row.get(5)?,
        raw_count: row.get(6)?,
        first_captured: row.get(7)?,
        last_captured: row.get(8)?,
        cover_path: None,
    })
}

fn migrate(connection: &mut Connection) -> Result<()> {
    let current: usize = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    for (index, sql) in MIGRATIONS.iter().enumerate().skip(current) {
        let tx = connection.transaction()?;
        tx.execute_batch(sql)
            .with_context(|| format!("migration {}", index + 1))?;
        tx.pragma_update(None, "user_version", index + 1)?;
        tx.commit()?;
    }
    Ok(())
}

fn canonical_folder(root: &Path) -> Result<PathBuf> {
    let root = fs::canonicalize(root).with_context(|| format!("open {}", root.display()))?;
    if !root.is_dir() {
        return Err(anyhow!("{} is not a folder", root.display()));
    }
    Ok(root)
}

/// Camera folders like `100EOSR5` or `101MSDCF` say little on their own, so
/// they are named after their parent as well: `3.13 · 100EOSR5`.
fn shoot_name(root: &Path) -> Option<String> {
    let name = root.file_name()?.to_string_lossy().into_owned();
    let camera_folder = name.len() == 8
        && name.is_char_boundary(3)
        && name[..3].bytes().all(|byte| byte.is_ascii_digit())
        && name[3..]
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
    let parent = root
        .parent()
        .and_then(Path::file_name)
        .map(|parent| parent.to_string_lossy().into_owned())
        .filter(|parent| !parent.eq_ignore_ascii_case("DCIM"));
    match (camera_folder, parent) {
        (true, Some(parent)) => Some(format!("{parent} · {name}")),
        _ => Some(name),
    }
}

pub(crate) fn hash_hex(value: &str) -> String {
    blake3::hash(value.as_bytes()).to_hex()[..32].to_string()
}

/// Windows paths are case-insensitive, so the id ignores case there.
fn path_key(path: &Path) -> String {
    let text = path.to_string_lossy();
    if cfg!(windows) {
        hash_hex(&text.to_lowercase())
    } else {
        hash_hex(&text)
    }
}

pub(crate) fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    fn jpeg(path: &Path) {
        RgbImage::from_pixel(64, 48, Rgb([200, 100, 50]))
            .save(path)
            .unwrap();
    }

    fn fingerprint(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        let mut files: Vec<_> = walkdir::WalkDir::new(root)
            .into_iter()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_file())
            .map(|entry| (entry.path().to_path_buf(), fs::read(entry.path()).unwrap()))
            .collect();
        files.sort();
        files
    }

    #[test]
    fn imports_pairs_generates_derived_images_and_never_touches_the_source() {
        let photos_dir = tempfile::tempdir().unwrap();
        let data_dir = tempfile::tempdir().unwrap();
        jpeg(&photos_dir.path().join("IMG_0001.JPG"));
        fs::write(photos_dir.path().join("IMG_0001.CR2"), b"raw bytes").unwrap();
        jpeg(&photos_dir.path().join("IMG_0002.JPG"));
        fs::write(photos_dir.path().join("IMG_0003.CR2"), b"raw only").unwrap();
        let before = fingerprint(photos_dir.path());

        let library = Library::open(data_dir.path()).unwrap();
        let shoot = library.import_folder(photos_dir.path()).unwrap();
        assert_eq!(
            (shoot.photo_count, shoot.raw_count, shoot.raw_only),
            (2, 1, 1)
        );

        let photos = library.photos(&shoot.id).unwrap();
        assert_eq!(photos.len(), 2);
        assert!(photos.iter().all(|photo| !photo.thumb_ready));
        assert_eq!(photos[0].file_name, "IMG_0001.JPG");
        assert!(photos[0]
            .raw_path
            .as_deref()
            .unwrap()
            .ends_with("IMG_0001.CR2"));

        for photo in &photos {
            let thumb = library
                .ensure_derived(&photo.id, DerivedKind::Thumb)
                .unwrap();
            let preview = library
                .ensure_derived(&photo.id, DerivedKind::Preview)
                .unwrap();
            assert!(thumb.starts_with(data_dir.path()));
            assert!(preview.exists());
        }
        assert!(library
            .photos(&shoot.id)
            .unwrap()
            .iter()
            .all(|photo| photo.thumb_ready));
        assert_eq!(before, fingerprint(photos_dir.path()));
    }

    #[test]
    fn preparing_a_photo_measures_it_once_and_its_score_comes_back_on_load() {
        let photos_dir = tempfile::tempdir().unwrap();
        let data_dir = tempfile::tempdir().unwrap();
        // A sharp pattern and a flat grey frame (nothing sharp anywhere).
        RgbImage::from_fn(2000, 1300, |x, y| {
            let value = if (x / 4 + y / 4) % 2 == 0 { 30 } else { 220 };
            Rgb([value, value, value])
        })
        .save(photos_dir.path().join("a.jpg"))
        .unwrap();
        RgbImage::from_pixel(2000, 1300, Rgb([128, 128, 128]))
            .save(photos_dir.path().join("b.jpg"))
            .unwrap();
        let before = fingerprint(photos_dir.path());
        let library = Library::open(data_dir.path()).unwrap();
        let shoot = library.import_folder(photos_dir.path()).unwrap();
        let photos = library.photos(&shoot.id).unwrap();
        assert!(photos.iter().all(|photo| photo.score.is_none()));

        let sharp = library.prepare(&photos[0].id).unwrap();
        let flat = library.prepare(&photos[1].id).unwrap();
        assert!(sharp.thumb.exists() && sharp.preview.exists());
        assert_eq!(sharp.score.verdict, analyze::Verdict::Keep);
        assert_eq!(flat.score.verdict, analyze::Verdict::Reject);
        assert_eq!(flat.score.reasons, vec![analyze::Reason::Blurry]);

        // Stored: a second call reads the measures back, and so does a load.
        let again = library.prepare(&photos[0].id).unwrap();
        assert_eq!(again.score, sharp.score);
        let loaded = library.photos(&shoot.id).unwrap();
        assert_eq!(loaded[0].score.as_ref(), Some(&sharp.score));
        assert_eq!(loaded[1].score.as_ref(), Some(&flat.score));

        // A cache cleared by hand is regenerated without measuring again.
        fs::remove_file(&sharp.preview).unwrap();
        let regenerated = library.prepare(&photos[0].id).unwrap();
        assert!(regenerated.preview.exists());
        assert_eq!(regenerated.score, sharp.score);
        assert_eq!(before, fingerprint(photos_dir.path()));
    }

    #[test]
    fn camera_folders_are_named_after_their_parent() {
        assert_eq!(
            shoot_name(Path::new("G:/F1/3.13/100EOSR5")).as_deref(),
            Some("3.13 · 100EOSR5")
        );
        assert_eq!(
            shoot_name(Path::new("E:/DCIM/100CANON")).as_deref(),
            Some("100CANON")
        );
        assert_eq!(
            shoot_name(Path::new("D:/Photos/Shanghai GP")).as_deref(),
            Some("Shanghai GP")
        );
    }

    #[test]
    fn reimport_refreshes_the_same_shoot_and_survives_reopen() {
        let photos_dir = tempfile::tempdir().unwrap();
        let data_dir = tempfile::tempdir().unwrap();
        jpeg(&photos_dir.path().join("a.jpg"));
        {
            let library = Library::open(data_dir.path()).unwrap();
            library.import_folder(photos_dir.path()).unwrap();
        }
        jpeg(&photos_dir.path().join("b.jpg"));
        let library = Library::open(data_dir.path()).unwrap();
        let shoot = library.import_folder(photos_dir.path()).unwrap();
        assert_eq!(shoot.photo_count, 2);
        assert_eq!(library.shoots().unwrap().len(), 1);
    }

    fn mark(photo_id: &str, flag: i8, rating: u8, color: Option<&str>) -> MarkUpdate {
        MarkUpdate {
            photo_id: photo_id.to_string(),
            flag,
            rating,
            color: color.map(str::to_string),
        }
    }

    #[test]
    fn marks_survive_reimport_and_reopen() {
        let photos_dir = tempfile::tempdir().unwrap();
        let data_dir = tempfile::tempdir().unwrap();
        jpeg(&photos_dir.path().join("a.jpg"));
        jpeg(&photos_dir.path().join("b.jpg"));
        jpeg(&photos_dir.path().join("c.jpg"));
        let shoot_id = {
            let library = Library::open(data_dir.path()).unwrap();
            let shoot = library.import_folder(photos_dir.path()).unwrap();
            let photos = library.photos(&shoot.id).unwrap();
            library
                .apply_marks(&[
                    mark(&photos[0].id, 1, 4, Some("red")),
                    mark(&photos[1].id, -1, 0, None),
                    mark(&photos[2].id, 1, 0, None),
                ])
                .unwrap();
            shoot.id
        };
        fs::remove_file(photos_dir.path().join("c.jpg")).unwrap();
        let library = Library::open(data_dir.path()).unwrap();
        library.import_folder(photos_dir.path()).unwrap();
        let photos = library.photos(&shoot_id).unwrap();
        let marks: Vec<(&str, i8, u8, Option<&str>)> = photos
            .iter()
            .map(|photo| {
                (
                    photo.file_name.as_str(),
                    photo.flag,
                    photo.rating,
                    photo.color.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            marks,
            vec![("a.jpg", 1, 4, Some("red")), ("b.jpg", -1, 0, None)]
        );
    }

    #[test]
    fn photos_added_while_a_card_copies_keep_their_ids_and_marks_after_the_full_import() {
        let card = tempfile::tempdir().unwrap();
        let folder = card.path().join("DCIM").join("100CANON");
        fs::create_dir_all(&folder).unwrap();
        jpeg(&folder.join("IMG_0001.JPG"));
        fs::write(folder.join("IMG_0001.CR3"), b"raw").unwrap();
        jpeg(&folder.join("IMG_0002.JPG"));
        jpeg(&folder.join("IMG_0003.JPG"));
        let photos_dir = tempfile::tempdir().unwrap();
        let data_dir = tempfile::tempdir().unwrap();
        let dest = photos_dir.path().join("2026").join("2026-11-30 test");
        let library = Library::open(data_dir.path()).unwrap();

        let plan = crate::ingest::plan_copy(card.path(), &dest).unwrap();
        let mut shoot_id = None;
        let mut marked = false;
        crate::ingest::run_copy(&plan, data_dir.path(), |_, photo| {
            let Some(photo) = photo else { return true };
            let shoot = library.add_photos(&dest, vec![photo]).unwrap();
            let photos = library.photos(&shoot.id).unwrap();
            // Nothing that landed earlier drops out when the next photo is added.
            assert_eq!(photos.len() as u32, shoot.photo_count);
            if !marked {
                library
                    .apply_marks(&[mark(&photos[0].id, -1, 2, Some("red"))])
                    .unwrap();
                marked = true;
            }
            shoot_id = Some(shoot.id);
            true
        })
        .unwrap();
        let shoot_id = shoot_id.unwrap();
        let during: Vec<String> = library
            .photos(&shoot_id)
            .unwrap()
            .into_iter()
            .map(|photo| photo.id)
            .collect();
        assert_eq!(during.len(), 3);

        let shoot = library.import_folder(&dest).unwrap();
        assert_eq!(shoot.id, shoot_id);
        assert_eq!((shoot.photo_count, shoot.raw_count), (3, 1));
        assert_eq!(shoot.name, "2026-11-30 test");
        let after = library.photos(&shoot_id).unwrap();
        assert_eq!(
            after
                .iter()
                .map(|photo| photo.id.clone())
                .collect::<Vec<_>>(),
            during
        );
        assert_eq!(
            (after[0].flag, after[0].rating, after[0].color.as_deref()),
            (-1, 2, Some("red"))
        );
    }

    #[test]
    fn invalid_marks_change_nothing() {
        let photos_dir = tempfile::tempdir().unwrap();
        let data_dir = tempfile::tempdir().unwrap();
        jpeg(&photos_dir.path().join("a.jpg"));
        let library = Library::open(data_dir.path()).unwrap();
        let shoot = library.import_folder(photos_dir.path()).unwrap();
        let id = library.photos(&shoot.id).unwrap()[0].id.clone();
        for bad in [
            vec![mark(&id, 2, 0, None)],
            vec![mark(&id, 0, 6, None)],
            vec![mark(&id, 0, 0, Some("orange"))],
            vec![mark(&id, 1, 5, None), mark("missing", 1, 0, None)],
        ] {
            assert!(library.apply_marks(&bad).is_err());
        }
        let photo = &library.photos(&shoot.id).unwrap()[0];
        assert_eq!(
            (photo.flag, photo.rating, photo.color.clone()),
            (0, 0, None)
        );
    }
}
