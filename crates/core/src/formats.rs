//! File-type recognition. Display and analysis use the camera JPEG; a RAW file
//! is only ever paired with it by name and is never read.

use std::path::Path;

const JPEG_EXTENSIONS: &[&str] = &["jpg", "jpeg"];

/// RAW extensions by maker. The list only needs to cover pairing, so adding a
/// camera means adding its extension here.
pub const RAW_EXTENSIONS: &[&str] = &[
    "cr2", "cr3", "crw", // Canon
    "arw", "srf", "sr2", // Sony
    "nef", "nrw", // Nikon
    "raf", // Fujifilm
    "rw2", // Panasonic
    "orf", // Olympus / OM System
    "pef", // Pentax
    "dng", // Leica, Pentax, Ricoh, DJI, phones
    "3fr", "fff", // Hasselblad
    "srw", // Samsung
    "x3f", // Sigma
    "iiq", // Phase One
    "mrw", // Minolta
    "rwl", // Leica
    "erf", // Epson
    "kdc", "dcr", // Kodak
    "mos", // Leaf
];

fn extension(path: &Path) -> Option<String> {
    path.extension()
        .and_then(|value| value.to_str())
        .map(|value| value.to_ascii_lowercase())
}

pub fn is_jpeg(path: &Path) -> bool {
    extension(path).is_some_and(|ext| JPEG_EXTENSIONS.contains(&ext.as_str()))
}

pub fn is_raw(path: &Path) -> bool {
    extension(path).is_some_and(|ext| RAW_EXTENSIONS.contains(&ext.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_jpeg_and_raw_case_insensitively() {
        assert!(is_jpeg(Path::new("IMG_0001.JPG")));
        assert!(is_jpeg(Path::new("a.jpeg")));
        for name in [
            "a.CR2", "a.cr3", "a.ARW", "a.NEF", "a.RAF", "a.RW2", "a.ORF", "a.DNG",
        ] {
            assert!(is_raw(Path::new(name)), "{name}");
        }
        assert!(!is_raw(Path::new("a.jpg")));
        assert!(!is_jpeg(Path::new("a.xmp")));
        assert!(!is_raw(Path::new("noextension")));
    }
}
