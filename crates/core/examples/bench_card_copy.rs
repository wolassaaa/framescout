//! Card import check against real files:
//! `cargo run --release -p framescout-core --example bench_card_copy -- <card root> <destination> [photos]`
//!
//! `<card root>` is a folder holding `DCIM` (a card, or a folder whose `DCIM`
//! is a junction to a camera folder's parent). Copies the first `photos`
//! photos (default 100) into `<destination>`, then checks what the import
//! promises: the card's files are unchanged (size, time and hash), and every
//! copy has the hash the manifest records for its card file.

use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime};

use framescout_core::ingest::{card_at, plan_copy, run_copy};
use framescout_core::Library;

fn hash(path: &Path) -> anyhow::Result<String> {
    let mut hasher = blake3::Hasher::new();
    hasher.update_reader(std::fs::File::open(path)?)?;
    Ok(hasher.finalize().to_hex().to_string())
}

/// Every file under the card's DCIM with its size and time.
fn listing(card: &Path) -> Vec<(PathBuf, u64, Option<SystemTime>)> {
    let mut files: Vec<_> = walkdir::WalkDir::new(card.join("DCIM"))
        .follow_root_links(true)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_file())
        .filter_map(|entry| {
            let metadata = entry.metadata().ok()?;
            Some((entry.into_path(), metadata.len(), metadata.modified().ok()))
        })
        .collect();
    files.sort();
    files
}

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let card = PathBuf::from(
        args.next()
            .expect("usage: bench_card_copy <card> <dest> [photos]"),
    );
    let dest = PathBuf::from(args.next().expect("destination"));
    let photos: usize = args
        .next()
        .map_or(100, |value| value.parse().expect("photo count"));
    let data = tempfile::tempdir()?;
    let library = Library::open(data.path())?;

    let started = Instant::now();
    let described = card_at(&card, "bench").expect("no DCIM folder");
    println!(
        "card: {} photos, {} RAW-only, {} files, {:.1} GB, {} other files, read in {:.2?}",
        described.photos,
        described.raw_only,
        described.files,
        described.bytes as f64 / 1e9,
        described.other_files,
        started.elapsed()
    );

    let plan = plan_copy(&card, &dest)?.first(photos);
    println!(
        "plan: {} photos, {} files, {:.2} GB, {} already there, {} conflicts -> {}",
        plan.photos,
        plan.files,
        plan.bytes as f64 / 1e9,
        plan.already_there,
        plan.conflicts.len(),
        plan.dest
    );

    let before = listing(&card);
    let mut first_landed = None;
    let mut added = 0;
    let started = Instant::now();
    let report = run_copy(&plan, data.path(), |_, photo| {
        if let Some(photo) = photo {
            if first_landed.is_none() {
                first_landed = Some(started.elapsed());
            }
            library.add_photos(&dest, vec![photo]).expect("add photo");
            added += 1;
        }
        true
    })?;
    let elapsed = started.elapsed();
    println!(
        "copy: {} photos, {} copied, {} already there, {:.2} GB in {:.1?} ({:.0} MB/s, read, write and read back); first photo shown after {:.2?}",
        report.photos,
        report.copied_files,
        report.already_there,
        report.bytes as f64 / 1e9,
        elapsed,
        report.bytes as f64 / 1e6 / elapsed.as_secs_f64(),
        first_landed.unwrap_or_default()
    );
    println!(
        "failed: {:?}; stopped: {:?}; added to the library while copying: {added}",
        report.failed, report.stopped
    );

    // Every copy and its card file against the hash in the manifest, read again from disk.
    let manifest = std::fs::read_to_string(&report.manifest)?;
    let mut checked = 0;
    let mut mismatched = Vec::new();
    for line in manifest.lines().skip(1) {
        let fields: Vec<&str> = line.split('\t').collect();
        let (recorded, source, copy) = (fields[0], fields[2], fields[3]);
        if hash(Path::new(copy))? != recorded || hash(Path::new(source))? != recorded {
            mismatched.push(copy.to_string());
        }
        checked += 1;
    }
    let after = listing(&card);
    println!(
        "hash check: {checked} files, {} differ from the manifest; card listing ({} files, sizes and times) unchanged: {}",
        mismatched.len(),
        before.len(),
        before == after
    );

    let shoot = library.import_folder(&dest)?;
    println!(
        "library after the full scan: {} photos, {} with RAW, {} RAW-only",
        shoot.photo_count, shoot.raw_count, shoot.raw_only
    );
    Ok(())
}
