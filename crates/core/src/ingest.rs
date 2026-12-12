//! Importing from a memory card: find the cards that are plugged in, copy
//! their photos into the photo folder with a hash check of every copy, and
//! hand each photo over as soon as it has landed, so culling can start while
//! the copy runs.
//!
//! Files on the card are only ever opened for reading. A copy is written
//! under a temporary name next to its destination, read back and compared
//! with the bytes read from the card, and only then given its real name. A
//! file that already exists at the destination is never replaced.

use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use serde::Serialize;
use walkdir::WalkDir;

use crate::finish::Problem;
use crate::formats::{is_jpeg, is_raw};
use crate::library::unix_now;
use crate::meta::read_meta;
use crate::scan::ScannedPhoto;

const CHUNK: usize = 1 << 20;
/// Extension of a copy that has not been checked yet. The scanner ignores it.
const PART_SUFFIX: &str = "framescout-part";

/// A memory card, or any folder that holds a camera's `DCIM` folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Card {
    /// The folder that holds `DCIM`: a drive root for a card.
    pub root: String,
    pub label: String,
    /// Photos with a JPEG.
    pub photos: u32,
    /// RAW files without a JPEG. They are copied but not shown.
    pub raw_only: u32,
    /// Photo files (JPEG and RAW) and their total size: what an import copies.
    pub files: u32,
    pub bytes: u64,
    /// Files in `DCIM` that are not photos (videos, the camera's own files). Not copied.
    pub other_files: u32,
    pub first_captured: Option<String>,
}

/// What a copy would do. Nothing has been written yet.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CopyPlan {
    pub source: String,
    pub dest: String,
    pub photos: u32,
    pub files: u32,
    pub bytes: u64,
    /// Files already at the destination with the same size. They are compared
    /// with the card by hash during the copy and skipped when equal.
    pub already_there: u32,
    /// Destination files that exist with other contents. Their photos are
    /// left out; nothing at the destination is replaced.
    pub conflicts: Vec<String>,
    /// Card folders such as `100CANON` are kept only when two of them hold a
    /// file of the same name; otherwise all photos go into one folder.
    pub keeps_folders: bool,
    pub other_files: u32,
    #[serde(skip)]
    groups: Vec<PlannedGroup>,
}

#[derive(Debug, Clone)]
struct PlannedGroup {
    /// RAW files first, the JPEG last: a photo is shown once its JPEG lands,
    /// and by then its RAW is there too.
    files: Vec<PlannedFile>,
    jpeg: Option<usize>,
    conflict: Option<String>,
}

#[derive(Debug, Clone)]
struct PlannedFile {
    from: PathBuf,
    /// Relative to the destination folder.
    rel: PathBuf,
    size: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CopyProgress {
    pub photos_done: u32,
    pub photos: u32,
    pub bytes_done: u64,
    pub bytes: u64,
    pub failed: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CopyReport {
    pub dest: String,
    /// Photos whose every file is at the destination and matches the card.
    pub photos: u32,
    pub copied_files: u32,
    /// Files that were at the destination already, with the card's bytes.
    pub already_there: u32,
    pub bytes: u64,
    /// `conflict` (another file of that name is there), `verify-failed`
    /// (the copy read back differently), or the system's message.
    pub failed: Vec<Problem>,
    /// Why the copy ended before the last photo: `card-removed` or `cancelled`.
    pub stopped: Option<String>,
    /// Every file with its hash, in the app's data folder.
    pub manifest: String,
}

/// The folder a card import goes to: `<photo root>\YYYY\YYYY-MM-DD name`.
pub fn shoot_folder(photo_root: &Path, date: &str, name: &str) -> Result<PathBuf> {
    let bytes = date.as_bytes();
    let valid = bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| index == 4 || index == 7 || byte.is_ascii_digit());
    if !valid {
        return Err(anyhow!("date {date:?} is not YYYY-MM-DD"));
    }
    let name = clean_name(name);
    let folder = if name.is_empty() {
        date.to_string()
    } else {
        format!("{date} {name}")
    };
    Ok(photo_root.join(&date[..4]).join(folder))
}

/// A name that Windows accepts as a folder name.
fn clean_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                ' '
            } else {
                c
            }
        })
        .collect();
    let words: Vec<&str> = cleaned.split_whitespace().collect();
    words.join(" ").trim_end_matches('.').trim().to_string()
}

/// The card a chosen folder belongs to: the folder itself when it holds
/// `DCIM`, or the folder above the `DCIM` it is in.
pub fn card_root(path: &Path) -> Option<PathBuf> {
    path.ancestors().find_map(|ancestor| {
        if dcim_of(ancestor).is_some() {
            Some(ancestor.to_path_buf())
        } else if ancestor
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("DCIM"))
        {
            ancestor.parent().map(Path::to_path_buf)
        } else {
            None
        }
    })
}

fn dcim_of(root: &Path) -> Option<PathBuf> {
    fs::read_dir(root)
        .ok()?
        .filter_map(Result::ok)
        .find_map(|entry| {
            let path = entry.path();
            // Followed if it is a link: a card copied to disk may be reached through one.
            (entry.file_name().eq_ignore_ascii_case("DCIM") && path.is_dir()).then_some(path)
        })
}

struct CardGroup {
    dir: PathBuf,
    /// Lower-case name without extension: what pairs a JPEG with its RAW.
    stem: String,
    /// RAW files first, then JPEG files, each in path order. The first JPEG
    /// and the first RAW are the photo's, as the library's scan picks them.
    files: Vec<(PathBuf, u64)>,
}

/// Photo files in `DCIM` grouped by folder and name, in name order, and the
/// number of other files.
fn card_groups(dcim: &Path) -> (Vec<CardGroup>, u32) {
    let mut groups: BTreeMap<(PathBuf, String), Vec<(PathBuf, u64)>> = BTreeMap::new();
    let mut other = 0;
    for entry in WalkDir::new(dcim)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| {
            entry.depth() == 0
                || !entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| name.starts_with('.') && name.len() > 1)
        })
        .filter_map(Result::ok)
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.into_path();
        let stem = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .map(str::to_lowercase);
        let (Some(stem), true) = (stem, is_jpeg(&path) || is_raw(&path)) else {
            other += 1;
            continue;
        };
        let size = fs::metadata(&path).map_or(0, |metadata| metadata.len());
        let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
        groups.entry((dir, stem)).or_default().push((path, size));
    }
    let groups = groups
        .into_iter()
        .map(|((dir, stem), mut files)| {
            files.sort_by_key(|(path, _)| (is_jpeg(path), path.clone()));
            CardGroup { dir, stem, files }
        })
        .collect();
    (groups, other)
}

/// Describes the card whose root is `root`, or `None` without a `DCIM`.
pub fn card_at(root: &Path, label: &str) -> Option<Card> {
    let dcim = dcim_of(root)?;
    let (groups, other_files) = card_groups(&dcim);
    let mut card = Card {
        root: root.to_string_lossy().into_owned(),
        label: label.to_string(),
        photos: 0,
        raw_only: 0,
        files: 0,
        bytes: 0,
        other_files,
        first_captured: None,
    };
    for group in &groups {
        let jpeg = group.files.iter().find(|(path, _)| is_jpeg(path));
        match jpeg {
            Some((path, _)) => {
                card.photos += 1;
                if card.first_captured.is_none() {
                    card.first_captured = read_meta(path).captured_at;
                }
            }
            None => card.raw_only += 1,
        }
        card.files += group.files.len() as u32;
        card.bytes += group.files.iter().map(|(_, size)| size).sum::<u64>();
    }
    Some(card)
}

/// Plans copying the photos of the card at `card_root` into `dest`. Refuses
/// a destination on the card itself.
pub fn plan_copy(card_root: &Path, dest: &Path) -> Result<CopyPlan> {
    let dcim = dcim_of(card_root)
        .with_context(|| format!("{} has no DCIM folder", card_root.display()))?;
    let card = fs::canonicalize(card_root)?;
    if existing_ancestor(dest).is_some_and(|ancestor| ancestor.starts_with(&card)) {
        return Err(anyhow!("the destination is on the card itself"));
    }
    let (groups, other_files) = card_groups(&dcim);

    // A JPEG and a RAW pair up by name without extension. Card folders are
    // kept when two of them share such a name, so no RAW lands next to
    // another folder's JPEG.
    let mut folders_of: HashMap<&str, usize> = HashMap::new();
    for group in &groups {
        *folders_of.entry(group.stem.as_str()).or_default() += 1;
    }
    let keeps_folders = folders_of.values().any(|count| *count > 1);
    // Photo files already at the destination, by folder and name without extension.
    let mut listings: HashMap<PathBuf, HashMap<String, Vec<ExistingFile>>> = HashMap::new();

    let mut plan = CopyPlan {
        source: card_root.to_string_lossy().into_owned(),
        dest: dest.to_string_lossy().into_owned(),
        photos: 0,
        files: 0,
        bytes: 0,
        already_there: 0,
        conflicts: Vec::new(),
        keeps_folders,
        other_files,
        groups: Vec::new(),
    };
    for group in groups {
        let folder = group.dir.strip_prefix(&dcim).unwrap_or(Path::new(""));
        let mut planned = PlannedGroup {
            files: Vec::new(),
            jpeg: None,
            conflict: None,
        };
        let target = if keeps_folders {
            dest.join(folder)
        } else {
            dest.to_path_buf()
        };
        let own: HashMap<String, u64> = group
            .files
            .iter()
            .map(|(path, size)| (lower_name(path), *size))
            .collect();
        // A file of the same name without extension that this photo does not
        // bring (another day's JPEG, another camera's RAW), or one of its own
        // names with another size, keeps the whole photo out.
        let listing = listings
            .entry(target.clone())
            .or_insert_with(|| photo_files_by_stem(&target));
        for there in listing.get(&group.stem).into_iter().flatten() {
            if own.get(&there.lower) == Some(&there.size) {
                plan.already_there += 1;
            } else {
                plan.conflicts.push(there.name.clone());
                planned.conflict.get_or_insert(there.name.clone());
            }
        }
        for (from, size) in group.files {
            let name = from.file_name().unwrap_or_default().to_os_string();
            let rel = if keeps_folders {
                folder.join(&name)
            } else {
                PathBuf::from(&name)
            };
            if is_jpeg(&from) && planned.jpeg.is_none() {
                planned.jpeg = Some(planned.files.len());
                plan.photos += 1;
            }
            plan.files += 1;
            plan.bytes += size;
            planned.files.push(PlannedFile { from, rel, size });
        }
        plan.groups.push(planned);
    }
    Ok(plan)
}

impl CopyPlan {
    /// The same plan cut to its first `photos` photos. For measuring.
    pub fn first(mut self, photos: usize) -> Self {
        self.groups.truncate(photos);
        let files = self.groups.iter().flat_map(|group| &group.files);
        self.files = files.clone().count() as u32;
        self.bytes = files.map(|file| file.size).sum();
        self.photos = self
            .groups
            .iter()
            .filter(|group| group.jpeg.is_some())
            .count() as u32;
        self
    }
}

fn lower_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase()
}

struct ExistingFile {
    name: String,
    lower: String,
    size: u64,
}

/// JPEG and RAW files directly in `folder`, by lower-case name without
/// extension. Empty when the folder does not exist.
fn photo_files_by_stem(folder: &Path) -> HashMap<String, Vec<ExistingFile>> {
    let mut files: HashMap<String, Vec<ExistingFile>> = HashMap::new();
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if !(is_jpeg(&path) || is_raw(&path)) {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        let size = entry.metadata().map_or(0, |metadata| metadata.len());
        files
            .entry(stem.to_lowercase())
            .or_default()
            .push(ExistingFile {
                name: entry.file_name().to_string_lossy().into_owned(),
                lower: lower_name(&path),
                size,
            });
    }
    files
}

/// The closest folder above `path` (or `path` itself) that exists, resolved.
fn existing_ancestor(path: &Path) -> Option<PathBuf> {
    path.ancestors()
        .find(|ancestor| ancestor.exists())
        .and_then(|ancestor| fs::canonicalize(ancestor).ok())
}

/// Copies the planned photos. `landed` is called after each photo with the
/// progress so far and, when all of its files are at the destination, the
/// photo with its new paths. Returning `false` stops the copy.
pub fn run_copy(
    plan: &CopyPlan,
    data_dir: &Path,
    mut landed: impl FnMut(&CopyProgress, Option<ScannedPhoto>) -> bool,
) -> Result<CopyReport> {
    let dest = Path::new(&plan.dest);
    fs::create_dir_all(dest).with_context(|| format!("create {}", dest.display()))?;
    // The library knows photos by their resolved path; use the same here.
    let dest = fs::canonicalize(dest)?;
    let source = PathBuf::from(&plan.source);

    let imports = data_dir.join("imports");
    fs::create_dir_all(&imports)?;
    let folder_name = dest.file_name().unwrap_or_default().to_string_lossy();
    let manifest_path = imports.join(format!("{}-{}.tsv", unix_now(), clean_name(&folder_name)));
    let mut manifest = BufWriter::new(File::create(&manifest_path)?);
    writeln!(manifest, "blake3\tbytes\tcard\tcopy\tresult")?;

    let mut report = CopyReport {
        dest: dest.to_string_lossy().into_owned(),
        manifest: manifest_path.to_string_lossy().into_owned(),
        ..CopyReport::default()
    };
    let mut progress = CopyProgress {
        photos: plan.photos,
        bytes: plan.bytes,
        ..CopyProgress::default()
    };

    'groups: for group in &plan.groups {
        // Copying on into a folder made anew would scatter the shoot.
        if let Some(stop) = gone(&source, &dest) {
            report.stopped = Some(stop.into());
            break;
        }
        let mut whole = true;
        if let Some(name) = &group.conflict {
            report.failed.push(Problem {
                file_name: name.clone(),
                reason: "conflict".into(),
            });
            whole = false;
        }
        // The photo's files already at the destination are compared with the
        // card before anything of it is written: a RAW is never put next to a
        // JPEG that is not its own.
        let mut there: Vec<Option<blake3::Hash>> = vec![None; group.files.len()];
        for (index, file) in group.files.iter().enumerate() {
            let to = dest.join(&file.rel);
            if !whole || !to.exists() {
                continue;
            }
            match same_bytes(&file.from, &to) {
                Ok((true, hash)) => there[index] = Some(hash),
                Ok((false, hash)) => {
                    log(&mut manifest, Some(&hash), file, &to, "conflict")?;
                    report.failed.push(Problem::new(&file.from, "conflict"));
                    whole = false;
                }
                Err(reason) => {
                    log(&mut manifest, None, file, &to, "failed")?;
                    if let Some(stop) = gone(&source, &dest) {
                        report.stopped = Some(stop.into());
                        break 'groups;
                    }
                    report.failed.push(Problem::new(&file.from, reason));
                    whole = false;
                }
            }
        }
        for (index, file) in group.files.iter().enumerate() {
            if !whole {
                break;
            }
            let to = dest.join(&file.rel);
            if let Some(hash) = there[index] {
                log(&mut manifest, Some(&hash), file, &to, "already-there")?;
                report.already_there += 1;
                report.bytes += file.size;
                continue;
            }
            let copied = to
                .parent()
                .map_or(Ok(()), fs::create_dir_all)
                .map_err(io_reason)
                .and_then(|()| copy_verified(&file.from, &to));
            match copied {
                Ok(hash) => {
                    log(&mut manifest, Some(&hash), file, &to, "copied")?;
                    report.copied_files += 1;
                    report.bytes += file.size;
                }
                Err(reason) => {
                    log(&mut manifest, None, file, &to, "failed")?;
                    if let Some(stop) = gone(&source, &dest) {
                        report.stopped = Some(stop.into());
                        break 'groups;
                    }
                    report.failed.push(Problem::new(&file.from, reason));
                    whole = false;
                }
            }
        }
        progress.bytes_done += group.files.iter().map(|file| file.size).sum::<u64>();
        let photo = match group.jpeg {
            Some(jpeg) => {
                progress.photos_done += 1;
                if whole {
                    report.photos += 1;
                    let raw = group
                        .files
                        .iter()
                        .find(|file| is_raw(&file.from))
                        .map(|file| dest.join(&file.rel));
                    Some(ScannedPhoto {
                        jpeg: dest.join(&group.files[jpeg].rel),
                        raw,
                    })
                } else {
                    progress.failed += 1;
                    None
                }
            }
            None => None,
        };
        if !landed(&progress, photo) {
            report.stopped = Some("cancelled".into());
            break;
        }
    }
    manifest.flush()?;
    Ok(report)
}

fn log(
    manifest: &mut impl Write,
    hash: Option<&blake3::Hash>,
    file: &PlannedFile,
    to: &Path,
    result: &str,
) -> io::Result<()> {
    let hash = hash.map_or(String::new(), |hash| hash.to_hex().to_string());
    writeln!(
        manifest,
        "{hash}\t{}\t{}\t{}\t{result}",
        file.size,
        file.from.display(),
        to.display()
    )?;
    manifest.flush()
}

/// Why the copy cannot go on: the card or the destination is no longer there.
fn gone(source: &Path, dest: &Path) -> Option<&'static str> {
    if !source.exists() {
        Some("card-removed")
    } else if !dest.exists() {
        Some("destination-removed")
    } else {
        None
    }
}

fn part_path(to: &Path) -> PathBuf {
    let mut name = to.file_name().unwrap_or_default().to_os_string();
    name.push(".");
    name.push(PART_SUFFIX);
    to.with_file_name(name)
}

fn io_reason(error: io::Error) -> String {
    error.to_string()
}

/// Copies under a temporary name, reads the copy back, and gives it its
/// name only when its hash matches the bytes read from the source (the
/// card, or a photo being exported). Never replaces a file at `to`.
pub(crate) fn copy_verified(from: &Path, to: &Path) -> std::result::Result<blake3::Hash, String> {
    let part = part_path(to);
    let result = (|| {
        let mut source = File::open(from).map_err(io_reason)?;
        let modified = source.metadata().and_then(|metadata| metadata.modified());
        // A temporary copy left by an earlier run that stopped is FrameScout's own.
        if part.exists() {
            // deletes-own: a `.part` copy an earlier run left in the destination.
            fs::remove_file(&part).map_err(io_reason)?;
        }
        let mut out = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&part)
            .map_err(io_reason)?;
        let mut hasher = blake3::Hasher::new();
        let mut buffer = vec![0; CHUNK];
        loop {
            let read = source.read(&mut buffer).map_err(io_reason)?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
            out.write_all(&buffer[..read]).map_err(io_reason)?;
        }
        if let Ok(modified) = modified {
            // Keep the camera's time on the copy, as Explorer's copy does.
            let _ = out.set_modified(modified);
        }
        out.sync_all().map_err(io_reason)?;
        drop(out);
        let read = hasher.finalize();
        if hash_from_disk(&part).map_err(io_reason)? != read {
            return Err("verify-failed".to_string());
        }
        rename_new(&part, to).map_err(io_reason)?;
        Ok(read)
    })();
    if result.is_err() {
        // deletes-own: the failed `.part` copy; the card's file is untouched.
        let _ = fs::remove_file(&part);
    }
    result
}

pub(crate) fn hash_file(path: &Path) -> io::Result<blake3::Hash> {
    let mut file = File::open(path)?;
    let mut hasher = blake3::Hasher::new();
    let mut buffer = vec![0; CHUNK];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            return Ok(hasher.finalize());
        }
        hasher.update(&buffer[..read]);
    }
}

/// Hashes a file as it is on the disk. Windows would otherwise answer a read
/// straight after the write from its file cache, which proves nothing about
/// the disk, so the read bypasses the cache (after `sync_all`, the data is
/// on the disk). Falls back to an ordinary read where the volume refuses that.
#[cfg(windows)]
fn hash_from_disk(path: &Path) -> io::Result<blake3::Hash> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_FLAG_NO_BUFFERING: u32 = 0x2000_0000;
    // Unbuffered reads need a buffer aligned to the sector size and a length
    // that is a multiple of it; 4096 covers every disk in use.
    const ALIGN: usize = 4096;
    let Ok(mut file) = OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_NO_BUFFERING)
        .open(path)
    else {
        return hash_file(path);
    };
    let mut storage = vec![0u8; CHUNK + ALIGN];
    let offset = storage.as_ptr().align_offset(ALIGN);
    let buffer = &mut storage[offset..offset + CHUNK];
    let mut hasher = blake3::Hasher::new();
    loop {
        let read = match file.read(buffer) {
            Ok(read) => read,
            Err(error) if error.raw_os_error() == Some(87) => return hash_file(path),
            Err(error) => return Err(error),
        };
        if read == 0 {
            return Ok(hasher.finalize());
        }
        hasher.update(&buffer[..read]);
    }
}

#[cfg(not(windows))]
fn hash_from_disk(path: &Path) -> io::Result<blake3::Hash> {
    hash_file(path)
}

/// Whether the file at the destination holds the card file's bytes, and the card file's hash.
fn same_bytes(from: &Path, to: &Path) -> std::result::Result<(bool, blake3::Hash), String> {
    let card = hash_file(from).map_err(io_reason)?;
    let there = hash_file(to).map_err(io_reason)?;
    Ok((card == there, card))
}

/// Renames `from` to `to`, failing instead of replacing when `to` exists.
#[cfg(windows)]
pub(crate) fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    use windows::core::HSTRING;
    use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_WRITE_THROUGH};
    unsafe {
        MoveFileExW(
            &HSTRING::from(from.as_os_str()),
            &HSTRING::from(to.as_os_str()),
            MOVEFILE_WRITE_THROUGH,
        )
    }
    .map_err(io::Error::from)
}

#[cfg(not(windows))]
pub(crate) fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    fs::hard_link(from, to)?;
    // deletes-own: the old name of a file just hard-linked to its new one (a move).
    fs::remove_file(from)
}

/// Removable drives (and fixed drives other than the system drive) with a
/// `DCIM` folder at their root, with their volume labels. Cheap enough to
/// call every few seconds: it reads no folder but the root.
#[cfg(windows)]
pub fn card_roots() -> Vec<(PathBuf, String)> {
    use windows::core::HSTRING;
    use windows::Win32::Storage::FileSystem::{
        GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
    };
    const DRIVE_REMOVABLE: u32 = 2;
    const DRIVE_FIXED: u32 = 3;

    let system = std::env::var("SystemDrive")
        .unwrap_or_else(|_| "C:".into())
        .to_ascii_uppercase();
    let drives = unsafe { GetLogicalDrives() };
    let mut roots = Vec::new();
    for index in 0..26u8 {
        if drives & (1 << index) == 0 {
            continue;
        }
        let letter = format!("{}:", char::from(b'A' + index));
        if letter == system {
            continue;
        }
        let root = format!("{letter}\\");
        let kind = unsafe { GetDriveTypeW(&HSTRING::from(root.as_str())) };
        if kind != DRIVE_REMOVABLE && kind != DRIVE_FIXED {
            continue;
        }
        // Fails for an empty card slot, before anything touches the drive.
        let mut label = [0u16; 261];
        if unsafe {
            GetVolumeInformationW(
                &HSTRING::from(root.as_str()),
                Some(&mut label),
                None,
                None,
                None,
                None,
            )
        }
        .is_err()
        {
            continue;
        }
        let root = PathBuf::from(&root);
        if dcim_of(&root).is_none() {
            continue;
        }
        let end = label.iter().position(|c| *c == 0).unwrap_or(label.len());
        let label = String::from_utf16_lossy(&label[..end]);
        roots.push((root, if label.is_empty() { letter } else { label }));
    }
    roots
}

#[cfg(not(windows))]
pub fn card_roots() -> Vec<(PathBuf, String)> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    fn jpeg(path: &Path, shade: u8) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        RgbImage::from_pixel(32, 24, Rgb([shade, 100, 50]))
            .save_with_format(path, image::ImageFormat::Jpeg)
            .unwrap();
    }

    fn file(path: &Path, bytes: &[u8]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    fn fingerprint(root: &Path) -> Vec<(PathBuf, Vec<u8>, Option<std::time::SystemTime>)> {
        let mut files: Vec<_> = WalkDir::new(root)
            .into_iter()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_file())
            .map(|entry| {
                (
                    entry.path().to_path_buf(),
                    fs::read(entry.path()).unwrap(),
                    entry.metadata().unwrap().modified().ok(),
                )
            })
            .collect();
        files.sort();
        files
    }

    fn files_in(root: &Path) -> Vec<String> {
        let mut names: Vec<String> = WalkDir::new(root)
            .into_iter()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_file())
            .map(|entry| {
                entry
                    .path()
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();
        names.sort();
        names
    }

    /// A Canon-like card: two photos with RAW, one JPEG only, one RAW only, a video.
    fn canon_card() -> tempfile::TempDir {
        let card = tempfile::tempdir().unwrap();
        let folder = card.path().join("DCIM").join("100CANON");
        jpeg(&folder.join("IMG_0001.JPG"), 10);
        file(&folder.join("IMG_0001.CR3"), b"raw one");
        jpeg(&folder.join("IMG_0002.JPG"), 20);
        file(&folder.join("IMG_0002.CR3"), b"raw two");
        jpeg(&folder.join("IMG_0003.JPG"), 30);
        file(&folder.join("IMG_0004.CR3"), b"raw only");
        file(&folder.join("MVI_0005.MP4"), b"video");
        file(
            &card.path().join("DCIM").join("CANONMSC").join("M0100.CTG"),
            b"c",
        );
        card
    }

    fn copy_all(plan: &CopyPlan, data: &Path) -> (CopyReport, Vec<ScannedPhoto>) {
        let mut landed = Vec::new();
        let report = run_copy(plan, data, |_, photo| {
            landed.extend(photo);
            true
        })
        .unwrap();
        (report, landed)
    }

    #[test]
    fn a_card_is_described_by_the_photos_on_it() {
        let card = canon_card();
        let found = card_at(card.path(), "EOS_DIGITAL").unwrap();
        assert_eq!(
            (found.photos, found.raw_only, found.files, found.other_files),
            (3, 1, 6, 2)
        );
        assert_eq!(found.label, "EOS_DIGITAL");
        assert!(card_at(&card.path().join("DCIM"), "x").is_none());
    }

    #[test]
    fn the_card_is_found_from_any_folder_on_it() {
        let card = canon_card();
        let root = card.path().to_path_buf();
        assert_eq!(card_root(&root), Some(root.clone()));
        assert_eq!(card_root(&root.join("DCIM")), Some(root.clone()));
        assert_eq!(card_root(&root.join("DCIM").join("100CANON")), Some(root));
        let elsewhere = tempfile::tempdir().unwrap();
        assert_eq!(card_root(elsewhere.path()), None);
    }

    #[test]
    fn imports_go_into_a_dated_folder_with_a_name_windows_accepts() {
        let root = Path::new("D:/Photos");
        assert_eq!(
            shoot_folder(root, "2026-11-30", "Shanghai GP").unwrap(),
            root.join("2026").join("2026-11-30 Shanghai GP")
        );
        assert_eq!(
            shoot_folder(root, "2026-11-30", "  F1: Q/R?  ").unwrap(),
            root.join("2026").join("2026-11-30 F1 Q R")
        );
        assert_eq!(
            shoot_folder(root, "2026-11-30", "").unwrap(),
            root.join("2026").join("2026-11-30")
        );
        assert!(shoot_folder(root, "30.11.2026", "x").is_err());
        assert!(shoot_folder(root, "2026-11-3x", "x").is_err());
    }

    #[test]
    fn every_photo_is_copied_with_a_matching_hash_and_the_card_is_left_as_it_was() {
        let card = canon_card();
        let photos = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let before = fingerprint(card.path());
        let dest = photos.path().join("2026").join("2026-11-30 test");

        let plan = plan_copy(card.path(), &dest).unwrap();
        assert_eq!((plan.photos, plan.files, plan.already_there), (3, 6, 0));
        assert!(!plan.keeps_folders);
        assert_eq!(plan.other_files, 2);

        let mut seen = Vec::new();
        let report = run_copy(&plan, data.path(), |progress, photo| {
            seen.push((progress.photos_done, photo));
            true
        })
        .unwrap();
        assert_eq!(fingerprint(card.path()), before);
        assert_eq!(
            files_in(&dest),
            vec![
                "IMG_0001.CR3",
                "IMG_0001.JPG",
                "IMG_0002.CR3",
                "IMG_0002.JPG",
                "IMG_0003.JPG",
                "IMG_0004.CR3"
            ]
        );
        let folder = card.path().join("DCIM").join("100CANON");
        for name in ["IMG_0001.JPG", "IMG_0001.CR3", "IMG_0004.CR3"] {
            assert_eq!(
                fs::read(dest.join(name)).unwrap(),
                fs::read(folder.join(name)).unwrap()
            );
            assert_eq!(
                fs::metadata(dest.join(name)).unwrap().modified().unwrap(),
                fs::metadata(folder.join(name)).unwrap().modified().unwrap()
            );
        }
        assert_eq!(
            (report.photos, report.copied_files, report.already_there),
            (3, 6, 0)
        );
        assert!(report.failed.is_empty() && report.stopped.is_none());
        assert_eq!(report.bytes, plan.bytes);

        // Each photo is handed over once, with its RAW, in name order; the RAW-only one is not.
        let landed: Vec<(u32, String, Option<String>)> = seen
            .into_iter()
            .filter_map(|(done, photo)| {
                let photo = photo?;
                let name = |path: &Path| path.file_name().unwrap().to_string_lossy().into_owned();
                Some((done, name(&photo.jpeg), photo.raw.as_deref().map(name)))
            })
            .collect();
        assert_eq!(
            landed,
            vec![
                (1, "IMG_0001.JPG".into(), Some("IMG_0001.CR3".into())),
                (2, "IMG_0002.JPG".into(), Some("IMG_0002.CR3".into())),
                (3, "IMG_0003.JPG".into(), None),
            ]
        );

        // The manifest lists every file with the hash of its bytes.
        let manifest = fs::read_to_string(&report.manifest).unwrap();
        let lines: Vec<&str> = manifest.lines().skip(1).collect();
        assert_eq!(lines.len(), 6);
        let first: Vec<&str> = lines[0].split('\t').collect();
        assert_eq!(
            first[0],
            blake3::hash(&fs::read(folder.join("IMG_0001.CR3")).unwrap())
                .to_hex()
                .as_str()
        );
        assert_eq!(first[4], "copied");
        assert!(Path::new(&report.manifest).starts_with(data.path()));
    }

    #[test]
    fn a_card_copied_again_is_checked_and_not_copied_twice() {
        let card = canon_card();
        let photos = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let dest = photos.path().join("shoot");
        copy_all(&plan_copy(card.path(), &dest).unwrap(), data.path());

        let plan = plan_copy(card.path(), &dest).unwrap();
        assert_eq!(plan.already_there, 6);
        assert!(plan.conflicts.is_empty());
        let (report, landed) = copy_all(&plan, data.path());
        assert_eq!(
            (report.copied_files, report.already_there, report.photos),
            (0, 6, 3)
        );
        assert_eq!(landed.len(), 3);
    }

    #[test]
    fn a_different_file_at_the_destination_is_never_replaced() {
        let card = canon_card();
        let photos = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let dest = photos.path().join("shoot");
        // Another day's IMG_0001.JPG, and an IMG_0002.CR3 of the same size as the card's.
        file(&dest.join("IMG_0001.JPG"), b"a different photo");
        file(&dest.join("IMG_0002.CR3"), b"raw TWO");

        let plan = plan_copy(card.path(), &dest).unwrap();
        assert_eq!(plan.conflicts, vec!["IMG_0001.JPG".to_string()]);
        let (report, landed) = copy_all(&plan, data.path());

        assert_eq!(
            fs::read(dest.join("IMG_0001.JPG")).unwrap(),
            b"a different photo"
        );
        assert_eq!(fs::read(dest.join("IMG_0002.CR3")).unwrap(), b"raw TWO");
        let reasons: Vec<(&str, &str)> = report
            .failed
            .iter()
            .map(|problem| (problem.file_name.as_str(), problem.reason.as_str()))
            .collect();
        assert_eq!(
            reasons,
            vec![("IMG_0001.JPG", "conflict"), ("IMG_0002.CR3", "conflict")]
        );
        // The photos whose files are all in place are handed over; the others are not.
        let names: Vec<String> = landed
            .iter()
            .map(|photo| {
                photo
                    .jpeg
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(names, vec!["IMG_0003.JPG"]);
        assert!(!dest.join("IMG_0002.JPG").exists());
        assert_eq!(report.photos, 1);
    }

    #[test]
    fn photos_of_the_same_name_in_two_card_folders_keep_their_folders() {
        let card = tempfile::tempdir().unwrap();
        let dcim = card.path().join("DCIM");
        jpeg(&dcim.join("100CANON").join("IMG_0001.JPG"), 1);
        jpeg(&dcim.join("101CANON").join("IMG_0001.JPG"), 2);
        let photos = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let dest = photos.path().join("shoot");

        let plan = plan_copy(card.path(), &dest).unwrap();
        assert!(plan.keeps_folders);
        let (report, _) = copy_all(&plan, data.path());
        assert_eq!(report.copied_files, 2);
        assert_eq!(
            files_in(&dest),
            vec!["100CANON/IMG_0001.JPG", "101CANON/IMG_0001.JPG"]
        );
    }

    #[test]
    fn a_partial_copy_left_by_an_earlier_run_is_replaced_and_none_stays_behind() {
        let card = canon_card();
        let photos = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let dest = photos.path().join("shoot");
        file(&part_path(&dest.join("IMG_0002.JPG")), b"half a fi");

        let (report, _) = copy_all(&plan_copy(card.path(), &dest).unwrap(), data.path());
        assert!(report.failed.is_empty());
        assert!(files_in(&dest)
            .iter()
            .all(|name| !name.ends_with(PART_SUFFIX)));
        assert_eq!(
            fs::read(dest.join("IMG_0002.JPG")).unwrap(),
            fs::read(card.path().join("DCIM/100CANON/IMG_0002.JPG")).unwrap()
        );
    }

    #[test]
    fn a_copy_can_be_stopped_between_photos() {
        let card = canon_card();
        let photos = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let dest = photos.path().join("shoot");
        let plan = plan_copy(card.path(), &dest).unwrap();
        let report = run_copy(&plan, data.path(), |progress, _| progress.photos_done < 1).unwrap();
        assert_eq!(report.stopped.as_deref(), Some("cancelled"));
        assert_eq!(files_in(&dest), vec!["IMG_0001.CR3", "IMG_0001.JPG"]);
    }

    #[test]
    fn a_card_taken_out_during_the_copy_stops_it() {
        let card = canon_card();
        let photos = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let dest = photos.path().join("shoot");
        let plan = plan_copy(card.path(), &dest).unwrap();
        let report = run_copy(&plan, data.path(), |progress, _| {
            if progress.photos_done == 1 {
                // Stands in for pulling the card out.
                fs::remove_dir_all(card.path()).unwrap();
            }
            true
        })
        .unwrap();
        assert_eq!(report.stopped.as_deref(), Some("card-removed"));
        assert!(report.failed.is_empty());
        assert_eq!(report.photos, 1);
        assert!(files_in(&dest)
            .iter()
            .all(|name| !name.ends_with(PART_SUFFIX)));
    }

    #[test]
    fn a_raw_is_never_put_next_to_another_folders_jpeg_of_the_same_name() {
        // After the camera's counter rolled over: a JPEG-only photo in one
        // folder, a RAW-only one of the same number in the next.
        let card = tempfile::tempdir().unwrap();
        let dcim = card.path().join("DCIM");
        jpeg(&dcim.join("100CANON").join("IMG_0001.JPG"), 1);
        file(
            &dcim.join("101CANON").join("IMG_0001.CR3"),
            b"another photo's raw",
        );
        let photos = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let dest = photos.path().join("shoot");

        let plan = plan_copy(card.path(), &dest).unwrap();
        assert!(plan.keeps_folders);
        copy_all(&plan, data.path());
        assert_eq!(
            files_in(&dest),
            vec!["100CANON/IMG_0001.JPG", "101CANON/IMG_0001.CR3"]
        );
        let scanned = crate::scan::scan_folder(&dest);
        assert_eq!(scanned.photos.len(), 1);
        assert_eq!(scanned.photos[0].raw, None);
    }

    #[test]
    fn a_photo_is_left_out_when_the_destination_holds_another_file_of_its_name() {
        let card = canon_card();
        let photos = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let dest = photos.path().join("shoot");
        let folder = card.path().join("DCIM").join("100CANON");
        // Another camera's IMG_0004.JPG, where the card has only IMG_0004.CR3,
        // and a JPEG of IMG_0001's size but other bytes, where the card's RAW
        // would be copied first.
        file(&dest.join("IMG_0004.JPG"), b"another camera");
        let mut changed = fs::read(folder.join("IMG_0001.JPG")).unwrap();
        let last = changed.len() - 3;
        changed[last] ^= 0xff;
        file(&dest.join("IMG_0001.JPG"), &changed);

        let plan = plan_copy(card.path(), &dest).unwrap();
        assert_eq!(plan.conflicts, vec!["IMG_0004.JPG".to_string()]);
        let (report, landed) = copy_all(&plan, data.path());

        assert!(!dest.join("IMG_0004.CR3").exists());
        assert!(!dest.join("IMG_0001.CR3").exists());
        assert_eq!(fs::read(dest.join("IMG_0001.JPG")).unwrap(), changed);
        assert_eq!(
            fs::read(dest.join("IMG_0004.JPG")).unwrap(),
            b"another camera"
        );
        let mut reasons: Vec<&str> = report
            .failed
            .iter()
            .map(|problem| problem.file_name.as_str())
            .collect();
        reasons.sort();
        assert_eq!(reasons, vec!["IMG_0001.JPG", "IMG_0004.JPG"]);
        assert_eq!(landed.len(), 2);
    }

    #[test]
    fn the_copy_hands_over_the_jpeg_the_library_will_pick_when_a_name_has_two() {
        let card = tempfile::tempdir().unwrap();
        let folder = card.path().join("DCIM").join("100CANON");
        jpeg(&folder.join("IMG_0001.jpeg"), 1);
        jpeg(&folder.join("IMG_0001.JPG"), 2);
        let photos = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let dest = photos.path().join("shoot");

        let plan = plan_copy(card.path(), &dest).unwrap();
        assert_eq!(plan.photos, 1);
        let (_, landed) = copy_all(&plan, data.path());
        let dest = fs::canonicalize(&dest).unwrap();
        let scanned = crate::scan::scan_folder(&dest);
        assert_eq!(landed.len(), 1);
        assert_eq!(landed[0].jpeg, scanned.photos[0].jpeg);
    }

    #[test]
    fn the_destination_going_away_stops_the_copy() {
        let card = canon_card();
        let photos = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let dest = photos.path().join("shoot");
        let plan = plan_copy(card.path(), &dest).unwrap();
        let report = run_copy(&plan, data.path(), |progress, _| {
            if progress.photos_done == 1 {
                // Stands in for unplugging the drive the photos go to.
                fs::remove_dir_all(&dest).unwrap();
            }
            true
        })
        .unwrap();
        assert_eq!(report.stopped.as_deref(), Some("destination-removed"));
        assert!(report.failed.is_empty());
    }

    #[test]
    fn a_destination_on_the_card_itself_is_refused() {
        let card = canon_card();
        let inside = card.path().join("copies");
        let error = plan_copy(card.path(), &inside).unwrap_err();
        assert!(error.to_string().contains("on the card"), "{error}");
        assert!(!inside.exists());
    }
}
