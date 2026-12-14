//! Finishing a shoot: rejected photos go to the Recycle Bin as whole photos
//! (JPEG, RAW and sidecars together) and the marks on the rest go into XMP
//! sidecars. Both happen only when the caller asks, and each run is recorded
//! so that it can be taken back.
//!
//! Nothing here deletes or overwrites a photo. The only files written next to
//! photos are `.xmp` sidecars; the copies kept for undo live in the library's
//! own data folder.

use std::collections::{HashMap, VecDeque};
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, Context, Result};
use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::formats::is_raw;
use crate::library::{hash_hex, unix_now, Library, Photo};
use crate::recycle::{
    batch_refusals, BinEntry, RecycleBin, RecycleOutcome, Refusal, RestoreOutcome, Volume,
};
use crate::xmp::{self, LabelNames, SidecarMarks, XmpError};

/// What finishing a shoot would do, for the confirmation page.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FinishPlan {
    pub kept: u32,
    pub rejected: u32,
    pub unflagged: u32,
    /// Files of the rejected photos (JPEG, RAW, sidecars) and their total size.
    pub recycle_files: u32,
    pub recycle_bytes: u64,
    /// Why the rejects cannot go to the Recycle Bin, if they cannot.
    pub recycle_refused: Option<Refusal>,
    /// Rejected photos whose JPEG is no longer in the folder.
    pub missing: u32,
    /// Photos whose marks would go into a sidecar, and how many of those
    /// sidecars exist already and would be merged.
    pub sidecars: u32,
    pub sidecars_existing: u32,
    /// Marked photos without a RAW. Lightroom does not read a sidecar for a
    /// JPEG, so nothing is written for them.
    pub jpeg_only: u32,
    /// Why sidecars cannot be written, if they cannot.
    pub write_refused: Option<Refusal>,
    /// A fingerprint of what was counted: every photo's marks and the files
    /// of the rejected ones. [`Library::finish_confirmed`] runs only while
    /// the shoot still gives the same one, so what happens is what was shown.
    pub token: String,
}

/// The error of [`Library::finish_confirmed`] when the shoot is no longer
/// what the confirmed plan counted.
pub const PLAN_CHANGED: &str = "plan-changed";

/// Where rejected photos are moved to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Destination {
    /// The folder `确定删除` at the root of the photos' volume: see
    /// [`crate::holding`]. It has no size limit.
    #[default]
    Holding,
    /// The Windows Recycle Bin, for runs that fit in it.
    RecycleBin,
}

impl Destination {
    fn as_str(self) -> &'static str {
        match self {
            Self::Holding => "holding",
            Self::RecycleBin => "bin",
        }
    }

    fn from_stored(text: &str) -> Self {
        match text {
            "holding" => Self::Holding,
            _ => Self::RecycleBin,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FinishOptions {
    pub recycle: bool,
    pub write_sidecars: bool,
    #[serde(default)]
    pub label_names: LabelNames,
    /// Where the rejects go. The caller hands [`Library::finish`] the bin
    /// that goes with it; it is recorded so that undo uses the same one.
    #[serde(default)]
    pub destination: Destination,
}

/// A photo or sidecar that was left as it was, and why: a short code where
/// the interface has words for it, otherwise the system's own message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Problem {
    pub file_name: String,
    pub reason: String,
}

impl Problem {
    pub(crate) fn new(path: &Path, reason: impl Into<String>) -> Self {
        Self {
            file_name: path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            reason: reason.into(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FinishReport {
    /// The record to hand to [`Library::undo_finish`]; `None` when nothing changed.
    pub batch_id: Option<String>,
    pub recycled_photos: u32,
    pub recycled_files: u32,
    pub recycled_bytes: u64,
    pub recycle_refused: Option<Refusal>,
    /// Rejected photos left in place because one of their files would not move.
    pub recycle_failed: Vec<Problem>,
    /// Rejected photos not reached after a refusal.
    pub recycle_skipped: u32,
    /// Files that are neither in place nor known to be in the bin. Expected
    /// to stay empty; anything here needs the user's attention.
    pub lost: Vec<String>,
    pub sidecars_created: u32,
    pub sidecars_merged: u32,
    /// Sidecars that already said the same.
    pub sidecars_unchanged: u32,
    pub sidecar_failed: Vec<Problem>,
    pub jpeg_only: u32,
    pub write_refused: Option<Refusal>,
}

/// The latest run of a shoot that can still be taken back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FinishSummary {
    pub batch_id: String,
    pub created_at: i64,
    pub recycled_photos: u32,
    pub recycled_files: u32,
    pub recycled_bytes: u64,
    pub sidecars: u32,
    /// Where the run moved its rejects.
    pub destination: Destination,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoReport {
    pub restored_photos: u32,
    pub restored_files: u32,
    /// Files still in the bin (their place is taken) or gone from it.
    pub not_restored: Vec<Problem>,
    pub sidecars_reverted: u32,
    /// Sidecars left as they are: changed by another program since, or
    /// created by FrameScout on a volume without a Recycle Bin.
    pub sidecars_kept: Vec<Problem>,
    /// Everything that could be taken back has been.
    pub complete: bool,
}

/// What is in a folder. Windows file names are case-insensitive, so lookups
/// go by lower-case name.
#[derive(Default)]
struct Folder {
    names: HashMap<String, PathBuf>,
    /// How many files that are not sidecars share each lower-case stem.
    stems: HashMap<String, u32>,
    /// The RAW files of each lower-case stem, in name order.
    raws: HashMap<String, Vec<PathBuf>>,
}

#[derive(Default)]
struct Folders(HashMap<PathBuf, Folder>);

impl Folders {
    fn of(&mut self, folder: &Path) -> &Folder {
        self.0.entry(folder.to_path_buf()).or_insert_with(|| {
            let mut index = Folder::default();
            for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
                if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
                    continue;
                }
                let path = entry.path();
                let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                    continue;
                };
                if !has_extension(&path, "xmp") {
                    if let Some(stem) = lower_stem(&path) {
                        if is_raw(&path) {
                            index
                                .raws
                                .entry(stem.clone())
                                .or_default()
                                .push(path.clone());
                        }
                        *index.stems.entry(stem).or_default() += 1;
                    }
                }
                index.names.insert(name.to_lowercase(), path);
            }
            for raws in index.raws.values_mut() {
                raws.sort();
            }
            index
        })
    }
}

fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension()
        .is_some_and(|found| found.eq_ignore_ascii_case(extension))
}

fn lower_stem(path: &Path) -> Option<String> {
    Some(path.file_stem()?.to_str()?.to_lowercase())
}

/// The volume each folder is on, asked once per folder.
struct Volumes<'a> {
    bin: &'a dyn RecycleBin,
    seen: HashMap<PathBuf, Volume>,
}

impl<'a> Volumes<'a> {
    fn new(bin: &'a dyn RecycleBin) -> Self {
        Self {
            bin,
            seen: HashMap::new(),
        }
    }

    fn of(&mut self, file: &Path) -> &Volume {
        let folder = file.parent().unwrap_or(file).to_path_buf();
        self.seen
            .entry(folder)
            .or_insert_with(|| self.bin.volume(file))
    }

    /// Why these files may not all go to the Recycle Bin in one run, if so:
    /// a volume without a bin, or a bin without room for all of them.
    fn refuses_recycle(&mut self, files: &[PathBuf]) -> Option<Refusal> {
        for file in files {
            self.of(file);
        }
        let checked: Vec<(&Path, u64, &Volume)> = files
            .iter()
            .map(|file| {
                let folder = file.parent().unwrap_or(file);
                (file.as_path(), file_size(file), &self.seen[folder])
            })
            .collect();
        batch_refusals(&checked).map(|refusals| refusals[0])
    }
}

/// The files that make up one photo, as they are on disk now.
struct PhotoFiles {
    jpeg: PathBuf,
    /// The RAW a sidecar is named after.
    raw: Option<PathBuf>,
    /// Further RAW files of the same name, such as a DNG next to a CR3.
    other_raws: Vec<PathBuf>,
    sidecars: Vec<PathBuf>,
}

impl PhotoFiles {
    fn all(self) -> Vec<PathBuf> {
        let mut files = vec![self.jpeg];
        files.extend(self.raw);
        files.extend(self.other_raws);
        files.extend(self.sidecars);
        files
    }
}

/// `None` when the JPEG is no longer in its folder.
fn photo_files(folders: &mut Folders, photo: &Photo) -> Option<PhotoFiles> {
    let listed = PathBuf::from(&photo.jpeg_path);
    let folder = folders.of(listed.parent()?);
    let find = |name: &str| folder.names.get(&name.to_lowercase()).cloned();
    let name_of = |path: &Path| Some(path.file_name()?.to_str()?.to_string());

    let jpeg = find(&name_of(&listed)?)?;
    let stem = lower_stem(&jpeg)?;
    // The RAW the library paired at import comes first when it is still
    // there. Every RAW of the same name that is in the folder now belongs to
    // the photo as well: one copied in after the import must not be left
    // behind when its JPEG goes, nor miss its sidecar.
    let mut raws: Vec<PathBuf> = photo
        .raw_path
        .as_deref()
        .and_then(|raw| name_of(Path::new(raw)))
        .and_then(|name| find(&name))
        .into_iter()
        .collect();
    for raw in folder.raws.get(&stem).into_iter().flatten() {
        if !raws.contains(raw) {
            raws.push(raw.clone());
        }
    }

    let mut sidecars = Vec::new();
    // A sidecar named after the whole file (`IMG_1.CR3.xmp`) can only be this photo's.
    for owner in std::iter::once(&jpeg).chain(&raws) {
        sidecars.extend(name_of(owner).and_then(|name| find(&format!("{name}.xmp"))));
    }
    // `IMG_1.xmp` is this photo's unless another file in the folder shares the name.
    let own = 1 + raws.len() as u32;
    if folder.stems.get(&stem).copied().unwrap_or(0) <= own {
        sidecars.extend(find(&format!("{stem}.xmp")));
    }
    let mut raws = raws.into_iter();
    Some(PhotoFiles {
        jpeg,
        raw: raws.next(),
        other_raws: raws.collect(),
        sidecars,
    })
}

/// What writing a photo's marks comes to.
enum SidecarTarget {
    /// No marks to write, or the photo is no longer in its folder.
    Nothing,
    /// Marked, but without a RAW there is no sidecar Lightroom would read.
    JpegOnly,
    Write {
        path: PathBuf,
        exists: bool,
        marks: SidecarMarks,
    },
}

fn sidecar_target(folders: &mut Folders, photo: &Photo, names: LabelNames) -> SidecarTarget {
    let marks = SidecarMarks::new(photo.flag, photo.rating, photo.color.as_deref(), names);
    if marks.is_empty() {
        return SidecarTarget::Nothing;
    }
    let Some(files) = photo_files(folders, photo) else {
        return SidecarTarget::Nothing;
    };
    let Some(raw) = files.raw else {
        return SidecarTarget::JpegOnly;
    };
    // Lightroom's sidecar for `IMG_1.CR3` is `IMG_1.xmp` in the same folder.
    let existing = raw
        .parent()
        .zip(lower_stem(&raw))
        .and_then(|(folder, stem)| {
            folders
                .of(folder)
                .names
                .get(&format!("{stem}.xmp"))
                .cloned()
        });
    match existing {
        Some(path) => SidecarTarget::Write {
            path,
            exists: true,
            marks,
        },
        None => SidecarTarget::Write {
            path: raw.with_extension("xmp"),
            exists: false,
            marks,
        },
    }
}

/// One sidecar to write, worked out before anything is touched.
struct SidecarChange {
    photo_id: String,
    path: PathBuf,
    /// The sidecar as it is now; `None` when it does not exist yet.
    before: Option<Vec<u8>>,
    after: String,
    backup: Option<PathBuf>,
}

/// How many photos go to the shell in one run. What a run moved is recorded
/// before the next one starts, so a crash loses track of one run at most.
const RECYCLE_CHUNK: usize = if cfg!(test) { 2 } else { 64 };

/// The state of a `finish_files` row whose move was written down before it
/// was made and has not been put on record since.
const MOVING: i64 = 3;

/// After this many runs in a row that moved nothing, the rest is left alone:
/// whatever blocks these photos blocks the others too.
const FRUITLESS_RUNS: usize = 3;

/// A note in the data folder, next to the copy of a sidecar's old bytes, that
/// exists exactly while that sidecar is being overwritten. Found later, it
/// means the write was cut off and the sidecar may be damaged.
fn writing_note(backup: &Path) -> PathBuf {
    backup.with_extension("writing")
}

/// Whether the drive a file is on is connected. A drive that is away is not
/// an empty bin or a missing file: whatever is on it waits for it to return.
fn volume_is_there(path: &Path) -> bool {
    path.ancestors()
        .last()
        .is_none_or(|root| root.as_os_str().is_empty() || root.exists())
}

fn file_size(path: &Path) -> u64 {
    fs::metadata(path).map_or(0, |metadata| metadata.len())
}

fn hash_bytes(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

/// Puts `bytes` into a sidecar and reads them back. An existing sidecar gets
/// its old bytes back if anything goes wrong; a new one is only ever created,
/// never written over a file that appeared in the meantime.
fn write_sidecar(path: &Path, before: Option<&[u8]>, bytes: &[u8]) -> Result<()> {
    let mut options = OpenOptions::new();
    match before {
        Some(_) => options.write(true).truncate(true),
        None => options.write(true).create_new(true),
    };
    let written = options
        .open(path)
        .and_then(|mut file| {
            file.write_all(bytes)?;
            file.sync_all()
        })
        .map_err(anyhow::Error::from)
        .and_then(|()| match fs::read(path) {
            Ok(found) if found == bytes => Ok(()),
            Ok(_) => Err(anyhow!("the sidecar reads back differently")),
            Err(error) => Err(error.into()),
        });
    if let (Err(_), Some(before)) = (&written, before) {
        // Best effort; the copy in the data folder is still there either way.
        let _ = fs::write(path, before);
    }
    written
}

/// Counts what finishing these photos would do, without changing anything.
fn plan_of(photos: &[Photo], bin: &dyn RecycleBin) -> FinishPlan {
    use std::fmt::Write as _;
    let mut folders = Folders::default();
    let mut volumes = Volumes::new(bin);
    let mut plan = FinishPlan::default();
    let mut rejects: Vec<PathBuf> = Vec::new();
    let mut fingerprint = String::new();
    for photo in photos {
        let _ = writeln!(
            fingerprint,
            "{}:{}:{}:{}",
            photo.id,
            photo.flag,
            photo.rating,
            photo.color.as_deref().unwrap_or("")
        );
        if photo.flag == -1 {
            plan.rejected += 1;
            let Some(files) = photo_files(&mut folders, photo) else {
                plan.missing += 1;
                continue;
            };
            for file in files.all() {
                plan.recycle_files += 1;
                let size = file_size(&file);
                plan.recycle_bytes += size;
                let _ = writeln!(fingerprint, "{}:{size}", file.display());
                rejects.push(file);
            }
            continue;
        }
        if photo.flag == 1 {
            plan.kept += 1;
        } else {
            plan.unflagged += 1;
        }
        match sidecar_target(&mut folders, photo, LabelNames::default()) {
            SidecarTarget::Nothing => {}
            SidecarTarget::JpegOnly => plan.jpeg_only += 1,
            SidecarTarget::Write { path, exists, .. } => {
                plan.sidecars += 1;
                plan.sidecars_existing += u32::from(exists);
                if plan.write_refused.is_none() {
                    plan.write_refused = volumes.of(&path).refuses_write(&path);
                }
            }
        }
    }
    plan.recycle_refused = volumes.refuses_recycle(&rejects);
    plan.token = hash_hex(&fingerprint);
    plan
}

impl Library {
    /// Counts what [`Library::finish`] would do, without changing anything.
    pub fn finish_plan(&self, shoot_id: &str, bin: &dyn RecycleBin) -> Result<FinishPlan> {
        self.settle_moves()?;
        Ok(plan_of(&self.photos(shoot_id)?, bin))
    }

    /// Finishes a shoot as the user confirmed it: `token` is the one of the
    /// plan they were shown. If a mark or a file has changed since (a card
    /// import adding photos, a mark that did not get stored), nothing is
    /// done and the error is [`PLAN_CHANGED`].
    pub fn finish_confirmed(
        &self,
        shoot_id: &str,
        options: &FinishOptions,
        token: &str,
        bin: &dyn RecycleBin,
        progress: &dyn Fn(u32, u32),
    ) -> Result<FinishReport> {
        if self.shoot(shoot_id)?.is_none() {
            return Err(anyhow!("unknown shoot {shoot_id}"));
        }
        self.settle_moves()?;
        let photos = self.photos(shoot_id)?;
        if plan_of(&photos, bin).token != token {
            return Err(anyhow!(PLAN_CHANGED));
        }
        self.finish_photos(shoot_id, photos, options, bin, progress)
    }

    /// Where the run `batch_id` moved its rejects: undo must go through the
    /// same place.
    pub fn finish_destination(&self, batch_id: &str) -> Result<Destination> {
        let stored: String = self
            .db()
            .query_row(
                "SELECT destination FROM finish_batches WHERE id = ?1",
                params![batch_id],
                |row| row.get(0),
            )
            .map_err(|_| anyhow!("unknown finishing run {batch_id}"))?;
        Ok(Destination::from_stored(&stored))
    }

    /// Finishes a shoot as it is now. The interface goes through
    /// [`Library::finish_confirmed`].
    pub fn finish(
        &self,
        shoot_id: &str,
        options: &FinishOptions,
        bin: &dyn RecycleBin,
    ) -> Result<FinishReport> {
        if self.shoot(shoot_id)?.is_none() {
            return Err(anyhow!("unknown shoot {shoot_id}"));
        }
        self.settle_moves()?;
        let photos = self.photos(shoot_id)?;
        self.finish_photos(shoot_id, photos, options, bin, &|_, _| {})
    }

    fn finish_photos(
        &self,
        shoot_id: &str,
        photos: Vec<Photo>,
        options: &FinishOptions,
        bin: &dyn RecycleBin,
        progress: &dyn Fn(u32, u32),
    ) -> Result<FinishReport> {
        let moment = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        let batch_id = hash_hex(&format!("{shoot_id}:{moment}"));
        self.db().execute(
            "INSERT INTO finish_batches (id, shoot_id, created_at, destination)
             VALUES (?1, ?2, ?3, ?4)",
            params![batch_id, shoot_id, unix_now(), options.destination.as_str()],
        )?;

        let mut report = FinishReport::default();
        let mut folders = Folders::default();
        let mut volumes = Volumes::new(bin);
        if options.write_sidecars {
            self.write_sidecars(
                &batch_id,
                &photos,
                options.label_names,
                &mut folders,
                &mut volumes,
                &mut report,
            )?;
        }
        if options.recycle {
            self.recycle_rejects(
                &batch_id,
                &photos,
                &mut folders,
                &mut volumes,
                &mut report,
                progress,
            )?;
        }

        let db = self.db();
        let recorded: i64 = db.query_row(
            "SELECT (SELECT COUNT(*) FROM finish_files WHERE batch_id = ?1)
                  + (SELECT COUNT(*) FROM finish_sidecars WHERE batch_id = ?1)",
            params![batch_id],
            |row| row.get(0),
        )?;
        if recorded == 0 {
            db.execute(
                "DELETE FROM finish_batches WHERE id = ?1",
                params![batch_id],
            )?;
        } else {
            report.batch_id = Some(batch_id);
        }
        Ok(report)
    }

    fn write_sidecars(
        &self,
        batch_id: &str,
        photos: &[Photo],
        names: LabelNames,
        folders: &mut Folders,
        volumes: &mut Volumes,
        report: &mut FinishReport,
    ) -> Result<()> {
        // 1. Work out every change in memory.
        let mut changes: Vec<SidecarChange> = Vec::new();
        for photo in photos.iter().filter(|photo| photo.flag != -1) {
            let (path, exists, marks) = match sidecar_target(folders, photo, names) {
                SidecarTarget::Nothing => continue,
                SidecarTarget::JpegOnly => {
                    report.jpeg_only += 1;
                    continue;
                }
                SidecarTarget::Write {
                    path,
                    exists,
                    marks,
                } => (path, exists, marks),
            };
            if let Some(refusal) = volumes.of(&path).refuses_write(&path) {
                report.write_refused = Some(refusal);
                continue;
            }
            let (before, after) = if exists {
                let merged = fs::read(&path)
                    .map_err(|error| error.to_string())
                    .and_then(|bytes| {
                        let text = std::str::from_utf8(&bytes)
                            .map_err(|_| XmpError::Encoding.code().to_string())?;
                        let merged =
                            xmp::merge(text, &marks).map_err(|error| error.code().to_string())?;
                        Ok((bytes, merged))
                    });
                match merged {
                    Ok((_, None)) => {
                        report.sidecars_unchanged += 1;
                        continue;
                    }
                    Ok((bytes, Some(after))) => (Some(bytes), after),
                    Err(reason) => {
                        report.sidecar_failed.push(Problem::new(&path, reason));
                        continue;
                    }
                }
            } else {
                (None, xmp::new_sidecar(&marks))
            };
            changes.push(SidecarChange {
                photo_id: photo.id.clone(),
                path,
                before,
                after,
                backup: None,
            });
        }
        if changes.is_empty() {
            return Ok(());
        }

        // 2. Before any sidecar changes: keep the old bytes and a record.
        let backups = self.data_dir().join("undo").join(batch_id);
        fs::create_dir_all(&backups).with_context(|| format!("create {}", backups.display()))?;
        for (index, change) in changes.iter_mut().enumerate() {
            if let Some(before) = &change.before {
                let backup = backups.join(format!("{index}.xmp"));
                fs::write(&backup, before)
                    .with_context(|| format!("write {}", backup.display()))?;
                change.backup = Some(backup);
            }
        }
        {
            let mut db = self.db();
            let tx = db.transaction()?;
            {
                let mut insert = tx.prepare(
                    "INSERT INTO finish_sidecars (batch_id, photo_id, path, backup_path, written)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                )?;
                for change in &changes {
                    insert.execute(params![
                        batch_id,
                        change.photo_id,
                        change.path.to_string_lossy(),
                        change
                            .backup
                            .as_ref()
                            .map(|backup| backup.to_string_lossy().into_owned()),
                        hash_bytes(change.after.as_bytes()),
                    ])?;
                }
            }
            tx.commit()?;
        }

        // 3. Write, then drop the record of anything that did not happen.
        let mut failed: Vec<&SidecarChange> = Vec::new();
        for change in &changes {
            // An existing sidecar is overwritten in place, because nothing
            // else may be written next to a photo. A note marks the time it
            // is not whole, so that a write cut off by a crash is recognised
            // and undone from the copy.
            let note = change.backup.as_deref().map(writing_note);
            if let Some(Err(error)) = note.as_ref().map(|note| fs::write(note, b"")) {
                report
                    .sidecar_failed
                    .push(Problem::new(&change.path, error.to_string()));
                failed.push(change);
                continue;
            }
            let written = write_sidecar(
                &change.path,
                change.before.as_deref(),
                change.after.as_bytes(),
            );
            let Err(error) = written else {
                if let Some(note) = &note {
                    // deletes-own: FrameScout's own note that a sidecar write was in progress.
                    let _ = fs::remove_file(note);
                }
                if change.before.is_some() {
                    report.sidecars_merged += 1;
                } else {
                    report.sidecars_created += 1;
                }
                continue;
            };
            // `write_sidecar` tried to put the old bytes back. If they are
            // not, the sidecar stays on record with its note and its copy,
            // and undoing the run repairs it.
            let as_before = change
                .before
                .as_ref()
                .is_none_or(|before| fs::read(&change.path).is_ok_and(|now| &now == before));
            if as_before {
                if let Some(note) = &note {
                    // deletes-own: FrameScout's own note that a sidecar write was in progress.
                    let _ = fs::remove_file(note);
                }
                report
                    .sidecar_failed
                    .push(Problem::new(&change.path, format!("{error:#}")));
                failed.push(change);
            } else {
                report
                    .sidecar_failed
                    .push(Problem::new(&change.path, "damaged"));
            }
        }
        if !failed.is_empty() {
            let db = self.db();
            let mut remove =
                db.prepare("DELETE FROM finish_sidecars WHERE batch_id = ?1 AND path = ?2")?;
            for change in failed {
                remove.execute(params![batch_id, change.path.to_string_lossy()])?;
            }
        }
        Ok(())
    }

    fn recycle_rejects(
        &self,
        batch_id: &str,
        photos: &[Photo],
        folders: &mut Folders,
        volumes: &mut Volumes,
        report: &mut FinishReport,
        progress: &dyn Fn(u32, u32),
    ) -> Result<()> {
        let bin = volumes.bin;
        let mut groups: Vec<(&Photo, Vec<PathBuf>)> = Vec::new();
        for photo in photos.iter().filter(|photo| photo.flag == -1) {
            match photo_files(folders, photo) {
                Some(files) => groups.push((photo, files.all())),
                None => report
                    .recycle_failed
                    .push(Problem::new(Path::new(&photo.jpeg_path), "missing")),
            }
        }
        // One file on a volume without a bin, or a bin without room for the
        // whole run, refuses all of it before anything has moved.
        let all: Vec<PathBuf> = groups
            .iter()
            .flat_map(|(_, files)| files.iter().cloned())
            .collect();
        if let Some(refusal) = volumes.refuses_recycle(&all) {
            report.recycle_refused = Some(refusal);
            report.recycle_skipped = groups.len() as u32;
            return Ok(());
        }

        let mut queue: VecDeque<&(&Photo, Vec<PathBuf>)> = groups.iter().collect();
        let mut fruitless = 0;
        let total = groups.len() as u32;
        progress(0, total);
        // The shell gets the run a part at a time, and what a part moved goes
        // on record before the next one starts: a crash in the middle of a
        // long run leaves everything before it undoable. The bin stops at the
        // first file that will not move; the photos it did not reach are
        // tried again, as long as that still achieves something.
        while !queue.is_empty() {
            let part: Vec<&(&Photo, Vec<PathBuf>)> =
                queue.drain(..queue.len().min(RECYCLE_CHUNK)).collect();
            let files: Vec<PathBuf> = part
                .iter()
                .flat_map(|(_, files)| files.iter().cloned())
                .collect();
            let sizes: Vec<u64> = files.iter().map(|file| file_size(file)).collect();
            // A bin that can tell where a file will go has the move written
            // down before it is made. If the app dies before the part is on
            // record, `settle_moves` finds out which of them were made.
            self.note_moving(batch_id, &part, &files, &sizes, bin)?;
            let outcomes = bin.recycle(&files);
            // (photo, original path, where it is in the bin, size)
            let mut moved: Vec<(&str, PathBuf, String, u64)> = Vec::new();
            let mut hidden: Vec<&str> = Vec::new();
            let mut unreached = Vec::new();
            let mut stop = false;
            let mut whole = 0;
            let mut at = 0;
            for group in &part {
                let (photo, files) = group;
                let range = at..at + files.len();
                at = range.end;
                let outcomes = outcomes.get(range.clone()).unwrap_or_default();
                let in_bin: Vec<(BinEntry, u64)> = files
                    .iter()
                    .zip(outcomes)
                    .zip(&sizes[range])
                    .filter_map(|((file, outcome), size)| match outcome {
                        RecycleOutcome::Recycled { bin_path } => Some((
                            BinEntry {
                                original: file.clone(),
                                bin_path: bin_path.clone(),
                            },
                            *size,
                        )),
                        _ => None,
                    })
                    .collect();
                if in_bin.len() == files.len() {
                    whole += 1;
                    report.recycled_photos += 1;
                    hidden.push(&photo.id);
                    for (entry, size) in in_bin {
                        report.recycled_files += 1;
                        report.recycled_bytes += size;
                        moved.push((photo.id.as_str(), entry.original, entry.bin_path, size));
                    }
                    continue;
                }
                // Never leave a photo split between its folder and the bin.
                let entries: Vec<BinEntry> =
                    in_bin.iter().map(|(entry, _)| entry.clone()).collect();
                let returned = if entries.is_empty() {
                    Vec::new()
                } else {
                    bin.restore(&entries)
                };
                for ((entry, size), outcome) in in_bin.into_iter().zip(returned) {
                    if !matches!(
                        outcome,
                        RestoreOutcome::Restored | RestoreOutcome::AlreadyThere
                    ) {
                        // Still in the bin: on record, so undo can fetch it.
                        if entry.original == files[0] {
                            hidden.push(&photo.id);
                        }
                        moved.push((photo.id.as_str(), entry.original, entry.bin_path, size));
                    }
                }
                let cause = outcomes
                    .iter()
                    .zip(files)
                    .find(|(outcome, _)| !matches!(outcome, RecycleOutcome::Recycled { .. }));
                match cause {
                    Some((RecycleOutcome::Refused(refusal), _)) => {
                        report.recycle_refused = Some(*refusal);
                        report.recycle_skipped += 1;
                        stop = true;
                    }
                    Some((RecycleOutcome::Lost, file)) => {
                        report.lost.push(file.to_string_lossy().into_owned());
                        stop = true;
                    }
                    Some((RecycleOutcome::Failed(reason), file)) => {
                        report
                            .recycle_failed
                            .push(Problem::new(file, reason.clone()));
                    }
                    _ => unreached.push(*group),
                }
            }
            if let Err(error) = self.record_recycled(batch_id, &moved, &hidden) {
                // Not on record means not undoable: bring this part straight back.
                let entries: Vec<BinEntry> = moved
                    .into_iter()
                    .map(|(_, original, bin_path, _)| BinEntry { original, bin_path })
                    .collect();
                if !entries.is_empty() {
                    bin.restore(&entries);
                }
                return Err(error);
            }

            progress(report.recycled_photos, total);
            fruitless = if whole == 0 { fruitless + 1 } else { 0 };
            let nothing_tried = unreached.len() == part.len();
            if stop || nothing_tried || fruitless >= FRUITLESS_RUNS {
                report.recycle_skipped += (unreached.len() + queue.len()) as u32;
                break;
            }
            for group in unreached.into_iter().rev() {
                queue.push_front(group);
            }
        }
        Ok(())
    }

    /// Writes down, before a part of a run moves, the files of it whose place
    /// in the bin can be told beforehand ([`RecycleBin::places`]). `files`
    /// are the part's files in the order they are handed to the bin, and
    /// asked about together: two of them are never written down at one place,
    /// which would put the wrong file on record if the app died before the
    /// part was recorded.
    fn note_moving(
        &self,
        batch_id: &str,
        part: &[&(&Photo, Vec<PathBuf>)],
        files: &[PathBuf],
        sizes: &[u64],
        bin: &dyn RecycleBin,
    ) -> Result<()> {
        let owners = part
            .iter()
            .flat_map(|(photo, files)| files.iter().map(|_| photo.id.as_str()));
        let noted: Vec<(&str, &Path, String, u64)> = owners
            .zip(files)
            .zip(bin.places(files))
            .zip(sizes)
            .filter_map(|(((owner, file), place), size)| {
                Some((owner, file.as_path(), place?, *size))
            })
            .collect();
        if noted.is_empty() {
            return Ok(());
        }
        let mut db = self.db();
        let tx = db.transaction()?;
        {
            let mut insert = tx.prepare(
                "INSERT INTO finish_files (batch_id, photo_id, original_path, bin_path, size, state)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            for (photo_id, original, place, size) in noted {
                insert.execute(params![
                    batch_id,
                    photo_id,
                    original.to_string_lossy(),
                    place,
                    size as i64,
                    MOVING
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Settles the moves that were written down but never put on record,
    /// because the app died or the library could not be written: a file that
    /// is in the bin goes on record (and its photo is hidden when it is the
    /// JPEG), so undo brings it back; a file still at its place is forgotten.
    /// Files on a drive that is away wait for it. Moves no file.
    pub fn settle_moves(&self) -> Result<()> {
        let mut db = self.db();
        let pending: Vec<(i64, String, String, String, String)> = db
            .prepare(
                "SELECT rowid, batch_id, photo_id, original_path, bin_path
                 FROM finish_files WHERE state = ?1",
            )?
            .query_map(params![MOVING], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            })?
            .collect::<rusqlite::Result<_>>()?;
        if pending.is_empty() {
            return Ok(());
        }
        let tx = db.transaction()?;
        for (row, batch_id, photo_id, original, bin_path) in pending {
            let original = Path::new(&original);
            if !volume_is_there(original) {
                continue;
            }
            match (original.try_exists(), Path::new(&bin_path).try_exists()) {
                (Ok(true), _) => {
                    tx.execute("DELETE FROM finish_files WHERE rowid = ?1", params![row])?;
                }
                (Ok(false), Ok(true)) => {
                    tx.execute(
                        "UPDATE finish_files SET state = 0 WHERE rowid = ?1",
                        params![row],
                    )?;
                    let jpeg: Option<String> = tx
                        .query_row(
                            "SELECT jpeg_path FROM photos WHERE id = ?1",
                            params![photo_id],
                            |row| row.get(0),
                        )
                        .ok();
                    if jpeg.is_some_and(|jpeg| Path::new(&jpeg) == original) {
                        tx.execute(
                            "UPDATE photos SET recycled_batch = ?1 WHERE id = ?2",
                            params![batch_id, photo_id],
                        )?;
                    }
                }
                // At neither place, or not to be told now: it stays written down.
                _ => {}
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Puts on record what one part of a run moved to the bin, and hides the
    /// photos that went as a whole. What was written down before the move
    /// ([`Library::note_moving`]) gives way to what happened.
    fn record_recycled(
        &self,
        batch_id: &str,
        moved: &[(&str, PathBuf, String, u64)],
        hidden: &[&str],
    ) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        tx.execute(
            "DELETE FROM finish_files WHERE batch_id = ?1 AND state = ?2",
            params![batch_id, MOVING],
        )?;
        {
            let mut insert = tx.prepare(
                "INSERT INTO finish_files (batch_id, photo_id, original_path, bin_path, size)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for (photo_id, original, bin_path, size) in moved {
                insert.execute(params![
                    batch_id,
                    photo_id,
                    original.to_string_lossy(),
                    bin_path,
                    *size as i64
                ])?;
            }
            let mut hide = tx.prepare("UPDATE photos SET recycled_batch = ?1 WHERE id = ?2")?;
            for photo_id in hidden {
                hide.execute(params![batch_id, photo_id])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// The most recent run of a shoot that still has something to take back.
    pub fn last_finish(&self, shoot_id: &str) -> Result<Option<FinishSummary>> {
        self.settle_moves()?;
        let db = self.db();
        let mut statement = db.prepare(
            "SELECT b.id, b.created_at,
                    (SELECT COUNT(DISTINCT photo_id) FROM finish_files WHERE batch_id = b.id AND state = 0),
                    (SELECT COUNT(*) FROM finish_files WHERE batch_id = b.id AND state = 0),
                    (SELECT COALESCE(SUM(size), 0) FROM finish_files WHERE batch_id = b.id AND state = 0),
                    (SELECT COUNT(*) FROM finish_sidecars WHERE batch_id = b.id AND state = 0),
                    b.destination
             FROM finish_batches b
             WHERE b.shoot_id = ?1 AND b.undone_at IS NULL
             ORDER BY b.created_at DESC, b.rowid DESC",
        )?;
        let rows = statement.query_map(params![shoot_id], |row| {
            Ok(FinishSummary {
                batch_id: row.get(0)?,
                created_at: row.get(1)?,
                recycled_photos: row.get(2)?,
                recycled_files: row.get(3)?,
                recycled_bytes: row.get::<_, i64>(4)? as u64,
                sidecars: row.get(5)?,
                destination: Destination::from_stored(&row.get::<_, String>(6)?),
            })
        })?;
        for row in rows {
            let summary = row?;
            if summary.recycled_files + summary.sidecars > 0 {
                return Ok(Some(summary));
            }
        }
        Ok(None)
    }

    /// Takes a run back: files return from the Recycle Bin to where they
    /// were, and sidecars return to what they were. Nothing is overwritten:
    /// a file whose place is taken stays in the bin, and a sidecar another
    /// program has changed since is left alone.
    pub fn undo_finish(&self, batch_id: &str, bin: &dyn RecycleBin) -> Result<UndoReport> {
        self.settle_moves()?;
        let mut report = UndoReport::default();
        let mut retry = false;

        // Files back from the bin.
        let files: Vec<(i64, BinEntry)> = {
            let db = self.db();
            let known: Option<i64> = db
                .query_row(
                    "SELECT 1 FROM finish_batches WHERE id = ?1",
                    params![batch_id],
                    |row| row.get(0),
                )
                .ok();
            if known.is_none() {
                return Err(anyhow!("unknown finishing run {batch_id}"));
            }
            let mut statement = db.prepare(
                "SELECT rowid, original_path, bin_path FROM finish_files
                 WHERE batch_id = ?1 AND state = 0",
            )?;
            let rows = statement.query_map(params![batch_id], |row| {
                Ok((
                    row.get(0)?,
                    BinEntry {
                        original: PathBuf::from(row.get::<_, String>(1)?),
                        bin_path: row.get(2)?,
                    },
                ))
            })?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        // Files on a drive that is not connected now stay on record. Asked
        // for them, the bin would answer that they are gone.
        let (files, away): (Vec<_>, Vec<_>) = files
            .into_iter()
            .partition(|(_, entry)| volume_is_there(&entry.original));
        for (_, entry) in &away {
            retry = true;
            report
                .not_restored
                .push(Problem::new(&entry.original, "unreachable"));
        }
        let entries: Vec<BinEntry> = files.iter().map(|(_, entry)| entry.clone()).collect();
        let outcomes = if entries.is_empty() {
            Vec::new()
        } else {
            bin.restore(&entries)
        };
        {
            let mut db = self.db();
            let tx = db.transaction()?;
            {
                let mut settle =
                    tx.prepare("UPDATE finish_files SET state = ?2 WHERE rowid = ?1")?;
                for ((row, entry), outcome) in files.iter().zip(outcomes) {
                    match outcome {
                        RestoreOutcome::Restored | RestoreOutcome::AlreadyThere => {
                            report.restored_files += 1;
                            settle.execute(params![row, 1])?;
                        }
                        RestoreOutcome::Gone => {
                            report
                                .not_restored
                                .push(Problem::new(&entry.original, "gone"));
                            settle.execute(params![row, 2])?;
                        }
                        RestoreOutcome::Occupied => {
                            retry = true;
                            report
                                .not_restored
                                .push(Problem::new(&entry.original, "occupied"));
                        }
                        RestoreOutcome::Failed(reason) => {
                            retry = true;
                            report
                                .not_restored
                                .push(Problem::new(&entry.original, reason));
                        }
                    }
                }
                // A photo shows again once its JPEG is back.
                let waiting: Vec<(String, String)> = tx
                    .prepare("SELECT id, jpeg_path FROM photos WHERE recycled_batch = ?1")?
                    .query_map(params![batch_id], |row| Ok((row.get(0)?, row.get(1)?)))?
                    .collect::<rusqlite::Result<_>>()?;
                let mut show =
                    tx.prepare("UPDATE photos SET recycled_batch = NULL WHERE id = ?1")?;
                for (photo_id, jpeg_path) in waiting {
                    if Path::new(&jpeg_path).exists() {
                        report.restored_photos += 1;
                        show.execute(params![photo_id])?;
                    }
                }
            }
            tx.commit()?;
        }

        // Sidecars back to what they were.
        let sidecars: Vec<(i64, PathBuf, Option<String>, String)> = {
            let db = self.db();
            let mut statement = db.prepare(
                "SELECT rowid, path, backup_path, written FROM finish_sidecars
                 WHERE batch_id = ?1 AND state = 0",
            )?;
            let rows = statement.query_map(params![batch_id], |row| {
                Ok((
                    row.get(0)?,
                    PathBuf::from(row.get::<_, String>(1)?),
                    row.get(2)?,
                    row.get(3)?,
                ))
            })?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let mut settled: Vec<(i64, i64)> = Vec::new();
        for (row, path, backup, written) in sidecars {
            let current = match fs::read(&path) {
                Ok(current) => current,
                Err(error) if error.kind() == ErrorKind::NotFound && volume_is_there(&path) => {
                    // No longer there: nothing of ours left to take back.
                    settled.push((row, 1));
                    continue;
                }
                Err(_) => {
                    // Not readable now (the drive is away, or another program
                    // has the file): it stays on record for the next try.
                    retry = true;
                    let reason = if volume_is_there(&path) {
                        "unreadable"
                    } else {
                        "unreachable"
                    };
                    report.sidecars_kept.push(Problem::new(&path, reason));
                    continue;
                }
            };
            // A note left behind means FrameScout's own write was cut off:
            // the sidecar is not what was meant, and not another program's work.
            let note = backup
                .as_deref()
                .map(|backup| writing_note(Path::new(backup)));
            let cut_off = note.as_deref().is_some_and(Path::exists);
            if hash_bytes(&current) != written && !cut_off {
                report.sidecars_kept.push(Problem::new(&path, "changed"));
                settled.push((row, 2));
                continue;
            }
            let taken_back = match backup {
                Some(backup) => fs::read(&backup)
                    .map_err(anyhow::Error::from)
                    .and_then(|before| write_sidecar(&path, Some(&current), &before))
                    .map_err(|error| format!("{error:#}")),
                // FrameScout created this one. It is moved to the bin, not deleted.
                None => match bin.recycle(std::slice::from_ref(&path)).pop() {
                    Some(RecycleOutcome::Recycled { .. }) => Ok(()),
                    Some(RecycleOutcome::Refused(_)) => Err("no-recycle-bin".to_string()),
                    Some(RecycleOutcome::Failed(reason)) => Err(reason),
                    _ => Err("not-moved".to_string()),
                },
            };
            match taken_back {
                Ok(()) => {
                    if let Some(note) = &note {
                        // deletes-own: FrameScout's own note that a sidecar write was in progress.
                        let _ = fs::remove_file(note);
                    }
                    report.sidecars_reverted += 1;
                    settled.push((row, 1));
                }
                Err(reason) => {
                    retry |= reason != "no-recycle-bin";
                    report.sidecars_kept.push(Problem::new(&path, reason));
                }
            }
        }

        report.complete = !retry;
        let db = self.db();
        let mut settle = db.prepare("UPDATE finish_sidecars SET state = ?2 WHERE rowid = ?1")?;
        for (row, state) in settled {
            settle.execute(params![row, state])?;
        }
        if report.complete {
            db.execute(
                "UPDATE finish_batches SET undone_at = ?2 WHERE id = ?1",
                params![batch_id, unix_now()],
            )?;
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use image::{Rgb, RgbImage};

    use super::*;
    use crate::holding::HoldingFolder;
    use crate::recycle::testing::{fixed_volume, FakeBin};
    use crate::recycle::{DriveKind, SystemBin, Volume};
    use crate::MarkUpdate;

    /// An existing sidecar with keywords, Develop settings and a field from
    /// a program FrameScout knows nothing about.
    const EXISTING: &str = "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n  <rdf:Description rdf:about=\"\"\n    xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\"\n    xmlns:dc=\"http://purl.org/dc/elements/1.1/\"\n    xmlns:crs=\"http://ns.adobe.com/camera-raw-settings/1.0/\"\n    xmlns:acme=\"https://example.com/acme/1.0/\"\n   xmp:Rating=\"1\"\n   crs:Exposure2012=\"+0.35\"\n   acme:Secret=\"keep me\">\n   <dc:subject>\n    <rdf:Bag>\n     <rdf:li>Shanghai GP</rdf:li>\n     <rdf:li>车手</rdf:li>\n    </rdf:Bag>\n   </dc:subject>\n  </rdf:Description>\n </rdf:RDF>\n</x:xmpmeta>\n<?xpacket end=\"w\"?>\n";

    struct Shoot {
        // Declared first so that it is dropped first: the data folder cannot
        // be removed while the library still has its database open.
        library: Library,
        folder: tempfile::TempDir,
        _data: tempfile::TempDir,
        id: String,
    }

    impl Shoot {
        /// `name: flag rating colour`, with the files each photo has.
        ///
        /// - `a` rejected, with RAW and a sidecar
        /// - `b` kept, five stars, red, with RAW
        /// - `c` kept, three stars, JPEG only
        /// - `d` unflagged, four stars, with RAW and an existing sidecar
        /// - `e` unflagged and unmarked, with RAW
        /// - `f` rejected, JPEG only
        fn new() -> Self {
            let folder = tempfile::tempdir().unwrap();
            let data = tempfile::tempdir().unwrap();
            let at = |name: &str| folder.path().join(format!("framescout-test-{name}"));
            for name in ["a.JPG", "b.JPG", "c.JPG", "d.JPG", "e.JPG", "f.JPG"] {
                RgbImage::from_pixel(48, 32, Rgb([40, 90, 200]))
                    .save(at(name))
                    .unwrap();
            }
            for name in ["a.CR3", "b.CR3", "d.CR3", "e.CR3"] {
                fs::write(at(name), format!("raw bytes of {name}").repeat(64)).unwrap();
            }
            fs::write(at("a.xmp"), EXISTING).unwrap();
            fs::write(at("d.xmp"), EXISTING).unwrap();

            let library = Library::open(data.path()).unwrap();
            let shoot = library.import_folder(folder.path()).unwrap();
            let photos = library.photos(&shoot.id).unwrap();
            let mark = |name: &str, flag: i8, rating: u8, color: Option<&str>| MarkUpdate {
                photo_id: photos
                    .iter()
                    .find(|photo| photo.file_name == format!("framescout-test-{name}.JPG"))
                    .unwrap()
                    .id
                    .clone(),
                flag,
                rating,
                color: color.map(str::to_string),
            };
            library
                .apply_marks(&[
                    mark("a", -1, 0, None),
                    mark("b", 1, 5, Some("red")),
                    mark("c", 1, 3, None),
                    mark("d", 0, 4, None),
                    mark("f", -1, 0, None),
                ])
                .unwrap();
            Self {
                library,
                folder,
                _data: data,
                id: shoot.id,
            }
        }

        fn path(&self, name: &str) -> PathBuf {
            self.folder.path().join(format!("framescout-test-{name}"))
        }

        /// Rejects every photo of the shoot: six of them.
        fn reject_all(&self) {
            let updates: Vec<MarkUpdate> = self
                .library
                .photos(&self.id)
                .unwrap()
                .into_iter()
                .map(|photo| MarkUpdate {
                    photo_id: photo.id,
                    flag: -1,
                    rating: 0,
                    color: None,
                })
                .collect();
            self.library.apply_marks(&updates).unwrap();
        }

        /// The copies and notes this run keeps for undo, by file name.
        fn undo_files(&self, batch: &str) -> Vec<PathBuf> {
            let mut files: Vec<PathBuf> =
                fs::read_dir(self.library.data_dir().join("undo").join(batch))
                    .map(|entries| entries.map(|entry| entry.unwrap().path()).collect())
                    .unwrap_or_default();
            files.sort();
            files
        }
    }

    const RECYCLE_ONLY: FinishOptions = FinishOptions {
        write_sidecars: false,
        ..ALL
    };

    const SIDECARS_ONLY: FinishOptions = FinishOptions {
        recycle: false,
        ..ALL
    };

    impl Shoot {
        /// Every file in the photo folder with its bytes.
        fn files(&self) -> Vec<(String, Vec<u8>)> {
            let mut files: Vec<_> = fs::read_dir(self.folder.path())
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .map(|path| {
                    (
                        path.file_name().unwrap().to_string_lossy().into_owned(),
                        fs::read(&path).unwrap(),
                    )
                })
                .collect();
            files.sort();
            files
        }

        fn names(&self) -> Vec<String> {
            self.files().into_iter().map(|(name, _)| name).collect()
        }

        fn shown(&self) -> Vec<String> {
            self.library
                .photos(&self.id)
                .unwrap()
                .into_iter()
                .map(|photo| photo.file_name)
                .collect()
        }
    }

    const ALL: FinishOptions = FinishOptions {
        recycle: true,
        write_sidecars: true,
        label_names: LabelNames::Chinese,
        destination: Destination::RecycleBin,
    };

    fn value(path: &Path, namespace: &str, name: &str) -> Option<String> {
        xmp::read_value(&fs::read_to_string(path).unwrap(), namespace, name)
    }

    const XMP: &str = "http://ns.adobe.com/xap/1.0/";
    const XMP_DM: &str = "http://ns.adobe.com/xmp/1.0/DynamicMedia/";

    #[test]
    fn the_plan_counts_without_touching_anything() {
        let shoot = Shoot::new();
        let before = shoot.files();
        let plan = shoot
            .library
            .finish_plan(&shoot.id, &FakeBin::on(fixed_volume()))
            .unwrap();
        let reject_bytes: u64 = ["a.JPG", "a.CR3", "a.xmp", "f.JPG"]
            .iter()
            .map(|name| file_size(&shoot.path(name)))
            .sum();
        assert_eq!(
            plan,
            FinishPlan {
                kept: 2,
                rejected: 2,
                unflagged: 2,
                recycle_files: 4,
                recycle_bytes: reject_bytes,
                recycle_refused: None,
                missing: 0,
                sidecars: 2,
                sidecars_existing: 1,
                jpeg_only: 1,
                write_refused: None,
                token: plan.token.clone(),
            }
        );
        assert_eq!(plan.token.len(), 32);
        assert_eq!(shoot.files(), before);
    }

    #[test]
    fn rejects_move_as_whole_photos_and_marks_go_into_sidecars() {
        let shoot = Shoot::new();
        let before = shoot.files();
        let bin = FakeBin::on(fixed_volume());
        let report = shoot.library.finish(&shoot.id, &ALL, &bin).unwrap();

        // The rejected photos are gone as whole photos: JPEG, RAW and sidecar.
        assert_eq!(
            (report.recycled_photos, report.recycled_files),
            (2, 4),
            "{report:?}"
        );
        assert_eq!(
            shoot.names(),
            ["b.CR3", "b.JPG", "b.xmp", "c.JPG", "d.CR3", "d.JPG", "d.xmp", "e.CR3", "e.JPG"]
                .map(|name| format!("framescout-test-{name}"))
        );
        assert_eq!(
            shoot.shown(),
            ["b", "c", "d", "e"].map(|name| format!("framescout-test-{name}.JPG"))
        );

        // No JPEG or RAW that stayed has changed by a byte.
        for (name, bytes) in &before {
            if !name.ends_with(".xmp") && shoot.folder.path().join(name).exists() {
                assert_eq!(
                    &fs::read(shoot.folder.path().join(name)).unwrap(),
                    bytes,
                    "{name}"
                );
            }
        }

        // b: a new sidecar. c: JPEG only, nothing written. e: nothing to say.
        assert_eq!(
            (
                report.sidecars_created,
                report.sidecars_merged,
                report.jpeg_only
            ),
            (1, 1, 1)
        );
        assert_eq!(
            value(&shoot.path("b.xmp"), XMP, "Rating").as_deref(),
            Some("5")
        );
        assert_eq!(
            value(&shoot.path("b.xmp"), XMP, "Label").as_deref(),
            Some("红色")
        );
        assert_eq!(
            value(&shoot.path("b.xmp"), XMP_DM, "pick").as_deref(),
            Some("1")
        );

        // d: merged. Four stars now; keywords, Develop settings and the
        // unknown field are all still there.
        let merged = fs::read_to_string(shoot.path("d.xmp")).unwrap();
        assert_eq!(
            merged.replace("xmp:Rating=\"4\"", "xmp:Rating=\"1\""),
            EXISTING
        );
        assert_eq!(
            value(&shoot.path("d.xmp"), XMP, "Rating").as_deref(),
            Some("4")
        );

        // Undo: every file is back exactly as it was. The sidecar FrameScout
        // created has gone to the bin rather than being deleted.
        let summary = shoot.library.last_finish(&shoot.id).unwrap().unwrap();
        assert_eq!(Some(&summary.batch_id), report.batch_id.as_ref());
        assert_eq!((summary.recycled_photos, summary.sidecars), (2, 2));
        let undone = shoot.library.undo_finish(&summary.batch_id, &bin).unwrap();
        assert_eq!(
            undone,
            UndoReport {
                restored_photos: 2,
                restored_files: 4,
                sidecars_reverted: 2,
                complete: true,
                ..UndoReport::default()
            }
        );
        assert_eq!(shoot.files(), before);
        assert_eq!(shoot.shown().len(), 6);
        // The rejected photos return with their decision.
        let photos = shoot.library.photos(&shoot.id).unwrap();
        assert_eq!(photos.iter().filter(|photo| photo.flag == -1).count(), 2);
        assert_eq!(shoot.library.last_finish(&shoot.id).unwrap(), None);
    }

    #[test]
    fn a_volume_without_a_recycle_bin_refuses_and_nothing_moves() {
        for (kind, refusal, sidecars_allowed) in [
            (DriveKind::Network, Refusal::Network, true),
            (DriveKind::Removable, Refusal::RemovableMedia, false),
            (DriveKind::RamDisk, Refusal::NoRecycleBin, true),
        ] {
            let shoot = Shoot::new();
            let before = shoot.files();
            let bin = FakeBin::on(Volume {
                kind,
                ..fixed_volume()
            });
            let plan = shoot.library.finish_plan(&shoot.id, &bin).unwrap();
            assert_eq!(plan.recycle_refused, Some(refusal), "{kind:?}");

            // Asked anyway: the rejects stay where they are, byte for byte.
            let report = shoot.library.finish(&shoot.id, &ALL, &bin).unwrap();
            assert_eq!(report.recycle_refused, Some(refusal), "{kind:?}");
            assert_eq!(
                (
                    report.recycled_photos,
                    report.recycled_files,
                    report.lost.len()
                ),
                (0, 0, 0)
            );
            for (name, bytes) in &before {
                if !name.ends_with("b.xmp") && !name.ends_with("d.xmp") {
                    assert_eq!(&fs::read(shoot.folder.path().join(name)).unwrap(), bytes);
                }
            }
            assert_eq!(shoot.shown().len(), 6);
            // A card is not written to at all; a share may still take sidecars.
            assert_eq!(report.sidecars_created == 1, sidecars_allowed, "{kind:?}");
            if !sidecars_allowed {
                assert_eq!(report.write_refused, Some(Refusal::RemovableMedia));
                assert_eq!(shoot.files(), before);
                assert_eq!(report.batch_id, None);
            }
        }
    }

    #[test]
    fn a_run_larger_than_the_room_in_the_bin_is_refused_and_nothing_moves() {
        let recycle_only = FinishOptions {
            write_sidecars: false,
            ..ALL
        };
        let shoot = Shoot::new();
        let before = shoot.files();
        // The rejects: `a` (JPEG, RAW, sidecar) and `f` (JPEG).
        let bytes = shoot
            .library
            .finish_plan(&shoot.id, &FakeBin::on(fixed_volume()))
            .unwrap()
            .recycle_bytes;
        assert!(bytes > 0);

        // One byte short. Every file fits on its own, the run does not.
        let bin = FakeBin::on(Volume {
            bin_capacity: Some(bytes + 500),
            bin_used: 501,
            ..fixed_volume()
        });
        let plan = shoot.library.finish_plan(&shoot.id, &bin).unwrap();
        assert_eq!(plan.recycle_refused, Some(Refusal::BinFull));
        let report = shoot
            .library
            .finish(&shoot.id, &recycle_only, &bin)
            .unwrap();
        assert_eq!(report.recycle_refused, Some(Refusal::BinFull));
        assert_eq!((report.recycled_files, report.recycle_skipped), (0, 2));
        assert_eq!(report.batch_id, None);
        assert_eq!(shoot.files(), before);
        assert_eq!(shoot.shown().len(), 6);

        // Exactly enough room: the run goes through.
        let bin = FakeBin::on(Volume {
            bin_capacity: Some(bytes + 500),
            bin_used: 500,
            ..fixed_volume()
        });
        let plan = shoot.library.finish_plan(&shoot.id, &bin).unwrap();
        assert_eq!(plan.recycle_refused, None);
        let report = shoot
            .library
            .finish(&shoot.id, &recycle_only, &bin)
            .unwrap();
        assert_eq!(report.recycle_refused, None);
        assert_eq!(report.recycled_photos, 2);
    }

    #[test]
    fn a_run_where_nothing_will_move_gives_up_instead_of_trying_every_photo() {
        let shoot = Shoot::new();
        shoot.reject_all();
        let before = shoot.files();
        let mut bin = FakeBin::on(fixed_volume());
        bin.stuck_all = true;
        let report = shoot
            .library
            .finish(&shoot.id, &RECYCLE_ONLY, &bin)
            .unwrap();
        assert_eq!(report.recycled_photos, 0);
        assert_eq!(
            report.recycle_failed.len() as u32 + report.recycle_skipped,
            6
        );
        // A few photos are tried and named; the rest are left without a shell run each.
        assert!(bin.runs() <= 3, "{} shell runs", bin.runs());
        assert!(report.recycle_skipped >= 3);
        assert_eq!(shoot.files(), before);
        assert_eq!(report.batch_id, None);
    }

    #[test]
    fn a_run_cut_short_is_on_record_as_far_as_it_got() {
        let shoot = Shoot::new();
        shoot.reject_all();
        let before = shoot.files();
        let mut bin = FakeBin::on(fixed_volume());
        // The app dies while the shell is busy with the second part of the run.
        bin.dies_on_run = Some(2);
        let died = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            shoot.library.finish(&shoot.id, &RECYCLE_ONLY, &bin)
        }));
        assert!(died.is_err());

        // What the first part moved is known: hidden, and undo brings it back.
        let last = shoot
            .library
            .last_finish(&shoot.id)
            .unwrap()
            .expect("the part that finished is on record");
        assert_eq!(last.recycled_photos as usize, RECYCLE_CHUNK);
        assert_eq!(shoot.shown().len(), 6 - RECYCLE_CHUNK);
        bin.dies_on_run = None;
        let undone = shoot.library.undo_finish(&last.batch_id, &bin).unwrap();
        assert!(undone.complete);
        assert_eq!(shoot.files(), before);
        assert_eq!(shoot.shown().len(), 6);
    }

    #[cfg(windows)]
    #[test]
    fn undo_waits_while_the_drive_is_not_there() {
        let shoot = Shoot::new();
        let bin = FakeBin::on(fixed_volume());
        let batch = shoot
            .library
            .finish(&shoot.id, &RECYCLE_ONLY, &bin)
            .unwrap()
            .batch_id
            .unwrap();
        // As if the shoot were on a drive that has been unplugged since.
        let unplugged = ('D'..='Z')
            .rev()
            .map(|letter| format!("{letter}:\\"))
            .find(|root| !Path::new(root).exists())
            .expect("a drive letter that is not in use");
        shoot
            .library
            .db()
            .execute(
                "UPDATE finish_files SET original_path = ?1 || rowid || '.JPG' WHERE batch_id = ?2",
                params![unplugged, batch],
            )
            .unwrap();

        let undone = shoot.library.undo_finish(&batch, &bin).unwrap();
        assert!(!undone.complete);
        assert_eq!(undone.restored_files, 0);
        let reasons: Vec<&str> = undone
            .not_restored
            .iter()
            .map(|problem| problem.reason.as_str())
            .collect();
        assert_eq!(reasons, ["unreachable"; 4]);
        // Still on record, so undo can be tried again once the drive is back.
        let last = shoot.library.last_finish(&shoot.id).unwrap();
        assert_eq!(last.map(|last| last.recycled_files), Some(4));
    }

    #[test]
    fn undo_keeps_a_sidecar_on_record_while_it_cannot_be_read() {
        let shoot = Shoot::new();
        let bin = FakeBin::on(fixed_volume());
        let batch = shoot
            .library
            .finish(&shoot.id, &SIDECARS_ONLY, &bin)
            .unwrap()
            .batch_id
            .unwrap();
        // `d.xmp` was merged. A folder of that name stands in for a file that
        // cannot be read right now.
        let merged = fs::read(shoot.path("d.xmp")).unwrap();
        fs::remove_file(shoot.path("d.xmp")).unwrap();
        fs::create_dir(shoot.path("d.xmp")).unwrap();
        let undone = shoot.library.undo_finish(&batch, &bin).unwrap();
        assert!(!undone.complete);
        assert_eq!(undone.sidecars_kept.len(), 1);
        assert!(undone.sidecars_kept[0].file_name.ends_with("d.xmp"));

        // Readable again: the next undo takes it back.
        fs::remove_dir(shoot.path("d.xmp")).unwrap();
        fs::write(shoot.path("d.xmp"), &merged).unwrap();
        let undone = shoot.library.undo_finish(&batch, &bin).unwrap();
        assert!(undone.complete);
        assert_eq!(fs::read_to_string(shoot.path("d.xmp")).unwrap(), EXISTING);
    }

    #[test]
    fn undo_repairs_a_sidecar_whose_write_was_cut_off() {
        let shoot = Shoot::new();
        let bin = FakeBin::on(fixed_volume());
        let batch = shoot
            .library
            .finish(&shoot.id, &SIDECARS_ONLY, &bin)
            .unwrap()
            .batch_id
            .unwrap();
        // A finished run keeps the old sidecar and nothing else.
        let kept = shoot.undo_files(&batch);
        assert_eq!(kept.len(), 1, "{kept:?}");

        // As after a power cut during the write: half of `d.xmp` is there, and
        // the note that a write was under way was never cleared.
        fs::write(writing_note(&kept[0]), b"").unwrap();
        let merged = fs::read(shoot.path("d.xmp")).unwrap();
        fs::write(shoot.path("d.xmp"), &merged[..merged.len() / 2]).unwrap();

        let undone = shoot.library.undo_finish(&batch, &bin).unwrap();
        assert!(undone.complete, "{undone:?}");
        assert!(undone.sidecars_kept.is_empty());
        assert_eq!(fs::read_to_string(shoot.path("d.xmp")).unwrap(), EXISTING);
        assert!(!writing_note(&kept[0]).exists());
    }

    #[test]
    fn photos_are_paired_with_the_raw_files_that_are_in_the_folder_now() {
        let shoot = Shoot::new();
        // Copied in after the import, as from a second card: a RAW for the
        // rejected `f`, one for the kept `c`, and a second RAW for the rejected `a`.
        for name in ["f.CR3", "c.CR3", "a.DNG"] {
            fs::write(shoot.path(name), format!("raw bytes of {name}")).unwrap();
        }
        let bin = FakeBin::on(fixed_volume());
        let plan = shoot.library.finish_plan(&shoot.id, &bin).unwrap();
        // a: JPEG, CR3, DNG, xmp. f: JPEG, CR3.
        assert_eq!((plan.rejected, plan.recycle_files), (2, 6));
        assert_eq!(plan.jpeg_only, 0);

        let report = shoot.library.finish(&shoot.id, &ALL, &bin).unwrap();
        assert_eq!((report.recycled_photos, report.recycled_files), (2, 6));
        let left = shoot.names();
        for gone in ["a.JPG", "a.CR3", "a.DNG", "a.xmp", "f.JPG", "f.CR3"] {
            assert!(
                !left.contains(&format!("framescout-test-{gone}")),
                "{gone} was left behind"
            );
        }
        // `c` has a RAW now, so its marks reach Lightroom.
        assert_eq!(report.jpeg_only, 0);
        assert_eq!(
            value(&shoot.path("c.xmp"), XMP, "Rating").as_deref(),
            Some("3")
        );
    }

    #[test]
    fn a_file_that_will_not_move_keeps_its_photo_whole() {
        let shoot = Shoot::new();
        let before = shoot.files();
        let mut bin = FakeBin::on(fixed_volume());
        // The RAW of `a` is open in another program.
        bin.stuck = Some("framescout-test-a.cr3".into());
        let only_recycle = FinishOptions {
            write_sidecars: false,
            ..ALL
        };
        let report = shoot
            .library
            .finish(&shoot.id, &only_recycle, &bin)
            .unwrap();
        // `a` is whole and in place; `f`, which the bin had not reached, went
        // on a second run.
        assert_eq!((report.recycled_photos, report.recycled_files), (1, 1));
        assert_eq!(report.recycle_failed.len(), 1, "{report:?}");
        assert_eq!(report.recycle_failed[0].file_name, "framescout-test-a.CR3");
        for name in ["a.JPG", "a.CR3", "a.xmp"] {
            assert!(shoot.path(name).exists(), "{name}");
        }
        assert!(!shoot.path("f.JPG").exists());
        assert_eq!(shoot.shown().len(), 5);

        let batch = report.batch_id.unwrap();
        shoot.library.undo_finish(&batch, &bin).unwrap();
        assert_eq!(shoot.files(), before);
    }

    #[test]
    fn a_sidecar_shared_with_another_file_stays() {
        let shoot = Shoot::new();
        // `a.tif` has the same name as the rejected `a`: the sidecar may be its.
        fs::write(shoot.path("a.tif"), b"an edit of a").unwrap();
        let bin = FakeBin::on(fixed_volume());
        let report = shoot.library.finish(&shoot.id, &ALL, &bin).unwrap();
        assert_eq!((report.recycled_photos, report.recycled_files), (2, 3));
        assert!(shoot.path("a.xmp").exists());
        assert!(shoot.path("a.tif").exists());
        assert!(!shoot.path("a.JPG").exists());
    }

    #[test]
    fn undo_does_not_overwrite_what_changed_since() {
        let shoot = Shoot::new();
        let bin = FakeBin::on(fixed_volume());
        let report = shoot.library.finish(&shoot.id, &ALL, &bin).unwrap();
        // Lightroom rewrote d's sidecar; a new file took f's place.
        let edited = fs::read_to_string(shoot.path("d.xmp"))
            .unwrap()
            .replace("+0.35", "+1.20");
        fs::write(shoot.path("d.xmp"), &edited).unwrap();
        fs::write(shoot.path("f.JPG"), b"a different photo").unwrap();

        let batch = report.batch_id.unwrap();
        let undone = shoot.library.undo_finish(&batch, &bin).unwrap();
        assert_eq!(fs::read_to_string(shoot.path("d.xmp")).unwrap(), edited);
        assert_eq!(fs::read(shoot.path("f.JPG")).unwrap(), b"a different photo");
        assert_eq!(
            undone.sidecars_kept,
            vec![Problem::new(&shoot.path("d.xmp"), "changed")]
        );
        assert_eq!(
            undone.not_restored,
            vec![Problem::new(&shoot.path("f.JPG"), "occupied")]
        );
        assert!(!undone.complete);
        // Once the place is free, the rest of the run can be taken back.
        fs::rename(shoot.path("f.JPG"), shoot.path("other.JPG")).unwrap();
        let again = shoot.library.undo_finish(&batch, &bin).unwrap();
        assert_eq!((again.restored_files, again.complete), (1, true));
    }

    #[test]
    fn reimport_keeps_recycled_photos_on_record() {
        let shoot = Shoot::new();
        let bin = FakeBin::on(fixed_volume());
        let report = shoot.library.finish(&shoot.id, &ALL, &bin).unwrap();
        shoot.library.import_folder(shoot.folder.path()).unwrap();
        assert_eq!(shoot.shown().len(), 4);
        shoot
            .library
            .undo_finish(&report.batch_id.unwrap(), &bin)
            .unwrap();
        // Back with their decisions, not as new, unmarked photos.
        let photos = shoot.library.photos(&shoot.id).unwrap();
        assert_eq!(photos.len(), 6);
        assert_eq!(photos.iter().filter(|photo| photo.flag == -1).count(), 2);
    }

    #[cfg(windows)]
    #[test]
    fn the_real_recycle_bin_takes_rejects_and_gives_them_back() {
        let shoot = Shoot::new();
        // Give `b` a sidecar first, so this run only merges: nothing of this
        // test is left behind in the real Recycle Bin after undo.
        fs::write(shoot.path("b.xmp"), EXISTING).unwrap();
        let before = shoot.files();
        let plan = shoot.library.finish_plan(&shoot.id, &SystemBin).unwrap();
        if plan.recycle_refused.is_some() {
            eprintln!("skipped: the temporary folder's volume has no Recycle Bin");
            return;
        }

        let report = shoot.library.finish(&shoot.id, &ALL, &SystemBin).unwrap();
        assert_eq!(
            (
                report.recycled_photos,
                report.recycled_files,
                report.lost.len()
            ),
            (2, 4, 0),
            "{report:?}"
        );
        assert_eq!((report.sidecars_created, report.sidecars_merged), (0, 2));
        for name in ["a.JPG", "a.CR3", "a.xmp", "f.JPG"] {
            assert!(!shoot.path(name).exists(), "{name} left the folder");
        }
        for (name, bytes) in &before {
            if !name.ends_with(".xmp") && shoot.folder.path().join(name).exists() {
                assert_eq!(
                    &fs::read(shoot.folder.path().join(name)).unwrap(),
                    bytes,
                    "{name}"
                );
            }
        }

        let undone = shoot
            .library
            .undo_finish(&report.batch_id.unwrap(), &SystemBin)
            .unwrap();
        assert_eq!(
            (
                undone.restored_photos,
                undone.restored_files,
                undone.sidecars_reverted
            ),
            (2, 4, 2)
        );
        assert!(undone.complete);
        assert_eq!(shoot.files(), before);
    }

    #[test]
    fn finish_refuses_when_the_plan_changed() {
        let shoot = Shoot::new();
        let bin = FakeBin::on(fixed_volume());
        let plan = shoot.library.finish_plan(&shoot.id, &bin).unwrap();
        // After the plan was shown, a reject is taken back.
        let rejected = shoot
            .library
            .photos(&shoot.id)
            .unwrap()
            .into_iter()
            .find(|photo| photo.flag == -1)
            .unwrap();
        shoot
            .library
            .apply_marks(&[MarkUpdate {
                photo_id: rejected.id,
                flag: 0,
                rating: 0,
                color: None,
            }])
            .unwrap();
        let before = shoot.files();

        let error = shoot
            .library
            .finish_confirmed(&shoot.id, &ALL, &plan.token, &bin, &|_, _| {})
            .unwrap_err();

        assert_eq!(error.to_string(), PLAN_CHANGED);
        assert_eq!(shoot.files(), before);
        assert_eq!(bin.runs(), 0);
        assert!(shoot.library.last_finish(&shoot.id).unwrap().is_none());
    }

    #[test]
    fn finish_runs_when_the_plan_is_the_one_shown() {
        let shoot = Shoot::new();
        let bin = FakeBin::on(fixed_volume());
        let plan = shoot.library.finish_plan(&shoot.id, &bin).unwrap();

        let report = shoot
            .library
            .finish_confirmed(&shoot.id, &ALL, &plan.token, &bin, &|_, _| {})
            .unwrap();

        assert_eq!(report.recycled_files, plan.recycle_files);
    }

    /// The shoot's folder standing in for a drive: the holding folder is
    /// `<folder>\确定删除`.
    fn holding(shoot: &Shoot) -> HoldingFolder {
        HoldingFolder::on(Volume {
            root: fs::canonicalize(shoot.folder.path()).unwrap(),
            // A bin that is switched off and far too small: no matter here.
            bin_disabled: true,
            bin_capacity: Some(1),
            ..fixed_volume()
        })
    }

    const TO_HOLDING: FinishOptions = FinishOptions {
        write_sidecars: false,
        destination: Destination::Holding,
        ..ALL
    };

    /// Every file under the shoot's folder, by its path below it, with its bytes.
    fn tree(shoot: &Shoot) -> Vec<(String, Vec<u8>)> {
        let root = shoot.folder.path();
        let mut files: Vec<_> = walkdir::WalkDir::new(root)
            .into_iter()
            .map(|entry| entry.unwrap())
            .filter(|entry| entry.file_type().is_file())
            .map(|entry| {
                let below = entry.path().strip_prefix(root).unwrap();
                (
                    below.to_string_lossy().replace('\\', "/"),
                    fs::read(entry.path()).unwrap(),
                )
            })
            .collect();
        files.sort();
        files
    }

    fn tree_names(shoot: &Shoot) -> Vec<String> {
        tree(shoot).into_iter().map(|(name, _)| name).collect()
    }

    #[test]
    fn a_rejected_photo_moves_whole_into_the_holding_folder_and_comes_back_whole() {
        let shoot = Shoot::new();
        let bin = holding(&shoot);
        let before = tree(&shoot);
        let plan = shoot.library.finish_plan(&shoot.id, &bin).unwrap();
        // The size of the drive's bin does not come into it.
        assert_eq!((plan.recycle_files, plan.recycle_refused), (4, None));
        let seen = std::sync::Mutex::new(Vec::new());

        let report = shoot
            .library
            .finish_confirmed(&shoot.id, &TO_HOLDING, &plan.token, &bin, &|done, total| {
                seen.lock().unwrap().push((done, total))
            })
            .unwrap();

        assert_eq!(
            (report.recycled_photos, report.recycled_files),
            (2, 4),
            "{report:?}"
        );
        assert_eq!(seen.into_inner().unwrap(), vec![(0, 2), (2, 2)]);
        // JPEG, RAW and sidecar of `a`, and the JPEG of `f`, under the same
        // names in the holding folder; the other photos where they were.
        assert_eq!(
            tree_names(&shoot),
            [
                "framescout-test-b.CR3",
                "framescout-test-b.JPG",
                "framescout-test-c.JPG",
                "framescout-test-d.CR3",
                "framescout-test-d.JPG",
                "framescout-test-d.xmp",
                "framescout-test-e.CR3",
                "framescout-test-e.JPG",
                "确定删除/framescout-test-a.CR3",
                "确定删除/framescout-test-a.JPG",
                "确定删除/framescout-test-a.xmp",
                "确定删除/framescout-test-f.JPG",
            ]
        );
        let batch = report.batch_id.unwrap();
        assert_eq!(
            shoot.library.finish_destination(&batch).unwrap(),
            Destination::Holding
        );
        let last = shoot.library.last_finish(&shoot.id).unwrap().unwrap();
        assert_eq!(last.destination, Destination::Holding);

        let undone = shoot.library.undo_finish(&batch, &bin).unwrap();

        assert_eq!(undone.restored_files, 4, "{undone:?}");
        assert_eq!(tree(&shoot), before);
    }

    #[test]
    fn importing_again_does_not_bring_back_what_is_in_the_holding_folder() {
        let shoot = Shoot::new();
        let bin = holding(&shoot);
        shoot.library.finish(&shoot.id, &TO_HOLDING, &bin).unwrap();
        let shown = shoot.shown();
        assert_eq!(shown.len(), 4);

        let again = shoot.library.import_folder(shoot.folder.path()).unwrap();

        assert_eq!(again.unreadable, 0);
        assert_eq!(shoot.shown(), shown);
        // The holding folder itself is refused, and makes no shoot.
        let shoots = shoot.library.shoots().unwrap().len();
        let inside = shoot
            .library
            .import_folder(&shoot.folder.path().join("确定删除"))
            .unwrap_err();
        assert!(inside.to_string().contains("holding-folder"), "{inside}");
        assert_eq!(shoot.library.shoots().unwrap().len(), shoots);
    }

    #[cfg(windows)]
    #[test]
    fn a_half_moved_photo_is_brought_back() {
        use std::os::windows::fs::OpenOptionsExt;
        let shoot = Shoot::new();
        let bin = holding(&shoot);
        let before = tree(&shoot);
        // The RAW of `a` is open in another program that shares nothing: its
        // JPEG moves, then the RAW will not.
        let locked = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(shoot.path("a.CR3"))
            .unwrap();

        let report = shoot.library.finish(&shoot.id, &TO_HOLDING, &bin).unwrap();
        drop(locked);

        // `a` is whole in its folder again and counted as not moved; `f` went.
        assert_eq!(report.recycled_photos, 1, "{report:?}");
        assert_eq!(report.recycle_failed.len(), 1, "{report:?}");
        assert_eq!(report.recycle_failed[0].file_name, "framescout-test-a.CR3");
        let names = tree_names(&shoot);
        for name in ["a.JPG", "a.CR3", "a.xmp"] {
            assert!(
                names.contains(&format!("framescout-test-{name}")),
                "{names:?}"
            );
        }
        assert!(names.contains(&"确定删除/framescout-test-f.JPG".to_string()));
        assert_eq!(names.len(), before.len());
        assert!(shoot.shown().contains(&"framescout-test-a.JPG".to_string()));
    }

    /// A holding folder on which the app dies after so many files have moved.
    struct DiesAfter {
        inner: HoldingFolder,
        left: std::sync::atomic::AtomicUsize,
    }

    impl RecycleBin for DiesAfter {
        fn volume(&self, path: &Path) -> Volume {
            self.inner.volume(path)
        }

        fn recycle(&self, files: &[PathBuf]) -> Vec<RecycleOutcome> {
            use std::sync::atomic::Ordering;
            files
                .iter()
                .flat_map(|file| {
                    if self.left.load(Ordering::SeqCst) == 0 {
                        panic!("the app dies in the middle of a part");
                    }
                    self.left.fetch_sub(1, Ordering::SeqCst);
                    self.inner.recycle(std::slice::from_ref(file))
                })
                .collect()
        }

        fn restore(&self, entries: &[BinEntry]) -> Vec<RestoreOutcome> {
            self.inner.restore(entries)
        }

        fn places(&self, files: &[PathBuf]) -> Vec<Option<String>> {
            self.inner.places(files)
        }
    }

    #[test]
    fn two_files_of_one_part_are_never_written_down_at_the_same_place() {
        let folder = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(folder.path()).unwrap();
        // The holding folder has an `A.JPG` from an earlier run, so `A.JPG`
        // is to go to `A (2).JPG`: the name `A (2).JPG` wants for itself.
        for name in ["A.JPG", "A (2).JPG"] {
            RgbImage::from_pixel(48, 32, Rgb([40, 90, 200]))
                .save(root.join(name))
                .unwrap();
        }
        fs::create_dir_all(root.join(crate::holding::HOLDING_DIR)).unwrap();
        fs::write(
            root.join(crate::holding::HOLDING_DIR).join("A.JPG"),
            b"earlier",
        )
        .unwrap();
        let library = Library::open(data.path()).unwrap();
        let shoot = library.import_folder(&root).unwrap();
        let rejects: Vec<MarkUpdate> = library
            .photos(&shoot.id)
            .unwrap()
            .into_iter()
            .map(|photo| MarkUpdate {
                photo_id: photo.id,
                flag: -1,
                rating: 0,
                color: None,
            })
            .collect();
        assert_eq!(rejects.len(), 2);
        library.apply_marks(&rejects).unwrap();
        // The app dies once the part is written down, before anything moves.
        let bin = DiesAfter {
            inner: HoldingFolder::on(Volume {
                root: root.clone(),
                ..fixed_volume()
            }),
            left: 0.into(),
        };

        let died = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            library.finish(&shoot.id, &TO_HOLDING, &bin)
        }));

        assert!(died.is_err());
        let noted: Vec<(String, String)> = library
            .db()
            .prepare("SELECT original_path, bin_path FROM finish_files WHERE state = ?1")
            .unwrap()
            .query_map(params![MOVING], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(noted.len(), 2, "{noted:?}");
        assert_ne!(noted[0].1, noted[1].1, "{noted:?}");
        drop(library);
    }

    #[test]
    fn a_run_that_dies_in_the_middle_of_a_part_leaves_nothing_off_the_record() {
        let shoot = Shoot::new();
        let before = tree(&shoot);
        // The JPEG and the RAW of `a` move; its sidecar and `f` never do.
        let bin = DiesAfter {
            inner: holding(&shoot),
            left: 2.into(),
        };
        let died = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            shoot.library.finish(&shoot.id, &TO_HOLDING, &bin)
        }));
        assert!(died.is_err());
        let names = tree_names(&shoot);
        assert!(names.contains(&"确定删除/framescout-test-a.JPG".to_string()));
        assert!(names.contains(&"framescout-test-a.xmp".to_string()));

        // The next time the app looks, both files are on record and `a`,
        // whose JPEG is away, is not shown.
        let last = shoot
            .library
            .last_finish(&shoot.id)
            .unwrap()
            .expect("what moved before the app died is on record");
        assert_eq!(last.recycled_files, 2);
        assert!(!shoot.shown().contains(&"framescout-test-a.JPG".to_string()));
        assert!(shoot.shown().contains(&"framescout-test-f.JPG".to_string()));

        let undone = shoot
            .library
            .undo_finish(&last.batch_id, &holding(&shoot))
            .unwrap();

        assert!(undone.complete, "{undone:?}");
        assert_eq!(tree(&shoot), before);
        assert!(shoot.shown().contains(&"framescout-test-a.JPG".to_string()));
    }

    #[test]
    fn a_run_that_never_moved_a_file_it_wrote_down_forgets_it() {
        let shoot = Shoot::new();
        let before = tree(&shoot);
        let bin = DiesAfter {
            inner: holding(&shoot),
            left: 0.into(),
        };
        let died = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            shoot.library.finish(&shoot.id, &TO_HOLDING, &bin)
        }));
        assert!(died.is_err());

        assert_eq!(shoot.library.last_finish(&shoot.id).unwrap(), None);
        assert_eq!(tree(&shoot), before);
        assert_eq!(shoot.shown().len(), 6);
        // And the run can be made again.
        let report = shoot
            .library
            .finish(&shoot.id, &TO_HOLDING, &holding(&shoot))
            .unwrap();
        assert_eq!(report.recycled_files, 4, "{report:?}");
    }

    #[test]
    fn a_run_larger_than_the_recycle_bin_goes_through_to_the_holding_folder() {
        let shoot = Shoot::new();
        let small_bin = Volume {
            bin_capacity: Some(1),
            ..fixed_volume()
        };
        let to_bin = shoot
            .library
            .finish_plan(&shoot.id, &FakeBin::on(small_bin))
            .unwrap();
        let to_holding = shoot
            .library
            .finish_plan(&shoot.id, &holding(&shoot))
            .unwrap();

        assert_eq!(to_bin.recycle_refused, Some(Refusal::TooLarge));
        assert_eq!(to_holding.recycle_refused, None);
        assert_eq!(to_holding.recycle_files, to_bin.recycle_files);
    }
}
