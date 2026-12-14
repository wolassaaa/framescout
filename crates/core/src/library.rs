//! The photo library: one SQLite file plus a cache of derived images, both in
//! the app's data directory. Nothing is ever written next to the photos.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, Context, Result};
use rayon::prelude::*;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::analyze::collect::{collections_at, named, Car, Collection, SPREAD};
use crate::analyze::scorecard::Category;
use crate::analyze::subject::{JUDGE_NAME, RACING_LINE};
use crate::analyze::{self, Frame, Score, Subject, MEASURE_VERSION, MOTORSPORT, SUBJECT_VERSION};
use crate::bursts::assign_bursts;
use crate::derive::{self, DerivedKind};
use crate::meta::{read_meta, PhotoMeta};
use crate::scan::{scan_folder, ScanResult, ScannedPhoto};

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
    -- 0 in the bin, 1 back in place, 2 no longer in the bin,
    -- 3 written down before the move and not settled since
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
    // Where a finishing run moved its rejects: the Recycle Bin (every run
    // before this column) or the holding folder. Undo goes the same way.
    r#"
ALTER TABLE finish_batches ADD COLUMN destination TEXT NOT NULL DEFAULT 'bin';
"#,
    // What the subject detector and the scorecard made of a photo. Like the
    // measures, a result belongs to one version of the file (derive_key) and
    // of the analysis; `model` is the detector that looked. `parts` is JSON.
    r#"
CREATE TABLE subjects (
    photo_id   TEXT PRIMARY KEY REFERENCES photos(id) ON DELETE CASCADE,
    derive_key TEXT NOT NULL,
    version    INTEGER NOT NULL,
    model      TEXT NOT NULL,
    category   TEXT NOT NULL,
    score      INTEGER NOT NULL,
    box_x      REAL,
    box_y      REAL,
    box_w      REAL,
    box_h      REAL,
    parts      TEXT NOT NULL
);
"#,
    // Sharpness at the AF points the camera reports in focus (measure
    // version 3); NULL when the photo names none.
    r#"
ALTER TABLE measures ADD COLUMN focus REAL;
"#,
    // Where those AF points are (measure version 4), as upright shares.
    r#"
ALTER TABLE measures ADD COLUMN focus_x REAL;
ALTER TABLE measures ADD COLUMN focus_y REAL;
ALTER TABLE measures ADD COLUMN focus_w REAL;
ALTER TABLE measures ADD COLUMN focus_h REAL;
"#,
    // Whether it is sharp at those points, whatever the texture (measure
    // version 5).
    r#"
ALTER TABLE measures ADD COLUMN focus_edge REAL;
"#,
    // Whether the subject itself is sharp: the CLIP judge's verdict on a
    // car and the edge measure over the subject's box (subject version 2).
    r#"
ALTER TABLE subjects ADD COLUMN sharp REAL;
ALTER TABLE subjects ADD COLUMN edge REAL;
"#,
    // What the subject looks like, for grouping photos of the same car:
    // CLIP's embedding of its box as little-endian f32s.
    r#"
ALTER TABLE subjects ADD COLUMN look BLOB;
"#,
    // The chance that what the detector called a car is a racing car
    // (`Subject::racing`); under the line the category is stored as scene.
    r#"
ALTER TABLE subjects ADD COLUMN racing REAL;
"#,
    // The names the person gives the collections of a shoot's cars
    // (`analyze::collect::named`): the group `photo_id` is in is called
    // `name`. Kept by photo, so a name stays with its cars when the
    // grouping is worked out again.
    r#"
CREATE TABLE collection_names (
    shoot_id TEXT NOT NULL,
    photo_id TEXT NOT NULL,
    name TEXT NOT NULL,
    PRIMARY KEY (shoot_id, photo_id)
);
"#,
    // The judge that looked at the subject (`Subject::judged`), NULL when
    // none did: it was not on this machine, would not load or failed on the
    // photo. A car without it waits for the judge. Before this column a
    // judge that looked always left its embedding (`look`).
    //
    // Until then the judge's reading, on captions about racing cars, went
    // into the score of people too, and a sharp portrait could be ordered
    // behind its burst. Those people (the judge looked: they have a `look`)
    // are put a version back, so the detector looks at them again
    // (`subjects_pending`) and scores them without it; their old result is
    // shown until then. Cars keep theirs.
    r#"
ALTER TABLE subjects ADD COLUMN judge TEXT;
UPDATE subjects SET judge = 'CLIP' WHERE look IS NOT NULL;
UPDATE subjects SET version = version - 1 WHERE category = 'people' AND look IS NOT NULL;
"#,
];

/// The longest name a collection can have, in characters.
const NAME_LENGTH: usize = 40;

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
    /// Folders and files the import that returned this value could not
    /// read. With any, the import dropped no photo from the shoot. Not stored.
    pub unreadable: u32,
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
    /// What the subject detector made of the photo, once it has looked.
    pub subject: Option<Subject>,
    #[serde(flatten)]
    pub meta: PhotoMeta,
}

/// A photo the subject detector has yet to look at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubjectJob {
    pub photo_id: String,
    pub jpeg: PathBuf,
    pub orientation: u16,
    /// The version of the file the result will belong to.
    pub derive_key: String,
    /// Looked at in this version already, by a run without the CLIP judge:
    /// it waits only for the judge's reading on its car.
    pub rejudge: bool,
}

/// A photo made ready to show: its cached images and its score. `preview`
/// is `None` when it was not asked for and is not in the cache.
#[derive(Debug, Clone)]
pub struct Prepared {
    pub thumb: PathBuf,
    pub preview: Option<PathBuf>,
    pub score: Score,
}

/// Below this much free space on the cache's drive the background job
/// makes thumbnails only: previews (about 1 MB each, against 60 KB for a
/// thumbnail) are made when a photo is about to be shown. A library of
/// 19,000 photos fills about 15 GB with previews, enough to fill a system
/// drive that is short of room.
/// The folder at the root of a fixed drive that holds the thumbnails and
/// previews of the photos on that drive.
pub const CACHE_DIR: &str = "FrameScoutCache";

pub const EAGER_PREVIEW_FREE: u64 = 25 * 1024 * 1024 * 1024;

/// Whether the background job should make previews ahead of time, given the
/// free bytes on the cache's drive (`None` when the system will not say).
pub fn eager_previews(free: Option<u64>) -> bool {
    free.is_none_or(|free| free >= EAGER_PREVIEW_FREE)
}

/// The bytes this user may still write on the drive that holds `path`.
#[cfg(windows)]
pub fn free_space(path: &Path) -> Option<u64> {
    use windows::core::HSTRING;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let mut free = 0u64;
    // SAFETY: `free` is one u64 that outlives the call.
    unsafe {
        GetDiskFreeSpaceExW(
            &HSTRING::from(path.as_os_str()),
            Some(&raw mut free),
            None,
            None,
        )
    }
    .ok()
    .map(|()| free)
}

#[cfg(not(windows))]
pub fn free_space(_path: &Path) -> Option<u64> {
    None
}

pub struct Library {
    db: Mutex<Connection>,
    /// A second connection for listing shoots and photos. In WAL mode a
    /// reader does not wait for a writer, so the interface can load a shoot
    /// while an import or a finishing run holds `db` for a long transaction.
    reader: Mutex<Connection>,
    data_dir: PathBuf,
    /// Where the thumbnails and previews go: every photo's, or with
    /// `beside_photos` only those of photos on a card, a network drive or
    /// any drive that is not fixed.
    cache_dir: PathBuf,
    /// Whether a photo on a fixed drive has its cache on that drive.
    beside_photos: bool,
    /// The cache folder of each fixed drive already looked up, by drive letter.
    drive_caches: Mutex<HashMap<String, PathBuf>>,
    /// Which drive a path is on: [`crate::recycle::drive_of`], or a
    /// stand-in in tests.
    drive_lookup: DriveLookup,
}

/// The root of the volume a path is on and what kind of drive it is.
type DriveLookup = Box<dyn Fn(&Path) -> (PathBuf, crate::recycle::DriveKind) + Send + Sync>;

impl Library {
    pub fn open(data_dir: &Path) -> Result<Self> {
        Self::open_with_cache(data_dir, &data_dir.join("cache"))
    }

    /// Like [`Library::open`], with the thumbnails and previews in
    /// `cache_dir`. They are made again from the photos whenever missing, so
    /// the cache can sit on whichever drive has room.
    pub fn open_with_cache(data_dir: &Path, cache_dir: &Path) -> Result<Self> {
        Self::open_inner(data_dir, cache_dir, false)
    }

    /// The app's library: the thumbnails and previews of a photo on a fixed
    /// drive go to [`CACHE_DIR`] at that drive's root, beside the photos
    /// (`G:\f1\3.13\A.JPG` to `G:\FrameScoutCache`), so a library on an
    /// external drive takes its cache along and fills no other drive. A
    /// card or a network drive is not written to: those go to `fallback`.
    pub fn open_beside_photos(data_dir: &Path, fallback: &Path) -> Result<Self> {
        Self::open_inner(data_dir, fallback, true)
    }

    fn open_inner(data_dir: &Path, cache_dir: &Path, beside_photos: bool) -> Result<Self> {
        fs::create_dir_all(data_dir).with_context(|| format!("create {}", data_dir.display()))?;
        let mut connection =
            Connection::open(data_dir.join("library.sqlite")).context("open library database")?;
        connection.pragma_update(None, "journal_mode", "WAL")?;
        connection.pragma_update(None, "foreign_keys", "ON")?;
        connection.busy_timeout(DB_BUSY_TIMEOUT)?;
        migrate(&mut connection, &data_dir.join("library.sqlite"))?;
        let reader =
            Connection::open(data_dir.join("library.sqlite")).context("open library database")?;
        reader.busy_timeout(DB_BUSY_TIMEOUT)?;
        reader.pragma_update(None, "query_only", "ON")?;
        let library = Self {
            db: Mutex::new(connection),
            reader: Mutex::new(reader),
            data_dir: data_dir.to_path_buf(),
            cache_dir: cache_dir.to_path_buf(),
            beside_photos,
            drive_caches: Mutex::new(HashMap::new()),
            drive_lookup: Box::new(crate::recycle::drive_of),
        };
        // Moves a run wrote down and never recorded, because the app died.
        // Failing here must not keep the library shut: it is tried again
        // before the next run, undo or look at the last run.
        let _ = library.settle_moves();
        Ok(library)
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

    fn reader(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.reader
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Scans `root`, reads EXIF in parallel and records every JPEG (with its
    /// RAW partner, if any). Re-importing the same folder refreshes it.
    pub fn import_folder(&self, root: &Path) -> Result<Shoot> {
        let root = canonical_folder(root)?;
        // Its photos were rejected and moved out of their shoots.
        if crate::holding::in_holding(&root) {
            anyhow::bail!("holding-folder");
        }
        let scan = scan_folder(&root);
        self.import_scanned(&root, scan)
    }

    /// Records a full scan of `root` (a resolved path). A scan that could
    /// not read everything adds and refreshes photos but drops none: a photo
    /// the scan did not see may be in a folder it could not open, and
    /// dropping it would take its decisions with it.
    pub(crate) fn import_scanned(&self, root: &Path, scan: ScanResult) -> Result<Shoot> {
        let (shoot_id, unreadable) = self.record(
            root,
            scan.photos,
            Some(scan.raw_only.len()),
            scan.unreadable.len(),
        )?;
        let mut shoot = self
            .shoot(&shoot_id)?
            .context("shoot vanished after import")?;
        shoot.unreadable = unreadable as u32;
        Ok(shoot)
    }

    /// Adds photos that have just landed in `root` (a card import in
    /// progress) to its shoot. Photos already on record keep their decisions
    /// and nothing is dropped; the import of the whole folder at the end of
    /// the copy settles the rest. The photos' paths must be under `root` as
    /// resolved by the file system, as the card import gives them.
    pub fn add_photos(&self, root: &Path, photos: Vec<ScannedPhoto>) -> Result<Shoot> {
        let root = canonical_folder(root)?;
        let (shoot_id, _) = self.record(&root, photos, None, 0)?;
        self.shoot(&shoot_id)?
            .context("shoot vanished after import")
    }

    /// The id of the photo whose JPEG is at `jpeg` (a resolved path).
    pub fn photo_id(jpeg: &Path) -> String {
        path_key(jpeg)
    }

    /// Records `photos` in the shoot of `root`. With `raw_only` (a full scan),
    /// photos no longer in the folder drop out; without it, nothing is dropped.
    /// `unreadable` is how much of the folder the scan could not read. Returns
    /// the shoot's id and what could not be read, the photos whose file could
    /// not be looked at here included; when that is not 0 nothing drops out.
    fn record(
        &self,
        root: &Path,
        photos: Vec<ScannedPhoto>,
        raw_only: Option<usize>,
        unreadable: usize,
    ) -> Result<(String, usize)> {
        let scanned = photos.len();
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

        let unreadable = unreadable + (scanned - records.len());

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
        if raw_only.is_some() && unreadable == 0 {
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
            // File facts are refreshed; flag, rating and colour are left
            // alone, and so is the shoot: a photo imported with its camera
            // folder stays there when the folder above is imported later.
            let mut insert = tx.prepare(
                "INSERT INTO photos (id, shoot_id, jpeg_path, raw_path, file_size, modified_at, derive_key,
                    captured_at, camera, lens, focal_length, exposure_time, aperture, iso, width, height, orientation)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
                 ON CONFLICT(id) DO UPDATE SET
                    jpeg_path = excluded.jpeg_path,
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
        Ok((shoot_id, unreadable))
    }

    pub fn shoots(&self) -> Result<Vec<Shoot>> {
        let db = self.reader();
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
        let first: Option<(String, String)> = db
            .query_row(
                "SELECT jpeg_path, derive_key FROM photos WHERE shoot_id = ?1 AND recycled_batch IS NULL
                 ORDER BY captured_at IS NULL, captured_at, jpeg_path LIMIT 1",
                params![shoot_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        Ok(first
            .map(|(path, key)| self.derived_path(Path::new(&path), &key, DerivedKind::Thumb))
            .filter(|path| path.exists())
            .map(|path| path.to_string_lossy().into_owned()))
    }

    pub fn shoot(&self, id: &str) -> Result<Option<Shoot>> {
        let db = self.reader();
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
        let listed: Vec<(Photo, String)> = {
            let db = self.reader();
            let mut statement = db.prepare(PHOTOS_SELECT)?;
            let rows = statement.query_map(params![shoot_id, MEASURE_VERSION], photo_from_row)?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        // The cache is looked at after the database is let go: thousands of
        // file checks must not hold up whoever needs it next.
        let mut photos = Vec::with_capacity(listed.len());
        for (mut photo, key) in listed {
            let source = PathBuf::from(&photo.jpeg_path);
            let thumb = self.derived_path(&source, &key, DerivedKind::Thumb);
            photo.thumb_ready = thumb.exists();
            photo.thumb_path = thumb.to_string_lossy().into_owned();
            photo.preview_path = self
                .derived_path(&source, &key, DerivedKind::Preview)
                .to_string_lossy()
                .into_owned();
            photos.push(photo);
        }
        assign_bursts(&mut photos);
        Ok(photos)
    }

    /// Where the files of `photo_ids` are, in that order. Photos the library
    /// does not have, or that a finishing run has moved away, are left out.
    pub fn export_sources(&self, photo_ids: &[String]) -> Result<Vec<crate::export::Source>> {
        let db = self.reader();
        let mut statement = db.prepare(
            "SELECT jpeg_path, raw_path FROM photos WHERE id = ?1 AND recycled_batch IS NULL",
        )?;
        let mut sources = Vec::with_capacity(photo_ids.len());
        for id in photo_ids {
            let found = statement
                .query_row(params![id], |row| {
                    Ok(crate::export::Source {
                        jpeg: PathBuf::from(row.get::<_, String>(0)?),
                        raw: row.get::<_, Option<String>>(1)?.map(PathBuf::from),
                    })
                })
                .optional()?;
            sources.extend(found);
        }
        Ok(sources)
    }

    /// The shoot's photos that `model` has not looked at in their current
    /// version, in the order they are shown. With `judge` (the CLIP judge
    /// can be had), also the cars it has not looked at
    /// ([`SubjectJob::rejudge`]): a judge that would not load, or failed on a
    /// photo, must not leave a blurred car called sharp for good.
    pub fn subjects_pending(
        &self,
        shoot_id: &str,
        model: &str,
        judge: bool,
    ) -> Result<Vec<SubjectJob>> {
        let db = self.reader();
        let mut statement = db.prepare(
            "SELECT p.id, p.jpeg_path, p.orientation, p.derive_key, s.photo_id IS NOT NULL
             FROM photos p
             LEFT JOIN subjects s ON s.photo_id = p.id AND s.derive_key = p.derive_key
                AND s.version = ?2 AND s.model = ?3
             WHERE p.shoot_id = ?1 AND p.recycled_batch IS NULL
                AND (s.photo_id IS NULL OR (?4 AND s.category = 'car' AND s.judge IS NULL))
             ORDER BY p.captured_at IS NULL, p.captured_at, p.jpeg_path",
        )?;
        let rows =
            statement.query_map(params![shoot_id, SUBJECT_VERSION, model, judge], |row| {
                Ok(SubjectJob {
                    photo_id: row.get(0)?,
                    jpeg: PathBuf::from(row.get::<_, String>(1)?),
                    orientation: row.get(2)?,
                    derive_key: row.get(3)?,
                    rejudge: row.get(4)?,
                })
            })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// What the car in each of the shoot's photos looks like
    /// (`Subject::look`), by photo id: the photos whose subject is a car
    /// and has been looked at with the CLIP judge.
    pub fn car_looks(&self, shoot_id: &str) -> Result<HashMap<String, Vec<f32>>> {
        let db = self.reader();
        let mut statement = db.prepare(
            "SELECT p.id, s.look
             FROM photos p
             JOIN subjects s ON s.photo_id = p.id AND s.derive_key = p.derive_key
             WHERE p.shoot_id = ?1 AND p.recycled_batch IS NULL
                AND s.category = 'car' AND s.look IS NOT NULL",
        )?;
        let rows = statement.query_map(params![shoot_id], |row| {
            let bytes: Vec<u8> = row.get(1)?;
            let look = bytes
                .chunks_exact(4)
                .map(|four| f32::from_le_bytes([four[0], four[1], four[2], four[3]]))
                .collect();
            Ok((row.get(0)?, look))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The shoot's cars grouped by what they look like
    /// (`analyze::collect`), the largest group first.
    pub fn car_collections(&self, shoot_id: &str) -> Result<Vec<Collection>> {
        self.car_collections_at(shoot_id, SPREAD)
    }

    /// [`Library::car_collections`] at another spread, for trying one out.
    pub fn car_collections_at(&self, shoot_id: &str, spread: f32) -> Result<Vec<Collection>> {
        let looks = self.car_looks(shoot_id)?;
        let photos = self.photos(shoot_id)?;
        let cars: Vec<Car> = photos
            .iter()
            .filter_map(|photo| {
                Some(Car {
                    photo: &photo.id,
                    burst: photo.burst,
                    look: looks.get(&photo.id)?,
                    score: photo.subject.as_ref()?.score,
                    sharp: photo.subject.as_ref()?.sharp,
                })
            })
            .collect();
        let names: HashMap<String, String> = {
            let db = self.reader();
            let mut statement =
                db.prepare("SELECT photo_id, name FROM collection_names WHERE shoot_id = ?1")?;
            let rows =
                statement.query_map(params![shoot_id], |row| Ok((row.get(0)?, row.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        Ok(named(collections_at(&cars, spread), &names))
    }

    /// Calls the collection `photo_id` is in `name` (trimmed; an empty name
    /// takes the name away, and what was joined under it comes apart). A
    /// collection given the name of another becomes one with it. Returns
    /// the shoot's collections as they are then. `no-collection` when the
    /// photo is in none.
    pub fn name_collection(
        &self,
        shoot_id: &str,
        photo_id: &str,
        name: &str,
    ) -> Result<Vec<Collection>> {
        let name: String = name.trim().chars().take(NAME_LENGTH).collect();
        let collections = self.car_collections(shoot_id)?;
        let Some(collection) = collections
            .iter()
            .find(|collection| collection.photos.iter().any(|photo| photo == photo_id))
        else {
            return Err(anyhow!("no-collection"));
        };
        {
            let mut db = self.db();
            let tx = db.transaction()?;
            let named: Vec<String> = {
                let mut statement =
                    tx.prepare("SELECT photo_id FROM collection_names WHERE shoot_id = ?1")?;
                let rows = statement.query_map(params![shoot_id], |row| row.get::<_, String>(0))?;
                rows.collect::<rusqlite::Result<Vec<String>>>()?
                    .into_iter()
                    .filter(|photo| collection.photos.contains(photo))
                    .collect()
            };
            // Every part of a joined collection keeps the name by its own photo.
            for photo in &named {
                if name.is_empty() {
                    tx.execute(
                        "DELETE FROM collection_names WHERE shoot_id = ?1 AND photo_id = ?2",
                        params![shoot_id, photo],
                    )?;
                } else {
                    tx.execute(
                        "UPDATE collection_names SET name = ?3 WHERE shoot_id = ?1 AND photo_id = ?2",
                        params![shoot_id, photo, name],
                    )?;
                }
            }
            if !name.is_empty() {
                tx.execute(
                    "INSERT INTO collection_names (shoot_id, photo_id, name) VALUES (?1, ?2, ?3)
                     ON CONFLICT (shoot_id, photo_id) DO UPDATE SET name = excluded.name",
                    params![shoot_id, photo_id, name],
                )?;
            }
            tx.commit()?;
        }
        self.car_collections(shoot_id)
    }

    /// Keeps what `model` made of a photo, in place of any earlier result.
    pub fn store_subject(&self, job: &SubjectJob, model: &str, subject: &Subject) -> Result<()> {
        let category = serde_json::to_value(subject.category)?;
        let area = subject.area.map(|area| area.map(f64::from));
        self.db().execute(
            "INSERT INTO subjects (photo_id, derive_key, version, model, category, score,
                                   box_x, box_y, box_w, box_h, parts, sharp, edge, look, racing,
                                   judge)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
             ON CONFLICT(photo_id) DO UPDATE SET derive_key = excluded.derive_key,
                version = excluded.version, model = excluded.model,
                category = excluded.category, score = excluded.score,
                box_x = excluded.box_x, box_y = excluded.box_y,
                box_w = excluded.box_w, box_h = excluded.box_h, parts = excluded.parts,
                sharp = excluded.sharp, edge = excluded.edge, look = excluded.look,
                racing = excluded.racing, judge = excluded.judge",
            params![
                job.photo_id,
                job.derive_key,
                SUBJECT_VERSION,
                model,
                category.as_str().unwrap_or_default(),
                subject.score,
                area.map(|area| area[0]),
                area.map(|area| area[1]),
                area.map(|area| area[2]),
                area.map(|area| area[3]),
                serde_json::to_string(&subject.parts)?,
                subject.sharp.map(f64::from),
                subject.edge,
                subject.look.as_ref().map(|look| {
                    look.iter()
                        .flat_map(|value| value.to_le_bytes())
                        .collect::<Vec<u8>>()
                }),
                subject.racing.map(f64::from),
                subject.judged.then_some(JUDGE_NAME),
            ],
        )?;
        Ok(())
    }

    /// Works out `Subject::racing` for the cars stored before it was kept,
    /// from the looks stored with them: no photo is read or detected again.
    /// `racing` is `Clip::racing`. A car under [`RACING_LINE`] becomes a
    /// scene, as it would on being detected now. Returns how many cars were
    /// filled in and how many of them became scenes.
    pub fn fill_racing(&self, racing: impl Fn(&[f32]) -> f32) -> Result<(usize, usize)> {
        let waiting: Vec<(String, Vec<u8>)> = {
            let db = self.reader();
            let mut statement = db.prepare(
                "SELECT photo_id, look FROM subjects
                 WHERE category = 'car' AND look IS NOT NULL AND racing IS NULL",
            )?;
            let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        if waiting.is_empty() {
            return Ok((0, 0));
        }
        let scene = serde_json::to_value(Category::Scene)?;
        let scene = scene.as_str().unwrap_or_default();
        let mut scenes = 0;
        let mut db = self.db();
        let change = db.transaction()?;
        {
            let mut update = change.prepare(
                "UPDATE subjects SET racing = ?2, category = CASE WHEN ?3 THEN ?4 ELSE category END
                 WHERE photo_id = ?1 AND category = 'car' AND racing IS NULL",
            )?;
            for (photo_id, bytes) in &waiting {
                let look: Vec<f32> = bytes
                    .chunks_exact(4)
                    .map(|four| f32::from_le_bytes([four[0], four[1], four[2], four[3]]))
                    .collect();
                let chance = racing(&look);
                let under = chance < RACING_LINE;
                scenes += usize::from(under);
                update.execute(params![photo_id, f64::from(chance), under, scene])?;
            }
        }
        change.commit()?;
        Ok((waiting.len(), scenes))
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

    /// The folder that holds the thumbnails and previews of the photo at
    /// `source` (or of the photos in a folder there): see
    /// [`Library::open_beside_photos`]. Asks Windows once per fixed drive.
    ///
    /// Only a fixed drive's answer is remembered. The photo drive is often
    /// plugged in after the app has started; an answer given while it was
    /// away, kept for the rest of the run, put its photos' cache on the
    /// system drive, which may have no room for it.
    pub fn cache_dir_for(&self, source: &Path) -> PathBuf {
        if !self.beside_photos {
            return self.cache_dir.clone();
        }
        let plain = crate::recycle::plain_path(source);
        let Some(std::path::Component::Prefix(prefix)) = plain.components().next() else {
            return self.cache_dir.clone();
        };
        let std::path::Prefix::Disk(letter) = prefix.kind() else {
            // A network share (\\server\share): not written to.
            return self.cache_dir.clone();
        };
        let letter = (letter as char).to_ascii_uppercase().to_string();
        let caches = || {
            self.drive_caches
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
        };
        if let Some(known) = caches().get(&letter) {
            return known.clone();
        }
        // Asked without holding the lock: a drive that is not remembered is
        // asked about again for every photo, from many threads at once.
        match (self.drive_lookup)(&plain) {
            (root, crate::recycle::DriveKind::Fixed) if !root.as_os_str().is_empty() => caches()
                .entry(letter)
                .or_insert_with(|| root.join(CACHE_DIR))
                .clone(),
            // A card, a network drive, or a drive not connected (yet).
            _ => self.cache_dir.clone(),
        }
    }

    fn derived_path(&self, source: &Path, derive_key: &str, kind: DerivedKind) -> PathBuf {
        let suffix = match kind {
            DerivedKind::Thumb => "t",
            DerivedKind::Preview => "p",
        };
        self.cache_dir_for(source)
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
        self.prepare_with(photo_id, true)
    }

    /// Free bytes on the drive that holds the cache of the photos at
    /// `source` (a photo or their folder); `None` when unknown.
    pub fn cache_free_space(&self, source: &Path) -> Option<u64> {
        let cache = self.cache_dir_for(source);
        // The cache folder may not be there yet: ask about its drive.
        let existing = cache.ancestors().find(|path| path.exists())?;
        free_space(existing)
    }

    /// Like [`Library::cache_free_space`], for the photo `photo_id`.
    pub fn cache_free_space_of(&self, photo_id: &str) -> Option<u64> {
        let path: String = self
            .reader()
            .query_row(
                "SELECT jpeg_path FROM photos WHERE id = ?1",
                params![photo_id],
                |row| row.get(0),
            )
            .ok()?;
        self.cache_free_space(Path::new(&path))
    }

    /// Like [`Library::prepare`]; without `previews` only the thumbnail is
    /// made. The measure is the same either way: it comes from a decode at
    /// preview size whether or not the preview is written.
    pub fn prepare_with(&self, photo_id: &str, previews: bool) -> Result<Prepared> {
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
                        m.peak, m.whole, m.shadow_clip, m.highlight_clip, m.crisp, m.focus,
                        m.focus_x, m.focus_y, m.focus_w, m.focus_h, m.focus_edge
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
                            focus: row.get(9)?,
                            focus_box: focus_box(row, 10)?,
                            focus_edge: row.get(14)?,
                        }),
                        None => None,
                    };
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, stored))
                },
            )
            .optional()?
            .with_context(|| format!("unknown photo {photo_id}"))?;
        let thumb = self.derived_path(Path::new(&jpeg_path), &derive_key, DerivedKind::Thumb);
        let preview = self.derived_path(Path::new(&jpeg_path), &derive_key, DerivedKind::Preview);
        let missing: Vec<(&Path, DerivedKind)> = [
            (thumb.as_path(), DerivedKind::Thumb),
            (preview.as_path(), DerivedKind::Preview),
        ]
        .into_iter()
        .filter(|(path, kind)| (previews || *kind == DerivedKind::Thumb) && !path.exists())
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
                let frame = if missing.is_empty() && preview.exists() {
                    let focused = crate::afpoints::in_focus_upright(source, orientation);
                    analyze::measure_preview_at(&preview, &focused)?
                } else {
                    derive::generate_and_measure(source, &missing, orientation)?
                };
                self.db().execute(
                    "INSERT INTO measures (photo_id, derive_key, version, peak, whole, shadow_clip, highlight_clip, crisp, focus,
                        focus_x, focus_y, focus_w, focus_h, focus_edge)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
                     ON CONFLICT(photo_id) DO UPDATE SET derive_key = excluded.derive_key,
                        version = excluded.version, peak = excluded.peak, whole = excluded.whole,
                        shadow_clip = excluded.shadow_clip, highlight_clip = excluded.highlight_clip,
                        crisp = excluded.crisp, focus = excluded.focus,
                        focus_x = excluded.focus_x, focus_y = excluded.focus_y,
                        focus_w = excluded.focus_w, focus_h = excluded.focus_h,
                        focus_edge = excluded.focus_edge",
                    params![
                        photo_id,
                        derive_key,
                        MEASURE_VERSION,
                        frame.peak,
                        frame.whole,
                        frame.shadow_clip,
                        frame.highlight_clip,
                        frame.crisp,
                        frame.focus,
                        frame.focus_box.map(|b| b[0]),
                        frame.focus_box.map(|b| b[1]),
                        frame.focus_box.map(|b| b[2]),
                        frame.focus_box.map(|b| b[3]),
                        frame.focus_edge
                    ],
                )?;
                frame
            }
        };
        let preview = preview.exists().then_some(preview);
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
            .map(|kind| self.derived_path(Path::new(&jpeg_path), &derive_key, *kind))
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

/// How long a statement waits for another connection's write to finish.
const DB_BUSY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// A shoot's photos in capture order with their current measures and
/// subject; `?1` is the shoot, `?2` the measure version. A subject from an
/// earlier version of the analysis is shown until the photo is looked at
/// again (`subjects_pending`), so a new version does not blank a shoot.
const PHOTOS_SELECT: &str = "SELECT photos.id, shoot_id, jpeg_path, raw_path, file_size, photos.derive_key, captured_at, camera, lens,
                    focal_length, exposure_time, aperture, iso, width, height, orientation,
                    flag, rating, color, m.peak, m.whole, m.shadow_clip, m.highlight_clip, m.crisp,
                    s.category, s.score, s.box_x, s.box_y, s.box_w, s.box_h, s.parts, m.focus,
                    m.focus_x, m.focus_y, m.focus_w, m.focus_h, m.focus_edge, s.sharp, s.edge, s.racing,
                    s.judge
             FROM photos
             LEFT JOIN measures m ON m.photo_id = photos.id
                AND m.derive_key = photos.derive_key AND m.version = ?2
             LEFT JOIN subjects s ON s.photo_id = photos.id
                AND s.derive_key = photos.derive_key
             WHERE shoot_id = ?1 AND recycled_batch IS NULL
             ORDER BY captured_at IS NULL, captured_at, jpeg_path";

/// The focus box stored in four columns from `first` on; `None` unless all are there.
fn focus_box(row: &rusqlite::Row<'_>, first: usize) -> rusqlite::Result<Option<[f32; 4]>> {
    let values: Vec<Option<f64>> = (first..first + 4)
        .map(|i| row.get(i))
        .collect::<rusqlite::Result<_>>()?;
    Ok(match values[..] {
        [Some(x), Some(y), Some(w), Some(h)] => Some([x as f32, y as f32, w as f32, h as f32]),
        _ => None,
    })
}

/// A row of [`PHOTOS_SELECT`]: the photo without its cache paths, and its
/// cache key.
fn photo_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<(Photo, String)> {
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
            focus: row.get(31)?,
            focus_box: focus_box(row, 32)?,
            focus_edge: row.get(36)?,
        }),
        None => None,
    };
    // A result that cannot be read (written by another build) counts as
    // none: the photo is looked at again.
    let subject = row
        .get::<_, Option<String>>(24)?
        .and_then(|category| serde_json::from_value(serde_json::Value::String(category)).ok())
        .and_then(|category| {
            let parts: String = row.get(30).ok()?;
            let side = |column| row.get::<_, Option<f64>>(column).ok().flatten();
            Some(Subject {
                category,
                score: row.get(25).ok()?,
                area: match (side(26), side(27), side(28), side(29)) {
                    (Some(x), Some(y), Some(w), Some(h)) => {
                        Some([x as f32, y as f32, w as f32, h as f32])
                    }
                    _ => None,
                },
                parts: serde_json::from_str(&parts).ok()?,
                sharp: side(37).map(|sharp| sharp as f32),
                edge: side(38),
                look: None,
                racing: side(39).map(|racing| racing as f32),
                judged: row.get::<_, Option<String>>(40).ok().flatten().is_some(),
            })
        });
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
            subject,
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
}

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
        unreadable: 0,
    })
}

/// How an error opening the library starts when a newer build wrote it and
/// this one leaves it alone. The app tells the person so before it closes.
pub const LIBRARY_TOO_NEW: &str = "library-too-new";

/// How an error opening the library starts when the copy kept before a
/// migration could not be written (most often a full drive). Nothing was
/// migrated.
pub const LIBRARY_BACKUP_FAILED: &str = "library-backup-failed";

/// Brings the database at `file` up to this build's tables. Every build and
/// example opens the same library, so it may have been written by a newer
/// build: that is refused, since this build does not know what the later
/// steps changed and writing to it could break them. Before the first step
/// that is still to run, a copy is kept beside it ([`back_up`]).
fn migrate(connection: &mut Connection, file: &Path) -> Result<()> {
    let current: usize = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if current > MIGRATIONS.len() {
        return Err(anyhow!(
            "{LIBRARY_TOO_NEW}: {} is at version {current}, this build knows up to {}",
            file.display(),
            MIGRATIONS.len()
        ));
    }
    // A new library has nothing in it to keep.
    if current > 0 && current < MIGRATIONS.len() {
        back_up(connection, file, current)?;
    }
    for (index, sql) in MIGRATIONS.iter().enumerate().skip(current) {
        let tx = connection.transaction()?;
        tx.execute_batch(sql)
            .with_context(|| format!("migration {}", index + 1))?;
        tx.pragma_update(None, "user_version", index + 1)?;
        tx.commit()?;
    }
    Ok(())
}

/// Copies the database at `file` (at `version`) to
/// `<name>.v<version>-<unix seconds>.bak` beside it and returns the copy's
/// path. The person's decisions are the one thing in the library that
/// cannot be worked out again, and a migration that goes wrong must not take
/// them along. `VACUUM INTO` writes a consistent copy that includes what is
/// still in the write-ahead log, so no `-wal` or `-shm` file is needed.
fn back_up(connection: &Connection, file: &Path, version: usize) -> Result<PathBuf> {
    let folder = file.parent().unwrap_or_else(|| Path::new("."));
    let name = file
        .file_name()
        .map_or_else(|| "library.sqlite".into(), |name| name.to_string_lossy());
    let stamp = unix_now();
    // Two opens in the same second never meet: VACUUM INTO will not
    // write over a file that is there.
    let copy = (1..)
        .map(|number| match number {
            1 => folder.join(format!("{name}.v{version}-{stamp}.bak")),
            _ => folder.join(format!("{name}.v{version}-{stamp}-{number}.bak")),
        })
        .find(|copy| !copy.exists())
        .context("no free name for the library's copy")?;
    connection
        .execute("VACUUM INTO ?1", params![copy.to_string_lossy()])
        .with_context(|| {
            format!(
                "{LIBRARY_BACKUP_FAILED}: copy {} to {} before changing it",
                file.display(),
                copy.display()
            )
        })?;
    Ok(copy)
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
        assert!(sharp.thumb.exists() && sharp.preview.as_ref().is_some_and(|p| p.exists()));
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
        fs::remove_file(sharp.preview.as_ref().unwrap()).unwrap();
        let regenerated = library.prepare(&photos[0].id).unwrap();
        assert!(regenerated.preview.is_some_and(|p| p.exists()));
        assert_eq!(regenerated.score, sharp.score);
        assert_eq!(before, fingerprint(photos_dir.path()));
    }

    #[test]
    #[cfg(windows)]
    fn a_photo_on_a_fixed_drive_has_its_cache_on_that_drive() {
        let data_dir = tempfile::tempdir().unwrap();
        let fallback = tempfile::tempdir().unwrap();
        let library = Library::open_beside_photos(data_dir.path(), fallback.path()).unwrap();
        // The temporary folder is on the system drive, which is fixed.
        let photo = data_dir.path().join("A.JPG");
        let drive = crate::recycle::plain_path(data_dir.path())
            .components()
            .next()
            .unwrap()
            .as_os_str()
            .to_os_string();
        let expected = PathBuf::from(format!("{}\\{CACHE_DIR}", drive.to_string_lossy()));
        assert_eq!(library.cache_dir_for(&photo), expected);
        // Only a path is worked out: nothing is written there.
        // A network share is never written to.
        assert_eq!(
            library.cache_dir_for(Path::new(r"\\server\share\f1\A.JPG")),
            fallback.path()
        );
        // A library opened with one cache keeps every photo's there.
        let single = Library::open_with_cache(data_dir.path(), fallback.path()).unwrap();
        assert_eq!(single.cache_dir_for(&photo), fallback.path());
    }

    #[test]
    #[cfg(windows)]
    fn a_photo_drive_plugged_in_after_the_start_gets_its_own_cache() {
        use crate::recycle::DriveKind;
        use std::sync::atomic::{AtomicUsize, Ordering};
        let data_dir = tempfile::tempdir().unwrap();
        let fallback = tempfile::tempdir().unwrap();
        let mut library = Library::open_beside_photos(data_dir.path(), fallback.path()).unwrap();
        // G: is not there when the app first asks, and is from the second time on.
        let asked = std::sync::Arc::new(AtomicUsize::new(0));
        let counter = asked.clone();
        library.drive_lookup = Box::new(move |_| {
            let kind = if counter.fetch_add(1, Ordering::SeqCst) == 0 {
                DriveKind::Unknown
            } else {
                DriveKind::Fixed
            };
            (PathBuf::from(r"G:\"), kind)
        });
        let photo = Path::new(r"G:\f1\3.15\101EOSR5\A.JPG");

        assert_eq!(library.cache_dir_for(photo), fallback.path());
        let plugged_in = PathBuf::from(r"G:\").join(CACHE_DIR);
        assert_eq!(library.cache_dir_for(photo), plugged_in);
        // A fixed drive's answer is kept: Windows is not asked again.
        assert_eq!(library.cache_dir_for(photo), plugged_in);
        assert_eq!(asked.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn the_cache_can_sit_apart_from_the_library() {
        let photos_dir = tempfile::tempdir().unwrap();
        let data_dir = tempfile::tempdir().unwrap();
        let cache_dir = tempfile::tempdir().unwrap();
        RgbImage::from_pixel(64, 48, Rgb([90, 120, 150]))
            .save(photos_dir.path().join("a.jpg"))
            .unwrap();
        let library = Library::open_with_cache(data_dir.path(), cache_dir.path()).unwrap();
        let shoot = library.import_folder(photos_dir.path()).unwrap();
        let id = library.photos(&shoot.id).unwrap()[0].id.clone();
        let made = library.prepare_with(&id, false).unwrap();
        assert!(made.thumb.starts_with(cache_dir.path()) && made.thumb.exists());
        assert!(!data_dir.path().join("cache").exists());
        assert_eq!(
            Path::new(&library.photos(&shoot.id).unwrap()[0].thumb_path),
            made.thumb
        );
    }

    #[test]
    fn short_of_room_only_thumbnails_are_made_and_the_measure_is_the_same() {
        let photos_dir = tempfile::tempdir().unwrap();
        let full_dir = tempfile::tempdir().unwrap();
        let lean_dir = tempfile::tempdir().unwrap();
        RgbImage::from_fn(2000, 1300, |x, y| {
            let value = if (x / 4 + y / 4) % 2 == 0 { 30 } else { 220 };
            Rgb([value, value, value])
        })
        .save(photos_dir.path().join("a.jpg"))
        .unwrap();
        let before = fingerprint(photos_dir.path());
        let open = |dir: &Path| {
            let library = Library::open(dir).unwrap();
            let shoot = library.import_folder(photos_dir.path()).unwrap();
            let id = library.photos(&shoot.id).unwrap()[0].id.clone();
            (library, id)
        };
        let (full, full_id) = open(full_dir.path());
        let (lean, lean_id) = open(lean_dir.path());

        let made = full.prepare_with(&full_id, true).unwrap();
        let thin = lean.prepare_with(&lean_id, false).unwrap();
        assert!(thin.thumb.exists());
        assert_eq!(thin.preview, None);
        let previews_in = |dir: &Path| {
            walkdir::WalkDir::new(dir)
                .into_iter()
                .filter_map(Result::ok)
                .filter(|entry| entry.file_name().to_string_lossy().ends_with("_p.jpg"))
                .count()
        };
        assert_eq!(previews_in(lean_dir.path()), 0);
        assert_eq!(previews_in(full_dir.path()), 1);
        assert_eq!(thin.score, made.score);
        // Measured once: with the thumbnail there and nothing missing, a
        // second lean call reads the measure back instead of measuring a
        // preview that is not there.
        let again = lean.prepare_with(&lean_id, false).unwrap();
        assert_eq!(again.score, made.score);
        // The preview is made when it is asked for.
        assert!(lean
            .ensure_derived(&lean_id, DerivedKind::Preview)
            .unwrap()
            .exists());
        assert!(lean
            .prepare_with(&lean_id, false)
            .unwrap()
            .preview
            .is_some());
        assert_eq!(before, fingerprint(photos_dir.path()));
    }

    #[test]
    fn previews_are_made_ahead_only_with_room_to_spare() {
        assert!(eager_previews(None));
        assert!(eager_previews(Some(EAGER_PREVIEW_FREE)));
        assert!(!eager_previews(Some(EAGER_PREVIEW_FREE - 1)));
        assert!(!eager_previews(Some(15 * 1024 * 1024 * 1024)));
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

    #[test]
    fn importing_a_parent_folder_does_not_take_photos_from_a_child_shoot() {
        let photos_dir = tempfile::tempdir().unwrap();
        let data_dir = tempfile::tempdir().unwrap();
        let child = photos_dir.path().join("100EOSR5");
        fs::create_dir(&child).unwrap();
        jpeg(&child.join("a.jpg"));
        jpeg(&child.join("b.jpg"));
        jpeg(&photos_dir.path().join("c.jpg"));
        let library = Library::open(data_dir.path()).unwrap();
        let shoot = library.import_folder(&child).unwrap();
        let photos = library.photos(&shoot.id).unwrap();
        library
            .apply_marks(&[mark(&photos[0].id, -1, 0, None)])
            .unwrap();

        let parent = library.import_folder(photos_dir.path()).unwrap();

        let photos = library.photos(&shoot.id).unwrap();
        assert_eq!(photos.len(), 2);
        assert_eq!(photos[0].flag, -1);
        assert_eq!(library.photos(&parent.id).unwrap().len(), 1);
    }

    #[test]
    fn the_holding_folder_is_not_imported_as_a_shoot() {
        let photos_dir = tempfile::tempdir().unwrap();
        let data_dir = tempfile::tempdir().unwrap();
        let held = photos_dir
            .path()
            .join(crate::holding::HOLDING_DIR)
            .join("f1");
        fs::create_dir_all(&held).unwrap();
        jpeg(&held.join("a.jpg"));
        let library = Library::open(data_dir.path()).unwrap();

        let refused = library.import_folder(&held).unwrap_err();

        assert!(refused.to_string().contains("holding-folder"), "{refused}");
        assert!(library.shoots().unwrap().is_empty());
    }

    #[test]
    fn photos_can_be_read_while_a_write_transaction_is_open() {
        let photos_dir = tempfile::tempdir().unwrap();
        let data_dir = tempfile::tempdir().unwrap();
        jpeg(&photos_dir.path().join("a.jpg"));
        let library = std::sync::Arc::new(Library::open(data_dir.path()).unwrap());
        let shoot = library.import_folder(photos_dir.path()).unwrap();
        let (sender, receiver) = std::sync::mpsc::channel();

        let writer = library.db();
        writer.execute_batch("BEGIN IMMEDIATE").unwrap();
        let (reader, id) = (library.clone(), shoot.id.clone());
        std::thread::spawn(move || {
            let _ = sender.send(reader.photos(&id).map(|photos| photos.len()).ok());
        });
        let read = receiver.recv_timeout(std::time::Duration::from_secs(1));
        writer.execute_batch("ROLLBACK").unwrap();
        drop(writer);

        assert_eq!(read, Ok(Some(1)));
    }

    #[test]
    fn reimport_with_unreadable_folder_keeps_every_mark() {
        let photos_dir = tempfile::tempdir().unwrap();
        let data_dir = tempfile::tempdir().unwrap();
        for folder in ["100EOSR5", "101EOSR5"] {
            fs::create_dir(photos_dir.path().join(folder)).unwrap();
            for name in ["a.jpg", "b.jpg", "c.jpg"] {
                jpeg(&photos_dir.path().join(folder).join(name));
            }
        }
        let library = Library::open(data_dir.path()).unwrap();
        let shoot = library.import_folder(photos_dir.path()).unwrap();
        let marks: Vec<MarkUpdate> = library
            .photos(&shoot.id)
            .unwrap()
            .iter()
            .map(|photo| mark(&photo.id, -1, 3, Some("red")))
            .collect();
        library.apply_marks(&marks).unwrap();

        // The drive drops out while the second folder is being listed: the
        // scan returns the first folder's photos and says what it missed.
        let root = fs::canonicalize(photos_dir.path()).unwrap();
        let mut scan = scan_folder(&root);
        scan.photos
            .retain(|photo| photo.jpeg.parent().unwrap().ends_with("100EOSR5"));
        scan.unreadable.push(root.join("101EOSR5"));
        let again = library.import_scanned(&root, scan).unwrap();

        assert_eq!(again.unreadable, 1);
        let photos = library.photos(&shoot.id).unwrap();
        assert_eq!(photos.len(), 6);
        assert!(photos.iter().all(
            |photo| (photo.flag, photo.rating, photo.color.as_deref()) == (-1, 3, Some("red"))
        ));
    }

    #[test]
    fn a_photo_that_cannot_be_looked_at_stops_photos_dropping_out() {
        let photos_dir = tempfile::tempdir().unwrap();
        let data_dir = tempfile::tempdir().unwrap();
        jpeg(&photos_dir.path().join("a.jpg"));
        jpeg(&photos_dir.path().join("b.jpg"));
        let library = Library::open(data_dir.path()).unwrap();
        let shoot = library.import_folder(photos_dir.path()).unwrap();

        // Listed by the scan, gone (or unreachable) when its facts are read.
        let root = fs::canonicalize(photos_dir.path()).unwrap();
        let mut scan = scan_folder(&root);
        scan.photos.retain(|photo| photo.jpeg.ends_with("a.jpg"));
        scan.photos.push(ScannedPhoto {
            jpeg: root.join("vanished.jpg"),
            raw: None,
        });
        let again = library.import_scanned(&root, scan).unwrap();

        assert_eq!(again.unreadable, 1);
        assert_eq!(library.photos(&shoot.id).unwrap().len(), 2);
    }

    fn a_subject(score: u8) -> Subject {
        Subject {
            category: analyze::scorecard::Category::Car,
            score,
            area: Some([0.25, 0.25, 0.5, 0.5]),
            parts: vec![analyze::scorecard::Scored {
                part: analyze::scorecard::Part::Crisp,
                value: 0.5,
                points: 15.0,
                lost: 15.0,
            }],
            look: Some(vec![0.6, 0.8]),
            sharp: Some(0.5),
            edge: Some(3.5),
            racing: None,
            judged: true,
        }
    }

    #[test]
    fn cars_stored_without_the_judge_wait_for_it_once_it_is_there() {
        let photos_dir = tempfile::tempdir().unwrap();
        let data_dir = tempfile::tempdir().unwrap();
        for name in ["a.jpg", "b.jpg", "c.jpg", "d.jpg"] {
            jpeg(&photos_dir.path().join(name));
        }
        let shoot = {
            // A run without the judge (its files missing, or it would not
            // load), and one photo where it was there and failed.
            let library = Library::open(data_dir.path()).unwrap();
            let shoot = library.import_folder(photos_dir.path()).unwrap();
            let waiting = library.subjects_pending(&shoot.id, "OWLv2", false).unwrap();
            let unjudged = Subject {
                look: None,
                sharp: None,
                judged: false,
                ..a_subject(90)
            };
            let person = Subject {
                category: Category::People,
                ..unjudged.clone()
            };
            library
                .store_subject(&waiting[0], "OWLv2", &unjudged)
                .unwrap();
            library
                .store_subject(&waiting[1], "OWLv2", &person)
                .unwrap();
            library
                .store_subject(&waiting[2], "OWLv2", &a_subject(88))
                .unwrap();
            library
                .store_subject(&waiting[3], "OWLv2", &unjudged)
                .unwrap();
            // Without the judge there is nothing more to do.
            assert!(library
                .subjects_pending(&shoot.id, "OWLv2", false)
                .unwrap()
                .is_empty());
            shoot
        };

        // Opened again with the judge there: the two cars it did not see wait
        // for it, the person (whose captions are about cars) and the judged
        // car do not.
        let library = Library::open(data_dir.path()).unwrap();
        let waiting = library.subjects_pending(&shoot.id, "OWLv2", true).unwrap();
        let names: Vec<_> = waiting
            .iter()
            .map(|job| {
                (
                    job.jpeg.file_name().unwrap().to_string_lossy().into_owned(),
                    job.rejudge,
                )
            })
            .collect();
        assert_eq!(
            names,
            [("a.jpg".to_string(), true), ("d.jpg".to_string(), true)]
        );
        let photos = library.photos(&shoot.id).unwrap();
        assert!(!photos[0].subject.as_ref().unwrap().judged);
        assert!(photos[2].subject.as_ref().unwrap().judged);

        // Judged now: nothing waits.
        for job in &waiting {
            library.store_subject(job, "OWLv2", &a_subject(70)).unwrap();
        }
        assert!(library
            .subjects_pending(&shoot.id, "OWLv2", true)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn cars_judged_before_the_judge_was_recorded_are_not_judged_again() {
        let data_dir = tempfile::tempdir().unwrap();
        library_at(data_dir.path(), MIGRATIONS.len() - 1);
        {
            let connection = Connection::open(data_dir.path().join("library.sqlite")).unwrap();
            connection
                .execute_batch(&format!(
                    "INSERT INTO photos (id, shoot_id, jpeg_path, file_size, modified_at, derive_key)
                     VALUES ('q', 's', 'G:\\f1\\B.JPG', 1, 0, 'k');
                     INSERT INTO subjects (photo_id, derive_key, version, model, category, score, parts, look)
                     VALUES ('p', 'k', {SUBJECT_VERSION}, 'OWLv2', 'car', 80, '[]', x'0000803f'),
                            ('q', 'k', {SUBJECT_VERSION}, 'OWLv2', 'car', 80, '[]', NULL);"
                ))
                .unwrap();
        }

        let library = Library::open(data_dir.path()).unwrap();

        // `p` has the embedding only the judge leaves; `q` does not.
        let waiting = library.subjects_pending("s", "OWLv2", true).unwrap();
        let ids: Vec<&str> = waiting.iter().map(|job| job.photo_id.as_str()).collect();
        assert_eq!(ids, ["q"]);
    }

    #[test]
    fn people_scored_with_the_judge_about_cars_are_looked_at_again() {
        let data_dir = tempfile::tempdir().unwrap();
        library_at(data_dir.path(), MIGRATIONS.len() - 1);
        {
            // `p` a person the judge looked at, `q` one it did not, `r` a car
            // it looked at. Keys long enough for the cache's folders.
            let connection = Connection::open(data_dir.path().join("library.sqlite")).unwrap();
            connection
                .execute_batch(&format!(
                    "UPDATE photos SET derive_key = 'k0p' WHERE id = 'p';
                     INSERT INTO photos (id, shoot_id, jpeg_path, file_size, modified_at, derive_key)
                     VALUES ('q', 's', 'G:\\f1\\B.JPG', 1, 0, 'k0q'),
                            ('r', 's', 'G:\\f1\\C.JPG', 1, 0, 'k0r');
                     INSERT INTO subjects (photo_id, derive_key, version, model, category, score, parts, look)
                     VALUES ('p', 'k0p', {SUBJECT_VERSION}, 'OWLv2', 'people', 40, '[]', x'0000803f'),
                            ('q', 'k0q', {SUBJECT_VERSION}, 'OWLv2', 'people', 40, '[]', NULL),
                            ('r', 'k0r', {SUBJECT_VERSION}, 'OWLv2', 'car', 80, '[]', x'0000803f');"
                ))
                .unwrap();
        }

        let library = Library::open(data_dir.path()).unwrap();

        // Only `p` waits for the detector, with the judge here or not: its
        // score is worked out again from the photo.
        for judge in [false, true] {
            let waiting = library.subjects_pending("s", "OWLv2", judge).unwrap();
            let ids: Vec<(&str, bool)> = waiting
                .iter()
                .map(|job| (job.photo_id.as_str(), job.rejudge))
                .collect();
            assert_eq!(ids, [("p", false)], "judge: {judge}");
        }
        // Its old result is shown until then.
        let photos = library.photos("s").unwrap();
        let shown: Vec<Option<(Category, u8)>> = photos
            .iter()
            .map(|photo| {
                photo
                    .subject
                    .as_ref()
                    .map(|subject| (subject.category, subject.score))
            })
            .collect();
        assert_eq!(
            shown,
            [
                Some((Category::People, 40)),
                Some((Category::People, 40)),
                Some((Category::Car, 80))
            ]
        );
    }

    #[test]
    fn a_collection_keeps_the_name_it_is_given() {
        let photos_dir = tempfile::tempdir().unwrap();
        let data_dir = tempfile::tempdir().unwrap();
        // Two liveries, seven frames of each, and a photo with no car in it.
        for index in 0..14 {
            jpeg(&photos_dir.path().join(format!("car{index:02}.jpg")));
        }
        jpeg(&photos_dir.path().join("view.jpg"));
        let (shoot, first) = {
            let library = Library::open(data_dir.path()).unwrap();
            let shoot = library.import_folder(photos_dir.path()).unwrap();
            let waiting = library.subjects_pending(&shoot.id, "OWLv2", false).unwrap();
            for (index, job) in waiting.iter().take(14).enumerate() {
                let mut look = vec![3.0, 0.0, 0.0, 0.0, 0.0, 0.0];
                look[1 + index / 7] = 1.0;
                look[3 + index % 3] = 0.2;
                let car = Subject {
                    look: Some(look),
                    ..a_subject(90)
                };
                library.store_subject(job, "OWLv2", &car).unwrap();
            }
            let found = library.car_collections(&shoot.id).unwrap();
            assert!(!found.is_empty());
            assert!(found.iter().all(|collection| collection.name.is_none()));
            let first = found[0].photos[0].clone();

            let named = library
                .name_collection(&shoot.id, &first, "  Mercedes  ")
                .unwrap();
            assert_eq!(named[0].name.as_deref(), Some("Mercedes"));
            // Named again by another of its photos: one name, not two.
            let other = found[0].photos[5].clone();
            let renamed = library.name_collection(&shoot.id, &other, "AMG").unwrap();
            assert_eq!(renamed[0].name.as_deref(), Some("AMG"));
            // A photo that is in no collection has nothing to name.
            let view = library.photos(&shoot.id).unwrap()[14].id.clone();
            let refused = library.name_collection(&shoot.id, &view, "x").unwrap_err();
            assert_eq!(refused.to_string(), "no-collection");
            (shoot, first)
        };

        // The name is in the library, not in memory.
        let library = Library::open(data_dir.path()).unwrap();
        let found = library.car_collections(&shoot.id).unwrap();
        assert_eq!(found[0].name.as_deref(), Some("AMG"));
        // An empty name takes it away.
        let cleared = library.name_collection(&shoot.id, &first, " ").unwrap();
        assert_eq!(cleared[0].name, None);
    }

    #[test]
    fn cars_stored_earlier_are_asked_whether_they_are_racing_cars() {
        let photos_dir = tempfile::tempdir().unwrap();
        let data_dir = tempfile::tempdir().unwrap();
        jpeg(&photos_dir.path().join("a.jpg"));
        jpeg(&photos_dir.path().join("b.jpg"));
        let library = Library::open(data_dir.path()).unwrap();
        let shoot = library.import_folder(photos_dir.path()).unwrap();
        let waiting = library.subjects_pending(&shoot.id, "OWLv2", false).unwrap();
        let fence = Subject {
            look: Some(vec![0.8, 0.6]),
            ..a_subject(70)
        };
        library
            .store_subject(&waiting[0], "OWLv2", &a_subject(88))
            .unwrap();
        library.store_subject(&waiting[1], "OWLv2", &fence).unwrap();

        // The stored look decides; nothing is detected again.
        let filled = library
            .fill_racing(|look| if look[0] > 0.7 { 0.1 } else { 0.9 })
            .unwrap();
        assert_eq!(filled, (2, 1));
        let photos = library.photos(&shoot.id).unwrap();
        let car = photos[0].subject.as_ref().unwrap();
        assert_eq!((car.category, car.racing), (Category::Car, Some(0.9)));
        // Under the line it is a scene, and no longer among the cars.
        let scene = photos[1].subject.as_ref().unwrap();
        assert_eq!((scene.category, scene.racing), (Category::Scene, Some(0.1)));
        assert_eq!(library.car_looks(&shoot.id).unwrap().len(), 1);
        // Asked once: a second pass finds nothing to do and no photo waits.
        assert_eq!(library.fill_racing(|_| 0.0).unwrap(), (0, 0));
        assert!(library
            .subjects_pending(&shoot.id, "OWLv2", false)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn subject_results_are_stored_once_per_version() {
        let photos_dir = tempfile::tempdir().unwrap();
        let data_dir = tempfile::tempdir().unwrap();
        jpeg(&photos_dir.path().join("a.jpg"));
        jpeg(&photos_dir.path().join("b.jpg"));
        let library = Library::open(data_dir.path()).unwrap();
        let shoot = library.import_folder(photos_dir.path()).unwrap();

        // Nothing looked at yet: both wait, in the order they are shown.
        let waiting = library.subjects_pending(&shoot.id, "OWLv2", false).unwrap();
        let names: Vec<_> = waiting
            .iter()
            .map(|job| job.jpeg.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["a.jpg", "b.jpg"]);
        assert!(library.photos(&shoot.id).unwrap()[0].subject.is_none());

        library
            .store_subject(&waiting[0], "OWLv2", &a_subject(88))
            .unwrap();

        // Stored: it comes back with the photo and is not asked for again.
        // What the car looks like stays in the library: it is read on its own.
        let shown = |score| {
            Some(Subject {
                look: None,
                ..a_subject(score)
            })
        };
        let photos = library.photos(&shoot.id).unwrap();
        assert_eq!(photos[0].subject, shown(88));
        assert_eq!(photos[1].subject, None);
        let looks = library.car_looks(&shoot.id).unwrap();
        assert_eq!(looks.len(), 1);
        assert_eq!(looks[&photos[0].id], [0.6, 0.8]);
        let waiting = library.subjects_pending(&shoot.id, "OWLv2", false).unwrap();
        assert_eq!(waiting.len(), 1);
        assert_eq!(waiting[0].photo_id, photos[1].id);
        // Storing again replaces the result instead of adding one.
        library
            .store_subject(
                &library.subjects_pending(&shoot.id, "YOLOX", false).unwrap()[0],
                "YOLOX",
                &a_subject(60),
            )
            .unwrap();
        assert_eq!(library.photos(&shoot.id).unwrap()[0].subject, shown(60));
        // Another model has not looked at it; the first one would look again.
        assert_eq!(
            library
                .subjects_pending(&shoot.id, "OWLv2", false)
                .unwrap()
                .len(),
            2
        );
        assert_eq!(
            library
                .subjects_pending(&shoot.id, "YOLOX", false)
                .unwrap()
                .len(),
            1
        );

        // The file changed: the result belonged to the old one.
        RgbImage::from_pixel(80, 60, Rgb([10, 20, 30]))
            .save(photos_dir.path().join("a.jpg"))
            .unwrap();
        library.import_folder(photos_dir.path()).unwrap();
        assert_eq!(library.photos(&shoot.id).unwrap()[0].subject, None);
        assert_eq!(
            library
                .subjects_pending(&shoot.id, "YOLOX", false)
                .unwrap()
                .len(),
            2
        );
    }

    /// A library as a build that knew the first `steps` migrations left it,
    /// with one rejected photo in it.
    fn library_at(data_dir: &Path, steps: usize) {
        let connection = Connection::open(data_dir.join("library.sqlite")).unwrap();
        connection
            .pragma_update(None, "journal_mode", "WAL")
            .unwrap();
        for sql in &MIGRATIONS[..steps] {
            connection.execute_batch(sql).unwrap();
        }
        connection
            .pragma_update(None, "user_version", steps)
            .unwrap();
        connection
            .execute_batch(
                "INSERT INTO shoots (id, root, name, imported_at) VALUES ('s', 'G:\\f1', 'f1', 0);
                 INSERT INTO photos (id, shoot_id, jpeg_path, file_size, modified_at, derive_key, flag)
                 VALUES ('p', 's', 'G:\\f1\\A.JPG', 1, 0, 'k', -1);",
            )
            .unwrap();
    }

    fn backups(data_dir: &Path) -> Vec<PathBuf> {
        let mut found: Vec<PathBuf> = fs::read_dir(data_dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "bak"))
            .collect();
        found.sort();
        found
    }

    #[test]
    fn a_library_is_copied_before_it_is_migrated() {
        let data_dir = tempfile::tempdir().unwrap();
        let older = MIGRATIONS.len() - 1;
        library_at(data_dir.path(), older);

        let library = Library::open(data_dir.path()).unwrap();
        drop(library);

        let copies = backups(data_dir.path());
        assert_eq!(copies.len(), 1, "{copies:?}");
        let name = copies[0]
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert!(
            name.starts_with(&format!("library.sqlite.v{older}-")),
            "{name}"
        );
        // The copy is the library as it was, decisions and all.
        let copy = Connection::open(&copies[0]).unwrap();
        let version: usize = copy
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        let flag: i8 = copy
            .query_row("SELECT flag FROM photos WHERE id = 'p'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!((version, flag), (older, -1));
        drop(copy);

        // Up to date, or new: nothing to copy.
        Library::open(data_dir.path()).unwrap();
        assert_eq!(backups(data_dir.path()).len(), 1);
        let fresh = tempfile::tempdir().unwrap();
        Library::open(fresh.path()).unwrap();
        assert!(backups(fresh.path()).is_empty());
    }

    #[test]
    fn a_library_written_by_a_newer_build_is_refused_not_changed() {
        let data_dir = tempfile::tempdir().unwrap();
        library_at(data_dir.path(), MIGRATIONS.len());
        let newer = MIGRATIONS.len() + 1;
        Connection::open(data_dir.path().join("library.sqlite"))
            .unwrap()
            .pragma_update(None, "user_version", newer)
            .unwrap();

        let refused = Library::open(data_dir.path()).err().expect("refused");

        assert!(
            refused.to_string().starts_with(LIBRARY_TOO_NEW),
            "{refused:#}"
        );
        let connection = Connection::open(data_dir.path().join("library.sqlite")).unwrap();
        let version: usize = connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, newer);
    }
}
