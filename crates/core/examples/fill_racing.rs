//! Asks the CLIP judge whether the cars already in the app's library are
//! racing cars (`Library::fill_racing`), from the looks stored with them:
//! `cargo run --release -p framescout-core --features detector --example fill_racing -- [--data <app data folder>]`
//!
//! No photo is read. The app does the same the next time it detects
//! subjects; this does it without opening a shoot. The library is
//! `%LOCALAPPDATA%\com.framescout.app` unless `--data` names another
//! folder; the judge's files are looked for under `models\clip-b16` there
//! and in the folders above the current one.

use std::path::PathBuf;

use anyhow::Context;
use framescout_core::analyze::clip::Clip;
use framescout_core::library::Library;

fn main() -> anyhow::Result<()> {
    let usage = "usage: fill_racing [--data <dir>]";
    let mut data = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--data" => data = Some(PathBuf::from(args.next().context(usage)?)),
            _ => anyhow::bail!(usage),
        }
    }
    let data = match data {
        Some(data) => data,
        None => PathBuf::from(std::env::var_os("LOCALAPPDATA").context("LOCALAPPDATA is not set")?)
            .join("com.framescout.app"),
    };
    let mut roots = vec![data.clone()];
    roots.extend(std::env::current_dir()?.ancestors().map(PathBuf::from));
    let folder = framescout_core::analyze::subject::clip_path(&roots)
        .context("no CLIP judge found (models\\clip-b16)")?;
    let clip = Clip::load(&folder)?;
    let library = Library::open_beside_photos(&data, &data.join("cache"))?;
    let (cars, scenes) = library.fill_racing(|look| clip.racing(look))?;
    println!("{cars} cars asked, {scenes} of them are not racing cars and are now scenes");
    Ok(())
}
