//! Walks a folder and pairs each camera JPEG with the RAW file of the same name
//! in the same directory. Only metadata is read here; file contents are not.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use walkdir::WalkDir;

use crate::formats::{is_jpeg, is_raw};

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
}

#[derive(Default)]
struct Slot {
    jpeg: Option<PathBuf>,
    raw: Option<PathBuf>,
}

pub fn scan_folder(root: &Path) -> ScanResult {
    // Key: (directory, lower-case stem). BTreeMap keeps the output stable.
    let mut slots: BTreeMap<(PathBuf, String), Slot> = BTreeMap::new();
    for entry in WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        // The chosen folder itself may be hidden; only skip hidden children.
        .filter_entry(|entry| entry.depth() == 0 || !is_hidden(entry.file_name()))
        .filter_map(Result::ok)
    {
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

    let mut result = ScanResult::default();
    for slot in slots.into_values() {
        match (slot.jpeg, slot.raw) {
            (Some(jpeg), raw) => result.photos.push(ScannedPhoto { jpeg, raw }),
            (None, Some(raw)) => result.raw_only.push(raw),
            (None, None) => {}
        }
    }
    result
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
}
