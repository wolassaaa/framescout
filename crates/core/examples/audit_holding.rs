//! Before the holding folder is emptied: would the person have kept any of
//! the rejects? Draws a fixed sample of a shoot's rejected photos and shows
//! each beside the frames of its burst that were kept, on one page.
//!
//! `cargo run --release -p framescout-core --example audit_holding --
//!   [library.sqlite or its folder] --shoot <name, folder or id>
//!   [--samples 150] [--seed 1215] [--expect-at-least N]`
//!
//! Reads the app's library read-only (`shared/read_library.rs`; first it
//! says which library it is reading) and the photo drive only to see which
//! cached previews exist. Writes one HTML page to the temporary folder and
//! prints its path; nothing else. The page needs no network: the photos are
//! `file://` links, with the app's cached preview shown when there is one.
//!
//! The sample is stratified so every kind of reject is seen: by the CLIP
//! judge's reading on the car (under 0.36, 0.36 to 0.56, 0.56 and over, no
//! reading: the lines of `src/lib/rank.ts`), by the length of the burst (up
//! to 5, 6 to 20, over 20) and by the shutter (slower than 1/250 or not).
//! Each stratum gets its share of the sample (at least one when there are
//! enough samples to go round); the same seed draws the same photos.
//! Ticking "我想留" on the page counts the rejects the person would keep and
//! gives the 95% upper bound (Wilson) of the share of good photos thrown away.
//! A tick is a count only: it is not saved and moves nothing back, which the
//! page says at the top ([`NOTICE`]); the ticked photos' paths are listed
//! there to copy.

#[path = "shared/read_library.rs"]
mod read_library;

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Component, Path, PathBuf};

use anyhow::{bail, Context, Result};
use framescout_core::bursts::burst_numbers;
use framescout_core::recycle::plain_path;
use rusqlite::{params, Connection};

use read_library::{check_count, describe, library_path, open_read_only, take_option};

/// The draw when no `--seed` is given: the same photos every time.
const SEED: u64 = 1215;
/// Rejects drawn when no `--samples` is given.
const SAMPLES: usize = 150;
/// Kept frames shown beside a reject: those nearest to it in the burst.
const KEPT_SHOWN: usize = 6;
/// The judge's lines on a car (`JUDGE_LINES` in `src/lib/rank.ts`).
const BLURRED_BELOW: f32 = 0.36;
const SHARP_FROM: f32 = 0.56;
/// Exposures longer than this are slow for a moving car.
const SLOW_SHUTTER: f64 = 1.0 / 250.0;
/// What a tick does and does not do, at the top of the page. Without it a
/// box marked "我想留" beside a photo in the holding folder reads as keeping
/// it, and the folder is then emptied with the photo in it.
const NOTICE: &str = "勾选只用来统计：不保存，也不会把照片移回原处或去掉它的淘汰标记。\
    想留的照片，已经收尾的请在 FrameScout 里撤销收尾，或从确定删除拖回原处；\
    还没收尾的请在 FrameScout 里去掉淘汰标记。做完这些再清空确定删除。";

/// One photo of a shoot as the audit sees it, in capture order.
#[derive(Debug, Clone, PartialEq)]
struct Frame {
    file_name: String,
    /// Where its JPEG is now: in the holding folder (or the bin) when a
    /// finishing run moved it, else where it was imported from.
    now: PathBuf,
    /// Whether a finishing run moved it and it is still away.
    moved: bool,
    /// The app's cached preview (or thumbnail), when there is one.
    preview: Option<PathBuf>,
    flag: i8,
    exposure: Option<f64>,
    /// The CLIP judge's reading on the car, when it made one.
    sharp: Option<f32>,
    burst: u32,
    burst_size: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Band {
    Blurred,
    Unsure,
    Sharp,
    NoReading,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Length {
    Short,
    Medium,
    Long,
}

/// A kind of reject: judge band, burst length, slower than 1/250.
type Stratum = (Band, Length, bool);

fn band(sharp: Option<f32>) -> Band {
    match sharp {
        None => Band::NoReading,
        Some(sharp) if sharp < BLURRED_BELOW => Band::Blurred,
        Some(sharp) if sharp < SHARP_FROM => Band::Unsure,
        Some(_) => Band::Sharp,
    }
}

fn length(size: u32) -> Length {
    match size {
        0..=5 => Length::Short,
        6..=20 => Length::Medium,
        _ => Length::Long,
    }
}

fn stratum(frame: &Frame) -> Stratum {
    (
        band(frame.sharp),
        length(frame.burst_size),
        frame.exposure.is_some_and(|time| time > SLOW_SHUTTER),
    )
}

fn stratum_label((band, length, slow): Stratum) -> String {
    let band = match band {
        Band::Blurred => "判官 < 0.36",
        Band::Unsure => "判官 0.36–0.56",
        Band::Sharp => "判官 ≥ 0.56",
        Band::NoReading => "判官无读数",
    };
    let length = match length {
        Length::Short => "连拍 ≤ 5 张",
        Length::Medium => "连拍 6–20 张",
        Length::Long => "连拍 > 20 张",
    };
    let shutter = if slow {
        "慢于 1/250"
    } else {
        "不慢于 1/250"
    };
    format!("{band} · {length} · {shutter}")
}

/// SplitMix64: a small, fixed generator, so a seed always draws the same.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number below `n` (which is not 0).
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// How many of `n` samples each stratum of `sizes` gets: its share, the
/// remainder to the largest fractions, and at least one for every stratum
/// that has rejects when there are enough samples to go round (taken from
/// the largest share). All of them when `n` covers every reject.
fn allocate(sizes: &[usize], n: usize) -> Vec<usize> {
    let total: usize = sizes.iter().sum();
    if n >= total {
        return sizes.to_vec();
    }
    let mut quotas: Vec<usize> = sizes.iter().map(|&size| size * n / total).collect();
    let mut left = n - quotas.iter().sum::<usize>();
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    order.sort_by_key(|&index| Reverse(sizes[index] * n % total));
    for &index in &order {
        if left == 0 {
            break;
        }
        if quotas[index] < sizes[index] {
            quotas[index] += 1;
            left -= 1;
        }
    }
    let strata = sizes.iter().filter(|&&size| size > 0).count();
    if n >= strata {
        for index in 0..sizes.len() {
            if sizes[index] > 0 && quotas[index] == 0 {
                let largest = (0..sizes.len())
                    .max_by_key(|&other| (quotas[other], Reverse(other)))
                    .unwrap_or(index);
                if quotas[largest] > 1 {
                    quotas[largest] -= 1;
                    quotas[index] = 1;
                }
            }
        }
    }
    quotas
}

/// The rejects (flag -1) drawn from `frames`, as indices in capture order:
/// `n` of them, spread over the strata by [`allocate`], drawn with `seed`.
fn sample(frames: &[Frame], n: usize, seed: u64) -> Vec<usize> {
    let mut strata: BTreeMap<Stratum, Vec<usize>> = BTreeMap::new();
    for (index, frame) in frames.iter().enumerate() {
        if frame.flag == -1 {
            strata.entry(stratum(frame)).or_default().push(index);
        }
    }
    let sizes: Vec<usize> = strata.values().map(Vec::len).collect();
    let quotas = allocate(&sizes, n);
    let mut random = Random(seed);
    let mut chosen = Vec::new();
    for (mut members, quota) in strata.into_values().zip(quotas) {
        // The first `quota` places of a shuffle.
        for place in 0..quota {
            let other = place + random.below(members.len() - place);
            members.swap(place, other);
        }
        chosen.extend_from_slice(&members[..quota]);
    }
    chosen.sort_unstable();
    chosen
}

/// A drawn reject and the frames of its burst that were kept.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Pair {
    reject: usize,
    /// The kept frames nearest to it, at most `most`, in capture order.
    kept: Vec<usize>,
    /// How many frames of the burst were kept in all.
    kept_total: usize,
}

/// Pairs each drawn reject with the kept frames (flag 1) of its burst.
fn pair(frames: &[Frame], drawn: &[usize], most: usize) -> Vec<Pair> {
    drawn
        .iter()
        .map(|&reject| {
            let burst = frames[reject].burst;
            let mut kept: Vec<usize> = frames
                .iter()
                .enumerate()
                .filter(|(_, frame)| frame.burst == burst && frame.flag == 1)
                .map(|(index, _)| index)
                .collect();
            let kept_total = kept.len();
            kept.sort_by_key(|&index| index.abs_diff(reject));
            kept.truncate(most);
            kept.sort_unstable();
            Pair {
                reject,
                kept,
                kept_total,
            }
        })
        .collect()
}

/// The 95% upper bound (Wilson score interval) of a rate seen `hits` times
/// in `n`.
fn wilson_upper(hits: usize, n: usize) -> f64 {
    if n == 0 {
        return 1.0;
    }
    let (z, n) = (1.96_f64, n as f64);
    let p = hits as f64 / n;
    let z2 = z * z;
    (p + z2 / (2.0 * n) + z * (p * (1.0 - p) / n + z2 / (4.0 * n * n)).sqrt()) / (1.0 + z2 / n)
}

/// A shoot and how many photos it has, and how many rejected.
struct ShootRow {
    id: String,
    name: String,
    root: String,
    photos: u64,
    rejects: u64,
}

fn shoots(connection: &Connection) -> Result<Vec<ShootRow>> {
    let mut statement = connection.prepare(
        "SELECT s.id, s.name, s.root, COUNT(p.id), COALESCE(SUM(p.flag = -1), 0)
         FROM shoots s LEFT JOIN photos p ON p.shoot_id = s.id
         GROUP BY s.id ORDER BY s.name",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(ShootRow {
            id: row.get(0)?,
            name: row.get(1)?,
            root: row.get(2)?,
            photos: row.get(3)?,
            rejects: row.get(4)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The shoots `wanted` names: its id, or a part of its name or folder.
fn matching<'a>(shoots: &'a [ShootRow], wanted: &str) -> Vec<&'a ShootRow> {
    let wanted = wanted.to_lowercase();
    if let Some(exact) = shoots.iter().find(|shoot| shoot.id == wanted) {
        return vec![exact];
    }
    shoots
        .iter()
        .filter(|shoot| {
            shoot.name.to_lowercase().contains(&wanted)
                || shoot.root.to_lowercase().contains(&wanted)
        })
        .collect()
}

/// The app's cached preview or thumbnail of the photo at `jpeg` with
/// `derive_key`: in `FrameScoutCache` at its drive's root, or in the
/// library's own cache folder.
fn cached(jpeg: &Path, derive_key: &str, data_dir: &Path) -> Option<PathBuf> {
    let plain = plain_path(jpeg);
    let drive = match plain.components().next() {
        Some(Component::Prefix(prefix)) => Some(PathBuf::from(format!(
            "{}\\",
            prefix.as_os_str().to_string_lossy()
        ))),
        _ => None,
    };
    let folders = drive
        .map(|root| root.join("FrameScoutCache"))
        .into_iter()
        .chain([data_dir.join("cache")]);
    let shard = derive_key.get(..2)?;
    folders
        .flat_map(|folder| {
            ["p", "t"].map(|kind| folder.join(shard).join(format!("{derive_key}_{kind}.jpg")))
        })
        .find(|path| path.is_file())
}

/// Every photo of the shoot, rejects moved away included, in capture order
/// with the bursts the app shows (`bursts.rs`). `data_dir` is the
/// library's folder, for its cache.
fn load_frames(connection: &Connection, shoot_id: &str, data_dir: &Path) -> Result<Vec<Frame>> {
    let mut statement = connection.prepare(
        "SELECT p.jpeg_path, p.derive_key, p.flag, p.exposure_time, p.captured_at, p.camera, s.sharp,
                (SELECT f.bin_path FROM finish_files f
                 WHERE f.photo_id = p.id AND f.state = 0
                    AND f.original_path = p.jpeg_path COLLATE NOCASE
                 ORDER BY f.rowid DESC LIMIT 1)
         FROM photos p
         LEFT JOIN subjects s ON s.photo_id = p.id AND s.derive_key = p.derive_key
         WHERE p.shoot_id = ?1
         ORDER BY p.captured_at IS NULL, p.captured_at, p.jpeg_path",
    )?;
    type Row = (
        String,
        String,
        i8,
        Option<f64>,
        Option<String>,
        Option<String>,
        Option<f64>,
        Option<String>,
    );
    let rows: Vec<Row> = statement
        .query_map(params![shoot_id], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
                row.get(6)?,
                row.get(7)?,
            ))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let times: Vec<(Option<&str>, Option<&str>)> = rows
        .iter()
        .map(|row| (row.4.as_deref(), row.5.as_deref()))
        .collect();
    let bursts = burst_numbers(&times);
    Ok(rows
        .iter()
        .zip(bursts)
        .map(|(row, (burst, burst_size))| {
            let jpeg = PathBuf::from(&row.0);
            Frame {
                file_name: jpeg
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                now: row.7.as_ref().map_or_else(|| jpeg.clone(), PathBuf::from),
                moved: row.7.is_some(),
                preview: cached(&jpeg, &row.1, data_dir),
                flag: row.2,
                exposure: row.3,
                sharp: row.6.map(|sharp| sharp as f32),
                burst,
                burst_size,
            }
        })
        .collect())
}

/// `path` as a `file://` address a browser opens.
fn file_url(path: &Path) -> String {
    let text = plain_path(path).to_string_lossy().replace('\\', "/");
    let (start, rest) = match text.strip_prefix("//") {
        Some(share) => ("file://", share.to_string()),
        None => ("file:///", text),
    };
    let mut url = String::from(start);
    for byte in rest.bytes() {
        if byte.is_ascii_alphanumeric() || b"/:-._~".contains(&byte) {
            url.push(byte as char);
        } else {
            let _ = write!(url, "%{byte:02X}");
        }
    }
    url
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn shutter(exposure: Option<f64>) -> String {
    match exposure {
        Some(time) if time > 0.0 && time < 1.0 => format!("1/{:.0} s", 1.0 / time),
        Some(time) => format!("{time} s"),
        None => "快门未知".into(),
    }
}

/// One frame as a picture linked to the photo itself.
fn picture(frame: &Frame, label: &str, position: usize) -> String {
    let shown = frame.preview.as_deref().unwrap_or(&frame.now);
    let sharp = frame
        .sharp
        .map_or_else(|| "无读数".into(), |sharp| format!("{sharp:.2}"));
    format!(
        "<figure><a href=\"{href}\" target=\"_blank\"><img loading=\"lazy\" src=\"{src}\" alt=\"\"></a>\
         <figcaption><b>{label}</b> {name} · 第 {position}/{size} 张 · 判官 {sharp} · {shutter}{moved}</figcaption></figure>",
        href = escape(&file_url(&frame.now)),
        src = escape(&file_url(shown)),
        name = escape(&frame.file_name),
        size = frame.burst_size,
        shutter = shutter(frame.exposure),
        moved = if frame.moved { " · 在确定删除里" } else { "" },
    )
}

/// The page: the strata, then each drawn reject beside its burst's kept
/// frames, with a "我想留" box that the page counts.
fn page(shoot: &str, frames: &[Frame], pairs: &[Pair], seed: u64) -> String {
    let rejects: Vec<&Frame> = frames.iter().filter(|frame| frame.flag == -1).collect();
    let mut strata: BTreeMap<Stratum, (usize, usize)> = BTreeMap::new();
    for frame in &rejects {
        strata.entry(stratum(frame)).or_default().0 += 1;
    }
    for pair in pairs {
        strata.entry(stratum(&frames[pair.reject])).or_default().1 += 1;
    }
    let first_of_burst = |index: usize| {
        let burst = frames[index].burst;
        frames
            .iter()
            .position(|frame| frame.burst == burst)
            .unwrap_or(index)
    };

    let mut html = String::new();
    let _ = writeln!(
        html,
        "<!DOCTYPE html>\n<html lang=\"zh\"><head><meta charset=\"utf-8\">\
         <title>淘汰抽查 · {title}</title><style>\
         body{{font-family:system-ui,sans-serif;margin:0 24px 48px;background:#111;color:#ddd}}\
         header{{position:sticky;top:0;background:#111;padding:12px 0;border-bottom:1px solid #333;z-index:1}}\
         table{{border-collapse:collapse;margin:12px 0}}td,th{{padding:2px 10px;text-align:left}}\
         section{{border-bottom:1px solid #333;padding:16px 0}}\
         .row{{display:flex;gap:12px;overflow-x:auto}}figure{{margin:0;flex:none}}\
         img{{height:320px;display:block;background:#222}}figcaption{{font-size:12px;padding-top:4px}}\
         .reject img{{outline:3px solid #c33}}label{{font-size:18px;display:block;margin:8px 0}}\
         .none{{color:#e96}}.notice{{color:#fc6;margin:8px 0}}\
         textarea{{width:100%;height:4.5em;background:#1a1a1a;color:#ddd;font:12px monospace}}\
         </style></head><body>",
        title = escape(shoot)
    );
    // The paths of the ticked photos, where they are now, fill the box under
    // the notice as they are ticked: the list to put back by hand.
    let _ = writeln!(
        html,
        "<header><b>{shoot}</b> · 抽了 {drawn} / {total} 张淘汰帧 · 种子 {seed} · \
         我想留 <b id=\"ticked\">0</b> / {drawn} · \
         淘汰帧里其实该留的比例（95% 上限）<b id=\"bound\">{bound:.1}%</b>\
         <p class=\"notice\">{notice}</p>\
         <textarea id=\"paths\" readonly placeholder=\"勾选的照片现在的位置会列在这里，可以复制\"></textarea></header>",
        shoot = escape(shoot),
        drawn = pairs.len(),
        total = rejects.len(),
        bound = 100.0 * wilson_upper(0, pairs.len()),
        notice = escape(NOTICE),
    );
    html += "<table><tr><th>哪一类</th><th>淘汰</th><th>抽到</th></tr>";
    for (kind, (all, drawn)) in &strata {
        let _ = write!(
            html,
            "<tr><td>{}</td><td>{all}</td><td>{drawn}</td></tr>",
            stratum_label(*kind)
        );
    }
    html += "</table>\n";
    for (number, pair) in pairs.iter().enumerate() {
        let reject = &frames[pair.reject];
        let position = |index: usize| index - first_of_burst(index) + 1;
        let _ = write!(
            html,
            "<section><div>{number} · {kind}</div>\
             <label><input type=\"checkbox\" class=\"keep\" data-path=\"{path}\"> 我想留（只计数）</label>\
             <div class=\"row\"><div class=\"reject\">{picture}</div>",
            number = number + 1,
            kind = stratum_label(stratum(reject)),
            path = escape(&plain_path(&reject.now).to_string_lossy()),
            picture = picture(reject, "淘汰", position(pair.reject)),
        );
        for &kept in &pair.kept {
            html += &picture(&frames[kept], "留", position(kept));
        }
        html += "</div>";
        if pair.kept_total == 0 {
            html += "<p class=\"none\">这一组一张都没留</p>";
        } else if pair.kept_total > pair.kept.len() {
            let _ = write!(
                html,
                "<p>这一组还留了另外 {} 张</p>",
                pair.kept_total - pair.kept.len()
            );
        }
        html += "</section>\n";
    }
    let _ = writeln!(
        html,
        "<script>\n\
         const boxes = [...document.querySelectorAll('input.keep')];\n\
         function wilson(hits, n) {{\n\
           if (n === 0) return 1;\n\
           const z = 1.96, p = hits / n, z2 = z * z;\n\
           return (p + z2 / (2 * n) + z * Math.sqrt(p * (1 - p) / n + z2 / (4 * n * n))) / (1 + z2 / n);\n\
         }}\n\
         function count() {{\n\
           const ticked = boxes.filter((box) => box.checked);\n\
           document.getElementById('ticked').textContent = ticked.length;\n\
           document.getElementById('bound').textContent = (100 * wilson(ticked.length, boxes.length)).toFixed(1) + '%';\n\
           document.getElementById('paths').value = ticked.map((box) => box.dataset.path).join('\\n');\n\
         }}\n\
         boxes.forEach((box) => box.addEventListener('change', count));\n\
         count();\n\
         </script></body></html>"
    );
    html
}

fn main() -> Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let expected = take_option(&mut args, "--expect-at-least")
        .map(|value| value.parse::<u64>())
        .transpose()
        .context("--expect-at-least takes a number of photos")?;
    let wanted = take_option(&mut args, "--shoot");
    let samples = take_option(&mut args, "--samples")
        .map(|value| value.parse::<usize>())
        .transpose()
        .context("--samples takes a number")?
        .unwrap_or(SAMPLES);
    let seed = take_option(&mut args, "--seed")
        .map(|value| value.parse::<u64>())
        .transpose()
        .context("--seed takes a number")?
        .unwrap_or(SEED);
    let path = library_path(args.first().map(String::as_str))?;

    let connection = open_read_only(&path)?;
    let (description, photos) = describe(&connection, &path)?;
    print!("{description}");
    check_count(photos, expected)?;

    let shoots = shoots(&connection)?;
    let found = wanted
        .as_deref()
        .map_or_else(Vec::new, |wanted| matching(&shoots, wanted));
    let [shoot] = found.as_slice() else {
        for shoot in &shoots {
            println!(
                "{}  {}  {} photos, {} rejected  ({})",
                &shoot.id[..8.min(shoot.id.len())],
                shoot.name,
                shoot.photos,
                shoot.rejects,
                shoot.root
            );
        }
        bail!("name one shoot with --shoot (its name, folder or id)");
    };

    let data_dir = path.parent().unwrap_or_else(|| Path::new("."));
    let frames = load_frames(&connection, &shoot.id, data_dir)?;
    let drawn = sample(&frames, samples, seed);
    let pairs = pair(&frames, &drawn, KEPT_SHOWN);
    let html = page(&shoot.name, &frames, &pairs, seed);
    let out = std::env::temp_dir().join(format!(
        "framescout-audit-{}-{seed}.html",
        &shoot.id[..8.min(shoot.id.len())]
    ));
    std::fs::write(&out, html).with_context(|| format!("write {}", out.display()))?;

    let alone = pairs.iter().filter(|pair| pair.kept_total == 0).count();
    println!(
        "shoot: {} ({} photos, {} rejected)",
        shoot.name,
        frames.len(),
        shoot.rejects
    );
    println!(
        "drawn: {} rejects, {} of them from a burst with nothing kept",
        pairs.len(),
        alone
    );
    println!(
        "with none ticked, good photos thrown away: under {:.1}% (95%)",
        100.0 * wilson_upper(0, pairs.len())
    );
    println!("page: {}", out.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use framescout_core::recycle::{DriveKind, Volume};
    use framescout_core::{
        Destination, FinishOptions, HoldingFolder, LabelNames, Library, MarkUpdate,
    };
    use image::{Rgb, RgbImage};

    fn frame(flag: i8, sharp: Option<f32>, burst: u32, burst_size: u32) -> Frame {
        Frame {
            file_name: String::new(),
            now: PathBuf::new(),
            moved: false,
            preview: None,
            flag,
            exposure: Some(1.0 / 1000.0),
            sharp,
            burst,
            burst_size,
        }
    }

    #[test]
    fn every_kind_of_reject_gets_its_share_and_at_least_one() {
        assert_eq!(allocate(&[100, 10, 1, 0], 20), [17, 2, 1, 0]);
        // Enough samples for every reject: all of them.
        assert_eq!(allocate(&[3, 2], 10), [3, 2]);
        // Fewer samples than kinds: shares only.
        assert_eq!(allocate(&[10, 1, 1], 1), [1, 0, 0]);
        assert_eq!(allocate(&[], 5), Vec::<usize>::new());
    }

    #[test]
    fn the_sample_is_rejects_only_spread_over_kinds_and_the_same_for_a_seed() {
        let mut frames = Vec::new();
        for index in 0..200 {
            let sharp = match index % 10 {
                0 => None,
                1 => Some(0.6),
                2 | 3 => Some(0.4),
                _ => Some(0.1),
            };
            frames.push(frame(-1, sharp, index / 30, 30));
            frames.push(frame(1, Some(0.7), index / 30, 30));
        }
        // One slow pan on its own.
        frames.push(Frame {
            exposure: Some(1.0 / 60.0),
            ..frame(-1, Some(0.2), 99, 1)
        });

        let drawn = sample(&frames, 20, SEED);

        assert_eq!(drawn.len(), 20);
        assert!(drawn.windows(2).all(|two| two[0] < two[1]));
        assert!(drawn.iter().all(|&index| frames[index].flag == -1));
        let kinds: std::collections::BTreeSet<Stratum> =
            drawn.iter().map(|&index| stratum(&frames[index])).collect();
        assert_eq!(kinds.len(), 5, "{kinds:?}");
        assert_eq!(sample(&frames, 20, SEED), drawn);
        // More samples than rejects: every reject, once.
        assert_eq!(sample(&frames, 1000, SEED).len(), 201);
    }

    #[test]
    fn the_wilson_bound_matches_the_textbook() {
        assert!((wilson_upper(0, 50) - 0.0713).abs() < 0.0005);
        assert!((wilson_upper(2, 50) - 0.1346).abs() < 0.0005);
        assert_eq!(wilson_upper(0, 0), 1.0);
    }

    #[test]
    fn a_path_becomes_a_file_address() {
        assert_eq!(
            file_url(Path::new(r"G:\确定删除\f1\A (2).JPG")),
            "file:///G:/%E7%A1%AE%E5%AE%9A%E5%88%A0%E9%99%A4/f1/A%20%282%29.JPG"
        );
        assert_eq!(
            file_url(Path::new(r"\\nas\photos\A.JPG")),
            "file://nas/photos/A.JPG"
        );
    }

    /// A library with two bursts: five frames of which the first is kept and
    /// the rest rejected and moved to the holding folder, then three frames
    /// with two rejected (not moved) and nothing kept.
    fn library() -> (tempfile::TempDir, tempfile::TempDir, String) {
        let photos = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(photos.path()).unwrap();
        for index in 0..8 {
            RgbImage::from_pixel(64, 48, Rgb([40, 90, 200]))
                .save(root.join(format!("IMG_{index}.JPG")))
                .unwrap();
        }
        let library = Library::open(data.path()).unwrap();
        let shoot = library.import_folder(&root).unwrap();
        {
            // Capture times as the camera would have written them.
            let connection = Connection::open(data.path().join("library.sqlite")).unwrap();
            for index in 0..8 {
                // Five frames a tenth of a second apart, then three alone.
                let at = if index < 5 {
                    format!("2026-03-15T14:00:00.{index}0")
                } else {
                    format!("2026-03-15T14:00:{:02}.00", 10 + 2 * index)
                };
                connection
                    .execute(
                        "UPDATE photos SET captured_at = ?1, camera = 'R5', exposure_time = ?2
                         WHERE jpeg_path LIKE ?3",
                        params![at, 1.0 / 1000.0, format!("%IMG_{index}.JPG")],
                    )
                    .unwrap();
            }
        }
        let photos_now = library.photos(&shoot.id).unwrap();
        let first: Vec<MarkUpdate> = photos_now
            .iter()
            .enumerate()
            .filter(|(index, _)| *index < 5)
            .map(|(index, photo)| MarkUpdate {
                photo_id: photo.id.clone(),
                flag: if index == 0 { 1 } else { -1 },
                rating: 0,
                color: None,
            })
            .collect();
        library.apply_marks(&first).unwrap();
        let holding = HoldingFolder::on(Volume {
            root: root.clone(),
            kind: DriveKind::Fixed,
            bin_disabled: false,
            bin_capacity: None,
            bin_used: 0,
        });
        let options = FinishOptions {
            recycle: true,
            write_sidecars: false,
            label_names: LabelNames::Chinese,
            destination: Destination::Holding,
        };
        let report = library.finish(&shoot.id, &options, &holding).unwrap();
        assert_eq!(report.recycled_photos, 4, "{report:?}");
        let rest: Vec<MarkUpdate> = photos_now[5..7]
            .iter()
            .map(|photo| MarkUpdate {
                photo_id: photo.id.clone(),
                flag: -1,
                rating: 0,
                color: None,
            })
            .collect();
        library.apply_marks(&rest).unwrap();
        (photos, data, shoot.id)
    }

    #[test]
    fn rejects_are_found_where_they_are_now_and_paired_with_their_burst() {
        let (photos, data, shoot) = library();
        let connection = open_read_only(&data.path().join("library.sqlite")).unwrap();

        let frames = load_frames(&connection, &shoot, data.path()).unwrap();

        let flags: Vec<i8> = frames.iter().map(|frame| frame.flag).collect();
        assert_eq!(flags, [1, -1, -1, -1, -1, -1, -1, 0]);
        let bursts: Vec<(u32, u32)> = frames
            .iter()
            .map(|frame| (frame.burst, frame.burst_size))
            .collect();
        assert_eq!(bursts[..5], [(0, 5); 5]);
        assert_eq!(bursts[5], (1, 1));
        // Moved to the holding folder: found there.
        assert!(frames[1].moved && frames[1].now.exists(), "{:?}", frames[1]);
        assert!(framescout_core::holding::in_holding(&frames[1].now));
        assert!(!frames[5].moved);
        assert_eq!(
            plain_path(&frames[5].now),
            plain_path(
                &std::fs::canonicalize(photos.path())
                    .unwrap()
                    .join("IMG_5.JPG")
            )
        );

        let drawn = sample(&frames, 150, SEED);
        assert_eq!(drawn, [1, 2, 3, 4, 5, 6]);
        let pairs = pair(&frames, &drawn, KEPT_SHOWN);
        assert_eq!(pairs[0].kept, [0]);
        assert_eq!(pairs[0].kept_total, 1);
        assert_eq!(pairs[4].kept_total, 0);

        let html = page("3.15 · 101EOSR5", &frames, &pairs, SEED);
        assert_eq!(html.matches("class=\"keep\"").count(), 6);
        assert_eq!(html.matches("这一组一张都没留").count(), 2);
        assert!(!html.contains("http://") && !html.contains("https://"));
        // The page says a tick keeps nothing, and what the bound is a bound of.
        assert!(html.contains(NOTICE));
        assert!(html.contains("淘汰帧里其实该留的比例（95% 上限）"));
        // Each box carries where its photo is now, for the list to copy:
        // the moved reject in the holding folder.
        assert_eq!(html.matches("data-path=").count(), 6);
        let moved = escape(&plain_path(&frames[1].now).to_string_lossy());
        assert!(html.contains(&format!("data-path=\"{moved}\"")), "{moved}");
        assert!(html.contains("id=\"paths\""));
    }

    #[test]
    fn a_shoot_is_named_by_id_or_by_part_of_its_name() {
        let row = |id: &str, name: &str| ShootRow {
            id: id.into(),
            name: name.into(),
            root: format!(r"G:\f1\{name}"),
            photos: 1,
            rejects: 0,
        };
        let shoots = [
            row("aa11", "3.15 · 101EOSR5"),
            row("bb22", "3.15 · 100EOSR5"),
        ];
        assert_eq!(matching(&shoots, "101eosr5").len(), 1);
        assert_eq!(matching(&shoots, "3.15").len(), 2);
        assert_eq!(matching(&shoots, "bb22")[0].name, "3.15 · 100EOSR5");
    }
}
