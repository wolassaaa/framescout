//! Collections: the cars of a shoot grouped by what they look like, so the
//! photos of one team's car can be seen together without anyone naming it.
//!
//! Each car has a look (`Subject::look`, CLIP's embedding of its box). All
//! of them say "racing car" first, so the shoot's mean look is taken out:
//! what is left tells one livery from another. A blurred car also looks
//! like other blurred cars, whatever its livery, so what the judge's
//! reading of sharpness (`Subject::sharp`) explains of a look is taken out
//! as well. To keep the work small a
//! burst is grouped as one, by the mean of its frames.
//!
//! The person names the groups, and groups given one name become one. So a
//! group of two liveries is the costly mistake (naming cannot put it
//! right) and one livery in two groups the cheap one. Groups are therefore
//! joined by Ward's rule: the two whose joining spreads the bursts least
//! about their group's mean look, until the cheapest join would spread
//! them too much. Joining two large groups costs more than joining two
//! small ones as far apart, so two liveries that are much alike stay two
//! groups once there are many frames of each. A burst can follow several
//! cars, so at the end each frame goes to the group whose mean look it is
//! most like.
//!
//! On 1,600 cars of one race day (3.15, 2026-12-12) the groups came out as
//! the teams: each of eight liveries and the safety car in a group of its
//! own, some split in two by the side the car was seen from, and one group
//! of what the detector had wrongly called a car.
//!
//! Taking the judge's reading out was checked against 381 cars labelled by
//! eye (2026-12-13), with as many groups as before: on 3.13, of the pairs
//! put in one group, 84% were one livery (77% before) and 87% of the pairs
//! of one livery were in one group (74%); on 3.15, 98% (97%) and 89% (76%).
//! Two liveries that are alike in everything but hue (a silver car with
//! teal, a green one) still came out as one group: on 3.13 they were more
//! alike than two groups of one livery were on 3.15, so no likeness told
//! them apart.
//!
//! Ward's rule was checked against the same labels. Of the labelled cars,
//! those in a group mostly of their own livery: 95% on 3.13, in 17 groups
//! (88% in 22 groups when joined by mean likeness), with that silver car
//! and the green one apart; 98% on 3.15, in 21 groups (96% in 21), where
//! the two liveries with the most frames now come out as five and three
//! groups, to be given one name each.

use std::collections::{BTreeMap, HashMap};

use serde::Serialize;

/// Two groups less alike than this are never joined: the mean cosine
/// likeness of their bursts, with the shoot's mean look taken out. It keeps
/// the unlike liveries of a small shoot apart, where no join costs much.
pub const LIKENESS: f32 = 0.1;
/// Joining stops when the cheapest join would add this much, times the
/// square root of the number of bursts, to the bursts' squared distances
/// from their groups' mean looks. With the square root a half or a quarter
/// of either shoot came out in about as many groups as the whole.
pub const SPREAD: f32 = 0.15;
/// A group of fewer photos is not shown as a collection.
pub const SMALLEST: usize = 6;
/// More bursts than this are first joined to the first burst each is nearly
/// the same as, so the table of likenesses stays small.
const MOST_UNITS: usize = 3000;
/// The likeness for that first joining: the same car from the same side.
const SAME: f32 = 0.7;
/// A group without a name is offered the name of a group whose mean look is
/// at least this alike (cosine). On the two labelled shoots, with the
/// largest group of each livery named, the six offers made at 0.5 were all
/// the right livery, and seven groups of one livery or none were offered
/// nothing. A livery not yet named is offered the name of the one most like
/// it: on 3.13 the green car's group and the silver one's are 0.77 alike.
pub const ALIKE: f32 = 0.5;
/// With fewer cars judged than this, what blur does to a look is not estimated.
const JUDGED: usize = 12;

/// One car to be grouped.
pub struct Car<'a> {
    pub photo: &'a str,
    /// Frames of one burst are grouped together.
    pub burst: u32,
    pub look: &'a [f32],
    /// The detector's score, for choosing the photo that stands for a group.
    pub score: u8,
    /// How sharp the judge found the car (`Subject::sharp`), when it looked.
    pub sharp: Option<f32>,
}

/// Photos of cars that look alike.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Collection {
    /// The photo that stands for the group: a well-scored one near its mean look.
    pub cover: String,
    pub photos: Vec<String>,
    /// What the person calls the group, when they have named it.
    pub name: Option<String>,
    /// For a group without a name: the name of the named group it looks
    /// most like, when it looks much like one. A hint for the person, who
    /// gives the name or does not.
    pub alike: Option<String>,
    /// The group's mean look, for telling which groups look alike.
    #[serde(skip)]
    pub look: Vec<f32>,
}

/// The collections with the names the person gave them. `names` says, for
/// some photos, what the group each is in is called. Groups given the same
/// name become one collection, under the cover of the largest: that is how
/// the person joins what the grouping split. Named collections come first,
/// then the others, each largest first.
///
/// A group without a name is offered ([`Collection::alike`]) the name of
/// the named group whose mean look it is most like, when the two are at
/// least [`ALIKE`] alike: one livery often comes out as several groups.
pub fn named(mut found: Vec<Collection>, names: &HashMap<String, String>) -> Vec<Collection> {
    for collection in &mut found {
        // When the grouping has since put two names in one group, the
        // name on the first photo in file order stands.
        collection.name = names
            .iter()
            .filter(|(photo, _)| collection.photos.contains(photo))
            .min_by(|a, b| a.0.cmp(b.0))
            .map(|(_, name)| name.clone());
    }
    let offers: Vec<Option<String>> = found
        .iter()
        .map(|collection| {
            if collection.name.is_some() || collection.look.is_empty() {
                return None;
            }
            found
                .iter()
                .filter(|other| other.look.len() == collection.look.len())
                .filter_map(|other| {
                    Some((other.name.as_ref()?, dot(&other.look, &collection.look)))
                })
                .filter(|(_, likeness)| *likeness >= ALIKE)
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(name, _)| name.clone())
        })
        .collect();
    let mut out: Vec<Collection> = Vec::with_capacity(found.len());
    for (mut collection, offer) in found.into_iter().zip(offers) {
        collection.alike = offer;
        let same = collection.name.as_ref().and_then(|name| {
            out.iter()
                .position(|other| other.name.as_ref() == Some(name))
        });
        match same {
            Some(at) => out[at].photos.extend(collection.photos),
            None => out.push(collection),
        }
    }
    out.sort_by(|a, b| {
        b.name
            .is_some()
            .cmp(&a.name.is_some())
            .then(b.photos.len().cmp(&a.photos.len()))
            .then(a.cover.cmp(&b.cover))
    });
    out
}

fn unit(mut look: Vec<f32>) -> Vec<f32> {
    let length = look.iter().map(|v| v * v).sum::<f32>().sqrt();
    if length > 0.0 {
        look.iter_mut().for_each(|v| *v /= length);
    }
    look
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

fn mean<'a>(looks: impl Iterator<Item = &'a [f32]>, dims: usize) -> Vec<f32> {
    let mut sum = vec![0.0f32; dims];
    let mut count = 0.0f32;
    for look in looks {
        sum.iter_mut().zip(look).for_each(|(sum, v)| *sum += v);
        count += 1.0;
    }
    sum.iter_mut().for_each(|v| *v /= count.max(1.0));
    sum
}

/// The collections among `cars`, the largest first. A car whose group is
/// smaller than [`SMALLEST`] is in none.
pub fn collections(cars: &[Car]) -> Vec<Collection> {
    collections_at(cars, SPREAD)
}

/// [`collections`] with another [`SPREAD`], for trying one out.
pub fn collections_at(cars: &[Car], spread: f32) -> Vec<Collection> {
    let dims = cars.first().map_or(0, |car| car.look.len());
    let cars: Vec<&Car> = cars
        .iter()
        .filter(|car| dims > 0 && car.look.len() == dims)
        .collect();
    if cars.len() < SMALLEST {
        return Vec::new();
    }
    // Every look with the shoot's mean look taken out, and with it what the
    // judge's reading of sharpness explains of the look.
    let centre = mean(cars.iter().map(|car| car.look), dims);
    let blur = blur_slope(&cars, &centre);
    let looks: Vec<Vec<f32>> = cars
        .iter()
        .map(|car| {
            let away = match (&blur, car.sharp) {
                (Some((mean, _)), Some(sharp)) => sharp - mean,
                _ => 0.0,
            };
            let slope = blur.as_ref().map(|(_, slope)| slope.as_slice());
            unit(
                (0..dims)
                    .map(|d| car.look[d] - centre[d] - slope.map_or(0.0, |slope| slope[d]) * away)
                    .collect(),
            )
        })
        .collect();

    // A burst is one thing to group.
    let mut bursts: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    for (at, car) in cars.iter().enumerate() {
        bursts.entry(car.burst).or_default().push(at);
    }
    let mut members: Vec<Vec<usize>> = Vec::new();
    let mut units: Vec<Vec<f32>> = Vec::new();
    for frames in bursts.into_values() {
        let look = unit(mean(frames.iter().map(|&at| looks[at].as_slice()), dims));
        let near = (bursts_over(&units))
            .then(|| units.iter().position(|other| dot(other, &look) >= SAME))
            .flatten();
        match near {
            Some(at) => members[at].extend(frames),
            None => {
                members.push(frames);
                units.push(look);
            }
        }
    }

    // Ward's rule: join the two groups whose joining costs least, until
    // the cheapest join costs too much.
    let n = units.len();
    let limit = spread * (n as f32).sqrt();
    let mut like = vec![f32::MIN; n * n];
    for i in 0..n {
        for j in i + 1..n {
            let value = dot(&units[i], &units[j]);
            like[i * n + j] = value;
            like[j * n + i] = value;
        }
    }
    let mut size = vec![1.0f32; n];
    // For each group, the likenesses of every two of its bursts added up,
    // each burst with itself too: with the size, how spread the group is.
    let mut within = vec![1.0f32; n];
    let mut alive = vec![true; n];
    // What joining two groups adds to the bursts' squared distances from
    // their group's mean look; groups too unlike are not to be joined.
    let cost = |like: &[f32], size: &[f32], within: &[f32], i: usize, j: usize| {
        let alike = like[i * n + j];
        if alike < LIKENESS {
            return f32::INFINITY;
        }
        let (a, b) = (size[i], size[j]);
        a * b / (a + b) * (within[i] / (a * a) + within[j] / (b * b) - 2.0 * alike)
    };
    let cheapest = |like: &[f32], size: &[f32], within: &[f32], alive: &[bool], i: usize| {
        (0..n)
            .filter(|&j| j != i && alive[j])
            .map(|j| (j, cost(like, size, within, i, j)))
            .fold((i, f32::INFINITY), |best, next| {
                if next.1 < best.1 {
                    next
                } else {
                    best
                }
            })
    };
    let mut best: Vec<(usize, f32)> = (0..n)
        .map(|i| cheapest(&like, &size, &within, &alive, i))
        .collect();
    while let Some(i) = (0..n)
        .filter(|&i| alive[i])
        .min_by(|&a, &b| best[a].1.total_cmp(&best[b].1))
    {
        let (j, value) = best[i];
        if j == i || value >= limit {
            break;
        }
        let between = like[i * n + j];
        for k in (0..n).filter(|&k| alive[k] && k != i && k != j) {
            let joined =
                (size[i] * like[i * n + k] + size[j] * like[j * n + k]) / (size[i] + size[j]);
            like[i * n + k] = joined;
            like[k * n + i] = joined;
        }
        within[i] += within[j] + 2.0 * size[i] * size[j] * between;
        size[i] += size[j];
        alive[j] = false;
        let moved = std::mem::take(&mut members[j]);
        members[i].extend(moved);
        // Only what a row costs with the two joined has changed: a row that
        // pointed at either is looked at again, any other only against the
        // joined group.
        for k in (0..n).filter(|&k| alive[k]) {
            if k == i || best[k].0 == i || best[k].0 == j {
                best[k] = cheapest(&like, &size, &within, &alive, k);
            } else {
                let joined = cost(&like, &size, &within, k, i);
                if joined < best[k].1 {
                    best[k] = (i, joined);
                }
            }
        }
    }

    // A burst can follow more than one car, so each frame then goes to the
    // group whose mean look it is most like.
    let groups: Vec<usize> = (0..n).filter(|&i| alive[i]).collect();
    let means: Vec<Vec<f32>> = groups
        .iter()
        .map(|&i| {
            unit(mean(
                members[i].iter().map(|&at| looks[at].as_slice()),
                dims,
            ))
        })
        .collect();
    let mut settled: Vec<Vec<usize>> = vec![Vec::new(); groups.len()];
    for (at, look) in looks.iter().enumerate() {
        let nearest = (0..means.len())
            .max_by(|&a, &b| dot(look, &means[a]).total_cmp(&dot(look, &means[b])))
            .unwrap_or(0);
        settled[nearest].push(at);
    }

    let mut found: Vec<Collection> = settled
        .iter()
        .filter(|frames| frames.len() >= SMALLEST)
        .map(|frames| {
            let mut frames = frames.clone();
            frames.sort_unstable();
            let middle = unit(mean(frames.iter().map(|&at| looks[at].as_slice()), dims));
            // The cover: of the better-scored half, the one nearest the mean look.
            let mut scores: Vec<u8> = frames.iter().map(|&at| cars[at].score).collect();
            scores.sort_unstable();
            let median = scores[scores.len() / 2];
            let cover = frames
                .iter()
                .filter(|&&at| cars[at].score >= median)
                .max_by(|&&a, &&b| dot(&looks[a], &middle).total_cmp(&dot(&looks[b], &middle)))
                .copied()
                .unwrap_or(frames[0]);
            Collection {
                cover: cars[cover].photo.to_owned(),
                photos: frames.iter().map(|&at| cars[at].photo.to_owned()).collect(),
                name: None,
                alike: None,
                look: middle,
            }
        })
        .collect();
    found.sort_by(|a, b| {
        b.photos
            .len()
            .cmp(&a.photos.len())
            .then(a.cover.cmp(&b.cover))
    });
    found
}

/// How a look moves with the judge's reading of sharpness: the mean
/// reading, and for each number of a look its least-squares slope against
/// the reading. None when too few cars were judged, or all read alike.
fn blur_slope(cars: &[&Car], centre: &[f32]) -> Option<(f32, Vec<f32>)> {
    let judged: Vec<(&Car, f32)> = cars
        .iter()
        .filter_map(|car| Some((*car, car.sharp?)))
        .collect();
    if judged.len() < JUDGED {
        return None;
    }
    let mean = judged.iter().map(|(_, sharp)| sharp).sum::<f32>() / judged.len() as f32;
    let spread: f32 = judged.iter().map(|(_, sharp)| (sharp - mean).powi(2)).sum();
    if spread <= f32::EPSILON {
        return None;
    }
    let mut slope = vec![0.0f32; centre.len()];
    for (car, sharp) in &judged {
        for (d, slope) in slope.iter_mut().enumerate() {
            *slope += (sharp - mean) * (car.look[d] - centre[d]);
        }
    }
    slope.iter_mut().for_each(|v| *v /= spread);
    Some((mean, slope))
}

fn bursts_over(units: &[Vec<f32>]) -> bool {
    units.len() >= MOST_UNITS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_given_one_name_become_one_collection() {
        let group = |cover: &str, photos: &[&str]| Collection {
            cover: cover.to_owned(),
            photos: photos.iter().map(|photo| (*photo).to_owned()).collect(),
            name: None,
            alike: None,
            look: Vec::new(),
        };
        let found = vec![
            group("a1", &["a1", "a2", "a3", "a4"]),
            group("b1", &["b1", "b2", "b3"]),
            group("c1", &["c1", "c2"]),
            group("d1", &["d1"]),
        ];
        // Nothing named: nothing changes.
        assert_eq!(named(found.clone(), &HashMap::new()), found);
        let names: HashMap<String, String> =
            [("b2", "Mercedes"), ("d1", "Mercedes"), ("c2", "Ferrari")]
                .into_iter()
                .map(|(photo, name)| (photo.to_owned(), name.to_owned()))
                .collect();
        let out = named(found, &names);
        let seen: Vec<(Option<&str>, &str, usize)> = out
            .iter()
            .map(|c| (c.name.as_deref(), c.cover.as_str(), c.photos.len()))
            .collect();
        assert_eq!(
            seen,
            [
                (Some("Mercedes"), "b1", 4),
                (Some("Ferrari"), "c1", 2),
                (None, "a1", 4)
            ]
        );
        assert_eq!(out[0].photos, ["b1", "b2", "b3", "d1"]);
    }

    #[test]
    fn a_group_without_a_name_is_offered_the_name_of_the_group_it_looks_most_like() {
        let group = |cover: &str, look: &[f32]| Collection {
            cover: cover.to_owned(),
            photos: vec![cover.to_owned()],
            name: None,
            alike: None,
            look: look.to_vec(),
        };
        let found = vec![
            group("a", &[1.0, 0.0, 0.0]),
            group("b", &[0.8, 0.6, 0.0]),
            group("c", &[0.0, 0.0, 1.0]),
            group("d", &[0.0, 1.0, 0.0]),
            group("e", &[]),
        ];
        // No group has a name: there is none to offer.
        assert!(named(found.clone(), &HashMap::new())
            .iter()
            .all(|group| group.alike.is_none()));
        let names: HashMap<String, String> = [("a", "Mercedes"), ("d", "Ferrari")]
            .into_iter()
            .map(|(photo, name)| (photo.to_owned(), name.to_owned()))
            .collect();
        let out = named(found, &names);
        let offered = |cover: &str| {
            out.iter()
                .find(|group| group.cover == cover)
                .and_then(|group| group.alike.as_deref())
        };
        // Most like the group named Mercedes, and much like it.
        assert_eq!(offered("b"), Some("Mercedes"));
        // Like neither; and a group whose look is not known.
        assert_eq!(offered("c"), None);
        assert_eq!(offered("e"), None);
        // A group with a name is offered none.
        assert_eq!(offered("a"), None);
        assert_eq!(offered("d"), None);
    }

    /// A look that says "car" (the first number) and one livery (`team`),
    /// with a little of `wobble` so no two frames are the same.
    fn look(team: usize, wobble: usize) -> Vec<f32> {
        let mut look = vec![0.0f32; 12];
        look[0] = 3.0;
        look[1 + team] = 1.0;
        look[6 + wobble % 6] += 0.2;
        unit(look)
    }

    #[test]
    fn cars_of_one_livery_are_one_collection() {
        let mut looks = Vec::new();
        // Three liveries: 12, 8 and 6 frames in bursts of two; and two odd frames.
        for (team, frames) in [(0usize, 12usize), (1, 8), (2, 6)] {
            for frame in 0..frames {
                looks.push((
                    format!("t{team}-{frame:02}"),
                    (team * 100 + frame / 2) as u32,
                    look(team, frame),
                    80 + frame as u8,
                ));
            }
        }
        looks.push(("odd-a".to_owned(), 900, look(3, 0), 90));
        looks.push(("odd-b".to_owned(), 901, look(4, 1), 90));
        let cars: Vec<Car> = looks
            .iter()
            .map(|(photo, burst, look, score)| Car {
                photo,
                burst: *burst,
                look,
                score: *score,
                sharp: None,
            })
            .collect();

        let found = collections(&cars);
        let sizes: Vec<usize> = found.iter().map(|group| group.photos.len()).collect();
        assert_eq!(sizes, [12, 8, 6]);
        for (group, team) in found.iter().zip(["t0", "t1", "t2"]) {
            assert!(
                group.photos.iter().all(|photo| photo.starts_with(team)),
                "{group:?}"
            );
            // The cover is one of the better-scored half.
            assert!(
                group.photos[group.photos.len() / 2..].contains(&group.cover),
                "{group:?}"
            );
        }
        // The odd frames are in no collection.
        assert!(found
            .iter()
            .all(|group| !group.photos.iter().any(|photo| photo.starts_with("odd"))));
    }

    #[test]
    fn a_blurred_car_is_grouped_with_its_livery_not_with_other_blurred_cars() {
        // Blur moves a look a long way in one direction, whatever the livery:
        // further than one livery is from another.
        let blurred = |team: usize, wobble: usize, blur: f32| {
            let mut look = look(team, wobble);
            look[11] += 2.0 * blur;
            unit(look)
        };
        let mut looks = Vec::new();
        for team in 0..2usize {
            for frame in 0..12usize {
                // Every other burst of each livery is blurred.
                let blur = if (frame / 2) % 2 == 0 { 0.0 } else { 1.0 };
                looks.push((
                    format!("t{team}-{frame:02}"),
                    (team * 100 + frame / 2) as u32,
                    blurred(team, frame, blur),
                    1.0 - blur,
                ));
            }
        }
        let cars = |with_sharp: bool| -> Vec<Car> {
            looks
                .iter()
                .map(|(photo, burst, look, sharp)| Car {
                    photo,
                    burst: *burst,
                    look,
                    score: 90,
                    sharp: with_sharp.then_some(*sharp),
                })
                .collect()
        };
        let one_livery = |found: &[Collection]| {
            found.iter().all(|group| {
                let livery = &group.photos[0][..2];
                group.photos.iter().all(|photo| photo.starts_with(livery))
            })
        };
        // Without the judge's reading the blurred cars of both liveries come out together.
        assert!(!one_livery(&collections(&cars(false))));
        // With it, what blur does to a look is taken out first: two groups, one a livery.
        let found = collections(&cars(true));
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(one_livery(&found), "{found:?}");
        assert!(found.iter().all(|group| group.photos.len() == 12));
    }

    #[test]
    fn two_liveries_much_alike_are_two_collections_for_the_person_to_name() {
        // Five liveries; the first two share a colour, so they are more
        // alike than any other two (a silver car with teal, a green one).
        let look = |team: usize, wobble: usize| {
            let mut look = vec![0.0f32; 12];
            look[0] = 3.0;
            look[1 + team] = 1.0;
            if team < 2 {
                look[6] = 1.5;
            }
            look[7 + wobble % 5] += 0.1;
            unit(look)
        };
        let mut looks = Vec::new();
        for team in 0..5usize {
            for frame in 0..20usize {
                looks.push((
                    format!("t{team}-{frame:02}"),
                    (team * 100 + frame / 2) as u32,
                    look(team, frame),
                ));
            }
        }
        let cars: Vec<Car> = looks
            .iter()
            .map(|(photo, burst, look)| Car {
                photo,
                burst: *burst,
                look,
                score: 90,
                sharp: None,
            })
            .collect();
        let found = collections(&cars);
        // A group of two liveries cannot be put right by naming it; two
        // groups of one livery can, by giving them one name.
        assert_eq!(found.len(), 5, "{found:?}");
        for group in &found {
            assert_eq!(group.photos.len(), 20);
            let livery = &group.photos[0][..2];
            assert!(
                group.photos.iter().all(|photo| photo.starts_with(livery)),
                "{group:?}"
            );
        }
    }

    #[test]
    fn a_burst_that_follows_two_cars_is_split_between_their_collections() {
        let mut looks = Vec::new();
        for frame in 0..10 {
            looks.push((format!("a-{frame:02}"), frame as u32, look(0, frame)));
            looks.push((format!("b-{frame:02}"), 100 + frame as u32, look(1, frame)));
        }
        // One burst: a car of each livery passing together.
        for frame in 0..4 {
            looks.push((format!("a-mixed-{frame}"), 500, look(0, frame)));
            looks.push((format!("b-mixed-{frame}"), 500, look(1, frame)));
        }
        let cars: Vec<Car> = looks
            .iter()
            .map(|(photo, burst, look)| Car {
                photo,
                burst: *burst,
                look,
                score: 90,
                sharp: None,
            })
            .collect();
        let found = collections(&cars);
        assert_eq!(found.len(), 2, "{found:?}");
        for group in &found {
            assert_eq!(group.photos.len(), 14);
            let livery = &group.photos[0][..1];
            assert!(
                group.photos.iter().all(|photo| photo.starts_with(livery)),
                "{group:?}"
            );
        }
    }

    #[test]
    fn too_few_cars_or_looks_of_another_size_make_no_collection() {
        assert!(collections(&[]).is_empty());
        let looks: Vec<Vec<f32>> = (0..4).map(|frame| look(0, frame)).collect();
        let cars: Vec<Car> = looks
            .iter()
            .map(|look| Car {
                photo: "a",
                burst: 0,
                look,
                score: 90,
                sharp: None,
            })
            .collect();
        assert!(collections(&cars).is_empty());
    }
}
