//! Prints what the CLIP judge makes of a box of each photo listed in a text
//! file (`path left top width height ...` per line, the box as shares of
//! the upright frame), as the subject job would see it. Read-only.
//!
//! cargo run --release -p framescout-core --features detector --example clip_probe -- models\clip-b16 list.txt [embeddings.txt [windows]]

use std::path::Path;

use framescout_core::analyze::clip::Clip;
use framescout_core::derive;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let clip = Clip::load(Path::new(&args[0]))?;
    eprintln!("CLIP on {}", clip.device);
    // For trying other close looks: PROBE_EDGE is the long edge decoded,
    // PROBE_WINDOW and PROBE_MOST the size and number of the windows dumped.
    let number = |name: &str, usual: u32| -> u32 {
        std::env::var(name)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(usual)
    };
    let edge = number("PROBE_EDGE", 4096);
    let (window, most) = (
        number("PROBE_WINDOW", 448),
        number("PROBE_MOST", 6) as usize,
    );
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
        let zoom = derive::zoom_source(path, orientation, edge)?;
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
                // With a third argument, the embeddings go to that file:
                // the whole look, then with a fourth argument (`windows`)
                // each window's as a line of its own, marked `w`.
                if let Some(out) = embeddings.as_mut() {
                    use std::io::Write;
                    let line = |v: &[f32]| -> String {
                        let numbers: Vec<String> = v.iter().map(|v| format!("{v:.5}")).collect();
                        numbers.join(" ")
                    };
                    writeln!(out, "{} {}", fields[0], line(&embedding))?;
                    if args.get(3).is_some_and(|word| word == "windows") {
                        if let Some(looks) = clip.embed_with(&part, window, most)? {
                            for window in &looks.windows {
                                writeln!(out, "w {}", line(window))?;
                            }
                        }
                    }
                }
            }
            None => println!("{} -", fields[0]),
        }
    }
    Ok(())
}
