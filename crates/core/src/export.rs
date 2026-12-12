//! Exporting: copies of chosen photos in a folder the person names, to send
//! on or to keep apart. Each copy is written under a temporary name, read
//! back and hashed, like a card copy (`ingest::copy_verified`).
//!
//! The photos are only ever opened for reading, and nothing in the folder
//! is overwritten: a file there with the same name and the same bytes is
//! left as it is; one with other bytes stays too, and the copy gets a
//! numbered name (the two card folders of one shoot can both hold a
//! `1A0A0738.JPG`).

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::Serialize;

use crate::ingest::{copy_verified, hash_file};
use crate::library::free_space;

/// A photo's files, as the library has them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub jpeg: PathBuf,
    pub raw: Option<PathBuf>,
}

/// What an export would copy. Nothing has been written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportPlan {
    /// Photos whose JPEG is where the library has it.
    pub photos: u32,
    /// Of those, the ones with a RAW beside it.
    pub raws: u32,
    pub jpeg_bytes: u64,
    pub raw_bytes: u64,
    /// Photos whose JPEG is no longer there.
    pub missing: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportProgress {
    pub photos_done: u32,
    pub photos: u32,
}

/// A file that was not copied, and why: `missing`, `verify-failed` (the
/// copy read back differently), `no-free-name`, or the system's message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportFailure {
    pub file: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportReport {
    pub dest: String,
    /// Photos whose every wanted file is in the folder now.
    pub photos: u32,
    pub copied_files: u32,
    /// Files that were in the folder already, with the same bytes.
    pub already_there: u32,
    /// Photos copied under a numbered name, beside another file of theirs.
    pub renamed: u32,
    /// Bytes written.
    pub bytes: u64,
    pub failed: Vec<ExportFailure>,
    /// The person stopped the export before the last photo.
    pub stopped: bool,
}

fn size(path: &Path) -> Option<u64> {
    fs::metadata(path)
        .ok()
        .filter(|metadata| metadata.is_file())
        .map(|metadata| metadata.len())
}

pub fn plan(sources: &[Source]) -> ExportPlan {
    let mut plan = ExportPlan {
        photos: 0,
        raws: 0,
        jpeg_bytes: 0,
        raw_bytes: 0,
        missing: 0,
    };
    for source in sources {
        let Some(jpeg) = size(&source.jpeg) else {
            plan.missing += 1;
            continue;
        };
        plan.photos += 1;
        plan.jpeg_bytes += jpeg;
        if let Some(raw) = source.raw.as_deref().and_then(size) {
            plan.raws += 1;
            plan.raw_bytes += raw;
        }
    }
    plan
}

/// How many numbered names are tried before giving up on a photo.
const NAMES: u32 = 1000;

enum Step {
    Copy(PathBuf, PathBuf),
    There,
}

/// Whether two files hold the same bytes.
fn same(left: &Path, right: &Path) -> bool {
    size(left).is_some()
        && size(left) == size(right)
        && matches!((hash_file(left), hash_file(right)), (Ok(a), Ok(b)) if a == b)
}

/// Where a photo's files go in `dest`: under their own name, or, when a
/// file of that name with other bytes is there, under the first numbered
/// name free for all of them, so a JPEG and its RAW keep one name. The
/// second value says the name is a numbered one.
fn place(files: &[&Path], dest: &Path) -> Option<(Vec<Step>, bool)> {
    let stem = files.first()?.file_stem()?.to_string_lossy().into_owned();
    'names: for number in 1..=NAMES {
        let name = if number == 1 {
            stem.clone()
        } else {
            format!("{stem} ({number})")
        };
        let mut steps = Vec::with_capacity(files.len());
        for file in files {
            let mut to = dest.join(&name).into_os_string();
            if let Some(extension) = file.extension() {
                to.push(".");
                to.push(extension);
            }
            let to = PathBuf::from(to);
            if !to.exists() {
                steps.push(Step::Copy(file.to_path_buf(), to));
            } else if same(file, &to) {
                steps.push(Step::There);
            } else {
                continue 'names;
            }
        }
        return Some((steps, number > 1));
    }
    None
}

/// Copies the photos into `dest` (made when missing), with their RAWs when
/// `with_raw`. `on_progress` is called after each photo; returning `false`
/// stops the export there. Refused before anything is written when the
/// drive has no room for all of it (`no-space`).
pub fn run(
    sources: &[Source],
    dest: &Path,
    with_raw: bool,
    on_progress: &mut dyn FnMut(&ExportProgress) -> bool,
) -> Result<ExportReport> {
    fs::create_dir_all(dest).with_context(|| format!("create {}", dest.display()))?;
    let wanted = plan(sources);
    let bytes = wanted.jpeg_bytes + if with_raw { wanted.raw_bytes } else { 0 };
    if free_space(dest).is_some_and(|free| free < bytes) {
        bail!("no-space");
    }
    let mut report = ExportReport {
        dest: dest.to_string_lossy().into_owned(),
        photos: 0,
        copied_files: 0,
        already_there: 0,
        renamed: 0,
        bytes: 0,
        failed: Vec::new(),
        stopped: false,
    };
    let mut progress = ExportProgress {
        photos_done: 0,
        photos: sources.len() as u32,
    };
    for source in sources {
        let fail = |report: &mut ExportReport, file: &Path, reason: &str| {
            report.failed.push(ExportFailure {
                file: file.to_string_lossy().into_owned(),
                reason: reason.to_string(),
            });
        };
        if size(&source.jpeg).is_none() {
            fail(&mut report, &source.jpeg, "missing");
        } else {
            let mut files = vec![source.jpeg.as_path()];
            if let Some(raw) = source
                .raw
                .as_deref()
                .filter(|raw| with_raw && size(raw).is_some())
            {
                files.push(raw);
            }
            match place(&files, dest) {
                None => fail(&mut report, &source.jpeg, "no-free-name"),
                Some((steps, numbered)) => {
                    let mut whole = true;
                    let mut copied = false;
                    for step in steps {
                        match step {
                            Step::There => report.already_there += 1,
                            Step::Copy(from, to) => match copy_verified(&from, &to) {
                                Ok(_) => {
                                    report.copied_files += 1;
                                    report.bytes += size(&to).unwrap_or(0);
                                    copied = true;
                                }
                                Err(reason) => {
                                    whole = false;
                                    fail(&mut report, &from, &reason);
                                }
                            },
                        }
                    }
                    if whole {
                        report.photos += 1;
                    }
                    if numbered && copied {
                        report.renamed += 1;
                    }
                }
            }
        }
        progress.photos_done += 1;
        if !on_progress(&progress) && progress.photos_done < progress.photos {
            report.stopped = true;
            break;
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn photo(folder: &Path, name: &str, bytes: &[u8], raw: bool) -> Source {
        fs::create_dir_all(folder).unwrap();
        let jpeg = folder.join(format!("{name}.JPG"));
        fs::write(&jpeg, bytes).unwrap();
        let raw = raw.then(|| {
            let path = folder.join(format!("{name}.CR3"));
            fs::write(&path, [bytes, b"raw"].concat()).unwrap();
            path
        });
        Source { jpeg, raw }
    }

    fn export(sources: &[Source], dest: &Path, with_raw: bool) -> ExportReport {
        run(sources, dest, with_raw, &mut |_| true).unwrap()
    }

    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn copies_each_photo_and_leaves_the_originals_alone() {
        let temp = tempfile::tempdir().unwrap();
        let shoot = temp.path().join("shoot");
        let sources = [
            photo(&shoot, "A1", b"one", true),
            photo(&shoot, "A2", b"two", false),
        ];
        assert_eq!(
            plan(&sources),
            ExportPlan {
                photos: 2,
                raws: 1,
                jpeg_bytes: 6,
                raw_bytes: 6,
                missing: 0
            }
        );
        let dest = temp.path().join("out").join("picked");
        let report = export(&sources, &dest, true);
        assert_eq!(
            (report.photos, report.copied_files, report.already_there),
            (2, 3, 0)
        );
        assert_eq!(report.bytes, 12);
        assert!(report.failed.is_empty() && !report.stopped);
        assert_eq!(names(&dest), ["A1.CR3", "A1.JPG", "A2.JPG"]);
        assert_eq!(fs::read(dest.join("A1.CR3")).unwrap(), b"oneraw");
        assert_eq!(names(&shoot), ["A1.CR3", "A1.JPG", "A2.JPG"]);
        assert_eq!(fs::read(shoot.join("A1.JPG")).unwrap(), b"one");
    }

    #[test]
    fn leaves_the_raws_out_unless_asked() {
        let temp = tempfile::tempdir().unwrap();
        let sources = [photo(&temp.path().join("shoot"), "A1", b"one", true)];
        let dest = temp.path().join("out");
        let report = export(&sources, &dest, false);
        assert_eq!((report.photos, report.copied_files), (1, 1));
        assert_eq!(names(&dest), ["A1.JPG"]);
    }

    #[test]
    fn a_second_export_finds_the_copies_there_and_writes_nothing() {
        let temp = tempfile::tempdir().unwrap();
        let sources = [photo(&temp.path().join("shoot"), "A1", b"one", true)];
        let dest = temp.path().join("out");
        export(&sources, &dest, true);
        let again = export(&sources, &dest, true);
        assert_eq!(
            (
                again.photos,
                again.copied_files,
                again.already_there,
                again.bytes
            ),
            (1, 0, 2, 0)
        );
        assert_eq!(names(&dest), ["A1.CR3", "A1.JPG"]);
        // Exporting into the photos' own folder copies nothing onto itself.
        let home = export(&sources, &temp.path().join("shoot"), true);
        assert_eq!((home.copied_files, home.already_there), (0, 2));
    }

    #[test]
    fn another_file_of_the_same_name_stays_and_the_copy_gets_a_number() {
        let temp = tempfile::tempdir().unwrap();
        // Two card folders of one shoot, each with its own A1.
        let first = photo(&temp.path().join("100EOSR5"), "A1", b"first", true);
        let second = photo(&temp.path().join("101EOSR5"), "A1", b"second", true);
        let dest = temp.path().join("out");
        let report = export(&[first, second], &dest, true);
        assert_eq!(
            (report.photos, report.copied_files, report.renamed),
            (2, 4, 1)
        );
        assert_eq!(
            names(&dest),
            ["A1 (2).CR3", "A1 (2).JPG", "A1.CR3", "A1.JPG"]
        );
        assert_eq!(fs::read(dest.join("A1.JPG")).unwrap(), b"first");
        assert_eq!(fs::read(dest.join("A1 (2).JPG")).unwrap(), b"second");
        assert_eq!(fs::read(dest.join("A1 (2).CR3")).unwrap(), b"secondraw");
        // A JPEG whose name is free keeps its RAW's name: only the RAW's name is taken here.
        let third = photo(&temp.path().join("102EOSR5"), "B1", b"third", true);
        fs::write(dest.join("B1.CR3"), b"someone else's").unwrap();
        let report = export(&[third], &dest, true);
        assert_eq!(report.renamed, 1);
        assert_eq!(fs::read(dest.join("B1.CR3")).unwrap(), b"someone else's");
        assert!(dest.join("B1 (2).JPG").exists() && dest.join("B1 (2).CR3").exists());
        assert!(!dest.join("B1.JPG").exists());
    }

    #[test]
    fn a_photo_that_is_gone_is_reported_and_the_rest_are_copied() {
        let temp = tempfile::tempdir().unwrap();
        let shoot = temp.path().join("shoot");
        let gone = Source {
            jpeg: shoot.join("gone.JPG"),
            raw: None,
        };
        let sources = [gone, photo(&shoot, "A1", b"one", false)];
        assert_eq!(plan(&sources).missing, 1);
        let dest = temp.path().join("out");
        let report = export(&sources, &dest, true);
        assert_eq!((report.photos, report.copied_files), (1, 1));
        assert_eq!(report.failed.len(), 1);
        assert_eq!(report.failed[0].reason, "missing");
        assert_eq!(names(&dest), ["A1.JPG"]);
    }

    #[test]
    fn stopping_keeps_what_was_copied_and_copies_no_more() {
        let temp = tempfile::tempdir().unwrap();
        let shoot = temp.path().join("shoot");
        let sources = [
            photo(&shoot, "A1", b"one", false),
            photo(&shoot, "A2", b"two", false),
            photo(&shoot, "A3", b"three", false),
        ];
        let dest = temp.path().join("out");
        let mut seen = Vec::new();
        let report = run(&sources, &dest, false, &mut |progress| {
            seen.push((progress.photos_done, progress.photos));
            false
        })
        .unwrap();
        assert!(report.stopped);
        assert_eq!(report.photos, 1);
        assert_eq!(seen, [(1, 3)]);
        assert_eq!(names(&dest), ["A1.JPG"]);
    }
}
