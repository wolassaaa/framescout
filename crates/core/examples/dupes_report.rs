//! Is everything in one folder also in another, byte for byte?
//! `cargo run --release -p framescout-core --example dupes_report -- <a> <b> [list.tsv]`
//!
//! Reads both folders and changes nothing. Prints how many files of `<a>`
//! are in `<b>` with the same bytes, how many are nowhere in `<b>` and how
//! many sit at the same place with other bytes, and writes the list as TSV
//! (default: `framescout-dupes-report.tsv` in the temporary folder, never the
//! current one: the list names every private path, and the current folder
//! may be this public repository). Only when the last two figures are 0 is
//! `<a>` a copy that can go.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

use framescout_core::dupes::match_folders;

fn main() -> anyhow::Result<()> {
    let usage = "usage: dupes_report <a> <b> [list.tsv]";
    let mut args = std::env::args().skip(1);
    let a = PathBuf::from(args.next().expect(usage));
    let b = PathBuf::from(args.next().expect(usage));
    let list = list_path(args.next(), &std::env::temp_dir());

    let started = Instant::now();
    let mut shown = Instant::now();
    let found = match_folders(&a, &b, &mut |done, total| {
        if shown.elapsed().as_secs() >= 10 {
            shown = Instant::now();
            eprintln!("{:.1} of {:.1} GB", done as f64 / 1e9, total as f64 / 1e9);
        }
    })?;

    let size = |path: &PathBuf| std::fs::metadata(path).map_or(0, |metadata| metadata.len());
    let mut tsv = String::from("state\ta\tb\tbytes\n");
    let mut same_bytes = 0;
    for (ours, theirs) in &found.in_both {
        let bytes = size(ours);
        same_bytes += bytes;
        writeln!(
            tsv,
            "same\t{}\t{}\t{bytes}",
            ours.display(),
            theirs.display()
        )?;
    }
    for path in &found.differs {
        writeln!(tsv, "differs\t{}\t\t{}", path.display(), size(path))?;
    }
    for path in &found.only_in_a {
        writeln!(tsv, "only-in-a\t{}\t\t{}", path.display(), size(path))?;
    }
    std::fs::write(&list, tsv)?;

    println!("a: {}", a.display());
    println!("b: {}", b.display());
    println!(
        "in both, same bytes: {} files, {:.1} GB",
        found.in_both.len(),
        same_bytes as f64 / 1e9
    );
    println!("only in a: {}", found.only_in_a.len());
    println!("same place, other bytes: {}", found.differs.len());
    println!(
        "{}",
        if found.a_is_inside_b() {
            "every file of a is in b: a is a copy"
        } else {
            "a holds files that are not in b: do not remove it"
        }
    );
    println!("list: {}", list.display());
    println!("took {:.0} s", started.elapsed().as_secs_f64());
    Ok(())
}

/// Where the list goes: the path given, or a file in `temp`.
fn list_path(given: Option<String>, temp: &Path) -> PathBuf {
    given.map_or_else(|| temp.join("framescout-dupes-report.tsv"), PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_goes_to_the_temporary_folder_unless_a_path_is_given() {
        let temp = Path::new(r"C:\Temp");
        assert_eq!(
            list_path(None, temp),
            temp.join("framescout-dupes-report.tsv")
        );
        assert_eq!(
            list_path(Some("mine.tsv".into()), temp),
            PathBuf::from("mine.tsv")
        );
    }
}
