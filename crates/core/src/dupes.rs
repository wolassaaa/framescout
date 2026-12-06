//! Which files of one folder are also in another, byte for byte. Both
//! folders are only read. This answers one question before a person removes
//! a folder by hand: is everything in it somewhere else too (a card that was
//! not cleared and was copied twice)?

use std::collections::HashMap;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

use walkdir::WalkDir;

/// The files of folder `a` against folder `b`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct FolderMatch {
    /// A file of `a` and a file of `b` with the same bytes.
    pub in_both: Vec<(PathBuf, PathBuf)>,
    /// Files of `a` whose bytes are nowhere in `b`.
    pub only_in_a: Vec<PathBuf>,
    /// Files of `a` that have a file at the same place in `b` (the same path
    /// below the folder) with other bytes, and no file in `b` with theirs.
    pub differs: Vec<PathBuf>,
}

impl FolderMatch {
    /// Every file of `a` is in `b` byte for byte.
    pub fn a_is_inside_b(&self) -> bool {
        self.only_in_a.is_empty() && self.differs.is_empty()
    }
}

/// Every file under `root` with its size, in path order.
fn files(root: &Path) -> io::Result<Vec<(PathBuf, u64)>> {
    let mut found = Vec::new();
    for entry in WalkDir::new(root).follow_links(false) {
        // A folder that cannot be read must stop the comparison: its files
        // would otherwise look as if they were not there.
        let entry = entry.map_err(io::Error::other)?;
        if entry.file_type().is_file() {
            let size = entry.metadata().map_err(io::Error::other)?.len();
            found.push((entry.into_path(), size));
        }
    }
    found.sort();
    Ok(found)
}

fn hash(path: &Path) -> io::Result<blake3::Hash> {
    let mut hasher = blake3::Hasher::new();
    hasher.update_reader(File::open(path)?)?;
    Ok(hasher.finalize())
}

/// Compares the files of `a` with those of `b`: by size first, and where the
/// sizes agree by BLAKE3 hash, so only files that could match are read.
/// `progress` is told the bytes of `a` dealt with so far and the total.
///
/// A file or folder that cannot be read is an error, never a missing file.
pub fn match_folders(
    a: &Path,
    b: &Path,
    progress: &mut dyn FnMut(u64, u64),
) -> io::Result<FolderMatch> {
    let (whole_a, whole_b) = (a.canonicalize()?, b.canonicalize()?);
    if whole_a.starts_with(&whole_b) || whole_b.starts_with(&whole_a) {
        // Every file would be found "in both": the answer would say a copy
        // can go when there is only one.
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the two folders are the same, or one is inside the other",
        ));
    }
    let in_a = files(a)?;
    let in_b = files(b)?;
    let mut by_size: HashMap<u64, Vec<usize>> = HashMap::new();
    for (index, (_, size)) in in_b.iter().enumerate() {
        by_size.entry(*size).or_default().push(index);
    }
    let place_in_b: HashMap<&Path, usize> = in_b
        .iter()
        .enumerate()
        .filter_map(|(index, (path, _))| Some((path.strip_prefix(b).ok()?, index)))
        .collect();
    let mut hashes_b: HashMap<usize, blake3::Hash> = HashMap::new();
    let total: u64 = in_a.iter().map(|(_, size)| size).sum();
    let mut done = 0;
    let mut result = FolderMatch::default();
    for (path, size) in &in_a {
        let same_place = path
            .strip_prefix(a)
            .ok()
            .and_then(|place| place_in_b.get(place))
            .copied();
        let mut candidates = by_size.get(size).cloned().unwrap_or_default();
        // The file at the same place is the likely twin: try it first.
        candidates.sort_by_key(|index| Some(*index) != same_place);
        let mut twin = None;
        if !candidates.is_empty() {
            let own = hash(path)?;
            for index in candidates {
                let other = match hashes_b.get(&index) {
                    Some(known) => *known,
                    None => {
                        let fresh = hash(&in_b[index].0)?;
                        hashes_b.insert(index, fresh);
                        fresh
                    }
                };
                if other == own {
                    twin = Some(index);
                    break;
                }
            }
        }
        match (twin, same_place) {
            (Some(index), _) => result.in_both.push((path.clone(), in_b[index].0.clone())),
            (None, Some(_)) => result.differs.push(path.clone()),
            (None, None) => result.only_in_a.push(path.clone()),
        }
        done += size;
        progress(done, total);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::SystemTime;

    fn write(root: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        path
    }

    fn listing(root: &Path) -> Vec<(PathBuf, u64, SystemTime)> {
        files(root)
            .unwrap()
            .into_iter()
            .map(|(path, size)| {
                let modified = fs::metadata(&path).unwrap().modified().unwrap();
                (path, size, modified)
            })
            .collect()
    }

    #[test]
    fn identical_files_match_by_content_not_by_name() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        let renamed = write(&a, "one.jpg", b"same bytes");
        let renamed_twin = write(&b, "sub/other.jpg", b"same bytes");
        let changed = write(&a, "two.jpg", b"0123456789");
        write(&b, "two.jpg", b"9876543210");
        let alone = write(&a, "three.cr3", b"only here, and longer");
        write(&b, "four.jpg", b"only in b");

        let found = match_folders(&a, &b, &mut |_, _| {}).unwrap();

        assert_eq!(found.in_both, vec![(renamed, renamed_twin)]);
        assert_eq!(found.differs, vec![changed]);
        assert_eq!(found.only_in_a, vec![alone]);
        assert!(!found.a_is_inside_b());
    }

    #[test]
    fn a_folder_copied_twice_is_wholly_inside_the_other() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        for name in ["1.jpg", "1.cr3", "2.jpg"] {
            write(&a, name, name.as_bytes());
            write(&b, name, name.as_bytes());
        }
        write(&b, "3.jpg", b"shot after the first copy");
        let mut last = (0, 0);

        let found = match_folders(&a, &b, &mut |done, total| last = (done, total)).unwrap();

        assert_eq!(found.in_both.len(), 3);
        assert!(found.a_is_inside_b());
        assert_eq!(last, (15, 15));
    }

    #[test]
    fn both_folders_are_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        write(&a, "one.jpg", b"same bytes");
        write(&b, "one.jpg", b"same bytes");
        write(&a, "two.jpg", b"different!");
        write(&b, "two.jpg", b"not the same");
        let before = (listing(&a), listing(&b));

        match_folders(&a, &b, &mut |_, _| {}).unwrap();

        assert_eq!(before, (listing(&a), listing(&b)));
    }

    #[test]
    fn a_missing_folder_is_an_error_not_an_empty_folder() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a");
        write(&a, "one.jpg", b"bytes");

        assert!(match_folders(&a, &dir.path().join("absent"), &mut |_, _| {}).is_err());
    }

    #[test]
    fn the_same_folder_twice_or_one_inside_the_other_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a");
        write(&a, "one.jpg", b"bytes");
        write(&a, "inner/two.jpg", b"more bytes");
        let none = &mut |_, _| {};

        for (first, second) in [
            (a.clone(), a.clone()),
            (a.clone(), a.join(".")),
            (a.join("inner"), a.clone()),
            (a.clone(), a.join("inner")),
        ] {
            let refused = match_folders(&first, &second, none).unwrap_err();
            assert_eq!(
                refused.kind(),
                io::ErrorKind::InvalidInput,
                "{first:?} {second:?}"
            );
        }
    }
}
