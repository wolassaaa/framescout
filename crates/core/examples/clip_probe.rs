//! Prints what the CLIP judge makes of a box of each photo listed in a text
//! file (`path left top width height ...` per line, the box as shares of
//! the upright frame), as the subject job would see it. Read-only.
//!
//! cargo run --release -p framescout-core --features detector --example clip_probe -- models\clip-b16 list.txt

use std::path::Path;

use framescout_core::analyze::clip::Clip;
use framescout_core::derive;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let clip = Clip::load(Path::new(&args[0]))?;
    eprintln!("CLIP on {}", clip.device);
    let mut embeddings = match args.get(2) {
        Some(path) => Some(std::fs::File::create(path)?),
        None => None,
    };
    for line in std::fs::read_to_string(&args[1])?.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 5 {
            continue;
        }
        let path = Path::new(fields[0]);
        let area: Vec<f32> = fields[1..5].iter().map(|v| v.parse().unwrap()).collect();
        let orientation = framescout_core::meta::read_meta(path).orientation;
        let zoom = derive::zoom_source(path, orientation, 4096)?;
        let (width, height) = (zoom.width() as f32, zoom.height() as f32);
        let (left, top) = ((area[0] * width) as u32, (area[1] * height) as u32);
        let (wide, high) = (
            ((area[2] * width) as u32).min(zoom.width() - left),
            ((area[3] * height) as u32).min(zoom.height() - top),
        );
        let part = image::imageops::crop_imm(&zoom, left, top, wide, high).to_image();
        let started = std::time::Instant::now();
        match clip.judge_and_embed(&part)? {
            Some((verdict, embedding)) => {
                println!(
                    "{} sharp {:.3} mean {:.3} windows {} ms {}",
                    fields[0],
                    verdict.sharp,
                    verdict.mean,
                    verdict.windows,
                    started.elapsed().as_millis()
                );
                // With a third argument, the embeddings go to that file.
                if let Some(out) = embeddings.as_mut() {
                    use std::io::Write;
                    let numbers: Vec<String> =
                        embedding.iter().map(|v| format!("{v:.5}")).collect();
                    writeln!(out, "{} {}", fields[0], numbers.join(" "))?;
                }
            }
            None => println!("{} -", fields[0]),
        }
    }
    Ok(())
}
