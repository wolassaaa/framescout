//! Prints a shoot's collections (`analyze::collect`) from the app's library,
//! to look at them side by side:
//! `cargo run --release -p framescout-core --example collections_probe -- <folder> [--data <app data folder>] [--likeness <0 to 1>]`
//!
//! One line a photo: group number, `cover` or `-`, the JPEG's path and the
//! subject's box as shares of the frame. Run `prepare_shoot` first: only
//! photos the detector has looked at with the CLIP judge have a look.

use std::path::PathBuf;

use anyhow::Context;
use framescout_core::library::Library;

fn main() -> anyhow::Result<()> {
    let usage = "usage: collections_probe <folder> [--data <dir>] [--likeness <0 to 1>]";
    let mut folder = None;
    let mut data = None;
    let mut likeness = framescout_core::analyze::collect::LIKENESS;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--data" => data = Some(PathBuf::from(args.next().context(usage)?)),
            "--likeness" => likeness = args.next().context(usage)?.parse()?,
            _ => folder = Some(PathBuf::from(arg)),
        }
    }
    let folder = folder.context(usage)?;
    let data = match data {
        Some(data) => data,
        None => PathBuf::from(std::env::var_os("LOCALAPPDATA").context("LOCALAPPDATA is not set")?)
            .join("com.framescout.app"),
    };
    let library = Library::open_beside_photos(&data, &data.join("cache"))?;
    let shoot = library.import_folder(&folder)?;
    let photos = library.photos(&shoot.id)?;
    let started = std::time::Instant::now();
    let groups = library.car_collections_at(&shoot.id, likeness)?;
    eprintln!(
        "{} photos, {} collections in {:.2} s: {:?}",
        photos.len(),
        groups.len(),
        started.elapsed().as_secs_f64(),
        groups
            .iter()
            .map(|group| group.photos.len())
            .collect::<Vec<_>>()
    );
    for (number, group) in groups.iter().enumerate() {
        for id in &group.photos {
            let Some(photo) = photos.iter().find(|photo| &photo.id == id) else {
                continue;
            };
            let area = photo
                .subject
                .as_ref()
                .and_then(|subject| subject.area)
                .unwrap_or([0.0, 0.0, 1.0, 1.0]);
            println!(
                "{number} {} {} {:.4} {:.4} {:.4} {:.4}",
                if id == &group.cover { "cover" } else { "-" },
                photo.jpeg_path.replace('\\', "/"),
                area[0],
                area[1],
                area[2],
                area[3]
            );
        }
    }
    Ok(())
}
