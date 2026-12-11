//! Prints, for each photo given, how many AF points it reports in focus and
//! the sharpness there (texture-bound and texture-free) next to the
//! sharpest tile's, measured the way the
//! cache job does. Read-only.
//!
//! cargo run --release -p framescout-core --example focus_probe -- "G:\f1\3.13\100EOSR5\1A0A1673.JPG" ...

use std::path::Path;

use framescout_core::{afpoints, derive};

fn main() {
    for arg in std::env::args().skip(1) {
        let path = Path::new(&arg);
        let orientation = framescout_core::meta::read_meta(path).orientation;
        let points = afpoints::in_focus(path).len();
        match derive::measure_source(path, orientation) {
            Ok(frame) => println!(
                "{}  points {points:4}  focus {:>8}  edge {:>6}  peak {:8.0}",
                path.file_name().unwrap_or_default().to_string_lossy(),
                frame.focus.map_or("-".to_string(), |f| format!("{f:.0}")),
                frame
                    .focus_edge
                    .map_or("-".to_string(), |f| format!("{f:.2}")),
                frame.peak
            ),
            Err(error) => println!("{arg}: {error:#}"),
        }
    }
}
