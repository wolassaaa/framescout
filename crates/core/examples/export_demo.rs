//! Builds a browser demo of the interface from real folders (development only):
//! `cargo run --release -p framescout-core --example export_demo -- <out dir> <per shoot> <folder>...`
//! Sources are only read. The output (derived JPEGs + manifest.json) belongs in
//! the git-ignored `.demo/` folder and is served by Vite in dev mode only.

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
    let folders: Vec<String> = args.collect();
    fs::create_dir_all(out.join("img"))?;
    let data = tempfile::tempdir()?;
    let library = Library::open(data.path())?;

    let mut shoots = Vec::new();
    let mut photos_by_shoot = Map::new();
    for folder in folders {
        let shoot = library.import_folder(folder.as_ref())?;
        let photos = library.photos(&shoot.id)?;
        // A contiguous run from the middle keeps real bursts together.
        let start = photos.len().saturating_sub(per_shoot) / 2;
        let mut sample: Vec<_> = photos.into_iter().skip(start).take(per_shoot).collect();
        sample
            .par_iter_mut()
            .try_for_each(|photo| -> anyhow::Result<()> {
                // Images and the quick sharpness pass, as the app's cache job makes them.
                let prepared = library.prepare(&photo.id)?;
                let (thumb, preview) = (
                    prepared.thumb,
                    prepared.preview.context("prepare makes the preview")?,
                );
                photo.score = Some(prepared.score);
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
    let manifest = json!({ "shoots": shoots, "photos": photos_by_shoot });
    fs::write(out.join("manifest.json"), serde_json::to_vec(&manifest)?)?;
    Ok(())
}
