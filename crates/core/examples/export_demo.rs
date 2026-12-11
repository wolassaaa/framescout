//! Builds a browser demo of the interface from real folders (development only):
//! `cargo run --release -p framescout-core --example export_demo -- <out dir> <per shoot> [--data <app data folder>] [--first] <folder>...`
//! Sources are only read. The output (derived JPEGs + manifest.json) belongs in
//! the git-ignored `.demo/` folder and is served by Vite in dev mode only.
//!
//! With `--data` the photos come from the app's own library, with the
//! scores, subjects and collections it holds, so what the app would show
//! can be looked at in a browser. `--first` takes each shoot's first photos
//! instead of a run from the middle.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Context;
use framescout_core::Library;
use rayon::prelude::*;
use serde_json::{json, Map, Value};

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let out = PathBuf::from(
        args.next()
            .expect("usage: export_demo <out> <per shoot> <folder>..."),
    );
    let per_shoot: usize = args.next().expect("per shoot").parse()?;
    let mut folders: Vec<String> = Vec::new();
    let mut real: Option<PathBuf> = None;
    let mut first = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--data" => real = Some(PathBuf::from(args.next().context("--data <dir>")?)),
            "--first" => first = true,
            _ => folders.push(arg),
        }
    }
    fs::create_dir_all(out.join("img"))?;
    let data = tempfile::tempdir()?;
    let library = match &real {
        // The app's library, opened as the app opens it.
        Some(real) => Library::open_beside_photos(real, &real.join("cache"))?,
        None => Library::open(data.path())?,
    };

    let mut shoots = Vec::new();
    let mut photos_by_shoot = Map::new();
    let mut collections_by_shoot = Map::new();
    for folder in folders {
        let shoot = library.import_folder(folder.as_ref())?;
        let photos = library.photos(&shoot.id)?;
        // A contiguous run from the middle keeps real bursts together.
        let start = if first {
            0
        } else {
            photos.len().saturating_sub(per_shoot) / 2
        };
        let mut sample: Vec<_> = photos.into_iter().skip(start).take(per_shoot).collect();
        // The collections the app's library holds, among the photos shown.
        let shown: std::collections::HashSet<&str> =
            sample.iter().map(|photo| photo.id.as_str()).collect();
        let collections: Vec<Value> = library
            .car_collections(&shoot.id)?
            .into_iter()
            .filter_map(|group| {
                let photos: Vec<&String> = group
                    .photos
                    .iter()
                    .filter(|id| shown.contains(id.as_str()))
                    .collect();
                let cover = if shown.contains(group.cover.as_str()) {
                    &group.cover
                } else {
                    *photos.first()?
                };
                (photos.len() > 1).then(|| json!({ "cover": cover, "photos": photos }))
            })
            .collect();
        collections_by_shoot.insert(shoot.id.clone(), Value::Array(collections));
        sample
            .par_iter_mut()
            .try_for_each(|photo| -> anyhow::Result<()> {
                // Images and the quick sharpness pass, as the app's cache
                // job makes them; from the app's library, what it holds.
                let (thumb, preview) = if real.is_some() {
                    library.ensure_all(&photo.id)?
                } else {
                    let prepared = library.prepare(&photo.id)?;
                    photo.score = Some(prepared.score);
                    (
                        prepared.thumb,
                        prepared.preview.context("prepare makes the preview")?,
                    )
                };
                let thumb_name = format!("{}_t.jpg", photo.id);
                let preview_name = format!("{}_p.jpg", photo.id);
                fs::copy(thumb, out.join("img").join(&thumb_name))?;
                fs::copy(preview, out.join("img").join(&preview_name))?;
                photo.thumb_path = format!("/demo/img/{thumb_name}");
                photo.preview_path = format!("/demo/img/{preview_name}");
                photo.thumb_ready = true;
                // Keep local drive paths out of the demo.
                photo.jpeg_path = format!("{}/{}", shoot.name, photo.file_name);
                photo.raw_path = photo.raw_path.as_ref().map(|raw| {
                    let name = Path::new(raw).file_name().unwrap().to_string_lossy();
                    format!("{}/{name}", shoot.name)
                });
                Ok(())
            })?;
        let mut demo_shoot = serde_json::to_value(&shoot)?;
        demo_shoot["root"] = Value::String(shoot.name.clone());
        demo_shoot["photoCount"] = json!(sample.len());
        demo_shoot["rawCount"] = json!(sample
            .iter()
            .filter(|photo| photo.raw_path.is_some())
            .count());
        demo_shoot["coverPath"] = sample
            .get(sample.len() / 3)
            .map_or(Value::Null, |photo| Value::String(photo.thumb_path.clone()));
        println!(
            "{}: {} of {} photos",
            shoot.name,
            sample.len(),
            shoot.photo_count
        );
        photos_by_shoot.insert(shoot.id.clone(), serde_json::to_value(&sample)?);
        shoots.push(demo_shoot);
    }
    let manifest = json!({
        "shoots": shoots,
        "photos": photos_by_shoot,
        "collections": collections_by_shoot
    });
    fs::write(out.join("manifest.json"), serde_json::to_vec(&manifest)?)?;
    Ok(())
}
