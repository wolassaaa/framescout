//! Walks a folder and pairs each camera JPEG with the RAW file of the same name
//! in the same directory. Only metadata is read here; file contents are not.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use walkdir::WalkDir;

use crate::formats::{is_jpeg, is_raw};
use crate::holding::{in_holding, HOLDING_DIR};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedPhoto {
    pub jpeg: PathBuf,
    pub raw: Option<PathBuf>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ScanResult {
    pub photos: Vec<ScannedPhoto>,
    /// RAW files without a JPEG partner. Shown to the user, not imported.
    pub raw_only: Vec<PathBuf>,
    /// Folders and files the walk could not read. With any of these the
    /// scan is not the whole folder, and nothing may be concluded from a
    /// photo's absence.
    pub unreadable: Vec<PathBuf>,
}

#[derive(Default)]
struct Slot {
    jpeg: Option<PathBuf>,
    raw: Option<PathBuf>,
}

pub fn scan_folder(root: &Path) -> ScanResult {
    // Key: (directory, lower-case stem). BTreeMap keeps the output stable.
    // Photos in the holding folder have been rejected and moved out: they
    // are not part of any shoot again, whichever folder is imported.
    if in_holding(root) || in_cache(root) {
        return ScanResult::default();
    }
    let mut slots: BTreeMap<(PathBuf, String), Slot> = BTreeMap::new();
    let mut unreadable = Vec::new();
    for entry in WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        // The chosen folder itself may be hidden; only skip hidden children.
        .filter_entry(|entry| {
            entry.depth() == 0
                || !(is_hidden(entry.file_name())
                    || entry.file_type().is_dir() && skipped_folder(entry.file_name()))
        })
    {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                unreadable.push(error.path().unwrap_or(root).to_path_buf());
                continue;
            }
        };
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.into_path();
        let jpeg = is_jpeg(&path);
        if !jpeg && !is_raw(&path) {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        let key = (
            path.parent().map(Path::to_path_buf).unwrap_or_default(),
            stem.to_lowercase(),
        );
        let slot = slots.entry(key).or_default();
        // If a folder holds two candidates (IMG_1.JPG and IMG_1.jpeg), keep
        // the first by path, whatever order the disk lists them in. A card
        // import picks the same one.
        let candidate = if jpeg { &mut slot.jpeg } else { &mut slot.raw };
        if candidate.as_ref().is_none_or(|kept| path < *kept) {
            *candidate = Some(path);
        }
    }

    let mut result = ScanResult {
        unreadable,
        ..ScanResult::default()
    };
    for slot in slots.into_values() {
        match (slot.jpeg, slot.raw) {
            (Some(jpeg), raw) => result.photos.push(ScannedPhoto { jpeg, raw }),
            (None, Some(raw)) => result.raw_only.push(raw),
            (None, None) => {}
        }
    }
    result
}

/// Whether `path` is FrameScout's cache folder or lies inside one: its
/// JPEGs are thumbnails and previews, not photos.
fn in_cache(path: &Path) -> bool {
    path.components()
        .any(|part| part.as_os_str() == crate::library::CACHE_DIR)
}

/// Folders that never hold a shoot's photos: the holding folder, the cache
/// FrameScout keeps at a drive's root, and the folders Windows keeps there
/// (the Recycle Bin, whose files are rejects, and restore points, which
/// cannot be read).
fn skipped_folder(name: &std::ffi::OsStr) -> bool {
    name == HOLDING_DIR
        || name == crate::library::CACHE_DIR
        || name.to_str().is_some_and(|name| {
            ["$RECYCLE.BIN", "RECYCLER", "System Volume Information"]
                .iter()
                .any(|system| name.eq_ignore_ascii_case(system))
        })
}

fn is_hidden(name: &std::ffi::OsStr) -> bool {
    name.to_str()
        .is_some_and(|name| name.starts_with('.') && name.len() > 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn pairs_jpeg_with_raw_by_stem_and_directory() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("100CANON")).unwrap();
        fs::create_dir(root.join(".hidden")).unwrap();
        for name in [
            "100CANON/IMG_0001.JPG",
            "100CANON/IMG_0001.CR2",
            "100CANON/IMG_0002.JPG",
            "100CANON/IMG_0003.CR2",
            "100CANON/notes.txt",
            "DSC_0001.jpg",
            "DSC_0001.NEF",
            ".hidden/IMG_9.JPG",
        ] {
            fs::write(root.join(name), b"x").unwrap();
        }

        let result = scan_folder(root);
        let pairs: Vec<(String, Option<String>)> = result
            .photos
            .iter()
            .map(|photo| {
                (
                    photo
                        .jpeg
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .into_owned(),
                    photo
                        .raw
                        .as_ref()
                        .map(|raw| raw.file_name().unwrap().to_string_lossy().into_owned()),
                )
            })
            .collect();
        assert_eq!(
            pairs,
            vec![
                ("DSC_0001.jpg".into(), Some("DSC_0001.NEF".into())),
                ("IMG_0001.JPG".into(), Some("IMG_0001.CR2".into())),
                ("IMG_0002.JPG".into(), None),
            ]
        );
        assert_eq!(result.raw_only.len(), 1);
        assert!(result.raw_only[0].ends_with("IMG_0003.CR2"));
    }

    #[test]
    fn scan_skips_the_cache_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for folder in ["100EOSR5", "FrameScoutCache/ab"] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        for name in ["100EOSR5/A.JPG", "FrameScoutCache/ab/abcd_t.jpg"] {
            fs::write(root.join(name), b"x").unwrap();
        }
        let names: Vec<_> = scan_folder(root)
            .photos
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
        assert_eq!(names, ["A.JPG"]);
        assert!(scan_folder(&root.join("FrameScoutCache")).photos.is_empty());
    }

    #[test]
    fn scan_skips_the_holding_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for folder in ["100EOSR5", "确定删除/f1/100EOSR5", "100EOSR5/确定删除"] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        for name in [
            "100EOSR5/A.JPG",
            "确定删除/f1/100EOSR5/B.JPG",
            "确定删除/f1/100EOSR5/B.CR3",
            "100EOSR5/确定删除/C.JPG",
            // A file that merely has the name is a photo like any other.
            "100EOSR5/确定删除.JPG",
        ] {
            fs::write(root.join(name), b"x").unwrap();
        }

        let result = scan_folder(root);
        let names: Vec<_> = result
            .photos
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

        assert_eq!(names, ["A.JPG", "确定删除.JPG"]);
        assert!(result.raw_only.is_empty());
        assert!(result.unreadable.is_empty());
        assert_eq!(scan_folder(&root.join("确定删除")), ScanResult::default());
    }

    #[test]
    fn the_system_folders_of_a_drive_root_are_not_photos() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for name in [
            "f1/A.JPG",
            "$RECYCLE.BIN/S-1-5-21/$RABC123.JPG",
            "$Recycle.Bin/$RDEF.CR3",
            "System Volume Information/IndexerVolumeGuid.JPG",
            "RECYCLER/B.JPG",
        ] {
            let path = root.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"x").unwrap();
        }

        let result = scan_folder(root);
        let names: Vec<_> = result
            .photos
            .iter()
            .map(|photo| photo.jpeg.strip_prefix(root).unwrap().to_path_buf())
            .collect();

        assert_eq!(names, [PathBuf::from("f1").join("A.JPG")]);
        assert!(result.raw_only.is_empty());
        assert!(result.unreadable.is_empty());
    }
}
