//! Curves next to the original's.

#![cfg(windows)]

mod common;

use std::collections::BTreeMap;
use std::fs;

use common::both::numbered;
use common::original::{Original, OriginalCurve};
use trove_rig::convert::convert;
use trove_rig::curve::{bspline, identity};
use trove_rig::{Curve, File, Limits, Moment, Object, Tree, TypeId, Types};

fn pointer(at: *const u8) -> *const u8 {
    unsafe { at.cast::<*const u8>().read_unaligned() }
}

fn count(at: *const u8) -> usize {
    unsafe { at.cast::<u32>().read_unaligned() as usize }
}

fn bits(values: &[f32]) -> Vec<u32> {
    // Both zeros are the same.
    values.iter().map(|value| (value + 0.0).to_bits()).collect()
}

#[derive(Default)]
struct Totals {
    formats: BTreeMap<String, usize>,
    samples: usize,
    unset: usize,
}

fn compare(
    ours: &Object,
    theirs: OriginalCurve,
    dimension: usize,
    duration: f32,
    totals: &mut Totals,
) -> Result<(), String> {
    let curve = Curve::read(ours, dimension).map_err(|error| error.to_string())?;
    let mut nothing = vec![0.0; dimension];
    identity(&mut nothing);
    *totals
        .formats
        .entry(format!("{:?} {}", curve.format(), curve.degree()))
        .or_default() += 1;

    let sorts = [
        curve.is_identity(),
        curve.is_constant(),
        curve.is_keyframed(),
    ];
    let (counts, theirs_sorts) = (theirs.counts(), theirs.sorts());
    if counts != [curve.len() as i32, curve.degree() as i32] {
        return Err(format!(
            "{} knots, degree {}, not {counts:?}",
            curve.len(),
            curve.degree()
        ));
    }
    if sorts != theirs_sorts {
        return Err(format!(
            "{:?} with {} knots is {sorts:?}, not {theirs_sorts:?}",
            curve.format(),
            curve.len()
        ));
    }
    let own = if curve.is_identity() {
        0
    } else {
        dimension as i32
    };
    if own != theirs.dimension() {
        return Err(format!("{own} numbers, not {}", theirs.dimension()));
    }
    let (knots, controls) = theirs.values(curve.len(), &nothing);
    for (i, control) in controls.chunks(dimension).enumerate() {
        if !curve.is_identity() && bits(control) != bits(curve.control(i)) {
            return Err(format!(
                "{:?} control {i} is {:?}, not {control:?}",
                curve.format(),
                curve.control(i)
            ));
        }
        if !curve.is_keyframed() && knots[i].to_bits() != curve.knot(i).to_bits() {
            return Err(format!(
                "{:?} knot {i} is {}, not {}",
                curve.format(),
                curve.knot(i),
                knots[i]
            ));
        }
    }
    if curve.is_keyframed() {
        return Ok(());
    }
    let end = duration.min(curve.knot(curve.len().max(1) - 1));
    let between = (0..23).map(|i| end * (i as f32 / 22.0));
    let on = (0..curve.len())
        .step_by(curve.len() / 16 + 1)
        .map(|i| curve.knot(i));
    for time in between.chain(on) {
        if !curve.is_identity()
            && !curve.is_constant()
            && theirs.find_knot(time) != curve.find_knot(time) as i32
        {
            return Err(format!("another knot at {time}"));
        }
        for loops in [[false; 2], [true; 2], [false, true], [true, false]] {
            let mut at = Moment::new(time, duration, 1.0);
            [at.loops_before, at.loops_after] = loops;
            let mut out = vec![0.0; dimension];
            curve.sample(&at, &mut out);
            let theirs = theirs.sample(time, duration, loops, &nothing);
            totals.samples += 1;
            if theirs.iter().any(|value| value.is_nan()) {
                totals.unset += 1;
            } else if bits(&out) != bits(&theirs) {
                return Err(format!(
                    "{:?} of degree {} with {} knots at {time} of {duration}, loops {loops:?}: {out:?}, not {theirs:?}",
                    curve.format(),
                    curve.degree(),
                    curve.len()
                ));
            }
        }
    }
    Ok(())
}

/// Every curve of every file: what is in it, and its values at some times.
#[test]
#[ignore = "needs GRANNY_FILES and GRANNY_DLL"]
fn samples_like_the_original() {
    let original = Original::load();
    let types = Types::standard();
    let id = |name| types.named(name).unwrap();
    let find = |of: TypeId, name| types.find(of, name, 8).unwrap().1;
    let (info, group) = (id("FileInfo"), id("TrackGroup"));
    let (vector, transform) = (id("VectorTrack"), id("TransformTrack"));
    let target = original.exported_type("GrannyFileInfoType");
    let mut totals = Totals::default();
    let mut tracks_sampled = 0;
    let (mut good, mut bad) = (0, Vec::new());
    for path in common::files() {
        if path.extension().unwrap() != "gr2" {
            continue;
        }
        let data = fs::read(&path).unwrap();
        let file = File::read(&data, Limits::default()).unwrap();
        let tree = Tree::with_budget(&file, usize::MAX);
        if numbered(&tree) {
            continue;
        }
        let ours = convert(&tree, &types, info).unwrap();
        let ours = Tree::with_budget(&ours, usize::MAX);
        let root = ours.root().unwrap();
        let loaded = original.read(&data).unwrap();
        let theirs = original.convert_tree(loaded.root(), target);
        // Files can have groups that no animation has, or that several have.
        let longest = root.list("Animations").unwrap();
        let longest = longest
            .iter()
            .map(|a| a.unwrap().floats::<1>("Duration").unwrap()[0]);
        let duration = longest.fold(0.0, f32::max);
        let groups = theirs.object.wrapping_add(find(info, "TrackGroups"));
        let groups = pointer(groups.wrapping_add(4));
        for (i, own) in root.list("TrackGroups").unwrap().iter().enumerate() {
            let own = own.unwrap();
            let at = pointer(groups.wrapping_add(i * 8));
            for (of, name) in [(vector, "VectorTracks"), (transform, "TransformTracks")] {
                let list = at.wrapping_add(find(group, name));
                let tracks = own.list(name).unwrap();
                assert_eq!(tracks.len(), count(list));
                let first = pointer(list.wrapping_add(4));
                for (j, track) in tracks.iter().enumerate() {
                    let track = track.unwrap();
                    let at = first.wrapping_add(j * types.size(of, 8));
                    let curves = if of == vector {
                        vec![("ValueCurve", track.integer("Dimension").unwrap() as usize)]
                    } else {
                        vec![
                            ("PositionCurve", 3),
                            ("OrientationCurve", 4),
                            ("ScaleShearCurve", 9),
                        ]
                    };
                    if of == transform {
                        let read = |&(name, size): &(&str, usize)| {
                            Curve::read(&track.object(name).unwrap().unwrap(), size).unwrap()
                        };
                        let read: Vec<_> = curves.iter().map(read).collect();
                        let frames = read.iter().filter(|curve| curve.is_keyframed());
                        let frames = frames.map(Curve::len).min().unwrap_or(1);
                        let moving = read
                            .iter()
                            .filter(|curve| curve.len() > 1 && !curve.is_keyframed());
                        let ends = moving.map(|curve| curve.knot(curve.len() - 1));
                        let end = ends.fold(duration, f32::min);
                        for part in 0..5 {
                            let time = end * part as f32 / 4.0;
                            let mut when = Moment::new(time, duration, 1.0);
                            when.frame = (frames - 1) * part / 4;
                            let mut ours = vec![0.0; 16];
                            read[0].sample(&when, &mut ours[..3]);
                            read[1].sample(&when, &mut ours[3..7]);
                            read[2].sample(&when, &mut ours[7..]);
                            let theirs = original.sample_track(at, &when);
                            if bits(&ours) != bits(&theirs) {
                                bad.push((
                                    path.clone(),
                                    format!("group {i}, track {j}: {ours:?}, not {theirs:?}"),
                                ));
                            }
                            tracks_sampled += 1;
                        }
                    }
                    for (name, dimension) in curves {
                        let curve = track.object(name).unwrap().unwrap();
                        let theirs = original.curve(at.wrapping_add(find(of, name)));
                        match compare(&curve, theirs, dimension, duration, &mut totals) {
                            Ok(()) => good += 1,
                            Err(problem) => bad.push((
                                path.clone(),
                                format!("group {i}, track {j}, {name}: {problem}"),
                            )),
                        }
                    }
                }
            }
        }
        original.free(theirs.object);
    }
    println!("{:#?}", totals.formats);
    println!("{tracks_sampled} whole tracks");
    println!(
        "{} samples, {} without a value in the original",
        totals.samples, totals.unset
    );
    common::finish("curves", good, &bad);
}

#[test]
#[ignore = "needs GRANNY_DLL"]
fn mixes_like_the_original() {
    let original = Original::load();
    let mut state = 1u32;
    let mut random = move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        (state >> 8) as f32 / (1 << 24) as f32
    };
    for _ in 0..100_000 {
        let step = 1.0 / (10.0 + (random() * 5.0).floor() * 10.0);
        let duration = random() * 10.0;
        for time in [duration, duration * random()] {
            let ours = Moment::new(time, duration, step).frame;
            assert_eq!(ours, original.frame(time, duration, step));
        }
    }
    for round in 0..200_000 {
        let (degree, size, normalize) = (round % 4, 1 + round / 4 % 12, round / 48 % 2 == 1);
        let mut knots: Vec<f32> = (0..2 * degree).map(|_| random() * 5.0).collect();
        knots.sort_by(f32::total_cmp);
        let controls: Vec<f32> = (0..(degree + 1) * size)
            .map(|_| random() * 2.0 - 1.0)
            .collect();
        let t = match degree {
            0 => 0.0,
            _ => knots[degree - 1] + (knots[degree] - knots[degree - 1]) * random(),
        };
        let (mut ours, mut theirs) = (vec![0.0; size], vec![0.0; size]);
        bspline::sample(degree, &knots, &controls, normalize, t, &mut ours);
        // The original wants a knot to point at, also where it reads none.
        let mut padded = knots.clone();
        padded.push(0.0);
        original.sample_bspline(degree, normalize, &padded, &controls, t, &mut theirs);
        assert_eq!(
            bits(&ours),
            bits(&theirs),
            "degree {degree}, {size} numbers, normal {normalize}: {ours:?}, not {theirs:?}"
        );
    }
}
