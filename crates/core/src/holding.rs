//! The holding folder: where rejected photos go instead of the Recycle Bin.
//!
//! A bin has a size, and a full bin makes room by deleting its oldest items
//! for good; a library of several hundred gigabytes does not fit. The holding
//! folder is an ordinary folder named `确定删除` at the root of the photos'
//! own volume. A file goes in by a rename on that volume, which copies
//! nothing and needs no free space, and it keeps its path below the root
//! (`G:\f1\3.13\A.JPG` becomes `G:\确定删除\f1\3.13\A.JPG`), so files of the
//! same name from different folders never meet.
//!
//! FrameScout only ever moves files into this folder and back out of it. It
//! never deletes a file in it: emptying it is for the person to do.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;

use crate::ingest::rename_new;
use crate::recycle::{
    plain_path, BinEntry, RecycleBin, RecycleOutcome, RestoreOutcome, SystemBin, Volume,
};

/// The folder's name at the root of a volume: "confirmed for deletion".
pub const HOLDING_DIR: &str = "确定删除";

/// How many numbered names are tried for a file whose name is taken.
const NAME_TRIES: u32 = 1000;

/// Where `original` goes in the holding folder of the volume at
/// `volume_root`. `None` when the file is not on that volume.
pub fn holding_path(volume_root: &Path, original: &Path) -> Option<PathBuf> {
    let root = plain_path(volume_root);
    let below = plain_path(original).strip_prefix(&root).ok()?.to_path_buf();
    if below.as_os_str().is_empty() {
        return None;
    }
    Some(root.join(HOLDING_DIR).join(below))
}

/// Whether `path` is the holding folder or lies inside one.
pub fn in_holding(path: &Path) -> bool {
    path.components()
        .any(|part| part.as_os_str() == HOLDING_DIR)
}

/// The holding folder as the place rejected files are moved to.
pub struct HoldingFolder {
    /// `Some`: every file is taken to be on this volume (tests, where a
    /// temporary folder stands in for a drive). `None`: ask `drives`.
    volume: Option<Volume>,
    /// Where volumes are looked up: Windows, or a stand-in in tests.
    drives: Box<dyn RecycleBin>,
    /// The volumes looked up so far, by root. A run asks about every file
    /// twice (where it will go, then the move), and a full lookup also
    /// reads the Recycle Bin's settings and contents: once per volume is enough.
    seen: Mutex<HashMap<PathBuf, Volume>>,
}

impl HoldingFolder {
    /// The holding folder of whichever volume a file is on.
    pub fn system() -> Self {
        Self::looking_up(Box::new(SystemBin))
    }

    /// The holding folder of whichever volume a file is on, as `drives`
    /// tells it ([`RecycleBin::volume`] and [`RecycleBin::volume_root`]).
    pub fn looking_up(drives: Box<dyn RecycleBin>) -> Self {
        Self {
            volume: None,
            drives,
            seen: Mutex::new(HashMap::new()),
        }
    }

    /// A holding folder at `volume.root`, whatever drive that is really on.
    pub fn on(volume: Volume) -> Self {
        Self {
            volume: Some(volume),
            ..Self::system()
        }
    }

    /// The volume `path` is on: asked once per volume root, or every time
    /// when the root cannot be told on its own (a drive that is not there).
    fn looked_up(&self, path: &Path) -> Volume {
        if let Some(volume) = &self.volume {
            return volume.clone();
        }
        let Some(root) = self.drives.volume_root(path) else {
            return self.drives.volume(path);
        };
        let key = PathBuf::from(name_key(&root));
        let mut seen = self.seen.lock().unwrap_or_else(|p| p.into_inner());
        seen.entry(key)
            .or_insert_with(|| self.drives.volume(path))
            .clone()
    }

    /// The holding folder of the volume `path` is on and what it holds now.
    /// `None` for a volume files are never moved on (a card, a network
    /// drive). Reads the folder; changes nothing.
    pub fn held(&self, path: &Path) -> Option<Held> {
        let volume = self.volume(path);
        if volume.refuses_recycle(path, 0).is_some() {
            return None;
        }
        let folder = plain_path(&volume.root).join(HOLDING_DIR);
        let (mut files, mut bytes) = (0, 0);
        for entry in walkdir::WalkDir::new(&folder).into_iter().flatten() {
            if entry.file_type().is_file() {
                files += 1;
                bytes += entry.metadata().map_or(0, |metadata| metadata.len());
            }
        }
        Some(Held {
            exists: folder.is_dir(),
            path: folder.to_string_lossy().into_owned(),
            files,
            bytes,
        })
    }
}

/// A volume's holding folder and what is in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Held {
    pub path: String,
    /// Whether the folder is there; it is made by the first move.
    pub exists: bool,
    pub files: u64,
    pub bytes: u64,
}

/// `A.JPG`, then `A (2).JPG`, `A (3).JPG` and so on.
fn numbered(path: &Path, number: u32) -> PathBuf {
    if number < 2 {
        return path.to_path_buf();
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let name = match path.extension() {
        Some(extension) => format!("{stem} ({number}).{}", extension.to_string_lossy()),
        None => format!("{stem} ({number})"),
    };
    path.with_file_name(name)
}

/// A path as compared for "the same name": plain and in lower case, since
/// Windows does not tell names apart by case.
fn name_key(path: &Path) -> String {
    plain_path(path).to_string_lossy().to_lowercase()
}

/// The first of `wanted`'s numbered names that is free on disk and not in
/// `taken` (the names given to the files before it in the same call).
fn free_name(wanted: &Path, taken: &HashSet<String>) -> Option<PathBuf> {
    (1..=NAME_TRIES)
        .map(|number| numbered(wanted, number))
        .find(|to| !taken.contains(&name_key(to)) && !to.exists())
}

/// Moves `file` to `wanted`, or to the first numbered name that is free and
/// not in `taken`. Returns where it went.
fn move_in(file: &Path, wanted: &Path, taken: &HashSet<String>) -> io::Result<PathBuf> {
    if let Some(folder) = wanted.parent() {
        fs::create_dir_all(folder)?;
    }
    for number in 1..=NAME_TRIES {
        let to = numbered(wanted, number);
        if taken.contains(&name_key(&to)) {
            continue;
        }
        match rename_new(file, &to) {
            Ok(()) => return Ok(to),
            // The name is taken: a file by another name stays untouched.
            Err(_) if to.exists() => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::other(
        "every name in the holding folder is taken",
    ))
}

/// Removes the folders above `file` that the move back has left empty, up to
/// and including the holding folder itself. A folder with anything in it is
/// left alone: `remove_dir` only removes an empty one.
fn clear_empty_folders(file: &Path) {
    let mut folder = file.parent();
    while let Some(current) = folder {
        // deletes-own: an empty folder inside the holding folder; `remove_dir` refuses one with anything in it.
        if !in_holding(current) || fs::remove_dir(current).is_err() {
            break;
        }
        folder = current.parent();
    }
}

impl HoldingFolder {
    /// Where `file` goes in the holding folder before any numbering, or the
    /// outcome that says why it does not go there.
    fn wanted(&self, file: &Path) -> Result<PathBuf, RecycleOutcome> {
        let volume = self.volume(file);
        if let Some(refusal) = volume.refuses_recycle(file, 0) {
            return Err(RecycleOutcome::Refused(refusal));
        }
        holding_path(&volume.root, file)
            .ok_or_else(|| RecycleOutcome::Failed("not on the holding folder's volume".into()))
    }
}

impl RecycleBin for HoldingFolder {
    /// The file's volume, with nothing about a bin: the holding folder has
    /// no size and cannot be switched off. Cards and network drives are
    /// refused as for the bin.
    fn volume(&self, path: &Path) -> Volume {
        Volume {
            bin_disabled: false,
            bin_capacity: None,
            bin_used: 0,
            ..self.looked_up(path)
        }
    }

    /// Each file goes where [`RecycleBin::places`] said it would: a name it
    /// told one file is not given to another, even when that file did not move.
    fn recycle(&self, files: &[PathBuf]) -> Vec<RecycleOutcome> {
        let mut taken = HashSet::new();
        files
            .iter()
            .map(|file| {
                let wanted = match self.wanted(file) {
                    Ok(wanted) => wanted,
                    Err(outcome) => return outcome,
                };
                let told = free_name(&wanted, &taken);
                let moved = move_in(file, &wanted, &taken);
                taken.extend(told.as_deref().map(name_key));
                match moved {
                    Ok(to) => {
                        taken.insert(name_key(&to));
                        RecycleOutcome::Recycled {
                            bin_path: to.to_string_lossy().into_owned(),
                        }
                    }
                    Err(error) => RecycleOutcome::Failed(error.to_string()),
                }
            })
            .collect()
    }

    /// The first free name in the holding folder for each file, as
    /// `recycle` will find it. Two files of one call can want one name (an
    /// `A (2).JPG` beside an `A.JPG` when the holding folder has an `A.JPG`
    /// already): the second is told the next one, as it will be moved there.
    fn places(&self, files: &[PathBuf]) -> Vec<Option<String>> {
        let mut taken = HashSet::new();
        files
            .iter()
            .map(|file| {
                let wanted = self.wanted(file).ok()?;
                let to = free_name(&wanted, &taken)?;
                taken.insert(name_key(&to));
                Some(to.to_string_lossy().into_owned())
            })
            .collect()
    }

    fn restore(&self, entries: &[BinEntry]) -> Vec<RestoreOutcome> {
        entries
            .iter()
            .map(|entry| {
                let held = Path::new(&entry.bin_path);
                // Only a clear "not there" counts as gone: a drive that
                // answers with an error may still hold the file, and the
                // entry must stay so that undo can try again.
                match held.try_exists() {
                    Ok(true) => {}
                    Ok(false) => {
                        return match entry.original.try_exists() {
                            Ok(true) => RestoreOutcome::AlreadyThere,
                            Ok(false) => RestoreOutcome::Gone,
                            Err(error) => RestoreOutcome::Failed(error.to_string()),
                        };
                    }
                    Err(error) => return RestoreOutcome::Failed(error.to_string()),
                }
                if entry.original.exists() {
                    return RestoreOutcome::Occupied;
                }
                let moved = entry
                    .original
                    .parent()
                    .map_or(Ok(()), fs::create_dir_all)
                    .and_then(|()| rename_new(held, &entry.original));
                match moved {
                    Ok(()) => {
                        clear_empty_folders(held);
                        RestoreOutcome::Restored
                    }
                    Err(_) if entry.original.exists() => RestoreOutcome::Occupied,
                    Err(error) => RestoreOutcome::Failed(error.to_string()),
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recycle::{DriveKind, Refusal};

    /// A temporary folder standing in for a drive.
    struct Drive {
        dir: tempfile::TempDir,
    }

    impl Drive {
        fn new() -> Self {
            Self {
                dir: tempfile::tempdir().unwrap(),
            }
        }

        fn root(&self) -> PathBuf {
            fs::canonicalize(self.dir.path()).unwrap()
        }

        fn holding(&self) -> HoldingFolder {
            HoldingFolder::on(Volume {
                root: self.root(),
                kind: DriveKind::Fixed,
                bin_disabled: true,
                bin_capacity: Some(1),
                bin_used: 1,
            })
        }

        fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
            let path = self.root().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, bytes).unwrap();
            path
        }
    }

    fn moved(outcome: &RecycleOutcome) -> PathBuf {
        match outcome {
            RecycleOutcome::Recycled { bin_path } => PathBuf::from(bin_path),
            other => panic!("not moved: {other:?}"),
        }
    }

    #[test]
    fn holding_path_keeps_the_path_under_the_volume_root() {
        assert_eq!(
            holding_path(Path::new(r"G:\"), Path::new(r"G:\f1\3.13\100EOSR5\A.JPG")),
            Some(PathBuf::from(r"G:\确定删除\f1\3.13\100EOSR5\A.JPG"))
        );
        // A path as the file system resolves it, and a file on another drive.
        #[cfg(windows)]
        assert_eq!(
            holding_path(Path::new(r"G:\"), Path::new(r"\\?\G:\f1\A.JPG")),
            Some(PathBuf::from(r"G:\确定删除\f1\A.JPG"))
        );
        assert_eq!(
            holding_path(Path::new(r"G:\"), Path::new(r"D:\f1\A.JPG")),
            None
        );
    }

    #[test]
    fn a_file_moves_in_and_comes_back_with_its_bytes() {
        let drive = Drive::new();
        let holding = drive.holding();
        let file = drive.write("f1/3.13/A.JPG", b"jpeg bytes");

        let outcomes = holding.recycle(std::slice::from_ref(&file));
        let held = moved(&outcomes[0]);

        assert_eq!(
            plain_path(&held),
            plain_path(&drive.root().join(HOLDING_DIR).join("f1/3.13/A.JPG"))
        );
        assert!(!file.exists());
        assert_eq!(fs::read(&held).unwrap(), b"jpeg bytes");

        let back = holding.restore(&[BinEntry {
            original: file.clone(),
            bin_path: held.to_string_lossy().into_owned(),
        }]);

        assert_eq!(back, vec![RestoreOutcome::Restored]);
        assert_eq!(fs::read(&file).unwrap(), b"jpeg bytes");
        // The folders made for it are gone again; nothing else was touched.
        assert!(!drive.root().join(HOLDING_DIR).exists());
    }

    #[test]
    fn an_occupied_place_in_the_holding_folder_is_not_replaced() {
        let drive = Drive::new();
        let holding = drive.holding();
        let earlier = drive.write("确定删除/f1/A.JPG", b"an earlier reject");
        let file = drive.write("f1/A.JPG", b"this reject");

        let outcomes = holding.recycle(std::slice::from_ref(&file));
        let held = moved(&outcomes[0]);

        assert_eq!(held.file_name().unwrap(), "A (2).JPG");
        assert_eq!(fs::read(&earlier).unwrap(), b"an earlier reject");
        assert_eq!(fs::read(&held).unwrap(), b"this reject");

        let back = holding.restore(&[BinEntry {
            original: file.clone(),
            bin_path: held.to_string_lossy().into_owned(),
        }]);
        assert_eq!(back, vec![RestoreOutcome::Restored]);
        assert_eq!(fs::read(&file).unwrap(), b"this reject");
        // The earlier file keeps its folder.
        assert_eq!(fs::read(&earlier).unwrap(), b"an earlier reject");
    }

    #[test]
    fn the_place_told_beforehand_is_where_the_file_goes() {
        let drive = Drive::new();
        let bin = drive.holding();
        drive.write("确定删除/shoot/A.JPG", b"earlier");
        let file = drive.write("shoot/A.JPG", b"later");

        let told = bin.places(std::slice::from_ref(&file));
        let outcome = bin.recycle(std::slice::from_ref(&file));

        assert_eq!(
            outcome,
            [RecycleOutcome::Recycled {
                bin_path: told[0].clone().unwrap()
            }]
        );
    }

    #[test]
    fn two_files_of_one_call_are_never_told_the_same_place() {
        let drive = Drive::new();
        let bin = drive.holding();
        drive.write("确定删除/shoot/A.JPG", b"an earlier reject");
        // `A.JPG` is told `A (2).JPG`, which is also the name `A (2).JPG` wants.
        let files = [
            drive.write("shoot/A.JPG", b"first"),
            drive.write("shoot/A (2).JPG", b"second"),
            drive.write("shoot/B.JPG", b"third"),
        ];

        let told: Vec<String> = bin.places(&files).into_iter().flatten().collect();

        let names: Vec<String> = told
            .iter()
            .map(|place| {
                Path::new(place)
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(names, ["A (2).JPG", "A (2) (2).JPG", "B.JPG"]);
        // And each goes where it was told, with its own bytes.
        let outcomes = bin.recycle(&files);
        let went: Vec<String> = outcomes
            .iter()
            .map(|outcome| moved(outcome).to_string_lossy().into_owned())
            .collect();
        assert_eq!(went, told);
        assert_eq!(fs::read(&told[0]).unwrap(), b"first");
        assert_eq!(fs::read(&told[1]).unwrap(), b"second");
    }

    #[test]
    fn a_place_told_to_a_file_that_did_not_move_is_not_given_to_the_next() {
        let drive = Drive::new();
        let bin = drive.holding();
        drive.write("确定删除/shoot/A.JPG", b"an earlier reject");
        let first = drive.write("shoot/A.JPG", b"first");
        let second = drive.write("shoot/A (2).JPG", b"second");
        let files = [first.clone(), second];
        let told = bin.places(&files);
        // The first file is gone before the move (another program took it).
        fs::remove_file(&first).unwrap();

        let outcomes = bin.recycle(&files);

        assert!(
            matches!(outcomes[0], RecycleOutcome::Failed(_)),
            "{outcomes:?}"
        );
        assert_eq!(
            moved(&outcomes[1]).to_string_lossy(),
            told[1].clone().unwrap()
        );
    }

    /// A stand-in for Windows that counts how often a volume is looked up.
    struct CountingDrives {
        root: PathBuf,
        lookups: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }

    impl RecycleBin for CountingDrives {
        fn volume(&self, _path: &Path) -> Volume {
            self.lookups
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Volume {
                root: self.root.clone(),
                kind: DriveKind::Fixed,
                bin_disabled: false,
                bin_capacity: None,
                bin_used: 0,
            }
        }

        fn volume_root(&self, _path: &Path) -> Option<PathBuf> {
            Some(self.root.clone())
        }

        fn recycle(&self, _files: &[PathBuf]) -> Vec<RecycleOutcome> {
            unreachable!("the holding folder moves files itself")
        }

        fn restore(&self, _entries: &[BinEntry]) -> Vec<RestoreOutcome> {
            unreachable!("the holding folder moves files itself")
        }
    }

    #[test]
    fn a_volume_is_looked_up_once_however_many_files_are_on_it() {
        let drive = Drive::new();
        let lookups = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let holding = HoldingFolder::looking_up(Box::new(CountingDrives {
            root: drive.root(),
            lookups: lookups.clone(),
        }));
        let files: Vec<PathBuf> = (0..12)
            .map(|index| drive.write(&format!("f1/{}/{index}.JPG", index % 3), b"x"))
            .collect();

        let told = holding.places(&files);
        let outcomes = holding.recycle(&files);
        holding.held(&files[0]).unwrap();

        assert!(told.iter().all(Option::is_some));
        assert!(outcomes
            .iter()
            .all(|outcome| matches!(outcome, RecycleOutcome::Recycled { .. })));
        // One volume, three folders, twelve files, each asked about three times.
        assert_eq!(lookups.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[test]
    fn a_taken_place_is_not_overwritten_on_the_way_back() {
        let drive = Drive::new();
        let holding = drive.holding();
        let file = drive.write("f1/A.JPG", b"the reject");
        let held = moved(&holding.recycle(std::slice::from_ref(&file))[0]);
        drive.write("f1/A.JPG", b"a newer file of that name");

        let back = holding.restore(&[BinEntry {
            original: file.clone(),
            bin_path: held.to_string_lossy().into_owned(),
        }]);

        assert_eq!(back, vec![RestoreOutcome::Occupied]);
        assert_eq!(fs::read(&file).unwrap(), b"a newer file of that name");
        assert_eq!(fs::read(&held).unwrap(), b"the reject");
    }

    #[test]
    fn a_file_no_longer_held_is_reported_gone_or_already_back() {
        let drive = Drive::new();
        let holding = drive.holding();
        let file = drive.write("f1/A.JPG", b"x");
        let entry = |original: &Path| BinEntry {
            original: original.to_path_buf(),
            bin_path: drive
                .root()
                .join(HOLDING_DIR)
                .join("f1/A.JPG")
                .to_string_lossy()
                .into_owned(),
        };

        assert_eq!(
            holding.restore(&[entry(&file), entry(&drive.root().join("f1/B.JPG"))]),
            vec![RestoreOutcome::AlreadyThere, RestoreOutcome::Gone]
        );
    }

    #[test]
    fn a_held_file_that_cannot_be_looked_at_is_a_failure_not_gone() {
        let drive = Drive::new();
        let holding = drive.holding();
        // A path the system refuses to look up stands in for a drive that
        // answers with an error: the file may well still be there.
        let entry = BinEntry {
            original: drive.root().join("f1/A.JPG"),
            bin_path: format!("{}\\bad\0name.JPG", drive.root().display()),
        };

        let back = holding.restore(&[entry]);

        assert!(matches!(back[..], [RestoreOutcome::Failed(_)]), "{back:?}");
    }

    #[test]
    fn a_card_is_refused() {
        let drive = Drive::new();
        let holding = drive.holding();
        let file = drive.write("DCIM/100EOSR5/A.JPG", b"on a card");

        let outcomes = holding.recycle(std::slice::from_ref(&file));

        assert_eq!(
            outcomes,
            vec![RecycleOutcome::Refused(Refusal::RemovableMedia)]
        );
        assert_eq!(fs::read(&file).unwrap(), b"on a card");
        assert!(!drive.root().join(HOLDING_DIR).exists());
    }

    #[test]
    fn the_size_of_a_recycle_bin_does_not_stop_a_run() {
        let drive = Drive::new();
        let holding = drive.holding();
        let file = drive.root().join("f1/A.CR3");
        let volume = holding.volume(&file);

        // The drive's bin is switched off and holds one byte: no matter.
        assert_eq!(volume.refuses_recycle(&file, 200 << 30), None);
        assert_eq!(volume.refuses_recycle_total(200 << 30), None);
    }

    #[test]
    fn folders_inside_a_holding_folder_are_recognised() {
        assert!(in_holding(Path::new(r"G:\确定删除\f1\A.JPG")));
        assert!(in_holding(Path::new(r"G:\确定删除")));
        assert!(!in_holding(Path::new(r"G:\f1\确定删除.JPG")));
        assert!(!in_holding(Path::new(r"G:\f1\A.JPG")));
    }

    #[test]
    fn held_counts_what_is_in_the_holding_folder_of_the_volume() {
        let drive = Drive::new();
        let holding = drive.holding();
        let photo = drive.write("f1/3.13/A.JPG", b"12345");
        drive.write("f1/3.13/B.JPG", b"stays");

        // Nothing moved yet: the folder is named, and holds nothing.
        let empty = holding.held(&photo).unwrap();
        assert_eq!((empty.files, empty.bytes, empty.exists), (0, 0, false));
        assert_eq!(
            plain_path(Path::new(&empty.path)),
            plain_path(&drive.root().join(HOLDING_DIR))
        );

        holding.recycle(&[photo.clone(), drive.write("f1/3.14/C.CR3", b"1234567")]);

        let held = holding.held(&photo).unwrap();
        assert_eq!((held.files, held.bytes, held.exists), (2, 12, true));
    }

    #[test]
    fn a_card_has_no_holding_folder() {
        let drive = Drive::new();
        let card = HoldingFolder::on(Volume {
            kind: DriveKind::Removable,
            ..drive.holding().volume(&drive.root())
        });

        assert_eq!(card.held(&drive.root().join("DCIM/A.JPG")), None);
    }

    /// The real thing on a real drive: Windows names the volume, the file
    /// goes to `<drive>\确定删除\...` and comes back, and the folders made on
    /// the way are gone again. Run by hand with a scratch folder on a fixed
    /// drive: `FRAMESCOUT_HOLDING_TEST_DIR=D:\scratch cargo test -p
    /// framescout-core -- --ignored on_a_real_drive`.
    #[cfg(windows)]
    #[test]
    #[ignore = "moves a file at the root of a real drive; needs FRAMESCOUT_HOLDING_TEST_DIR"]
    fn a_file_goes_to_the_holding_folder_on_a_real_drive_and_back() {
        let scratch = PathBuf::from(
            std::env::var("FRAMESCOUT_HOLDING_TEST_DIR").expect("FRAMESCOUT_HOLDING_TEST_DIR"),
        );
        fs::create_dir_all(&scratch).unwrap();
        let file = scratch.join("framescout-holding-test.JPG");
        fs::write(&file, b"jpeg bytes").unwrap();
        let holding = HoldingFolder::system();
        let root = holding.volume(&file).root;
        let before = holding.held(&file).unwrap();

        let outcomes = holding.recycle(std::slice::from_ref(&file));
        let held = moved(&outcomes[0]);

        assert_eq!(
            plain_path(&held),
            holding_path(&root, &file).unwrap(),
            "volume root {root:?}"
        );
        assert_eq!(
            held.parent().unwrap().parent(),
            holding_path(&root, &scratch).unwrap().parent()
        );
        assert!(!file.exists());
        let now = holding.held(&file).unwrap();
        assert_eq!(
            (now.files, now.bytes),
            (before.files + 1, before.bytes + 10)
        );

        let back = holding.restore(&[BinEntry {
            original: file.clone(),
            bin_path: held.to_string_lossy().into_owned(),
        }]);

        assert_eq!(back, vec![RestoreOutcome::Restored]);
        assert_eq!(fs::read(&file).unwrap(), b"jpeg bytes");
        assert_eq!(holding.held(&file).unwrap(), before);
        fs::remove_file(&file).unwrap();
    }
}
